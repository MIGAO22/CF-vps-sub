//! Cloudflare 侧：API 令牌库与 DNS 记录写入。
//!
//! 用途只有一个——让 AxisNow 端点域名能完成所有权验证和证书 DCV 委托，
//! 这两步都要往用户的 DNS 里加记录。手动做容易漏，且 DCV 记录删掉后
//! 90 天证书续不上、提供商节点会集体变红，所以在这里自动补齐并允许复用多把令牌。

use crate::fetch::{Fetcher, header_map};
use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

pub const API_BASE: &str = "https://api.cloudflare.com/client/v4";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CfToken {
    pub uuid: String,
    pub label: String,
    pub token: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CfFile {
    pub tokens: Vec<CfToken>,
}

/// 令牌清单。同一把令牌重复保存只更新备注，避免列表里出现若干条一模一样的末 4 位。
#[derive(Debug, Clone)]
pub struct CfStore {
    path: PathBuf,
    inner: Arc<RwLock<CfFile>>,
}

impl CfStore {
    pub fn new(path: PathBuf) -> Self {
        let file = if path.as_os_str().is_empty() {
            CfFile::default()
        } else {
            fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str::<CfFile>(&text).ok())
                .unwrap_or_default()
        };
        Self {
            path,
            inner: Arc::new(RwLock::new(file)),
        }
    }

    /// 给设置页看的列表，绝不含密钥本身。
    pub fn list(&self) -> Vec<JsonValue> {
        let guard = self.inner.read().unwrap_or_else(|error| error.into_inner());
        guard
            .tokens
            .iter()
            .map(|item| {
                json!({
                    "uuid": item.uuid,
                    "label": item.label,
                    "tail": tail(&item.token),
                    "created_at": item.created_at,
                })
            })
            .collect()
    }

    pub fn count(&self) -> usize {
        self.inner
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .tokens
            .len()
    }

    /// 按 uuid 取密钥；不传则用最近保存的一把。
    pub fn token(&self, uuid: Option<&str>) -> Option<String> {
        let guard = self.inner.read().unwrap_or_else(|error| error.into_inner());
        match uuid.filter(|value| !value.is_empty()) {
            Some(uuid) => guard
                .tokens
                .iter()
                .find(|item| item.uuid == uuid)
                .map(|item| item.token.clone()),
            None => guard.tokens.last().map(|item| item.token.clone()),
        }
    }

    pub fn put(&self, label: &str, token: &str) -> anyhow::Result<CfToken> {
        if self.path.as_os_str().is_empty() {
            anyhow::bail!("状态目录未配置，Cloudflare 令牌无法持久化");
        }
        let token = token.trim();
        if token.is_empty() || token.len() > 512 || token.chars().any(char::is_control) {
            anyhow::bail!("Cloudflare API 令牌无效");
        }
        let label = {
            let raw = label.trim();
            let clipped: String = raw.chars().take(40).collect();
            if clipped.is_empty() {
                format!("令牌 {}", tail(token))
            } else {
                clipped
            }
        };
        // 落盘必须在锁外做：persist 走的是 self.read()，持写锁时再取读锁会自死锁。
        let (entry, file) = {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(|error| error.into_inner());
            if let Some(existing) = guard.tokens.iter_mut().find(|item| item.token == token) {
                existing.label = label.clone();
                (existing.clone(), guard.clone())
            } else {
                let entry = CfToken {
                    uuid: new_uuid(),
                    label,
                    token: token.to_string(),
                    created_at: chrono_now(),
                };
                guard.tokens.push(entry.clone());
                (entry.clone(), guard.clone())
            }
        };
        persist(&self.path, &file)?;
        Ok(entry)
    }

    pub fn remove(&self, uuid: &str) -> anyhow::Result<bool> {
        let (removed, file) = {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(|error| error.into_inner());
            let before = guard.tokens.len();
            guard.tokens.retain(|item| item.uuid != uuid);
            (guard.tokens.len() != before, guard.clone())
        };
        if removed {
            persist(&self.path, &file)?;
        }
        Ok(removed)
    }
}

fn tail(token: &str) -> String {
    token
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

/// 对外只暴露末 4 位，供页面确认存的是哪一把。
pub fn tail_of(token: &str) -> String {
    tail(token)
}

fn new_uuid() -> String {
    // 只做本地条目标识，用不到密码学强度；避免为此再引一个依赖。
    let a: u128 = rand::random();
    let b: u128 = rand::random();
    format!("{a:032x}{b:032x}")[..32].to_string()
}

fn chrono_now() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs().to_string())
        .unwrap_or_default()
}

