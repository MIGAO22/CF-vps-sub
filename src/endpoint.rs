//! 提供商回源所需的端点域名配置。
//!
//! 这个域名不是网站，只作为 AxisNow 边缘选路用的 TLS SNI 和 HTTP Host，
//! 不需要在 DNS 里解析。它同时决定两件事：订阅里提供商节点的 sni/host，
//! 以及去 Cloudflare 加哪几条验证/DCV 记录。

use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Endpoint {
    /// 客户端在 SNI/Host 里写的名字，例如 cfaxn.example.com
    pub domain: String,
    /// 边缘回源的目标，例如 hkcfxp.example.com
    pub origin: String,
    /// 回源域名 → 端点域名 的历史。换服务器时靠它把以前建过的端点名取回来，
    /// 避免同一个源站反复生成新端点、反复签证书。
    #[serde(default)]
    pub mappings: Vec<OriginMapping>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OriginMapping {
    pub origin: String,
    pub domain: String,
    /// 最后一次回源体检的结论（live/unknown/dead），面板重启后还能看见上次是怎么判的。
    #[serde(default)]
    pub check: String,
    #[serde(default)]
    pub check_text: String,
    #[serde(default)]
    pub checked_at: i64,
}

#[derive(Debug, Clone)]
pub struct EndpointStore {
    path: PathBuf,
    inner: Arc<RwLock<Endpoint>>,
}

impl EndpointStore {
    pub fn new(path: PathBuf) -> Self {
        let endpoint = if path.as_os_str().is_empty() {
            Endpoint::default()
        } else {
            fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str::<Endpoint>(&text).ok())
                .unwrap_or_default()
        };
        Self {
            path,
            inner: Arc::new(RwLock::new(endpoint)),
        }
    }

    pub fn get(&self) -> Endpoint {
        self.inner
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    /// 提供商节点实际该用的 SNI：页面上填的端点域名优先，环境变量兜底。
    /// 反过来会埋坑——用户在设置页改了、页面也显示新值，节点却仍用旧的。
    pub fn sni(&self, configured: Option<&str>) -> Option<String> {
        self.get()
            .domain
            .into_option()
            .or_else(|| configured.map(ToString::to_string))
    }

    /// 界面要能说清当前生效的值来自哪里。
    pub fn sni_source(&self, configured: Option<&str>) -> &'static str {
        if !self.get().domain.is_empty() {
            "页面"
        } else if configured.is_some_and(|value| !value.is_empty()) {
            "环境变量"
        } else {
            "未设置"
        }
    }

    pub fn set(&self, domain: &str, origin: &str) -> anyhow::Result<Endpoint> {
        let domain = normalize_host(domain, "端点域名")?;
        let origin = normalize_host(origin, "回源域名")?;
        let mut endpoint = self.get();
        endpoint.domain = domain;
        endpoint.origin = origin.clone();
        endpoint.upsert_mapping(&origin);
        if !self.path.as_os_str().is_empty() {
            persist(&self.path, &endpoint)?;
        }
        *self
            .inner
            .write()
            .unwrap_or_else(|error| error.into_inner()) = endpoint.clone();
        Ok(endpoint)
    }

    /// 这个回源域名以前用过哪个端点名。
    pub fn domain_for(&self, origin: &str) -> Option<String> {
        let origin = origin.trim().to_ascii_lowercase();
        self.get()
            .mappings
            .iter()
            .find(|item| item.origin == origin)
            .map(|item| item.domain.clone())
    }

    /// 同一源站在历史里占几条，用来确认改名不会累积旧记录。
    pub fn mappings_for(&self, origin: &str) -> usize {
        let origin = origin.trim().to_ascii_lowercase();
        self.get()
            .mappings
            .iter()
            .filter(|item| item.origin == origin)
            .count()
    }

    /// 把一次回源体检的结论挂到对应源站上。没有这条映射就不写，
    /// 免得给一个还没配过回源的域名凭空留下记录。
    pub fn record_check(&self, origin: &str, level: &str, text: &str) -> Option<Endpoint> {
        let origin = origin.trim().to_ascii_lowercase();
        let mut endpoint = self.get();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.as_secs() as i64)
            .unwrap_or_default();
        let mut hit = false;
        for item in &mut endpoint.mappings {
            if item.origin == origin {
                item.check = level.to_string();
                item.check_text = text.to_string();
                item.checked_at = now;
                hit = true;
            }
        }
        if !hit {
            return None;
        }
        if !self.path.as_os_str().is_empty() {
            persist(&self.path, &endpoint).ok();
        }
        *self
            .inner
            .write()
            .unwrap_or_else(|error| error.into_inner()) = endpoint.clone();
        Some(endpoint)
    }

    /// 某个回源域名上一次的体检结论，用于在保存的那一刻就把已知问题说出来。
    pub fn check_for(&self, origin: &str) -> Option<OriginMapping> {
        let origin = origin.trim().to_ascii_lowercase();
        self.get()
            .mappings
            .iter()
            .find(|item| item.origin == origin && !item.check.is_empty())
            .cloned()
    }

    /// 当前生效源站上一次的体检结论。
    pub fn last_check(&self) -> Option<OriginMapping> {
        let endpoint = self.get();
        endpoint
            .mappings
            .iter()
            .find(|item| item.origin == endpoint.origin && !item.check.is_empty())
            .cloned()
    }

    pub fn clear(&self) -> anyhow::Result<()> {
        if !self.path.as_os_str().is_empty() && self.path.exists() {
            fs::remove_file(&self.path)?;
        }
        *self
            .inner
            .write()
            .unwrap_or_else(|error| error.into_inner()) = Endpoint::default();
        Ok(())
    }
}

