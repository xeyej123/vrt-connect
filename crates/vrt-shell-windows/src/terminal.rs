//! Finds the window that hosts the VRT terminal so the tray can hide and
//! restore it. Both supported hosts are handled: the classic console host owns a
//! visible window of its own, while Windows Terminal keeps the console's
//! pseudoconsole window invisible and shows a frame window in another process.
//!
//! Only read-only window queries are used here; `ShowWindow` is called by the
//! tray. Nothing in this module touches processes, routes or the VPN session.

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Console::GetConsoleWindow;
use windows::Win32::System::Threading::{
    PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowTextW, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
};

/// Which terminal host owns the window. Reported so the client can explain when
/// a host cannot be controlled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKind {
    ConsoleHost,
    WindowsTerminal,
}

/// A top-level window that hosts the VRT terminal.
#[derive(Debug, Clone, Copy)]
pub struct TerminalWindow {
    raw: isize,
    kind: HostKind,
}

impl TerminalWindow {
    pub fn kind(&self) -> HostKind {
        self.kind
    }

    pub fn raw(&self) -> isize {
        self.raw
    }

    /// The window still exists. Terminal hosts recreate windows after a restart.
    pub fn is_valid(&self) -> bool {
        self.raw != 0 && unsafe { IsWindow(Some(HWND(self.raw as *mut _))).as_bool() }
    }

    pub fn is_hidden(&self) -> bool {
        self.is_valid() && !unsafe { IsWindowVisible(HWND(self.raw as *mut _)).as_bool() }
    }
}

const CONSOLE_CLASS: &str = "ConsoleWindowClass";
const TERMINAL_FRAME_CLASS: &str = "CASCADIA_HOSTING_WINDOW_CLASS";
const TERMINAL_PROCESS: &str = "windowsterminal.exe";
/// The window launcher titles the VRT tab with this marker.
const TITLE_MARKER: &str = "VRT Connect";

fn class_name(window: HWND) -> String {
    let mut buffer = [0u16; 256];
    let length = unsafe { GetClassNameW(window, &mut buffer) };
    if length <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..length as usize])
}

fn window_title(window: HWND) -> String {
    let mut buffer = [0u16; 512];
    let length = unsafe { GetWindowTextW(window, &mut buffer) };
    if length <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..length as usize])
}

fn process_name(window: HWND) -> String {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut pid));
    }
    if pid == 0 {
        return String::new();
    }
    let Ok(handle) = (unsafe {
        windows::Win32::System::Threading::OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            pid,
        )
    }) else {
        return String::new();
    };
    let mut buffer = [0u16; 512];
    let mut length = buffer.len() as u32;
    let name = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            windows::core::PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
        .map(|_| String::from_utf16_lossy(&buffer[..length as usize]))
    };
    unsafe {
        let _ = windows::Win32::Foundation::CloseHandle(handle);
    }
    name.unwrap_or_default()
}

struct Found {
    window: Option<isize>,
    kind: Option<HostKind>,
}

unsafe extern "system" fn enumerate(window: HWND, lparam: LPARAM) -> windows::core::BOOL {
    unsafe {
        let visible = IsWindowVisible(window).as_bool();
        let Some(found) = (lparam.0 as *mut Found).as_mut() else {
            return true.into();
        };
        if found.window.is_some() || !visible {
            return true.into();
        }
        let title = window_title(window);
        if !title.contains(TITLE_MARKER) {
            return true.into();
        }
        // Only the terminal frame is a hide target: the console's own pseudoconsole
        // window is already invisible, so hiding it would change nothing.
        if class_name(window) == TERMINAL_FRAME_CLASS
            && process_name(window)
                .to_lowercase()
                .ends_with(TERMINAL_PROCESS)
        {
            found.window = Some(window.0 as isize);
            found.kind = Some(HostKind::WindowsTerminal);
        }
        true.into()
    }
}

/// Locate the window the user actually sees for this terminal session.
pub fn detect() -> Option<TerminalWindow> {
    let console = unsafe { GetConsoleWindow() };
    if console.is_invalid() || console.0.is_null() {
        return None;
    }
    // Classic console host: the attached window is the visible one.
    if class_name(console) == CONSOLE_CLASS && unsafe { IsWindowVisible(console).as_bool() } {
        return Some(TerminalWindow {
            raw: console.0 as isize,
            kind: HostKind::ConsoleHost,
        });
    }
    // Windows Terminal: match its frame window by class, process and title.
    let mut found = Found {
        window: None,
        kind: None,
    };
    unsafe {
        let _ = EnumWindows(Some(enumerate), LPARAM(&mut found as *mut Found as isize));
    }
    found.window.map(|raw| TerminalWindow {
        raw,
        kind: found.kind.unwrap_or(HostKind::WindowsTerminal),
    })
}

/// True when this process was started inside Windows Terminal.
pub fn in_windows_terminal() -> bool {
    std::env::var_os("WT_SESSION").is_some()
}
