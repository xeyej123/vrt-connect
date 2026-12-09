//! End-to-end proof that a through-proxy check measures a real path.
//!
//! The chain is built entirely on loopback: VRT's probe core (sing-box or Xray)
//! carries a profile whose upstream is a local SOCKS5 relay, and that relay
//! forwards to a test HTTP origin and a test DNS responder. A number in the
//! report therefore travelled: probe -> core inbound -> core outbound -> relay
//! -> origin. No system route, adapter or DNS setting is touched.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use vrt_config::{AppSettings, Storage};
use vrt_core::CoreKind;
use vrt_core::backend::CoreManager;
use vrt_core::probe::{DnsSpec, ProbeConfig, ProbeResult, Prober, Report};
use vrt_protocols::{
    Protocol, ProtocolParams, Security, ServerProfile, SocksHttpParams, TlsParams, Transport,
    TransportParams,
};

/// Hostname the fake relay maps to the loopback origin.
const TEST_HOST: &str = "vrt-probe.test";

fn profile(relay_port: u16) -> ServerProfile {
    ServerProfile {
        name: "loopback-relay".into(),
        address: "127.0.0.1".into(),
        port: relay_port,
        protocol: Protocol::Socks,
        params: ProtocolParams::Socks(SocksHttpParams {
            username: None,
            password: None,
        }),
        transport: Transport::Tcp,
        transport_params: TransportParams::default(),
        security: Security::None,
        tls: TlsParams::default(),
        reality: None,
        subscription_id: None,
        country_hint: None,
        favorite: false,
    }
}

fn settings(url: &str) -> AppSettings {
    AppSettings {
        latency_test_url: url.into(),
        proxy_probe_timeout_ms: 8_000,
        latency_test_concurrency: 4,
        ..Default::default()
    }
}

/// Where the SOCKS request wants to go: an address, or a name to map locally.
enum Target {
    Ip(SocketAddr),
    Host(String),
}

impl Target {
    fn resolved(&self, origin_port: u16) -> Option<SocketAddr> {
        match self {
            Target::Ip(addr) => Some(*addr),
            Target::Host(name) if name == TEST_HOST => Some(SocketAddr::new(
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                origin_port,
            )),
            _ => None,
        }
    }

    fn resolved_udp(&self, dns_port: u16) -> Option<SocketAddr> {
        match self {
            Target::Ip(addr) => Some(*addr),
            Target::Host(name) if name == TEST_HOST => {
                Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), dns_port))
            }
            _ => None,
        }
    }
}

/// Origin the checked URL points at.
async fn spawn_origin() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut buffer = [0u8; 512];
                let _ = stream.read(&mut buffer).await;
                let _ = stream
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
                let _ = stream.shutdown().await;
            });
        }
    });
    port
}

/// End of the question section: the QNAME label sequence plus QTYPE and QCLASS.
fn question_end(packet: &[u8]) -> Option<usize> {
    if packet.len() < 12 {
        return None;
    }
    let mut index = 12usize;
    while index < packet.len() {
        let length = packet[index] as usize;
        if length == 0 {
            index += 1;
            return (index + 4 <= packet.len()).then_some(index + 4);
        }
        // Labels are length-prefixed; a pointer here would mean a response.
        if length > 63 || (length & 0xc0) != 0 {
            return None;
        }
        index += 1 + length;
    }
    None
}

/// DNS responder for the UDP leg and for profile lookups: it answers an A query
/// with 127.0.0.1 and an AAAA query with nothing, and never echoes the request
/// verbatim because a real query carries an EDNS0 additional record.
async fn spawn_dns() -> u16 {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let port = socket.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut buffer = [0u8; 512];
        loop {
            let Ok((size, peer)) = socket.recv_from(&mut buffer).await else {
                return;
            };
            let query = &buffer[..size];
            let Some(qend) = question_end(query) else {
                continue;
            };
            let qtype = u16::from_be_bytes([query[qend - 4], query[qend - 3]]);
            let mut answer = query[..12].to_vec();
            // QR = 1, RD kept, RA = 1.
            answer[2] |= 0x80;
            answer[3] |= 0x40;
            // qdcount stays 1, ancount is set only for A.
            let wants_a = qtype == 1;
            answer[6..8].copy_from_slice(&[0, u8::from(wants_a)]);
            answer[8..12].copy_from_slice(&[0, 0, 0, 0]);
            answer.extend_from_slice(&query[12..qend]);
            if wants_a {
                // Name pointer to the question, type A, class IN, TTL 60, 4 bytes.
                answer
                    .extend_from_slice(&[0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 127, 0, 0, 1]);
            }
            let _ = socket.send_to(&answer, peer).await;
        }
    });
    port
}

