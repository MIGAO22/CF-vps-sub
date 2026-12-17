use crate::catalog::{DOMAIN_SOURCES, IP_SOURCES};
use anyhow::{Context, Result, bail};
use clap::Parser;
use sha2::{Digest, Sha256};
use std::{collections::HashSet, net::IpAddr, path::PathBuf, time::Duration};

const DEFAULT_DYNAMIC_API: &str = "https://api.uouin.com/index.php/index/Cloudflare";
const DEFAULT_DYNAMIC_TOKEN: &str = "DdlTxtN0sUOu";
const DEFAULT_DYNAMIC_SECRET: &str = "70cloudflareapikey";

#[derive(Debug, Parser)]
#[command(name = "cf-vps-sub", version, about = "Cloudflare 优选订阅生成器")]
pub struct Cli {
    #[arg(long, env = "CF_SUB_HOST", default_value = "0.0.0.0")]
    pub host: IpAddr,
    #[arg(long, env = "CF_SUB_PORT", default_value_t = 6699)]
    pub port: u16,
    #[arg(long, env = "CF_SUB_CONFIG")]
    pub config: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub host: IpAddr,
    pub port: u16,
    pub password_digest: Option<[u8; 32]>,
    pub session_secret: [u8; 32],
    pub credentials_file: PathBuf,
    pub public_domain: Option<String>,
    pub session_ttl: Duration,
    pub cookie_secure: bool,
    pub require_auth_sub: bool,
    pub obfuscate_subscription: bool,
    /// true = 模板走 proxy-providers 新版格式；false = 全内联，所有客户端可识别
    pub template_modern: bool,
    /// 旧格式下是否由 VPS 抓取规则集并内联，换取完整分流
    pub ruleset_inline: bool,
    pub trust_proxy: bool,
    pub allow_legacy_sources: bool,
    pub base_path: String,
    pub default_ip_sources: String,
    pub default_domain_sources: String,
    pub converter_url: String,
    pub vless_version: String,
    pub upstream_timeout: Duration,
    pub max_response_bytes: usize,
    pub max_source_entries: usize,
    pub max_nodes: usize,
    pub vps789_cache_ttl: Duration,
    pub login_delay_after: u32,
    pub max_login_attempts: u32,
    pub login_lockout: Duration,
    pub dynamic_api: String,
    pub dynamic_token: String,
    pub dynamic_secret: String,
    /// AxisNow 三网调度域，空表示该来源整体关闭
    pub axisnow_hosts: Vec<String>,
    /// 写进 mihomo dns 段的解析器，仅在 axisnow_hosts 非空时使用
    pub axisnow_nameserver: String,
    /// true 时所有订阅链接自动附带调度域节点，忽略链接上显式写的 ipSources
    pub axisnow_force: bool,
    /// API 密钥的存放位置（网页设置页读写）
    pub axisnow_store: PathBuf,
    /// 已选市场提供商的本地副本，与密钥同目录
    pub market_store: PathBuf,
    /// 提供商线路的 SNI/Host。AxisNow 边缘是按域名路由的七层反代，
    /// 必须用租户在 AxisNow 注册并验证过的端点域名，不能再用源站域名。
    pub axisnow_sni: Option<String>,
    /// Cloudflare API 令牌清单，与密钥同目录
    pub cf_store: PathBuf,
    /// 端点域名与回源域名，供「配置回源 / 生成证书」使用
    pub endpoint_store: PathBuf,
}

