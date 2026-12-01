//! Country artwork rendered as terminal images, with text fallback.

use crossterm::{
    cursor::MoveTo,
    queue,
    style::{ResetColor, SetBackgroundColor},
};
use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};
use std::{
    collections::HashMap,
    fmt::Write as _,
    io::{self, Write},
};
use vrt_protocols::country;

pub(crate) const COLUMN: u16 = 5;
const ART_WIDTH: usize = 48;
const ART_HEIGHT: usize = 36;
const PALETTE: usize = 32;
const RECORD: usize = PALETTE * 3 + ART_WIDTH * ART_HEIGHT;
const ATLAS: &[u8; 249 * RECORD] = include_bytes!("../../../assets/country-flags.bin");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlagStyle {
    Image,
    Iso,
}

impl FlagStyle {
    pub const ALL: [Self; 2] = [Self::Image, Self::Iso];

    pub fn next(self) -> Self {
        match self {
            Self::Image => Self::Iso,
            Self::Iso => Self::Image,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Iso => "iso",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "iso" => Some(Self::Iso),
            "image" | "half" | "chips" | "frac" | "micro" => Some(Self::Image),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Image => "IMAGE",
            Self::Iso => "ISO",
        }
    }
}

pub(crate) fn country_code(metadata: Option<&str>, name: &str) -> Option<&'static str> {
    country::resolve(metadata, name).map(|entry| entry.code)
}

