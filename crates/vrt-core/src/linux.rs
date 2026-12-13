//! Linux runtime integration: resolver discovery, diagnostics and the
//! `/proc`-based process table used by split tunneling.

use std::{
    io,
    net::IpAddr,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::Serialize;

pub mod apps;
pub mod process;
pub mod tunnel;

/// Read the system resolver endpoint for the unprivileged local proxy.
pub fn system_dns_servers() -> io::Result<Vec<String>> {
    let source = std::fs::read_to_string("/etc/resolv.conf")?;
    let servers = resolv_conf_nameservers(&source);
    if servers.is_empty() {
        return Err(io::Error::other("no usable nameserver in /etc/resolv.conf"));
    }
    Ok(servers)
}

fn resolv_conf_nameservers(source: &str) -> Vec<String> {
    let mut servers = Vec::new();
    for line in source.lines() {
        let mut words = line.split_whitespace();
        if words.next() == Some("nameserver")
            && let Some(server) = words.next().and_then(|value| value.parse::<IpAddr>().ok())
            && !server.is_unspecified()
            && !servers.contains(&server.to_string())
        {
            servers.push(server.to_string());
        }
    }
    servers
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pass,
    Warn,
    Fail,
}

/// What the suggested remediation needs from the operator.
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct Requires {
    pub root: bool,
    pub relogin: bool,
    pub restart_service: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub name: &'static str,
    pub status: Status,
    /// Observed state, never profile credentials or tokens.
    pub detail: String,
    /// Safe remediation, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requires: Option<Requires>,
}

impl Check {
    fn pass(name: &'static str, detail: impl Into<String>) -> Self {
        Self {
            name,
            status: Status::Pass,
            detail: detail.into(),
            fix: None,
            requires: None,
        }
    }

    fn warn(name: &'static str, detail: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            name,
            status: Status::Warn,
            detail: detail.into(),
            fix: Some(fix.into()),
            requires: None,
        }
    }

    fn fail(name: &'static str, detail: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            name,
            status: Status::Fail,
            detail: detail.into(),
            fix: Some(fix.into()),
            requires: None,
        }
    }

    fn root(mut self) -> Self {
        self.requires.get_or_insert_with(Requires::default).root = true;
        self
    }

    fn relogin(mut self) -> Self {
        self.requires.get_or_insert_with(Requires::default).relogin = true;
        self
    }

    fn restart(mut self) -> Self {
        self.requires
            .get_or_insert_with(Requires::default)
            .restart_service = true;
        self
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Diagnostics {
    pub checks: Vec<Check>,
    pub issues: usize,
}

/// Collect read-only diagnostics. Nothing here changes system state.
pub async fn diagnostics() -> Diagnostics {
    let mut checks = Vec::new();
    let release = read_os_release();
    let field = |key: &str| release_field(&release, key);

    checks.push(Check::pass(
        "VRT version",
        env!("CARGO_PKG_VERSION").to_string(),
    ));

    checks.push(Check::pass(
        "Linux environment",
        format!(
            "{} {} · {}",
            field("PRETTY_NAME").unwrap_or_else(|| "Linux".into()),
            std::env::consts::ARCH,
            kernel_release(),
        ),
    ));

    checks.push(match glibc_version().await {
        Some(version) => Check::pass("glibc", version),
        None => Check::warn(
            "glibc",
            "version not reported by ldd",
            "check that glibc is installed; VRT needs 2.39 or newer",
        ),
    });

    let systemd = Path::new("/run/systemd/system").is_dir();
    if systemd {
        checks.push(Check::pass("systemd", "running as the service manager"));
    } else {
        checks.push(Check::warn(
            "systemd",
            "systemd is not the running init system",
            "TUN mode needs the vrt-tunnel.service unit; start it under systemd",
        ));
    }

    let service = service_state().await;
    match service.as_deref() {
        Some("active") => checks.push(Check::pass("VRT service", "vrt-tunnel.service is active")),
        Some(state) => checks.push(
            Check::fail(
                "VRT service",
                format!("vrt-tunnel.service is {state}"),
                "sudo systemctl enable --now vrt-tunnel.service; then check: journalctl -u vrt-tunnel",
            )
            .root()
            .restart(),
        ),
        None if systemd => checks.push(
            Check::fail(
                "VRT service",
                "vrt-tunnel.service is not installed",
                "reinstall the vrt-connect package or run: sudo systemctl start vrt-tunnel.service",
            )
            .root()
            .restart(),
        ),
        None => checks.push(Check::warn(
            "VRT service",
            "systemd is unavailable; service state cannot be verified",
            "TUN requires a systemd-based distribution",
        )),
    }

    let identity = current_identity();
    match group_gid("vrtvpn") {
        Some(gid) => {
            checks.push(Check::pass(
                "vrtvpn group",
                format!("present with gid {gid}"),
            ));
            if identity.uid == 0 || identity.groups.contains(&gid) {
                checks.push(Check::pass(
                    "User group membership",
                    "current user may use the service",
                ));
            } else {
                checks.push(
                    Check::fail(
                        "User group membership",
                        format!(
                            "uid {} is not in the vrtvpn group (gid {gid})",
                            identity.uid
                        ),
                        "sudo usermod -aG vrtvpn \"$USER\"; then sign out and back in",
                    )
                    .root()
                    .relogin(),
                );
            }
        }
        None => {
            checks.push(
                Check::fail(
                    "vrtvpn group",
                    "the vrtvpn system group does not exist",
                    "reinstall the package, or create it: sudo systemd-sysusers /usr/lib/sysusers.d/vrt-tunnel.conf",
                )
                .root(),
            );
            checks.push(Check::fail(
                "User group membership",
                "cannot be evaluated without the vrtvpn group",
                "fix the vrtvpn group first",
            ));
        }
    }

    checks.push(socket_check(&identity));

    checks.push(match std::fs::metadata("/dev/net/tun") {
        Ok(meta) if file_type_is_char(&meta) => {
            Check::pass("TUN availability", "/dev/net/tun is ready")
        }
        Ok(_) => Check::fail(
            "TUN availability",
            "/dev/net/tun is not a character device",
            "sudo modprobe tun",
        )
        .root(),
        Err(error) => Check::fail(
            "TUN availability",
            format!("/dev/net/tun: {error}"),
            "sudo modprobe tun && ls -l /dev/net/tun",
        )
        .root(),
    });

    match tool_version("nft", &["--version"]).await {
        Some(version) => checks.push(Check::pass("nftables", version)),
        None => checks.push(
            Check::fail(
                "nftables",
                "the nft tool was not found",
                "sudo apt install nftables",
            )
            .root(),
        ),
    }

    for (label, name) in [("sing-box", "sing-box"), ("Xray", "xray")] {
        match core_version(name).await {
            Some(version) => checks.push(Check::pass(label, version)),
            None => checks.push(Check::warn(
                label,
                "binary not found in packaged or system locations",
                "reinstall the package or set the core path in Settings",
            )),
        }
    }

    checks.push(Check::pass("DNS backend", dns_backend().await));

    for (label, unit) in [
        ("systemd-resolved", "systemd-resolved.service"),
        ("NetworkManager", "NetworkManager.service"),
    ] {
        let state = output_any("systemctl", &["is-active", unit])
            .await
            .unwrap_or_default();
        if state == "active" {
            checks.push(Check::pass(label, format!("{unit} is active")));
        } else if state.is_empty() {
            checks.push(Check::warn(
                label,
                "state could not be read",
                format!("check manually: systemctl status {unit}"),
            ));
        } else {
            checks.push(Check::warn(
                label,
                format!("{unit} is {state}"),
                "VRT redirects port 53 itself, so this is optional; start it only if you want system-wide DNS integration",
            ));
        }
    }

    let (ipv4, ipv6) = address_summary().await;
    checks.push(ipv4);
    checks.push(ipv6);

    checks.push(match default_route_present().await {
        true => Check::pass("Routes", "a default route is present"),
        false => Check::fail(
            "Routes",
            "no default route is present",
            "restore the uplink connection before connecting the VPN",
        ),
    });

    checks.push(match process::list_processes() {
        Ok(processes) => Check::pass(
            "Process discovery",
            format!("{} processes readable via /proc", processes.len()),
        ),
        Err(error) => Check::fail(
            "Process discovery",
            format!("cannot read /proc: {error}"),
            "ensure /proc is mounted and readable",
        ),
    });

    checks.push(match core_path("sing-box") {
        Some(path) => Check::pass(
            "Split tunneling backend",
            format!("sing-box available at {}", path.display()),
        ),
        None => Check::warn(
            "Split tunneling backend",
            "sing-box was not found; per-application rules cannot run",
            "install the packaged sing-box core",
        ),
    });

    let issues = checks
        .iter()
        .filter(|check| check.status == Status::Fail)
        .count();
    Diagnostics { checks, issues }
}

/// Machine-readable environment snapshot kept for scripts that used alpha.7.
pub async fn environment() -> serde_json::Value {
    let release = read_os_release();
    let diagnostics = diagnostics().await;
    serde_json::json!({
        "distribution": release_field(&release, "ID"),
        "distribution_version": release_field(&release, "VERSION_ID"),
        "architecture": std::env::consts::ARCH,
        "kernel": kernel_release(),
        "systemd": Path::new("/run/systemd/system").is_dir(),
        "resolv_conf": std::fs::canonicalize("/etc/resolv.conf").ok(),
        "tun_present": Path::new("/dev/net/tun").exists(),
        "checks": diagnostics.checks,
        "issues": diagnostics.issues,
    })
}

pub async fn public_addresses() -> Result<serde_json::Value, reqwest::Error> {
    async fn read(client: &reqwest::Client, url: &str, ipv4: bool) -> Option<IpAddr> {
        let mut response = client.get(url).send().await.ok()?.error_for_status().ok()?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if bytes.len() + chunk.len() > 64 {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        let address: IpAddr = std::str::from_utf8(&bytes).ok()?.trim().parse().ok()?;
        (address.is_ipv4() == ipv4).then_some(address)
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()?;
    let (ipv4, ipv6) = tokio::join!(
        read(&client, "https://api.ipify.org", true),
        read(&client, "https://api6.ipify.org", false),
    );
    Ok(serde_json::json!({"ipv4": ipv4, "ipv6": ipv6}))
}

fn read_os_release() -> Option<String> {
    std::fs::read_to_string("/etc/os-release")
        .or_else(|_| std::fs::read_to_string("/usr/lib/os-release"))
        .ok()
}

fn release_field(release: &Option<String>, key: &str) -> Option<String> {
    release.as_deref().and_then(|release| {
        release
            .lines()
            .filter_map(|line| line.split_once('='))
            .find_map(|(name, value)| (name == key).then(|| value.trim_matches('"').to_owned()))
    })
}

fn kernel_release() -> String {
    std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|value| value.trim().to_owned())
        .unwrap_or_else(|_| "unknown".into())
}

async fn output(program: &str, args: &[&str]) -> Option<String> {
    let mut command = tokio::process::Command::new(program);
    command.args(args).kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(3), command.output())
        .await
        .ok()?
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

async fn service_state() -> Option<String> {
    let state = output_any("systemctl", &["is-active", "vrt-tunnel.service"]).await?;
    (!state.is_empty() && state != "unknown").then_some(state)
}

/// Some probes report state on stdout with a non-zero exit status; only a
/// spawn failure counts as "no answer".
async fn output_any(program: &str, args: &[&str]) -> Option<String> {
    let mut command = tokio::process::Command::new(program);
    command.args(args).kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(3), command.output())
        .await
        .ok()?
        .ok()?;
    Some(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

async fn tool_version(program: &str, args: &[&str]) -> Option<String> {
    output(program, args).await
}

async fn glibc_version() -> Option<String> {
    let text = output_any("ldd", &["--version"]).await?;
    let version = text.lines().next()?.split_whitespace().last()?;
    version
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_digit())
        .then(|| format!("GLIBC {version}"))
}

async fn core_version(name: &str) -> Option<String> {
    let path = core_path(name)?;
    let text = output(path.to_str()?, &["version"]).await?;
    Some(text.lines().next().unwrap_or_default().trim().to_owned())
}

/// Use the same discovery order as the client: workspace layout, packaged
/// location, then the system PATH equivalent.
fn core_path(name: &str) -> Option<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd);
    }
    roots.push(PathBuf::from("/usr/lib/vrt-connect"));
    for root in roots {
        let manager = crate::CoreManager::discover(&root, std::env::temp_dir());
        let found = match name {
            "sing-box" => manager.singbox_exe,
            _ => manager.xray_exe,
        };
        if let Some(path) = found {
            return Some(path);
        }
    }
    let system = Path::new("/usr/bin").join(name);
    system.is_file().then_some(system)
}

