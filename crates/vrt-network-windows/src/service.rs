//! Local SCM service and its authenticated, versioned control pipe.
use std::ffi::OsString;
use std::io;
use std::net::IpAddr;
use std::os::windows::io::AsRawHandle;
use std::pin::Pin;
use std::sync::OnceLock;
use std::time::Duration;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::windows::named_pipe::{NamedPipeClient, NamedPipeServer, ServerOptions};
use tokio::sync::watch;
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY, ERROR_SERVICE_ALREADY_RUNNING, HANDLE, HLOCAL, LocalFree,
};
use windows::Win32::Security::{
    Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW, PSECURITY_DESCRIPTOR,
    SECURITY_ATTRIBUTES,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_MODE, OPEN_EXISTING,
    SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
};
use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::UI::{
    Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW},
    WindowsAndMessaging::SW_HIDE,
};
use windows::core::PCWSTR;
use windows_service::service::{
    ServiceAccess, ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState,
    ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use windows_service::{define_windows_service, service_dispatcher};

pub const NAME: &str = "VRTConnectTunnel";
const PIPE: &str = r"\\.\pipe\VRTConnectTunnel-v1";
const PROTOCOL: u8 = 1;
// SYNCHRONIZE | FILE_READ_ATTRIBUTES | FILE_WRITE_DATA | FILE_READ_DATA.
const CLIENT_ACCESS: u32 = 0x0010_0083;
const MAX_FRAME: usize = 64 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);
static OWNER: OnceLock<String> = OnceLock::new();
pub type SessionFuture<T> = Pin<Box<dyn Future<Output = io::Result<T>> + Send>>;
pub type StartTunnel = fn(TunnelRequest) -> SessionFuture<Box<dyn TunnelSession>>;
static START: OnceLock<StartTunnel> = OnceLock::new();

pub trait TunnelSession: Send {
    fn status(&self) -> TunnelReady;
    fn refresh(&mut self) -> io::Result<()>;
    fn stop(self: Box<Self>) -> SessionFuture<()>;
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TunnelRequest {
    pub profile: vrt_protocols::ServerProfile,
    pub dns: vrt_config::DnsMode,
    pub doh_server: String,
    pub split: vrt_config::SplitMode,
    pub rules: Vec<vrt_config::SplitRule>,
    #[serde(
        default,
        skip_serializing_if = "vrt_config::DomainRouting::is_disabled"
    )]
    pub domain_routing: vrt_config::DomainRouting,
    pub ipv6: bool,
    pub mtu: u32,
    pub scoped: Vec<IpAddr>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub probe_diagnostics: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bypass_local_network: bool,
}

#[derive(Serialize, Deserialize)]
pub struct TunnelReady {
    pub pid: u32,
    pub interface_index: u32,
    pub metrics_port: u16,
    pub metrics_secret: String,
    /// Set only by a service that applied the requested local-network bypass.
    #[serde(default)]
    pub local_bypass: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Request {
    Preflight,
    Tunnel(Box<TunnelRequest>),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Message<T> {
    version: u8,
    body: T,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preflight {
    pub service_pid: u32,
    pub interface_index: Option<u32>,
    pub dns_servers: Option<Vec<String>>,
}

pub fn dispatch(owner_sid: String, start: StartTunnel) -> io::Result<()> {
    validate_sid(&owner_sid)?;
    OWNER
        .set(owner_sid)
        .map_err(|_| io::Error::other("dispatcher already initialized"))?;
    START
        .set(start)
        .map_err(|_| io::Error::other("dispatcher already initialized"))?;
    service_dispatcher::start(NAME, service_main_ffi).map_err(io::Error::other)
}

define_windows_service!(service_main_ffi, service_main);

fn service_main(_: Vec<OsString>) {
    let (stop_tx, stop_rx) = watch::channel(false);
    let Ok(handle) = service_control_handler::register(NAME, move |control| match control {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            stop_tx.send_replace(true);
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    }) else {
        return;
    };
    let status = |state, controls, error| ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: controls,
        exit_code: ServiceExitCode::Win32(error),
        checkpoint: 0,
        wait_hint: Duration::ZERO,
        process_id: None,
    };
    let result = (|| -> io::Result<()> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        runtime.block_on(async {
            crate::route_lease::recover(&journal_path()?)?;
            let pipe = server(
                PIPE,
                OWNER
                    .get()
                    .ok_or_else(|| io::Error::other("no service owner"))?,
            )?;
            handle
                .set_service_status(status(
                    ServiceState::Running,
                    ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
                    0,
                ))
                .map_err(io::Error::other)?;
            serve(pipe, stop_rx).await
        })
    })();
    let _ = handle.set_service_status(status(
        ServiceState::Stopped,
        ServiceControlAccept::empty(),
        if result.is_ok() { 0 } else { 13 },
    ));
}

pub fn journal_path() -> io::Result<std::path::PathBuf> {
    let exe = std::env::current_exe()?;
    let directory = exe
        .parent()
        .ok_or_else(|| io::Error::other("no service installation directory"))?;
    let expected = std::path::PathBuf::from(
        std::env::var_os("ProgramFiles")
            .ok_or_else(|| io::Error::other("ProgramFiles is unavailable"))?,
    )
    .join("VRT Connect Service");
    if !directory
        .to_string_lossy()
        .eq_ignore_ascii_case(&expected.to_string_lossy())
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "install the service in its protected Program Files directory",
        ));
    }
    Ok(directory.join("routes.json"))
}

