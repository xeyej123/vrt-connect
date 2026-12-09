//! Native Windows notification-area icon for VRT Connect.
//!
//! One hidden top-level window owned by a dedicated thread receives the tray
//! callback, the system menu commands and the `TaskbarCreated` broadcast that
//! restores the icon after Explorer restarts. The thread blocks in
//! `GetMessageW` - there is no timer, no polling loop and no work while the
//! client is idle.
//!
//! The icon, the VPN state and the running session all belong to the `vrt.exe`
//! process itself, so minimizing to the tray never starts a second core.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Accessibility::{
    HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent, WINEVENTPROC,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CS_HREDRAW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, DispatchMessageW, EVENT_SYSTEM_MINIMIZESTART, GetCursorPos,
    GetMessageW, GetWindowThreadProcessId, HICON, IsWindow, MF_GRAYED, MF_SEPARATOR, MF_STRING,
    MSG, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SW_HIDE,
    SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WM_APP, WM_CLOSE, WM_DESTROY,
    WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_MBUTTONUP, WM_RBUTTONUP, WM_SETTINGCHANGE, WNDCLASSW,
    WS_EX_TOOLWINDOW, WS_POPUP,
};

use crate::icon::{self, Badge};
use crate::types::{BadgeColors, ShellError, TrayEvent, TrayLabels, TrayState};

pub(crate) const WM_TRAY: u32 = WM_APP + 1;
const WM_STATE: u32 = WM_APP + 2;
const WM_TARGET: u32 = WM_APP + 3;
const WM_VISIBILITY: u32 = WM_APP + 4;
const WM_LEAVE: u32 = WM_APP + 5;
const WM_REVEAL: u32 = WM_APP + 6;

const ID_SHOW: usize = 1;
const ID_TOGGLE: usize = 2;
const ID_SERVER: usize = 3;
const ID_EXIT: usize = 4;

const ICON_NONE: usize = 0;
const ICON_OFFLINE: usize = 1;
const ICON_PENDING: usize = 2;
const ICON_ONLINE: usize = 3;

/// One tray per process: the interactive client already holds a singleton
/// mutex, so a second `vrt.exe` cannot reach this code while the first runs.
/// `SetWinEventHook` has no user-data parameter, which is why the callback
/// needs process-wide state rather than a captured pointer.
static SHARED: std::sync::OnceLock<Arc<Shared>> = std::sync::OnceLock::new();
static HOOK: AtomicIsize = AtomicIsize::new(0);

pub(crate) struct Ui {
    labels: TrayLabels,
    state: TrayState,
    colors: BadgeColors,
}

pub(crate) struct Shared {
    /// HWND of the tray window, published by the worker thread.
    pub(crate) window: AtomicIsize,
    /// Terminal window the tray hides and restores.
    target: AtomicIsize,
    /// Window the minimize hook is currently attached to.
    hooked: AtomicIsize,
    minimize_to_tray: AtomicBool,
    hidden: AtomicBool,
    pub(crate) icons: [AtomicIsize; 4],
    pub(crate) ui: std::sync::Mutex<Ui>,
    pub(crate) events: tokio::sync::mpsc::UnboundedSender<TrayEvent>,
}

fn badge_of(state: TrayState) -> Badge {
    match state {
        TrayState::Online => Badge::Online,
        TrayState::Connecting | TrayState::Disconnecting => Badge::Pending,
        TrayState::Offline => Badge::Offline,
    }
}

pub(crate) fn icon_slot(badge: Badge) -> usize {
    match badge {
        Badge::None => ICON_NONE,
        Badge::Offline => ICON_OFFLINE,
        Badge::Pending => ICON_PENDING,
        Badge::Online => ICON_ONLINE,
    }
}

