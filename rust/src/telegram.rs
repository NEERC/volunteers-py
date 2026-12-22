use super::*;
use reqwest::multipart::{Form, Part};
use sqlx::Connection;

type Delivery<T> = std::result::Result<T, &'static str>;

const UNKNOWN: &str = "Delivery could not be confirmed";

fn request(app: &App, method: &str) -> Delivery<reqwest::RequestBuilder> {
    let token = env("TELEGRAM__TOKEN");
    if token.is_empty() || token == "BRINGYOUROWN" {
        return Err("Telegram token is missing");
    }
    let base = setting("TELEGRAM__API_SERVER", "https://api.telegram.org");
    Ok(app.bot.post(format!(
        "{}/bot{token}/{method}",
        base.trim_end_matches('/')
    )))
}

async fn call(req: reqwest::RequestBuilder) -> Delivery<Value> {
    let result: Value = req
        .send()
        .await
        .map_err(|_| UNKNOWN)?
        .json()
        .await
        .map_err(|_| UNKNOWN)?;
    if result["ok"] != true {
        return Err("Telegram rejected the request");
    }
    Ok(result["result"].clone())
}

pub async fn notify(app: &App, message: String) {
    if let Ok(chat) = env("NOTIFICATION__TG_CHAT_ID").parse::<i64>()
        && let Ok(req) = request(app, "sendMessage")
        && let Err(e) = call(req.json(&json!({"chat_id": chat, "text": message}))).await
    {
        eprintln!("Notification: {e}")
    }
}

pub async fn send(app: &App, chat: i64, msg: &Value) -> Delivery<i64> {
    let keyboard: Vec<_> = items(&msg["buttons"]).iter().map(|b| vec![b]).collect();
    let markup = json!({"inline_keyboard": keyboard}).to_string();
    let files = items(&msg["attachments"]);
    let mut body = Form::new().text("chat_id", chat.to_string());
    if !keyboard.is_empty() && files.len() < 2 {
        body = body.text("reply_markup", markup.clone())
    }
    let result = if files.is_empty() {
        call(
            request(app, "sendMessage")?.multipart(
                body.text("text", text(&msg["text"]).to_owned())
                    .text("parse_mode", "HTML"),
            ),
        )
        .await?
    } else {
        let mut media = vec![];
        for (i, file) in files.iter().enumerate() {
            let key = if files.len() == 1 {
                "document".to_owned()
            } else {
                format!("file{i}")
            };
            let bytes: Vec<u8> = query_scalar("SELECT data FROM mailing_attachments WHERE id=$1")
                .bind(id(&file["attachment_id"]).map_err(|_| "Invalid file")?)
                .fetch_one(&app.db)
                .await
                .map_err(|_| "Cannot read attachment")?;
            body = body.part(
                key.clone(),
                Part::bytes(bytes).file_name(text(&file["file_name"]).to_owned()),
            );
            let mut entry = json!({"type": "document", "media": format!("attach://{key}")});
            if i == 0 {
                entry["caption"] = msg["text"].clone();
                entry["parse_mode"] = json!("HTML")
            }
            media.push(entry);
        }
        if files.len() == 1 {
            call(
                request(app, "sendDocument")?.multipart(
                    body.text("caption", text(&msg["text"]).to_owned())
                        .text("parse_mode", "HTML"),
                ),
            )
            .await?
        } else {
            let group = call(
                request(app, "sendMediaGroup")?
                    .multipart(body.text("media", json!(media).to_string())),
            )
            .await?;
            if !keyboard.is_empty() {
                call(request(app, "editMessageReplyMarkup")?.form(&[
                    ("chat_id", chat.to_string()),
                    ("message_id", group[0]["message_id"].to_string()),
                    ("reply_markup", markup),
                ]))
                .await
                .map_err(|_| UNKNOWN)?;
            }
            group[0].clone()
        }
    };
    result["message_id"].as_i64().ok_or(UNKNOWN)
}