trait IntoOption {
    fn into_option(self) -> Option<String>;
}

impl IntoOption for String {
    fn into_option(self) -> Option<String> {
        if self.is_empty() { None } else { Some(self) }
    }
}

impl Endpoint {
    /// 记录「这个回源域名用的是这个端点名」。同一个源站换名字时覆盖旧记录，
    /// 历史里只保留最后一次，避免映射表越攒越多条无效组合。
    fn upsert_mapping(&mut self, origin: &str) {
        // 体检结论说的是这个回源地址本身，端点名换了它不用重做。
        let previous = self
            .mappings
            .iter()
            .find(|item| item.origin == origin)
            .cloned();
        self.mappings.retain(|item| item.origin != origin);
        self.mappings.push(match previous {
            Some(old) => OriginMapping {
                origin: old.origin,
                domain: self.domain.clone(),
                check: old.check,
                check_text: old.check_text,
                checked_at: old.checked_at,
            },
            None => OriginMapping {
                origin: origin.to_string(),
                domain: self.domain.clone(),
                check: String::new(),
                check_text: String::new(),
                checked_at: 0,
            },
        });
        if self.mappings.len() > 20 {
            let excess = self.mappings.len() - 20;
            self.mappings.drain(..excess);
        }
    }
}

/// 由回源域名推出一个端点域名建议。`uscfxp.example.com -> uscfaxn.example.com`，
/// 其它命名的源站退化成 `<原名>-axn.<父域>`。只是默认值，页面里可以改。
pub fn derive_endpoint(origin: &str) -> Option<String> {
    let origin = origin.trim().to_ascii_lowercase();
    let at = origin.find('.')?;
    let label = &origin[..at];
    let parent = &origin[at + 1..];
    if label.is_empty() || !parent.contains('.') {
        return None;
    }
    let base = if label.ends_with("axn") {
        label.to_string()
    } else if let Some(head) = label.strip_suffix("fxp") {
        format!("{head}faxn")
    } else {
        format!("{label}-axn")
    };
    if base.len() > 63 {
        return None;
    }
    Some(format!("{base}.{parent}"))
}

