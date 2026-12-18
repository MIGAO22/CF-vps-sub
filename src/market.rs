use crate::axisnow::{API_BASE, BROWSER_UA};
use crate::error::{AppError, AppResult};
use crate::fetch::{Fetcher, header_map};
use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tracing::warn;

/// 主页上「AxisNow 提供商」分组的固定名称，客户端里按它整组切换线路。
pub const GROUP_NAME: &str = "AxisNow提供商";
/// 提供商节点的名称前缀，分组筛选靠它，也用于去重判定。
pub const NODE_PREFIX: &str = "AxisNow-";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Listing {
    pub uuid: String,
    #[serde(default)]
    pub tenant_name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub invite_code: String,
    #[serde(default)]
    pub website: String,
    /// 每月免费流量额度，单位 MB；quota_mode 为 unlimited 时忽略
    #[serde(default)]
    pub default_quota_mb: Option<u64>,
    #[serde(default)]
    pub default_quota_mode: String,
    #[serde(default)]
    pub subscribed_count: u64,
    #[serde(default)]
    pub cname_domains: Vec<CnameDomain>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CnameDomain {
    #[serde(default)]
    pub domain: String,
    #[serde(default)]
    pub dns_domain_uuid: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SavedProvider {
    pub uuid: String,
    pub tenant_name: String,
    /// 订阅返回或市场列出的调度域，节点生成只用这份本地副本，
    /// 避免每次拉订阅都要请求 AxisNow。
    pub domains: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MarketFile {
    pub providers: Vec<SavedProvider>,
}

#[derive(Debug, Clone)]
pub struct MarketStore {
    path: PathBuf,
    inner: Arc<RwLock<MarketFile>>,
}

impl MarketStore {
    pub fn new(path: PathBuf) -> Self {
        let file = if path.as_os_str().is_empty() {
            MarketFile::default()
        } else {
            fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str::<MarketFile>(&text).ok())
                .unwrap_or_default()
        };
        Self {
            path,
            inner: Arc::new(RwLock::new(file)),
        }
    }

    /// 所有已选提供商的调度域，按加入顺序去重。
    pub fn hosts(&self) -> Vec<String> {
        let mut seen = Vec::new();
        let guard = self.inner.read().unwrap_or_else(|error| error.into_inner());
        for provider in &guard.providers {
            for domain in &provider.domains {
                if !seen.iter().any(|existing| existing == domain) {
                    seen.push(domain.clone());
                }
            }
        }
        seen
    }

    pub fn providers(&self) -> Vec<SavedProvider> {
        self.inner
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .providers
            .clone()
    }

    /// (调度域, 节点名前缀) 列表，节点名形如 `AxisNow-DeepEdge`，分组按前缀筛。
    /// 域名可能在多个提供商条目里重复，去重后保留首次出现的归属。
    pub fn entries(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        let guard = self.inner.read().unwrap_or_else(|error| error.into_inner());
        for provider in &guard.providers {
            let label = format!("{NODE_PREFIX}{}", provider.tenant_name);
            for domain in &provider.domains {
                if !out.iter().any(|(existing, _)| existing == domain) {
                    out.push((domain.clone(), label.clone()));
                }
            }
        }
        out
    }

    pub fn is_selected(&self, uuid: &str) -> bool {
        self.inner
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .providers
            .iter()
            .any(|provider| provider.uuid == uuid)
    }

    pub fn put(&self, provider: SavedProvider) -> anyhow::Result<()> {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(|error| error.into_inner());
        guard.providers.retain(|item| item.uuid != provider.uuid);
        guard.providers.push(provider);
        persist_market(&self.path, &guard)
    }

    pub fn remove(&self, uuid: &str) -> anyhow::Result<bool> {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(|error| error.into_inner());
        let before = guard.providers.len();
        guard.providers.retain(|item| item.uuid != uuid);
        let changed = guard.providers.len() != before;
        if changed {
            persist_market(&self.path, &guard)?;
        }
        Ok(changed)
    }
}

fn persist_market(path: &Path, file: &MarketFile) -> anyhow::Result<()> {
    if path.as_os_str().is_empty() {
        anyhow::bail!("未配置密钥存储目录，无法保存提供商选择");
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|error| anyhow::anyhow!("无法创建市场文件目录: {error}"))?;
        }
    }
    let bytes = serde_json::to_vec(file)?;
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    let mut handle = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&tmp)
        .map_err(|error| anyhow::anyhow!("无法写入临时市场文件: {error}"))?;
    handle.write_all(&bytes)?;
    handle.sync_all()?;
    drop(handle);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&tmp, path).map_err(|error| anyhow::anyhow!("无法替换市场文件: {error}"))?;
    Ok(())
}

