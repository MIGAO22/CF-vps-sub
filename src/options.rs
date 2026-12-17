use crate::axisnow::AxisDns;
use crate::{
    config::Config,
    error::{AppError, AppResult},
};
use base64::{
    Engine as _, engine::general_purpose::STANDARD as BASE64_STANDARD,
    engine::general_purpose::URL_SAFE_NO_PAD as BASE64_URL,
};
use std::collections::HashMap;

const MAX_OBFUSCATED_QUERY: usize = 4_096;

/// 把 `?s=<base64url>` 还原成普通查询串。只解一层，内层的 `s` 会被丢掉，
/// 避免自引用链接被无限展开。
pub fn expand_obfuscated_query(raw: &str) -> AppResult<String> {
    let mut plain = Vec::new();
    let mut token: Option<&str> = None;
    for pair in raw.split('&') {
        if let Some(value) = pair.strip_prefix("s=") {
            token = Some(value);
        } else if !pair.is_empty() {
            plain.push(pair.to_string());
        }
    }
    let Some(token) = token else {
        return Ok(raw.to_string());
    };
    if token.len() > MAX_OBFUSCATED_QUERY {
        return Err(AppError::bad_request("混淆参数串过长"));
    }
    let decoded = BASE64_URL
        .decode(token)
        .or_else(|_| BASE64_STANDARD.decode(token.trim_end_matches('=')))
        .map_err(|_| AppError::bad_request("混淆参数解码失败"))?;
    let text = String::from_utf8(decoded).map_err(|_| AppError::bad_request("混淆参数编码无效"))?;
    if text.len() > MAX_OBFUSCATED_QUERY {
        return Err(AppError::bad_request("混淆参数过长"));
    }
    if text
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
    {
        return Err(AppError::bad_request("混淆参数含非法字符"));
    }
    let mut hidden = Vec::new();
    for pair in text.split('&') {
        if pair.is_empty() || pair.split('=').next() == Some("s") {
            continue;
        }
        hidden.push(pair.to_string());
    }
    plain.extend(hidden);
    Ok(plain.join("&"))
}

