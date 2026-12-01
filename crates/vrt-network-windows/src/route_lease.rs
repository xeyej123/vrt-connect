//! Temporary routes owned by one uniquely named Wintun adapter.
use std::{
    io::{self, Write},
    net::IpAddr,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_INVALID_PARAMETER, ERROR_NOT_FOUND, WIN32_ERROR},
        NetworkManagement::{
            IpHelper::{
                ConvertInterfaceAliasToLuid, ConvertInterfaceGuidToLuid,
                ConvertInterfaceLuidToGuid, ConvertInterfaceLuidToIndex, CreateIpForwardEntry2,
                DNS_INTERFACE_SETTINGS, DNS_INTERFACE_SETTINGS_VERSION1, DNS_SETTING_IPV6,
                DNS_SETTING_NAMESERVER, DeleteIpForwardEntry2, GetIpForwardEntry2,
                InitializeIpForwardEntry, MIB_IPFORWARD_ROW2, SetInterfaceDnsSettings,
                SetIpForwardEntry2,
            },
            Ndis::NET_LUID_LH,
        },
        Networking::WinSock::MIB_IPPROTO_NETMGMT,
    },
    core::{GUID, PCWSTR, PWSTR},
};

const TTL: u32 = 25;
pub const IPV4_GATEWAY: &str = "172.27.251.2";
pub const IPV6_GATEWAY: &str = "fd37:8b63:7b19::2";

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Prefix {
    address: IpAddr,
    length: u8,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    alias: String,
    guid: u128,
    routes: Vec<Prefix>,
    #[serde(default)]
    dns: bool,
    #[serde(default)]
    ipv6: bool,
}

pub struct RouteLease {
    journal_path: PathBuf,
    journal: Journal,
    pub interface_index: u32,
}

pub fn adapter_name() -> io::Result<String> {
    let guid = GUID::new().map_err(io::Error::other)?;
    Ok(format!("vrt-{:032x}", guid.to_u128()))
}

fn valid_alias(alias: &str) -> bool {
    alias
        .strip_prefix("vrt-")
        .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn absent(status: WIN32_ERROR) -> bool {
    status == ERROR_NOT_FOUND || status == ERROR_FILE_NOT_FOUND
}

fn check(status: WIN32_ERROR) -> io::Result<()> {
    if status.0 == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status.0 as i32))
    }
}

fn interface(alias: &str) -> io::Result<Option<(NET_LUID_LH, u128, u32)>> {
    if !valid_alias(alias) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid VRT adapter name",
        ));
    }
    let wide: Vec<_> = alias.encode_utf16().chain([0]).collect();
    let mut luid = NET_LUID_LH::default();
    let mut guid = GUID::zeroed();
    let mut index = 0;
    // SAFETY: pointers reference initialized, correctly sized storage and a
    // NUL-terminated alias. The result is checked before using the out values.
    unsafe {
        let status = ConvertInterfaceAliasToLuid(PCWSTR(wide.as_ptr()), &mut luid);
        if absent(status) || status == ERROR_INVALID_PARAMETER {
            return Ok(None);
        }
        check(status)?;
        check(ConvertInterfaceLuidToGuid(&luid, &mut guid))?;
        check(ConvertInterfaceLuidToIndex(&luid, &mut index))?;
    }
    Ok(Some((luid, guid.to_u128(), index)))
}

pub fn adapter_exists(alias: &str) -> io::Result<bool> {
    Ok(interface(alias)?.is_some())
}

pub fn adapter_index(alias: &str) -> io::Result<u32> {
    interface(alias)?
        .map(|(_, _, index)| index)
        .ok_or_else(|| io::Error::other("Wintun adapter is missing"))
}

fn make_row(luid: NET_LUID_LH, prefix: Prefix) -> MIB_IPFORWARD_ROW2 {
    let mut row = MIB_IPFORWARD_ROW2::default();
    // SAFETY: this is an initialized, writable MIB row.
    unsafe { InitializeIpForwardEntry(&mut row) };
    row.InterfaceLuid = luid;
    row.DestinationPrefix.Prefix = crate::routes::socket_address(prefix.address);
    row.DestinationPrefix.PrefixLength = prefix.length;
    row.SitePrefixLength = prefix.length;
    let gateway = if prefix.address.is_ipv4() {
        IPV4_GATEWAY
    } else {
        IPV6_GATEWAY
    };
    row.NextHop = crate::routes::socket_address(gateway.parse().unwrap());
    row.ValidLifetime = TTL;
    row.PreferredLifetime = TTL;
    row.Metric = 0;
    row.Protocol = MIB_IPPROTO_NETMGMT;
    row.Immortal = false;
    row
}

fn routes(ipv6: bool, only: &[IpAddr]) -> io::Result<Vec<Prefix>> {
    if only.len() > 16
        || only.iter().any(|ip| {
            ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() || (ip.is_ipv6() && !ipv6)
        })
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid scoped TUN destinations",
        ));
    }
    if !only.is_empty() {
        let mut unique = only.to_vec();
        unique.sort_unstable();
        unique.dedup();
        return Ok(unique
            .into_iter()
            .map(|address| Prefix {
                length: if address.is_ipv4() { 32 } else { 128 },
                address,
            })
            .collect());
    }
    let mut prefixes = vec!["0.0.0.0", "128.0.0.0"];
    if ipv6 {
        prefixes.extend(["::", "8000::"]);
    }
    Ok(prefixes
        .into_iter()
        .map(|address| Prefix {
            address: address.parse().unwrap(),
            length: 1,
        })
        .collect())
}

