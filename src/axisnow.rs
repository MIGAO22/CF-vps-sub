use crate::fetch::{Fetcher, header_map};
use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};
use serde_yaml::{Mapping, Value as YamlValue};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use tracing::warn;

pub const API_BASE: &str = "https://api.axisnow.io/client/v1";

/// api.axisnow.io 前置的 Cloudflare 会对非浏览器 UA 下发 JS 人机验证，直接请求拿到的是
/// 403 挑战页而不是 JSON。默认 UA 在这个服务上不可用，必须伪装成浏览器。
pub const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                              (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct TokenFile {
    token: String,
}

/// AxisNow API 密钥。落在服务自己的状态目录里，不进 /etc/cf-vps-sub.env——
/// 那个文件是 systemd 的 EnvironmentFile，写进去会让订阅服务的进程环境凭空多一份密钥。
#[derive(Debug, Clone)]
pub struct TokenStore {
    path: PathBuf,
    inner: Arc<RwLock<Option<String>>>,
}

impl TokenStore {
    pub fn new(path: PathBuf) -> Self {
        let token = if path.as_os_str().is_empty() {
            None
        } else {
            fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str::<TokenFile>(&text).ok())
                .map(|stored| stored.token)
                .filter(|value| !value.is_empty())
        };
        Self {
            path,
            inner: Arc::new(RwLock::new(token)),
        }
    }

    pub fn token(&self) -> Option<String> {
        self.inner
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    /// 只回末 4 位，供设置页确认存的是哪一把。
    pub fn tail(&self) -> Option<String> {
        let token = self.token()?;
        let tail: String = token
            .chars()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        Some(tail)
    }

    pub fn set(&self, token: Option<&str>) -> anyhow::Result<()> {
        let cleaned = token.map(str::trim).filter(|value| !value.is_empty());
        if self.path.as_os_str().is_empty() {
            anyhow::bail!("未配置 CF_SUB_AXISNOW_STORE，密钥无法持久化");
        }
        match cleaned {
            None => {
                if self.path.exists() {
                    fs::remove_file(&self.path)
                        .map_err(|error| anyhow::anyhow!("无法删除密钥文件: {error}"))?;
                }
            }
            Some(value) => persist(&self.path, value)?,
        }
        *self
            .inner
            .write()
            .unwrap_or_else(|error| error.into_inner()) = cleaned.map(ToString::to_string);
        Ok(())
    }
}

fn persist(path: &Path, token: &str) -> anyhow::Result<()> {
    let parent = path.parent().unwrap_or(path);
    if !parent.as_os_str().is_empty() {
        fs::create_dir_all(parent)
            .map_err(|error| anyhow::anyhow!("无法创建密钥目录 {}: {error}", parent.display()))?;
    }
    let bytes = serde_json::to_vec(&TokenFile {
        token: token.to_string(),
    })?;
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&tmp)
        .map_err(|error| anyhow::anyhow!("无法写入临时密钥文件: {error}"))?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&tmp, path).map_err(|error| anyhow::anyhow!("无法替换密钥文件: {error}"))?;
    Ok(())
}

/// 连通性测试。返回值只含状态与令牌名称，绝不回显密钥本身。
pub async fn verify(fetcher: &Fetcher, token: &str) -> JsonValue {
    let url = format!("{API_BASE}/api_tokens_verifications");
    let auth = format!("Bearer {token}");
    let headers = header_map(&[
        ("User-Agent", BROWSER_UA),
        ("Accept", "application/json"),
        ("Authorization", auth.as_str()),
    ]);
    let response = match fetcher.get_with_headers(&url, headers).await {
        Ok(response) => response,
        Err(error) => {
            warn!(%error, "AxisNow 连通测试请求失败");
            return json!({ "ok": false, "reason": "无法连接 AxisNow API" });
        }
    };
    let text = String::from_utf8_lossy(&response.bytes).to_string();
    let Ok(parsed) = serde_json::from_str::<JsonValue>(&text) else {
        return json!({
            "ok": false,
            "reason": format!("返回不是 JSON（HTTP {}），可能被风控拦截", response.status.as_u16())
        });
    };
    if parsed["success"].as_bool() == Some(true) {
        let result = &parsed["result"];
        return json!({
            "ok": true,
            "name": result["name"],
            "status": result["status"],
            "expiration": result["expiration_time"],
        });
    }
    json!({
        "ok": false,
        "code": parsed["errors"][0]["code"],
        "reason": "令牌无效、已过期，或来源 IP 不在允许范围",
    })
}