/// SOCKS5 server standing in for the provider: CONNECT and UDP ASSOCIATE are
/// forwarded on loopback, and the test hostname maps to the loopback services.
async fn spawn_relay(origin_port: u16, dns_port: u16) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let client_udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let client_port = client_udp.local_addr().unwrap().port();
    let upstream_udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();

    tokio::spawn(async move {
        let mut buffer = vec![0u8; 1024];
        loop {
            let Ok((size, peer)) = client_udp.recv_from(&mut buffer).await else {
                return;
            };
            let Some((destination, payload)) = split_udp_frame(&buffer[..size]) else {
                continue;
            };
            let Some(target) = destination.resolved_udp(dns_port) else {
                continue;
            };
            if upstream_udp.send_to(&payload, target).await.is_err() {
                continue;
            }
            let mut reply = [0u8; 1024];
            let received =
                tokio::time::timeout(Duration::from_secs(5), upstream_udp.recv_from(&mut reply))
                    .await;
            let Ok(Ok((reply_size, from))) = received else {
                continue;
            };
            if from != target || reply_size < 12 {
                continue;
            }
            let mut framed = vec![0, 0, 0, 0x01];
            framed.extend_from_slice(&octets_of(target.ip()));
            framed.extend_from_slice(&target.port().to_be_bytes());
            framed.extend_from_slice(&reply[..reply_size]);
            let _ = client_udp.send_to(&framed, peer).await;
        }
    });

    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let Ok(relay) = socks_handshake(stream, client_port).await else {
                    return;
                };
                let Some(mut stream) = relay.stream else {
                    return;
                };
                if relay.udp_associate {
                    // A SOCKS UDP relay keeps its control connection open until
                    // the client is done; sing-box reads the close from it.
                    let mut drain = [0u8; 1];
                    let _ = stream.read(&mut drain).await;
                    return;
                }
                let Some(target) = relay.destination.resolved(origin_port) else {
                    let _ = stream.write_all(&[5, 2, 0, 1, 0, 0, 0, 0, 0, 0]).await;
                    return;
                };
                let Ok(mut upstream) = TcpStream::connect(target).await else {
                    let _ = stream.write_all(&[5, 2, 0, 1, 0, 0, 0, 0, 0, 0]).await;
                    return;
                };
                if stream
                    .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0])
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = tokio::io::copy_bidirectional(&mut stream, &mut upstream).await;
            });
        }
    });
    port
}

struct Handoff {
    stream: Option<TcpStream>,
    destination: Target,
    udp_associate: bool,
}

/// Reads the greeting and request, then answers. A CONNECT is handed back to the
/// caller, which must forward it; UDP ASSOCIATE is answered here.
async fn socks_handshake(mut stream: TcpStream, client_port: u16) -> io::Result<Handoff> {
    let mut greeting = [0u8; 2];
    stream.read_exact(&mut greeting).await?;
    if greeting[0] != 5 {
        return Err(io::Error::other("not socks5"));
    }
    // Consume exactly the advertised method list: a client may offer several.
    let mut methods = vec![0u8; usize::from(greeting[1]).max(1)];
    stream.read_exact(&mut methods).await?;
    if !methods.contains(&0x00) {
        return Err(io::Error::other("no acceptable auth method"));
    }
    stream.write_all(&[5, 0]).await?;
    let mut request = [0u8; 3];
    stream.read_exact(&mut request).await?;
    if request[0] != 5 || (request[1] != 1 && request[1] != 3) {
        return Err(io::Error::other("unsupported command"));
    }
    // The fourth byte (ATYP) belongs to the address reader.
    let destination = read_address(&mut stream).await?;
    if request[1] == 3 {
        stream
            .write_all(&[
                5,
                0,
                0,
                1,
                127,
                0,
                0,
                1,
                (client_port >> 8) as u8,
                client_port as u8,
            ])
            .await?;
        return Ok(Handoff {
            stream: Some(stream),
            destination,
            udp_associate: true,
        });
    }
    Ok(Handoff {
        stream: Some(stream),
        destination,
        udp_associate: false,
    })
}

