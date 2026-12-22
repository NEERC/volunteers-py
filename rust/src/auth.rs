use super::*;
use hmac::{Hmac, Mac};
use jsonwebtoken::{DecodingKey, EncodingKey, Header, Validation, decode, encode};
use sha2::{Digest, Sha256};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/auth/keycloak/config", get(config))
        .route("/auth/keycloak", post(keycloak))
        .route("/auth/telegram", post(telegram))
        .route("/auth/legacy", post(legacy))
        .route("/auth/register", post(register))
        .route("/auth/refresh", post(refresh))
}

fn unauthorized() -> Error {
    Error(
        Status::UNAUTHORIZED,
        "Invalid or expired credentials".into(),
    )
}

fn issue(mut data: Value, kind: &str, ttl: i64) -> Result<String> {
    let now = chrono::Utc::now().timestamp();
    data["type"] = json!(kind);
    data["iat"] = json!(now);
    data["exp"] = json!(now + ttl);
    encode(
        &Header::default(),
        &data,
        &EncodingKey::from_secret(env("JWT__SECRET").as_bytes()),
    )
    .map_err(internal)
}

fn verify(token: &str, kind: &str) -> Result<Value> {
    let mut rules = Validation::default();
    rules.leeway = 0;
    let claims = decode::<Value>(
        token,
        &DecodingKey::from_secret(env("JWT__SECRET").as_bytes()),
        &rules,
    )
    .map_err(|_| unauthorized())?
    .claims;
    if claims["type"] != kind {
        return Err(unauthorized());
    }
    Ok(claims)
}

fn tokens(uid: i32) -> Result<Value> {
    let payload = json!({"user_id": uid, "role": "user"});
    let access = env("JWT__EXPIRATION").parse().unwrap_or(3600);
    let refresh = env("JWT__REFRESH_EXPIRATION").parse().unwrap_or(15552000);
    Ok(json!({
        "success": true,
        "token": issue(payload.clone(),"access",access)?,
        "refresh_token": issue(payload,"refresh",refresh)?,
        "expires_in": access,
        "refresh_expires_in": refresh
    }))
}

pub async fn authenticate(app: &App, header: &str) -> Result<User> {
    let claims = verify(
        header.strip_prefix("Bearer ").ok_or_else(unauthorized)?,
        "access",
    )?;
    let uid = id(&claims["user_id"])?;
    let admin = query_scalar("SELECT is_admin FROM users WHERE id=$1")
        .bind(uid)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(unauthorized)?;
    Ok(User { id: uid, admin })
}

async fn refresh(State(app): State<App>, Json(data): Json<Value>) -> Result {
    let uid = id(&verify(text(&data["refresh_token"]), "refresh")?["user_id"])?;
    let linked: bool = query_scalar(
        "
            SELECT EXISTS(SELECT
                FROM user_identities
                WHERE user_id = $1 AND provider = 'keycloak')
        ",
    )
    .bind(uid)
    .fetch_one(&app.db)
    .await?;
    if !linked {
        return Err(unauthorized());
    }
    ok(tokens(uid)?)
}

fn issuer() -> String {
    setting(
        "KEYCLOAK__ISSUER",
        "https://nerc.itmo.ru/teaching/auth/realms/master",
    )
}

async fn config() -> Result {
    let url = setting("KEYCLOAK__PUBLIC_ISSUER", &issuer());
    ok(json!({
        "authorization_endpoint": format!("{}/protocol/openid-connect/auth",url.trim_end_matches('/')),
        "client_id": env("KEYCLOAK__CLIENT_ID"),
        "scope": setting("KEYCLOAK__SCOPE","openid profile email")
    }))
}

async fn exchange(req: reqwest::RequestBuilder) -> Result<Value> {
    req.send()
        .await
        .map_err(|_| Error(Status::BAD_GATEWAY, "Keycloak is unavailable".into()))?
        .error_for_status()
        .map_err(|_| unauthorized())?
        .json()
        .await
        .map_err(|_| unauthorized())
}

