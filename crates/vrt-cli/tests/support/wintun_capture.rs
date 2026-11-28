use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
struct Underlay {
    #[serde(deserialize_with = "read_underlay_addresses")]
    addresses: HashSet<IpAddr>,
    macs: Vec<String>,
}

fn read_underlay_addresses<'de, D>(deserializer: D) -> Result<HashSet<IpAddr>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Vec::<String>::deserialize(deserializer)?
        .into_iter()
        .map(|value| {
            let address = if let Some((address, scope)) = value.split_once('%') {
                // Windows reports the interface index on scoped IPv6 addresses.
                // The index is not transmitted on the wire.
                if scope.parse::<u32>().is_err() || address.parse::<Ipv6Addr>().is_err() {
                    return Err(serde::de::Error::custom("invalid Windows IPv6 scope"));
                }
                address
            } else {
                &value
            };
            address.parse().map_err(serde::de::Error::custom)
        })
        .collect()
}

#[derive(Default, Serialize)]
struct Capture {
    decoded_packets: u64,
    underlay_outbound_packets: u64,
    tun_ipv4_https: u64,
    tun_ipv6_https: u64,
    tun_probe_dns: u64,
    underlay_probe_https: u64,
    underlay_probe_dns: u64,
    underlay_dns_packets: u64,
    underlay_unexpected_dns_packets: u64,
    physical_source_dns_above_nic: u64,
}

struct Packet<'a> {
    source: IpAddr,
    destination: IpAddr,
    protocol: u8,
    source_port: Option<u16>,
    port: Option<u16>,
    payload: &'a [u8],
}

fn decode(link: u16, data: &[u8]) -> Option<Packet<'_>> {
    let ip = match link {
        1 => {
            let mut offset = 14;
            let mut protocol = u16::from_be_bytes(data.get(12..14)?.try_into().ok()?);
            while matches!(protocol, 0x8100 | 0x88a8) {
                protocol = u16::from_be_bytes(data.get(offset + 2..offset + 4)?.try_into().ok()?);
                offset += 4;
            }
            if !matches!(protocol, 0x0800 | 0x86dd) {
                return None;
            }
            data.get(offset..)?
        }
        101 | 228 | 229 => data,
        _ => return None,
    };
    let (source, destination, transport, mut protocol): (IpAddr, IpAddr, &[u8], u8) =
        match ip.first()? >> 4 {
            4 => {
                let src: [u8; 4] = ip.get(12..16)?.try_into().ok()?;
                let dst: [u8; 4] = ip.get(16..20)?.try_into().ok()?;
                let header = usize::from(ip[0] & 15) * 4;
                if header < 20 || u16::from_be_bytes([ip[6], ip[7]]) & 0x1fff != 0 {
                    return None;
                }
                (
                    Ipv4Addr::from(src).into(),
                    Ipv4Addr::from(dst).into(),
                    ip.get(header..)?,
                    ip[9],
                )
            }
            6 => {
                let src: [u8; 16] = ip.get(8..24)?.try_into().ok()?;
                let dst: [u8; 16] = ip.get(24..40)?.try_into().ok()?;
                (
                    Ipv6Addr::from(src).into(),
                    Ipv6Addr::from(dst).into(),
                    ip.get(40..)?,
                    ip[6],
                )
            }
            _ => return None,
        };
    let mut transport = transport;
    while source.is_ipv6() && matches!(protocol, 0 | 43 | 44 | 51 | 60) {
        let length = match protocol {
            44 if transport.get(2..4)? != [0, 0] && transport.get(2..4)? != [0, 1] => return None,
            44 => 8,
            51 => (usize::from(*transport.get(1)?) + 2) * 4,
            _ => (usize::from(*transport.get(1)?) + 1) * 8,
        };
        protocol = *transport.first()?;
        transport = transport.get(length..)?;
    }
    let (port, payload) = match protocol {
        6 => {
            let header = usize::from(*transport.get(12)? >> 4) * 4;
            (
                Some(u16::from_be_bytes(transport.get(2..4)?.try_into().ok()?)),
                transport.get(header..)?,
            )
        }
        17 => (
            Some(u16::from_be_bytes(transport.get(2..4)?.try_into().ok()?)),
            transport.get(8..)?,
        ),
        _ => (None, &[][..]),
    };
    Some(Packet {
        source,
        destination,
        protocol,
        source_port: port
            .and_then(|_| Some(u16::from_be_bytes(transport.get(..2)?.try_into().ok()?))),
        port,
        payload,
    })
}