pub async fn worker(app: App) {
    loop {
        if let Err(e) = drain(&app).await {
            eprintln!("Mailing worker: {}", e.1)
        }
        tokio::time::sleep(Duration::from_secs_f64(
            env("MAILING__POLL_INTERVAL")
                .parse::<f64>()
                .unwrap_or(2.)
                .clamp(0.1, 300.),
        ))
        .await;
    }
}

async fn drain(app: &App) -> Result<()> {
    // This lock is session-scoped. Never return the connection to the pool.
    let mut db = app.db.acquire().await?.detach();
    let locked: bool = query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(0x6D61696C696E67_i64)
        .fetch_one(&mut db)
        .await?;
    if !locked {
        return Ok(());
    }
    query(
        "
            UPDATE mailing_messages
            SET status = 'unknown', error = $1, updated_at = clock_timestamp()
            WHERE status = 'sending'
        ",
    )
    .bind(UNKNOWN)
    .execute(&mut db)
    .await?;
    let rate = env("MAILING__MESSAGES_PER_SECOND")
        .parse::<f64>()
        .unwrap_or(20.)
        .clamp(0.1, 30.);
    loop {
        let mut tx = db.begin().await?;
        let next: Option<i32> = query_scalar(
            "
                SELECT id
                FROM mailings
                WHERE status IN ('queued', 'sending')
                ORDER BY queued_at, id
                LIMIT 1 FOR UPDATE
            ",
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some(mailing_id) = next else {
            tx.rollback().await?;
            db.close().await?;
            return Ok(());
        };
        query(
            "
                UPDATE mailings
                SET status = 'sending', started_at = coalesce(started_at, now()), updated_at = now()
                WHERE id = $1 AND status = 'queued'
            ",
        )
        .bind(mailing_id)
        .execute(&mut *tx)
        .await?;
        let task: Option<(i32, i64, Value)> = sqlx::query_as(
            "
                UPDATE mailing_messages m
                SET status = 'sending', updated_at = clock_timestamp()
                WHERE id = (SELECT id
                FROM mailing_messages
                WHERE mailing_id = $1 AND status = 'pending'
                ORDER BY id
                LIMIT 1)
                RETURNING id, chat_id, to_jsonb(m)
            ",
        )
        .bind(mailing_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((mid, chat, msg)) = task else {
            query(
                "
                    UPDATE mailings
                    SET status = 'done', finished_at = now(), updated_at = now()
                    WHERE id = $1
                ",
            )
            .bind(mailing_id)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            notify(app, format!("Mailing #{mailing_id} finished")).await;
            continue;
        };
        tx.commit().await?;
        let (status, error, telegram_id) = match send(app, chat, &msg).await {
            Ok(i) => ("sent", None, Some(i)),
            Err(UNKNOWN) => ("unknown", Some(UNKNOWN), None),
            Err(e) => ("failed", Some(e), None),
        };
        query("
            UPDATE mailing_messages
            SET status = $2::text::mailing_message_status_enum, error = $3, telegram_message_id = $4,
                sent_at = CASE WHEN $2 = 'sent' THEN now() END, updated_at = clock_timestamp()
            WHERE id = $1
        ")
            .bind(mid)
            .bind(status)
            .bind(error)
            .bind(telegram_id)
            .execute(&mut db)
            .await?;
        tokio::time::sleep(Duration::from_secs_f64(1. / rate)).await;
    }
}

pub async fn poll(app: &App) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut offset = 0;
    loop {
        let req = request(app, "getUpdates")?.json(&json!({"offset": offset, "timeout": 15}));
        match call(req).await {
            Ok(rows) => {
                for update in items(&rows) {
                    if let Some(i) = update["update_id"].as_i64() {
                        offset = i + 1;
                        eprintln!("Received Telegram update {i}")
                    }
                }
            }
            Err(e) => {
                eprintln!("Polling: {e}");
                tokio::time::sleep(Duration::from_secs(5)).await
            }
        }
    }
}
