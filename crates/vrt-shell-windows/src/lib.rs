//! Windows shell integration for VRT Connect.
//!
//! Win32 UI code lives in this crate so the rest of the workspace stays
//! platform-neutral: `vrt-core` keeps orchestration, `vrt-network-windows`
//! keeps privileged network work, and this crate only talks to the shell -
//! the notification area and the terminal window that hosts the TUI.
//!
//! On non-Windows hosts every entry point reports `ShellError::Unsupported`, so
//! the client builds and runs without tray features.

pub mod types;

pub use types::{BadgeColors, ShellError, TrayEvent, TrayLabels, TrayState};

#[cfg(windows)]
mod icon;
#[cfg(windows)]
mod terminal;
#[cfg(windows)]
mod tray;

#[cfg(windows)]
pub use icon::{Badge, icon_size};
#[cfg(windows)]
pub use terminal::{HostKind, TerminalWindow, detect as detect_terminal, in_windows_terminal};
#[cfg(windows)]
pub use tray::{Tray, reveal_running_instance};

/// Render every state icon into `dir` as a BMP. Used by the hidden
/// `vrt tray-preview` diagnostic so the badge is verified by eye.
#[cfg(windows)]
pub fn render_previews(
    dir: &std::path::Path,
    colors: BadgeColors,
) -> std::io::Result<Vec<std::path::PathBuf>> {
    std::fs::create_dir_all(dir)?;
    let size = icon::icon_size();
    let mut written = Vec::new();
    for badge in Badge::ALL {
        let name = match badge {
            Badge::None => "brand",
            Badge::Offline => "offline",
            Badge::Pending => "pending",
            Badge::Online => "online",
        };
        let path = dir.join(format!("{name}.bmp"));
        icon::dump_bmp(&path, size, badge, colors);
        written.push(path);
    }
    Ok(written)
}

#[cfg(not(windows))]
mod stub {
    use super::*;

    /// Notification area control is a Windows feature. The same calls are
    /// available so the client does not need per-platform branches.
    pub struct Tray;

    impl Tray {
        pub fn spawn(
            _labels: TrayLabels,
            _colors: BadgeColors,
            _minimize_to_tray: bool,
        ) -> Result<(Self, tokio::sync::mpsc::UnboundedReceiver<TrayEvent>), ShellError> {
            Err(ShellError::Unsupported)
        }

        pub fn set_state(&self, _state: TrayState) -> bool {
            false
        }

        pub fn set_labels(&self, _labels: TrayLabels, _colors: BadgeColors) {}

        pub fn set_target(&self, _window: Option<isize>) {}

        pub fn set_minimize_to_tray(&self, _enabled: bool) {}

        pub fn hide(&self) -> bool {
            false
        }

        pub fn show(&self) -> bool {
            false
        }

        pub fn is_hidden(&self) -> bool {
            false
        }

        pub fn shutdown(&mut self) {}
    }

    pub fn reveal_running_instance() -> bool {
        false
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum HostKind {
        ConsoleHost,
        WindowsTerminal,
    }

    #[derive(Debug, Clone, Copy)]
    pub struct TerminalWindow;

    impl TerminalWindow {
        pub fn kind(&self) -> HostKind {
            HostKind::ConsoleHost
        }

        pub fn raw(&self) -> isize {
            0
        }

        pub fn is_valid(&self) -> bool {
            false
        }

        pub fn is_hidden(&self) -> bool {
            false
        }
    }

    pub fn detect_terminal() -> Option<TerminalWindow> {
        None
    }

    pub fn in_windows_terminal() -> bool {
        false
    }
}

#[cfg(not(windows))]
pub use stub::{
    HostKind, TerminalWindow, Tray, detect_terminal, in_windows_terminal, reveal_running_instance,
};
