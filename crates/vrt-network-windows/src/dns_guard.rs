//! Session-scoped protection against Windows sending parallel DNS queries.
use std::{io, net::IpAddr, os::windows::ffi::OsStrExt, path::Path};

use windows::Win32::NetworkManagement::WindowsFilteringPlatform::{
    FwpmFilterCreateEnumHandle0, FwpmFilterDestroyEnumHandle0, FwpmFilterEnum0,
    FwpmSubLayerCreateEnumHandle0, FwpmSubLayerDestroyEnumHandle0, FwpmSubLayerEnum0,
};

use windows::{
    Win32::{
        Foundation::HANDLE,
        NetworkManagement::WindowsFilteringPlatform::{
            FWP_ACTION_BLOCK, FWP_ACTION_PERMIT, FWP_BYTE_ARRAY16, FWP_BYTE_ARRAY16_TYPE,
            FWP_BYTE_BLOB, FWP_BYTE_BLOB_TYPE, FWP_CONDITION_FLAG_IS_LOOPBACK,
            FWP_CONDITION_VALUE0, FWP_CONDITION_VALUE0_0, FWP_MATCH_EQUAL,
            FWP_MATCH_FLAGS_NONE_SET, FWP_MATCH_NOT_EQUAL, FWP_MATCH_TYPE, FWP_UINT8, FWP_UINT16,
            FWP_UINT32, FWP_UINT64, FWP_VALUE0, FWP_VALUE0_0, FWPM_ACTION0,
            FWPM_CONDITION_ALE_APP_ID, FWPM_CONDITION_FLAGS, FWPM_CONDITION_IP_PROTOCOL,
            FWPM_CONDITION_IP_REMOTE_ADDRESS, FWPM_CONDITION_IP_REMOTE_PORT,
            FWPM_CONDITION_NEXTHOP_INTERFACE_INDEX, FWPM_DISPLAY_DATA0, FWPM_FILTER_CONDITION0,
            FWPM_FILTER0, FWPM_LAYER_ALE_AUTH_CONNECT_V4, FWPM_LAYER_ALE_AUTH_CONNECT_V6,
            FWPM_SESSION_FLAG_DYNAMIC, FWPM_SESSION0, FWPM_SUBLAYER0, FwpmEngineClose0,
            FwpmEngineOpen0, FwpmFilterAdd0, FwpmFreeMemory0, FwpmGetAppIdFromFileName0,
            FwpmSubLayerAdd0, FwpmTransactionBegin0, FwpmTransactionCommit0,
        },
        System::Rpc::RPC_C_AUTHN_WINNT,
    },
    core::{PCWSTR, PWSTR},
};

/// The filtering engine deletes dynamic objects when this handle or the
/// service process closes. This lease adds no persistent Windows policy.
pub struct DnsGuard(usize);

const DISPLAY_NAME: &str = "VRT Connect DNS leak protection";

/// Port-53 traffic this guard mediates.
const DNS_PORT: u16 = 53;
/// Each permitted resolver adds a TCP and a UDP filter; this bounds one session.
pub const MAX_PERMITTED_RESOLVERS: usize = 16;
/// Filters left with `FWP_EMPTY` weight (the block filters) are auto-weighted
/// in `[0, 2^60)` ("Filter Weight Assignment", Microsoft Learn). This constant
/// is above that range, so within the VRT sublayer a permit is evaluated before
/// any block; ordering among equal-weight filters is unspecified, so no other
/// filter may share it. Across sublayers a normal PERMIT stays soft: a
/// third-party block still outranks it ("Filter Arbitration"), so these permits
/// can never bypass another product's policy.
const PERMIT_WEIGHT: u64 = 1u64 << 61;
const _: () = assert!(PERMIT_WEIGHT >= (1u64 << 60));

