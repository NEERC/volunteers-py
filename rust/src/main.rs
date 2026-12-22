#![forbid(unsafe_code)]
mod assignments;
mod auth;
mod calendar;
mod export;
mod mailing;
mod results;
mod telegram;
mod users;

use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, MatchedPath, Path, Request, State},
    http::StatusCode as Status,
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{delete, get, patch, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use socketioxide::{
    SocketIo,
    extract::{Data, SocketRef},
    handler::ConnectHandler,
};
use sqlx::{PgConnection, PgPool, query, query_scalar};
use std::{collections::BTreeMap, fmt::Write, sync::Mutex, time::Duration};

#[derive(Clone)]
struct App {
    db: PgPool,
    io: SocketIo,
    http: reqwest::Client,
    bot: reqwest::Client,
}

#[derive(Clone, Copy)]
struct User {
    id: i32,
    admin: bool,
}

type Result<T = Json<Value>> = std::result::Result<T, Error>;

#[derive(Debug)]
struct Error(Status, String);

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"detail": self.1}))).into_response()
    }
}

fn bad(msg: impl ToString) -> Error {
    Error(Status::BAD_REQUEST, msg.to_string())
}

fn invalid() -> Error {
    Error(Status::UNPROCESSABLE_ENTITY, "Invalid request".into())
}

fn denied() -> Error {
    Error(Status::FORBIDDEN, "Forbidden".into())
}

fn missing() -> Error {
    Error(Status::NOT_FOUND, "Not found".into())
}

fn internal(e: impl std::fmt::Display) -> Error {
    eprintln!("backend error: {e}");
    Error(
        Status::INTERNAL_SERVER_ERROR,
        "Internal server error".into(),
    )
}

impl From<sqlx::Error> for Error {
    fn from(e: sqlx::Error) -> Self {
        match e {
            sqlx::Error::RowNotFound => missing(),
            sqlx::Error::Database(ref d) if d.is_unique_violation() => {
                Error(Status::CONFLICT, "Already exists".into())
            }
            sqlx::Error::Database(ref d)
                if d.is_foreign_key_violation()
                    || d.code()
                        .is_some_and(|c| c.starts_with("22") || c == "23502") =>
            {
                invalid()
            }
            _ => internal(e),
        }
    }
}

fn env(key: &str) -> String {
    std::env::var(format!("VOLUNTEERS_{key}")).unwrap_or_default()
}

