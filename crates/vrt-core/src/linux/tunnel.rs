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
        if profile.tls.insecure
            || settings.split_mode != SplitMode::Exclude
            || settings.split_rules.iter().any(|rule| rule.enabled)
            || !settings.ipv6
            || !settings.tun_route_targets.is_empty()
            || settings.preferred_core.as_deref() == Some("xray")
        {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "unsupported Linux TUN settings",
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
            version: 2,
            profile: profile.clone(),
            mtu: settings.tun_mtu,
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

async fn guard() -> io::Result<()> {
    let filter = format!(
        r#"
create table inet vrt_vpn {{ comment "{OWNER}"; }}
add chain inet vrt_vpn output {{ type filter hook output priority filter; policy drop; }}
add rule inet vrt_vpn output oifname "lo" accept
add rule inet vrt_vpn output oifname "{TUN}" accept
add rule inet vrt_vpn output meta mark {MARK} accept
add rule inet vrt_vpn output ip6 hoplimit 255 icmpv6 type {{ nd-neighbor-solicit, nd-neighbor-advert, nd-router-solicit }} accept
add chain inet vrt_vpn dns {{ type nat hook output priority -105; policy accept; }}
add rule inet vrt_vpn dns meta mark != {MARK} meta l4proto {{ tcp, udp }} th dport 53 redirect to :{DNS_PORT}
"#
    );
    nft(&["-f", "-"], Some(&filter)).await?;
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

async fn install_routes() -> io::Result<()> {
    for family in ["-4", "-6"] {
        ip(&[
            family, "route", "add", "default", "dev", TUN, "table", TABLE,
        ])
        .await?;
        for &source in rule_sources(family) {
            policy_rule(family, "add", source).await?;
        }
    }
    check_routes().await
}

async fn check_routes() -> io::Result<()> {
    for (family, probe) in [("-4", "198.51.100.1"), ("-6", "2001:db8::1")] {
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
        .find(|table| table["name"] == "vrt_vpn" && table["family"] == "inet")
    else {
        return Ok(());
    };
    if table["comment"] != OWNER {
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
    nft(&["delete", "table", "inet", "vrt_vpn"], None).await?;
    Ok(())
}

fn config(request: &Request, secret: &str) -> io::Result<Value> {
    if request.version != 2 || request.profile.tls.insecure || !(1280..=9000).contains(&request.mtu)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid Linux TUN request",
        ));
    }
    let options = GenOptions {
        routing_mode: RoutingMode::Tun,
        dns_mode: DnsMode::Vpn,
        tun_mtu: request.mtu,
        domain_routing: request.domain_routing.clone(),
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
    rules.retain(|rule| rule["ip_is_private"] != true);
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
        install_routes().await?;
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
                    check_routes().await?;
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

/// Run under the system service account. Socket directory permissions grant access.
pub async fn daemon(socket: &Path, engine: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let listener = UnixListener::bind(socket)?;
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o660))?;
    notify_systemd("READY=1")?;
    let service = async {
        loop {
            let (mut stream, _) = listener.accept().await?;
            match serve(&mut stream, engine).await {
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