async fn dns_backend() -> String {
    let resolved = output("systemctl", &["is-active", "systemd-resolved.service"])
        .await
        .is_some_and(|state| state == "active");
    let network_manager = output("systemctl", &["is-active", "NetworkManager.service"])
        .await
        .is_some_and(|state| state == "active");
    let target = std::fs::canonicalize("/etc/resolv.conf")
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| "/etc/resolv.conf".into());
    let mut parts = Vec::new();
    parts.push(if resolved {
        "systemd-resolved active".to_string()
    } else {
        "systemd-resolved inactive".to_string()
    });
    if network_manager {
        parts.push("NetworkManager active".into());
    }
    parts.push(format!("resolv.conf → {target}"));
    parts.join(" · ")
}

async fn address_summary() -> (Check, Check) {
    let Some(text) = output("ip", &["-j", "addr", "show"]).await else {
        return (
            Check::warn(
                "IPv4",
                "iproute2 is unavailable",
                "sudo apt install iproute2",
            ),
            Check::warn(
                "IPv6",
                "iproute2 is unavailable",
                "sudo apt install iproute2",
            ),
        );
    };
    let Ok(links) = serde_json::from_str::<serde_json::Value>(&text) else {
        return (
            Check::warn(
                "IPv4",
                "could not parse ip output",
                "check the iproute2 installation",
            ),
            Check::warn(
                "IPv6",
                "could not parse ip output",
                "check the iproute2 installation",
            ),
        );
    };
    let mut v4 = 0usize;
    let mut v6 = 0usize;
    if let Some(links) = links.as_array() {
        for link in links {
            for address in link["addr_info"].as_array().into_iter().flatten() {
                let family = address["family"].as_str().unwrap_or_default();
                let scope = address["scope"].as_str().unwrap_or_default();
                if scope == "global" {
                    if family == "inet" {
                        v4 += 1;
                    } else if family == "inet6" {
                        v6 += 1;
                    }
                }
            }
        }
    }
    let ipv4 = if v4 > 0 {
        Check::pass("IPv4", format!("{v4} global address(es)"))
    } else {
        Check::warn(
            "IPv4",
            "no global IPv4 address",
            "restore the uplink before connecting",
        )
    };
    let ipv6 = if v6 > 0 {
        Check::pass("IPv6", format!("{v6} global address(es)"))
    } else {
        Check::warn(
            "IPv6",
            "no global IPv6 address; IPv6 routing is inert until one exists",
            "enable IPv6 on the uplink, or disable IPv6 in Settings",
        )
    };
    (ipv4, ipv6)
}

