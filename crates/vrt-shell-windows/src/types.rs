//! Platform-neutral shell types shared by the Windows implementation and the
//! stub used on other platforms. The TUI passes only data and text here: no
//! window handles or Win32 types cross this boundary.

/// VPN session state shown by the tray icon, tooltip and menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayState {
    Offline,
    Connecting,
    Online,
    Disconnecting,
}

/// Localized strings supplied by the TUI so the tray follows the UI language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayLabels {
    pub show: String,
    pub connect: String,
    pub disconnect: String,
    /// Informational menu line for the active node.
    pub active_server: String,
    pub exit: String,
    /// Tooltip text, composed by the TUI: server name plus connection state.
    pub tooltip: String,
}

/// Commands the user can trigger from the notification area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    /// Double click or "Show VRT Connect".
    Show,
    /// Connect / Disconnect from the menu.
    ConnectToggle,
    /// Exit: the client must disconnect and restore the network state.
    Exit,
    /// The terminal window was hidden by minimize-to-tray. The client must stop
    /// repainting a window nobody can see.
    Hidden,
}

#[derive(Debug, thiserror::Error)]
pub enum ShellError {
    #[error("the notification area is available on Windows only")]
    Unsupported,
    #[error("win32 call {call} failed: {source}")]
    Win32 {
        call: &'static str,
        source: std::io::Error,
    },
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

/// Badge colors for the tray icon, taken from the active theme so the tray
/// never repaints the UI in a palette the user did not choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadgeColors {
    /// Connected indicator.
    pub online: [u8; 3],
    /// Connecting or disconnecting indicator.
    pub pending: [u8; 3],
    /// Disconnected indicator.
    pub offline: [u8; 3],
    /// One-pixel ring around the dot, usually the theme background.
    pub outline: [u8; 3],
}
