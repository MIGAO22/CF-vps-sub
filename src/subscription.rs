use crate::{
    error::AppResult,
    options::{DomainSource, Options, PortMode, Protocol, Target, Transport},
    sources::{LoadedSources, SourceEntry},
};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use serde::Serialize;
use serde_json::{Value as JsonValue, json};
use serde_yaml::{Mapping, Value as YamlValue};
use std::collections::HashSet;

const TLS_PORTS: [u16; 6] = [443, 2053, 2083, 2087, 2096, 8443];
const NON_TLS_PORTS: [u16; 7] = [80, 8080, 8880, 2052, 2082, 2086, 2095];
const ECH_ALPN: &str = "h3,h2,http/1.1";
// Cloudflare Worker 节点只放行 TLS 端口出站，明文 HTTP 测速会全部失败；
// 探测走完整链路（客户端 → CF 边缘 → Worker → 目标服务器），url-test 能通即确认可用
pub(crate) const PROBE_URL: &str = "https://www.gstatic.com/generate_204";

const DEFAULT_DOMAINS: [&str; 7] = [
    "cloudflare.182682.xyz",
    "cf.0sm.com",
    "cf.090227.xyz",
    "cfip.1323123.xyz",
    "cloudflare-ip.mofashi.ltd",
    "cf.877771.xyz",
    "xn--b6gac.eu.org",
];
const COMMUNITY_DOMAINS: [&str; 10] = [
    "cloudflare.182682.xyz",
    "cf.090227.xyz",
    "bestcf.030101.xyz",
    "cf.877774.xyz",
    "cf.877771.xyz",
    "cf.0sm.com",
    "cfip.1323123.xyz",
    "cloudflare-ip.mofashi.ltd",
    "xn--b6gac.eu.org",
    "www.baipiao.eu.org",
];
const OFFICIAL_DOMAINS: [&str; 10] = [
    "icook.hk",
    "icook.tw",
    "time.is",
    "japan.com",
    "malaysia.com",
    "singapore.com",
    "skk.moe",
    "ip.sb",
    "www.visa.com",
    "www.digitalocean.com",
];

#[derive(Debug, Clone)]
pub struct Node {
    pub protocol: Protocol,
    pub name: String,
    pub address: String,
    pub port: u16,
    pub user: String,
    pub transport: Transport,
    pub tls: bool,
    pub domain: String,
    pub path: String,
    pub grpc_service_name: String,
    pub grpc_mode: String,
    pub ech: Option<String>,
    pub vless_version: String,
}

#[derive(Debug)]
pub struct Generated {
    pub nodes: Vec<Node>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy)]
struct PortConfig {
    https: &'static [u16],
    http: &'static [u16],
}

pub fn generate(options: &Options, sources: &LoadedSources, max_nodes: usize) -> Generated {
    let mut nodes = Vec::new();
    let mut truncated = sources.truncated;
    if options.preferred_domains {
        let entries = preferred_domains(&options.domain_sources)
            .into_iter()
            .map(|domain| SourceEntry {
                ip: domain.to_string(),
                port: None,
                name: None,
                isp: Some(domain.to_string()),
                colo: None,
            })
            .collect::<Vec<_>>();
        append_common(&mut nodes, &mut truncated, max_nodes, &entries, options);
    }
    for batch in &sources.batches {
        if batch.legacy {
            if options.protocols.contains(&Protocol::Vless) {
                let legacy = generate_legacy(&batch.entries, options);
                append_capped(&mut nodes, &mut truncated, max_nodes, legacy);
            }
        } else {
            append_common(
                &mut nodes,
                &mut truncated,
                max_nodes,
                &batch.entries,
                options,
            );
        }
    }
    if nodes.is_empty() {
        nodes.push(Node {
            protocol: Protocol::Vless,
            name: "所有节点获取失败".to_string(),
            address: "127.0.0.1".to_string(),
            port: 80,
            user: "00000000-0000-0000-0000-000000000000".to_string(),
            transport: Transport::Ws,
            tls: false,
            domain: "error.com".to_string(),
            path: "/".to_string(),
            grpc_service_name: options.grpc_service_name.clone(),
            grpc_mode: options.grpc_mode.clone(),
            ech: None,
            vless_version: options.vless_version.clone(),
        });
    }
    Generated { nodes, truncated }
}

fn append_common(
    output: &mut Vec<Node>,
    truncated: &mut bool,
    max_nodes: usize,
    entries: &[SourceEntry],
    options: &Options,
) {
    for protocol in &options.protocols {
        let nodes = entries
            .iter()
            .flat_map(|entry| generate_common_entry(*protocol, entry, options))
            .collect::<Vec<_>>();
        append_capped(output, truncated, max_nodes, nodes);
    }
}

fn append_capped(output: &mut Vec<Node>, truncated: &mut bool, max_nodes: usize, nodes: Vec<Node>) {
    let remaining = max_nodes.saturating_sub(output.len());
    if nodes.len() > remaining {
        *truncated = true;
    }
    output.extend(nodes.into_iter().take(remaining));
}

fn generate_common_entry(protocol: Protocol, entry: &SourceEntry, options: &Options) -> Vec<Node> {
    let base_name = node_base_name(entry);
    let ports = if options.transport == Transport::Grpc {
        grpc_ports(&options.grpc_port_mode)
            .into_iter()
            .map(|port| (port, port == 443))
            .collect::<Vec<_>>()
    } else {
        let config = port_config(options.port_mode, options.port_encrypted_only);
        plan_ports(entry.port, config, protocol != Protocol::Vless)
    };
    ports
        .into_iter()
        .map(|(port, tls)| {
            let tag = match protocol {
                Protocol::Vless => "",
                Protocol::Trojan => "Trojan-",
                Protocol::Vmess => "VMess-",
            };
            Node {
                protocol,
                name: node_remark(&base_name, port, tls, options.transport, tag),
                address: entry.ip.clone(),
                port,
                user: options.user.clone(),
                transport: options.transport,
                tls,
                domain: options.node_domain.clone(),
                path: options.path.clone(),
                grpc_service_name: options.grpc_service_name.clone(),
                grpc_mode: options.grpc_mode.clone(),
                ech: options.ech.clone(),
                vless_version: options.vless_version.clone(),
            }
        })
        .collect()
}