fn validate_sid(sid: &str) -> io::Result<()> {
    let mut elements = sid.split('-');
    if elements.next() != Some("S") || elements.next() != Some("1") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid owner SID",
        ));
    }
    let numbers: Vec<_> = elements.collect();
    if numbers.len() < 3
        || numbers.len() > 16
        || numbers
            .iter()
            .any(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid owner SID",
        ));
    }
    Ok(())
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn server(name: &str, owner_sid: &str) -> io::Result<NamedPipeServer> {
    validate_sid(owner_sid)?;
    // Do not grant FILE_CREATE_PIPE_INSTANCE, which GENERIC_WRITE includes.
    let sddl = wide(&format!(
        "D:P(A;;GA;;;SY)(A;;0x{CLIENT_ACCESS:x};;;{owner_sid})"
    ));
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: SDDL is NUL-terminated and descriptor is a writable out pointer.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl.as_ptr()),
            1,
            &mut descriptor,
            None,
        )
    }
    .map_err(io::Error::other)?;
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
    };
    // SAFETY: attributes and the allocated descriptor live until CreateNamedPipeW returns.
    let pipe = unsafe {
        ServerOptions::new()
            .first_pipe_instance(true)
            .reject_remote_clients(true)
            .max_instances(1)
            .create_with_security_attributes_raw(name, std::ptr::from_mut(&mut attributes).cast())
    };
    // SAFETY: Windows allocated the descriptor with LocalAlloc.
    unsafe { LocalFree(Some(HLOCAL(descriptor.0))) };
    pipe
}

fn connect(name: &str, expected_pid: u32) -> io::Result<NamedPipeClient> {
    let name = wide(name);
    // SAFETY: the pipe path is NUL-terminated and no pointers escape this call.
    // Identification-only QoS prevents a pipe server from impersonating the client.
    let raw = unsafe {
        CreateFileW(
            PCWSTR(name.as_ptr()),
            CLIENT_ACCESS,
            FILE_SHARE_MODE(0),
            None,
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED
                | FILE_FLAGS_AND_ATTRIBUTES(SECURITY_SQOS_PRESENT.0 | SECURITY_IDENTIFICATION.0),
            None,
        )
    }
    .map_err(|error| {
        let kind = if error.code() == ERROR_PIPE_BUSY.to_hresult() {
            io::ErrorKind::WouldBlock
        } else {
            io::ErrorKind::Other
        };
        io::Error::new(kind, format!("opening service pipe: {error}"))
    })?;
    // SAFETY: this transfers the owned, overlapped handle to Tokio.
    let pipe = unsafe { NamedPipeClient::from_raw_handle(raw.0) }?;
    let mut actual_pid = 0;
    // SAFETY: the handle is live and actual_pid is writable.
    unsafe { GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &mut actual_pid) }
        .map_err(|error| io::Error::other(format!("reading pipe server identity: {error}")))?;
    if actual_pid != expected_pid || actual_pid == 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "pipe server does not match the SCM service",
        ));
    }
    Ok(pipe)
}

