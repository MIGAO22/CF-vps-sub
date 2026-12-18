use futures_util::StreamExt;
use ipnet::IpNet;
use reqwest::{
    Client, Method, StatusCode, Url,
    dns::{Addrs, Name, Resolve, Resolving},
    header::{HeaderMap, HeaderName, HeaderValue},
};
use serde::de::DeserializeOwned;
use std::{
    error::Error as StdError,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{Arc, LazyLock},
    time::Duration,
};
use thiserror::Error;
use url::Host;

const MAX_REDIRECTS: usize = 3;
const USER_AGENT: &str = "cf-vps-sub/0.1 (+https://github.com/MIGAO22/CF-vps-sub)";

static BLOCKED_V4: LazyLock<Vec<IpNet>> = LazyLock::new(|| {
    [
        "0.0.0.0/8",
        "10.0.0.0/8",
        "100.64.0.0/10",
        "127.0.0.0/8",
        "169.254.0.0/16",
        "172.16.0.0/12",
        "192.0.0.0/24",
        "192.0.2.0/24",
        "192.168.0.0/16",
        "198.18.0.0/15",
        "198.51.100.0/24",
        "203.0.113.0/24",
        "224.0.0.0/4",
        "240.0.0.0/4",
    ]
    .into_iter()
    .map(|value| value.parse().expect("静态 IP 网段有效"))
    .collect()
});

static BLOCKED_V6: LazyLock<Vec<IpNet>> = LazyLock::new(|| {
    [
        "::/128",
        "::1/128",
        "100::/64",
        "2001:db8::/32",
        "2002::/16",
        "64:ff9b::/96",
        "64:ff9b:1::/48",
        "fc00::/7",
        "fe80::/10",
        "fec0::/10",
        "ff00::/8",
    ]
    .into_iter()
    .map(|value| value.parse().expect("静态 IP 网段有效"))
    .collect()
});

#[derive(Debug)]
pub struct FetchResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Error)]
pub enum FetchError {
    #[error("URL 无效: {0}")]
    InvalidUrl(String),
    #[error("目标地址不是公网地址")]
    PrivateAddress,
    #[error("HTTP 状态码 {0}")]
    Status(StatusCode),
    #[error("响应超过大小限制")]
    TooLarge,
    #[error("重定向次数过多")]
    TooManyRedirects,
    #[error("网络请求失败")]
    Request(#[source] reqwest::Error),
}

#[derive(Clone, Debug)]
pub struct Fetcher {
    client: Client,
    timeout: Duration,
    max_bytes: usize,
}

impl Fetcher {
    pub fn new(timeout: Duration, max_bytes: usize) -> anyhow::Result<Self> {
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(timeout)
            .pool_max_idle_per_host(8)
            .user_agent(USER_AGENT)
            .no_proxy()
            .dns_resolver(Arc::new(PublicDns))
            .build()?;
        Ok(Self {
            client,
            timeout,
            max_bytes,
        })
    }

    pub async fn get(&self, url: &str) -> Result<FetchResponse, FetchError> {
        self.get_with_headers(url, HeaderMap::new()).await
    }

    /// 只用于公开 API 的 POST，不跟随重定向：跨方法的 3xx 语义容易把写操作重复投递。
    pub async fn post_json(
        &self,
        url: &str,
        headers: HeaderMap,
        body: &[u8],
    ) -> Result<FetchResponse, FetchError> {
        self.send_json(Method::POST, url, headers, body).await
    }

