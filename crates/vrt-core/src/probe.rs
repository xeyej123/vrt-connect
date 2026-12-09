//! Real through-proxy latency measurement.
//!
//! A check starts one isolated core process whose only inbounds are loopback
//! SOCKS listeners - one per profile, each pinned to that profile's own
//! outbound. No system route, no system proxy and no TUN adapter is touched, so
//! a check can run while a VPN session is already connected.
//!
//! Every number is measured: the TCP connect time to the server, the HTTP/HTTPS
//! request time through the proxy, and a UDP round trip relayed by the same
//! proxy. A profile that does not answer is recorded as `timeout` or
//! `unavailable`; nothing here substitutes a synthetic value.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use url::Url;

use vrt_config::{AppSettings, RoutingMode, Storage};
use vrt_protocols::{ProtocolParams, ServerProfile};

use crate::backend::{CoreKind, CoreManager, select_core};
use crate::config_gen::{GenError, singbox_outbound, xray_outbound};
use crate::process::CoreProcess;

/// Profiles handled by one core process. Each profile adds an inbound and an
/// outbound, so a batch stays small enough to start and validate quickly.
pub const MAX_BATCH: usize = 12;
/// Requests per profile. A failed first request is retried once; the fastest
/// real success is the reported value.
pub const PROBE_ATTEMPTS: usize = 2;
/// How long the core is given to start listening on its loopback ports.
pub const LISTEN_WAIT: Duration = Duration::from_secs(6);
/// Cache format version stored with the other runtime state.
pub const CACHE_VERSION: u32 = 1;
pub const MAX_CACHE_ENTRIES: usize = 512;
/// Stale entries are dropped from the file at this age even when the user's
/// display lifetime is shorter.
pub const CACHE_RETENTION: Duration = Duration::from_secs(7 * 24 * 3_600);

pub const ERROR_TIMEOUT: &str = "timeout";
pub const ERROR_UNAVAILABLE: &str = "unavailable";
pub const ERROR_NO_CORE: &str = "no-core";
pub const ERROR_BAD_URL: &str = "invalid-url";
/// Connections refuse profiles with disabled certificate verification, so a
/// check must not run them either.
pub const ERROR_INSECURE: &str = "insecure";

/// Target of the UDP round trip. A resolver must answer a plain A query for the
/// checked hostname; no VRT data and no credentials are sent.
const UDP_RESOLVER: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)), 53);
/// Bootstrap resolver for profile server hostnames. HTTPS is used because an
/// active VRT tunnel blocks direct UDP port 53 outside the tunnel.
const DNS_RESOLVER: &str = "1.1.1.1";
const DNS_RESOLVER_PATH: &str = "/dns-query";
const LOOPBACK: Ipv4Addr = Ipv4Addr::LOCALHOST;
const DEFAULT_PROBE_URL: &str = "https://www.gstatic.com/generate_204";
static DNS_SEQUENCE: AtomicU16 = AtomicU16::new(0);

/// Measured latency of one profile. `None` means the value was not measured.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeResult {
    /// Unix seconds of the most recent attempt, successful or not.
    pub at: u64,
    /// Unix seconds of the last successful measurement of each column. A failed
    /// recheck must not make an older number look fresh again.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tcp_at: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub proxy_at: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub udp_at: u64,
    /// TCP connect time to the profile server, ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tcp_ms: Option<u64>,
    /// HTTP/HTTPS request time through the isolated proxy, ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_ms: Option<u64>,
    /// UDP round trip relayed by the isolated proxy, ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub udp_ms: Option<u64>,
    /// HTTP status of the successful request, when there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    /// Stable failure tag: never profile data, never a credential.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl ProbeResult {
    /// Unix seconds, exposed so the UI can render result ages.
    pub fn now() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|since| since.as_secs())
            .unwrap_or_default()
    }

    /// Ranking value used by Auto Server Select: proxy latency only.
    pub fn rank_ms(&self) -> Option<u64> {
        self.proxy_ms
    }

    pub fn is_timeout(&self) -> bool {
        self.error.as_deref() == Some(ERROR_TIMEOUT)
    }

    /// A named failure that is not a plain timeout.
    pub fn is_unavailable(&self) -> bool {
        self.error
            .as_deref()
            .is_some_and(|error| error != ERROR_TIMEOUT)
    }

    pub fn age(&self) -> Duration {
        Duration::from_secs(Self::now().saturating_sub(self.at))
    }

    /// Age of one column; `None` when that column was never measured.
    pub fn column_age(&self, at: u64) -> Option<Duration> {
        (at != 0).then(|| Duration::from_secs(Self::now().saturating_sub(at)))
    }

    pub fn proxy_age(&self) -> Option<Duration> {
        self.proxy_ms.and_then(|_| self.column_age(self.proxy_at))
    }

    pub fn fresh(&self, ttl: Duration) -> bool {
        self.at != 0 && self.age() <= ttl
    }

    /// The proxy column is usable for display and ranking only while its own
    /// measurement is inside the lifetime.
    pub fn proxy_fresh(&self, ttl: Duration) -> bool {
        self.proxy_ms.is_some() && self.proxy_at != 0 && self.age_of(self.proxy_at) <= ttl
    }

    pub fn tcp_fresh(&self, ttl: Duration) -> bool {
        self.tcp_ms.is_some() && self.tcp_at != 0 && self.age_of(self.tcp_at) <= ttl
    }

    fn age_of(&self, at: u64) -> Duration {
        Duration::from_secs(Self::now().saturating_sub(at))
    }

    /// Copy the values that `update` actually measured, keeping each column's
    /// own age. A newer attempt replaces the failure tag.
    fn merge(&mut self, update: &ProbeResult) {
        let newer_attempt = update.at >= self.at;
        self.at = self.at.max(update.at);
        if update.tcp_ms.is_some() && update.tcp_at >= self.tcp_at {
            self.tcp_ms = update.tcp_ms;
            self.tcp_at = update.tcp_at;
        }
        if update.proxy_ms.is_some() && update.proxy_at >= self.proxy_at {
            self.proxy_ms = update.proxy_ms;
            self.proxy_at = update.proxy_at;
            self.status = update.status;
        }
        if update.udp_ms.is_some() && update.udp_at >= self.udp_at {
            self.udp_ms = update.udp_ms;
            self.udp_at = update.udp_at;
        }
        if newer_attempt {
            self.error = update.error.clone();
        }
    }

    /// Mark the columns this result carries with the current time.
    pub fn stamped(mut self) -> Self {
        let now = Self::now();
        self.at = now;
        if self.tcp_ms.is_some() {
            self.tcp_at = now;
        }
        if self.proxy_ms.is_some() {
            self.proxy_at = now;
        }
        if self.udp_ms.is_some() {
            self.udp_at = now;
        }
        self
    }
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

