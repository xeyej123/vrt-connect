use std::{io, path::Path, process::Stdio, time::Duration};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    process::Command,
    time::{sleep, timeout},
};
use vrt_config::{AppSettings, DnsMode, DomainRouting, RoutingMode, SplitMode};
use vrt_protocols::ServerProfile;

use crate::{
    CoreKind, CoreManager,
    config_gen::{GenOptions, generate_singbox_config},
    process::CoreProcess,
};

pub const SOCKET: &str = "/run/vrt-tunnel/control.sock";
const TUN: &str = "vrtvpn0";
const TABLE: &str = "42199";
const CORE_TABLE: &str = "42200";
const PRIORITY: &str = "109";
const MARK: &str = "0x565254";
const DNS_PORT: u16 = 19053;
const MAX_FRAME: usize = 128 * 1024;
const START_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Serialize, Deserialize)]
struct Request {
    version: u8,
    profile: ServerProfile,
    mtu: u32,
    ipv6: bool,
    #[serde(default)]
    split_mode: SplitMode,
    #[serde(default)]
    split_rules: Vec<vrt_config::SplitRule>,
    domain_routing: DomainRouting,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Ready {
    pub index: u32,
    pub pid: u32,
    pub secret: String,
}

#[derive(Serialize, Deserialize)]
enum Reply {
    Ready(Ready),
    Rejected,
    Stopped,
}

async fn send(stream: &mut UnixStream, message: &impl Serialize) -> io::Result<()> {
    let bytes = serde_json::to_vec(message)?;
    if bytes.len() > MAX_FRAME {
        return Err(io::Error::other("VRT request exceeds the IPC limit"));
    }
    stream.write_u32(bytes.len() as u32).await?;
    stream.write_all(&bytes).await
}

async fn receive<T: DeserializeOwned>(stream: &mut UnixStream) -> io::Result<T> {
    let len = stream.read_u32().await? as usize;
    if len == 0 || len > MAX_FRAME {
        return Err(io::Error::other("invalid VRT IPC frame size"));
    }
    let mut bytes = vec![0; len];
    stream.read_exact(&mut bytes).await?;
    Ok(serde_json::from_slice(&bytes)?)
}

pub(crate) struct Active {
    pub ready: Ready,
    stream: UnixStream,
}

impl Active {
    pub async fn connect(profile: &ServerProfile, settings: &AppSettings) -> io::Result<Self> {
        if profile.tls.insecure {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "profiles with disabled TLS verification are rejected",
            ));
        }
        // Reject settings this backend cannot honor instead of silently running
        // a different policy than the user selected.
        if !settings.tun_route_targets.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Linux TUN routes the whole system; scoped destinations are Windows-only",
            ));
        }
        if settings.preferred_core.as_deref() == Some("xray") {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Xray TUN is not implemented on Linux; select Auto or sing-box",
            ));
        }
        let compiled =
            crate::split::compile_split_rules(settings.split_mode, &settings.split_rules);
        if let Some(error) = compiled.error() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                error.to_string(),
            ));
        }

        // The socket lives beneath a root-owned runtime directory.
        let mut stream = UnixStream::connect(SOCKET).await?;
        if stream.peer_cred()?.uid() != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "unexpected VRT service owner",
            ));
        }
        let request = Request {
            version: 3,
            profile: profile.clone(),
            mtu: settings.tun_mtu,
            ipv6: settings.ipv6,
            split_mode: settings.split_mode,
            split_rules: settings.split_rules.clone(),
            domain_routing: settings.domain_routing.clone(),
        };
        let Reply::Ready(ready) = timeout(START_TIMEOUT, async {
            send(&mut stream, &request).await?;
            receive(&mut stream).await
        })
        .await??
        else {
            return Err(io::Error::other(
                "Linux TUN service rejected the connection; see service journal",
            ));
        };
        Ok(Self { ready, stream })
    }

    pub fn is_running(&self) -> bool {
        let mut byte = [0];
        matches!(self.stream.try_read(&mut byte), Err(e) if e.kind() == io::ErrorKind::WouldBlock)
    }

    pub async fn stop(mut self) -> io::Result<()> {
        timeout(START_TIMEOUT, async {
            self.stream.write_u8(1).await?;
            match receive(&mut self.stream).await? {
                Reply::Stopped => Ok(()),
                _ => Err(io::Error::other("Linux TUN rollback was not confirmed")),
            }
        })
        .await?
    }
}