fn generate_legacy(entries: &[SourceEntry], options: &Options) -> Vec<Node> {
    let config = port_config(options.port_mode, options.port_encrypted_only);
    let mut nodes = Vec::new();
    for entry in entries {
        let port = entry.port.unwrap_or(443);
        let base_name = entry
            .name
            .clone()
            .unwrap_or_else(|| entry.ip.clone())
            .chars()
            .map(|ch| if ch.is_whitespace() { '_' } else { ch })
            .collect::<String>();
        if options.transport == Transport::Grpc {
            if port == 443 {
                nodes.push(legacy_node(
                    &entry.ip,
                    &base_name,
                    port,
                    true,
                    Transport::Grpc,
                    "",
                    options,
                ));
            }
            continue;
        }
        let tls = if TLS_PORTS.contains(&port) {
            if !config.https.is_empty() && !config.https.contains(&port) {
                continue;
            }
            true
        } else if NON_TLS_PORTS.contains(&port) {
            if !config.http.is_empty() && !config.http.contains(&port) {
                continue;
            }
            false
        } else {
            if !config.https.is_empty() && !config.https.contains(&443) {
                continue;
            }
            true
        };
        nodes.push(legacy_node(
            &entry.ip,
            &base_name,
            port,
            tls,
            options.transport,
            "",
            options,
        ));
    }
    nodes
}

fn legacy_node(
    address: &str,
    base_name: &str,
    port: u16,
    tls: bool,
    transport: Transport,
    tag: &str,
    options: &Options,
) -> Node {
    Node {
        protocol: Protocol::Vless,
        name: node_remark(base_name, port, tls, transport, tag),
        address: address.to_string(),
        port,
        user: options.user.clone(),
        transport,
        tls,
        domain: options.node_domain.clone(),
        path: options.path.clone(),
        grpc_service_name: options.grpc_service_name.clone(),
        grpc_mode: options.grpc_mode.clone(),
        ech: options.ech.clone(),
        vless_version: options.vless_version.clone(),
    }
}

fn preferred_domains(sources: &[DomainSource]) -> Vec<&'static str> {
    let mut seen = HashSet::new();
    let mut domains = Vec::new();
    for source in sources {
        let group = match source {
            DomainSource::Default => &DEFAULT_DOMAINS[..],
            DomainSource::Community => &COMMUNITY_DOMAINS[..],
            DomainSource::Official => &OFFICIAL_DOMAINS[..],
        };
        for domain in group {
            if seen.insert(*domain) {
                domains.push(*domain);
            }
        }
    }
    domains
}

fn port_config(mode: PortMode, encrypted_only: bool) -> PortConfig {
    match mode {
        PortMode::Std if encrypted_only => PortConfig {
            https: &TLS_PORTS[..1],
            http: &[],
        },
        PortMode::Std => PortConfig {
            https: &[],
            http: &NON_TLS_PORTS[..1],
        },
        PortMode::All => PortConfig {
            https: &TLS_PORTS,
            http: &NON_TLS_PORTS,
        },
        PortMode::Sel if encrypted_only => PortConfig {
            https: &TLS_PORTS,
            http: &[],
        },
        PortMode::Sel => PortConfig {
            https: &[],
            http: &NON_TLS_PORTS,
        },
        PortMode::Unknown => PortConfig {
            https: &TLS_PORTS[..1],
            http: &NON_TLS_PORTS[..1],
        },
    }
}

fn plan_ports(port: Option<u16>, config: PortConfig, filter_non_tls: bool) -> Vec<(u16, bool)> {
    if let Some(port) = port {
        if NON_TLS_PORTS.contains(&port) {
            if filter_non_tls && !config.http.is_empty() && !config.http.contains(&port) {
                return Vec::new();
            }
            return vec![(port, false)];
        }
        return vec![(port, true)];
    }
    config
        .https
        .iter()
        .map(|port| (*port, true))
        .chain(config.http.iter().map(|port| (*port, false)))
        .collect()
}

fn grpc_ports(mode: &str) -> Vec<u16> {
    match mode {
        "80" => vec![80],
        "both" => vec![443, 80],
        _ => vec![443],
    }
}

fn node_base_name(entry: &SourceEntry) -> String {
    let raw = entry
        .isp
        .clone()
        .unwrap_or_else(|| entry.name.clone().unwrap_or_else(|| entry.ip.clone()));
    let mut base = raw
        .chars()
        .map(|ch| if ch.is_whitespace() { '_' } else { ch })
        .collect::<String>();
    let has_colo = entry
        .colo
        .as_deref()
        .map(str::trim)
        .is_some_and(|value| !value.is_empty());
    // 来源备注不含 IP 时同批 IP 会重名，Clash 重名会让整份配置失效
    if !has_colo && !base.contains(&entry.ip) {
        base = format!("{base}_{}", entry.ip);
    }
    match entry
        .colo
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(colo) => format!("{base}-{colo}"),
        None => base,
    }
}

