use serde_json::{Value, json};
use vrt_config::{
    DnsMode, DomainRouting, DomainRule, RouteAction, RoutingMode, SplitMode,
    normalize_domain_suffix,
};
use vrt_protocols::*;

use crate::{
    local_network::{self, FIXED_IPV4, FIXED_IPV6, LocalNetwork},
    split::CompiledSplit,
};

#[derive(Debug, thiserror::Error)]
pub enum GenError {
    #[error("protocol {0} is not supported by sing-box")]
    UnsupportedBySingbox(String),
    #[error("protocol {0} is not supported by Xray-core")]
    UnsupportedByXray(String),
    #[error("transport {0} is not supported for this protocol/core combination")]
    UnsupportedTransport(String),
    #[error("invalid profile: {0}")]
    InvalidProfile(String),
    #[error(transparent)]
    Split(#[from] crate::split::SplitError),
    #[error("application split rules require sing-box TUN mode")]
    SplitRequiresTun,
    #[error("invalid domain routing exceptions")]
    DomainRules,
}

pub struct GenOptions {
    pub routing_mode: RoutingMode,
    pub socks_port: u16,
    pub http_port: u16,
    pub tun_mtu: u32,
    pub ipv6: bool,
    pub dns_mode: DnsMode,
    pub doh_server: String,
    pub clash_api_port: u16,
    /// Xray gRPC stats API port (dokodemo-door inbound). 0 = stats disabled.
    pub xray_api_port: u16,
    pub split: CompiledSplit,
    pub domain_routing: DomainRouting,
    /// Server address of the active profile — must bypass the tunnel (routing loop guard).
    pub server_addresses: Vec<String>,
    /// DNS servers for DnsMode::System, read from the OS by the caller.
    /// sing-box `type: local` is unreliable when another VPN's TUN is active,
    /// so System mode uses explicit UDP servers instead. Empty = fall back to 1.1.1.1.
    pub system_dns_servers: Vec<String>,
    /// Send connected local subnets DIRECT instead of the blanket RFC1918 exception.
    pub bypass_local_network: bool,
    /// Connected Ethernet/Wi-Fi subnets, read only when `bypass_local_network` is set.
    pub local_networks: Vec<LocalNetwork>,
}

impl Default for GenOptions {
    fn default() -> Self {
        Self {
            routing_mode: RoutingMode::SystemProxy,
            socks_port: 2080,
            http_port: 2081,
            tun_mtu: 9000,
            ipv6: true,
            dns_mode: DnsMode::System,
            doh_server: "https://1.1.1.1/dns-query".into(),
            clash_api_port: 9097,
            xray_api_port: 9098,
            split: CompiledSplit::default(),
            domain_routing: DomainRouting::default(),
            server_addresses: Vec::new(),
            system_dns_servers: Vec::new(),
            bypass_local_network: false,
            local_networks: Vec::new(),
        }
    }
}

impl GenOptions {
    pub fn from_settings(settings: &vrt_config::AppSettings, routing_mode: RoutingMode) -> Self {
        Self {
            routing_mode,
            socks_port: settings.local_socks_port,
            http_port: settings.local_http_port,
            tun_mtu: settings.tun_mtu,
            ipv6: settings.ipv6,
            dns_mode: settings.dns_mode,
            doh_server: settings.doh_server.clone(),
            split: crate::split::compile_split_rules(settings.split_mode, &settings.split_rules),
            domain_routing: settings.domain_routing.clone(),
            bypass_local_network: settings.bypass_local_network,
            ..Self::default()
        }
    }
}

fn tls_block(p: &ServerProfile) -> Option<Value> {
    match p.security {
        Security::None => None,
        Security::Tls => {
            let mut t = json!({"enabled": true});
            if let Some(sni) = &p.tls.sni {
                t["server_name"] = json!(sni);
            }
            if !p.tls.alpn.is_empty() {
                t["alpn"] = json!(p.tls.alpn);
            }
            if p.tls.insecure {
                t["insecure"] = json!(true);
            }
            if let Some(fp) = &p.tls.fingerprint {
                t["utls"] = json!({"enabled": true, "fingerprint": fp});
            }
            Some(t)
        }
        Security::Reality => {
            let r = p.reality.as_ref()?;
            let mut t = json!({
                "enabled": true,
                "reality": {"enabled": true, "public_key": r.public_key, "short_id": r.short_id}
            });
            if let Some(sni) = &p.tls.sni {
                t["server_name"] = json!(sni);
            }
            let fp = r.fingerprint.as_deref().unwrap_or("chrome");
            t["utls"] = json!({"enabled": true, "fingerprint": fp});
            Some(t)
        }
    }
}

fn transport_block(p: &ServerProfile) -> Result<Option<Value>, GenError> {
    let tp = &p.transport_params;
    let v = match p.transport {
        Transport::Tcp | Transport::Udp => return Ok(None),
        Transport::Ws => {
            let mut t = json!({"type": "ws"});
            if let Some(path) = &tp.ws_path {
                t["path"] = json!(path);
            }
            if let Some(host) = &tp.ws_host {
                t["headers"] = json!({"Host": host});
            }
            t
        }
        Transport::Grpc => {
            let mut t = json!({"type": "grpc"});
            if let Some(sn) = &tp.grpc_service_name {
                t["service_name"] = json!(sn);
            }
            t
        }
        Transport::HttpUpgrade => {
            let mut t = json!({"type": "httpupgrade"});
            if let Some(path) = &tp.httpupgrade_path {
                t["path"] = json!(path);
            }
            if let Some(host) = &tp.httpupgrade_host {
                t["host"] = json!(host);
            }
            t
        }
        Transport::Xhttp => {
            let mut t = json!({"type": "http"});
            if let Some(path) = &tp.xhttp_path {
                t["path"] = json!(path);
            }
            if let Some(host) = &tp.xhttp_host {
                t["host"] = json!(host);
            }
            t
        }
        Transport::Quic => {
            return Err(GenError::UnsupportedTransport(
                "QUIC transport for VLESS/VMess/Trojan (not supported by sing-box 1.14)".into(),
            ));
        }
    };
    Ok(Some(v))
}

/// Generate a sing-box outbound JSON from a unified profile.
pub fn singbox_outbound(p: &ServerProfile, tag: &str) -> Result<Value, GenError> {
    let mut ob = json!({"tag": tag, "server": p.address, "server_port": p.port});
    match &p.params {
        ProtocolParams::Vless(v) => {
            ob["type"] = json!("vless");
            ob["uuid"] = json!(v.uuid);
            if let Some(Flow::XtlsRprxVision) = v.flow {
                ob["flow"] = json!("xtls-rprx-vision");
            }
        }
        ProtocolParams::Vmess(v) => {
            ob["type"] = json!("vmess");
            ob["uuid"] = json!(v.uuid);
            ob["security"] = json!(v.security);
            ob["alter_id"] = json!(v.alter_id);
        }
        ProtocolParams::Trojan(t) => {
            ob["type"] = json!("trojan");
            ob["password"] = json!(t.password);
        }
        ProtocolParams::Shadowsocks(s) => {
            ob["type"] = json!("shadowsocks");
            ob["method"] = json!(s.method);
            ob["password"] = json!(s.password);
        }
        ProtocolParams::Hysteria2(h) => {
            ob["type"] = json!("hysteria2");
            ob["password"] = json!(h.password);
            if let Some(o) = &h.obfs_type {
                ob["obfs"] =
                    json!({"type": o, "password": h.obfs_password.clone().unwrap_or_default()});
            }
            if let Some(up) = h.up_mbps {
                ob["up_mbps"] = json!(up);
            }
            if let Some(down) = h.down_mbps {
                ob["down_mbps"] = json!(down);
            }
        }
        ProtocolParams::Tuic(t) => {
            ob["type"] = json!("tuic");
            ob["uuid"] = json!(t.uuid);
            ob["password"] = json!(t.password);
            ob["congestion_control"] = json!(t.congestion_control);
            ob["udp_relay_mode"] = json!(t.udp_relay_mode);
        }
        ProtocolParams::Socks(s) => {
            ob["type"] = json!("socks");
            ob["version"] = json!("5");
            if let Some(u) = &s.username {
                ob["username"] = json!(u);
            }
            if let Some(pw) = &s.password {
                ob["password"] = json!(pw);
            }
        }
        ProtocolParams::Http(h) => {
            ob["type"] = json!("http");
            if let Some(u) = &h.username {
                ob["username"] = json!(u);
            }
            if let Some(pw) = &h.password {
                ob["password"] = json!(pw);
            }
        }
        ProtocolParams::Wireguard(_) => {
            return Err(GenError::UnsupportedBySingbox(
                "WireGuard must be generated as an endpoint (use generate_singbox_config)".into(),
            ));
        }
    }
    if let Some(tls) = tls_block(p) {
        ob["tls"] = tls;
    }
    if let Some(tr) = transport_block(p)? {
        ob["transport"] = tr;
    }
    Ok(ob)
}

pub(crate) fn wireguard_endpoint(w: &WireguardParams, tag: &str) -> Value {
    let peers: Vec<Value> = w
        .peers
        .iter()
        .map(|peer| {
            let mut pj = json!({
                "address": peer.server,
                "port": peer.port,
                "public_key": peer.public_key,
                "allowed_ips": peer.allowed_ips,
            });
            if let Some(psk) = &peer.pre_shared_key {
                pj["pre_shared_key"] = json!(psk);
            }
            pj
        })
        .collect();
    let mut ep = json!({
        "type": "wireguard",
        "tag": tag,
        "system": false,
        "address": w.addresses,
        "private_key": w.private_key,
        "peers": peers,
    });
    if let Some(mtu) = w.mtu {
        ep["mtu"] = json!(mtu);
    }
    ep
}

fn dns_block(opts: &GenOptions) -> Value {
    if opts.domain_routing.enabled {
        return json!({
            "servers": [
                {"type": "https", "tag": DOMAIN_DNS, "server": "1.1.1.1", "path": "/dns-query", "detour": "proxy"},
                {"type": "udp", "tag": "dns-direct", "server": opts.system_dns_servers.first().map(String::as_str).unwrap_or("1.1.1.1")}
            ],
            "final": DOMAIN_DNS
        });
    }
    match opts.dns_mode {
        DnsMode::System => {
            let servers: Vec<String> = if opts.system_dns_servers.is_empty() {
                vec!["1.1.1.1".into()]
            } else {
                opts.system_dns_servers.clone()
            };
            let entries: Vec<Value> = servers
                .iter()
                .enumerate()
                .map(|(i, s)| json!({"type": "udp", "tag": format!("dns-sys-{i}"), "server": s}))
                .collect();
            json!({"servers": entries, "final": "dns-sys-0"})
        }
        DnsMode::Vpn => json!({
            "servers": [
                {"type": "udp", "tag": "dns-remote", "server": "8.8.8.8", "detour": "proxy"},
                {"type": "local", "tag": "dns-direct"}
            ],
            "final": "dns-remote"
        }),
        DnsMode::Doh => {
            let host = url_host(&opts.doh_server).unwrap_or_else(|| "1.1.1.1".into());
            json!({
                "servers": [
                    {"type": "https", "tag": "dns-doh", "server": host, "detour": "proxy"},
                    {"type": "local", "tag": "dns-direct"}
                ],
                "final": "dns-doh"
            })
        }
    }
}

/// Resolver used for outbound server domains — must never detour through the proxy itself.
fn default_resolver(opts: &GenOptions) -> &'static str {
    match opts.dns_mode {
        DnsMode::System => "dns-sys-0",
        DnsMode::Vpn | DnsMode::Doh => "dns-direct",
    }
}