fn owned_interface(journal: &Journal) -> io::Result<Option<NET_LUID_LH>> {
    if !valid_alias(&journal.alias) || journal.guid == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid Wintun journal identity",
        ));
    }
    let guid = GUID::from_u128(journal.guid);
    let mut luid = NET_LUID_LH::default();
    // SAFETY: this lookup uses the durable GUID written before mutations.
    let status = unsafe { ConvertInterfaceGuidToLuid(&guid, &mut luid) };
    if absent(status) || status == ERROR_INVALID_PARAMETER {
        return Ok(None);
    }
    check(status)?;
    Ok(Some(luid))
}

fn set_dns(journal: &Journal, enable: bool) -> io::Result<()> {
    for ipv6 in [false, true].into_iter().filter(|&v6| !v6 || journal.ipv6) {
        let mut text: Vec<u16> = (if !enable {
            ""
        } else if ipv6 {
            IPV6_GATEWAY
        } else {
            IPV4_GATEWAY
        })
        .encode_utf16()
        .chain([0])
        .collect();
        let mut flags = DNS_SETTING_NAMESERVER;
        if ipv6 {
            flags |= DNS_SETTING_IPV6;
        }
        let settings = DNS_INTERFACE_SETTINGS {
            Version: DNS_INTERFACE_SETTINGS_VERSION1,
            Flags: u64::from(flags),
            NameServer: PWSTR(text.as_mut_ptr()),
            ..Default::default()
        };
        // SAFETY: the settings and NUL-terminated address live through the call.
        check(unsafe { SetInterfaceDnsSettings(GUID::from_u128(journal.guid), &settings) })?;
    }
    Ok(())
}

/// Reconcile a previous session before accepting any new one.
pub fn recover(path: &Path) -> io::Result<()> {
    let data = match std::fs::read(path) {
        Ok(data) => data,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let journal: Journal = serde_json::from_slice(&data)?;
    clear(path, &journal)
}

fn clear(path: &Path, journal: &Journal) -> io::Result<()> {
    if let Some(luid) = owned_interface(journal)? {
        let mut failure = None;
        for prefix in &journal.routes {
            let mut row = make_row(luid, *prefix);
            // SAFETY: only the exact route key on the journal's verified
            // interface GUID is queried or removed.
            unsafe {
                let status = GetIpForwardEntry2(&mut row);
                if absent(status) {
                    continue;
                }
                if let Err(error) = check(status) {
                    failure = Some(error);
                    continue;
                }
                if !matches_lease(&row) {
                    failure = Some(io::Error::other("route no longer matches VRT lease"));
                    continue;
                }
                let status = DeleteIpForwardEntry2(&row);
                if !absent(status)
                    && let Err(error) = check(status)
                {
                    failure = Some(error);
                }
            }
        }
        if journal.dns
            && let Err(error) = set_dns(journal, false)
        {
            failure = Some(error);
        }
        if let Some(error) = failure {
            return Err(error);
        }
    }
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

impl RouteLease {
    pub fn install(path: &Path, alias: String, ipv6: bool, only: &[IpAddr]) -> io::Result<Self> {
        let (luid, guid, index) =
            interface(&alias)?.ok_or_else(|| io::Error::other("Wintun adapter is missing"))?;
        let journal = Journal {
            alias,
            guid,
            routes: routes(ipv6, only)?,
            dns: only.is_empty(),
            ipv6,
        };
        for prefix in &journal.routes {
            let mut row = make_row(luid, *prefix);
            // SAFETY: query only, with writable storage for the result.
            let status = unsafe { GetIpForwardEntry2(&mut row) };
            if !absent(status) {
                check(status)?;
                return Err(io::Error::other("route on Wintun already exists"));
            }
        }
        let data = serde_json::to_vec(&journal)?;
        let stage = path.with_extension("pending");
        {
            let mut file = std::fs::File::create(&stage)?;
            file.write_all(&data)?;
            file.sync_all()?;
        }
        if path.exists() {
            return Err(io::Error::other(
                "previous route journal has not been recovered",
            ));
        }
        std::fs::rename(stage, path)?;
        let lease = Self {
            journal_path: path.to_owned(),
            journal,
            interface_index: index,
        };
        for prefix in &lease.journal.routes {
            let row = make_row(luid, *prefix);
            // SAFETY: preserves every other route; the journal is committed
            // and this route uses only the new adapter's verified LUID.
            check(unsafe { CreateIpForwardEntry2(&row) })?;
        }
        Ok(lease)
    }

    /// Enable DNS only after the caller has verified Windows selected our routes.
    pub fn activate_dns(&self) -> io::Result<()> {
        if self.journal.dns {
            set_dns(&self.journal, true)?;
        }
        Ok(())
    }

    pub fn refresh(&self) -> io::Result<()> {
        let luid = owned_interface(&self.journal)?
            .ok_or_else(|| io::Error::other("Wintun adapter disappeared"))?;
        for prefix in &self.journal.routes {
            let row = make_row(luid, *prefix);
            let mut current = row;
            // SAFETY: this checks the exact LUID, destination and gateway before renewal.
            check(unsafe { GetIpForwardEntry2(&mut current) })?;
            if !matches_lease(&current) {
                return Err(io::Error::other("route no longer matches VRT lease"));
            }
            // SAFETY: renews only the exact lease rows on the verified adapter.
            check(unsafe { SetIpForwardEntry2(&row) })?;
        }
        Ok(())
    }

    pub fn rollback(&self) -> io::Result<()> {
        clear(&self.journal_path, &self.journal)
    }
}

impl Drop for RouteLease {
    fn drop(&mut self) {
        let _ = self.rollback();
    }
}

fn matches_lease(row: &MIB_IPFORWARD_ROW2) -> bool {
    row.Protocol == MIB_IPPROTO_NETMGMT
        && !row.Immortal
        && row.Metric == 0
        && row.ValidLifetime <= TTL
}
