use super::*;
use std::io::{Cursor, Write};
use zip::{ZipWriter, write::SimpleFileOptions};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/user/export-csv", get(users))
        .route("/year/{year_id}/export-csv", get(archive))
        .route("/user-day/day/{day_id}/export", get(tsv))
}

async fn tsv(State(app): State<App>, Path(d): Path<i32>) -> Result {
    let year_id = query_scalar("SELECT year_id FROM days WHERE id=$1")
        .bind(d)
        .fetch_one(&app.db)
        .await?;
    let forms = results::registrations(&app, year_id, false).await?;
    let rows: Vec<(i32, String, Option<String>)> = sqlx::query_as(
        "
            SELECT ud.application_form_id, p.name, h.name
            FROM user_days ud
            JOIN positions p ON p.id = ud.position_id
            LEFT JOIN halls h ON h.id = ud.hall_id
            WHERE day_id = $1
            ORDER BY ud.id
        ",
    )
    .bind(d)
    .fetch_all(&app.db)
    .await?;
    let mut out = String::new();
    for (f, role, hall) in rows {
        let r = forms
            .iter()
            .find(|r| r["form_id"] == f)
            .ok_or_else(missing)?;
        let mut fields: Vec<_> = [
            "first_name_ru",
            "last_name_ru",
            "patronymic_ru",
            "first_name_en",
            "last_name_en",
            "isu_id",
            "itmo_group",
        ]
        .iter()
        .map(|k| cell(&r[k]))
        .collect();
        fields.extend([
            r["telegram_username"]
                .as_str()
                .map(|s| format!("@{s}"))
                .unwrap_or_default(),
            "☆".repeat(id(&r["rank_stars_count"])? as usize),
            role,
            hall.unwrap_or_default(),
        ]);
        out.push_str(&fields.join("\t"));
        out.push('\n');
    }
    ok(json!({"data": out}))
}

fn cell(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(true) => "Yes".into(),
        Value::Bool(false) => "No".into(),
        _ => v.to_string(),
    }
}

async fn csv_bytes(app: &App, year_id: Option<i32>, headers: &str, sql: &str) -> Result<Vec<u8>> {
    let mut writer = csv::WriterBuilder::new()
        .terminator(csv::Terminator::CRLF)
        .from_writer(Vec::new());
    writer.write_record(headers.split('|')).map_err(internal)?;
    let mut q = query_scalar::<_, Value>(sql);
    if let Some(year_id) = year_id {
        q = q.bind(year_id)
    }
    for row in q.fetch_all(&app.db).await? {
        writer
            .write_record(items(&row).iter().map(cell))
            .map_err(internal)?
    }
    writer.into_inner().map_err(internal)
}

async fn users(State(app): State<App>) -> Result<Response> {
    let data = csv_bytes(
        &app,
        None,
        "User ID|Telegram ID|Last Name (RU)|First Name (RU)|Patronymic (RU)|Last Name (EN)|First Name (EN)|Email|Phone|Telegram Username|Gender|ISU ID|Is Admin|Participated Years|Created At|Updated At",
 "
     SELECT jsonb_build_array(u.id, i.subject, u.last_name_ru, u.first_name_ru, u.patronymic_ru,
         u.last_name_en, u.first_name_en, u.email, u.phone, u.telegram_username, u.gender, u.isu_id,
         u.is_admin, (SELECT string_agg(y.year_name, ', '
     ORDER BY y.year_name)
     FROM application_forms f
     JOIN years y ON y.id = f.year_id
     WHERE f.user_id = u.id), u.created_at, u.updated_at)
     FROM users u
     LEFT JOIN user_identities i ON i.user_id = u.id AND i.provider = 'telegram'
     ORDER BY u.id
 ",
    ).await?;
    Ok((
        [
            ("content-type", "text/csv; charset=utf-8"),
            ("content-disposition", "attachment; filename=users.csv"),
        ],
        data,
    )
        .into_response())
}

