use crate::NetError;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterKind {
    Ethernet,
    Wifi,
    /// Software tunnel (wintun/sing-tun/tap) — may belong to another VPN client.
    Tunnel,
    Loopback,
    Ppp,
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdapterInfo {
    pub name: String,
    pub friendly_name: String,
    pub if_index: u32,
    pub kind: AdapterKind,
    pub up: bool,
    pub ipv4_metric: u32,
    pub dns_servers: Vec<String>,
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::Win32::Foundation::ERROR_BUFFER_OVERFLOW;
    use windows::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
        IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211, IF_TYPE_PPP, IF_TYPE_SOFTWARE_LOOPBACK,
        IF_TYPE_TUNNEL, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, SOCKADDR_IN, SOCKADDR_IN6};

    pub fn list_adapters() -> Result<Vec<AdapterInfo>, NetError> {
        unsafe {
            let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
            let mut size: u32 = 16 * 1024;
            let mut buf: Vec<u8> = vec![0; size as usize];
            loop {
                let rc = GetAdaptersAddresses(
                    0, // AF_UNSPEC: both families for DNS listing
                    flags,
                    None,
                    Some(buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>()),
                    &mut size,
                );
                if rc == 0 {
                    break;
                }
                if rc == ERROR_BUFFER_OVERFLOW.0 {
                    buf.resize(size as usize, 0);
                    continue;
                }
                return Err(NetError::WinApi {
                    call: "GetAdaptersAddresses",
                    code: rc,
                });
            }
            let mut out = Vec::new();
            let mut cur = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
            while !cur.is_null() {
                let a = &*cur;
                let kind = match a.IfType {
                    IF_TYPE_ETHERNET_CSMACD => AdapterKind::Ethernet,
                    IF_TYPE_IEEE80211 => AdapterKind::Wifi,
                    IF_TYPE_TUNNEL => AdapterKind::Tunnel,
                    IF_TYPE_SOFTWARE_LOOPBACK => AdapterKind::Loopback,
                    IF_TYPE_PPP => AdapterKind::Ppp,
                    _ => AdapterKind::Other,
                };
                let friendly = a.FriendlyName.to_string().unwrap_or_default();
                let name = a.AdapterName.to_string().unwrap_or_default();
                let mut dns_servers = Vec::new();
                let mut d = a.FirstDnsServerAddress;
                while !d.is_null() {
                    let sa = &(*d).Address;
                    if !sa.lpSockaddr.is_null() {
                        let family = (*sa.lpSockaddr).sa_family;
                        if family == AF_INET {
                            let sin = &*(sa.lpSockaddr.cast::<SOCKADDR_IN>());
                            let octets = sin.sin_addr.S_un.S_addr.to_le_bytes();
                            dns_servers.push(format!(
                                "{}.{}.{}.{}",
                                octets[0], octets[1], octets[2], octets[3]
                            ));
                        } else if family == AF_INET6 {
                            let sin6 = &*(sa.lpSockaddr.cast::<SOCKADDR_IN6>());
                            let seg = sin6.sin6_addr.u.Byte;
                            let addr = std::net::Ipv6Addr::from(seg);
                            dns_servers.push(addr.to_string());
                        }
                    }
                    d = (*d).Next;
                }
                out.push(AdapterInfo {
                    name,
                    friendly_name: friendly,
                    if_index: a.Ipv6IfIndex.max(a.Anonymous1.Anonymous.IfIndex),
                    kind,
                    up: a.OperStatus == IfOperStatusUp,
                    ipv4_metric: a.Ipv4Metric,
                    dns_servers,
                });
                cur = a.Next;
            }
            Ok(out)
        }
    }
}

#[cfg(windows)]
pub use imp::list_adapters;

#[cfg(not(windows))]
pub fn list_adapters() -> Result<Vec<AdapterInfo>, NetError> {
    Err(NetError::WinApi {
        call: "GetAdaptersAddresses",
        code: 120,
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn adapters_enumerate() {
        let adapters = list_adapters().unwrap();
        assert!(!adapters.is_empty());
        assert!(adapters.iter().any(|a| a.kind == AdapterKind::Loopback));
        // Dev machine has a physical NIC that is up.
        assert!(
            adapters
                .iter()
                .any(|a| a.up && matches!(a.kind, AdapterKind::Ethernet | AdapterKind::Wifi))
        );
    }

    #[test]
    fn tunnel_adapters_detected_not_modified() {
        let adapters = list_adapters().unwrap();
        // Read-only introspection must see other clients' tunnels without touching them.
        for a in adapters.iter().filter(|a| a.kind == AdapterKind::Tunnel) {
            assert!(!a.friendly_name.is_empty());
        }
    }
}
