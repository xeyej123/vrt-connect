use std::net::{IpAddr, Ipv4Addr};

use crate::NetError;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ipv4Route {
    /// Destination prefix in CIDR form.
    pub prefix: String,
    pub next_hop: String,
    pub if_index: u32,
    pub metric: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpRoute {
    pub destination: IpAddr,
    pub prefix_length: u8,
    pub next_hop: IpAddr,
    pub if_index: u32,
    pub metric: u32,
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::net::Ipv6Addr;
    use std::ptr::NonNull;
    use windows::Win32::NetworkManagement::IpHelper::{
        FreeMibTable, GetBestInterfaceEx, GetBestRoute2, GetIpForwardTable2, MIB_IPFORWARD_ROW2,
        MIB_IPFORWARD_TABLE2,
    };
    use windows::Win32::Networking::WinSock::{
        ADDRESS_FAMILY, AF_INET, AF_INET6, AF_UNSPEC, IN_ADDR, IN_ADDR_0, IN6_ADDR, IN6_ADDR_0,
        SOCKADDR_IN, SOCKADDR_IN6, SOCKADDR_INET,
    };

    struct Table(NonNull<MIB_IPFORWARD_TABLE2>);

    impl Drop for Table {
        fn drop(&mut self) {
            // SAFETY: the pointer came from a successful GetIpForwardTable2.
            unsafe { FreeMibTable(self.0.as_ptr().cast()) };
        }
    }

    fn rows(family: ADDRESS_FAMILY) -> Result<Vec<IpRoute>, NetError> {
        let mut raw = std::ptr::null_mut();
        // SAFETY: Windows fills the local out pointer and owns the allocation.
        let status = unsafe { GetIpForwardTable2(family, &mut raw) };
        if status.0 != 0 {
            return Err(NetError::WinApi {
                call: "GetIpForwardTable2",
                code: status.0,
            });
        }
        let Some(raw) = NonNull::new(raw) else {
            return Ok(Vec::new());
        };
        let table = Table(raw);
        // SAFETY: this is a variable-length Windows table. Do not create a
        // reference to the one-element declaration before slicing all rows.
        unsafe {
            let raw = table.0.as_ptr();
            let len = std::ptr::addr_of!((*raw).NumEntries).read() as usize;
            let data = std::ptr::addr_of!((*raw).Table).cast::<MIB_IPFORWARD_ROW2>();
            std::slice::from_raw_parts(data, len)
                .iter()
                .map(|row| {
                    Ok(IpRoute {
                        destination: decode(row.DestinationPrefix.Prefix)?,
                        prefix_length: row.DestinationPrefix.PrefixLength,
                        next_hop: decode(row.NextHop)?,
                        if_index: row.InterfaceIndex,
                        metric: row.Metric,
                    })
                })
                .collect()
        }
    }

    fn decode(addr: SOCKADDR_INET) -> Result<IpAddr, NetError> {
        // SAFETY: si_family discriminates the initialized union variant.
        unsafe {
            match addr.si_family {
                AF_INET => Ok(Ipv4Addr::from(addr.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes()).into()),
                AF_INET6 => Ok(Ipv6Addr::from(addr.Ipv6.sin6_addr.u.Byte).into()),
                _ => Err(NetError::WinApi {
                    call: "GetIpForwardTable2(address family)",
                    code: 13,
                }),
            }
        }
    }

    pub fn list_ip_routes() -> Result<Vec<IpRoute>, NetError> {
        rows(AF_UNSPEC)
    }

    pub fn list_ipv4_routes() -> Result<Vec<Ipv4Route>, NetError> {
        Ok(rows(AF_INET)?
            .into_iter()
            .map(|row| Ipv4Route {
                prefix: format!("{}/{}", row.destination, row.prefix_length),
                next_hop: row.next_hop.to_string(),
                if_index: row.if_index,
                metric: row.metric,
            })
            .collect())
    }

    pub(crate) fn socket_address(dest: IpAddr) -> SOCKADDR_INET {
        match dest {
            IpAddr::V4(ip) => SOCKADDR_INET {
                Ipv4: SOCKADDR_IN {
                    sin_family: AF_INET,
                    sin_addr: IN_ADDR {
                        S_un: IN_ADDR_0 {
                            S_addr: u32::from_ne_bytes(ip.octets()),
                        },
                    },
                    ..Default::default()
                },
            },
            IpAddr::V6(ip) => SOCKADDR_INET {
                Ipv6: SOCKADDR_IN6 {
                    sin6_family: AF_INET6,
                    sin6_addr: IN6_ADDR {
                        u: IN6_ADDR_0 { Byte: ip.octets() },
                    },
                    ..Default::default()
                },
            },
        }
    }

    pub fn route_interface(dest: IpAddr) -> Result<u32, NetError> {
        let addr = socket_address(dest);
        let mut idx: u32 = 0;
        // SAFETY: the address layout and family are valid for GetBestInterfaceEx.
        let rc = unsafe { GetBestInterfaceEx(std::ptr::from_ref(&addr).cast(), &mut idx) };
        if rc != 0 {
            return Err(NetError::WinApi {
                call: "GetBestInterfaceEx",
                code: rc,
            });
        }
        Ok(idx)
    }

    /// Source address chosen by Windows for a destination on the specified uplink.
    pub fn route_source(index: u32, dest: IpAddr) -> Result<IpAddr, NetError> {
        let destination = socket_address(dest);
        let mut route = MIB_IPFORWARD_ROW2::default();
        let mut source = SOCKADDR_INET::default();
        // SAFETY: destination and both output buffers have the required native layouts.
        let status =
            unsafe { GetBestRoute2(None, index, None, &destination, 0, &mut route, &mut source) };
        if status.0 != 0 {
            return Err(NetError::WinApi {
                call: "GetBestRoute2",
                code: status.0,
            });
        }
        decode(source)
    }
}

#[cfg(windows)]
pub(crate) use imp::socket_address;
#[cfg(windows)]
pub use imp::{list_ip_routes, list_ipv4_routes, route_interface, route_source};

/// Interface index Windows would use to reach an IPv4 destination.
pub fn default_route_interface(dest: Ipv4Addr) -> Result<u32, NetError> {
    route_interface(dest.into())
}

#[cfg(not(windows))]
pub fn list_ip_routes() -> Result<Vec<IpRoute>, NetError> {
    Err(NetError::WinApi {
        call: "GetIpForwardTable2",
        code: 120,
    })
}

#[cfg(not(windows))]
pub fn list_ipv4_routes() -> Result<Vec<Ipv4Route>, NetError> {
    Err(NetError::WinApi {
        call: "GetIpForwardTable2",
        code: 120,
    })
}

#[cfg(not(windows))]
pub fn route_interface(_dest: IpAddr) -> Result<u32, NetError> {
    Err(NetError::WinApi {
        call: "GetBestInterfaceEx",
        code: 120,
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn routes_enumerate_with_default() {
        let routes = list_ipv4_routes().unwrap();
        assert!(routes.iter().any(|r| r.prefix == "0.0.0.0/0"));
    }

    #[test]
    fn best_interface_for_public_ip() {
        let idx = default_route_interface(std::net::Ipv4Addr::new(8, 8, 8, 8)).unwrap();
        assert!(idx > 0);
    }

    #[test]
    fn loopback_route_present() {
        let routes = list_ipv4_routes().unwrap();
        assert!(routes.iter().any(|r| r.prefix.starts_with("127.")));
    }

    #[test]
    fn dual_stack_table_exposes_ipv6_loopback() {
        let loopback = IpAddr::V6(std::net::Ipv6Addr::LOCALHOST);
        let routes = list_ip_routes().unwrap();
        let index = route_interface(loopback).unwrap();
        assert!(
            routes
                .iter()
                .any(|route| route.destination == loopback && route.if_index == index)
        );
    }
}