const FILES: [(&str, &str, &str); 6] = [
    (
        "01_users_and_registrations.csv",
        "User ID|Last Name (RU)|First Name (RU)|Patronymic (RU)|Last Name (EN)|First Name (EN)|Email|Phone|Telegram Username|Telegram ID|Gender|ISU ID|Is Admin|ITMO Group|Comments|Needs Invitation|Desired Positions|Created At|Updated At",
        "
            SELECT jsonb_build_array(u.id, u.last_name_ru, u.first_name_ru, u.patronymic_ru,
                u.last_name_en, u.first_name_en, u.email, u.phone, u.telegram_username, i.subject, u.gender,
                u.isu_id, u.is_admin, f.extra_fields->>'itmo_group', f.extra_fields->>'comments',
                coalesce(f.extra_fields->'needs_invitation', 'false'::jsonb), (SELECT string_agg(p.name, ', '
            ORDER BY p.id)
            FROM application_form_position_association af
            JOIN positions p ON p.id = af.position_id
            WHERE af.form_id = f.id), f.created_at, f.updated_at)
            FROM application_forms f
            JOIN users u ON u.id = f.user_id
            LEFT JOIN user_identities i ON i.user_id = u.id AND i.provider = 'telegram'
            WHERE f.year_id = $1
            ORDER BY u.id
        ",
    ),
    (
        "02_days.csv",
        "Day ID|Day Name|Information|Score|Mandatory|Assignment Published|Created At|Updated At",
        "
            SELECT jsonb_build_array(id, name, information, score, mandatory, assignment_published,
                created_at, updated_at)
            FROM days
            WHERE year_id = $1
            ORDER BY id
        ",
    ),
    (
        "03_positions.csv",
        "Position ID|Position Name|Can Desire|Has Halls|Is Manager|Created At|Updated At",
        "
            SELECT jsonb_build_array(id, name, can_desire, has_halls, is_manager, created_at, updated_at)
            FROM positions
            WHERE year_id = $1
            ORDER BY id
        ",
    ),
    (
        "04_halls.csv",
        "Hall ID|Hall Name|Description|Created At|Updated At",
        "
            SELECT jsonb_build_array(id, name, description, created_at, updated_at)
            FROM halls
            WHERE year_id = $1
            ORDER BY id
        ",
    ),
    (
        "05_assignments.csv",
        "Assignment ID|User ID|User Name (RU)|User Name (EN)|Day ID|Day Name|Position ID|Position Name|Hall ID|Hall Name|Attendance|Information|Created At|Updated At",
        "
            SELECT jsonb_build_array(ud.id, u.id, u.last_name_ru || ' ' || u.first_name_ru,
                u.first_name_en || ' ' || u.last_name_en, d.id, d.name, p.id, p.name, h.id, h.name,
                lower(ud.attendance::text), ud.information, ud.created_at, ud.updated_at)
            FROM user_days ud
            JOIN application_forms f ON f.id = ud.application_form_id
            JOIN users u ON u.id = f.user_id
            JOIN days d ON d.id = ud.day_id
            JOIN positions p ON p.id = ud.position_id
            LEFT JOIN halls h ON h.id = ud.hall_id
            WHERE f.year_id = $1
            ORDER BY d.id, ud.id
        ",
    ),
    (
        "06_assessments.csv",
        "Assessment ID|User Day ID|User ID|User Name (RU)|Day ID|Day Name|Value|Comment|Created At|Updated At",
        "
            SELECT jsonb_build_array(s.id, ud.id, u.id, u.last_name_ru || ' ' || u.first_name_ru, d.id,
                d.name, s.value, s.comment, s.created_at, s.updated_at)
            FROM assessments s
            JOIN user_days ud ON ud.id = s.user_day_id
            JOIN application_forms f ON f.id = ud.application_form_id
            JOIN users u ON u.id = f.user_id
            JOIN days d ON d.id = ud.day_id
            WHERE f.year_id = $1
            ORDER BY d.id, ud.id, s.id
        ",
    ),
];

async fn archive(State(app): State<App>, Path(year_id): Path<i32>) -> Result<Response> {
    query_scalar::<_, i32>("SELECT id FROM years WHERE id=$1")
        .bind(year_id)
        .fetch_one(&app.db)
        .await?;
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, headers, sql) in FILES {
        zip.start_file(name, SimpleFileOptions::default())
            .map_err(internal)?;
        zip.write_all(&csv_bytes(&app, Some(year_id), headers, sql).await?)
            .map_err(internal)?;
    }
    let body = zip.finish().map_err(internal)?.into_inner();
    Ok((
        [
            ("content-type", "application/zip".to_owned()),
            (
                "content-disposition",
                format!("attachment; filename=year_{year_id}.zip"),
            ),
        ],
        body,
    )
        .into_response())
}
