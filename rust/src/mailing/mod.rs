use super::*;
use axum::{
    extract::{Multipart, Query},
    response::{
        Sse,
        sse::{Event, KeepAlive},
    },
};
use tokio_stream::wrappers::ReceiverStream;
mod plan;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/mailing/template-variables", get(variables))
        .route("/mailing/year/{year_id}", get(list).post(create))
        .route("/mailing/year/{year_id}/recipients", post(recipients))
        .route("/mailing/year/{year_id}/preview", post(preview))
        .route("/mailing/year/{year_id}/test-send", post(test_send))
        .route("/mailing/{mailing_id}", get(one).delete(remove))
        .route("/mailing/{mailing_id}/edit", post(edit))
        .route(
            "/mailing/{mailing_id}/attachments",
            post(upload).layer(DefaultBodyLimit::max(11 * 1024 * 1024)),
        )
        .route(
            "/mailing/{mailing_id}/attachments/{attachment_id}",
            delete(detach),
        )
        .route("/mailing/{mailing_id}/start", post(start))
        .route("/mailing/{mailing_id}/cancel", post(cancel))
        .route("/mailing/{mailing_id}/resend", post(resend))
        .route("/mailing/{mailing_id}/messages", get(messages))
        .route("/mailing/{mailing_id}/events", get(events))
}

async fn variables() -> Result {
    let schema: Value = serde_json::from_str(include_str!("variables.json")).map_err(internal)?;
    ok(json!({"variables": schema}))
}

