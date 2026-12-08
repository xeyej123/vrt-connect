//! Analysis test: which sing-box rule catches a Russian domain when the
//! Bypass Russian Domains preset is enabled, in the exact order the generated
//! configuration puts the rules in. This is generation-level only: no cores,
//! no network, no service. Run with an isolated target directory:
//!
//! `CARGO_TARGET_DIR=target\bypass-ru cargo test -p vrt-core --test domain_bypass -- --nocapture`
//!
//! The post-processing replicates the service-side steps from
//! `vrt-core/src/tun.rs::start` (inbound replacement, hijack insert at 0,
//! default interface, direct binding, DNS bootstrap replacement) so the
//! assertions cover the configuration the service actually runs.

use serde_json::{Value, json};
use vrt_config::{AppSettings, DomainRouting, DomainRule, RouteAction, RoutingMode};
use vrt_core::config_gen::GenOptions;
use vrt_core::{CoreKind, CoreManager, GenError};
use vrt_protocols::{
    Protocol, ProtocolParams, Security, ServerProfile, ShadowsocksParams, TlsParams, Transport,
    TransportParams,
};

const DOMAIN_DNS: &str = "vrt-domain-dns";
const RU_SUFFIXES: [&str; 3] = ["ru", "xn--p1ai", "su"];