fn raw_ip_frame(frame: &[u8], wire_length: usize) -> bool {
    match frame.first().map(|byte| byte >> 4) {
        Some(4) if frame.len() >= 20 => {
            usize::from(u16::from_be_bytes([frame[2], frame[3]])) == wire_length
        }
        Some(6) if frame.len() >= 40 => {
            usize::from(u16::from_be_bytes([frame[4], frame[5]])) + 40 == wire_length
        }
        _ => false,
    }
}

fn is_bootstrap_query(packet: &Packet<'_>, permitted_name: Option<&str>) -> bool {
    let Some(name) = permitted_name else {
        return false;
    };
    let dns = match packet.protocol {
        6 => packet.payload.get(2..),
        17 => Some(packet.payload),
        _ => None,
    };
    let Some(dns) = dns.filter(|dns| dns.len() >= 17 && dns[2] & 0x80 == 0 && dns[4..6] == [0, 1])
    else {
        return false;
    };
    let mut question = &dns[12..];
    for label in name.trim_end_matches('.').split('.') {
        let Some((&len, rest)) = question.split_first() else {
            return false;
        };
        let len = usize::from(len);
        if !(1..=63).contains(&len)
            || !rest
                .get(..len)
                .is_some_and(|bytes| bytes.eq_ignore_ascii_case(label.as_bytes()))
        {
            return false;
        }
        question = &rest[len..];
    }
    question.len() >= 5
        && question[0] == 0
        && matches!([question[1], question[2]], [0, 1] | [0, 28])
        && [question[3], question[4]] == [0, 1]
}

fn analyze(
    mut file: impl Read + Seek,
    physical: &Underlay,
    label: &[u8],
    sockets: [Option<SocketAddr>; 2],
    bootstrap: Option<&str>,
) -> Result<Capture> {
    let mut result = Capture::default();
    let mut links = Vec::new();
    let mut section = false;
    let mut header = [0; 8];
    let mut block = Vec::new();
    let virtual_ips = [
        "172.27.251.1".parse::<IpAddr>()?,
        "fd37:8b63:7b19::1".parse()?,
    ];
    let probes = [
        "1.0.0.1".parse::<IpAddr>()?,
        "2606:4700:4700::1001".parse()?,
    ];
    let macs = physical
        .macs
        .iter()
        .map(|value| {
            let bytes = value
                .split('-')
                .map(|byte| u8::from_str_radix(byte, 16))
                .collect::<Result<Vec<_>, _>>()?;
            ensure!(bytes.len() == 6, "invalid underlay MAC address");
            Ok(bytes)
        })
        .collect::<Result<Vec<_>>>()?;
    while file.read(&mut header[..1])? != 0 {
        file.read_exact(&mut header[1..])?;
        let kind = u32::from_le_bytes(header[..4].try_into()?);
        let length = u32::from_le_bytes(header[4..].try_into()?) as usize;
        ensure!(
            (12..=16 * 1024 * 1024).contains(&length) && length.is_multiple_of(4),
            "invalid PCAPNG block size"
        );
        if !matches!(kind, 0x0a0d0d0a | 1 | 6) {
            file.seek(SeekFrom::Current((length - 8) as i64))?;
            continue;
        }
        block.resize(length - 8, 0);
        file.read_exact(&mut block)?;
        ensure!(
            block[length - 12..] == header[4..],
            "PCAPNG block size mismatch"
        );
        match kind {
            0x0a0d0d0a => {
                ensure!(
                    block[..4] == [0x4d, 0x3c, 0x2b, 0x1a],
                    "unsupported PCAPNG byte order"
                );
                section = true;
                links.clear();
            }
            1 => {
                ensure!(
                    section && block.len() >= 12,
                    "invalid PCAPNG interface block"
                );
                links.push(u16::from_le_bytes(block[..2].try_into()?));
            }
            6 => {
                ensure!(block.len() >= 24, "invalid PCAPNG packet block");
                let interface = u32::from_le_bytes(block[..4].try_into()?) as usize;
                let captured = u32::from_le_bytes(block[12..16].try_into()?) as usize;
                let link = *links
                    .get(interface)
                    .context("missing PCAPNG capture interface")?;
                let frame = block[..block.len() - 4]
                    .get(20..20 + captured)
                    .context("truncated PCAPNG packet")?;
                let wire_length = u32::from_le_bytes(block[16..20].try_into()?) as usize;
                let framed = decode(link, frame);
                // PktMon can advertise Ethernet for a shared interface block
                // even when Wintun's individual events contain bare IP.
                let bare = link == 1 && framed.is_none() && raw_ip_frame(frame, wire_length);
                let Some(packet) = framed.or_else(|| if bare { decode(101, frame) } else { None })
                else {
                    continue;
                };
                result.decoded_packets += 1;
                let on_underlay =
                    link == 1 && !bare && macs.iter().any(|mac| frame.get(6..12) == Some(mac));
                let physical_source = physical.addresses.contains(&packet.source);
                let tunneled = virtual_ips.contains(&packet.source);
                let dns = packet.port == Some(53);
                let https = packet.protocol == 6 && packet.port == Some(443);
                let probe_dns = dns
                    && packet.payload.windows(label.len() + 1).any(|bytes| {
                        usize::from(bytes[0]) == label.len()
                            && bytes[1..].eq_ignore_ascii_case(label)
                    });
                result.underlay_outbound_packets += u64::from(on_underlay && physical_source);
                if on_underlay {
                    result.underlay_dns_packets += u64::from(dns);
                    result.underlay_unexpected_dns_packets +=
                        u64::from(dns && !is_bootstrap_query(&packet, bootstrap));
                    result.underlay_probe_dns += u64::from(probe_dns);
                    result.underlay_probe_https +=
                        u64::from(https && probes.contains(&packet.destination));
                } else if physical_source {
                    // The all-components capture can see a socket before WFP
                    // rejects it. A physical source IP at that layer does
                    // not establish that an Ethernet frame left the host.
                    result.physical_source_dns_above_nic += u64::from(dns);
                } else {
                    result.tun_probe_dns += u64::from(tunneled && probe_dns);
                    let seen = |family: usize| {
                        let source_matches = sockets[family].is_none_or(|socket| {
                            packet.source == socket.ip()
                                && packet.source_port == Some(socket.port())
                        });
                        let outbound = https
                            && packet.destination == probes[family]
                            && packet.source == virtual_ips[family]
                            && source_matches;
                        let inbound = packet.protocol == 6
                            && packet.source == probes[family]
                            && packet.source_port == Some(443)
                            && sockets[family].is_some_and(|socket| {
                                packet.destination == virtual_ips[family]
                                    && packet.destination == socket.ip()
                                    && packet.port == Some(socket.port())
                            });
                        outbound || inbound
                    };
                    result.tun_ipv4_https += u64::from(seen(0));
                    result.tun_ipv6_https += u64::from(seen(1));
                }
            }
            _ => unreachable!(),
        }
    }
    ensure!(section, "no PCAPNG section");
    Ok(result)
}

