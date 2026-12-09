use super::*;
use std::net::TcpListener;
use vrt_protocols::uri::parse_uri;
use vrt_protocols::{
    Protocol, Security, TlsParams, Transport, TransportParams, WgPeer, WireguardParams,
};

const UUID: &str = "b831381d-6324-4d53-ad4f-8cda48b30811";

/// Profiles whose endpoint is loopback: nothing in these tests reaches the
/// internet, and every refusal is reported as a real failure.
fn profile(uri: &str) -> ServerProfile {
    parse_uri(uri).expect("fixture uri parses")
}

fn wireguard_profile() -> ServerProfile {
    ServerProfile {
        name: "WG".into(),
        address: "wg.test".into(),
        port: 51820,
        protocol: Protocol::Wireguard,
        params: ProtocolParams::Wireguard(WireguardParams {
            private_key: "priv".into(),
            addresses: vec!["172.16.0.2/32".into()],
            peers: vec![WgPeer {
                server: "wg.test".into(),
                port: 51820,
                public_key: "pub".into(),
                pre_shared_key: None,
                allowed_ips: vec!["0.0.0.0/0".into()],
            }],
            mtu: Some(1280),
        }),
        transport: Transport::Udp,
        transport_params: TransportParams::default(),
        security: Security::None,
        tls: TlsParams::default(),
        reality: None,
        subscription_id: None,
        country_hint: None,
        favorite: false,
    }
}

fn closed_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    listener.local_addr().unwrap().port()
}

