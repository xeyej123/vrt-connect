//! Windows-specific network introspection. Read-only: no routes/adapters are
//! modified here. Privileged mutations belong to the service (stage 5+).

pub mod adapters;
#[cfg(windows)]
pub mod console;
pub mod dns;
#[cfg(windows)]
pub mod job;
pub mod process;
#[cfg(windows)]
pub mod route_lease;
pub mod routes;
#[cfg(windows)]
pub mod service;

pub use adapters::{AdapterInfo, AdapterKind, UnicastAddress, list_adapters};
pub use dns::system_dns_servers;
pub use process::{ProcessInfo, find_processes_by_name, list_processes, process_path};
pub use routes::{Ipv4Route, default_route_interface, list_ipv4_routes};

#[cfg(windows)]
pub fn os_version() -> Option<String> {
    use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
    windows::core::link!("ntdll.dll" "system" fn RtlGetVersion(version: *mut OSVERSIONINFOW) -> i32);
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: the version structure is initialized with its correct size.
    let status = unsafe { RtlGetVersion(&mut version) };
    (status == 0).then(|| {
        format!(
            "{}.{}.{}",
            version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber
        )
    })
}

#[cfg(not(windows))]
pub fn os_version() -> Option<String> {
    None
}

#[derive(Debug, thiserror::Error)]
pub enum NetError {
    #[error("windows api {call} failed: code {code}")]
    WinApi { call: &'static str, code: u32 },
    #[error("process {0} not found")]
    ProcessNotFound(u32),
    #[error("access denied querying process {0}")]
    AccessDenied(u32),
}
#[cfg(windows)]
pub mod dns_guard;