/// The notification-area icon plus the terminal window it controls.
pub struct Tray {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl Tray {
    /// Start the tray thread. The receiver yields menu commands to the caller's
    /// own event loop; nothing here polls.
    pub fn spawn(
        labels: TrayLabels,
        colors: BadgeColors,
        minimize_to_tray: bool,
    ) -> Result<(Self, tokio::sync::mpsc::UnboundedReceiver<TrayEvent>), ShellError> {
        if SHARED.get().is_some() {
            return Err(ShellError::Io(std::io::Error::other(
                "a tray is already running in this process",
            )));
        }
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            window: AtomicIsize::new(0),
            target: AtomicIsize::new(0),
            hooked: AtomicIsize::new(0),
            minimize_to_tray: AtomicBool::new(minimize_to_tray),
            hidden: AtomicBool::new(false),
            icons: std::array::from_fn(|_| AtomicIsize::new(0)),
            ui: std::sync::Mutex::new(Ui {
                labels,
                state: TrayState::Offline,
                colors,
            }),
            events: sender,
        });
        let _ = SHARED.set(Arc::clone(&shared));
        let (ack_sender, ack_receiver) = std::sync::mpsc::channel();
        let thread_shared = Arc::clone(&shared);
        let worker = std::thread::Builder::new()
            .name("vrt-tray".into())
            .spawn(move || {
                let reported = Arc::clone(&thread_shared);
                if let Err(error) = worker(thread_shared, ack_sender) {
                    tracing::warn!(error = %error, "the tray stopped");
                    reported.window.store(0, Ordering::SeqCst);
                }
            })
            .map_err(ShellError::Io)?;
        // Wait for the window so the first update cannot race window creation.
        let created = ack_receiver
            .recv_timeout(std::time::Duration::from_secs(5))
            .map_err(|_| std::io::Error::other("the tray window did not start"))?;
        if !created {
            return Err(ShellError::Io(std::io::Error::other(
                "could not create the tray window",
            )));
        }
        Ok((
            Self {
                shared,
                worker: Some(worker),
            },
            receiver,
        ))
    }

    fn post(&self, message: u32) {
        let window = self.shared.window.load(Ordering::SeqCst);
        if window == 0 {
            return;
        }
        unsafe {
            let _ = PostMessageW(Some(HWND(window as *mut _)), message, WPARAM(0), LPARAM(0));
        }
    }

    /// Update the session state shown by the icon and tooltip.
    pub fn set_state(&self, state: TrayState) -> bool {
        let changed = {
            let mut ui = self.ui();
            let changed = ui.state != state;
            ui.state = state;
            changed
        };
        if changed {
            self.post(WM_STATE);
        }
        changed
    }

    /// Replace the localized strings and theme colors.
    pub fn set_labels(&self, labels: TrayLabels, colors: BadgeColors) {
        {
            let mut ui = self.ui();
            ui.labels = labels;
            ui.colors = colors;
        }
        self.post(WM_STATE);
    }

    pub fn state(&self) -> TrayState {
        self.ui().state
    }

    fn ui(&self) -> std::sync::MutexGuard<'_, Ui> {
        self.shared
            .ui
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Attach the terminal window the tray hides and restores.
    pub fn set_target(&self, window: Option<isize>) {
        self.shared
            .target
            .store(window.unwrap_or(0), Ordering::SeqCst);
        self.post(WM_TARGET);
    }

    pub fn set_minimize_to_tray(&self, enabled: bool) {
        if self.shared.minimize_to_tray.swap(enabled, Ordering::SeqCst) != enabled {
            self.post(WM_TARGET);
        }
    }

    /// Hide the terminal window; the VPN session keeps running.
    pub fn hide(&self) -> bool {
        let target = self.shared.target.load(Ordering::SeqCst);
        if target == 0 {
            return false;
        }
        let window = HWND(target as *mut _);
        let alive = unsafe { IsWindow(Some(window)).as_bool() };
        if !alive {
            self.shared.target.store(0, Ordering::SeqCst);
            return false;
        }
        unsafe {
            let _ = ShowWindow(window, SW_HIDE);
        }
        self.shared.hidden.store(true, Ordering::SeqCst);
        self.post(WM_VISIBILITY);
        true
    }

    /// Bring the existing window back. Never starts a second client.
    pub fn show(&self) -> bool {
        let target = self.shared.target.load(Ordering::SeqCst);
        if target == 0 {
            return false;
        }
        let window = HWND(target as *mut _);
        if unsafe { !IsWindow(Some(window)).as_bool() } {
            return false;
        }
        unsafe {
            // SW_RESTORE clears both the hidden and the minimized state.
            let _ = ShowWindow(window, SW_RESTORE);
            let _ = ShowWindow(window, SW_SHOW);
            let _ = SetForegroundWindow(window);
        }
        self.shared.hidden.store(false, Ordering::SeqCst);
        self.post(WM_VISIBILITY);
        true
    }

    pub fn is_hidden(&self) -> bool {
        self.shared.hidden.load(Ordering::SeqCst)
    }

    /// Remove the icon and stop the thread.
    pub fn shutdown(&mut self) {
        self.post(WM_LEAVE);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub(crate) fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub(crate) fn notify_data(shared: &Shared) -> Option<NOTIFYICONDATAW> {
    let window = shared.window.load(Ordering::SeqCst);
    if window == 0 {
        return None;
    }
    let ui = shared
        .ui
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let handle = shared.icons[icon_slot(badge_of(ui.state))].load(Ordering::SeqCst);
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: HWND(window as *mut _),
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: if handle == 0 {
            HICON::default()
        } else {
            HICON(handle as *mut _)
        },
        ..Default::default()
    };
    // szTip holds 128 UTF-16 units including the terminator: truncate on a
    // character boundary so the string always ends with a NUL.
    let units: Vec<u16> = ui.labels.tooltip.encode_utf16().take(127).collect();
    for (slot, unit) in data.szTip.iter_mut().zip(units.iter()) {
        *slot = *unit;
    }
    data.szTip[units.len()] = 0;
    Some(data)
}

