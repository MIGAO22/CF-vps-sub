use axum::{
    Router,
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{Request, StatusCode, header},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use cf_vps_sub::{
    app::{AppState, router},
    config::Config,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tower::ServiceExt;

fn config(password: bool) -> Arc<Config> {
    Arc::new(Config {
        host: "127.0.0.1".parse().unwrap(),
        port: 3000,
        password_digest: password.then(|| Sha256::digest(b"secret").into()),
        session_secret: [7; 32],
        credentials_file: std::path::PathBuf::new(),
        public_domain: None,
        session_ttl: Duration::from_secs(3600),
        cookie_secure: false,
        require_auth_sub: false,
        obfuscate_subscription: true,
        template_modern: false,
        ruleset_inline: false,
        trust_proxy: false,
        allow_legacy_sources: true,
        base_path: String::new(),
        default_ip_sources: "vvhan,hostmonit,dynamic".into(),
        default_domain_sources: "default,community,official".into(),
        converter_url: "https://convert.example/sub?x=1&y=2".into(),
        vless_version: "20240405".into(),
        upstream_timeout: Duration::from_secs(2),
        max_response_bytes: 1024 * 1024,
        max_source_entries: 100,
        max_nodes: 100,
        vps789_cache_ttl: Duration::from_secs(600),
        login_delay_after: 10,
        max_login_attempts: 5,
        login_lockout: Duration::from_secs(300),
        dynamic_api: "https://example.com".into(),
        dynamic_token: String::new(),
        dynamic_secret: String::new(),
    })
}

fn app(password: bool) -> Router {
    router(AppState::new(config(password)).unwrap())
}

fn app_with_base_path(password: bool, base_path: &str) -> Router {
    let mut config = (*config(password)).clone();
    config.base_path = base_path.to_string();
    router(AppState::new(Arc::new(config)).unwrap())
}

async fn text(response: axum::response::Response) -> String {
    String::from_utf8(
        to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}

fn cookie(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find_map(|value| {
            let pair = value.split(';').next()?;
            let (key, value) = pair.split_once('=')?;
            (key == name).then(|| value.to_string())
        })
}

#[tokio::test]
async fn home_is_localized_and_has_security_headers() {
    let response = app(false)
        .oneshot(
            Request::builder()
                .uri("/")
                .header(header::HOST, "sub.example.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()["content-security-policy"],
        "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' https: data:; connect-src 'self'; font-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'"
    );
    let body = text(response).await;
    assert!(body.contains("assets/app.js"));
    assert!(body.contains("id=\"settingsPage\""));
    assert!(body.contains("id=\"ipSourceOptions\""));
    assert!(body.contains("id=\"switchObfuscate\""));
    assert!(body.contains("id=\"switchConverter\""));
    assert!(body.contains("id=\"switchTplModern\""));
    assert!(body.contains("name=\"template-modern\" content=\"false\""));
    assert!(body.contains("id=\"switchRsInline\""));
    assert!(body.contains("name=\"ruleset-inline\" content=\"false\""));
    assert!(!body.contains("__RULESET_MODE__"));
    assert_eq!(
        body.matches("<option value=\"ACL4SSR").count(),
        40,
        "两套下拉各 20 个模板选项"
    );
    assert!(!body.contains("__CLASH_TEMPLATE_OPTIONS__"));
    assert!(!body.contains("__LOON_TEMPLATE_OPTIONS__"));
    assert!(body.contains("name=\"template-modern\" content=\"false\""));
    assert!(!body.contains("__TEMPLATE_MODERN__"));
    assert!(!body.contains("__TEMPLATE_FORMAT__"));
    assert!(!body.contains("switchNative"));
    assert!(body.contains("https://convert.example/sub?x=1&amp;y=2"));
    assert!(!body.contains("onclick="));
    assert!(!body.contains("__AUTH_CONTROLS__"));
}

#[tokio::test]
async fn configured_base_path_prefixes_all_routes() {
    let app = app_with_base_path(false, "/cf");
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/cf")
                .header(header::HOST, "sub.example.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers()[header::LOCATION], "/cf/");

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/cf/")
                .header(header::HOST, "sub.example.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = text(response).await;
    assert!(body.contains("meta name=\"base-path\" content=\"/cf\""));
    assert!(body.contains("assets/app.js"));

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/cf/assets/app.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/cf/id/sub?domain=worker.example.com&epd=yes&domainSources=default&ipSources=unknown")
                .header(header::HOST, "sub.example.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn subscription_requires_domain_and_generates_preferred_domain_nodes() {
    let response = app(false)
        .oneshot(
            Request::builder()
                .uri("/id/sub")
                .header(header::HOST, "sub.example.com:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    let response = app(false)
        .oneshot(
            Request::builder()
                .uri("/id/sub?domain=worker.example.com&epd=yes&domainSources=default&ipSources=unknown")
                .header(header::HOST, "sub.example.com:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "no-store, no-cache, must-revalidate, max-age=0"
    );
    let decoded = String::from_utf8(STANDARD.decode(text(response).await.trim()).unwrap()).unwrap();
    assert_eq!(decoded.lines().count(), 7);
    assert!(decoded.contains("@cloudflare.182682.xyz:443?"));
    assert!(decoded.contains("host=worker.example.com"));
}

#[tokio::test]
async fn obfuscated_subscription_matches_plain_query() {
    let plain = "domain=worker.example.com&epd=yes&domainSources=default&ipSources=unknown";
    let token = URL_SAFE_NO_PAD.encode(plain);
    let response = app(false)
        .oneshot(
            Request::builder()
                .uri(format!("/id/sub?s={token}"))
                .header(header::HOST, "sub.example.com:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let decoded = String::from_utf8(STANDARD.decode(text(response).await.trim()).unwrap()).unwrap();
    assert_eq!(decoded.lines().count(), 7);
    assert!(decoded.contains("host=worker.example.com"));

    let broken = app(false)
        .oneshot(
            Request::builder()
                .uri("/id/sub?s=%21%21not-base64%21%21")
                .header(header::HOST, "sub.example.com:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(broken.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn clash_subscription_is_valid_yaml() {
    let response = app(false)
        .oneshot(
            Request::builder()
                .uri("/id/sub?domain=worker.example.com&epd=yes&domainSources=default&ipSources=unknown&target=clash")
                .header(header::HOST, "sub.example.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let value: Value = serde_yaml::from_str(&text(response).await).unwrap();
    assert_eq!(value["proxies"][0]["type"], "vless");
    assert_eq!(value["proxies"][0]["server"], "cloudflare.182682.xyz");
}

#[tokio::test]
async fn loon_subscription_has_groups_and_final_rule() {
    let response = app(false)
        .oneshot(
            Request::builder()
                .uri("/id/sub?domain=worker.example.com&epd=yes&domainSources=default&ipSources=unknown&target=loon")
                .header(header::HOST, "sub.example.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = text(response).await;
    assert!(body.contains("[Proxy]"));
    assert!(body.contains("PROXY = select,自动选择,故障转移,负载均衡,"));
    assert!(body.contains("algorithm=round-robin"));
    assert!(body.ends_with("FINAL,PROXY\n"));
}

#[tokio::test]
async fn singbox_subscription_rejects_xhttp_and_accepts_websocket() {
    let rejected = app(false)
        .oneshot(
            Request::builder()
                .uri("/id/sub?domain=worker.example.com&epd=yes&domainSources=default&ipSources=unknown&target=sing-box&ex=yes")
                .header(header::HOST, "sub.example.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);

    let response = app(false)
        .oneshot(
            Request::builder()
                .uri("/id/sub?domain=worker.example.com&epd=yes&domainSources=default&ipSources=unknown&target=sing-box&ex=no&ws=yes")
                .header(header::HOST, "sub.example.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = text(response).await;
    let value: Value = serde_json::from_str(&body).unwrap();
    let outbounds = value["outbounds"].as_array().unwrap();
    assert_eq!(outbounds[0]["type"], "selector");
    assert_eq!(outbounds[1]["type"], "urltest");
    assert_eq!(value["route"]["final"], "PROXY");
}

#[tokio::test]
async fn login_uses_matching_csrf_cookie_and_signed_session() {
    let app = app(true);
    let response = app
        .clone()
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let csrf_cookie = cookie(response.headers(), "cf_sub_csrf").unwrap();
    let body = text(response).await;
    let marker = "name=\"csrf_token\" value=\"";
    let start = body.find(marker).unwrap() + marker.len();
    let csrf = &body[start..body[start..].find('"').unwrap() + start];
    assert_eq!(csrf, csrf_cookie);

    let mut request = Request::builder()
        .method("POST")
        .uri("/mm-login")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::COOKIE, format!("cf_sub_csrf={csrf}"))
        .body(Body::from(format!("password=secret&csrf_token={csrf}")))
        .unwrap();
    request.extensions_mut().insert(ConnectInfo(
        "127.0.0.1:12345".parse::<SocketAddr>().unwrap(),
    ));
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let session = cookie(response.headers(), "cf_sub_session").unwrap();

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/status")
                .header(header::COOKIE, format!("cf_sub_session={session}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let status: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap())
            .unwrap();
    assert_eq!(status["version"], env!("CARGO_PKG_VERSION"));

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/test-vps789")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(header::COOKIE, format!("cf_sub_session={session}"))
                .body(Body::from("csrf_token=wrong"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/test-vps789")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn web_password_change_invalidates_old_sessions() {
    let app = app(true);
    let response = app
        .clone()
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let body = text(response).await;
    let marker = "name=\"csrf_token\" value=\"";
    let start = body.find(marker).unwrap() + marker.len();
    let form_csrf = &body[start..body[start..].find('"').unwrap() + start];

    let mut request = Request::builder()
        .method("POST")
        .uri("/mm-login")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::COOKIE, format!("cf_sub_csrf={form_csrf}"))
        .body(Body::from(format!(
            "password=secret&csrf_token={form_csrf}"
        )))
        .unwrap();
    request.extensions_mut().insert(ConnectInfo(
        "127.0.0.1:12345".parse::<SocketAddr>().unwrap(),
    ));
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let session = cookie(response.headers(), "cf_sub_session").unwrap();
    let csrf = cookie(response.headers(), "cf_sub_csrf").unwrap();

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/password")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(
                    header::COOKIE,
                    format!("cf_sub_session={session}; cf_sub_csrf={csrf}"),
                )
                .body(Body::from(format!(
                    "new_password=new-secret&csrf_token={csrf}"
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/status")
                .header(header::COOKIE, format!("cf_sub_session={session}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn login_rejects_missing_csrf() {
    let mut request = Request::builder()
        .method("POST")
        .uri("/mm-login")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from("password=secret&csrf_token=wrong"))
        .unwrap();
    request.extensions_mut().insert(ConnectInfo(
        "127.0.0.1:12345".parse::<SocketAddr>().unwrap(),
    ));
    let response = app(true).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}
