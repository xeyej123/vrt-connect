//! Service-side sing-box/Wintun session.
use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener},
    time::Duration,
};

use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use vrt_config::{DnsMode, RouteAction, RoutingMode, SplitMode, SplitRule};
use vrt_network_windows::{
    adapters::{AdapterInfo, list_adapters},
    dns_guard::DnsGuard,
    route_lease::{self, IPV4_GATEWAY, IPV6_GATEWAY, RouteLease},
    routes::{list_ip_routes, route_interface, route_source},
    service::{self, TunnelReady, TunnelRequest, TunnelSession},
};

use crate::{
    backend::{CoreKind, CoreManager},
    config_gen::{GenOptions, generate_singbox_config},
    local_network::{self, LocalNetwork},
    process::CoreProcess,
    split::compile_split_rules,
};

struct Session {
    // Drop order removes routes before terminating the core on cancellation.
    routes: RouteLease,
    core: CoreProcess,
    _dns_guard: Option<DnsGuard>,
    _split_probe: Option<SplitProbe>,
    ready: TunnelReady,
    destinations: Vec<IpAddr>,
    /// Subnets baked into the running config. A subnet that disappears ends the session.
    local_networks: Option<Vec<LocalNetwork>>,
}

pub fn dispatch(owner_sid: String) -> io::Result<()> {
    service::dispatch(owner_sid, |request| Box::pin(start(request)))
}