fn scm_error(error: windows_service::Error) -> io::Error {
    match error {
        windows_service::Error::Winapi(error) => error,
        error => io::Error::other(error),
    }
}

fn open_service(access: ServiceAccess) -> io::Result<windows_service::service::Service> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(scm_error)?;
    manager.open_service(NAME, access).map_err(scm_error)
}

fn service_pid() -> io::Result<u32> {
    let status = open_service(ServiceAccess::QUERY_STATUS)?
        .query_status()
        .map_err(scm_error)?;
    if status.current_state != ServiceState::Running {
        return Err(io::Error::new(
            io::ErrorKind::NotConnected,
            "VRT tunnel service is stopped",
        ));
    }
    status
        .process_id
        .filter(|pid| *pid != 0)
        .ok_or_else(|| io::Error::other("SCM did not return a service PID"))
}

/// Start the installed service, prompting through Windows only when SCM denies startup.
/// Interactive callers opt in. The TUI and its profile remain unprivileged.
pub async fn ensure_running() -> io::Result<()> {
    tokio::task::spawn_blocking(ensure_running_blocking)
        .await
        .map_err(io::Error::other)?
}

fn ensure_running_blocking() -> io::Result<()> {
    let service = open_service(ServiceAccess::QUERY_STATUS)?;
    match service.query_status().map_err(scm_error)?.current_state {
        ServiceState::Running => return Ok(()),
        ServiceState::StartPending => {}
        ServiceState::Stopped => {
            let result = open_service(ServiceAccess::START)
                .and_then(|service| service.start::<&str>(&[]).map_err(scm_error));
            match result {
                Ok(()) => {}
                Err(error)
                    if error.raw_os_error() == Some(ERROR_SERVICE_ALREADY_RUNNING.0 as i32) => {}
                Err(error) if error.raw_os_error() == Some(ERROR_ACCESS_DENIED.0 as i32) => {
                    elevate_service_start()?;
                }
                Err(error) => return Err(error),
            }
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "VRT tunnel service is transitioning",
            ));
        }
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while std::time::Instant::now() < deadline {
        if service.query_status().map_err(scm_error)?.current_state == ServiceState::Running {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "VRT tunnel service did not start",
    ))
}

fn elevate_service_start() -> io::Result<()> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let mut buffer = [0; 260];
    // SAFETY: the buffer is writable and the return value is checked before slicing.
    let length = unsafe { GetSystemDirectoryW(Some(&mut buffer)) } as usize;
    if length == 0 || length >= buffer.len() {
        return Err(io::Error::other("Windows system directory is unavailable"));
    }
    let directory = std::path::PathBuf::from(OsString::from_wide(&buffer[..length]));
    let executable: Vec<_> = directory
        .join("sc.exe")
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let verb = wide("runas");
    let parameters = wide(&format!("start {NAME}"));
    let mut request = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(executable.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        lpDirectory: PCWSTR(buffer.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: NUL-terminated buffers live through the synchronous shell request.
    unsafe { ShellExecuteExW(&mut request) }.map_err(|error| {
        let code = error.code().0 as u32;
        if code & 0xffff_0000 == 0x8007_0000 {
            io::Error::from_raw_os_error((code & 0xffff) as i32)
        } else {
            io::Error::other(error)
        }
    })
}

async fn open_authenticated() -> io::Result<(u32, NamedPipeClient)> {
    let pid = service_pid()?;
    let mut retries = 0;
    let pipe = loop {
        match connect(PIPE, pid) {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock && retries < 20 => {
                retries += 1;
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            result => break result?,
        }
    };
    // Check again after opening the handle to catch a concurrent service restart.
    if service_pid()? != pid {
        return Err(io::Error::new(
            io::ErrorKind::NotConnected,
            "VRT tunnel service restarted",
        ));
    }
    Ok((pid, pipe))
}

pub async fn preflight() -> io::Result<Preflight> {
    let (pid, mut pipe) = open_authenticated().await?;
    with_timeout(async {
        send(&mut pipe, Request::Preflight).await?;
        let status: Preflight = receive(&mut pipe).await?;
        if status.service_pid != pid {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "service status PID mismatch",
            ));
        }
        Ok(status)
    })
    .await
}

