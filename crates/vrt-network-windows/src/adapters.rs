use crate::NetError;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnicastAddress {
    pub address: IpAddr,
    /// On-link prefix length reported by Windows for this address.
    pub prefix_len: u8,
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
    #[serde(default)]
    pub unicast: Vec<UnicastAddress>,
    /// Windows `HardwareInterface`: true for NICs, false for virtual switches, VPN tunnels and Bluetooth PAN.
    #[serde(default)]
    pub hardware: bool,
}

/// A physical Ethernet or Wi-Fi adapter that is up. Only these define LAN subnets.
pub fn is_physical_lan(adapter: &AdapterInfo) -> bool {
    adapter.up
        && adapter.hardware
        && matches!(adapter.kind, AdapterKind::Ethernet | AdapterKind::Wifi)
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};
    use windows::Win32::Foundation::ERROR_BUFFER_OVERFLOW;
    use windows::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses, GetIfEntry2,
        IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211, IF_TYPE_PPP, IF_TYPE_SOFTWARE_LOOPBACK,
        IF_TYPE_TUNNEL, IP_ADAPTER_ADDRESSES_LH, MIB_IF_ROW2,
    };
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, SOCKADDR_IN, SOCKADDR_IN6};

    /// Read-only lookup. Failure reads as "not hardware", so an unknown adapter is never a LAN.
    fn hardware_interface(index: u32) -> bool {
        let mut row = MIB_IF_ROW2 {
            InterfaceIndex: index,
            ..Default::default()
        };
        // SAFETY: row is initialized, and the call only writes into it.
        let status = unsafe { GetIfEntry2(&mut row) };
        status.is_ok() && row.InterfaceAndOperStatusFlags._bitfield & 1 != 0
    }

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
                let mut unicast = Vec::new();
                let mut u = a.FirstUnicastAddress;
                while !u.is_null() {
                    let ua = &*u;
                    if !ua.Address.lpSockaddr.is_null() {
                        let family = (*ua.Address.lpSockaddr).sa_family;
                        let address = if family == AF_INET {
                            let sin = &*(ua.Address.lpSockaddr.cast::<SOCKADDR_IN>());
                            Some(IpAddr::V4(Ipv4Addr::from(
                                sin.sin_addr.S_un.S_addr.to_le_bytes(),
                            )))
                        } else if family == AF_INET6 {
                            let sin6 = &*(ua.Address.lpSockaddr.cast::<SOCKADDR_IN6>());
                            Some(IpAddr::V6(Ipv6Addr::from(sin6.sin6_addr.u.Byte)))
                        } else {
                            None
                        };
                        if let Some(address) = address {
                            unicast.push(UnicastAddress {
                                address,
                                prefix_len: ua.OnLinkPrefixLength,
                            });
                        }
                    }
                    u = ua.Next;
                }
                let hardware = hardware_interface(a.Anonymous1.Anonymous.IfIndex);
                out.push(AdapterInfo {
                    name,
                    friendly_name: friendly,
                    if_index: a.Ipv6IfIndex.max(a.Anonymous1.Anonymous.IfIndex),
                    kind,
                    up: a.OperStatus == IfOperStatusUp,
                    ipv4_metric: a.Ipv4Metric,
                    dns_servers,
                    unicast,
                    hardware,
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

#[cfg(test)]
mod filter_tests {
    use super::*;

    fn adapter(kind: AdapterKind, up: bool, hardware: bool) -> AdapterInfo {
        AdapterInfo {
            name: "{guid}".into(),
            friendly_name: "x".into(),
            if_index: 1,
            kind,
            up,
            ipv4_metric: 10,
            dns_servers: Vec::new(),
            unicast: Vec::new(),
            hardware,
        }
    }

    #[test]
    fn only_up_physical_ethernet_and_wifi_define_lans() {
        assert!(is_physical_lan(&adapter(AdapterKind::Ethernet, true, true)));
        assert!(is_physical_lan(&adapter(AdapterKind::Wifi, true, true)));
        // Hyper-V, VirtualBox and WSL switches report as Ethernet but are software.
        assert!(!is_physical_lan(&adapter(
            AdapterKind::Ethernet,
            true,
            false
        )));
        assert!(!is_physical_lan(&adapter(
            AdapterKind::Ethernet,
            false,
            true
        )));
        assert!(!is_physical_lan(&adapter(AdapterKind::Tunnel, true, false)));
        assert!(!is_physical_lan(&adapter(AdapterKind::Other, true, true)));
    }

    #[test]
    fn old_adapter_records_without_the_flag_are_not_lans() {
        let info: AdapterInfo = serde_json::from_str(
            r#"{"name":"{g}","friendly_name":"Ethernet","if_index":3,"kind":"ethernet","up":true,"ipv4_metric":10,"dns_servers":[]}"#,
        )
        .unwrap();
        assert!(!is_physical_lan(&info));
    }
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
    fn hardware_flag_is_clear_for_software_interfaces() {
        let adapters = list_adapters().unwrap();
        for a in adapters
            .iter()
            .filter(|a| matches!(a.kind, AdapterKind::Loopback | AdapterKind::Tunnel))
        {
            assert!(!a.hardware, "{} reported as hardware", a.friendly_name);
        }
        assert!(
            adapters
                .iter()
                .any(|a| is_physical_lan(a) && a.hardware && !a.unicast.is_empty())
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
