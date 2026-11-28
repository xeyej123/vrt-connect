use reqwest::header::LOCATION;
use std::{io, path::Path, time::Duration};

use crate::userinfo::SubscriptionUserinfo;

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("http error: {0}")]
    Http(String),
    #[error("subscription too large (> {limit} bytes)")]
    TooLarge { limit: usize },
    #[error("invalid url: {0}")]
    InvalidUrl(String),
    #[error("timeout after {0:?}")]
    Timeout(Duration),
    #[error("subscription device limit reached")]
    DeviceLimit,
    #[error("subscription requires an HWID-capable client")]
    DeviceRequired,
}

pub struct FetchedSubscription {
    pub body: String,
    pub userinfo: Option<SubscriptionUserinfo>,
    pub profile_title: Option<String>,
    pub update_interval_min: Option<u32>,
    pub announce: Option<String>,
    /// Final content-type after redirects.
    pub content_type: Option<String>,
}

const MAX_BODY: usize = 8 * 1024 * 1024;

pub struct SubscriptionFetcher {
    client: reqwest::Client,
    timeout: Duration,
    device: Option<DeviceIdentity>,
}

struct DeviceIdentity {
    hwid: String,
    version: Option<String>,
}

fn read_id(path: &Path) -> io::Result<String> {
    let id = std::fs::read_to_string(path)?;
    if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(id)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid stored subscription device ID",
        ))
    }
}

fn installation_id(directory: &Path) -> io::Result<String> {
    use std::io::Write;
    let path = directory.join("subscription-device-id");
    match read_id(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        result => return result,
    }
    let id = format!("{:032x}", rand::random::<u128>());
    let temporary = directory.join(format!("subscription-device-{id}.tmp"));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let written = file.write_all(id.as_bytes()).and_then(|()| file.sync_all());
    drop(file);
    let installed = written.and_then(|()| std::fs::hard_link(&temporary, &path));
    let _ = std::fs::remove_file(&temporary);
    match installed {
        Ok(()) => Ok(id),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => read_id(&path),
        Err(error) => Err(error),
    }
}

impl Default for SubscriptionFetcher {
    fn default() -> Self {
        Self::new(Duration::from_secs(30))
    }
}

impl SubscriptionFetcher {
    pub fn new(timeout: Duration) -> Self {
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(format!("VRTConnect/{}", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("reqwest client");
        Self {
            client,
            timeout,
            device: None,
        }
    }

    pub fn with_installation(
        mut self,
        directory: &Path,
        version: Option<String>,
    ) -> io::Result<Self> {
        self.device = Some(DeviceIdentity {
            hwid: installation_id(directory)?,
            version,
        });
        Ok(self)
    }

    async fn response(&self, start: url::Url) -> Result<reqwest::Response, FetchError> {
        let mut target = start.clone();
        for _ in 0..=5 {
            let mut request = self.client.get(target.clone()).header("Accept", "*/*");
            // A redirect must not disclose the stable installation identity
            // to another origin, or send it over plaintext HTTP.
            if target.origin() == start.origin()
                && target.scheme() == "https"
                && let Some(device) = &self.device
            {
                let os = if cfg!(windows) {
                    "Windows"
                } else {
                    std::env::consts::OS
                };
                request = request
                    .header("x-hwid", &device.hwid)
                    .header("x-device-os", os);
                if let Some(version) = &device.version {
                    request = request.header("x-ver-os", version);
                }
            }
            let response = request.send().await.map_err(|e| {
                if e.is_timeout() {
                    FetchError::Timeout(self.timeout)
                } else {
                    FetchError::Http(e.without_url().to_string())
                }
            })?;
            let flag = |name| {
                response
                    .headers()
                    .get(name)
                    .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"true"))
            };
            if flag("x-hwid-max-devices-reached") || flag("x-hwid-limit") {
                return Err(FetchError::DeviceLimit);
            }
            if flag("x-hwid-not-supported") {
                return Err(FetchError::DeviceRequired);
            }
            if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
                return response
                    .error_for_status()
                    .map_err(|e| FetchError::Http(e.without_url().to_string()));
            }
            let location = response
                .headers()
                .get(LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or_else(|| FetchError::Http("redirect missing a valid Location".into()))?;
            let next = target
                .join(location)
                .map_err(|_| FetchError::Http("invalid redirect".into()))?;
            if !matches!(next.scheme(), "http" | "https")
                || (target.scheme() == "https" && next.scheme() != "https")
            {
                return Err(FetchError::Http("unsafe subscription redirect".into()));
            }
            target = next;
        }
        Err(FetchError::Http("too many subscription redirects".into()))
    }