    /// 写操作统一入口。同样不跟随重定向，PUT/PATCH/DELETE 被重定向后语义会变。
    pub async fn send_json(
        &self,
        method: Method,
        url: &str,
        headers: HeaderMap,
        body: &[u8],
    ) -> Result<FetchResponse, FetchError> {
        let target = Url::parse(url).map_err(|_| FetchError::InvalidUrl("无法解析".into()))?;
        validate_url(&target)?;
        let response = self
            .client
            .request(method, target)
            .timeout(self.timeout)
            .headers(headers)
            .body(body.to_vec())
            .send()
            .await
            .map_err(FetchError::Request)?;
        let status = response.status();
        let response_headers = response.headers().clone();
        let mut bytes = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(FetchError::Request)?;
            if bytes.len().saturating_add(chunk.len()) > self.max_bytes {
                return Err(FetchError::TooLarge);
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(FetchResponse {
            status,
            headers: response_headers,
            bytes,
        })
    }

    pub async fn get_with_headers(
        &self,
        url: &str,
        headers: HeaderMap,
    ) -> Result<FetchResponse, FetchError> {
        let mut current = Url::parse(url).map_err(|_| FetchError::InvalidUrl("无法解析".into()))?;
        for redirect in 0..=MAX_REDIRECTS {
            validate_url(&current)?;
            let response = self
                .client
                .request(Method::GET, current.clone())
                .timeout(self.timeout)
                .headers(headers.clone())
                .send()
                .await
                .map_err(FetchError::Request)?;
            let status = response.status();
            let response_headers = response.headers().clone();

            if matches!(
                status,
                StatusCode::MOVED_PERMANENTLY
                    | StatusCode::FOUND
                    | StatusCode::SEE_OTHER
                    | StatusCode::TEMPORARY_REDIRECT
                    | StatusCode::PERMANENT_REDIRECT
            ) {
                if redirect == MAX_REDIRECTS {
                    return Err(FetchError::TooManyRedirects);
                }
                let location = response_headers
                    .get(reqwest::header::LOCATION)
                    .and_then(|value| value.to_str().ok())
                    .ok_or(FetchError::InvalidUrl("重定向缺少 Location".into()))?;
                current = current
                    .join(location)
                    .map_err(|_| FetchError::InvalidUrl("重定向地址无效".into()))?;
                continue;
            }

            let mut bytes = Vec::new();
            let mut stream = response.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(FetchError::Request)?;
                if bytes.len().saturating_add(chunk.len()) > self.max_bytes {
                    return Err(FetchError::TooLarge);
                }
                bytes.extend_from_slice(&chunk);
            }
            return Ok(FetchResponse {
                status,
                headers: response_headers,
                bytes,
            });
        }
        Err(FetchError::TooManyRedirects)
    }

    /// 把域名固定到指定 IP 发起一次 HTTPS 请求，用来验证「这台边缘对这个 SNI 到底
    /// 提不提得出可信证书」。`resolve` 会绕过 PublicDns 的私网拦截，所以这里自己再挡一遍。
    pub async fn get_pinned(
        &self,
        url: &str,
        host: &str,
        ip: IpAddr,
        port: u16,
    ) -> Result<FetchResponse, FetchError> {
        if !is_public(ip) {
            return Err(FetchError::PrivateAddress);
        }
        let parsed = Url::parse(url).map_err(|_| FetchError::InvalidUrl("无法解析".into()))?;
        if parsed.scheme() != "https" || parsed.host_str() != Some(host) {
            return Err(FetchError::InvalidUrl(
                "固定地址探测只允许同主机名的 https".into(),
            ));
        }
        // reqwest 只在 ClientBuilder 上提供地址固定，RequestBuilder 没有，
        // 所以每次探测单独建一个客户端。探测量很小（每个边缘最多三条记录），
        // 不复用连接池的代价可以接受。
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(self.timeout)
            .user_agent(USER_AGENT)
            .no_proxy()
            .resolve_to_addrs(host, &[SocketAddr::new(ip, port)])
            .build()
            .map_err(FetchError::Request)?;
        let response = client
            .get(url)
            .timeout(self.timeout)
            .send()
            .await
            .map_err(FetchError::Request)?;
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = response.bytes().await.map_err(FetchError::Request)?;
        Ok(FetchResponse {
            status,
            headers,
            bytes: bytes[..bytes.len().min(self.max_bytes)].to_vec(),
        })
    }

    pub async fn success_text(&self, url: &str) -> Result<String, FetchError> {
        let response = self.get(url).await?;
        if !response.status.is_success() {
            return Err(FetchError::Status(response.status));
        }
        Ok(decode_text(&response.bytes))
    }

