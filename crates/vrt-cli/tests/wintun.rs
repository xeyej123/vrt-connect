//! Run explicitly on Windows with the installed service and an imported profile.
#![cfg(windows)]

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use hyper_util::client::legacy::connect::HttpInfo;
use vrt_config::{AppSettings, RouteAction, SplitRule, Storage};
use vrt_network_windows::dns_guard::{DnsGuardObjects, active_objects};
use vrt_network_windows::routes::route_interface;
use vrt_network_windows::service::{TunnelReady, TunnelRequest, start_tunnel};
use vrt_subscriptions::SubscriptionStore;

#[path = "support/wintun_capture.rs"]
mod wintun_capture;

const HOST: &str = "one.one.one.one";
const URL: &str = "https://one.one.one.one/cdn-cgi/trace";
const ACTIVE_DNS_GUARD: DnsGuardObjects = DnsGuardObjects {
    filters: 4,
    sublayers: 1,
};

#[test]
#[ignore = "read-only WFP snapshot for the elevated offline watchdog"]
fn wintun_wfp_snapshot() -> Result<()> {
    eprintln!("VRT_WFP={}", serde_json::to_string(&active_objects()?)?);
    Ok(())
}

#[tokio::test]
#[ignore = "full system routing; run only under the offline watchdog"]
async fn wintun_offline_full() -> Result<()> {
    let report = std::path::PathBuf::from(
        std::env::var_os("VRT_OFFLINE_REPORT").context("offline report missing")?,
    );
    let endpoints: [IpAddr; 2] = ["1.0.0.1".parse()?, "2606:4700:4700::1001".parse()?];
    async fn public_address(ip: IpAddr) -> Result<(IpAddr, SocketAddr)> {
        let (_client, response) = request(ip).await?;
        verify_https_peer(&response, ip)?;
        let local = response
            .extensions()
            .get::<HttpInfo>()
            .context("missing local TCP endpoint")?
            .local_addr();
        Ok((trace_address(response).await?, local))
    }
    if std::env::var_os("VRT_OFFLINE_BASELINE").is_some() {
        let addresses = [
            public_address(endpoints[0])
                .await
                .ok()
                .map(|result| result.0),
            public_address(endpoints[1])
                .await
                .ok()
                .map(|result| result.0),
        ];
        std::fs::write(
            report.join("baseline-egress.json"),
            serde_json::to_vec_pretty(&addresses)?,
        )?;
        ensure!(addresses[0].is_some(), "baseline IPv4 request failed");
        return Ok(());
    }
    let nonce = std::env::var("VRT_OFFLINE_DNS_LABEL").context("offline DNS label missing")?;
    ensure!(
        nonce.len() == 36
            && nonce.starts_with("vrt-")
            && nonce[4..].bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid test DNS label"
    );
    let before: [Option<IpAddr>; 2] =
        serde_json::from_slice(&std::fs::read(report.join("baseline-egress.json"))?)?;
    ensure!(
        active_objects()? == DnsGuardObjects::default(),
        "existing VRT DNS guard objects"
    );
    let original = endpoints.map(|ip| route_interface(ip).ok());
    let settings = AppSettings::default();
    let tunnel = start_tunnel(TunnelRequest {
        profile: test_profile()?,
        // Older clients sent System when using the default. The service must
        // keep this request's application lookups on the full tunnel as well.
        dns: vrt_config::DnsMode::System,
        doh_server: settings.doh_server,
        split: settings.split_mode,
        rules: Vec::new(),
        domain_routing: Default::default(),
        ipv6: true,
        mtu: 1500,
        scoped: Vec::new(),
        probe_diagnostics: false,
        bypass_local_network: false,
    })
    .await?;
    let wfp_active = active_objects()?;
    ensure!(
        wfp_active == ACTIVE_DNS_GUARD,
        "expected four DNS filters and one sublayer while the full tunnel is active"
    );
    let selected = endpoints.map(|ip| route_interface(ip).ok());
    std::fs::write(report.join("full.ready"), [])?;
    let capture_ready = report.join("capture.ready");
    let capture_setup = tokio::time::timeout(Duration::from_secs(15), async {
        while !capture_ready.is_file() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    if capture_setup.is_err() {
        tunnel.stop().await?;
        anyhow::bail!("the test controller did not acknowledge the capture setup");
    }
    let (v4, v6, known_dns, leak_probe) = tokio::join!(
        public_address(endpoints[0]),
        public_address(endpoints[1]),
        tokio::time::timeout(
            Duration::from_secs(9),
            tokio::net::lookup_host(("example.com.", 443))
        ),
        async {
            // This unique name normally returns NXDOMAIN. Its on-wire label
            // lets the independent capture distinguish it from background DNS.
            tokio::time::timeout(
                Duration::from_secs(9),
                tokio::net::lookup_host((format!("{nonce}.example.com."), 443)),
            )
            .await
        },
    );
    let known_dns = match known_dns {
        Ok(Ok(mut addresses)) => addresses.next().is_some(),
        _ => false,
    };
    let unique_dns = match leak_probe {
        Ok(Ok(_)) => serde_json::json!({ "status": "resolved" }),
        Ok(Err(error)) => serde_json::json!({
            "status": "resolver_error", "windows_code": error.raw_os_error()
        }),
        Err(_) => serde_json::json!({ "status": "timed_out" }),
    };
    let interface = tunnel.ready.interface_index;
    let answers = [&v4, &v6].map(|result| result.as_ref().ok().map(|result| result.0));
    let sockets = [&v4, &v6].map(|result| result.as_ref().ok().map(|result| result.1));
    // Keep both routes and the DNS filters installed until PktMon has
    // actually stopped. An acknowledgement is required even on failure.
    std::fs::write(report.join("capture.stop-request"), [])?;
    let completion = tokio::time::timeout(Duration::from_secs(18), async {
        loop {
            match std::fs::read_to_string(report.join("capture.stopped")) {
                Ok(result) => break Ok::<_, std::io::Error>(result),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(error) => break Err(error),
            }
        }
    })
    .await;
    let tunnel_alive = tunnel.is_running();
    let wfp_at_capture_stop = active_objects();
    let stop = tunnel.stop().await;
    let wfp_at_capture_stop = wfp_at_capture_stop?;
    let wfp_after = active_objects()?;
    let after = endpoints.map(|ip| route_interface(ip).ok());
    let ipv4_differs = answers[0]
        .zip(before[0])
        .is_some_and(|(actual, baseline)| actual != baseline);
    let ipv6_matches_baseline = answers[1].is_some() && answers[1] == before[1];
    std::fs::write(
        report.join("full-tun.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "pre_test_interfaces":original,"tunnel_interfaces":selected,"after_stop_interfaces":after,
            "wintun_interface":interface, "tunnel_alive_before_stop":tunnel_alive,
            "ipv4":v4.as_ref().map(|result| result.0).map_err(|e| format!("{e:#}")),
            "ipv6":v6.as_ref().map(|result| result.0).map_err(|e| format!("{e:#}")),
            "https_local_sockets":sockets,
            "capture_stopped_before_tunnel": tunnel_alive && wfp_at_capture_stop == ACTIVE_DNS_GUARD
                && matches!(&completion, Ok(Ok(result)) if result == "stopped"),
            "wfp_active":wfp_active, "wfp_at_capture_stop":wfp_at_capture_stop, "wfp_after_stop":wfp_after,
            "ipv4_differs_from_baseline":ipv4_differs, "ipv6_matches_baseline":ipv6_matches_baseline,
            "system_dns_resolved":known_dns,"unique_dns":unique_dns,
            "stop":stop.as_ref().map_err(ToString::to_string)
        }))?,
    )?;
    stop?;
    ensure!(
        wfp_after == DnsGuardObjects::default(),
        "VRT DNS filter objects remain after normal stop"
    );
    let capture_status = completion.context("capture shutdown was not acknowledged")??;
    ensure!(
        matches!(capture_status.as_str(), "stopped" | "not-started"),
        "PktMon did not complete a capture while the tunnel was active"
    );
    ensure!(
        wfp_at_capture_stop == ACTIVE_DNS_GUARD,
        "the DNS guard disappeared while the tunnel was active"
    );
    ensure!(
        tunnel_alive,
        "the service stopped during the traffic probes"
    );
    ensure!(
        original == after,
        "routes after stop differ from the baseline"
    );
    ensure!(
        selected == [Some(interface); 2] && selected[0] != original[0],
        "both address families were not selected through Wintun"
    );
    ensure!(
        ipv4_differs && !ipv6_matches_baseline,
        "public source address did not verify the expected tunnel egress"
    );
    ensure!(known_dns, "system DNS could not resolve the control name");
    ensure!(sockets[0].is_some_and(|socket| socket.ip() == "172.27.251.1".parse::<IpAddr>().unwrap())
        && sockets[1].is_some_and(|socket| socket.ip() == "fd37:8b63:7b19::1".parse::<IpAddr>().unwrap()),
        "the HTTPS sockets did not use the expected Wintun source addresses");
    v4?;
    v6?;
    Ok(())
}

