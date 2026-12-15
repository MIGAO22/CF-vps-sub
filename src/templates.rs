use crate::error::{AppError, AppResult};
use crate::subscription::{Node, PROBE_URL, clash_proxies, loon_name, loon_proxies};
use serde::Deserialize;
use serde_yaml::{Mapping, Value as YamlValue};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

const RAW: &str = include_str!("../assets/templates.json");

#[derive(Deserialize)]
struct Catalog {
    urls: Vec<String>,
    templates: Vec<Template>,
}

#[derive(Deserialize)]
pub struct Template {
    pub key: String,
    groups: Vec<Group>,
    rules: Vec<Rule>,
}

#[derive(Deserialize)]
struct Group {
    n: String,
    t: String,
    #[serde(default)]
    f: Option<String>,
    #[serde(default)]
    m: Vec<String>,
}

#[derive(Deserialize)]
struct Rule {
    g: String,
    #[serde(default)]
    p: Option<usize>,
    #[serde(default)]
    l: Option<String>,
}

fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str(RAW).expect("assets/templates.json 必须是合法的模板目录")
    })
}

fn lookup(key: &str) -> AppResult<&'static Template> {
    catalog()
        .templates
        .iter()
        .find(|t| t.key == key)
        .ok_or_else(|| AppError::bad_request("订阅模板不存在"))
}

/// 面向用户的中文名；分组数与规则数由目录实算，不写死。
const LABELS: &[(&str, &str)] = &[
    ("ACL4SSR", "标准版"),
    ("ACL4SSR_AdblockPlus", "标准版 · 加强去广告"),
    ("ACL4SSR_Mini", "精简版"),
    ("ACL4SSR_Mini_Fallback", "精简版 · 故障转移"),
    ("ACL4SSR_Mini_MultiMode", "精简版 · 多模式"),
    ("ACL4SSR_Online", "在线规则版"),
    ("ACL4SSR_Online_AdblockPlus", "在线规则 · 加强去广告"),
    ("ACL4SSR_Online_Mini", "在线规则 · 精简版"),
    ("ACL4SSR_Online_Mini_AdblockPlus", "在线精简 · 加强去广告"),
    ("ACL4SSR_Online_Mini_Ai", "在线精简 · AI 分流"),
    ("ACL4SSR_Online_Mini_Fallback", "在线精简 · 故障转移"),
    ("ACL4SSR_Online_Mini_MultiCountry", "在线精简 · 多国分组"),
    ("ACL4SSR_Online_Mini_MultiMode", "在线精简 · 多模式"),
    ("ACL4SSR_Online_MultiCountry", "在线规则 · 多国分组"),
    ("ACL4SSR_Online_NoReject", "在线规则 · 不去广告"),
    ("ACL4SSR_Online_Full", "全量分组版"),
    ("ACL4SSR_Online_Full_AdblockPlus", "全量分组 · 加强去广告"),
    ("ACL4SSR_Online_Full_Google", "全量分组 · Google 优化"),
    ("ACL4SSR_Online_Full_MultiMode", "全量分组 · 多模式"),
    ("ACL4SSR_Online_Full_Netflix", "全量分组 · Netflix 解锁"),
];

pub fn label(key: &str) -> String {
    LABELS
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, shown)| (*shown).to_string())
        .unwrap_or_else(|| key.to_string())
}

/// 供页面下拉框使用：中文名 + 实际分组/规则数量。
pub fn options() -> Vec<(String, String)> {
    catalog()
        .templates
        .iter()
        .map(|t| {
            let remote = t.rules.iter().filter(|r| r.p.is_some()).count();
            (
                t.key.clone(),
                format!(
                    "{} {}组/{}规则",
                    label(&t.key),
                    t.groups.len(),
                    remote + t.rules.iter().filter(|r| r.l.is_some()).count()
                ),
            )
        })
        .collect()
}

pub fn exists(key: &str) -> bool {
    catalog().templates.iter().any(|t| t.key == key)
}

pub fn keys() -> Vec<&'static str> {
    catalog().templates.iter().map(|t| t.key.as_str()).collect()
}

fn text(value: &str) -> YamlValue {
    YamlValue::String(value.to_string())
}