#[test]
#[ignore = "analyzes the local capture produced by the offline watchdog scenario"]
fn wintun_offline_capture() -> Result<()> {
    let report =
        PathBuf::from(std::env::var_os("VRT_OFFLINE_REPORT").context("offline report missing")?);
    let label = std::env::var("VRT_OFFLINE_DNS_LABEL")?;
    ensure!(
        label.len() == 36 && label.starts_with("vrt-"),
        "invalid test DNS label"
    );
    let physical = serde_json::from_reader(std::fs::File::open(report.join("underlay.json"))?)?;
    let full: serde_json::Value =
        serde_json::from_reader(std::fs::File::open(report.join("full-tun.json"))?)?;
    let sockets = full
        .get("https_local_sockets")
        .cloned()
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default();
    let profile = super::test_profile()?;
    let bootstrap = profile
        .address
        .parse::<IpAddr>()
        .is_err()
        .then_some(profile.address.as_str());
    let capture = analyze(
        std::fs::File::open(report.join("capture.pcapng"))?,
        &physical,
        label.as_bytes(),
        sockets,
        bootstrap,
    )?;
    std::fs::write(
        report.join("leaks.json"),
        serde_json::to_vec_pretty(&capture)?,
    )?;
    ensure!(
        capture.underlay_probe_dns == 0
            && capture.underlay_probe_https == 0
            && capture.underlay_unexpected_dns_packets == 0,
        "HTTPS probe or unauthorized DNS traffic escaped via the underlay"
    );
    ensure!(
        capture.underlay_outbound_packets > 0
            && capture.tun_ipv4_https > 0
            && capture.tun_ipv6_https > 0
            && capture.tun_probe_dns > 0,
        "capture inconclusive: missing positive samples (underlay, TUN IPv4/IPv6 HTTPS, TUN DNS)"
    );
    Ok(())
}

