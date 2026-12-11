//! Where extensions' passwords live: macOS's Keychain, else a file of each extension's readable by the user alone.

use std::sync::Arc;
#[cfg(any(not(target_os = "macos"), test))]
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

#[cfg(any(not(target_os = "macos"), test))]
use anyhow::Context as _;
use serde_json::{Map, Value};
use zeroize::Zeroizing;

/// A store of secrets by extension and key; nothing it holds is ever logged.
pub trait Vault: Send + Sync {
    fn read(&self, ext: &str, key: &str) -> anyhow::Result<Option<Zeroizing<String>>>;
    /// Keeps `value`; an empty one forgets the key.
    fn write(&self, ext: &str, key: &str, value: &str) -> anyhow::Result<()>;
    /// Forgets every secret of `ext`, whatever its key.
    fn forget(&self, ext: &str) -> anyhow::Result<()>;
}

/// The system's store.
pub fn system() -> anyhow::Result<Arc<dyn Vault>> {
    #[cfg(target_os = "macos")]
    return Ok(Arc::new(keychain::Keychain));
    #[cfg(not(target_os = "macos"))]
    {
        let folder = crate::identity::config_dir()?.join("extensions-secrets");
        Ok(Arc::new(Files::new(folder)))
    }
}

/// The value `vault` holds for `ext` under each of `accounts`, by account.
pub fn secrets(
    vault: &dyn Vault,
    ext: &str,
    accounts: &[String],
) -> anyhow::Result<Map<String, Value>> {
    let mut found = Map::new();
    for account in accounts {
        if let Some(value) = vault.read(ext, account)? {
            found.insert(account.clone(), Value::String(value.to_string()));
        }
    }
    Ok(found)
}

/// One JSON file of an extension's secrets, `0600` on Unix, written whole through a temp file.
#[cfg(any(not(target_os = "macos"), test))]
pub struct Files {
    folder: PathBuf,
    lock: Mutex<()>,
}

#[cfg(any(not(target_os = "macos"), test))]
impl Files {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            lock: Mutex::new(()),
        }
    }

    fn path(&self, ext: &str) -> PathBuf {
        self.folder.join(format!("{ext}.json"))
    }

    fn load(path: &Path) -> anyhow::Result<Map<String, Value>> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("ext: {} does not read", path.display()));
            }
        };
        serde_json::from_str(&text)
            .with_context(|| format!("ext: {} holds no JSON object", path.display()))
    }
}

#[cfg(any(not(target_os = "macos"), test))]
impl Vault for Files {
    fn read(&self, ext: &str, key: &str) -> anyhow::Result<Option<Zeroizing<String>>> {
        let _held = self
            .lock
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let kept = Self::load(&self.path(ext))?;
        Ok(kept
            .get(key)
            .and_then(Value::as_str)
            .map(|value| Zeroizing::new(value.to_string())))
    }

    fn write(&self, ext: &str, key: &str, value: &str) -> anyhow::Result<()> {
        let _held = self
            .lock
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let path = self.path(ext);
        let mut kept = Self::load(&path)?;
        match value.is_empty() {
            true => kept.remove(key),
            false => kept.insert(key.to_string(), Value::String(value.to_string())),
        };
        std::fs::create_dir_all(&self.folder)
            .with_context(|| format!("ext: cannot create {}", self.folder.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let private = std::fs::Permissions::from_mode(0o700);
            std::fs::set_permissions(&self.folder, private)
                .with_context(|| format!("ext: cannot close {}", self.folder.display()))?;
        }
        let text = serde_json::to_string(&kept).context("ext: secrets do not encode")?;
        crate::atomic::write_private(&path, &text, "ext")?;
        log::info!("ext: {ext}'s secret {key} is kept in {}", path.display());
        Ok(())
    }

    fn forget(&self, ext: &str) -> anyhow::Result<()> {
        let _held = self
            .lock
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let path = self.path(ext);
        match std::fs::remove_file(&path) {
            Ok(()) => log::info!("ext: {} is removed", path.display()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("ext: {} stays", path.display()));
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod keychain;