/// One DNS permit filter described without touching WFP. The executor turns
/// this into an AUTH_CONNECT filter; tests assert the plan instead of BFE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermitSpec {
    /// IPv4 resolver for AUTH_CONNECT_V4. Packed in host order: WFP stores
    /// `FWP_UINT32` IPv4 condition values in host order, not network order.
    V4 { address: u32, tcp: bool },
    /// IPv6 resolver for AUTH_CONNECT_V6. Raw octets; `FWP_IP_ADDR6` is
    /// internally a network-order `FWP_BYTE_ARRAY16`.
    V6 { address: [u8; 16], tcp: bool },
}

fn spec(resolver: IpAddr, tcp: bool) -> PermitSpec {
    match resolver {
        IpAddr::V4(v4) => PermitSpec::V4 {
            address: u32::from_ne_bytes(v4.octets()),
            tcp,
        },
        IpAddr::V6(v6) => PermitSpec::V6 {
            address: v6.octets(),
            tcp,
        },
    }
}

/// Fail-closed permit plan: usable unicast resolvers only, deduplicated, sorted,
/// each producing exactly one UDP and one TCP spec. More than the cap is an
/// error so a session never installs a silently truncated allow list.
pub fn permit_specs(resolvers: &[IpAddr]) -> io::Result<Vec<PermitSpec>> {
    let mut unique: Vec<IpAddr> = Vec::new();
    for address in resolvers.iter().copied() {
        let link_local = match address {
            IpAddr::V4(v4) => v4.is_link_local() || v4.is_broadcast(),
            IpAddr::V6(v6) => v6.segments()[0] & 0xffc0 == 0xfe80,
        };
        if address.is_unspecified() || address.is_loopback() || address.is_multicast() || link_local
        {
            continue;
        }
        if !unique.contains(&address) {
            unique.push(address);
        }
    }
    if unique.len() > MAX_PERMITTED_RESOLVERS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "too many LAN DNS resolvers to permit",
        ));
    }
    unique.sort();
    Ok(unique
        .into_iter()
        .flat_map(|resolver| [spec(resolver, false), spec(resolver, true)])
        .collect())
}

impl DnsGuard {
    /// Blocks port-53 traffic leaving through non-TUN interfaces, except from the
    /// core itself, and permits only the listed LAN DNS resolvers (`permit_specs`).
    pub fn install(tun_index: u32, core: &Path, resolvers: &[IpAddr]) -> io::Result<Self> {
        Self::install_for(tun_index, core, FWP_MATCH_NOT_EQUAL, resolvers)
    }