async fn keycloak(State(app): State<App>, Json(data): Json<Value>) -> Result {
    let root = format!("{}/protocol/openid-connect", issuer().trim_end_matches('/'));
    let mut form = pick(&data, "code redirect_uri code_verifier");
    for field in ["code", "redirect_uri", "code_verifier"] {
        required(&form[field])?;
    }
    form["grant_type"] = json!("authorization_code");
    form["client_id"] = json!(env("KEYCLOAK__CLIENT_ID"));
    if !env("KEYCLOAK__CLIENT_SECRET").is_empty() {
        form["client_secret"] = json!(env("KEYCLOAK__CLIENT_SECRET"))
    }
    let token = exchange(app.http.post(format!("{root}/token")).form(&form)).await?;
    let info = exchange(
        app.http
            .get(format!("{root}/userinfo"))
            .bearer_auth(required(&token["access_token"])?),
    )
    .await?;
    let mut p = pending(&data)?;
    p["keycloak_profile"] = json!({
        "first_name": info["given_name"],
        "last_name": info["family_name"],
        "email": info["email"]
    });
    add(
        &mut p,
        json!({
            "provider": "keycloak",
            "subject": required(&info["sub"])?,
            "display_name": info["preferred_username"]
        }),
    );
    resolve(&app, p, None).await
}