    pub async fn success_json<T: DeserializeOwned>(&self, url: &str) -> Result<T, FetchError> {
        let response = self.get(url).await?;
        if !response.status.is_success() {
            return Err(FetchError::Status(response.status));
        }
        serde_json::from_slice(&response.bytes)
            .map_err(|_| FetchError::InvalidUrl("JSON 格式无效".into()))
    }
}

fn validate_url(url: &Url) -> Result<(), FetchError> {
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(FetchError::InvalidUrl(
            "只允许不含凭据的 HTTP(S) URL".into(),
        ));
    }
    match url.host().expect("已验证 host") {
        Host::Ipv4(ip) if !is_public(IpAddr::V4(ip)) => Err(FetchError::PrivateAddress),
        Host::Ipv6(ip) if !is_public(IpAddr::V6(ip)) => Err(FetchError::PrivateAddress),
        Host::Domain(domain) => validate_domain_name(domain),
        _ => Ok(()),
    }
}

fn validate_domain_name(domain: &str) -> Result<(), FetchError> {
    let lower = domain.trim_end_matches('.').to_ascii_lowercase();
    if !lower.contains('.')
        || lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
        || lower.ends_with(".home.arpa")
    {
        return Err(FetchError::PrivateAddress);
    }
    Ok(())
}

#[derive(Debug)]
struct PublicDns;

impl Resolve for PublicDns {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            validate_domain_name(&host)
                .map_err(|error| Box::new(error) as Box<dyn StdError + Send + Sync>)?;
            let resolved = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|error| Box::new(error) as Box<dyn StdError + Send + Sync>)?
                .collect::<Vec<_>>();
            if resolved.is_empty() || resolved.iter().any(|addr| !is_public(addr.ip())) {
                return Err(Box::new(FetchError::PrivateAddress) as Box<dyn StdError + Send + Sync>);
            }
            Ok(Box::new(resolved.into_iter()) as Addrs)
        })
    }
}

fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => is_public_v6(ip),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    !ip.is_unspecified()
        && !ip.is_loopback()
        && !ip.is_private()
        && !ip.is_link_local()
        && !ip.is_multicast()
        && !ip.is_broadcast()
        && !ip.is_documentation()
        && !BLOCKED_V4.iter().any(|net| net.contains(&IpAddr::V4(ip)))
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_v4(v4);
    }
    !ip.is_unspecified()
        && !ip.is_loopback()
        && !ip.is_unique_local()
        && !ip.is_unicast_link_local()
        && !ip.is_multicast()
        && !BLOCKED_V6.iter().any(|net| net.contains(&IpAddr::V6(ip)))
}

pub fn decode_text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => encoding_rs::GBK.decode(bytes).0.into_owned(),
    }
}

pub fn header_map(entries: &[(&str, &str)]) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (name, value) in entries {
        if let (Ok(name), Ok(value)) = (HeaderName::try_from(*name), HeaderValue::try_from(*value))
        {
            headers.insert(name, value);
        }
    }
    headers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_internal_addresses() {
        for value in [
            "127.0.0.1",
            "10.0.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(!is_public(value.parse().unwrap()), "{value} 不应被放行");
        }
        assert!(is_public("1.1.1.1".parse().unwrap()));
        assert!(is_public("2606:4700:4700::1111".parse().unwrap()));
    }

    #[test]
    fn rejects_local_hostnames_and_credentials() {
        for value in [
            "file:///etc/passwd",
            "http://127.0.0.1/",
            "http://localhost/",
            "http://service.internal/",
            "https://user:pass@example.com/",
        ] {
            let url = Url::parse(value).unwrap();
            assert!(validate_url(&url).is_err(), "{value} 不应被放行");
        }
        assert!(validate_url(&Url::parse("https://example.com/list").unwrap()).is_ok());
    }

    #[test]
    fn decodes_utf8_and_gbk() {
        assert_eq!(decode_text("优选".as_bytes()), "优选");
        let (encoded, _, _) = encoding_rs::GBK.encode("优选");
        assert_eq!(decode_text(&encoded), "优选");
    }
}