    fn install_for(
        tun_index: u32,
        app_path: &Path,
        app_match: FWP_MATCH_TYPE,
        resolvers: &[IpAddr],
    ) -> io::Result<Self> {
        let plan = permit_specs(resolvers)?;
        let session = FWPM_SESSION0 {
            flags: FWPM_SESSION_FLAG_DYNAMIC,
            txnWaitTimeoutInMSec: 2_000,
            ..Default::default()
        };
        let guard = Self::open(Some(&session))?;
        let handle = HANDLE(guard.0 as _);
        let app = AppId::open(app_path)?;
        // SAFETY: guard owns the live engine handle. Dropping on error closes
        // the dynamic session and aborts any uncommitted transaction.
        check(unsafe { FwpmTransactionBegin0(handle, 0) })?;
        let mut display_name: Vec<_> = DISPLAY_NAME.encode_utf16().chain([0]).collect();
        let name = FWPM_DISPLAY_DATA0 {
            name: PWSTR(display_name.as_mut_ptr()),
            ..Default::default()
        };
        let sublayer = FWPM_SUBLAYER0 {
            subLayerKey: windows::core::GUID::new().map_err(io::Error::other)?,
            displayData: name,
            weight: 0xff00,
            ..Default::default()
        };
        // SAFETY: the sublayer descriptor and name are valid for this call.
        check(unsafe { FwpmSubLayerAdd0(handle, &sublayer, None) })?;
        for layer in [
            FWPM_LAYER_ALE_AUTH_CONNECT_V4,
            FWPM_LAYER_ALE_AUTH_CONNECT_V6,
        ] {
            for protocol in [6, 17] {
                let mut conditions = [
                    condition(
                        FWPM_CONDITION_IP_REMOTE_PORT,
                        FWP_MATCH_EQUAL,
                        FWP_UINT16,
                        FWP_CONDITION_VALUE0_0 { uint16: 53 },
                    ),
                    condition(
                        FWPM_CONDITION_IP_PROTOCOL,
                        FWP_MATCH_EQUAL,
                        FWP_UINT8,
                        FWP_CONDITION_VALUE0_0 { uint8: protocol },
                    ),
                    condition(
                        FWPM_CONDITION_NEXTHOP_INTERFACE_INDEX,
                        FWP_MATCH_NOT_EQUAL,
                        FWP_UINT32,
                        FWP_CONDITION_VALUE0_0 { uint32: tun_index },
                    ),
                    condition(
                        FWPM_CONDITION_ALE_APP_ID,
                        app_match,
                        FWP_BYTE_BLOB_TYPE,
                        FWP_CONDITION_VALUE0_0 { byteBlob: app.0 },
                    ),
                    condition(
                        FWPM_CONDITION_FLAGS,
                        FWP_MATCH_FLAGS_NONE_SET,
                        FWP_UINT32,
                        FWP_CONDITION_VALUE0_0 {
                            uint32: FWP_CONDITION_FLAG_IS_LOOPBACK,
                        },
                    ),
                ];
                let mut filter = FWPM_FILTER0 {
                    displayData: name,
                    layerKey: layer,
                    subLayerKey: sublayer.subLayerKey,
                    numFilterConditions: conditions.len() as u32,
                    filterCondition: conditions.as_mut_ptr(),
                    action: FWPM_ACTION0 {
                        r#type: FWP_ACTION_BLOCK,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                filter.filterKey = windows::core::GUID::new().map_err(io::Error::other)?;
                // SAFETY: all referenced conditions, the app blob and display
                // data outlive the synchronous call. WFP copies the filter.
                check(unsafe { FwpmFilterAdd0(handle, &filter, None, None) })?;
            }
        }
        for spec in &plan {
            let mut address16 = FWP_BYTE_ARRAY16::default();
            let mut weight = PERMIT_WEIGHT;
            let (layer, address_condition) = match *spec {
                PermitSpec::V4 { address, .. } => (
                    FWPM_LAYER_ALE_AUTH_CONNECT_V4,
                    condition(
                        FWPM_CONDITION_IP_REMOTE_ADDRESS,
                        FWP_MATCH_EQUAL,
                        FWP_UINT32,
                        FWP_CONDITION_VALUE0_0 { uint32: address },
                    ),
                ),
                PermitSpec::V6 { address, .. } => {
                    address16.byteArray16 = address;
                    (
                        FWPM_LAYER_ALE_AUTH_CONNECT_V6,
                        condition(
                            FWPM_CONDITION_IP_REMOTE_ADDRESS,
                            FWP_MATCH_EQUAL,
                            FWP_BYTE_ARRAY16_TYPE,
                            FWP_CONDITION_VALUE0_0 {
                                byteArray16: &mut address16,
                            },
                        ),
                    )
                }
            };
            let tcp = match *spec {
                PermitSpec::V4 { tcp, .. } | PermitSpec::V6 { tcp, .. } => tcp,
            };
            let mut conditions = [
                address_condition,
                condition(
                    FWPM_CONDITION_IP_REMOTE_PORT,
                    FWP_MATCH_EQUAL,
                    FWP_UINT16,
                    FWP_CONDITION_VALUE0_0 { uint16: DNS_PORT },
                ),
                condition(
                    FWPM_CONDITION_IP_PROTOCOL,
                    FWP_MATCH_EQUAL,
                    FWP_UINT8,
                    FWP_CONDITION_VALUE0_0 {
                        uint8: if tcp { 6 } else { 17 },
                    },
                ),
            ];
            let mut filter = FWPM_FILTER0 {
                displayData: name,
                layerKey: layer,
                subLayerKey: sublayer.subLayerKey,
                weight: FWP_VALUE0 {
                    r#type: FWP_UINT64,
                    Anonymous: FWP_VALUE0_0 {
                        uint64: &mut weight,
                    },
                },
                numFilterConditions: conditions.len() as u32,
                filterCondition: conditions.as_mut_ptr(),
                action: FWPM_ACTION0 {
                    r#type: FWP_ACTION_PERMIT,
                    ..Default::default()
                },
                ..Default::default()
            };
            filter.filterKey = windows::core::GUID::new().map_err(io::Error::other)?;
            // SAFETY: the address storage, weight and condition array live
            // through this synchronous call; WFP copies the filter.
            check(unsafe { FwpmFilterAdd0(handle, &filter, None, None) })?;
        }
        // SAFETY: this handle owns the transaction begun above.
        check(unsafe { FwpmTransactionCommit0(handle) })?;
        Ok(guard)
    }

    fn open(session: Option<&FWPM_SESSION0>) -> io::Result<Self> {
        let mut handle = HANDLE::default();
        // SAFETY: the session and output buffer live through the call.
        check(unsafe {
            FwpmEngineOpen0(
                PCWSTR::null(),
                RPC_C_AUTHN_WINNT,
                None,
                session.map(std::ptr::from_ref),
                &mut handle,
            )
        })?;
        Ok(Self(handle.0 as usize))
    }
}

#[derive(Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct DnsGuardObjects {
    pub filters: u32,
    pub sublayers: u32,
}

/// Count only the VRT DNS guard objects in current BFE snapshots.
pub fn active_objects() -> io::Result<DnsGuardObjects> {
    let connection = DnsGuard::open(None)?;
    let engine = HANDLE(connection.0 as _);
    // SAFETY: connection keeps the engine live for both enumerations.
    unsafe {
        Ok(DnsGuardObjects {
            filters: count_named(
                |output| FwpmFilterCreateEnumHandle0(engine, None, output),
                |handle, limit, entries, returned| {
                    FwpmFilterEnum0(engine, handle, limit, entries, returned)
                },
                |entry: &FWPM_FILTER0| entry.displayData.name,
                |handle| FwpmFilterDestroyEnumHandle0(engine, handle),
            )?,
            sublayers: count_named(
                |output| FwpmSubLayerCreateEnumHandle0(engine, None, output),
                |handle, limit, entries, returned| {
                    FwpmSubLayerEnum0(engine, handle, limit, entries, returned)
                },
                |entry: &FWPM_SUBLAYER0| entry.displayData.name,
                |handle| FwpmSubLayerDestroyEnumHandle0(engine, handle),
            )?,
        })
    }
}

unsafe fn count_named<T>(
    start: impl FnOnce(*mut HANDLE) -> u32,
    page: impl Fn(HANDLE, u32, *mut *mut *mut T, *mut u32) -> u32,
    name: impl Fn(&T) -> PWSTR,
    end: impl FnOnce(HANDLE) -> u32,
) -> io::Result<u32> {
    const PAGE_SIZE: u32 = 128;
    let mut handle = HANDLE::default();
    check(start(&mut handle))?;
    let result = (|| {
        let mut count = 0;
        loop {
            let mut entries = std::ptr::null_mut();
            let mut returned = 0;
            check(page(handle, PAGE_SIZE, &mut entries, &mut returned))?;
            if returned > 0 {
                // SAFETY: BFE supplies live entries and their NUL-terminated
                // display names until this page's allocation is freed.
                unsafe {
                    for entry in std::slice::from_raw_parts(entries, returned as usize) {
                        let name = name(&**entry);
                        if !name.is_null()
                            && PCWSTR(name.0)
                                .to_string()
                                .is_ok_and(|value| value == DISPLAY_NAME)
                        {
                            count += 1;
                        }
                    }
                }
            }
            if !entries.is_null() {
                let mut data = entries.cast();
                // SAFETY: the page was allocated by the BFE enumerator.
                unsafe { FwpmFreeMemory0(&mut data) };
            }
            if returned < PAGE_SIZE {
                return Ok(count);
            }
        }
    })();
    let cleanup = check(end(handle));
    result.and_then(|count| cleanup.map(|()| count))
}

impl Drop for DnsGuard {
    fn drop(&mut self) {
        // SAFETY: this guard owns the handle after a successful open.
        unsafe { FwpmEngineClose0(HANDLE(self.0 as _)) };
    }
}

struct AppId(*mut FWP_BYTE_BLOB);

impl AppId {
    fn open(path: &Path) -> io::Result<Self> {
        let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut id = std::ptr::null_mut();
        // SAFETY: the path is a NUL-terminated string and id is writable.
        check(unsafe { FwpmGetAppIdFromFileName0(PCWSTR(wide.as_ptr()), &mut id) })?;
        Ok(Self(id))
    }
}

impl Drop for AppId {
    fn drop(&mut self) {
        let mut id = self.0.cast();
        // SAFETY: this blob was allocated by FwpmGetAppIdFromFileName0.
        unsafe { FwpmFreeMemory0(&mut id) };
    }
}

fn condition(
    key: windows::core::GUID,
    comparison: windows::Win32::NetworkManagement::WindowsFilteringPlatform::FWP_MATCH_TYPE,
    kind: windows::Win32::NetworkManagement::WindowsFilteringPlatform::FWP_DATA_TYPE,
    value: FWP_CONDITION_VALUE0_0,
) -> FWPM_FILTER_CONDITION0 {
    FWPM_FILTER_CONDITION0 {
        fieldKey: key,
        matchType: comparison,
        conditionValue: FWP_CONDITION_VALUE0 {
            r#type: kind,
            Anonymous: value,
        },
    }
}

fn check(status: u32) -> io::Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

#[test]
#[ignore = "elevated WFP test limited to this test executable"]
fn windows_installs_and_removes_dynamic_dns_filters() -> io::Result<()> {
    use std::{
        process::Command,
        thread,
        time::{Duration, Instant},
    };

    fn wait_for(expected: DnsGuardObjects) -> io::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(6);
        loop {
            let actual = active_objects()?;
            if actual == expected {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(io::Error::other(format!(
                    "expected WFP objects {expected:?}, found {actual:?}"
                )));
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    let app = std::env::current_exe()?;
    let loopback =
        crate::routes::route_interface("127.0.0.1".parse().unwrap()).map_err(io::Error::other)?;
    // TEST-NET-1: never a real resolver, so the permit matches no live traffic.
    let resolvers: Vec<std::net::IpAddr> = vec![
        "192.0.2.1".parse().unwrap(),
        "2001:db8::53".parse().unwrap(),
    ];
    // Exact match with the test executable leaves all other processes alone.
    if std::env::var_os("VRT_DNS_GUARD_CRASH_CHILD").is_some() {
        let _guard = DnsGuard::install_for(loopback, &app, FWP_MATCH_EQUAL, &resolvers)?;
        thread::sleep(Duration::from_secs(15));
        return Ok(());
    }
    let active = || DnsGuardObjects {
        // 4 blocks + 2 permits per resolver (TCP and UDP), v4 and v6 layers.
        filters: 4 + 2 * resolvers.len() as u32,
        sublayers: 1,
    };
    let empty = DnsGuardObjects::default;
    wait_for(empty())?;
    let guard = DnsGuard::install_for(loopback, &app, FWP_MATCH_EQUAL, &resolvers)?;
    wait_for(active())?;
    drop(guard);
    wait_for(empty())?;
    eprintln!("BFE after normal close: 0 filters, 0 sublayers");
    let mut child = Command::new(&app)
        .args([
            "--exact",
            "dns_guard::windows_installs_and_removes_dynamic_dns_filters",
            "--ignored",
        ])
        .env("VRT_DNS_GUARD_CRASH_CHILD", "1")
        .spawn()?;
    let ready = wait_for(active());
    let killed = child.kill();
    let exit = child.wait()?;
    ready?;
    killed?;
    if exit.success() {
        return Err(io::Error::other("WFP holder was not terminated abruptly"));
    }
    wait_for(empty())?;
    eprintln!("BFE after forced termination: 0 filters, 0 sublayers");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn empty_and_invalid_resolvers_never_produce_a_permit() {
        assert!(permit_specs(&[]).unwrap().is_empty());
        for bad in [
            "0.0.0.0",
            "::",
            "127.0.0.53",
            "::1",
            "169.254.1.1",
            "fe80::1",
            "224.0.0.251",
            "ff02::fb",
            "255.255.255.255",
        ] {
            assert!(
                permit_specs(&[ip(bad)]).unwrap().is_empty(),
                "{bad} must not be permitted"
            );
        }
    }

    #[test]
    fn each_resolver_yields_one_udp_and_one_tcp_spec_on_its_own_layer() {
        let plan = permit_specs(&[ip("192.168.1.1")]).unwrap();
        assert_eq!(
            plan,
            [
                PermitSpec::V4 {
                    address: u32::from_ne_bytes([192, 168, 1, 1]),
                    tcp: false,
                },
                PermitSpec::V4 {
                    address: u32::from_ne_bytes([192, 168, 1, 1]),
                    tcp: true,
                },
            ]
        );
        let octets = match ip("fd12:3456::53") {
            IpAddr::V6(v6) => v6.octets(),
            _ => unreachable!(),
        };
        assert_eq!(
            permit_specs(&[ip("fd12:3456::53")]).unwrap(),
            [
                PermitSpec::V6 {
                    address: octets,
                    tcp: false,
                },
                PermitSpec::V6 {
                    address: octets,
                    tcp: true,
                },
            ]
        );
    }

    #[cfg(target_endian = "little")]
    #[test]
    fn ipv4_condition_uses_host_order_per_msdn() {
        // WFP stores FWP_UINT32 IPv4 values in host order, not network order.
        // On Windows x64 192.168.1.1 must appear as 0x0101A8C0.
        let plan = permit_specs(&[ip("192.168.1.1")]).unwrap();
        let PermitSpec::V4 { address, .. } = plan[0] else {
            panic!("v4 plan produced a non-v4 spec");
        };
        assert_eq!(address, 0x0101_A8C0);
        assert_eq!(
            Ipv4Addr::from(address.to_ne_bytes()),
            Ipv4Addr::new(192, 168, 1, 1)
        );
    }

    #[test]
    fn resolvers_are_deduplicated_and_sorted() {
        let plan = permit_specs(&[
            ip("10.0.0.53"),
            ip("192.168.1.1"),
            ip("10.0.0.53"),
            ip("fd00::1"),
        ])
        .unwrap();
        // V4 sorts before V6; each address contributes UDP then TCP.
        let expected: Vec<PermitSpec> = [ip("10.0.0.53"), ip("192.168.1.1"), ip("fd00::1")]
            .into_iter()
            .flat_map(|resolver| [spec(resolver, false), spec(resolver, true)])
            .collect();
        assert_eq!(plan, expected);
    }

    #[test]
    fn more_than_the_cap_fails_closed_instead_of_truncating() {
        let many: Vec<IpAddr> = (0..=(MAX_PERMITTED_RESOLVERS as u8))
            .map(|i: u8| ip(&format!("10.{i}.0.53")))
            .collect();
        assert_eq!(
            permit_specs(&many).err().unwrap().kind(),
            io::ErrorKind::InvalidInput
        );
        let exact = &many[..MAX_PERMITTED_RESOLVERS];
        assert_eq!(
            permit_specs(exact).unwrap().len(),
            2 * MAX_PERMITTED_RESOLVERS
        );
    }
}