/// Probe knobs taken from the persisted settings.
#[derive(Debug, Clone)]
pub struct ProbeConfig {
    pub url: String,
    pub timeout: Duration,
    pub concurrency: usize,
    pub proxy: bool,
    pub udp: bool,
    pub udp_resolver: SocketAddr,
    /// Resolver for profile server hostnames.
    pub dns: DnsSpec,
    /// Bind the core's own connections to the physical uplink. Always on in
    /// production: an active system-wide tunnel would otherwise capture the
    /// probe's own server connections and measure a tunnel inside a tunnel.
    /// Tests that resolve through a loopback resolver turn it off, because a
    /// socket bound to a NIC cannot reach 127.0.0.1.
    pub bind_uplink: bool,
    pub cache_ttl: Duration,
    pub preferred_core: Option<String>,
}

impl ProbeConfig {
    pub fn from_settings(settings: &AppSettings) -> Self {
        let trimmed = settings.latency_test_url.trim();
        let url = if probe_url_ok(trimmed) {
            trimmed.to_owned()
        } else {
            DEFAULT_PROBE_URL.to_owned()
        };
        let timeout = if vrt_config::probe_timeout_valid(settings.proxy_probe_timeout_ms) {
            settings.proxy_probe_timeout_ms
        } else {
            vrt_config::default_probe_timeout_ms()
        };
        let cache_ttl = if vrt_config::probe_cache_ttl_valid(settings.probe_cache_ttl_secs) {
            settings.probe_cache_ttl_secs
        } else {
            vrt_config::default_probe_cache_ttl()
        };
        Self {
            url,
            timeout: Duration::from_millis(timeout),
            concurrency: settings.latency_test_concurrency.clamp(
                vrt_config::PROBE_CONCURRENCY_MIN,
                vrt_config::PROBE_CONCURRENCY_MAX,
            ),
            proxy: settings.proxy_latency_check,
            udp: settings.udp_latency_check,
            udp_resolver: UDP_RESOLVER,
            dns: DnsSpec::default(),
            bind_uplink: true,
            cache_ttl: Duration::from_secs(cache_ttl),
            preferred_core: settings.preferred_core.clone(),
        }
    }

    /// True when the stored URL was unusable and the built-in target is used.
    pub fn fell_back_to_default(&self, settings: &AppSettings) -> bool {
        self.url == DEFAULT_PROBE_URL && settings.latency_test_url.trim() != DEFAULT_PROBE_URL
    }
}

/// Only an absolute http(s) URL with a host is allowed to be probed.
pub fn probe_url_ok(value: &str) -> bool {
    Url::parse(value).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some_and(|host| !host.is_empty())
    })
}

/// Progress messages emitted while a check pass runs.
#[derive(Debug, Clone)]
pub enum ProbeUpdate {
    /// One profile finished; the UI updates its row immediately.
    Measured(String, ProbeResult),
    /// Batches finished so far and how many profiles were queued.
    Progress { done: usize, total: usize },
}

/// Outcome of one check pass over a set of profiles.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub results: HashMap<String, ProbeResult>,
    /// Profiles whose proxy latency was attempted through a core.
    pub proxy_attempted: usize,
    /// Profiles whose proxy latency was answered.
    pub proxy_measured: usize,
    /// Why proxy latency could not be measured, when it could not.
    pub unavailable: Option<String>,
    /// Core used for the proxy pass, when one ran.
    pub core: Option<CoreKind>,
}

impl Report {
    pub fn proxy_usable(&self) -> bool {
        self.proxy_measured > 0
    }

    pub fn record(&mut self, key: String, result: ProbeResult) {
        self.results
            .entry(key)
            .and_modify(|existing| existing.merge(&result))
            .or_insert(result);
    }
}