async fn start(request: TunnelRequest) -> io::Result<Box<dyn TunnelSession>> {
    if request.profile.tls.insecure
        || !(1280..=9000).contains(&request.mtu)
        || request.rules.len() > 128
        || (request.domain_routing.enabled
            && (!request.scoped.is_empty()
                || request.domain_routing.exceptions.len()
                    > vrt_config::DomainRouting::MAX_EXCEPTIONS))
        || request.profile.port == 0
        || request.profile.address.is_empty()
        || request.scoped.len() > 16
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unsupported TUN settings",
        ));
    }
    let journal = service::journal_path()?;
    route_lease::recover(&journal)?;
    let directory = journal
        .parent()
        .ok_or_else(|| io::Error::other("missing service directory"))?;
    let exe = directory.join("sing-box.exe");
    if !exe.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "sing-box.exe is missing from the service installation",
        ));
    }
    let destinations = route_checks(&request.scoped, request.ipv6);
    if request.scoped.is_empty() {
        check_full_tunnel_uplink(&destinations)?;
    }
    let uplink = uplink()?;
    let alias = route_lease::adapter_name()?;
    if route_lease::adapter_exists(&alias)? {
        return Err(io::Error::other("Wintun adapter already exists"));
    }
    let metrics_port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
        .local_addr()?
        .port();
    let metrics_secret = route_lease::adapter_name()?;
    let system_dns_servers = vrt_network_windows::system_dns_servers().unwrap_or_default();
    let local_networks = if request.bypass_local_network {
        Some(
            local_network::detect()
                .map_err(|error| io::Error::other(format!("reading local networks: {error}")))?,
        )
    } else {
        None
    };
    let opts = GenOptions {
        routing_mode: RoutingMode::Tun,
        ipv6: request.ipv6,
        tun_mtu: request.mtu,
        dns_mode: if request.scoped.is_empty() {
            request.dns.for_full_tun()
        } else {
            request.dns
        },
        doh_server: request.doh_server,
        split: compile_split_rules(request.split, &request.rules),
        domain_routing: request.domain_routing,
        clash_api_port: metrics_port,
        system_dns_servers,
        bypass_local_network: request.bypass_local_network,
        local_networks: local_networks.clone().unwrap_or_default(),
        ..Default::default()
    };
    let mut config = generate_singbox_config(&request.profile, &opts).map_err(io::Error::other)?;
    let mut split_probe = None;
    let mut addresses = vec!["172.27.251.1/30"];
    let mut dns = vec![IPV4_GATEWAY];
    if request.ipv6 {
        addresses.push("fd37:8b63:7b19::1/126");
        dns.push(IPV6_GATEWAY);
    }
    config["inbounds"] = json!([{
        "type": "tun", "tag": "tun-in", "interface_name": alias,
        "address": addresses, "mtu": request.mtu,
        // The Windows system stack preserves socket attribution. gVisor
        // can complete the connection before Windows reports its owner.
        "auto_route": false, "strict_route": false, "stack": "system",
        "dns_mode": "disabled"
    }]);
    config["route"]["rules"]
        .as_array_mut()
        .ok_or_else(|| io::Error::other("missing TUN rules"))?
        .insert(
            0,
            json!({"inbound":"tun-in", "ip_cidr":dns, "port":53, "action":"hijack-dns"}),
        );
    if !opts.split.rules.is_empty() {
        protect_split_routes(&mut config, &exe, opts.split.rules.len())?;
        split_probe = Some(SplitProbe::prepare(&mut config, opts.split.rules.len())?);
    }
    config["route"]["auto_detect_interface"] = false.into();
    config["route"]["default_interface"] = uplink.friendly_name.clone().into();
    if opts.domain_routing.enabled
        || !opts.split.rules.is_empty()
        || request.split == SplitMode::Include
    {
        let sources = [
            route_source(uplink.if_index, UPLINK_PROBE).ok(),
            route_source(uplink.if_index, "2606:4700:4700::1111".parse().unwrap()).ok(),
        ];
        configure_direct(&mut config, &uplink.friendly_name, sources)?;
    }
    config["experimental"]["cache_file"]["enabled"] = false.into();
    config["experimental"]["clash_api"]["secret"] = metrics_secret.clone().into();
    config["log"] = if request.probe_diagnostics
        && !request.scoped.is_empty()
        && !opts.split.rules.is_empty()
    {
        // The authorized probe reads the existing authenticated loopback
        // API. Child output remains discarded and no raw logs go to disk.
        json!({"level": "debug"})
    } else {
        json!({"disabled": true})
    };
    // Use explicit bootstrap servers reachable via the pre-existing interface.
    // A Windows local resolver could recurse into our own per-interface DNS.
    if opts.domain_routing.enabled || matches!(opts.dns_mode, DnsMode::Doh | DnsMode::Vpn) {
        config["dns"]["servers"][1] = json!({
            "type": "udp", "tag": "dns-direct",
            "server": opts.system_dns_servers.first().map(String::as_str).unwrap_or("1.1.1.1")
        });
        if request.scoped.is_empty() {
            restrict_dns_bootstrap(&mut config)?;
        }
    }
    let body = serde_json::to_vec(&config)?;
    CoreManager::validate_input(CoreKind::SingBox, &exe, Some(&body), None)
        .await
        .map_err(io::Error::other)?;
    // On error, drop routes and core before removing the DNS guard.
    let dns_guard;
    let mut core = CoreProcess::spawn_with_config(&exe, &["run", "-c", "stdin"], directory, &body)
        .await
        .map_err(io::Error::other)?;
    wait_adapter(&alias, &mut core).await?;
    let index = route_lease::adapter_index(&alias)?;
    dns_guard = if request.scoped.is_empty() {
        Some(
            DnsGuard::install(index, &exe, &resolver_permits(&local_networks)).map_err(
                |error| io::Error::other(format!("installing DNS leak protection: {error}")),
            )?,
        )
    } else {
        None
    };
    let routes = RouteLease::install(&journal, alias, request.ipv6, &request.scoped)
        .map_err(|error| io::Error::other(format!("installing Wintun routes: {error}")))?;
    let interface_index = routes.interface_index;
    if interface_index != index {
        return Err(io::Error::other("Wintun interface changed during startup"));
    }
    verify_selection(&destinations, interface_index)?;
    routes.activate_dns()?;
    if let Some(probe) = &split_probe {
        probe.wait(&mut core).await?;
        verify_selection(&destinations, interface_index)?;
    }
    let pid = core
        .pid()
        .ok_or_else(|| io::Error::other("sing-box exited during startup"))?;
    Ok(Box::new(Session {
        routes,
        core,
        _dns_guard: dns_guard,
        _split_probe: split_probe,
        ready: TunnelReady {
            pid,
            interface_index,
            metrics_port,
            metrics_secret,
            local_bypass: request.bypass_local_network,
        },
        destinations,
        local_networks,
    }))
}

