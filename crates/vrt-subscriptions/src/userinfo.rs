use serde::{Deserialize, Serialize};

/// Parsed `subscription-userinfo` header:
/// upload=0; download=1024; total=107374182400; expire=1735689600
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SubscriptionUserinfo {
    pub upload: Option<u64>,
    pub download: Option<u64>,
    pub total: Option<u64>,
    pub expire: Option<i64>,
}

impl SubscriptionUserinfo {
    pub fn parse(header: &str) -> Self {
        let mut u = Self::default();
        for part in header.split(';') {
            let Some((k, v)) = part.trim().split_once('=') else {
                continue;
            };
            let v = v.trim();
            match k.trim().to_lowercase().as_str() {
                "upload" => u.upload = v.parse().ok(),
                "download" => u.download = v.parse().ok(),
                "total" => u.total = v.parse().ok(),
                "expire" => u.expire = v.parse().ok(),
                _ => {}
            }
        }
        u
    }

    pub fn used_bytes(&self) -> Option<u64> {
        match (self.upload, self.download) {
            (Some(u), Some(d)) => Some(u + d),
            (Some(u), None) => Some(u),
            (None, Some(d)) => Some(d),
            _ => None,
        }
    }

    pub fn is_expired(&self, now_ts: i64) -> bool {
        self.expire.map(|e| e > 0 && e < now_ts).unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_header() {
        let u = SubscriptionUserinfo::parse(
            "upload=100; download=2048; total=107374182400; expire=1735689600",
        );
        assert_eq!(u.upload, Some(100));
        assert_eq!(u.download, Some(2048));
        assert_eq!(u.used_bytes(), Some(2148));
        assert_eq!(u.total, Some(107374182400));
        assert!(u.is_expired(1735689601));
        assert!(!u.is_expired(1735689599));
    }

    #[test]
    fn tolerate_garbage() {
        let u = SubscriptionUserinfo::parse("garbage; upload=abc; download=5");
        assert_eq!(u.upload, None);
        assert_eq!(u.download, Some(5));
    }

    #[test]
    fn zero_expire_means_no_expiry() {
        let u = SubscriptionUserinfo::parse("expire=0");
        assert!(!u.is_expired(i64::MAX));
    }
}
