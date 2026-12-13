use std::path::{Path, PathBuf};

use serde_json::Value;
use tokio::io::AsyncWriteExt;
use vrt_config::RoutingMode;
use vrt_protocols::ServerProfile;

use crate::config_gen::{self, GenError, GenOptions};
use crate::process::{CoreProcess, ProcessError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CoreKind {
    SingBox,
    Xray,
}

impl CoreKind {
    pub(crate) fn config_stdin(self) -> &'static str {
        match self {
            Self::SingBox => "stdin",
            Self::Xray => "stdin:",
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SingBox => "sing-box",
            Self::Xray => "xray",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    #[error(transparent)]
    Gen(#[from] GenError),
    #[error(transparent)]
    Process(#[from] ProcessError),
    #[error("core binary for {0} not configured/found")]
    CoreMissing(String),
    #[error("config validation failed for {core} ({status})")]
    Validation {
        core: String,
        status: std::process::ExitStatus,
    },
    #[error("TUN requires the VRT network service with verified rollback")]
    TunServiceRequired,
    #[error("the VRT network service is required to enable the kill switch")]
    KillSwitchRequiresService,
    #[error("profiles with disabled TLS certificate verification are disabled")]
    InsecureProfile,
    #[error("could not read local network interfaces: {0}")]
    LocalNetworks(String),
    #[error("the installed VRT service cannot apply Bypass Local Network; update the service")]
    LocalBypassUnsupported,
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Locate core binaries: explicit settings paths first, then ./cores layout.
pub struct CoreManager {
    pub singbox_exe: Option<PathBuf>,
    pub xray_exe: Option<PathBuf>,
    /// Working directory for core processes (geo data lives next to xray.exe).
    pub state_dir: PathBuf,
}

impl CoreManager {
    pub fn new(
        singbox_exe: Option<PathBuf>,
        xray_exe: Option<PathBuf>,
        state_dir: PathBuf,
    ) -> Self {
        Self {
            singbox_exe,
            xray_exe,
            state_dir,
        }
    }

    /// Discover core binaries installed by the package, then system PATH.
    #[cfg(target_os = "linux")]
    pub fn use_system_fallback(&mut self) {
        let packaged = Self::discover(Path::new("/usr/lib/vrt-connect"), self.state_dir.clone());
        self.singbox_exe = self
            .singbox_exe
            .take()
            .or(packaged.singbox_exe)
            .or_else(|| system_core("sing-box"));
        self.xray_exe = self
            .xray_exe
            .take()
            .or(packaged.xray_exe)
            .or_else(|| system_core("xray"));
    }

    /// Discover cores under `root/cores/<name>/<version>/` picking the highest version dir.
    pub fn discover(root: &Path, state_dir: PathBuf) -> Self {
        let find = |name: &str, exe: &str| -> Option<PathBuf> {
            let base = root.join("cores").join(name);
            let mut versions: Vec<PathBuf> = std::fs::read_dir(&base)
                .ok()?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.is_dir())
                .collect();
            versions.sort_by_cached_key(|path| {
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                (crate::version_key(&name), name)
            });
            versions.reverse();
            versions
                .into_iter()
                .map(|v| v.join(exe))
                .find(|p| p.is_file())
        };
        let executable = |name| format!("{name}{}", std::env::consts::EXE_SUFFIX);
        Self {
            singbox_exe: find("sing-box", &executable("sing-box")),
            xray_exe: find("xray", &executable("xray")),
            state_dir,
        }
    }

    pub fn exe_for(&self, kind: CoreKind) -> Result<&Path, BackendError> {
        let p = match kind {
            CoreKind::SingBox => self.singbox_exe.as_deref(),
            CoreKind::Xray => self.xray_exe.as_deref(),
        };
        p.ok_or_else(|| BackendError::CoreMissing(kind.as_str().into()))
    }

    /// Clean files written by earlier managed launches. Unknown filenames
    /// and ambiguous process lifetimes are left alone.
    #[cfg(windows)]
    pub fn prune_legacy_runtime_configs(&self) -> std::io::Result<()> {
        let dir = match std::fs::read_dir(&self.state_dir) {
            Ok(dir) => dir,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        for entry in dir {
            let entry = entry?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            let name = entry.file_name();
            let Some(pid) = name.to_str().and_then(legacy_config_owner) else {
                continue;
            };
            if !vrt_network_windows::process::process_id_may_be_in_use(pid) {
                match std::fs::remove_file(entry.path()) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(())
    }

    pub async fn start_local(
        &self,
        profile: &ServerProfile,
        settings: &vrt_config::AppSettings,
        system_dns_servers: &[String],
    ) -> Result<(RunningCore, crate::metrics::MetricsClient), BackendError> {
        if settings.kill_switch {
            return Err(BackendError::KillSwitchRequiresService);
        }
        let mode = RoutingMode::LocalSocks;
        let kind = select_core(profile, mode, settings.preferred_core.as_deref())?;
        let mut opts = GenOptions::from_settings(settings, mode);
        opts.system_dns_servers = system_dns_servers.to_vec();
        // The adapter catalog is a Windows API. Linux keeps private ranges
        // direct through the generator's default rule, so the Windows-only
        // setting is not consulted (and cannot make a session fail here).
        #[cfg(windows)]
        if settings.bypass_local_network {
            opts.local_networks = crate::local_network::detect()
                .map_err(|error| BackendError::LocalNetworks(error.to_string()))?;
        }
        #[cfg(not(windows))]
        {
            opts.bypass_local_network = false;
        }
        let metrics = match kind {
            CoreKind::SingBox => crate::metrics::MetricsClient::singbox(opts.clash_api_port),
            CoreKind::Xray => crate::metrics::MetricsClient::xray(
                opts.xray_api_port,
                std::fs::canonicalize(self.exe_for(kind)?)?,
            ),
        };
        let running = self.start(kind, profile, &opts).await?;
        Ok((running, metrics))
    }

    pub fn generate(
        &self,
        kind: CoreKind,
        profile: &ServerProfile,
        opts: &GenOptions,
    ) -> Result<Value, BackendError> {
        Ok(match kind {
            CoreKind::SingBox => config_gen::generate_singbox_config(profile, opts)?,
            CoreKind::Xray => config_gen::generate_xray_config(profile, opts)?,
        })
    }

    /// Check the config over stdin without storing profile credentials on disk.
    pub async fn validate(&self, kind: CoreKind, cfg: &Value) -> Result<(), BackendError> {
        let body = serde_json::to_vec(cfg)?;
        let exe = std::fs::canonicalize(self.exe_for(kind)?)?;
        Self::validate_input(kind, &exe, Some(&body), None).await
    }

    pub(crate) async fn validate_input(
        kind: CoreKind,
        exe: &Path,
        body: Option<&[u8]>,
        file: Option<&Path>,
    ) -> Result<(), BackendError> {
        use std::process::Stdio;

        let mut command = tokio::process::Command::new(exe);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        command.args(match kind {
            CoreKind::SingBox => &["check", "-c"][..],
            CoreKind::Xray => &["run", "-test", "-c"][..],
        });
        command
            .arg(file.unwrap_or_else(|| Path::new(kind.config_stdin())))
            .current_dir(exe.parent().unwrap_or(Path::new(".")))
            .stdin(if body.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let mut child = command.spawn()?;
        let status = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            if let Some(body) = body {
                let mut stdin = child
                    .stdin
                    .take()
                    .ok_or_else(|| std::io::Error::other("no config input pipe"))?;
                // If the checker rejects the configuration early, report its
                // actual exit code instead of an error writing to a closed pipe.
                if let Err(error) = stdin.write_all(body).await
                    && error.kind() != std::io::ErrorKind::BrokenPipe
                {
                    return Err(error);
                }
            }
            child.wait().await
        })
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "core check timed out"))??;
        if !status.success() {
            return Err(BackendError::Validation {
                core: kind.as_str().into(),
                status,
            });
        }
        Ok(())
    }

    /// Write config to state dir and validate with the core's own checker.
    /// Returns the config path on success. Config contains secrets — the state
    /// dir must be ACL-restricted by the caller (service/storage layer).
    pub async fn write_and_validate(
        &self,
        kind: CoreKind,
        cfg: &Value,
    ) -> Result<PathBuf, BackendError> {
        tokio::fs::create_dir_all(&self.state_dir).await?;
        let exe = std::fs::canonicalize(self.exe_for(kind)?)?;
        let state_dir = std::fs::canonicalize(&self.state_dir)?;
        use std::io::Write;
        use std::sync::atomic::{AtomicU64, Ordering};
        static CONFIG_ID: AtomicU64 = AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let id = CONFIG_ID.fetch_add(1, Ordering::Relaxed);
        let path = state_dir.join(format!(
            "{}-{}-{stamp}-{id}.json",
            kind.as_str(),
            std::process::id()
        ));
        let body = serde_json::to_vec_pretty(cfg)?;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        let mut cleanup = ConfigCleanup(Some(path.clone()));
        let written = file.write_all(&body);
        drop(file);
        written?;
        Self::validate_input(kind, &exe, None, Some(&path)).await?;
        cleanup.0.take();
        Ok(path)
    }

    /// Validate then launch. The returned RunningCore owns the process.
    pub async fn start(
        &self,
        kind: CoreKind,
        profile: &ServerProfile,
        opts: &GenOptions,
    ) -> Result<RunningCore, BackendError> {
        if profile.tls.insecure {
            return Err(BackendError::InsecureProfile);
        }
        let mut cfg = self.generate(kind, profile, opts)?;
        if opts.routing_mode == RoutingMode::Tun {
            return Err(BackendError::TunServiceRequired);
        }
        // Core output can include untrusted profile fields and credentials.
        match kind {
            CoreKind::SingBox => {
                cfg["log"] = serde_json::json!({"disabled": true});
                cfg["experimental"]["cache_file"]["enabled"] = false.into();
            }
            CoreKind::Xray => cfg["log"] = serde_json::json!({"loglevel": "none"}),
        }
        let body = serde_json::to_vec(&cfg)?;
        let exe = std::fs::canonicalize(self.exe_for(kind)?)?;
        Self::validate_input(kind, &exe, Some(&body), None).await?;
        let workdir = exe.parent().unwrap_or(Path::new("."));
        let args = ["run", "-c", kind.config_stdin()];
        let process = CoreProcess::spawn_with_config(&exe, &args, workdir, &body).await?;
        Ok(RunningCore {
            kind,
            handle: CoreHandle::Local(Box::new(process)),
            profile_name: profile.name.clone(),
        })
    }
}

#[cfg(windows)]
fn legacy_config_owner(name: &str) -> Option<u32> {
    let id = name
        .strip_prefix("sing-box-")
        .or_else(|| name.strip_prefix("xray-"))?;
    let mut parts = id.strip_suffix(".json")?.split('-');
    let [pid, created, counter] = [parts.next()?, parts.next()?, parts.next()?];
    if parts.next().is_some()
        || [pid, created, counter]
            .iter()
            .any(|part| part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return None;
    }
    created.parse::<u128>().ok()?;
    counter.parse::<u64>().ok()?;
    pid.parse().ok()
}

pub struct RunningCore {
    pub kind: CoreKind,
    handle: CoreHandle,
    pub profile_name: String,
}

enum CoreHandle {
    Local(Box<CoreProcess>),
    #[cfg(target_os = "linux")]
    LinuxTun(crate::linux::tunnel::Active),
    #[cfg(windows)]
    Tun(vrt_network_windows::service::ActiveTunnel),
}

struct ConfigCleanup(Option<PathBuf>);

impl Drop for ConfigCleanup {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl RunningCore {
    #[cfg(windows)]
    pub async fn start_tun(
        profile: &ServerProfile,
        settings: &vrt_config::AppSettings,
        scoped: Vec<std::net::IpAddr>,
    ) -> Result<(Self, crate::metrics::MetricsClient), BackendError> {
        if settings.kill_switch {
            return Err(BackendError::KillSwitchRequiresService);
        }
        if profile.tls.insecure {
            return Err(BackendError::InsecureProfile);
        }
        let session = vrt_network_windows::service::start_tunnel(
            vrt_network_windows::service::TunnelRequest {
                profile: profile.clone(),
                dns: if scoped.is_empty() {
                    settings.dns_mode.for_full_tun()
                } else {
                    settings.dns_mode
                },
                doh_server: settings.doh_server.clone(),
                split: settings.split_mode,
                rules: settings.split_rules.clone(),
                domain_routing: settings.domain_routing.clone(),
                ipv6: settings.ipv6,
                mtu: settings.tun_mtu,
                scoped,
                probe_diagnostics: false,
                bypass_local_network: settings.bypass_local_network,
            },
        )
        .await?;
        // An older service ignores the request field; stop it instead of running without the bypass.
        if settings.bypass_local_network && !session.ready.local_bypass {
            let _ = session.stop().await;
            return Err(BackendError::LocalBypassUnsupported);
        }
        let metrics = crate::metrics::MetricsClient::singbox_with_secret(
            session.ready.metrics_port,
            session.ready.metrics_secret.clone(),
        );
        Ok((
            Self {
                kind: CoreKind::SingBox,
                handle: CoreHandle::Tun(session),
                profile_name: profile.name.clone(),
            },
            metrics,
        ))
    }

    #[cfg(target_os = "linux")]
    pub async fn start_linux_tun(
        profile: &ServerProfile,
        settings: &vrt_config::AppSettings,
    ) -> Result<(Self, crate::metrics::MetricsClient), BackendError> {
        if settings.kill_switch {
            return Err(BackendError::KillSwitchRequiresService);
        }
        if profile.tls.insecure {
            return Err(BackendError::InsecureProfile);
        }
        let session = crate::linux::tunnel::Active::connect(profile, settings).await?;
        let metrics = crate::metrics::MetricsClient::singbox_with_secret(
            GenOptions::default().clash_api_port,
            session.ready.secret.clone(),
        );
        Ok((
            Self {
                kind: CoreKind::SingBox,
                handle: CoreHandle::LinuxTun(session),
                profile_name: profile.name.clone(),
            },
            metrics,
        ))
    }

    pub fn interface_index(&self) -> Option<u32> {
        match &self.handle {
            CoreHandle::Local(_) => None,
            #[cfg(target_os = "linux")]
            CoreHandle::LinuxTun(session) => Some(session.ready.index),
            #[cfg(windows)]
            CoreHandle::Tun(session) => Some(session.ready.interface_index),
        }
    }

    pub fn pid(&self) -> Option<u32> {
        match &self.handle {
            CoreHandle::Local(process) => process.pid(),
            #[cfg(target_os = "linux")]
            CoreHandle::LinuxTun(session) => Some(session.ready.pid),
            #[cfg(windows)]
            CoreHandle::Tun(session) => Some(session.ready.pid),
        }
    }

    pub fn is_running(&mut self) -> bool {
        match &mut self.handle {
            CoreHandle::Local(process) => process.is_running(),
            #[cfg(target_os = "linux")]
            CoreHandle::LinuxTun(session) => session.is_running(),
            #[cfg(windows)]
            CoreHandle::Tun(session) => session.is_running(),
        }
    }

    pub fn log_tail(&self, bytes: usize) -> String {
        match &self.handle {
            CoreHandle::Local(process) => process.log_tail(bytes),
            #[cfg(target_os = "linux")]
            CoreHandle::LinuxTun(_) => String::new(),
            #[cfg(windows)]
            CoreHandle::Tun(_) => String::new(),
        }
    }

    /// Stop the supervised process and confirm exit.
    pub async fn stop(self) -> Result<(), BackendError> {
        match self.handle {
            CoreHandle::Local(mut process) => process.stop().await?,
            #[cfg(target_os = "linux")]
            CoreHandle::LinuxTun(session) => session.stop().await?,
            #[cfg(windows)]
            CoreHandle::Tun(session) => session.stop().await?,
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn system_core(name: &str) -> Option<PathBuf> {
    let path = Path::new("/usr/bin").join(name);
    path.is_file().then_some(path)
}

/// Decide which core runs a profile, honoring user preference when compatible.
pub fn select_core(
    profile: &ServerProfile,
    mode: RoutingMode,
    preferred: Option<&str>,
) -> Result<CoreKind, GenError> {
    let required = config_gen::preferred_core_for(profile, mode);
    if required == "sing-box" {
        return Ok(CoreKind::SingBox);
    }
    match preferred {
        Some("xray") => Ok(CoreKind::Xray),
        _ => Ok(CoreKind::SingBox),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vrt_protocols::uri::parse_uri;

    const UUID: &str = "b831381d-6324-4d53-ad4f-8cda48b30811";

    #[cfg(windows)]
    #[test]
    fn legacy_gc_leaves_active_and_unknown_files() {
        use std::process::Command;
        use std::time::{SystemTime, UNIX_EPOCH};

        let root = std::env::temp_dir().join(format!(
            "vrt-gc-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let child = Command::new("cmd.exe")
            .args(["/d", "/c", "exit", "0"])
            .spawn()
            .unwrap();
        let dead = root.join(format!("sing-box-{}-1-0.json", child.id()));
        assert!(child.wait_with_output().unwrap().status.success());
        let active = root.join(format!("xray-{}-1-0.json", std::process::id()));
        let external = root.join("xray-123-persistent.json");
        for file in [&dead, &active, &external] {
            std::fs::write(file, "fixture").unwrap();
        }
        CoreManager::new(None, None, root.clone())
            .prune_legacy_runtime_configs()
            .unwrap();
        assert!(!dead.exists());
        assert!(active.exists());
        assert!(external.exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn core_selection_respects_constraints() {
        let hy2 = parse_uri("hy2://pw@h:443#H").unwrap();
        assert_eq!(
            select_core(&hy2, RoutingMode::SystemProxy, Some("xray")).unwrap(),
            CoreKind::SingBox
        );
        let vless = parse_uri(&format!("vless://{UUID}@x:443?security=tls#V")).unwrap();
        assert_eq!(
            select_core(&vless, RoutingMode::Tun, Some("xray")).unwrap(),
            CoreKind::SingBox
        );
        assert_eq!(
            select_core(&vless, RoutingMode::SystemProxy, Some("xray")).unwrap(),
            CoreKind::Xray
        );
        assert_eq!(
            select_core(&vless, RoutingMode::SystemProxy, None).unwrap(),
            CoreKind::SingBox
        );
    }

    #[test]
    fn discovery_prefers_the_numerically_newest_version() {
        let root = std::env::temp_dir().join(format!("vrt-core-version-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (name, version, exe) in [
            ("sing-box", "1.9.0", "sing-box"),
            ("sing-box", "1.14.6", "sing-box"),
            ("xray", "9.99.99", "xray"),
            ("xray", "26.11.9", "xray"),
        ] {
            let directory = root.join("cores").join(name).join(version);
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(directory.join(exe), b"binary").unwrap();
        }
        let manager = CoreManager::discover(&root, root.join("state"));
        assert_eq!(
            manager.singbox_exe,
            Some(root.join("cores/sing-box/1.14.6/sing-box"))
        );
        assert_eq!(manager.xray_exe, Some(root.join("cores/xray/26.11.9/xray")));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn discovery_finds_dev_cores() {
        // cargo test runs with CWD = crate dir; workspace root is two levels up.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mgr = CoreManager::discover(&root, std::env::temp_dir());
        if !root.join("cores/sing-box").is_dir() {
            eprintln!("cores/ not downloaded; skipping discovery assertions");
            return;
        }
        assert!(
            mgr.singbox_exe.is_some(),
            "sing-box must be present under cores/"
        );
        assert!(mgr.xray_exe.is_some(), "xray must be present under cores/");
    }
}
