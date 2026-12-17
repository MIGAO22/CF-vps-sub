//! 链接自检：把用户页面上勾选出来的每一项**当作事实去核对**，而不是当作输入收下就算。
//!
//! 这个模块存在的原因是一连串同类型的坑：参数写错了、开关同时开着但服务端只取其中一个、
//! 端点域名和回源域名指向不同机器、生成的分组引用了不存在的节点——这些在页面上全都
//! 表现成「我明明填了」。凡是能被静态判定的矛盾，就在这里当场说破；
//! 需要联网才能判定的（回源上有没有服务、边缘证书是否公网）由 origin 模块和
//! `/api/market` 那一侧负责，这里只负责不替它们背书。

use serde_json::Value as JsonValue;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// `bad` 等于这条链接一定拿不到可用节点，`warn` 是能用但和用户预期可能不符。
    pub severity: String,
    pub text: String,
}

impl Finding {
    pub(crate) fn bad(text: impl Into<String>) -> Self {
        Self {
            severity: "bad".into(),
            text: text.into(),
        }
    }

    pub(crate) fn warn(text: impl Into<String>) -> Self {
        Self {
            severity: "warn".into(),
            text: text.into(),
        }
    }

    pub(crate) fn info(text: impl Into<String>) -> Self {
        Self {
            severity: "info".into(),
            text: text.into(),
        }
    }

    pub fn mark(&self) -> &'static str {
        match self.severity.as_str() {
            "bad" => "❌",
            "warn" => "⚠️",
            _ => "ℹ️",
        }
    }

    pub fn to_json(&self) -> JsonValue {
        serde_json::json!({ "severity": self.severity, "mark": self.mark(), "text": self.text })
    }
}

/// 页面之外才知道的事实，用来判断参数是否自相矛盾。
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// 边缘市场里已选提供商的数量（`market=yes` 但为 0 时链接里不会有提供商节点）。
    pub market_providers: usize,
    /// 提供商节点会用的 SNI，空表示没配端点域名。
    pub endpoint_domain: String,
    /// SNI 来自页面还是环境变量。
    pub sni_source: String,
    /// 回源域名（首页那个）与端点映射里存的回源是否一致。
    pub origin_matches_home: bool,
    /// 当前回源上一次的体检结论。
    pub origin_check: String,
    pub origin_check_text: String,
}

fn yes(query: &JsonValue, key: &str) -> bool {
    query.get(key).and_then(|value| value.as_str()) == Some("yes")
}

fn value<'a>(query: &'a JsonValue, key: &str) -> Option<&'a str> {
    query.get(key).and_then(|value| value.as_str())
}

/// 传输协议在 `Options` 里是单选（gRPC > xhttp > WS），页面上的勾选却是多选。
/// 不一致时必须说破，否则用户会以为三种传输都在。
fn transport_findings(query: &JsonValue, out: &mut Vec<Finding>) {
    let chosen = if yes(query, "eg") {
        "gRPC"
    } else if yes(query, "ex") {
        "XHTTP"
    } else if yes(query, "ws") {
        "WebSocket"
    } else {
        "WebSocket（默认）"
    };
    let on: Vec<&str> = ["eg", "ex", "ws"]
        .iter()
        .filter(|key| yes(query, **key))
        .map(|key| match *key {
            "eg" => "gRPC",
            "ex" => "XHTTP",
            _ => "WebSocket",
        })
        .collect();
    if on.len() > 1 {
        out.push(Finding::warn(format!(
            "传输协议同时勾了 {}，服务端只按 gRPC > XHTTP > WebSocket 取一个：本次节点全部是 {chosen}，其余不会出现在订阅里。",
            on.join("、")
        )));
    }
    let uses_grpc = chosen == "gRPC";
    if !uses_grpc {
        let mut dropped: Vec<&str> = Vec::new();
        if value(query, "grpcServiceName").is_some_and(|item| !item.is_empty()) {
            dropped.push("gRPC 服务名");
        }
        if value(query, "grpcMode").is_some_and(|item| !item.is_empty() && item != "auto") {
            dropped.push("gRPC 模式");
        }
        if value(query, "grpcPortMode").is_some_and(|item| !item.is_empty() && item != "443") {
            dropped.push("gRPC 端口");
        }
        if !dropped.is_empty() {
            out.push(Finding::warn(format!(
                "{} 填了值但本次传输是 {chosen}，这些参数不会生效。",
                dropped.join("、")
            )));
        }
    }
}

