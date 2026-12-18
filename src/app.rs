use crate::update::UpdateChecker;
use crate::{
    audit,
    auth::{Auth, CSRF_COOKIE, LoginGate, append_set_cookie, cookie_value},
    axisnow, cloudflare,
    config::Config,
    endpoint::{self, Endpoint},
    error::{AppError, AppResult},
    fetch::{Fetcher, decode_text},
    market,
    options::{Options, Target, expand_obfuscated_query},
    origin,
    rulesets::{self, RuleSets},
    sources::{Sources, parse_address_text},
    subscription, templates, web,
};
use axum::{
    Router,
    body::Body,
    extract::{ConnectInfo, DefaultBodyLimit, Form, Path, Request, State},
    http::{HeaderMap, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value as JsonValue, json};
use std::{collections::HashMap, net::SocketAddr, sync::Arc, time::Duration};
use tower::limit::ConcurrencyLimitLayer;
use tower_http::timeout::TimeoutLayer;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub fetcher: Fetcher,
    pub sources: Sources,
    pub auth: Auth,
    pub update_checker: UpdateChecker,
    pub rulesets: RuleSets,
    pub axisnow: axisnow::TokenStore,
    pub market: market::MarketStore,
    pub market_cache: Arc<market::MarketCache>,
    pub ping: Arc<market::PingCache>,
    pub edge: Arc<market::EdgeCache>,
    pub cf: cloudflare::CfStore,
    pub endpoint: endpoint::EndpointStore,
}

impl AppState {
    pub fn new(config: Arc<Config>) -> anyhow::Result<Self> {
        let fetcher = Fetcher::new(config.upstream_timeout, config.max_response_bytes)?;
        let auth = Auth::new(config.clone())?;
        let update_checker = UpdateChecker::new(fetcher.clone());
        let rulesets = RuleSets::new(fetcher.clone());
        let axisnow = axisnow::TokenStore::new(config.axisnow_store.clone());
        let market = market::MarketStore::new(config.market_store.clone());
        let cf = cloudflare::CfStore::new(config.cf_store.clone());
        let endpoint = endpoint::EndpointStore::new(config.endpoint_store.clone());
        let sources = Sources::new(config.clone(), fetcher.clone(), market.clone());
        Ok(Self {
            sources,
            auth,
            update_checker,
            rulesets,
            config,
            fetcher,
            axisnow,
            market,
            cf,
            endpoint,
            market_cache: Arc::new(market::MarketCache::default()),
            ping: Arc::new(market::PingCache::default()),
            edge: Arc::new(market::EdgeCache::default()),
        })
    }

    /// 提供商节点该用的 SNI：环境变量优先，其次页面上保存的端点域名。
    fn provider_sni(&self) -> Option<String> {
        self.endpoint.sni(self.config.axisnow_sni.as_deref())
    }
}

pub fn router(state: AppState) -> Router {
    let base_path = state.config.base_path.clone();
    let inner = Router::new()
        .route("/", get(home))
        .route("/health", get(health))
        .route("/mm-login", get(login_form).post(login))
        .route("/mm-logout", post(logout))
        .route("/api/status", get(status))
        .route("/api/update", get(check_update))
        .route("/api/password", post(change_password))
        .route("/api/axisnow-token", post(save_axisnow_token))
        .route("/api/axisnow-test", post(test_axisnow_token))
        .route("/api/market", get(market_list))
        .route("/api/market-verify", post(market_verify))
        .route("/api/market-subscribe", post(market_subscribe))
        .route("/api/market-remove", post(market_remove))
        .route("/api/cf-token", post(save_cf_token))
        .route("/api/cf-token-remove", post(remove_cf_token))
        .route("/api/endpoint", post(save_endpoint))
        .route("/api/endpoint-status", get(endpoint_status))
        .route("/api/origin-check", post(origin_check))
        .route("/api/link-check", post(link_check))
        .route("/api/endpoint-setup", post(endpoint_setup))
        .route("/api/cert-issue", post(cert_issue))
        .route("/test-optimize-api", post(test_optimize_api))
        .route("/test-vps789", post(test_vps789))
        .route("/test-bestproxy", post(test_bestproxy))
        .route(
            "/assets/app.css",
            get(|| async {
                web::static_response(
                    include_str!("../assets/app.css"),
                    "text/css; charset=utf-8",
                    "public, max-age=300",
                )
            }),
        )
        .route(
            "/assets/app.js",
            get(|| async {
                web::static_response(
                    include_str!("../assets/app.js"),
                    "application/javascript; charset=utf-8",
                    "public, max-age=300",
                )
            }),
        )
        .route(
            "/assets/login.css",
            get(|| async {
                web::static_response(
                    include_str!("../assets/login.css"),
                    "text/css; charset=utf-8",
                    "public, max-age=300",
                )
            }),
        )
        .route(
            "/assets/login.js",
            get(|| async {
                web::static_response(
                    include_str!("../assets/login.js"),
                    "application/javascript; charset=utf-8",
                    "public, max-age=300",
                )
            }),
        )
        .route(
            "/assets/qrcode.min.js",
            get(|| async { web::qrcode_asset() }),
        )
        .route("/{id}/sub", get(subscription))
        .fallback(not_found);
    let app = if base_path.is_empty() {
        inner
    } else {
        let redirect_path = Arc::new(format!("{base_path}/"));
        let base_for_check = Arc::new(base_path.clone());
        Router::new()
            .nest(&format!("{base_path}/"), inner)
            .fallback(not_found)
            .layer(middleware::from_fn(move |request: Request, next: Next| {
                let base_for_check = base_for_check.clone();
                let redirect_path = redirect_path.clone();
                async move {
                    if request.uri().path() == base_for_check.as_str() {
                        return web::redirect(&redirect_path);
                    }
                    next.run(request).await
                }
            }))
    };
    app.layer(DefaultBodyLimit::max(64 * 1024))
        .layer(ConcurrencyLimitLayer::new(16))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(45),
        ))
        .layer(middleware::from_fn(web::security_headers))
        .with_state(state)
}

async fn home(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let password_enabled = state.auth.password_enabled();
    if password_enabled && !state.auth.is_authed(&headers) {
        return login_form(State(state), headers).await;
    }
    let mut csrf = String::new();
    let mut csrf_cookie = None;
    if password_enabled {
        if let Some(existing) = state.auth.csrf_token(&headers) {
            csrf = existing;
        } else {
            csrf = state.auth.fresh_csrf_token();
            csrf_cookie = Some(state.auth.csrf_cookie_for(&csrf));
        }
    }
    let mut response = web::html_response(
        web::home_page(&state.config, password_enabled, &csrf),
        StatusCode::OK,
    );
    if let Some(cookie) = csrf_cookie {
        let _ = append_set_cookie(response.headers_mut(), cookie);
    }
    response
}