fn url_host(u: &str) -> Option<String> {
    let rest = u.split("://").nth(1)?;
    let host = rest.split('/').next()?;
    Some(host.split(':').next()?.to_string())
}

const RUSSIAN_SUFFIXES: [&str; 3] = ["ru", "xn--p1ai", "su"];
const DOMAIN_DNS: &str = "vrt-domain-dns";

fn domain_exceptions(policy: &DomainRouting) -> Result<Vec<DomainRule>, GenError> {
    if !policy.enabled {
        return Ok(Vec::new());
    }
    if policy.exceptions.len() > DomainRouting::MAX_EXCEPTIONS {
        return Err(GenError::DomainRules);
    }
    let mut exceptions: Vec<_> = policy
        .exceptions
        .iter()
        .map(|rule| {
            Ok(DomainRule {
                suffix: normalize_domain_suffix(&rule.suffix).ok_or(GenError::DomainRules)?,
                action: rule.action,
            })
        })
        .collect::<Result<_, GenError>>()?;
    // A narrow exception wins over a broader suffix, regardless of list order.
    exceptions
        .sort_unstable_by(|a, b| (b.suffix.len(), &b.suffix).cmp(&(a.suffix.len(), &a.suffix)));
    if exceptions
        .windows(2)
        .any(|pair| pair[0].suffix == pair[1].suffix)
    {
        return Err(GenError::DomainRules);
    }
    Ok(exceptions)
}

