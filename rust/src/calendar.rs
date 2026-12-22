use super::*;

pub fn admin_routes() -> Router<App> {
    Router::new()
        .route("/year/add", post(add_year))
        .route("/year/{year_id}/edit", post(edit_year))
        .route("/year/{year_id}/positions", get(positions))
        .route(
            "/year/{year_id}/registration-forms/{form_id}/cancelled",
            patch(cancel),
        )
        .route("/position/add", post(add_position))
        .route("/position/{position_id}/edit", post(edit_position))
        .route("/hall/add", post(add_hall))
        .route("/hall/{hall_id}/edit", post(edit_hall))
        .route("/hall/year/{year_id}", get(halls))
        .route("/day/add", post(add_day))
        .route("/day/{day_id}/edit", post(edit_day))
        .route("/day/year/{year_id}", get(days))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/year/", get(years))
        .route("/year/{year_id}", get(form).post(save))
}

async fn years(State(app): State<App>, Extension(user): Extension<User>) -> Result {
    let years: Vec<Value> = query_scalar(
        "
            SELECT jsonb_build_object('year_id', y.id, 'year_name', y.year_name,
                'open_for_registration', y.open_for_registration, 'is_manager', EXISTS(SELECT
                FROM application_forms f
                JOIN user_days ud ON ud.application_form_id = f.id
                JOIN positions p ON p.id = ud.position_id
                WHERE f.year_id = y.id AND f.user_id = $1 AND p.is_manager))
            FROM years y
            ORDER BY y.id
        ",
    )
    .bind(user.id)
    .fetch_all(&app.db)
    .await?;
    ok(json!({"success": true, "years": years}))
}

type Created = Result<(Status, Json<Value>)>;

async fn add_year(State(app): State<App>, Json(data): Json<Value>) -> Created {
    let mut tx = app.db.begin().await?;
    let year: i32 = query_scalar(
        "
            INSERT INTO years(year_name, open_for_registration) VALUES($1, false)
            RETURNING id
        ",
    )
    .bind(required(&data["year_name"])?)
    .fetch_one(&mut *tx)
    .await?;
    query(
        "
            INSERT INTO positions(year_id, name, can_desire, has_halls, is_manager, score,
                save_for_next_year, description)
            SELECT $1, name, can_desire, has_halls, is_manager, score, true, description
            FROM positions
            WHERE year_id = (SELECT max(id)
            FROM years
            WHERE id<$1) AND save_for_next_year
            ORDER BY id
        ",
    )
    .bind(year)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    created("year_id", year)
}

async fn edit_year(State(app): State<App>, Path(year): Path<i32>, Json(v): Json<Value>) -> Result {
    changed(
        query(
            "
                UPDATE years
                SET year_name = coalesce($2, year_name), open_for_registration = coalesce($3,
                    open_for_registration), updated_at = now()
                WHERE id = $1
            ",
        )
        .bind(year)
        .bind(v["year_name"].as_str())
        .bind(v["open_for_registration"].as_bool())
        .execute(&app.db)
        .await?
        .rows_affected(),
    )?;
    ok(Value::Null)
}

async fn add_day(State(app): State<App>, Json(v): Json<Value>) -> Created {
    let n = query_scalar(
        "
            INSERT INTO days(year_id, name, information, mandatory, score,
                assignment_published) VALUES($1, $2, $3, $4, $5, $6)
            RETURNING id
        ",
    )
    .bind(id(&v["year_id"])?)
    .bind(required(&v["name"])?)
    .bind(text(&v["information"]))
    .bind(v["mandatory"].as_bool().ok_or_else(invalid)?)
    .bind(v["score"].as_f64().ok_or_else(invalid)?)
    .bind(v["assignment_published"].as_bool().ok_or_else(invalid)?)
    .fetch_one(&app.db)
    .await?;
    created("day_id", n)
}

async fn edit_day(State(app): State<App>, Path(n): Path<i32>, Json(v): Json<Value>) -> Result {
    let mut tx = app.db.begin().await?;
    let was: bool = query_scalar("SELECT assignment_published FROM days WHERE id=$1 FOR UPDATE")
        .bind(n)
        .fetch_one(&mut *tx)
        .await?;
    let published: bool = query_scalar(
        "
            UPDATE days
            SET name = coalesce($2, name), information = coalesce($3, information),
                mandatory = coalesce($4, mandatory), score = coalesce($5, score),
                assignment_published = coalesce($6, assignment_published), updated_at = now()
            WHERE id = $1
            RETURNING assignment_published
        ",
    )
    .bind(n)
    .bind(v["name"].as_str())
    .bind(v["information"].as_str())
    .bind(v["mandatory"].as_bool())
    .bind(v["score"].as_f64())
    .bind(v["assignment_published"].as_bool())
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    if published != was {
        app.broadcast(
            n,
            if published {
                "published"
            } else {
                "unpublished"
            },
            None,
        )
        .await
    }
    ok(Value::Null)
}

