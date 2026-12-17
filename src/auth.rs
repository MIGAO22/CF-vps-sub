use crate::{
    config::Config,
    credentials::{CredentialStore, Credentials},
    error::AppError,
};
use axum::http::{
    HeaderMap,
    header::{self},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use cookie::{Cookie, SameSite, time::Duration as CookieDuration};
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use subtle::ConstantTimeEq;

pub const SESSION_COOKIE: &str = "cf_sub_session";
pub const CSRF_COOKIE: &str = "cf_sub_csrf";

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone)]
pub struct Auth {
    config: Arc<Config>,
    credentials: CredentialStore,
    limiter: Arc<LoginLimiter>,
}

#[derive(Debug, Default)]
struct LoginEntry {
    failures: u32,
    locked_until: Option<Instant>,
}

#[derive(Debug, Default)]
struct LoginLimiter {
    entries: Mutex<HashMap<String, LoginEntry>>,
}

#[derive(Debug, Clone, Copy)]
pub enum LoginGate {
    Allowed,
    Locked(u64),
}

impl Auth {
    pub fn new(config: Arc<Config>) -> anyhow::Result<Self> {
        let credentials = CredentialStore::new(
            Credentials {
                password_digest: config.password_digest,
                session_secret: config.session_secret,
            },
            config.credentials_file.clone(),
        )?;
        Ok(Self {
            config,
            credentials,
            limiter: Arc::new(LoginLimiter::default()),
        })
    }

    pub fn password_enabled(&self) -> bool {
        self.credentials.snapshot().password_digest.is_some()
    }

    pub fn change_password(&self, password: &str) -> anyhow::Result<()> {
        self.credentials.change_password(password)
    }

    pub fn is_authed(&self, headers: &HeaderMap) -> bool {
        if !self.password_enabled() {
            return true;
        }
        cookie_value(headers, SESSION_COOKIE).is_some_and(|token| self.verify_session(token))
    }

    pub fn verify_password(&self, password: &str) -> bool {
        let Some(expected) = self.credentials.snapshot().password_digest else {
            return false;
        };
        let actual = Sha256::digest(password.as_bytes());
        bool::from(actual.ct_eq(&expected))
    }

    pub fn session_cookie(&self) -> String {
        let secret = self.credentials.snapshot().session_secret;
        let expires = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            + self.config.session_ttl.as_secs();
        let payload = URL_SAFE_NO_PAD.encode(expires.to_string());
        let mut mac = HmacSha256::new_from_slice(&secret).expect("HMAC 密钥长度有效");
        mac.update(payload.as_bytes());
        let signature = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
        build_cookie(
            SESSION_COOKIE,
            &format!("{payload}.{signature}"),
            self.config.session_ttl,
            self.config.cookie_secure,
            true,
        )
    }

    pub fn csrf_cookie(&self) -> String {
        self.csrf_cookie_for(&generate_csrf_token())
    }

    pub fn fresh_csrf_token(&self) -> String {
        generate_csrf_token()
    }

    pub fn csrf_cookie_for(&self, token: &str) -> String {
        build_cookie(
            CSRF_COOKIE,
            token,
            self.config.session_ttl,
            self.config.cookie_secure,
            true,
        )
    }

    pub fn cleared_session_cookie(&self) -> String {
        cleared_cookie(SESSION_COOKIE, self.config.cookie_secure)
    }

    pub fn cleared_csrf_cookie(&self) -> String {
        cleared_cookie(CSRF_COOKIE, self.config.cookie_secure)
    }

    pub fn csrf_token(&self, headers: &HeaderMap) -> Option<String> {
        cookie_value(headers, CSRF_COOKIE).map(str::to_string)
    }

    pub fn verify_csrf(&self, form_token: &str, cookie_token: Option<&str>) -> bool {
        let Some(cookie_token) = cookie_token else {
            return false;
        };
        if form_token.is_empty() || form_token.len() > 256 || cookie_token.len() > 256 {
            return false;
        }
        let form_digest = Sha256::digest(form_token.as_bytes());
        let cookie_digest = Sha256::digest(cookie_token.as_bytes());
        bool::from(form_digest.ct_eq(&cookie_digest))
    }

    pub async fn begin_login(&self, ip: &str) -> Result<(), LoginGate> {
        let now = Instant::now();
        let (delay, locked) = {
            let mut entries = self
                .limiter
                .entries
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if entries.len() > 10_000 {
                entries.retain(|_, entry| entry.locked_until.is_some_and(|until| until > now));
            }
            let entry = entries.entry(ip.to_string()).or_default();
            if let Some(until) = entry.locked_until {
                if until > now {
                    return Err(LoginGate::Locked((until - now).as_secs() + 1));
                }
                entry.locked_until = None;
                entry.failures = 0;
            }
            entry.failures = entry.failures.saturating_add(1);
            let delay =
                (entry.failures >= self.config.login_delay_after).then_some(Duration::from_secs(1));
            let locked = entry.failures >= self.config.max_login_attempts;
            if locked {
                entry.locked_until = Some(now + self.config.login_lockout);
                entry.failures = 0;
            }
            (delay, locked)
        };
        if let Some(delay) = delay {
            tokio::time::sleep(delay).await;
        }
        if locked {
            Err(LoginGate::Locked(self.config.login_lockout.as_secs()))
        } else {
            Ok(())
        }
    }