fn put(mapping: &mut Mapping, key: &str, value: YamlValue) {
    mapping.insert(text(key), value);
}

/// 分组筛选用的是 subconverter 的位置参数，这里统一用模板实际的探测默认值。
fn probe_fields(mapping: &mut Mapping) {
    put(mapping, "url", text(PROBE_URL));
    put(mapping, "interval", YamlValue::from(300));
    put(mapping, "tolerance", YamlValue::from(50));
    // 内核默认探测超时只有 5s，Worker 节点正常也在 2-4s，实测会成片误判超时
    put(mapping, "timeout", YamlValue::from(12000));
}

fn proxy_providers(sub_url: &str) -> Mapping {
    let entry = {
        let mut e = Mapping::new();
        put(&mut e, "type", text("http"));
        put(&mut e, "url", text(sub_url));
        put(&mut e, "path", text("./providers/sub.yaml"));
        put(&mut e, "interval", YamlValue::from(86400));
        e
    };
    let mut out = Mapping::new();
    out.insert(text("sub"), YamlValue::Mapping(entry));
    out
}

/// 返回 (rule-providers 映射, URL 下标 -> 规则里的短名)
fn rule_providers(order: &[usize]) -> (Mapping, HashMap<usize, String>) {
    let mut out = Mapping::new();
    let mut names = HashMap::new();
    for (position, index) in order.iter().enumerate() {
        let tag = format!("r{position}");
        let mut entry = Mapping::new();
        put(&mut entry, "type", text("http"));
        put(&mut entry, "format", text("text"));
        put(&mut entry, "behavior", text("classical"));
        put(&mut entry, "url", text(&catalog().urls[*index]));
        put(&mut entry, "path", text(&format!("./ruleset/{tag}.txt")));
        put(&mut entry, "interval", YamlValue::from(86400));
        out.insert(text(&tag), YamlValue::Mapping(entry));
        names.insert(*index, tag);
    }
    (out, names)
}

/// 目录里第 index 个规则集的下载地址。
pub fn rule_url(index: usize) -> Option<&'static str> {
    catalog().urls.get(index).map(String::as_str)
}

/// 模板引用了哪些规则集、分别导向哪个分组，顺序与模板里的规则顺序一致。
pub fn ruleset_refs(key: &str) -> AppResult<Vec<(usize, String)>> {
    let template = lookup(key)?;
    Ok(template
        .rules
        .iter()
        .filter_map(|rule| rule.p.map(|index| (index, rule.g.clone())))
        .collect())
}

fn provider_of(filter: Option<&str>) -> &str {
    filter.unwrap_or(".*")
}

/// 模板的筛选串只有 `.*` 和 `(A|B|C)` 两种形态（33 个 INI 实测），
/// 因此用字面量匹配即可等价，不必引入 regex 依赖。
fn node_matches(filter: &str, name: &str) -> bool {
    if filter == ".*" || filter.is_empty() {
        return true;
    }
    let lowered = name.to_lowercase();
    filter
        .split('|')
        .map(|part| part.trim_matches(|ch| ch == '(' || ch == ')'))
        .filter(|part| !part.is_empty() && !part.starts_with("(?"))
        .any(|part| lowered.contains(&part.to_lowercase()))
}