const UPLINK_PROBE: IpAddr = IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8));

/// LAN DNS servers the DNS guard may permit on port 53. None (bypass off)
/// permits nothing and keeps the pre-feature blocking exactly as it was.
fn resolver_permits(local_networks: &Option<Vec<LocalNetwork>>) -> Vec<IpAddr> {
    let mut out = Vec::new();
    for network in local_networks.as_deref().unwrap_or_default() {
        for resolver in &network.resolvers {
            if !out.contains(resolver) {
                out.push(*resolver);
            }
        }
    }
    out
}

fn restrict_dns_bootstrap(config: &mut serde_json::Value) -> io::Result<()> {
    let resolver = config["dns"]["final"]
        .as_str()
        .ok_or_else(|| io::Error::other("missing tunnel DNS resolver"))?
        .to_owned();
    let section = if config.get("endpoints").is_some() {
        "endpoints"
    } else {
        "outbounds"
    };
    let upstream = config[section]
        .as_array_mut()
        .and_then(|items| items.iter_mut().find(|item| item["tag"] == "proxy"))
        .ok_or_else(|| io::Error::other("missing tunnel outbound"))?;
    upstream["domain_resolver"] = "dns-direct".into();
    config["route"]["default_domain_resolver"] = resolver.into();
    Ok(())
}

fn protect_split_routes(
    config: &mut serde_json::Value,
    core: &std::path::Path,
    application_rules: usize,
) -> io::Result<()> {
    let core_owner = SplitRule {
        path: core
            .to_str()
            .ok_or_else(|| io::Error::other("invalid core executable path"))?
            .into(),
        enabled: true,
        action: RouteAction::Block,
        include_children: false,
        label: None,
    };
    let loop_guard = compile_split_rules(SplitMode::Exclude, &[core_owner])
        .rules
        .pop()
        .ok_or_else(|| io::Error::other("could not compile the core loop guard"))?;
    let rules = config["route"]["rules"]
        .as_array_mut()
        .ok_or_else(|| io::Error::other("missing TUN rules"))?;
    // Reject a recaptured core connection before it can use an app rule
    // or fall through to the VPN. Only the installed core path matches.
    rules.insert(0, loop_guard);
    // Missing attribution must not turn BLOCK or DIRECT into TUNNEL.
    rules.insert(
        4 + application_rules,
        json!({
            "type":"logical","mode":"and",
            "rules":[{"inbound":"tun-in"},{"process_path_regex":[".+"],"invert":true}],
            "action":"reject"
        }),
    );
    Ok(())
}

/// Prove Windows app attribution through the actual core before handing out
/// a ready session. The probe's only destination is the local Wintun peer;
/// an exact service-image rule redirects it to a short-lived loopback listener.
struct SplitProbe {
    listener: tokio::net::TcpListener,
    port: u16,
    challenge: String,
}

