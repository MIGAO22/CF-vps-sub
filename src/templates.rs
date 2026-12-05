use crate::error::{AppError, AppResult};
use crate::subscription::loon_name;
use serde::Deserialize;
use serde_yaml::{Mapping, Value as YamlValue};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

const RAW: &str = include_str!("../assets/templates.json");
const PROBE_URL: &str = "http://www.gstatic.com/generate_204";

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
}

fn provider_tag(filter: &str, tags: &mut HashMap<String, String>) -> String {
    if let Some(tag) = tags.get(filter) {
        return tag.clone();
    }
    let tag = if filter == ".*" {
        "sub_all".to_string()
    } else {
        format!("sub_f{}", tags.len())
    };
    tags.insert(filter.to_string(), tag.clone());
    tag
}

fn proxy_providers(tags: &HashMap<String, String>, sub_url: &str) -> Mapping {
    let mut ordered: Vec<(&String, &String)> = tags.iter().collect();
    ordered.sort_by(|a, b| a.1.cmp(b.1));
    let mut out = Mapping::new();
    for (filter, tag) in ordered {
        let mut entry = Mapping::new();
        put(&mut entry, "type", text("http"));
        put(&mut entry, "url", text(sub_url));
        put(&mut entry, "path", text(&format!("./providers/{tag}.yaml")));
        put(&mut entry, "interval", YamlValue::from(86400));
        if filter != ".*" {
            put(&mut entry, "filter", text(filter));
        }
        out.insert(text(tag), YamlValue::Mapping(entry));
    }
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

fn provider_of(filter: Option<&str>) -> &str {
    filter.unwrap_or(".*")
}

pub fn render_clash(key: &str, sub_url: &str) -> AppResult<String> {
    let template = lookup(key)?;
    let defined: HashSet<String> = template.groups.iter().map(|g| g.n.clone()).collect();
    let mut tags: HashMap<String, String> = HashMap::new();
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
        let mut members: Vec<YamlValue> = if group.t == "select" {
            group
                .m
                .iter()
                .map(|member| text(member.trim_start_matches("[]")))
                .filter(|value| {
                    value.as_str().is_some_and(|name| {
                        name == "DIRECT" || name == "REJECT" || defined.contains(name)
                    })
                })
                .collect()
        } else {
            vec![text(&provider_tag(
                provider_of(group.f.as_deref()),
                &mut tags,
            ))]
        };
        if members.is_empty() {
            members.push(text(&provider_tag(
                provider_of(group.f.as_deref()),
                &mut tags,
            )));
        }
        if group.t != "select" {
            members.push(text("DIRECT"));
            probe_fields(&mut entry);
            if group.t == "load-balance" {
                // 默认 consistent-hashing 不是轮询，模板里的负载均衡意图是按节点摊开
                put(&mut entry, "strategy", text("round-robin"));
            }
        }
        put(&mut entry, "proxies", YamlValue::Sequence(members));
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
        YamlValue::Mapping(proxy_providers(&tags, sub_url)),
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

pub fn render_loon(key: &str, sub_url: &str) -> AppResult<String> {
    let template = lookup(key)?;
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
        let members: Vec<String> = if group.t == "select" {
            group
                .m
                .iter()
                .map(|member| member.trim_start_matches("[]").to_string())
                .filter(|member| member == "DIRECT" || renamed.contains_key(member))
                .map(|member| {
                    if member == "DIRECT" {
                        member
                    } else {
                        policy(&member)
                    }
                })
                .collect()
        } else {
            let filter = provider_of(group.f.as_deref());
            if filter == ".*" {
                vec!["SUB".to_string()]
            } else {
                let tag = match filters.get(filter) {
                    Some(tag) => tag.clone(),
                    None => {
                        let tag = format!("RF{}", filters.len() + 1);
                        filters.insert(filter.to_string(), tag.clone());
                        tag
                    }
                };
                vec![tag]
            }
        };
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
            (Some(index), _) => {
                remote_rules.push(format!(
                    "{},policy={target},tag=rr{index},enabled=true",
                    catalog().urls[index]
                ));
            }
            (None, Some("FINAL")) => local_rules.push(format!("FINAL,{target}")),
            (None, Some(line)) => local_rules.push(format!("{line},{target}")),
            (None, None) => {}
        }
    }

    let mut filters_lines = filters
        .iter()
        .map(|(filter, tag)| format!("{tag} = NameRegex,SUB,FilterKey=\"(?i){filter}\""))
        .collect::<Vec<_>>();
    filters_lines.sort();

    let mut out =
        String::from("[General]\ndns-server = 223.5.5.5,119.29.29.29\n\n[Remote Proxy]\nSUB = ");
    out.push_str(sub_url);
    out.push('\n');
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
        let yaml = render_clash("ACL4SSR_Online_Full_MultiMode", url).unwrap();
        let value: serde_json::Value = serde_yaml::from_str(&yaml).unwrap();
        let providers = value["proxy-providers"].as_object().unwrap();
        assert!(providers.contains_key("sub_all"));
        assert_eq!(providers["sub_all"]["url"], url);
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
            for member in group["proxies"].as_array().unwrap() {
                let name = member.as_str().unwrap_or_default();
                assert!(
                    matches!(name, "DIRECT" | "REJECT")
                        || defined.contains(name)
                        || name.starts_with("sub_"),
                    "分组引用了不存在的成员: {name}"
                );
            }
        }
    }

    #[test]
    fn loon_template_uses_remote_proxy_filter_and_rule() {
        let url = "http://vps:6699/uuid/sub?domain=a.com";
        let text = render_loon("ACL4SSR_Online_Full_MultiMode", url).unwrap();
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
        assert!(render_clash("nope", "http://x").is_err());
        assert!(render_loon("nope", "http://x").is_err());
    }
}