/// UUID 形状。填错一位就是一个节点都连不上，而且客户端只会显示超时。
fn credential_findings(query: &JsonValue, user: &str, out: &mut Vec<Finding>) {
    let looks_uuid = user.len() == 36
        && user.chars().filter(|ch| *ch == '-').count() == 4
        && user.chars().all(|ch| ch.is_ascii_hexdigit() || ch == '-');
    if !looks_uuid {
        out.push(Finding::info(format!(
            "链接里的用户标识「{}」不是标准 UUID 形状。若你用的是 VMess/Trojan 密码可以忽略；\
             若这是 VLESS 的 UUID，请核对是否少了一位或混进了空格。",
            user.chars().take(16).collect::<String>()
        )));
    }
    let path = value(query, "path").unwrap_or("");
    if !path.is_empty() && !path.starts_with('/') {
        out.push(Finding::warn(format!(
            "路径「{path}」没有以 / 开头，订阅会补成 /{path}，和客户端里写的那份不一致。"
        )));
    }
    if path.contains(' ') {
        out.push(Finding::warn(
            "路径里有空格，多数客户端会把它截断。".to_string(),
        ));
    }
}

fn source_findings(query: &JsonValue, facts: &Facts, out: &mut Vec<Finding>) {
    let protocols = ["ev", "et", "mess"]
        .iter()
        .filter(|key| yes(query, **key))
        .count();
    if protocols == 0 {
        out.push(Finding::bad(
            "一个协议都没开（VLESS/Trojan/VMess 全关），这条链接不会有任何节点。",
        ));
    }
    let legacy_off = value(query, "ipSources") == Some("none");
    let domain_off = value(query, "domainSources") == Some("none");
    let market_on = yes(query, "market");
    if legacy_off && domain_off && !market_on {
        out.push(Finding::bad(
            "优选 IP、优选域名、边缘市场三组全关，这条链接是空的。",
        ));
    }
    if market_on && facts.market_providers == 0 {
        out.push(Finding::warn(
            "链接要下发提供商节点（market=yes），但边缘市场里一个提供商都没选，节点数会是 0。",
        ));
    }
    let v4_off = value(query, "ipv4") == Some("no");
    let v6_off = value(query, "ipv6") == Some("no");
    if v4_off && v6_off {
        out.push(Finding::bad(
            "IPv4 和 IPv6 同时关掉，优选 IP 地址池会被筛空。",
        ));
    }
}

fn endpoint_findings(query: &JsonValue, facts: &Facts, out: &mut Vec<Finding>) {
    let needs_endpoint = yes(query, "market") || value(query, "axisnow") != Some("no");
    if !needs_endpoint {
        return;
    }
    if facts.endpoint_domain.is_empty() {
        out.push(Finding::bad(
            "提供商线路要用 AxisNow，但还没保存端点域名。提供商节点会沿用源站域名当 SNI，边缘认不出来直接拒绝。",
        ));
        return;
    }
    if !facts.origin_matches_home {
        out.push(Finding::warn(format!(
            "首页域名与端点映射里的回源不是同一个，提供商节点走的是映射里那台机器（SNI {} 来自{}）。",
            facts.endpoint_domain, facts.sni_source
        )));
    }
    match facts.origin_check.as_str() {
        "dead" => out.push(Finding::bad(format!(
            "回源体检判定：{}。提供商节点会整组不通，先改对再下发。",
            facts.origin_check_text
        ))),
        "unknown" => out.push(Finding::warn(format!(
            "回源体检没有定论：{}",
            facts.origin_check_text
        ))),
        "live" => out.push(Finding::info(
            "回源体检确认回源地址上有程序在应答。".to_string(),
        )),
        _ => out.push(Finding::warn(
            "还没做过回源体检，「配置回源」或首页域名那栏会自动跑一次。".to_string(),
        )),
    }
}