async fn add_hall(State(app): State<App>, Json(v): Json<Value>) -> Created {
    let n =
        query_scalar("INSERT INTO halls(year_id,name,description) VALUES($1,$2,$3) RETURNING id")
            .bind(id(&v["year_id"])?)
            .bind(required(&v["name"])?)
            .bind(v["description"].as_str())
            .fetch_one(&app.db)
            .await?;
    created("hall_id", n)
}

async fn edit_hall(State(app): State<App>, Path(n): Path<i32>, Json(v): Json<Value>) -> Result {
    changed(
        query("
            UPDATE halls
            SET name = coalesce($2, name), description = coalesce($3, description), updated_at = now()
            WHERE id = $1
        ")
            .bind(n)
            .bind(v["name"].as_str())
            .bind(v["description"].as_str())
            .execute(&app.db)
            .await?
            .rows_affected(),
    )?;
    ok(Value::Null)
}

async fn position(app: &App, n: Option<i32>, v: &Value) -> Result<i32> {
    let mut tx = app.db.begin().await?;
    let year = match n {
        Some(i) => {
            query_scalar("SELECT year_id FROM positions WHERE id=$1")
                .bind(i)
                .fetch_one(&mut *tx)
                .await?
        }
        None => id(&v["year_id"])?,
    };
    query_scalar::<_, i32>("SELECT id FROM years WHERE id=$1 FOR UPDATE")
        .bind(year)
        .fetch_one(&mut *tx)
        .await?;
    let duplicate: bool = query_scalar(
        "
            SELECT EXISTS(SELECT
                FROM positions
                WHERE year_id = $1 AND name = $2 AND id IS DISTINCT FROM $3)
        ",
    )
    .bind(year)
    .bind(v["name"].as_str())
    .bind(n)
    .fetch_one(&mut *tx)
    .await?;
    if duplicate {
        return Err(bad("Position already exists"));
    }
    let i = if let Some(i) = n {
        query(
            "
                UPDATE positions
                SET name = coalesce($2, name), can_desire = coalesce($3, can_desire),
                    has_halls = coalesce($4, has_halls), is_manager = coalesce($5, is_manager),
                    score = coalesce($6, score), save_for_next_year = coalesce($7, save_for_next_year),
                    description = coalesce($8, description), updated_at = now()
                WHERE id = $1
            ",
        )
        .bind(i)
        .bind(v["name"].as_str())
        .bind(v["can_desire"].as_bool())
        .bind(v["has_halls"].as_bool())
        .bind(v["is_manager"].as_bool())
        .bind(v["score"].as_f64())
        .bind(v["save_for_next_year"].as_bool())
        .bind(v["description"].as_str())
        .execute(&mut *tx)
        .await?;
        i
    } else {
        query_scalar(
            "
                INSERT INTO positions(year_id, name, can_desire, has_halls, is_manager, score,
                    save_for_next_year, description) VALUES($1, $2, $3, $4, $5, $6, $7, $8)
                RETURNING id
            ",
        )
        .bind(year)
        .bind(required(&v["name"])?)
        .bind(v["can_desire"] == true)
        .bind(v["has_halls"] == true)
        .bind(v["is_manager"] == true)
        .bind(v["score"].as_f64().unwrap_or(1.0))
        .bind(v["save_for_next_year"] == true)
        .bind(v["description"].as_str())
        .fetch_one(&mut *tx)
        .await?
    };
    tx.commit().await?;
    Ok(i)
}

async fn add_position(State(app): State<App>, Json(v): Json<Value>) -> Created {
    created("position_id", position(&app, None, &v).await?)
}

async fn edit_position(State(app): State<App>, Path(n): Path<i32>, Json(v): Json<Value>) -> Result {
    position(&app, Some(n), &v).await?;
    ok(Value::Null)
}

async fn list(app: &App, table: &str, key: &str, year_id: i32) -> Result {
    let rows: Vec<Value> = query_scalar(&format!(
        "
            SELECT (to_jsonb(t)-'id'-'created_at'-'updated_at') || jsonb_build_object('{key}', id)
            FROM {table} t
            WHERE year_id = $1
            ORDER BY id
        "
    ))
    .bind(year_id)
    .fetch_all(&app.db)
    .await?;
    ok(Value::Array(rows))
}

async fn positions(State(app): State<App>, Path(year_id): Path<i32>) -> Result {
    list(&app, "positions", "position_id", year_id).await
}

async fn days(State(app): State<App>, Path(year_id): Path<i32>) -> Result {
    list(&app, "days", "day_id", year_id).await
}

async fn halls(State(app): State<App>, Path(year_id): Path<i32>) -> Result {
    list(&app, "halls", "hall_id", year_id).await
}

pub const EXTRAS: &str = "itmo_group comments additional_skills needs_invitation lives_in_vyazma";

pub fn extras(v: &Value) -> Value {
    let mut fields = json!({
        "itmo_group": "",
        "comments": "",
        "additional_skills": "",
        "needs_invitation": false,
        "lives_in_vyazma": false
    });
    for k in EXTRAS.split_whitespace() {
        if let Some(x) = v.get(k) {
            fields[k] = x.clone()
        }
    }
    fields
}

async fn form(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Path(year_id): Path<i32>,
) -> Result {
    let mut data: Value = query_scalar("
            SELECT jsonb_build_object('success', true,
                'open_for_registration', y.open_for_registration,
                'cancelled', coalesce(f.cancelled, false), 'extras', f.extra_fields,
                'positions', ARRAY(SELECT to_jsonb(p) || jsonb_build_object('position_id', id)
                FROM positions p
                WHERE year_id = y.id AND can_desire
                ORDER BY id),
                    'desired_positions', ARRAY(SELECT to_jsonb(p) || jsonb_build_object('position_id', p.id)
                    FROM positions p
                    JOIN application_form_position_association af ON af.position_id = p.id
                    WHERE af.form_id = f.id
                    ORDER BY p.id), 'days', ARRAY(SELECT jsonb_build_object('day_id', id, 'name', name)
                        FROM days
                        WHERE year_id = y.id
                        ORDER BY id))
                    FROM years y
                    LEFT JOIN application_forms f ON f.year_id = y.id AND f.user_id = $2
                    WHERE y.id = $1
        ")
        .bind(year_id)
        .bind(user.id)
        .fetch_one(&app.db)
        .await?;
    let fields = extras(&data["extras"]);
    let obj = data.as_object_mut().unwrap();
    obj.remove("extras");
    obj.extend(fields.as_object().unwrap().clone());
    ok(data)
}

async fn save(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Path(year_id): Path<i32>,
    Json(v): Json<Value>,
) -> Result<Status> {
    let mut tx = app.db.begin().await?;
    let open: bool = query_scalar("SELECT open_for_registration FROM years WHERE id=$1 FOR SHARE")
        .bind(year_id)
        .fetch_one(&mut *tx)
        .await?;
    if !open {
        return Err(Error(
            Status::FORBIDDEN,
            "Year is not open for registration".into(),
        ));
    }
    let linked: bool = query_scalar(
        "
            SELECT EXISTS(SELECT
                FROM user_identities
                WHERE user_id = $1 AND provider = 'telegram')
        ",
    )
    .bind(user.id)
    .fetch_one(&mut *tx)
    .await?;
    if !linked {
        return Err(Error(
            Status::FORBIDDEN,
            "Telegram account must be linked to register".into(),
        ));
    }
    let mut desired: Vec<i32> =
        serde_json::from_value(v["desired_positions_ids"].clone()).map_err(|_| invalid())?;
    desired.sort();
    desired.dedup();
    let (fid, new): (i32, bool) = sqlx::query_as("
        INSERT INTO application_forms(year_id, user_id, extra_fields) VALUES($1, $2,
            $3) ON CONFLICT(year_id, user_id) DO UPDATE
        SET extra_fields = application_forms.extra_fields || excluded.extra_fields, updated_at = now()
        RETURNING id, xmax = 0
    ")
        .bind(year_id)
        .bind(user.id)
        .bind(extras(&v))
        .fetch_one(&mut *tx)
        .await?;
    query("DELETE FROM application_form_position_association WHERE form_id=$1")
        .bind(fid)
        .execute(&mut *tx)
        .await?;
    let n = query(
        "
            INSERT INTO application_form_position_association(form_id, year_id, position_id)
            SELECT $1, $2, id
            FROM positions
            WHERE year_id = $2 AND can_desire AND id = ANY($3)
        ",
    )
    .bind(fid)
    .bind(year_id)
    .bind(&desired)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if n as usize != desired.len() {
        return Err(invalid());
    }
    tx.commit().await?;
    Ok(if new {
        Status::CREATED
    } else {
        Status::NO_CONTENT
    })
}

async fn cancel(
    State(app): State<App>,
    Path((year_id, f)): Path<(i32, i32)>,
    Json(v): Json<Value>,
) -> Result<Status> {
    changed(
        query(
            "
                UPDATE application_forms
                SET cancelled = $3, updated_at = now()
                WHERE year_id = $1 AND id = $2
            ",
        )
        .bind(year_id)
        .bind(f)
        .bind(v["cancelled"].as_bool().ok_or_else(invalid)?)
        .execute(&app.db)
        .await?
        .rows_affected(),
    )?;
    Ok(Status::NO_CONTENT)
}