/// 供「配置回源 / 生成证书」两个按钮复用的 AxisNow 调用。
/// 全部走浏览器 UA 并解析 `{success, errors[], result}` 信封；错误只带说明，不带令牌。
async fn api(
    fetcher: &Fetcher,
    method: reqwest::Method,
    path: &str,
    token: &str,
    body: Option<&JsonValue>,
) -> Result<JsonValue, String> {
    let url = format!("{API_BASE}{path}");
    let auth = format!("Bearer {token}");
    let headers = header_map(&[
        ("User-Agent", BROWSER_UA),
        ("Accept", "application/json"),
        ("Content-Type", "application/json"),
        ("Authorization", auth.as_str()),
    ]);
    let payload = body.map(|value| value.to_string()).unwrap_or_default();
    let response = match method {
        reqwest::Method::GET => fetcher.get_with_headers(&url, headers).await,
        _ => {
            fetcher
                .send_json(method, &url, headers, payload.as_bytes())
                .await
        }
    }
    .map_err(|error| format!("请求 AxisNow 失败: {error}"))?;
    let text = String::from_utf8_lossy(&response.bytes).to_string();
    let parsed: JsonValue = serde_json::from_str(&text).map_err(|_| {
        format!(
            "AxisNow 返回不是 JSON（HTTP {}），可能被风控拦截",
            response.status.as_u16()
        )
    })?;
    if parsed["success"].as_bool() != Some(true) {
        let message = parsed["errors"]
            .get(0)
            .and_then(|item| item["message"].as_str())
            .unwrap_or("未知错误");
        return Err(format!("AxisNow 拒绝请求: {message}"));
    }
    Ok(parsed["result"].clone())
}

/// 证书能不能覆盖这个域名：精确同名，或 SAN 里有 `*.父域` 且域名正好是它的一级子域。
pub fn cert_covers(subjects: &[String], domain: &str) -> bool {
    let domain = domain.trim().to_ascii_lowercase();
    subjects.iter().any(|entry| {
        let entry = entry.trim().to_ascii_lowercase();
        if entry == domain {
            return true;
        }
        if let Some(wildcard) = entry.strip_prefix("*.") {
            match domain.strip_suffix(wildcard) {
                // `cfaxn.1100.loc.cc` 命中 `*.1100.loc.cc`；`a.b.1100.loc.cc` 不算，
                // 泛域名证书只覆盖一级子域。
                Some(prefix) => prefix.ends_with('.') && !prefix[..prefix.len() - 1].contains('.'),
                None => false,
            }
        } else {
            false
        }
    })
}

/// 端点域名 `cfaxn.1100.loc.cc` 申请泛域名证书时用上一级 `1100.loc.cc`，
/// 一张证书覆盖该子树里以后所有端点域名，DCV 记录也只用一条。
pub fn certificate_scope(domain: &str) -> Option<String> {
    let domain = domain.trim().to_ascii_lowercase();
    let at = domain.find('.')?;
    let parent = &domain[at + 1..];
    if parent.is_empty() || !parent.contains('.') {
        return None;
    }
    Some(parent.to_string())
}

pub async fn find_verification(
    fetcher: &Fetcher,
    token: &str,
    domain: &str,
) -> Result<Option<JsonValue>, String> {
    let result = api(
        fetcher,
        reqwest::Method::POST,
        "/endpoints/domain_verifications/filter",
        token,
        Some(&json!({ "page": 1, "per_page": 50 })),
    )
    .await?;
    Ok(result
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .find(|item| item["domain"].as_str() == Some(domain)))
}

pub async fn create_verification(
    fetcher: &Fetcher,
    token: &str,
    domain: &str,
) -> Result<JsonValue, String> {
    api(
        fetcher,
        reqwest::Method::POST,
        "/endpoints/domain_verifications",
        token,
        Some(&json!({ "domain": domain, "mode": "create" })),
    )
    .await
}

