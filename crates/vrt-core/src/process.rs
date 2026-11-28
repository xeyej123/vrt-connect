use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::process::{Child, Command};

#[derive(Debug, thiserror::Error)]
pub enum ProcessError {
    #[error("core binary not found at {0}")]
    NotFound(PathBuf),
    #[error("failed to spawn {path}: {source}")]
    Spawn {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("core exited immediately with code {code:?}")]
    EarlyExit {
        code: Option<i32>,
        stderr_tail: String,
    },
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

/// A supervised core process. Kill-on-drop guards against orphaned tunnels.
pub struct CoreProcess {
    child: Child,
    #[cfg(windows)]
    _job: vrt_network_windows::job::ProcessJob,
    pub exe: PathBuf,
    log_path: Option<PathBuf>,
}

impl CoreProcess {
    /// Spawn a core with the given config file. Logs go to `log_path` (append).
    /// Waits briefly and verifies the process is still alive before returning.
    pub async fn spawn(
        exe: &Path,
        args: &[&str],
        workdir: &Path,
        log_path: &Path,
    ) -> Result<Self, ProcessError> {
        Self::spawn_inner(exe, args, workdir, Some(log_path), None).await
    }

    pub(crate) async fn spawn_with_config(
        exe: &Path,
        args: &[&str],
        workdir: &Path,
        config: &[u8],
    ) -> Result<Self, ProcessError> {
        Self::spawn_inner(exe, args, workdir, None, Some(config)).await
    }

    async fn spawn_inner(
        exe: &Path,
        args: &[&str],
        workdir: &Path,
        log_path: Option<&Path>,
        config: Option<&[u8]>,
    ) -> Result<Self, ProcessError> {
        if !exe.is_file() {
            return Err(ProcessError::NotFound(exe.to_path_buf()));
        }
        let mut cmd = Command::new(exe);
        cmd.args(args)
            .current_dir(workdir)
            .stdin(if config.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .kill_on_drop(true);
        if let Some(path) = log_path {
            if let Some(parent) = path.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            let log = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)?;
            cmd.stderr(log.try_clone()?).stdout(log);
        } else {
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
        }
        #[cfg(windows)]
        let job = {
            // CREATE_NO_WINDOW: cores must never pop a console window.
            cmd.creation_flags(0x0800_0000);
            vrt_network_windows::job::ProcessJob::new()?
        };
        let child = cmd.spawn().map_err(|e| ProcessError::Spawn {
            path: exe.to_path_buf(),
            source: e,
        })?;
        #[cfg(windows)]
        if let Err(error) = job.attach(&child) {
            let mut child = child;
            let _ = child.kill().await;
            return Err(error.into());
        }
        let mut proc = Self {
            child,
            #[cfg(windows)]
            _job: job,
            exe: exe.to_path_buf(),
            log_path: log_path.map(Path::to_path_buf),
        };
        // Release the configuration only after attaching the child to the job.
        // Dropping the write end at the end of this scope sends EOF to the core.
        if let Some(config) = config {
            let mut stdin = proc
                .child
                .stdin
                .take()
                .ok_or_else(|| std::io::Error::other("no core input pipe"))?;
            tokio::time::timeout(Duration::from_secs(5), stdin.write_all(config))
                .await
                .map_err(|_| {
                    std::io::Error::new(std::io::ErrorKind::TimedOut, "core config input timed out")
                })??;
        }
        // Give the core a moment to fail on bad config / port conflicts.
        tokio::time::sleep(Duration::from_millis(400)).await;
        if let Some(status) = proc.child.try_wait()? {
            let tail = proc.log_tail(2048);
            return Err(ProcessError::EarlyExit {
                code: status.code(),
                stderr_tail: tail,
            });
        }
        Ok(proc)
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Terminate and confirm the process has exited before reporting success.
    pub async fn stop(&mut self) -> Result<(), ProcessError> {
        if self.is_running() {
            self.child.start_kill()?;
        }
        tokio::time::timeout(Duration::from_secs(5), self.child.wait())
            .await
            .map_err(|_| {
                std::io::Error::new(std::io::ErrorKind::TimedOut, "core did not exit")
            })??;
        Ok(())
    }

    pub fn log_tail(&self, bytes: usize) -> String {
        self.log_path
            .as_deref()
            .map_or_else(String::new, |path| read_log_tail(path, bytes))
    }
}

fn read_log_tail(path: &Path, bytes: usize) -> String {
    let Ok(data) = std::fs::read(path) else {
        return String::new();
    };
    let start = data.len().saturating_sub(bytes);
    let slice = &data[start..];
    // Strip ANSI color escapes cores emit even into files.
    let text = String::from_utf8_lossy(slice);
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for c2 in chars.by_ref() {
                    if c2.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ansi_stripped_from_tail() {
        let dir = std::env::temp_dir().join("vrt-proc-test");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("ansi.log");
        std::fs::write(&p, "\x1b[31mERROR\x1b[0m plain\n").unwrap();
        assert_eq!(read_log_tail(&p, 1024), "ERROR plain\n");
    }

    #[tokio::test]
    async fn missing_binary_errors() {
        let r = CoreProcess::spawn(
            Path::new("Z:/nonexistent/core.exe"),
            &[],
            Path::new("."),
            Path::new("Z:/nonexistent/log.txt"),
        )
        .await;
        assert!(matches!(r, Err(ProcessError::NotFound(_))));
    }
}
