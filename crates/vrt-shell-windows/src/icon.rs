//! Builds one tray icon per session state from the brand ICO in `vrt.exe`.
//!
//! The base frame is loaded from the executable's resources, decoded into BGRA
//! pixels, and a small state badge is composited by hand. A 1bpp AND mask is
//! generated from the source alpha so the corners stay transparent in the
//! notification area. The badge reports the connection state and nothing else.

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateDIBSection, DIB_RGB_COLORS, DeleteObject, GetDC,
    GetDIBits, HBITMAP, HDC, HGDIOBJ, ReleaseDC,
};
use windows::Win32::UI::Shell::ExtractIconExW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, GetIconInfo, GetSystemMetrics, HICON, ICONINFO, IMAGE_ICON, LR_SHARED,
    LoadImageW, SM_CXSMICON,
};

use crate::types::BadgeColors;

/// Which badge a frame carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Badge {
    None,
    Offline,
    Pending,
    Online,
}

impl Badge {
    pub const ALL: [Self; 4] = [Badge::None, Badge::Offline, Badge::Pending, Badge::Online];

    fn color(self, colors: BadgeColors) -> Option<[u8; 3]> {
        match self {
            Badge::None => None,
            Badge::Offline => Some(colors.offline),
            Badge::Pending => Some(colors.pending),
            Badge::Online => Some(colors.online),
        }
    }
}

/// One decoded icon frame: square BGRA pixels, top-down.
pub(crate) struct Pixels {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl Pixels {
    pub(crate) fn get(&self, x: u32, y: u32) -> [u8; 4] {
        let index = ((y * self.width + x) * 4) as usize;
        [
            self.data[index],
            self.data[index + 1],
            self.data[index + 2],
            self.data[index + 3],
        ]
    }

    pub(crate) fn set(&mut self, x: u32, y: u32, pixel: [u8; 4]) {
        let index = ((y * self.width + x) * 4) as usize;
        self.data[index..index + 4].copy_from_slice(&pixel);
    }
}

/// Tray icon edge length for the current shell DPI.
pub fn icon_size() -> i32 {
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) };
    if size > 0 { size } else { 32 }
}

/// Load a frame of the executable's own icon at the requested size.
fn base_icon(size: i32) -> Option<HICON> {
    // MAKEINTRESOURCEW(1): the first icon group, which is assets/vrt.ico. The
    // value is an ordinal packed into the pointer, exactly as Win32 defines it,
    // so this is deliberately not a real address.
    #[allow(clippy::manual_dangling_ptr)]
    let ordinal = windows::core::PCWSTR::from_raw(1 as *const u16);
    if let Ok(handle) = unsafe { LoadImageW(None, ordinal, IMAGE_ICON, size, size, LR_SHARED) } {
        return Some(HICON(handle.0));
    }
    // Portable builds: read the icon out of the EXE file itself.
    let path = std::env::current_exe().ok()?;
    let wide: Vec<u16> = path
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut large = HICON::default();
    let found = unsafe {
        ExtractIconExW(
            windows::core::PCWSTR(wide.as_ptr()),
            0,
            Some(&mut large),
            None,
            1,
        )
    };
    (found > 0 && !large.is_invalid()).then_some(large)
}

/// Compose the tray icon for one state. The caller owns the returned HICON and
/// must release it with `DestroyIcon`.
pub fn compose(size: i32, badge: Badge, colors: BadgeColors) -> Option<HICON> {
    let base = base_icon(size)?;
    let decoded = decode(base, size)?;
    let pixels = match badge.color(colors) {
        Some(color) => badge_pixels(decoded, color, colors.outline),
        None => decoded,
    };
    build(&pixels)
}

/// Decode an HICON into top-down BGRA pixels.
fn decode(icon: HICON, size: i32) -> Option<Pixels> {
    let mut info = ICONINFO::default();
    unsafe { GetIconInfo(icon, &mut info) }.ok()?;
    let color = info.hbmColor;
    let mask = info.hbmMask;
    let result = read_bitmap(color, size);
    unsafe {
        if !mask.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(mask.0));
        }
        if !color.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(color.0));
        }
    }
    result
}

