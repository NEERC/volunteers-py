use super::*;

pub const PROFILE: &str =
    "first_name_ru last_name_ru patronymic_ru first_name_en last_name_en isu_id email phone gender";

pub fn routes() -> Router<App> {
    Router::new()
        .route("/auth/me", get(me))
        .route("/auth/update", post(update))
        .route("/auth/identities", get(identities))
        .route("/auth/identities/telegram", post(link))
        .route("/auth/identities/{identity_id}", delete(unlink))
}

pub fn admin_routes() -> Router<App> {
    Router::new()
        .route("/user", get(all))
        .route("/user/{user_id}", get(one))
        .route("/user/{user_id}/edit", post(edit))
        .route("/user/{user_id}/identities/{identity_id}", delete(remove))
        .route(
            "/user/{user_id}/merge/{other_user_id}",
            get(preview).post(merge),
        )
        .route("/year/{year_id}/users", get(year_users))
}

async fn profile(db: &mut PgConnection, uid: i32, details: bool) -> Result<Value> {
    let mut user: Value = query_scalar(
        "
            SELECT (to_jsonb(u)-'id'-'created_at'-'updated_at') || jsonb_build_object('user_id', id)
            FROM users u
            WHERE id = $1
        ",
    )
    .bind(uid)
    .fetch_one(&mut *db)
    .await?;
    if details {
        user["identities"] = providers(db, uid, true).await?
    }
    Ok(user)
}

async fn providers(db: &mut PgConnection, uid: i32, admin: bool) -> Result<Value> {
    let rows: Vec<Value> = query_scalar(
        "
            SELECT jsonb_build_object('id', id, 'provider', provider,
                'display_name', display_name,
                'created_at', created_at) || CASE WHEN $2 THEN jsonb_build_object('subject',
                subject) ELSE '{}'::jsonb END
            FROM user_identities
            WHERE user_id = $1
            ORDER BY id
        ",
    )
    .bind(uid)
    .bind(admin)
    .fetch_all(db)
    .await?;
    Ok(Value::Array(rows))
}

