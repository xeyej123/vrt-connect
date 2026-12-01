use serde::Deserialize;
use vrt_protocols::*;

use crate::detect::{BodyFormat, ImportError, ImportOutcome};

#[derive(Debug, Deserialize)]
struct ClashFile {
    #[serde(default)]
    proxies: Vec<ClashProxy>,
}

#[derive(Debug, Deserialize)]
struct ClashProxy {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    server: String,
    port: u16,
    country_hint: Option<serde_yaml_ng::Value>,
    country_code: Option<serde_yaml_ng::Value>,
    country: Option<serde_yaml_ng::Value>,
    // vmess / vless / trojan / tuic
    uuid: Option<String>,
    password: Option<String>,
    #[serde(rename = "alterId", default)]
    alter_id: u16,
    cipher: Option<String>,
    // tls
    #[serde(default)]
    tls: bool,
    sni: Option<String>,
    servername: Option<String>,
    #[serde(rename = "skip-cert-verify", default)]
    skip_cert_verify: bool,
    alpn: Option<Vec<String>>,
    #[serde(rename = "client-fingerprint")]
    client_fingerprint: Option<String>,
    // transport
    network: Option<String>,
    #[serde(rename = "ws-opts")]
    ws_opts: Option<WsOpts>,
    #[serde(rename = "grpc-opts")]
    grpc_opts: Option<GrpcOpts>,
    #[serde(rename = "http-opts")]
    http_opts: Option<HttpOpts>,
    #[serde(rename = "h2-opts")]
    h2_opts: Option<H2Opts>,
    // reality
    #[serde(rename = "reality-opts")]
    reality_opts: Option<RealityOpts>,
    flow: Option<String>,
    // hysteria2
    obfs: Option<String>,
    #[serde(rename = "obfs-password")]
    obfs_password: Option<String>,
    up: Option<serde_yaml_ng::Value>,
    down: Option<serde_yaml_ng::Value>,
    // tuic
    #[serde(rename = "congestion-controller")]
    congestion_controller: Option<String>,
    #[serde(rename = "udp-relay-mode")]
    udp_relay_mode: Option<String>,
    // socks5 / http
    username: Option<String>,
    // wireguard
    #[serde(rename = "private-key")]
    private_key: Option<String>,
    #[serde(rename = "public-key")]
    public_key: Option<String>,
    #[serde(rename = "pre-shared-key")]
    pre_shared_key: Option<String>,
    ip: Option<String>,
    ipv6: Option<String>,
    #[serde(rename = "allowed-ips")]
    allowed_ips: Option<Vec<String>>,
    mtu: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct WsOpts {
    path: Option<String>,
    headers: Option<std::collections::HashMap<String, String>>,
}

#[derive(Debug, Deserialize)]
struct GrpcOpts {
    #[serde(rename = "grpc-service-name")]
    service_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct HttpOpts {
    path: Option<Vec<String>>,
    headers: Option<std::collections::HashMap<String, Vec<String>>>,
}

#[derive(Debug, Deserialize)]
struct H2Opts {
    path: Option<String>,
    host: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
struct RealityOpts {
    #[serde(rename = "public-key")]
    public_key: String,
    #[serde(rename = "short-id", default)]
    short_id: ShortId,
}

/// short-id may be string or number in the wild.
#[derive(Debug, Default, Deserialize)]
#[serde(untagged)]
enum ShortId {
    S(String),
    N(u64),
    #[default]
    None,
}

impl ShortId {
    fn as_string(&self) -> String {
        match self {
            ShortId::S(s) => s.clone(),
            ShortId::N(n) => format!("{n:x}"),
            ShortId::None => String::new(),
        }
    }
}

fn mbps(v: &Option<serde_yaml_ng::Value>) -> Option<u32> {
    match v {
        Some(serde_yaml_ng::Value::Number(n)) => n.as_u64().map(|x| x as u32),
        Some(serde_yaml_ng::Value::String(s)) => {
            let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse().ok()
        }
        _ => None,
    }
}

fn convert(p: ClashProxy) -> Result<ServerProfile, String> {
    let kind = p.kind.to_lowercase();
    let sni = p.sni.or(p.servername);
    let fingerprint = p.client_fingerprint;
    let alpn = p.alpn.unwrap_or_default();
    let insecure = p.skip_cert_verify;

    let mut profile = ServerProfile {
        name: p.name.clone(),
        address: p.server.clone(),
        port: p.port,
        protocol: Protocol::Vless,
        params: ProtocolParams::Vless(VlessParams::default()),
        transport: Transport::Tcp,
        transport_params: TransportParams::default(),
        security: if p.tls { Security::Tls } else { Security::None },
        tls: TlsParams {
            sni: sni.clone(),
            alpn: alpn.clone(),
            fingerprint: fingerprint.clone(),
            insecure,
            ech: None,
        },
        reality: None,
        subscription_id: None,
        country_hint: [
            p.country_hint.as_ref(),
            p.country_code.as_ref(),
            p.country.as_ref(),
        ]
        .into_iter()
        .flatten()
        .filter_map(serde_yaml_ng::Value::as_str)
        .find_map(vrt_protocols::country::from_metadata)
        .map(|entry| entry.code.to_owned()),
        favorite: false,
    };

    match kind.as_str() {
        "vless" => {
            let uuid = p.uuid.ok_or("vless: missing uuid")?;
            let flow = match p.flow.as_deref() {
                None | Some("") => None,
                Some("xtls-rprx-vision") => Some(Flow::XtlsRprxVision),
                Some(other) => return Err(format!("vless: unsupported flow {other}")),
            };
            profile.protocol = Protocol::Vless;
            profile.params = ProtocolParams::Vless(VlessParams {
                uuid,
                flow,
                encryption: None,
            });
        }
        "vmess" => {
            let uuid = p.uuid.ok_or("vmess: missing uuid")?;
            profile.protocol = Protocol::Vmess;
            profile.params = ProtocolParams::Vmess(VmessParams {
                uuid,
                alter_id: p.alter_id,
                security: p.cipher.unwrap_or_else(|| "auto".into()),
            });
        }
        "trojan" => {
            let password = p.password.ok_or("trojan: missing password")?;
            profile.protocol = Protocol::Trojan;
            profile.params = ProtocolParams::Trojan(TrojanParams { password });
            profile.security = Security::Tls;
        }
        "ss" | "shadowsocks" => {
            let method = p.cipher.ok_or("ss: missing cipher")?;
            let password = p.password.ok_or("ss: missing password")?;
            profile.protocol = Protocol::Shadowsocks;
            profile.params = ProtocolParams::Shadowsocks(ShadowsocksParams { method, password });
            profile.security = Security::None;
        }
        "hysteria2" | "hy2" => {
            let password = p.password.ok_or("hysteria2: missing password")?;
            profile.protocol = Protocol::Hysteria2;
            profile.params = ProtocolParams::Hysteria2(Hysteria2Params {
                password,
                obfs_type: p.obfs.filter(|o| !o.is_empty()),
                obfs_password: p.obfs_password,
                up_mbps: mbps(&p.up),
                down_mbps: mbps(&p.down),
            });
            profile.transport = Transport::Udp;
            profile.security = Security::Tls;
        }
        "tuic" => {
            // tuic v5: uuid+password; v4: token only (unsupported by current cores)
            let uuid = p
                .uuid
                .ok_or("tuic: missing uuid (v4 token-only is unsupported)")?;
            profile.protocol = Protocol::Tuic;
            profile.params = ProtocolParams::Tuic(TuicParams {
                uuid,
                password: p.password.unwrap_or_default(),
                congestion_control: p.congestion_controller.unwrap_or_else(|| "cubic".into()),
                udp_relay_mode: p.udp_relay_mode.unwrap_or_else(|| "native".into()),
            });
            profile.transport = Transport::Udp;
            profile.security = Security::Tls;
        }
        "socks5" => {
            profile.protocol = Protocol::Socks;
            profile.params = ProtocolParams::Socks(SocksHttpParams {
                username: p.username,
                password: p.password,
            });
            profile.security = if p.tls { Security::Tls } else { Security::None };
        }
        "http" => {
            profile.protocol = Protocol::Http;
            profile.params = ProtocolParams::Http(SocksHttpParams {
                username: p.username,
                password: p.password,
            });
        }
        "wireguard" => {
            let private_key = p.private_key.ok_or("wireguard: missing private-key")?;
            let public_key = p.public_key.ok_or("wireguard: missing public-key")?;
            let mut addresses = Vec::new();
            if let Some(ip) = p.ip {
                addresses.push(if ip.contains('/') {
                    ip
                } else {
                    format!("{ip}/32")
                });
            }
            if let Some(ip6) = p.ipv6 {
                addresses.push(if ip6.contains('/') {
                    ip6
                } else {
                    format!("{ip6}/128")
                });
            }
            profile.protocol = Protocol::Wireguard;
            profile.params = ProtocolParams::Wireguard(WireguardParams {
                private_key,
                addresses,
                peers: vec![WgPeer {
                    server: p.server.clone(),
                    port: p.port,
                    public_key,
                    pre_shared_key: p.pre_shared_key,
                    allowed_ips: p
                        .allowed_ips
                        .unwrap_or_else(|| vec!["0.0.0.0/0".into(), "::/0".into()]),
                }],
                mtu: p.mtu,
            });
            profile.transport = Transport::Udp;
            profile.security = Security::None;
        }
        other => return Err(format!("unsupported clash proxy type: {other}")),
    }

    // REALITY
    if let Some(r) = p.reality_opts {
        profile.security = Security::Reality;
        profile.reality = Some(RealityParams {
            public_key: r.public_key,
            short_id: r.short_id.as_string(),
            fingerprint: fingerprint.clone(),
            spider_x: None,
        });
    }

    // transport mapping
    let net = p.network.as_deref().unwrap_or("tcp");
    profile.transport = match net {
        "tcp" | "raw" => Transport::Tcp,
        "ws" => {
            profile.transport_params.ws_path = p.ws_opts.as_ref().and_then(|w| w.path.clone());
            profile.transport_params.ws_host = p
                .ws_opts
                .as_ref()
                .and_then(|w| w.headers.as_ref())
                .and_then(|h| h.get("Host").or_else(|| h.get("host")).cloned());
            Transport::Ws
        }
        "grpc" => {
            profile.transport_params.grpc_service_name =
                p.grpc_opts.as_ref().and_then(|g| g.service_name.clone());
            Transport::Grpc
        }
        "http" => {
            // Clash "http" network = HTTP/1.1 obfuscation over TCP; map to XHTTP path if present
            profile.transport_params.xhttp_path = p
                .http_opts
                .as_ref()
                .and_then(|h| h.path.as_ref())
                .and_then(|p| p.first().cloned());
            profile.transport_params.xhttp_host = p
                .http_opts
                .as_ref()
                .and_then(|h| h.headers.as_ref())
                .and_then(|h| h.get("Host").or_else(|| h.get("host")))
                .and_then(|v| v.first().cloned());
            Transport::Xhttp
        }
        "h2" => {
            profile.transport_params.xhttp_path = p.h2_opts.as_ref().and_then(|h| h.path.clone());
            profile.transport_params.xhttp_host = p
                .h2_opts
                .as_ref()
                .and_then(|h| h.host.as_ref())
                .and_then(|h| h.first().cloned());
            Transport::Xhttp
        }
        "httpupgrade" => {
            profile.transport_params.httpupgrade_path =
                p.ws_opts.as_ref().and_then(|w| w.path.clone());
            profile.transport_params.httpupgrade_host = p
                .ws_opts
                .as_ref()
                .and_then(|w| w.headers.as_ref())
                .and_then(|h| h.get("Host").or_else(|| h.get("host")).cloned());
            Transport::HttpUpgrade
        }
        other => return Err(format!("unsupported network: {other}")),
    };
    // UDP-native protocols keep Udp transport regardless of "network" field
    if matches!(
        profile.protocol,
        Protocol::Hysteria2 | Protocol::Tuic | Protocol::Wireguard
    ) {
        profile.transport = Transport::Udp;
    }

    Ok(profile)
}

pub fn import_yaml(text: &str) -> Result<ImportOutcome, ImportError> {
    let file: ClashFile =
        serde_yaml_ng::from_str(text).map_err(|e| ImportError::Yaml(e.to_string()))?;
    if file.proxies.is_empty() {
        return Err(ImportError::NoValidServers { rejected: 0 });
    }
    let mut servers = Vec::new();
    let mut rejected = Vec::new();
    for p in file.proxies {
        let name = p.name.clone();
        match convert(p) {
            Ok(s) => servers.push(s),
            Err(e) => rejected.push((name, e)),
        }
    }
    if servers.is_empty() {
        return Err(ImportError::NoValidServers {
            rejected: rejected.len(),
        });
    }
    Ok(ImportOutcome {
        format: BodyFormat::ClashYaml,
        servers,
        rejected,
        profile_title: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"
mixed-port: 7890
proxies:
  - name: "NL VLESS Reality"
    type: vless
    server: nl.example.com
    port: 443
    uuid: b831381d-6324-4d53-ad4f-8cda48b30811
    network: tcp
    tls: true
    flow: xtls-rprx-vision
    servername: www.microsoft.com
    client-fingerprint: chrome
    reality-opts:
      public-key: abcDEF123
      short-id: deadbeef
  - name: "DE VMess WS"
    type: vmess
    server: de.example.com
    port: 443
    uuid: b831381d-6324-4d53-ad4f-8cda48b30811
    alterId: 0
    cipher: auto
    network: ws
    tls: true
    ws-opts:
      path: /vm
      headers:
        Host: de.example.com
  - name: "SS Node"
    type: ss
    server: ss.example.com
    port: 8388
    cipher: aes-256-gcm
    password: sspw
  - name: "HY2 Node"
    type: hysteria2
    server: hy.example.com
    port: 443
    password: hypw
    sni: hy.example.com
    obfs: salamander
    obfs-password: obfspw
    up: "30 Mbps"
    down: 200
  - name: "TUIC Node"
    type: tuic
    server: tu.example.com
    port: 443
    uuid: b831381d-6324-4d53-ad4f-8cda48b30811
    password: tuicpw
    congestion-controller: bbr
    alpn: [h3]
  - name: "WG Node"
    type: wireguard
    server: wg.example.com
    port: 51820
    private-key: privkey==
    public-key: pubkey==
    ip: 172.16.0.2
    ipv6: fd00::2
    mtu: 1280
  - name: "Broken"
    type: snell
    server: x
    port: 1
"#;

    #[test]
    fn clash_full_fixture() {
        let out = import_yaml(FIXTURE).unwrap();
        assert_eq!(out.servers.len(), 6);
        assert_eq!(out.rejected.len(), 1);
        assert_eq!(out.rejected[0].0, "Broken");

        let vless = &out.servers[0];
        assert_eq!(vless.security, Security::Reality);
        assert_eq!(vless.reality.as_ref().unwrap().short_id, "deadbeef");
        assert!(
            matches!(&vless.params, ProtocolParams::Vless(v) if v.flow == Some(Flow::XtlsRprxVision))
        );

        let vmess = &out.servers[1];
        assert_eq!(vmess.transport, Transport::Ws);
        assert_eq!(
            vmess.transport_params.ws_host.as_deref(),
            Some("de.example.com")
        );

        let hy2 = &out.servers[3];
        assert!(
            matches!(&hy2.params, ProtocolParams::Hysteria2(h) if h.up_mbps == Some(30) && h.down_mbps == Some(200))
        );

        let wg = &out.servers[5];
        assert!(
            matches!(&wg.params, ProtocolParams::Wireguard(w) if w.addresses.len() == 2 && w.mtu == Some(1280))
        );
    }

    #[test]
    fn numeric_short_id() {
        let yaml = r#"
proxies:
  - name: n
    type: vless
    server: s
    port: 443
    uuid: u
    tls: true
    reality-opts:
      public-key: k
      short-id: 1234
"#;
        let out = import_yaml(yaml).unwrap();
        assert_eq!(out.servers[0].reality.as_ref().unwrap().short_id, "4d2");
    }

    #[test]
    fn empty_proxies_rejected() {
        assert!(import_yaml("proxies: []").is_err());
        assert!(import_yaml("mixed-port: 7890").is_err());
    }

    #[test]
    fn malformed_yaml_errors() {
        assert!(import_yaml("proxies: [broken").is_err());
    }
}