fn profile() -> ServerProfile {
    ServerProfile {
        name: "analysis".into(),
        address: "203.0.113.10".into(),
        port: 443,
        protocol: Protocol::Shadowsocks,
        params: ProtocolParams::Shadowsocks(ShadowsocksParams {
            method: "aes-256-gcm".into(),
            password: "analysis-fixture".into(),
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

fn policy() -> DomainRouting {
    DomainRouting {
        enabled: true,
        geoip_ru: true,
        geosite_ru: true,
        exceptions: vec![
            DomainRule {
                suffix: "tunnel.vrt-example.ru".into(),
                action: RouteAction::Tunnel,
            },
            DomainRule {
                suffix: "block.vrt-example.ru".into(),
                action: RouteAction::Block,
            },
        ],
    }
}

fn options() -> GenOptions {
    GenOptions {
        routing_mode: RoutingMode::Tun,
        domain_routing: policy(),
        dns_mode: AppSettings::default().dns_mode.for_full_tun(),
        system_dns_servers: vec!["192.168.1.1".into()],
        ..Default::default()
    }
}

/// The service-side steps from `tun.rs::start`, replicated in order so the
/// analysis sees the configuration the service actually launches.
fn service_tun_config() -> Result<Value, GenError> {
    let opts = options();
    let mut config = vrt_core::generate_singbox_config(&profile(), &opts)?;
    // tun.rs: replace the inbounds with the single Wintun inbound.
    config["inbounds"] = json!([{
        "type": "tun", "tag": "tun-in", "interface_name": "vrt-test",
        "address": ["172.27.251.1/30"], "mtu": 9000,
        "auto_route": false, "strict_route": false, "stack": "system",
        "dns_mode": "disabled"
    }]);
    // tun.rs: leak-guard hijack inserted at position 0.
    config["route"]["rules"]
        .as_array_mut()
        .unwrap()
        .insert(
            0,
            json!({"inbound":"tun-in", "ip_cidr":["172.27.251.2/32"], "port":53, "action":"hijack-dns"}),
        );
    // tun.rs: no split rules -> protect_split_routes is skipped.
    config["route"]["auto_detect_interface"] = json!(false);
    config["route"]["default_interface"] = json!("Ethernet");
    // tun.rs: domain policy enabled -> configure_direct on the plain direct.
    for outbound in config["outbounds"].as_array_mut().unwrap().iter_mut() {
        if outbound["tag"] == "direct" {
            outbound["bind_interface"] = json!("Ethernet");
        }
    }
    // tun.rs: bootstrap replacement and restriction.
    config["dns"]["servers"][1] = json!({
        "type": "udp", "tag": "dns-direct", "server": "192.168.1.1"
    });
    let resolver = config["dns"]["final"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    for outbound in config["outbounds"].as_array_mut().unwrap().iter_mut() {
        if outbound["tag"] == "proxy" {
            outbound["domain_resolver"] = "dns-direct".into();
        }
    }
    config["route"]["default_domain_resolver"] = json!(resolver);
    config["experimental"]["cache_file"]["enabled"] = json!(false);
    config["log"] = json!({"disabled": true});
    Ok(config)
}

/// First *routing* outcome for a connection to `domain` whose destination IP is
/// already known to sing-box (DNS mapping), or only by sniffed hostname.
/// `resolve` and other non-terminal actions are noted and skipped, matching
/// sing-box's own evaluation semantics. Inline rule sets referenced by a rule
/// are evaluated statically from `config_sets` (tag, rules) pairs.
fn first_route(
    rules: &[Value],
    config_sets: &[(String, Vec<Value>)],
    domain: &str,
    destination: Option<&str>,
) -> Vec<String> {
    let mut trace = Vec::new();
    let encoded = idna_encode(domain);
    for rule in rules {
        let inbound = rule.get("inbound");
        if let Some(inbound) = inbound
            && inbound.as_str().map(|tag| tag != "tun-in").unwrap_or(true)
        {
            continue;
        }
        match rule["action"].as_str() {
            Some("sniff") | Some("hijack-dns") | Some("route-options") => {
                trace.push(format!("action:{} (continue)", rule["action"]));
                continue;
            }
            _ => {}
        }
        // Domain conditions: rule key "domain" is exact, "domain_suffix" is a
        // suffix (sing-box 1.9+ semantics: the value itself or a subdomain).
        let mut matched = false;
        for key in ["domain", "domain_suffix"] {
            if let Some(list) = rule[key].as_array() {
                for entry in list {
                    let entry = entry.as_str().unwrap_or_default();
                    if entry.is_empty() {
                        continue;
                    }
                    let hit = domain == entry
                        || encoded == entry
                        || domain.ends_with(&format!(".{entry}"))
                        || encoded.ends_with(&format!(".{entry}"));
                    if hit {
                        matched = true;
                        break;
                    }
                }
            }
        }
        if matched {
            let action = rule["action"].as_str().unwrap_or("route");
            let outbound = rule["outbound"].as_str().unwrap_or("(reject)");
            trace.push(format!("MATCH {action} -> {outbound}"));
            return trace;
        }
        // IP conditions: only matchable when the destination is known.
        if let Some(destination) = destination
            && rule.get("ip_cidr").is_some()
        {
            trace.push(format!("ip rule (checked {destination})"));
            continue;
        }
        // Inline rule sets referenced by the rule are evaluated statically with
        // sing-box's headless semantics: conditions inside one rule are ANDed,
        // rules of the set are ORed. An inner rule without a domain condition
        // (an IP rule) cannot be decided from the hostname here - it is skipped
        // with a note and never vacuously matches.
        if let Some(tag) = rule["rule_set"].as_str() {
            let Some((_, set_rules)) = config_sets.iter().find(|(name, _)| name == tag) else {
                trace.push(format!("rule_set {tag} (not found)"));
                continue;
            };
            let mut decided = false;
            for set_rule in set_rules {
                match headless_rule_matches(set_rule, domain, &encoded) {
                    Some(true) => {
                        decided = true;
                        break;
                    }
                    Some(false) => {}
                    None => {
                        trace.push(format!("rule_set {tag} contains an IP-only inner rule"));
                        break;
                    }
                }
            }
            if decided {
                let action = rule["action"].as_str().unwrap_or("route");
                let outbound = rule["outbound"].as_str().unwrap_or("(reject)");
                trace.push(format!("MATCH {action} -> {outbound} (via {tag})"));
                return trace;
            }
            trace.push(format!("rule_set {tag} (no inner rule matched)"));
            continue;
        }
        if rule["action"] == "resolve" {
            trace.push(format!(
                "action:resolve server={} (continue)",
                rule["server"]
            ));
            continue;
        }
        if rule["ip_is_private"].as_bool() == Some(true) {
            trace.push("ip_is_private rule".into());
            continue;
        }
        trace.push(format!("unclassified: {rule}"));
    }
    trace.push("final -> proxy".into());
    trace
}

/// sing-box compares A-label (punycode) domains; the UI stores U-label input.
fn idna_encode(domain: &str) -> String {
    vrt_config::normalize_domain_suffix(domain).unwrap_or_else(|| domain.to_owned())
}

/// One headless rule set rule: every present condition key must be satisfied
/// (AND across keys, OR across the entries of one key) - this is exactly the
/// semantics that turns a rule carrying both `domain_suffix` and `domain`
/// into an intersection instead of the intended union. Returns `None` when the
/// rule carries no domain condition at all (an IP rule): the hostname alone
/// cannot decide it.
fn headless_rule_matches(rule: &Value, domain: &str, encoded: &str) -> Option<bool> {
    let mut conditions = 0;
    for key in ["domain", "domain_suffix"] {
        let Some(list) = rule[key].as_array() else {
            continue; // key absent: not a condition of this rule
        };
        conditions += 1;
        let satisfied = list.iter().any(|entry| {
            let entry = entry.as_str().unwrap_or_default();
            !entry.is_empty()
                && (domain == entry
                    || encoded == entry
                    || domain.ends_with(&format!(".{entry}"))
                    || encoded.ends_with(&format!(".{entry}")))
        });
        if !satisfied {
            return Some(false);
        }
    }
    (conditions > 0).then_some(true)
}

/// The inline rule sets the generated configuration carries, in (tag, rules)
/// form, for static evaluation by [`first_route`].
fn inline_sets(config: &Value) -> Vec<(String, Vec<Value>)> {
    config["route"]["rule_set"]
        .as_array()
        .map(|sets| {
            sets.iter()
                .map(|set| {
                    (
                        set["tag"].as_str().unwrap_or_default().to_owned(),
                        set["rules"].as_array().cloned().unwrap_or_default(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn tun_config_routes_russian_domains_direct_before_anything_proxy() {
    let config = service_tun_config().expect("config generation");
    let rules = config["route"]["rules"].as_array().unwrap();
    let sets = inline_sets(&config);

    // Walk the rules exactly as sing-box would for concrete domains. The RU
    // zones and the inline geosite entries must land on the direct outbound,
    // a narrower exception keeps its own action, everything else goes proxy.
    for (domain, expected) in [
        ("example.ru", "direct"),
        ("пример.рф", "direct"),
        ("example.su", "direct"),
        ("vk.com", "direct"),               // inline geosite, exact entry
        ("mail.vk.com", "direct"),          // inline geosite, SUBDOMAIN
        ("tunnel.vrt-example.ru", "proxy"), // narrower exception wins
        ("example.org", "proxy"),           // outside every RU rule
    ] {
        let trace = first_route(rules, &sets, domain, Some("203.0.113.77"));
        let outcome = trace
            .iter()
            .rev()
            .find(|line| line.starts_with("MATCH") || line.starts_with("final"))
            .cloned()
            .unwrap_or_default();
        println!("{domain}: {} (outcome: {outcome})", trace.join(" | "));
        let went_direct = outcome.contains("-> direct");
        let went_proxy = outcome.contains("-> proxy");
        if expected == "direct" {
            assert!(went_direct && !went_proxy, "{domain}: {trace:?}");
        } else {
            assert!(went_proxy && !went_direct, "{domain}: {trace:?}");
        }
    }

    // DNS: everything resolves through the tunnel DoH, so the IP<->domain map
    // sing-box needs for TUN matching is built.
    assert_eq!(config["dns"]["final"], json!(DOMAIN_DNS));
    assert_eq!(config["dns"]["servers"][0]["detour"], json!("proxy"));
    assert_eq!(config["route"]["final"], json!("proxy"));

    // Report the exact order for the analysis.
    println!("=== route.rules order ===");
    for (index, rule) in rules.iter().enumerate() {
        println!("{index:>2}: {rule}");
    }
    println!("=== dns ===\n{}", config["dns"]);
}

#[test]
fn every_rule_zone_member_matches_direct_before_the_exceptions_allow_otherwise() {
    // The narrow exceptions legitimately precede the broad RU rule; what must
    // hold is that a zone member that does not hit an exception matches the RU
    // rule (direct) and never falls through to the proxy fallback.
    let config = service_tun_config().expect("config generation");
    let rules = config["route"]["rules"].as_array().unwrap();
    let mut zone_rule: Option<usize> = None;
    for (index, rule) in rules.iter().enumerate() {
        if rule
            .get("domain_suffix")
            .and_then(|list| list.as_array())
            .map(|list| list.as_slice() == RU_SUFFIXES.map(|s| json!(s)).as_slice())
            .unwrap_or(false)
        {
            zone_rule = Some(index);
            assert_eq!(rule["outbound"], "direct", "the zone rule must be direct");
        }
        if zone_rule.is_none()
            && (rule["outbound"].as_str() == Some("proxy")
                || rule["outboundTag"].as_str() == Some("proxy"))
        {
            // Rules before the zone rule are the user's own narrow exceptions;
            // every one of them must be domain-scoped, never a catch-all.
            assert!(
                rule.get("domain").is_some() || rule.get("domain_suffix").is_some(),
                "a catch-all proxy rule precedes the zone rule: {rule}"
            );
        }
    }
    let Some(index) = zone_rule else {
        panic!("the RU zone rule is missing from the generated configuration");
    };
    println!("RU zone rule is at position {index}");
}

#[test]
fn local_proxy_config_keeps_the_same_rule_order() {
    let mut opts = options();
    opts.routing_mode = RoutingMode::LocalSocks;
    opts.socks_port = 2080;
    opts.http_port = 2081;
    let config = vrt_core::generate_singbox_config(&profile(), &opts).expect("config");
    let rules = config["route"]["rules"].as_array().unwrap();
    let sets = inline_sets(&config);
    for (domain, expected) in [
        ("example.ru", "direct"),
        ("mail.vk.com", "direct"), // inline geosite subdomain
        ("tunnel.vrt-example.ru", "proxy"),
    ] {
        let trace = first_route(rules, &sets, domain, None);
        let outcome = trace
            .iter()
            .rev()
            .find(|line| line.starts_with("MATCH") || line.starts_with("final"))
            .cloned()
            .unwrap_or_default();
        println!("{domain}: {}", trace.join(" | "));
        assert_eq!(
            outcome.contains("-> direct"),
            expected == "direct",
            "{domain}: {trace:?}"
        );
    }
}

/// The generated configuration must still pass the installed core's own
/// validation (config check only - the core never leaves this test).
#[test]
fn generated_config_passes_singbox_check() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manager = CoreManager::discover(&root, std::env::temp_dir());
    let Some(_exe) = manager.singbox_exe.clone() else {
        eprintln!("sing-box not installed; skipping");
        return;
    };
    let config = service_tun_config().expect("config generation");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let result = rt.block_on(manager.validate(CoreKind::SingBox, &config));
    result.expect("sing-box must accept the generated TUN configuration");
}

#[test]
fn lookup_by_direct_ip_still_reaches_the_geoip_rule() {
    // An IP-connection (no hostname) must be caught by the GeoIP rule that
    // follows its resolve action, not by the proxy fallback.
    let config = service_tun_config().expect("config generation");
    let rules = config["route"]["rules"].as_array().unwrap();
    let resolve_index = rules
        .iter()
        .position(|rule| rule["action"] == "resolve")
        .expect("the GeoIP path pushes a resolve action");
    let geoip_index = rules
        .iter()
        .position(|rule| {
            rule["rule_set"]
                .as_str()
                .map(|tag| tag == "geoip-ru")
                .unwrap_or(false)
        })
        .expect("GeoIP RU rule present");
    assert!(
        resolve_index < geoip_index,
        "resolve at {resolve_index} must precede geoip-ru at {geoip_index}"
    );
    // The resolve action must not be terminal: it continues to the GeoIP rule.
    assert_eq!(rules[resolve_index]["action"], "resolve");
    assert_eq!(rules[geoip_index]["outbound"], "direct");
}