async fn command(program: &str, args: &[&str], input: Option<&str>) -> io::Result<Vec<u8>> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    timeout(Duration::from_secs(5), async {
        if let Some(input) = input {
            child
                .stdin
                .take()
                .ok_or_else(|| io::Error::other("missing command input"))?
                .write_all(input.as_bytes())
                .await?;
        }
        let result = child.wait_with_output().await?;
        if result.status.success() {
            Ok(result.stdout)
        } else {
            Err(io::Error::other(format!(
                "{program} {}: {}",
                args.join(" "),
                result.status
            )))
        }
    })
    .await?
}

fn system_tool(name: &str) -> io::Result<std::path::PathBuf> {
    ["/usr/bin", "/usr/sbin", "/bin", "/sbin"]
        .iter()
        .map(|dir| Path::new(dir).join(name))
        .find(|path| path.is_file())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("missing Linux dependency: {name}"),
            )
        })
}

async fn ip(args: &[&str]) -> io::Result<Vec<u8>> {
    command(
        system_tool("ip")?.to_str().expect("system tool path"),
        args,
        None,
    )
    .await
}

async fn nft(args: &[&str], input: Option<&str>) -> io::Result<Vec<u8>> {
    command(
        system_tool("nft")?.to_str().expect("system tool path"),
        args,
        input,
    )
    .await
}

const OWNER: &str = "VRT Connect Linux Edition v1";
const NFT_TABLE: &str = "vrt_vpn";

/// A table is ours only if its owner comment matches exactly. Older nftables
/// versions omit the comment from JSON, so the caller passes the text listing.
fn table_comment_matches(comment: Option<&str>, text: &str) -> bool {
    match comment {
        Some(comment) => comment == OWNER,
        None => text.contains(&format!("comment \"{OWNER}\"")),
    }
}

/// Rules live in one privately named table. Nothing here reads, flushes or
/// replaces other tables: a foreign ruleset must survive connect/disconnect.
fn guard_script() -> String {
    format!(
        r#"
create table inet {NFT_TABLE} {{ comment "{OWNER}"; }}
add chain inet {NFT_TABLE} output {{ type filter hook output priority filter; policy drop; }}
add rule inet {NFT_TABLE} output oifname "lo" accept
add rule inet {NFT_TABLE} output oifname "{TUN}" accept
add rule inet {NFT_TABLE} output meta mark {MARK} accept
add rule inet {NFT_TABLE} output ip6 hoplimit 255 icmpv6 type {{ nd-neighbor-solicit, nd-neighbor-advert, nd-router-solicit }} accept
add chain inet {NFT_TABLE} dns {{ type nat hook output priority -105; policy accept; }}
add rule inet {NFT_TABLE} dns meta mark != {MARK} meta l4proto {{ tcp, udp }} th dport 53 redirect to :{DNS_PORT}
"#
    )
}

async fn guard() -> io::Result<()> {
    nft(&["-f", "-"], Some(&guard_script())).await?;
    Ok(())
}

