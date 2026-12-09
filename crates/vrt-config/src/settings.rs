use serde::{Deserialize, Serialize};

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    En,
    Ru,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RoutingMode {
    Tun,
    #[default]
    SystemProxy,
    LocalSocks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SplitMode {
    /// Everything through VPN except selected applications.
    #[default]
    Exclude,
    /// Everything direct except selected applications.
    Include,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteAction {
    Direct,
    Tunnel,
    Block,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DomainRule {
    pub suffix: String,
    pub action: RouteAction,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DomainRouting {
    pub enabled: bool,
    pub geoip_ru: bool,
    pub geosite_ru: bool,
    pub exceptions: Vec<DomainRule>,
}

impl DomainRouting {
    pub const MAX_EXCEPTIONS: usize = 128;

    pub fn is_disabled(&self) -> bool {
        !self.enabled
    }
}

/// Normalize DNS labels only; a URL, IP address, wildcard or empty label is invalid.
pub fn normalize_domain_suffix(value: &str) -> Option<String> {
    let value = value.trim().strip_prefix('.').unwrap_or(value.trim());
    let value = idna::domain_to_ascii_strict(value.strip_suffix('.').unwrap_or(value)).ok()?;
    if value.is_empty()
        || value.parse::<std::net::IpAddr>().is_ok()
        || !value.split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == b'-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        })
        || !value
            .rsplit('.')
            .next()?
            .bytes()
            .any(|ch| ch.is_ascii_alphabetic())
    {
        return None;
    }
    Some(value.to_ascii_lowercase())
}

/// Application rule keyed by full executable path (case-insensitive on Windows).
/// Matching by bare image name is only allowed when explicitly opted in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SplitRule {
    pub path: String,
    pub action: RouteAction,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Match child processes whose parent chain contains this executable.
    #[serde(default)]
    pub include_children: bool,
    #[serde(default)]
    pub label: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DnsMode {
    #[default]
    System,
    Vpn,
    Doh,
}

impl DnsMode {
    /// Full TUN must send application DNS through the VPN. The system
    /// resolver is used only to bootstrap the VPN endpoint.
    pub fn for_full_tun(self) -> Self {
        match self {
            Self::System => Self::Vpn,
            mode => mode,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub schema_version: u32,
    pub language: Language,
    pub theme: String,
    /// Stable profile identity selected in the interactive client.
    pub active_profile: Option<String>,
    /// Provider group ids explicitly collapsed by the user.
    pub collapsed_groups: Vec<String>,
    /// Terminal country-flag presentation: image or iso.
    #[serde(default = "default_flag_style")]
    pub flag_style: String,
    pub animations: bool,
    pub reduced_colors: bool,
    pub routing_mode: RoutingMode,
    pub split_mode: SplitMode,
    pub split_rules: Vec<SplitRule>,
    pub domain_routing: DomainRouting,
    pub kill_switch: bool,
    pub dns_mode: DnsMode,
    pub doh_server: String,
    pub local_socks_port: u16,
    pub local_http_port: u16,
    pub tun_mtu: u32,
    /// Optional destination IPs for scoped Wintun routing.
    pub tun_route_targets: Vec<std::net::IpAddr>,
    pub ipv6: bool,
    /// Subscription "Авто" selector nodes pick the fastest reachable server.
    #[serde(default = "default_true")]
    pub auto_server_select: bool,
    /// Send connected local subnets directly instead of through the VPN.
    #[serde(default)]
    pub bypass_local_network: bool,
    pub auto_reconnect: bool,
    pub subscription_update_interval_min: u32,
    pub latency_test_concurrency: usize,
    pub latency_test_url: String,
    /// Per-request limit for the through-proxy HTTP/HTTPS check.
    #[serde(default = "default_probe_timeout_ms")]
    pub proxy_probe_timeout_ms: u64,
    /// Cached latency results older than this are not trusted for display.
    #[serde(default = "default_probe_cache_ttl")]
    pub probe_cache_ttl_secs: u64,
    /// Measure real HTTP/HTTPS latency through an isolated local core proxy
    /// instead of reporting only the TCP connect time.
    #[serde(default = "default_true")]
    pub proxy_latency_check: bool,
    /// Include a UDP round trip relayed by the same isolated proxy.
    #[serde(default = "default_true")]
    pub udp_latency_check: bool,
    /// Keep the VRT icon in the Windows notification area.
    #[serde(default = "default_true")]
    pub tray_enabled: bool,
    /// Minimize hides the terminal window into the tray instead of the taskbar.
    #[serde(default = "default_true")]
    pub tray_minimize_to_tray: bool,
    /// The client's own quit action hides into the tray instead of exiting.
    #[serde(default)]
    pub tray_close_to_tray: bool,
    pub preferred_core: Option<String>,
    pub core_paths: CorePaths,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CorePaths {
    pub sing_box: Option<String>,
    pub xray: Option<String>,
}

fn default_flag_style() -> String {
    "image".into()
}

/// Per-request ceiling for the through-proxy latency check, ms.
pub const PROBE_TIMEOUT_MIN_MS: u64 = 1_000;
pub const PROBE_TIMEOUT_MAX_MS: u64 = 30_000;
pub fn default_probe_timeout_ms() -> u64 {
    5_000
}

/// How long a cached latency result stays trustworthy for display and ranking.
pub const PROBE_CACHE_MIN_TTL_SECS: u64 = 30;
pub const PROBE_CACHE_MAX_TTL_SECS: u64 = 86_400;
pub fn default_probe_cache_ttl() -> u64 {
    900
}

pub const PROBE_CONCURRENCY_MIN: usize = 1;
pub const PROBE_CONCURRENCY_MAX: usize = 16;

/// Shared by every editor surface so an out-of-range value never reaches storage.
pub fn probe_timeout_valid(value: u64) -> bool {
    (PROBE_TIMEOUT_MIN_MS..=PROBE_TIMEOUT_MAX_MS).contains(&value)
}

pub fn probe_cache_ttl_valid(value: u64) -> bool {
    (PROBE_CACHE_MIN_TTL_SECS..=PROBE_CACHE_MAX_TTL_SECS).contains(&value)
}

pub fn probe_concurrency_valid(value: usize) -> bool {
    (PROBE_CONCURRENCY_MIN..=PROBE_CONCURRENCY_MAX).contains(&value)
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            language: Language::En,
            theme: "default".into(),
            active_profile: None,
            collapsed_groups: Vec::new(),
            flag_style: default_flag_style(),
            animations: true,
            reduced_colors: false,
            routing_mode: RoutingMode::default(),
            split_mode: SplitMode::default(),
            split_rules: Vec::new(),
            domain_routing: DomainRouting::default(),
            kill_switch: false,
            dns_mode: DnsMode::default(),
            doh_server: "https://1.1.1.1/dns-query".into(),
            local_socks_port: 2080,
            local_http_port: 2081,
            tun_mtu: 9000,
            tun_route_targets: Vec::new(),
            ipv6: true,
            auto_server_select: true,
            bypass_local_network: false,
            auto_reconnect: true,
            subscription_update_interval_min: 60,
            latency_test_concurrency: 8,
            latency_test_url: "https://www.gstatic.com/generate_204".into(),
            proxy_probe_timeout_ms: default_probe_timeout_ms(),
            probe_cache_ttl_secs: default_probe_cache_ttl(),
            proxy_latency_check: true,
            udp_latency_check: true,
            tray_enabled: true,
            tray_minimize_to_tray: true,
            tray_close_to_tray: false,
            preferred_core: None,
            core_paths: CorePaths::default(),
        }
    }
}

impl AppSettings {
    /// Migrate older schema versions forward. Unknown newer versions are rejected.
    pub fn migrate(mut self) -> Result<Self, MigrationError> {
        if self.schema_version > SCHEMA_VERSION {
            return Err(MigrationError::TooNew(self.schema_version));
        }
        // v0 -> v1: initial schema, nothing to transform yet.
        self.schema_version = SCHEMA_VERSION;
        Ok(self)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum MigrationError {
    #[error("config schema version {0} is newer than supported")]
    TooNew(u32),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_roundtrip() {
        let s = AppSettings::default();
        let json = serde_json::to_string(&s).unwrap();
        let back: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.schema_version, SCHEMA_VERSION);
        assert_eq!(back.theme, "default");
    }

    #[test]
    fn missing_fields_use_defaults() {
        let s: AppSettings = serde_json::from_str(r#"{"theme":"phosphor"}"#).unwrap();
        assert_eq!(s.theme, "phosphor");
        assert_eq!(s.local_socks_port, 2080);
        assert_eq!(s.domain_routing, DomainRouting::default());
        assert!(!s.bypass_local_network);
        // Selectors are explicit panel names; the feature ships enabled.
        assert!(s.auto_server_select);
    }

    #[test]
    fn probe_and_tray_defaults_are_conservative() {
        let s = AppSettings::default();
        assert_eq!(s.proxy_probe_timeout_ms, 5_000);
        assert!(probe_timeout_valid(s.proxy_probe_timeout_ms));
        assert_eq!(s.probe_cache_ttl_secs, 900);
        assert!(probe_cache_ttl_valid(s.probe_cache_ttl_secs));
        assert!(probe_concurrency_valid(s.latency_test_concurrency));
        assert_eq!(s.latency_test_url, "https://www.gstatic.com/generate_204");
        assert!(s.proxy_latency_check && s.udp_latency_check);
        assert!(s.tray_enabled && s.tray_minimize_to_tray);
        // Closing the window must not hide a session the user did not opt into.
        assert!(!s.tray_close_to_tray);
        let json = serde_json::to_string(&s).unwrap();
        let back: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.latency_test_url, s.latency_test_url);
        assert_eq!(back.probe_cache_ttl_secs, s.probe_cache_ttl_secs);
    }

    #[test]
    fn probe_bounds_reject_out_of_range_values() {
        assert!(!probe_timeout_valid(999));
        assert!(!probe_timeout_valid(PROBE_TIMEOUT_MAX_MS + 1));
        assert!(!probe_cache_ttl_valid(29));
        assert!(!probe_cache_ttl_valid(PROBE_CACHE_MAX_TTL_SECS + 1));
        assert!(!probe_concurrency_valid(0));
        assert!(!probe_concurrency_valid(PROBE_CONCURRENCY_MAX + 1));
    }

    #[test]
    fn domain_suffixes_accept_dns_names_and_idna_only() {
        for (raw, expected) in [
            (" .РФ. ", "xn--p1ai"),
            ("Example.RU", "example.ru"),
            (".su", "su"),
        ] {
            assert_eq!(normalize_domain_suffix(raw).as_deref(), Some(expected));
        }
        for raw in [
            "",
            ".",
            "..ru",
            "https://example.ru",
            "example.ru:443",
            "*.ru",
            "1.1.1.1",
            "ru/../su",
            "-foo.ru",
            "foo..ru",
        ] {
            assert!(normalize_domain_suffix(raw).is_none(), "{raw}");
        }
    }

    #[test]
    fn rejects_newer_schema() {
        let s = AppSettings {
            schema_version: SCHEMA_VERSION + 1,
            ..Default::default()
        };
        assert!(s.migrate().is_err());
    }

    #[test]
    fn migrates_old_schema() {
        let s: AppSettings = serde_json::from_str(r#"{"schema_version":0}"#).unwrap();
        let m = s.migrate().unwrap();
        assert_eq!(m.schema_version, SCHEMA_VERSION);
    }
}
