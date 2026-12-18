//! 回源体检。
//!
//! 提供商节点共用同一个端点域名和同一条 AxisNow 回源规则：回源指到错误的机器时，
//! 所有提供商节点会一起被拒，而订阅内容本身完全看不出异常——面板只会显示
//! 「证书已就绪」这半句真话。这里在把回源规则写进 AxisNow 之前先问一句
//! 「那个地址上到底有没有你的服务」。
//!
//! 判定刻意保守：拿不到明确反证就叫 `unknown`，只有能自圆其说的证据才叫 `dead`，
//! 否则误报会把正常配置挡在门外，比原来的漏报更难收拾。

use crate::cloudflare;
use crate::endpoint::{normalize_host, parent_zone};
use crate::fetch::{FetchError, FetchResponse, Fetcher};
use serde_json::{Value as JsonValue, json};
use std::time::{SystemTime, UNIX_EPOCH};

/// 经过 Cloudflare 时 `Server` 头会被改写成 cloudflare，网站指纹只能从正文认。
const WEB_MARKERS: [&str; 3] = ["<html", "<!doctype", "not found"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// 回源上确实有程序在应答这个路径。
    Live,
    /// 证据不足，不下结论。
    Unknown,
    /// 有明确反证，节点必然不通。
    Dead,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Unknown => "unknown",
            Self::Dead => "dead",
        }
    }

    pub fn mark(self) -> &'static str {
        match self {
            Self::Live => "✅",
            Self::Unknown => "⚠️",
            Self::Dead => "❌",
        }
    }
}

/// 单次 HTTP 观测。`status == 0` 表示压根没连上，原因留在 `note` 里。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Observation {
    pub status: u16,
    pub server: String,
    pub body_len: usize,
    pub web_page: bool,
    pub note: String,
}

impl Observation {
    fn of(response: &FetchResponse) -> Self {
        let bytes = &response.bytes;
        let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).to_ascii_lowercase();
        let ctype = response
            .headers
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_ascii_lowercase();
        Self {
            status: response.status.as_u16(),
            server: response
                .headers
                .get("server")
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_ascii_lowercase(),
            body_len: bytes.len(),
            web_page: ctype.contains("html")
                || WEB_MARKERS.iter().any(|marker| head.contains(marker)),
            note: String::new(),
        }
    }

    fn failed(error: &FetchError) -> Self {
        Self {
            status: 0,
            note: error.to_string(),
            ..Default::default()
        }
    }

    fn to_json(&self) -> JsonValue {
        json!({
            "status": self.status,
            "server": self.server,
            "body_len": self.body_len,
            "web_page": self.web_page,
            "note": self.note,
        })
    }
}

/// 除 HTTP 之外还想知道的事：解析记录把回源域名指到哪，以及同区域还有哪些可选域名。
#[derive(Debug, Clone, Default)]
pub struct Extra {
    pub origin: String,
    pub path: String,
    pub record: Option<String>,
    pub proxied: Option<bool>,
    pub self_ips: Vec<String>,
    pub alternatives: Vec<(String, String)>,
}

impl Extra {
    /// 回源域名解析到的就是跑面板的这台机器。
    fn points_to_panel(&self) -> bool {
        let Some(record) = self.record.as_deref() else {
            return false;
        };
        !record.is_empty() && self.self_ips.iter().any(|ip| ip == record)
    }

    fn record_label(&self) -> &str {
        self.record
            .as_deref()
            .filter(|value| !value.is_empty())
            .unwrap_or("未知地址")
    }

    fn alternatives_hint(&self) -> String {
        if self.alternatives.is_empty() {
            return String::new();
        }
        let list = self
            .alternatives
            .iter()
            .take(3)
            .map(|(name, addr)| format!("{name} → {addr}"))
            .collect::<Vec<_>>()
            .join("；");
        format!("同区域还有 {list}。")
    }
}