/// Shadowsocks profile aimed at a loopback port with nothing behind it. Xray and
/// sing-box both carry it, so it covers the shared-core path.
fn ss_profile(port: u16) -> ServerProfile {
    ServerProfile {
        name: format!("ss-{port}"),
        address: "127.0.0.1".into(),
        port,
        protocol: Protocol::Shadowsocks,
        params: ProtocolParams::Shadowsocks(vrt_protocols::ShadowsocksParams {
            method: "aes-256-gcm".into(),
            password: "probe-fixture".into(),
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

fn scratch(tag: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!(
        "vrt-{}-{}-{}",
        tag,
        std::process::id(),
        dns_transaction_id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

#[test]
fn probe_url_must_be_absolute_http_or_https() {
    assert!(probe_url_ok("https://www.gstatic.com/generate_204"));
    assert!(probe_url_ok("http://127.0.0.1:8080/probe"));
    for rejected in [
        "",
        "www.gstatic.com/generate_204",
        "ftp://example.invalid/x",
        "file:///C:/Windows/win.ini",
        "javascript:alert(1)",
    ] {
        assert!(!probe_url_ok(rejected), "{rejected}");
    }
}

#[test]
fn config_clamps_out_of_range_settings_and_repairs_the_url() {
    let broken = AppSettings {
        latency_test_url: "not a url".into(),
        proxy_probe_timeout_ms: 1,
        probe_cache_ttl_secs: 0,
        latency_test_concurrency: 999,
        ..Default::default()
    };
    let config = ProbeConfig::from_settings(&broken);
    assert_eq!(config.url, DEFAULT_PROBE_URL);
    assert!(config.fell_back_to_default(&broken));
    assert_eq!(config.timeout, Duration::from_millis(5_000));
    assert_eq!(config.cache_ttl, Duration::from_secs(900));
    assert_eq!(config.concurrency, vrt_config::PROBE_CONCURRENCY_MAX);

    let kept = AppSettings {
        latency_test_url: " http://example.invalid/probe ".into(),
        proxy_probe_timeout_ms: 2_000,
        probe_cache_ttl_secs: 60,
        latency_test_concurrency: 0,
        proxy_latency_check: false,
        ..Default::default()
    };
    let config = ProbeConfig::from_settings(&kept);
    assert_eq!(config.url, "http://example.invalid/probe");
    assert!(!config.fell_back_to_default(&kept));
    assert_eq!(config.timeout, Duration::from_millis(2_000));
    assert_eq!(config.concurrency, 1);
    assert!(!config.proxy);
}

#[test]
fn singbox_probe_config_is_loopback_only_and_pins_every_inbound() {
    let vless = profile(&format!("vless://{UUID}@127.0.0.1:1?security=tls#V"));
    let hy2 = profile("hy2://password@127.0.0.1:1#H");
    let refs: Vec<(&ServerProfile, u16)> = vec![(&vless, 41_000), (&hy2, 41_001)];
    let cfg = probe_singbox_config(&refs, &DnsSpec::default(), true).expect("config");
    assert_eq!(cfg["log"]["disabled"], json!(true));
    assert_eq!(cfg["experimental"]["cache_file"]["enabled"], json!(false));
    let inbounds = cfg["inbounds"].as_array().unwrap();
    assert_eq!(inbounds.len(), 2);
    for (index, inbound) in inbounds.iter().enumerate() {
        assert_eq!(inbound["type"], json!("socks"));
        assert_eq!(inbound["listen"], json!("127.0.0.1"));
        assert_eq!(inbound["listen_port"], json!(41_000 + index as u16));
        // Rejected by sing-box 1.13+: UDP is not an inbound field any more.
        assert!(inbound.get("udp").is_none());
        assert!(inbound.get("sniff").is_none());
    }
    let outbounds = cfg["outbounds"].as_array().unwrap();
    // The DNS detour must be a non-empty direct outbound: sing-box rejects an
    // empty one as a DNS detour.
    assert_eq!(outbounds[0]["tag"], json!("dns-egress"));
    assert!(outbounds[0]["connect_timeout"].is_string());
    assert_eq!(outbounds[1]["tag"], json!("direct"));
    assert_eq!(outbounds[2]["tag"], json!("block"));
    assert_eq!(outbounds[3]["type"], json!("vless"));
    assert_eq!(outbounds[4]["type"], json!("hysteria2"));
    let rules = cfg["route"]["rules"].as_array().unwrap();
    assert_eq!(rules[0]["inbound"], json!("chk0"));
    assert_eq!(rules[0]["outbound"], json!("s0"));
    assert_eq!(rules[1]["inbound"], json!("chk1"));
    assert_eq!(rules[1]["outbound"], json!("s1"));
    assert_eq!(cfg["route"]["final"], json!("block"));
    assert_eq!(cfg["route"]["auto_detect_interface"], json!(false));
    // Server hostnames resolve over HTTPS on the uplink: the active tunnel DNS
    // guard blocks direct UDP 53, which would otherwise fake an "unavailable".
    assert_eq!(cfg["dns"]["servers"][0]["type"], json!("https"));
    assert_eq!(cfg["dns"]["servers"][0]["server"], json!("1.1.1.1"));
    assert_eq!(cfg["dns"]["servers"][0]["detour"], json!("dns-egress"));
}

#[test]
fn wireguard_profiles_become_probe_endpoints_not_outbounds() {
    let wg = wireguard_profile();
    let refs: Vec<(&ServerProfile, u16)> = vec![(&wg, 42_000)];
    let cfg = probe_singbox_config(&refs, &DnsSpec::default(), true).expect("config");
    let endpoints = cfg["endpoints"].as_array().expect("wg endpoint");
    assert_eq!(endpoints[0]["type"], json!("wireguard"));
    assert_eq!(endpoints[0]["tag"], json!("s0"));
    assert_eq!(cfg["route"]["rules"][0]["outbound"], json!("s0"));
    assert_eq!(cfg["inbounds"][0]["listen_port"], json!(42_000));
}

#[test]
fn xray_probe_config_routes_each_inbound_tag_to_its_outbound() {
    let ss = ss_profile(1);
    let trojan = profile("trojan://secret@127.0.0.1:1#T");
    let refs: Vec<(&ServerProfile, u16)> = vec![(&ss, 43_000), (&trojan, 43_001)];
    let cfg = probe_xray_config(&refs, &DnsSpec::default()).expect("config");
    let inbounds = cfg["inbounds"].as_array().unwrap();
    assert_eq!(inbounds[0]["protocol"], json!("socks"));
    assert_eq!(inbounds[0]["listen"], json!("127.0.0.1"));
    assert_eq!(inbounds[0]["settings"]["udp"], json!(true));
    let outbounds = cfg["outbounds"].as_array().unwrap();
    assert_eq!(outbounds[0]["protocol"], json!("shadowsocks"));
    assert_eq!(outbounds[1]["protocol"], json!("trojan"));
    assert_eq!(outbounds[2]["protocol"], json!("freedom"));
    assert_eq!(outbounds[3]["protocol"], json!("blackhole"));
    let rules = cfg["routing"]["rules"].as_array().unwrap();
    // The lookup path is pinned direct before any profile rule is considered.
    assert_eq!(rules[0]["inboundTag"], json!(["dns"]));
    assert_eq!(rules[0]["outboundTag"], json!("direct"));
    assert_eq!(rules[1]["inboundTag"], json!(["chk0"]));
    assert_eq!(rules[1]["outboundTag"], json!("s0"));
    assert_eq!(rules[2]["outboundTag"], json!("s1"));
    assert_eq!(cfg["log"]["loglevel"], json!("none"));
    // Profile hostnames resolve over HTTPS, not through blocked UDP 53.
    assert_eq!(
        cfg["dns"]["servers"][0]["address"],
        json!("https://1.1.1.1/dns-query")
    );
}

#[test]
fn udp_only_profiles_are_rejected_by_xray_and_routed_to_singbox() {
    let hy2 = profile("hy2://password@127.0.0.1:1#H");
    let refs: Vec<(&ServerProfile, u16)> = vec![(&hy2, 44_000)];
    assert!(probe_xray_config(&refs, &DnsSpec::default()).is_err());
    assert!(probe_singbox_config(&refs, &DnsSpec::default(), true).is_ok());
}

#[test]
fn reserved_probe_ports_are_distinct() {
    let ports = reserve_ports(6).expect("ports");
    assert_eq!(ports.len(), 6);
    let mut sorted = ports.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), 6);
    assert!(reserve_ports(0).is_ok_and(|ports| ports.is_empty()));
}

#[test]
fn socks_udp_framing_is_stripped_for_every_address_type() {
    let mut v4 = vec![0, 0, 0, 0x01, 1, 1, 1, 1, 0, 53];
    v4.extend_from_slice(b"dns");
    assert_eq!(socks_udp_payload(&v4).unwrap(), b"dns");
    let mut domain = vec![0, 0, 0, 0x03, 3, b'a', b'b', b'c', 0, 53];
    domain.extend_from_slice(b"dns");
    assert_eq!(socks_udp_payload(&domain).unwrap(), b"dns");
    let mut v6 = vec![0u8; 22];
    v6[3] = 0x04;
    v6.extend_from_slice(b"dns");
    assert_eq!(socks_udp_payload(&v6).unwrap(), b"dns");
    assert!(socks_udp_payload(&[0, 0, 1, 0x01, 0, 0, 0, 0]).is_none());
    assert!(socks_udp_payload(&[0, 0, 0, 0x09, 0, 0, 0, 0]).is_none());
    assert!(socks_udp_payload(&[]).is_none());
}

#[test]
fn dns_query_targets_one_a_record_and_answers_must_match_the_id() {
    let query = dns_query("www.example.com").expect("query");
    assert_eq!(&query[2..4], &[0x01, 0x00]);
    assert_eq!(&query[4..6], &[0, 1]);
    assert_eq!(
        &query[12..29],
        &[
            3, b'w', b'w', b'w', 7, b'e', b'x', b'a', b'm', b'p', b'l', b'e', 3, b'c', b'o', b'm',
            0
        ]
    );
    assert_eq!(&query[query.len() - 4..], &[0, 1, 0, 1]);
    let long = format!("{}.example.com", "a".repeat(64));
    assert!(dns_query(&long).is_none());
    assert!(dns_query("").is_none());

    let mut answer = query.clone();
    answer[2] |= 0x80;
    assert!(dns_response_matches(&answer, &query));
    let mut wrong_id = answer.clone();
    wrong_id[0] ^= 0xff;
    assert!(!dns_response_matches(&wrong_id, &query));
    let mut not_an_answer = query.clone();
    not_an_answer[2] &= 0x7f;
    assert!(!dns_response_matches(&not_an_answer, &query));
    assert!(!dns_response_matches(&[0; 4], &query));
}

#[test]
fn udp_probe_name_prefers_the_url_host_and_never_an_ip_literal() {
    let numeric = profile("socks://10.0.0.1:1#D");
    let url = Url::parse("https://www.gstatic.com/generate_204").unwrap();
    assert_eq!(
        dns_query_name(&url, &numeric).as_deref(),
        Some("www.gstatic.com")
    );
    let ip_url = Url::parse("http://127.0.0.1:8080/probe").unwrap();
    assert_eq!(dns_query_name(&ip_url, &numeric), None);
    let mut named = numeric.clone();
    named.address = "server.example.com".into();
    assert_eq!(
        dns_query_name(&ip_url, &named).as_deref(),
        Some("server.example.com")
    );
}

#[tokio::test]
async fn a_silent_proxy_is_a_timeout_not_a_number() {
    // Accepts the TCP connection and never answers, so no latency can be real.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let hold = tokio::spawn(async move {
        loop {
            let (_stream, _peer) = listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });
    let url = Url::parse("http://127.0.0.1:9/probe").unwrap();
    let (proxy_ms, status, error) = http_probe(port, &url, Duration::from_millis(400)).await;
    assert_eq!(proxy_ms, None);
    assert_eq!(status, None);
    assert!(
        matches!(
            error.as_deref(),
            Some(ERROR_TIMEOUT) | Some(ERROR_UNAVAILABLE)
        ),
        "{error:?}"
    );
    hold.abort();
}

#[tokio::test]
async fn a_closed_proxy_port_is_unavailable() {
    let port = closed_port();
    let url = Url::parse("http://127.0.0.1:9/probe").unwrap();
    let (proxy_ms, _, error) = http_probe(port, &url, Duration::from_secs(4)).await;
    assert_eq!(proxy_ms, None);
    assert_eq!(error.as_deref(), Some(ERROR_UNAVAILABLE));
}

#[tokio::test]
async fn wait_listeners_reports_a_core_that_never_binds() {
    let profile = profile("socks://10.0.0.1:1#B");
    let released = closed_port();
    assert!(!wait_listeners(&[(&profile, released)]).await);
    let held = TcpListener::bind("127.0.0.1:0").unwrap();
    let held_port = held.local_addr().unwrap().port();
    assert!(wait_listeners(&[(&profile, held_port)]).await);
}

#[test]
fn merging_tcp_and_proxy_results_keeps_both_columns() {
    let mut report = Report::default();
    report.record(
        "k".into(),
        ProbeResult {
            at: 10,
            tcp_ms: Some(11),
            error: Some(ERROR_UNAVAILABLE.to_owned()),
            ..Default::default()
        },
    );
    report.record(
        "k".into(),
        ProbeResult {
            at: 20,
            proxy_ms: Some(140),
            udp_ms: Some(133),
            status: Some(204),
            ..Default::default()
        },
    );
    let result = &report.results["k"];
    assert_eq!(result.at, 20);
    assert_eq!(result.tcp_ms, Some(11));
    assert_eq!(result.proxy_ms, Some(140));
    assert_eq!(result.udp_ms, Some(133));
    assert_eq!(result.status, Some(204));
    // A real proxy answer clears the earlier TCP-only failure tag.
    assert_eq!(result.error, None);
    assert_eq!(result.rank_ms(), Some(140));
}

#[test]
fn a_later_failure_does_not_erase_an_earlier_measurement() {
    let mut result = ProbeResult {
        at: 1,
        proxy_ms: Some(90),
        ..Default::default()
    };
    result.merge(&ProbeResult {
        at: 2,
        error: Some(ERROR_TIMEOUT.to_owned()),
        ..Default::default()
    });
    assert_eq!(result.proxy_ms, Some(90));
    assert!(result.is_timeout());
    assert!(!result.is_unavailable());
    assert_eq!(result.rank_ms(), Some(90));
}

#[test]
fn profiles_without_an_endpoint_are_never_measured() {
    let settings = AppSettings::default();
    let prober = Prober::new(None, None, ProbeConfig::from_settings(&settings));
    let mut unusable = profile("socks://127.0.0.1:1#U");
    unusable.address = String::new();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let report = runtime.block_on(prober.run(std::slice::from_ref(&unusable)));
    assert!(report.results.is_empty());
    assert_eq!(report.proxy_attempted, 0);
    assert!(!report.proxy_usable());
}

#[test]
fn cache_roundtrips_and_expired_entries_are_dropped_on_flush() {
    let root = scratch("cache");
    let storage = Storage::open_at(root.clone()).unwrap();
    let mut cache = ProbeCache::open(&storage);
    assert!(cache.is_empty());
    let now = ProbeResult::now();
    cache.record(
        "fast",
        &ProbeResult {
            at: now,
            proxy_ms: Some(50),
            ..Default::default()
        },
    );
    cache.record(
        "ancient",
        &ProbeResult {
            at: now - CACHE_RETENTION.as_secs() * 2,
            proxy_ms: Some(51),
            error: Some(ERROR_UNAVAILABLE.to_owned()),
            ..Default::default()
        },
    );
    assert_eq!(cache.len(), 2);
    assert!(cache.fresh("fast", Duration::from_secs(900)).is_some());
    assert!(cache.fresh("ancient", Duration::from_secs(900)).is_none());
    cache.flush().unwrap();
    let body = std::fs::read_to_string(cache.path().expect("stored cache")).unwrap();
    assert!(body.contains("\"proxy_ms\""));
    // Latency values are not secrets, and the cache holds no profile data.
    assert!(!body.contains(UUID));
    let reloaded = ProbeCache::open(&storage);
    assert_eq!(reloaded.get("fast").and_then(|r| r.proxy_ms), Some(50));
    assert!(reloaded.get("ancient").is_none());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn cache_merges_a_new_tcp_result_into_an_existing_proxy_value() {
    let root = scratch("cache-merge");
    let storage = Storage::open_at(root.clone()).unwrap();
    let mut cache = ProbeCache::open(&storage);
    let now = ProbeResult::now();
    cache.record(
        "node",
        &ProbeResult {
            at: now,
            proxy_ms: Some(120),
            ..Default::default()
        },
    );
    cache.record(
        "node",
        &ProbeResult {
            at: now,
            tcp_ms: Some(9),
            ..Default::default()
        },
    );
    let stored = cache.get("node").unwrap();
    assert_eq!(stored.proxy_ms, Some(120));
    assert_eq!(stored.tcp_ms, Some(9));
    assert_eq!(cache.len(), 1);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_corrupt_cache_file_is_ignored_not_fatal() {
    let root = scratch("cache-corrupt");
    let storage = Storage::open_at(root.clone()).unwrap();
    std::fs::write(storage.cache_dir().join(CACHE_NAME), b"{ not json").unwrap();
    let cache = ProbeCache::open(&storage);
    assert!(cache.is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn profiles_are_grouped_by_the_core_that_would_carry_them() {
    let settings = AppSettings::default();
    let prober = Prober::new(
        Some("sing-box.exe".into()),
        Some("xray.exe".into()),
        ProbeConfig::from_settings(&settings),
    );
    let hy2 = profile("hy2://password@127.0.0.1:1#H");
    let vmess = ss_profile(1);
    assert_eq!(prober.core_for(&hy2), CoreKind::SingBox);
    // The default preference keeps TCP-friendly profiles on sing-box too.
    assert_eq!(prober.core_for(&vmess), CoreKind::SingBox);

    let xray_first = AppSettings {
        preferred_core: Some("xray".into()),
        ..Default::default()
    };
    let prober = Prober::new(None, None, ProbeConfig::from_settings(&xray_first));
    assert_eq!(prober.core_for(&hy2), CoreKind::SingBox);
    assert_eq!(prober.core_for(&vmess), CoreKind::Xray);
}

/// A profile with disabled certificate verification is never checked, because
/// the connection path refuses to start it either.
#[tokio::test]
async fn insecure_profiles_are_skipped_instead_of_quietly_probed() {
    let mut insecure = profile("trojan://secret@127.0.0.1:1#Insecure");
    insecure.tls.insecure = true;
    let live = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = live.local_addr().unwrap().port();
    let safe = profile(&format!("socks://127.0.0.1:{port}#Safe"));
    let settings = AppSettings {
        proxy_latency_check: false,
        ..Default::default()
    };
    let prober = Prober::new(None, None, ProbeConfig::from_settings(&settings));
    let report = prober.run(&[insecure.clone(), safe.clone()]).await;
    assert_eq!(
        report.results[&insecure.dedup_key()].error.as_deref(),
        Some(ERROR_INSECURE)
    );
    assert_eq!(report.results[&insecure.dedup_key()].tcp_ms, None);
    assert!(report.results[&safe.dedup_key()].tcp_ms.is_some());
}

#[tokio::test]
async fn missing_core_binaries_are_reported_instead_of_being_faked() {
    let settings = AppSettings::default();
    let prober = Prober::new(None, None, ProbeConfig::from_settings(&settings));
    let report = prober
        .run(&[
            profile("socks://127.0.0.1:1#A"),
            profile("socks://127.0.0.1:2#B"),
        ])
        .await;
    assert_eq!(report.results.len(), 2);
    assert_eq!(report.unavailable.as_deref(), Some(ERROR_NO_CORE));
    assert_eq!(report.proxy_attempted, 0);
    for result in report.results.values() {
        assert_eq!(result.error.as_deref(), Some(ERROR_NO_CORE));
        assert_eq!(result.proxy_ms, None);
        assert_eq!(result.tcp_ms, None);
    }
}

#[tokio::test]
async fn disabled_proxy_check_yields_tcp_only_results() {
    let settings = AppSettings {
        proxy_latency_check: false,
        ..Default::default()
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let live = listener.local_addr().unwrap().port();
    let prober = Prober::new(None, None, ProbeConfig::from_settings(&settings));
    let report = prober
        .run(&[profile(&format!("socks://127.0.0.1:{live}#L"))])
        .await;
    let result = report.results.values().next().expect("one profile");
    assert!(result.tcp_ms.is_some());
    assert_eq!(result.proxy_ms, None);
    assert_eq!(report.proxy_attempted, 0);
    assert_eq!(report.proxy_measured, 0);
    assert!(!report.proxy_usable());
    // The listener is still alive here: TCP connect succeeded for real.
    drop(listener);
}

/// Real end-to-end check: the batch config must be accepted by both installed
/// cores, and dead loopback endpoints must produce no latency number.
#[tokio::test]
async fn cores_accept_probe_configs_and_dead_endpoints_stay_unmeasured() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let storage = scratch("cores");
    let manager = CoreManager::discover(&root, storage.clone());
    let settings = AppSettings {
        proxy_probe_timeout_ms: vrt_config::PROBE_TIMEOUT_MIN_MS,
        ..Default::default()
    };
    let profiles = vec![
        profile(&format!(
            "vless://{UUID}@127.0.0.1:1?security=tls&sni=v.test#V"
        )),
        ss_profile(2),
        profile("trojan://secret@127.0.0.1:3#T"),
        profile("hy2://password@127.0.0.1:4#H"),
        profile("socks://127.0.0.1:5#S"),
    ];

    if let Some(exe) = manager.singbox_exe.clone() {
        let entries: Vec<(&ServerProfile, u16)> = profiles
            .iter()
            .zip(reserve_ports(profiles.len()).unwrap())
            .collect();
        let cfg =
            probe_singbox_config(&entries, &DnsSpec::default(), true).expect("sing-box config");
        let body = serde_json::to_vec(&cfg).unwrap();
        CoreManager::validate_input(CoreKind::SingBox, &exe, Some(&body), None)
            .await
            .expect("sing-box must accept the probe config");
    } else {
        eprintln!("sing-box not installed; skipping its config check");
    }

    if let Some(exe) = manager.xray_exe.clone() {
        let tcp_profiles: Vec<&ServerProfile> = profiles
            .iter()
            .filter(|profile| !matches!(profile.params, ProtocolParams::Hysteria2(_)))
            .collect();
        let entries: Vec<(&ServerProfile, u16)> = tcp_profiles
            .iter()
            .copied()
            .zip(reserve_ports(tcp_profiles.len()).unwrap())
            .collect();
        let cfg = probe_xray_config(&entries, &DnsSpec::default()).expect("xray config");
        let body = serde_json::to_vec(&cfg).unwrap();
        CoreManager::validate_input(CoreKind::Xray, &exe, Some(&body), None)
            .await
            .expect("xray must accept the probe config");
    } else {
        eprintln!("xray not installed; skipping its config check");
    }

    if manager.singbox_exe.is_none() {
        eprintln!("sing-box not installed; skipping the live batch");
        return;
    }
    let prober = Prober::new(
        manager.singbox_exe.clone(),
        manager.xray_exe.clone(),
        ProbeConfig::from_settings(&settings),
    );
    let report = prober.run(&profiles).await;
    assert_eq!(report.proxy_attempted, profiles.len());
    assert_eq!(report.results.len(), profiles.len());
    for (key, result) in &report.results {
        assert_eq!(
            result.proxy_ms, None,
            "a dead endpoint must not produce a latency for {key}"
        );
        assert!(
            result.error.is_some(),
            "a dead endpoint must report a reason for {key}"
        );
        assert_eq!(result.tcp_ms, None);
    }
    assert!(!report.proxy_usable());
    let _ = std::fs::remove_dir_all(&storage);
}

#[tokio::test]
async fn a_refused_loopback_connect_is_not_reported_as_a_timeout() {
    // On a host with an active VPN stack a refused loopback connect can take
    // about two seconds to surface, so the budget must be realistic.
    let dead = closed_port();
    assert_eq!(
        crate::latency::probe_tcp_state("127.0.0.1", dead, Duration::from_secs(4)).await,
        crate::latency::TcpProbe::Refused
    );
    let live = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = live.local_addr().unwrap().port();
    assert!(matches!(
        crate::latency::probe_tcp_state("127.0.0.1", port, Duration::from_secs(4)).await,
        crate::latency::TcpProbe::Connected(_)
    ));
}
