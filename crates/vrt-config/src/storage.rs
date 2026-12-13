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

/// Platform data directories, or one explicit root for portable use and tests.
#[derive(Debug, Clone)]
pub struct Storage {
    root: PathBuf,
    config: PathBuf,
    state: PathBuf,
    cache: PathBuf,
    logs: PathBuf,
}

impl Storage {
    #[cfg(not(target_os = "linux"))]
    pub fn open_default() -> Result<Self, StorageError> {
        let base = directories::ProjectDirs::from("tech", "VRT", "VRTConnect")
            .map(|d| d.data_local_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::new().join("VRTConnect"));
        #[cfg(windows)]
        let base = match directories::BaseDirs::new() {
            Some(dirs) => existing_root(base, &dirs.data_local_dir().join("VRTConnect"))?,
            None => base,
        };
        Self::open_at(base)
    }

    /// Linux follows XDG so configuration, state and cache can live on
    /// different filesystems and survive package upgrades.
    #[cfg(target_os = "linux")]
    pub fn open_default() -> Result<Self, StorageError> {
        let dirs =
            directories::ProjectDirs::from("tech", "VRT", "VRTConnect").ok_or_else(|| {
                StorageError::Io {
                    path: "XDG base directories".into(),
                    source: std::io::Error::other("could not locate the user home directory"),
                }
            })?;
        let root = dirs.data_local_dir().to_path_buf();
        if root
            .join("config.json")
            .try_exists()
            .map_err(|source| StorageError::Io {
                path: root.display().to_string(),
                source,
            })?
        {
            return Self::open_at(root);
        }
        let state = dirs.state_dir().ok_or_else(|| StorageError::Io {
            path: "XDG_STATE_HOME".into(),
            source: std::io::Error::other("could not locate the user state directory"),
        })?;
        Self {
            root,
            config: dirs.config_dir().to_path_buf(),
            state: state.to_path_buf(),
            logs: state.join("logs"),
            cache: dirs.cache_dir().to_path_buf(),
        }
        .initialize()
    }

    pub fn open_at(root: PathBuf) -> Result<Self, StorageError> {
        Self {
            config: root.clone(),
            state: root.join("state"),
            logs: root.join("logs"),
            cache: root.join("cache"),
            root,
        }
        .initialize()
    }

    fn initialize(self) -> Result<Self, StorageError> {
        for path in [
            self.config.clone(),
            self.subscriptions_dir(),
            self.secrets_dir(),
            self.themes_dir(),
            self.logs_dir(),
            self.state_dir(),
            self.cache_dir(),
        ] {
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(&path).map_err(|source| StorageError::Io {
                path: path.display().to_string(),
                source,
            })?;
        }
        Ok(self)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn config_path(&self) -> PathBuf {
        self.config.join("config.json")
    }

    pub fn subscriptions_dir(&self) -> PathBuf {
        self.config.join("subscriptions")
    }

    pub fn secrets_dir(&self) -> PathBuf {
        self.config.join("secrets")
    }

    pub fn themes_dir(&self) -> PathBuf {
        self.config.join("themes")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.logs.clone()
    }

    pub fn state_dir(&self) -> PathBuf {
        self.state.clone()
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.cache.clone()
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

#[cfg(any(windows, test))]
fn existing_root(preferred: PathBuf, legacy: &Path) -> Result<PathBuf, StorageError> {
    fn has_data(root: &Path) -> Result<bool, StorageError> {
        for entry in [
            "config.json",
            "config.json.bak",
            "subscriptions",
            "secrets",
            "themes",
        ] {
            let path = root.join(entry);
            let result = if entry.ends_with(".json") || entry.ends_with(".bak") {
                fs::metadata(&path).map(|metadata| metadata.is_file())
            } else {
                fs::read_dir(&path)
                    .and_then(|mut entries| entries.next().transpose().map(|entry| entry.is_some()))
            };
            match result {
                Ok(true) => return Ok(true),
                Ok(false) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(source) => {
                    return Err(StorageError::Io {
                        path: path.display().to_string(),
                        source,
                    });
                }
            }
        }
        Ok(false)
    }
    if !has_data(&preferred)? && has_data(legacy)? {
        return Ok(legacy.to_owned());
    }
    Ok(preferred)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_user_data_selects_one_root_without_copying() {
        let (_, dir) = tmp_storage();
        let canonical = dir.join("canonical");
        let legacy = dir.join("legacy");
        fs::create_dir_all(canonical.join("subscriptions")).unwrap();
        fs::create_dir_all(legacy.join("secrets")).unwrap();
        fs::write(legacy.join("secrets/device-id"), "fixture").unwrap();
        assert_eq!(existing_root(canonical.clone(), &legacy).unwrap(), legacy);
        assert!(!canonical.join("secrets").exists());
        fs::write(canonical.join("config.json"), "{}").unwrap();
        assert_eq!(
            existing_root(canonical.clone(), &legacy).unwrap(),
            canonical
        );
        assert!(legacy.join("secrets/device-id").is_file());
    }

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
