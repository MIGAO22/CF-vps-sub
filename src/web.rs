use crate::{catalog::IP_SOURCES, config::Config};
use axum::{
    body::Body,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};

const AUTH_CONTROLS: &str = r#"<div class="bg-toggle logout-toggle" id="logoutToggle" data-action="logout" data-args="[]">
        <span>退出登录</span>
    </div>"#;

pub fn home_page(config: &Config, password_enabled: bool, csrf_token: &str) -> String {
    include_str!("../assets/index.html")
        .replace(
            "__CONVERTER_URL__",
            &escape_attribute(&config.converter_url),
        )
        .replace("__CSRF_TOKEN__", &escape_attribute(csrf_token))
        .replace("__BASE_PATH__", &escape_attribute(&config.base_path))
        .replace(
            "__DEFAULT_IP_SOURCES__",
            &escape_attribute(&config.default_ip_sources),
        )
        .replace(
            "__DEFAULT_DOMAIN_SOURCES__",
            &escape_attribute(&config.default_domain_sources),
        )
        .replace(
            "__IP_SOURCE_OPTIONS__",
            &escape_attribute(
                &serde_json::to_string(IP_SOURCES).unwrap_or_else(|_| "[]".to_string()),
            ),
        )
        .replace(
            "__PASSWORD_ENABLED__",
            if password_enabled { "true" } else { "false" },
        )
        .replace("__VERSION__", env!("CARGO_PKG_VERSION"))
        .replace("__SERVER_PORT__", &config.port.to_string())
        .replace(
            "__BASE_PATH_DISPLAY__",
            &escape_attribute(&config.root_path()),
        )
        .replace(
            "__SSL_DOMAIN__",
            &escape_attribute(config.public_domain.as_deref().unwrap_or("未配置")),
        )
        .replace(
            "__COOKIE_SECURE__",
            if config.cookie_secure {
                "开启"
            } else {
                "关闭"
            },
        )
        .replace(
            "__REQUIRE_AUTH_SUB__",
            if config.require_auth_sub {
                "开启"
            } else {
                "关闭"
            },
        )
        .replace("__CLASH_TEMPLATE_OPTIONS__", &template_option_markup())
        .replace("__LOON_TEMPLATE_OPTIONS__", &template_option_markup())
        .replace(
            "__RULESET_INLINE__",
            if config.ruleset_inline {
                "true"
            } else {
                "false"
            },
        )
        .replace(
            "__RULESET_MODE__",
            if config.ruleset_inline {
                "开启"
            } else {
                "关闭"
            },
        )
        .replace(
            "__TEMPLATE_MODERN__",
            if config.template_modern {
                "true"
            } else {
                "false"
            },
        )
        .replace(
            "__TEMPLATE_FORMAT__",
            if config.template_modern {
                "开启"
            } else {
                "关闭"
            },
        )
        .replace(
            "__OBFUSCATE_ENABLED__",
            if config.obfuscate_subscription {
                "true"
            } else {
                "false"
            },
        )
        .replace(
            "__OBFUSCATE_SUB__",
            if config.obfuscate_subscription {
                "开启"
            } else {
                "关闭"
            },
        )
        .replace(
            "__AUTH_CONTROLS__",
            if password_enabled { AUTH_CONTROLS } else { "" },
        )
}

pub fn login_page(csrf_token: &str, error: &str) -> String {
    let error_block = if error.is_empty() {
        String::new()
    } else {
        format!(
            r#"<div class="err">{}</div>"#,
            html_escape::encode_text(error)
        )
    };
    include_str!("../assets/login.html")
        .replace("__CSRF_TOKEN__", &escape_attribute(csrf_token))
        .replace("__LOGIN_ERROR_BLOCK__", &error_block)
        .replace("__VERSION__", env!("CARGO_PKG_VERSION"))
}

pub fn html_response(html: String, status: StatusCode) -> Response {
    let mut response = (
        status,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        html,
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

pub fn static_response(
    body: &'static str,
    content_type: &'static str,
    cache_control: &'static str,
) -> Response {
    let mut response =
        (StatusCode::OK, [(header::CONTENT_TYPE, content_type)], body).into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cache_control),
    );
    response
}

pub fn qrcode_asset() -> Response {
    static_response(
        include_str!("../assets/qrcode.min.js"),
        "application/javascript; charset=utf-8",
        "public, max-age=86400",
    )
}

pub async fn security_headers(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    for (name, value) in [
        (
            "content-security-policy",
            "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' https: data:; connect-src 'self'; font-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'",
        ),
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "no-referrer"),
        (
            "permissions-policy",
            "geolocation=(), microphone=(), camera=()",
        ),
        ("cross-origin-opener-policy", "same-origin"),
        ("cross-origin-resource-policy", "same-origin"),
    ] {
        if let Ok(value) = HeaderValue::from_str(value) {
            headers.insert(name, value);
        }
    }
    response
}

pub fn json_response(value: serde_json::Value) -> Response {
    let mut response = (StatusCode::OK, axum::Json(value)).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

pub fn empty_response() -> Response {
    Response::new(Body::empty())
}

pub fn redirect(location: &str) -> Response {
    let mut response = (StatusCode::SEE_OTHER, [(header::LOCATION, location)]).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

pub fn header_text(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

/// 模板下拉的选项由服务端直接写进 HTML：靠 JS 注入的话，不执行脚本的浏览器就只剩「不使用模板」一项。
fn template_option_markup() -> String {
    crate::templates::options()
        .into_iter()
        .map(|(key, shown)| {
            format!(
                "<option value=\"{}\">{}</option>",
                escape_attribute(&key),
                html_escape::encode_text(&shown)
            )
        })
        .collect::<Vec<_>>()
        .join("")
}

fn escape_attribute(value: &str) -> String {
    html_escape::encode_double_quoted_attribute(value).into_owned()
}