async fn preflight() -> io::Result<()> {
    if !Path::new("/dev/net/tun").exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Linux TUN device is unavailable",
        ));
    }
    let links: Vec<Value> = serde_json::from_slice(&ip(&["-j", "-d", "link", "show"]).await?)?;
    for link in &links {
        let active = link["flags"]
            .as_array()
            .is_some_and(|flags| flags.iter().any(|flag| flag == "UP"));
        if link["ifname"] == TUN
            || (active
                && matches!(
                    link["linkinfo"]["info_kind"].as_str(),
                    Some("tun" | "wireguard" | "xfrm" | "vti" | "vti6")
                ))
        {
            return Err(io::Error::other(
                "an existing tunnel interface prevents safe VRT startup",
            ));
        }
    }
    for family in ["-4", "-6"] {
        let rules: Vec<Value> =
            serde_json::from_slice(&ip(&[family, "-j", "rule", "show"]).await?)?;
        let routes: Vec<Value> =
            serde_json::from_slice(&ip(&[family, "-j", "route", "show", "table", "all"]).await?)?;
        if rules.iter().any(|rule| {
            rule["priority"] == 109
                || rule["table"] == TABLE
                || rule["table"] == 42199
                || rule["table"] == CORE_TABLE
                || rule["table"] == 42200
        }) || routes.iter().any(|route| {
            route["table"] == TABLE
                || route["table"] == 42199
                || route["table"] == CORE_TABLE
                || route["table"] == 42200
        }) {
            return Err(io::Error::other(
                "VRT policy routing identifiers are already in use",
            ));
        }
    }
    Ok(())
}

// A reverse-path check for a marked core connection uses its physical local
// address even when the kernel is configured to ignore packet marks for RPF.
fn rule_sources(family: &str) -> &'static [&'static str] {
    if family == "-4" {
        &["0.0.0.0/32", "172.19.0.1/32"]
    } else {
        &["all"]
    }
}

async fn policy_rule(family: &str, action: &str, source: &str) -> io::Result<()> {
    ip(&[
        family,
        "rule",
        action,
        "pref",
        PRIORITY,
        "fwmark",
        "0x0/0xffffffff",
        "from",
        source,
        "lookup",
        TABLE,
    ])
    .await?;
    Ok(())
}

/// Families the tunnel installs routes for. With IPv6 disabled there is
/// nothing to route into the TUN; leaving it un-routed is deliberate because
/// the nftables guard drops unmarked output, so IPv6 cannot leak around an
/// IPv4-only tunnel.
fn route_families(ipv6: bool) -> &'static [&'static str] {
    if ipv6 { &["-4", "-6"] } else { &["-4"] }
}

async fn install_routes(ipv6: bool) -> io::Result<()> {
    for &family in route_families(ipv6) {
        ip(&[
            family, "route", "add", "default", "dev", TUN, "table", TABLE,
        ])
        .await?;
        for &source in rule_sources(family) {
            policy_rule(family, "add", source).await?;
        }
    }
    check_routes(ipv6).await
}

async fn check_routes(ipv6: bool) -> io::Result<()> {
    for (family, probe) in [("-4", "198.51.100.1"), ("-6", "2001:db8::1")] {
        if !route_families(ipv6).contains(&family) {
            continue;
        }
        let route: Value =
            serde_json::from_slice(&ip(&[family, "-j", "route", "get", probe]).await?)?;
        if route[0]["dev"] != TUN {
            return Err(io::Error::other("Linux selected another route"));
        }
    }
    Ok(())
}

