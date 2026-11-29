use crate::{
    error::{AppError, AppResult},
    fetch::Fetcher,
};
use serde::{Deserialize, Serialize};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const GITHUB_LATEST_API: &str = "https://api.github.com/repos/MIGAO22/CF-vps-sub/releases/latest";
const CACHE_TTL: Duration = Duration::from_secs(3600);

#[derive(Debug, Clone, Serialize)]
pub struct UpdateInfo {
    pub current: String,
    pub latest: String,
    pub update_available: bool,
    pub release_url: String,
    pub checked_at: u64,
}

#[derive(Debug, Clone)]
struct Cached {
    at: Instant,
    info: UpdateInfo,
}

#[derive(Debug, Clone)]
pub struct UpdateChecker {
    fetcher: Fetcher,
    current: String,
    cache: Arc<Mutex<Option<Cached>>>,
}

impl UpdateChecker {
    pub fn new(fetcher: Fetcher) -> Self {
        Self {
            fetcher,
            current: env!("CARGO_PKG_VERSION").to_string(),
            cache: Arc::new(Mutex::new(None)),
        }
    }

    pub async fn check(&self) -> AppResult<UpdateInfo> {
        if let Some(cached) = self
            .cache
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
        {
            if cached.at.elapsed() < CACHE_TTL {
                return Ok(cached.info);
            }
        }
        let release: GithubRelease = self
            .fetcher
            .success_json(GITHUB_LATEST_API)
            .await
            .map_err(|error| AppError::unavailable(format!("无法检查 GitHub Release: {error}")))?;
        let latest = release.tag_name.trim_start_matches('v').to_string();
        let update_available = match (
            semver::Version::parse(&self.current),
            semver::Version::parse(&latest),
        ) {
            (Ok(current), Ok(latest)) => latest > current,
            _ => latest != self.current,
        };
        let info = UpdateInfo {
            current: self.current.clone(),
            latest,
            update_available,
            release_url: release.html_url,
            checked_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        };
        *self.cache.lock().unwrap_or_else(|error| error.into_inner()) = Some(Cached {
            at: Instant::now(),
            info: info.clone(),
        });
        Ok(info)
    }
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
}