async fn login_form(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !state.auth.password_enabled() {
        return AppError::not_found("登录未启用").into_response();
    }
    if state.auth.is_authed(&headers) {
        return web::redirect(&state.config.root_path());
    }
    let (csrf, set_cookie) = match state.auth.csrf_token(&headers) {
        Some(token) => (token, None),
        None => {
            let token = state.auth.fresh_csrf_token();
            let cookie = state.auth.csrf_cookie_for(&token);
            (token, Some(cookie))
        }
    };
    let mut response = web::html_response(web::login_page(&csrf, ""), StatusCode::OK);
    if let Some(cookie) = set_cookie {
        let _ = append_set_cookie(response.headers_mut(), cookie);
    }
    response
}

#[derive(Debug, Deserialize)]
struct LoginForm {
    password: String,
    csrf_token: String,
}

async fn login(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(form): Form<LoginForm>,
) -> Response {
    if !state.auth.password_enabled() {
        return AppError::not_found("登录未启用").into_response();
    }
    if form.password.len() > 1024 {
        return AppError::bad_request("密码过长").into_response();
    }
    let ip = client_ip(&state.config, &headers, peer);
    if !state
        .auth
        .verify_csrf(&form.csrf_token, cookie_value(&headers, CSRF_COOKIE))
    {
        return web::html_response(
            web::login_page(&form.csrf_token, "请求校验失败，请刷新页面后重试"),
            StatusCode::FORBIDDEN,
        );
    }
    if let Err(LoginGate::Locked(retry)) = state.auth.begin_login(&ip).await {
        return web::html_response(
            web::login_page(
                &form.csrf_token,
                &format!("尝试次数过多，请在 {retry} 秒后重试"),
            ),
            StatusCode::TOO_MANY_REQUESTS,
        );
    }
    if !state.auth.verify_password(&form.password) {
        return web::html_response(
            web::login_page(&form.csrf_token, "密码错误，请重试"),
            StatusCode::UNAUTHORIZED,
        );
    }
    state.auth.record_login_success(&ip);
    let mut response = web::redirect(&state.config.root_path());
    let _ = append_set_cookie(response.headers_mut(), state.auth.session_cookie());
    let _ = append_set_cookie(response.headers_mut(), state.auth.csrf_cookie());
    response
}

#[derive(Debug, Deserialize)]
struct CsrfForm {
    csrf_token: String,
}

async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<CsrfForm>,
) -> Response {
    if !state.auth.password_enabled() {
        return AppError::not_found("登录未启用").into_response();
    }
    if !state
        .auth
        .verify_csrf(&form.csrf_token, cookie_value(&headers, CSRF_COOKIE))
    {
        return AppError::forbidden("请求校验失败").into_response();
    }
    let mut response = web::redirect(&state.config.root_path());
    let _ = append_set_cookie(response.headers_mut(), state.auth.cleared_session_cookie());
    let _ = append_set_cookie(response.headers_mut(), state.auth.cleared_csrf_cookie());
    response
}

async fn subscription(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    headers: HeaderMap,
) -> AppResult<Response> {
    if state.config.require_auth_sub && !state.auth.is_authed(&headers) {
        return Err(AppError::unauthorized());
    }
    let worker_domain = request_domain(&headers)?;
    let query = expand_obfuscated_query(uri.query().unwrap_or_default())?;
    let user = id.clone();
    let options = Options::parse_with_market(
        &query,
        worker_domain,
        id,
        &state.config,
        &state.market.hosts(),
    )?;
    if let Some(template) = options.template.clone() {
        let modern = options
            .template_modern
            .unwrap_or(state.config.template_modern);
        let root = template_root(&headers, &state.config, &user, &query)?;
        // 旧格式要把节点内联进配置，必须先取到节点；新格式由客户端自己拉 provider
        let mut nodes = if modern {
            Vec::new()
        } else {
            let sources = state.sources.load(&options).await;
            subscription::generate(&options, &sources, state.config.max_nodes).nodes
        };
        apply_provider_sni(&mut nodes, state.provider_sni().as_deref());
        // 旧格式默认不引用远程规则集；显式开启后由 VPS 抓下来内联，客户端一次请求就拿整体
        let inline_rules = if modern || matches!(options.target, Target::Loon) {
            Vec::new()
        } else if options
            .ruleset_inline
            .unwrap_or(state.config.ruleset_inline)
        {
            let refs = templates::ruleset_refs(&template)?;
            let expanded = state.rulesets.inline(&refs).await;
            rulesets::cap_rules(expanded, rulesets::MAX_INLINE_RULES).0
        } else {
            Vec::new()
        };
        let (body, content_type) = if matches!(options.target, Target::Loon) {
            (
                templates::render_loon(&template, &root, &nodes, modern)?,
                "text/plain; charset=utf-8",
            )
        } else {
            let sep = if root.contains('?') { '&' } else { '?' };
            let provider_url = format!("{root}{sep}target=providers");
            let yaml =
                templates::render_clash(&template, &provider_url, &nodes, modern, &inline_rules)?;
            (
                with_axisnow_dns(yaml, &options, !matches!(options.target, Target::Providers)),
                "text/yaml; charset=utf-8",
            )
        };
        return Ok(subscription_response(body, content_type));
    }
    let sources = state.sources.load(&options).await;
    let mut generated = subscription::generate(&options, &sources, state.config.max_nodes);
    apply_provider_sni(&mut generated.nodes, state.provider_sni().as_deref());
    if generated.truncated {
        tracing::warn!(
            nodes = generated.nodes.len(),
            "订阅节点已达到配置上限并截断"
        );
    }
    let (body, content_type) = subscription::render(&generated.nodes, options.target)?;
    let body = with_axisnow_dns(body, &options, matches!(options.target, Target::Clash));
    Ok(subscription_response(body, content_type))
}

/// 提供商线路经 AxisNow 边缘回源，边缘按域名选路，所以 SNI/Host 必须是租户在
/// AxisNow 注册并验证过的端点域名；源站域名只有 Cloudflare 认识，交给自己的调度域用。
fn apply_provider_sni(nodes: &mut [subscription::Node], sni: Option<&str>) {
    let Some(sni) = sni else { return };
    for node in nodes {
        if market::is_provider_node(&node.name) {
            node.domain = sni.to_string();
        }
    }
}

