use serde_yaml::{Mapping, Value as YamlValue};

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
