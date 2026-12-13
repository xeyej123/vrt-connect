//! Probe Sixel support and text-cell geometry on a POSIX terminal.
//!
//! The country flag atlas is platform-independent; the capability probe is
//! not. A terminal that does not answer the DA1 query, or answers without the
//! Sixel capability, keeps the ISO-code fallback. No capability is inferred
//! from `$TERM`.

use std::{
    io::{self, IsTerminal, Write},
    time::{Duration, Instant},
};

const QUERY_TIMEOUT: Duration = Duration::from_millis(200);

/// `Some(cell_width, cell_height)` only when the host reported Sixel and a
/// usable text cell. `VRT_SIXEL=0` disables the probe; `VRT_SIXEL=1` forces
/// image rendering for a host that supports Sixel but omits the capability.
pub(crate) fn cell_size() -> Option<(u16, u16)> {
    let force = match std::env::var("VRT_SIXEL").ok().as_deref() {
        Some("0" | "false" | "no" | "off") => return None,
        Some("1" | "true" | "yes" | "on") => Some(true),
        _ if std::env::var("TERM").is_ok_and(|term| term == "dumb") => return None,
        _ => None,
    };
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return None;
    }
    let reply = query(force.is_some());
    let sixel = force.unwrap_or_else(|| device_attributes(&reply) == Some(true));
    if !sixel {
        return None;
    }
    cell_size_from_reply(&reply).or_else(window_cell_size)
}

fn query(forced: bool) -> Vec<u8> {
    {
        let mut out = io::stdout().lock();
        if out.write_all(b"\x1b[c\x1b[16t").is_err() || out.flush().is_err() {
            return Vec::new();
        }
    }
    let deadline = Instant::now() + QUERY_TIMEOUT;
    let mut reply = Vec::new();
    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if !poll_stdin(remaining) {
            break;
        }
        let mut byte = 0u8;
        // Read the descriptor directly: std's buffered stdin would swallow
        // bytes the crossterm event stream expects to receive.
        // SAFETY: `byte` is a writable one-byte buffer.
        let read = unsafe { libc::read(0, (&mut byte as *mut u8).cast(), 1) };
        if read != 1 {
            break;
        }
        reply.push(byte);
        if byte == b'c' && !forced && device_attributes(&reply) == Some(false) {
            return reply;
        }
        if byte == b't'
            && device_attributes(&reply).is_some()
            && cell_size_from_reply(&reply).is_some()
        {
            break;
        }
    }
    reply
}

fn poll_stdin(timeout: Duration) -> bool {
    let mut descriptor = libc::pollfd {
        fd: 0,
        events: libc::POLLIN,
        revents: 0,
    };
    let milliseconds = timeout.as_millis().min(i32::MAX as u128) as i32;
    // SAFETY: one valid pollfd is passed with a bounded timeout.
    let ready = unsafe { libc::poll(&mut descriptor, 1, milliseconds) };
    ready > 0 && descriptor.revents & libc::POLLIN != 0
}

fn window_cell_size() -> Option<(u16, u16)> {
    let size = crossterm::terminal::window_size().ok()?;
    if size.columns == 0 || size.rows == 0 {
        return None;
    }
    let width = size.width / size.columns;
    let height = size.height / size.rows;
    (3..=128)
        .contains(&width)
        .then_some((width, height))
        .filter(|(_, height)| (8..=256).contains(height))
}

fn device_attributes(reply: &[u8]) -> Option<bool> {
    let text = String::from_utf8_lossy(reply);
    let start = text.rfind("\x1b[?")?;
    let attributes = text[start + 3..].split_once('c')?.0;
    let mut fields = attributes.split(';');
    fields.next()?.parse::<u16>().ok()?; // Terminal class, before capabilities.
    Some(fields.any(|field| field == "4"))
}

fn cell_size_from_reply(reply: &[u8]) -> Option<(u16, u16)> {
    let text = String::from_utf8_lossy(reply);
    let start = text.rfind("\x1b[6;")?;
    let (height, width) = text[start + 4..].split_once('t')?.0.split_once(';')?;
    let (width, height) = (width.parse().ok()?, height.parse().ok()?);
    ((3..=128).contains(&width) && (8..=256).contains(&height)).then_some((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_reply_requires_the_sixel_attribute() {
        assert_eq!(device_attributes(b"\x1b[?65;1;4;9c"), Some(true));
        assert_eq!(device_attributes(b"\x1b[?65;1;14c"), Some(false));
        assert_eq!(device_attributes(b"4"), None);
        assert_eq!(device_attributes(b"\x1b[?1;2c"), Some(false));
    }

    #[test]
    fn cell_geometry_is_bounded() {
        assert_eq!(cell_size_from_reply(b"\x1b[6;19;9t"), Some((9, 19)));
        assert_eq!(cell_size_from_reply(b"\x1b[6;0;9t"), None);
        assert_eq!(cell_size_from_reply(b"\x1b[6;19;9;8t"), None);
        assert_eq!(cell_size_from_reply(b"\x1b[6;19t"), None);
    }
}