fn singbox_domain_policy(
    policy: &DomainRouting,
    exceptions: Vec<DomainRule>,
    rules: &mut Vec<Value>,
) -> Vec<Value> {
    let mut sets = Vec::new();
    for rule in exceptions {
        let mut condition = json!({"domain_suffix": [rule.suffix]});
        match rule.action {
            RouteAction::Block => condition["action"] = "reject".into(),
            action => {
                condition["action"] = "route".into();
                condition["outbound"] = if action == RouteAction::Direct {
                    "direct"
                } else {
                    "proxy"
                }
                .into();
            }
        }
        rules.push(condition);
    }
    rules.push(json!({"domain_suffix": RUSSIAN_SUFFIXES, "action": "route", "outbound": "direct"}));
    if policy.geosite_ru {
        let data: Value = serde_json::from_str(include_str!(
            "../../../assets/routing/geosite-category-ru.json"
        ))
        .expect("generated GeoSite rule set");
        // The rule set asset groups its conditions as separate object keys
        // (`domain_suffix` plus `domain`). Sing-box ANDs the conditions inside
        // ONE headless rule, so the two keys must become two rules: as a single
        // rule the set matched only domains present in both lists at once and
        // every subdomain of a listed site fell through to the proxy.
        let mut set_rules = Vec::new();
        if let Some(object) = data.as_object() {
            for (key, value) in object {
                set_rules.push(json!({key: value}));
            }
        }
        sets.push(json!({"type": "inline", "tag": "geosite-category-ru", "rules": set_rules}));
        rules.push(
            json!({"rule_set": "geosite-category-ru", "action": "route", "outbound": "direct"}),
        );
    }
    if policy.geoip_ru {
        let data: Value =
            serde_json::from_str(include_str!("../../../assets/routing/geoip-ru.json"))
                .expect("generated GeoIP rule set");
        sets.push(json!({"type": "inline", "tag": "geoip-ru", "rules": [data]}));
        rules.push(json!({"action": "resolve", "server": DOMAIN_DNS}));
        rules.push(json!({"rule_set": "geoip-ru", "action": "route", "outbound": "direct"}));
    }
    sets
}

/// DIRECT outbounds bound to each interface's own subnets, then the fixed local ranges on the
/// default route. Interfaces are bound explicitly so traffic to a LAN on a second adapter does
/// not follow the default interface.
struct LocalBypass {
    outbounds: Vec<Value>,
    rules: Vec<Value>,
    dns_servers: Vec<Value>,
    dns_rules: Vec<Value>,
}

/// Names that belong to the LAN. Queries for them go to the LAN resolver, not the VPN.
const LAN_SUFFIXES: [&str; 3] = ["local", "lan", "home.arpa"];

fn singbox_local_bypass(networks: &[LocalNetwork]) -> LocalBypass {
    let mut interfaces: Vec<&str> = Vec::new();
    for network in networks {
        if !interfaces.contains(&network.interface.as_str()) {
            interfaces.push(&network.interface);
        }
    }
    let tag_for = |interface: &str| {
        let index = interfaces.iter().position(|known| *known == interface);
        format!("lan-{}", index.unwrap_or_default())
    };
    let mut outbounds = Vec::new();
    let mut rules = Vec::new();
    for (index, interface) in interfaces.iter().enumerate() {
        let tag = format!("lan-{index}");
        let cidrs: Vec<String> = networks
            .iter()
            .filter(|network| network.interface == *interface)
            .map(LocalNetwork::cidr)
            .collect();
        outbounds.push(json!({"type": "direct", "tag": tag, "bind_interface": interface}));
        rules.push(json!({"ip_cidr": cidrs, "action": "route", "outbound": tag}));
    }
    let fixed: Vec<&str> = FIXED_IPV4.into_iter().chain(FIXED_IPV6).collect();
    rules.push(json!({"ip_cidr": fixed, "action": "route", "outbound": "direct"}));
    let mut dns_servers = Vec::new();
    let mut dns_rules = Vec::new();
    if let Some((resolver, network)) = local_network::lan_resolver(networks) {
        dns_servers.push(json!({
            "type": "udp",
            "tag": "dns-lan",
            "server": resolver.to_string(),
            "detour": tag_for(&network.interface)
        }));
        dns_rules
            .push(json!({"domain_suffix": LAN_SUFFIXES, "action": "route", "server": "dns-lan"}));
    }
    LocalBypass {
        outbounds,
        rules,
        dns_servers,
        dns_rules,
    }
}

