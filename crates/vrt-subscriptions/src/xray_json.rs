use serde_json::Value;
use vrt_protocols::*;

use crate::detect::{BodyFormat, ImportError, ImportOutcome};

/// Import Xray JSON: either a full config with "outbounds" or an array of outbound objects.
/// Only proxy outbounds are converted; freedom/blackhole/dns are infrastructure, not servers.
pub fn try_import(v: &Value) -> Result<Option<ImportOutcome>, ImportError> {
    let outbounds: Vec<&Value> = if let Some(arr) = v.as_array() {
        arr.iter().collect()
    } else if let Some(arr) = v.get("outbounds").and_then(|o| o.as_array()) {
        arr.iter().collect()
    } else {
        return Ok(None);
    };

    let mut servers = Vec::new();
    let mut rejected = Vec::new();
    for (i, ob) in outbounds.iter().enumerate() {
        let proto = ob.get("protocol").and_then(|p| p.as_str()).unwrap_or("");
        match proto {
            "vless" | "vmess" | "trojan" | "shadowsocks" | "socks" | "http" => {}
            _ => continue, // freedom, blackhole, dns, wireguard(xray has none), etc.
        }
        let tag = ob
            .get("tag")
            .and_then(|t| t.as_str())
            .unwrap_or("server")
            .to_string();
        match convert_outbound(ob) {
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
        format: BodyFormat::XrayJson,
        servers,
        rejected,
        profile_title: v.get("remarks").and_then(|r| r.as_str()).map(String::from),
    }))
}

fn vnext_server(ob: &Value) -> Result<(String, u16, String), String> {
    let vn = ob
        .pointer("/settings/vnext/0")
        .ok_or("missing settings.vnext[0]")?;
    let address = vn
        .get("address")
        .and_then(|a| a.as_str())
        .ok_or("missing address")?
        .to_string();
    let port = vn
        .get("port")
        .and_then(|p| p.as_u64())
        .ok_or("missing port")? as u16;
    let user = vn.pointer("/users/0").ok_or("missing users[0]")?;
    let id = user
        .get("id")
        .and_then(|i| i.as_str())
        .ok_or("missing user id")?
        .to_string();
    let _ = user;
    Ok((address, port, id))
}

fn ss_server(ob: &Value) -> Result<(String, u16, String, String), String> {
    let s = ob
        .pointer("/settings/servers/0")
        .ok_or("missing settings.servers[0]")?;
    let address = s
        .get("address")
        .and_then(|a| a.as_str())
        .ok_or("missing address")?
        .to_string();
    let port = s
        .get("port")
        .and_then(|p| p.as_u64())
        .ok_or("missing port")? as u16;
    let method = s
        .get("method")
        .and_then(|m| m.as_str())
        .ok_or("missing method")?
        .to_string();
    let password = s
        .get("password")
        .and_then(|p| p.as_str())
        .ok_or("missing password")?
        .to_string();
    Ok((address, port, method, password))
}