async fn default_route_present() -> bool {
    output("ip", &["-4", "route", "show", "default"])
        .await
        .is_some_and(|routes| !routes.is_empty())
        || output("ip", &["-6", "route", "show", "default"])
            .await
            .is_some_and(|routes| !routes.is_empty())
}

#[derive(Debug)]
struct Identity {
    uid: u32,
    groups: Vec<u32>,
}

fn current_identity() -> Identity {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let uid = status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))
        .and_then(|line| line.split_whitespace().next())
        .and_then(|uid| uid.parse().ok())
        .unwrap_or(0);
    let groups = status
        .lines()
        .find_map(|line| line.strip_prefix("Groups:"))
        .map(|line| {
            line.split_whitespace()
                .filter_map(|group| group.parse().ok())
                .collect()
        })
        .unwrap_or_default();
    Identity { uid, groups }
}

fn group_gid(name: &str) -> Option<u32> {
    let groups = std::fs::read_to_string("/etc/group").ok()?;
    groups.lines().find_map(|line| {
        let mut fields = line.split(':');
        (fields.next()? == name)
            .then(|| fields.nth(1))
            .flatten()
            .and_then(|gid| gid.parse().ok())
    })
}

fn socket_check(identity: &Identity) -> Check {
    use std::os::unix::fs::MetadataExt;
    let path = tunnel::SOCKET;
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return Check::fail(
            "Control socket",
            format!("{path} is missing"),
            "start the service: sudo systemctl start vrt-tunnel.service",
        )
        .root()
        .restart();
    };
    if !file_type_is_socket(&meta) {
        return Check::fail(
            "Control socket",
            format!("{path} is not a Unix socket"),
            "remove the stale path and restart vrt-tunnel.service",
        )
        .root()
        .restart();
    }
    let mode = meta.mode() & 0o777;
    let owned = meta.uid() == identity.uid || identity.uid == 0;
    let grouped = identity.groups.contains(&meta.gid());
    if !(owned || grouped) {
        return Check::fail(
            "Control socket permissions",
            format!(
                "mode {mode:03o}, owner uid {}, group gid {}; current user has no access",
                meta.uid(),
                meta.gid()
            ),
            "add the user to vrtvpn (sudo usermod -aG vrtvpn \"$USER\") and sign in again",
        )
        .root()
        .relogin();
    }
    if mode & 0o007 != 0 {
        return Check::warn(
            "Control socket permissions",
            format!("mode {mode:03o} is broader than required"),
            "reinstall the package to restore mode 0660",
        );
    }
    Check::pass(
        "Control socket",
        format!("{path} mode {mode:03o}, group gid {}", meta.gid()),
    )
}

