use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};
use tracing::warn;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Credentials {
    pub password_digest: Option<[u8; 32]>,
    pub session_secret: [u8; 32],
}

#[derive(Debug, Clone)]
pub struct CredentialStore {
    path: PathBuf,
    inner: Arc<RwLock<Credentials>>,
}

impl CredentialStore {
    pub fn new(initial: Credentials, path: PathBuf) -> Result<Self> {
        let credentials = if path.as_os_str().is_empty() {
            initial
        } else if path.exists() {
            let bytes =
                fs::read(&path).with_context(|| format!("无法读取凭据文件 {}", path.display()))?;
            serde_json::from_slice(&bytes)
                .with_context(|| format!("凭据文件格式无效 {}", path.display()))?
        } else {
            initial
        };
        let store = Self {
            path,
            inner: Arc::new(RwLock::new(credentials.clone())),
        };
        if !store.path.as_os_str().is_empty() && !store.path.exists() {
            if let Err(error) = persist(&store.path, &credentials) {
                warn!(%error, "无法初始化凭据文件，密码修改将不可用");
            }
        }
        Ok(store)
    }

    pub fn snapshot(&self) -> Credentials {
        self.inner
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    pub fn change_password(&self, password: &str) -> Result<()> {
        let updated = Credentials {
            password_digest: Some(Sha256::digest(password.as_bytes()).into()),
            session_secret: rand::random(),
        };
        if !self.path.as_os_str().is_empty() {
            persist(&self.path, &updated)?;
        }
        *self
            .inner
            .write()
            .unwrap_or_else(|error| error.into_inner()) = updated;
        Ok(())
    }
}

fn persist(path: &Path, credentials: &Credentials) -> Result<()> {
    let parent = path.parent().context("凭据文件缺少父目录")?;
    fs::create_dir_all(parent).with_context(|| format!("无法创建凭据目录 {}", parent.display()))?;
    let bytes = serde_json::to_vec(credentials)?;
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&tmp)
        .with_context(|| format!("无法写入临时凭据文件 {}", tmp.display()))?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&tmp, path).with_context(|| format!("无法替换凭据文件 {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn initial() -> Credentials {
        Credentials {
            password_digest: Some(Sha256::digest(b"old-password").into()),
            session_secret: [7; 32],
        }
    }

    #[test]
    fn password_change_rotates_secret_and_persists() {
        let path =
            std::env::temp_dir().join(format!("cf-vps-sub-creds-{}.json", std::process::id()));
        let _ = fs::remove_file(&path);
        let store = CredentialStore::new(initial(), path.clone()).unwrap();
        store.change_password("new-password").unwrap();
        let updated = store.snapshot();
        assert_ne!(updated.session_secret, [7; 32]);
        assert_eq!(
            updated.password_digest,
            Some(Sha256::digest(b"new-password").into())
        );

        let reloaded = CredentialStore::new(initial(), path.clone()).unwrap();
        assert_eq!(reloaded.snapshot().password_digest, updated.password_digest);
        assert_eq!(reloaded.snapshot().session_secret, updated.session_secret);
        fs::remove_file(path).unwrap();
    }
}