/// Generate complete sing-box config for a profile with routing mode + split rules.
pub fn generate_singbox_config(p: &ServerProfile, opts: &GenOptions) -> Result<Value, GenError> {
    validate_split(opts)?;
    let domain_policy = &opts.domain_routing;
    let local_bypass = opts
        .bypass_local_network
        .then(|| singbox_local_bypass(&opts.local_networks));
    let mut cfg = json!({
        "log": {"level": "info", "timestamp": true},
        "experimental": {
            "clash_api": {
                "external_controller": format!("127.0.0.1:{}", opts.clash_api_port),
                "secret": ""
            },
            "cache_file": {"enabled": true}
        }
    });

    // outbounds / endpoints
    let mut outbounds = vec![json!({"type": "direct", "tag": "direct"})];
    if let ProtocolParams::Wireguard(w) = &p.params {
        cfg["endpoints"] = json!([wireguard_endpoint(w, "proxy")]);
    } else {
        outbounds.insert(0, singbox_outbound(p, "proxy")?);
    }
    if let Some(bypass) = &local_bypass {
        outbounds.extend(bypass.outbounds.iter().cloned());
    }
    cfg["outbounds"] = json!(outbounds);

    // inbounds
    let mut inbounds = Vec::new();
    match opts.routing_mode {
        RoutingMode::Tun => {
            let mut addr = vec![json!("172.19.0.1/30")];
            if opts.ipv6 {
                addr.push(json!("fdfe:dcba:9876::1/126"));
            }
            inbounds.push(json!({
                "type": "tun",
                "tag": "tun-in",
                "address": addr,
                "mtu": opts.tun_mtu,
                "auto_route": true,
                "strict_route": true,
                "stack": "system"
            }));
            // local proxies still available in TUN mode for diagnostics
            inbounds.push(json!({"type": "mixed", "tag": "mixed-in", "listen": "127.0.0.1", "listen_port": opts.socks_port}));
        }
        RoutingMode::SystemProxy | RoutingMode::LocalSocks => {
            inbounds.push(json!({"type": "mixed", "tag": "mixed-in", "listen": "127.0.0.1", "listen_port": opts.socks_port}));
            inbounds.push(json!({"type": "http", "tag": "http-in", "listen": "127.0.0.1", "listen_port": opts.http_port}));
        }
    }
    cfg["inbounds"] = json!(inbounds);

    // DNS
    cfg["dns"] = dns_block(opts);
    if let Some(bypass) = &local_bypass
        && !bypass.dns_servers.is_empty()
    {
        if let Some(servers) = cfg["dns"]["servers"].as_array_mut() {
            servers.extend(bypass.dns_servers.iter().cloned());
        }
        cfg["dns"]["rules"] = json!(bypass.dns_rules);
    }

    // route
    let mut rules: Vec<Value> = Vec::new();
    // DNS hijack for TUN
    if opts.routing_mode == RoutingMode::Tun {
        rules.push(json!({"inbound": "tun-in", "action": "sniff"}));
        if domain_policy.enabled {
            rules.push(json!({"type": "logical", "mode": "or", "rules": [
                {"inbound": "tun-in", "protocol": "dns"}, {"inbound": "tun-in", "port": 53}
            ], "action": "hijack-dns"}));
        } else {
            rules.push(json!({"inbound": "tun-in", "protocol": "dns", "action": "hijack-dns"}));
        }
        rules.extend(opts.split.rules.iter().cloned());
    } else if domain_policy.enabled {
        rules.push(json!({"action": "sniff"}));
        rules.push(json!({"type": "logical", "mode": "or", "rules": [
            {"protocol": "dns"}, {"port": 53}
        ], "action": "hijack-dns"}));
    }
    // routing-loop guard: proxy server itself must go direct
    if !opts.server_addresses.is_empty() {
        let mut rule = json!({"action": "route", "outbound": "direct"});
        let ips: Vec<std::net::IpAddr> = opts
            .server_addresses
            .iter()
            .filter_map(|a| a.parse::<std::net::IpAddr>().ok())
            .collect();
        let domains: Vec<&String> = opts
            .server_addresses
            .iter()
            .filter(|a| a.parse::<std::net::IpAddr>().is_err())
            .collect();
        if !ips.is_empty() {
            rule["ip_cidr"] = json!(
                ips.iter()
                    .map(|i| {
                        let bits = if i.is_ipv4() { 32 } else { 128 };
                        format!("{i}/{bits}")
                    })
                    .collect::<Vec<_>>()
            );
        }
        if !domains.is_empty() {
            rule["domain"] = json!(domains);
        }
        rules.push(rule);
    }
    let sets = if domain_policy.enabled {
        singbox_domain_policy(domain_policy, domain_exceptions(domain_policy)?, &mut rules)
    } else {
        Vec::new()
    };
    // Keep the existing LAN exception unless a more specific rule above matched.
    match local_bypass {
        Some(bypass) => rules.extend(bypass.rules),
        None => rules.push(json!({"ip_is_private": true, "action": "route", "outbound": "direct"})),
    }
    if !domain_policy.enabled
        && opts.routing_mode == RoutingMode::Tun
        && opts.split.mode == SplitMode::Include
    {
        rules.push(json!({"inbound": "tun-in", "action": "route", "outbound": "direct"}));
    }
    cfg["route"] = json!({
        "default_domain_resolver": if domain_policy.enabled { DOMAIN_DNS } else { default_resolver(opts) },
        "rules": rules,
        "final": "proxy",
        "auto_detect_interface": true
    });
    if !sets.is_empty() {
        cfg["route"]["rule_set"] = json!(sets);
    }
    if domain_policy.enabled {
        let proxy = if cfg.get("endpoints").is_some() {
            &mut cfg["endpoints"][0]
        } else {
            &mut cfg["outbounds"][0]
        };
        proxy["domain_resolver"] = "dns-direct".into();
    }
    Ok(cfg)
}

fn validate_split(opts: &GenOptions) -> Result<(), GenError> {
    if let Some(error) = &opts.split.unsupported {
        return Err(error.clone().into());
    }
    if opts.routing_mode != RoutingMode::Tun
        && (!opts.split.rules.is_empty() || opts.split.mode == SplitMode::Include)
    {
        return Err(GenError::SplitRequiresTun);
    }
    Ok(())
}

fn xray_lan_rule(opts: &GenOptions) -> Value {
    if !opts.bypass_local_network {
        return json!({"type": "field", "ip": ["geoip:private"], "outboundTag": "direct"});
    }
    let mut ip: Vec<String> = FIXED_IPV4
        .into_iter()
        .chain(FIXED_IPV6)
        .map(str::to_owned)
        .collect();
    ip.extend(opts.local_networks.iter().map(LocalNetwork::cidr));
    json!({"type": "field", "ip": ip, "outboundTag": "direct"})
}