/// 服务器到各提供商边缘的 ICMP ping 缓存。
///
/// AxisNow 的公开拨测接口（`probe-status`）目前所有条目 `avg_connect_latency` 都是 0，
/// 拿不到大陆探测值，只能自己测。注意这是**服务器视角**的链路，不等于用户本地到边缘
/// 的延迟，界面上必须写清楚，否则会被当成客户端实测值误读。
#[derive(Debug, Default)]
pub struct PingCache {
    inner: Mutex<HashMap<String, PingEntry>>,
}

#[derive(Debug, Clone, Copy)]
struct PingEntry {
    at: Instant,
    ms: Option<u32>,
}

const PING_TTL: Duration = Duration::from_secs(600);

impl PingCache {
    /// 命中且没过期才返回值，避免把几小时前的数字当现状展示。
    pub fn peek(&self, host: &str) -> Option<u32> {
        let guard = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        guard
            .get(host)
            .filter(|entry| entry.at.elapsed() < PING_TTL)
            .and_then(|entry| entry.ms)
    }

    /// 有新鲜的探测记录（无论成败）。用来区分「还在测」和「测过了但测不到」，
    /// 否则主机禁用 ICMP 时界面会永远显示测速中。
    pub fn known(&self, host: &str) -> bool {
        let guard = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        guard
            .get(host)
            .is_some_and(|entry| entry.at.elapsed() < PING_TTL)
    }

    pub fn stale(&self, host: &str) -> bool {
        let guard = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        match guard.get(host) {
            Some(entry) => entry.at.elapsed() >= PING_TTL,
            None => true,
        }
    }

    pub fn store(&self, host: &str, ms: Option<u32>) {
        self.inner
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(
                host.to_string(),
                PingEntry {
                    at: Instant::now(),
                    ms,
                },
            );
    }
}

/// 只允许纯主机名，且不能以 `-` 开头：ping 是外部命令，参数里不能混进选项。
pub fn safe_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && !host.starts_with('-')
        && host
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-'))
}

/// 解析 `rtt min/avg/max/mdev = 12.3/45.6/78.9/1.0 ms`，取 avg 向上取整。
pub fn parse_ping_avg(text: &str) -> Option<u32> {
    let line = text.lines().find(|line| line.contains("/avg/max/mdev"))?;
    let stats = line.split('=').nth(1)?.trim();
    let avg = stats.split('/').nth(1)?;
    avg.trim()
        .parse::<f64>()
        .ok()
        .map(|value| value.round() as u32)
}

pub async fn ping_rtt(host: &str) -> Option<u32> {
    if !safe_host(host) {
        return None;
    }
    let output = tokio::process::Command::new("ping")
        .args(["-c", "3", "-W", "2", host])
        .output()
        .await
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_ping_avg(&String::from_utf8_lossy(&output.stdout))
}

/// 市场列表是公开接口，但浏览器直连 api.axisnow.io 会被 CORS 挡住，
/// 而且每次都打外部也不好，所以由 VPS 代理并缓存十分钟。
#[derive(Debug, Default)]
pub struct MarketCache {
    inner: Mutex<Option<(Instant, Vec<Listing>)>>,
}

const CACHE_TTL: Duration = Duration::from_secs(600);

impl MarketCache {
    pub async fn list(&self, fetcher: &Fetcher) -> AppResult<Vec<Listing>> {
        if let Some((at, listings)) = self.inner.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            if at.elapsed() < CACHE_TTL {
                return Ok(listings);
            }
        }
        let url = format!("{API_BASE}/public/market-listings");
        let headers = header_map(&[("User-Agent", BROWSER_UA), ("Accept", "application/json")]);
        let response = fetcher
            .get_with_headers(&url, headers)
            .await
            .map_err(|error| {
                warn!(%error, "拉取边缘市场失败");
                AppError::bad_request("无法连接 AxisNow 边缘市场")
            })?;
        let parsed: JsonValue = serde_json::from_slice(&response.bytes)
            .map_err(|_| AppError::bad_request("边缘市场返回内容无法解析"))?;
        if parsed["success"].as_bool() != Some(true) {
            return Err(AppError::bad_request("边缘市场返回失败"));
        }
        let listings: Vec<Listing> = serde_json::from_value(parsed["result"].clone())
            .map_err(|_| AppError::bad_request("边缘市场数据结构不符"))?;
        *self.inner.lock().unwrap_or_else(|error| error.into_inner()) =
            Some((Instant::now(), listings.clone()));
        Ok(listings)
    }
}

