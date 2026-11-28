use crate::NetError;
use crate::adapters::{AdapterKind, list_adapters};

/// DNS servers of the interface Windows currently routes through, in order.
/// Falls back to all up non-loopback adapters when the best interface has none.
///
/// This is what "System" DNS mode must use: sing-box `type: local` resolution
/// proved unreliable on machines with another VPN client's TUN active
/// (verified on the dev box: local lookups time out while explicit UDP to the
/// same server address works).
pub fn system_dns_servers() -> Result<Vec<String>, NetError> {
    let adapters = list_adapters()?;
    let best = crate::routes::default_route_interface(std::net::Ipv4Addr::new(8, 8, 8, 8))?;
    if let Some(a) = adapters
        .iter()
        .find(|a| a.if_index == best && !a.dns_servers.is_empty())
    {
        return Ok(a.dns_servers.clone());
    }
    let mut out: Vec<String> = Vec::new();
    for a in adapters
        .iter()
        .filter(|a| a.up && !matches!(a.kind, AdapterKind::Loopback))
    {
        for s in &a.dns_servers {
            if !out.contains(s) {
                out.push(s.clone());
            }
        }
    }
    Ok(out)
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn system_dns_nonempty() {
        let servers = super::system_dns_servers().unwrap();
        assert!(
            !servers.is_empty(),
            "machine must have at least one DNS server"
        );
        for s in &servers {
            assert!(s.parse::<std::net::IpAddr>().is_ok(), "not an IP: {s}");
        }
    }
}