/// Remove pairs from the displayed name only. The original still supplies geographic evidence.
pub(crate) fn strip_emoji_flag(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut chars = name.chars().peekable();
    while let Some(ch) = chars.next() {
        if country::is_regional_indicator(ch)
            && chars
                .peek()
                .is_some_and(|&next| country::is_regional_indicator(next))
        {
            chars.next();
        } else {
            out.push(ch);
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn line(
    style: FlagStyle,
    code: Option<&str>,
    muted: Color,
    color_cells: bool,
) -> Line<'static> {
    if style == FlagStyle::Image
        && color_cells
        && let Some(country) = code.and_then(country::by_code)
    {
        let start = country.index * RECORD;
        let (palette, pixels) = ATLAS[start..start + RECORD].split_at(PALETTE * 3);
        let sample = |x: usize, y: usize| {
            let color = usize::from(pixels[y * ART_WIDTH + x]) * 3;
            palette
                .get(color..color + 3)
                .map_or(Color::Reset, |rgb| Color::Rgb(rgb[0], rgb[1], rgb[2]))
        };
        let mut spans: Vec<_> = (0..4)
            .map(|column| {
                let x = column * 12 + 6;
                Span::styled("▀", Style::new().fg(sample(x, 12)).bg(sample(x, 23)))
            })
            .collect();
        spans.push(Span::raw(" "));
        return Line::from(spans);
    }
    if style == FlagStyle::Image && code.is_some() {
        Line::default()
    } else {
        Line::styled(
            format!("{:<5}", code.unwrap_or("?")),
            Style::default().fg(muted),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Placement {
    pub x: u16,
    pub y: u16,
    pub code: &'static str,
    pub style: Style,
}

#[derive(Default)]
pub(crate) struct Pictures {
    cell: Option<(u16, u16)>,
    #[cfg(target_os = "linux")]
    kitty: bool,
    previous: Vec<Placement>,
    cache: HashMap<&'static str, String>,
}

impl Pictures {
    pub(crate) fn has_visible(&self) -> bool {
        !self.previous.is_empty()
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn set_kitty(&mut self, enabled: bool) {
        if self.kitty != enabled {
            self.kitty = enabled;
            self.cache.clear();
        }
    }

    pub(crate) fn set_cell(&mut self, cell: Option<(u16, u16)>) {
        if self.cell != cell {
            self.cell = cell;
            self.cache.clear();
        }
    }

    // Erase using the old buffer's background before Ratatui diffs new text over it.
    pub(crate) fn erase(
        &mut self,
        next: &[Placement],
        rebuilt: bool,
        out: &mut impl Write,
    ) -> io::Result<()> {
        if rebuilt {
            self.previous.clear();
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        if self.kitty {
            for old in self.previous.iter().filter(|old| !next.contains(old)) {
                write!(out, "\x1b_Ga=d,d=I,i={},q=2;\x1b\\", old.kitty_id())?;
            }
            return out.flush();
        }
        let mut obsolete = self
            .previous
            .iter()
            .filter(|old| !next.contains(old))
            .peekable();
        if obsolete.peek().is_none() {
            return Ok(());
        }
        for old in obsolete {
            queue!(
                out,
                MoveTo(old.x, old.y),
                SetBackgroundColor(old.style.bg.unwrap_or(Color::Reset).into())
            )?;
            out.write_all(b"    ")?;
        }
        queue!(out, ResetColor)?;
        out.flush()
    }

    pub(crate) fn paint(&mut self, next: &[Placement], out: &mut impl Write) -> io::Result<()> {
        let mut wrote = false;
        #[cfg(target_os = "linux")]
        if self.kitty {
            for flag in next.iter().filter(|flag| !self.previous.contains(flag)) {
                let data = self.cache.entry(flag.code).or_insert_with(|| {
                    kitty_pixels(country::by_code(flag.code).expect("known country").index)
                });
                queue!(out, MoveTo(flag.x, flag.y))?;
                write!(
                    out,
                    "\x1b_Ga=T,f=32,t=d,s=24,v=18,c=4,r=1,C=1,q=2,i={};{data}\x1b\\",
                    flag.kitty_id()
                )?;
                wrote = true;
            }
            self.previous.clear();
            self.previous.extend_from_slice(next);
            return if wrote { out.flush() } else { Ok(()) };
        }
        if let Some((width, height)) = self.cell {
            for flag in next.iter().filter(|flag| !self.previous.contains(flag)) {
                let data = self.cache.entry(flag.code).or_insert_with(|| {
                    let index = country::by_code(flag.code).expect("known country").index;
                    encode(index, width, height)
                });
                queue!(out, MoveTo(flag.x, flag.y))?;
                out.write_all(data.as_bytes())?;
                wrote = true;
            }
        }
        self.previous.clear();
        self.previous.extend_from_slice(next);
        if wrote {
            out.flush()?;
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
impl Placement {
    fn kitty_id(self) -> u32 {
        // IDs only need to be unique per cell in the dedicated alternate screen.
        (u32::from(self.y) << 16) | (u32::from(self.x) + 1)
    }
}

#[cfg(target_os = "linux")]
fn kitty_pixels(index: usize) -> String {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let (palette, pixels) = ATLAS[index * RECORD..(index + 1) * RECORD].split_at(PALETTE * 3);
    let mut rgba = Vec::with_capacity(24 * 18 * 4);
    // One terminal row needs at most a small raster. This payload fits in one
    // Kitty transmission (the protocol's base64 chunk limit is 4096 bytes).
    for y in (0..ART_HEIGHT).step_by(2) {
        for x in (0..ART_WIDTH).step_by(2) {
            let color = usize::from(pixels[y * ART_WIDTH + x]) * 3;
            if let Some(rgb) = palette.get(color..color + 3) {
                rgba.extend_from_slice(rgb);
                rgba.push(255);
            } else {
                rgba.extend_from_slice(&[0; 4]);
            }
        }
    }
    STANDARD.encode(rgba)
}

fn encode(index: usize, cell_width: u16, cell_height: u16) -> String {
    let image = &ATLAS[index * RECORD..(index + 1) * RECORD];
    let (palette, pixels) = image.split_at(PALETTE * 3);
    let cell_height = usize::from(cell_height);
    let band_limit = cell_height / 6 * 6;
    let height = cell_height
        .saturating_sub(2)
        .min(band_limit.saturating_sub(1));
    let width =
        (height * ART_WIDTH / ART_HEIGHT).min(usize::from(COLUMN - 1) * usize::from(cell_width));
    let height = height.min(width * ART_HEIGHT / ART_WIDTH);
    if height == 0 {
        return String::new();
    }
    // Complete sixel bands must fit inside the row, including their transparent padding.
    let top = ((cell_height - height) / 2).min(band_limit - height);
    let mut raster = String::new();
    write!(raster, "\x1bP0;1q\"1;1;{width};{}", top + height).unwrap();
    let scale = |channel| (u16::from(channel) * 100 + 127) / 255;
    let mut defined = [false; PALETTE];
    let mut masks = vec![vec![0u8; width]; PALETTE];
    for band in 0..(top + height).div_ceil(6) {
        if band > 0 {
            raster.push('-');
        }
        let mut first = true;
        for row in 0..6 {
            let y = band * 6 + row;
            if !(top..top + height).contains(&y) {
                continue;
            }
            let source = ((y - top) * ART_HEIGHT / height) * ART_WIDTH;
            for x in 0..width {
                let pixel = usize::from(pixels[source + x * ART_WIDTH / width]);
                if pixel < PALETTE {
                    masks[pixel][x] |= 1 << row;
                }
            }
        }
        for (color, mask) in masks.iter_mut().enumerate() {
            let Some(last) = mask.iter().rposition(|&bits| bits != 0) else {
                continue;
            };
            if !first {
                raster.push('$');
            }
            first = false;
            write!(raster, "#{color}").unwrap();
            if !defined[color] {
                defined[color] = true;
                let rgb = &palette[color * 3..][..3];
                write!(
                    raster,
                    ";2;{};{};{}",
                    scale(rgb[0]),
                    scale(rgb[1]),
                    scale(rgb[2])
                )
                .unwrap();
            }
            raster.extend(mask[..=last].iter().map(|&bits| char::from(bits + 63)));
            mask.fill(0);
        }
    }
    raster.push_str("\x1b\\");
    raster
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_iso_country_encodes_as_a_color_image() {
        assert_eq!(country::all().len(), 249);
        let mut distinct = std::collections::HashSet::new();
        for country in country::all() {
            let data = encode(country.index, 9, 18);
            assert!(data.starts_with("\x1bP0;1q\"1;1;21;16"), "{}", country.code);
            assert!(data.ends_with("\x1b\\"));
            assert!(data.contains(";2;"));
            distinct.insert(data);
        }
        // Some territories officially share artwork.
        assert!(distinct.len() > 225);
        assert!(
            FlagStyle::ALL
                .iter()
                .all(|style| line(*style, None, Color::Gray, false).width() == 5)
        );
        assert_eq!(strip_emoji_flag("🇹🇿 Tanzania 12 👩🏽‍💻"), "Tanzania 12 👩🏽‍💻");
    }

    #[test]
    fn repaints_only_changed_images_and_erases_stale_slots() {
        let mut pictures = Pictures::default();
        pictures.set_cell(Some((9, 18)));
        let mut wire = Vec::new();
        let flag = Placement {
            x: 4,
            y: 5,
            code: "TZ",
            style: Style::new().bg(Color::Red),
        };
        pictures.paint(&[flag], &mut wire).unwrap();
        assert!(wire.windows(2).any(|bytes| bytes == b"\x1bP"));
        wire.clear();
        pictures.erase(&[flag], false, &mut wire).unwrap();
        pictures.paint(&[flag], &mut wire).unwrap();
        assert!(wire.is_empty());
        pictures.erase(&[], false, &mut wire).unwrap();
        assert!(wire.windows(4).any(|bytes| bytes == b"    "));
        pictures.paint(&[], &mut wire).unwrap();
        assert!(pictures.previous.is_empty());
    }
}