pub async fn endpoint_uuid(
    fetcher: &Fetcher,
    token: &str,
    domain: &str,
) -> Result<Option<String>, String> {
    Ok(endpoint_entity(fetcher, token, domain)
        .await?
        .and_then(|item| item["uuid"].as_str().map(ToString::to_string)))
}

/// 按访问域名取出端点实体本体。换回源时要用它读现有 conf 再整体 PUT 回去，
/// 只拿 uuid 的话改不动，面板就会把「端点已存在」误当成「回源已经对了」。
pub async fn endpoint_entity(
    fetcher: &Fetcher,
    token: &str,
    domain: &str,
) -> Result<Option<JsonValue>, String> {
    let result = api(
        fetcher,
        reqwest::Method::GET,
        "/endpoints/entities?per_page=100",
        token,
        None,
    )
    .await?;
    Ok(result
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .find(|item| {
            item["conf"]["client_address"]["address"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .any(|entry| entry.as_str() == Some(domain))
        }))
}

/// 把已有端点的回源指向换掉，其余字段原样送回。`servers.ip` 这个字段名虽然带 ip，
/// 实测填域名 AxisNow 也会按域名去连，和创建时保持一致。
pub async fn set_endpoint_origin(
    fetcher: &Fetcher,
    token: &str,
    entity: &JsonValue,
    domain: &str,
    origin: &str,
) -> Result<(), String> {
    let uuid = entity["uuid"]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "AxisNow 端点缺少 uuid".to_string())?;
    let conf = &entity["conf"];
    let mut addresses = conf["client_address"]["address"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if addresses.is_empty() {
        addresses.push(json!(domain));
    }
    // 更新体必须和创建体同形：`conf` 里 origin 与 routes 二选一，把 GET 回来的
    // 整份 conf 回填会同时带上 routes，AxisNow 直接报 `'conf' validation failed: 'not' failed`。
    // 只读字段（version/cfg_time/referenced_count/cert/traffic_ingress…）也一样不能回送。
    let mut next_conf = json!({
        "client_address": { "type": "address", "address": addresses },
        "listen": conf["listen"].clone(),
        "origin": {
            "address": { "type": "address", "address": { "servers": [{ "ip": origin }] } },
            "protocol": conf["origin"]["protocol"].as_str().unwrap_or("https"),
            "host": origin,
            "port": conf["origin"]["port"].as_i64().unwrap_or(443)
        }
    });
    if !conf["proxy"].is_null() {
        next_conf["proxy"] = conf["proxy"].clone();
    }
    if next_conf["listen"].is_null() {
        next_conf["listen"] = json!({ "http_ports": ["80"], "https_ports": ["443"] });
    }
    let body = json!({
        "type": entity["type"].as_str().unwrap_or("http"),
        "name": entity["name"].clone(),
        "description": entity["description"].clone(),
        "conf": next_conf,
    });
    api(
        fetcher,
        reqwest::Method::PUT,
        &format!("/endpoints/entities/{uuid}"),
        token,
        Some(&body),
    )
    .await?;
    Ok(())
}

pub async fn create_endpoint(
    fetcher: &Fetcher,
    token: &str,
    domain: &str,
    origin: &str,
) -> Result<String, String> {
    let body = json!({
        "type": "http",
        "name": format!("cf-vps-sub {domain}"),
        "description": "CF-vps-sub 自动创建：经 AxisNow 边缘回源",
        "conf": {
            "client_address": { "type": "address", "address": [domain] },
            "listen": { "http_ports": ["80"], "https_ports": ["443"] },
            "origin": {
                "address": { "type": "address", "address": { "servers": [{ "ip": origin }] } },
                "protocol": "https",
                // 回源 Host 必须等于源站域名，留空会沿用访问域名，边缘拿端点域名去问
                // Cloudflare，源站找不到站点直接 502。
                "host": origin,
                "port": 443
            }
        }
    });
    let result = api(
        fetcher,
        reqwest::Method::POST,
        "/endpoints/entities",
        token,
        Some(&body),
    )
    .await?;
    result["uuid"]
        .as_str()
        .map(ToString::to_string)
        .ok_or_else(|| "AxisNow 没有返回端点 uuid".to_string())
}

pub async fn certificates(fetcher: &Fetcher, token: &str) -> Result<Vec<JsonValue>, String> {
    let result = api(
        fetcher,
        reqwest::Method::GET,
        "/certificates?per_page=100",
        token,
        None,
    )
    .await?;
    Ok(result.as_array().cloned().unwrap_or_default())
}

pub async fn apply_certificate(
    fetcher: &Fetcher,
    token: &str,
    scope: &str,
) -> Result<JsonValue, String> {
    api(
        fetcher,
        reqwest::Method::POST,
        "/certificates",
        token,
        Some(&json!({ "type": "application", "domain": scope })),
    )
    .await
}

pub async fn certificate_detail(
    fetcher: &Fetcher,
    token: &str,
    uuid: &str,
) -> Result<JsonValue, String> {
    api(
        fetcher,
        reqwest::Method::GET,
        &format!("/certificates/{uuid}"),
        token,
        None,
    )
    .await
}

pub async fn verify_dcv(fetcher: &Fetcher, token: &str, uuid: &str) -> Result<String, String> {
    let result = api(
        fetcher,
        reqwest::Method::POST,
        &format!("/dcv_delegations/{uuid}/verify"),
        token,
        Some(&json!({})),
    )
    .await?;
    Ok(result["status"].as_str().unwrap_or("unknown").to_string())
}

pub async fn retry_certificate(fetcher: &Fetcher, token: &str, uuid: &str) -> Result<(), String> {
    api(
        fetcher,
        reqwest::Method::POST,
        &format!("/certificates/{uuid}/retry"),
        token,
        Some(&json!({})),
    )
    .await?;
    Ok(())
}

/// mihomo 的「仅解析节点域名」配置。只写这三个键：`proxy-server-nameserver` 决定
/// 节点地址用哪台递归解析，`proxy-server-nameserver-policy` 把调度域单独定向，
/// `enable` 与内核默认值相同，显式写出以免整段被忽略。
/// 不写 enhanced-mode / fake-ip / nameserver / fallback，避免接管客户端的系统解析。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxisDns {
    pub hosts: Vec<String>,
    pub nameserver: String,
}

