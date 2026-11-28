//! End-to-end lifecycle tests against the REAL core binaries under cores/.
//! No system routing changes
//! (proxy-only mode, no TUN, no routes, no firewall).

use std::path::Path;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use vrt_config::{DnsMode, RoutingMode};
use vrt_core::backend::{CoreKind, CoreManager};
use vrt_core::config_gen::GenOptions;
use vrt_core::metrics::MetricsClient;
use vrt_protocols::{
    Protocol, ProtocolParams, Security, ServerProfile, ShadowsocksParams, Transport,
};

fn workspace_root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn temp_state(name: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("vrt-e2e-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// A "direct" profile is not expressible as a ServerProfile, so for lifecycle
/// tests we use a Shadowsocks profile pointed at a dead address — the core
/// still starts, listens on inbounds and serves the metrics API. Traffic
/// counters are then verified via a request that fails upstream but is
/// counted by the inbound. For real traffic we instead run sing-box with a
/// local SOCKS upstream profile (see socks_loop_profile).
fn socks_loop_profile(port: u16) -> ServerProfile {
    ServerProfile {
        name: "e2e-socks".into(),
        address: "127.0.0.1".into(),
        port,
        protocol: Protocol::Socks,
        params: ProtocolParams::Socks(Default::default()),
        transport: Transport::Tcp,
        transport_params: Default::default(),
        security: Security::None,
        tls: Default::default(),
        reality: None,
        subscription_id: None,
        country_hint: None,
        favorite: false,
    }
}

fn ss_dead_profile() -> ServerProfile {
    ServerProfile {
        name: "e2e-ss".into(),
        address: "127.0.0.1".into(),
        port: 9, // discard port, nothing listens
        protocol: Protocol::Shadowsocks,
        params: ProtocolParams::Shadowsocks(ShadowsocksParams {
            method: "aes-128-gcm".into(),
            password: "e2e-test-password".into(),
        }),
        transport: Transport::Tcp,
        transport_params: Default::default(),
        security: Security::None,
        tls: Default::default(),
        reality: None,
        subscription_id: None,
        country_hint: None,
        favorite: false,
    }
}

fn opts_for(base: u16) -> GenOptions {
    GenOptions {
        routing_mode: RoutingMode::SystemProxy,
        socks_port: base,
        http_port: base + 1,
        clash_api_port: base + 17,
        xray_api_port: base + 18,
        dns_mode: DnsMode::System,
        system_dns_servers: vec!["1.1.1.1".into()],
        ..Default::default()
    }
}

#[tokio::test]
async fn singbox_lifecycle_and_metrics() {
    let root = workspace_root();
    let state = temp_state("sb");
    let mgr = CoreManager::discover(&root, state.clone());
    if mgr.singbox_exe.is_none() {
        eprintln!("sing-box not installed; skipping");
        return;
    }
    let profile = ss_dead_profile();
    let opts = opts_for(23080);
    let mut running = mgr
        .start(CoreKind::SingBox, &profile, &opts)
        .await
        .expect("sing-box start");
    assert!(running.pid().is_some());
    assert!(running.is_running());

    // Drive one request through the inbound; upstream is dead but the inbound
    // counters must record the bytes we sent.
    let probe =
        vrt_core::latency::probe_socks5(23080, "example.com", 80, Duration::from_secs(5)).await;
    assert!(probe.tcp_ms.is_some(), "local inbound must accept TCP");

    let metrics = MetricsClient::singbox(23097);
    let snap = metrics.snapshot().await.expect("clash api reachable");
    assert!(snap.upload_total.is_some());
    assert!(snap.download_total.is_some());
    assert!(snap.memory_bytes.unwrap_or(0) > 0);

    assert_eq!(std::fs::read_dir(&state).unwrap().count(), 0);
    running.stop().await.expect("clean stop");
    assert!(
        std::fs::read_dir(&state).unwrap().next().is_none(),
        "runtime must not write credentials to disk"
    );
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn xray_lifecycle_and_stats() {
    let root = workspace_root();
    let state = temp_state("xr");
    let mgr = CoreManager::discover(&root, state.clone());
    if mgr.xray_exe.is_none() {
        eprintln!("xray not installed; skipping");
        return;
    }
    let profile = ss_dead_profile();
    let opts = opts_for(23280);
    let mut running = mgr
        .start(CoreKind::Xray, &profile, &opts)
        .await
        .expect("xray start");
    assert!(running.is_running());

    let probe =
        vrt_core::latency::probe_socks5(23280, "example.com", 80, Duration::from_secs(5)).await;
    assert!(probe.tcp_ms.is_some(), "local inbound must accept TCP");

    let metrics = MetricsClient::xray(23298, mgr.xray_exe.clone().unwrap());
    let snap = metrics.snapshot().await.expect("xray stats api reachable");
    // Inbound received our SOCKS handshake even though upstream is dead.
    assert!(snap.upload_total.is_some());

    assert_eq!(std::fs::read_dir(&state).unwrap().count(), 0);
    running.stop().await.expect("clean stop");
    assert_eq!(std::fs::read_dir(&state).unwrap().count(), 0);
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn invalid_profile_fails_validation_not_silent_start() {
    let root = workspace_root();
    let state = temp_state("bad");
    let mgr = CoreManager::discover(&root, state.clone());
    if mgr.singbox_exe.is_none() {
        return;
    }
    let mut profile = ss_dead_profile();
    // sing-box rejects an empty shadowsocks method at check time.
    profile.params = ProtocolParams::Shadowsocks(ShadowsocksParams {
        method: String::new(),
        password: "x".into(),
    });
    let opts = opts_for(23480);
    let r = mgr.start(CoreKind::SingBox, &profile, &opts).await;
    assert!(r.is_err(), "invalid config must fail validation");
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn socks_upstream_chain_real_traffic() {
    // Chain: probe -> sing-box mixed inbound -> sing-box socks outbound ->
    // second sing-box mixed inbound (acting as upstream SOCKS server) -> direct.
    // Verifies real byte counters end to end without any external VPN server.
    let root = workspace_root();
    let state = temp_state("chain");
    let mgr = CoreManager::discover(&root, state.clone());
    if mgr.singbox_exe.is_none() {
        return;
    }
    // Upstream: plain sing-box with mixed inbound and direct outbound.
    let up_cfg = serde_json::json!({
        "log": {"level": "info"},
        "dns": {"servers": [{"type": "udp", "tag": "d", "server": "1.1.1.1"}], "final": "d"},
        "inbounds": [{"type": "mixed", "tag": "up-in", "listen": "127.0.0.1", "listen_port": 23790}],
        "outbounds": [{"type": "direct", "tag": "direct"}],
        "route": {"default_domain_resolver": "d", "final": "direct"}
    });
    let up_path = mgr
        .write_and_validate(CoreKind::SingBox, &up_cfg)
        .await
        .unwrap();
    let exe = mgr.singbox_exe.clone().unwrap();
    let log = state.join("up.log");
    let mut upstream = vrt_core::process::CoreProcess::spawn(
        &exe,
        &["run", "-c", up_path.to_str().unwrap(), "--disable-color"],
        exe.parent().unwrap(),
        &log,
    )
    .await
    .expect("upstream start");

    let http = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let http_port = http.local_addr().unwrap().port();
    let responder = tokio::spawn(async move {
        let (mut client, _) = http.accept().await.unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") && request.len() < 4096 {
            request.push(client.read_u8().await.unwrap());
        }
        assert!(request.starts_with(b"GET / HTTP/1.1\r\n"));
        client
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOK")
            .await
            .unwrap();
    });
    let mut front_cfg = mgr
        .generate(
            CoreKind::SingBox,
            &socks_loop_profile(23790),
            &opts_for(23680),
        )
        .unwrap();
    // Deliberately send the loopback HTTP endpoint through the upstream core.
    front_cfg["route"]["rules"] = serde_json::json!([]);
    let front = CoreManager::discover(&root, state.join("front"));
    let front_path = front
        .write_and_validate(CoreKind::SingBox, &front_cfg)
        .await
        .unwrap();
    let mut running = vrt_core::process::CoreProcess::spawn(
        &exe,
        &["run", "-c", front_path.to_str().unwrap(), "--disable-color"],
        exe.parent().unwrap(),
        &state.join("front.log"),
    )
    .await
    .expect("front start");

    let probe =
        vrt_core::latency::probe_socks5(23680, "127.0.0.1", http_port, Duration::from_secs(5))
            .await;
    assert!(
        probe.http_ms.is_some(),
        "real HTTP through chain must succeed: {probe:?}"
    );
    assert_eq!(probe.http_status, Some(200));
    tokio::time::timeout(Duration::from_secs(5), responder)
        .await
        .unwrap()
        .unwrap();
    assert!(
        upstream
            .log_tail(4096)
            .contains(&format!("inbound connection to 127.0.0.1:{http_port}")),
        "upstream core must observe the HTTP connection"
    );

    let snap = MetricsClient::singbox(23697).snapshot().await.unwrap();
    assert!(
        snap.download_total.unwrap_or(0) > 0,
        "real download bytes expected"
    );
    assert!(
        snap.upload_total.unwrap_or(0) > 0,
        "real upload bytes expected"
    );

    running.stop().await.unwrap();
    upstream.stop().await.unwrap();
    let _ = std::fs::remove_file(&up_path);
    let _ = std::fs::remove_dir_all(&state);
}

#[cfg(windows)]
#[tokio::test]
async fn singbox_matches_windows_executable_on_live_loopback_traffic() {
    use vrt_config::{RouteAction, SplitMode, SplitRule};
    use vrt_core::split::compile_split_rules;

    let state = temp_state("app-split");
    let mgr = CoreManager::discover(&workspace_root(), state.clone());
    let exe = mgr
        .exe_for(CoreKind::SingBox)
        .expect("sing-box must be installed");
    let current = std::env::current_exe().unwrap();
    let exact = current.to_str().unwrap().to_uppercase();
    let http = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let http_port = http.local_addr().unwrap().port();
    let responder = tokio::spawn(async move {
        for _ in 0..2 {
            let (mut client, _) = http.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") && request.len() < 4096 {
                request.push(client.read_u8().await.unwrap());
            }
            assert!(request.starts_with(b"GET / HTTP/1.1\r\n"));
            client
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .await
                .unwrap();
        }
    });
    for (action, path, expected_rule) in [
        (RouteAction::Block, exact.clone(), Some("=> reject")),
        (RouteAction::Tunnel, exact.clone(), Some("=> route(proxy)")),
        (RouteAction::Direct, exact, Some("=> route(direct)")),
        (RouteAction::Block, r"C:\Unrelated\other.exe".into(), None),
    ] {
        let options = GenOptions {
            routing_mode: RoutingMode::Tun,
            split: compile_split_rules(
                SplitMode::Include,
                &[SplitRule {
                    path,
                    action,
                    enabled: true,
                    include_children: false,
                    label: None,
                }],
            ),
            ..opts_for(23880)
        };
        let profile = ss_dead_profile();
        let mut config = mgr.generate(CoreKind::SingBox, &profile, &options).unwrap();
        let tun = mgr
            .write_and_validate(CoreKind::SingBox, &config)
            .await
            .expect("installed sing-box accepts the TUN schema without running it");
        std::fs::remove_file(tun).unwrap();

        // Exercise the same routing rules against actual Windows sockets while
        // keeping the test listener local and leaving system routes untouched.
        config["inbounds"] = serde_json::json!([{
            "type": "mixed", "tag": "tun-in", "listen": "127.0.0.1", "listen_port": options.socks_port
        }]);
        config["experimental"]["cache_file"]["enabled"] = false.into();
        config["log"]["level"] = "debug".into();
        let path = mgr
            .write_and_validate(CoreKind::SingBox, &config)
            .await
            .unwrap();
        let log = state.join("split.log");
        let mut running = vrt_core::process::CoreProcess::spawn(
            exe,
            &["run", "-c", path.to_str().unwrap(), "--disable-color"],
            exe.parent().unwrap(),
            &log,
        )
        .await
        .unwrap();
        let result = vrt_core::latency::probe_socks5(
            options.socks_port,
            "127.0.0.1",
            http_port,
            Duration::from_secs(4),
        )
        .await;
        let log = running.log_tail(4096);
        running.stop().await.unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(result.tcp_ms.is_some(), "{result:?}\n{log}");
        if action != RouteAction::Direct && expected_rule.is_some() {
            assert!(result.http_status.is_none(), "{result:?}\n{log}");
        } else {
            assert_eq!(result.http_status, Some(200), "{result:?}\n{log}");
        }
        if let Some(action) = expected_rule {
            assert!(
                log.lines()
                    .any(|line| { line.contains("process_path_regex=") && line.ends_with(action) }),
                "{log}"
            );
        }
    }
    tokio::time::timeout(Duration::from_secs(5), responder)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(&state);
}