/// Generate Xray client config (proxy-only mode; Xray has no Windows TUN).
pub fn generate_xray_config(p: &ServerProfile, opts: &GenOptions) -> Result<Value, GenError> {
    validate_split(opts)?;
    let domain_policy = &opts.domain_routing;
    if opts.routing_mode == RoutingMode::Tun {
        return Err(GenError::UnsupportedByXray(
            "TUN mode requires sing-box (Xray-core has no Windows TUN inbound)".into(),
        ));
    }
    let outbound = xray_outbound(p, "proxy")?;
    let mut inbounds = vec![
        json!({"tag": "socks-in", "port": opts.socks_port, "listen": "127.0.0.1", "protocol": "socks", "settings": {"udp": true}}),
        json!({"tag": "http-in", "port": opts.http_port, "listen": "127.0.0.1", "protocol": "http"}),
    ];
    let lan = xray_lan_rule(opts);
    let mut routing_rules = Vec::new();
    if domain_policy.enabled {
        routing_rules
            .push(json!({"type": "field", "inboundTag": [DOMAIN_DNS], "outboundTag": "proxy"}));
        routing_rules.push(json!({"type": "field", "port": "53", "outboundTag": "proxy"}));
        for inbound in &mut inbounds {
            inbound["sniffing"] = json!({"enabled": true, "destOverride": ["http", "tls", "quic"], "routeOnly": true});
        }
    } else {
        routing_rules.push(lan.clone());
    }
    if !opts.server_addresses.is_empty() {
        let ips: Vec<String> = opts
            .server_addresses
            .iter()
            .filter(|a| a.parse::<std::net::IpAddr>().is_ok())
            .cloned()
            .collect();
        let domains: Vec<String> = opts
            .server_addresses
            .iter()
            .filter(|a| a.parse::<std::net::IpAddr>().is_err())
            .map(|d| format!("full:{d}"))
            .collect();
        if !ips.is_empty() {
            routing_rules.push(json!({"type": "field", "ip": ips, "outboundTag": "direct"}));
        }
        if !domains.is_empty() {
            routing_rules
                .push(json!({"type": "field", "domain": domains, "outboundTag": "direct"}));
        }
    }
    if domain_policy.enabled {
        for rule in domain_exceptions(domain_policy)? {
            let outbound = match rule.action {
                RouteAction::Direct => "direct",
                RouteAction::Tunnel => "proxy",
                RouteAction::Block => "block",
            };
            routing_rules.push(json!({"type": "field", "domain": [format!("domain:{}", rule.suffix)], "outboundTag": outbound}));
        }
        let mut domains: Vec<_> = RUSSIAN_SUFFIXES
            .iter()
            .map(|suffix| format!("domain:{suffix}"))
            .collect();
        if domain_policy.geosite_ru {
            domains.push("geosite:category-ru".into());
        }
        routing_rules.push(json!({"type": "field", "domain": domains, "outboundTag": "direct"}));
        if domain_policy.geoip_ru {
            routing_rules
                .push(json!({"type": "field", "ip": ["geoip:ru"], "outboundTag": "direct"}));
        }
        routing_rules.push(lan);
    }
    let mut cfg = json!({
        "log": {"loglevel": "warning"},
        "inbounds": inbounds,
        "outbounds": [outbound, {"tag": "direct", "protocol": "freedom"}, {"tag": "block", "protocol": "blackhole"}],
        "routing": {"domainStrategy": "IPIfNonMatch", "rules": routing_rules}
    });
    if domain_policy.enabled {
        cfg["dns"] = json!({"servers": [{"address": "https://1.1.1.1/dns-query", "tag": DOMAIN_DNS}], "disableFallback": true});
        // Force built-in DNS for direct destinations. A failed VPN lookup must
        // not retry via the OS resolver as the non-forcing strategies can.
        cfg["outbounds"][1]["streamSettings"] = json!({"sockopt": {"domainStrategy": "ForceIP"}});
        if !domain_policy.geoip_ru {
            cfg["routing"]["domainStrategy"] = "AsIs".into();
        }
    }
    if opts.xray_api_port != 0 {
        cfg["api"] = json!({"tag": "api", "services": ["StatsService"]});
        cfg["stats"] = json!({});
        cfg["policy"] = json!({
            "levels": {"0": {"statsUserUplink": true, "statsUserDownlink": true}},
            "system": {"statsInboundUplink": true, "statsInboundDownlink": true, "statsOutboundUplink": true, "statsOutboundDownlink": true}
        });
        cfg["inbounds"].as_array_mut().unwrap().push(
            json!({"tag": "api-in", "listen": "127.0.0.1", "port": opts.xray_api_port, "protocol": "dokodemo-door", "settings": {"address": "127.0.0.1"}}),
        );
        cfg["routing"]["rules"].as_array_mut().unwrap().insert(
            0,
            json!({"type": "field", "inboundTag": ["api-in"], "outboundTag": "api"}),
        );
    }
    Ok(cfg)
}

pub fn xray_outbound(p: &ServerProfile, tag: &str) -> Result<Value, GenError> {
    let mut ob = json!({"tag": tag});
    match &p.params {
        ProtocolParams::Vless(v) => {
            ob["protocol"] = json!("vless");
            let mut user = json!({"id": v.uuid, "encryption": v.encryption.clone().unwrap_or_else(|| "none".into())});
            if let Some(Flow::XtlsRprxVision) = v.flow {
                user["flow"] = json!("xtls-rprx-vision");
            }
            ob["settings"] =
                json!({"vnext": [{"address": p.address, "port": p.port, "users": [user]}]});
        }
        ProtocolParams::Vmess(v) => {
            ob["protocol"] = json!("vmess");
            ob["settings"] = json!({"vnext": [{"address": p.address, "port": p.port, "users": [{"id": v.uuid, "alterId": v.alter_id, "security": v.security}]}]});
        }
        ProtocolParams::Trojan(t) => {
            ob["protocol"] = json!("trojan");
            ob["settings"] = json!({"servers": [{"address": p.address, "port": p.port, "password": t.password}]});
        }
        ProtocolParams::Shadowsocks(s) => {
            ob["protocol"] = json!("shadowsocks");
            ob["settings"] = json!({"servers": [{"address": p.address, "port": p.port, "method": s.method, "password": s.password}]});
        }
        ProtocolParams::Socks(s) => {
            ob["protocol"] = json!("socks");
            let mut srv = json!({"address": p.address, "port": p.port});
            if let Some(u) = &s.username {
                srv["users"] = json!([{"user": u, "pass": s.password.clone().unwrap_or_default()}]);
            }
            ob["settings"] = json!({"servers": [srv]});
        }
        ProtocolParams::Http(h) => {
            ob["protocol"] = json!("http");
            let mut srv = json!({"address": p.address, "port": p.port});
            if let Some(u) = &h.username {
                srv["users"] = json!([{"user": u, "pass": h.password.clone().unwrap_or_default()}]);
            }
            ob["settings"] = json!({"servers": [srv]});
        }
        ProtocolParams::Hysteria2(_) => {
            return Err(GenError::UnsupportedByXray(
                "Hysteria2 (use sing-box)".into(),
            ));
        }
        ProtocolParams::Tuic(_) => {
            return Err(GenError::UnsupportedByXray("TUIC (use sing-box)".into()));
        }
        ProtocolParams::Wireguard(_) => {
            return Err(GenError::UnsupportedByXray(
                "WireGuard (use sing-box)".into(),
            ));
        }
    }

    // streamSettings
    let network = match p.transport {
        Transport::Tcp => "raw",
        Transport::Ws => "ws",
        Transport::Grpc => "grpc",
        Transport::Xhttp => "xhttp",
        Transport::HttpUpgrade => "httpupgrade",
        Transport::Quic => {
            return Err(GenError::UnsupportedTransport("QUIC transport".into()));
        }
        Transport::Udp => "raw",
    };
    let mut ss = json!({"network": network});
    match p.transport {
        Transport::Ws => {
            let mut ws = json!({});
            if let Some(path) = &p.transport_params.ws_path {
                ws["path"] = json!(path);
            }
            if let Some(host) = &p.transport_params.ws_host {
                ws["host"] = json!(host);
            }
            ss["wsSettings"] = ws;
        }
        Transport::Grpc => {
            ss["grpcSettings"] = json!({"serviceName": p.transport_params.grpc_service_name.clone().unwrap_or_default()});
        }
        Transport::Xhttp => {
            let mut x = json!({});
            if let Some(path) = &p.transport_params.xhttp_path {
                x["path"] = json!(path);
            }
            if let Some(host) = &p.transport_params.xhttp_host {
                x["host"] = json!(host);
            }
            ss["xhttpSettings"] = x;
        }
        Transport::HttpUpgrade => {
            let mut hu = json!({});
            if let Some(path) = &p.transport_params.httpupgrade_path {
                hu["path"] = json!(path);
            }
            if let Some(host) = &p.transport_params.httpupgrade_host {
                hu["host"] = json!(host);
            }
            ss["httpupgradeSettings"] = hu;
        }
        _ => {}
    }
    match p.security {
        Security::None => ss["security"] = json!("none"),
        Security::Tls => {
            ss["security"] = json!("tls");
            let mut t = json!({});
            if let Some(sni) = &p.tls.sni {
                t["serverName"] = json!(sni);
            }
            if !p.tls.alpn.is_empty() {
                t["alpn"] = json!(p.tls.alpn);
            }
            if let Some(fp) = &p.tls.fingerprint {
                t["fingerprint"] = json!(fp);
            }
            if p.tls.insecure {
                t["allowInsecure"] = json!(true);
            }
            ss["tlsSettings"] = t;
        }
        Security::Reality => {
            let r = p
                .reality
                .as_ref()
                .ok_or_else(|| GenError::InvalidProfile("reality without params".into()))?;
            ss["security"] = json!("reality");
            let mut rs = json!({"publicKey": r.public_key, "shortId": r.short_id});
            if let Some(sni) = &p.tls.sni {
                rs["serverName"] = json!(sni);
            }
            rs["fingerprint"] = json!(r.fingerprint.clone().unwrap_or_else(|| "chrome".into()));
            if let Some(spx) = &r.spider_x {
                rs["spiderX"] = json!(spx);
            }
            ss["realitySettings"] = rs;
        }
    }
    ob["streamSettings"] = ss;
    Ok(ob)
}