fn refresh_icon(shared: &Shared) {
    if let Some(data) = notify_data(shared) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }
}

/// Build one icon frame per state. Called at startup, on a state change that
/// needs a different badge size only after a DPI change (WM_SETTINGCHANGE).
fn rebuild_icons(shared: &Shared) {
    let colors = shared
        .ui
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .colors;
    let size = icon::icon_size();
    for badge in Badge::ALL {
        let slot = icon_slot(badge);
        if let Some(new) = icon::compose(size, badge, colors) {
            let previous = shared.icons[slot].swap(new.0 as isize, Ordering::SeqCst);
            // The successor exists before the predecessor is released, so the
            // tray never points at a destroyed handle.
            if previous != 0 {
                unsafe {
                    let _ = DestroyIcon(HICON(previous as *mut _));
                }
            }
        }
    }
}

fn clear_icons(shared: &Shared) {
    for slot in &shared.icons {
        let handle = slot.swap(0, Ordering::SeqCst);
        if handle != 0 {
            unsafe {
                let _ = DestroyIcon(HICON(handle as *mut _));
            }
        }
    }
}

fn remove_icon(shared: &Shared) {
    let window = shared.window.load(Ordering::SeqCst);
    if window == 0 {
        return;
    }
    let data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: HWND(window as *mut _),
        uID: 1,
        ..Default::default()
    };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
    }
}

fn add_icon(shared: &Shared) {
    let Some(data) = notify_data(shared) else {
        return;
    };
    unsafe {
        if !Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
            tracing::warn!("the shell refused the tray icon");
        }
    }
}

