//! Tests for the tray state mapping, the notification data buffer and the
//! badge pixel math.
//!
//! These run without an interactive desktop. The visual result is verified
//! separately by `vrt tray-preview`, which writes the composed bitmaps.

use super::{WM_TRAY, badge_of, icon_slot, notify_data, test_shared, utf16};
use crate::icon::{Badge, badge_center, badge_pixels, filled_pixels, transparent_pixels};
use crate::types::{BadgeColors, TrayLabels, TrayState};
use windows::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP};

fn colors() -> BadgeColors {
    BadgeColors {
        online: [82, 216, 197],
        pending: [224, 166, 75],
        offline: [110, 120, 128],
        outline: [7, 8, 9],
    }
}

fn labels(tooltip: &str) -> TrayLabels {
    TrayLabels {
        show: "Show VRT Connect".into(),
        connect: "Connect".into(),
        disconnect: "Disconnect".into(),
        active_server: "Active server: NL #1".into(),
        exit: "Exit".into(),
        tooltip: tooltip.into(),
    }
}

#[test]
fn every_session_state_maps_to_one_badge() {
    assert_eq!(badge_of(TrayState::Online), Badge::Online);
    assert_eq!(badge_of(TrayState::Connecting), Badge::Pending);
    assert_eq!(badge_of(TrayState::Disconnecting), Badge::Pending);
    assert_eq!(badge_of(TrayState::Offline), Badge::Offline);
    // Connecting and disconnecting share one frame; the other states differ.
    let slots: Vec<usize> = [
        TrayState::Offline,
        TrayState::Connecting,
        TrayState::Disconnecting,
        TrayState::Online,
    ]
    .into_iter()
    .map(|state| icon_slot(badge_of(state)))
    .collect();
    assert_eq!(slots[1], slots[2]);
    assert_ne!(slots[0], slots[1]);
    assert_ne!(slots[1], slots[3]);
    assert_ne!(slots[0], slots[3]);
}

#[test]
fn a_long_tooltip_is_truncated_and_stays_terminated() {
    let shared = test_shared(labels(&"x".repeat(400)), colors());
    let data = notify_data(&shared).expect("the test window is registered");
    assert_eq!(data.szTip.len(), 128);
    assert_eq!(data.szTip[127], 0, "the last unit must terminate");
    let end = data.szTip.iter().position(|unit| *unit == 0).unwrap();
    assert_eq!(end, 127);
    assert_eq!(data.uCallbackMessage, WM_TRAY);
    assert!(
        data.uFlags.contains(NIF_TIP | NIF_ICON | NIF_MESSAGE),
        "the shell needs all three fields"
    );
}

#[test]
fn a_short_tooltip_keeps_the_server_and_the_state() {
    let shared = test_shared(labels("VRT Connect\nNL #1\nConnected"), colors());
    let data = notify_data(&shared).expect("data");
    let end = data.szTip.iter().position(|unit| *unit == 0).unwrap();
    let text = String::from_utf16_lossy(&data.szTip[..end]);
    assert_eq!(text, "VRT Connect\nNL #1\nConnected");
}

#[test]
fn utf16_helper_terminates_every_string() {
    for text in ["", "VRT", "Соединено", "🇳🇱 NL"] {
        let units = utf16(text);
        assert_eq!(units.last(), Some(&0), "{text}");
        assert_eq!(String::from_utf16_lossy(&units[..units.len() - 1]), text);
    }
}

#[test]
fn badge_pixels_write_bgra_and_ring_the_dot() {
    let frame = transparent_pixels(32);
    // Deliberately asymmetric so a channel swap cannot pass.
    let painted = badge_pixels(frame, [10, 200, 30], [7, 8, 9]);
    assert_eq!(
        painted.get(0, 0),
        [0, 0, 0, 0],
        "the logo corner stays clear"
    );
    let (x, y) = badge_center(32);
    let pixel = painted.get(x, y);
    assert_eq!(pixel[3], 255, "the badge must be opaque");
    // The buffer is BGRA: the red channel arrives last.
    assert_eq!(pixel, [30, 200, 10, 255], "channels are written as BGRA");
    // One pixel beyond the dot's own radius is the theme ring.
    let ring = painted.get(x + 5, y);
    assert_eq!(
        ring,
        [9, 8, 7, 255],
        "the ring separates the dot from the mark"
    );
    assert_eq!(painted.get(1, 1)[3], 0, "no paint far from the badge");
}

