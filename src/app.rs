use crate::update::UpdateChecker;
use crate::{
    auth::{Auth, CSRF_COOKIE, LoginGate, append_set_cookie, cookie_value},
    axisnow,
    config::Config,
    error::{AppError, AppResult},
    fetch::{Fetcher, decode_text},
    market,
    options::{Options, Target, expand_obfuscated_query},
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
use serde_json::json;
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
}

impl AppState {
    pub fn new(config: Arc<Config>) -> anyhow::Result<Self> {
        let fetcher = Fetcher::new(config.upstream_timeout, config.max_response_bytes)?;
        let auth = Auth::new(config.clone())?;
        let update_checker = UpdateChecker::new(fetcher.clone());
        let rulesets = RuleSets::new(fetcher.clone());
        let axisnow = axisnow::TokenStore::new(config.axisnow_store.clone());
        let market = market::MarketStore::new(config.market_store.clone());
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
            market_cache: Arc::new(market::MarketCache::default()),
        })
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
        .route("/api/market-subscribe", post(market_subscribe))
        .route("/api/market-remove", post(market_remove))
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
        apply_provider_sni(&mut nodes, state.config.axisnow_sni.as_deref());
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
    apply_provider_sni(&mut generated.nodes, state.config.axisnow_sni.as_deref());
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
            "sni": state.config.axisnow_sni,
            "token_configured": state.axisnow.tail().is_some(),
            "token_tail": state.axisnow.tail(),
            "store": state.config.axisnow_store.display().to_string(),
        },
        "market": {
            "providers": state.market.providers(),
            "hosts": state.market.hosts(),
            "group": market::GROUP_NAME,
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
    let items: Vec<serde_json::Value> = listings
        .iter()
        .map(|listing| {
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
            })
        })
        .collect();
    Ok(web::json_response(json!({
        "ok": true,
        "items": items,
        "group": market::GROUP_NAME,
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