fn persist(path: &Path, file: &CfFile) -> anyhow::Result<()> {
    let parent = path.parent().unwrap_or(path);
    if !parent.as_os_str().is_empty() {
        fs::create_dir_all(parent)
            .map_err(|error| anyhow::anyhow!("无法创建密钥目录 {}: {error}", parent.display()))?;
    }
    let bytes = serde_json::to_vec(file)?;
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    let mut handle = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&tmp)
        .map_err(|error| anyhow::anyhow!("无法写入临时密钥文件: {error}"))?;
    handle.write_all(&bytes)?;
    handle.sync_all()?;
    drop(handle);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&tmp, path).map_err(|error| anyhow::anyhow!("无法替换密钥文件: {error}"))?;
    Ok(())
}

/// `cfaxn.example.com` 的 zone 是 `example.com`。取最长匹配，避免把
/// `a.example.co.uk` 误配到 `example.co`。
pub fn zone_for(domain: &str, zones: &[String]) -> Option<String> {
    let domain = domain.trim().to_ascii_lowercase();
    let mut best: Option<String> = None;
    for zone in zones {
        let zone = zone.trim().to_ascii_lowercase();
        if zone.is_empty() {
            continue;
        }
        let covered = domain == zone || domain.ends_with(&format!(".{zone}"));
        if covered
            && best
                .as_ref()
                .is_none_or(|current| zone.len() > current.len())
        {
            best = Some(zone);
        }
    }
    best
}

fn auth_headers(token: &str) -> reqwest::header::HeaderMap {
    header_map(&[
        ("Accept", "application/json"),
        ("Content-Type", "application/json"),
        ("Authorization", &format!("Bearer {token}")),
    ])
}

async fn call(
    fetcher: &Fetcher,
    method: reqwest::Method,
    path: &str,
    token: &str,
    body: Option<&JsonValue>,
) -> Result<JsonValue, String> {
    let url = format!("{API_BASE}{path}");
    let payload = body.map(|value| value.to_string()).unwrap_or_default();
    let response = fetcher
        .send_json(method, &url, auth_headers(token), payload.as_bytes())
        .await
        .map_err(|error| format!("请求 Cloudflare 失败: {error}"))?;
    let text = String::from_utf8_lossy(&response.bytes).to_string();
    let parsed: JsonValue = serde_json::from_str(&text)
        .map_err(|_| format!("Cloudflare 返回了非 JSON 内容（HTTP {}）", response.status))?;
    if parsed["success"].as_bool() != Some(true) {
        let message = parsed["errors"]
            .get(0)
            .and_then(|item| item["message"].as_str())
            .unwrap_or("未知错误");
        return Err(format!("Cloudflare 拒绝请求: {message}"));
    }
    Ok(parsed)
}

/// 验证令牌可用，并列出它能操作的区域名。只回区域名，不回账户细节。
pub async fn probe(fetcher: &Fetcher, token: &str) -> Result<Vec<String>, String> {
    call(
        fetcher,
        reqwest::Method::GET,
        "/user/tokens/verify",
        token,
        None,
    )
    .await?;
    let zones = call(
        fetcher,
        reqwest::Method::GET,
        "/zones?per_page=50",
        token,
        None,
    )
    .await?;
    Ok(zones["result"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|zone| zone["name"].as_str().map(ToString::to_string))
        .collect())
}

/// 列出区域内的解析记录，供回源体检回答「这个域名到底指到哪台机器」。
/// 只回原始条目，筛选逻辑留在调用方，方便按不同目的复用。
pub async fn records(fetcher: &Fetcher, token: &str, zone: &str) -> Result<Vec<JsonValue>, String> {
    let id = zone_id(fetcher, token, zone).await?;
    let listed = call(
        fetcher,
        reqwest::Method::GET,
        &format!("/zones/{id}/dns_records?per_page=100"),
        token,
        None,
    )
    .await?;
    Ok(listed["result"].as_array().cloned().unwrap_or_default())
}

async fn zone_id(fetcher: &Fetcher, token: &str, zone: &str) -> Result<String, String> {
    let encoded = urlencoding(zone);
    let found = call(
        fetcher,
        reqwest::Method::GET,
        &format!("/zones?name={encoded}"),
        token,
        None,
    )
    .await?;
    found["result"]
        .get(0)
        .and_then(|item| item["id"].as_str())
        .map(ToString::to_string)
        .ok_or_else(|| format!("令牌无权访问区域 {zone}"))
}