/// Stable status label for CLI and JSON output. Every value describes a real
/// outcome; nothing here is a placeholder.
pub fn state_name(result: Option<&ProbeResult>) -> &'static str {
    let Some(result) = result else {
        return "pending";
    };
    if result.proxy_ms.is_some() {
        return "ok";
    }
    match result.error.as_deref() {
        Some(ERROR_TIMEOUT) => "timeout",
        Some(ERROR_NO_CORE) => "no-core",
        Some(ERROR_INSECURE) => "insecure",
        Some(ERROR_BAD_URL) => "invalid-url",
        Some(_) => "unavailable",
        None if result.tcp_ms.is_some() => "tcp-only",
        None => "pending",
    }
}

/// Runs latency checks with the same core-selection rules as connections.
pub struct Prober {
    pub singbox: Option<PathBuf>,
    pub xray: Option<PathBuf>,
    pub config: ProbeConfig,
}

impl Prober {
    pub fn new(singbox: Option<PathBuf>, xray: Option<PathBuf>, config: ProbeConfig) -> Self {
        Self {
            singbox,
            xray,
            config,
        }
    }

    pub fn from_manager(manager: &CoreManager, settings: &AppSettings) -> Self {
        Self::new(
            manager.singbox_exe.clone(),
            manager.xray_exe.clone(),
            ProbeConfig::from_settings(settings),
        )
    }

    /// Same core lookup, explicit probe settings (used by the CLI and tests).
    pub fn from_config(manager: &CoreManager, config: ProbeConfig) -> Self {
        Self::new(
            manager.singbox_exe.clone(),
            manager.xray_exe.clone(),
            config,
        )
    }

    pub fn core_for(&self, profile: &ServerProfile) -> CoreKind {
        select_core(
            profile,
            RoutingMode::LocalSocks,
            self.config.preferred_core.as_deref(),
        )
        .unwrap_or(CoreKind::SingBox)
    }

    fn exe(&self, kind: CoreKind) -> Option<&Path> {
        match kind {
            CoreKind::SingBox => self.singbox.as_deref(),
            CoreKind::Xray => self.xray.as_deref(),
        }
    }

    /// Check every profile: TCP always, proxy and UDP when enabled and a core
    /// is installed. Profiles are grouped by the core that would carry them.
    pub async fn run(&self, profiles: &[ServerProfile]) -> Report {
        self.run_with_sink(profiles, None).await
    }

    /// Same pass, publishing each finished profile to `sink` as it completes.
    pub async fn run_with_sink(
        &self,
        profiles: &[ServerProfile],
        sink: Option<&tokio::sync::mpsc::UnboundedSender<ProbeUpdate>>,
    ) -> Report {
        let publish = |update: ProbeUpdate| {
            if let Some(sink) = sink {
                let _ = sink.send(update);
            }
        };
        let targets: Vec<&ServerProfile> = profiles
            .iter()
            .filter(|profile| !profile.address.is_empty() && profile.port != 0)
            .collect();
        let mut report = Report::default();
        if targets.is_empty() {
            report.unavailable = Some(ERROR_UNAVAILABLE.to_owned());
            return report;
        }
        // The connection path rejects these profiles; so does the check path.
        let (usable, insecure): (Vec<&ServerProfile>, Vec<&ServerProfile>) = targets
            .into_iter()
            .partition(|profile| !profile.tls.insecure);
        for profile in &insecure {
            let result = ProbeResult {
                at: ProbeResult::now(),
                error: Some(ERROR_INSECURE.to_owned()),
                ..Default::default()
            };
            publish(ProbeUpdate::Measured(profile.dedup_key(), result.clone()));
            report.record(profile.dedup_key(), result);
        }
        let targets = usable;
        if targets.is_empty() {
            report.unavailable = Some(ERROR_INSECURE.to_owned());
            return report;
        }

        for (key, result) in self.tcp_pass(&targets).await {
            publish(ProbeUpdate::Measured(key.clone(), result.clone()));
            report.record(key, result);
        }
        publish(ProbeUpdate::Progress {
            done: 0,
            total: targets.len(),
        });

        if self.config.proxy {
            let mut groups: HashMap<CoreKind, Vec<&ServerProfile>> = HashMap::new();
            for profile in &targets {
                groups
                    .entry(self.core_for(profile))
                    .or_default()
                    .push(profile);
            }
            let mut finished = 0usize;
            for kind in [CoreKind::SingBox, CoreKind::Xray] {
                let Some(group) = groups.remove(&kind) else {
                    continue;
                };
                if self.exe(kind).is_none() {
                    report.unavailable = Some(ERROR_NO_CORE.to_owned());
                    for profile in group {
                        let result = ProbeResult {
                            at: ProbeResult::now(),
                            error: Some(ERROR_NO_CORE.to_owned()),
                            ..Default::default()
                        };
                        publish(ProbeUpdate::Measured(profile.dedup_key(), result.clone()));
                        report.record(profile.dedup_key(), result);
                    }
                    continue;
                }
                report.core = Some(kind);
                for chunk in group.chunks(MAX_BATCH) {
                    let entries = match reserve_batch(chunk) {
                        Ok(entries) => entries,
                        Err(_) => {
                            report.unavailable = Some(ERROR_UNAVAILABLE.to_owned());
                            for profile in chunk {
                                let result = ProbeResult {
                                    at: ProbeResult::now(),
                                    error: Some(ERROR_UNAVAILABLE.to_owned()),
                                    ..Default::default()
                                };
                                publish(ProbeUpdate::Measured(profile.dedup_key(), result.clone()));
                                report.record(profile.dedup_key(), result);
                            }
                            continue;
                        }
                    };
                    report.proxy_attempted += entries.len();
                    for (key, result) in self.run_batch(kind, &entries).await {
                        report.proxy_measured += usize::from(result.proxy_ms.is_some());
                        publish(ProbeUpdate::Measured(key.clone(), result.clone()));
                        report.record(key, result);
                    }
                    finished += entries.len();
                    publish(ProbeUpdate::Progress {
                        done: finished,
                        total: targets.len(),
                    });
                }
            }
        } else {
            report.unavailable = Some(ERROR_UNAVAILABLE.to_owned());
        }
        report
    }