fn test_profile() -> Result<vrt_protocols::ServerProfile> {
    let root = Storage::open_default()?;
    let profiles = SubscriptionStore::open(&root.subscriptions_dir())?.all_servers();
    let number = std::env::var("VRT_TEST_PROFILE")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(1);
    number
        .checked_sub(1)
        .and_then(|i| profiles.get(i))
        .cloned()
        .context("test profile missing")
}

async fn request(ip: IpAddr) -> Result<(reqwest::Client, reqwest::Response)> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(9))
        .resolve(HOST, SocketAddr::new(ip, 443))
        .build()?;
    let response = client.get(URL).send().await?;
    Ok((client, response))
}

fn verify_https_peer(response: &reqwest::Response, ip: IpAddr) -> Result<()> {
    ensure!(
        response.remote_addr() == Some(SocketAddr::new(ip, 443)),
        "HTTPS peer mismatch: expected {ip}, observed {:?}",
        response.remote_addr()
    );
    Ok(())
}

async fn trace_address(response: reqwest::Response) -> Result<IpAddr> {
    response
        .error_for_status()?
        .text()
        .await?
        .lines()
        .find_map(|line| {
            line.strip_prefix("ip=")
                .and_then(|value| value.parse().ok())
        })
        .context("public endpoint response did not include an address")
}