/// 旧格式：节点、分组、规则全部内联，不依赖 proxy-providers / rule-providers，
/// 让经典 Clash、Premium、mihomo 都能一次拉取即可用。
fn render_clash_legacy(
    template: &Template,
    proxies: Vec<YamlValue>,
    names: &[String],
    inline_rules: &[Vec<String>],
) -> AppResult<String> {
    let defined: HashSet<String> = template.groups.iter().map(|g| g.n.clone()).collect();
    let matched = |filter: &str| -> Vec<String> {
        names
            .iter()
            .filter(|name| node_matches(filter, name))
            .cloned()
            .collect()
    };

    let mut groups = Vec::new();
    for group in &template.groups {
        let mut entry = Mapping::new();
        put(&mut entry, "name", text(&group.n));
        put(&mut entry, "type", text(&group.t));
        let mut members: Vec<String> = Vec::new();
        if group.t == "select" {
            for member in &group.m {
                let name = member.trim_start_matches("[]");
                if name == ".*" {
                    members.extend(names.iter().cloned());
                } else if name == "DIRECT" || name == "REJECT" || defined.contains(name) {
                    members.push(name.to_string());
                } else {
                    members.extend(matched(member));
                }
            }
        } else {
            // 探测型分组绝不能挂 DIRECT：它测速永远最快，会被自动选中，结果就是不走代理
            members.extend(matched(provider_of(group.f.as_deref())));
            probe_fields(&mut entry);
            if group.t == "load-balance" {
                put(&mut entry, "strategy", text("round-robin"));
            }
        }
        let mut unique: Vec<YamlValue> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for member in members {
            if seen.insert(member.clone()) {
                unique.push(text(&member));
            }
        }
        // 匹配不到节点的内核会直接报 group empty，退回全部节点
        if unique.is_empty() {
            unique = names.iter().map(|name| text(name)).collect();
        }
        put(&mut entry, "proxies", YamlValue::Sequence(unique));
        groups.push(YamlValue::Mapping(entry));
    }

    // 规则按模板原顺序拼装：引用规则集的位置插入已展开的内联规则，
    // 兜底 MATCH 永远放最后，否则内核会直接拒绝配置。
    let mut rules: Vec<YamlValue> = Vec::new();
    let mut sets = inline_rules.iter();
    let mut final_target: Option<String> = None;
    for rule in &template.rules {
        if rule.p.is_some() {
            if let Some(lines) = sets.next() {
                rules.extend(lines.iter().map(|line| text(line)));
            }
            continue;
        }
        match rule.l.as_deref() {
            Some("FINAL") => {
                if final_target.is_none() {
                    final_target = Some(rule.g.clone());
                }
            }
            Some(line) => rules.push(text(&format!("{line},{}", rule.g))),
            None => {}
        }
    }
    let fallback = final_target
        .or_else(|| {
            template
                .groups
                .iter()
                .find(|g| g.t == "select")
                .map(|g| g.n.clone())
        })
        .unwrap_or_else(|| "PROXY".to_string());
    rules.push(text(&format!("MATCH,{fallback}")));

    let mut config = Mapping::new();
    put(&mut config, "port", YamlValue::from(7890));
    put(&mut config, "socks-port", YamlValue::from(7891));
    put(&mut config, "allow-lan", YamlValue::from(false));
    put(&mut config, "mode", text("rule"));
    put(&mut config, "log-level", text("info"));
    config.insert(
        YamlValue::String("proxies".into()),
        YamlValue::Sequence(proxies),
    );
    put(&mut config, "proxy-groups", YamlValue::Sequence(groups));
    put(&mut config, "rules", YamlValue::Sequence(rules));

    let mut yaml = serde_yaml::to_string(&config).map_err(AppError::internal)?;
    if yaml.starts_with("---\n") {
        yaml = yaml.replacen("---\n", "", 1);
    }
    Ok(yaml)
}