fn show_menu(shared: &Shared, window: HWND) {
    let (labels, state) = {
        let ui = shared
            .ui
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (ui.labels.clone(), ui.state)
    };
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    let append = |id: usize, text: &str, enabled: bool| {
        let wide = utf16(text);
        let flags = if enabled {
            MF_STRING
        } else {
            MF_STRING | MF_GRAYED
        };
        unsafe {
            let _ = AppendMenuW(menu, flags, id, windows::core::PCWSTR(wide.as_ptr()));
        }
    };
    append(ID_SHOW, &labels.show, true);
    append(
        ID_TOGGLE,
        if state == TrayState::Online {
            &labels.disconnect
        } else {
            &labels.connect
        },
        !matches!(state, TrayState::Connecting | TrayState::Disconnecting),
    );
    // The active node is information, not an action.
    append(ID_SERVER, &labels.active_server, false);
    unsafe {
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, windows::core::PCWSTR::null());
    }
    append(ID_EXIT, &labels.exit, true);
    let mut point = POINT::default();
    let command = unsafe {
        let _ = GetCursorPos(&mut point);
        // The window must be foreground or the menu stays open after a click.
        let _ = SetForegroundWindow(window);
        TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            point.x,
            point.y,
            None,
            window,
            None,
        )
    };
    unsafe {
        let _ = DestroyMenu(menu);
    }
    let _ = shared.events.send(match command.0 as usize {
        ID_SHOW => TrayEvent::Show,
        ID_TOGGLE => TrayEvent::ConnectToggle,
        ID_EXIT => TrayEvent::Exit,
        _ => return,
    });
}

/// Restore the terminal window when the user minimizes it, if configured.
unsafe extern "system" fn minimize_event(
    _hook: HWINEVENTHOOK,
    _event: u32,
    window: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    let Some(shared) = SHARED.get() else {
        return;
    };
    if window.0 as isize != shared.target.load(Ordering::SeqCst) {
        return;
    }
    if !shared.minimize_to_tray.load(Ordering::SeqCst) {
        return;
    }
    unsafe {
        let _ = ShowWindow(window, SW_HIDE);
    }
    shared.hidden.store(true, Ordering::SeqCst);
    let _ = shared.events.send(TrayEvent::Hidden);
    refresh_icon(shared);
}

unsafe extern "system" fn wnd_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(shared) = SHARED.get() else {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    };
    match message {
        WM_TRAY => {
            match lparam.0 as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    let _ = shared.events.send(TrayEvent::Show);
                }
                WM_RBUTTONUP | WM_MBUTTONUP => show_menu(shared, window),
                _ => {}
            }
            LRESULT(0)
        }
        WM_STATE => {
            rebuild_icons(shared);
            refresh_icon(shared);
            LRESULT(0)
        }
        WM_TARGET => {
            attach_minimize_hook(shared);
            LRESULT(0)
        }
        WM_VISIBILITY | WM_SETTINGCHANGE => {
            refresh_icon(shared);
            LRESULT(0)
        }
        WM_REVEAL => {
            let _ = shared.events.send(TrayEvent::Show);
            LRESULT(0)
        }
        WM_LEAVE => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // This window is not the client: closing it must never quit the app.
        WM_CLOSE => LRESULT(0),
        WM_DESTROY => {
            detach_minimize_hook(shared);
            remove_icon(shared);
            clear_icons(shared);
            LRESULT(0)
        }
        other => {
            if Some(other) == taskbar_created() {
                // Explorer restarted: the icon was lost with the old shell.
                add_icon(shared);
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(window, other, wparam, lparam) }
        }
    }
}

/// A `Shared` for tests: no window is created and no shell call is made.
#[cfg(test)]
pub(crate) fn test_shared(labels: TrayLabels, colors: BadgeColors) -> Arc<Shared> {
    let (sender, _receiver) = tokio::sync::mpsc::unbounded_channel();
    Arc::new(Shared {
        window: AtomicIsize::new(0x1234),
        target: AtomicIsize::new(0),
        hooked: AtomicIsize::new(0),
        minimize_to_tray: AtomicBool::new(true),
        hidden: AtomicBool::new(false),
        icons: std::array::from_fn(|_| AtomicIsize::new(0)),
        ui: std::sync::Mutex::new(Ui {
            labels,
            state: TrayState::Online,
            colors,
        }),
        events: sender,
    })
}

fn taskbar_created() -> Option<u32> {
    static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    let value = *ID.get_or_init(|| {
        let name = utf16("TaskbarCreated");
        unsafe { RegisterWindowMessageW(windows::core::PCWSTR(name.as_ptr())) }
    });
    (value != 0).then_some(value)
}