fn urlencoding(value: &str) -> String {
    value
        .bytes()
        .flat_map(|byte| {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_') {
                vec![(byte as char).to_string()]
            } else {
                vec![format!("%{byte:02X}")]
            }
        })
        .collect()
}

/// 幂等写入一条 DNS 记录：已存在同名同值就跳过，同名不同值时报错而不是悄悄覆盖，
/// 因为 `_acme-challenge` 上可能挂着用户自己的验证记录。
pub async fn ensure_record(
    fetcher: &Fetcher,
    token: &str,
    zone: &str,
    record_type: &str,
    name: &str,
    content: &str,
) -> Result<&'static str, String> {
    let id = zone_id(fetcher, token, zone).await?;
    let query = format!(
        "/zones/{id}/dns_records?type={}&name={}",
        urlencoding(record_type),
        urlencoding(name)
    );
    let listed = call(fetcher, reqwest::Method::GET, &query, token, None).await?;
    let existing = listed["result"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|item| item["content"].as_str().map(ToString::to_string))
        .collect::<Vec<_>>();
    if existing.iter().any(|item| item == content) {
        return Ok("已存在");
    }
    if !existing.is_empty() {
        return Err(format!(
            "{name} 上已有 {record_type} 记录（{}），需要先手动清掉",
            existing.join(", ")
        ));
    }
    let body = json!({
        "type": record_type,
        "name": name,
        "content": content,
        "ttl": 120,
        // DCV 与所有权验证记录必须是纯解析记录，被 CF 代理后外部查不到目标值。
        "proxied": false,
    });
    call(
        fetcher,
        reqwest::Method::POST,
        &format!("/zones/{id}/dns_records"),
        token,
        Some(&body),
    )
    .await?;
    Ok("已添加")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(name: &str) -> CfStore {
        let path =
            std::env::temp_dir().join(format!("cf-vps-sub-cf-{}-{name}.json", std::process::id()));
        let _ = fs::remove_file(&path);
        CfStore::new(path)
    }

    #[test]
    fn picks_the_longest_matching_zone() {
        let zones = vec![
            "loc.cc".to_string(),
            "1100.loc.cc".to_string(),
            "example.com".to_string(),
        ];
        assert_eq!(
            zone_for("cfaxn.1100.loc.cc", &zones).as_deref(),
            Some("1100.loc.cc"),
            "同时托管 loc.cc 和 1100.loc.cc 时要选更精确的那个"
        );
        assert_eq!(
            zone_for("example.com", &zones).as_deref(),
            Some("example.com")
        );
        assert_eq!(
            zone_for("deep.sub.example.com", &zones).as_deref(),
            Some("example.com")
        );
        assert_eq!(zone_for("other.org", &zones), None);
        // 后缀必须整段对齐，不能让 evil-example.com 冒充 example.com
        assert_eq!(zone_for("evil-example.com", &zones), None);
        assert_eq!(zone_for("", &zones), None);
    }

    #[test]
    fn dedupes_by_token_and_never_lists_the_secret() {
        let store = store("dedupe");
        let first = store.put("", "cfut_abcdef123456").unwrap();
        let second = store.put("备用", "cfut_abcdef123456").unwrap();
        assert_eq!(first.uuid, second.uuid, "同一把令牌不该产生两条记录");
        assert_eq!(store.count(), 1);
        assert_eq!(store.list()[0]["label"], "备用");
        assert_eq!(store.list()[0]["tail"], "3456");
        let dumped = serde_json::to_string(&store.list()).unwrap();
        assert!(!dumped.contains("cfut_abcdef"), "列表接口泄露了完整令牌");
        assert_eq!(store.token(None).unwrap(), "cfut_abcdef123456");
        assert_eq!(store.token(Some(&first.uuid)).unwrap(), "cfut_abcdef123456");
        assert!(store.token(Some("missing")).is_none());
        assert!(store.remove(&first.uuid).unwrap());
        assert_eq!(store.count(), 0);
        let _ = fs::remove_file(store.path);
    }

    #[test]
    fn rejects_blank_and_control_characters() {
        let store = store("invalid");
        assert!(store.put("x", "   ").is_err());
        assert!(store.put("x", "bad\nvalue").is_err());
        let _ = fs::remove_file(store.path);
    }
}