impl AxisDns {
    fn mapping(&self) -> Mapping {
        let mut dns = Mapping::new();
        dns.insert(YamlValue::String("enable".into()), YamlValue::Bool(true));
        dns.insert(
            YamlValue::String("proxy-server-nameserver".into()),
            YamlValue::Sequence(vec![YamlValue::String(self.nameserver.clone())]),
        );
        let mut policy = Mapping::new();
        for host in &self.hosts {
            policy.insert(
                YamlValue::String(host.clone()),
                YamlValue::String(self.nameserver.clone()),
            );
        }
        dns.insert(
            YamlValue::String("proxy-server-nameserver-policy".into()),
            YamlValue::Mapping(policy),
        );
        dns
    }

    /// 追加到 Clash 配置末尾的顶层 `dns:` 块。
    ///
    /// 顶层键的顺序不影响 YAML 语义，追加而不是插入 Mapping，是为了在没有配置调度域时
    /// 原样返回旧输出，保证升级后既有订阅链接逐字节不变。
    pub fn block(&self) -> String {
        let body = serde_yaml::to_string(&YamlValue::Mapping(self.mapping()))
            .expect("dns 段由字面量构成，序列化不会失败");
        let mut out = String::from("dns:\n");
        for line in body.lines() {
            if line.is_empty() {
                out.push('\n');
            } else {
                out.push_str("  ");
                out.push_str(line);
                out.push('\n');
            }
        }
        out
    }
}