/// 用邀请码订阅。需要令牌具备订阅权限（超级管理员）。
pub async fn subscribe(fetcher: &Fetcher, token: &str, code: &str) -> AppResult<JsonValue> {
    let url = format!("{API_BASE}/tenant_subscriptions");
    let body = json!({ "share_code": code }).to_string();
    let headers = header_map(&[
        ("User-Agent", BROWSER_UA),
        ("Accept", "application/json"),
        ("Content-Type", "application/json"),
        ("Authorization", &format!("Bearer {token}")),
    ]);
    let response = fetcher
        .post_json(&url, headers, body.as_bytes())
        .await
        .map_err(|error| {
            warn!(%error, "订阅请求失败");
            AppError::bad_request("无法连接 AxisNow")
        })?;
    let parsed: JsonValue = serde_json::from_slice(&response.bytes)
        .map_err(|_| AppError::bad_request("AxisNow 返回内容无法解析"))?;
    Ok(parsed)
}

/// 从节点名里挑出市场提供商那批。前缀是 `AxisNow-`，自己的调度域用「三网优选」，
/// 两者不会混在同一个分组里。
pub fn provider_members(names: &[String]) -> Vec<String> {
    names
        .iter()
        .filter(|name| name.starts_with(NODE_PREFIX))
        .cloned()
        .collect()
}

pub fn is_provider_node(name: &str) -> bool {
    name.starts_with(NODE_PREFIX)
}

pub fn quota_label(listing: &Listing) -> String {
    if listing.default_quota_mode.eq_ignore_ascii_case("unlimited") {
        return "不限流量".to_string();
    }
    match listing.default_quota_mb {
        None => "额度未知".to_string(),
        Some(mb) if mb >= 1024 * 1024 => format!("{} TB/月", mb as f64 / 1024.0 / 1024.0),
        Some(mb) if mb >= 1024 => format!("{} GB/月", mb / 1024),
        Some(mb) => format!("{} MB/月", mb),
    }
}

/// 提供商边缘的实测结论。共享的免费边缘经常「域名解析得到、TCP 也连上，但对这个端点
/// 域名提交的是租户私有 CA 签的证书」，客户端一律拒绝，节点显示 0/不通。
/// 只有拿端点域名做一次**校验证书链**的真握手才分得清，`-k` 探测会全部显示正常。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    /// 握手完成且证书可信，边缘认这个端点域名
    Reachable,
    /// 连上了但证书链不可信：私有 CA、自签或压根没配
    PrivateCa,
    /// 端口不通、超时、TLS 之外的问题
    Unreachable,
}

impl Edge {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reachable => "reachable",
            Self::PrivateCa => "private-ca",
            Self::Unreachable => "unreachable",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Reachable => "✅ 可用",
            Self::PrivateCa => "⚠️ 私有CA",
            Self::Unreachable => "❌ 不通",
        }
    }
}

/// 按握手结果分类。`status` 非 0 说明 TLS 已经建立（reqwest 只在证书校验通过后才会有响应），
/// 因此证书类错误只能来自 `error` 文本。
pub fn classify(status: u16, error: &str) -> Edge {
    if status != 0 {
        return Edge::Reachable;
    }
    let text = error.to_ascii_lowercase();
    const CERT_MARKERS: [&str; 7] = [
        "certificate",
        "cert",
        "unknown issuer",
        "handshake",
        "alert",
        "verify",
        "rustls",
    ];
    if CERT_MARKERS.iter().any(|marker| text.contains(marker)) {
        return Edge::PrivateCa;
    }
    Edge::Unreachable
}

#[derive(Debug, Clone, Copy)]
struct EdgeEntry {
    at: Instant,
    edge: Edge,
}

const EDGE_TTL: Duration = Duration::from_secs(900);

#[derive(Debug, Default)]
pub struct EdgeCache {
    inner: Mutex<HashMap<String, EdgeEntry>>,
}

impl EdgeCache {
    pub fn peek(&self, key: &str) -> Option<Edge> {
        let guard = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        guard
            .get(key)
            .filter(|entry| entry.at.elapsed() < EDGE_TTL)
            .map(|entry| entry.edge)
    }

    pub fn known(&self, key: &str) -> bool {
        let guard = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        guard
            .get(key)
            .is_some_and(|entry| entry.at.elapsed() < EDGE_TTL)
    }

    pub fn stale(&self, key: &str) -> bool {
        let guard = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        match guard.get(key) {
            Some(entry) => entry.at.elapsed() >= EDGE_TTL,
            None => true,
        }
    }

    pub fn store(&self, key: &str, edge: Edge) {
        self.inner
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(
                key.to_string(),
                EdgeEntry {
                    at: Instant::now(),
                    edge,
                },
            );
    }
}

/// 探测键把边缘域名和端点域名绑在一起：换端点域名等于换了一次 SNI，旧结论不能复用。
pub fn edge_key(host: &str, sni: &str) -> String {
    format!("{host}|{sni}")
}