    pub fn record_login_success(&self, ip: &str) {
        self.limiter
            .entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(ip);
    }

    fn verify_session(&self, token: &str) -> bool {
        let Some((payload, signature)) = token.split_once('.') else {
            return false;
        };
        if payload.len() > 32 || signature.len() > 64 {
            return false;
        }
        let Ok(signature) = URL_SAFE_NO_PAD.decode(signature) else {
            return false;
        };
        let secret = self.credentials.snapshot().session_secret;
        let mut mac = HmacSha256::new_from_slice(&secret).expect("HMAC 密钥长度有效");
        mac.update(payload.as_bytes());
        let expected = mac.finalize().into_bytes();
        if !bool::from(signature.ct_eq(expected.as_slice())) {
            return false;
        }
        let expires = URL_SAFE_NO_PAD
            .decode(payload)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        expires > now
    }
}

fn build_cookie(
    name: &str,
    value: &str,
    max_age: Duration,
    secure: bool,
    http_only: bool,
) -> String {
    Cookie::build((name.to_string(), value.to_string()))
        .http_only(http_only)
        .secure(secure)
        .same_site(SameSite::Lax)
        .path("/")
        .max_age(CookieDuration::seconds(max_age.as_secs() as i64))
        .build()
        .to_string()
}

fn cleared_cookie(name: &str, secure: bool) -> String {
    Cookie::build((name.to_string(), String::new()))
        .http_only(true)
        .secure(secure)
        .same_site(SameSite::Lax)
        .path("/")
        .max_age(CookieDuration::seconds(0))
        .build()
        .to_string()
}

pub fn append_set_cookie(headers: &mut HeaderMap, cookie: String) -> Result<(), AppError> {
    let value = cookie
        .parse()
        .map_err(|_| AppError::internal(anyhow::anyhow!("无法生成 Cookie")))?;
    headers.append(header::SET_COOKIE, value);
    Ok(())
}

pub fn cookie_value<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .flat_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|part| {
            let (key, value) = part.trim().split_once('=')?;
            (key == name).then_some(value)
        })
}

fn generate_csrf_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn constant_time_string_eq(left: &str, right: &str) -> bool {
    let left = Sha256::digest(left.as_bytes());
    let right = Sha256::digest(right.as_bytes());
    bool::from(left.ct_eq(&right))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(secret: u8) -> std::sync::Arc<Config> {
        std::sync::Arc::new(Config {
            host: "127.0.0.1".parse().unwrap(),
            port: 3000,
            password_digest: Some(Sha256::digest(b"secret").into()),
            session_secret: [secret; 32],
            credentials_file: std::path::PathBuf::new(),
            public_domain: None,
            session_ttl: Duration::from_secs(3600),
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
            upstream_timeout: Duration::from_secs(6),
            max_response_bytes: 1024,
            max_source_entries: 100,
            max_nodes: 100,
            vps789_cache_ttl: Duration::from_secs(600),
            login_delay_after: 99,
            max_login_attempts: 5,
            login_lockout: Duration::from_secs(300),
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
        })
    }

    #[test]
    fn session_signature_and_expiry_are_verified() {
        let auth = Auth::new(config(7)).unwrap();
        let cookie = auth.session_cookie();
        let token = cookie.split(';').next().unwrap().split_once('=').unwrap().1;
        assert!(auth.verify_session(token));
        let mut tampered = token.to_string();
        tampered.push('x');
        assert!(!auth.verify_session(&tampered));
        assert!(!Auth::new(config(8)).unwrap().verify_session(token));
    }

    #[test]
    fn csrf_uses_constant_time_comparison() {
        let auth = Auth::new(config(1)).unwrap();
        assert!(auth.verify_csrf("token", Some("token")));
        assert!(!auth.verify_csrf("token", Some("other")));
        assert!(!auth.verify_csrf("token", None));
        assert!(constant_time_string_eq("same", "same"));
    }

    #[tokio::test]
    async fn login_failures_eventually_lock() {
        let auth = Auth::new(config(1)).unwrap();
        let mut locked = false;
        for _ in 0..5 {
            if let Err(LoginGate::Locked(_)) = auth.begin_login("127.0.0.1").await {
                locked = true;
            }
        }
        assert!(locked);
        assert!(matches!(
            auth.begin_login("127.0.0.1").await,
            Err(LoginGate::Locked(_))
        ));
        auth.record_login_success("127.0.0.1");
        assert!(auth.begin_login("127.0.0.1").await.is_ok());
    }
}
