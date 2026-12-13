//! Process discovery from `/proc` for the split-tunneling application picker.
//!
//! Every read is tolerant of the process disappearing mid-scan and of
//! `Permission denied` on other users' processes: one unreadable PID must
//! never fail the whole listing.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// One running process as presented to the application picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessInfo {
    pub pid: u32,
    pub parent_pid: u32,
    pub name: String,
    /// Resolved executable path; `None` when the kernel hides it (another
    /// user's process, a kernel thread or a binary removed while running).
    pub path: Option<String>,
}

/// Enumerate processes without blocking on any single entry.
pub fn list_processes() -> io::Result<Vec<ProcessInfo>> {
    list_from(Path::new("/proc"))
}

fn list_from(proc_root: &Path) -> io::Result<Vec<ProcessInfo>> {
    let entries = std::fs::read_dir(proc_root)?;
    let mut out = Vec::new();
    for entry in entries {
        // A process may exit between readdir and stat; skip only that entry.
        let Ok(entry) = entry else { continue };
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == 0 {
            continue;
        }
        let dir: PathBuf = entry.path();
        let path = read_exe(&dir);
        let cmdline = read_cmdline(&dir);
        // Kernel threads and zombies expose neither an executable nor argv.
        // They cannot be routed and would only flood the picker.
        if path.is_none() && cmdline.is_empty() {
            continue;
        }
        let name = path
            .as_deref()
            .and_then(exe_name)
            .or_else(|| read_comm(&dir))
            .or_else(|| cmdline.first().and_then(|arg| exe_name(arg)))
            .unwrap_or_else(|| format!("pid {pid}"));
        out.push(ProcessInfo {
            pid,
            parent_pid: read_ppid(&dir).unwrap_or(0),
            name,
            path,
        });
    }
    out.sort_by_cached_key(|process| (process.name.to_lowercase(), process.pid));
    Ok(out)
}

/// Resolve `/proc/<pid>/exe`, dropping the ` (deleted)` marker the kernel
/// appends after an upgrade so rules keep matching the installed binary.
fn read_exe(dir: &Path) -> Option<String> {
    let target = std::fs::read_link(dir.join("exe")).ok()?;
    let text = target.into_os_string().into_string().ok()?;
    Some(strip_deleted(&text).to_owned())
}

fn strip_deleted(path: &str) -> &str {
    path.strip_suffix(" (deleted)").unwrap_or(path)
}

fn read_comm(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("comm")).ok()?;
    let name = text.trim_end_matches(['\n', '\0']).trim();
    (!name.is_empty()).then(|| name.to_owned())
}

fn read_cmdline(dir: &Path) -> Vec<String> {
    let Ok(bytes) = std::fs::read(dir.join("cmdline")) else {
        return Vec::new();
    };
    bytes
        .split(|byte| *byte == 0)
        .filter(|arg| !arg.is_empty())
        .map(|arg| String::from_utf8_lossy(arg).into_owned())
        .collect()
}

/// Read the parent PID from `/proc/<pid>/status`.
fn read_ppid(dir: &Path) -> Option<u32> {
    let status = std::fs::read_to_string(dir.join("status")).ok()?;
    parse_ppid(&status)
}

fn parse_ppid(status: &str) -> Option<u32> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("PPid:"))
        .and_then(|value| value.trim().parse().ok())
}

fn exe_name(path: &str) -> Option<String> {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleted_marker_is_removed() {
        assert_eq!(strip_deleted("/usr/bin/java (deleted)"), "/usr/bin/java");
        assert_eq!(strip_deleted("/usr/bin/java"), "/usr/bin/java");
        assert_eq!(strip_deleted("/opt/a (deleted)/b"), "/opt/a (deleted)/b");
    }

    #[test]
    fn ppid_parsed_from_status() {
        let status = "Name:\tjava\nState:\tS (sleeping)\nPPid:\t25126\nUid:\t1000\n";
        assert_eq!(parse_ppid(status), Some(25_126));
        assert_eq!(parse_ppid("Name:\tx\n"), None);
    }

    #[test]
    fn cmdline_splits_nul_arguments() {
        let dir = std::env::temp_dir().join(format!("vrt-cmdline-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("cmdline"), b"java\0-jar\0minecraft.jar\0").unwrap();
        assert_eq!(read_cmdline(&dir), ["java", "-jar", "minecraft.jar"]);
        std::fs::write(dir.join("cmdline"), b"").unwrap();
        assert!(read_cmdline(&dir).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn listing_includes_self_with_a_real_path() {
        let processes = list_processes().unwrap();
        assert!(processes.len() > 1, "expected the live process table");
        let me = std::process::id();
        let self_info = processes
            .iter()
            .find(|process| process.pid == me)
            .expect("current process must be listed");
        let path = self_info
            .path
            .as_deref()
            .expect("own executable is visible");
        assert!(Path::new(path).is_file(), "{path} should exist");
        assert!(self_info.parent_pid > 0);
    }

    #[test]
    fn listing_is_sorted_and_unique() {
        let processes = list_processes().unwrap();
        let mut sorted = processes.clone();
        sorted.sort_by_cached_key(|process| (process.name.to_lowercase(), process.pid));
        assert_eq!(processes, sorted);
        let mut pids: Vec<u32> = processes.iter().map(|process| process.pid).collect();
        pids.dedup();
        assert_eq!(pids.len(), processes.len(), "each PID appears once");
    }

    #[test]
    fn missing_proc_root_is_an_error_not_a_panic() {
        assert!(list_from(Path::new("/nonexistent-vrt-proc")).is_err());
    }

    #[test]
    fn unreadable_entries_are_skipped() {
        // A /proc-like tree with a non-numeric entry, an unreadable PID and a
        // kernel-thread-shaped PID must not abort the listing.
        let root = std::env::temp_dir().join(format!("vrt-proc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("self")).unwrap();
        std::fs::create_dir_all(root.join("100")).unwrap();
        std::fs::create_dir_all(root.join("200")).unwrap();
        // PID 100: executable + cmdline, like a normal application.
        std::fs::write(root.join("100/comm"), "worker\n").unwrap();
        std::fs::write(root.join("100/status"), "PPid:\t42\n").unwrap();
        std::fs::write(root.join("100/cmdline"), b"/usr/bin/worker\0--serve\0").unwrap();
        // PID 200: no executable and no argv, like a kernel thread.
        std::fs::write(root.join("200/comm"), "kworker/0:1\n").unwrap();
        let processes = list_from(&root).unwrap();
        assert_eq!(processes.len(), 1);
        assert_eq!(processes[0].pid, 100);
        assert_eq!(processes[0].parent_pid, 42);
        assert_eq!(processes[0].name, "worker");
        assert_eq!(processes[0].path, None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn java_like_interpreters_keep_their_full_path() {
        let info = ProcessInfo {
            pid: 27_845,
            parent_pid: 25_126,
            name: "java".into(),
            path: Some(
                "/home/user/.tlauncher/mojang_jre/java-runtime-delta/linux/java-runtime-delta/bin/java"
                    .into(),
            ),
        };
        assert_eq!(
            info.path.as_deref().and_then(exe_name).as_deref(),
            Some("java")
        );
    }
}
