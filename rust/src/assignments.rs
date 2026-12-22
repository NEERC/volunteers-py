use super::*;

pub fn admin_routes() -> Router<App> {
    Router::new()
        .route("/user-day/add", post(add))
        .route("/user-day/{user_day_id}/edit", post(edit))
        .route("/user-day/{user_day_id}", delete(remove))
        .route("/user-day/day/{day_id}/assignments", get(list))
        .route("/day/copy-assignments", post(copy))
        .route("/assessment/add", post(assess))
        .route("/assessment/{assessment_id}/edit", post(revise))
        .route("/assessment/{assessment_id}", delete(retract))
        .route("/assessment/user-day/{user_day_id}", get(assessments))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/attendance/save", post(mark))
        .route("/attendance/{year_id}/all", get(attendance))
        .route("/year/{year_id}/days/{day_id}/assignments", get(published))
        .route(
            "/year/{year_id}/days/{day_id}/confirmation",
            get(confirmation).post(confirm),
        )
}

async fn list(State(app): State<App>, Path(d): Path<i32>) -> Result {
    let rows: Vec<Value> = query_scalar(
        "
            SELECT jsonb_build_object('user_day_id', id,
                'application_form_id', application_form_id, 'hall_id', hall_id,
                'position_id', position_id, 'attendance', lower(attendance::text))
            FROM user_days
            WHERE day_id = $1
            ORDER BY id
        ",
    )
    .bind(d)
    .fetch_all(&app.db)
    .await?;
    ok(json!({"assignments": rows}))
}

#[derive(Deserialize)]
struct Change {
    position_id: i32,
    hall_id: Option<i32>,
    information: Option<String>,
}

#[derive(Deserialize)]
struct New {
    application_form_id: i32,
    day_id: i32,
    #[serde(flatten)]
    change: Change,
}

async fn validate(db: &mut PgConnection, d: i32, f: i32, c: &Change) -> Result<()> {
    let valid: bool = query_scalar(
        "
            SELECT EXISTS(SELECT
                FROM days d
                JOIN positions p ON p.year_id = d.year_id
                JOIN application_forms f ON f.year_id = d.year_id
                WHERE d.id = $1 AND f.id = $2 AND p.id = $3 AND ($4::int IS NULL OR (p.has_halls
                    AND EXISTS(SELECT
                    FROM halls
                    WHERE year_id = d.year_id AND id = $4))))
        ",
    )
    .bind(d)
    .bind(f)
    .bind(c.position_id)
    .bind(c.hall_id)
    .fetch_one(db)
    .await?;
    if !valid {
        return Err(bad("Invalid day, form, position or hall"));
    }
    Ok(())
}

// Read the old placement before changing it, but only notify after commit.
struct Placement {
    day: i32,
    form: i32,
    volunteer: String,
    role: String,
    author: String,
}

async fn placement(db: &mut PgConnection, assignment: i32, author: User) -> Result<Placement> {
    let (day, form, volunteer, role, author) = sqlx::query_as(
        "SELECT ud.day_id, ud.application_form_id,
                format('[%s] %s %s (@%s)', d.name, u.first_name_ru, u.last_name_ru, u.telegram_username),
                p.name || ' ' || coalesce(h.name, ''), coalesce(editor.telegram_username, '')
         FROM user_days ud
         JOIN days d ON d.id = ud.day_id
         JOIN positions p ON p.id = ud.position_id
         LEFT JOIN halls h ON h.id = ud.hall_id
         JOIN application_forms f ON f.id = ud.application_form_id
         JOIN users u ON u.id = f.user_id
         JOIN users editor ON editor.id = $2
         WHERE ud.id = $1 FOR UPDATE OF ud"
    )
    .bind(assignment)
    .bind(author.id)
    .fetch_one(db)
    .await?;
    Ok(Placement {
        day,
        form,
        volunteer,
        role,
        author,
    })
}

async fn notify(app: &App, assignment: i32, before: Option<&Placement>, after: Option<&Placement>) {
    let (event, placement) = match (before, after) {
        (None, Some(new)) => ("created", new),
        (Some(_), Some(new)) => ("updated", new),
        (Some(old), None) => ("deleted", old),
        (None, None) => return,
    };
    let role = |p: Option<&Placement>| p.map_or("(unassigned)".to_owned(), |v| v.role.clone());
    app.broadcast(placement.day, event, Some(assignment)).await;
    telegram::notify(
        app,
        format!(
            "{}\n{} -> {}\n(by @{})",
            placement.volunteer,
            role(before),
            role(after),
            placement.author
        ),
    )
    .await;
}

