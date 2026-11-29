use std::path::Path;

use serde::{Deserialize, Serialize};
use vrt_protocols::ServerProfile;

use crate::detect::{ImportError, import_body};
use crate::fetch::{FetchError, SubscriptionFetcher};
use crate::userinfo::SubscriptionUserinfo;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Subscription {
    pub id: String,
    /// Source URL; None for manual/file imports. Contains token — treat as secret.
    pub url: Option<String>,
    pub title: String,
    /// User-defined title; takes precedence over the provider title.
    #[serde(default)]
    pub custom_title: Option<String>,
    pub servers: Vec<ServerProfile>,
    #[serde(default)]
    pub userinfo: Option<SubscriptionUserinfo>,
    #[serde(default)]
    pub announce: Option<String>,
    #[serde(default)]
    pub update_interval_min: Option<u32>,
    pub last_updated: Option<i64>,
    pub last_error: Option<String>,
}

impl Subscription {
    pub fn display_title(&self) -> &str {
        self.custom_title
            .as_deref()
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .unwrap_or(&self.title)
    }

    /// Redacted summary safe for logs/JSON output (no URL token).
    pub fn summary(&self) -> SubscriptionSummary<'_> {
        SubscriptionSummary {
            id: &self.id,
            title: self.display_title(),
            server_count: self.servers.len(),
            has_url: self.url.is_some(),
            userinfo: self.userinfo.as_ref(),
            last_updated: self.last_updated,
            last_error: self.last_error.as_deref(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct SubscriptionSummary<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub server_count: usize,
    pub has_url: bool,
    pub userinfo: Option<&'a SubscriptionUserinfo>,
    pub last_updated: Option<i64>,
    pub last_error: Option<&'a str>,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("io: {0}")]
    Io(String),
    #[error("json: {0}")]
    Json(String),
    #[error(transparent)]
    Import(#[from] ImportError),
    #[error(transparent)]
    Fetch(#[from] FetchError),
    #[error("subscription not found: {0}")]
    NotFound(String),
    #[error("invalid subscription title")]
    InvalidTitle,
}

/// Persistent subscription store: one JSON file per subscription under subscriptions/.
/// The raw body is cached separately so the last working version survives failed updates.
pub struct SubscriptionStore {
    dir: std::path::PathBuf,
    subs: Vec<Subscription>,
}

impl SubscriptionStore {
    pub fn open(dir: &Path) -> Result<Self, StoreError> {
        std::fs::create_dir_all(dir).map_err(|e| StoreError::Io(e.to_string()))?;
        let mut subs = Vec::new();
        for entry in std::fs::read_dir(dir).map_err(|e| StoreError::Io(e.to_string()))? {
            let entry = entry.map_err(|e| StoreError::Io(e.to_string()))?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json")
                && !path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .ends_with(".body.json")
            {
                match std::fs::read(&path) {
                    Ok(bytes) => match serde_json::from_slice::<Subscription>(&bytes) {
                        Ok(s) if path.file_stem() == Some(std::ffi::OsStr::new(&s.id)) => {
                            subs.push(s);
                        }
                        Ok(_) => {
                            tracing::warn!("skipping subscription with an inconsistent identifier")
                        }
                        Err(e) => {
                            tracing::warn!(file = %path.display(), error = %e, "skipping corrupt subscription file");
                        }
                    },
                    Err(e) => tracing::warn!(error = %e, "unreadable subscription file"),
                }
            }
        }
        subs.sort_by(|a, b| a.display_title().cmp(b.display_title()));
        Ok(Self {
            dir: dir.to_path_buf(),
            subs,
        })
    }

    pub fn list(&self) -> &[Subscription] {
        &self.subs
    }

    pub fn get(&self, id: &str) -> Option<&Subscription> {
        self.subs.iter().find(|s| s.id == id)
    }

    pub fn all_servers(&self) -> Vec<ServerProfile> {
        self.subs.iter().flat_map(|s| s.servers.clone()).collect()
    }

    fn persist(&self, sub: &Subscription) -> Result<(), StoreError> {
        let path = self.dir.join(format!("{}.json", sub.id));
        let tmp = path.with_extension("json.tmp");
        let data = serde_json::to_vec_pretty(sub).map_err(|e| StoreError::Json(e.to_string()))?;
        std::fs::write(&tmp, &data).map_err(|e| StoreError::Io(e.to_string()))?;
        std::fs::rename(&tmp, &path).map_err(|e| StoreError::Io(e.to_string()))?;
        Ok(())
    }

    fn cache_body(&self, id: &str, body: &str) {
        let path = self.dir.join(format!("{id}.body.json"));
        // best-effort cache; failure is non-fatal
        let _ = std::fs::write(path, body);
    }

    /// Import from raw text (clipboard, file, manual paste). Returns subscription id.
    pub fn import_text(&mut self, title: &str, body: &str) -> Result<String, StoreError> {
        let mut outcome = import_body(body)?;
        crate::detect::apply_hints(&mut outcome.servers);
        crate::detect::dedup(&mut outcome.servers);
        let id = new_id(body);
        for s in &mut outcome.servers {
            s.subscription_id = Some(id.clone());
        }
        let sub = Subscription {
            id: id.clone(),
            url: None,
            title: outcome.profile_title.unwrap_or_else(|| title.to_string()),
            custom_title: None,
            servers: outcome.servers,
            userinfo: None,
            announce: None,
            update_interval_min: None,
            last_updated: Some(now_ts()),
            last_error: None,
        };
        self.persist(&sub)?;
        self.cache_body(&id, body);
        self.subs.push(sub);
        Ok(id)
    }

    /// Add subscription by URL and fetch it.
    pub async fn add_url(
        &mut self,
        url: &str,
        fallback_title: &str,
        fetcher: &SubscriptionFetcher,
    ) -> Result<String, StoreError> {
        let fetched = fetcher.fetch(url).await?;
        let mut outcome = import_body(&fetched.body)?;
        crate::detect::apply_hints(&mut outcome.servers);
        crate::detect::dedup(&mut outcome.servers);
        let id = new_id(url);
        for s in &mut outcome.servers {
            s.subscription_id = Some(id.clone());
        }
        let sub = Subscription {
            id: id.clone(),
            url: Some(url.to_string()),
            title: fetched
                .profile_title
                .or(outcome.profile_title)
                .unwrap_or_else(|| fallback_title.to_string()),
            custom_title: None,
            servers: outcome.servers,
            userinfo: fetched.userinfo,
            announce: fetched.announce,
            update_interval_min: fetched.update_interval_min,
            last_updated: Some(now_ts()),
            last_error: None,
        };
        self.persist(&sub)?;
        self.cache_body(&id, &fetched.body);
        self.subs.push(sub);
        Ok(id)
    }

    /// Update a URL subscription. On failure keep the last working servers and record error.
    pub async fn update(
        &mut self,
        id: &str,
        fetcher: &SubscriptionFetcher,
    ) -> Result<usize, StoreError> {
        let idx = self
            .subs
            .iter()
            .position(|s| s.id == id)
            .ok_or_else(|| StoreError::NotFound(id.into()))?;
        let url = match &self.subs[idx].url {
            Some(u) => u.clone(),
            None => return Ok(self.subs[idx].servers.len()), // manual import: nothing to update
        };
        match fetcher
            .fetch(&url)
            .await
            .map_err(StoreError::from)
            .and_then(|f| {
                let mut o = import_body(&f.body)?;
                crate::detect::apply_hints(&mut o.servers);
                crate::detect::dedup(&mut o.servers);
                Ok((o, f))
            }) {
            Ok((mut outcome, fetched)) => {
                // preserve favorites across updates by dedup key
                let favs: std::collections::HashSet<String> = self.subs[idx]
                    .servers
                    .iter()
                    .filter(|s| s.favorite)
                    .map(|s| s.dedup_key())
                    .collect();
                for s in &mut outcome.servers {
                    s.subscription_id = Some(id.to_string());
                    if favs.contains(&s.dedup_key()) {
                        s.favorite = true;
                    }
                }
                let count = outcome.servers.len();
                let sub = &mut self.subs[idx];
                sub.servers = outcome.servers;
                sub.userinfo = fetched.userinfo;
                sub.announce = fetched.announce.or(sub.announce.take());
                sub.update_interval_min = fetched.update_interval_min.or(sub.update_interval_min);
                sub.last_updated = Some(now_ts());
                sub.last_error = None;
                if let Some(t) = fetched.profile_title {
                    sub.title = t;
                }
                let snapshot = sub.clone();
                self.persist(&snapshot)?;
                self.cache_body(id, &fetched.body);
                Ok(count)
            }
            Err(e) => {
                let msg = e.to_string();
                self.subs[idx].last_error = Some(msg);
                let snapshot = self.subs[idx].clone();
                self.persist(&snapshot)?;
                Err(e)
            }
        }
    }

    pub fn remove(&mut self, id: &str) -> Result<(), StoreError> {
        let idx = self
            .subs
            .iter()
            .position(|s| s.id == id)
            .ok_or_else(|| StoreError::NotFound(id.into()))?;
        for file in [format!("{id}.body.json"), format!("{id}.json")] {
            match std::fs::remove_file(self.dir.join(file)) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(StoreError::Io(error.to_string())),
            }
        }
        self.subs.remove(idx);
        Ok(())
    }

    /// Rename a subscription without changing its stable id or its servers.
    pub fn rename(&mut self, id: &str, title: &str) -> Result<(), StoreError> {
        let title = title.trim();
        if title.is_empty() || title.len() > 120 {
            return Err(StoreError::InvalidTitle);
        }
        let snapshot = {
            let sub = self
                .subs
                .iter_mut()
                .find(|s| s.id == id)
                .ok_or_else(|| StoreError::NotFound(id.into()))?;
            sub.custom_title = Some(title.to_owned());
            sub.clone()
        };
        self.persist(&snapshot)
    }

    pub fn set_favorite(
        &mut self,
        sub_id: &str,
        dedup_key: &str,
        fav: bool,
    ) -> Result<(), StoreError> {
        let sub = self
            .subs
            .iter_mut()
            .find(|s| s.id == sub_id)
            .ok_or_else(|| StoreError::NotFound(sub_id.into()))?;
        for s in &mut sub.servers {
            if s.dedup_key() == dedup_key {
                s.favorite = fav;
            }
        }
        let snapshot = sub.clone();
        self.persist(&snapshot)
    }
}

fn now_ts() -> i64 {
    chrono::Utc::now().timestamp()
}

fn new_id(seed: &str) -> String {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    h.update(seed);
    h.update(now_ts().to_le_bytes());
    h.update(std::process::id().to_le_bytes());
    hex::encode(&h.finalize()[..8])
}

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: &str = "b831381d-6324-4d53-ad4f-8cda48b30811";

    fn tmpdir() -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let d = std::env::temp_dir().join(format!(
            "vrt-subs-{}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&d).unwrap();
        d
    }

    #[test]
    fn import_persist_reload() {
        let dir = tmpdir();
        let mut store = SubscriptionStore::open(&dir).unwrap();
        let body = format!("vless://{UUID}@a.test:443?security=tls#A\ntrojan://pw@b.test:443#B\n");
        let id = store.import_text("Test sub", &body).unwrap();
        assert_eq!(store.list().len(), 1);
        assert_eq!(store.get(&id).unwrap().servers.len(), 2);

        let store2 = SubscriptionStore::open(&dir).unwrap();
        assert_eq!(store2.list().len(), 1);
        assert_eq!(store2.get(&id).unwrap().display_title(), "Test sub");
        assert!(
            store2
                .get(&id)
                .unwrap()
                .servers
                .iter()
                .all(|s| s.subscription_id.as_deref() == Some(id.as_str()))
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn favorite_survives_reload() {
        let dir = tmpdir();
        let mut store = SubscriptionStore::open(&dir).unwrap();
        let id = store
            .import_text("F", &format!("vless://{UUID}@a.test:443?security=tls#A"))
            .unwrap();
        let key = store.get(&id).unwrap().servers[0].dedup_key();
        store.set_favorite(&id, &key, true).unwrap();
        let store2 = SubscriptionStore::open(&dir).unwrap();
        assert!(store2.get(&id).unwrap().servers[0].favorite);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn remove_works() {
        let dir = tmpdir();
        let mut store = SubscriptionStore::open(&dir).unwrap();
        let id = store
            .import_text("R", &format!("vless://{UUID}@a.test:443?security=tls#A"))
            .unwrap();
        store.remove(&id).unwrap();
        assert!(store.list().is_empty());
        let store2 = SubscriptionStore::open(&dir).unwrap();
        assert!(store2.list().is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn summary_has_no_url() {
        let dir = tmpdir();
        let mut store = SubscriptionStore::open(&dir).unwrap();
        let id = store
            .import_text("S", &format!("vless://{UUID}@a.test:443?security=tls#A"))
            .unwrap();
        let sub = store.get(&id).unwrap();
        let json = serde_json::to_string(&sub.summary()).unwrap();
        assert!(!json.contains(UUID));
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn update_manual_is_noop() {
        let dir = tmpdir();
        let mut store = SubscriptionStore::open(&dir).unwrap();
        let id = store
            .import_text("M", &format!("vless://{UUID}@a.test:443?security=tls#A"))
            .unwrap();
        let n = store
            .update(&id, &SubscriptionFetcher::default())
            .await
            .unwrap();
        assert_eq!(n, 1);
        std::fs::remove_dir_all(dir).ok();
    }
}