#[test]
fn badge_pixels_stay_small_enough_to_read_at_every_size() {
    for size in [16u32, 24, 32, 48] {
        let frame = filled_pixels(size, [70, 80, 90]);
        let painted = badge_pixels(frame, [1, 2, 3], [0, 0, 0]);
        let (x, y) = badge_center(size);
        assert_eq!(painted.get(x, y)[3], 255, "a dot must exist at {size} px");
        let mut dot_width = 0u32;
        for column in 0..size {
            // BGRA order of [1, 2, 3].
            if painted.get(column, y) == [3, 2, 1, 255] {
                dot_width += 1;
            }
        }
        assert!(
            dot_width * 3 <= size,
            "the dot is {dot_width} px wide at {size} px"
        );
        assert_eq!(
            painted.get(0, 0)[..3],
            [70, 80, 90],
            "the mark must not be repainted at {size} px"
        );
    }
}

/// Real shell interaction: the icon is added to the notification area, state
/// changes are pushed, and the thread is stopped again. Opt-in because it puts a
/// temporary icon on the user's desktop.
///
/// `cargo test -p vrt-shell-windows -- --ignored --nocapture`
#[test]
#[ignore]
fn tray_lifecycle_and_idle_cost() {
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use super::Tray;
    use crate::types::TrayState;

    fn working_set() -> usize {
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        let mut counters = PROCESS_MEMORY_COUNTERS {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            ..Default::default()
        };
        // -1 is the current-process pseudo handle.
        let handle = HANDLE((-1isize) as *mut core::ffi::c_void);
        let ok = unsafe { K32GetProcessMemoryInfo(handle, &mut counters, counters.cb) };
        if ok.as_bool() {
            counters.WorkingSetSize
        } else {
            0
        }
    }

    fn cpu_time() -> Duration {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user,
            )
            .expect("process times");
        }
        let units = |value: FILETIME| {
            ((u64::from(value.dwHighDateTime) << 32) | u64::from(value.dwLowDateTime)) / 10
        };
        Duration::from_micros(units(kernel) + units(user))
    }

    let before = (working_set(), cpu_time());
    let (mut tray, mut events) = Tray::spawn(labels("VRT Connect\nDisconnected"), colors(), true)
        .expect("the tray must start in an interactive session");
    assert_ne!(tray.shared.window.load(Ordering::SeqCst), 0);
    let started = (working_set(), cpu_time());

    for state in [
        TrayState::Connecting,
        TrayState::Online,
        TrayState::Disconnecting,
        TrayState::Offline,
    ] {
        tray.set_state(state);
    }

    // Idle for five seconds: the thread must sit blocked in GetMessageW.
    let idle_start = (working_set(), cpu_time());
    let wall = Instant::now();
    std::thread::sleep(Duration::from_secs(5));
    let idle_end = (working_set(), cpu_time());
    assert!(
        events.try_recv().is_err(),
        "an idle tray must not invent events"
    );
    tray.set_target(None);
    assert!(!tray.hide(), "with no window target nothing can be hidden");
    tray.shutdown();
    assert_eq!(tray.shared.window.load(Ordering::SeqCst), 0);

    println!("working set before spawn : {} KiB", before.0 / 1024);
    println!("working set with the tray: {} KiB", started.0 / 1024);
    println!(
        "tray growth              : {} KiB",
        started.0.saturating_sub(before.0) / 1024
    );
    println!(
        "CPU over {:.1} s idle       : {} ms",
        wall.elapsed().as_secs_f64(),
        (idle_end.1 - idle_start.1).as_millis()
    );
    println!(
        "CPU for the whole tray run : {} ms",
        (idle_end.1 - before.1).as_millis()
    );
}
