use crate::{
    catalog,
    config::Config,
    fetch::{FetchError, Fetcher, decode_text, header_map},
    market::MarketStore,
    options::{ALL_IP_SOURCES, DEFAULT_IP_URL, IpSource, IspFilters, Options},
};
use futures_util::StreamExt;
use md5::Digest as Md5Digest;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    net::IpAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Mutex as AsyncMutex, watch};
use tracing::warn;

const VPS789_API: &str = "https://www.vps789.com/public/sum/cfIpApi";
const BESTPROXY_ENDPOINTS: [&str; 3] = [
    "https://ipdb.api.030101.xyz/?type=bestproxy&country=true",
    "https://raw.githubusercontent.com/ymyuuu/IPDB/main/BestProxy/bestproxy%26country.txt",
    "https://raw.githubusercontent.com/ymyuuu/IPDB/main/BestProxy/bestproxy.txt",
];
const MAX_LEGACY_URLS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceEntry {
    pub ip: String,
    pub port: Option<u16>,
    pub name: Option<String>,
    pub isp: Option<String>,
    pub colo: Option<String>,
}

impl SourceEntry {
    pub fn new(ip: impl Into<String>) -> Self {
        Self {
            ip: ip.into(),
            port: None,
            name: None,
            isp: None,
            colo: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SourceBatch {
    pub entries: Vec<SourceEntry>,
    pub legacy: bool,
}

#[derive(Debug, Clone)]
pub struct LoadedSources {
    pub batches: Vec<SourceBatch>,
    pub truncated: bool,
}

#[derive(Debug, Clone)]
pub struct Sources {
    config: Arc<Config>,
    fetcher: Fetcher,
    vps789: Arc<Vps789Cache>,
    market: MarketStore,
}

#[derive(Debug, Serialize, Clone)]
pub struct Attempt {
    pub attempt: u8,
    pub ms: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<usize>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mitigated: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Vps789Result {
    pub data: Option<Value>,
    pub source: &'static str,
    pub detail: Vec<Attempt>,
}

#[derive(Debug, Serialize)]
pub struct Vps789Status {
    pub cached: bool,
    pub source: &'static str,
    pub age_secs: Option<u64>,
}

#[derive(Debug)]
struct CacheInner {
    data: Option<Value>,
    fetched_at: Option<Instant>,
}

struct InflightGuard {
    inflight: Arc<Mutex<bool>>,
    changed: watch::Sender<u64>,
}

impl Drop for InflightGuard {
    fn drop(&mut self) {
        let mut inflight = self
            .inflight
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        *inflight = false;
        drop(inflight);
        let _ = self.changed.send_replace(1);
    }
}

#[derive(Debug)]
pub struct Vps789Cache {
    config: Arc<Config>,
    fetcher: Fetcher,
    inner: AsyncMutex<CacheInner>,
    inflight: Arc<Mutex<bool>>,
    changed: watch::Sender<u64>,
}

impl Vps789Cache {
    pub fn new(config: Arc<Config>, fetcher: Fetcher) -> Self {
        Self {
            config,
            fetcher,
            inner: AsyncMutex::new(CacheInner {
                data: None,
                fetched_at: None,
            }),
            inflight: Arc::new(Mutex::new(false)),
            changed: watch::channel(0).0,
        }
    }

    pub async fn load(&self, fresh: bool) -> Vps789Result {
        loop {
            let mut changed = self.changed.subscribe();
            let should_refresh = {
                let inner = self.inner.lock().await;
                if !fresh && inner.data.is_some() {
                    if let Some(at) = inner.fetched_at {
                        if at.elapsed() < self.config.vps789_cache_ttl {
                            return Vps789Result {
                                data: inner.data.clone(),
                                source: "cache",
                                detail: Vec::new(),
                            };
                        }
                    }
                }
                let mut inflight = self
                    .inflight
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                if !*inflight {
                    *inflight = true;
                    true
                } else {
                    false
                }
            };
            if should_refresh {
                let _guard = InflightGuard {
                    inflight: self.inflight.clone(),
                    changed: self.changed.clone(),
                };
                return self.refresh().await;
            }
            let _ = changed.changed().await;
        }
    }

    async fn refresh(&self) -> Vps789Result {
        let mut detail = Vec::new();
        let mut live_data = None;
        for attempt in 1..=2 {
            let started = Instant::now();
            let response = self
                .fetcher
                .get_with_headers(
                    VPS789_API,
                    header_map(&[
                        ("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36"),
                        ("Accept", "application/json, text/plain, */*"),
                        ("Accept-Language", "zh-CN,zh;q=0.9"),
                        ("Referer", "https://www.vps789.com/"),
                    ]),
                )
                .await;
            match response {
                Ok(response) => {
                    let mitigated = response
                        .headers
                        .get("cf-mitigated")
                        .and_then(|value| value.to_str().ok())
                        .unwrap_or_default()
                        .to_string();
                    let mut info = Attempt {
                        attempt,
                        ms: started.elapsed().as_millis(),
                        status: Some(response.status.as_u16()),
                        bytes: Some(response.bytes.len()),
                        mitigated,
                        head: None,
                        code: None,
                        error: None,
                    };
                    if !response.status.is_success() {
                        info.head = Some(preview(&decode_text(&response.bytes)));
                        detail.push(info);
                    } else {
                        match serde_json::from_slice::<Vps789Payload>(&response.bytes) {
                            Ok(payload) if payload.code == 0 && payload.data.is_some() => {
                                live_data = payload.data;
                                detail.push(info);
                                break;
                            }
                            Ok(payload) => {
                                info.code = Some(payload.code);
                                detail.push(info);
                            }
                            Err(_) => {
                                info.head = Some(preview(&decode_text(&response.bytes)));
                                detail.push(info);
                            }
                        }
                    }
                }
                Err(error) => detail.push(Attempt {
                    attempt,
                    ms: started.elapsed().as_millis(),
                    status: None,
                    bytes: None,
                    mitigated: String::new(),
                    head: None,
                    code: None,
                    error: Some(error.to_string()),
                }),
            }
            if attempt == 1 {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }

        let (data, source) = if let Some(data) = live_data {
            let mut inner = self.inner.lock().await;
            inner.data = Some(data.clone());
            inner.fetched_at = Some(Instant::now());
            drop(inner);
            (Some(data), "live")
        } else {
            let inner = self.inner.lock().await;
            let data = inner.data.clone();
            drop(inner);
            let source = if data.is_some() {
                "stale-cache"
            } else {
                "none"
            };
            warn!(source, detail = ?detail, "vps789 抓取失败");
            (data, source)
        };
        Vps789Result {
            data,
            source,
            detail,
        }
    }

    pub async fn status(&self) -> Vps789Status {
        let inner = self.inner.lock().await;
        let (source, age_secs) = match (inner.data.is_some(), inner.fetched_at) {
            (true, Some(at)) => ("cache", Some(at.elapsed().as_secs())),
            (true, None) => ("stale-cache", None),
            (false, _) => ("none", None),
        };
        Vps789Status {
            cached: inner.data.is_some(),
            source,
            age_secs,
        }
    }
}

#[derive(Debug, Deserialize)]
struct Vps789Payload {
    code: i64,
    data: Option<Value>,
}

impl Sources {
    pub fn new(config: Arc<Config>, fetcher: Fetcher, market: MarketStore) -> Self {
        let vps789 = Arc::new(Vps789Cache::new(config.clone(), fetcher.clone()));
        Self {
            config,
            fetcher,
            vps789,
            market,
        }
    }

    pub async fn load(&self, options: &Options) -> LoadedSources {
        let mut batches = Vec::new();
        let mut total = 0usize;
        let mut truncated = false;
        let mut push = |mut entries: Vec<SourceEntry>, legacy: bool| {
            if entries.is_empty() {
                return;
            }
            let remaining = self.config.max_source_entries.saturating_sub(total);
            if entries.len() > remaining {
                truncated = true;
            }
            entries.truncate(remaining);
            total += entries.len();
            if !entries.is_empty() {
                batches.push(SourceBatch { entries, legacy });
            }
        };

        if options.use_legacy_sources {
            if options.legacy.epi {
                match self.load_dynamic(&options.filters).await {
                    Ok(list) => push(list, false),
                    Err(error) => warn!(source = "epi", %error, "获取优选 IP 失败"),
                }
            }
            if options.legacy.egi {
                match self.load_legacy(&options.legacy.piu).await {
                    Ok(list) => push(list, true),
                    Err(error) => warn!(source = "egi", %error, "获取旧版优选 IP 失败"),
                }
            }
        } else {
            let selected = ALL_IP_SOURCES
                .iter()
                .copied()
                .filter(|source| options.ip_sources.contains(source))
                .map(|source| async move {
                    let result = match source {
                        IpSource::Default => self.load_default(Some(DEFAULT_IP_URL)).await,
                        IpSource::Vvhan => self.load_vvhan().await,
                        IpSource::Hostmonit => self.load_hostmonit().await,
                        IpSource::Bestproxy => self.load_bestproxy().await,
                        IpSource::Dynamic => self.load_dynamic(&options.filters).await,
                        IpSource::Axisnow => self.load_axisnow(),
                        IpSource::Market => Ok(self.load_market()),
                        _ => {
                            let info = catalog::IP_SOURCES
                                .iter()
                                .find(|info| info.key == source.key())
                                .expect("IP 来源目录有效");
                            self.load_ip_list_source(
                                info.label,
                                info.url.expect("聚合源必须有 URL"),
                            )
                            .await
                        }
                    };
                    (source, result)
                });
            let results = futures_util::stream::iter(selected)
                .buffered(8)
                .collect::<Vec<_>>()
                .await;
            for (source, result) in results {
                match result {
                    Ok(list) => push(list, false),
                    Err(error) => warn!(?source, %error, "获取优选 IP 失败"),
                }
            }
        }
        LoadedSources { batches, truncated }
    }

    pub async fn refresh_vps789(&self) -> Vps789Result {
        self.vps789.load(true).await
    }

    pub async fn probe_bestproxy(&self) -> Vec<serde_json::Value> {
        let mut results = Vec::new();
        for endpoint in BESTPROXY_ENDPOINTS {
            match self.fetcher.success_text(endpoint).await {
                Ok(text) => results.push(serde_json::json!({
                    "url": endpoint,
                    "ok": true,
                    "count": parse_bestproxy_text(&text).len(),
                })),
                Err(error) => results.push(serde_json::json!({
                    "url": endpoint,
                    "ok": false,
                    "error": error.to_string(),
                })),
            }
        }
        results
    }

    pub async fn vps789_status(&self) -> Vps789Status {
        self.vps789.status().await
    }

    async fn load_default(&self, custom: Option<&str>) -> Result<Vec<SourceEntry>, FetchError> {
        let url = custom.unwrap_or(DEFAULT_IP_URL);
        let text = self.fetcher.success_text(url).await?;
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for line in text.lines() {
            let Some(entry) = parse_address_line(line) else {
                continue;
            };
            let key = (entry.ip.clone(), entry.port);
            if seen.insert(key) {
                entries.push(entry);
            }
            if entries.len() >= self.config.max_source_entries {
                break;
            }
        }
        Ok(entries)
    }

    async fn load_ip_list_source(
        &self,
        label: &str,
        url: &str,
    ) -> Result<Vec<SourceEntry>, FetchError> {
        let text = self.fetcher.success_text(url).await?;
        let mut entries = parse_ip_list_text(&text);
        for entry in &mut entries {
            if entry.name.is_none() {
                entry.name = Some(format!("{label}_{}", entry.ip));
            }
        }
        entries.truncate(self.config.max_source_entries);
        Ok(entries)
    }

    async fn load_vvhan(&self) -> Result<Vec<SourceEntry>, FetchError> {
        let result = self.vps789.load(false).await;
        let Some(data) = result.data else {
            return Err(FetchError::InvalidUrl(format!(
                "vps789 无数据 ({})",
                result.source
            )));
        };
        let mut entries = Vec::new();
        for (code, isp) in [("CT", "电信"), ("CU", "联通"), ("CM", "移动")] {
            let Some(items) = data.get(code).and_then(Value::as_array) else {
                continue;
            };
            for item in items {
                let Some(ip) = item.get("ip").and_then(Value::as_str) else {
                    continue;
                };
                let Ok(ip) = normalize_host(ip) else {
                    continue;
                };
                let mut entry = SourceEntry::new(ip.clone());
                entry.port = Some(443);
                entry.name = Some(format!("{isp}_{ip}"));
                entries.push(entry);
                if entries.len() >= self.config.max_source_entries {
                    return Ok(entries);
                }
            }
        }
        Ok(entries)
    }

    async fn load_hostmonit(&self) -> Result<Vec<SourceEntry>, FetchError> {
        let result = self.vps789.load(false).await;
        let Some(data) = result.data else {
            return Err(FetchError::InvalidUrl(format!(
                "vps789 无数据 ({})",
                result.source
            )));
        };
        let Some(items) = data.get("AllAvg").and_then(Value::as_array) else {
            return Ok(Vec::new());
        };
        let mut entries = Vec::new();
        for item in items {
            let Some(ip) = item.get("ip").and_then(Value::as_str) else {
                continue;
            };
            let Ok(ip) = normalize_host(ip) else {
                continue;
            };
            let latency = item.get("avgScore").and_then(Value::as_f64).unwrap_or(0.0);
            let latency = format_number(latency);
            let mut entry = SourceEntry::new(ip.clone());
            entry.port = Some(443);
            entry.name = Some(format!("CF优选_{latency}分_{ip}"));
            entries.push(entry);
            if entries.len() >= self.config.max_source_entries {
                break;
            }
        }
        Ok(entries)
    }

    async fn load_bestproxy(&self) -> Result<Vec<SourceEntry>, FetchError> {
        let mut last_error = None;
        for endpoint in BESTPROXY_ENDPOINTS {
            match self.fetcher.success_text(endpoint).await {
                Ok(text) => {
                    let mut entries = parse_bestproxy_text(&text);
                    if !entries.is_empty() {
                        entries.truncate(self.config.max_source_entries);
                        return Ok(entries);
                    }
                }
                Err(error) => last_error = Some(error),
            }
        }
        Err(last_error.unwrap_or(FetchError::InvalidUrl("反代 IP 源为空".into())))
    }

    async fn load_dynamic(&self, filters: &IspFilters) -> Result<Vec<SourceEntry>, FetchError> {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .to_string();
        let inner = format!(
            "{:x}",
            md5::Md5::digest(self.config.dynamic_token.as_bytes())
        );
        let key = format!(
            "{:x}",
            md5::Md5::digest(format!("{inner}{}{time}", self.config.dynamic_secret).as_bytes())
        );
        let mut url = url::Url::parse(&self.config.dynamic_api)
            .map_err(|_| FetchError::InvalidUrl("dynamic API 无效".into()))?;
        url.query_pairs_mut()
            .append_pair("key", &key)
            .append_pair("time", &time);
        let payload: DynamicPayload = self.fetcher.success_json(url.as_str()).await?;
        let Some(groups) = payload.data else {
            return Ok(Vec::new());
        };
        let mut entries = Vec::new();
        for (key, isp) in [
            ("ctcc", "电信"),
            ("cucc", "联通"),
            ("cmcc", "移动"),
            ("bgp", "多线"),
            ("ipv6", "IPv6"),
        ] {
            let ipv6_group = key == "ipv6";
            if ipv6_group && !filters.ipv6 || !ipv6_group && !filters.ipv4 {
                continue;
            }
            if isp == "移动" && !filters.mobile
                || isp == "联通" && !filters.unicom
                || isp == "电信" && !filters.telecom
            {
                continue;
            }
            let Some(info) = groups.get(key).map(|group| &group.info) else {
                continue;
            };
            let mut index = 0usize;
            for item in info {
                let Ok(ip) = item.ip.parse::<IpAddr>() else {
                    continue;
                };
                if ipv6_group != ip.is_ipv6() {
                    continue;
                }
                index += 1;
                let mut entry = SourceEntry::new(ip.to_string());
                entry.isp = Some(isp.to_string());
                entry.colo = Some(format!("{index:02}"));
                entries.push(entry);
                if entries.len() >= self.config.max_source_entries {
                    return Ok(entries);
                }
            }
        }
        Ok(entries)
    }

    /// 调度域是 AxisNow 的权威域名，三网择优发生在客户端解析的那一刻，
    /// VPS 抓取它没有任何意义，所以这里只把配置展开成节点，不发请求。
    fn load_axisnow(&self) -> Result<Vec<SourceEntry>, FetchError> {
        if self.config.axisnow_hosts.is_empty() {
            return Err(FetchError::InvalidUrl("未配置 CF_SUB_AXISNOW_HOSTS".into()));
        }
        let entries = self
            .config
            .axisnow_hosts
            .iter()
            .map(|host| {
                let mut entry = SourceEntry::new(host.clone());
                entry.port = Some(443);
                entry.name = Some("三网优选".to_string());
                entry
            })
            .collect();
        Ok(entries)
    }

    /// 边缘市场里已选的提供商调度域。同样不发请求，节点归属哪个提供商写在名字里，
    /// 客户端按 `AxisNow-` 前缀整组切换。
    fn load_market(&self) -> Vec<SourceEntry> {
        self.market
            .entries()
            .into_iter()
            .map(|(domain, label)| {
                let mut entry = SourceEntry::new(domain);
                entry.port = Some(443);
                entry.name = Some(label);
                entry
            })
            .collect()
    }

    async fn load_legacy(&self, value: &str) -> Result<Vec<SourceEntry>, FetchError> {
        let value = value.trim();
        if value.to_ascii_lowercase().starts_with("https://")
            || value.to_ascii_lowercase().starts_with("http://")
        {
            return self.load_address_url(value, 443).await;
        }
        if value.contains('\n') {
            let tokens = value
                .split(['\t', '\r', '\n', ',', '"', '\''])
                .map(str::trim)
                .filter(|token| !token.is_empty());
            let mut urls = Vec::new();
            let mut lines = Vec::new();
            for token in tokens {
                let lower = token.to_ascii_lowercase();
                if lower.starts_with("https://") || lower.starts_with("http://") {
                    urls.push(token.to_string());
                } else if !lower.contains("://")
                    || lower.starts_with("vless://")
                    || lower.starts_with("trojan://")
                    || lower.starts_with("vmess://")
                {
                    lines.push(token.to_string());
                }
            }
            let mut entries = parse_address_lines(&lines);
            entries.truncate(self.config.max_source_entries);
            if urls.len() > MAX_LEGACY_URLS {
                warn!(
                    count = urls.len(),
                    limit = MAX_LEGACY_URLS,
                    "旧版 IP 源 URL 过多，已截断"
                );
            }
            for url in urls.into_iter().take(MAX_LEGACY_URLS) {
                let remaining = self.config.max_source_entries.saturating_sub(entries.len());
                if remaining == 0 {
                    break;
                }
                match self.load_address_url(&url, 443).await {
                    Ok(mut list) => {
                        list.truncate(remaining);
                        entries.extend(list);
                    }
                    Err(error) => warn!(%error, "旧版 IP 源抓取失败"),
                }
            }
            return Ok(entries);
        }
        self.load_default(Some(value)).await
    }

    async fn load_address_url(
        &self,
        url: &str,
        default_port: u16,
    ) -> Result<Vec<SourceEntry>, FetchError> {
        let parsed =
            url::Url::parse(url).map_err(|_| FetchError::InvalidUrl("列表 URL 无效".into()))?;
        let port = parsed
            .query_pairs()
            .find(|(key, _)| key == "port")
            .and_then(|(_, value)| value.parse::<u16>().ok())
            .filter(|port| *port > 0)
            .unwrap_or(default_port);
        let text = self.fetcher.success_text(url).await?;
        let mut entries = parse_address_text(&text, port);
        entries.truncate(self.config.max_source_entries);
        Ok(entries)
    }
}

#[derive(Debug, Deserialize)]
struct DynamicPayload {
    data: Option<HashMap<String, DynamicGroup>>,
}

#[derive(Debug, Deserialize)]
struct DynamicGroup {
    #[serde(default)]
    info: Vec<DynamicEntry>,
}

#[derive(Debug, Deserialize)]
struct DynamicEntry {
    #[serde(default)]
    ip: String,
}

pub fn parse_address_lines(lines: &[String]) -> Vec<SourceEntry> {
    lines
        .iter()
        .filter_map(|line| parse_address_line(line))
        .collect()
}

pub fn parse_address_line(line: &str) -> Option<SourceEntry> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    if let Some(entry) = parse_proxy_link(line) {
        return Some(entry);
    }
    let (host_part, remark) = match line.split_once('#') {
        Some((host, remark)) => (host.trim(), Some(remark.trim().to_string())),
        None => (line, None),
    };
    let host_part = host_part.trim();
    let (host, port) = if host_part.starts_with('[') {
        let end = host_part.find(']')?;
        let host = &host_part[1..end];
        let rest = &host_part[end + 1..];
        let port = if rest.is_empty() {
            None
        } else {
            Some(
                rest.strip_prefix(':')?
                    .parse::<u16>()
                    .ok()
                    .filter(|value| *value > 0)?,
            )
        };
        (host, port)
    } else if host_part.parse::<IpAddr>().is_ok() {
        (host_part, None)
    } else if let Some((host, port)) = host_part.rsplit_once(':') {
        let port = port.parse::<u16>().ok().filter(|value| *value > 0)?;
        (host, Some(port))
    } else {
        (host_part, None)
    };
    let ip = normalize_host(host).ok()?;
    Some(SourceEntry {
        ip,
        port,
        name: remark.filter(|value| !value.is_empty()),
        isp: None,
        colo: None,
    })
}

fn parse_proxy_link(line: &str) -> Option<SourceEntry> {
    let url = url::Url::parse(line).ok()?;
    if !matches!(url.scheme(), "vless" | "trojan" | "vmess") {
        return None;
    }
    let host = url.host()?.to_string();
    let port = url.port().or_else(|| {
        url.query_pairs()
            .find(|(key, _)| key == "port")
            .and_then(|(_, value)| value.parse().ok())
    });
    let remark = url.fragment().map(str::to_string);
    Some(SourceEntry {
        ip: host,
        port,
        name: remark,
        isp: None,
        colo: None,
    })
}

pub fn parse_address_text(text: &str, default_port: u16) -> Vec<SourceEntry> {
    let normalized = text.trim_start_matches('\u{feff}');
    let lines = normalized
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    let is_csv = lines.len() > 1 && lines[0].contains(',');
    if !is_csv {
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for line in lines {
            let Some(mut entry) = parse_address_line(line) else {
                continue;
            };
            if entry.port.is_none() {
                entry.port = Some(default_port);
            }
            let key = (entry.ip.clone(), entry.port);
            if seen.insert(key) {
                entries.push(entry);
            }
        }
        return entries;
    }

    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(normalized.as_bytes());
    let records = reader.records().filter_map(Result::ok).collect::<Vec<_>>();
    let Some(header) = records.first() else {
        return Vec::new();
    };
    let headers = header.iter().map(|value| value.trim()).collect::<Vec<_>>();
    let mut entries = Vec::new();
    if let (Some(ip_idx), Some(port_idx), Some(colo_idx)) = (
        headers.iter().position(|value| *value == "IP地址"),
        headers.iter().position(|value| *value == "端口"),
        headers.iter().position(|value| *value == "数据中心"),
    ) {
        let remark_idx = headers
            .iter()
            .position(|value| *value == "国家")
            .or_else(|| headers.iter().position(|value| *value == "城市"))
            .unwrap_or(colo_idx);
        let tls_idx = headers.iter().position(|value| *value == "TLS");
        for record in records.iter().skip(1) {
            if tls_idx.is_some_and(|index| {
                record
                    .get(index)
                    .is_none_or(|value| !value.eq_ignore_ascii_case("true"))
            }) {
                continue;
            }
            let (Some(ip), Some(port), Some(remark)) = (
                record
                    .get(ip_idx)
                    .and_then(|value| normalize_host(value).ok()),
                record
                    .get(port_idx)
                    .and_then(|value| value.parse::<u16>().ok())
                    .filter(|value| *value > 0),
                record.get(remark_idx),
            ) else {
                continue;
            };
            entries.push(SourceEntry {
                ip,
                port: Some(port),
                name: Some(remark.to_string()),
                isp: None,
                colo: None,
            });
        }
    } else if let (Some(ip_idx), Some(delay_idx), Some(speed_idx)) = (
        headers.iter().position(|value| value.contains("IP")),
        headers.iter().position(|value| value.contains("延迟")),
        headers.iter().position(|value| value.contains("下载速度")),
    ) {
        for record in records.iter().skip(1) {
            let (Some(ip), Some(delay), Some(speed)) = (
                record
                    .get(ip_idx)
                    .and_then(|value| normalize_host(value).ok()),
                record.get(delay_idx),
                record.get(speed_idx),
            ) else {
                continue;
            };
            entries.push(SourceEntry {
                ip,
                port: Some(default_port),
                name: Some(format!("CF优选 {delay}ms {speed}MB/s")),
                isp: None,
                colo: None,
            });
        }
    }
    entries
}

pub fn parse_ip_list_text(text: &str) -> Vec<SourceEntry> {
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    for line in text.lines() {
        let Some(entry) = parse_address_line(line) else {
            continue;
        };
        if entry.ip.parse::<IpAddr>().is_err() {
            continue;
        }
        let key = (entry.ip.clone(), entry.port);
        if seen.insert(key) {
            entries.push(entry);
        }
    }
    entries
}

pub fn parse_bestproxy_text(text: &str) -> Vec<SourceEntry> {
    let mut entries = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (ip, region) = match line.rsplit_once('#') {
            Some((ip, region)) => (ip.trim(), region.trim()),
            None => (line, ""),
        };
        let Some(ip) = normalize_host(ip)
            .ok()
            .and_then(|value| value.parse::<IpAddr>().ok())
        else {
            continue;
        };
        let ip = ip.to_string();
        let name = if region.is_empty() {
            format!("反代IP_{ip}")
        } else {
            format!("反代IP_{region}_{ip}")
        };
        entries.push(SourceEntry {
            ip,
            port: Some(443),
            name: Some(name),
            isp: None,
            colo: None,
        });
    }
    entries
}

fn normalize_host(value: &str) -> Result<String, ()> {
    let value = value.trim().trim_matches(['[', ']']);
    if value.is_empty() || value.chars().any(char::is_control) {
        return Err(());
    }
    if let Ok(ip) = value.parse::<IpAddr>() {
        return Ok(ip.to_string());
    }
    if url::Host::parse(value).is_ok() {
        return Ok(value.to_string());
    }
    Err(())
}

fn preview(text: &str) -> String {
    text.chars()
        .take(120)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_address_variants() {
        let entry = parse_address_line("1.1.1.1:2053#香港").unwrap();
        assert_eq!(entry.ip, "1.1.1.1");
        assert_eq!(entry.port, Some(2053));
        assert_eq!(entry.name.as_deref(), Some("香港"));

        let entry = parse_address_line("[2606:4700:4700::1111]:443#IPv6").unwrap();
        assert_eq!(entry.ip, "2606:4700:4700::1111");
        assert_eq!(entry.port, Some(443));
        assert_eq!(
            parse_address_line("2606:4700:4700::1111").unwrap().port,
            None
        );
        assert_eq!(
            parse_address_line("example.com:8443").unwrap().port,
            Some(8443)
        );
        assert!(parse_address_line("https://example.com/not-a-node").is_none());
    }

    #[test]
    fn parses_proxy_links_from_legacy_lists() {
        let entry = parse_address_line("vless://id@1.1.1.1:443?type=ws#test").unwrap();
        assert_eq!(entry.ip, "1.1.1.1");
        assert_eq!(entry.port, Some(443));
        assert_eq!(entry.name.as_deref(), Some("test"));
    }

    #[test]
    fn parses_csv_and_plain_lists() {
        let csv = "IP地址,端口,国家,数据中心,TLS\n1.1.1.1,443,香港,HKG,true\n2.2.2.2,443,日本,NRT,false\n";
        let entries = parse_address_text(csv, 443);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name.as_deref(), Some("香港"));

        let speed = "IP,延迟,下载速度\n2606:4700:4700::1111,12.3,45.6\n";
        let entries = parse_address_text(speed, 8443);
        assert_eq!(entries[0].ip, "2606:4700:4700::1111");
        assert_eq!(entries[0].port, Some(8443));
        assert_eq!(entries[0].name.as_deref(), Some("CF优选 12.3ms 45.6MB/s"));
    }

    #[test]
    fn ip_list_parser_skips_metadata_domains_and_duplicates() {
        let entries = parse_ip_list_text(
            "ipv4.list.updated.at#Upd20261129\n104.18.35.20:2083#Canada\n172.64.155.243:8443#Japan\n104.18.35.20:2083#duplicate\n2606:4700:4700::1111\n",
        );
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].port, Some(2083));
        assert_eq!(entries[2].ip, "2606:4700:4700::1111");
        assert_eq!(entries[2].port, None);
    }

    #[test]
    fn bestproxy_rejects_non_ip_lines() {
        let entries = parse_bestproxy_text(
            "<html>error</html>\n1.1.1.1#香港\ninvalid\n[2606:4700:4700::1111]#IPv6\n",
        );
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name.as_deref(), Some("反代IP_香港_1.1.1.1"));
        assert_eq!(entries[1].ip, "2606:4700:4700::1111");
    }
}