/// 只接受主机名，不接受 URL、端口或通配符——这三样写错了都会让边缘选路失败，
/// 而且要到客户端握手时才暴露，不如在入口就拦住。
pub fn normalize_host(value: &str, label: &str) -> anyhow::Result<String> {
    let value = value
        .trim()
        .to_ascii_lowercase()
        .trim_end_matches('.')
        .to_string();
    let shaped = !value.is_empty()
        && value.len() <= 253
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
        && !value.starts_with('-')
        && !value.contains("..");
    if !shaped || url::Host::parse(&value).is_err() {
        anyhow::bail!("{label}必须是纯主机名，例如 cfaxn.example.com");
    }
    Ok(value)
}

/// 该域名的 zone 根（`cfaxn.1100.loc.cc` -> `1100.loc.cc`），用于按层级试解析记录名。
pub fn parent_zone(domain: &str) -> Option<&str> {
    let at = domain.find('.')?;
    let parent = &domain[at + 1..];
    if parent.contains('.') {
        Some(parent)
    } else {
        None
    }
}

fn persist(path: &Path, endpoint: &Endpoint) -> anyhow::Result<()> {
    let parent = path.parent().unwrap_or(path);
    if !parent.as_os_str().is_empty() {
        fs::create_dir_all(parent)
            .map_err(|error| anyhow::anyhow!("无法创建状态目录 {}: {error}", parent.display()))?;
    }
    let bytes = serde_json::to_vec(endpoint)?;
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    let mut handle = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&tmp)
        .map_err(|error| anyhow::anyhow!("无法写入临时文件: {error}"))?;
    handle.write_all(&bytes)?;
    handle.sync_all()?;
    drop(handle);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&tmp, path).map_err(|error| anyhow::anyhow!("无法替换状态文件: {error}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "cf-vps-sub-endpoint-{}-{name}.json",
            std::process::id()
        ))
    }

    #[test]
    fn derives_the_endpoint_name_from_the_origin() {
        assert_eq!(
            derive_endpoint("uscfxp.1100.loc.cc").as_deref(),
            Some("uscfaxn.1100.loc.cc")
        );
        assert_eq!(
            derive_endpoint("HKCFXP.1100.Loc.CC").as_deref(),
            Some("hkcfaxn.1100.loc.cc")
        );
        // 已经是端点命名就不要再叠一层
        assert_eq!(
            derive_endpoint("uscfaxn.1100.loc.cc").as_deref(),
            Some("uscfaxn.1100.loc.cc")
        );
        // 普通命名退化成 -axn 后缀
        assert_eq!(
            derive_endpoint("proxy.example.com").as_deref(),
            Some("proxy-axn.example.com")
        );
        // 单层主机名推不出父域
        assert_eq!(derive_endpoint("localhost"), None);
        assert_eq!(derive_endpoint("example.com"), None);
    }

    #[test]
    fn remembers_which_endpoint_belongs_to_which_origin() {
        let file = path("mapping");
        let _ = std::fs::remove_file(&file);
        let store = EndpointStore::new(file.clone());
        store
            .set("uscfaxn.1100.loc.cc", "uscfxp.1100.loc.cc")
            .unwrap();
        store
            .set("cfaxn.1100.loc.cc", "hkcfxp.1100.loc.cc")
            .unwrap();
        // 换回旧服务器时取回旧端点名，而不是又生成一个新的
        let reopened = EndpointStore::new(file.clone());
        assert_eq!(
            reopened.domain_for("hkcfxp.1100.loc.cc").as_deref(),
            Some("cfaxn.1100.loc.cc")
        );
        assert_eq!(
            reopened.domain_for("HKCFXP.1100.loc.cc").as_deref(),
            Some("cfaxn.1100.loc.cc")
        );
        assert_eq!(
            reopened.domain_for("uscfxp.1100.loc.cc").as_deref(),
            Some("uscfaxn.1100.loc.cc")
        );
        assert_eq!(reopened.domain_for("never.used.example.com"), None);
        // 同一源站改名只留最后一条
        reopened
            .set("cfaxn2.1100.loc.cc", "hkcfxp.1100.loc.cc")
            .unwrap();
        let again = EndpointStore::new(file.clone());
        assert_eq!(again.mappings_for("hkcfxp.1100.loc.cc"), 1);
        assert_eq!(
            again.domain_for("hkcfxp.1100.loc.cc").as_deref(),
            Some("cfaxn2.1100.loc.cc")
        );
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn keeps_the_origin_health_check_across_renames_and_restarts() {
        let file = path("check");
        let _ = std::fs::remove_file(&file);
        let store = EndpointStore::new(file.clone());
        store
            .set("uscfaxn.1100.loc.cc", "uscfxp.1100.loc.cc")
            .unwrap();
        // 没配过回源的域名不该凭空留下结论
        assert!(
            store
                .record_check("never.used.example.com", "dead", "连不上")
                .is_none()
        );
        assert!(
            store
                .record_check("uscfxp.1100.loc.cc", "dead", "解析记录指向运行本面板的机器")
                .is_some()
        );
        let hit = store.last_check().expect("当前源站应该带得上次的体检结论");
        assert_eq!(hit.check, "dead");
        assert!(hit.checked_at > 0);
        // 只改端点名，回源地址没变，结论接着用
        store
            .set("uscfaxn2.1100.loc.cc", "uscfxp.1100.loc.cc")
            .unwrap();
        assert_eq!(
            store.last_check().map(|item| item.check),
            Some("dead".into())
        );
        // 重启后仍在
        let reopened = EndpointStore::new(file.clone());
        assert_eq!(
            reopened.last_check().map(|item| item.check_text).as_deref(),
            Some("解析记录指向运行本面板的机器")
        );
        // 换到另一台服务器，旧结论不能再顶在新源站头上
        reopened
            .set("hkcfaxn.1100.loc.cc", "hkcfxp.1100.loc.cc")
            .unwrap();
        assert_eq!(reopened.last_check(), None);
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn normalizes_and_validates_hosts() {
        assert_eq!(
            normalize_host(" CFaxn.Example.COM. ", "X").unwrap(),
            "cfaxn.example.com"
        );
        assert!(normalize_host("", "X").is_err());
        assert!(normalize_host("https://cfaxn.example.com", "X").is_err());
        assert!(normalize_host("cfaxn.example.com:8443", "X").is_err());
        assert!(normalize_host("*.example.com", "X").is_err());
        assert!(normalize_host("bad..host", "X").is_err());
        assert!(normalize_host("-lead.com", "X").is_err());
    }

    #[test]
    fn persists_and_roundtrips() {
        let file = path("round");
        let _ = fs::remove_file(&file);
        let store = EndpointStore::new(file.clone());
        store
            .set("cfaxn.1100.loc.cc", "hkcfxp.1100.loc.cc")
            .unwrap();
        let reopened = EndpointStore::new(file.clone());
        assert_eq!(reopened.get().domain, "cfaxn.1100.loc.cc");
        assert_eq!(reopened.get().origin, "hkcfxp.1100.loc.cc");
        // 页面值优先，环境变量只在页面没填时兜底
        assert_eq!(
            reopened.sni(Some("env.example.com")).as_deref(),
            Some("cfaxn.1100.loc.cc")
        );
        assert_eq!(reopened.sni(None).as_deref(), Some("cfaxn.1100.loc.cc"));
        assert_eq!(reopened.sni_source(Some("env.example.com")), "页面");
        let unset = EndpointStore::new(path("empty"));
        assert_eq!(unset.sni_source(Some("env.example.com")), "环境变量");
        assert_eq!(
            unset.sni(Some("env.example.com")).as_deref(),
            Some("env.example.com")
        );
        assert_eq!(unset.sni_source(None), "未设置");
        assert_eq!(unset.sni(None), None);
        let _ = std::fs::remove_file(unset.path.clone());
        reopened.clear().unwrap();
        assert!(!file.exists());
        assert_eq!(reopened.sni(None), None);
    }

    #[test]
    fn parent_zone_needs_two_labels() {
        assert_eq!(parent_zone("cfaxn.1100.loc.cc"), Some("1100.loc.cc"));
        assert_eq!(parent_zone("a.example.com"), Some("example.com"));
        assert_eq!(parent_zone("example.com"), None);
        assert_eq!(parent_zone("localhost"), None);
    }
}