    /// TCP connect time to each profile server. This is reported separately
    /// from proxy latency and is never used as a stand-in for it.
    async fn tcp_pass(&self, targets: &[&ServerProfile]) -> Vec<(String, ProbeResult)> {
        let mut out = Vec::with_capacity(targets.len());
        for chunk in targets.chunks(self.config.concurrency.max(1)) {
            let mut set = tokio::task::JoinSet::new();
            for profile in chunk {
                let key = profile.dedup_key();
                let host = profile.address.clone();
                let port = profile.port;
                let timeout = self.config.timeout;
                set.spawn(async move {
                    let state = crate::latency::probe_tcp_state(&host, port, timeout).await;
                    let error = match state {
                        crate::latency::TcpProbe::Connected(_) => None,
                        crate::latency::TcpProbe::Refused => Some(ERROR_UNAVAILABLE.to_owned()),
                        crate::latency::TcpProbe::TimedOut => Some(ERROR_TIMEOUT.to_owned()),
                    };
                    (
                        key,
                        ProbeResult {
                            tcp_ms: match state {
                                crate::latency::TcpProbe::Connected(elapsed) => {
                                    Some(elapsed.as_millis() as u64)
                                }
                                _ => None,
                            },
                            error,
                            ..Default::default()
                        }
                        .stamped(),
                    )
                });
            }
            while let Some(joined) = set.join_next().await {
                if let Ok(entry) = joined {
                    out.push(entry);
                }
            }
        }
        out
    }

    /// Start one core for a batch, measure every profile through its loopback
    /// inbound, then stop the core. Failures stay per profile.
    async fn run_batch(
        &self,
        kind: CoreKind,
        entries: &[(&ServerProfile, u16)],
    ) -> Vec<(String, ProbeResult)> {
        let failed = |error: &str| {
            entries
                .iter()
                .map(|(profile, _)| {
                    (
                        profile.dedup_key(),
                        ProbeResult {
                            at: ProbeResult::now(),
                            error: Some(error.to_owned()),
                            ..Default::default()
                        },
                    )
                })
                .collect()
        };
        let Some(exe) = self.exe(kind) else {
            return failed(ERROR_NO_CORE);
        };
        let config = match kind {
            CoreKind::SingBox => {
                probe_singbox_config(entries, &self.config.dns, self.config.bind_uplink)
            }
            CoreKind::Xray => probe_xray_config(entries, &self.config.dns),
        };
        let body = match config.and_then(|config| {
            serde_json::to_vec(&config).map_err(|error| GenError::InvalidProfile(error.to_string()))
        }) {
            Ok(body) => body,
            Err(_) => return failed(ERROR_UNAVAILABLE),
        };
        let workdir = exe.parent().unwrap_or(Path::new("."));
        let mut process = match CoreProcess::spawn_with_config(
            exe,
            &["run", "-c", kind.config_stdin()],
            workdir,
            &body,
        )
        .await
        {
            Ok(process) => process,
            Err(_) => return failed(ERROR_UNAVAILABLE),
        };
        let results = if wait_listeners(entries).await {
            self.measure_all(entries).await
        } else {
            // Either the core refused to listen or it died while binding ports.
            // Both are reported as unavailable, never as an infinite latency.
            failed(ERROR_UNAVAILABLE)
        };
        if let Err(error) = process.stop().await {
            tracing::debug!(error = %error, "probe core did not stop cleanly");
        }
        results
    }

    async fn measure_all(&self, entries: &[(&ServerProfile, u16)]) -> Vec<(String, ProbeResult)> {
        let url = match Url::parse(&self.config.url) {
            Ok(url)
                if matches!(url.scheme(), "http" | "https")
                    && url.host_str().is_some_and(|host| !host.is_empty()) =>
            {
                url
            }
            _ => return failed_entries(entries, ERROR_BAD_URL),
        };
        let semaphore = Arc::new(tokio::sync::Semaphore::new(self.config.concurrency.max(1)));
        let mut set = tokio::task::JoinSet::new();
        for (profile, port) in entries {
            let key = profile.dedup_key();
            let profile = (*profile).clone();
            let timeout = self.config.timeout;
            let permits = Arc::clone(&semaphore);
            let url = url.clone();
            let port = *port;
            let udp = self.config.udp;
            let resolver = self.config.udp_resolver;
            set.spawn(async move {
                let _permit = permits.acquire().await.ok();
                let (proxy_ms, status, error) = http_probe(port, &url, timeout).await;
                let udp_ms = if udp && proxy_ms.is_some() {
                    udp_probe(port, &url, &profile, resolver, timeout).await
                } else {
                    None
                };
                (
                    key,
                    ProbeResult {
                        proxy_ms,
                        udp_ms,
                        status,
                        error,
                        ..Default::default()
                    }
                    .stamped(),
                )
            });
        }
        let mut out = Vec::with_capacity(entries.len());
        while let Some(joined) = set.join_next().await {
            if let Ok(entry) = joined {
                out.push(entry);
            }
        }
        out
    }
}

