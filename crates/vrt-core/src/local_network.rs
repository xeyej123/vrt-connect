//! Connected local subnets for Bypass Local Network. Platform-independent
//! derivation; the Windows adapter read is confined to `detect`.

use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};

/// Link-local, loopback, multicast and broadcast ranges that never leave the host or segment.
/// `ff05::/16` is site-local scope, which carries IPv6 SSDP and WS-Discovery.
pub const FIXED_IPV4: [&str; 5] = [
    "127.0.0.0/8",
    "169.254.0.0/16",
    "224.0.0.0/24",
    "239.255.255.250/32",
    "255.255.255.255/32",
];
pub const FIXED_IPV6: [&str; 4] = ["::1/128", "fe80::/10", "ff02::/16", "ff05::/16"];

/// One unicast address on an active physical interface, with that adapter's DNS servers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalAddress {
    pub interface: String,
    pub wireless: bool,
    pub address: IpAddr,
    pub prefix_len: u8,
    pub dns_servers: Vec<IpAddr>,
}

/// A connected subnet of an active Ethernet or Wi-Fi interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalNetwork {
    pub interface: String,
    pub wireless: bool,
    /// Host address on the interface, used for display only.
    pub address: IpAddr,
    pub network: IpAddr,
    pub prefix_len: u8,
    /// DNS servers of this interface that lie inside `network`: the LAN resolver.
    pub resolvers: Vec<IpAddr>,
}

impl LocalNetwork {
    pub fn cidr(&self) -> String {
        format!("{}/{}", self.network, self.prefix_len)
    }

    fn key(&self) -> (&str, IpAddr, u8) {
        (&self.interface, self.network, self.prefix_len)
    }
}

/// Turn adapter addresses into deduplicated connected subnets, sorted by interface and network.
/// Loopback, link-local, multicast and unspecified addresses never define a subnet.
pub fn derive(addresses: &[LocalAddress]) -> Vec<LocalNetwork> {
    let mut out: Vec<LocalNetwork> = Vec::new();
    for item in addresses {
        if item.interface.is_empty() || !usable(item.address, item.prefix_len) {
            continue;
        }
        let network = masked(item.address, item.prefix_len);
        let resolvers: Vec<IpAddr> = item
            .dns_servers
            .iter()
            .copied()
            // A resolver is on-subnet only within its own address family.
            .filter(|dns| {
                dns.is_ipv4() == item.address.is_ipv4()
                    && usable_resolver(*dns)
                    && masked(*dns, item.prefix_len) == network
            })
            .collect();
        match out.iter_mut().find(|known| {
            known.interface == item.interface
                && known.network == network
                && known.prefix_len == item.prefix_len
        }) {
            Some(known) => {
                known.resolvers.extend(resolvers);
                known.resolvers.sort();
                known.resolvers.dedup();
            }
            None => {
                let mut resolvers = resolvers;
                resolvers.sort();
                resolvers.dedup();
                out.push(LocalNetwork {
                    interface: item.interface.clone(),
                    wireless: item.wireless,
                    address: item.address,
                    network,
                    prefix_len: item.prefix_len,
                    resolvers,
                });
            }
        }
    }
    out.sort_by(|a, b| a.key().cmp(&b.key()));
    out
}

/// Whether two detections describe the same routing and DNS scope. Host addresses
/// are ignored because IPv6 privacy addresses rotate within a prefix. Any change
/// in the subnets or their resolvers requires a new config, so it ends the session.
pub fn same_scope(a: &[LocalNetwork], b: &[LocalNetwork]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.key() == y.key() && x.resolvers == y.resolvers)
}

/// The LAN resolver used for `.local`-style names: IPv4 first, then IPv6, in network order.
pub fn lan_resolver(networks: &[LocalNetwork]) -> Option<(IpAddr, &LocalNetwork)> {
    let first = |v4: bool| {
        networks.iter().find_map(|network| {
            network
                .resolvers
                .iter()
                .find(|dns| dns.is_ipv4() == v4)
                .map(|dns| (*dns, network))
        })
    };
    first(true).or_else(|| first(false))
}

fn usable(address: IpAddr, prefix_len: u8) -> bool {
    match address {
        IpAddr::V4(v4) => {
            (8..=32).contains(&prefix_len)
                && !(v4.is_loopback()
                    || v4.is_unspecified()
                    || v4.is_link_local()
                    || v4.is_multicast()
                    || v4.is_broadcast())
        }
        IpAddr::V6(v6) => {
            (8..=128).contains(&prefix_len)
                && !(v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_multicast()
                    || v6.segments()[0] & 0xffc0 == 0xfe80)
        }
    }
}