/// dns 段只对完整的 mihomo 配置有意义：`target=providers` 返回的是给 proxy-provider
/// 解析的裸节点列表，多一个顶层键会让客户端整份配置失效。
fn with_axisnow_dns(yaml: String, options: &Options, is_mihomo_config: bool) -> String {
    if !is_mihomo_config {
        return yaml;
    }
    axisnow::append_dns(yaml, options.axis_dns.as_ref())
}

fn subscription_response(body: String, content_type: &'static str) -> Response {
    let mut response = (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, content_type),
            (
                header::CACHE_CONTROL,
                "no-store, no-cache, must-revalidate, max-age=0",
            ),
        ],
        body,
    )
        .into_response();
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        header::HeaderValue::from_static("inline"),
    );
    response
}

/// 模板里的 provider 必须指回本服务的节点接口，所以要从当前请求还原出绝对地址。
fn template_root(
    headers: &HeaderMap,
    config: &Config,
    user: &str,
    query: &str,
) -> AppResult<String> {
    request_domain(headers)?;
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| AppError::bad_request("缺少 Host 请求头"))?;
    let plain = query
        .split('&')
        .filter(|pair| {
            !pair.is_empty()
                && !pair
                    .split('=')
                    .next()
                    .is_some_and(|key| key == "tpl" || key == "target")
        })
        .collect::<Vec<_>>()
        .join("&");
    Ok(sub_url(host, &config.base_path, user, &plain))
}

/// 拆成纯函数：base_path 为空时少一个斜杠就会让所有 provider 失效。
fn sub_url(host: &str, base_path: &str, user: &str, plain: &str) -> String {
    let mark = if plain.is_empty() { "" } else { "?" };
    format!("http://{host}{base_path}/{user}/sub{mark}{plain}")
}

async fn health() -> Response {
    web::json_response(json!({ "status": "ok", "version": env!("CARGO_PKG_VERSION") }))
}

async fn status(State(state): State<AppState>, headers: HeaderMap) -> AppResult<Response> {
    require_admin(&state, &headers)?;
    let cache = state.sources.vps789_status().await;
    Ok(web::json_response(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "vps789": cache,
        "limits": {
            "max_source_entries": state.config.max_source_entries,
            "max_nodes": state.config.max_nodes,
            "max_response_bytes": state.config.max_response_bytes,
        },
        "auth": {
            "password_enabled": state.auth.password_enabled(),
            "subscription_requires_auth": state.config.require_auth_sub,
        },
        "axisnow": {
            "hosts": state.config.axisnow_hosts,
            "nameserver": state.config.axisnow_nameserver,
            "force": state.config.axisnow_force,
            "sni": state.provider_sni(),
            "sni_source": state
                .endpoint
                .sni_source(state.config.axisnow_sni.as_deref()),
            "token_configured": state.axisnow.tail().is_some(),
            "token_tail": state.axisnow.tail(),
            "store": state.config.axisnow_store.display().to_string(),
        },
        "market": {
            "providers": state.market.providers(),
            "hosts": state.market.hosts(),
            "group": market::GROUP_NAME,
        },
        "endpoint": {
            "domain": state.endpoint.get().domain,
            "origin": state.endpoint.get().origin,
            "cf_tokens": state.cf.list(),
            "check": state.endpoint.last_check(),
        },
    })))
}

async fn check_update(State(state): State<AppState>, headers: HeaderMap) -> AppResult<Response> {
    require_admin(&state, &headers)?;
    let info = state.update_checker.check().await?;
    Ok(web::json_response(json!(info)))
}

#[derive(Debug, Deserialize)]
struct PasswordForm {
    csrf_token: String,
    new_password: String,
}