fn assert_split_egress(action: RouteAction, baseline: IpAddr, egress: IpAddr) -> Result<()> {
    match action {
        RouteAction::Direct => ensure!(baseline == egress, "DIRECT changed the public egress"),
        RouteAction::Tunnel => {
            ensure!(baseline != egress, "TUNNEL used the baseline public egress")
        }
        RouteAction::Block => anyhow::bail!("BLOCK received an HTTP response"),
    }
    Ok(())
}

async fn observed_chain(
    ready: &TunnelReady,
    address: &str,
    outbound: &str,
    path: &str,
) -> Result<()> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(4))
        .build()?;
    let data: serde_json::Value = client
        .get(format!(
            "http://127.0.0.1:{}/connections",
            ready.metrics_port
        ))
        .bearer_auth(&ready.metrics_secret)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let connections = data["connections"]
        .as_array()
        .context("no connection list")?;
    let core_path =
        std::path::PathBuf::from(std::env::var_os("ProgramFiles").context("ProgramFiles missing")?)
            .join(r"VRT Connect Service\sing-box.exe");
    let core_path = core_path.to_str().context("invalid core executable path")?;
    let mut expected = false;
    let mut recaptured_core = false;
    for connection in connections {
        let metadata = &connection["metadata"];
        let destination = metadata["destinationIP"].as_str().unwrap_or("");
        if destination != address {
            continue;
        }
        let process = metadata["processPath"]
            .as_str()
            .or_else(|| metadata["process"].as_str());
        let chain = connection["chains"]
            .as_array()
            .context("missing outbound chain")?;
        let app = process.is_some_and(|p| p.eq_ignore_ascii_case(path));
        let core = process.is_some_and(|p| p.eq_ignore_ascii_case(core_path));
        eprintln!(
            "connection to {address}: chains={chain:?}, owner_path_matches={app}, owner_is_core={core}, source={}",
            metadata["sourceIP"].as_str().unwrap_or("unavailable"),
        );
        recaptured_core |= core;
        expected |= app && chain.iter().any(|part| part.as_str() == Some(outbound));
    }
    ensure!(
        !recaptured_core,
        "a VRT core socket was recaptured by Wintun"
    );
    ensure!(
        expected,
        "did not observe {outbound} for the real TCP connection"
    );
    Ok(())
}