#[test]
fn capture_distinguishes_tun_dns_from_underlay_dns() -> Result<()> {
    fn block(capture: &mut Vec<u8>, kind: u32, body: &[u8]) {
        let padded = body.len().next_multiple_of(4);
        let length = ((padded + 12) as u32).to_le_bytes();
        capture.extend(kind.to_le_bytes());
        capture.extend(length);
        capture.extend(body);
        capture.resize(capture.len() + padded - body.len(), 0);
        capture.extend(length);
    }
    let mac = [0x10, 0x11, 0x12, 0x13, 0x14, 0x15];
    let label = b"vrt-test";
    let mut pcapng = Vec::new();
    block(
        &mut pcapng,
        0x0a0d0d0a,
        &[
            0x4d, 0x3c, 0x2b, 0x1a, 1, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255,
        ],
    );
    block(&mut pcapng, 1, &[1, 0, 0, 0, 0, 1, 0, 0]);
    for (source_mac, source_ip) in [
        ([0; 6], [172, 27, 251, 1]),
        (mac, [172, 27, 251, 1]),
        (mac, [192, 0, 2, 10]),
    ] {
        let mut frame = vec![0; 14 + 20 + 8 + 12];
        frame[6..12].copy_from_slice(&source_mac);
        frame[12..14].copy_from_slice(&[8, 0]);
        frame[14] = 0x45;
        frame[23] = 17;
        frame[26..30].copy_from_slice(&source_ip);
        frame[30..34].copy_from_slice(&[172, 27, 251, 2]);
        frame[36..38].copy_from_slice(&53u16.to_be_bytes());
        frame.push(label.len() as u8);
        frame.extend(label);
        let mut epb = vec![0; 12];
        epb.extend((frame.len() as u32).to_le_bytes());
        epb.extend((frame.len() as u32).to_le_bytes());
        epb.extend(frame);
        block(&mut pcapng, 6, &epb);
    }
    let physical = Underlay {
        addresses: ["192.0.2.10".parse()?].into(),
        macs: vec!["10-11-12-13-14-15".into()],
    };
    let counts = analyze(
        std::io::Cursor::new(pcapng),
        &physical,
        label,
        [None; 2],
        None,
    )?;
    assert_eq!(counts.underlay_outbound_packets, 1);
    assert_eq!(counts.tun_probe_dns, 1);
    assert_eq!(counts.underlay_probe_dns, 2);
    assert_eq!(counts.underlay_unexpected_dns_packets, 2);
    Ok(())
}

#[test]
fn windows_underlay_accepts_an_interface_scope_on_ipv6_only() -> Result<()> {
    let physical: Underlay = serde_json::from_str(
        r#"{"addresses":["fe80::a:b%18","192.0.2.10"],"macs":["10-11-12-13-14-15"]}"#,
    )?;
    assert_eq!(
        physical.addresses,
        ["fe80::a:b".parse()?, "192.0.2.10".parse()?].into()
    );
    for invalid in ["192.0.2.10%18", "fe80::a:b%", "fe80::a:b%18%19"] {
        let data = serde_json::json!({"addresses":[invalid],"macs":[]});
        assert!(serde_json::from_value::<Underlay>(data).is_err());
    }
    Ok(())
}

#[test]
fn pktmon_bare_ipv6_requires_the_declared_wire_length() -> Result<()> {
    let mut frame = [0u8; 60];
    frame[0] = 0x60;
    frame[4..6].copy_from_slice(&20u16.to_be_bytes());
    frame[6] = 6;
    frame[8..24].copy_from_slice(&"2606:4700:4700::1001".parse::<Ipv6Addr>()?.octets());
    frame[24..40].copy_from_slice(&"fd37:8b63:7b19::1".parse::<Ipv6Addr>()?.octets());
    frame[40..44].copy_from_slice(&[1, 187, 209, 29]);
    frame[52] = 0x50;
    assert!(decode(1, &frame).is_none());
    assert!(!raw_ip_frame(&frame, 74));
    assert!(raw_ip_frame(&frame, 60));
    let reply = decode(101, &frame).context("bare IPv6 TCP reply")?;
    assert_eq!(reply.source_port, Some(443));
    assert_eq!(reply.port, Some(53533));
    assert_eq!(reply.destination, "fd37:8b63:7b19::1".parse::<IpAddr>()?);
    Ok(())
}

#[test]
fn the_only_cleartext_dns_exception_is_the_configured_bootstrap_host() -> Result<()> {
    let mut dns = [0u8; 31];
    dns[5] = 1;
    dns[12..31].copy_from_slice(b"\x03vpn\x07example\x00\x00\x01\x00\x01\x00\x00");
    let packet = Packet {
        source: "192.0.2.20".parse()?,
        destination: "192.0.2.53".parse()?,
        protocol: 17,
        source_port: Some(45678),
        port: Some(53),
        payload: &dns,
    };
    assert!(is_bootstrap_query(&packet, Some("VPN.example.")));
    assert!(!is_bootstrap_query(&packet, Some("example")));
    assert!(!is_bootstrap_query(&packet, Some("other.example")));
    assert!(!is_bootstrap_query(&packet, None));
    Ok(())
}