fn node_remark(base: &str, port: u16, tls: bool, transport: Transport, tag: &str) -> String {
    let transport = match transport {
        Transport::Ws => "WS",
        Transport::Xhttp => "XHTTP",
        Transport::Grpc => "gRPC",
    };
    let suffix = if transport == "gRPC" {
        ""
    } else if tls {
        "-TLS"
    } else {
        ""
    };
    format!("{base}-{port}-{tag}{transport}{suffix}")
}

impl Node {
    pub fn uri(&self) -> String {
        match self.protocol {
            Protocol::Vless | Protocol::Trojan => {
                let scheme = if self.protocol == Protocol::Vless {
                    "vless"
                } else {
                    "trojan"
                };
                let mut params = Vec::new();
                if self.protocol == Protocol::Vless {
                    params.push(("encryption".to_string(), "none".to_string()));
                }
                params.push((
                    "security".to_string(),
                    if self.tls { "tls" } else { "none" }.to_string(),
                ));
                if self.transport == Transport::Grpc {
                    params.extend([
                        ("sni".to_string(), self.domain.clone()),
                        ("fp".to_string(), "chrome".to_string()),
                        ("type".to_string(), "grpc".to_string()),
                        ("serviceName".to_string(), self.grpc_service_name.clone()),
                        ("mode".to_string(), self.grpc_mode.clone()),
                    ]);
                } else {
                    if self.tls {
                        params.extend([
                            ("sni".to_string(), self.domain.clone()),
                            ("fp".to_string(), "chrome".to_string()),
                        ]);
                    }
                    params.extend([
                        (
                            "type".to_string(),
                            transport_name(self.transport).to_string(),
                        ),
                        ("host".to_string(), self.domain.clone()),
                        ("path".to_string(), self.path.clone()),
                    ]);
                    if self.transport == Transport::Ws && self.protocol == Protocol::Vless {
                        params.push(("ver".to_string(), self.vless_version.clone()));
                    }
                }
                if let Some(ech) = &self.ech {
                    if self.transport == Transport::Grpc || self.tls {
                        params.extend([
                            ("alpn".to_string(), ECH_ALPN.to_string()),
                            ("ech".to_string(), ech.clone()),
                        ]);
                    }
                }
                let query = params
                    .iter()
                    .map(|(key, value)| format!("{}={}", form_encode(key), form_encode(value)))
                    .collect::<Vec<_>>()
                    .join("&");
                format!(
                    "{scheme}://{}@{}:{}?{query}#{}",
                    userinfo_encode(&self.user),
                    uri_address(&self.address),
                    self.port,
                    fragment_encode(&self.name)
                )
            }
            Protocol::Vmess => {
                let config = VmessConfig {
                    v: "2",
                    ps: &self.name,
                    add: &self.address,
                    port: self.port.to_string(),
                    id: &self.user,
                    aid: "0",
                    scy: "auto",
                    net: transport_name(self.transport),
                    kind: "none",
                    host: &self.domain,
                    path: if self.transport == Transport::Grpc {
                        &self.grpc_service_name
                    } else {
                        &self.path
                    },
                    tls: if self.tls { "tls" } else { "none" },
                    sni: (self.transport == Transport::Grpc || self.tls)
                        .then_some(self.domain.as_str()),
                    fp: (self.transport == Transport::Grpc || self.tls).then_some("chrome"),
                };
                let json = serde_json::to_vec(&config).expect("VMess 配置可序列化");
                format!("vmess://{}", BASE64.encode(json))
            }
        }
    }
}

#[derive(Serialize)]
struct VmessConfig<'a> {
    v: &'static str,
    ps: &'a str,
    add: &'a str,
    port: String,
    id: &'a str,
    aid: &'static str,
    scy: &'static str,
    net: &'static str,
    #[serde(rename = "type")]
    kind: &'static str,
    host: &'a str,
    path: &'a str,
    tls: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    sni: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fp: Option<&'static str>,
}

pub fn render(nodes: &[Node], target: Target) -> AppResult<(String, &'static str)> {
    match target {
        Target::Base64 | Target::Quantumult => Ok((
            BASE64.encode(nodes.iter().map(Node::uri).collect::<Vec<_>>().join("\n")),
            "text/plain; charset=utf-8",
        )),
        Target::Clash => Ok((render_clash(nodes)?, "text/yaml; charset=utf-8")),
        Target::Surge => Ok((render_surge(nodes), "text/plain; charset=utf-8")),
        Target::SingBox => Ok((render_singbox(nodes)?, "application/json; charset=utf-8")),
        Target::Loon => Ok((render_loon(nodes)?, "text/plain; charset=utf-8")),
        Target::Providers => Ok((render_providers(nodes)?, "text/yaml; charset=utf-8")),
    }
}