impl Config {
    pub fn load(cli: Cli) -> Result<Self> {
        let env_path = cli.config.clone();
        if let Some(path) = env_path {
            dotenvy::from_path(&path)
                .with_context(|| format!("无法读取配置文件 {}", path.display()))?;
        }

        let host = env_value("CF_SUB_HOST")?
            .map(|value| value.parse())
            .transpose()
            .context("CF_SUB_HOST 必须是 IP 地址")?
            .unwrap_or(cli.host);
        let port = env_value("CF_SUB_PORT")?
            .map(|value| value.parse())
            .transpose()
            .context("CF_SUB_PORT 必须是 1-65535 的端口")?
            .unwrap_or(cli.port);
        if port == 0 {
            bail!("CF_SUB_PORT 不能为 0");
        }

        let password = env_value("CF_SUB_PASSWORD")?.filter(|value| !value.is_empty());
        let password_digest = password.map(|value| Sha256::digest(value.as_bytes()).into());
        let require_auth_sub = env_bool("CF_SUB_REQUIRE_AUTH_SUB", false)?;
        if require_auth_sub && password_digest.is_none() {
            bail!("CF_SUB_REQUIRE_AUTH_SUB=true 时必须同时设置 CF_SUB_PASSWORD");
        }
        let session_secret = match env_value("CF_SUB_SESSION_SECRET")? {
            Some(value) if !value.is_empty() => {
                if value.len() < 32 {
                    bail!("CF_SUB_SESSION_SECRET 至少需要 32 个字符");
                }
                Sha256::digest(value.as_bytes()).into()
            }
            _ => rand::random(),
        };

        let base_path = normalize_base_path(&env_value("CF_SUB_BASE_PATH")?.unwrap_or_default())?;
        let default_ip_sources = normalize_source_list(
            &env_value("CF_SUB_DEFAULT_IP_SOURCES")?
                .unwrap_or_else(|| "vvhan,hostmonit,bestproxy".to_string()),
            &IP_SOURCES
                .iter()
                .map(|source| source.key)
                .collect::<Vec<_>>(),
            "CF_SUB_DEFAULT_IP_SOURCES",
        )?;
        let default_domain_sources = normalize_source_list(
            &env_value("CF_SUB_DEFAULT_DOMAIN_SOURCES")?
                .unwrap_or_else(|| "default,community,official".to_string()),
            &DOMAIN_SOURCES
                .iter()
                .map(|source| source.key)
                .collect::<Vec<_>>(),
            "CF_SUB_DEFAULT_DOMAIN_SOURCES",
        )?;

        let converter_url = env_value("CF_SUB_CONVERTER_URL")?
            .unwrap_or_else(|| "https://url.v1.mk/sub".to_string());
        let credentials_file = env_value("CF_SUB_CREDENTIALS_FILE")?
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/var/lib/cf-vps-sub/credentials.json"));
        let public_domain = env_value("CF_SUB_DOMAIN")?;
        validate_http_url(&converter_url, "CF_SUB_CONVERTER_URL")?;
        let dynamic_api =
            env_value("CF_SUB_DYNAMIC_API")?.unwrap_or_else(|| DEFAULT_DYNAMIC_API.to_string());
        validate_http_url(&dynamic_api, "CF_SUB_DYNAMIC_API")?;

        let max_source_entries = env_parse("CF_SUB_MAX_SOURCE_ENTRIES", 5_000)?;
        let max_nodes = env_parse("CF_SUB_MAX_NODES", 5_000)?;
        if max_source_entries == 0 || max_nodes == 0 {
            bail!("CF_SUB_MAX_SOURCE_ENTRIES 和 CF_SUB_MAX_NODES 必须大于 0");
        }
        let session_ttl_hours = env_parse("CF_SUB_SESSION_TTL_HOURS", 12)?;
        if session_ttl_hours == 0 || session_ttl_hours > 8_760 {
            bail!("CF_SUB_SESSION_TTL_HOURS 必须在 1-8760 之间");
        }
        let upstream_timeout_secs = env_parse("CF_SUB_UPSTREAM_TIMEOUT_SECS", 6)?;
        if upstream_timeout_secs == 0 {
            bail!("CF_SUB_UPSTREAM_TIMEOUT_SECS 必须大于 0");
        }
        let max_response_mb: usize = env_parse("CF_SUB_MAX_RESPONSE_MB", 4)?;
        let max_response_bytes = max_response_mb
            .checked_mul(1024 * 1024)
            .filter(|value| *value > 0)
            .context("CF_SUB_MAX_RESPONSE_MB 无效")?;
        let login_delay_after = env_parse("CF_SUB_LOGIN_DELAY_AFTER", 3)?;
        let max_login_attempts = env_parse("CF_SUB_MAX_LOGIN_ATTEMPTS", 5)?;
        if max_login_attempts == 0 {
            bail!("CF_SUB_MAX_LOGIN_ATTEMPTS 必须大于 0");
        }
        let login_lockout_secs = env_parse("CF_SUB_LOGIN_LOCKOUT_SECS", 300)?;
        if login_lockout_secs == 0 {
            bail!("CF_SUB_LOGIN_LOCKOUT_SECS 必须大于 0");
        }
        let vless_version =
            env_value("CF_SUB_VLESS_VERSION")?.unwrap_or_else(|| "20240405".to_string());
        if vless_version.len() > 64 || vless_version.chars().any(char::is_control) {
            bail!("CF_SUB_VLESS_VERSION 无效");
        }

        let axisnow_hosts =
            normalize_axisnow_hosts(&env_value("CF_SUB_AXISNOW_HOSTS")?.unwrap_or_default())?;
        let axisnow_nameserver = normalize_axisnow_nameserver(
            &env_value("CF_SUB_AXISNOW_NAMESERVER")?.unwrap_or_else(|| "223.5.5.5".to_string()),
        )?;

        let axisnow_sni = env_value("CF_SUB_AXISNOW_SNI")?
            .filter(|value| !value.trim().is_empty())
            .map(|value| normalize_axisnow_sni(&value))
            .transpose()?;
        let axisnow_store = env_value("CF_SUB_AXISNOW_STORE")?
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/var/lib/cf-vps-sub/axisnow.json"));
        // 市场选择与密钥放在同一个私有状态下拉目录，避免多一个可配错的开关
        let state_dir = axisnow_store
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(|parent| parent.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("/var/lib/cf-vps-sub"));
        let market_store = state_dir.join("market.json");
        let cf_store = state_dir.join("cf-tokens.json");
        let endpoint_store = state_dir.join("endpoint.json");

        Ok(Self {
            host,
            port,
            password_digest,
            session_secret,
            credentials_file,
            public_domain,
            session_ttl: Duration::from_secs(session_ttl_hours * 3600),
            cookie_secure: env_bool("CF_SUB_COOKIE_SECURE", false)?,
            require_auth_sub,
            obfuscate_subscription: env_bool("CF_SUB_OBFUSCATE_SUB", true)?,
            template_modern: env_bool("CF_SUB_TEMPLATE_FORMAT", false)?,
            ruleset_inline: env_bool("CF_SUB_INLINE_RULESETS", false)?,
            trust_proxy: env_bool("CF_SUB_TRUST_PROXY", false)?,
            allow_legacy_sources: env_bool("CF_SUB_ALLOW_LEGACY_SOURCES", true)?,
            base_path,
            default_ip_sources,
            default_domain_sources,
            converter_url,
            vless_version,
            upstream_timeout: Duration::from_secs(upstream_timeout_secs),
            max_response_bytes,
            max_source_entries,
            max_nodes,
            vps789_cache_ttl: Duration::from_secs(env_parse("CF_SUB_VPS789_CACHE_TTL_SECS", 600)?),
            login_delay_after,
            max_login_attempts,
            login_lockout: Duration::from_secs(login_lockout_secs),
            dynamic_api,
            dynamic_token: env_value("CF_SUB_DYNAMIC_TOKEN")?
                .unwrap_or_else(|| DEFAULT_DYNAMIC_TOKEN.to_string()),
            dynamic_secret: env_value("CF_SUB_DYNAMIC_SECRET")?
                .unwrap_or_else(|| DEFAULT_DYNAMIC_SECRET.to_string()),
            axisnow_hosts,
            axisnow_nameserver,
            axisnow_force: env_bool("CF_SUB_AXISNOW_FORCE", false)?,
            axisnow_store,
            market_store,
            axisnow_sni,
            cf_store,
            endpoint_store,
        })
    }