    pub async fn fetch(&self, url: &str) -> Result<FetchedSubscription, FetchError> {
        let parsed = url::Url::parse(url).map_err(|e| FetchError::InvalidUrl(e.to_string()))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(FetchError::InvalidUrl("only http/https allowed".into()));
        }
        let resp = tokio::time::timeout(self.timeout, self.response(parsed))
            .await
            .map_err(|_| FetchError::Timeout(self.timeout))??;

        let headers = resp.headers().clone();
        let userinfo = headers
            .get("subscription-userinfo")
            .and_then(|v| v.to_str().ok())
            .map(SubscriptionUserinfo::parse);
        let profile_title = headers
            .get("profile-title")
            .and_then(|v| v.to_str().ok())
            .map(decode_profile_title);
        let update_interval_min = headers
            .get("profile-update-interval")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u32>().ok());
        let announce = headers
            .get("announce")
            .and_then(|v| v.to_str().ok())
            .map(decode_profile_title);
        let content_type = headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .map(String::from);

        if let Some(len) = resp.content_length()
            && len > MAX_BODY as u64
        {
            return Err(FetchError::TooLarge { limit: MAX_BODY });
        }
        let mut body_bytes = Vec::new();
        let mut resp = resp;
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| FetchError::Http(e.without_url().to_string()))?
        {
            if body_bytes.len() + chunk.len() > MAX_BODY {
                return Err(FetchError::TooLarge { limit: MAX_BODY });
            }
            body_bytes.extend_from_slice(&chunk);
        }
        let body = String::from_utf8_lossy(&body_bytes).into_owned();
        Ok(FetchedSubscription {
            body,
            userinfo,
            profile_title,
            update_interval_min,
            announce,
            content_type,
        })
    }
}

/// profile-title may be "base64:..." per de-facto standard.
fn decode_profile_title(v: &str) -> String {
    use base64::Engine;
    if let Some(b64) = v.strip_prefix("base64:")
        && let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64.trim())
        && let Ok(s) = String::from_utf8(bytes)
    {
        return s;
    }
    v.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_id_is_stable_for_one_installation() {
        let root =
            std::env::temp_dir().join(format!("vrt-device-test-{:032x}", rand::random::<u128>()));
        std::fs::create_dir(&root).unwrap();
        let first = installation_id(&root).unwrap();
        let second = installation_id(&root).unwrap();
        assert_eq!(first, second);
        assert_eq!(first.len(), 32);
        std::fs::remove_file(root.join("subscription-device-id")).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn title_base64_decode() {
        use base64::Engine;
        let enc = base64::engine::general_purpose::STANDARD.encode("Мой провайдер");
        assert_eq!(
            decode_profile_title(&format!("base64:{enc}")),
            "Мой провайдер"
        );
        assert_eq!(decode_profile_title("Plain Title"), "Plain Title");
    }

    #[tokio::test]
    async fn rejects_non_http_scheme() {
        let f = SubscriptionFetcher::default();
        assert!(f.fetch("file:///c:/windows/win.ini").await.is_err());
        assert!(f.fetch("ftp://x/y").await.is_err());
        assert!(f.fetch("not a url").await.is_err());
    }
}