/// 把三条路径的响应和解析记录合起来下结论。
///
/// 三个探针各有分工：订阅路径看服务在不在，随机对照路径识别「这台机器对什么路径
/// 都回同一个网页」，根路径识别「这台机器是个网站」。
pub fn judge(
    target: &Observation,
    control: &Observation,
    root: &Observation,
    extra: &Extra,
) -> (Level, String) {
    let origin = extra.origin.as_str();
    let path = extra.path.as_str();
    if target.status == 0 {
        let why = if target.note.is_empty() {
            "连接失败".to_string()
        } else {
            target.note.clone()
        };
        return (
            Level::Dead,
            format!(
                "回源 {origin} 用 https 连不上（{why}）。AxisNow 边缘会用同样的方式连它，节点必然不通。"
            ),
        );
    }
    if (521..=530).contains(&target.status) {
        return (
            Level::Dead,
            format!(
                "回源 {origin} 回 HTTP {}，这是 Cloudflare 连不到源站的错误码，边缘转发同样会失败。",
                target.status
            ),
        );
    }
    let rejecting = matches!(
        target.status,
        101 | 400 | 401 | 403 | 405 | 411 | 413 | 415 | 421 | 426
    );
    let answering = (200..=299).contains(&target.status) || (rejecting && !target.web_page);
    if answering {
        // 代理入站不会端出网页。回 2xx 还带 HTML 正文，说明这个路径上是个网站，
        // 而不是接管的 vless/trojan —— 路径写错或域名认错时就是这个样子。
        if target.web_page && target.body_len > 0 {
            return (
                Level::Unknown,
                format!(
                    "回源 {origin} 在 {path} 上回的是一个网页（HTTP {}，{} 字节 HTML 正文）。\
                     代理入站通常不回 HTML，检查路径有没有写错，或者这个域名是不是另一个站点。",
                    target.status, target.body_len
                ),
            );
        }
        let mut text = format!(
            "回源 {origin} 在 {path} 上有应答（HTTP {}）。",
            target.status
        );
        if extra.points_to_panel() {
            text.push_str(&format!(
                " 注意：这个域名解析到 {}，正是运行本面板的机器。",
                extra.record_label()
            ));
        }
        return (Level::Live, text);
    }
    if target.status == 404 {
        let root_is_site = root.web_page
            || matches!(root.status, 301 | 302 | 303 | 307 | 308)
            || (root.status == 200 && root.body_len > 0);
        // 只有源站的**网页**错误页透出来才算反证：那说明这个主机名的回源落在网站上。
        // 经 Cloudflare 时错误页正文常被吞掉（实测 146 字节的 nginx 页变成 0 字节），
        // 所以拿不到指纹时宁可不判死。
        if target.web_page && (control.web_page || root_is_site) {
            return (
                Level::Dead,
                format!(
                    "回源 {origin} 对 {path} 回的是网页 404（根路径 HTTP {}），这台机器上没有把你的路径交给代理。{}",
                    root.status,
                    extra.alternatives_hint()
                ),
            );
        }
        if extra.points_to_panel() {
            // 免费套餐也能用 Origin Rules 按主机名把回源重写到代理端口，
            // 这时「记录指向跑面板的机器」是正当配置，不能当反证。
            return (
                Level::Unknown,
                format!(
                    "回源 {origin} 的解析记录指向 {}，正是运行本面板的这台机器（订阅路径回 404，无网页指纹）。\
                     若你在 Cloudflare 的 Origin Rules 里把这个主机名重定向到代理端口，这是正常配置；\
                     没配的话提供商节点会整组不通。{}",
                    extra.record_label(),
                    extra.alternatives_hint()
                ),
            );
        }
        if root_is_site {
            return (
                Level::Dead,
                format!(
                    "回源 {origin} 的根路径是一个网站（HTTP {}），而 {path} 回 404：这台机器没有把你的路径交给代理。\
                     确认一下首页域名和路径是不是现在这台服务器的。{}",
                    root.status,
                    extra.alternatives_hint()
                ),
            );
        }
        if control.status == 404 && target.web_page && control.web_page {
            return (
                Level::Dead,
                format!(
                    "回源 {origin} 对 {path} 和随机路径回的是同一类网页 404，这台机器上没有这个服务。{}",
                    extra.alternatives_hint()
                ),
            );
        }
        return (
            Level::Unknown,
            format!(
                "回源 {origin} 对 {path} 回 404，但响应里没有网页指纹，可能是代理在拒绝探测请求。\
                 确认服务正常就继续写入。{}本探测从服务器发出，与客户端出口不同。",
                extra.alternatives_hint()
            ),
        );
    }
    (
        Level::Unknown,
        format!(
            "回源 {origin} 对 {path} 回 HTTP {}，证据不足以判断是不是你的代理。",
            target.status
        ),
    )
}