async fn change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<PasswordForm>,
) -> AppResult<Response> {
    require_admin(&state, &headers)?;
    require_csrf(
        &state,
        &headers,
        &CsrfForm {
            csrf_token: form.csrf_token,
        },
    )?;
    if form.new_password.len() < 8 || form.new_password.len() > 1024 {
        return Err(AppError::bad_request("密码长度必须在 8-1024 个字符之间"));
    }
    state
        .auth
        .change_password(&form.new_password)
        .map_err(AppError::internal)?;
    Ok(web::json_response(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct AxisnowTokenForm {
    token: String,
    csrf_token: String,
}

async fn save_axisnow_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<AxisnowTokenForm>,
) -> AppResult<Response> {
    require_admin(&state, &headers)?;
    require_csrf(
        &state,
        &headers,
        &CsrfForm {
            csrf_token: form.csrf_token,
        },
    )?;
    let value = form.token.trim();
    if value.len() > 4096 {
        return Err(AppError::bad_request("密钥过长"));
    }
    // 空白即删除，让页面上的「清除」和「保存」共用一个接口
    state
        .axisnow
        .set((!value.is_empty()).then_some(value))
        .map_err(AppError::internal)?;
    Ok(web::json_response(json!({
        "ok": true,
        "configured": state.axisnow.tail().is_some(),
        "tail": state.axisnow.tail(),
    })))
}

async fn test_axisnow_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<CsrfForm>,
) -> AppResult<Response> {
    require_admin(&state, &headers)?;
    require_csrf(&state, &headers, &form)?;
    let Some(token) = state.axisnow.token() else {
        return Ok(web::json_response(json!({
            "ok": false,
            "reason": "还没有保存密钥",
        })));
    };
    Ok(web::json_response(
        axisnow::verify(&state.fetcher, &token).await,
    ))
}

#[derive(Deserialize)]
struct MarketForm {
    uuid: String,
    csrf_token: String,
}

async fn market_list(State(state): State<AppState>, headers: HeaderMap) -> AppResult<Response> {
    require_admin(&state, &headers)?;
    let listings = state.market_cache.list(&state.fetcher).await?;
    let saved = state.market.providers();
    // 边缘是否可用取决于它认不认这个端点域名，所以探测键必须跟着 SNI 走
    let sni = state.provider_sni().unwrap_or_default();
    let items: Vec<serde_json::Value> = listings
        .iter()
        .map(|listing| {
            let host = listing
                .cname_domains
                .first()
                .map(|entry| entry.domain.clone())
                .unwrap_or_default();
            json!({
                "uuid": listing.uuid,
                "name": listing.tenant_name,
                "title": listing.title,
                "description": listing.description,
                "invite_code": listing.invite_code,
                "website": listing.website,
                "quota": market::quota_label(listing),
                "subscribed_count": listing.subscribed_count,
                "domains": listing
                    .cname_domains
                    .iter()
                    .map(|entry| entry.domain.clone())
                    .collect::<Vec<_>>(),
                "selected": saved.iter().any(|item| item.uuid == listing.uuid),
                // 服务器到该边缘的 ICMP 平均 RTT；null 表示还在测
                "latency_ms": if host.is_empty() {
                    None
                } else {
                    state.ping.peek(&host)
                },
                "latency_known": !host.is_empty() && state.ping.known(&host),
                // 真握手结论：reachable 才说明这个边缘认你的端点域名
                "edge": if host.is_empty() || sni.is_empty() {
                    None
                } else {
                    state
                        .edge
                        .peek(&market::edge_key(&host, &sni))
                        .map(|item| item.as_str().to_string())
                },
                "edge_label": state
                    .edge
                    .peek(&market::edge_key(&host, &sni))
                    .map(|item| item.label().to_string())
                    .unwrap_or_default(),
                "edge_known": !host.is_empty() && !sni.is_empty()
                    && state.edge.known(&market::edge_key(&host, &sni)),
                "endpoint": sni.as_str(),
            })
        })
        .collect();
    // 后台补测，不阻塞这次响应：ping 最坏要等几秒，页面先拿到旧值再自己刷新一次
    for listing in &listings {
        let Some(host) = listing
            .cname_domains
            .first()
            .map(|entry| entry.domain.clone())
        else {
            continue;
        };
        if host.is_empty() {
            continue;
        }
        if state.ping.stale(&host) {
            let cache = state.ping.clone();
            let target = host.clone();
            tokio::spawn(async move {
                let ms = market::ping_rtt(&target).await;
                cache.store(&target, ms);
            });
        }
        if !sni.is_empty() && state.edge.stale(&market::edge_key(&host, &sni)) {
            let cache = state.edge.clone();
            let fetcher = state.fetcher.clone();
            let key = market::edge_key(&host, &sni);
            let target = host.clone();
            let endpoint = sni.clone();
            tokio::spawn(async move {
                let verdict = market::verify_edge(&fetcher, &target, &endpoint).await;
                cache.store(&key, verdict);
            });
        }
    }
    Ok(web::json_response(json!({
        "ok": true,
        "items": items,
        "group": market::GROUP_NAME,
    })))
}

#[derive(Debug, Deserialize)]
struct MarketVerifyForm {
    csrf_token: String,
}

/// 立刻重测所有已选提供商的边缘握手。列表里显示的是缓存值，
/// 换了端点域名或刚配好证书时需要一个能当场拿到新结论的入口。
async fn market_verify(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<MarketVerifyForm>,
) -> AppResult<Response> {
    require_admin(&state, &headers)?;
    require_csrf(
        &state,
        &headers,
        &CsrfForm {
            csrf_token: form.csrf_token,
        },
    )?;
    let sni = state
        .provider_sni()
        .ok_or_else(|| AppError::bad_request("先保存端点域名，否则没有可测的 SNI"))?;
    let hosts: Vec<String> = state
        .market
        .hosts()
        .into_iter()
        .filter(|host| !host.is_empty())
        .collect();
    if hosts.is_empty() {
        return Err(AppError::bad_request("边缘市场里还没有已选的提供商"));
    }
    let checks = hosts.iter().map(|host| {
        let fetcher = state.fetcher.clone();
        let host = host.clone();
        let endpoint = sni.clone();
        async move {
            let verdict = market::verify_edge(&fetcher, &host, &endpoint).await;
            (host, verdict)
        }
    });
    let results = futures_util::future::join_all(checks).await;
    let items: Vec<serde_json::Value> = results
        .into_iter()
        .map(|(host, verdict)| {
            state.edge.store(&market::edge_key(&host, &sni), verdict);
            json!({
                "host": host,
                "edge": verdict.as_str(),
                "label": verdict.label(),
            })
        })
        .collect();
    let usable = items
        .iter()
        .filter(|item| item["edge"].as_str() == Some("reachable"))
        .count();
    Ok(web::json_response(json!({
        "ok": true,
        "sni": sni,
        "usable": usable,
        "total": items.len(),
        "items": items,
    })))
}

async fn market_subscribe(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<MarketForm>,
) -> AppResult<Response> {
    require_admin(&state, &headers)?;
    require_csrf(
        &state,
        &headers,
        &CsrfForm {
            csrf_token: form.csrf_token,
        },
    )?;
    let Some(token) = state.axisnow.token() else {
        return Ok(web::json_response(json!({
            "ok": false,
            "reason": "先在设置页保存 AxisNow API 密钥",
        })));
    };
    let listings = state.market_cache.list(&state.fetcher).await?;
    let Some(listing) = listings.into_iter().find(|item| item.uuid == form.uuid) else {
        return Err(AppError::bad_request("边缘市场里没有这个提供商"));
    };
    if listing.invite_code.is_empty() {
        return Err(AppError::bad_request("该提供商没有公开邀请码"));
    }
    let domains: Vec<String> = listing
        .cname_domains
        .iter()
        .map(|entry| entry.domain.clone())
        .filter(|domain| !domain.is_empty())
        .collect();
    let response = market::subscribe(&state.fetcher, &token, &listing.invite_code).await?;
    if response["success"].as_bool() != Some(true) {
        let error = &response["errors"][0];
        return Ok(web::json_response(json!({
            "ok": false,
            "code": error["code"],
            "reason": if error["code"].as_i64() == Some(11009) {
                "令牌权限不足，无法订阅。请到 AxisNow 控制台把该令牌角色改为超级管理员后重试"
            } else {
                "AxisNow 拒绝了订阅请求"
            },
        })));
    }
    if domains.is_empty() {
        return Ok(web::json_response(json!({
            "ok": false,
            "reason": "订阅成功，但该提供商没有公开调度域",
        })));
    }
    state
        .market
        .put(market::SavedProvider {
            uuid: listing.uuid.clone(),
            tenant_name: listing.tenant_name.clone(),
            domains: domains.clone(),
        })
        .map_err(AppError::internal)?;
    Ok(web::json_response(json!({
        "ok": true,
        "name": listing.tenant_name,
        "domains": domains,
    })))
}

async fn market_remove(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<MarketForm>,
) -> AppResult<Response> {
    require_admin(&state, &headers)?;
    require_csrf(
        &state,
        &headers,
        &CsrfForm {
            csrf_token: form.csrf_token,
        },
    )?;
    let removed = state
        .market
        .remove(&form.uuid)
        .map_err(AppError::internal)?;
    Ok(web::json_response(
        json!({ "ok": true, "removed": removed }),
    ))
}

#[derive(Debug, Deserialize)]
struct CfTokenForm {
    csrf_token: String,
    label: String,
    token: String,
}

/// 保存 Cloudflare 令牌。同一把令牌重复保存只改备注，列表里可以留多把备用。
async fn save_cf_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<CfTokenForm>,
) -> AppResult<Response> {
    require_admin(&state, &headers)?;
    require_csrf(
        &state,
        &headers,
        &CsrfForm {
            csrf_token: form.csrf_token,
        },
    )?;
    let entry = state
        .cf
        .put(&form.label, &form.token)
        .map_err(|error| AppError::bad_request(error.to_string()))?;
    // 探不到区域时不报错：令牌照样保存，页面按"可见区域：无"提示权限问题
    let zones = cloudflare::probe(&state.fetcher, &entry.token)
        .await
        .unwrap_or_default();
    Ok(web::json_response(json!({
        "ok": true,
        "uuid": entry.uuid,
        "label": entry.label,
        "tail": cloudflare::tail_of(&entry.token),
        "zones": zones,
    })))
}