impl SplitProbe {
    fn prepare(config: &mut serde_json::Value, application_rules: usize) -> io::Result<Self> {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let executable = std::env::current_exe()?;
        let owner = SplitRule {
            path: executable
                .to_str()
                .ok_or_else(|| io::Error::other("invalid service executable path"))?
                .into(),
            enabled: true,
            action: RouteAction::Direct,
            include_children: false,
            label: None,
        };
        let mut rule = compile_split_rules(SplitMode::Exclude, &[owner])
            .rules
            .pop()
            .ok_or_else(|| io::Error::other("could not compile the split readiness rule"))?;
        rule["ip_cidr"] = json!([format!("{IPV4_GATEWAY}/32")]);
        rule["port"] = json!(port);
        rule["network"] = json!("tcp");
        rule["outbound"] = json!("split-readiness");
        rule["override_address"] = json!("127.0.0.1");
        config["route"]["rules"]
            .as_array_mut()
            .ok_or_else(|| io::Error::other("missing TUN rules"))?
            .insert(5 + application_rules, rule);
        config["outbounds"]
            .as_array_mut()
            .ok_or_else(|| io::Error::other("missing TUN outbounds"))?
            .push(
                json!({"type":"direct","tag":"split-readiness","inet4_bind_address":"127.0.0.1"}),
            );
        Ok(Self {
            listener: tokio::net::TcpListener::from_std(listener)?,
            port,
            challenge: route_lease::adapter_name()?,
        })
    }

    async fn wait(&self, core: &mut CoreProcess) -> io::Result<()> {
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                if !core.is_running() {
                    return Err(io::Error::other(
                        "sing-box exited while checking split attribution",
                    ));
                }
                let expected = self.challenge.as_bytes();
                let mut received = vec![0; expected.len()];
                let verified = tokio::time::timeout(Duration::from_millis(350), async {
                    let outgoing = async {
                        let mut stream =
                            tokio::net::TcpStream::connect((IPV4_GATEWAY, self.port)).await?;
                        stream.write_all(expected).await?;
                        let mut reply = [0];
                        stream.read_exact(&mut reply).await?;
                        Ok::<_, io::Error>(reply == [1])
                    };
                    let incoming = async {
                        let (mut stream, _) = self.listener.accept().await?;
                        stream.read_exact(&mut received).await?;
                        stream.write_all(&[u8::from(received == expected)]).await?;
                        Ok::<_, io::Error>(())
                    };
                    tokio::try_join!(outgoing, incoming).map(|(ok, ())| ok)
                })
                .await;
                if matches!(verified, Ok(Ok(true))) {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(120)).await;
            }
        })
        .await
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "sing-box did not verify Windows split attribution",
            )
        })?
    }
}

pub(crate) fn uplink() -> io::Result<AdapterInfo> {
    let index = route_interface(UPLINK_PROBE).map_err(io::Error::other)?;
    list_adapters()
        .map_err(io::Error::other)?
        .into_iter()
        .find(|adapter| {
            adapter.if_index == index && adapter.up && !adapter.friendly_name.starts_with("vrt-")
        })
        .ok_or_else(|| io::Error::other("could not identify the upstream interface"))
}

fn configure_direct(
    config: &mut serde_json::Value,
    interface: &str,
    sources: [Option<IpAddr>; 2],
) -> io::Result<()> {
    let direct = config["outbounds"]
        .as_array_mut()
        .and_then(|outbounds| {
            outbounds
                .iter_mut()
                .find(|outbound| outbound["tag"] == "direct")
        })
        .ok_or_else(|| io::Error::other("missing direct outbound"))?;
    // Keep both interface and source selection on the pre-TUN uplink,
    // even when the destination's most specific route is now on Wintun.
    direct["bind_interface"] = interface.into();
    if let Some(IpAddr::V4(source)) = sources[0].filter(|source| !source.is_unspecified()) {
        direct["inet4_bind_address"] = source.to_string().into();
    }
    if let Some(IpAddr::V6(source)) = sources[1].filter(|source| !source.is_unspecified())
        && !source.is_unicast_link_local()
    {
        direct["inet6_bind_address"] = source.to_string().into();
    }
    Ok(())
}

