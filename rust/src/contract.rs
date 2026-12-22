use super::*;
use axum::body::{Body, to_bytes};
use tower::ServiceExt;

fn router() -> Router {
    let (_, io) = SocketIo::new_layer();
    let http = reqwest::Client::new();
    routes(App {
        db: PgPool::connect_lazy("postgresql://localhost/volunteers").unwrap(),
        io,
        bot: http.clone(),
        http,
    })
}

async fn call(router: &Router, method: &str, path: &str) -> Response {
    let request = Request::builder()
        .uri(path)
        .method(method)
        .body(Body::empty())
        .unwrap();
    router.clone().oneshot(request).await.unwrap()
}

#[tokio::test]
async fn serves_client_schema() {
    let response = call(&router(), "GET", "/api/v1/openapi.json").await;
    assert_eq!(response.status(), Status::OK);
    assert_eq!(response.headers()["content-type"], "application/json");
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    assert_eq!(&bytes[..], include_bytes!("../openapi.json"));
}

#[tokio::test]
async fn documented_routes_reject_anonymous_requests_before_database_access() {
    let router = router();
    let spec: Value = serde_json::from_str(include_str!("../openapi.json")).unwrap();
    for (template, operations) in spec["paths"].as_object().unwrap() {
        let path = template
            .split('/')
            .map(|s| if s.starts_with('{') { "1" } else { s })
            .collect::<Vec<_>>()
            .join("/");
        for key in operations.as_object().unwrap().keys() {
            let method = key.to_ascii_uppercase();
            let expected = match (method.as_str(), template.as_str()) {
                ("GET", "/hc" | "/{path}" | "/api/v1/auth/keycloak/config") => Status::OK,
                (
                    "POST",
                    "/api/v1/auth/keycloak"
                    | "/api/v1/auth/legacy"
                    | "/api/v1/auth/register"
                    | "/api/v1/auth/refresh"
                    | "/api/v1/auth/telegram",
                ) => Status::UNSUPPORTED_MEDIA_TYPE,
                _ => Status::UNAUTHORIZED,
            };
            let response = call(&router, &method, &path).await;
            assert_eq!(response.status(), expected, "{method} {template}");
        }
    }
}
