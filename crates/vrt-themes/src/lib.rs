use serde::{Deserialize, Serialize};

/// RGB color. Hex strings "#RRGGBB" in serialized form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn from_hex(s: &str) -> Option<Self> {
        let s = s.strip_prefix('#').unwrap_or(s);
        if s.len() != 6 {
            return None;
        }
        let v = u32::from_str_radix(s, 16).ok()?;
        Some(Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
    }

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.0, self.1, self.2)
    }
}

impl Serialize for Rgb {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Rgb::from_hex(&s).ok_or_else(|| serde::de::Error::custom("invalid hex color"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Palette {
    pub background: Rgb,
    pub surface: Rgb,
    pub accent: Rgb,
    pub text: Rgb,
    pub muted: Rgb,
    pub success: Rgb,
    pub warning: Rgb,
    pub error: Rgb,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Theme {
    pub name: String,
    pub display_name: String,
    pub palette: Palette,
}

#[allow(clippy::too_many_arguments)] // compact hex table for builtin palettes
fn p(bg: &str, sf: &str, ac: &str, tx: &str, mu: &str, ok: &str, wa: &str, er: &str) -> Palette {
    Palette {
        background: Rgb::from_hex(bg).unwrap(),
        surface: Rgb::from_hex(sf).unwrap(),
        accent: Rgb::from_hex(ac).unwrap(),
        text: Rgb::from_hex(tx).unwrap(),
        muted: Rgb::from_hex(mu).unwrap(),
        success: Rgb::from_hex(ok).unwrap(),
        warning: Rgb::from_hex(wa).unwrap(),
        error: Rgb::from_hex(er).unwrap(),
    }
}

pub fn builtin_themes() -> Vec<Theme> {
    vec![
        Theme {
            name: "default".into(),
            display_name: "VRT Default".into(),
            palette: p(
                "#070809", "#101416", "#52D8C5", "#E5E9EF", "#849197", "#50D890", "#E6C45A",
                "#FF505A",
            ),
        },
        Theme {
            name: "phosphor".into(),
            display_name: "CRT Phosphor".into(),
            palette: p(
                "#050A05", "#0B140B", "#33FF66", "#C8FACC", "#4C7A52", "#33FF66", "#B8E63A",
                "#FF4D4D",
            ),
        },
        Theme {
            name: "morpheus".into(),
            display_name: "Morpheus".into(),
            palette: p(
                "#060A12", "#0D1420", "#4D9FFF", "#DDE6F2", "#5F7189", "#4DE6A8", "#E6C45A",
                "#FF5064",
            ),
        },
        Theme {
            name: "blackhole".into(),
            display_name: "Blackhole".into(),
            palette: p(
                "#0A0607", "#150D0F", "#FF3B47", "#EFE3E4", "#8A6E72", "#50D890", "#E6A23A",
                "#FF2233",
            ),
        },
        Theme {
            name: "violet".into(),
            display_name: "Violet".into(),
            palette: p(
                "#0B0812", "#140F20", "#A78BFA", "#E9E4F5", "#7A6F94", "#50D8A8", "#E6C45A",
                "#FF5078",
            ),
        },
        Theme {
            name: "amber".into(),
            display_name: "Amber".into(),
            palette: p(
                "#0C0803", "#171006", "#FFB000", "#F5E9D0", "#8C7A55", "#B8E63A", "#FFD24D",
                "#FF5030",
            ),
        },
        Theme {
            name: "monochrome".into(),
            display_name: "Monochrome".into(),
            palette: p(
                "#000000", "#101010", "#FFFFFF", "#E0E0E0", "#808080", "#C0C0C0", "#A0A0A0",
                "#FFFFFF",
            ),
        },
    ]
}

#[derive(Debug, thiserror::Error)]
pub enum ThemeError {
    #[error("theme not found: {0}")]
    NotFound(String),
    #[error("invalid theme file: {0}")]
    Invalid(String),
}

/// Resolve theme by name: user themes dir first, then builtins.
pub fn load_theme(name: &str, user_dir: Option<&std::path::Path>) -> Result<Theme, ThemeError> {
    if let Some(dir) = user_dir {
        let path = dir.join(format!("{name}.json"));
        if path.exists() {
            let data =
                std::fs::read_to_string(&path).map_err(|e| ThemeError::Invalid(e.to_string()))?;
            let t: Theme =
                serde_json::from_str(&data).map_err(|e| ThemeError::Invalid(e.to_string()))?;
            return Ok(t);
        }
    }
    builtin_themes()
        .into_iter()
        .find(|t| t.name == name)
        .ok_or_else(|| ThemeError::NotFound(name.into()))
}

/// Map an RGB value to the nearest xterm-256 color index for limited palettes.
pub fn rgb_to_ansi256(c: Rgb) -> u8 {
    // grayscale ramp shortcut
    let (r, g, b) = (c.0 as u16, c.1 as u16, c.2 as u16);
    if r.abs_diff(g) < 8 && g.abs_diff(b) < 8 {
        let avg = (r + g + b) / 3;
        if avg < 8 {
            return 16;
        }
        if avg > 248 {
            return 231;
        }
        return (((avg - 8) as f32 / 247.0 * 24.0).round() as u8) + 232;
    }
    let conv = |v: u16| -> u16 {
        if v < 48 {
            0
        } else if v < 115 {
            1
        } else {
            (v - 35) / 40
        }
    };
    (16 + 36 * conv(r) + 6 * conv(g) + conv(b)) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_builtins_parse() {
        let themes = builtin_themes();
        assert_eq!(themes.len(), 7);
        assert_eq!(themes[0].palette.accent, Rgb(0x52, 0xD8, 0xC5));
    }

    #[test]
    fn hex_roundtrip() {
        let c = Rgb::from_hex("#52D8C5").unwrap();
        assert_eq!(c.to_hex(), "#52D8C5");
        assert!(Rgb::from_hex("#xyz").is_none());
        assert!(Rgb::from_hex("#12345").is_none());
    }

    #[test]
    fn theme_json_roundtrip() {
        let t = &builtin_themes()[0];
        let j = serde_json::to_string(t).unwrap();
        let back: Theme = serde_json::from_str(&j).unwrap();
        assert_eq!(back.palette, t.palette);
    }

    #[test]
    fn unknown_theme_errors() {
        assert!(load_theme("nope", None).is_err());
    }

    #[test]
    fn ansi256_mapping_sane() {
        assert_eq!(rgb_to_ansi256(Rgb(0, 0, 0)), 16);
        assert_eq!(rgb_to_ansi256(Rgb(255, 255, 255)), 231);
        let idx = rgb_to_ansi256(Rgb(0x52, 0xD8, 0xC5));
        assert!((16..=231).contains(&idx));
    }
}
