//! Read Sixel support and pixel geometry from the current console only.

use std::{
    io::{self, Write},
    thread,
    time::{Duration, Instant},
};

use windows::Win32::System::Console::{
    GetStdHandle, INPUT_RECORD, KEY_EVENT, PeekConsoleInputW, ReadConsoleInputW, STD_INPUT_HANDLE,
};

/// The terminal must be in raw mode and have no concurrent input reader.
pub fn sixel_cell_size() -> Option<(u16, u16)> {
    // SAFETY: the borrowed standard input handle belongs to this process.
    let handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) }.ok()?;
    query(b"\x1b[c")?;

    let deadline = Instant::now() + Duration::from_millis(120);
    let mut records = [INPUT_RECORD::default(); 128];
    let mut sixel = None;
    let mut cell = None;
    let mut asked_for_cell = false;
    while Instant::now() < deadline {
        let mut count = 0;
        // SAFETY: records is a writable array and count is a writable DWORD.
        unsafe { PeekConsoleInputW(handle, &mut records, &mut count) }.ok()?;
        let mut chars = String::new();
        let mut consumed = 0;
        for (index, record) in records[..count as usize].iter().enumerate() {
            if u32::from(record.EventType) != KEY_EVENT {
                continue;
            }
            // SAFETY: the record type above identifies the active union fields.
            let key = unsafe { record.Event.KeyEvent };
            if !key.bKeyDown.as_bool() {
                continue;
            }
            // Console replies are injected as characters without a virtual key code.
            if key.wVirtualKeyCode != 0 {
                break;
            }
            // SAFETY: this is the wide-character console input API.
            let ch = char::from_u32(u32::from(unsafe { key.uChar.UnicodeChar }))?;
            chars.push(ch);
            if !chars.starts_with('\x1b') || (chars.len() >= 2 && !chars.starts_with("\x1b[")) {
                break;
            }
            if ch.is_ascii_alphabetic() {
                match (device_attributes(&chars), cell_size(&chars)) {
                    (Some(value), _) => sixel = Some(value),
                    (_, Some(value)) => cell = Some(value),
                    _ => break,
                }
                consumed = index + 1;
                chars.clear();
            }
        }
        if consumed != 0 {
            // SAFETY: only complete terminal replies at the head of the queue are removed.
            unsafe { ReadConsoleInputW(handle, &mut records[..consumed], &mut count) }.ok()?;
        }
        match sixel {
            Some(false) => return None,
            Some(true) if !asked_for_cell => {
                query(b"\x1b[16t")?;
                asked_for_cell = true;
            }
            Some(true) if cell.is_some() => return cell,
            _ => {}
        }
        thread::sleep(Duration::from_millis(3));
    }
    None
}

fn query(bytes: &[u8]) -> Option<()> {
    let mut out = io::stdout().lock();
    out.write_all(bytes).ok()?;
    out.flush().ok()
}

fn device_attributes(reply: &str) -> Option<bool> {
    let attributes = reply.strip_prefix("\x1b[?")?.strip_suffix('c')?;
    let mut fields = attributes.split(';');
    fields.next()?.parse::<u16>().ok()?; // Terminal class, before capabilities.
    Some(fields.any(|field| field == "4"))
}

fn cell_size(reply: &str) -> Option<(u16, u16)> {
    let (height, width) = reply
        .strip_prefix("\x1b[6;")?
        .strip_suffix('t')?
        .split_once(';')?;
    let (width, height) = (width.parse().ok()?, height.parse().ok()?);
    ((3..=128).contains(&width) && (8..=256).contains(&height)).then_some((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_require_explicit_sixel_and_bounded_cell_size() {
        assert_eq!(device_attributes("\x1b[?65;1;4;9c"), Some(true));
        assert_eq!(device_attributes("\x1b[?65;1;14c"), Some(false));
        assert_eq!(device_attributes("4"), None);
        assert_eq!(cell_size("\x1b[6;19;9t"), Some((9, 19)));
        assert_eq!(cell_size("\x1b[6;0;9t"), None);
        assert_eq!(cell_size("\x1b[6;19;9;8t"), None);
    }
}