/// Which core is required for this profile/mode (hard constraints only).
pub fn preferred_core_for(p: &ServerProfile, mode: RoutingMode) -> &'static str {
    if mode == RoutingMode::Tun {
        return "sing-box";
    }
    match p.protocol {
        Protocol::Hysteria2 | Protocol::Tuic | Protocol::Wireguard => "sing-box",
        _ => "any",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vrt_protocols::uri::parse_uri;

    const UUID: &str = "b831381d-6324-4d53-ad4f-8cda48b30811";

    #[cfg(windows)]
    const APP_PATH: &str = r"C:\Apps\one.exe";
    #[cfg(not(windows))]
    const APP_PATH: &str = "/usr/bin/one";

    #[test]
    fn domain_preset_keeps_application_priority_and_uses_tunneled_dns() {
        let profile = parse_uri("socks://127.0.0.1:1080#domain-test").unwrap();
        let settings = vrt_config::AppSettings {
            split_mode: SplitMode::Include,
            split_rules: vec![vrt_config::SplitRule {
                path: APP_PATH.into(),
                action: RouteAction::Block,
                enabled: true,
                include_children: false,
                label: None,
            }],
            domain_routing: DomainRouting {
                enabled: true,
                exceptions: vec![
                    DomainRule {
                        suffix: "ru".into(),
                        action: RouteAction::Direct,
                    },
                    DomainRule {
                        suffix: "private.example.ru".into(),
                        action: RouteAction::Tunnel,
                    },
                ],
                ..DomainRouting::default()
            },
            ..Default::default()
        };
        let opts = GenOptions::from_settings(&settings, RoutingMode::Tun);
        let cfg = generate_singbox_config(&profile, &opts).unwrap();
        let rules = cfg["route"]["rules"].as_array().unwrap();
        assert!(rules[2].get("process_path_regex").is_some());
        assert_eq!(rules[3]["domain_suffix"], json!(["private.example.ru"]));
        assert_eq!(rules[3]["outbound"], "proxy");
        assert_eq!(rules[5]["domain_suffix"], json!(RUSSIAN_SUFFIXES));
        assert_eq!(cfg["route"]["final"], "proxy");
        assert_eq!(cfg["route"]["default_domain_resolver"], DOMAIN_DNS);
        assert_eq!(cfg["dns"]["final"], DOMAIN_DNS);
        assert_eq!(cfg["dns"]["servers"][0]["detour"], "proxy");
        assert_eq!(cfg["outbounds"][0]["domain_resolver"], "dns-direct");
    }

    #[test]
    fn geo_options_are_independent_and_duplicate_idna_exceptions_fail() {
        let profile = parse_uri("socks://127.0.0.1:1080#domain-test").unwrap();
        for (geoip, geosite) in [(false, false), (true, false), (false, true), (true, true)] {
            let opts = GenOptions {
                domain_routing: DomainRouting {
                    enabled: true,
                    geoip_ru: geoip,
                    geosite_ru: geosite,
                    ..Default::default()
                },
                ..Default::default()
            };
            let sb = generate_singbox_config(&profile, &opts).unwrap();
            let xr = generate_xray_config(&profile, &opts).unwrap();
            let s = sb["route"].to_string();
            let x = xr["routing"].to_string();
            assert_eq!(s.contains("geoip-ru"), geoip);
            assert_eq!(x.contains("geoip:ru"), geoip);
            assert_eq!(s.contains("geosite-category-ru"), geosite);
            assert_eq!(x.contains("geosite:category-ru"), geosite);
            assert_eq!(
                xr["outbounds"][1]["streamSettings"]["sockopt"]["domainStrategy"],
                "ForceIP"
            );
        }
        let opts = GenOptions {
            domain_routing: DomainRouting {
                enabled: true,
                exceptions: [".рф", "xn--p1ai"]
                    .into_iter()
                    .map(|suffix| DomainRule {
                        suffix: suffix.into(),
                        action: RouteAction::Block,
                    })
                    .collect(),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(matches!(
            generate_singbox_config(&profile, &opts),
            Err(GenError::DomainRules)
        ));
        assert!(matches!(
            generate_xray_config(&profile, &opts),
            Err(GenError::DomainRules)
        ));
    }

    #[test]
    fn singbox_vless_reality() {
        let p = parse_uri(&format!(
            "vless://{UUID}@nl.test:443?type=tcp&security=reality&pbk=PK&sid=ab&sni=www.microsoft.com&fp=chrome&flow=xtls-rprx-vision#NL"
        )).unwrap();
        let cfg = generate_singbox_config(&p, &GenOptions::default()).unwrap();
        let ob = &cfg["outbounds"][0];
        assert_eq!(ob["type"], "vless");
        assert_eq!(ob["flow"], "xtls-rprx-vision");
        assert_eq!(ob["tls"]["reality"]["public_key"], "PK");
        assert_eq!(ob["tls"]["utls"]["fingerprint"], "chrome");
    }

    #[test]
    fn singbox_tun_mode() {
        let p = parse_uri(&format!("vless://{UUID}@x:443?security=tls#T")).unwrap();
        let opts = GenOptions {
            routing_mode: RoutingMode::Tun,
            ..Default::default()
        };
        let cfg = generate_singbox_config(&p, &opts).unwrap();
        assert_eq!(cfg["inbounds"][0]["type"], "tun");
        assert_eq!(cfg["inbounds"][0]["auto_route"], true);
        assert_eq!(cfg["route"]["auto_detect_interface"], true);
    }

    #[test]
    fn singbox_hy2_obfs() {
        let p = parse_uri("hysteria2://pw@h:443?obfs=salamander&obfs-password=op&sni=h#H").unwrap();
        let cfg = generate_singbox_config(&p, &GenOptions::default()).unwrap();
        assert_eq!(cfg["outbounds"][0]["obfs"]["type"], "salamander");
    }

    #[test]
    fn singbox_wireguard_endpoint() {
        let p = ServerProfile {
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
        };
        let cfg = generate_singbox_config(&p, &GenOptions::default()).unwrap();
        assert_eq!(cfg["endpoints"][0]["type"], "wireguard");
        assert_eq!(cfg["endpoints"][0]["mtu"], 1280);
    }

    #[test]
    fn xray_vless_ws_tls() {
        let p = parse_uri(&format!(
            "vless://{UUID}@w.test:443?type=ws&security=tls&path=/ws&host=w.test&sni=w.test#W"
        ))
        .unwrap();
        let cfg = generate_xray_config(&p, &GenOptions::default()).unwrap();
        let ob = &cfg["outbounds"][0];
        assert_eq!(ob["protocol"], "vless");
        assert_eq!(ob["streamSettings"]["network"], "ws");
        assert_eq!(ob["streamSettings"]["wsSettings"]["path"], "/ws");
        assert_eq!(ob["streamSettings"]["tlsSettings"]["serverName"], "w.test");
    }

    #[test]
    fn xray_rejects_hy2_and_tun() {
        let p = parse_uri("hy2://pw@h:443#H").unwrap();
        assert!(generate_xray_config(&p, &GenOptions::default()).is_err());
        let v = parse_uri(&format!("vless://{UUID}@x:443?security=tls#T")).unwrap();
        let opts = GenOptions {
            routing_mode: RoutingMode::Tun,
            ..Default::default()
        };
        assert!(generate_xray_config(&v, &opts).is_err());
    }

    #[test]
    fn loop_guard_present() {
        let p = parse_uri(&format!("vless://{UUID}@guard.test:443?security=tls#G")).unwrap();
        let opts = GenOptions {
            server_addresses: vec!["guard.test".into(), "1.2.3.4".into()],
            ..Default::default()
        };
        let cfg = generate_singbox_config(&p, &opts).unwrap();
        let rules = cfg["route"]["rules"].as_array().unwrap();
        let guard = rules
            .iter()
            .find(|r| r.get("domain").is_some() || r.get("ip_cidr").is_some())
            .unwrap();
        assert_eq!(guard["outbound"], "direct");
    }

    fn local(interface: &str, wireless: bool, address: &str, prefix_len: u8) -> LocalNetwork {
        crate::local_network::derive(&[crate::local_network::LocalAddress {
            interface: interface.into(),
            wireless,
            address: address.parse().unwrap(),
            prefix_len,
            dns_servers: Vec::new(),
        }])
        .remove(0)
    }

    fn local_with_dns(interface: &str, address: &str, prefix_len: u8, dns: &str) -> LocalNetwork {
        crate::local_network::derive(&[crate::local_network::LocalAddress {
            interface: interface.into(),
            wireless: false,
            address: address.parse().unwrap(),
            prefix_len,
            dns_servers: vec![dns.parse().unwrap()],
        }])
        .remove(0)
    }

    #[test]
    fn bypass_sends_local_names_to_the_lan_resolver_on_its_interface() {
        let profile = parse_uri("socks://127.0.0.1:1080#lan").unwrap();
        let opts = GenOptions {
            routing_mode: RoutingMode::Tun,
            bypass_local_network: true,
            // `derive` sorts by interface name, so Ethernet comes first and is lan-0.
            local_networks: vec![
                local_with_dns("Ethernet", "192.168.1.20", 24, "192.168.1.1"),
                local("Wi-Fi", true, "10.10.0.8", 24),
            ],
            ..Default::default()
        };
        let cfg = generate_singbox_config(&profile, &opts).unwrap();
        let server = cfg["dns"]["servers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["tag"] == "dns-lan")
            .unwrap();
        assert_eq!(
            server,
            &json!({"type": "udp", "tag": "dns-lan", "server": "192.168.1.1", "detour": "lan-0"})
        );
        let rule = &cfg["dns"]["rules"][0];
        assert_eq!(rule["server"], "dns-lan");
        assert_eq!(rule["domain_suffix"], json!(["local", "lan", "home.arpa"]));
        assert_eq!(cfg["dns"]["final"], "dns-sys-0");
    }

    #[test]
    fn bypass_without_a_lan_resolver_leaves_dns_untouched() {
        let profile = parse_uri("socks://127.0.0.1:1080#lan").unwrap();
        let plain = generate_singbox_config(
            &profile,
            &GenOptions {
                routing_mode: RoutingMode::Tun,
                ..Default::default()
            },
        )
        .unwrap();
        let bypass = generate_singbox_config(
            &profile,
            &GenOptions {
                routing_mode: RoutingMode::Tun,
                bypass_local_network: true,
                local_networks: vec![local("Ethernet", false, "192.168.1.20", 24)],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(plain["dns"], bypass["dns"]);
    }

    #[test]
    fn bypass_off_keeps_the_legacy_private_exception() {
        let profile = parse_uri("socks://127.0.0.1:1080#lan").unwrap();
        let cfg = generate_singbox_config(&profile, &GenOptions::default()).unwrap();
        let rules = cfg["route"]["rules"].as_array().unwrap();
        assert!(rules.iter().any(|r| r["ip_is_private"] == true));
        assert_eq!(cfg["outbounds"].as_array().unwrap().len(), 2);
        let opts = GenOptions {
            local_networks: vec![local("Ethernet", false, "192.168.1.20", 24)],
            ..Default::default()
        };
        let ignored = generate_singbox_config(&profile, &opts).unwrap();
        assert_eq!(ignored, cfg);
        assert!(!cfg.to_string().contains("lan-"));
    }

    #[test]
    fn bypass_on_binds_each_subnet_to_its_own_interface() {
        let profile = parse_uri("socks://127.0.0.1:1080#lan").unwrap();
        let opts = GenOptions {
            routing_mode: RoutingMode::Tun,
            bypass_local_network: true,
            local_networks: vec![
                local("Ethernet", false, "192.168.1.20", 24),
                local("Wi-Fi", true, "10.10.0.8", 24),
            ],
            ..Default::default()
        };
        let cfg = generate_singbox_config(&profile, &opts).unwrap();
        let outbounds = cfg["outbounds"].as_array().unwrap();
        assert_eq!(
            outbounds[2],
            json!({"type": "direct", "tag": "lan-0", "bind_interface": "Ethernet"})
        );
        assert_eq!(
            outbounds[3],
            json!({"type": "direct", "tag": "lan-1", "bind_interface": "Wi-Fi"})
        );
        let rules = cfg["route"]["rules"].as_array().unwrap();
        assert!(rules.iter().all(|r| r.get("ip_is_private").is_none()));
        assert!(!cfg.to_string().contains("10.0.0.0/8"));
        let lan0 = rules.iter().find(|r| r["outbound"] == "lan-0").unwrap();
        assert_eq!(lan0["ip_cidr"], json!(["192.168.1.0/24"]));
        let fixed = rules
            .iter()
            .find(|r| r["outbound"] == "direct" && r.get("ip_cidr").is_some())
            .unwrap();
        let fixed = fixed["ip_cidr"].as_array().unwrap();
        for range in [
            "127.0.0.0/8",
            "169.254.0.0/16",
            "224.0.0.0/24",
            "239.255.255.250/32",
            "255.255.255.255/32",
            "fe80::/10",
            "ff02::/16",
            "ff05::/16",
        ] {
            assert!(fixed.contains(&json!(range)), "{range}");
        }
    }

    #[test]
    fn bypass_rules_stay_below_application_and_domain_priority() {
        let profile = parse_uri("socks://127.0.0.1:1080#lan").unwrap();
        let settings = vrt_config::AppSettings {
            split_rules: vec![vrt_config::SplitRule {
                path: APP_PATH.into(),
                action: RouteAction::Block,
                enabled: true,
                include_children: false,
                label: None,
            }],
            domain_routing: DomainRouting {
                enabled: true,
                exceptions: vec![DomainRule {
                    suffix: "nas.example".into(),
                    action: RouteAction::Tunnel,
                }],
                ..Default::default()
            },
            bypass_local_network: true,
            ..Default::default()
        };
        let mut opts = GenOptions::from_settings(&settings, RoutingMode::Tun);
        opts.local_networks = vec![local("Ethernet", false, "192.168.1.20", 24)];
        let cfg = generate_singbox_config(&profile, &opts).unwrap();
        let rules = cfg["route"]["rules"].as_array().unwrap();
        let app = rules
            .iter()
            .position(|r| r.get("process_path_regex").is_some())
            .unwrap();
        let domain = rules
            .iter()
            .position(|r| r["domain_suffix"] == json!(["nas.example"]))
            .unwrap();
        let lan = rules.iter().position(|r| r["outbound"] == "lan-0").unwrap();
        assert!(app < domain && domain < lan);
    }

    #[test]
    fn include_mode_keeps_lan_rules_above_the_include_fallback() {
        let profile = parse_uri("socks://127.0.0.1:1080#lan").unwrap();
        let opts = GenOptions {
            routing_mode: RoutingMode::Tun,
            bypass_local_network: true,
            local_networks: vec![local("Ethernet", false, "192.168.1.20", 24)],
            split: crate::split::compile_split_rules(SplitMode::Include, &[]),
            ..Default::default()
        };
        let cfg = generate_singbox_config(&profile, &opts).unwrap();
        let rules = cfg["route"]["rules"].as_array().unwrap();
        let lan = rules.iter().position(|r| r["outbound"] == "lan-0").unwrap();
        let fallback = rules
            .iter()
            .rposition(|r| r["inbound"] == "tun-in" && r["outbound"] == "direct")
            .unwrap();
        assert!(lan < fallback);
        assert!(rules.iter().all(|r| r.get("ip_is_private").is_none()));
    }

    #[test]
    fn xray_bypass_uses_detected_subnets_instead_of_geoip_private() {
        let profile = parse_uri("socks://127.0.0.1:1080#lan").unwrap();
        let off = generate_xray_config(&profile, &GenOptions::default()).unwrap();
        assert!(
            off["routing"]["rules"]
                .to_string()
                .contains("geoip:private")
        );
        let opts = GenOptions {
            bypass_local_network: true,
            local_networks: vec![local("Ethernet", false, "192.168.1.20", 24)],
            ..Default::default()
        };
        let on = generate_xray_config(&profile, &opts).unwrap();
        let text = on["routing"]["rules"].to_string();
        assert!(!text.contains("geoip:private"));
        assert!(text.contains("192.168.1.0/24"));
        assert!(text.contains("fe80::/10"));
    }

    #[tokio::test]
    async fn sing_box_accepts_bypass_configuration() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let manager = crate::backend::CoreManager::discover(&root, std::env::temp_dir());
        if manager.singbox_exe.is_none() {
            eprintln!("sing-box not installed; skipping");
            return;
        }
        let profile = parse_uri(&format!("vless://{UUID}@lan.test:443?security=tls#LAN")).unwrap();
        let opts = GenOptions {
            routing_mode: RoutingMode::Tun,
            bypass_local_network: true,
            local_networks: vec![
                local_with_dns("Ethernet", "192.168.1.20", 24, "192.168.1.1"),
                local("Wi-Fi", true, "10.10.0.8", 24),
                local("Wi-Fi", true, "2001:db8:1:2::8", 64),
            ],
            ..Default::default()
        };
        let cfg = generate_singbox_config(&profile, &opts).unwrap();
        manager
            .validate(crate::backend::CoreKind::SingBox, &cfg)
            .await
            .unwrap();
    }
}