/// 把 dns 段拼到 YAML 尾部；未启用时原样返回，避免任何格式漂移。
pub fn append_dns(yaml: String, dns: Option<&AxisDns>) -> String {
    let Some(dns) = dns else { return yaml };
    let mut out = yaml;
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&dns.block());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_cert_covers_only_one_level() {
        let subjects = vec!["1100.loc.cc".to_string(), "*.1100.loc.cc".to_string()];
        assert!(cert_covers(&subjects, "cfaxn.1100.loc.cc"));
        assert!(cert_covers(&subjects, "1100.loc.cc"));
        assert!(cert_covers(&subjects, "CFAXN.1100.loc.cc"));
        // 泛域名证书不覆盖多级子域，误判会让节点拿到 hostname mismatch
        assert!(!cert_covers(&subjects, "a.b.1100.loc.cc"));
        assert!(!cert_covers(&subjects, "evil-1100.loc.cc"));
        assert!(!cert_covers(&subjects, "other.example.com"));
        assert!(!cert_covers(&[], "cfaxn.1100.loc.cc"));
    }

    #[test]
    fn certificate_scope_walks_up_one_label() {
        assert_eq!(
            certificate_scope("cfaxn.1100.loc.cc").as_deref(),
            Some("1100.loc.cc")
        );
        assert_eq!(
            certificate_scope("a.b.example.com").as_deref(),
            Some("b.example.com")
        );
        assert_eq!(certificate_scope("localhost"), None);
        assert_eq!(certificate_scope("a.b"), None);
    }

    fn dns() -> AxisDns {
        AxisDns {
            hosts: vec!["cf3w.alidns-2.com".into(), "cf3w6.alidns-3.com".into()],
            nameserver: "223.5.5.5".into(),
        }
    }

    #[test]
    fn block_is_valid_yaml_with_only_the_node_resolution_keys() {
        let block = dns().block();
        let parsed: YamlValue = serde_yaml::from_str(&block).unwrap();
        let mapping = parsed["dns"].as_mapping().unwrap();
        let keys: Vec<&str> = mapping.keys().filter_map(YamlValue::as_str).collect();
        assert_eq!(
            keys,
            vec![
                "enable",
                "proxy-server-nameserver",
                "proxy-server-nameserver-policy"
            ]
        );
        assert!(block.contains("cf3w.alidns-2.com: 223.5.5.5"));
        assert!(block.contains("cf3w6.alidns-3.com: 223.5.5.5"));
        // 顶层键已逐字比对，enhanced-mode / fake-ip / nameserver / fallback 无处藏身
    }

    #[test]
    fn nameserver_accepts_doh_urls() {
        let mut dns = dns();
        dns.nameserver = "https://dns.alidns.com/dns-query".into();
        let parsed: YamlValue = serde_yaml::from_str(&dns.block()).unwrap();
        assert_eq!(
            parsed["dns"]["proxy-server-nameserver"][0].as_str(),
            Some("https://dns.alidns.com/dns-query")
        );
    }

    #[test]
    fn token_store_persists_masks_and_clears() {
        let path =
            std::env::temp_dir().join(format!("cf-vps-sub-axisnow-{}.json", std::process::id()));
        let _ = fs::remove_file(&path);

        let store = TokenStore::new(path.clone());
        assert!(store.token().is_none());
        assert!(store.tail().is_none());

        store.set(Some("abcdefgh-wxyz")).unwrap();
        assert_eq!(store.token().as_deref(), Some("abcdefgh-wxyz"));
        // 只暴露末 4 位，页面上看不到完整密钥
        assert_eq!(store.tail().as_deref(), Some("wxyz"));
        assert!(fs::read_to_string(&path).unwrap().contains("abcdefgh-wxyz"));

        let reloaded = TokenStore::new(path.clone());
        assert_eq!(reloaded.token().as_deref(), Some("abcdefgh-wxyz"));

        store.set(Some("   ")).unwrap();
        assert!(store.token().is_none());
        assert!(!path.exists());
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn empty_path_store_refuses_to_persist() {
        let store = TokenStore::new(PathBuf::new());
        assert!(store.set(Some("x")).is_err());
    }

    #[test]
    fn append_is_a_noop_when_disabled() {
        let yaml = "port: 7890\nproxies: []\n".to_string();
        assert_eq!(append_dns(yaml.clone(), None), yaml);
        let with = append_dns(yaml.clone(), Some(&dns()));
        assert!(with.starts_with(&yaml));
        assert!(with.ends_with("223.5.5.5\n"));
        // 拼接后整份文档必须仍可解析
        let parsed: YamlValue = serde_yaml::from_str(&with).unwrap();
        assert_eq!(parsed["port"].as_i64(), Some(7890));
        assert!(parsed["dns"]["enable"].as_bool() == Some(true));
    }
}