fn failed_entries(entries: &[(&ServerProfile, u16)], error: &str) -> Vec<(String, ProbeResult)> {
    entries
        .iter()
        .map(|(profile, _)| {
            (
                profile.dedup_key(),
                ProbeResult {
                    at: ProbeResult::now(),
                    error: Some(error.to_owned()),
                    ..Default::default()
                },
            )
        })
        .collect()
}

/// Reserve loopback ports by binding and releasing them together, which keeps
/// the window where another process could claim one of them very small.
fn reserve_batch<'a>(entries: &[&'a ServerProfile]) -> io::Result<Vec<(&'a ServerProfile, u16)>> {
    let ports = reserve_ports(entries.len())?;
    Ok(entries
        .iter()
        .zip(ports)
        .map(|(p, port)| (*p, port))
        .collect())
}

fn reserve_ports(count: usize) -> io::Result<Vec<u16>> {
    let mut listeners = Vec::with_capacity(count);
    for _ in 0..count {
        listeners.push(std::net::TcpListener::bind(SocketAddr::from((
            LOOPBACK, 0,
        )))?);
    }
    let mut ports = Vec::with_capacity(count);
    for listener in &listeners {
        ports.push(listener.local_addr()?.port());
    }
    drop(listeners);
    let mut sorted = ports.clone();
    sorted.sort_unstable();
    if sorted.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(io::Error::other("duplicate probe port"));
    }
    Ok(ports)
}