async fn load(db: &mut PgConnection, mailing_id: i32) -> Result<Value> {
    let mut row: Value = query_scalar("
        SELECT (to_jsonb(m)-'id'-'created_by_id'-'started_by_id'-'attachment_ids') || jsonb_build_object('mailing_id', m.id, 'created_by', CASE WHEN c.id IS NOT NULL THEN jsonb_build_object('user_id', c.id, 'name', c.first_name_ru || ' ' || c.last_name_ru) END, 'started_by', CASE WHEN s.id IS NOT NULL THEN jsonb_build_object('user_id', s.id, 'name', s.first_name_ru || ' ' || s.last_name_ru) END, 'attachments', ARRAY(SELECT jsonb_build_object('attachment_id', a.id, 'file_name', a.file_name, 'size', a.size)
            FROM jsonb_array_elements_text(m.attachment_ids) WITH ORDINALITY AS x(id, ord)
            JOIN mailing_attachments a ON a.id = x.id::int
            ORDER BY x.ord), 'counts', (SELECT jsonb_object_agg(status, cnt)
            FROM (SELECT status, count(*) cnt
            FROM mailing_messages
            WHERE mailing_id = m.id
            GROUP BY status) counts))
        FROM mailings m
        LEFT JOIN users c ON c.id = m.created_by_id
        LEFT JOIN users s ON s.id = m.started_by_id
        WHERE m.id = $1
    ")
        .bind(mailing_id)
        .fetch_one(db)
        .await?;
    for key in [
        "pending",
        "sending",
        "sent",
        "failed",
        "unknown",
        "skipped",
        "cancelled",
    ] {
        if row["counts"][key].is_null() {
            row["counts"][key] = json!(0)
        }
    }
    Ok(row)
}

async fn one(State(app): State<App>, Path(mailing_id): Path<i32>) -> Result {
    ok(load(&mut *app.db.acquire().await?, mailing_id).await?)
}

async fn list(State(app): State<App>, Path(year_id): Path<i32>) -> Result {
    let mut db = app.db.acquire().await?;
    let ids: Vec<i32> = query_scalar("SELECT id FROM mailings WHERE year_id=$1 ORDER BY id DESC")
        .bind(year_id)
        .fetch_all(&mut *db)
        .await?;
    let mut rows = vec![];
    for mailing_id in ids {
        rows.push(load(&mut db, mailing_id).await?)
    }
    ok(json!({"mailings": rows}))
}

async fn create(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Path(year_id): Path<i32>,
    Json(v): Json<Value>,
) -> Result {
    let mailing_id = if v["source_mailing_id"].is_null() {
        query_scalar("
            INSERT INTO mailings(year_id, created_by_id, title, status, template, buttons, filter,
                excluded_form_ids, assignment_mode) VALUES($1, $2, '', 'draft', '', '[]', $3, '[]', 'first')
            RETURNING id
        ")
            .bind(year_id)
            .bind(user.id)
            .bind(filter(&Value::Null))
            .fetch_one(&app.db)
            .await?
    } else {
        query_scalar("
            INSERT INTO mailings(year_id, created_by_id, title, status, template, buttons, filter,
                excluded_form_ids, assignment_mode, attachment_ids)
            SELECT $1, $2, title,
                'draft', template, buttons, CASE WHEN year_id = $1 THEN filter ELSE $4 END,
                CASE WHEN year_id = $1 THEN excluded_form_ids ELSE '[]' END, assignment_mode, attachment_ids
            FROM mailings
            WHERE id = $3
            RETURNING id
        ")
            .bind(year_id)
            .bind(user.id)
            .bind(id(&v["source_mailing_id"])?)
            .bind(filter(&Value::Null))
            .fetch_one(&app.db)
            .await?
    };
    one(State(app), Path(mailing_id)).await
}

fn filter(v: &Value) -> Value {
    let mut out = json!({
        "day_ids": [],
        "position_ids": [],
        "hall_ids": [],
        "no_hall": false,
        "attendance": [],
        "expression": null
    });
    for (k, value) in out.as_object_mut().unwrap() {
        if let Some(x) = v.get(k) {
            *value = x.clone()
        }
    }
    out
}

async fn lock(db: &mut PgConnection, mailing_id: i32) -> Result<()> {
    let status: String = query_scalar("SELECT status::text FROM mailings WHERE id=$1 FOR UPDATE")
        .bind(mailing_id)
        .fetch_one(db)
        .await?;
    if status != "draft" {
        return Err(bad("Only drafts can be changed"));
    }
    Ok(())
}

async fn save(db: &mut PgConnection, mailing_id: i32, v: &Value) -> Result<Value> {
    lock(db, mailing_id).await?;
    query(
        "
            UPDATE mailings
            SET title = $2, template = $3, buttons = $4, filter = $5, excluded_form_ids = $6,
                assignment_mode = $7::text::mailing_assignment_mode_enum, updated_at = now()
            WHERE id = $1
        ",
    )
    .bind(mailing_id)
    .bind(text(&v["title"]))
    .bind(text(&v["template"]))
    .bind(json!(items(&v["buttons"])))
    .bind(filter(&v["filter"]))
    .bind(json!(items(&v["excluded_form_ids"])))
    .bind(v["assignment_mode"].as_str().unwrap_or("first"))
    .execute(&mut *db)
    .await?;
    load(db, mailing_id).await
}

async fn edit(State(app): State<App>, Path(mailing_id): Path<i32>, Json(v): Json<Value>) -> Result {
    let mut tx = app.db.begin().await?;
    let m = save(&mut tx, mailing_id, &v).await?;
    tx.commit().await?;
    ok(m)
}

async fn upload(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Path(mailing_id): Path<i32>,
    mut body: Multipart,
) -> Result {
    let field = body.next_field().await.map_err(bad)?.ok_or_else(invalid)?;
    let name = field.file_name().unwrap_or("document").to_owned();
    let data = field.bytes().await.map_err(bad)?;
    if data.len() > 10 * 1024 * 1024 || data.is_empty() {
        return Err(bad("Invalid attachment size"));
    }
    let mut tx = app.db.begin().await?;
    lock(&mut tx, mailing_id).await?;
    let i: i32 = query_scalar(
        "
            INSERT INTO mailing_attachments(file_name, size, data, created_by_id) VALUES($1, $2, $3, $4)
            RETURNING id
        ",
    )
    .bind(&name)
    .bind(data.len() as i32)
    .bind(data.as_ref())
    .bind(user.id)
    .fetch_one(&mut *tx)
    .await?;
    if query(
        "
            UPDATE mailings
            SET attachment_ids = attachment_ids || jsonb_build_array($2::int), updated_at = now()
            WHERE id = $1 AND jsonb_array_length(attachment_ids)<10
        ",
    )
    .bind(mailing_id)
    .bind(i)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 0
    {
        return Err(bad("Too many attachments"));
    }
    tx.commit().await?;
    ok(json!({"attachment_id": i, "file_name": name, "size": data.len()}))
}

async fn discard(app: App, mailing_id: i32, attachment: Option<i32>) -> Result {
    let mut tx = app.db.begin().await?;
    lock(&mut tx, mailing_id).await?;
    let ids: Value = query_scalar("SELECT attachment_ids FROM mailings WHERE id=$1")
        .bind(mailing_id)
        .fetch_one(&mut *tx)
        .await?;
    if let Some(i) = attachment {
        changed(
            query(
                "
                    UPDATE mailings
                    SET attachment_ids = attachment_ids-(SELECT ord::int-1
                    FROM jsonb_array_elements_text(attachment_ids) WITH ORDINALITY AS x(k, ord)
                    WHERE k::int = $2), updated_at = now()
                    WHERE id = $1 AND attachment_ids @> jsonb_build_array($2::int)
                ",
            )
            .bind(mailing_id)
            .bind(i)
            .execute(&mut *tx)
            .await?
            .rows_affected(),
        )?;
    } else {
        query("DELETE FROM mailings WHERE id=$1")
            .bind(mailing_id)
            .execute(&mut *tx)
            .await?;
    }
    query(
        "
            DELETE
            FROM mailing_attachments a
            WHERE $1::jsonb @> jsonb_build_array(a.id) AND NOT EXISTS(SELECT
                FROM mailings
                WHERE attachment_ids @> jsonb_build_array(a.id))
        ",
    )
    .bind(ids)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    ok(json!({"success": true}))
}

async fn remove(State(app): State<App>, Path(mailing_id): Path<i32>) -> Result {
    discard(app, mailing_id, None).await
}

async fn detach(State(app): State<App>, Path((mailing_id, i)): Path<(i32, i32)>) -> Result {
    discard(app, mailing_id, Some(i)).await
}

async fn recipients(
    State(app): State<App>,
    Path(year_id): Path<i32>,
    Json(v): Json<Value>,
) -> Result {
    ok(plan::build(&mut *app.db.acquire().await?, year_id, &v)
        .await?
        .summary)
}

async fn preview(State(app): State<App>, Path(year_id): Path<i32>, Json(v): Json<Value>) -> Result {
    let mut db = app.db.acquire().await?;
    let m = load(&mut db, id(&v["mailing_id"])?).await?;
    if m["year_id"] != year_id {
        return Err(missing());
    }
    let plan = plan::build(&mut db, year_id, &v["draft"]).await?;
    let d = plan
        .deliveries
        .iter()
        .find(|d| {
            d.form["form_id"] == v["form_id"] && d.assignment["user_day_id"] == v["user_day_id"]
        })
        .ok_or_else(missing)?;
    ok(plan::render(&v["draft"], &d.context, &m["attachments"]))
}

async fn test_send(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Path(year_id): Path<i32>,
    Json(v): Json<Value>,
) -> Result {
    let Json(message) = preview(State(app.clone()), Path(year_id), Json(v)).await?;
    if !items(&message["errors"]).is_empty() {
        return Err(bad("Invalid message"));
    }
    let chat: i64 = query_scalar(
        "
            SELECT subject::bigint
            FROM user_identities
            WHERE user_id = $1 AND provider = 'telegram'
        ",
    )
    .bind(user.id)
    .fetch_one(&app.db)
    .await?;
    telegram::send(&app, chat, &message).await.map_err(bad)?;
    ok(json!({"success": true}))
}

async fn start(
    State(app): State<App>,
    Extension(user): Extension<User>,
    Path(mailing_id): Path<i32>,
    Json(v): Json<Value>,
) -> Result {
    let mut tx = app.db.begin().await?;
    let m = save(&mut tx, mailing_id, &v).await?;
    let plan = plan::build(&mut tx, id(&m["year_id"])?, &m).await?;
    let mut errors = vec![];
    let mut outgoing = vec![];
    for d in plan.deliveries {
        if d.form["excluded"] == true {
            continue;
        }
        let msg = plan::render(&m, &d.context, &m["attachments"]);
        if d.chat.is_some() {
            for err in items(&msg["errors"]) {
                let mut e = err.clone();
                e["form_id"] = d.form["form_id"].clone();
                e["user_day_id"] = d.assignment["user_day_id"].clone();
                e["recipient_name"] = d.form["name"].clone();
                errors.push(e);
            }
        }
        outgoing.push((d, msg));
    }
    if !errors.is_empty() || plan.summary["messages"] == 0 {
        tx.commit().await?;
        return ok(json!({
            "started": false,
            "mailing": m,
            "description": if errors.is_empty(){"No recipients"}else{"Invalid messages"},
            "errors": errors
        }));
    }
    for (d, msg) in outgoing {
        let label = if d.assignment.is_null() {
            None
        } else {
            Some(
                ["day_name", "position_name", "hall_name"]
                    .iter()
                    .filter_map(|k| d.assignment[k].as_str())
                    .collect::<Vec<_>>()
                    .join(" / "),
            )
        };
        query("
            INSERT INTO mailing_messages(mailing_id, application_form_id, user_day_id, user_id,
                recipient_name, telegram_username, assignment_label, chat_id, text, buttons, attachments,
                status) VALUES($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11,
                CASE WHEN $8::bigint IS NULL THEN 'skipped'::mailing_message_status_enum ELSE 'pending' END)
        ")
            .bind(mailing_id)
            .bind(id(&d.form["form_id"])?)
            .bind(id(&d.assignment["user_day_id"]).ok())
            .bind(id(&d.form["user_id"])?)
            .bind(text(&d.form["name"]))
            .bind(d.form["telegram_username"].as_str())
            .bind(label)
            .bind(d.chat)
            .bind(text(&msg["text"]))
            .bind(&msg["buttons"])
            .bind(&msg["attachments"])
            .execute(&mut *tx)
            .await?;
    }
    query(
        "
            UPDATE mailings
            SET status = 'queued', started_by_id = $2, queued_at = now(), updated_at = now()
            WHERE id = $1
        ",
    )
    .bind(mailing_id)
    .bind(user.id)
    .execute(&mut *tx)
    .await?;
    let row = load(&mut tx, mailing_id).await?;
    tx.commit().await?;
    ok(json!({"started": true, "mailing": row, "errors": [], "description": null}))
}

async fn cancel(State(app): State<App>, Path(mailing_id): Path<i32>) -> Result {
    let mut tx = app.db.begin().await?;
    changed(
        query(
            "
                UPDATE mailings
                SET status = 'cancelled', finished_at = now(), updated_at = now()
                WHERE id = $1 AND status IN ('queued', 'sending')
            ",
        )
        .bind(mailing_id)
        .execute(&mut *tx)
        .await?
        .rows_affected(),
    )?;
    query(
        "
            UPDATE mailing_messages
            SET status = 'cancelled', updated_at = now()
            WHERE mailing_id = $1 AND status = 'pending'
        ",
    )
    .bind(mailing_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    one(State(app), Path(mailing_id)).await
}

async fn resend(
    State(app): State<App>,
    Path(mailing_id): Path<i32>,
    Json(v): Json<Value>,
) -> Result {
    let ids: Vec<i32> = serde_json::from_value(v["message_ids"].clone()).map_err(|_| invalid())?;
    let mut tx = app.db.begin().await?;
    query_scalar::<_, i32>(
        "SELECT id FROM mailings WHERE id=$1 AND status IN ('sending','done') FOR UPDATE",
    )
    .bind(mailing_id)
    .fetch_one(&mut *tx)
    .await?;
    let count = query(
        "
            UPDATE mailing_messages
            SET status = 'pending', error = null, updated_at = now()
            WHERE mailing_id = $1 AND id = ANY($2) AND status IN ('failed', 'unknown')
        ",
    )
    .bind(mailing_id)
    .bind(ids)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if count > 0 {
        query(
            "
                UPDATE mailings
                SET status = 'queued', queued_at = now(), finished_at = null, updated_at = now()
                WHERE id = $1 AND status = 'done'
            ",
        )
        .bind(mailing_id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    one(State(app), Path(mailing_id)).await
}

#[derive(Deserialize)]
struct MessageFilter {
    status: Option<String>,
}

async fn messages(
    State(app): State<App>,
    Path(mailing_id): Path<i32>,
    Query(f): Query<MessageFilter>,
) -> Result {
    let rows: Vec<Value> = query_scalar("
        SELECT (to_jsonb(m)-'chat_id'-'id'-'application_form_id'-'telegram_message_id') || jsonb_build_object('message_id', id, 'form_id', application_form_id)
        FROM mailing_messages m
        WHERE mailing_id = $1 AND ($2::text IS NULL OR status::text = $2)
        ORDER BY id
    ")
        .bind(mailing_id)
        .bind(f.status)
        .fetch_all(&app.db)
        .await?;
    ok(json!({"messages": rows}))
}

async fn events(State(app): State<App>, Path(mailing_id): Path<i32>) -> Result<Response> {
    let _ = one(State(app.clone()), Path(mailing_id)).await?;
    let (tx, rx) =
        tokio::sync::mpsc::channel::<std::result::Result<Event, std::convert::Infallible>>(4);
    tokio::spawn(async move {
        let mut last = Value::Null;
        while !tx.is_closed() {
            let Ok(Json(m)) = one(State(app.clone()), Path(mailing_id)).await else {
                break;
            };
            let Ok(Json(mut snapshot)) = messages(
                State(app.clone()),
                Path(mailing_id),
                Query(MessageFilter { status: None }),
            )
            .await
            else {
                break;
            };
            let done = matches!(text(&m["status"]), "done" | "cancelled");
            snapshot["mailing"] = m;
            if snapshot != last {
                let event = Event::default()
                    .id(chrono::Utc::now().to_rfc3339())
                    .event("update")
                    .data(snapshot.to_string());
                if tx.send(Ok(event)).await.is_err() {
                    break;
                }
                last = snapshot;
            }
            if done {
                let _ = tx.send(Ok(Event::default().event("end").data("{}"))).await;
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
    Ok(Sse::new(ReceiverStream::new(rx))
        .keep_alive(KeepAlive::default())
        .into_response())
}