async fn wait_adapter(alias: &str, core: &mut CoreProcess) -> io::Result<()> {
    tokio::time::timeout(Duration::from_secs(16), async {
        loop {
            if !core.is_running() {
                return Err(io::Error::other(
                    "sing-box exited before Wintun became ready",
                ));
            }
            if route_lease::adapter_exists(alias)?
                && list_adapters()
                    .map_err(io::Error::other)?
                    .iter()
                    .any(|a| a.friendly_name == alias && a.up)
            {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "waiting for Wintun adapter"))?
}

fn route_checks(scoped: &[IpAddr], ipv6: bool) -> Vec<IpAddr> {
    if !scoped.is_empty() {
        return scoped.to_vec();
    }
    // Exercise both /1 prefixes in every requested family. Resolving the
    // interface is a Windows routing-table lookup and sends no traffic.
    let mut checks = vec![
        Ipv4Addr::new(1, 0, 0, 1).into(),
        Ipv4Addr::new(208, 67, 222, 222).into(),
    ];
    if ipv6 {
        checks.extend([
            IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1001)),
            IpAddr::V6(Ipv6Addr::new(0x9000, 0, 0, 0, 0, 0, 0, 1)),
        ]);
    }
    checks
}

fn check_full_tunnel_uplink(destinations: &[IpAddr]) -> io::Result<()> {
    let routes = list_ip_routes().map_err(io::Error::other)?;
    for &destination in destinations {
        let mut defaults = routes
            .iter()
            .filter(|row| {
                row.prefix_length == 0 && row.destination.is_ipv4() == destination.is_ipv4()
            })
            .peekable();
        // A family without an underlay default can still work through a
        // proxy in the other family, provided no other route captures it.
        let index = match route_interface(destination) {
            Ok(index) => index,
            Err(_) if destination.is_ipv6() && defaults.peek().is_none() => continue,
            Err(error) => return Err(io::Error::other(error)),
        };
        if !defaults.any(|route| route.if_index == index) {
            return Err(io::Error::new(
                io::ErrorKind::AddrInUse,
                format!(
                    "Full TUN conflicts with an existing route for {destination} on interface {index}; use a scoped route while that network is active"
                ),
            ));
        }
    }
    Ok(())
}

fn verify_selection(destinations: &[IpAddr], index: u32) -> io::Result<()> {
    for dest in destinations {
        if route_interface(*dest).map_err(io::Error::other)? != index {
            return Err(io::Error::other(format!(
                "Windows selected another route for {dest}"
            )));
        }
    }
    Ok(())
}

impl TunnelSession for Session {
    fn status(&self) -> TunnelReady {
        TunnelReady {
            pid: self.ready.pid,
            interface_index: self.ready.interface_index,
            metrics_port: self.ready.metrics_port,
            metrics_secret: self.ready.metrics_secret.clone(),
            local_bypass: self.ready.local_bypass,
        }
    }

    fn refresh(&mut self) -> io::Result<()> {
        if !self.core.is_running() {
            return Err(io::Error::other("sing-box exited"));
        }
        verify_selection(&self.destinations, self.ready.interface_index)?;
        if let Some(expected) = &self.local_networks {
            let current = local_network::detect()
                .map_err(|error| io::Error::other(format!("reading local networks: {error}")))?;
            // Any subnet or LAN-resolver change makes the baked rules stale. Routes
            // and DNS must be rebuilt, which requires a new session.
            if !local_network::same_scope(expected, &current) {
                return Err(io::Error::other(
                    "local network changed; reconnect to apply Bypass Local Network",
                ));
            }
        }
        self.routes.refresh()
    }