fn usable_resolver(dns: IpAddr) -> bool {
    match dns {
        IpAddr::V4(v4) => !(v4.is_unspecified() || v4.is_loopback() || v4.is_multicast()),
        IpAddr::V6(v6) => {
            !(v6.is_unspecified()
                || v6.is_loopback()
                || v6.is_multicast()
                || v6.segments()[0] & 0xffc0 == 0xfe80)
        }
    }
}

fn masked(address: IpAddr, prefix_len: u8) -> IpAddr {
    match address {
        IpAddr::V4(v4) => {
            let mask = if prefix_len == 0 {
                0
            } else {
                u32::MAX << (32 - u32::from(prefix_len.min(32)))
            };
            IpAddr::V4(Ipv4Addr::from(u32::from(v4) & mask))
        }
        IpAddr::V6(v6) => {
            let mask = if prefix_len == 0 {
                0
            } else {
                u128::MAX << (128 - u128::from(prefix_len.min(128)))
            };
            IpAddr::V6(Ipv6Addr::from(u128::from(v6) & mask))
        }
    }
}

/// Read the current connected subnets of physical Ethernet and Wi-Fi adapters. Read-only.
/// Virtual switches, VPN tunnels and Bluetooth are excluded by `is_physical_lan`.
#[cfg(windows)]
pub fn detect() -> io::Result<Vec<LocalNetwork>> {
    use vrt_network_windows::{AdapterKind, adapters::is_physical_lan};
    let adapters = vrt_network_windows::list_adapters().map_err(io::Error::other)?;
    let mut addresses = Vec::new();
    for adapter in adapters.iter().filter(|adapter| is_physical_lan(adapter)) {
        let dns_servers: Vec<IpAddr> = adapter
            .dns_servers
            .iter()
            .filter_map(|dns| dns.parse().ok())
            .collect();
        for unicast in &adapter.unicast {
            addresses.push(LocalAddress {
                interface: adapter.friendly_name.clone(),
                wireless: adapter.kind == AdapterKind::Wifi,
                address: unicast.address,
                prefix_len: unicast.prefix_len,
                dns_servers: dns_servers.clone(),
            });
        }
    }
    Ok(derive(&addresses))
}