/// Restore only resources marked by this service. systemd calls this after its cgroup stops.
pub async fn recover() -> io::Result<()> {
    let tables: Value = serde_json::from_slice(&nft(&["-j", "list", "tables"], None).await?)?;
    let entries = tables["nftables"]
        .as_array()
        .ok_or_else(|| io::Error::other("invalid nftables table list"))?;
    let Some(table) = entries
        .iter()
        .map(|entry| &entry["table"])
        .find(|table| table["name"] == NFT_TABLE && table["family"] == "inet")
    else {
        return Ok(());
    };
    // nftables before 1.0.9 omits table comments from JSON output, so fall
    // back to the text listing that always carries the comment.
    let owned = match table["comment"].as_str() {
        Some(comment) => comment == OWNER,
        None => {
            let text =
                String::from_utf8_lossy(&nft(&["list", "table", "inet", NFT_TABLE], None).await?)
                    .into_owned();
            table_comment_matches(None, &text)
        }
    };
    if !owned {
        return Err(io::Error::other(
            "refusing to alter an nftables table not owned by VRT",
        ));
    }
    let links: Vec<Value> = serde_json::from_slice(&ip(&["-j", "link", "show"]).await?)?;
    if links.iter().any(|link| link["ifname"] == TUN) {
        return Err(io::Error::other(
            "refusing rollback while the VRT interface is still open",
        ));
    }
    for family in ["-4", "-6"] {
        let rules: Vec<Value> =
            serde_json::from_slice(&ip(&[family, "-j", "rule", "show"]).await?)?;
        for &source in rule_sources(family) {
            let expected = source.strip_suffix("/32").unwrap_or(source);
            if rules.iter().any(|rule| {
                rule["priority"] == 109
                    && rule["table"] == TABLE
                    && (rule["src"] == expected || rule["src"] == source)
                    && rule["fwmark"] == "0"
                    && rule.get("not").is_none()
                    && rule.get("fwmask").is_none()
            }) {
                policy_rule(family, "del", source).await?;
            }
        }
    }
    let rules: Vec<Value> = serde_json::from_slice(&ip(&["-6", "-j", "rule", "show"]).await?)?;
    for rule in rules.iter().filter(|rule| {
        rule["oif"] == TUN && rule["table"] == CORE_TABLE && rule.get("oif_detached").is_some()
    }) {
        let priority = rule["priority"]
            .as_u64()
            .ok_or_else(|| io::Error::other("missing TUN rule priority"))?
            .to_string();
        let table = rule["table"]
            .as_str()
            .filter(|table| table.bytes().all(|byte| byte.is_ascii_digit()))
            .ok_or_else(|| io::Error::other("invalid TUN route table"))?;
        ip(&[
            "-6", "rule", "del", "pref", &priority, "oif", TUN, "lookup", table,
        ])
        .await?;
    }
    nft(&["delete", "table", "inet", NFT_TABLE], None).await?;
    Ok(())
}

fn config(request: &Request, secret: &str) -> io::Result<Value> {
    if request.version != 3 || request.profile.tls.insecure || !(1280..=9000).contains(&request.mtu)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid Linux TUN request",
        ));
    }
    let split = crate::split::compile_split_rules(request.split_mode, &request.split_rules);
    if let Some(error) = split.error() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            error.to_string(),
        ));
    }
    let options = GenOptions {
        routing_mode: RoutingMode::Tun,
        dns_mode: DnsMode::Vpn,
        tun_mtu: request.mtu,
        ipv6: request.ipv6,
        domain_routing: request.domain_routing.clone(),
        split,
        ..GenOptions::default()
    };
    let mut config = generate_singbox_config(&request.profile, &options)
        .map_err(|_| io::Error::other("unsupported Linux TUN profile"))?;
    config["log"] = json!({"disabled": true});
    config["experimental"]["cache_file"]["enabled"] = false.into();
    config["experimental"]["clash_api"]["secret"] = secret.into();
    config["inbounds"]
        .as_array_mut()
        .expect("generated inbounds")
        .truncate(1);
    let tun = &mut config["inbounds"][0];
    tun["interface_name"] = TUN.into();
    tun["auto_route"] = false.into();
    tun["iproute2_table_index"] = 42200.into();
    tun["strict_route"] = false.into();
    tun["stack"] = "gvisor".into();
    for (tag, address) in [("dns-v4", "127.0.0.1"), ("dns-v6", "::1")] {
        config["inbounds"]
            .as_array_mut()
            .expect("generated inbounds")
            .push(json!({
                "type": "direct", "tag": tag, "listen": address, "listen_port": DNS_PORT,
                "override_address": address, "override_port": 53
            }));
    }
    if !request.domain_routing.enabled {
        config["dns"] = json!({
            "servers": [
                {"type":"https","tag":"dns-direct","server":"1.1.1.1"},
                {"type":"https","tag":"vpn-dns","server":"1.1.1.1","detour":"proxy"}
            ],
            "final":"vpn-dns"
        });
        config["route"]["default_domain_resolver"] = "dns-direct".into();
    } else {
        config["dns"]["servers"][1] = json!({
            "type":"https","tag":"dns-direct","server":"1.1.1.1"
        });
    }
    let route = config["route"].as_object_mut().expect("generated route");
    route.remove("auto_detect_interface");
    route.insert("default_mark".into(), json!(0x565254));
    let rules = route
        .get_mut("rules")
        .and_then(Value::as_array_mut)
        .expect("generated route rules");
    // Keep the generated private-range exception: local networks stay
    // reachable by default, matching the Windows Edition, while the split
    // policy decides everything else.
    rules.insert(
        0,
        json!({"inbound":["dns-v4","dns-v6"],"action":"hijack-dns"}),
    );
    rules.insert(
        1,
        json!({"inbound":"tun-in","port":53,"action":"hijack-dns"}),
    );
    Ok(config)
}