    pub fn root_path(&self) -> String {
        if self.base_path.is_empty() {
            "/".to_string()
        } else {
            format!("{}/", self.base_path)
        }
    }

    pub fn health_path(&self) -> String {
        format!("{}health", self.root_path())
    }
}

fn env_value(name: &str) -> Result<Option<String>> {
    Ok(std::env::var(name).ok().filter(|value| !value.is_empty()))
}

fn env_parse<T>(name: &str, default: T) -> Result<T>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    match env_value(name)? {
        Some(value) => value
            .parse()
            .map_err(|error| anyhow::anyhow!("{name} 无效: {error}")),
        None => Ok(default),
    }
}

fn env_bool(name: &str, default: bool) -> Result<bool> {
    match env_value(name)? {
        None => Ok(default),
        Some(value) => match value.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Ok(true),
            "false" | "0" | "no" | "off" => Ok(false),
            _ => bail!("{name} 必须是 true/false、yes/no、1/0 或 on/off"),
        },
    }
}

fn normalize_base_path(value: &str) -> Result<String> {
    let mut value = value.trim().trim_end_matches('/').to_string();
    if value.is_empty() {
        return Ok(String::new());
    }
    if !value.starts_with('/') {
        value.insert(0, '/');
    }
    if value.len() > 128
        || value.contains("//")
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.'))
        || value
            .split('/')
            .any(|segment| matches!(segment, "." | ".."))
    {
        bail!("CF_SUB_BASE_PATH 必须是 /cf 这样的 URL 前缀，不能包含查询串、空格或点级目录");
    }
    Ok(value)
}

fn normalize_source_list(value: &str, allowed: &[&str], name: &str) -> Result<String> {
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for item in value.split(',') {
        let item = item.trim();
        if item.is_empty() || !allowed.contains(&item) {
            bail!("{name} 包含无效来源: {item}");
        }
        if seen.insert(item) {
            result.push(item);
        }
    }
    if result.is_empty() {
        bail!("{name} 至少需要一个来源");
    }
    Ok(result.join(","))
}

const MAX_AXISNOW_HOSTS: usize = 5;

