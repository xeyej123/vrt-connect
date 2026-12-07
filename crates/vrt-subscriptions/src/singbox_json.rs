use serde_json::Value;
use vrt_protocols::*;

use crate::detect::{BodyFormat, ImportError, ImportOutcome};

/// Import sing-box JSON config: outbounds array with type vless/vmess/trojan/shadowsocks/
/// hysteria2/tuic/socks/http/wireguard.
pub fn try_import(v: &Value) -> Result<Option<ImportOutcome>, ImportError> {
    let Some(arr) = v.get("outbounds").and_then(|o| o.as_array()) else {
        return Ok(None);
    };
    // Distinguish from Xray: sing-box outbounds use "type", Xray uses "protocol".
    if !arr.iter().any(|ob| ob.get("type").is_some()) {
        return Ok(None);
    }
    let mut servers = Vec::new();
    let mut rejected = Vec::new();
    for (i, ob) in arr.iter().enumerate() {
        let kind = ob.get("type").and_then(|t| t.as_str()).unwrap_or("");
        match kind {
            "vless" | "vmess" | "trojan" | "shadowsocks" | "hysteria2" | "tuic" | "socks"
            | "http" | "wireguard" => {}
            _ => continue,
        }
        let tag = ob
            .get("tag")
            .and_then(|t| t.as_str())
            .unwrap_or("server")
            .to_string();
        match convert(ob) {
            Ok(mut p) => {
                p.name = tag;
                servers.push(p);
            }
            Err(e) => rejected.push((format!("outbound#{i}"), e)),
        }
    }
    if servers.is_empty() {
        if rejected.is_empty() {
            return Ok(None);
        }
        return Err(ImportError::NoValidServers {
            rejected: rejected.len(),
        });
    }
    Ok(Some(ImportOutcome {
        format: BodyFormat::SingboxJson,
        servers,
        rejected,
        profile_title: None,
    }))
}

fn s<'a>(v: &'a Value, ptr: &str) -> Option<&'a str> {
    v.pointer(ptr).and_then(|x| x.as_str())
}