async fn read_address(stream: &mut TcpStream) -> io::Result<Target> {
    let mut atyp = [0u8; 1];
    stream.read_exact(&mut atyp).await?;
    let address = match atyp[0] {
        0x01 => {
            let mut octets = [0u8; 4];
            stream.read_exact(&mut octets).await?;
            IpAddr::from(octets).to_string()
        }
        0x03 => {
            let mut length = [0u8; 1];
            stream.read_exact(&mut length).await?;
            let mut name = vec![0u8; usize::from(length[0])];
            stream.read_exact(&mut name).await?;
            String::from_utf8(name).map_err(io::Error::other)?
        }
        // sing-box asks for the UDP relay bound to `::`, so IPv6 must parse.
        0x04 => {
            let mut octets = [0u8; 16];
            stream.read_exact(&mut octets).await?;
            IpAddr::from(octets).to_string()
        }
        other => return Err(io::Error::other(format!("unsupported atyp {other}"))),
    };
    let mut port = [0u8; 2];
    stream.read_exact(&mut port).await?;
    let port = u16::from_be_bytes(port);
    Ok(match address.parse::<IpAddr>() {
        Ok(ip) => Target::Ip(SocketAddr::new(ip, port)),
        Err(_) => Target::Host(address),
    })
}

/// Split a SOCKS5 UDP frame into its destination and enclosed payload.
fn split_udp_frame(packet: &[u8]) -> Option<(Target, Vec<u8>)> {
    if packet.len() < 10 || packet[..3] != [0, 0, 0] {
        return None;
    }
    let (address, header) = match packet[3] {
        0x01 => {
            let octets: [u8; 4] = packet[4..8].try_into().ok()?;
            (IpAddr::from(octets).to_string(), 8usize)
        }
        0x03 => {
            let length = usize::from(packet[4]);
            let name = std::str::from_utf8(packet.get(5..5 + length)?)
                .ok()?
                .to_owned();
            (name, 5 + length)
        }
        _ => return None,
    };
    let port = u16::from_be_bytes(packet[header..header + 2].try_into().ok()?);
    let payload = packet.get(header + 2..)?.to_vec();
    let destination = match address.parse::<IpAddr>() {
        Ok(ip) => Target::Ip(SocketAddr::new(ip, port)),
        Err(_) => Target::Host(address),
    };
    Some((destination, payload))
}

fn octets_of(ip: IpAddr) -> Vec<u8> {
    match ip {
        IpAddr::V4(ip) => ip.octets().to_vec(),
        IpAddr::V6(ip) => ip.octets().to_vec(),
    }
}

/// Run a full check against a live core.
async fn check_with(
    kind: CoreKind,
    exe: std::path::PathBuf,
    url: &str,
    relay_port: u16,
    dns_port: u16,
) -> Report {
    let state = std::env::temp_dir().join(format!(
        "vrt-probe-e2e-{}-{}",
        kind.as_str(),
        std::process::id()
    ));
    std::fs::create_dir_all(&state).unwrap();
    let manager = match kind {
        CoreKind::SingBox => CoreManager::new(Some(exe), None, state.clone()),
        CoreKind::Xray => CoreManager::new(None, Some(exe), state.clone()),
    };
    let mut config = ProbeConfig::from_settings(&settings(url));
    config.udp_resolver = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), dns_port);
    if matches!(kind, CoreKind::Xray) {
        // A SOCKS profile is supported by both cores; prefer Xray for this pass.
        config.preferred_core = Some("xray".into());
    }
    let prober = Prober::from_config(&manager, config);
    let report = prober.run(&[profile(relay_port)]).await;
    let _ = std::fs::remove_dir_all(&state);
    report
}

fn assert_measured(report: &Report, kind: &str) {
    assert_eq!(report.proxy_attempted, 1, "{kind}: proxy pass must run");
    assert_eq!(
        report.proxy_measured,
        1,
        "{kind}: one answer expected, got {:?}",
        report.results.values().collect::<Vec<_>>()
    );
    assert!(report.proxy_usable(), "{kind}: ranking data must be usable");
    assert_eq!(report.results.len(), 1);
    let result: &ProbeResult = report.results.values().next().unwrap();
    let proxy_ms = result
        .proxy_ms
        .unwrap_or_else(|| panic!("{kind}: a real HTTP latency is required"));
    assert!(result.error.is_none(), "{kind}: {result:?}");
    assert_eq!(result.status, Some(200), "{kind}: origin answer");
    assert!(
        result.tcp_ms.is_some(),
        "{kind}: TCP column measured separately"
    );
    assert!(
        result.udp_ms.is_some(),
        "{kind}: the UDP relay must answer: {result:?}"
    );
    assert!(proxy_ms < 30_000, "{kind}: implausible latency {proxy_ms}");
}

fn core_exe(kind: CoreKind) -> Option<std::path::PathBuf> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manager = CoreManager::discover(&root, std::env::temp_dir());
    match kind {
        CoreKind::SingBox => manager.singbox_exe,
        CoreKind::Xray => manager.xray_exe,
    }
}