async fn add(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Json(r): Json<New>,
) -> Result<(Status, Json<Value>)> {
    let mut tx = app.db.begin().await?;
    let c = r.change;
    validate(&mut tx, r.day_id, r.application_form_id, &c).await?;
    let n = query_scalar(
        "
            INSERT INTO user_days(day_id, application_form_id, position_id, hall_id, information,
                attendance) VALUES($1, $2, $3, $4, $5, 'UNKNOWN')
            RETURNING id
        ",
    )
    .bind(r.day_id)
    .bind(r.application_form_id)
    .bind(c.position_id)
    .bind(c.hall_id)
    .bind(c.information.unwrap_or_default())
    .fetch_one(&mut *tx)
    .await?;
    let after = placement(&mut tx, n, user).await?;
    tx.commit().await?;
    notify(&app, n, None, Some(&after)).await;
    created("user_day_id", n)
}

async fn edit(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Path(n): Path<i32>,
    Json(c): Json<Change>,
) -> Result {
    let mut tx = app.db.begin().await?;
    let before = placement(&mut tx, n, user).await?;
    validate(&mut tx, before.day, before.form, &c).await?;
    query("
        UPDATE user_days
        SET position_id = $2, hall_id = $3, information = coalesce($4, information), updated_at = now()
        WHERE id = $1
    ")
        .bind(n)
        .bind(c.position_id)
        .bind(c.hall_id)
        .bind(c.information)
        .execute(&mut *tx)
        .await?;
    let after = placement(&mut tx, n, user).await?;
    tx.commit().await?;
    notify(&app, n, Some(&before), Some(&after)).await;
    ok(Value::Null)
}

async fn remove(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Path(n): Path<i32>,
) -> Result<Status> {
    let mut tx = app.db.begin().await?;
    let before = placement(&mut tx, n, user).await?;
    query("DELETE FROM assessments WHERE user_day_id=$1")
        .bind(n)
        .execute(&mut *tx)
        .await?;
    query("DELETE FROM user_days WHERE id=$1")
        .bind(n)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    notify(&app, n, Some(&before), None).await;
    Ok(Status::NO_CONTENT)
}

async fn copy(State(app): State<App>, Json(v): Json<Value>) -> Result {
    let s = id(&v["source_day_id"])?;
    let t = id(&v["target_day_id"])?;
    let mut tx = app.db.begin().await?;
    let years: Vec<i32> =
        query_scalar("SELECT year_id FROM days WHERE id IN ($1,$2) ORDER BY id FOR UPDATE")
            .bind(s)
            .bind(t)
            .fetch_all(&mut *tx)
            .await?;
    if years.len() != 2 || years[0] != years[1] {
        return Err(bad("Choose two days of the same year"));
    }
    if v["replace_all"] == true || v["overwrite_existing"] == true {
        let ids: Vec<i32> = query_scalar(
            "
                SELECT id
                FROM user_days
                WHERE day_id = $1 AND ($2 OR application_form_id IN (SELECT application_form_id
                FROM user_days
                WHERE day_id = $3)) FOR UPDATE
            ",
        )
        .bind(t)
        .bind(v["replace_all"] == true)
        .bind(s)
        .fetch_all(&mut *tx)
        .await?;
        query("DELETE FROM assessments WHERE user_day_id=ANY($1)")
            .bind(&ids)
            .execute(&mut *tx)
            .await?;
        query("DELETE FROM user_days WHERE id=ANY($1)")
            .bind(&ids)
            .execute(&mut *tx)
            .await?;
    }
    let count = query(
        "
            INSERT INTO user_days(day_id, application_form_id, position_id, hall_id, information,
                attendance)
            SELECT $2, application_form_id, position_id, hall_id, information,
                CASE WHEN attendance = 'CONFIRMED' THEN 'UNKNOWN' ELSE attendance END
            FROM user_days
            WHERE day_id = $1 ON CONFLICT(application_form_id, day_id) DO NOTHING
        ",
    )
    .bind(s)
    .bind(t)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    app.broadcast(t, "bulk_created", None).await;
    ok(json!({"success": true, "copied_count": count}))
}

fn comment(v: &Value) -> Result<&str> {
    Ok(required(v)?.trim())
}

async fn assess(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Json(v): Json<Value>,
) -> Result<(Status, Json<Value>)> {
    let n = query_scalar(
        "
            INSERT INTO assessments(user_day_id, author_id, comment, value) VALUES($1, $2, $3, $4)
            RETURNING id
        ",
    )
    .bind(id(&v["user_day_id"])?)
    .bind(user.id)
    .bind(comment(&v["comment"])?)
    .bind(v["value"].as_f64().ok_or_else(invalid)?)
    .fetch_one(&app.db)
    .await?;
    created("assessment_id", n)
}

async fn revise(State(app): State<App>, Path(n): Path<i32>, Json(v): Json<Value>) -> Result {
    let c = if v["comment"].is_null() {
        None
    } else {
        Some(comment(&v["comment"])?)
    };
    changed(
        query(
            "
                UPDATE assessments
                SET comment = coalesce($2, comment), value = coalesce($3, value), updated_at = now()
                WHERE id = $1
            ",
        )
        .bind(n)
        .bind(c)
        .bind(v["value"].as_f64())
        .execute(&app.db)
        .await?
        .rows_affected(),
    )?;
    ok(Value::Null)
}

async fn retract(State(app): State<App>, Path(n): Path<i32>) -> Result<Status> {
    changed(
        query("DELETE FROM assessments WHERE id=$1")
            .bind(n)
            .execute(&app.db)
            .await?
            .rows_affected(),
    )?;
    Ok(Status::NO_CONTENT)
}

pub const ASSESSMENTS: &str = "
    ARRAY(SELECT jsonb_build_object('assessment_id', s.id,
        'user_day_id', s.user_day_id, 'comment', s.comment, 'value', s.value,
        'author', CASE WHEN au.id IS NOT NULL THEN jsonb_build_object('id', au.id,
        'first_name_en', au.first_name_en, 'last_name_en', au.last_name_en,
        'telegram_username', au.telegram_username) END)
    FROM assessments s
    LEFT JOIN users au ON au.id = s.author_id
    WHERE s.user_day_id = ud.id
    ORDER BY s.id)
";

async fn assessments(State(app): State<App>, Path(n): Path<i32>) -> Result {
    ok(query_scalar(&format!(
        "
            SELECT jsonb_build_object('assessments', {ASSESSMENTS})
            FROM user_days ud
            WHERE id = $1
        "
    ))
    .bind(n)
    .fetch_one(&app.db)
    .await?)
}
// PostgreSQL's null-safe equality also covers positions that have no hall.

const MANAGES: &str = "
            ($2 OR EXISTS(SELECT
                FROM user_days m
                JOIN positions p2 ON p2.id = m.position_id
                JOIN application_forms mf ON mf.id = m.application_form_id
                WHERE mf.user_id = $3 AND p2.is_manager AND m.day_id = ud.day_id
                    AND m.hall_id IS NOT DISTINCT FROM ud.hall_id))
        ";

async fn mark(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Json(v): Json<Value>,
) -> Result {
    let n = id(&v["user_day_id"])?;
    let value = required(&v["attendance"])?.to_uppercase();
    let day: Option<i32> = query_scalar(&format!(
        "
            UPDATE user_days ud
            SET attendance = $4::text::attendance_enum, updated_at = now()
            WHERE id = $1 AND {MANAGES}
            RETURNING day_id
        "
    ))
    .bind(n)
    .bind(user.admin)
    .bind(user.id)
    .bind(value)
    .fetch_optional(&app.db)
    .await?;
    if let Some(d) = day {
        app.broadcast(d, "updated", Some(n)).await;
        return ok(Value::Null);
    }
    query_scalar::<_, i32>("SELECT id FROM user_days WHERE id=$1")
        .bind(n)
        .fetch_one(&app.db)
        .await?;
    Err(denied())
}

async fn attendance(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Path(year_id): Path<i32>,
) -> Result {
    query_scalar::<_, i32>("SELECT id FROM years WHERE id=$1")
        .bind(year_id)
        .fetch_one(&app.db)
        .await?;
    let rows: Vec<Value> = query_scalar(&format!(
        "
            SELECT jsonb_build_object('user_day_id', ud.id, 'day_id', d.id,
                'day_name', d.name, 'user_id', u.id,
                'user_name', u.first_name_en || ' ' || u.last_name_en,
                'user_telegram', u.telegram_username, 'position_id', p.id,
                'position_name', p.name, 'hall_id', h.id, 'hall_name', h.name,
                'attendance', lower(ud.attendance::text), 'assessments', {ASSESSMENTS})
            FROM user_days ud
            JOIN days d ON d.id = ud.day_id
            JOIN positions p ON p.id = ud.position_id
            JOIN application_forms f ON f.id = ud.application_form_id
            JOIN users u ON u.id = f.user_id
            LEFT JOIN halls h ON h.id = ud.hall_id
            WHERE d.year_id = $1 AND {MANAGES}
            ORDER BY d.id, ud.id
        "
    ))
    .bind(year_id)
    .bind(user.admin)
    .bind(user.id)
    .fetch_all(&app.db)
    .await?;
    if !user.admin && rows.is_empty() {
        return Err(denied());
    }
    ok(json!({"attendance": rows}))
}

async fn published(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Path((year_id, d)): Path<(i32, i32)>,
) -> Result {
    let row = query_scalar(&format!(
        "
            SELECT jsonb_build_object('is_published', assignment_published, 'assignments', ARRAY(
            SELECT jsonb_build_object('name', u.first_name_en || ' ' || u.last_name_en,
                'telegram', u.telegram_username, 'position', p.name, 'hall', h.name,
                'confirmed', CASE WHEN {MANAGES} THEN ud.attendance = 'CONFIRMED' END)
            FROM user_days ud
            JOIN positions p ON p.id = ud.position_id
            JOIN application_forms f ON f.id = ud.application_form_id
            JOIN users u ON u.id = f.user_id
            LEFT JOIN halls h ON h.id = ud.hall_id
            WHERE ud.day_id = d.id AND (d.assignment_published OR $2)
            ORDER BY ud.id))
            FROM days d
            WHERE d.id = $1 AND d.year_id = $4
        "
    ))
    .bind(d)
    .bind(user.admin)
    .bind(user.id)
    .bind(year_id)
    .fetch_one(&app.db)
    .await?;
    ok(row)
}

async fn status(app: App, user: User, (year_id, d): (i32, i32), write: bool) -> Result {
    let mut tx = app.db.begin().await?;
    let published: bool = query_scalar(
        "
            SELECT assignment_published
            FROM days
            WHERE year_id = $1 AND id = $2 FOR SHARE
        ",
    )
    .bind(year_id)
    .bind(d)
    .fetch_one(&mut *tx)
    .await?;
    if write && !published {
        return Err(denied());
    }
    let mut changed = false;
    if write {
        changed = query(
            "
                UPDATE user_days
                SET attendance = 'CONFIRMED', updated_at = now()
                WHERE day_id = $1 AND attendance = 'UNKNOWN' AND application_form_id IN (SELECT id
                FROM application_forms
                WHERE user_id = $2)
            ",
        )
        .bind(d)
        .bind(user.id)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0;
    }
    let row: Value = query_scalar("
        SELECT jsonb_build_object('day_name', d.name, 'day_information', d.information,
            'state',
            CASE WHEN NOT d.assignment_published THEN 'not_published' WHEN ud.id IS NULL THEN 'not_assigned' ELSE 'assigned' END, 'position', p.name, 'hall', h.name, 'attendance', lower(ud.attendance::text))
        FROM days d
        LEFT JOIN application_forms f ON f.year_id = d.year_id AND f.user_id = $2
        LEFT JOIN user_days ud ON ud.application_form_id = f.id AND ud.day_id = d.id
            AND d.assignment_published
        LEFT JOIN positions p ON p.id = ud.position_id
        LEFT JOIN halls h ON h.id = ud.hall_id
        WHERE d.id = $1
    ")
        .bind(d)
        .bind(user.id)
        .fetch_one(&mut *tx)
        .await?;
    if write && row["state"] != "assigned" {
        return Err(missing());
    }
    tx.commit().await?;
    if changed {
        app.broadcast(d, "updated", None).await
    }
    ok(row)
}

async fn confirmation(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Path(pair): Path<(i32, i32)>,
) -> Result {
    status(app, user, pair, false).await
}

async fn confirm(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Path(pair): Path<(i32, i32)>,
) -> Result {
    status(app, user, pair, true).await
}