fn convert(ob: &Value) -> Result<ServerProfile, String> {
    let kind = s(ob, "/type").unwrap_or("");
    let address = s(ob, "/server").ok_or("missing server")?.to_string();
    let port = ob
        .get("server_port")
        .and_then(|p| p.as_u64())
        .ok_or("missing server_port")? as u16;

    let mut p = ServerProfile {
        name: String::new(),
        address,
        port,
        protocol: Protocol::Vless,
        params: ProtocolParams::Vless(VlessParams::default()),
        transport: Transport::Tcp,
        transport_params: TransportParams::default(),
        security: Security::None,
        tls: TlsParams::default(),
        reality: None,
        subscription_id: None,
        country_hint: crate::detect::provider_country(ob),
        favorite: false,
    };

    match kind {
        "vless" => {
            let uuid = s(ob, "/uuid").ok_or("missing uuid")?.to_string();
            let flow = match s(ob, "/flow").unwrap_or("") {
                "" => None,
                "xtls-rprx-vision" => Some(Flow::XtlsRprxVision),
                other => return Err(format!("unsupported flow {other}")),
            };
            p.protocol = Protocol::Vless;
            p.params = ProtocolParams::Vless(VlessParams {
                uuid,
                flow,
                encryption: None,
            });
        }
        "vmess" => {
            let uuid = s(ob, "/uuid").ok_or("missing uuid")?.to_string();
            p.protocol = Protocol::Vmess;
            p.params = ProtocolParams::Vmess(VmessParams {
                uuid,
                alter_id: ob.get("alter_id").and_then(|a| a.as_u64()).unwrap_or(0) as u16,
                security: s(ob, "/security").unwrap_or("auto").to_string(),
            });
        }
        "trojan" => {
            p.protocol = Protocol::Trojan;
            p.params = ProtocolParams::Trojan(TrojanParams {
                password: s(ob, "/password").ok_or("missing password")?.to_string(),
            });
        }
        "shadowsocks" => {
            p.protocol = Protocol::Shadowsocks;
            p.params = ProtocolParams::Shadowsocks(ShadowsocksParams {
                method: s(ob, "/method").ok_or("missing method")?.to_string(),
                password: s(ob, "/password").ok_or("missing password")?.to_string(),
            });
        }
        "hysteria2" => {
            p.protocol = Protocol::Hysteria2;
            p.params = ProtocolParams::Hysteria2(Hysteria2Params {
                password: s(ob, "/password").ok_or("missing password")?.to_string(),
                obfs_type: s(ob, "/obfs/type").map(String::from),
                obfs_password: s(ob, "/obfs/password").map(String::from),
                up_mbps: ob.get("up_mbps").and_then(|x| x.as_u64()).map(|x| x as u32),
                down_mbps: ob
                    .get("down_mbps")
                    .and_then(|x| x.as_u64())
                    .map(|x| x as u32),
            });
            p.transport = Transport::Udp;
        }
        "tuic" => {
            p.protocol = Protocol::Tuic;
            p.params = ProtocolParams::Tuic(TuicParams {
                uuid: s(ob, "/uuid").ok_or("missing uuid")?.to_string(),
                password: s(ob, "/password").unwrap_or("").to_string(),
                congestion_control: s(ob, "/congestion_control").unwrap_or("cubic").to_string(),
                udp_relay_mode: s(ob, "/udp_relay_mode").unwrap_or("native").to_string(),
            });
            p.transport = Transport::Udp;
        }
        "socks" => {
            p.protocol = Protocol::Socks;
            p.params = ProtocolParams::Socks(SocksHttpParams {
                username: s(ob, "/username").map(String::from),
                password: s(ob, "/password").map(String::from),
            });
        }
        "http" => {
            p.protocol = Protocol::Http;
            p.params = ProtocolParams::Http(SocksHttpParams {
                username: s(ob, "/username").map(String::from),
                password: s(ob, "/password").map(String::from),
            });
        }
        "wireguard" => {
            // sing-box 1.11+ moved wireguard to endpoint; legacy outbound still parsed here.
            let private_key = s(ob, "/private_key")
                .ok_or("missing private_key")?
                .to_string();
            let peer_address = s(ob, "/peer_public_key")
                .ok_or("missing peer_public_key")?
                .to_string();
            p.protocol = Protocol::Wireguard;
            p.params = ProtocolParams::Wireguard(WireguardParams {
                private_key,
                addresses: ob
                    .get("local_address")
                    .and_then(|a| a.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default(),
                peers: vec![WgPeer {
                    server: p.address.clone(),
                    port: p.port,
                    public_key: peer_address,
                    pre_shared_key: s(ob, "/pre_shared_key").map(String::from),
                    allowed_ips: vec!["0.0.0.0/0".into(), "::/0".into()],
                }],
                mtu: ob.get("mtu").and_then(|m| m.as_u64()).map(|m| m as u32),
            });
            p.transport = Transport::Udp;
        }
        other => return Err(format!("unsupported type {other}")),
    }

    // TLS block
    if let Some(tls) = ob.get("tls")
        && tls
            .get("enabled")
            .and_then(|e| e.as_bool())
            .unwrap_or(false)
    {
        p.security = Security::Tls;
        p.tls = TlsParams {
            sni: s(tls, "/server_name").map(String::from),
            alpn: tls
                .get("alpn")
                .and_then(|a| a.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default(),
            fingerprint: s(tls, "/utls/fingerprint").map(String::from),
            insecure: tls
                .get("insecure")
                .and_then(|i| i.as_bool())
                .unwrap_or(false),
            ech: None,
        };
        if let Some(r) = tls.get("reality")
            && r.get("enabled").and_then(|e| e.as_bool()).unwrap_or(false)
        {
            p.security = Security::Reality;
            p.reality = Some(RealityParams {
                public_key: s(r, "/public_key")
                    .ok_or("reality: missing public_key")?
                    .to_string(),
                short_id: s(r, "/short_id").unwrap_or("").to_string(),
                fingerprint: s(tls, "/utls/fingerprint").map(String::from),
                spider_x: None,
            });
        }
    }

    // transport block
    if let Some(tr) = ob.get("transport") {
        match s(tr, "/type").unwrap_or("") {
            "ws" => {
                p.transport = Transport::Ws;
                p.transport_params.ws_path = s(tr, "/path").map(String::from);
                p.transport_params.ws_host = s(tr, "/headers/Host")
                    .or_else(|| s(tr, "/headers/host"))
                    .map(String::from);
            }
            "grpc" => {
                p.transport = Transport::Grpc;
                p.transport_params.grpc_service_name = s(tr, "/service_name").map(String::from);
            }
            "httpupgrade" => {
                p.transport = Transport::HttpUpgrade;
                p.transport_params.httpupgrade_path = s(tr, "/path").map(String::from);
                p.transport_params.httpupgrade_host = s(tr, "/host").map(String::from);
            }
            "http" => {
                p.transport = Transport::Xhttp;
                p.transport_params.xhttp_path = s(tr, "/path").map(String::from);
                p.transport_params.xhttp_host = s(tr, "/host").map(String::from);
            }
            other => return Err(format!("unsupported transport {other}")),
        }
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn singbox_config() {
        let cfg = json!({
            "outbounds": [
                {"type": "vless", "tag": "NL", "server": "n.test", "server_port": 443, "uuid": "u1", "flow": "xtls-rprx-vision",
                 "tls": {"enabled": true, "server_name": "www.microsoft.com", "utls": {"enabled": true, "fingerprint": "chrome"},
                         "reality": {"enabled": true, "public_key": "pk", "short_id": "ab"}}},
                {"type": "hysteria2", "tag": "HY", "server": "h.test", "server_port": 443, "password": "pw",
                 "obfs": {"type": "salamander", "password": "opw"},
                 "tls": {"enabled": true, "server_name": "h.test"}},
                {"type": "direct", "tag": "direct"}
            ]
        });
        let out = try_import(&cfg).unwrap().unwrap();
        assert_eq!(out.servers.len(), 2);
        assert_eq!(out.servers[0].security, Security::Reality);
        assert_eq!(out.servers[1].transport, Transport::Udp);
        assert!(
            matches!(&out.servers[1].params, ProtocolParams::Hysteria2(h) if h.obfs_password.as_deref() == Some("opw"))
        );
    }

    #[test]
    fn xray_config_not_claimed() {
        let cfg = json!({"outbounds": [{"protocol": "vless"}]});
        assert!(try_import(&cfg).unwrap().is_none());
    }

    #[test]
    fn ws_transport() {
        let cfg = json!({"outbounds": [
            {"type": "vmess", "tag": "W", "server": "w.test", "server_port": 443, "uuid": "u",
             "transport": {"type": "ws", "path": "/x", "headers": {"Host": "w.test"}},
             "tls": {"enabled": true}}
        ]});
        let out = try_import(&cfg).unwrap().unwrap();
        assert_eq!(out.servers[0].transport, Transport::Ws);
        assert_eq!(
            out.servers[0].transport_params.ws_path.as_deref(),
            Some("/x")
        );
    }

    #[test]
    fn malformed_reported() {
        let cfg = json!({"outbounds": [{"type": "vless", "tag": "bad"}]});
        assert!(matches!(
            try_import(&cfg),
            Err(ImportError::NoValidServers { rejected: 1 })
        ));
    }
}