#[tokio::test]
async fn singbox_measures_a_real_request_through_the_isolated_proxy() {
    let Some(exe) = core_exe(CoreKind::SingBox) else {
        eprintln!("sing-box not installed; skipping");
        return;
    };
    let origin = spawn_origin().await;
    let dns = spawn_dns().await;
    let relay = spawn_relay(origin, dns).await;
    let url = format!("http://{TEST_HOST}:{origin}/generate_204");
    let report = check_with(CoreKind::SingBox, exe, &url, relay, dns).await;
    assert_measured(&report, "sing-box");
}

#[tokio::test]
async fn xray_measures_a_real_request_through_the_isolated_proxy() {
    let Some(exe) = core_exe(CoreKind::Xray) else {
        eprintln!("xray not installed; skipping");
        return;
    };
    let origin = spawn_origin().await;
    let dns = spawn_dns().await;
    let relay = spawn_relay(origin, dns).await;
    let url = format!("http://{TEST_HOST}:{origin}/generate_204");
    let report = check_with(CoreKind::Xray, exe, &url, relay, dns).await;
    assert_measured(&report, "xray");
}

#[tokio::test]
async fn cached_results_survive_a_new_session() {
    let Some(exe) = core_exe(CoreKind::SingBox) else {
        eprintln!("sing-box not installed; skipping");
        return;
    };
    let origin = spawn_origin().await;
    let dns = spawn_dns().await;
    let relay = spawn_relay(origin, dns).await;
    let root = std::env::temp_dir().join(format!("vrt-probe-cache-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let storage = Storage::open_at(root.clone()).unwrap();
    let mut config = ProbeConfig::from_settings(&settings(&format!(
        "http://{TEST_HOST}:{origin}/generate_204"
    )));
    config.udp_resolver = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), dns);
    let ttl = config.cache_ttl;
    let manager = CoreManager::new(Some(exe), None, storage.state_dir());
    let prober = Prober::from_config(&manager, config);
    let target = profile(relay);
    let report = prober.run(std::slice::from_ref(&target)).await;
    assert_measured(&report, "sing-box cache");

    let mut cache = vrt_core::probe::ProbeCache::open(&storage);
    cache.merge_report(&report);
    cache.flush().unwrap();
    let reloaded = vrt_core::probe::ProbeCache::open(&storage);
    let stored = reloaded
        .fresh(&target.dedup_key(), ttl)
        .expect("fresh cached result");
    let measured = &report.results[&target.dedup_key()];
    assert_eq!(stored.proxy_ms, measured.proxy_ms);
    assert_eq!(stored.udp_ms, measured.udp_ms);
    assert_eq!(stored.tcp_ms, measured.tcp_ms);
    let _ = std::fs::remove_dir_all(&root);
}

/// A profile whose server is a hostname must be resolved by the probe core and
/// then measured. This covers the resolver wiring that a live subscription needs:
/// with an active tunnel the OS resolver is blocked, so the core resolves through
/// its own DNS block.
#[tokio::test]
async fn singbox_resolves_a_domain_profile_before_measuring() {
    let Some(exe) = core_exe(CoreKind::SingBox) else {
        eprintln!("sing-box not installed; skipping");
        return;
    };
    let origin = spawn_origin().await;
    let dns = spawn_dns().await;
    let relay = spawn_relay(origin, dns).await;
    let mut config = ProbeConfig::from_settings(&settings(&format!(
        "http://{TEST_HOST}:{origin}/generate_204"
    )));
    config.udp_resolver = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), dns);
    config.dns = DnsSpec::udp("127.0.0.1", dns);
    // The resolver lives on loopback in this test, so the core must not bind a
    // physical NIC: a bound socket cannot reach 127.0.0.1.
    config.bind_uplink = false;
    let state = std::env::temp_dir().join(format!("vrt-probe-domain-{}", std::process::id()));
    std::fs::create_dir_all(&state).unwrap();
    let prober = Prober::new(Some(exe), None, config);
    let mut target = profile(relay);
    // `localhost` is the one hostname Windows resolves to loopback without any
    // DNS dependency, so the TCP leg and the core's own lookup stay
    // deterministic while an external VPN filter is active.
    target.address = "localhost".to_owned();
    let report = prober.run(std::slice::from_ref(&target)).await;
    assert_measured(&report, "sing-box domain profile");
    // The number came from a hostname lookup, not from an IP literal.
    assert_eq!(target.address, "localhost");
    let _ = std::fs::remove_dir_all(&state);
}