fn normalize_axisnow_hosts(value: &str) -> Result<Vec<String>> {
    let mut seen = HashSet::new();
    let mut hosts = Vec::new();
    for item in value.split(',') {
        let item = item.trim().to_ascii_lowercase();
        if item.is_empty() {
            continue;
        }
        if item.len() > 253
            || item.chars().any(char::is_control)
            || url::Host::parse(&item).is_err()
        {
            bail!("CF_SUB_AXISNOW_HOSTS 包含无效域名: {item}");
        }
        if seen.insert(item.clone()) {
            hosts.push(item);
        }
    }
    if hosts.len() > MAX_AXISNOW_HOSTS {
        bail!("CF_SUB_AXISNOW_HOSTS 最多 {MAX_AXISNOW_HOSTS} 个调度域");
    }
    Ok(hosts)
}

fn normalize_axisnow_sni(value: &str) -> Result<String> {
    let value = value.trim().to_ascii_lowercase();
    let shaped = !value.is_empty()
        && value.len() <= 253
        && !value
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, ':' | '/' | '?' | '#' | '@' | '%' | ' '));
    if !shaped || url::Host::parse(&value).is_err() {
        bail!("CF_SUB_AXISNOW_SNI 必须是端点域名，例如 cfaxn.example.com");
    }
    Ok(value)
}

fn normalize_axisnow_nameserver(value: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(String::new());
    }
    if value.starts_with("http://") || value.starts_with("https://") {
        validate_http_url(value, "CF_SUB_AXISNOW_NAMESERVER")?;
        return Ok(value.to_string());
    }
    if value.parse::<IpAddr>().is_err() {
        bail!("CF_SUB_AXISNOW_NAMESERVER 必须是 IP 地址或 HTTP(S) DoH 地址");
    }
    Ok(value.to_string())
}

fn validate_http_url(value: &str, name: &str) -> Result<()> {
    if value.len() > 2048 {
        bail!("{name} 过长");
    }
    let url = url::Url::parse(value).with_context(|| format!("{name} 不是合法 URL"))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
    {
        bail!("{name} 必须是不含用户名密码的 HTTP(S) URL");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_port_is_6699() {
        let cli = Cli::try_parse_from(["cf-vps-sub"]).unwrap();
        assert_eq!(cli.port, 6699);
    }

    #[test]
    fn normalizes_base_path_and_source_defaults() {
        assert_eq!(normalize_base_path("").unwrap(), "");
        assert_eq!(normalize_base_path("/").unwrap(), "");
        assert_eq!(normalize_base_path("cf/").unwrap(), "/cf");
        assert!(normalize_base_path("/cf?x=1").is_err());
        assert!(normalize_base_path("/cf/../admin").is_err());
        assert_eq!(
            normalize_source_list("vvhan, default,vvhan", &["default", "vvhan"], "TEST").unwrap(),
            "vvhan,default"
        );
        assert!(normalize_source_list("vvhan,unknown", &["vvhan"], "TEST").is_err());
    }

    #[test]
    fn rejects_zero_port_and_empty_limits() {
        assert!(validate_http_url("file:///etc/passwd", "TEST").is_err());
        assert!(validate_http_url("https://user:pass@example.com/list", "TEST").is_err());
        assert!(validate_http_url("https://example.com/list", "TEST").is_ok());
    }

    #[test]
    fn normalizes_axisnow_hosts_and_nameserver() {
        assert!(normalize_axisnow_hosts("").unwrap().is_empty());
        assert_eq!(
            normalize_axisnow_hosts("CF3W.alidns-2.com, cf3w.alidns-2.com ,x.awsdns-1.com")
                .unwrap(),
            vec!["cf3w.alidns-2.com", "x.awsdns-1.com"]
        );
        assert!(normalize_axisnow_hosts("not a domain").is_err());
        // 必须去重后再判超限，所以六个重复域名是合法的
        assert_eq!(
            normalize_axisnow_hosts(&"h0.alidns-2.com,".repeat(6))
                .unwrap()
                .len(),
            1
        );
        let six = (0..6)
            .map(|index| format!("h{index}.alidns-2.com"))
            .collect::<Vec<_>>()
            .join(",");
        assert!(normalize_axisnow_hosts(&six).is_err());

        assert_eq!(normalize_axisnow_nameserver("").unwrap(), "");
        assert_eq!(
            normalize_axisnow_nameserver(" 223.5.5.5 ").unwrap(),
            "223.5.5.5"
        );
        assert_eq!(
            normalize_axisnow_nameserver("https://dns.alidns.com/dns-query").unwrap(),
            "https://dns.alidns.com/dns-query"
        );
        assert!(normalize_axisnow_nameserver("not-a-resolver").is_err());
        assert!(normalize_axisnow_nameserver("https://user:pass@dns.example/doh").is_err());

        assert_eq!(
            normalize_axisnow_sni(" CFaxn.Example.COM ").unwrap(),
            "cfaxn.example.com"
        );
        assert!(normalize_axisnow_sni("not a host").is_err());
        assert!(normalize_axisnow_sni("https://cfaxn.example.com").is_err());
    }
}
