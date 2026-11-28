use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::settings::AppSettings;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("io error at {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("corrupt json in {path}: {source}")]
    Json {
        path: String,
        #[source]
        source: serde_json::Error,
    },
    #[error(transparent)]
    Migration(#[from] crate::settings::MigrationError),
}

/// Directory layout under %LOCALAPPDATA%\VRTConnect (or an explicit root for tests).
#[derive(Debug, Clone)]
pub struct Storage {
    root: PathBuf,
}

impl Storage {
    pub fn open_default() -> Result<Self, StorageError> {
        let base = directories::ProjectDirs::from("tech", "VRT", "VRTConnect")
            .map(|d| d.data_local_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::new().join("VRTConnect"));
        Self::open_at(base)
    }

    pub fn open_at(root: PathBuf) -> Result<Self, StorageError> {
        for sub in [
            "subscriptions",
            "secrets",
            "themes",
            "logs",
            "state",
            "cache",
        ] {
            let p = root.join(sub);
            fs::create_dir_all(&p).map_err(|e| StorageError::Io {
                path: p.display().to_string(),
                source: e,
            })?;
        }
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn config_path(&self) -> PathBuf {
        self.root.join("config.json")
    }

    pub fn subscriptions_dir(&self) -> PathBuf {
        self.root.join("subscriptions")
    }

    pub fn secrets_dir(&self) -> PathBuf {
        self.root.join("secrets")
    }

    pub fn themes_dir(&self) -> PathBuf {
        self.root.join("themes")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }

    pub fn state_dir(&self) -> PathBuf {
        self.root.join("state")
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.root.join("cache")
    }

    /// Load settings; on corrupt file, restore from .bak if present, else defaults.
    pub fn load_settings(&self) -> Result<AppSettings, StorageError> {
        let path = self.config_path();
        match fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<AppSettings>(&bytes) {
                Ok(s) => s.migrate().map_err(StorageError::from),
                Err(e) => {
                    tracing::warn!(error = %e, "config corrupt, trying backup");
                    self.load_backup_or_default(&path, e)
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(AppSettings::default()),
            Err(e) => Err(StorageError::Io {
                path: path.display().to_string(),
                source: e,
            }),
        }
    }

    fn load_backup_or_default(
        &self,
        path: &Path,
        orig: serde_json::Error,
    ) -> Result<AppSettings, StorageError> {
        let bak = path.with_extension("json.bak");
        if let Ok(bytes) = fs::read(&bak)
            && let Ok(s) = serde_json::from_slice::<AppSettings>(&bytes)
            && let Ok(m) = s.migrate()
        {
            tracing::info!("restored settings from backup");
            return Ok(m);
        }
        // Keep the corrupt file for inspection instead of silently discarding it.
        let quarantine = path.with_extension("json.corrupt");
        let _ = fs::rename(path, &quarantine);
        let _ = orig;
        Ok(AppSettings::default())
    }

    /// Atomic save: write tmp in same dir, flush, keep previous as .bak, rename.
    pub fn save_settings(&self, settings: &AppSettings) -> Result<(), StorageError> {
        let data = serde_json::to_vec_pretty(settings).map_err(|e| StorageError::Json {
            path: self.config_path().display().to_string(),
            source: e,
        })?;
        self.atomic_write(&self.config_path(), &data)
    }

    pub fn atomic_write(&self, path: &Path, data: &[u8]) -> Result<(), StorageError> {
        let tmp = path.with_extension("tmp");
        {
            let mut f = fs::File::create(&tmp).map_err(|e| StorageError::Io {
                path: tmp.display().to_string(),
                source: e,
            })?;
            f.write_all(data).map_err(|e| StorageError::Io {
                path: tmp.display().to_string(),
                source: e,
            })?;
            f.sync_all().map_err(|e| StorageError::Io {
                path: tmp.display().to_string(),
                source: e,
            })?;
        }
        if path.exists() {
            let bak = path.with_extension(format!(
                "{}.bak",
                path.extension().and_then(|e| e.to_str()).unwrap_or("dat")
            ));
            let _ = fs::copy(path, &bak);
        }
        fs::rename(&tmp, path).map_err(|e| StorageError::Io {
            path: path.display().to_string(),
            source: e,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_storage() -> (Storage, PathBuf) {
        let dir = std::env::temp_dir().join(format!("vrt-test-{}", rand_suffix()));
        let s = Storage::open_at(dir.clone()).unwrap();
        (s, dir)
    }

    fn rand_suffix() -> u128 {
        use std::time::{SystemTime, UNIX_EPOCH};
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    }

    #[test]
    fn save_load_roundtrip() {
        let (s, dir) = tmp_storage();
        let settings = AppSettings {
            theme: "amber".into(),
            ..Default::default()
        };
        s.save_settings(&settings).unwrap();
        let loaded = s.load_settings().unwrap();
        assert_eq!(loaded.theme, "amber");
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn corrupt_config_falls_back_to_backup() {
        let (s, dir) = tmp_storage();
        let mut settings = AppSettings {
            theme: "violet".into(),
            ..Default::default()
        };
        s.save_settings(&settings).unwrap();
        // second save creates .bak of violet
        settings.theme = "morpheus".into();
        s.save_settings(&settings).unwrap();
        fs::write(s.config_path(), b"{ not json").unwrap();
        let loaded = s.load_settings().unwrap();
        assert_eq!(loaded.theme, "violet");
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn corrupt_without_backup_yields_defaults_and_quarantines() {
        let (s, dir) = tmp_storage();
        fs::write(s.config_path(), b"garbage").unwrap();
        let loaded = s.load_settings().unwrap();
        assert_eq!(loaded.theme, "default");
        assert!(s.root().join("config.json.corrupt").exists());
        fs::remove_dir_all(dir).ok();
    }
}