/// Loopback connect is answered by the kernel immediately, so a short timeout
/// per attempt is enough to find out whether the core is listening yet.
async fn wait_listeners(entries: &[(&ServerProfile, u16)]) -> bool {
    let deadline = Instant::now() + LISTEN_WAIT;
    loop {
        let mut pending = 0usize;
        for (_, port) in entries {
            let addr = SocketAddr::from((LOOPBACK, *port));
            let connected =
                tokio::time::timeout(Duration::from_millis(500), TcpStream::connect(addr))
                    .await
                    .is_ok_and(|result| result.is_ok());
            pending += usize::from(!connected);
        }
        if pending == 0 {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// HTTP/HTTPS request through the profile's loopback proxy. Reports the fastest
/// real success, the last status code and a failure tag.
async fn http_probe(
    port: u16,
    url: &Url,
    timeout: Duration,
) -> (Option<u64>, Option<u16>, Option<String>) {
    let proxy = format!("socks5h://127.0.0.1:{port}");
    let Ok(proxy) = reqwest::Proxy::all(&proxy) else {
        return (None, None, Some(ERROR_UNAVAILABLE.to_owned()));
    };
    let Ok(client) = reqwest::Client::builder()
        .proxy(proxy)
        .timeout(timeout)
        .connect_timeout(timeout)
        .pool_max_idle_per_host(0)
        .user_agent("vrt-connect-probe")
        .build()
    else {
        return (None, None, Some(ERROR_UNAVAILABLE.to_owned()));
    };
    let mut best: Option<u64> = None;
    let mut last_status = None;
    let mut last_error = Some(ERROR_UNAVAILABLE.to_owned());
    for attempt in 0..PROBE_ATTEMPTS {
        let started = Instant::now();
        match client.get(url.clone()).send().await {
            Ok(response) => {
                last_status = Some(response.status().as_u16());
                // Reading the body bounds the measurement to a completed
                // exchange; the built-in target has no body at all.
                if tokio::time::timeout(timeout, response.bytes())
                    .await
                    .is_err()
                {
                    last_error = Some(ERROR_TIMEOUT.to_owned());
                    best = None;
                    continue;
                }
                let elapsed = started.elapsed().as_millis() as u64;
                best = Some(best.map_or(elapsed, |current| current.min(elapsed)));
                last_error = None;
                break;
            }
            Err(error) => {
                last_error = Some(if error.is_timeout() {
                    ERROR_TIMEOUT.to_owned()
                } else {
                    ERROR_UNAVAILABLE.to_owned()
                });
                if attempt + 1 == PROBE_ATTEMPTS {
                    best = None;
                }
            }
        }
    }
    (
        best,
        last_status,
        if best.is_some() { None } else { last_error },
    )
}

/// UDP round trip relayed by the same proxy: a plain DNS A query for the
/// checked host through a SOCKS5 UDP ASSOCIATE. `None` when the path is silent.
async fn udp_probe(
    port: u16,
    url: &Url,
    profile: &ServerProfile,
    resolver: SocketAddr,
    timeout: Duration,
) -> Option<u64> {
    let name = dns_query_name(url, profile)?;
    let proxy = SocketAddr::from((LOOPBACK, port));
    let mut stream = TcpStream::connect(proxy).await.ok()?;
    if stream
        .write_all(&[0x05, 0x01, 0x00, 0x05, 0x03, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
        .await
        .is_err()
    {
        return None;
    }
    let mut greeting = [0u8; 2];
    if stream.read_exact(&mut greeting).await.is_err() || greeting != [0x05, 0x00] {
        return None;
    }
    let mut head = [0u8; 4];
    if stream.read_exact(&mut head).await.is_err() || head[..2] != [0x05, 0x00] {
        return None;
    }
    // Datagram frames go to the bound address from the UDP ASSOCIATE reply.
    let (bound_ip, bound_port) = match head[3] {
        0x01 => {
            let mut bound = [0u8; 6];
            stream.read_exact(&mut bound).await.ok()?;
            (
                IpAddr::from([bound[0], bound[1], bound[2], bound[3]]),
                u16::from_be_bytes([bound[4], bound[5]]),
            )
        }
        0x03 => {
            let mut length = [0u8; 1];
            stream.read_exact(&mut length).await.ok()?;
            let mut skip = vec![0u8; usize::from(length[0]) + 2];
            stream.read_exact(&mut skip).await.ok()?;
            // A domain bound address would need resolving; the relay shares the
            // proxy host, so the proxy address is used instead.
            (IpAddr::from(LOOPBACK), 0)
        }
        0x04 => {
            let mut bound = [0u8; 18];
            stream.read_exact(&mut bound).await.ok()?;
            let mut octets = [0u8; 16];
            octets.copy_from_slice(&bound[..16]);
            (
                IpAddr::from(octets),
                u16::from_be_bytes([bound[16], bound[17]]),
            )
        }
        _ => return None,
    };
    let relay = SocketAddr::new(
        if bound_ip.is_unspecified() {
            IpAddr::from(LOOPBACK)
        } else {
            bound_ip
        },
        if bound_port == 0 { port } else { bound_port },
    );
    let query = dns_query(&name)?;
    let socket = UdpSocket::bind(SocketAddr::from((LOOPBACK, 0)))
        .await
        .ok()?;
    let mut frame = Vec::with_capacity(22 + query.len());
    frame.extend_from_slice(&[0, 0, 0, 0x01]);
    match resolver.ip() {
        IpAddr::V4(ip) => frame.extend_from_slice(&ip.octets()),
        IpAddr::V6(ip) => frame.extend_from_slice(&ip.octets()),
    }
    frame.extend_from_slice(&resolver.port().to_be_bytes());
    frame.extend_from_slice(&query);
    let started = Instant::now();
    if socket.send_to(&frame, relay).await.is_err() {
        return None;
    }
    let mut buffer = vec![0u8; 512];
    for _ in 0..2 {
        let Ok(Ok(size)) = tokio::time::timeout(timeout, socket.recv(&mut buffer)).await else {
            return None;
        };
        let payload = socks_udp_payload(&buffer[..size])?;
        if dns_response_matches(payload, &query) {
            return Some(started.elapsed().as_millis() as u64);
        }
    }
    None
}

/// Strip the SOCKS5 UDP framing: RSV, FRAG, ATYP, ADDR, PORT.
fn socks_udp_payload(packet: &[u8]) -> Option<&[u8]> {
    if packet.len() < 8 || packet[..3] != [0, 0, 0] {
        return None;
    }
    let header = match packet[3] {
        0x01 => 10usize,
        0x03 => 5usize
            .checked_add(usize::from(*packet.get(4)?))?
            .checked_add(2)?,
        0x04 => 22usize,
        _ => return None,
    };
    packet.get(header..)
}

/// Accept the answer only for the query this probe sent, and only when the
/// server bit is set.
fn dns_response_matches(payload: &[u8], query: &[u8]) -> bool {
    payload.len() >= 12 && query.len() >= 2 && payload[..2] == query[..2] && payload[2] & 0x80 != 0
}

/// The UDP probe asks the resolver about the checked host, falling back to the
/// profile's own server name when the check URL is an IP literal.
fn dns_query_name(url: &Url, profile: &ServerProfile) -> Option<String> {
    url.host_str()
        .filter(|host| !host.is_empty() && host.parse::<IpAddr>().is_err())
        .map(str::to_owned)
        .or_else(|| {
            (!profile.address.is_empty() && profile.address.parse::<IpAddr>().is_err())
                .then(|| profile.address.clone())
        })
        .filter(|name| name.split('.').count() > 1)
}

/// Minimal DNS query packet: one A record for `name`, recursion desired.
fn dns_query(name: &str) -> Option<Vec<u8>> {
    let id = dns_transaction_id();
    let mut packet = vec![
        (id >> 8) as u8,
        (id & 0xff) as u8,
        0x01,
        0x00,
        0x00,
        0x01,
        0,
        0,
        0,
        0,
        0,
        0,
    ];
    for label in name.trim_end_matches('.').split('.') {
        let bytes = label.as_bytes();
        if bytes.is_empty() || bytes.len() > 63 {
            return None;
        }
        packet.push(bytes.len() as u8);
        packet.extend_from_slice(bytes);
    }
    packet.push(0);
    packet.extend_from_slice(&[0, 1, 0, 1]);
    Some(packet)
}

/// Transaction ids only have to be unique inside this process' own probes; the
/// response is accepted on an exact match.
fn dns_transaction_id() -> u16 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.subsec_nanos() as u16)
        .unwrap_or_default();
    let sequence = DNS_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    std::process::id() as u16 ^ nanos ^ sequence.wrapping_mul(7919)
}

/// Loopback-only config: one SOCKS inbound per profile, pinned to its outbound.
pub fn probe_singbox_config(
    entries: &[(&ServerProfile, u16)],
    dns: &DnsSpec,
    bind_uplink: bool,
) -> Result<Value, GenError> {
    let mut inbounds = Vec::with_capacity(entries.len());
    let uplink = uplink_interface().filter(|_| bind_uplink);
    // sing-box rejects a DNS detour that points at an empty direct outbound, so
    // the resolver gets its own egress.
    let mut dns_egress = json!({"type": "direct", "tag": "dns-egress", "connect_timeout": "3s"});
    if let Some(interface) = &uplink {
        dns_egress["bind_interface"] = interface.clone().into();
    }
    let mut outbounds = vec![
        dns_egress,
        json!({"type": "direct", "tag": "direct"}),
        json!({"type": "block", "tag": "block"}),
    ];
    let mut endpoints = Vec::new();
    let mut rules = Vec::with_capacity(entries.len());
    for (index, (profile, port)) in entries.iter().enumerate() {
        let inbound = format!("chk{index}");
        let outbound = format!("s{index}");
        // sing-box 1.13+ has no per-inbound `udp` toggle: the SOCKS inbound
        // always accepts UDP ASSOCIATE. Legacy fields are rejected outright.
        inbounds.push(json!({
            "type": "socks",
            "tag": inbound,
            "listen": "127.0.0.1",
            "listen_port": port,
        }));
        if let ProtocolParams::Wireguard(params) = &profile.params {
            endpoints.push(crate::config_gen::wireguard_endpoint(params, &outbound));
        } else {
            outbounds.push(singbox_outbound(profile, &outbound)?);
        }
        rules.push(json!({"inbound": inbound, "action": "route", "outbound": outbound}));
    }
    let mut cfg = json!({
        "log": {"disabled": true},
        "experimental": {"cache_file": {"enabled": false}},
        "inbounds": inbounds,
        "outbounds": outbounds,
        "dns": {"servers": [dns.singbox()], "final": "dns-probe"},
        "route": {
            "rules": rules,
            "final": "block",
            "auto_detect_interface": false,
            "default_domain_resolver": "dns-probe",
        },
    });
    if !endpoints.is_empty() {
        cfg["endpoints"] = json!(endpoints);
    }
    // Keep the checked connections on the physical uplink too. Without this an
    // already active system-wide TUN would capture the probe's own server
    // connections and measure a tunnel inside a tunnel.
    if let Some(interface) = uplink {
        cfg["route"]["default_interface"] = interface.into();
    }
    Ok(cfg)
}

pub fn probe_xray_config(
    entries: &[(&ServerProfile, u16)],
    dns: &DnsSpec,
) -> Result<Value, GenError> {
    let mut inbounds = Vec::with_capacity(entries.len());
    let mut outbounds = Vec::with_capacity(entries.len() + 2);
    let mut rules = Vec::with_capacity(entries.len());
    for (index, (profile, port)) in entries.iter().enumerate() {
        let inbound = format!("chk{index}");
        let outbound = format!("s{index}");
        inbounds.push(json!({
            "tag": inbound,
            "listen": "127.0.0.1",
            "port": port,
            "protocol": "socks",
            "settings": {"udp": true},
        }));
        outbounds.push(xray_outbound(profile, &outbound)?);
        rules.push(json!({"type": "field", "inboundTag": [inbound], "outboundTag": outbound}));
    }
    outbounds.push(json!({"tag": "direct", "protocol": "freedom"}));
    outbounds.push(json!({"tag": "block", "protocol": "blackhole"}));
    // Xray sends its own lookups with the built-in "dns" inbound tag. Without
    // this rule they would follow the first outbound, i.e. through the server
    // that is still being measured.
    rules.insert(
        0,
        json!({"type": "field", "inboundTag": ["dns"], "outboundTag": "direct"}),
    );
    Ok(json!({
        "log": {"loglevel": "none"},
        "inbounds": inbounds,
        "outbounds": outbounds,
        // Same reason as sing-box: resolve profile hostnames over HTTPS, because
        // an active tunnel guard blocks direct UDP port 53.
        "dns": {
            "servers": [dns.xray()],
            "disableFallback": true,
        },
        "routing": {"domainStrategy": "AsIs", "rules": rules},
    }))
}

/// Interface the probe core binds its own connections to.
#[cfg(windows)]
fn uplink_interface() -> Option<String> {
    crate::tun::uplink()
        .ok()
        .map(|adapter| adapter.friendly_name)
        .filter(|name| !name.is_empty())
}

#[cfg(not(windows))]
fn uplink_interface() -> Option<String> {
    None
}

/// How the probe core resolves the server hostname of a profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DnsTransport {
    /// DoH to a public resolver. This is the production default: an active VRT
    /// tunnel blocks direct UDP port 53, so `local` or UDP would report
    /// `Unavailable` for every domain-based server exactly when a check matters.
    Https,
    /// Plain UDP resolver. Used by the loopback tests.
    Udp,
    /// The operating system resolver.
    Local,
}

/// Resolver the probe core uses for profile server names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DnsSpec {
    pub transport: DnsTransport,
    pub server: String,
    pub path: String,
    /// UDP resolver port. DoH always uses 443.
    pub port: u16,
}

impl Default for DnsSpec {
    fn default() -> Self {
        Self {
            transport: DnsTransport::Https,
            server: DNS_RESOLVER.to_owned(),
            path: DNS_RESOLVER_PATH.to_owned(),
            port: 53,
        }
    }
}

impl DnsSpec {
    /// A loopback UDP resolver, used by the tests.
    pub fn udp(server: &str, port: u16) -> Self {
        Self {
            transport: DnsTransport::Udp,
            server: server.to_owned(),
            path: String::new(),
            port,
        }
    }

    fn singbox(&self) -> Value {
        match self.transport {
            DnsTransport::Https => json!({
                "type": "https", "tag": "dns-probe", "server": self.server,
                "path": self.path, "detour": "dns-egress",
            }),
            DnsTransport::Udp => json!({
                "type": "udp", "tag": "dns-probe", "server": self.server,
                "server_port": self.port, "detour": "dns-egress",
            }),
            DnsTransport::Local => json!({"type": "local", "tag": "dns-probe"}),
        }
    }

    fn xray(&self) -> Value {
        match self.transport {
            DnsTransport::Https => {
                json!({"address": format!("https://{}{}", self.server, self.path), "tag": "dns-probe"})
            }
            DnsTransport::Udp => {
                json!({"address": self.server, "port": self.port, "tag": "dns-probe"})
            }
            DnsTransport::Local => json!({"address": "localhost", "tag": "dns-probe"}),
        }
    }
}

/// Latency results shared between TUI sessions and CLI runs.
pub struct ProbeCache {
    /// None for a detached cache: a background task merges and hands the
    /// entries back to the UI, which owns the file.
    storage: Option<Storage>,
    entries: HashMap<String, ProbeResult>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct CacheFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    entries: HashMap<String, ProbeResult>,
}

impl ProbeCache {
    /// A missing or unreadable cache means "no data", never a user-facing error.
    pub fn open(storage: &Storage) -> Self {
        let entries = std::fs::read(storage.cache_dir().join(CACHE_NAME))
            .ok()
            .and_then(|body| serde_json::from_slice::<CacheFile>(&body).ok())
            .filter(|file| file.version <= CACHE_VERSION)
            .map(|file| file.entries)
            .unwrap_or_default();
        Self {
            storage: Some(storage.clone()),
            entries,
        }
    }

    /// A cache that only merges in memory: a background task measures into it
    /// and the UI writes the file once when the task reports back.
    pub fn from_snapshot(entries: HashMap<String, ProbeResult>) -> Self {
        Self {
            storage: None,
            entries,
        }
    }

    /// Copy of everything known, for handing to a spawned task.
    pub fn clone_snapshot(&self) -> HashMap<String, ProbeResult> {
        self.entries.clone()
    }

    pub fn into_entries(self) -> HashMap<String, ProbeResult> {
        self.entries
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.storage
            .as_ref()
            .map(|storage| storage.cache_dir().join(CACHE_NAME))
    }

    pub fn get(&self, key: &str) -> Option<&ProbeResult> {
        self.entries.get(key)
    }

    /// Cached value only while it is inside the configured lifetime.
    pub fn fresh(&self, key: &str, ttl: Duration) -> Option<&ProbeResult> {
        self.entries.get(key).filter(|result| result.fresh(ttl))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn snapshot(&self) -> &HashMap<String, ProbeResult> {
        &self.entries
    }

    pub fn record(&mut self, key: &str, result: &ProbeResult) {
        self.entries
            .entry(key.to_owned())
            .and_modify(|existing| existing.merge(result))
            .or_insert_with(|| result.clone());
    }

    pub fn merge_report(&mut self, report: &Report) {
        for (key, result) in &report.results {
            self.record(key, result);
        }
    }

    /// Drop expired entries, cap the file size and store it atomically.
    pub fn flush(&mut self) -> io::Result<()> {
        self.entries
            .retain(|_, result| result.fresh(CACHE_RETENTION));
        if self.entries.len() > MAX_CACHE_ENTRIES {
            let mut ordered: Vec<(u64, String)> = self
                .entries
                .iter()
                .map(|(key, result)| (result.at, key.clone()))
                .collect();
            ordered.sort_unstable();
            let drop_count = ordered.len() - MAX_CACHE_ENTRIES;
            for (_, key) in ordered.into_iter().take(drop_count) {
                self.entries.remove(&key);
            }
        }
        let Some(storage) = self.storage.clone() else {
            // Detached cache: the UI thread owns the file and flushes there.
            return Ok(());
        };
        let Some(path) = self.path() else {
            return Ok(());
        };
        let body = serde_json::to_vec_pretty(&CacheFile {
            version: CACHE_VERSION,
            entries: self.entries.clone(),
        })
        .map_err(io::Error::other)?;
        storage.atomic_write(&path, &body).map_err(io::Error::other)
    }
}

const CACHE_NAME: &str = "latency.json";

#[cfg(test)]
mod tests;