/// Loon 用逗号分隔字段，`|` 是否需要转义官方文档没写，两者一律换掉以免解析错位。
pub(crate) fn loon_name(name: &str) -> String {
    // 官方文档只证实中文与 ASCII 名称可用，emoji 无任何依据，一律去掉
    let cleaned: String = name
        .chars()
        .filter(|ch| {
            ch.is_ascii_graphic()
                || *ch == ' '
                || matches!(ch, '\u{3000}'..='\u{303f}' | '\u{4e00}'..='\u{9fff}' | '\u{ff00}'..='\u{ffef}')
        })
        .map(|ch| match ch {
            ',' | '|' => '_',
            ch => ch,
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "节点".to_string()
    } else {
        trimmed.to_string()
    }
}

fn loon_node_line(node: &Node, name: &str) -> AppResult<String> {
    if node.ech.is_some() {
        return Err(crate::error::AppError::bad_request(
            "Loon 不支持 ECH，请关闭 ECH 后再生成 Loon 订阅",
        ));
    }
    let mut fields = vec![
        match node.protocol {
            Protocol::Vless => "VLESS".to_string(),
            Protocol::Trojan => "trojan".to_string(),
            Protocol::Vmess => "vmess".to_string(),
        },
        node.address.clone(),
        node.port.to_string(),
    ];
    match node.protocol {
        Protocol::Vmess => {
            fields.push("aes-128-gcm".to_string());
            fields.push(format!("\"{}\"", node.user));
            fields.push("alterId=0".to_string());
        }
        Protocol::Vless | Protocol::Trojan => fields.push(format!("\"{}\"", node.user)),
    }
    match node.transport {
        Transport::Ws => {
            fields.push("transport=ws".to_string());
            fields.push(format!("path=\"{}\"", node.path));
            fields.push(format!("host=\"{}\"", node.domain));
        }
        Transport::Xhttp => {
            fields.push("transport=xhttp".to_string());
            fields.push(format!("path=\"{}\"", node.path));
            fields.push(format!("host=\"{}\"", node.domain));
            fields.push("xhttp-mode=auto".to_string());
        }
        Transport::Grpc => {
            fields.push("transport=grpc".to_string());
            fields.push(format!("grpc-service-name=\"{}\"", node.grpc_service_name));
            let mode = if node.grpc_mode == "multi" {
                "multi"
            } else {
                "gun"
            };
            fields.push(format!("grpc-mode={mode}"));
        }
    }
    fields.push(format!("over-tls={}", node.tls));
    if node.tls {
        fields.push(format!("sni={}", node.domain));
    }
    fields.push("udp=true".to_string());
    Ok(format!("{name} = {}", fields.join(",")))
}

/// 返回 (去重后的 Loon 节点名, [Proxy] 段的行为)，模板旧格式也要复用同一份命名。
pub(crate) fn loon_proxies(nodes: &[Node]) -> AppResult<(Vec<String>, Vec<String>)> {
    let sanitized: Vec<String> = nodes.iter().map(|node| loon_name(&node.name)).collect();
    let names = unique_names(sanitized.iter().map(String::as_str));
    let mut proxies = Vec::new();
    for (node, name) in nodes.iter().zip(&names) {
        proxies.push(loon_node_line(node, name)?);
    }
    Ok((names, proxies))
}

fn render_loon(nodes: &[Node]) -> AppResult<String> {
    let (names, proxies) = loon_proxies(nodes)?;

    // 自动选择/故障转移/负载均衡只挂前 64 个节点，避免 Loon 逐个测速拖慢首启
    let probe_members = if names.len() > 64 {
        &names[..64]
    } else {
        names.as_slice()
    }
    .join(",");
    let mut groups = vec![
        format!("自动选择 = url-test,{probe_members},url={PROBE_URL},interval=600,tolerance=50"),
        format!(
            "故障转移 = fallback,{probe_members},url={PROBE_URL},interval=600,max-timeout=3000"
        ),
        format!(
            "负载均衡 = load-balance,{probe_members},url={PROBE_URL},interval=600,algorithm=round-robin,max-timeout=3000"
        ),
    ];
    let providers = crate::market::provider_members(&names);
    let has_providers = !providers.is_empty();
    if has_providers {
        groups.push(format!(
            "{} = select,{}",
            crate::market::GROUP_NAME,
            providers.join(",")
        ));
    }
    let mut selector = vec![
        "自动选择".to_string(),
        "故障转移".to_string(),
        "负载均衡".to_string(),
    ];
    if has_providers {
        selector.extend(
            names
                .iter()
                .filter(|name| !crate::market::is_provider_node(name))
                .cloned(),
        );
        selector.push(crate::market::GROUP_NAME.to_string());
    } else {
        selector.extend(names.iter().cloned());
    }
    selector.push("DIRECT".to_string());
    groups.insert(0, format!("PROXY = select,{}", selector.join(",")));

    let mut output = String::from("[Proxy]\n");
    output.push_str(&proxies.join("\n"));
    output.push_str("\n\n[Proxy Group]\n");
    output.push_str(&groups.join("\n"));
    output.push_str("\n\n[Rule]\nDOMAIN-SUFFIX,local,DIRECT\nIP-CIDR,127.0.0.0/8,DIRECT,no-resolve\ngeoip,cn,DIRECT\nFINAL,PROXY\n");
    Ok(output)
}

fn singbox_outbound(node: &Node, tag: &str) -> AppResult<JsonValue> {
    let transport = match node.transport {
        Transport::Ws => json!({"type": "ws", "path": node.path, "headers": {"Host": node.domain}}),
        Transport::Grpc => {
            if node.grpc_mode == "multi" {
                return Err(crate::error::AppError::bad_request(
                    "sing-box 1.13 起移除了 gRPC multi-mode，请把 gRPC 模式改为 gun 后再生成 sing-box 订阅",
                ));
            }
            json!({"type": "grpc", "service_name": node.grpc_service_name})
        }
        Transport::Xhttp => {
            return Err(crate::error::AppError::bad_request(
                "sing-box 不支持 XHTTP 传输，请改用 WebSocket 或 gRPC 后再生成 sing-box 订阅",
            ));
        }
    };
    let mut tls = json!({ "enabled": node.tls });
    if node.tls {
        tls["server_name"] = json!(node.domain);
        tls["utls"] = json!({"enabled": true, "fingerprint": "chrome"});
        if let Some(ech_domain) = node
            .ech
            .as_deref()
            .and_then(|value| value.split_once('+'))
            .map(|(domain, _)| domain)
        {
            tls["ech"] = json!({"enabled": true, "query_server_name": ech_domain});
        }
    }
    let mut outbound = json!({
        "type": protocol_name(node.protocol),
        "tag": tag,
        "server": node.address,
        "server_port": node.port,
    });
    match node.protocol {
        Protocol::Vless => outbound["uuid"] = json!(node.user),
        Protocol::Trojan => outbound["password"] = json!(node.user),
        Protocol::Vmess => {
            outbound["uuid"] = json!(node.user);
            outbound["security"] = json!("auto");
            outbound["alter_id"] = json!(0);
        }
    }
    outbound["tls"] = tls;
    outbound["transport"] = transport;
    Ok(outbound)
}

fn render_singbox(nodes: &[Node]) -> AppResult<String> {
    let names = unique_names(nodes.iter().map(|node| node.name.as_str()));
    let mut proxies = Vec::new();
    for (node, name) in nodes.iter().zip(&names) {
        proxies.push(singbox_outbound(node, name)?);
    }
    let providers: Vec<JsonValue> = names
        .iter()
        .filter(|name| crate::market::is_provider_node(name))
        .cloned()
        .map(JsonValue::String)
        .collect();
    let has_providers = !providers.is_empty();
    let members: Vec<JsonValue> = names
        .into_iter()
        .filter(|name| !crate::market::is_provider_node(name))
        .map(JsonValue::String)
        .collect();
    // 只选了提供商时自动组不能为空，否则 sing-box 直接拒绝整份配置
    let auto_members = if members.is_empty() {
        providers.clone()
    } else {
        members.clone()
    };
    let mut selector = members;
    if has_providers {
        selector.push(json!(crate::market::GROUP_NAME));
    }
    selector.push(json!("AUTO"));
    selector.push(json!("DIRECT"));
    selector.push(json!("REJECT"));
    let mut outbounds = Vec::new();
    if has_providers {
        outbounds.push(json!({
            "type": "selector",
            "tag": crate::market::GROUP_NAME,
            "outbounds": providers,
        }));
    }
    outbounds.extend([
        json!({"type": "selector", "tag": "PROXY", "outbounds": selector}),
        json!({
            "type": "urltest",
            "tag": "AUTO",
            "outbounds": auto_members,
            "url": PROBE_URL,
            "interval": "3m",
            "tolerance": 50
        }),
    ]);
    outbounds.extend(proxies);
    outbounds.push(json!({"type": "direct", "tag": "DIRECT"}));
    outbounds.push(json!({"type": "block", "tag": "REJECT"}));
    let config = json!({
        "log": {"level": "info"},
        "inbounds": [{
            "type": "mixed",
            "tag": "mixed-in",
            "listen": "127.0.0.1",
            "listen_port": 2080
        }],
        "outbounds": outbounds,
        "route": {
            "rules": [{"action": "sniff"}, {"protocol": "dns", "action": "hijack-dns"}],
            "final": "PROXY"
        }
    });
    serde_json::to_string_pretty(&config).map_err(crate::error::AppError::internal)
}

pub(crate) fn clash_proxies(nodes: &[Node]) -> (Vec<YamlValue>, Vec<String>) {
    let names = unique_names(nodes.iter().map(|node| node.name.as_str()));
    let mut proxies = Vec::new();
    for (node, name) in nodes.iter().zip(&names) {
        let mut proxy = Mapping::new();
        insert(&mut proxy, "name", name.as_str());
        insert(&mut proxy, "type", protocol_name(node.protocol));
        insert(&mut proxy, "server", node.address.as_str());
        insert(&mut proxy, "port", node.port);
        match node.protocol {
            Protocol::Vless => {
                insert(&mut proxy, "uuid", node.user.as_str());
            }
            Protocol::Trojan => {
                insert(&mut proxy, "password", node.user.as_str());
            }
            Protocol::Vmess => {
                insert(&mut proxy, "uuid", node.user.as_str());
                insert(&mut proxy, "alterId", 0);
                insert(&mut proxy, "cipher", "auto");
            }
        }
        insert(&mut proxy, "tls", node.tls);
        if node.tls {
            insert(&mut proxy, "servername", node.domain.as_str());
            // 经典 Clash 只认 sni，mihomo 两个都收，同时写不影响新版
            insert(&mut proxy, "sni", node.domain.as_str());
            insert(&mut proxy, "client-fingerprint", "chrome");
        }
        insert(&mut proxy, "network", transport_name(node.transport));
        let mut opts = Mapping::new();
        match node.transport {
            Transport::Grpc => {
                insert(
                    &mut opts,
                    "grpc-service-name",
                    node.grpc_service_name.as_str(),
                );
            }
            Transport::Ws => {
                insert(&mut opts, "path", node.path.as_str());
                let mut headers = Mapping::new();
                insert(&mut headers, "Host", node.domain.as_str());
                opts.insert(
                    YamlValue::String("headers".into()),
                    YamlValue::Mapping(headers),
                );
            }
            Transport::Xhttp => {
                insert(&mut opts, "path", node.path.as_str());
                insert(&mut opts, "host", node.domain.as_str());
                insert(&mut opts, "mode", "auto");
            }
        }
        let opts_key = match node.transport {
            Transport::Grpc => "grpc-opts",
            Transport::Ws => "ws-opts",
            Transport::Xhttp => "xhttp-opts",
        };
        proxy.insert(YamlValue::String(opts_key.into()), YamlValue::Mapping(opts));
        if let Some(ech_domain) = node
            .ech
            .as_deref()
            .and_then(|value| value.split_once('+'))
            .map(|(domain, _)| domain)
        {
            if node.transport == Transport::Grpc || node.tls {
                let mut ech = Mapping::new();
                insert(&mut ech, "enable", true);
                insert(&mut ech, "query-server-name", ech_domain);
                proxy.insert(
                    YamlValue::String("ech-opts".into()),
                    YamlValue::Mapping(ech),
                );
            }
        }
        proxies.push(YamlValue::Mapping(proxy));
    }
    (proxies, names)
}

/// mihomo 的 proxy-providers 只吃 `proxies:` YAML，不解析订阅链接列表。
fn render_providers(nodes: &[Node]) -> AppResult<String> {
    let (proxies, _) = clash_proxies(nodes);
    let mut config = Mapping::new();
    config.insert(
        YamlValue::String("proxies".into()),
        YamlValue::Sequence(proxies),
    );
    let mut yaml = serde_yaml::to_string(&config).map_err(crate::error::AppError::internal)?;
    if yaml.starts_with("---\n") {
        yaml = yaml.replacen("---\n", "", 1);
    }
    Ok(yaml)
}

fn render_clash(nodes: &[Node]) -> AppResult<String> {
    let (proxies, names) = clash_proxies(nodes);
    let mut config = Mapping::new();
    insert(&mut config, "port", 7890);
    insert(&mut config, "socks-port", 7891);
    insert(&mut config, "allow-lan", false);
    insert(&mut config, "mode", "rule");
    insert(&mut config, "log-level", "info");
    config.insert(
        YamlValue::String("proxies".into()),
        YamlValue::Sequence(proxies),
    );
    let mut group = Mapping::new();
    insert(&mut group, "name", "PROXY");
    insert(&mut group, "type", "select");
    let providers = crate::market::provider_members(&names);
    let has_providers = !providers.is_empty();
    let mut groups: Vec<YamlValue> = Vec::new();
    if has_providers {
        // 提供商线路单独成组，客户端里整组切换；没选提供商时这段完全不产生
        let mut entry = Mapping::new();
        insert(&mut entry, "name", crate::market::GROUP_NAME);
        insert(&mut entry, "type", "select");
        entry.insert(
            YamlValue::String("proxies".into()),
            YamlValue::Sequence(providers.into_iter().map(YamlValue::String).collect()),
        );
        groups.push(YamlValue::Mapping(entry));
    }
    let mut proxy_members: Vec<String> = names
        .into_iter()
        .filter(|name| !crate::market::is_provider_node(name))
        .collect();
    if has_providers {
        proxy_members.push(crate::market::GROUP_NAME.to_string());
    }
    group.insert(
        YamlValue::String("proxies".into()),
        YamlValue::Sequence(proxy_members.into_iter().map(YamlValue::String).collect()),
    );
    groups.push(YamlValue::Mapping(group));
    config.insert(
        YamlValue::String("proxy-groups".into()),
        YamlValue::Sequence(groups),
    );
    let rules = vec![
        "DOMAIN-SUFFIX,local,DIRECT",
        "IP-CIDR,127.0.0.0/8,DIRECT",
        "GEOIP,CN,DIRECT",
        "MATCH,PROXY",
    ]
    .into_iter()
    .map(|rule| YamlValue::String(rule.to_string()))
    .collect();
    config.insert(
        YamlValue::String("rules".into()),
        YamlValue::Sequence(rules),
    );
    let mut yaml = serde_yaml::to_string(&config).map_err(crate::error::AppError::internal)?;
    if yaml.starts_with("---\n") {
        yaml = yaml.replacen("---\n", "", 1);
    }
    Ok(yaml)
}

fn render_surge(nodes: &[Node]) -> String {
    let names = unique_names(nodes.iter().map(|node| node.name.as_str()));
    let mut output = String::from("[Proxy]\n");
    for (node, name) in nodes.iter().zip(&names) {
        let name = surge_value(name);
        let server = surge_value(&node.address);
        let domain = surge_value(&node.domain);
        let auth = match node.protocol {
            Protocol::Trojan => format!("password={}", surge_value(&node.user)),
            Protocol::Vless | Protocol::Vmess => format!("username={}", surge_value(&node.user)),
        };
        let mut fields = vec![
            protocol_name(node.protocol).to_string(),
            server,
            node.port.to_string(),
            auth,
            format!("tls={}", node.tls),
        ];
        match node.transport {
            Transport::Grpc => {
                fields.push("grpc=true".to_string());
                fields.push(format!(
                    "grpc-service-name={}",
                    surge_value(&node.grpc_service_name)
                ));
            }
            Transport::Ws | Transport::Xhttp => {
                fields.push("ws=true".to_string());
                fields.push(format!("ws-path={}", surge_value(&node.path)));
                fields.push(format!("ws-headers=Host:{domain}"));
            }
        }
        if node.tls {
            fields.push(format!("sni={domain}"));
        }
        output.push_str(&format!("{name} = {}\n", fields.join(", ")));
    }
    output.push_str("\n[Proxy Group]\nPROXY = select, ");
    output.push_str(
        &names
            .iter()
            .map(|name| surge_value(name))
            .collect::<Vec<_>>()
            .join(", "),
    );
    output.push('\n');
    output
}

fn insert<T>(mapping: &mut Mapping, key: &str, value: T)
where
    YamlValue: From<T>,
{
    mapping.insert(YamlValue::String(key.to_string()), YamlValue::from(value));
}

fn unique_names<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut used = HashSet::new();
    let mut result = Vec::new();
    for (index, name) in names.enumerate() {
        let name = if name.is_empty() {
            format!("节点{}", index + 1)
        } else {
            name.to_string()
        };
        let mut candidate = name.clone();
        let mut duplicate = 2;
        while used.contains(&candidate) {
            candidate = format!("{name} ({duplicate})");
            duplicate += 1;
        }
        used.insert(candidate.clone());
        result.push(candidate);
    }
    result
}