#[derive(Debug, Deserialize)]
struct CfRemoveForm {
    csrf_token: String,
    uuid: String,
}

async fn remove_cf_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<CfRemoveForm>,
) -> AppResult<Response> {
    require_admin(&state, &headers)?;
    require_csrf(
        &state,
        &headers,
        &CsrfForm {
            csrf_token: form.csrf_token,
        },
    )?;
    let removed = state.cf.remove(&form.uuid).map_err(AppError::internal)?;
    Ok(web::json_response(
        json!({ "ok": true, "removed": removed }),
    ))
}

#[derive(Debug, Deserialize)]
struct EndpointForm {
    csrf_token: String,
    domain: String,
    origin: String,
}

async fn save_endpoint(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<EndpointForm>,
) -> AppResult<Response> {
    require_admin(&state, &headers)?;
    require_csrf(
        &state,
        &headers,
        &CsrfForm {
            csrf_token: form.csrf_token,
        },
    )?;
    let saved = state
        .endpoint
        .set(&form.domain, &form.origin)
        .map_err(|error| AppError::bad_request(error.to_string()))?;
    let hit = state.endpoint.check_for(&form.origin);
    Ok(web::json_response(json!({
        "ok": true,
        "domain": saved.domain,
        "origin": saved.origin,
        "sni_in_use": state.provider_sni(),
        "origin_check": hit.as_ref().map(|item| item.check.clone()),
        "origin_check_text": hit.map(|item| item.check_text),
        "sni_source": state
            .endpoint
            .sni_source(state.config.axisnow_sni.as_deref()),
    })))
}

/// 证书探测。`subject_name` 只列主域名，通配符在 SAN 里而接口不返回 SAN，
/// 所以按「申请的是上一级 + AxisNow 优先签泛域名」补出 `*.主域`；
/// 实测签发的证书 SAN 确实是 `1100.loc.cc, *.1100.loc.cc`。
async fn detect_certificate(fetcher: &Fetcher, token: &str, domain: &str) -> JsonValue {
    let certs = match axisnow::certificates(fetcher, token).await {
        Ok(certs) => certs,
        Err(error) => return json!({ "state": "error", "reason": error }),
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs() as i64)
        .unwrap_or_default();
    for cert in certs {
        let subjects: Vec<String> = cert["subject_name"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .filter_map(|item| item.as_str().map(ToString::to_string))
            .collect();
        let mut names = subjects.clone();
        names.extend(subjects.iter().map(|entry| format!("*.{entry}")));
        if !axisnow::cert_covers(&names, domain) {
            continue;
        }
        let status = cert["order_status"].as_str().unwrap_or("unknown");
        let expire = cert["expire_time"].as_i64().unwrap_or_default();
        if status == "success" && expire > now {
            return json!({
                "state": "valid",
                "uuid": cert["uuid"],
                "issuer": cert["issuer"]["common_name"],
                "organization": cert["issuer"]["organization"],
                "expire": expire,
                "subjects": subjects,
            });
        }
        return json!({
            "state": if status == "pending" || status == "inProgress" { "pending" } else { "failed" },
            "uuid": cert["uuid"],
            "status": status,
            "reason": cert["order"]["phases"][0]["error"]["detail"],
            "subjects": subjects,
        });
    }
    json!({ "state": "none", "scope": axisnow::certificate_scope(domain) })
}

async fn endpoint_status(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Query(params): axum::extract::Query<HashMap<String, String>>,
) -> AppResult<Response> {
    require_admin(&state, &headers)?;
    let saved = state.endpoint.get();
    let mut out = json!({
        "ok": true,
        "domain": saved.domain,
        "origin": saved.origin,
        "sni_in_use": state.provider_sni(),
        "sni_source": state
            .endpoint
            .sni_source(state.config.axisnow_sni.as_deref()),
        "cf_tokens": state.cf.list(),
        // 前端靠这张表在切换首页域名时取回以前用过的端点名
        "mappings": saved.mappings.clone(),
        "check": state.endpoint.last_check(),
        "suggested": endpoint::derive_endpoint(&saved.origin),
    });
    // 没填端点域名时不碰远端，免得首页加载被三次外部请求拖住
    let deep = params.get("deep").is_some_and(|value| value == "1");
    let Some(token) = state.axisnow.token() else {
        out["axisnow_token"] = json!(false);
        return Ok(web::json_response(out));
    };
    out["axisnow_token"] = json!(true);
    if saved.domain.is_empty() || !deep {
        return Ok(web::json_response(out));
    }
    let domain = saved.domain.clone();
    let verified = match axisnow::find_verification(&state.fetcher, &token, &domain).await {
        Ok(Some(item)) => item["verification_status"]
            .as_str()
            .unwrap_or("unknown")
            .to_string(),
        Ok(None) => "missing".to_string(),
        Err(error) => return Err(AppError::bad_request(error)),
    };
    let endpoint_uuid = axisnow::endpoint_uuid(&state.fetcher, &token, &domain)
        .await
        .unwrap_or_default();
    let cert = detect_certificate(&state.fetcher, &token, &domain).await;
    out["verified"] = json!(verified);
    out["endpoint_uuid"] = json!(endpoint_uuid);
    out["cert"] = json!(cert);
    Ok(web::json_response(out))
}

#[derive(Debug, Deserialize)]
struct OriginCheckForm {
    csrf_token: String,
    domain: String,
    path: Option<String>,
}

/// 回源体检。首页域名一改就调它，指错机器时当场说话，而不是等订阅下发到客户端才发现。
async fn origin_check(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<OriginCheckForm>,
) -> AppResult<Response> {
    require_admin(&state, &headers)?;
    require_csrf(
        &state,
        &headers,
        &CsrfForm {
            csrf_token: form.csrf_token,
        },
    )?;
    let cf = state.cf.token(None);
    let report = origin::check(
        &state.fetcher,
        &form.domain,
        form.path.as_deref().unwrap_or("/"),
        cf.as_deref(),
    )
    .await;
    state
        .endpoint
        .record_check(&form.domain, report.level.as_str(), &report.summary);
    Ok(web::json_response(json!({
        "ok": true,
        "checked": report.to_json(),
    })))
}

#[derive(Debug, Deserialize)]
struct LinkCheckForm {
    csrf_token: String,
    link: String,
}

/// 从整条订阅链接里取出用户标识和查询串。
fn split_link(link: &str) -> Result<(String, String), AppError> {
    let at = link
        .find("/sub?")
        .ok_or_else(|| AppError::bad_request("要贴完整订阅链接，里面要有 /sub?"))?;
    let id = link[..at]
        .rsplit('/')
        .next()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| AppError::bad_request("链接里找不到用户标识"))?;
    Ok((id.to_string(), link[at + 5..].to_string()))
}