#[derive(Debug, Clone)]
pub struct Report {
    pub level: Level,
    pub summary: String,
    pub signals: JsonValue,
}

impl Report {
    pub fn to_json(&self) -> JsonValue {
        json!({
            "level": self.level.as_str(),
            "mark": self.level.mark(),
            "summary": self.summary,
            "signals": self.signals,
        })
    }
}

/// 订阅路径要长成 URL 路径的样子：只留安全字符，长度截断，缺斜杠就补。
pub fn safe_path(value: &str) -> String {
    let trimmed: String = value
        .chars()
        .filter(|ch| {
            ch.is_ascii_alphanumeric()
                || matches!(ch, '/' | '-' | '_' | '.' | '~' | '%' | '?' | '=')
        })
        .take(160)
        .collect();
    let path = String::from(trimmed.trim_start_matches('/'));
    format!("/{path}")
}

fn control_path() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.subsec_nanos())
        .unwrap_or_default();
    format!("/cfsub-probe-{nanos:x}")
}

/// 本机对外地址。优先问公网 echo，问不到就退化成内核选路得到的网卡地址；
/// 两者都拿到时一起用来比对，因为 echo 可能回 v6 而解析记录是 v4。
async fn self_ips(fetcher: &Fetcher) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for url in ["https://ifconfig.me/ip", "https://api.ipify.org"] {
        let Ok(response) = fetcher.get(url).await else {
            continue;
        };
        let text = String::from_utf8_lossy(&response.bytes).trim().to_string();
        if text.parse::<std::net::IpAddr>().is_ok() {
            out.push(text);
            break;
        }
    }
    if let Some(local) = primary_local_ip() {
        if !out.iter().any(|ip| *ip == local) {
            out.push(local);
        }
    }
    out
}

/// 不发包，只让内核挑一条出路，拿到本机对外网卡地址。
fn primary_local_ip() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect(("1.1.1.1", 80)).ok()?;
    let addr = socket.local_addr().ok()?.ip();
    if addr.is_loopback() {
        None
    } else {
        Some(addr.to_string())
    }
}

/// 从解析记录里挑出这个域名的地址，以及看起来是同类的其它候选域名。
async fn read_records(fetcher: &Fetcher, token: &str, origin: &str, extra: &mut Extra) {
    let zone = parent_zone(origin).unwrap_or(origin);
    let Ok(items) = cloudflare::records(fetcher, token, zone).await else {
        return;
    };
    let mut candidates: Vec<(String, String)> = Vec::new();
    for item in items {
        let name = item["name"]
            .as_str()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let kind = item["type"]
            .as_str()
            .unwrap_or_default()
            .to_ascii_uppercase();
        let content = item["content"].as_str().unwrap_or_default().to_string();
        if !matches!(kind.as_str(), "A" | "AAAA") || content.is_empty() {
            continue;
        }
        if name == origin {
            extra.record = Some(content.clone());
            extra.proxied = item["proxied"].as_bool();
            continue;
        }
        if item["proxied"].as_bool() == Some(true) {
            candidates.push((name, content));
        }
    }
    // 源站域名常常是同一套命名（uscfxp / hkcfxp），把同后缀的排在前面。
    let head = origin.split('.').next().unwrap_or_default();
    let tail = if head.len() >= 3 {
        head[head.len() - 3..].to_string()
    } else {
        head.to_string()
    };
    candidates.sort_by_key(|(name, _)| {
        u8::from(
            !name
                .split('.')
                .next()
                .is_some_and(|label| label.ends_with(&tail)),
        )
    });
    candidates.truncate(3);
    extra.alternatives = candidates;
}

