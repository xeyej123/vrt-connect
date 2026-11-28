use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    Vless,
    Vmess,
    Trojan,
    Shadowsocks,
    Hysteria2,
    Tuic,
    Socks,
    Http,
    Wireguard,
}

impl Protocol {
    pub fn as_str(&self) -> &'static str {
        match self {
            Protocol::Vless => "VLESS",
            Protocol::Vmess => "VMess",
            Protocol::Trojan => "Trojan",
            Protocol::Shadowsocks => "Shadowsocks",
            Protocol::Hysteria2 => "Hysteria2",
            Protocol::Tuic => "TUIC",
            Protocol::Socks => "SOCKS5",
            Protocol::Http => "HTTP",
            Protocol::Wireguard => "WireGuard",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    #[default]
    Tcp,
    Ws,
    Grpc,
    Xhttp,
    HttpUpgrade,
    Quic,
    /// Raw UDP-based protocols (Hysteria2/TUIC) carry their own transport.
    Udp,
}

impl Transport {
    pub fn as_str(&self) -> &'static str {
        match self {
            Transport::Tcp => "TCP",
            Transport::Ws => "WS",
            Transport::Grpc => "gRPC",
            Transport::Xhttp => "XHTTP",
            Transport::HttpUpgrade => "HTTPUpgrade",
            Transport::Quic => "QUIC",
            Transport::Udp => "UDP",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    #[default]
    None,
    Tls,
    Reality,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TransportParams {
    pub ws_path: Option<String>,
    pub ws_host: Option<String>,
    pub grpc_service_name: Option<String>,
    pub xhttp_path: Option<String>,
    pub xhttp_host: Option<String>,
    pub httpupgrade_path: Option<String>,
    pub httpupgrade_host: Option<String>,
    /// TCP header obfuscation ("http") — legacy VMess/VLESS.
    pub tcp_header_type: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TlsParams {
    pub sni: Option<String>,
    pub alpn: Vec<String>,
    pub fingerprint: Option<String>,
    pub insecure: bool,
    /// ECH config, if provided by subscription.
    pub ech: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RealityParams {
    pub public_key: String,
    pub short_id: String,
    pub fingerprint: Option<String>,
    pub spider_x: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Flow {
    XtlsRprxVision,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VlessParams {
    pub uuid: String,
    pub flow: Option<Flow>,
    pub encryption: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VmessParams {
    pub uuid: String,
    pub alter_id: u16,
    pub security: String,
}

impl Default for VmessParams {
    fn default() -> Self {
        Self {
            uuid: String::new(),
            alter_id: 0,
            security: "auto".into(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrojanParams {
    pub password: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShadowsocksParams {
    pub method: String,
    pub password: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hysteria2Params {
    pub password: String,
    pub obfs_type: Option<String>,
    pub obfs_password: Option<String>,
    pub up_mbps: Option<u32>,
    pub down_mbps: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TuicParams {
    pub uuid: String,
    pub password: String,
    pub congestion_control: String,
    pub udp_relay_mode: String,
}

impl Default for TuicParams {
    fn default() -> Self {
        Self {
            uuid: String::new(),
            password: String::new(),
            congestion_control: "cubic".into(),
            udp_relay_mode: "native".into(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SocksHttpParams {
    pub username: Option<String>,
    pub password: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WgPeer {
    pub server: String,
    pub port: u16,
    pub public_key: String,
    pub pre_shared_key: Option<String>,
    pub allowed_ips: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WireguardParams {
    pub private_key: String,
    pub addresses: Vec<String>,
    pub peers: Vec<WgPeer>,
    pub mtu: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ProtocolParams {
    Vless(VlessParams),
    Vmess(VmessParams),
    Trojan(TrojanParams),
    Shadowsocks(ShadowsocksParams),
    Hysteria2(Hysteria2Params),
    Tuic(TuicParams),
    Socks(SocksHttpParams),
    Http(SocksHttpParams),
    Wireguard(WireguardParams),
}

/// Core-independent server profile. Subscription content is untrusted;
/// everything here is validated data, never executable paths or commands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerProfile {
    pub name: String,
    pub address: String,
    pub port: u16,
    pub protocol: Protocol,
    pub params: ProtocolParams,
    #[serde(default)]
    pub transport: Transport,
    #[serde(default)]
    pub transport_params: TransportParams,
    #[serde(default)]
    pub security: Security,
    #[serde(default)]
    pub tls: TlsParams,
    #[serde(default)]
    pub reality: Option<RealityParams>,
    /// Source subscription id, set by the import engine.
    #[serde(default)]
    pub subscription_id: Option<String>,
    #[serde(default)]
    pub country_hint: Option<String>,
    #[serde(default)]
    pub favorite: bool,
}

impl ServerProfile {
    /// Stable identity for dedup: protocol + endpoint + credential fingerprint.
    /// Never includes display name (providers rename servers freely).
    pub fn dedup_key(&self) -> String {
        let cred = match &self.params {
            ProtocolParams::Vless(p) => p.uuid.clone(),
            ProtocolParams::Vmess(p) => p.uuid.clone(),
            ProtocolParams::Trojan(p) => p.password.clone(),
            ProtocolParams::Shadowsocks(p) => format!("{}:{}", p.method, p.password),
            ProtocolParams::Hysteria2(p) => p.password.clone(),
            ProtocolParams::Tuic(p) => p.uuid.clone(),
            ProtocolParams::Socks(p) | ProtocolParams::Http(p) => {
                p.username.clone().unwrap_or_default()
            }
            ProtocolParams::Wireguard(p) => p.private_key.clone(),
        };
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(self.protocol.as_str());
        h.update(b"|");
        h.update(self.address.to_lowercase());
        h.update(b"|");
        h.update(self.port.to_string());
        h.update(b"|");
        h.update(cred);
        h.update(b"|");
        h.update(format!("{:?}", self.transport));
        h.update(format!("{:?}", self.security));
        hex::encode(&h.finalize()[..16])
    }
}

/// Redacted view safe for logs and default JSON output.
#[derive(Debug, Clone, Serialize)]
pub struct RedactedProfile<'a> {
    pub name: &'a str,
    pub address: &'a str,
    pub port: u16,
    pub protocol: &'static str,
    pub transport: &'static str,
    pub security: Security,
    pub subscription_id: &'a Option<String>,
}

impl ServerProfile {
    pub fn redacted(&self) -> RedactedProfile<'_> {
        RedactedProfile {
            name: &self.name,
            address: &self.address,
            port: self.port,
            protocol: self.protocol.as_str(),
            transport: self.transport.as_str(),
            security: self.security,
            subscription_id: &self.subscription_id,
        }
    }
}