fn attach_minimize_hook(shared: &Shared) {
    let target = shared.target.load(Ordering::SeqCst);
    let previous = shared.hooked.swap(target, Ordering::SeqCst);
    if previous == target {
        return;
    }
    if previous != 0 {
        detach_minimize_hook(shared);
    }
    if target == 0 {
        return;
    }
    let mut process = 0u32;
    unsafe {
        GetWindowThreadProcessId(HWND(target as *mut _), Some(&mut process));
    }
    let callback: WINEVENTPROC = Some(minimize_event);
    let hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_MINIMIZESTART,
            EVENT_SYSTEM_MINIMIZESTART,
            None,
            callback,
            process,
            0,
            0,
        )
    };
    if hook.0.is_null() {
        tracing::debug!("the minimize hook is unavailable; the tray hotkey still works");
        return;
    }
    HOOK.store(hook.0 as isize, Ordering::SeqCst);
    shared.hooked.store(target, Ordering::SeqCst);
}

fn detach_minimize_hook(shared: &Shared) {
    let hook = HOOK.swap(0, Ordering::SeqCst);
    if hook != 0 {
        unsafe {
            let _ = UnhookWinEvent(HWINEVENTHOOK(hook as *mut _));
        }
    }
    shared.hooked.store(0, Ordering::SeqCst);
}

fn worker(shared: Arc<Shared>, ack: std::sync::mpsc::Sender<bool>) -> Result<(), ShellError> {
    let instance = unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(None) }
        .map_err(|error| ShellError::Win32 {
            call: "GetModuleHandleW",
            source: io_error(error),
        })?;
    let class = utf16("VRTConnectTrayWindow");
    let definition = WNDCLASSW {
        style: CS_HREDRAW,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: HINSTANCE(instance.0),
        hIcon: HICON::default(),
        hCursor: Default::default(),
        hbrBackground: Default::default(),
        lpszMenuName: windows::core::PCWSTR::null(),
        lpszClassName: windows::core::PCWSTR(class.as_ptr()),
    };
    let atom = unsafe { RegisterClassW(&definition) };
    if atom == 0 {
        let last = std::io::Error::last_os_error();
        // 1410 = ERROR_CLASS_ALREADY_EXISTS: fine for a restart in-process.
        if last.raw_os_error() != Some(1410) {
            return Err(ShellError::Win32 {
                call: "RegisterClassW",
                source: last,
            });
        }
    }
    let title = utf16("VRT Connect");
    let window = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            windows::core::PCWSTR(class.as_ptr()),
            windows::core::PCWSTR(title.as_ptr()),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(HINSTANCE(instance.0)),
            None,
        )
    }
    .map_err(|error| ShellError::Win32 {
        call: "CreateWindowExW",
        source: io_error(error),
    })?;
    shared.window.store(window.0 as isize, Ordering::SeqCst);
    // A real top-level window is required: the TaskbarCreated broadcast skips
    // message-only windows, and the shell posts its icon callbacks to it.
    rebuild_icons(&shared);
    add_icon(&shared);
    attach_minimize_hook(&shared);
    let _ = ack.send(true);

    let mut message = MSG::default();
    loop {
        // GetMessageW blocks: the thread consumes no CPU while the tray is idle.
        let result = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if result.0 <= 0 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    unsafe {
        let _ = DestroyWindow(window);
    }
    shared.window.store(0, Ordering::SeqCst);
    Ok(())
}

fn io_error(error: windows::core::Error) -> std::io::Error {
    std::io::Error::from_raw_os_error(error.code().0)
}

/// Ask a running instance to show its window instead of starting a second
/// client. Returns true when an instance answered.
pub fn reveal_running_instance() -> bool {
    let class = utf16("VRTConnectTrayWindow");
    let Ok(window) = (unsafe {
        windows::Win32::UI::WindowsAndMessaging::FindWindowW(
            windows::core::PCWSTR(class.as_ptr()),
            windows::core::PCWSTR::null(),
        )
    }) else {
        return false;
    };
    if window.is_invalid() {
        return false;
    }
    unsafe { PostMessageW(Some(window), WM_REVEAL, WPARAM(0), LPARAM(0)).is_ok() }
}

#[cfg(test)]
mod tests;