    fn stop(self: Box<Self>) -> service::SessionFuture<()> {
        Box::pin(async move {
            let Self {
                routes,
                mut core,
                _dns_guard,
                ..
            } = *self;
            let result = routes.rollback();
            let stopped = core.stop().await.map_err(io::Error::other);
            drop(_dns_guard);
            result.and(stopped)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_both_route_halves_in_each_enabled_family() {
        let v4 = route_checks(&[], false);
        assert_eq!(v4.len(), 2);
        assert!(matches!(v4[0], IpAddr::V4(ip) if ip.octets()[0] < 128));
        assert!(matches!(v4[1], IpAddr::V4(ip) if ip.octets()[0] >= 128));
        let dual = route_checks(&[], true);
        assert_eq!(&dual[..2], v4);
        assert!(matches!(dual[2], IpAddr::V6(ip) if ip.octets()[0] < 128));
        assert!(matches!(dual[3], IpAddr::V6(ip) if ip.octets()[0] >= 128));
    }

    #[test]
    fn verify_only_requested_destinations_in_scoped_mode() {
        let destinations = [IpAddr::V4(Ipv4Addr::new(1, 0, 0, 1))];
        assert_eq!(route_checks(&destinations, true), destinations);
    }

    #[test]
    fn direct_is_pinned_to_the_original_link_without_changing_proxy_or_resolvers() {
        let mut config = json!({
            "outbounds": [{"tag":"proxy","type":"vless"}, {"tag":"direct","type":"direct"}],
            "dns":{"final":"dns-remote"}
        });
        let proxy = config["outbounds"][0].clone();
        let dns = config["dns"].clone();
        configure_direct(
            &mut config,
            "Ethernet",
            [
                Some("192.0.2.10".parse().unwrap()),
                Some("fe80::16".parse().unwrap()),
            ],
        )
        .unwrap();
        assert_eq!(
            config["outbounds"][1],
            json!({
                "tag":"direct","type":"direct","bind_interface":"Ethernet","inet4_bind_address":"192.0.2.10"
            })
        );
        assert_eq!(config["outbounds"][0], proxy);
        assert_eq!(config["dns"], dns);
    }

    #[test]
    fn full_tun_limits_bootstrap_to_the_proxy_endpoint() {
        for section in ["outbounds", "endpoints"] {
            let mut config = json!({
                "dns":{"final":"dns-remote"},
                "route":{"default_domain_resolver":"dns-direct"},
                "outbounds": [{"tag":"direct","type":"direct"}]
            });
            if section == "outbounds" {
                config[section]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"tag":"proxy"}));
            } else {
                config[section] = json!([{"tag":"proxy"}]);
            }
            restrict_dns_bootstrap(&mut config).unwrap();
            assert_eq!(config["route"]["default_domain_resolver"], "dns-remote");
            assert!(config["outbounds"][0].get("domain_resolver").is_none());
            assert_eq!(
                config[section].as_array().unwrap().last().unwrap()["domain_resolver"],
                "dns-direct"
            );
        }
        assert_eq!(DnsMode::System.for_full_tun(), DnsMode::Vpn);
        assert_eq!(DnsMode::Doh.for_full_tun(), DnsMode::Doh);
    }