async fn split_diagnostics(port: u16, secret: String, address: IpAddr) -> Result<()> {
    let client = reqwest::Client::builder().no_proxy().build()?;
    let mut stream = client
        .get(format!("http://127.0.0.1:{port}/logs?level=debug"))
        .bearer_auth(secret)
        .send()
        .await?
        .error_for_status()?;
    let mut pending = Vec::new();
    let mut traces = std::collections::BTreeMap::<u32, (bool, Vec<String>)>::new();
    let messages: Vec<_> = [
        10013, 10022, 10049, 10050, 10051, 10052, 10053, 10054, 10060, 10061, 10064, 10065, 1231,
        1232,
    ]
    .into_iter()
    .map(|code| {
        let text = std::io::Error::from_raw_os_error(code).to_string();
        let message = text
            .split(" (os error ")
            .next()
            .unwrap_or(&text)
            .trim_end_matches('.')
            .to_lowercase();
        (code, message)
    })
    .collect();
    let target = format!("inbound connection to {address}:443");
    while let Some(chunk) = stream.chunk().await? {
        ensure!(
            pending.len() + chunk.len() <= 64 * 1024,
            "oversized core diagnostic frame"
        );
        pending.extend_from_slice(&chunk);
        while let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
            let entry = serde_json::from_slice::<serde_json::Value>(&pending[..end]);
            pending.drain(..=end);
            let Ok(entry) = entry else { continue };
            let Some(message) = entry["payload"].as_str() else {
                continue;
            };
            let Some((header, body)) = message
                .strip_prefix('[')
                .and_then(|msg| msg.split_once("] "))
            else {
                continue;
            };
            let Some(id) = header
                .split_whitespace()
                .next()
                .and_then(|id| id.parse::<u32>().ok())
            else {
                continue;
            };
            if body.contains("router: pre-match[0]") {
                eprintln!("split core: recaptured core SYN rejected before accept");
            }
            // Store and print only a fixed vocabulary. No core payload or
            // server/user identifier is copied into the report.
            let event = if body.contains("router: failed to search process:") {
                Some("owner lookup failed")
            } else if body.contains("router: found process path:") {
                Some("owner found")
            } else if body.contains("router: match[0]") {
                Some("core loop rejected")
            } else if body.contains("router: match[4]") {
                Some("application rule matched")
            } else if body.contains("router: match[5]") {
                Some("unattributed connection rejected")
            } else if body.contains("connection: open connection") && entry["type"] == "error" {
                Some(if body.contains("setsockopt:") {
                    "outbound failed setting the socket interface"
                } else if body.contains("bind:") {
                    "outbound failed binding the source address"
                } else if body.contains("connectex:") {
                    if body.contains("forbidden") || body.contains("Р·Р°РїСЂРµС‰") {
                        "outbound ConnectEx denied by network policy"
                    } else if body.contains("requested address")
                        || body.contains("С‚СЂРµР±СѓРµРјС‹Р№ Р°РґСЂРµСЃ")
                    {
                        "outbound ConnectEx source address invalid"
                    } else {
                        "outbound ConnectEx failed"
                    }
                } else if body.contains("loopback connection to TUN range") {
                    "outbound refused a TUN loop"
                } else {
                    "outbound connection failed"
                })
            } else {
                None
            };
            let event = event.map(|category| {
                let normalized = body.to_lowercase();
                if let Some((code, _)) = messages
                    .iter()
                    .find(|(_, message)| normalized.contains(message.as_str()))
                {
                    format!("{category} (Windows {code})")
                } else if normalized.contains("target machine actively refused it") {
                    format!("{category} (Windows 10061)")
                } else {
                    category.to_owned()
                }
            });
            if traces.len() < 256 || traces.contains_key(&id) {
                let (matched, history) = traces.entry(id).or_default();
                if body.contains(&target) && !*matched {
                    *matched = true;
                    for event in history.iter() {
                        eprintln!("split core: {event}");
                    }
                    history.clear();
                }
                if let Some(event) = event {
                    if *matched {
                        eprintln!("split core: {event}");
                    } else if history.len() < 12 {
                        history.push(event);
                    }
                }
            }
        }
    }
    Ok(())
}