async fn index() -> io::Result<u32> {
    let data = ip(&["-j", "link", "show", "dev", TUN]).await?;
    let data: Value = serde_json::from_slice(&data)?;
    data[0]["ifindex"]
        .as_u64()
        .and_then(|i| u32::try_from(i).ok())
        .ok_or_else(|| io::Error::other("missing Linux TUN index"))
}

async fn serve(stream: &mut UnixStream, engine: &Path) -> io::Result<()> {
    let request = timeout(Duration::from_secs(3), receive(stream)).await??;
    // Generate a per-connection Clash API credential from the kernel RNG.
    let secret = tokio::fs::read_to_string("/proc/sys/kernel/random/uuid").await?;
    let secret = secret.trim().to_owned();
    let config = config(&request, &secret)?;
    let bytes = serde_json::to_vec(&config)?;
    CoreManager::validate_input(CoreKind::SingBox, engine, Some(&bytes), None)
        .await
        .map_err(io::Error::other)?;
    preflight().await?;
    guard().await?;
    let mut core = match CoreProcess::spawn_with_config(
        engine,
        &["run", "-c", "stdin"],
        Path::new("/"),
        &bytes,
    )
    .await
    {
        Ok(core) => core,
        Err(error) => {
            recover().await?;
            return Err(io::Error::other(error));
        }
    };
    let prepared = async {
        let index = index().await?;
        install_routes(request.ipv6).await?;
        let pid = core
            .pid()
            .ok_or_else(|| io::Error::other("core has no process ID"))?;
        Ok::<_, io::Error>(Ready { index, pid, secret })
    }
    .await;
    let ready = match prepared {
        Ok(ready) => ready,
        Err(error) => {
            core.stop().await.map_err(io::Error::other)?;
            recover().await?;
            return Err(error);
        }
    };
    let outcome = async {
        send(stream, &Reply::Ready(ready)).await?;
        loop {
            tokio::select! {
                result = stream.read_u8() => {
                    return if matches!(result, Ok(1)) {
                        Ok(())
                    } else {
                        Err(io::Error::other("VRT client disconnected unexpectedly"))
                    };
                }
                () = sleep(Duration::from_secs(2)) => {
                    if !core.is_running() {
                        return Err(io::Error::other("sing-box exited"));
                    }
                    check_routes(request.ipv6).await?;
                }
            }
        }
    }
    .await;
    core.stop().await.map_err(io::Error::other)?;
    recover().await?;
    outcome?;
    send(stream, &Reply::Stopped).await
}

fn notify_systemd(message: &str) -> io::Result<()> {
    use std::os::{
        linux::net::SocketAddrExt,
        unix::{
            ffi::OsStrExt,
            net::{SocketAddr, UnixDatagram},
        },
    };
    let Some(address) = std::env::var_os("NOTIFY_SOCKET") else {
        return Ok(());
    };
    let socket = UnixDatagram::unbound()?;
    let destination = if let Some(name) = address.as_bytes().strip_prefix(b"@") {
        SocketAddr::from_abstract_name(name)?
    } else {
        SocketAddr::from_pathname(address)?
    };
    socket.send_to_addr(message.as_bytes(), &destination)?;
    Ok(())
}

/// Prefer the configured engine, but fall back to the highest packaged
/// sing-box version so a core upgrade does not require editing the unit's
/// default path.
fn discover_engine(packaged_root: &Path, requested: &Path) -> io::Result<std::path::PathBuf> {
    if requested.is_file() {
        return Ok(requested.to_path_buf());
    }
    let mut versions: Vec<std::path::PathBuf> = std::fs::read_dir(packaged_root)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_dir())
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
        .map(|version| version.join("sing-box"))
        .find(|path| path.is_file())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "sing-box core not found at {} or under {}",
                    requested.display(),
                    packaged_root.display()
                ),
            )
        })
}