/// `modern = true` 走 proxy-providers + use 的小体积格式，但客户端要二次拉取，
/// 部分程序不认识；`modern = false` 节点/分组/规则全内联，一次拉取即可用。
pub fn render_clash(
    key: &str,
    sub_url: &str,
    nodes: &[Node],
    modern: bool,
    inline_rules: &[Vec<String>],
) -> AppResult<String> {
    let template = lookup(key)?;
    if !modern {
        let (proxies, names) = clash_proxies(nodes);
        return render_clash_legacy(template, proxies, &names, inline_rules);
    }
    let defined: HashSet<String> = template.groups.iter().map(|g| g.n.clone()).collect();
    let mut order: Vec<usize> = Vec::new();
    for rule in &template.rules {
        if let Some(index) = rule.p {
            if !order.contains(&index) {
                order.push(index);
            }
        }
    }

    let mut groups = Vec::new();
    for group in &template.groups {
        let mut entry = Mapping::new();
        put(&mut entry, "name", text(&group.n));
        put(&mut entry, "type", text(&group.t));
        // mihomo 通过 use 引入 proxy-provider，分组自己的 filter 负责挑节点
        let mut uses_provider = false;
        let mut members: Vec<YamlValue> = Vec::new();
        if group.t == "select" {
            let mut patterns: Vec<String> = Vec::new();
            for member in &group.m {
                if let Some(name) = member.strip_prefix("[]") {
                    if name == ".*" {
                        uses_provider = true;
                    } else if name == "DIRECT" || name == "REJECT" || defined.contains(name) {
                        members.push(text(name));
                    }
                } else if member == ".*" {
                    uses_provider = true;
                } else {
                    // ACL4SSR 的 select 组也能直接写筛选正则，例如奈飞解锁节点
                    patterns.push(member.clone());
                }
            }
            if !patterns.is_empty() {
                uses_provider = true;
                put(&mut entry, "filter", text(&patterns.join("|")));
            }
        } else {
            uses_provider = true;
            let filter = provider_of(group.f.as_deref());
            if filter != ".*" {
                put(&mut entry, "filter", text(filter));
            }
            probe_fields(&mut entry);
            if group.t == "load-balance" {
                // 默认 consistent-hashing 不是轮询，模板里的负载均衡意图是按节点摊开
                put(&mut entry, "strategy", text("round-robin"));
            }
        }
        if !members.is_empty() {
            put(&mut entry, "proxies", YamlValue::Sequence(members));
        }
        if uses_provider {
            put(&mut entry, "use", YamlValue::Sequence(vec![text("sub")]));
        }
        groups.push(YamlValue::Mapping(entry));
    }

    let (providers, names) = rule_providers(&order);
    let rules: Vec<YamlValue> = template
        .rules
        .iter()
        .filter_map(|rule| match (rule.p, rule.l.as_deref()) {
            (Some(index), _) => names
                .get(&index)
                .map(|tag| text(&format!("RULE-SET,{tag},{}", rule.g))),
            (None, Some("FINAL")) => Some(text(&format!("MATCH,{}", rule.g))),
            (None, Some(line)) => Some(text(&format!("{line},{}", rule.g))),
            (None, None) => None,
        })
        .collect();

    let mut config = Mapping::new();
    put(&mut config, "port", YamlValue::from(7890));
    put(&mut config, "socks-port", YamlValue::from(7891));
    put(&mut config, "allow-lan", YamlValue::from(false));
    put(&mut config, "mode", text("rule"));
    put(&mut config, "log-level", text("info"));
    put(&mut config, "proxies", YamlValue::Sequence(Vec::new()));
    config.insert(
        text("proxy-providers"),
        YamlValue::Mapping(proxy_providers(sub_url)),
    );
    config.insert(text("rule-providers"), YamlValue::Mapping(providers));
    put(&mut config, "proxy-groups", YamlValue::Sequence(groups));
    put(&mut config, "rules", YamlValue::Sequence(rules));

    let mut yaml = serde_yaml::to_string(&config).map_err(AppError::internal)?;
    if yaml.starts_with("---\n") {
        yaml = yaml.replacen("---\n", "", 1);
    }
    Ok(yaml)
}

/// 为筛选正则分配（或复用）一个 [Remote Filter] 名称。
fn filter_tag(pattern: &str, filters: &mut HashMap<String, String>) -> String {
    if let Some(tag) = filters.get(pattern) {
        return tag.clone();
    }
    let tag = format!("RF{}", filters.len() + 1);
    filters.insert(pattern.to_string(), tag.clone());
    tag
}

