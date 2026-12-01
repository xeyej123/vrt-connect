use crate::NetError;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessInfo {
    pub pid: u32,
    pub parent_pid: u32,
    pub name: String,
    /// Full image path when queryable; None for protected processes.
    pub path: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ProcessLineage {
    /// Starts with the requested process and then walks toward the root.
    pub processes: Vec<ProcessInfo>,
    pub end: LineageEnd,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LineageEnd {
    Root,
    Unavailable,
    NotSameProcess,
    Limit,
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, FILETIME,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::core::PWSTR;

    fn wide_to_string(buf: &[u16]) -> String {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }

    pub fn list_processes() -> Result<Vec<ProcessInfo>, NetError> {
        unsafe {
            let snap =
                CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map_err(|e| NetError::WinApi {
                    call: "CreateToolhelp32Snapshot",
                    code: e.code().0 as u32,
                })?;
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut out = Vec::new();
            let mut ok = Process32FirstW(snap, &mut entry).is_ok();
            while ok {
                let pid = entry.th32ProcessID;
                let name = wide_to_string(&entry.szExeFile);
                let path = query_path(pid);
                out.push(ProcessInfo {
                    pid,
                    parent_pid: entry.th32ParentProcessID,
                    name,
                    path,
                });
                ok = Process32NextW(snap, &mut entry).is_ok();
            }
            let _ = CloseHandle(snap);
            Ok(out)
        }
    }

    fn query_path(pid: u32) -> Option<String> {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let r = QueryFullProcessImageNameW(
                h,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            );
            let _ = CloseHandle(h);
            r.ok()?;
            Some(String::from_utf16_lossy(&buf[..len as usize]))
        }
    }

    pub fn process_path(pid: u32) -> Result<String, NetError> {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).map_err(|e| {
                if e.code().0 as u32 == ERROR_ACCESS_DENIED.0 {
                    NetError::AccessDenied(pid)
                } else {
                    NetError::ProcessNotFound(pid)
                }
            })?;
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let r = QueryFullProcessImageNameW(
                h,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            );
            let _ = CloseHandle(h);
            r.map_err(|_| NetError::AccessDenied(pid))?;
            Ok(String::from_utf16_lossy(&buf[..len as usize]))
        }
    }

    pub fn find_processes_by_name(name: &str) -> Result<Vec<ProcessInfo>, NetError> {
        let needle = name.to_lowercase();
        Ok(list_processes()?
            .into_iter()
            .filter(|p| p.name.to_lowercase() == needle)
            .collect())
    }

    /// Inspect currently observable ancestry. A PID from the snapshot is not
    /// trusted without verifying the lifetime of that process instance.
    pub fn process_lineage(pid: u32) -> Result<ProcessLineage, NetError> {
        // SAFETY: this has no arguments or preconditions.
        let captured_before = ticks(unsafe { GetSystemTimePreciseAsFileTime() });
        let snapshot = list_processes()?;
        if !snapshot.iter().any(|p| p.pid == pid) {
            return Err(NetError::ProcessNotFound(pid));
        }
        let mut processes = Vec::new();
        let mut current = pid;
        let mut younger = None;
        let end = loop {
            if current == 0 {
                break LineageEnd::Root;
            }
            if processes.len() == 64 {
                break LineageEnd::Limit;
            }
            let Some(mut process) = snapshot.iter().find(|p| p.pid == current).cloned() else {
                break LineageEnd::Unavailable;
            };
            let Some((created, exited, path)) = identity(current) else {
                break LineageEnd::Unavailable;
            };
            if created > captured_before
                || younger.is_some_and(|child| created >= child || (exited != 0 && exited < child))
            {
                break LineageEnd::NotSameProcess;
            }
            current = process.parent_pid;
            younger = Some(created);
            process.path = Some(path);
            processes.push(process);
        };
        Ok(ProcessLineage { processes, end })
    }

    /// False only when Windows reports no process for the given nonzero PID.
    /// Access-denied and other ambiguous results are treated as occupied.
    pub fn process_id_may_be_in_use(pid: u32) -> bool {
        if pid == 0 {
            return true;
        }
        // SAFETY: OpenProcess takes no pointers and a successful handle is owned.
        unsafe {
            match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                Ok(handle) => {
                    let _ = CloseHandle(handle);
                    true
                }
                Err(error) => error.code() != ERROR_INVALID_PARAMETER.to_hresult(),
            }
        }
    }

    fn ticks(time: FILETIME) -> u64 {
        u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
    }

    fn identity(pid: u32) -> Option<(u64, u64, String)> {
        // SAFETY: the returned HANDLE is owned; all native out pointers below
        // refer to buffers that remain live and large enough for the calls.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let _owned = OwnedHandle::from_raw_handle(handle.0);
            let mut created = FILETIME::default();
            let mut exited = FILETIME::default();
            let mut kernel = FILETIME::default();
            let mut user = FILETIME::default();
            GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user).ok()?;
            let mut path = vec![0u16; 32768];
            let mut size = path.len() as u32;
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(path.as_mut_ptr()),
                &mut size,
            )
            .ok()?;
            let path = String::from_utf16_lossy(&path[..size as usize]);
            Some((ticks(created), ticks(exited), path))
        }
    }
}