/// 链接自检：用**和客户端完全相同的渲染路径**把这条链接生成一遍，再核对结构。
/// 目的不是再校验一遍语法，而是不再出现「我明明勾了」——勾了但被丢弃的参数、
/// 空分组、引用了不存在节点的分组、提供商没 SNI、回源指错机器，都在这里当场说破。
async fn link_check(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<LinkCheckForm>,
) -> AppResult<Response> {
    require_admin(&state, &headers)?;
    require_csrf(
        &state,
        &headers,
        &CsrfForm {
            csrf_token: form.csrf_token,
        },
    )?;
    let (id, query) = split_link(&form.link)?;
    let expanded = expand_obfuscated_query(&query)?;
    let pairs: HashMap<String, String> = url::form_urlencoded::parse(expanded.as_bytes())
        .into_owned()
        .collect();
    let target = pairs
        .get("target")
        .cloned()
        .unwrap_or_else(|| "v2ray".to_string());
    let saved = state.endpoint.get();
    let last = state.endpoint.last_check();
    let facts = audit::Facts {
        market_providers: state.market.hosts().len(),
        endpoint_domain: state.provider_sni().unwrap_or_default(),
        sni_source: state
            .endpoint
            .sni_source(state.config.axisnow_sni.as_deref())
            .to_string(),
        origin_matches_home: pairs
            .get("domain")
            .is_none_or(|domain| domain.eq_ignore_ascii_case(&saved.origin)),
        origin_check: last.clone().map(|item| item.check).unwrap_or_default(),
        origin_check_text: last.map(|item| item.check_text).unwrap_or_default(),
    };
    let body = match subscription(
        State(state.clone()),
        Path(id.clone()),
        Uri::try_from(format!("/{id}/sub?{expanded}"))
            .map_err(|_| AppError::bad_request("链接无效"))?,
        headers.clone(),
    )
    .await
    {
        Ok(response) => {
            let bytes = axum::body::to_bytes(response.into_body(), state.config.max_response_bytes)
                .await
                .map_err(|error| AppError::bad_request(error.to_string()))?;
            decode_text(&bytes)
        }
        Err(error) => {
            let mut findings = vec![audit::Finding {
                severity: "bad".to_string(),
                text: format!("这条链接服务端直接生成失败：{}", error.message()),
            }];
            findings.extend(audit::run(
                &serde_json::to_value(&pairs).unwrap_or_else(|_| serde_json::json!({})),
                &id,
                &facts,
                "",
                &target,
            ));
            return Ok(web::json_response(json!({
                "ok": true,
                "findings": findings.iter().map(audit::Finding::to_json).collect::<Vec<_>>(),
            })));
        }
    };
    let mut findings = audit::run(
        &serde_json::to_value(&pairs).unwrap_or_else(|_| serde_json::json!({})),
        &id,
        &facts,
        &body,
        &target,
    );
    if body.len() > 1_500_000 {
        findings.push(audit::Finding::warn(format!(
            "订阅体积 {} KB，部分客户端对超大配置会加载失败。",
            body.len() / 1024
        )));
    }
    Ok(web::json_response(json!({
        "ok": true,
        "target": target,
        "bytes": body.len(),
        "findings": findings.iter().map(audit::Finding::to_json).collect::<Vec<_>>(),
    })))
}

#[derive(Debug, Deserialize)]
struct SetupForm {
    csrf_token: String,
    uuid: Option<String>,
    path: Option<String>,
    force: Option<String>,
}