/// 用端点域名作 SNI，固定连到边缘的某个地址做真握手。
/// 一个边缘域名常有多条 A 记录且分处不同国家，逐条试到有一条能用才算可用。
pub async fn verify_edge(fetcher: &Fetcher, host: &str, sni: &str) -> Edge {
    let Ok(addresses) = tokio::net::lookup_host((host, 443)).await else {
        return Edge::Unreachable;
    };
    let mut ips: Vec<IpAddr> = addresses.map(|entry| entry.ip()).collect();
    ips.sort();
    ips.dedup();
    let mut best = Edge::Unreachable;
    for ip in ips.into_iter().take(3) {
        let outcome = fetcher
            .get_pinned(&format!("https://{sni}/"), sni, ip, 443)
            .await;
        let verdict = match outcome {
            Ok(response) => classify(response.status.as_u16(), ""),
            Err(error) => classify(0, &error.to_string()),
        };
        match verdict {
            Edge::Reachable => return Edge::Reachable,
            Edge::PrivateCa => best = Edge::PrivateCa,
            Edge::Unreachable => {}
        }
    }
    best
}

#[cfg(test)]
mod edge_tests {
    use super::*;

    #[test]
    fn a_completed_handshake_is_reachable() {
        // reqwest 只有在证书链校验通过后才拿得到状态码，404 也算边缘认这个 SNI
        assert_eq!(classify(404, ""), Edge::Reachable);
        assert_eq!(classify(200, ""), Edge::Reachable);
    }

    #[test]
    fn an_untrusted_chain_is_called_private_ca() {
        assert_eq!(
            classify(0, "invalid peer certificate: UnknownIssuer"),
            Edge::PrivateCa
        );
        assert_eq!(
            classify(0, "error:0A000086::alert hand shake"),
            Edge::PrivateCa
        );
    }

    #[test]
    fn a_refused_port_is_not_blamed_on_certificates() {
        assert_eq!(
            classify(0, "tcp connect error: Connection refused"),
            Edge::Unreachable
        );
        assert_eq!(classify(0, "operation timed out"), Edge::Unreachable);
    }

    #[test]
    fn the_probe_key_follows_the_endpoint_domain() {
        assert_eq!(
            edge_key("a.alidns-2.com", "cfaxn.x.com"),
            "a.alidns-2.com|cfaxn.x.com"
        );
        let cache = EdgeCache::default();
        assert!(cache.stale("k"));
        cache.store("k", Edge::PrivateCa);
        assert_eq!(cache.peek("k"), Some(Edge::PrivateCa));
        assert!(cache.known("k"));
        assert!(!cache.stale("k"));
        assert_eq!(cache.peek("other"), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_avg_column_only() {
        let text = "PING 57ee4c21.alidns-2.com (43.248.172.135) 56(84) bytes of data.\n\
64 bytes from 43.248.172.135: icmp_seq=1 ttl=52 time=196 ms\n\
\n--- 57ee4c21.alidns-2.com ping statistics ---\n\
3 packets transmitted, 3 received, 0% packet loss, time 2003ms\n\
rtt min/avg/max/mdev = 196.737/201.287/205.837/4.550 ms\n";
        assert_eq!(parse_ping_avg(text), Some(201));
        // 小数点前是 min，不能取错列
        assert_ne!(parse_ping_avg(text), Some(197));
        assert_eq!(parse_ping_avg("no statistics here"), None);
        assert_eq!(parse_ping_avg("rtt min/avg/max/mdev = x/y/z/w ms"), None);
    }

    #[test]
    fn rejects_hosts_that_could_become_command_options() {
        assert!(safe_host("57ee4c21.alidns-2.com"));
        assert!(safe_host("43.248.172.135"));
        assert!(!safe_host("-c"));
        assert!(!safe_host("--help"));
        assert!(!safe_host("bad host"));
        assert!(!safe_host("bad;host"));
        assert!(!safe_host(""));
    }

    #[test]
    fn cache_reports_missing_and_failed_probes() {
        let cache = PingCache::default();
        assert!(cache.stale("a.example.com"));
        assert_eq!(cache.peek("a.example.com"), None);
        cache.store("a.example.com", Some(42));
        assert!(!cache.stale("a.example.com"));
        assert_eq!(cache.peek("a.example.com"), Some(42));
        // 测不到也要落一条，否则每次刷新市场列表都会重打一次
        cache.store("dead.example.com", None);
        assert!(!cache.stale("dead.example.com"));
        assert_eq!(cache.peek("dead.example.com"), None);
        // 测过但失败 = known 为真，界面据此显示「不可测」而不是一直「测速中」
        assert!(cache.known("dead.example.com"));
        assert!(!cache.known("a.example.com.nobody.polled"));
    }

    #[tokio::test]
    async fn unsafe_hosts_never_reach_the_ping_binary() {
        // 不合法主机名直接 None，不会 spawn 外部命令
        assert_eq!(ping_rtt("-c").await, None);
        assert_eq!(ping_rtt("").await, None);
        assert_eq!(ping_rtt("bad host;id").await, None);
    }
}