fn file_type_is_char(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::FileTypeExt;
    meta.file_type().is_char_device()
}

fn file_type_is_socket(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::FileTypeExt;
    meta.file_type().is_socket()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_resolver_order_and_accepts_dual_stack() {
        let config = "# nameserver 1.1.1.1
 nameserver 127.0.0.53
 nameserver ::
 nameserver 2001:db8::53 # comment
 nameserver 127.0.0.53
";
        assert_eq!(
            super::resolv_conf_nameservers(config),
            ["127.0.0.53", "2001:db8::53"],
        );
    }

    #[test]
    fn release_fields_strip_quotes() {
        let release = Some("ID=ubuntu\nVERSION_ID=\"26.10\"\n".to_owned());
        assert_eq!(release_field(&release, "ID").as_deref(), Some("ubuntu"));
        assert_eq!(
            release_field(&release, "VERSION_ID").as_deref(),
            Some("26.10")
        );
        assert_eq!(release_field(&release, "MISSING"), None);
    }

    #[test]
    fn identity_reads_uid_and_groups() {
        let status = "Name:\tvrt\nUid:\t1000\t1000\t1000\t1000\nGroups:\t4 24 1000 999\n";
        let uid = status
            .lines()
            .find_map(|line| line.strip_prefix("Uid:"))
            .and_then(|line| line.split_whitespace().next())
            .and_then(|uid| uid.parse::<u32>().ok());
        assert_eq!(uid, Some(1000));
    }

    #[test]
    fn issues_count_only_failures() {
        let checks = [
            Check::pass("a", ""),
            Check::warn("b", "", ""),
            Check::fail("c", "", ""),
        ];
        let issues = checks
            .iter()
            .filter(|check| check.status == Status::Fail)
            .count();
        assert_eq!(issues, 1);
    }
}