#[cfg(not(windows))]
pub fn detect() -> io::Result<Vec<LocalNetwork>> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "local network detection requires Windows",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(interface: &str, wireless: bool, address: &str, prefix_len: u8) -> LocalAddress {
        LocalAddress {
            interface: interface.into(),
            wireless,
            address: address.parse().unwrap(),
            prefix_len,
            dns_servers: Vec::new(),
        }
    }

    fn with_dns(mut item: LocalAddress, dns: &[&str]) -> LocalAddress {
        item.dns_servers = dns.iter().map(|d| d.parse().unwrap()).collect();
        item
    }

    #[test]
    fn ipv4_subnet_comes_from_the_real_prefix_not_a_fixed_range() {
        let nets = derive(&[addr("Ethernet", false, "192.168.50.23", 24)]);
        assert_eq!(nets.len(), 1);
        assert_eq!(nets[0].cidr(), "192.168.50.0/24");
        assert_eq!(nets[0].address.to_string(), "192.168.50.23");
        assert!(!nets[0].wireless);
    }

    #[test]
    fn dhcp_renewal_to_a_new_subnet_invalidates_the_baked_scope() {
        let before = derive(&[addr("Wi-Fi", true, "192.168.1.20", 24)]);
        let after = derive(&[addr("Wi-Fi", true, "10.0.7.20", 16)]);
        assert_eq!(after[0].cidr(), "10.0.0.0/16");
        assert!(!same_scope(&before, &after));
    }

    #[test]
    fn added_subnet_invalidates_the_baked_scope() {
        // A new subnet can carry a new LAN resolver, so the config must be rebuilt.
        let baked = derive(&[addr("Ethernet", false, "192.168.1.20", 24)]);
        let grown = derive(&[
            addr("Ethernet", false, "192.168.1.20", 24),
            addr("Wi-Fi", true, "10.0.7.20", 16),
        ]);
        assert!(!same_scope(&baked, &grown));
        assert!(same_scope(&grown, &grown.clone()));
    }

    #[test]
    fn changed_lan_resolver_invalidates_the_baked_scope() {
        let before = derive(&[with_dns(
            addr("Ethernet", false, "192.168.1.20", 24),
            &["192.168.1.1"],
        )]);
        let after = derive(&[with_dns(
            addr("Ethernet", false, "192.168.1.20", 24),
            &["192.168.1.2"],
        )]);
        assert_eq!(before[0].key(), after[0].key());
        assert!(!same_scope(&before, &after));
    }

    #[test]
    fn ipv6_privacy_rotation_keeps_scope() {
        let a = derive(&[addr("Ethernet", false, "2001:db8:1:2::aaaa", 64)]);
        let b = derive(&[addr("Ethernet", false, "2001:db8:1:2::bbbb", 64)]);
        assert_eq!(a[0].cidr(), "2001:db8:1:2::/64");
        assert!(same_scope(&a, &b));
    }

    #[test]
    fn ula_and_global_v6_on_one_interface_are_separate_networks() {
        let nets = derive(&[
            addr("Ethernet", false, "fd12:3456::10", 64),
            addr("Ethernet", false, "2001:db8::10", 64),
            addr("Ethernet", false, "fd12:3456::11", 64),
        ]);
        let cidrs: Vec<_> = nets.iter().map(LocalNetwork::cidr).collect();
        assert_eq!(cidrs, ["2001:db8::/64", "fd12:3456::/64"]);
    }

    #[test]
    fn link_local_loopback_multicast_and_unspecified_do_not_define_subnets() {
        let nets = derive(&[
            addr("Ethernet", false, "169.254.10.4", 16),
            addr("Ethernet", false, "fe80::1234", 64),
            addr("Ethernet", false, "127.0.0.1", 8),
            addr("Ethernet", false, "::1", 128),
            addr("Ethernet", false, "224.0.0.251", 24),
            addr("Ethernet", false, "0.0.0.0", 24),
        ]);
        assert!(nets.is_empty());
    }

    #[test]
    fn implausible_prefixes_are_ignored() {
        assert!(derive(&[addr("Ethernet", false, "192.168.1.5", 0)]).is_empty());
        assert!(derive(&[addr("Ethernet", false, "192.168.1.5", 1)]).is_empty());
        assert!(derive(&[addr("Ethernet", false, "2001:db8::5", 0)]).is_empty());
    }

    #[test]
    fn two_active_interfaces_keep_their_own_subnets_and_order() {
        let nets = derive(&[
            addr("Wi-Fi", true, "10.10.0.8", 24),
            addr("Ethernet", false, "192.168.1.20", 24),
            addr("Ethernet", false, "192.168.1.21", 24),
        ]);
        let pairs: Vec<_> = nets
            .iter()
            .map(|n| (n.interface.as_str(), n.cidr()))
            .collect();
        assert_eq!(
            pairs,
            [
                ("Ethernet", "192.168.1.0/24".to_owned()),
                ("Wi-Fi", "10.10.0.0/24".to_owned())
            ]
        );
    }

    #[test]
    fn empty_interface_name_is_not_bindable_and_is_skipped() {
        assert!(derive(&[addr("", false, "192.168.1.5", 24)]).is_empty());
    }

    #[test]
    fn only_resolvers_inside_the_subnet_are_lan_resolvers() {
        let nets = derive(&[with_dns(
            addr("Ethernet", false, "192.168.1.20", 24),
            &["1.1.1.1", "192.168.1.1", "fe80::1", "172.27.251.2"],
        )]);
        assert_eq!(
            nets[0].resolvers,
            ["192.168.1.1".parse::<IpAddr>().unwrap()]
        );
        let (dns, network) = lan_resolver(&nets).unwrap();
        assert_eq!(dns.to_string(), "192.168.1.1");
        assert_eq!(network.interface, "Ethernet");
    }

    #[test]
    fn cross_family_dns_servers_never_panic_and_are_excluded() {
        // A v6 /64 entry carrying an IPv4 DNS server used to underflow the mask shift.
        let nets = derive(&[
            with_dns(addr("Ethernet", false, "fd12:3456::10", 64), &["8.8.8.8"]),
            with_dns(addr("Wi-Fi", true, "192.168.9.10", 24), &["fd12:3456::1"]),
        ]);
        assert!(nets.iter().all(|net| net.resolvers.is_empty()));
    }

    #[test]
    fn lan_resolver_prefers_ipv4_across_interfaces() {
        let nets = derive(&[
            with_dns(addr("Ethernet", false, "2001:db8::2", 64), &["2001:db8::1"]),
            with_dns(addr("Wi-Fi", true, "10.0.0.9", 24), &["10.0.0.1"]),
        ]);
        assert_eq!(lan_resolver(&nets).unwrap().0.to_string(), "10.0.0.1");
        assert!(lan_resolver(&derive(&[addr("Ethernet", false, "10.0.0.9", 24)])).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn live_detection_is_read_only_and_well_formed() {
        let nets = detect().unwrap();
        for net in &nets {
            eprintln!(
                "local network: {} {} {} {} resolvers={:?}",
                if net.wireless { "Wi-Fi" } else { "Ethernet" },
                net.interface,
                net.address,
                net.cidr(),
                net.resolvers
            );
            assert!(!net.interface.is_empty());
            assert!(usable(net.address, net.prefix_len));
        }
    }
}
