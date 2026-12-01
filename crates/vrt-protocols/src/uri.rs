use std::collections::HashMap;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};

use crate::model::*;

#[derive(Debug, thiserror::Error)]
pub enum UriError {
    #[error("unsupported scheme: {0}")]
    UnsupportedScheme(String),
    #[error("malformed uri: {0}")]
    Malformed(String),
    #[error("missing field: {0}")]
    MissingField(&'static str),
    #[error("invalid port: {0}")]
    InvalidPort(String),
    #[error("invalid base64 payload")]
    InvalidBase64,
    #[error("invalid vmess json: {0}")]
    InvalidVmessJson(String),
    #[error("unsupported parameter: {0}")]
    UnsupportedParam(String),
}

fn b64_decode_flexible(s: &str) -> Result<Vec<u8>, UriError> {
    let s = s.trim();
    for engine in [&URL_SAFE, &URL_SAFE_NO_PAD, &STANDARD, &STANDARD_NO_PAD] {
        if let Ok(v) = engine.decode(s) {
            return Ok(v);
        }
    }
    Err(UriError::InvalidBase64)
}

fn pct(s: &str) -> String {
    percent_encoding::percent_decode_str(s)
        .decode_utf8_lossy()
        .into_owned()
}

/// Parse query string preserving repeated keys (last wins) and percent-decoding.
fn query_pairs(q: &str) -> HashMap<String, String> {
    q.split('&')
        .filter(|p| !p.is_empty())
        .filter_map(|p| {
            let (k, v) = p.split_once('=')?;
            Some((pct(k).to_lowercase(), pct(v)))
        })
        .collect()
}

fn parse_port(s: &str) -> Result<u16, UriError> {
    s.parse::<u16>()
        .map_err(|_| UriError::InvalidPort(s.to_string()))
        .and_then(|p| {
            if p == 0 {
                Err(UriError::InvalidPort(s.to_string()))
            } else {
                Ok(p)
            }
        })
}

/// Split "host:port" handling [ipv6]:port.
fn split_host_port(s: &str) -> Result<(String, u16), UriError> {
    if let Some(rest) = s.strip_prefix('[') {
        let (host, tail) = rest
            .split_once(']')
            .ok_or_else(|| UriError::Malformed("unclosed ipv6 bracket".into()))?;
        let port = tail
            .strip_prefix(':')
            .ok_or(UriError::MissingField("port"))?;
        Ok((host.to_string(), parse_port(port)?))
    } else {
        let (host, port) = s.rsplit_once(':').ok_or(UriError::MissingField("port"))?;
        if host.is_empty() {
            return Err(UriError::MissingField("address"));
        }
        Ok((host.to_string(), parse_port(port)?))
    }
}

fn name_from_fragment(frag: &str, fallback: &str) -> String {
    let n = pct(frag);
    if n.trim().is_empty() {
        fallback.to_string()
    } else {
        n.trim().to_string()
    }
}

fn apply_transport_security(
    profile: &mut ServerProfile,
    q: &HashMap<String, String>,
) -> Result<(), UriError> {
    // security
    match q.get("security").map(|s| s.as_str()).unwrap_or("none") {
        "none" | "" => profile.security = Security::None,
        "tls" => profile.security = Security::Tls,
        "reality" => {
            profile.security = Security::Reality;
            let pbk = q
                .get("pbk")
                .filter(|s| !s.is_empty())
                .ok_or(UriError::MissingField("pbk"))?;
            profile.reality = Some(RealityParams {
                public_key: pbk.clone(),
                short_id: q.get("sid").cloned().unwrap_or_default(),
                fingerprint: q.get("fp").cloned(),
                spider_x: q.get("spx").cloned(),
            });
        }
        other => return Err(UriError::UnsupportedParam(format!("security={other}"))),
    }
    if profile.security != Security::None {
        profile.tls = TlsParams {
            sni: q.get("sni").or_else(|| q.get("peer")).cloned(),
            alpn: q
                .get("alpn")
                .map(|a| {
                    a.split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default(),
            fingerprint: q.get("fp").cloned(),
            insecure: matches!(
                q.get("allowinsecure")
                    .or_else(|| q.get("insecure"))
                    .map(|s| s.as_str()),
                Some("1") | Some("true")
            ),
            ech: q.get("ech").cloned(),
        };
    }
    // transport
    let net = q
        .get("type")
        .or_else(|| q.get("net"))
        .map(|s| s.as_str())
        .unwrap_or("tcp");
    profile.transport = match net {
        "tcp" | "raw" => Transport::Tcp,
        "ws" | "websocket" => Transport::Ws,
        "grpc" => Transport::Grpc,
        "xhttp" | "splithttp" => Transport::Xhttp,
        "httpupgrade" => Transport::HttpUpgrade,
        "quic" => Transport::Quic,
        "kcp" | "mkcp" | "h2" | "http" => {
            return Err(UriError::UnsupportedParam(format!("transport={net}")));
        }
        other => return Err(UriError::UnsupportedParam(format!("transport={other}"))),
    };
    let host = q.get("host").cloned();
    let path = q.get("path").cloned();
    profile.transport_params = TransportParams {
        ws_path: if profile.transport == Transport::Ws {
            path.clone()
        } else {
            None
        },
        ws_host: if profile.transport == Transport::Ws {
            host.clone()
        } else {
            None
        },
        grpc_service_name: if profile.transport == Transport::Grpc {
            q.get("servicename").or_else(|| q.get("path")).cloned()
        } else {
            None
        },
        xhttp_path: if profile.transport == Transport::Xhttp {
            path.clone()
        } else {
            None
        },
        xhttp_host: if profile.transport == Transport::Xhttp {
            host.clone()
        } else {
            None
        },
        httpupgrade_path: if profile.transport == Transport::HttpUpgrade {
            path.clone()
        } else {
            None
        },
        httpupgrade_host: if profile.transport == Transport::HttpUpgrade {
            host
        } else {
            None
        },
        tcp_header_type: q.get("headertype").filter(|t| *t == "http").cloned(),
    };
    Ok(())
}

pub fn parse_uri(uri: &str) -> Result<ServerProfile, UriError> {
    let uri = uri.trim();
    let (scheme, rest) = uri
        .split_once("://")
        .ok_or_else(|| UriError::Malformed("no scheme".into()))?;
    match scheme.to_lowercase().as_str() {
        "vless" => parse_vless(rest),
        "vmess" => parse_vmess(rest),
        "trojan" => parse_trojan(rest),
        "ss" => parse_ss(rest),
        "hysteria2" | "hy2" => parse_hysteria2(rest),
        "tuic" => parse_tuic(rest),
        "socks" | "socks5" => parse_socks_http(rest, Protocol::Socks),
        "http" => parse_socks_http(rest, Protocol::Http),
        other => Err(UriError::UnsupportedScheme(other.into())),
    }
}

fn split_body_query_frag(rest: &str) -> (&str, HashMap<String, String>, &str) {
    let (body, frag) = rest.split_once('#').unwrap_or((rest, ""));
    let (authority, query) = body.split_once('?').unwrap_or((body, ""));
    (authority, query_pairs(query), frag)
}

fn parse_vless(rest: &str) -> Result<ServerProfile, UriError> {
    let (authority, q, frag) = split_body_query_frag(rest);
    let (uuid, hostport) = authority
        .rsplit_once('@')
        .ok_or(UriError::MissingField("uuid"))?;
    if uuid.is_empty() {
        return Err(UriError::MissingField("uuid"));
    }
    let (address, port) = split_host_port(hostport)?;
    let flow = match q.get("flow").map(|s| s.as_str()) {
        None | Some("") => None,
        Some("xtls-rprx-vision") => Some(Flow::XtlsRprxVision),
        Some(other) => return Err(UriError::UnsupportedParam(format!("flow={other}"))),
    };
    let mut p = ServerProfile {
        name: name_from_fragment(frag, &address),
        address,
        port,
        protocol: Protocol::Vless,
        params: ProtocolParams::Vless(VlessParams {
            uuid: pct(uuid),
            flow,
            encryption: q.get("encryption").cloned(),
        }),
        transport: Transport::Tcp,
        transport_params: TransportParams::default(),
        security: Security::None,
        tls: TlsParams::default(),
        reality: None,
        subscription_id: None,
        country_hint: None,
        favorite: false,
    };
    apply_transport_security(&mut p, &q)?;
    Ok(p)
}

fn parse_trojan(rest: &str) -> Result<ServerProfile, UriError> {
    let (authority, q, frag) = split_body_query_frag(rest);
    let (password, hostport) = authority
        .rsplit_once('@')
        .ok_or(UriError::MissingField("password"))?;
    let (address, port) = split_host_port(hostport)?;
    let mut p = ServerProfile {
        name: name_from_fragment(frag, &address),
        address,
        port,
        protocol: Protocol::Trojan,
        params: ProtocolParams::Trojan(TrojanParams {
            password: pct(password),
        }),
        transport: Transport::Tcp,
        transport_params: TransportParams::default(),
        security: Security::Tls,
        tls: TlsParams::default(),
        reality: None,
        subscription_id: None,
        country_hint: None,
        favorite: false,
    };
    apply_transport_security(&mut p, &q)?;
    // Trojan is TLS by definition unless explicitly overridden to none (invalid but explicit).
    if !q.contains_key("security") {
        p.security = Security::Tls;
        p.tls.sni = q.get("sni").or_else(|| q.get("peer")).cloned();
        p.tls.insecure = matches!(
            q.get("allowinsecure").map(|s| s.as_str()),
            Some("1") | Some("true")
        );
    }
    Ok(p)
}

fn parse_vmess(rest: &str) -> Result<ServerProfile, UriError> {
    // vmess://base64(json) — the mainstream format (v2rayN).
    let body = rest.split('#').next().unwrap_or(rest);
    let bytes = b64_decode_flexible(body)?;
    let text = String::from_utf8(bytes).map_err(|_| UriError::InvalidBase64)?;
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| UriError::InvalidVmessJson(e.to_string()))?;
    let get = |k: &str| -> Option<String> {
        match &v[k] {
            serde_json::Value::String(s) => Some(s.clone()),
            serde_json::Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    };
    let address = get("add").ok_or(UriError::MissingField("add"))?;
    let port = get("port")
        .ok_or(UriError::MissingField("port"))
        .and_then(|p| parse_port(&p))?;
    let uuid = get("id").ok_or(UriError::MissingField("id"))?;
    let alter_id = get("aid").and_then(|a| a.parse().ok()).unwrap_or(0);
    let security_cipher = get("scy").unwrap_or_else(|| "auto".into());
    let mut q: HashMap<String, String> = HashMap::new();
    if let Some(net) = get("net") {
        q.insert("type".into(), net);
    }
    if let Some(tls) = get("tls") {
        q.insert(
            "security".into(),
            if tls == "tls" {
                "tls".into()
            } else {
                "none".into()
            },
        );
    }
    for (src, dst) in [
        ("host", "host"),
        ("path", "path"),
        ("sni", "sni"),
        ("alpn", "alpn"),
        ("fp", "fp"),
        ("type", "headertype"),
    ] {
        if let Some(val) = get(src)
            && !val.is_empty()
        {
            // "type" at top level is header type only when net==tcp
            if src == "type" {
                if q.get("type").map(|s| s.as_str()) == Some("tcp") {
                    q.insert("headertype".into(), val);
                }
            } else {
                q.insert(dst.into(), val);
            }
        }
    }
    let name = get("ps").unwrap_or_else(|| address.clone());
    let mut p = ServerProfile {
        name,
        address,
        port,
        protocol: Protocol::Vmess,
        params: ProtocolParams::Vmess(VmessParams {
            uuid,
            alter_id,
            security: security_cipher,
        }),
        transport: Transport::Tcp,
        transport_params: TransportParams::default(),
        security: Security::None,
        tls: TlsParams::default(),
        reality: None,
        subscription_id: None,
        country_hint: None,
        favorite: false,
    };
    apply_transport_security(&mut p, &q)?;
    Ok(p)
}

fn parse_ss(rest: &str) -> Result<ServerProfile, UriError> {
    let (body, frag) = rest.split_once('#').unwrap_or((rest, ""));
    let (authority, _query) = body.split_once('?').unwrap_or((body, ""));
    // Two forms:
    //  ss://base64(method:password)@host:port
    //  ss://base64(method:password@host:port)          (legacy, fully encoded)
    let (method, password, address, port) =
        if let Some((userinfo, hostport)) = authority.rsplit_once('@') {
            let decoded = if userinfo.contains(':') && !userinfo.contains('%') {
                // plain method:password (SIP002 allows percent-encoded userinfo)
                pct(userinfo)
            } else {
                let bytes = b64_decode_flexible(userinfo)?;
                String::from_utf8(bytes).map_err(|_| UriError::InvalidBase64)?
            };
            let (m, pw) = decoded
                .split_once(':')
                .ok_or(UriError::MissingField("method:password"))?;
            let (a, p) = split_host_port(hostport)?;
            (m.to_string(), pw.to_string(), a, p)
        } else {
            let bytes = b64_decode_flexible(authority)?;
            let decoded = String::from_utf8(bytes).map_err(|_| UriError::InvalidBase64)?;
            let (userinfo, hostport) = decoded
                .rsplit_once('@')
                .ok_or(UriError::Malformed("ss legacy form".into()))?;
            let (m, pw) = userinfo
                .split_once(':')
                .ok_or(UriError::MissingField("method:password"))?;
            let (a, p) = split_host_port(hostport)?;
            (m.to_string(), pw.to_string(), a, p)
        };
    Ok(ServerProfile {
        name: name_from_fragment(frag, &address),
        address,
        port,
        protocol: Protocol::Shadowsocks,
        params: ProtocolParams::Shadowsocks(ShadowsocksParams { method, password }),
        transport: Transport::Tcp,
        transport_params: TransportParams::default(),
        security: Security::None,
        tls: TlsParams::default(),
        reality: None,
        subscription_id: None,
        country_hint: None,
        favorite: false,
    })
}

fn parse_hysteria2(rest: &str) -> Result<ServerProfile, UriError> {
    let (authority, q, frag) = split_body_query_frag(rest);
    let (auth, hostport) = authority
        .rsplit_once('@')
        .ok_or(UriError::MissingField("password"))?;
    // auth may be "password" or "user:pass" — hy2 uses the whole string as password
    let (address, port) = split_host_port(hostport)?;
    let obfs_type = q
        .get("obfs")
        .filter(|s| !s.is_empty() && s.as_str() != "none")
        .cloned();
    if let Some(o) = &obfs_type
        && o != "salamander"
    {
        return Err(UriError::UnsupportedParam(format!("obfs={o}")));
    }
    Ok(ServerProfile {
        name: name_from_fragment(frag, &address),
        address,
        port,
        protocol: Protocol::Hysteria2,
        params: ProtocolParams::Hysteria2(Hysteria2Params {
            password: pct(auth),
            obfs_type,
            obfs_password: q.get("obfs-password").cloned(),
            up_mbps: q.get("upmbps").and_then(|v| v.parse().ok()),
            down_mbps: q.get("downmbps").and_then(|v| v.parse().ok()),
        }),
        transport: Transport::Udp,
        transport_params: TransportParams::default(),
        security: Security::Tls,
        tls: TlsParams {
            sni: q.get("sni").cloned(),
            alpn: q
                .get("alpn")
                .map(|a| a.split(',').map(String::from).collect())
                .unwrap_or_default(),
            fingerprint: None,
            insecure: matches!(
                q.get("insecure").map(|s| s.as_str()),
                Some("1") | Some("true")
            ),
            ech: None,
        },
        reality: None,
        subscription_id: None,
        country_hint: None,
        favorite: false,
    })
}

fn parse_tuic(rest: &str) -> Result<ServerProfile, UriError> {
    let (authority, q, frag) = split_body_query_frag(rest);
    let (userinfo, hostport) = authority
        .rsplit_once('@')
        .ok_or(UriError::MissingField("uuid:password"))?;
    let (uuid, password) = userinfo
        .split_once(':')
        .ok_or(UriError::MissingField("uuid:password"))?;
    let (address, port) = split_host_port(hostport)?;
    Ok(ServerProfile {
        name: name_from_fragment(frag, &address),
        address,
        port,
        protocol: Protocol::Tuic,
        params: ProtocolParams::Tuic(TuicParams {
            uuid: pct(uuid),
            password: pct(password),
            congestion_control: q
                .get("congestion_control")
                .cloned()
                .unwrap_or_else(|| "cubic".into()),
            udp_relay_mode: q
                .get("udp_relay_mode")
                .cloned()
                .unwrap_or_else(|| "native".into()),
        }),
        transport: Transport::Udp,
        transport_params: TransportParams::default(),
        security: Security::Tls,
        tls: TlsParams {
            sni: q.get("sni").cloned(),
            alpn: q
                .get("alpn")
                .map(|a| a.split(',').map(String::from).collect())
                .unwrap_or_default(),
            fingerprint: None,
            insecure: matches!(
                q.get("allow_insecure")
                    .or_else(|| q.get("insecure"))
                    .map(|s| s.as_str()),
                Some("1") | Some("true")
            ),
            ech: None,
        },
        reality: None,
        subscription_id: None,
        country_hint: None,
        favorite: false,
    })
}

fn parse_socks_http(rest: &str, proto: Protocol) -> Result<ServerProfile, UriError> {
    let (body, frag) = rest.split_once('#').unwrap_or((rest, ""));
    let authority = body.split('?').next().unwrap_or(body).trim_end_matches('/');
    let (creds, hostport) = match authority.rsplit_once('@') {
        Some((u, h)) => (Some(u), h),
        None => (None, authority),
    };
    let (username, password) = match creds {
        Some(c) => {
            // may be base64(user:pass) or plain user:pass
            let decoded = if c.contains(':') {
                pct(c)
            } else {
                b64_decode_flexible(c)
                    .ok()
                    .and_then(|b| String::from_utf8(b).ok())
                    .unwrap_or_else(|| pct(c))
            };
            match decoded.split_once(':') {
                Some((u, p)) => (Some(u.to_string()), Some(p.to_string())),
                None => (Some(decoded), None),
            }
        }
        None => (None, None),
    };
    let (address, port) = split_host_port(hostport)?;
    let params = SocksHttpParams { username, password };
    Ok(ServerProfile {
        name: name_from_fragment(frag, &address),
        address,
        port,
        protocol: proto,
        params: match proto {
            Protocol::Socks => ProtocolParams::Socks(params),
            _ => ProtocolParams::Http(params),
        },
        transport: Transport::Tcp,
        transport_params: TransportParams::default(),
        security: Security::None,
        tls: TlsParams::default(),
        reality: None,
        subscription_id: None,
        country_hint: None,
        favorite: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: &str = "b831381d-6324-4d53-ad4f-8cda48b30811";

    #[test]
    fn vless_reality_vision() {
        let uri = format!(
            "vless://{UUID}@example.com:443?type=tcp&security=reality&pbk=abc123&sid=deadbeef&sni=www.microsoft.com&fp=chrome&flow=xtls-rprx-vision#NL%20Reality"
        );
        let p = parse_uri(&uri).unwrap();
        assert_eq!(p.protocol, Protocol::Vless);
        assert_eq!(p.address, "example.com");
        assert_eq!(p.port, 443);
        assert_eq!(p.name, "NL Reality");
        assert_eq!(p.security, Security::Reality);
        assert_eq!(p.reality.as_ref().unwrap().public_key, "abc123");
        assert_eq!(p.reality.as_ref().unwrap().short_id, "deadbeef");
        assert!(
            matches!(&p.params, ProtocolParams::Vless(v) if v.flow == Some(Flow::XtlsRprxVision))
        );
    }

    #[test]
    fn vless_ws_tls() {
        let uri = format!(
            "vless://{UUID}@cdn.example.org:8443?type=ws&security=tls&path=%2Fws&host=cdn.example.org&sni=cdn.example.org#WS"
        );
        let p = parse_uri(&uri).unwrap();
        assert_eq!(p.transport, Transport::Ws);
        assert_eq!(p.transport_params.ws_path.as_deref(), Some("/ws"));
        assert_eq!(p.security, Security::Tls);
        assert_eq!(p.tls.sni.as_deref(), Some("cdn.example.org"));
    }

    #[test]
    fn vless_grpc() {
        let uri = format!(
            "vless://{UUID}@g.example.org:443?type=grpc&security=tls&serviceName=mygrpc&mode=gun#GRPC"
        );
        let p = parse_uri(&uri).unwrap();
        assert_eq!(p.transport, Transport::Grpc);
        assert_eq!(
            p.transport_params.grpc_service_name.as_deref(),
            Some("mygrpc")
        );
    }

    #[test]
    fn vless_ipv6() {
        let uri = format!("vless://{UUID}@[2001:db8::1]:443?security=tls&sni=x.test#v6");
        let p = parse_uri(&uri).unwrap();
        assert_eq!(p.address, "2001:db8::1");
        assert_eq!(p.port, 443);
    }

    #[test]
    fn vmess_base64_json() {
        let json = r#"{"v":"2","ps":"DE VMess","add":"de.example.net","port":"443","id":"b831381d-6324-4d53-ad4f-8cda48b30811","aid":"0","scy":"auto","net":"ws","type":"none","host":"de.example.net","path":"/vm","tls":"tls","sni":"de.example.net"}"#;
        let enc = STANDARD.encode(json);
        let p = parse_uri(&format!("vmess://{enc}")).unwrap();
        assert_eq!(p.protocol, Protocol::Vmess);
        assert_eq!(p.name, "DE VMess");
        assert_eq!(p.transport, Transport::Ws);
        assert_eq!(p.security, Security::Tls);
        assert_eq!(p.transport_params.ws_path.as_deref(), Some("/vm"));
    }

    #[test]
    fn trojan_basic() {
        let p =
            parse_uri("trojan://secret%40pass@tr.example.com:443?sni=tr.example.com#TR").unwrap();
        assert_eq!(p.protocol, Protocol::Trojan);
        assert!(matches!(&p.params, ProtocolParams::Trojan(t) if t.password == "secret@pass"));
        assert_eq!(p.security, Security::Tls);
        assert_eq!(p.tls.sni.as_deref(), Some("tr.example.com"));
    }

    #[test]
    fn ss_sip002() {
        let userinfo = STANDARD.encode("aes-256-gcm:somepass");
        let p = parse_uri(&format!("ss://{userinfo}@ss.example.com:8388#SS")).unwrap();
        assert!(
            matches!(&p.params, ProtocolParams::Shadowsocks(s) if s.method == "aes-256-gcm" && s.password == "somepass")
        );
        assert_eq!(p.port, 8388);
    }

    #[test]
    fn ss_legacy_full_base64() {
        let full = STANDARD.encode("chacha20-ietf-poly1305:pw123@1.2.3.4:8389");
        let p = parse_uri(&format!("ss://{full}#Legacy")).unwrap();
        assert_eq!(p.address, "1.2.3.4");
        assert_eq!(p.port, 8389);
        assert!(matches!(&p.params, ProtocolParams::Shadowsocks(s) if s.password == "pw123"));
    }

    #[test]
    fn ss_plain_userinfo() {
        let p = parse_uri("ss://aes-128-gcm:plainpw@5.6.7.8:1234#Plain").unwrap();
        assert!(matches!(&p.params, ProtocolParams::Shadowsocks(s) if s.password == "plainpw"));
    }

    #[test]
    fn hysteria2_with_obfs() {
        let p = parse_uri(
            "hysteria2://mypw@hy.example.com:443?sni=hy.example.com&obfs=salamander&obfs-password=obfspw&insecure=0#HY2",
        ).unwrap();
        assert_eq!(p.protocol, Protocol::Hysteria2);
        assert!(
            matches!(&p.params, ProtocolParams::Hysteria2(h) if h.obfs_type.as_deref() == Some("salamander") && h.obfs_password.as_deref() == Some("obfspw"))
        );
        assert!(!p.tls.insecure);
    }

    #[test]
    fn hy2_alias() {
        let p = parse_uri("hy2://pw@h.test:8443#A").unwrap();
        assert_eq!(p.protocol, Protocol::Hysteria2);
    }

    #[test]
    fn tuic_v5() {
        let p = parse_uri(&format!(
            "tuic://{UUID}:pass123@tu.example.com:443?congestion_control=bbr&udp_relay_mode=native&sni=tu.example.com&alpn=h3#TUIC"
        )).unwrap();
        assert_eq!(p.protocol, Protocol::Tuic);
        assert!(
            matches!(&p.params, ProtocolParams::Tuic(t) if t.congestion_control == "bbr" && t.password == "pass123")
        );
        assert_eq!(p.tls.alpn, vec!["h3"]);
    }

    #[test]
    fn socks_with_auth() {
        let p = parse_uri("socks://user:pw@127.0.0.1:1080#Local").unwrap();
        assert!(
            matches!(&p.params, ProtocolParams::Socks(s) if s.username.as_deref() == Some("user"))
        );
    }

    #[test]
    fn http_proxy() {
        let p = parse_uri("http://1.2.3.4:8080#HTTP").unwrap();
        assert_eq!(p.protocol, Protocol::Http);
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse_uri("not a uri").is_err());
        assert!(parse_uri("ftp://x:21").is_err());
        assert!(parse_uri("vless://no-at-sign:443").is_err());
        assert!(parse_uri(&format!("vless://{UUID}@host:0")).is_err());
        assert!(parse_uri(&format!("vless://{UUID}@host:99999")).is_err());
        assert!(parse_uri("vmess://!!!notbase64!!!").is_err());
        assert!(parse_uri(&format!("vless://{UUID}@h:443?type=kcp")).is_err());
        assert!(parse_uri(&format!("vless://{UUID}@h:443?security=reality")).is_err()); // missing pbk
    }

    #[test]
    fn dedup_ignores_name() {
        let a = parse_uri(&format!("vless://{UUID}@x.test:443?security=tls#NameA")).unwrap();
        let b = parse_uri(&format!("vless://{UUID}@x.test:443?security=tls#NameB")).unwrap();
        assert_eq!(a.dedup_key(), b.dedup_key());
        let c = parse_uri(&format!("vless://{UUID}@x.test:444?security=tls#NameA")).unwrap();
        assert_ne!(a.dedup_key(), c.dedup_key());
    }
}