pub struct ActiveTunnel {
    pipe: NamedPipeClient,
    pub ready: TunnelReady,
}

pub async fn start_tunnel(request: TunnelRequest) -> io::Result<ActiveTunnel> {
    let (_, mut pipe) = open_authenticated().await?;
    let response: Result<TunnelReady, String> =
        tokio::time::timeout(Duration::from_secs(32), async {
            send(&mut pipe, Request::Tunnel(Box::new(request))).await?;
            receive(&mut pipe).await
        })
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "starting Wintun timed out"))??;
    Ok(ActiveTunnel {
        pipe,
        ready: response.map_err(io::Error::other)?,
    })
}

impl ActiveTunnel {
    pub fn is_running(&self) -> bool {
        self.pipe
            .try_read(&mut [0])
            .is_err_and(|error| error.kind() == io::ErrorKind::WouldBlock)
    }

    pub async fn stop(mut self) -> io::Result<()> {
        tokio::time::timeout(Duration::from_secs(12), async {
            self.pipe.write_u8(1).await?;
            let reply: Result<(), String> = receive(&mut self.pipe).await?;
            reply.map_err(io::Error::other)
        })
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "stopping Wintun timed out"))?
    }
}

async fn serve(mut pipe: NamedPipeServer, mut stop: watch::Receiver<bool>) -> io::Result<()> {
    while !*stop.borrow() {
        tokio::select! {
            _ = stop.changed() => break,
            connected = pipe.connect() => connected?,
        }
        let request = tokio::select! {
            _ = stop.changed() => break,
            request = with_timeout(receive::<Request>(&mut pipe)) => request,
        };
        match request {
            Ok(Request::Preflight) => {
                let _ = with_timeout(async {
                    let status = Preflight {
                        service_pid: std::process::id(),
                        interface_index: crate::default_route_interface("8.8.8.8".parse().unwrap())
                            .ok(),
                        dns_servers: crate::system_dns_servers().ok(),
                    };
                    send(&mut pipe, status).await?;
                    // DisconnectNamedPipe discards unread bytes. Wait for the
                    // client to consume the response and close its handle.
                    let _ = pipe.read_u8().await;
                    Ok(())
                })
                .await;
            }
            Ok(Request::Tunnel(request)) => {
                if let Some(start) = START.get() {
                    let _ = run_tunnel(&mut pipe, stop.clone(), start, *request).await;
                }
            }
            Err(_) => {}
        }
        // Keep the original instance open for the entire service lifetime.
        pipe.disconnect()?;
    }
    Ok(())
}

async fn run_tunnel(
    pipe: &mut NamedPipeServer,
    mut stop: watch::Receiver<bool>,
    start: &StartTunnel,
    request: TunnelRequest,
) -> io::Result<()> {
    let mut session = tokio::select! {
        _ = stop.changed() => return Ok(()),
        _ = pipe.read_u8() => return Ok(()),
        result = start(request) => match result {
            Ok(session) => session,
            Err(error) => {
                with_timeout(async {
                    send(pipe, Err::<TunnelReady, _>(error.to_string())).await?;
                    let _ = pipe.read_u8().await;
                    Ok(())
                }).await?;
                return Ok(());
            }
        }
    };
    if let Err(error) = with_timeout(send(pipe, Ok::<_, String>(session.status()))).await {
        session.stop().await?;
        return Err(error);
    }
    let mut upkeep = tokio::time::interval(Duration::from_secs(5));
    let explicit_stop = loop {
        tokio::select! {
            _ = stop.changed() => break false,
            state = pipe.read_u8() => break matches!(state, Ok(1)),
            _ = upkeep.tick() => {
                if session.refresh().is_err() { break false; }
            }
        }
    };
    let result = session.stop().await.map_err(|error| error.to_string());
    if explicit_stop {
        with_timeout(async {
            send(pipe, result).await?;
            let _ = pipe.read_u8().await;
            Ok(())
        })
        .await?;
    }
    Ok(())
}

