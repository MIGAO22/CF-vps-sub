use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize)]
pub struct SourceInfo {
    pub key: &'static str,
    pub label: &'static str,
    pub url: Option<&'static str>,
}

pub const IP_SOURCES: &[SourceInfo] = &[
    SourceInfo {
        key: "default",
        label: "GitHub 优选IP",
        url: None,
    },
    SourceInfo {
        key: "vvhan",
        label: "VPS789 三网优选",
        url: None,
    },
    SourceInfo {
        key: "hostmonit",
        label: "VPS789 综合优选",
        url: None,
    },
    SourceInfo {
        key: "bestproxy",
        label: "CF 反代IP池",
        url: None,
    },
    SourceInfo {
        key: "dynamic",
        label: "Uouin 动态优选(需密钥)",
        url: None,
    },
    SourceInfo {
        key: "wetest",
        label: "WeTest 优选",
        url: Some("https://bestcf.tools12345.com/wetest/ipv4.txt"),
    },
    SourceInfo {
        key: "uouin",
        label: "Uouin 聚合优选",
        url: Some("https://bestcf.tools12345.com/uouin/all.txt"),
    },
    SourceInfo {
        key: "xinyitang3",
        label: "Mia 优选",
        url: Some("https://bestcf.tools12345.com/xinyitang3/ipv4.txt"),
    },
    SourceInfo {
        key: "tiancheng",
        label: "天诚优选",
        url: Some("https://bestcf.tools12345.com/tiancheng/all.txt"),
    },
    SourceInfo {
        key: "s5gy",
        label: "S5 公益优选",
        url: Some("https://bestcf.tools12345.com/s5gy/all.txt"),
    },
    SourceInfo {
        key: "gslege",
        label: "Gslege 优选",
        url: Some("https://bestcf.tools12345.com/gslege/Cfxyz.txt"),
    },
    SourceInfo {
        key: "junzhen",
        label: "JZ 优选",
        url: Some("https://cf.junzhen.qzz.io/best_ips.txt"),
    },
    SourceInfo {
        key: "svip",
        label: "SVIP 优选",
        url: Some(
            "https://raw.githubusercontent.com/svip-s/cloudflare_ip/refs/heads/main/best_ips.txt",
        ),
    },
    SourceInfo {
        key: "loveztm",
        label: "Love-ZTM 优选",
        url: Some("https://raw.githubusercontent.com/love-ztm/cfip/refs/heads/main/best_ips.txt"),
    },
    SourceInfo {
        key: "ymyuuu",
        label: "IPDB 优选",
        url: Some(
            "https://raw.githubusercontent.com/ymyuuu/IPDB/refs/heads/main/BestCF/bestcfv4.txt",
        ),
    },
    SourceInfo {
        key: "yuanxiawan",
        label: "CF IPv4 DB",
        url: Some("https://raw.githubusercontent.com/yuanxiawan/cfipv4db/refs/heads/main/cfip.txt"),
    },
    SourceInfo {
        key: "cmliu",
        label: "CM 优选",
        url: Some("https://bestcf.tools12345.com/cmliu/all.txt"),
    },
    SourceInfo {
        key: "joname1",
        label: "Joname 优选",
        url: Some("https://raw.githubusercontent.com/joname1/BestCFip/refs/heads/main/ipv4.txt"),
    },
    SourceInfo {
        key: "jiechaocc",
        label: "JieChao 优选",
        url: Some(
            "https://raw.githubusercontent.com/JieChaoCC/cf-ip-auto/refs/heads/main/data/ipapi.txt",
        ),
    },
    SourceInfo {
        key: "ahang39",
        label: "Ahang 优选",
        url: Some("https://raw.githubusercontent.com/ahang39/router/refs/heads/main/all.txt"),
    },
    SourceInfo {
        key: "axisnow",
        label: "AxisNow 三网调度域",
        url: None,
    },
    SourceInfo {
        key: "market",
        label: "AxisNow 提供商",
        url: None,
    },
];

pub const DOMAIN_SOURCES: &[SourceInfo] = &[
    SourceInfo {
        key: "default",
        label: "默认优选域名",
        url: None,
    },
    SourceInfo {
        key: "community",
        label: "社区维护优选",
        url: None,
    },
    SourceInfo {
        key: "official",
        label: "大型站点域名",
        url: None,
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catalog_contains_twenty_two_unique_ip_sources() {
        assert_eq!(IP_SOURCES.len(), 22);
        let mut keys = HashSet::new();
        for source in IP_SOURCES {
            assert!(keys.insert(source.key));
            if let Some(url) = source.url {
                assert!(url.starts_with("https://"));
            }
        }
        // 调度域来自配置而非远程列表，必须没有 URL，否则 sources 的兜底分支会 panic
        assert!(
            IP_SOURCES
                .iter()
                .find(|source| source.key == "axisnow")
                .unwrap()
                .url
                .is_none()
        );
    }
}