fn read_bitmap(bitmap: HBITMAP, size: i32) -> Option<Pixels> {
    if bitmap.is_invalid() || size <= 0 {
        return None;
    }
    // The frame the loader actually chose can differ from the requested size,
    // so the bitmap's own dimensions are what must be read.
    let mut info = windows::Win32::Graphics::Gdi::BITMAP::default();
    let read = unsafe {
        windows::Win32::Graphics::Gdi::GetObjectW(
            HGDIOBJ(bitmap.0),
            std::mem::size_of::<windows::Win32::Graphics::Gdi::BITMAP>() as i32,
            Some(std::ptr::from_mut(&mut info).cast()),
        )
    };
    if read == 0 || info.bmWidth <= 0 || info.bmHeight <= 0 {
        return None;
    }
    if info.bmWidth != size || info.bmHeight.abs() != size {
        tracing::warn!(
            requested = size,
            width = info.bmWidth,
            height = info.bmHeight,
            "the icon frame the shell chose has another size"
        );
    }
    let width = info.bmWidth.max(0) as u32;
    let height = u32::try_from(info.bmHeight.abs()).unwrap_or(0);
    if width == 0 || height == 0 {
        return None;
    }
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            // A negative height asks for top-down rows, matching our indexing.
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut data = vec![0u8; (width * height * 4) as usize];
    let screen = unsafe { GetDC(None) };
    let lines = unsafe {
        GetDIBits(
            screen,
            bitmap,
            0,
            height,
            Some(data.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        )
    };
    unsafe {
        let _ = ReleaseDC(None, screen);
    }
    (lines != 0).then_some(Pixels {
        width,
        height,
        data,
    })
}

#[cfg(test)]
/// A fully transparent frame of the given size, used to test the badge math.
pub(crate) fn transparent_pixels(size: u32) -> Pixels {
    Pixels {
        width: size,
        height: size,
        data: vec![0u8; (size * size * 4) as usize],
    }
}

#[cfg(test)]
/// An opaque frame, like the body of the brand mark.
pub(crate) fn filled_pixels(size: u32, color: [u8; 3]) -> Pixels {
    Pixels {
        width: size,
        height: size,
        data: (0..size * size)
            .flat_map(|_| [color[0], color[1], color[2], 255])
            .collect(),
    }
}

#[cfg(test)]
/// Center of the badge for a frame of this size.
pub(crate) fn badge_center(size: u32) -> (u32, u32) {
    let radius = (size / 7).max(2);
    (size - radius - 2, size - radius - 2)
}

/// Draw the badge dot into a copy of the decoded pixels.
///
/// The buffer is BGRA, the order Windows DIBs use, so a `[r, g, b]` color is
/// written as `[b, g, r, a]`. A one-pixel ring in the theme background separates
/// the dot from the brand mark without erasing any of it.
pub(crate) fn badge_pixels(mut pixels: Pixels, color: [u8; 3], ring: [u8; 3]) -> Pixels {
    let size = pixels.width.min(pixels.height);
    if size < 8 {
        return pixels;
    }
    let radius = (size / 7).max(2);
    let outer = radius + 1;
    // Bottom-right, two pixels from the edge so the ring is never clipped.
    let center_x = size - radius - 2;
    let center_y = size - radius - 2;
    let dot = i64::from(radius * radius);
    let halo = i64::from(outer * outer);
    for y in 0..size {
        for x in 0..size {
            let dx = x as i64 - center_x as i64;
            let dy = y as i64 - center_y as i64;
            let distance = dx * dx + dy * dy;
            if distance > halo {
                continue;
            }
            let fill = if distance <= dot { color } else { ring };
            pixels.set(x, y, [fill[2], fill[1], fill[0], 255]);
        }
    }
    pixels
}

/// Turn BGRA pixels into an owned HICON with a correct transparency mask.
fn build(pixels: &Pixels) -> Option<HICON> {
    let screen = unsafe { GetDC(None) };
    let color = create_dib(screen, pixels.width, pixels.height, &pixels.data)?;
    let stride = mask_stride(pixels.width);
    let mut mask = vec![0u8; (stride * pixels.height) as usize];
    for y in 0..pixels.height {
        // The AND mask is bottom-up: bit set means "transparent".
        let source = pixels.height - 1 - y;
        for x in 0..pixels.width {
            if pixels.get(x, source)[3] == 0 {
                mask[(y * stride + x / 8) as usize] |= 0x80 >> (x % 8);
            }
        }
    }
    let mask_bitmap = create_mask_dib(screen, pixels.width, pixels.height, &mask)?;
    let info = ICONINFO {
        fIcon: true.into(),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask_bitmap,
        hbmColor: color,
    };
    let icon = unsafe { CreateIconIndirect(&info) }.ok();
    unsafe {
        let _ = DeleteObject(HGDIOBJ(color.0));
        let _ = DeleteObject(HGDIOBJ(mask_bitmap.0));
        let _ = ReleaseDC(None, screen);
    }
    icon
}

fn mask_stride(width: u32) -> u32 {
    // 1bpp rows are padded to a 32-bit boundary.
    width.div_ceil(32) * 4
}

fn create_dib(screen: HDC, width: u32, height: u32, data: &[u8]) -> Option<HBITMAP> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let bitmap =
        unsafe { CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0) }
            .ok()?;
    if !bits.is_null() && !data.is_empty() {
        unsafe {
            std::ptr::copy_nonoverlapping(data.as_ptr(), bits.cast::<u8>(), data.len());
        }
    }
    Some(bitmap)
}