/// 第一步：让域名可以回源。补所有权验证 TXT、确认端点域存在，不碰证书。
async fn endpoint_setup(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<SetupForm>,
) -> AppResult<Response> {
    require_admin(&state, &headers)?;
    require_csrf(
        &state,
        &headers,
        &CsrfForm {
            csrf_token: form.csrf_token,
        },
    )?;
    let axis = state
        .axisnow
        .token()
        .ok_or_else(|| AppError::bad_request("先在设置页保存 AxisNow API 密钥"))?;
    let cf = state
        .cf
        .token(form.uuid.as_deref())
        .ok_or_else(|| AppError::bad_request("先保存一把 Cloudflare 令牌"))?;
    let Endpoint { domain, origin, .. } = state.endpoint.get();
    if domain.is_empty() || origin.is_empty() {
        return Err(AppError::bad_request("先填写端点域名和回源域名"));
    }
    // 先把「回源那台机器上到底有没有你的服务」问清楚再动 AxisNow。
    // 以前这一步是空的：规则写进去就报「回源配置完成」，指错机器时 6 个提供商节点
    // 一起不通，而面板显示的是证书已就绪——用户完全没有线索。
    let report = crate::origin::check(
        &state.fetcher,
        &origin,
        form.path.as_deref().unwrap_or("/"),
        Some(&cf),
    )
    .await;
    state
        .endpoint
        .record_check(&origin, report.level.as_str(), &report.summary);
    let forced = form
        .force
        .as_deref()
        .is_some_and(|value| matches!(value, "1" | "yes" | "true"));
    if report.level == crate::origin::Level::Dead && !forced {
        return Ok(web::json_response(json!({
            "ok": false,
            "need_force": true,
            "reason": report.summary,
            "verify": report.to_json(),
        })));
    }
    let verdict = report.to_json();
    let zones = cloudflare::probe(&state.fetcher, &cf)
        .await
        .map_err(AppError::bad_request)?;
    let zone = endpoint::parent_zone(&domain).unwrap_or(domain.as_str());
    let mut steps = Vec::new();

    let verification = axisnow::find_verification(&state.fetcher, &axis, &domain)
        .await
        .map_err(AppError::bad_request)?;
    let record = match verification {
        Some(item) if item["verification_status"].as_str() == Some("verified") => {
            steps.push(json!({ "step": "域名所有权", "state": "已验证" }));
            None
        }
        Some(item) => {
            steps.push(json!({ "step": "域名所有权", "state": format!("状态 {}", item["verification_status"].as_str().unwrap_or("unknown")) }));
            Some(item)
        }
        None => {
            let created = axisnow::create_verification(&state.fetcher, &axis, &domain)
                .await
                .map_err(AppError::bad_request)?;
            steps.push(json!({ "step": "域名所有权", "state": "已发起" }));
            Some(created)
        }
    };
    if let Some(item) = record {
        let name = item["txt_name"].as_str().unwrap_or("").to_string();
        let value = item["txt_value"].as_str().unwrap_or("").to_string();
        if name.is_empty() || value.is_empty() {
            return Err(AppError::bad_request("AxisNow 没有返回 TXT 验证记录"));
        }
        let record_zone = cloudflare::zone_for(&name, &zones).unwrap_or_else(|| zone.to_string());
        let state_text =
            cloudflare::ensure_record(&state.fetcher, &cf, &record_zone, "TXT", &name, &value)
                .await
                .map_err(AppError::bad_request)?;
        steps.push(json!({ "step": format!("TXT {name}"), "state": state_text }));
        let recheck = axisnow::find_verification(&state.fetcher, &axis, &domain)
            .await
            .unwrap_or_default();
        steps.push(json!({
            "step": "所有权复核",
            "state": recheck
                .as_ref()
                .and_then(|item| item["verification_status"].as_str())
                .unwrap_or("unknown")
        }));
    }

    let existing = axisnow::endpoint_entity(&state.fetcher, &axis, &domain)
        .await
        .map_err(AppError::bad_request)?;
    match existing {
        Some(entity) => {
            let uuid = entity["uuid"].as_str().unwrap_or_default().to_string();
            let current = entity["conf"]["origin"]["host"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            if current == origin {
                steps.push(json!({ "step": "端点域", "state": format!("回源已是 {origin}"), "uuid": uuid }));
            } else {
                // 光报「已存在」是不够的：换服务器时端点还在，回源却仍指着旧机器，
                // 所有提供商节点会一起不通，而面板显示的是配置成功。
                axisnow::set_endpoint_origin(&state.fetcher, &axis, &entity, &domain, &origin)
                    .await
                    .map_err(AppError::bad_request)?;
                steps.push(json!({
                    "step": "端点域",
                    "state": format!("回源已从 {current} 改为 {origin}"),
                    "uuid": uuid
                }));
            }
        }
        None => {
            let uuid = axisnow::create_endpoint(&state.fetcher, &axis, &domain, &origin)
                .await
                .map_err(AppError::bad_request)?;
            steps.push(json!({ "step": "端点域", "state": "已创建", "uuid": uuid }));
        }
    }
    let verdict_text = if report.level == crate::origin::Level::Live {
        "有应答"
    } else if report.level == crate::origin::Level::Unknown {
        "证据不足"
    } else if forced {
        "已强制写入"
    } else {
        "无服务"
    };
    steps.insert(
        0,
        json!({ "step": format!("回源体检 {}", report.level.mark()), "state": verdict_text }),
    );
    Ok(web::json_response(json!({
        "ok": true,
        "zone": zone,
        "steps": steps,
        "verify": verdict,
        "sni_in_use": state.provider_sni(),
    })))
}

/// 第二步：证书。已有可用证书就原样返回，缺记录就补 DCV 再申请，最多等 20 秒。
async fn cert_issue(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<SetupForm>,
) -> AppResult<Response> {
    require_admin(&state, &headers)?;
    require_csrf(
        &state,
        &headers,
        &CsrfForm {
            csrf_token: form.csrf_token,
        },
    )?;
    let axis = state
        .axisnow
        .token()
        .ok_or_else(|| AppError::bad_request("先在设置页保存 AxisNow API 密钥"))?;
    let Endpoint { domain, .. } = state.endpoint.get();
    if domain.is_empty() {
        return Err(AppError::bad_request("先填写端点域名"));
    }
    // 已有可用证书时不需要动 DNS，所以这一步必须在索要 Cloudflare 令牌之前
    let found = detect_certificate(&state.fetcher, &axis, &domain).await;
    if found["state"].as_str() == Some("valid") {
        return Ok(web::json_response(json!({
            "ok": true,
            "state": "valid",
            "cert": found,
            "steps": [{ "step": "已有可用证书", "state": "无需申请" }],
        })));
    }
    let cf = state
        .cf
        .token(form.uuid.as_deref())
        .ok_or_else(|| AppError::bad_request("先保存一把 Cloudflare 令牌"))?;
    let mut steps = Vec::new();
    let scope = found["scope"]
        .as_str()
        .map(ToString::to_string)
        .or_else(|| axisnow::certificate_scope(&domain))
        .ok_or_else(|| AppError::bad_request("端点域名层级太浅，无法申请泛域名证书"))?;
    let cert = if found["state"].as_str() == Some("none") {
        steps.push(json!({ "step": "申请证书", "state": format!("提交 {scope}") }));
        axisnow::apply_certificate(&state.fetcher, &axis, &scope)
            .await
            .map_err(AppError::bad_request)?
    } else {
        steps.push(json!({ "step": "沿用进行中的申请", "state": scope.clone() }));
        axisnow::certificate_detail(
            &state.fetcher,
            &axis,
            found["uuid"].as_str().unwrap_or_default(),
        )
        .await
        .map_err(AppError::bad_request)?
    };
    let uuid = cert["uuid"]
        .as_str()
        .ok_or_else(|| AppError::bad_request("AxisNow 没有返回证书 uuid"))?
        .to_string();
    let dcv = &cert["dcv_delegation"];
    let dcv_name = dcv["cname"].as_str().unwrap_or("").to_string();
    let dcv_target = dcv["cname_target"].as_str().unwrap_or("").to_string();
    if !dcv_name.is_empty() && !dcv_target.is_empty() {
        let zones = cloudflare::probe(&state.fetcher, &cf)
            .await
            .map_err(AppError::bad_request)?;
        let zone = cloudflare::zone_for(&dcv_name, &zones)
            .ok_or_else(|| AppError::bad_request(format!("令牌看不到 {dcv_name} 所在的区域")))?;
        let added =
            cloudflare::ensure_record(&state.fetcher, &cf, &zone, "CNAME", &dcv_name, &dcv_target)
                .await
                .map_err(AppError::bad_request)?;
        steps.push(json!({ "step": format!("DCV CNAME {dcv_name}"), "state": added }));
        if let Some(dcv_uuid) = dcv["uuid"].as_str() {
            let status = axisnow::verify_dcv(&state.fetcher, &axis, dcv_uuid)
                .await
                .unwrap_or_else(|error| format!("error: {error}"));
            steps.push(json!({ "step": "DCV 校验", "state": status }));
        }
    } else {
        steps.push(json!({ "step": "DCV 记录", "state": "接口未返回，可能已在签发中" }));
    }
    if found["state"].as_str() == Some("failed") {
        let _ = axisnow::retry_certificate(&state.fetcher, &axis, &uuid).await;
        steps.push(json!({ "step": "重试签发", "state": "已触发" }));
    }
    // 签发通常十几秒，这里最多等 20 秒，超时就交给页面轮询 /api/endpoint-status?deep=1
    let mut latest = cert;
    for _ in 0..8 {
        latest = axisnow::certificate_detail(&state.fetcher, &axis, &uuid)
            .await
            .map_err(AppError::bad_request)?;
        if latest["order_status"].as_str() == Some("success") {
            break;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    let status = latest["order_status"].as_str().unwrap_or("unknown");
    Ok(web::json_response(json!({
        "ok": status == "success",
        "state": status,
        "cert": {
            "uuid": uuid,
            "issuer": latest["issuer"]["common_name"],
            "organization": latest["issuer"]["organization"],
            "expire": latest["expire_time"],
            "subjects": latest["subject_name"],
        },
        "steps": steps,
    })))
}

async fn test_optimize_api(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Query(params): axum::extract::Query<HashMap<String, String>>,
    Form(form): Form<CsrfForm>,
) -> AppResult<Response> {
    require_admin(&state, &headers)?;
    require_csrf(&state, &headers, &form)?;
    let url = params
        .get("url")
        .ok_or_else(|| AppError::bad_request("缺少 url 参数"))?;
    if url.len() > 2048 {
        return Err(AppError::bad_request("url 过长"));
    }
    let response = state
        .fetcher
        .get(url)
        .await
        .map_err(|error| AppError::bad_request(format!("无法抓取列表: {error}")))?;
    if !response.status.is_success() {
        return Err(AppError::unavailable(format!(
            "上游返回 HTTP {}",
            response.status.as_u16()
        )));
    }
    let mut entries = parse_address_text(&decode_text(&response.bytes), 443);
    entries.truncate(1000);
    Ok(web::json_response(json!({
        "url": url,
        "status": response.status.as_u16(),
        "bytes": response.bytes.len(),
        "count": entries.len(),
        "entries": entries,
    })))
}

async fn test_vps789(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<CsrfForm>,
) -> AppResult<Response> {
    require_admin(&state, &headers)?;
    require_csrf(&state, &headers, &form)?;
    let result = state.sources.refresh_vps789().await;
    Ok(web::json_response(json!({
        "source": result.source,
        "detail": result.detail,
        "data": result.data,
    })))
}

async fn test_bestproxy(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<CsrfForm>,
) -> AppResult<Response> {
    require_admin(&state, &headers)?;
    require_csrf(&state, &headers, &form)?;
    Ok(web::json_response(
        json!({ "results": state.sources.probe_bestproxy().await }),
    ))
}

async fn not_found(uri: Uri) -> Response {
    if uri.path() == "/favicon.ico" {
        return Response::builder()
            .status(StatusCode::NO_CONTENT)
            .body(Body::empty())
            .unwrap_or_else(|_| web::empty_response());
    }
    AppError::not_found("页面不存在").into_response()
}

fn require_admin(state: &AppState, headers: &HeaderMap) -> AppResult<()> {
    if !state.auth.password_enabled() || !state.auth.is_authed(headers) {
        return Err(AppError::not_found("调试接口未启用"));
    }
    Ok(())
}

fn require_csrf(state: &AppState, headers: &HeaderMap, form: &CsrfForm) -> AppResult<()> {
    if !state
        .auth
        .verify_csrf(&form.csrf_token, cookie_value(headers, CSRF_COOKIE))
    {
        return Err(AppError::forbidden("请求校验失败"));
    }
    Ok(())
}

fn request_domain(headers: &HeaderMap) -> AppResult<String> {
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| AppError::bad_request("缺少 Host 请求头"))?;
    if host.len() > 255
        || host
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace() || matches!(ch, '/' | '?' | '#' | '@'))
    {
        return Err(AppError::bad_request("Host 请求头无效"));
    }
    let url = url::Url::parse(&format!("http://{host}"))
        .map_err(|_| AppError::bad_request("Host 请求头无效"))?;
    let domain = url
        .host_str()
        .ok_or_else(|| AppError::bad_request("Host 请求头无效"))?;
    crate::options::validate_domain(domain, "Host")
}

fn client_ip(config: &Config, headers: &HeaderMap, peer: SocketAddr) -> String {
    if config.trust_proxy {
        if let Some(value) = headers
            .get("x-forwarded-for")
            .and_then(|value| value.to_str().ok())
        {
            if let Some(first) = value.split(',').next().map(str::trim) {
                if let Ok(ip) = first.parse::<std::net::IpAddr>() {
                    return ip.to_string();
                }
            }
        }
    }
    peer.ip().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_root_keeps_a_single_slash() {
        assert_eq!(
            sub_url("127.0.0.1:16699", "", "uuidtest", "domain=a.com"),
            "http://127.0.0.1:16699/uuidtest/sub?domain=a.com"
        );
        assert_eq!(
            sub_url("vps:6699", "/cf", "id1", ""),
            "http://vps:6699/cf/id1/sub"
        );
    }

    #[test]
    fn request_domain_rejects_invalid_host() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, "example.com:3000".parse().unwrap());
        assert_eq!(request_domain(&headers).unwrap(), "example.com");
        headers.insert(header::HOST, "evil.com/path".parse().unwrap());
        assert!(request_domain(&headers).is_err());
    }
}