    #[tokio::test]
    async fn sing_box_accepts_separate_tunnel_and_bootstrap_resolvers() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let manager = CoreManager::discover(&root, std::env::temp_dir());
        if manager.singbox_exe.is_none() {
            eprintln!("sing-box not installed; skipping");
            return;
        }
        let profile = vrt_protocols::uri::parse_uri(
            "vless://123e4567-e89b-12d3-a456-426614174000@vpn.example:443?security=tls&sni=vpn.example",
        ).unwrap();
        for dns_mode in [DnsMode::Vpn, DnsMode::Doh] {
            let options = GenOptions {
                routing_mode: RoutingMode::Tun,
                dns_mode,
                ..Default::default()
            };
            let mut config = generate_singbox_config(&profile, &options).unwrap();
            config["dns"]["servers"][1] =
                json!({"type":"udp","tag":"dns-direct","server":"192.0.2.53"});
            restrict_dns_bootstrap(&mut config).unwrap();
            manager.validate(CoreKind::SingBox, &config).await.unwrap();
        }
    }

    #[test]
    fn split_rejects_recaptured_core_and_unknown_app_before_fallback() {
        let mut config = json!({"route":{"rules":[
            {"action":"hijack-dns"}, {"action":"sniff"}, {"action":"hijack-dns"},
            {"action":"route","outbound":"direct"}, {"ip_is_private":true,"action":"route"}
        ]}});
        protect_split_routes(
            &mut config,
            std::path::Path::new(r"C:\Program Files\VRT Connect Service\sing-box.exe"),
            1,
        )
        .unwrap();
        let rules = config["route"]["rules"].as_array().unwrap();
        assert_eq!(
            rules[0]["process_path_regex"][0],
            r"(?i)^C:\\Program Files\\VRT Connect Service\\sing-box\.exe$"
        );
        assert_eq!(rules[0]["action"], "reject");
        assert_eq!(rules[4]["outbound"], "direct");
        assert_eq!(rules[5]["rules"][1]["invert"], true);
        assert_eq!(rules[5]["action"], "reject");
        assert_eq!(rules[6]["ip_is_private"], true);
    }

    #[test]
    fn bypass_bakes_ipv4_and_ipv6_resolvers_into_the_permit_plan() {
        let nets = local_network::derive(&[
            local_network::LocalAddress {
                interface: "Ethernet".into(),
                wireless: false,
                address: "192.168.1.20".parse().unwrap(),
                prefix_len: 24,
                dns_servers: vec![
                    "192.168.1.1".parse().unwrap(),
                    "224.0.0.251".parse().unwrap(),
                ],
            },
            local_network::LocalAddress {
                interface: "Ethernet".into(),
                wireless: false,
                address: "fd12:3456::10".parse().unwrap(),
                prefix_len: 64,
                dns_servers: vec!["fd12:3456::1".parse().unwrap(), "8.8.8.8".parse().unwrap()],
            },
        ]);
        let plan =
            vrt_network_windows::dns_guard::permit_specs(&resolver_permits(&Some(nets))).unwrap();
        // Router IPv4 and ULA IPv6 resolvers: two filters each. The multicast and
        // public addresses are not resolvers of these subnets and never appear.
        assert_eq!(plan.len(), 4);
        assert_eq!(
            plan.iter()
                .filter(|spec| matches!(
                    spec,
                    vrt_network_windows::dns_guard::PermitSpec::V4 { .. }
                ))
                .count(),
            2
        );
        assert_eq!(
            plan.iter()
                .filter(|spec| matches!(
                    spec,
                    vrt_network_windows::dns_guard::PermitSpec::V6 { .. }
                ))
                .count(),
            2
        );
        assert!(plan.iter().any(|spec| matches!(
            spec,
            vrt_network_windows::dns_guard::PermitSpec::V6 { tcp: true, .. }
        )));
    }

    #[test]
    fn resolver_permits_follow_only_the_baked_lan_detection() {
        assert!(resolver_permits(&None).is_empty());
        let ethernet = local_network::derive(&[local_network::LocalAddress {
            interface: "Ethernet".into(),
            wireless: false,
            address: "192.168.1.20".parse().unwrap(),
            prefix_len: 24,
            dns_servers: vec!["192.168.1.1".parse().unwrap()],
        }]);
        assert_eq!(
            resolver_permits(&Some(ethernet.clone())),
            vec![IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1))]
        );
        // Wi-Fi resolver outside its own subnet adds nothing; a shared resolver is listed once.
        let wifi = local_network::derive(&[local_network::LocalAddress {
            interface: "Wi-Fi".into(),
            wireless: true,
            address: "10.0.0.9".parse().unwrap(),
            prefix_len: 24,
            dns_servers: vec!["8.8.8.8".parse().unwrap(), "192.168.1.1".parse().unwrap()],
        }]);
        let mut both = wifi;
        both.extend(ethernet);
        assert_eq!(resolver_permits(&Some(both)).len(), 1);
    }
}