fn convert_outbound(ob: &Value) -> Result<ServerProfile, String> {
    let proto = ob.get("protocol").and_then(|p| p.as_str()).unwrap_or("");
    let mut p = ServerProfile {
        name: String::new(),
        address: String::new(),
        port: 0,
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

    match proto {
        "vless" => {
            let (addr, port, id) = vnext_server(ob)?;
            let flow = ob
                .pointer("/settings/vnext/0/users/0/flow")
                .and_then(|f| f.as_str())
                .unwrap_or("");
            let flow = match flow {
                "" => None,
                "xtls-rprx-vision" => Some(Flow::XtlsRprxVision),
                other => return Err(format!("unsupported flow {other}")),
            };
            p.address = addr;
            p.port = port;
            p.protocol = Protocol::Vless;
            p.params = ProtocolParams::Vless(VlessParams {
                uuid: id,
                flow,
                encryption: ob
                    .pointer("/settings/vnext/0/users/0/encryption")
                    .and_then(|e| e.as_str())
                    .map(String::from),
            });
        }
        "vmess" => {
            let (addr, port, id) = vnext_server(ob)?;
            let alter_id = ob
                .pointer("/settings/vnext/0/users/0/alterId")
                .and_then(|a| a.as_u64())
                .unwrap_or(0) as u16;
            let security = ob
                .pointer("/settings/vnext/0/users/0/security")
                .and_then(|s| s.as_str())
                .unwrap_or("auto")
                .to_string();
            p.address = addr;
            p.port = port;
            p.protocol = Protocol::Vmess;
            p.params = ProtocolParams::Vmess(VmessParams {
                uuid: id,
                alter_id,
                security,
            });
        }
        "trojan" => {
            let s = ob
                .pointer("/settings/servers/0")
                .ok_or("missing settings.servers[0]")?;
            p.address = s
                .get("address")
                .and_then(|a| a.as_str())
                .ok_or("missing address")?
                .to_string();
            p.port = s
                .get("port")
                .and_then(|p| p.as_u64())
                .ok_or("missing port")? as u16;
            let password = s
                .get("password")
                .and_then(|p| p.as_str())
                .ok_or("missing password")?
                .to_string();
            p.protocol = Protocol::Trojan;
            p.params = ProtocolParams::Trojan(TrojanParams { password });
        }
        "shadowsocks" => {
            let (addr, port, method, password) = ss_server(ob)?;
            p.address = addr;
            p.port = port;
            p.protocol = Protocol::Shadowsocks;
            p.params = ProtocolParams::Shadowsocks(ShadowsocksParams { method, password });
        }
        "socks" | "http" => {
            let s = ob
                .pointer("/settings/servers/0")
                .ok_or("missing settings.servers[0]")?;
            p.address = s
                .get("address")
                .and_then(|a| a.as_str())
                .ok_or("missing address")?
                .to_string();
            p.port = s
                .get("port")
                .and_then(|p| p.as_u64())
                .ok_or("missing port")? as u16;
            let user = s.pointer("/users/0");
            let creds = SocksHttpParams {
                username: user
                    .and_then(|u| u.get("user"))
                    .and_then(|u| u.as_str())
                    .map(String::from),
                password: user
                    .and_then(|u| u.get("pass"))
                    .and_then(|u| u.as_str())
                    .map(String::from),
            };
            if proto == "socks" {
                p.protocol = Protocol::Socks;
                p.params = ProtocolParams::Socks(creds);
            } else {
                p.protocol = Protocol::Http;
                p.params = ProtocolParams::Http(creds);
            }
        }
        other => return Err(format!("unsupported protocol {other}")),
    }

    // streamSettings
    if let Some(ss) = ob.get("streamSettings") {
        let network = ss.get("network").and_then(|n| n.as_str()).unwrap_or("tcp");
        p.transport = match network {
            "tcp" | "raw" => Transport::Tcp,
            "ws" => Transport::Ws,
            "grpc" => Transport::Grpc,
            "xhttp" | "splithttp" => Transport::Xhttp,
            "httpupgrade" => Transport::HttpUpgrade,
            other => return Err(format!("unsupported network {other}")),
        };
        match p.transport {
            Transport::Ws => {
                p.transport_params.ws_path = ss
                    .pointer("/wsSettings/path")
                    .and_then(|x| x.as_str())
                    .map(String::from);
                p.transport_params.ws_host = ss
                    .pointer("/wsSettings/headers/Host")
                    .or_else(|| ss.pointer("/wsSettings/host"))
                    .and_then(|x| x.as_str())
                    .map(String::from);
            }
            Transport::Grpc => {
                p.transport_params.grpc_service_name = ss
                    .pointer("/grpcSettings/serviceName")
                    .and_then(|x| x.as_str())
                    .map(String::from);
            }
            Transport::Xhttp => {
                p.transport_params.xhttp_path = ss
                    .pointer("/xhttpSettings/path")
                    .and_then(|x| x.as_str())
                    .map(String::from);
                p.transport_params.xhttp_host = ss
                    .pointer("/xhttpSettings/host")
                    .and_then(|x| x.as_str())
                    .map(String::from);
            }
            Transport::HttpUpgrade => {
                p.transport_params.httpupgrade_path = ss
                    .pointer("/httpupgradeSettings/path")
                    .and_then(|x| x.as_str())
                    .map(String::from);
                p.transport_params.httpupgrade_host = ss
                    .pointer("/httpupgradeSettings/host")
                    .and_then(|x| x.as_str())
                    .map(String::from);
            }
            _ => {}
        }
        let security = ss
            .get("security")
            .and_then(|s| s.as_str())
            .unwrap_or("none");
        match security {
            "tls" => {
                p.security = Security::Tls;
                let t = ss.get("tlsSettings");
                p.tls = TlsParams {
                    sni: t
                        .and_then(|t| t.get("serverName"))
                        .and_then(|s| s.as_str())
                        .map(String::from),
                    alpn: t
                        .and_then(|t| t.get("alpn"))
                        .and_then(|a| a.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(String::from))
                                .collect()
                        })
                        .unwrap_or_default(),
                    fingerprint: t
                        .and_then(|t| t.get("fingerprint"))
                        .and_then(|s| s.as_str())
                        .map(String::from),
                    insecure: t
                        .and_then(|t| t.get("allowInsecure"))
                        .and_then(|s| s.as_bool())
                        .unwrap_or(false),
                    ech: None,
                };
            }
            "reality" => {
                p.security = Security::Reality;
                let r = ss
                    .get("realitySettings")
                    .ok_or("reality without realitySettings")?;
                p.reality = Some(RealityParams {
                    public_key: r
                        .get("publicKey")
                        .and_then(|s| s.as_str())
                        .ok_or("missing publicKey")?
                        .to_string(),
                    short_id: r
                        .get("shortId")
                        .and_then(|s| s.as_str())
                        .unwrap_or("")
                        .to_string(),
                    fingerprint: r
                        .get("fingerprint")
                        .and_then(|s| s.as_str())
                        .map(String::from),
                    spider_x: r.get("spiderX").and_then(|s| s.as_str()).map(String::from),
                });
                p.tls.sni = r
                    .get("serverName")
                    .and_then(|s| s.as_str())
                    .map(String::from);
            }
            "none" | "" => {}
            other => return Err(format!("unsupported security {other}")),
        }
    }
    // Trojan defaults to TLS when no streamSettings present
    if p.protocol == Protocol::Trojan && ob.get("streamSettings").is_none() {
        p.security = Security::Tls;
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn full_config_vless_reality() {
        let cfg = json!({
            "outbounds": [
                {
                    "tag": "proxy",
                    "protocol": "vless",
                    "settings": {"vnext": [{"address": "x.test", "port": 443, "users": [{"id": "uuid-1", "flow": "xtls-rprx-vision", "encryption": "none"}]}]},
                    "streamSettings": {"network": "raw", "security": "reality", "realitySettings": {"publicKey": "pk", "shortId": "ab", "serverName": "www.microsoft.com", "fingerprint": "chrome"}}
                },
                {"tag": "direct", "protocol": "freedom"},
                {"tag": "block", "protocol": "blackhole"}
            ]
        });
        let out = try_import(&cfg).unwrap().unwrap();
        assert_eq!(out.servers.len(), 1);
        assert_eq!(out.servers[0].name, "proxy");
        assert_eq!(out.servers[0].security, Security::Reality);
        assert_eq!(out.servers[0].transport, Transport::Tcp);
    }

    #[test]
    fn array_of_outbounds() {
        let cfg = json!([
            {"protocol": "trojan", "settings": {"servers": [{"address": "t.test", "port": 443, "password": "pw"}]}},
            {"protocol": "shadowsocks", "settings": {"servers": [{"address": "s.test", "port": 8388, "method": "aes-256-gcm", "password": "spw"}]}}
        ]);
        let out = try_import(&cfg).unwrap().unwrap();
        assert_eq!(out.servers.len(), 2);
        assert_eq!(out.servers[0].security, Security::Tls);
    }

    #[test]
    fn ws_settings() {
        let cfg = json!([{
            "protocol": "vmess",
            "settings": {"vnext": [{"address": "v.test", "port": 443, "users": [{"id": "u", "alterId": 0}]}]},
            "streamSettings": {"network": "ws", "security": "tls", "wsSettings": {"path": "/vm", "headers": {"Host": "v.test"}}, "tlsSettings": {"serverName": "v.test"}}
        }]);
        let out = try_import(&cfg).unwrap().unwrap();
        assert_eq!(
            out.servers[0].transport_params.ws_path.as_deref(),
            Some("/vm")
        );
        assert_eq!(out.servers[0].tls.sni.as_deref(), Some("v.test"));
    }

    #[test]
    fn non_proxy_config_returns_none() {
        let cfg = json!({"inbounds": [], "outbounds": [{"protocol": "freedom"}]});
        assert!(try_import(&cfg).unwrap().is_none());
        assert!(try_import(&json!({"foo": 1})).unwrap().is_none());
    }

    #[test]
    fn malformed_outbound_reported() {
        let cfg = json!([{"protocol": "vless", "settings": {}}]);
        let err = try_import(&cfg).unwrap_err();
        assert!(matches!(err, ImportError::NoValidServers { rejected: 1 }));
    }
}