async fn save(db: &mut PgConnection, uid: i32, data: &Value, admin: bool) -> Result<()> {
    let mut patch = pick(data, PROFILE);
    if admin {
        for k in ["telegram_username", "is_admin"] {
            if let Some(v) = data.get(k) {
                patch[k] = v.clone()
            }
        }
    }
    patch
        .as_object_mut()
        .unwrap()
        .retain(|_, value| !value.is_null());
    changed(
        query("
            UPDATE users u
            SET (first_name_ru, last_name_ru, patronymic_ru, first_name_en, last_name_en, isu_id, email,
                phone, gender, telegram_username, is_admin, updated_at) = (SELECT first_name_ru,
                last_name_ru, patronymic_ru, first_name_en, last_name_en, isu_id, email, phone, gender,
                telegram_username, is_admin, now()
            FROM jsonb_populate_record(u, $2))
            WHERE id = $1
        ")
            .bind(uid)
            .bind(patch)
            .execute(db)
            .await?
            .rows_affected(),
    )
}

async fn me(State(app): State<App>, Extension(user): Extension<User>) -> Result {
    ok(profile(&mut *app.db.acquire().await?, user.id, false).await?)
}

async fn update(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Json(data): Json<Value>,
) -> Result {
    let mut db = app.db.acquire().await?;
    save(&mut db, user.id, &data, false).await?;
    ok(profile(&mut db, user.id, false).await?)
}

async fn identities(State(app): State<App>, Extension(user): Extension<User>) -> Result {
    ok(providers(&mut *app.db.acquire().await?, user.id, false).await?)
}

async fn link(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Json(data): Json<Value>,
) -> Result {
    let identity = auth::telegram_identity(&data)?;
    let mut tx = app.db.begin().await?;
    query("UPDATE users SET telegram_username=$2,updated_at=now() WHERE id=$1")
        .bind(user.id)
        .bind(data["telegram_username"].as_str())
        .execute(&mut *tx)
        .await?;
    auth::link(&mut tx, user.id, &identity).await?;
    tx.commit().await?;
    identities(State(app), Extension(user)).await
}

async fn detach(app: App, uid: i32, i: i32, admin: bool) -> Result {
    let mut tx = app.db.begin().await?;
    let provider: String = query_scalar(
        "
            DELETE
            FROM user_identities
            WHERE user_id = $1 AND id = $2
            RETURNING provider::text
        ",
    )
    .bind(uid)
    .bind(i)
    .fetch_one(&mut *tx)
    .await?;
    if provider == "keycloak" && !admin {
        return Err(denied());
    }
    if provider == "telegram" {
        query("UPDATE users SET telegram_username=NULL,updated_at=now() WHERE id=$1")
            .bind(uid)
            .execute(&mut *tx)
            .await?;
    }
    let result = providers(&mut tx, uid, admin).await?;
    tx.commit().await?;
    ok(result)
}

async fn unlink(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Path(i): Path<i32>,
) -> Result {
    detach(app, user.id, i, false).await
}

async fn remove(State(app): State<App>, Path((uid, i)): Path<(i32, i32)>) -> Result {
    detach(app, uid, i, true).await
}

async fn one(State(app): State<App>, Path(uid): Path<i32>) -> Result {
    ok(profile(&mut *app.db.acquire().await?, uid, true).await?)
}

async fn edit(State(app): State<App>, Path(uid): Path<i32>, Json(v): Json<Value>) -> Result {
    let mut db = app.db.acquire().await?;
    save(&mut db, uid, &v, true).await?;
    ok(profile(&mut db, uid, true).await?)
}

async fn all(State(app): State<App>) -> Result {
    let users: Vec<Value> = query_scalar(
        "
            SELECT (to_jsonb(u)-'id'-'created_at'-'updated_at') || jsonb_build_object('user_id', id,
                'identities', null)
            FROM users u
            ORDER BY id
        ",
    )
    .fetch_all(&app.db)
    .await?;
    ok(json!({"users": users}))
}

async fn year_users(State(app): State<App>, Path(year): Path<i32>) -> Result {
    let users: Vec<Value> = query_scalar(
        "
            SELECT to_jsonb(u) || jsonb_build_object('is_registered', f.id IS NOT NULL,
                'itmo_group', f.extra_fields->>'itmo_group', 'cancelled', coalesce(f.cancelled, false))
            FROM users u
            LEFT JOIN application_forms f ON f.user_id = u.id AND f.year_id = $1
            ORDER BY u.id
        ",
    )
    .bind(year)
    .fetch_all(&app.db)
    .await?;
    ok(json!({"users": users}))
}

async fn plan(db: &mut PgConnection, x: i32, y: i32) -> Result<Value> {
    if x == y {
        return Err(bad("Cannot merge a user with themselves"));
    }
    let (lo, hi) = (x.min(y), x.max(y));
    let target = profile(db, lo, true).await?;
    let source = profile(db, hi, true).await?;
    let mut merged = target.clone();
    for field in PROFILE.split_whitespace().chain(["telegram_username"]) {
        let val = &source[field];
        if !val.is_null() && !val.as_str().is_some_and(|s| s.trim().is_empty()) {
            merged[field] = val.clone()
        }
    }
    merged["is_admin"] = json!(target["is_admin"] == true || source["is_admin"] == true);
    let mut conflicts = vec![];
    for provider in ["telegram", "keycloak"] {
        let ids: Vec<_> = items(&target["identities"])
            .iter()
            .chain(items(&source["identities"]))
            .filter(|i| i["provider"] == provider)
            .collect();
        if ids.len() > 1 {
            conflicts.push(json!({"provider": provider, "identities": ids}))
        }
    }
    let forms: Vec<Value> = query_scalar(
        "
            SELECT jsonb_build_object('year_id', y.id, 'year_name', y.year_name,
                'forms', jsonb_agg( jsonb_build_object('form_id', f.id, 'user_id', f.user_id,
                'itmo_group', f.extra_fields->>'itmo_group',
                'comments', coalesce(f.extra_fields->>'comments', ''),
                'created_at', f.created_at, 'desired_positions', ARRAY(SELECT p.name
                FROM application_form_position_association af
                JOIN positions p ON p.id = af.position_id
                WHERE af.form_id = f.id),
                    'days', ARRAY(SELECT jsonb_build_object('day_name', d.name,
                    'position_name', p.name, 'assessments_count', (SELECT count(*)
                FROM assessments
                WHERE user_day_id = ud.id))
            FROM user_days ud
            JOIN days d ON d.id = ud.day_id
            JOIN positions p ON p.id = ud.position_id
            WHERE ud.application_form_id = f.id
            ORDER BY d.id))
            ORDER BY f.user_id))
            FROM application_forms f
            JOIN years y ON y.id = f.year_id
            WHERE f.user_id IN ($1, $2)
            GROUP BY y.id HAVING count(*) = 2
            ORDER BY y.id
        ",
    )
    .bind(lo)
    .bind(hi)
    .fetch_all(db)
    .await?;
    Ok(json!({
        "target": target,
        "source": source,
        "merged": merged,
        "identity_conflicts": conflicts,
        "form_conflicts": forms
    }))
}

async fn preview(State(app): State<App>, Path((x, y)): Path<(i32, i32)>) -> Result {
    ok(plan(&mut *app.db.acquire().await?, x, y).await?)
}

fn dropped(pair: &Value, field: &str, keep: &Value) -> Result<i32> {
    let pair = items(pair);
    if pair[0][field] == *keep {
        id(&pair[1][field])
    } else if pair[1][field] == *keep {
        id(&pair[0][field])
    } else {
        Err(bad("Resolve all conflicts before merging"))
    }
}

async fn merge(
    State(app): State<App>,
    Path((x, y)): Path<(i32, i32)>,
    Json(data): Json<Value>,
) -> Result {
    let mut tx = app.db.begin().await?;
    query("SET TRANSACTION ISOLATION LEVEL SERIALIZABLE")
        .execute(&mut *tx)
        .await?;
    query("SELECT id FROM users WHERE id IN ($1,$2) ORDER BY id FOR UPDATE")
        .bind(x)
        .bind(y)
        .execute(&mut *tx)
        .await?;
    let plan = plan(&mut tx, x, y).await?;
    let (lo, hi) = (x.min(y), x.max(y));
    for c in items(&plan["form_conflicts"]) {
        let drop = dropped(
            &c["forms"],
            "form_id",
            &data["kept_form_ids"][c["year_id"].to_string()],
        )?;
        for sql in [
            "
                DELETE
                FROM assessments
                WHERE user_day_id IN (SELECT id
                FROM user_days
                WHERE application_form_id = $1)
            ",
            "DELETE FROM user_days WHERE application_form_id=$1",
            "DELETE FROM extra_experiences WHERE application_form_id=$1",
            "DELETE FROM application_form_position_association WHERE form_id=$1",
            "DELETE FROM application_forms WHERE id=$1",
        ] {
            query(sql).bind(drop).execute(&mut *tx).await?;
        }
    }
    for c in items(&plan["identity_conflicts"]) {
        let drop = dropped(
            &c["identities"],
            "id",
            &data["kept_identity_ids"][text(&c["provider"])],
        )?;
        query("DELETE FROM user_identities WHERE id=$1")
            .bind(drop)
            .execute(&mut *tx)
            .await?;
    }
    for (table, col) in [
        ("application_forms", "user_id"),
        ("user_identities", "user_id"),
        ("assessments", "author_id"),
        ("mailings", "created_by_id"),
        ("mailings", "started_by_id"),
        ("mailing_messages", "user_id"),
        ("mailing_attachments", "created_by_id"),
    ] {
        query(&format!(
            "UPDATE {table} SET {col}=$1,updated_at=now() WHERE {col}=$2"
        ))
        .bind(lo)
        .bind(hi)
        .execute(&mut *tx)
        .await?;
    }
    query("DELETE FROM users WHERE id=$1")
        .bind(hi)
        .execute(&mut *tx)
        .await?;
    save(&mut tx, lo, &plan["merged"], true).await?;
    let user = profile(&mut tx, lo, true).await?;
    tx.commit().await?;
    ok(user)
}