fn create_mask_dib(screen: HDC, width: u32, height: u32, data: &[u8]) -> Option<HBITMAP> {
    let stride = mask_stride(width);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            // Positive height: the AND mask is bottom-up.
            biHeight: height as i32,
            biPlanes: 1,
            biBitCount: 1,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let bitmap =
        unsafe { CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0) }
            .ok()?;
    if !bits.is_null() {
        unsafe {
            std::ptr::copy_nonoverlapping(
                data.as_ptr(),
                bits.cast::<u8>(),
                (stride * height) as usize,
            );
        }
    }
    Some(bitmap)
}

/// Write one state icon as a BMP so the badge can be inspected, not assumed.
/// Layout: 14-byte file header plus a 40-byte BITMAPINFOHEADER, 32bpp BGRA,
/// bottom-up rows. 32bpp rows are already 4-byte aligned, so there is no padding.
pub fn dump_bmp(path: &std::path::Path, size: i32, badge: Badge, colors: BadgeColors) {
    let base = base_icon(size).expect("the brand icon must load from the executable");
    let decoded = decode(base, size).expect("an icon frame must decode");
    let pixels = match badge.color(colors) {
        Some(color) => badge_pixels(decoded, color, colors.outline),
        None => decoded,
    };
    let body = pixels.width * pixels.height * 4;
    let mut file = Vec::with_capacity((54 + body) as usize);
    file.extend_from_slice(b"BM");
    file.extend_from_slice(&(54u32 + body).to_le_bytes());
    file.extend_from_slice(&0u32.to_le_bytes()); // reserved
    file.extend_from_slice(&54u32.to_le_bytes()); // pixel data offset
    file.extend_from_slice(&40u32.to_le_bytes()); // BITMAPINFOHEADER size
    file.extend_from_slice(&(pixels.width as i32).to_le_bytes());
    file.extend_from_slice(&(pixels.height as i32).to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes()); // planes
    file.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
    file.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    file.extend_from_slice(&body.to_le_bytes()); // image bytes
    file.extend_from_slice(&0i32.to_le_bytes()); // x pixels per metre
    file.extend_from_slice(&0i32.to_le_bytes()); // y pixels per metre
    file.extend_from_slice(&0u32.to_le_bytes()); // colours used
    file.extend_from_slice(&0u32.to_le_bytes()); // important colours
    for y in (0..pixels.height).rev() {
        for x in 0..pixels.width {
            file.extend_from_slice(&pixels.get(x, y));
        }
    }
    debug_assert_eq!(file.len(), (54 + body) as usize);
    std::fs::write(path, file).expect("write the preview bitmap");
}