async fn with_timeout<T>(future: impl Future<Output = io::Result<T>>) -> io::Result<T> {
    tokio::time::timeout(TIMEOUT, future)
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "service IPC timed out"))?
}

async fn send<T: Serialize>(pipe: &mut (impl AsyncWrite + Unpin), body: T) -> io::Result<()> {
    let bytes = serde_json::to_vec(&Message {
        version: PROTOCOL,
        body,
    })?;
    if bytes.len() > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "IPC frame is too large",
        ));
    }
    pipe.write_u32_le(bytes.len() as u32).await?;
    pipe.write_all(&bytes).await
}

async fn receive<T: DeserializeOwned>(pipe: &mut (impl AsyncRead + Unpin)) -> io::Result<T> {
    let size = pipe.read_u32_le().await? as usize;
    if size == 0 || size > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid IPC frame length",
        ));
    }
    let mut buffer = vec![0; size];
    pipe.read_exact(&mut buffer).await?;
    let message: Message<T> = serde_json::from_slice(&buffer)?;
    if message.version != PROTOCOL {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported IPC version",
        ));
    }
    Ok(message.body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn authenticated_local_pipe_round_trip() {
        let who = std::process::Command::new("whoami.exe")
            .args(["/user", "/fo", "csv", "/nh"])
            .output()
            .unwrap();
        assert!(who.status.success());
        let who = String::from_utf8_lossy(&who.stdout);
        let sid = who.trim().trim_end_matches('"').rsplit('"').next().unwrap();
        let pid = std::process::id();
        let name = format!(r"\\.\pipe\VRTConnect-test-{pid}");
        let pipe = server(&name, sid).unwrap();
        assert!(matches!(connect(&name, pid.wrapping_add(1)), Err(error)
            if error.kind() == io::ErrorKind::PermissionDenied));
        drop(pipe);

        let pipe = server(&name, sid).unwrap();
        let (stop, rx) = watch::channel(false);
        let serving = tokio::spawn(serve(pipe, rx));
        let mut client = connect(&name, pid).unwrap();
        let status: Preflight = with_timeout(async {
            send(&mut client, Request::Preflight).await?;
            receive(&mut client).await
        })
        .await
        .unwrap();
        assert_eq!(status.service_pid, pid);
        drop(client);
        stop.send_replace(true);
        serving.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn rejects_oversized_frame_before_reading_payload() {
        let (mut writer, mut reader) = tokio::io::duplex(8);
        writer.write_u32_le(MAX_FRAME as u32 + 1).await.unwrap();
        assert_eq!(
            receive::<Request>(&mut reader).await.err().unwrap().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn owner_cannot_inject_another_access_entry() {
        assert!(validate_sid("S-1-5-21-123-456-789-1001").is_ok());
        assert!(validate_sid("S-1-5-21)(A;;GA;;;WD").is_err());
    }

    #[test]
    fn local_bypass_request_field_round_trips_and_defaults_off() {
        let request = |bypass_local_network| TunnelRequest {
            profile: vrt_protocols::uri::parse_uri("socks://127.0.0.1:1080#p").unwrap(),
            dns: vrt_config::DnsMode::System,
            doh_server: "https://1.1.1.1/dns-query".into(),
            split: vrt_config::SplitMode::Exclude,
            rules: Vec::new(),
            domain_routing: vrt_config::DomainRouting::default(),
            ipv6: true,
            mtu: 9000,
            scoped: Vec::new(),
            probe_diagnostics: false,
            bypass_local_network,
        };
        let off = serde_json::to_string(&request(false)).unwrap();
        assert!(!off.contains("bypass_local_network"));
        let decoded: TunnelRequest = serde_json::from_str(&off).unwrap();
        assert!(!decoded.bypass_local_network);
        let on = serde_json::to_string(&request(true)).unwrap();
        assert!(on.contains(r#""bypass_local_network":true"#));
        let decoded: TunnelRequest = serde_json::from_str(&on).unwrap();
        assert!(decoded.bypass_local_network);

        let ready: TunnelReady = serde_json::from_str(
            r#"{"pid":1,"interface_index":2,"metrics_port":3,"metrics_secret":"s"}"#,
        )
        .unwrap();
        assert!(!ready.local_bypass);
    }
}