/// Run under the system service account. Socket directory permissions grant access.
pub async fn daemon(socket: &Path, engine: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let engine = discover_engine(Path::new("/usr/lib/vrt-connect/cores/sing-box"), engine)?;
    let listener = UnixListener::bind(socket)?;
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o660))?;
    notify_systemd("READY=1")?;
    let service = async {
        loop {
            let (mut stream, _) = listener.accept().await?;
            match serve(&mut stream, &engine).await {
                Ok(()) => {}
                Err(error) => {
                    // Return only an error category to the client. Never log the request.
                    eprintln!("VRT TUN: {error}");
                    let _ =
                        timeout(Duration::from_secs(1), send(&mut stream, &Reply::Rejected)).await;
                }
            }
        }
    };
    let watchdog = async {
        loop {
            sleep(Duration::from_secs(5)).await;
            notify_systemd("WATCHDOG=1")?;
        }
    };
    tokio::select! {
        result = service => result,
        result = watchdog => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vrt_config::{RouteAction, SplitRule};

    fn request(ipv6: bool, mode: SplitMode, rules: Vec<SplitRule>) -> Request {
        Request {
            version: 3,
            profile: vrt_protocols::uri::parse_uri("socks://127.0.0.1:1080#tun-test").unwrap(),
            mtu: 1420,
            ipv6,
            split_mode: mode,
            split_rules: rules,
            domain_routing: DomainRouting::default(),
        }
    }

    fn rule(path: &str, action: RouteAction) -> SplitRule {
        SplitRule {
            path: path.into(),
            action,
            enabled: true,
            include_children: false,
            label: None,
        }
    }

    async fn rejection(profile: &ServerProfile, settings: &AppSettings) -> io::Error {
        match Active::connect(profile, settings).await {
            Ok(_) => panic!("connection must be refused"),
            Err(error) => error,
        }
    }

    #[tokio::test]
    async fn linux_rejects_unimplemented_tun_modes_before_connecting() {
        let profile = vrt_protocols::uri::parse_uri("socks://127.0.0.1:1080#t").unwrap();
        let mut settings = AppSettings {
            preferred_core: Some("xray".into()),
            ..Default::default()
        };

        let error = rejection(&profile, &settings).await;
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        assert!(error.to_string().contains("Xray TUN"));

        settings.preferred_core = None;
        settings.tun_route_targets = vec!["1.1.1.1".parse().unwrap()];
        let error = rejection(&profile, &settings).await;
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        assert!(error.to_string().contains("whole system"));

        settings.tun_route_targets.clear();
        let mut insecure = profile.clone();
        insecure.tls.insecure = true;
        let error = rejection(&insecure, &settings).await;
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn generated_config_carries_tun_identity_and_application_rules() {
        let parsed = config(
            &request(
                true,
                SplitMode::Include,
                vec![rule("/opt/app/bin/app", RouteAction::Tunnel)],
            ),
            "secret",
        )
        .unwrap();
        assert_eq!(parsed["inbounds"][0]["interface_name"], "vrtvpn0");
        assert_eq!(parsed["inbounds"][0]["mtu"], 1420);
        assert_eq!(parsed["inbounds"][0]["auto_route"], false);
        let rules = parsed["route"]["rules"].as_array().unwrap();
        assert!(
            rules.iter().any(|rule| rule["process_path_regex"][0]
                .as_str()
                .is_some_and(|pattern| pattern == "^/opt/app/bin/app$")),
            "application rule must reach the daemon config"
        );
        assert_eq!(parsed["experimental"]["clash_api"]["secret"], "secret");
    }

    #[test]
    fn packaged_engine_is_discovered_when_the_unit_path_is_stale() {
        let root = std::env::temp_dir().join(format!("vrt-engine-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for version in ["1.9.0", "1.14.6", "1.15.0"] {
            let directory = root.join(version);
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(directory.join("sing-box"), b"binary").unwrap();
        }
        let missing = root.join("does-not-exist");
        assert_eq!(
            discover_engine(&root, &missing).unwrap(),
            root.join("1.15.0/sing-box")
        );
        assert_eq!(
            discover_engine(&root, &root.join("1.14.6/sing-box")).unwrap(),
            root.join("1.14.6/sing-box")
        );
        assert!(discover_engine(&root.join("empty"), &missing).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn ipv6_disabled_installs_ipv4_routes_only() {
        assert_eq!(route_families(true), ["-4", "-6"]);
        assert_eq!(route_families(false), ["-4"]);
    }

    #[test]
    fn ipv6_toggle_controls_tun_addresses() {
        let dual = config(&request(true, SplitMode::Exclude, Vec::new()), "s").unwrap();
        let v4 = config(&request(false, SplitMode::Exclude, Vec::new()), "s").unwrap();
        let addresses = |value: &Value| value["inbounds"][0]["address"].to_string();
        assert!(addresses(&dual).contains("fdfe:dcba:9876"));
        assert!(!addresses(&v4).contains("fdfe:dcba:9876"));
    }

    /// Validate the daemon's post-processed config with the real sing-box
    /// checker. Skips when the core is not downloaded (CI without cores).
    #[tokio::test]
    async fn daemon_config_passes_the_core_checker() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let manager = CoreManager::discover(&root, std::env::temp_dir());
        let Some(engine) = manager.singbox_exe.clone() else {
            eprintln!("sing-box not present; skipping");
            return;
        };
        let parsed = config(
            &request(
                true,
                SplitMode::Include,
                vec![rule("/opt/app/bin/app", RouteAction::Block)],
            ),
            "secret",
        )
        .unwrap();
        let bytes = serde_json::to_vec(&parsed).unwrap();
        CoreManager::validate_input(CoreKind::SingBox, &engine, Some(&bytes), None)
            .await
            .expect("daemon config must be accepted by sing-box");
    }

    #[test]
    fn table_ownership_accepts_json_and_text_forms() {
        assert!(table_comment_matches(Some(OWNER), ""));
        assert!(!table_comment_matches(Some("someone else"), ""));
        // nftables 1.0.2 JSON has no comment; the text listing does.
        let text = format!("table inet vrt_vpn {{\n\tcomment \"{OWNER}\"\n}}\n");
        assert!(table_comment_matches(None, &text));
        assert!(!table_comment_matches(
            None,
            "table inet vrt_vpn {\n\tcomment \"another tool\"\n}"
        ));
        assert!(!table_comment_matches(None, "table inet vrt_vpn {\n}"));
    }

    #[test]
    fn firewall_rules_are_namespaced_and_never_flush_foreign_tables() {
        let script = guard_script();
        assert!(script.contains("create table inet vrt_vpn"));
        assert!(script.contains(OWNER));
        for forbidden in ["flush ruleset", "delete table inet filter", "nft flush"] {
            assert!(
                !script.contains(forbidden),
                "guard must not touch foreign state: {forbidden}"
            );
        }
        // DNS is redirected only for unmarked traffic, so the core's own
        // resolution and marked sockets are not looped back.
        assert!(script.contains("meta mark != 0x565254"));
        assert!(script.contains("redirect to :19053"));
    }

    #[test]
    fn invalid_requests_are_rejected() {
        let mut bad_version = request(true, SplitMode::Exclude, Vec::new());
        bad_version.version = 2;
        assert!(config(&bad_version, "s").is_err());

        let mut bad_mtu = request(true, SplitMode::Exclude, Vec::new());
        bad_mtu.mtu = 64;
        assert!(config(&bad_mtu, "s").is_err());

        // Relative paths cannot be matched against /proc/<pid>/exe.
        let bad_rule = request(
            true,
            SplitMode::Include,
            vec![rule("relative/app", RouteAction::Tunnel)],
        );
        assert!(config(&bad_rule, "s").is_err());
    }
}