#[cfg(windows)]
pub use imp::{
    find_processes_by_name, list_processes, process_id_may_be_in_use, process_lineage, process_path,
};

#[cfg(not(windows))]
pub fn list_processes() -> Result<Vec<ProcessInfo>, NetError> {
    Err(NetError::WinApi {
        call: "CreateToolhelp32Snapshot",
        code: 120,
    })
}

#[cfg(not(windows))]
pub fn process_path(_pid: u32) -> Result<String, NetError> {
    Err(NetError::WinApi {
        call: "QueryFullProcessImageNameW",
        code: 120,
    })
}

#[cfg(not(windows))]
pub fn find_processes_by_name(_name: &str) -> Result<Vec<ProcessInfo>, NetError> {
    Err(NetError::WinApi {
        call: "CreateToolhelp32Snapshot",
        code: 120,
    })
}

/// Walk a supplied PID snapshot. This helper does not establish process
/// identity and must not be used to enforce routing policy.
pub fn parent_chain(processes: &[ProcessInfo], pid: u32, depth: usize) -> Vec<u32> {
    let mut chain = Vec::new();
    let mut cur = pid;
    for _ in 0..depth {
        match processes.iter().find(|p| p.pid == cur) {
            Some(p) if p.parent_pid != 0 && p.parent_pid != cur => {
                chain.push(p.parent_pid);
                cur = p.parent_pid;
            }
            _ => break,
        }
    }
    chain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parent_chain_walks_and_stops() {
        let procs = vec![
            ProcessInfo {
                pid: 10,
                parent_pid: 4,
                name: "a.exe".into(),
                path: None,
            },
            ProcessInfo {
                pid: 4,
                parent_pid: 1,
                name: "b.exe".into(),
                path: None,
            },
            ProcessInfo {
                pid: 1,
                parent_pid: 0,
                name: "c.exe".into(),
                path: None,
            },
        ];
        assert_eq!(parent_chain(&procs, 10, 8), vec![4, 1]);
        assert_eq!(parent_chain(&procs, 10, 1), vec![4]);
        assert!(parent_chain(&procs, 999, 8).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn enumerate_live_processes() {
        let procs = list_processes().unwrap();
        assert!(procs.len() > 10);
        // Our own process must be present with a full path.
        let me = std::process::id();
        let self_info = procs
            .iter()
            .find(|p| p.pid == me)
            .expect("self in snapshot");
        assert!(
            self_info
                .path
                .as_deref()
                .unwrap()
                .to_lowercase()
                .ends_with(".exe")
        );
    }

    #[cfg(windows)]
    #[test]
    fn query_own_path() {
        let p = process_path(std::process::id()).unwrap();
        assert!(p.to_lowercase().ends_with(".exe"));
    }

    #[cfg(windows)]
    #[test]
    fn lineage_identifies_a_real_child_and_parent() {
        use std::process::{Command, Stdio};
        let mut child = Command::new("cmd.exe")
            .args(["/d", "/c", "set /p answer="])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let lineage = process_lineage(child.id());
        let _ = child.kill();
        let _ = child.wait();
        let lineage = lineage.unwrap();
        assert_eq!(lineage.processes[0].pid, child.id());
        assert_eq!(lineage.processes[1].pid, std::process::id());
        assert!(
            lineage.processes[0]
                .path
                .as_ref()
                .unwrap()
                .to_ascii_lowercase()
                .ends_with("\\cmd.exe")
        );
    }

    #[cfg(windows)]
    #[test]
    fn missing_process_errors() {
        assert!(process_path(u32::MAX).is_err());
    }
}