pub fn telegram_identity(data: &Value) -> Result<Value> {
    let token = env("TELEGRAM__TOKEN");
    let age = chrono::Utc::now()
        .timestamp()
        .saturating_sub(data["telegram_auth_date"].as_i64().ok_or_else(invalid)?);
    if token.is_empty()
        || token == "BRINGYOUROWN"
        || !(0..env("TELEGRAM__EXPIRATION_TIME").parse().unwrap_or(3600)).contains(&age)
    {
        return Err(unauthorized());
    }
    let uid = data["telegram_id"].as_i64().ok_or_else(invalid)?;
    let first = required(&data["telegram_first_name"])?;
    let fields = [
        "auth_date",
        "first_name",
        "id",
        "last_name",
        "photo_url",
        "username",
    ];
    let mut lines = vec![];
    for name in fields {
        let value = &data[format!("telegram_{name}")];
        if value.is_null() {
            continue;
        }
        let raw = if value.is_i64() {
            value.to_string()
        } else {
            value.as_str().ok_or_else(invalid)?.to_owned()
        };
        if raw.contains(['\n', '\r']) {
            return Err(invalid());
        }
        lines.push(format!("{name}={raw}"));
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(&Sha256::digest(token)).map_err(internal)?;
    mac.update(lines.join("\n").as_bytes());
    mac.verify_slice(&hex::decode(text(&data["telegram_hash"])).map_err(|_| unauthorized())?)
        .map_err(|_| unauthorized())?;
    let display = data["telegram_username"]
        .as_str()
        .map(|n| format!("@{n}"))
        .unwrap_or_else(|| first.into());
    Ok(json!({"provider": "telegram", "subject": uid.to_string(), "display_name": display}))
}

async fn telegram(State(app): State<App>, Json(data): Json<Value>) -> Result {
    let mut p = pending(&data)?;
    p["telegram_username"] = data["telegram_username"].clone();
    add(&mut p, telegram_identity(&data)?);
    resolve(&app, p, None).await
}

async fn legacy(State(app): State<App>, Json(data): Json<Value>) -> Result {
    let email = required(&data["email"])?;
    let password = required(&data["password"])?.to_owned();
    let hash: String = query_scalar(
        "
            SELECT secret
            FROM user_identities
            WHERE provider = 'legacy' AND subject = $1 AND secret IS NOT NULL
        ",
    )
    .bind(email)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(denied)?;
    if !tokio::task::spawn_blocking(move || bcrypt::verify(password, &hash).unwrap_or(false))
        .await
        .map_err(internal)?
    {
        return Err(denied());
    }
    let mut p = pending(&data)?;
    add(
        &mut p,
        json!({"provider": "legacy", "subject": email, "display_name": email}),
    );
    resolve(&app, p, None).await
}

fn pending(data: &Value) -> Result<Value> {
    if data["pending_token"].is_null() {
        return Ok(json!({"identities": []}));
    }
    Ok(verify(text(&data["pending_token"]), "pending")?["pending"].clone())
}

fn add(p: &mut Value, identity: Value) {
    let ids = p["identities"]
        .as_array_mut()
        .expect("signed pending identities");
    ids.retain(|i| i["provider"] != identity["provider"]);
    ids.push(identity)
}

async fn register(State(app): State<App>, Json(data): Json<Value>) -> Result {
    resolve(&app, pending(&data)?, Some(data)).await
}

pub async fn link(db: &mut PgConnection, uid: i32, i: &Value) -> Result<()> {
    let provider = required(&i["provider"])?;
    let subject = required(&i["subject"])?;
    let conflict: bool = query_scalar(
        "
            SELECT EXISTS (SELECT
            FROM user_identities
            WHERE user_id = $1 AND provider::text = $2 AND provider <> 'legacy' AND subject <> $3)
        ",
    )
    .bind(uid)
    .bind(provider)
    .bind(subject)
    .fetch_one(&mut *db)
    .await?;
    if conflict {
        return Err(Error(Status::CONFLICT, "Provider already linked".into()));
    }
    let count = query(
        "
            INSERT INTO user_identities(user_id, provider, subject, display_name) VALUES($1,
                $2::text::identity_provider_enum, $3, $4) ON CONFLICT(provider, subject) DO UPDATE
            SET display_name = excluded.display_name, updated_at = now()
            WHERE user_identities.user_id = excluded.user_id
        ",
    )
    .bind(uid)
    .bind(provider)
    .bind(subject)
    .bind(i["display_name"].as_str())
    .execute(db)
    .await?
    .rows_affected();
    if count == 0 {
        return Err(Error(Status::CONFLICT, "Identity already linked".into()));
    }
    Ok(())
}

async fn resolve(app: &App, p: Value, registration: Option<Value>) -> Result {
    let ids = items(&p["identities"]);
    let kc = ids.iter().find(|i| i["provider"] == "keycloak");
    let display: Vec<_> = ids
        .iter()
        .map(|i| pick(i, "provider display_name"))
        .collect();
    let mut tx = app.db.begin().await?;
    let owners: Vec<i32> = query_scalar(
        "
            SELECT DISTINCT user_id
            FROM user_identities i
            JOIN jsonb_to_recordset($1) x(provider text,
                subject text) ON i.provider::text = x.provider AND i.subject = x.subject
        ",
    )
    .bind(&p["identities"])
    .fetch_all(&mut *tx)
    .await?;
    if owners.len() > 1 {
        return Err(Error(
            Status::CONFLICT,
            "Identities belong to different users".into(),
        ));
    }
    let uid = if let Some(form) = registration {
        let identity = kc.ok_or_else(denied)?;
        if !owners.is_empty() || ids.iter().any(|i| i["provider"] == "legacy") {
            return Err(Error(Status::CONFLICT, "User is already registered".into()));
        }
        let admins: Vec<String> =
            serde_json::from_str(&env("BOOTSTRAP__ADMINS")).unwrap_or_default();
        let admin = admins.iter().any(|n| identity["display_name"] == *n);
        for k in [
            "first_name_ru",
            "last_name_ru",
            "first_name_en",
            "last_name_en",
        ] {
            required(&form[k])?;
        }
        query_scalar("
            INSERT INTO users(first_name_ru, last_name_ru, first_name_en, last_name_en, patronymic_ru,
                phone, email, isu_id, gender, is_admin)
            SELECT first_name_ru, last_name_ru, first_name_en, last_name_en, patronymic_ru, phone, email,
                isu_id, gender, $2
            FROM jsonb_populate_record(null::users, $1)
            RETURNING id
        ")
            .bind(pick(&form, users::PROFILE))
            .bind(admin)
            .fetch_one(&mut *tx)
            .await?
    } else {
        let mut has_kc = kc.is_some();
        if let Some(uid) = owners.first() {
            has_kc |= query_scalar::<_, bool>(
                "
                    SELECT EXISTS(SELECT
                        FROM user_identities
                        WHERE user_id = $1 AND provider = 'keycloak')
                ",
            )
            .bind(uid)
            .fetch_one(&mut *tx)
            .await?;
        }
        if owners.is_empty() || !has_kc {
            let status = if has_kc {
                "registration_required"
            } else {
                "keycloak_required"
            };
            return ok(
                json!({"status":status,"user_found":!owners.is_empty(),"tokens":null,"identities":display,"prefill":p["keycloak_profile"],"pending_token":issue(json!({"pending":p}),"pending",1800)?}),
            );
        }
        owners[0]
    };
    query_scalar::<_, i32>("SELECT id FROM users WHERE id=$1 FOR UPDATE")
        .bind(uid)
        .fetch_one(&mut *tx)
        .await?;
    for i in ids {
        link(&mut tx, uid, i).await?;
        if i["provider"] == "telegram" {
            query("UPDATE users SET telegram_username=$2,updated_at=now() WHERE id=$1")
                .bind(uid)
                .bind(p["telegram_username"].as_str())
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    ok(json!({
        "status": "success",
        "user_found": true,
        "identities": display,
        "tokens": tokens(uid)?,
        "prefill": null,
        "pending_token": null
    }))
}