pub const DEFAULT_IP_URL: &str =
    "https://raw.githubusercontent.com/qwer-search/bestip/refs/heads/main/kejilandbestip.txt";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Vless,
    Trojan,
    Vmess,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Ws,
    Xhttp,
    Grpc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Base64,
    Clash,
    Surge,
    Quantumult,
    SingBox,
    Loon,
    Providers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortMode {
    Std,
    All,
    Sel,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IpSource {
    Default,
    Vvhan,
    Hostmonit,
    Bestproxy,
    Dynamic,
    Wetest,
    Uouin,
    Xinyitang3,
    Tiancheng,
    S5gy,
    Gslege,
    Junzhen,
    Svip,
    LoveZtm,
    Ymyuuu,
    Yuanxiawan,
    Cmliu,
    Joname1,
    Jiechaocc,
    Ahang39,
    Market,
    Axisnow,
}

pub const ALL_IP_SOURCES: &[IpSource] = &[
    IpSource::Default,
    IpSource::Vvhan,
    IpSource::Hostmonit,
    IpSource::Bestproxy,
    IpSource::Dynamic,
    IpSource::Wetest,
    IpSource::Uouin,
    IpSource::Xinyitang3,
    IpSource::Tiancheng,
    IpSource::S5gy,
    IpSource::Gslege,
    IpSource::Junzhen,
    IpSource::Svip,
    IpSource::LoveZtm,
    IpSource::Ymyuuu,
    IpSource::Yuanxiawan,
    IpSource::Cmliu,
    IpSource::Joname1,
    IpSource::Jiechaocc,
    IpSource::Ahang39,
    IpSource::Market,
    IpSource::Axisnow,
];

impl IpSource {
    pub fn key(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Vvhan => "vvhan",
            Self::Hostmonit => "hostmonit",
            Self::Bestproxy => "bestproxy",
            Self::Dynamic => "dynamic",
            Self::Wetest => "wetest",
            Self::Uouin => "uouin",
            Self::Xinyitang3 => "xinyitang3",
            Self::Tiancheng => "tiancheng",
            Self::S5gy => "s5gy",
            Self::Gslege => "gslege",
            Self::Junzhen => "junzhen",
            Self::Svip => "svip",
            Self::LoveZtm => "loveztm",
            Self::Ymyuuu => "ymyuuu",
            Self::Yuanxiawan => "yuanxiawan",
            Self::Cmliu => "cmliu",
            Self::Joname1 => "joname1",
            Self::Jiechaocc => "jiechaocc",
            Self::Ahang39 => "ahang39",
            Self::Axisnow => "axisnow",
            Self::Market => "market",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        ALL_IP_SOURCES
            .iter()
            .copied()
            .find(|source| source.key() == key)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DomainSource {
    Default,
    Community,
    Official,
}

#[derive(Debug, Clone, Copy)]
pub struct IspFilters {
    pub ipv4: bool,
    pub ipv6: bool,
    pub mobile: bool,
    pub unicom: bool,
    pub telecom: bool,
}

#[derive(Debug, Clone)]
pub struct LegacyOptions {
    pub epi: bool,
    pub egi: bool,
    pub piu: String,
}

#[derive(Debug, Clone)]
pub struct Options {
    pub user: String,
    pub worker_domain: String,
    pub node_domain: String,
    pub target: Target,
    pub path: String,
    pub preferred_domains: bool,
    pub domain_sources: Vec<DomainSource>,
    pub protocols: Vec<Protocol>,
    pub filters: IspFilters,
    pub ip_sources: Vec<IpSource>,
    pub use_legacy_sources: bool,
    pub legacy: LegacyOptions,
    pub port_mode: PortMode,
    pub port_encrypted_only: bool,
    pub vless_version: String,
    pub transport: Transport,
    pub grpc_service_name: String,
    pub grpc_mode: String,
    pub grpc_port_mode: String,
    pub ech: Option<String>,
    pub template: Option<String>,
    /// 未指定时由服务端 CF_SUB_TEMPLATE_FORMAT 决定
    pub template_modern: Option<bool>,
    /// 未指定时由服务端 CF_SUB_INLINE_RULESETS 决定
    pub ruleset_inline: Option<bool>,
    /// 选中 axisnow 来源且服务端配了调度域时，随 mihomo 配置下发的 dns 段
    pub axis_dns: Option<AxisDns>,
}

impl Options {
    /// 已选市场提供商的调度域由 AppState 在运行时提供（可在网页里随时增删，不重启
    /// 服务也要生效），所以它不能来自 Config；这里保留一个不带市场列表的入口给测试
    /// 和旧调用方。
    pub fn parse(
        query: &str,
        worker_domain: String,
        user: String,
        config: &Config,
    ) -> AppResult<Self> {
        Self::parse_with_market(query, worker_domain, user, config, &[])
    }

    pub fn parse_with_market(
        query: &str,
        worker_domain: String,
        user: String,
        config: &Config,
        market_hosts: &[String],
    ) -> AppResult<Self> {
        if query.len() > 32_768 {
            return Err(AppError::bad_request("查询参数过长"));
        }
        validate_user(&user)?;
        let worker_domain = validate_domain(&worker_domain, "订阅域名")?;
        let url = url::Url::parse(&format!("http://subscription.invalid/?{query}"))
            .map_err(|_| AppError::bad_request("查询参数无效"))?;
        let mut params = HashMap::new();
        for (key, value) in url.query_pairs() {
            params.entry(key.into_owned()).or_insert(value.into_owned());
        }
        let get = |name: &str| params.get(name).map(String::as_str);
        let yes_or = |name: &str, fallback: bool| {
            let value = get(name);
            value == Some("yes") || (value.is_none() && fallback)
        };
        let on_unless_no = |name: &str| get(name) != Some("no");

        let node_domain = match get("domain") {
            Some(value) => validate_domain(value, "domain")?,
            None => return Err(AppError::bad_request("缺少必填参数 domain")),
        };
        let path = get("path").unwrap_or("/").to_string();
        if path.is_empty() || path.len() > 2048 || path.chars().any(char::is_control) {
            return Err(AppError::bad_request("path 无效"));
        }

        let (ip_sources, use_legacy_sources) = match get("ipSources") {
            None => (parse_ip_sources(&config.default_ip_sources), false),
            Some("") => (Vec::new(), true),
            Some(value) => {
                let sources = parse_ip_sources(value);
                let legacy =
                    sources.is_empty() && value.split(',').all(|item| item.trim().is_empty());
                (sources, legacy)
            }
        };
        if use_legacy_sources && !config.allow_legacy_sources {
            return Err(AppError::bad_request("服务端已关闭旧版 IP 来源"));
        }

        // 已发出的链接里写死了 ipSources，服务端改默认值对它们无效；
        // 这个开关让调度域节点无视链接参数强制附带，用户不必重新订阅。
        // 但新版页面会显式写下意图：`ipSources=none` 关掉整个 IP 组（含自有调度域），
        // `axisnow=no` 单独关掉自有调度域；提供商不再混在 ipSources 里，改由
        // `market=yes|no` 独立决定，对应页面上那个「启用 AxisNow 边缘市场」开关。
        // 老链接三者都没有，照旧强制附带。
        let no_ip_group = get("ipSources").is_some_and(|value| value == "none");
        let mut ip_sources = ip_sources;
        if config.axisnow_force
            && !use_legacy_sources
            && !no_ip_group
            && on_unless_no("axisnow")
            && !config.axisnow_hosts.is_empty()
            && !ip_sources.contains(&IpSource::Axisnow)
        {
            ip_sources.push(IpSource::Axisnow);
        }
        let want_market = match get("market") {
            Some("no") => false,
            Some("yes") => true,
            _ => config.axisnow_force,
        };
        if want_market
            && !use_legacy_sources
            && !market_hosts.is_empty()
            && !ip_sources.contains(&IpSource::Market)
        {
            ip_sources.push(IpSource::Market);
        }

        let domain_sources = parse_domain_sources(
            get("domainSources").unwrap_or(config.default_domain_sources.as_str()),
        );
        let domain_sources = if domain_sources.is_empty() {
            vec![DomainSource::Default]
        } else {
            domain_sources
        };

        let tls_mode_param = get("tlsMode");
        let mut port_mode = match tls_mode_param.unwrap_or("std") {
            "all" => PortMode::All,
            "sel" => PortMode::Sel,
            "std" => PortMode::Std,
            _ => PortMode::Unknown,
        };
        let mut port_encrypted_only = get("tlsEnc").map(|value| value == "yes").unwrap_or(true);
        let ech_enabled = yes_or("ech", false);
        if ech_enabled && tls_mode_param.is_none() {
            port_mode = PortMode::Std;
            port_encrypted_only = true;
        }
        if tls_mode_param.is_none() {
            match get("dkby") {
                Some("yes") => {
                    port_mode = PortMode::Std;
                    port_encrypted_only = true;
                }
                Some("no") => {
                    port_mode = PortMode::Std;
                    port_encrypted_only = false;
                }
                _ => {}
            }
        }

        let grpc_port_mode = match get("grpcPortMode") {
            Some("80") => "80",
            Some("both") => "both",
            _ if get("grpcTls") == Some("no") => "80",
            _ => "443",
        }
        .to_string();
        let grpc_service_name = get("grpcServiceName").unwrap_or("grpc-service").to_string();
        if grpc_service_name.is_empty()
            || grpc_service_name.len() > 256
            || grpc_service_name.chars().any(char::is_control)
        {
            return Err(AppError::bad_request("grpcServiceName 无效"));
        }
        let grpc_mode = if get("grpcMode") == Some("multi") {
            "multi"
        } else {
            "gun"
        }
        .to_string();

        let vless = yes_or("ev", true);
        let trojan = get("et") == Some("yes");
        let vmess = get("mess") == Some("yes");
        let mut protocols = Vec::new();
        if vless || !(trojan || vmess) {
            protocols.push(Protocol::Vless);
        }
        if trojan {
            protocols.push(Protocol::Trojan);
        }
        if vmess {
            protocols.push(Protocol::Vmess);
        }

        let target = match get("target")
            .unwrap_or("base64")
            .to_ascii_lowercase()
            .as_str()
        {
            "clash" | "clashr" => Target::Clash,
            "surge" | "surge2" | "surge3" | "surge4" => Target::Surge,
            "quantumult" | "quanx" => Target::Quantumult,
            "sing-box" | "singbox" => Target::SingBox,
            "loon" => Target::Loon,
            "providers" => Target::Providers,
            _ => Target::Base64,
        };
        let ech = if ech_enabled {
            let ech_domain = get("customECHDomain").unwrap_or("cloudflare-ech.com");
            let dns = get("customDNS").unwrap_or("https://dns.joeyblog.eu.org/joeyblog");
            if ech_domain.is_empty()
                || ech_domain.len() > 253
                || ech_domain.chars().any(char::is_control)
                || dns.len() > 2048
                || !url::Url::parse(dns).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
            {
                return Err(AppError::bad_request("ECH 参数无效"));
            }
            Some(format!("{ech_domain}+{dns}"))
        } else {
            None
        };
        let piu = get("piu").unwrap_or(DEFAULT_IP_URL).to_string();
        if piu.len() > 65_536
            || piu
                .chars()
                .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
        {
            return Err(AppError::bad_request("piu 无效"));
        }

        // 必须在结构体字面量之前算：ip_sources 会被 move 进 Self
        let axis_dns = Options::axis_dns(config, &ip_sources, get("axisdns"), market_hosts);

        Ok(Self {
            user,
            worker_domain,
            node_domain,
            target,
            path,
            preferred_domains: on_unless_no("epd"),
            domain_sources,
            protocols,
            filters: IspFilters {
                ipv4: on_unless_no("ipv4"),
                ipv6: on_unless_no("ipv6"),
                mobile: on_unless_no("ispMobile"),
                unicom: on_unless_no("ispUnicom"),
                telecom: on_unless_no("ispTelecom"),
            },
            ip_sources,
            use_legacy_sources,
            legacy: LegacyOptions {
                epi: use_legacy_sources && on_unless_no("epi"),
                egi: use_legacy_sources && on_unless_no("egi"),
                piu,
            },
            port_mode,
            port_encrypted_only,
            vless_version: config.vless_version.clone(),
            template: match get("tpl") {
                None => None,
                Some(value) if crate::templates::exists(value) => Some(value.to_string()),
                Some(_) => return Err(AppError::bad_request("订阅模板不存在")),
            },
            template_modern: match get("fmt").map(|value| value.to_ascii_lowercase()) {
                None => None,
                Some(value)
                    if matches!(value.as_str(), "new" | "modern" | "yes" | "1" | "true") =>
                {
                    Some(true)
                }
                Some(value)
                    if matches!(value.as_str(), "old" | "legacy" | "no" | "0" | "false") =>
                {
                    Some(false)
                }
                Some(_) => {
                    return Err(AppError::bad_request(
                        "订阅格式参数只支持 fmt=new 或 fmt=old",
                    ));
                }
            },
            ruleset_inline: match get("rs").map(|value| value.to_ascii_lowercase()) {
                None => None,
                Some(value) if matches!(value.as_str(), "inline" | "yes" | "1" | "true") => {
                    Some(true)
                }
                Some(value) if matches!(value.as_str(), "none" | "no" | "0" | "false") => {
                    Some(false)
                }
                Some(_) => {
                    return Err(AppError::bad_request(
                        "规则集参数只支持 rs=inline 或 rs=none",
                    ));
                }
            },
            transport: if yes_or("eg", false) {
                Transport::Grpc
            } else if yes_or("ex", false) {
                Transport::Xhttp
            } else {
                Transport::Ws
            },
            grpc_service_name,
            grpc_mode,
            grpc_port_mode,
            ech,
            axis_dns,
        })
    }

    /// 只有真正会输出 AxisNow 调度域节点时才生成 dns 段，否则给客户端塞一段无意义的解析器。
    /// 自己的调度域和市场提供商的调度域都走同一套解析器，一并写进策略。
    /// `axisdns=off` 供只想用优选 IP、不改动本机解析的用户单独关掉。
    fn axis_dns(
        config: &Config,
        ip_sources: &[IpSource],
        axisdns: Option<&str>,
        market_hosts: &[String],
    ) -> Option<AxisDns> {
        if matches!(
            axisdns.map(|value| value.to_ascii_lowercase()).as_deref(),
            Some("off") | Some("no")
        ) {
            return None;
        }
        let mut hosts = Vec::new();
        if ip_sources.contains(&IpSource::Axisnow) {
            hosts.extend(config.axisnow_hosts.iter().cloned());
        }
        if ip_sources.contains(&IpSource::Market) {
            hosts.extend(market_hosts.iter().cloned());
        }
        if hosts.is_empty() {
            return None;
        }
        Some(AxisDns {
            hosts,
            nameserver: config.axisnow_nameserver.clone(),
        })
    }
}

fn parse_ip_sources(value: &str) -> Vec<IpSource> {
    value
        .split(',')
        .filter_map(|source| IpSource::from_key(source.trim()))
        .collect()
}

fn parse_domain_sources(value: &str) -> Vec<DomainSource> {
    let sources = value
        .split(',')
        .filter_map(|source| match source.trim() {
            "default" => Some(DomainSource::Default),
            "community" => Some(DomainSource::Community),
            "official" => Some(DomainSource::Official),
            _ => None,
        })
        .collect::<Vec<_>>();
    if sources.is_empty() {
        vec![DomainSource::Default]
    } else {
        sources
    }
}

fn validate_user(user: &str) -> AppResult<()> {
    if user.is_empty()
        || user.len() > 128
        || user
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace() || matches!(ch, '/' | '\\' | '?' | '#'))
    {
        return Err(AppError::bad_request(
            "订阅 ID/密码不能包含空白、斜杠、问号或井号，且不超过 128 字节",
        ));
    }
    Ok(())
}

pub fn validate_domain(value: &str, name: &str) -> AppResult<String> {
    let value = value.trim();
    if value.is_empty()
        || value.len() > 253
        || value.chars().any(char::is_control)
        || url::Host::parse(value).is_err()
    {
        return Err(AppError::bad_request(format!("{name} 无效")));
    }
    Ok(value.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config {
            host: "127.0.0.1".parse().unwrap(),
            port: 3000,
            password_digest: None,
            session_secret: [0; 32],
            credentials_file: std::path::PathBuf::new(),
            public_domain: None,
            session_ttl: Default::default(),
            cookie_secure: false,
            require_auth_sub: false,
            obfuscate_subscription: true,
            template_modern: false,
            ruleset_inline: false,
            trust_proxy: false,
            allow_legacy_sources: true,
            base_path: String::new(),
            default_ip_sources: "vvhan,hostmonit,dynamic".into(),
            default_domain_sources: "default,community,official".into(),
            converter_url: "https://example.com".into(),
            vless_version: "20240405".into(),
            upstream_timeout: Default::default(),
            max_response_bytes: 1024,
            max_source_entries: 100,
            max_nodes: 100,
            vps789_cache_ttl: Default::default(),
            login_delay_after: 3,
            max_login_attempts: 5,
            login_lockout: Default::default(),
            dynamic_api: "https://example.com".into(),
            dynamic_token: String::new(),
            dynamic_secret: String::new(),
            axisnow_hosts: Vec::new(),
            axisnow_nameserver: String::new(),
            axisnow_force: false,
            axisnow_store: std::path::PathBuf::new(),
            market_store: std::path::PathBuf::new(),
            axisnow_sni: None,
            cf_store: std::path::PathBuf::new(),
            endpoint_store: std::path::PathBuf::new(),
        }
    }

    #[test]
    fn axisnow_force_appends_to_explicit_source_list() {
        let mut cfg = config();
        cfg.axisnow_hosts = vec!["cf3w.alidns-3.com".into()];
        cfg.axisnow_nameserver = "223.5.5.5".into();
        cfg.axisnow_force = true;
        let forced = Options::parse(
            "domain=example.com&ipSources=vvhan",
            "host".into(),
            "id".into(),
            &cfg,
        )
        .unwrap();
        assert!(forced.ip_sources.contains(&IpSource::Axisnow));
        assert!(forced.axis_dns.is_some());

        cfg.axisnow_force = false;
        let plain = Options::parse(
            "domain=example.com&ipSources=vvhan",
            "host".into(),
            "id".into(),
            &cfg,
        )
        .unwrap();
        assert!(!plain.ip_sources.contains(&IpSource::Axisnow));
        assert!(plain.axis_dns.is_none());

        // 旧版兼容分支不掺入新来源
        cfg.axisnow_force = true;
        let legacy = Options::parse(
            "domain=example.com&ipSources=",
            "host".into(),
            "id".into(),
            &cfg,
        )
        .unwrap();
        assert!(legacy.use_legacy_sources);
        assert!(legacy.ip_sources.is_empty());
        assert!(legacy.axis_dns.is_none());
    }

    #[test]
    fn explicit_opt_out_beats_force_append() {
        let mut cfg = config();
        cfg.axisnow_hosts = vec!["cf3w.alidns-3.com".into()];
        cfg.axisnow_nameserver = "223.5.5.5".into();
        cfg.axisnow_force = true;
        let market = vec!["deepedge-free.alidns-3.com".to_string()];
        let parse = |query: &str| {
            Options::parse_with_market(query, "host".into(), "id".into(), &cfg, &market).unwrap()
        };

        // 老链接两者都不带，强制附带照旧生效
        let legacy = parse("domain=example.com&ipSources=vvhan");
        assert!(legacy.ip_sources.contains(&IpSource::Axisnow));
        assert!(legacy.ip_sources.contains(&IpSource::Market));

        // IP 组关掉：优选 IP 和自有调度域都没了；提供商是独立开关，
        // 链接里没表态时仍跟强制附带走
        let off = parse("domain=example.com&ipSources=none");
        assert!(!off.ip_sources.contains(&IpSource::Axisnow));
        assert!(off.ip_sources.contains(&IpSource::Market));

        // 两个开关都关掉，才真的一个 AxisNow 节点都不下发
        let both_off = parse("domain=example.com&ipSources=none&market=no");
        assert!(
            both_off.ip_sources.is_empty(),
            "两组都关了还剩: {:?}",
            both_off.ip_sources
        );
        assert!(both_off.axis_dns.is_none());

        // 只关其中一项
        let no_market = parse("domain=example.com&ipSources=vvhan&market=no");
        assert!(no_market.ip_sources.contains(&IpSource::Axisnow));
        assert!(!no_market.ip_sources.contains(&IpSource::Market));
        let no_axisnow = parse("domain=example.com&ipSources=vvhan&axisnow=no");
        assert!(!no_axisnow.ip_sources.contains(&IpSource::Axisnow));
        assert!(no_axisnow.ip_sources.contains(&IpSource::Market));

        // 提供商开关不依赖强制附带：force 关掉后 market=yes 照样下发。
        // 用独立副本，parse 闭包还借用着 cfg。
        let mut plain = cfg.clone();
        plain.axisnow_force = false;
        let only_market = Options::parse_with_market(
            "domain=example.com&ipSources=vvhan&market=yes",
            "host".into(),
            "id".into(),
            &plain,
            &market,
        )
        .unwrap();
        assert!(!only_market.ip_sources.contains(&IpSource::Axisnow));
        assert!(only_market.ip_sources.contains(&IpSource::Market));

        // 而 force 关掉、也没写 market=yes 时，不该凭空冒出提供商节点
        let none_forced = Options::parse_with_market(
            "domain=example.com&ipSources=vvhan",
            "host".into(),
            "id".into(),
            &plain,
            &market,
        )
        .unwrap();
        assert!(!none_forced.ip_sources.contains(&IpSource::Market));
    }

    #[test]
    fn axisnow_dns_needs_both_hosts_and_source() {
        let mut cfg = config();
        cfg.axisnow_force = true;
        cfg.axisnow_hosts = Vec::new();
        let options = Options::parse(
            "domain=example.com&ipSources=axisnow",
            "host".into(),
            "id".into(),
            &cfg,
        )
        .unwrap();
        assert!(options.axis_dns.is_none());

        let mut cfg = config();
        cfg.axisnow_hosts = vec!["cf3w.alidns-3.com".into()];
        cfg.axisnow_nameserver = "223.5.5.5".into();
        let options = Options::parse(
            "domain=example.com&ipSources=axisnow&axisdns=no",
            "host".into(),
            "id".into(),
            &cfg,
        )
        .unwrap();
        assert!(options.ip_sources.contains(&IpSource::Axisnow));
        assert!(options.axis_dns.is_none());
    }

    #[test]
    fn parses_defaults() {
        let options = Options::parse(
            "domain=example.com",
            "vps.example.com".into(),
            "id".into(),
            &config(),
        )
        .unwrap();
        assert!(options.preferred_domains);
        assert_eq!(
            options.ip_sources,
            vec![IpSource::Vvhan, IpSource::Hostmonit, IpSource::Dynamic]
        );
        assert_eq!(options.transport, Transport::Ws);
        assert_eq!(options.target, Target::Base64);
    }

    #[test]
    fn configured_source_defaults_apply_when_query_is_absent() {
        let mut cfg = config();
        cfg.default_ip_sources = "bestproxy".into();
        cfg.default_domain_sources = "official".into();
        let options =
            Options::parse("domain=example.com", "host".into(), "id".into(), &cfg).unwrap();
        assert_eq!(options.ip_sources, vec![IpSource::Bestproxy]);
        assert_eq!(options.domain_sources, vec![DomainSource::Official]);
    }

    #[test]
    fn empty_ip_sources_selects_legacy_branch() {
        let options = Options::parse(
            "domain=example.com&ipSources=&egi=yes",
            "host".into(),
            "id".into(),
            &config(),
        )
        .unwrap();
        assert!(options.use_legacy_sources);
        assert!(options.legacy.egi);
        assert!(options.legacy.epi);
    }

    #[test]
    fn protocol_and_port_fallbacks_match_subscription_semantics() {
        let options = Options::parse(
            "domain=example.com&ev=no&et=no&mess=no&tlsMode=all&eg=yes&grpcPortMode=both",
            "host".into(),
            "id".into(),
            &config(),
        )
        .unwrap();
        assert_eq!(options.protocols, vec![Protocol::Vless]);
        assert_eq!(options.port_mode, PortMode::All);
        assert_eq!(options.transport, Transport::Grpc);
        assert_eq!(options.grpc_port_mode, "both");
    }

    #[test]
    fn accepts_common_password_symbols() {
        let options = Options::parse(
            "domain=example.com",
            "host".into(),
            "p@ss:word".into(),
            &config(),
        )
        .unwrap();
        assert_eq!(options.user, "p@ss:word");
    }

    #[test]
    fn rejects_missing_or_invalid_boundaries() {
        assert!(Options::parse("", "host".into(), "id".into(), &config()).is_err());
        assert!(
            Options::parse("domain=http://evil", "host".into(), "id".into(), &config()).is_err()
        );
        assert!(
            Options::parse(
                "domain=example.com",
                "host".into(),
                "bad/id".into(),
                &config()
            )
            .is_err()
        );
    }

    #[test]
    fn expands_obfuscated_query_and_keeps_plain_params() {
        let inner = "domain=example.com&path=%2Fkawakawa&ipSources=vvhan%2Chostmonit";
        let token = BASE64_URL.encode(inner);
        assert_eq!(
            expand_obfuscated_query(&format!("s={token}")).unwrap(),
            inner
        );
        assert_eq!(
            expand_obfuscated_query("target=clash").unwrap(),
            "target=clash"
        );
        let merged = expand_obfuscated_query(&format!("epd=no&s={token}")).unwrap();
        assert_eq!(
            merged,
            "epd=no&domain=example.com&path=%2Fkawakawa&ipSources=vvhan%2Chostmonit"
        );
    }

    #[test]
    fn obfuscated_query_rejects_recursion_and_garbage() {
        let nested =
            BASE64_URL.encode(format!("s={}&domain=example.com", BASE64_URL.encode("a=1")));
        let expanded = expand_obfuscated_query(&format!("s={nested}")).unwrap();
        assert!(!expanded.contains('s'));
        assert_eq!(expanded, "domain=example.com");
        assert!(expand_obfuscated_query("s=!!!not-base64!!!").is_err());
        assert!(
            expand_obfuscated_query(&format!("s={}", "A".repeat(MAX_OBFUSCATED_QUERY + 4)))
                .is_err()
        );
    }
}