pub fn render_loon(key: &str, sub_url: &str, nodes: &[Node], modern: bool) -> AppResult<String> {
    let template = lookup(key)?;
    // 旧格式把节点写进 [Proxy]，policy 直接挂节点名，老 Loon 也能一次识别
    let (loon_names, proxy_lines) = if modern {
        (Vec::new(), Vec::new())
    } else {
        loon_proxies(nodes)?
    };
    let pick = |filter: &str, cap: usize| -> Vec<String> {
        let hits: Vec<String> = loon_names
            .iter()
            .filter(|name| node_matches(filter, name))
            .take(cap)
            .cloned()
            .collect();
        if hits.is_empty() {
            loon_names.iter().take(cap).cloned().collect()
        } else {
            hits
        }
    };
    let mut renamed: HashMap<String, String> = HashMap::new();
    let mut used: HashSet<String> = HashSet::new();
    for group in &template.groups {
        let mut base = loon_name(&group.n);
        if base.is_empty() {
            base = "组".to_string();
        }
        let mut name = base.clone();
        let mut index = 2;
        while !used.insert(name.clone()) {
            name = format!("{base}{index}");
            index += 1;
        }
        renamed.insert(group.n.clone(), name);
    }
    let policy = |name: &str| {
        renamed
            .get(name)
            .cloned()
            .unwrap_or_else(|| loon_name(name))
    };

    let mut filters: HashMap<String, String> = HashMap::new();
    let mut groups = Vec::new();
    for group in &template.groups {
        let name = policy(&group.n);
        let mut members: Vec<String> = Vec::new();
        if group.t == "select" {
            let mut patterns: Vec<String> = Vec::new();
            for raw in &group.m {
                if let Some(name) = raw.strip_prefix("[]") {
                    if name == ".*" {
                        if modern {
                            members.push("SUB".to_string());
                        } else {
                            members.extend(pick(".*", usize::MAX));
                        }
                    } else if name == "DIRECT" || name == "REJECT" || renamed.contains_key(name) {
                        members.push(if name == "DIRECT" || name == "REJECT" {
                            name.to_string()
                        } else {
                            policy(name)
                        });
                    }
                } else if raw == ".*" {
                    if modern {
                        members.push("SUB".to_string());
                    } else {
                        members.extend(pick(".*", usize::MAX));
                    }
                } else {
                    patterns.push(raw.clone());
                }
            }
            if !patterns.is_empty() {
                if modern {
                    members.push(filter_tag(&patterns.join("|"), &mut filters));
                } else {
                    members.extend(pick(&patterns.join("|"), usize::MAX));
                }
            }
        } else {
            let filter = provider_of(group.f.as_deref());
            if modern {
                members.push(if filter == ".*" {
                    "SUB".to_string()
                } else {
                    filter_tag(filter, &mut filters)
                });
            } else {
                // 探测型 policy 逐个测速，节点太多会拖慢首启，和原生输出一样截断
                members.extend(pick(filter, 64));
            }
        }
        if members.is_empty() {
            if modern {
                members.push("SUB".to_string());
            } else {
                members.extend(pick(".*", 64));
            }
        }
        let mut seen: HashSet<String> = HashSet::new();
        members.retain(|member| seen.insert(member.clone()));
        let line = match group.t.as_str() {
            "select" => format!("{name} = select,{}", members.join(",")),
            "url-test" => format!(
                "{name} = url-test,{},url={PROBE_URL},interval=600,tolerance=50",
                members.join(",")
            ),
            "fallback" => format!(
                "{name} = fallback,{},url={PROBE_URL},interval=600,max-timeout=3000",
                members.join(",")
            ),
            _ => format!(
                "{name} = load-balance,{},url={PROBE_URL},interval=600,algorithm=round-robin,max-timeout=3000",
                members.join(",")
            ),
        };
        groups.push(line);
    }

    let mut remote_rules = Vec::new();
    let mut local_rules = Vec::new();
    for rule in &template.rules {
        let target = policy(&rule.g);
        match (rule.p, rule.l.as_deref()) {
            (Some(index), _) if modern => {
                remote_rules.push(format!(
                    "{},policy={target},tag=rr{index},enabled=true",
                    catalog().urls[index]
                ));
            }
            (None, Some("FINAL")) => local_rules.push(format!("FINAL,{target}")),
            (None, Some(line)) => local_rules.push(format!("{line},{target}")),
            (None, None) => {}
            // 旧格式不引用远程规则集，这类分流条件直接跳过
            (Some(_), _) => {}
        }
    }
    if !modern {
        // Loon 要求 FINAL 是最后一条；远程规则集在旧格式里整体省略
        let mut others: Vec<String> = Vec::new();
        let mut finals: Vec<String> = Vec::new();
        for line in local_rules {
            if line.starts_with("FINAL,") {
                finals.push(line);
            } else {
                others.push(line);
            }
        }
        let fallback = finals
            .first()
            .and_then(|line| line.split_once(','))
            .map(|(_, target)| target.to_string())
            .or_else(|| {
                template
                    .groups
                    .iter()
                    .find(|g| g.t == "select")
                    .map(|g| policy(&g.n))
            })
            .unwrap_or_else(|| "DIRECT".to_string());
        others.push(format!("FINAL,{fallback}"));
        local_rules = others;
    }

    let mut filters_lines = filters
        .iter()
        .map(|(filter, tag)| format!("{tag} = NameRegex,SUB,FilterKey=\"(?i){filter}\""))
        .collect::<Vec<_>>();
    filters_lines.sort();

    let mut out = String::from("[General]\ndns-server = 223.5.5.5,119.29.29.29\n");
    if modern {
        out.push_str("\n[Remote Proxy]\nSUB = ");
        out.push_str(sub_url);
        out.push('\n');
    } else {
        out.push_str("\n[Proxy]\n");
        out.push_str(&proxy_lines.join("\n"));
        out.push('\n');
    }
    if !filters_lines.is_empty() {
        out.push_str("\n[Remote Filter]\n");
        out.push_str(&filters_lines.join("\n"));
        out.push('\n');
    }
    out.push_str("\n[Proxy Group]\n");
    out.push_str(&groups.join("\n"));
    if !remote_rules.is_empty() {
        out.push_str("\n\n[Remote Rule]\n");
        out.push_str(&remote_rules.join("\n"));
    }
    out.push_str("\n\n[Rule]\n");
    out.push_str(&local_rules.join("\n"));
    out.push('\n');
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::{Protocol, Transport};

    #[test]
    fn options_carry_chinese_labels_and_real_counts() {
        let list = options();
        assert_eq!(list.len(), 20);
        let full = list
            .iter()
            .find(|(k, _)| k == "ACL4SSR_Online_Full")
            .unwrap();
        assert!(full.1.contains("全量分组版"), "{}", full.1);
        assert!(full.1.contains("组/"), "{}", full.1);
        assert!(
            list.iter().all(|(_, shown)| !shown.contains("ACL4SSR_")),
            "不应把原始文件名交给用户"
        );
    }

    #[test]
    fn catalog_exposes_twenty_verified_templates() {
        assert_eq!(keys().len(), 20);
        assert!(exists("ACL4SSR_Online_Full"));
        assert!(!exists("不存在的模板"));
        assert_eq!(catalog().urls.len(), 54);
        assert!(catalog().urls.iter().all(|url| url.starts_with("https://")));
    }

    #[test]
    fn clash_template_delegates_nodes_and_rules_to_client() {
        let url = "http://vps:6699/uuid/sub?domain=a.com&target=providers";
        let nodes = sample_nodes();
        let yaml = render_clash("ACL4SSR_Online_Full_MultiMode", url, &nodes, true, &[]).unwrap();
        let value: serde_json::Value = serde_yaml::from_str(&yaml).unwrap();
        let providers = value["proxy-providers"].as_object().unwrap();
        assert_eq!(
            providers.len(),
            1,
            "只需要一个 provider，分组用 filter 自行挑节点"
        );
        assert_eq!(providers["sub"]["url"], url);
        assert!(yaml.contains("rule-providers:"));
        assert!(yaml.contains("RULE-SET,r0,"));
        assert!(yaml.contains("MATCH,"));
        assert!(yaml.contains("strategy: round-robin"));
        let groups = value["proxy-groups"].as_array().unwrap();
        assert!(groups.len() > 20);
        // 悬空引用会让客户端整份配置失效
        let defined: HashSet<String> = groups
            .iter()
            .filter_map(|g| g["name"].as_str().map(str::to_string))
            .collect();
        for group in groups {
            if let Some(list) = group["proxies"].as_array() {
                for member in list {
                    let name = member.as_str().unwrap_or_default();
                    assert!(
                        matches!(name, "DIRECT" | "REJECT") || defined.contains(name),
                        "分组引用了不存在的成员: {name}"
                    );
                }
            }
            let empty = Vec::new();
            let uses = group["use"].as_array().unwrap_or(&empty);
            assert!(
                group["proxies"].as_array().is_some() || !uses.is_empty(),
                "分组既无成员也无 provider 引用"
            );
            if group["type"].as_str() != Some("select") {
                assert_eq!(group["url"].as_str(), Some(PROBE_URL));
                assert_eq!(group["timeout"].as_u64(), Some(12000));
            }
        }
        assert!(!yaml.contains("http://cp.cloudflare.com"));
        assert!(yaml.contains("filter: (港|HK"));
    }

    #[test]
    fn loon_template_uses_remote_proxy_filter_and_rule() {
        let url = "http://vps:6699/uuid/sub?domain=a.com";
        let text =
            render_loon("ACL4SSR_Online_Full_MultiMode", url, &sample_nodes(), true).unwrap();
        assert!(text.contains("[Remote Proxy]\nSUB = "));
        assert!(text.contains("[Remote Filter]"));
        assert!(text.contains("NameRegex,SUB,FilterKey=\"(?i)("));
        assert!(text.contains(" = load-balance,"));
        assert!(text.contains("algorithm=round-robin"));
        assert!(text.contains("[Remote Rule]\n"));
        assert!(text.contains(",policy="));
        assert!(text.ends_with("FINAL,漏网之鱼\n") || text.contains("FINAL,"));
        // 逗号会切断 Loon 的字段分隔
        for line in text.lines().filter(|l| l.contains(" = ")) {
            let name = line.split(" = ").next().unwrap_or_default();
            assert!(!name.contains(','), "分组名含逗号: {name}");
        }
    }

    #[test]
    fn unknown_template_is_rejected() {
        let nodes = sample_nodes();
        assert!(render_clash("nope", "http://x", &nodes, false, &[]).is_err());
        assert!(render_clash("nope", "http://x", &nodes, true, &[]).is_err());
        assert!(render_loon("nope", "http://x", &nodes, false).is_err());
        assert!(render_loon("nope", "http://x", &nodes, true).is_err());
    }

    fn sample_nodes() -> Vec<Node> {
        ["🇭🇰 HK 01", "🇺🇸 US 02", "🇯🇵 JP 03", "🇸🇬 SG 04"]
            .iter()
            .enumerate()
            .map(|(index, name)| Node {
                protocol: Protocol::Vless,
                name: (*name).to_string(),
                address: format!("127.0.0.{}", index + 1),
                port: 443,
                user: "9a1b-uuid".to_string(),
                transport: Transport::Ws,
                tls: true,
                domain: "a.com".to_string(),
                path: "/ray".to_string(),
                grpc_service_name: String::new(),
                grpc_mode: "gun".to_string(),
                ech: None,
                vless_version: "2025-08-31".to_string(),
            })
            .collect()
    }

    /// 旧格式的意义就是「一次拉取就有节点」，所以任何 provider 依赖都不允许出现。
    #[test]
    fn legacy_clash_template_inlines_nodes_groups_and_rules() {
        let nodes = sample_nodes();
        let yaml = render_clash(
            "ACL4SSR_Online_Full_MultiMode",
            "http://x",
            &nodes,
            false,
            &[],
        )
        .unwrap();
        let value: serde_json::Value = serde_yaml::from_str(&yaml).unwrap();
        assert!(value.get("proxy-providers").is_none());
        assert!(value.get("rule-providers").is_none());
        assert!(!yaml.contains("use:"));
        assert!(!yaml.contains("filter:"));

        let proxies = value["proxies"].as_array().unwrap();
        assert_eq!(proxies.len(), 4, "首次拉取就必须带全部节点");
        assert_eq!(value["proxies"][0]["sni"].as_str(), Some("a.com"));
        let node_names: HashSet<String> = proxies
            .iter()
            .map(|proxy| proxy["name"].as_str().unwrap().to_string())
            .collect();

        let groups = value["proxy-groups"].as_array().unwrap();
        assert!(groups.len() > 5);
        for group in groups {
            let members = group["proxies"]
                .as_array()
                .unwrap_or_else(|| panic!("分组没有 proxies: {}", group["name"]));
            assert!(!members.is_empty(), "空分组会被内核拒绝");
            for member in members {
                let name = member.as_str().unwrap();
                assert!(
                    node_names.contains(name)
                        || name == "DIRECT"
                        || name == "REJECT"
                        || groups.iter().any(|g| g["name"].as_str() == Some(name)),
                    "分组引用了不存在的成员: {name}"
                );
            }
            if group["type"].as_str() != Some("select") {
                assert_eq!(group["url"].as_str(), Some(PROBE_URL));
                assert_eq!(group["timeout"].as_u64(), Some(12000));
                assert!(
                    !members
                        .iter()
                        .any(|member| matches!(member.as_str(), Some("DIRECT") | Some("REJECT"))),
                    "探测型分组挂了直连/阻断，测速最快会被自动选中: {}",
                    group["name"]
                );
            }
        }
        assert!(!yaml.contains("http://cp.cloudflare.com"));
        assert!(
            groups
                .iter()
                .any(|g| g["strategy"].as_str() == Some("round-robin")),
            "负载均衡分组要真是轮询"
        );

        let rules = value["rules"].as_array().unwrap();
        assert!(!rules.is_empty());
        assert!(
            rules
                .iter()
                .all(|rule| !rule.as_str().unwrap().contains("RULE-SET"))
        );
        assert!(
            rules
                .last()
                .unwrap()
                .as_str()
                .unwrap()
                .starts_with("MATCH,")
        );
    }

    /// 开启规则集内联后，展开出来的规则要插在模板原来的位置，兜底仍然是最后一条。
    #[test]
    fn legacy_clash_template_accepts_inlined_rulesets() {
        let nodes = sample_nodes();
        let refs = ruleset_refs("ACL4SSR_Online_Full").unwrap();
        assert!(!refs.is_empty(), "模板应当引用远程规则集");
        let groups: Vec<Vec<String>> = refs
            .iter()
            .map(|(_, group)| vec![format!("DOMAIN-SUFFIX,example.com,{group}")])
            .collect();
        let yaml = render_clash("ACL4SSR_Online_Full", "http://x", &nodes, false, &groups).unwrap();
        let value: serde_json::Value = serde_yaml::from_str(&yaml).unwrap();
        assert!(value.get("rule-providers").is_none());
        let rules = value["rules"].as_array().unwrap();
        assert!(rules.iter().any(|rule| {
            rule.as_str()
                .unwrap_or_default()
                .starts_with("DOMAIN-SUFFIX,example.com,")
        }));
        assert!(rules.len() > groups.iter().map(|set| set.len()).sum::<usize>());
        assert!(
            rules
                .last()
                .unwrap()
                .as_str()
                .unwrap()
                .starts_with("MATCH,")
        );
        assert!(
            rule_url(refs[0].0)
                .unwrap_or_default()
                .starts_with("https://")
        );
    }

    #[test]
    fn legacy_loon_template_inlines_proxies_and_keeps_final_last() {
        let nodes = sample_nodes();
        let text = render_loon("ACL4SSR_Online_Full_MultiMode", "http://x", &nodes, false).unwrap();
        assert!(text.contains("\n[Proxy]\n"));
        assert!(!text.contains("[Remote Proxy]"));
        assert!(!text.contains("[Remote Filter]"));
        assert!(!text.contains("[Remote Rule]"));

        let taken = |section: &str| -> Vec<String> {
            text.lines()
                .skip_while(|line| *line != section)
                .skip(1)
                .take_while(|line| line.contains(" = "))
                .map(|line| line.split(" = ").next().unwrap().to_string())
                .collect()
        };
        let proxy_names = taken("[Proxy]");
        let policy_names = taken("[Proxy Group]");
        assert_eq!(proxy_names.len(), 4);
        assert!(!policy_names.is_empty());

        for line in text
            .lines()
            .skip_while(|line| *line != "[Proxy Group]")
            .skip(1)
            .take_while(|line| line.contains(" = "))
        {
            let members = line
                .split_once(" = ")
                .map(|pair| pair.1)
                .unwrap_or_default();
            let mut parts = members.split(',');
            let kind = parts.next().unwrap_or_default();
            assert!(
                matches!(kind, "select" | "url-test" | "fallback" | "load-balance"),
                "Loon 没有这种 policy: {kind}"
            );
            for member in parts.map(str::trim).take_while(|p| !p.contains('=')) {
                assert!(
                    proxy_names.iter().any(|name| name == member)
                        || policy_names.iter().any(|name| name == member)
                        || member == "DIRECT"
                        || member == "REJECT",
                    "policy 引用了不存在的成员: {member}"
                );
            }
        }

        let rules: Vec<&str> = text
            .lines()
            .skip_while(|line| *line != "[Rule]")
            .skip(1)
            .filter(|line| !line.is_empty())
            .collect();
        assert!(!rules.is_empty());
        assert!(rules.last().unwrap().starts_with("FINAL,"));
    }
}