#[tokio::test]
#[ignore = "adds a temporary host route through the actual Windows service"]
async fn wintun_ipv4_application_routes_and_rollback() -> Result<()> {
    let profile = test_profile()?;
    let ip: IpAddr = "1.0.0.1".parse()?;
    let baseline_index = route_interface(ip)?;
    let (_, baseline) = request(ip).await?;
    verify_https_peer(&baseline, ip)?;
    let baseline = trace_address(baseline).await?;
    let path = std::env::current_exe()?
        .to_str()
        .context("test executable path")?
        .to_owned();
    let mut failures = Vec::new();
    for action in [RouteAction::Direct, RouteAction::Block, RouteAction::Tunnel] {
        let settings = AppSettings {
            split_rules: vec![SplitRule {
                path: path.clone(),
                enabled: true,
                action,
                include_children: false,
                label: None,
            }],
            ..Default::default()
        };
        let tunnel = start_tunnel(TunnelRequest {
            profile: profile.clone(),
            dns: settings.dns_mode,
            doh_server: settings.doh_server,
            split: settings.split_mode,
            rules: settings.split_rules,
            domain_routing: Default::default(),
            ipv6: settings.ipv6,
            mtu: settings.tun_mtu,
            scoped: vec![ip],
            probe_diagnostics: true,
            bypass_local_network: false,
        })
        .await?;
        let diagnostics = tokio::spawn(split_diagnostics(
            tunnel.ready.metrics_port,
            tunnel.ready.metrics_secret.clone(),
            ip,
        ));
        let result = async {
            ensure!(
                tunnel.ready.interface_index == route_interface(ip)?,
                "Windows is not selecting the VRT interface"
            );
            let mut response = request(ip).await;
            // Windows process ownership can be transient during a new flow.
            // The service deliberately rejects unattributed packets. Probe
            // a few independent connections and require all BLOCK attempts
            // to fail, while expecting an attributed success for other rules.
            for attempt in 1..3 {
                if response.is_ok() {
                    break;
                }
                if let Err(error) = &response {
                    eprintln!("{action:?} attempt {attempt}: {error:#}");
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
                response = request(ip).await;
            }
            ensure!(tunnel.is_running(), "TUN session exited during the probe");
            ensure!(
                tunnel.ready.interface_index == route_interface(ip)?,
                "host route disappeared during the probe"
            );
            match action {
                RouteAction::Block => {
                    ensure!(response.is_err(), "BLOCK received an HTTP response");
                }
                RouteAction::Direct | RouteAction::Tunnel => {
                    let (_client, response) =
                        response.with_context(|| format!("{action:?} HTTP request failed"))?;
                    verify_https_peer(&response, ip)?;
                    let outbound = if action == RouteAction::Direct {
                        "direct"
                    } else {
                        "proxy"
                    };
                    observed_chain(&tunnel.ready, &ip.to_string(), outbound, &path).await?;
                    let egress = trace_address(response).await?;
                    eprintln!("{action:?}: baseline egress={baseline}, observed egress={egress}");
                    assert_split_egress(action, baseline, egress)?;
                }
            }
            Ok::<_, anyhow::Error>(())
        }
        .await;
        if diagnostics.is_finished() {
            if let Ok(Err(error)) = diagnostics.await {
                eprintln!("split core diagnostics unavailable: {error:#}");
            }
        } else {
            diagnostics.abort();
        }
        tunnel.stop().await?;
        ensure!(
            route_interface(ip)? == baseline_index,
            "Windows did not restore the route after disconnect"
        );
        match result {
            Ok(()) => eprintln!("{action:?}: observed expected result and restored Windows route"),
            Err(error) => {
                eprintln!("{action:?}: {error:#}");
                failures.push(action);
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    ensure!(failures.is_empty(), "split actions failed: {failures:?}");
    Ok(())
}

#[test]
fn split_egress_requires_baseline_for_direct_and_a_different_address_for_tunnel() -> Result<()> {
    let baseline = "192.0.2.10".parse()?;
    let proxy = "192.0.2.20".parse()?;
    assert_split_egress(RouteAction::Direct, baseline, baseline)?;
    assert_split_egress(RouteAction::Tunnel, baseline, proxy)?;
    assert!(assert_split_egress(RouteAction::Direct, baseline, proxy).is_err());
    assert!(assert_split_egress(RouteAction::Tunnel, baseline, baseline).is_err());
    assert!(assert_split_egress(RouteAction::Block, baseline, baseline).is_err());
    Ok(())
}

#[tokio::test]
#[ignore = "adds a temporary IPv6 host route through the actual Windows service"]
async fn wintun_ipv6_https_and_udp_dns() -> Result<()> {
    let ip: IpAddr = "2606:4700:4700::1001".parse()?;
    let before = route_interface(ip).ok();
    let tunnel = start_tunnel(TunnelRequest {
        profile: test_profile()?,
        dns: vrt_config::DnsMode::Vpn,
        doh_server: AppSettings::default().doh_server,
        split: vrt_config::SplitMode::Exclude,
        rules: Vec::new(),
        domain_routing: Default::default(),
        ipv6: true,
        mtu: 1500,
        scoped: vec![ip],
        probe_diagnostics: false,
        bypass_local_network: false,
    })
    .await?;
    let http = async {
        ensure!(
            route_interface(ip)? == tunnel.ready.interface_index,
            "IPv6 host route is not on VRT"
        );
        let (_client, response) = request(ip).await?;
        verify_https_peer(&response, ip)?;
        ensure!(
            response.error_for_status()?.text().await?.contains("ip="),
            "IPv6 HTTP endpoint returned no data"
        );
        Ok::<_, anyhow::Error>(())
    }
    .await;
    // Standard DNS query for example.com A, sent directly to VRT's IPv4 DNS
    // gateway on the adapter, without changing the machine's resolver settings.
    let dns = async {
        let udp = tokio::net::UdpSocket::bind("0.0.0.0:0").await?;
        udp.connect((vrt_network_windows::route_lease::IPV4_GATEWAY, 53)).await?;
        let packet = b"\x12\x34\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x07example\x03com\x00\x00\x01\x00\x01";
        udp.send(packet).await?;
        let mut answer = [0; 4096];
        let len = tokio::time::timeout(Duration::from_secs(5), udp.recv(&mut answer)).await??;
        ensure!(len > 12 && answer[..2] == [0x12, 0x34] && answer[2] & 0x80 != 0
            && answer[3] & 0x0f == 0 && (answer[6] != 0 || answer[7] != 0), "no successful answer from TUN DNS");
        Ok::<_, anyhow::Error>(())
    }.await;
    tunnel.stop().await?;
    ensure!(
        route_interface(ip).ok() == before,
        "IPv6 host route did not roll back"
    );
    eprintln!("IPv6 HTTPS: {http:?}; UDP DNS: {dns:?}");
    http?;
    dns
}

#[tokio::test]
#[ignore = "adds a temporary IPv4 host route and uses the provider's public STUN server"]
async fn wintun_ipv4_udp() -> Result<()> {
    // Resolve the documented Cloudflare STUN endpoint to a real IPv4 address
    // even when the underlying VPN uses fake-IP DNS responses.
    let dns: serde_json::Value = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(8))
        .build()?
        .get("https://cloudflare-dns.com/dns-query?name=stun.cloudflare.com&type=A")
        .header("accept", "application/dns-json")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let ip: IpAddr = dns["Answer"]
        .as_array()
        .context("STUN DNS response missing")?
        .iter()
        .find_map(|answer| answer["data"].as_str()?.parse::<std::net::Ipv4Addr>().ok())
        .context("STUN IPv4 address missing")?
        .into();
    let before = route_interface(ip)?;
    let settings = AppSettings::default();
    let tunnel = start_tunnel(TunnelRequest {
        profile: test_profile()?,
        dns: settings.dns_mode,
        doh_server: settings.doh_server,
        split: settings.split_mode,
        rules: Vec::new(),
        domain_routing: Default::default(),
        ipv6: false,
        mtu: 1500,
        scoped: vec![ip],
        probe_diagnostics: false,
        bypass_local_network: false,
    })
    .await?;
    let rx = async {
        ensure!(
            route_interface(ip)? == tunnel.ready.interface_index,
            "STUN route is not on VRT"
        );
        let udp = tokio::net::UdpSocket::bind("0.0.0.0:0").await?;
        udp.connect((ip, 3478)).await?;
        let mut binding = [0u8; 20];
        binding[..8].copy_from_slice(&[0x00, 0x01, 0, 0, 0x21, 0x12, 0xa4, 0x42]);
        binding[8..].copy_from_slice(&rand::random::<[u8; 12]>());
        udp.send(&binding).await?;
        let mut reply = [0; 256];
        let len = tokio::time::timeout(Duration::from_secs(7), udp.recv(&mut reply)).await??;
        ensure!(
            len > 20 && reply[..2] == [0x01, 0x01] && reply[4..20] == binding[4..20],
            "invalid STUN response"
        );
        ensure!(
            route_interface(ip)? == tunnel.ready.interface_index,
            "STUN route changed during the test"
        );
        Ok::<_, anyhow::Error>(())
    }
    .await;
    tunnel.stop().await?;
    ensure!(
        route_interface(ip)? == before,
        "STUN route was not restored"
    );
    rx?;
    eprintln!("UDP binding response received through Wintun");
    Ok(())
}

#[tokio::test]
#[ignore = "adds and rolls back a temporary IPv4 host route in a subprocess"]
async fn wintun_abrupt_client_exit() -> Result<()> {
    let ip: IpAddr = "1.0.0.1".parse()?;
    let full = std::env::var_os("VRT_OFFLINE_REPORT").is_some();
    if std::env::var_os("VRT_WINTUN_EXIT_CHILD").is_some() {
        let settings = AppSettings::default();
        let tunnel = start_tunnel(TunnelRequest {
            profile: test_profile()?,
            dns: settings.dns_mode,
            doh_server: settings.doh_server,
            split: settings.split_mode,
            rules: Vec::new(),
            domain_routing: Default::default(),
            ipv6: false,
            mtu: 1500,
            scoped: if full { Vec::new() } else { vec![ip] },
            probe_diagnostics: false,
            bypass_local_network: false,
        })
        .await?;
        ensure!(
            route_interface(ip)? == tunnel.ready.interface_index,
            "no active VRT route"
        );
        if full {
            let active = active_objects()?;
            ensure!(
                active == ACTIVE_DNS_GUARD,
                "DNS filters were missing before the abrupt exit"
            );
            eprintln!("BFE before abrupt client exit: {active:?}");
        }
        // Skip Rust destructors and any explicit IPC stop request.
        std::process::exit(0);
    }
    let before = route_interface(ip)?;
    let child = std::process::Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "wintun_abrupt_client_exit",
            "--ignored",
            "--nocapture",
        ])
        .env("VRT_WINTUN_EXIT_CHILD", "1")
        .status()?;
    ensure!(child.success(), "child could not obtain a Wintun session");
    tokio::time::timeout(Duration::from_secs(8), async {
        while route_interface(ip).ok() != Some(before)
            || (full && active_objects()? != DnsGuardObjects::default())
        {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Ok::<_, std::io::Error>(())
    })
    .await
    .context("service did not restore routes and WFP after abrupt client exit")??;
    eprintln!("service restored the route on IPC disconnect");
    if full {
        eprintln!("BFE after abrupt client exit: 0 filters, 0 sublayers");
    }
    Ok(())
}