fn transport_name(transport: Transport) -> &'static str {
    match transport {
        Transport::Ws => "ws",
        Transport::Xhttp => "xhttp",
        Transport::Grpc => "grpc",
    }
}

fn protocol_name(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::Vless => "vless",
        Protocol::Trojan => "trojan",
        Protocol::Vmess => "vmess",
    }
}

fn uri_address(address: &str) -> String {
    if address.contains(':') {
        format!("[{address}]")
    } else {
        address.to_string()
    }
}

fn userinfo_encode(value: &str) -> String {
    let mut output = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            output.push(byte as char);
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
    }
    output
}

fn form_encode(value: &str) -> String {
    let mut output = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'*') {
            output.push(byte as char);
        } else if byte == b' ' {
            output.push('+');
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
    }
    output
}

fn fragment_encode(value: &str) -> String {
    let mut output = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
        {
            output.push(byte as char);
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
    }
    output
}

fn surge_value(value: &str) -> String {
    value
        .chars()
        .map(|ch| match ch {
            ',' => "%2C".to_string(),
            '\n' | '\r' => String::new(),
            ch => ch.to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::IspFilters;

    fn options() -> Options {
        Options {
            user: "11111111-2222-3333-4444-555555555555".into(),
            worker_domain: "vps.example.com".into(),
            node_domain: "worker.example.com".into(),
            target: Target::Base64,
            path: "/ws".into(),
            preferred_domains: false,
            domain_sources: vec![DomainSource::Default],
            protocols: vec![Protocol::Vless],
            filters: IspFilters {
                ipv4: true,
                ipv6: true,
                mobile: true,
                unicom: true,
                telecom: true,
            },
            ip_sources: Vec::new(),
            use_legacy_sources: false,
            legacy: crate::options::LegacyOptions {
                epi: false,
                egi: false,
                piu: String::new(),
            },
            port_mode: PortMode::Std,
            port_encrypted_only: true,
            vless_version: "20240405".into(),
            transport: Transport::Ws,
            grpc_service_name: "grpc-service".into(),
            grpc_mode: "gun".into(),
            grpc_port_mode: "443".into(),
            ech: None,
            template: None,
            template_modern: None,
            ruleset_inline: None,
            axis_dns: None,
        }
    }

    fn entry() -> SourceEntry {
        SourceEntry {
            ip: "1.1.1.1".into(),
            port: None,
            name: None,
            isp: Some("电信".into()),
            colo: Some("01".into()),
        }
    }

    #[test]
    fn generates_deterministic_vless_ws_link() {
        let opts = options();
        let sources = LoadedSources {
            batches: vec![crate::sources::SourceBatch {
                entries: vec![entry()],
                legacy: false,
            }],
            truncated: false,
        };
        let generated = generate(&opts, &sources, 100);
        assert_eq!(generated.nodes.len(), 1);
        assert_eq!(generated.nodes[0].name, "电信-01-443-WS-TLS");
        assert_eq!(
            generated.nodes[0].uri(),
            "vless://11111111-2222-3333-4444-555555555555@1.1.1.1:443?encryption=none&security=tls&sni=worker.example.com&fp=chrome&type=ws&host=worker.example.com&path=%2Fws&ver=20240405#%E7%94%B5%E4%BF%A1-01-443-WS-TLS"
        );
        let first = render(&generated.nodes, Target::Base64).unwrap().0;
        let second = render(&generated.nodes, Target::Base64).unwrap().0;
        assert_eq!(first, second);
    }

    #[test]
    fn encodes_password_in_userinfo_and_keeps_vvhan_names_unique() {
        let mut opts = options();
        opts.user = "p@ss:word".into();
        let sources = LoadedSources {
            batches: vec![crate::sources::SourceBatch {
                entries: vec![SourceEntry {
                    ip: "1.1.1.1".into(),
                    port: Some(443),
                    name: Some("电信_1.1.1.1".into()),
                    isp: None,
                    colo: None,
                }],
                legacy: false,
            }],
            truncated: false,
        };
        let generated = generate(&opts, &sources, 100);
        assert!(generated.nodes[0].uri().contains("p%40ss%3Aword@"));
        assert_eq!(generated.nodes[0].name, "电信_1.1.1.1-443-WS-TLS");
    }

    #[test]
    fn expands_ports_and_keeps_explicit_non_tls_port() {
        let mut opts = options();
        opts.port_mode = PortMode::All;
        let sources = LoadedSources {
            batches: vec![crate::sources::SourceBatch {
                entries: vec![entry()],
                legacy: false,
            }],
            truncated: false,
        };
        assert_eq!(generate(&opts, &sources, 100).nodes.len(), 13);
        opts.protocols = vec![Protocol::Trojan];
        opts.port_encrypted_only = true;
        opts.port_mode = PortMode::Std;
        let mut item = entry();
        item.port = Some(80);
        let sources = LoadedSources {
            batches: vec![crate::sources::SourceBatch {
                entries: vec![item],
                legacy: false,
            }],
            truncated: false,
        };
        let nodes = generate(&opts, &sources, 100).nodes;
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].port, 80);
        assert!(!nodes[0].tls);
        assert!(nodes[0].name.contains("Trojan-WS"));
    }

    #[test]
    fn grpc_ignores_source_port_and_adds_ech() {
        let mut opts = options();
        opts.transport = Transport::Grpc;
        opts.grpc_port_mode = "both".to_string();
        opts.ech = Some("ech.example.com+https://dns.example/dns".into());
        let mut item = entry();
        item.port = Some(2053);
        let sources = LoadedSources {
            batches: vec![crate::sources::SourceBatch {
                entries: vec![item],
                legacy: false,
            }],
            truncated: false,
        };
        let nodes = generate(&opts, &sources, 100).nodes;
        assert_eq!(nodes.len(), 2);
        assert!(nodes[0].uri().contains(":443?"));
        assert!(nodes[1].uri().contains(":80?"));
        assert!(
            nodes[0]
                .uri()
                .contains("ech=ech.example.com%2Bhttps%3A%2F%2Fdns.example%2Fdns")
        );
    }

    #[test]
    fn renders_clash_with_unique_names_and_ipv6() {
        let mut node = Node {
            protocol: Protocol::Vmess,
            name: "节点".into(),
            address: "2606:4700:4700::1111".into(),
            port: 443,
            user: "id".into(),
            transport: Transport::Grpc,
            tls: true,
            domain: "example.com".into(),
            path: "/".into(),
            grpc_service_name: "service".into(),
            grpc_mode: "gun".into(),
            ech: None,
            vless_version: "20240405".into(),
        };
        let duplicate = node.clone();
        let yaml = render_clash(&[node.clone(), duplicate]).unwrap();
        assert!(yaml.contains("type: vmess"));
        assert!(yaml.contains("server: 2606:4700:4700::1111"));
        assert!(yaml.contains("name: 节点 (2)"));
        assert!(yaml.contains("grpc-service-name: service"));
        assert!(node.uri().starts_with("vmess://"));
        node.protocol = Protocol::Vless;
        assert!(node.uri().contains("@[2606:4700:4700::1111]:443"));
    }

    #[test]
    fn fallback_node_is_visible() {
        let opts = options();
        let generated = generate(
            &opts,
            &LoadedSources {
                batches: Vec::new(),
                truncated: false,
            },
            100,
        );
        assert_eq!(generated.nodes[0].name, "所有节点获取失败");
        assert_eq!(generated.nodes[0].address, "127.0.0.1");
    }

    fn singbox_node(transport: Transport) -> Node {
        Node {
            protocol: Protocol::Vless,
            name: "节点一".into(),
            address: "104.18.1.1".into(),
            port: 443,
            user: "uuid-1".into(),
            transport,
            tls: true,
            domain: "worker.example.com".into(),
            path: "/kawakawa".into(),
            grpc_service_name: "grpc-service".into(),
            grpc_mode: "gun".into(),
            ech: None,
            vless_version: "20240405".into(),
        }
    }

    #[test]
    fn singbox_renders_selector_urltest_and_transports() {
        let mut grpc = singbox_node(Transport::Grpc);
        grpc.name = "节点二".into();
        let value: serde_json::Value =
            serde_json::from_str(&render_singbox(&[singbox_node(Transport::Ws), grpc]).unwrap())
                .unwrap();
        let outbounds = value["outbounds"].as_array().unwrap();
        assert_eq!(outbounds[0]["type"], "selector");
        assert_eq!(outbounds[0]["tag"], "PROXY");
        assert_eq!(outbounds[1]["type"], "urltest");
        assert_eq!(outbounds[1]["url"], PROBE_URL);
        assert_eq!(outbounds[2]["transport"]["type"], "ws");
        assert_eq!(
            outbounds[2]["transport"]["headers"]["Host"],
            "worker.example.com"
        );
        assert_eq!(outbounds[2]["tls"]["server_name"], "worker.example.com");
        assert_eq!(outbounds[3]["transport"]["type"], "grpc");
        assert_eq!(outbounds[3]["transport"]["service_name"], "grpc-service");
        assert_eq!(outbounds[outbounds.len() - 2]["type"], "direct");
        assert_eq!(outbounds[outbounds.len() - 1]["type"], "block");
        assert_eq!(value["route"]["final"], "PROXY");
    }

    #[test]
    fn singbox_rejects_transports_it_cannot_express() {
        let error = render_singbox(&[singbox_node(Transport::Xhttp)]).unwrap_err();
        assert!(format!("{error:?}").contains("XHTTP"));
        let mut multi = singbox_node(Transport::Grpc);
        multi.grpc_mode = "multi".into();
        let error = render_singbox(&[multi]).unwrap_err();
        assert!(format!("{error:?}").contains("multi"));
    }

    #[test]
    fn loon_renders_sections_groups_and_final_rule() {
        let mut xhttp = singbox_node(Transport::Xhttp);
        xhttp.name = "🚀 S5公益优选 | HK | 1.2.3.4".into();
        let mut grpc = singbox_node(Transport::Grpc);
        grpc.name = "节点二".into();
        grpc.grpc_mode = "multi".into();
        let text = render_loon(&[xhttp, grpc]).unwrap();
        assert!(text.contains("[Proxy]\n"));
        assert!(text.contains("[Proxy Group]"));
        assert!(text.contains("PROXY = select,自动选择,故障转移,负载均衡,"));
        assert!(text.contains("负载均衡 = load-balance,"));
        assert!(text.contains("algorithm=round-robin"));
        assert!(text.contains("url=https://www.gstatic.com/generate_204"));
        assert!(!text.contains("url=http://"));
        assert!(text.ends_with("FINAL,PROXY\n"));
        // 逗号与竖线会打乱 Loon 的字段分隔，必须被替换
        assert!(text.contains("S5公益优选 _ HK _ 1.2.3.4 = VLESS,104.18.1.1,443,"));
        assert!(!text.contains("🚀"), "Loon 名称不应保留 emoji");
        assert!(text.contains("transport=xhttp"));
        assert!(text.contains("xhttp-mode=auto"));
        assert!(text.contains("grpc-mode=multi"));
        assert!(text.contains("over-tls=true,sni=worker.example.com,udp=true"));
        assert!(!text.contains("obfs="));
    }

    #[test]
    fn loon_rejects_ech_it_cannot_express() {
        let mut node = singbox_node(Transport::Ws);
        node.ech = Some("ech.example.com+https://dns.example/dns".into());
        let error = render_loon(&[node]).unwrap_err();
        assert!(format!("{error:?}").contains("ECH"));
    }
}