/// 走一遍探测。`cf_token` 为空时只看 HTTP 响应，不碰 Cloudflare。
pub async fn check(fetcher: &Fetcher, origin: &str, path: &str, cf_token: Option<&str>) -> Report {
    let origin = match normalize_host(origin, "回源域名") {
        Ok(value) => value,
        Err(error) => {
            return Report {
                level: Level::Dead,
                summary: error.to_string(),
                signals: json!({}),
            };
        }
    };
    let path = safe_path(path);
    let base = format!("https://{origin}");
    let target_url = format!("{base}{path}");
    let control_url = format!("{base}{}", control_path());
    let root_url = format!("{base}/");
    let results = tokio::join!(
        fetcher.get(&target_url),
        fetcher.get(&control_url),
        fetcher.get(&root_url),
    );
    let observation = |result: Result<FetchResponse, FetchError>| match result {
        Ok(response) => Observation::of(&response),
        Err(error) => Observation::failed(&error),
    };
    let target = observation(results.0);
    let control = observation(results.1);
    let root = observation(results.2);
    let mut extra = Extra {
        origin: origin.clone(),
        path: path.clone(),
        ..Default::default()
    };
    if let Some(token) = cf_token.filter(|value| !value.is_empty()) {
        read_records(fetcher, token, &origin, &mut extra).await;
        if extra.record.is_some() {
            extra.self_ips = self_ips(fetcher).await;
        }
    }
    let (level, summary) = judge(&target, &control, &root, &extra);
    let signals = json!({
        "origin": origin,
        "path": path,
        "target": target.to_json(),
        "control": control.to_json(),
        "root": root.to_json(),
        "record": extra.record,
        "proxied": extra.proxied,
        "self_ips": extra.self_ips,
        "alternatives": extra
            .alternatives
            .iter()
            .map(|(name, addr)| json!({ "name": name, "address": addr }))
            .collect::<Vec<_>>(),
    });
    Report {
        level,
        summary,
        signals,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn web(status: u16) -> Observation {
        Observation {
            status,
            server: "nginx".into(),
            body_len: 146,
            web_page: true,
            note: String::new(),
        }
    }

    fn bare(status: u16) -> Observation {
        Observation {
            status,
            ..Default::default()
        }
    }

    fn extra(record: Option<&str>, self_ips: &[&str]) -> Extra {
        Extra {
            origin: "uscfxp.example.com".into(),
            path: "/sakisaki".into(),
            record: record.map(ToString::to_string),
            proxied: record.map(|_| true),
            self_ips: self_ips.iter().map(|ip| (*ip).to_string()).collect(),
            alternatives: vec![("hkcfxp.example.com".into(), "203.0.113.9".into())],
        }
    }

    #[test]
    fn the_panel_box_alone_is_not_evidence_of_a_dead_origin() {
        // 被证伪的旧结论：记录指向跑面板的机器也可能是正当配置——Cloudflare 的
        // Origin Rules 能按主机名把回源重写到代理端口，免费套餐就支持。
        let (level, text) = judge(
            &bare(404),
            &bare(404),
            &bare(404),
            &extra(Some("198.51.100.7"), &["198.51.100.7"]),
        );
        assert_eq!(level, Level::Unknown, "同机不能单独判死: {text}");
        assert!(
            text.contains("Origin Rules"),
            "要提示可能是转发配置: {text}"
        );
    }

    #[test]
    fn a_web_page_leaking_through_still_counts_as_dead() {
        // 源站的网页错误页透出来，说明这个主机名的回源落在网站上而不是代理端口
        let (level, text) = judge(
            &web(404),
            &web(404),
            &web(302),
            &extra(Some("198.51.100.7"), &["198.51.100.7"]),
        );
        assert_eq!(level, Level::Dead, "有网页指纹就是反证: {text}");
        assert!(
            text.contains("hkcfxp.example.com"),
            "要给出可换的候选: {text}"
        );
    }

    #[test]
    fn a_website_root_with_a_missing_path_is_dead() {
        let other = extra(Some("203.0.113.1"), &["198.51.100.7"]);
        let (level, text) = judge(&bare(404), &bare(404), &web(200), &other);
        assert_eq!(level, Level::Dead);
        assert!(
            text.contains("根路径是一个网站"),
            "要说清是网站不是代理: {text}"
        );
    }

    #[test]
    fn an_unfingerprinted_404_stays_unknown() {
        // 换对服务器之后就是这个样子：xray 对探测回空正文 404，没有网页指纹。
        let (level, _) = judge(
            &bare(404),
            &bare(404),
            &bare(404),
            &extra(Some("203.0.113.1"), &["198.51.100.7"]),
        );
        assert_eq!(level, Level::Unknown, "没有反证就不能阻断用户");
    }

    #[test]
    fn a_proxy_rejecting_the_probe_counts_as_live() {
        for status in [400u16, 401, 403, 405, 426, 101, 200] {
            let (level, text) = judge(&bare(status), &bare(404), &bare(404), &extra(None, &[]));
            assert_eq!(level, Level::Live, "HTTP {status} 说明有程序在应答: {text}");
        }
    }

    #[test]
    fn unreachable_or_cf_broken_origin_is_dead() {
        let gone = Observation {
            status: 0,
            note: "网络请求失败".into(),
            ..Default::default()
        };
        let (level, text) = judge(&gone, &bare(404), &bare(404), &extra(None, &[]));
        assert_eq!(level, Level::Dead);
        assert!(text.contains("连不上"), "{text}");
        for status in [521u16, 522, 523, 524, 530] {
            let (level, _) = judge(&bare(status), &bare(404), &bare(200), &extra(None, &[]));
            assert_eq!(level, Level::Dead, "HTTP {status} 是 Cloudflare 连不到源站");
        }
    }

    #[test]
    fn a_web_page_on_a_rejected_status_is_not_praised_as_live() {
        // nginx 回 403 网页时不能算「代理在应答」，否则体检就白做了。
        let (level, _) = judge(
            &web(403),
            &web(404),
            &web(200),
            &extra(Some("203.0.113.1"), &[]),
        );
        assert_ne!(level, Level::Live);
    }

    #[test]
    fn a_web_page_on_the_node_path_is_not_praised_as_live() {
        // CI 实测：探 example.com 的根路径拿到 200 + 577 字节 HTML，
        // 这是网站而不是代理入站，不能报成「有应答」让用户以为配对了。
        let (level, text) = judge(&web(200), &web(404), &web(200), &extra(None, &[]));
        assert_eq!(level, Level::Unknown, "{text}");
        assert!(text.contains("网页"), "要指出这是网站: {text}");
    }

    #[test]
    fn paths_are_shaped_before_they_reach_the_url() {
        assert_eq!(safe_path("sakisaki"), "/sakisaki");
        assert_eq!(safe_path("/v2ray?x=1"), "/v2ray?x=1");
        assert_eq!(safe_path("/a b/../c"), "/ab/../c");
        assert_eq!(safe_path(""), "/");
        assert_eq!(safe_path("///"), "/");
        assert_eq!(safe_path("/x#@y"), "/xy");
        assert_eq!(safe_path("javascript:alert(1)"), "/javascriptalert1");
        assert_eq!(
            safe_path(&format!("/{}", "a".repeat(300))),
            format!("/{}", "a".repeat(159)),
            "长度要截住，且斜杠本身计入"
        );
    }

    #[test]
    fn control_paths_vary_so_a_cached_page_cannot_answer_for_us() {
        assert!(control_path().starts_with("/cfsub-probe-"));
    }
}
