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

fn base_config(password: bool) -> Arc<Config> {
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
        axisnow_hosts: Vec::new(),
        axisnow_nameserver: String::new(),
        axisnow_force: false,
        axisnow_store: std::path::PathBuf::new(),
        market_store: std::path::PathBuf::new(),
        axisnow_sni: None,
        cf_store: std::path::PathBuf::new(),
        endpoint_store: std::path::PathBuf::new(),
    })
}

fn app(password: bool) -> Router {
    router(AppState::new(base_config(password)).unwrap())
}

fn app_with_base_path(password: bool, base_path: &str) -> Router {
    let mut config = (*base_config(password)).clone();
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
    // 静态资源必须带版本戳：首页是 no-store，资源却缓存 300 秒，
    // 不加戳升级后就会出现「新 HTML + 旧 app.js」的错配。
    assert!(body.contains("assets/app.js?v="));
    assert!(body.contains("assets/app.css?v="));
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

fn axisnow_app(hosts: Vec<String>) -> Router {
    let mut config = (*base_config(false)).clone();
    config.axisnow_hosts = hosts;
    config.axisnow_nameserver = "223.5.5.5".into();
    router(AppState::new(Arc::new(config)).unwrap())
}

async fn fetch(router: Router, uri: &str) -> (StatusCode, String) {
    let response = router
        .oneshot(
            Request::builder()
                .uri(uri)
                .header(header::HOST, "sub.example.com:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    (status, text(response).await)
}

fn yaml_value(body: &str) -> serde_yaml::Value {
    serde_yaml::from_str(body).expect("Clash 输出必须是合法 YAML")
}

#[tokio::test]
async fn axisnow_source_adds_nodes_and_dns_block() {
    let (status, yaml) = fetch(
        axisnow_app(vec!["cf3w.alidns-2.com".into()]),
        "/id/sub?domain=worker.example.com&epd=no&ipSources=axisnow&target=clash",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let value = yaml_value(&yaml);
    let proxy = &value["proxies"][0];
    assert_eq!(proxy["server"].as_str(), Some("cf3w.alidns-2.com"));
    assert_eq!(proxy["port"].as_i64(), Some(443));
    assert!(
        proxy["name"]
            .as_str()
            .is_some_and(|n| n.contains("三网优选"))
    );
    let dns = &value["dns"];
    assert_eq!(dns["enable"].as_bool(), Some(true));
    assert_eq!(
        dns["proxy-server-nameserver"][0].as_str(),
        Some("223.5.5.5")
    );
    assert_eq!(
        dns["proxy-server-nameserver-policy"]["cf3w.alidns-2.com"].as_str(),
        Some("223.5.5.5")
    );
    // 只允许这三个键，写多了就会接管客户端的系统解析
    assert!(dns.as_mapping().is_some_and(|m| m.len() == 3));
}

#[tokio::test]
async fn axisnow_dns_block_is_optional_per_link_and_per_target() {
    let router = axisnow_app(vec!["cf3w.alidns-2.com".into()]);
    let (status, yaml) = fetch(
        router,
        "/id/sub?domain=worker.example.com&epd=no&ipSources=axisnow&target=clash&axisdns=off",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let value = yaml_value(&yaml);
    assert!(value["dns"].is_null(), "axisdns=off 仍下发了 dns 段");
    assert_eq!(
        value["proxies"][0]["server"].as_str(),
        Some("cf3w.alidns-2.com")
    );

    // providers 是给 proxy-provider 解析的裸节点列表，多一个顶层键会让整份配置失效
    let (status, yaml) = fetch(
        axisnow_app(vec!["cf3w.alidns-2.com".into()]),
        "/id/sub?domain=worker.example.com&epd=no&ipSources=axisnow&target=providers",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let value = yaml_value(&yaml);
    assert!(value["dns"].is_null());
    assert_eq!(
        value["proxies"][0]["server"].as_str(),
        Some("cf3w.alidns-2.com")
    );

    // base64 里没有 YAML 可写
    let (status, body) = fetch(
        axisnow_app(vec!["cf3w.alidns-2.com".into()]),
        "/id/sub?domain=worker.example.com&epd=no&ipSources=axisnow",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let decoded = String::from_utf8(STANDARD.decode(body.trim()).unwrap()).unwrap();
    assert_eq!(decoded.lines().count(), 1);
    assert!(decoded.contains("@cf3w.alidns-2.com:443?"));
    assert!(!decoded.contains("proxy-server-nameserver"));
}

#[tokio::test]
async fn axisnow_applies_to_template_output_too() {
    let (status, yaml) = fetch(
        axisnow_app(vec!["cf3w.alidns-2.com".into()]),
        "/id/sub?domain=worker.example.com&epd=no&ipSources=axisnow&target=clash&tpl=ACL4SSR_Online_Full",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let value = yaml_value(&yaml);
    assert_eq!(
        value["dns"]["proxy-server-nameserver-policy"]["cf3w.alidns-2.com"].as_str(),
        Some("223.5.5.5")
    );
}

/// 回归锁：不配调度域时，Clash 输出里不得出现任何 dns 痕迹，行为与 v0.8.10 一致。
#[tokio::test]
async fn axisnow_stays_inert_without_hosts() {
    let (status, yaml) = fetch(
        axisnow_app(Vec::new()),
        "/id/sub?domain=worker.example.com&epd=yes&domainSources=default&ipSources=axisnow&target=clash",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let value = yaml_value(&yaml);
    assert!(value["dns"].is_null());
    // 没配调度域时该来源不产出节点，优选域名节点照常输出
    let servers: Vec<&str> = value["proxies"]
        .as_sequence()
        .unwrap()
        .iter()
        .filter_map(|proxy| proxy["server"].as_str())
        .collect();
    assert!(!servers.iter().any(|server| server.contains("alidns")));
    assert!(servers.contains(&"cloudflare.182682.xyz"));

    // 配了调度域但没选这个来源，同样不得下发 dns 段
    let (status, yaml) = fetch(
        axisnow_app(vec!["cf3w.alidns-2.com".into()]),
        "/id/sub?domain=worker.example.com&epd=yes&domainSources=default&ipSources=unknown&target=clash",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(yaml_value(&yaml)["dns"].is_null());

    let (status, yaml) = fetch(
        app(false),
        "/id/sub?domain=worker.example.com&epd=yes&domainSources=default&ipSources=unknown&target=clash",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(yaml_value(&yaml)["dns"].is_null());
}

fn market_store(name: &str) -> std::path::PathBuf {
    let store =
        std::env::temp_dir().join(format!("cf-vps-sub-{}-{}.json", name, std::process::id()));
    let _ = std::fs::remove_file(&store);
    std::fs::write(
        &store,
        r#"{"providers":[{"uuid":"u1","tenant_name":"DeepEdge","domains":["deepedge-free.alidns-3.com"]}]}"#,
    )
    .unwrap();
    store
}

#[tokio::test]
async fn market_providers_get_their_own_select_group() {
    let store = market_store("group");
    let mut config = (*base_config(false)).clone();
    config.market_store = store.clone();
    config.axisnow_nameserver = "223.5.5.5".into();
    let app = router(AppState::new(Arc::new(config)).unwrap());

    // 没选 market 来源时不得出现该分组
    let (status, yaml) = fetch(
        app.clone(),
        "/id/sub?domain=worker.example.com&epd=no&ipSources=unknown&target=clash",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let value = yaml_value(&yaml);
    assert!(
        value["proxy-groups"]
            .as_sequence()
            .unwrap()
            .iter()
            .all(|group| group["name"].as_str() != Some("AxisNow提供商")),
        "未选来源却生成了分组"
    );

    let (status, yaml) = fetch(
        app.clone(),
        "/id/sub?domain=worker.example.com&epd=no&ipSources=market&target=clash",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let value = yaml_value(&yaml);
    let groups = value["proxy-groups"].as_sequence().unwrap();
    let provider = groups
        .iter()
        .find(|group| group["name"].as_str() == Some("AxisNow提供商"))
        .expect("缺少 AxisNow提供商 分组");
    assert_eq!(provider["type"].as_str(), Some("select"));
    let members: Vec<&str> = provider["proxies"]
        .as_sequence()
        .unwrap()
        .iter()
        .filter_map(serde_yaml::Value::as_str)
        .collect();
    assert_eq!(members.len(), 1, "分组应只含提供商节点: {members:?}");
    assert!(members[0].starts_with("AxisNow-DeepEdge"));
    // 提供商节点不再单独出现在 PROXY 里，而是整组被引用
    let proxy = groups
        .iter()
        .find(|group| group["name"].as_str() == Some("PROXY"))
        .unwrap();
    let proxy_members: Vec<&str> = proxy["proxies"]
        .as_sequence()
        .unwrap()
        .iter()
        .filter_map(serde_yaml::Value::as_str)
        .collect();
    assert!(proxy_members.contains(&"AxisNow提供商"));
    assert!(
        !proxy_members
            .iter()
            .any(|name| name.starts_with("AxisNow-DeepEdge")),
        "PROXY 里重复列了提供商节点: {proxy_members:?}"
    );
    // 提供商域名同样进入 dns 解析策略
    assert_eq!(
        value["dns"]["proxy-server-nameserver-policy"]["deepedge-free.alidns-3.com"].as_str(),
        Some("223.5.5.5")
    );

    let (status, loon) = fetch(
        app.clone(),
        "/id/sub?domain=worker.example.com&epd=no&ipSources=market&target=loon",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(loon.contains("AxisNow提供商 = select,"), "Loon 缺分组");
    assert!(
        loon.lines()
            .find(|line| line.starts_with("PROXY = select,"))
            .is_some_and(|line| line.contains("AxisNow提供商")),
        "Loon 的 PROXY 没引用该分组"
    );

    let (status, body) = fetch(
        app,
        "/id/sub?domain=worker.example.com&epd=no&ipSources=market&target=sing-box",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let box_value: Value = serde_json::from_str(&body).unwrap();
    let tags: Vec<&str> = box_value["outbounds"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["tag"].as_str())
        .collect();
    assert!(
        tags.contains(&"AxisNow提供商"),
        "sing-box 缺 selector: {tags:?}"
    );
    let _ = std::fs::remove_file(&store);
}

#[tokio::test]
async fn market_hosts_are_inert_until_forced_or_selected() {
    let store = market_store("inert");
    let mut config = (*base_config(false)).clone();
    config.market_store = store.clone();
    config.axisnow_nameserver = "223.5.5.5".into();
    let app = router(AppState::new(Arc::new(config)).unwrap());
    let (status, yaml) = fetch(
        app,
        "/id/sub?domain=worker.example.com&epd=no&ipSources=unknown&target=clash",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let value = yaml_value(&yaml);
    // 只剩占位失败节点，不混入提供商域名，也不下发 dns 段
    assert_eq!(value["proxies"][0]["server"].as_str(), Some("127.0.0.1"));
    assert!(value["dns"].is_null());

    let mut forced_config = (*base_config(false)).clone();
    forced_config.market_store = store.clone();
    forced_config.axisnow_nameserver = "223.5.5.5".into();
    forced_config.axisnow_force = true;
    let forced = router(AppState::new(Arc::new(forced_config)).unwrap());
    let (status, yaml) = fetch(
        forced,
        "/id/sub?domain=worker.example.com&epd=no&ipSources=unknown&target=clash",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        yaml_value(&yaml)["proxies"][0]["server"].as_str(),
        Some("deepedge-free.alidns-3.com")
    );
    let _ = std::fs::remove_file(&store);
}

#[tokio::test]
async fn axisnow_force_reaches_links_that_never_selected_it() {
    let mut config = (*base_config(false)).clone();
    config.axisnow_hosts = vec!["cf3w.alidns-3.com".into()];
    config.axisnow_nameserver = "223.5.5.5".into();
    config.axisnow_force = true;
    let (status, yaml) = fetch(
        router(AppState::new(Arc::new(config)).unwrap()),
        "/id/sub?domain=worker.example.com&epd=no&ipSources=unknown&target=clash",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let value = yaml_value(&yaml);
    assert_eq!(
        value["proxies"][0]["server"].as_str(),
        Some("cf3w.alidns-3.com")
    );
    assert_eq!(
        value["dns"]["proxy-server-nameserver-policy"]["cf3w.alidns-3.com"].as_str(),
        Some("223.5.5.5")
    );
}

#[tokio::test]
async fn axisnow_token_routes_are_guarded() {
    // require_admin 故意返回 404 而不是 401，避免暴露调试接口的存在
    for uri in ["/api/axisnow-token", "/api/axisnow-test"] {
        let mut request = Request::builder()
            .method("POST")
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from("token=x&csrf_token=wrong"))
            .unwrap();
        request.extensions_mut().insert(ConnectInfo(
            "127.0.0.1:12345".parse::<SocketAddr>().unwrap(),
        ));
        let response = app(true).oneshot(request).await.unwrap();
        assert_eq!(
            response.status(),
            StatusCode::NOT_FOUND,
            "{uri} 未登录却被接受"
        );
    }
}

/// 登录后取会话 cookie 与 CSRF 令牌，二者取值相同。
async fn login(app: &Router) -> (String, String) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .header(header::HOST, "sub.example.com:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let csrf = cookie(response.headers(), "cf_sub_csrf").unwrap();
    let body = text(response).await;
    let marker = "name=\"csrf_token\" value=\"";
    assert!(body.contains(marker), "登录页应当带 csrf 隐藏域: {body}");
    // 登录页资源同样要带版本戳，否则 __VERSION__ 没被替换时缓存失效会静默失灵
    assert!(
        body.contains("assets/login.js?v=") && body.contains("assets/login.css?v="),
        "登录页静态资源缺少版本戳"
    );

    let mut request = Request::builder()
        .method("POST")
        .uri("/mm-login")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::HOST, "sub.example.com:3000")
        .header(header::COOKIE, format!("cf_sub_csrf={csrf}"))
        .body(Body::from(format!("password=secret&csrf_token={csrf}")))
        .unwrap();
    request.extensions_mut().insert(ConnectInfo(
        "127.0.0.1:12345".parse::<SocketAddr>().unwrap(),
    ));
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    (cookie(response.headers(), "cf_sub_session").unwrap(), csrf)
}

async fn fetch_authed(app: &Router, uri: &str, session: &str) -> (StatusCode, String) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(uri)
                .header(header::HOST, "sub.example.com:3000")
                .header(header::COOKIE, format!("cf_sub_session={session}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    (status, text(response).await)
}

/// CSRF 校验同时比对表单值和 cf_sub_csrf cookie，两个都要带。
async fn post_form(
    app: &Router,
    uri: &str,
    session: &str,
    csrf: &str,
    body: String,
) -> (StatusCode, String) {
    let mut request = Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::HOST, "sub.example.com:3000")
        .header(
            header::COOKIE,
            format!("cf_sub_session={session}; cf_sub_csrf={csrf}"),
        )
        .body(Body::from(body))
        .unwrap();
    request.extensions_mut().insert(ConnectInfo(
        "127.0.0.1:12345".parse::<SocketAddr>().unwrap(),
    ));
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    (status, text(response).await)
}

#[tokio::test]
async fn axisnow_token_saves_masks_and_clears() {
    let store = std::env::temp_dir().join(format!(
        "cf-vps-sub-axisnow-route-{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&store);
    let mut config = (*base_config(true)).clone();
    config.axisnow_hosts = vec!["cf3w.alidns-3.com".into()];
    config.axisnow_nameserver = "223.5.5.5".into();
    config.axisnow_force = true;
    config.axisnow_store = store.clone();
    let app = router(AppState::new(Arc::new(config)).unwrap());
    let (session, csrf) = login(&app).await;

    let (status, body) = post_form(
        &app,
        "/api/axisnow-token",
        &session,
        &csrf,
        format!("token=super-secret-token-9f1c&csrf_token={csrf}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "保存失败: {body}");
    let saved: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(saved["ok"].as_bool(), Some(true));
    assert_eq!(saved["configured"].as_bool(), Some(true));
    // 只回显末 4 位
    assert_eq!(saved["tail"].as_str(), Some("9f1c"));
    assert!(!body.contains("super-secret-token"), "响应回显了完整密钥");

    assert!(
        std::fs::read_to_string(&store)
            .unwrap()
            .contains("super-secret-token")
    );

    let (status, body) = fetch_authed(&app, "/api/status", &session).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let value: Value = serde_json::from_str(&body).unwrap();
    let ax = &value["axisnow"];
    assert_eq!(ax["hosts"][0].as_str(), Some("cf3w.alidns-3.com"));
    assert_eq!(ax["force"].as_bool(), Some(true));
    assert_eq!(ax["token_configured"].as_bool(), Some(true));
    assert_eq!(ax["token_tail"].as_str(), Some("9f1c"));
    assert!(
        !body.contains("super-secret-token"),
        "状态接口泄露了完整密钥"
    );

    let (status, body) = post_form(
        &app,
        "/api/axisnow-token",
        &session,
        &csrf,
        format!("token=%20%20%20&csrf_token={csrf}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "清除失败: {body}");
    let cleared: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(cleared["configured"].as_bool(), Some(false));
    assert!(
        !store.exists(),
        "清除后密钥文件仍留在磁盘上: {}",
        store.display()
    );
}

#[tokio::test]
async fn provider_nodes_use_the_registered_endpoint_sni() {
    let store = market_store("sni");
    let mut config = (*base_config(false)).clone();
    config.market_store = store.clone();
    config.axisnow_hosts = vec!["cf3w.alidns-2.com".into()];
    config.axisnow_nameserver = "223.5.5.5".into();
    config.axisnow_sni = Some("cfaxn.example.com".into());
    let (status, yaml) = fetch(
        router(AppState::new(Arc::new(config)).unwrap()),
        "/id/sub?domain=worker.example.com&epd=no&ipSources=axisnow,market&target=clash",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let proxies = yaml_value(&yaml)["proxies"].as_sequence().unwrap().clone();
    let provider = proxies
        .iter()
        .find(|proxy| proxy["server"].as_str() == Some("deepedge-free.alidns-3.com"))
        .expect("缺少提供商节点");
    // 提供商边缘按域名选路，SNI 必须是注册过的端点域名
    assert_eq!(provider["servername"].as_str(), Some("cfaxn.example.com"));
    assert_eq!(provider["sni"].as_str(), Some("cfaxn.example.com"));
    // 自有调度域直连 Cloudflare 边缘，仍然用链接里写的源站域名
    let own = proxies
        .iter()
        .find(|proxy| proxy["server"].as_str() == Some("cf3w.alidns-2.com"))
        .expect("缺少自有调度域节点");
    assert_eq!(own["servername"].as_str(), Some("worker.example.com"));
    let _ = std::fs::remove_file(&store);
}

#[tokio::test]
async fn provider_sni_follows_the_link_domain_when_unset() {
    let store = market_store("nosni");
    let mut config = (*base_config(false)).clone();
    config.market_store = store.clone();
    config.axisnow_nameserver = "223.5.5.5".into();
    let (status, yaml) = fetch(
        router(AppState::new(Arc::new(config)).unwrap()),
        "/id/sub?domain=worker.example.com&epd=no&ipSources=market&target=clash",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let provider = yaml_value(&yaml)["proxies"]
        .as_sequence()
        .unwrap()
        .iter()
        .find(|proxy| proxy["server"].as_str() == Some("deepedge-free.alidns-3.com"))
        .expect("缺少提供商节点")
        .clone();
    assert_eq!(provider["servername"].as_str(), Some("worker.example.com"));
    let _ = std::fs::remove_file(&store);
}

#[tokio::test]
async fn endpoint_store_drives_provider_sni() {
    let store = market_store("epsni");
    let endpoint = std::env::temp_dir().join(format!(
        "cf-vps-sub-endpoint-{}-drive.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&endpoint);
    let mut config = (*base_config(true)).clone();
    config.market_store = store.clone();
    config.endpoint_store = endpoint.clone();
    config.axisnow_nameserver = "223.5.5.5".into();
    let app = router(AppState::new(Arc::new(config)).unwrap());
    let link = "/id/sub?domain=worker.example.com&epd=no&ipSources=market&target=clash";

    let provider_sni = |app: Router| async move {
        let (status, yaml) = fetch(app, link).await;
        assert_eq!(status, StatusCode::OK);
        yaml_value(&yaml)["proxies"]
            .as_sequence()
            .unwrap()
            .iter()
            .find(|proxy| proxy["server"].as_str() == Some("deepedge-free.alidns-3.com"))
            .and_then(|proxy| proxy["sni"].as_str())
            .map(ToString::to_string)
    };
    assert_eq!(
        provider_sni(app.clone()).await.as_deref(),
        Some("worker.example.com")
    );

    let (session, csrf) = login(&app).await;
    let (status, body) = post_form(
        &app,
        "/api/endpoint",
        &session,
        &csrf,
        format!("domain=CFaxn.Example.com&origin=worker.example.com&csrf_token={csrf}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "保存端点域名失败: {body}");
    // 小写化后落盘，提供商节点立刻改用端点域名，无需改环境变量
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["sni_in_use"],
        "cfaxn.example.com"
    );
    assert_eq!(
        provider_sni(app.clone()).await.as_deref(),
        Some("cfaxn.example.com")
    );
    assert!(
        std::fs::read_to_string(&endpoint)
            .unwrap()
            .contains("cfaxn.example.com")
    );

    let (status, body) = post_form(
        &app,
        "/api/endpoint",
        &session,
        &csrf,
        format!("domain=https://bad&origin=worker.example.com&csrf_token={csrf}"),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "非法端点域名被接受: {body}"
    );

    let (status, body) = fetch_authed(&app, "/api/endpoint-status?deep=0", &session).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let value: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(value["domain"], "cfaxn.example.com");
    assert_eq!(value["sni_in_use"], "cfaxn.example.com");
    // 不深挖时不发远端请求，也不该编造证书状态
    assert!(value["cert"].is_null());
    assert_eq!(value["cf_tokens"].as_array().map(Vec::len), Some(0));

    let _ = std::fs::remove_file(&store);
    let _ = std::fs::remove_file(&endpoint);
}

/// 体检接口会在服务器上真的发请求，未登录时连探测都不该被触发。
#[tokio::test]
async fn origin_check_needs_an_admin_session() {
    let app = app(true);
    let (session, csrf) = login(&app).await;
    // cookie 里放真 csrf、表单里放假 csrf，才对得上 require_csrf 的比对方式
    let (status, body) = post_form(
        &app,
        "/api/origin-check",
        &session,
        &csrf,
        "domain=example.com&path=%2F&csrf_token=bogus".to_string(),
    )
    .await;
    assert_ne!(status, StatusCode::OK, "表单 csrf 不匹配却通过了: {body}");

    let (status, body) = post_form(
        &app,
        "/api/origin-check",
        &session,
        &csrf,
        format!("domain=%E4%B8%8D%E6%98%AF%E4%B8%BB%E6%9C%BA%E5%90%8D&path=%2F&csrf_token={csrf}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "非法域名应回结论而不是崩: {body}");
    let value: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(value["checked"]["level"].as_str(), Some("dead"));
    assert!(
        value["checked"]["summary"]
            .as_str()
            .is_some_and(|text| text.contains("主机名")),
        "要把校验失败的原因说清楚: {body}"
    );
}

/// 自检要能替用户发现「勾了但等于没勾」，这里挑一条什么都没开的链接。
#[tokio::test]
async fn link_check_calls_out_a_link_that_can_never_work() {
    let mut config = (*base_config(true)).clone();
    config.endpoint_store = std::path::PathBuf::new();
    let app = router(AppState::new(Arc::new(config)).unwrap());
    let (session, csrf) = login(&app).await;
    let (status, body) = post_form(
        &app,
        "/api/link-check",
        &session,
        &csrf,
        "link=http%3A%2F%2Fsub.example.com%3A3000%2Fuser1%2Fsub%3Fdomain%3Da.example.com%26ipSources%3Dnone%26domainSources%3Dnone%26market%3Dno&csrf_token="
            .to_string()
            + &csrf,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "自检请求本身失败: {body}");
    let value: Value = serde_json::from_str(&body).unwrap();
    let findings = value["findings"].as_array().cloned().unwrap_or_default();
    assert!(!findings.is_empty(), "一条空链接至少要给结论: {body}");
    assert!(
        findings.iter().any(|item| {
            item["severity"].as_str() == Some("bad")
                && (item["text"].as_str().unwrap_or_default().contains("协议")
                    || item["text"].as_str().unwrap_or_default().contains("空的")
                    || item["text"]
                        .as_str()
                        .unwrap_or_default()
                        .contains("生成失败"))
        }),
        "要把「这条链接拿不到节点」判成硬问题: {body}"
    );
}

#[tokio::test]
async fn endpoint_routes_are_guarded() {
    // Form 提取器跑在 require_admin 之前，所以每条路由都得带上自己全部的必填字段，
    // 否则拿到的是 422（表单不合法）而不是 404（未登录）。
    for (uri, body) in [
        (
            "/api/endpoint",
            "domain=a.example.com&origin=b.example.com&csrf_token=wrong",
        ),
        (
            "/api/endpoint-setup",
            "csrf_token=wrong&uuid=00000000-0000-0000-0000-000000000000",
        ),
        (
            "/api/origin-check",
            "domain=a.example.com&path=%2Fv2ray&csrf_token=wrong",
        ),
        (
            "/api/link-check",
            "link=https%3A%2F%2Fx.example.com%2Fsub%3Fdomain%3Da.example.com&csrf_token=wrong",
        ),
        ("/api/market-verify", "csrf_token=wrong"),
        ("/api/cert-issue", "csrf_token=wrong"),
        ("/api/cf-token", "token=cfut_dummy&label=&csrf_token=wrong"),
        ("/api/cf-token-remove", "uuid=nope&csrf_token=wrong"),
    ] {
        let mut request = Request::builder()
            .method("POST")
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(body))
            .unwrap();
        request.extensions_mut().insert(ConnectInfo(
            "127.0.0.1:12345".parse::<SocketAddr>().unwrap(),
        ));
        let response = app(true).oneshot(request).await.unwrap();
        assert_eq!(
            response.status(),
            StatusCode::NOT_FOUND,
            "{uri} 未登录却被接受"
        );
    }
    let unauthorized = app(true)
        .oneshot(
            Request::builder()
                .uri("/api/endpoint-status")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), StatusCode::NOT_FOUND);
}