/// 直接读渲染出来的订阅，检查结构是否自洽。非 YAML 输出（base64、Loon）只查空不查结构。
pub fn audit_body(body: &str, target: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    if body.trim().is_empty() {
        out.push(Finding::bad("订阅内容为空。"));
        return out;
    }
    let parsed: JsonValue = match serde_yaml::from_str(body) {
        Ok(value) => value,
        Err(_) => {
            out.push(Finding::info(format!(
                "输出不是 Clash YAML（target={target}），只做非空检查；分组引用要到对应客户端里核对。"
            )));
            return out;
        }
    };
    let proxies = parsed["proxies"].as_array().cloned().unwrap_or_default();
    if proxies.is_empty() {
        out.push(Finding::bad(
            "解析结果里 proxies 是空的，客户端会显示 0 个节点。",
        ));
        return out;
    }
    let names: Vec<String> = proxies
        .iter()
        .filter_map(|item| item["name"].as_str().map(ToString::to_string))
        .collect();
    out.push(Finding::info(format!("共 {} 个节点。", names.len())));
    let groups = parsed["proxy-groups"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut missing = 0usize;
    for group in &groups {
        let members = group["proxy"].as_array().cloned().unwrap_or_default();
        for member in members.iter().filter_map(|item| item.as_str()) {
            if member.starts_with("http://") || names.iter().any(|name| name == member) {
                continue;
            }
            // 分组引用别的分组是合法的，先按名字表比一遍再放宽
            let is_group = groups
                .iter()
                .any(|other| other["name"].as_str() == Some(member));
            if !is_group {
                missing += 1;
            }
        }
    }
    if missing > 0 {
        out.push(Finding::bad(format!(
            "有 {missing} 处分组引用了既不存在的节点也不存在的分组，客户端加载时会直接报错或空组。"
        )));
    }
    let providers: Vec<&JsonValue> = proxies
        .iter()
        .filter(|item| {
            item["name"]
                .as_str()
                .is_some_and(|name| name.starts_with("AxisNow-"))
        })
        .collect();
    if !providers.is_empty() {
        let sni_missing = providers
            .iter()
            .filter(|node| node["servername"].as_str().unwrap_or_default().is_empty())
            .count();
        if sni_missing > 0 {
            out.push(Finding::bad(format!(
                "{sni_missing} 个提供商节点没有 servername，边缘会按源站域名拒绝握手。"
            )));
        } else {
            let sni = providers[0]["servername"].as_str().unwrap_or_default();
            out.push(Finding::info(format!(
                "提供商线路 {} 个，SNI 统一为 {sni}。",
                providers.len()
            )));
        }
    }
    out
}

/// 参数 + 事实 + 渲染结果三头对齐，返回按严重度排序的清单。
pub fn run(query: &JsonValue, user: &str, facts: &Facts, body: &str, target: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    transport_findings(query, &mut out);
    credential_findings(query, user, &mut out);
    source_findings(query, facts, &mut out);
    endpoint_findings(query, facts, &mut out);
    out.extend(audit_body(body, target));
    let rank = |item: &Finding| match item.severity.as_str() {
        "bad" => 0u8,
        "warn" => 1,
        _ => 2,
    };
    out.sort_by_key(|item| rank(item));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn findings(query: JsonValue, facts: Facts) -> Vec<String> {
        let body = "proxies:\n- name: 正常节点\n  type: vless\nproxy-groups:\n- name: 🚀 节点选择\n  type: select\n  proxy:\n  - 正常节点\n";
        run(
            &query,
            "ca01ed10-90a3-4a3e-86a9-f10517d8ff50",
            &facts,
            body,
            "clash",
        )
        .into_iter()
        .map(|item| item.text)
        .collect()
    }

    fn facts() -> Facts {
        Facts {
            market_providers: 6,
            endpoint_domain: "cfaxn.example.com".into(),
            sni_source: "页面".into(),
            origin_matches_home: true,
            origin_check: "live".into(),
            origin_check_text: "有应答".into(),
        }
    }

    #[test]
    fn a_clean_link_says_nothing_but_the_count() {
        let hit = findings(json!({"ev":"yes","ws":"yes","market":"yes"}), facts());
        assert!(
            hit.iter().any(|text| text.contains("1 个节点")),
            "应当报告节点数: {hit:?}"
        );
        assert!(
            !hit.iter().any(|text| text.contains('❌')),
            "无矛盾时不该出现硬错误: {hit:?}"
        );
    }

    #[test]
    fn two_transports_checked_is_one_transport_shipped() {
        let hit = findings(json!({"ev":"yes","ex":"yes","ws":"yes"}), facts());
        assert!(
            hit.iter()
                .any(|text| text.contains("只按 gRPC > XHTTP > WebSocket 取一个")
                    && text.contains("XHTTP")),
            "要指出来只发一种传输: {hit:?}"
        );
    }

    #[test]
    fn grpc_options_without_grpc_transport_are_reported() {
        let hit = findings(
            json!({"ev":"yes","ex":"yes","grpcMode":"gun","grpcServiceName":"x"}),
            facts(),
        );
        assert!(
            hit.iter().any(|text| text.contains("不会生效")),
            "被丢弃的 gRPC 参数要报出来: {hit:?}"
        );
    }

    #[test]
    fn everything_switched_off_is_a_hard_error() {
        let hit = findings(
            json!({"ipSources":"none","domainSources":"none","market":"no"}),
            facts(),
        );
        assert!(
            hit.iter().any(|text| text.contains("这条链接是空的")),
            "{hit:?}"
        );
    }

    #[test]
    fn both_address_families_off_empties_the_pool() {
        let hit = findings(json!({"ev":"yes","ipv4":"no","ipv6":"no"}), facts());
        assert!(
            hit.iter().any(|text| text.contains("地址池会被筛空")),
            "{hit:?}"
        );
    }

    #[test]
    fn market_without_subscribed_providers_is_reported() {
        let empty = Facts {
            market_providers: 0,
            ..facts()
        };
        let hit = findings(json!({"ev":"yes","market":"yes"}), empty);
        assert!(
            hit.iter().any(|text| text.contains("一个提供商都没选")),
            "{hit:?}"
        );
    }

    #[test]
    fn a_dead_origin_is_a_hard_error_and_a_pending_one_a_warning() {
        let dead = Facts {
            origin_check: "dead".into(),
            origin_check_text: "指错机器".into(),
            ..facts()
        };
        let hit = findings(json!({"ev":"yes","market":"yes"}), dead);
        assert!(hit.iter().any(|text| text.contains("指错机器")), "{hit:?}");
        let pending = Facts {
            origin_check: String::new(),
            ..facts()
        };
        let hit = findings(json!({"ev":"yes","market":"yes"}), pending);
        assert!(
            hit.iter().any(|text| text.contains("还没做过回源体检")),
            "{hit:?}"
        );
    }

    #[test]
    fn missing_endpoint_domain_blocks_provider_lines() {
        let none = Facts {
            endpoint_domain: String::new(),
            ..facts()
        };
        let hit = findings(json!({"ev":"yes","market":"yes"}), none);
        assert!(
            hit.iter().any(|text| text.contains("还没保存端点域名")),
            "{hit:?}"
        );
    }

    #[test]
    fn a_non_clash_target_only_gets_an_emptiness_check() {
        // 制表符缩进的 ini 段落在 YAML 里必然解析失败，走的就只能是"只查空"这条路
        let hit = audit_body("[General]\n\tdns_server=system", "loon");
        assert_eq!(hit.len(), 1, "只应有一条说明: {hit:?}");
        assert_eq!(hit[0].severity, "info");
        assert!(audit_body("", "loon")[0].text.contains("为空"));
    }

    #[test]
    fn a_group_pointing_nowhere_is_a_hard_error() {
        let body = "proxies:\n- name: 只有我\n  type: vless\nproxy-groups:\n- name: 🚀 节点选择\n  type: select\n  proxy:\n  - 我不存在\n";
        let hit = audit_body(body, "clash");
        assert!(
            hit.iter()
                .any(|item| item.severity == "bad" && item.text.contains("1 处分组引用")),
            "{hit:?}"
        );
    }

    #[test]
    fn provider_nodes_without_sni_are_caught() {
        let body =
            "proxies:\n- name: AxisNow-Moack\n  type: vless\n  servername: ''\nproxy-groups: []\n";
        let hit = audit_body(body, "clash");
        assert!(
            hit.iter().any(|item| item.text.contains("没有 servername")),
            "{hit:?}"
        );
    }

    #[test]
    fn findings_are_sorted_so_blockers_come_first() {
        let hit = run(
            &json!({"market":"yes","ipSources":"none","domainSources":"none"}),
            "not-a-uuid",
            &Facts {
                origin_check: "dead".into(),
                origin_check_text: "x".into(),
                ..facts()
            },
            "proxies: []\n",
            "clash",
        );
        assert_eq!(hit[0].severity, "bad", "{hit:?}");
    }

    #[test]
    fn severity_marks_are_stable_for_the_ui() {
        assert_eq!(Finding::bad("x").mark(), "❌");
        assert_eq!(Finding::warn("x").mark(), "⚠️");
        assert_eq!(Finding::info("x").mark(), "ℹ️");
    }
}
