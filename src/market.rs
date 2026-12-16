use crate::axisnow::{API_BASE, BROWSER_UA};
use crate::error::{AppError, AppResult};
use crate::fetch::{Fetcher, header_map};
use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};
use std::fs::{self, OpenOptions};
use std::io::Write;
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