fn setting(key: &str, default: &str) -> String {
    let v = env(key);
    if v.is_empty() { default.to_owned() } else { v }
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn required(v: &Value) -> Result<&str> {
    v.as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(invalid)
}

fn id(v: &Value) -> Result<i32> {
    v.as_i64()
        .and_then(|i| i.try_into().ok())
        .ok_or_else(invalid)
}

fn items(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn pick(v: &Value, keys: &str) -> Value {
    Value::Object(
        keys.split_whitespace()
            .filter_map(|k| v.get(k).map(|x| (k.to_owned(), x.clone())))
            .collect(),
    )
}

fn ok(v: Value) -> Result {
    Ok(Json(v))
}

fn created(key: &str, n: i32) -> Result<(Status, Json<Value>)> {
    Ok((Status::CREATED, Json(json!({"success": true, (key):n}))))
}

fn changed(n: u64) -> Result<()> {
    if n == 0 { Err(missing()) } else { Ok(()) }
}

async fn authenticated(State(app): State<App>, mut req: Request, next: Next) -> Result<Response> {
    let header = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let user = auth::authenticate(&app, header).await?;
    req.extensions_mut().insert(user);
    Ok(next.run(req).await)
}

async fn admin(Extension(user): Extension<User>, req: Request, next: Next) -> Result<Response> {
    if !user.admin {
        return Err(denied());
    }
    Ok(next.run(req).await)
}

fn routes(app: App) -> Router {
    let management = calendar::admin_routes()
        .merge(assignments::admin_routes())
        .merge(users::admin_routes())
        .merge(results::routes())
        .merge(export::routes())
        .merge(mailing::routes())
        .route_layer(middleware::from_fn(admin));
    let private = calendar::routes()
        .merge(assignments::routes())
        .merge(users::routes())
        .nest("/admin", management)
        .route_layer(middleware::from_fn_with_state(app.clone(), authenticated));
    Router::new()
        .nest("/api/v1", auth::routes().merge(private))
        .route(
            "/api/v1/openapi.json",
            get(|| async {
                (
                    [("content-type", "application/json")],
                    include_str!("../openapi.json"),
                )
            }),
        )
        .route("/hc", get(|| async { Json("OK") }))
        .route("/metrics", get(metrics))
        .route("/metrics/", get(metrics))
        .route(
            "/static/Certificates.svg",
            get(|| async {
                (
                    [("content-type", "image/svg+xml")],
                    include_str!("../../volunteers/static/Certificates.svg"),
                )
            }),
        )
        .fallback(get(|| async {
            Html(include_str!("../../volunteers/auth.html"))
        }))
        .layer(middleware::from_fn(count))
        .with_state(app)
}

// Label by the matched route so user IDs and arbitrary paths cannot grow the series.
type Labels = (String, String, u16);
static REQUESTS: Mutex<BTreeMap<Labels, u64>> = Mutex::new(BTreeMap::new());

async fn count(req: Request, next: Next) -> Response {
    let path = req
        .extensions()
        .get::<MatchedPath>()
        .map_or("/{path}", MatchedPath::as_str)
        .to_owned();
    let method = match req.method().as_str() {
        m @ ("GET" | "HEAD" | "POST" | "PATCH" | "DELETE" | "OPTIONS") => m,
        _ => "OTHER",
    }
    .to_owned();
    let response = next.run(req).await;
    let labels = (path, method, response.status().as_u16());
    if let Ok(mut counters) = REQUESTS.lock() {
        *counters.entry(labels).or_default() += 1;
    }
    response
}

async fn metrics() -> String {
    let mut output = String::from("# TYPE http_requests_total counter\n");
    if let Ok(counters) = REQUESTS.lock() {
        for ((path, method, code), value) in counters.iter() {
            let _ = writeln!(
                output,
                r#"http_requests_total{{endpoint="{path}",method="{method}",status_code="{code}"}} {value}"#
            );
        }
    }
    output
}

#[derive(Deserialize)]
struct Room {
    day_id: i32,
}

impl App {
    async fn broadcast(&self, day: i32, event: &str, assignment: Option<i32>) {
        let payload = json!({
            "type": event,
            "day_id": day,
            "assignment": assignment.map(|n| json!({"user_day_id": n}))
        });
        if let Err(e) = self
            .io
            .to(format!("day_assignments_{day}"))
            .emit("assignment_updated", &payload)
            .await
        {
            eprintln!("socket: {e}")
        }
    }
}

#[tokio::main]
async fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    dotenvy::dotenv().ok();
    if env("JWT__SECRET").is_empty()
        || env("JWT__SECRET") == "BRINGYOUROWN"
        || setting("JWT__ALGORITHM", "HS256") != "HS256"
    {
        return Err("Set a JWT secret and use HS256".into());
    }
    let db =
        PgPool::connect(&env("DATABASE__URL").replacen("postgresql+asyncpg:", "postgresql:", 1))
            .await?;
    let (layer, io) = SocketIo::new_layer();
    let client = || {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
    };
    let mut bot = client();
    if !env("TELEGRAM__PROXY").is_empty() {
        bot = bot.proxy(reqwest::Proxy::all(env("TELEGRAM__PROXY"))?)
    }
    let app = App {
        db,
        io: io.clone(),
        http: client().build()?,
        bot: bot.build()?,
    };
    let state = app.clone();
    let verify_socket = move |Data(login): Data<Value>| {
        let state = state.clone();
        async move {
            auth::authenticate(&state, text(&login["token"]))
                .await
                .map(|_| ())
                .map_err(|_| "Unauthorized")
        }
    };
    let connect = |s: SocketRef| async move {
        s.on(
            "subscribe_day_assignments",
            |s: SocketRef, Data(r): Data<Room>| async move {
                s.join(format!("day_assignments_{}", r.day_id))
            },
        );
        s.on(
            "unsubscribe_day_assignments",
            |s: SocketRef, Data(r): Data<Room>| async move {
                s.leave(format!("day_assignments_{}", r.day_id))
            },
        );
    };
    io.ns("/", connect.with(verify_socket));
    if std::env::args().nth(1).as_deref() == Some("bot") {
        return telegram::poll(&app).await;
    }
    let addr = format!(
        "{}:{}",
        setting("SERVER__HOST", "127.0.0.1"),
        setting("SERVER__PORT", "8000")
    );
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    if setting("MAILING__WORKER_ENABLED", "true").eq_ignore_ascii_case("true") {
        tokio::spawn(telegram::worker(app.clone()));
    }
    eprintln!("volunteers-rs listening on {addr}");
    axum::serve(listener, routes(app).layer(layer))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod contract;
