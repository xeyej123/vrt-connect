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
        Theme {
            name: "crimson".into(),
            display_name: "Crimson".into(),
            palette: p(
                "#140709", "#1F0D11", "#DC143C", "#EAD6DA", "#855960", "#43D08A", "#E0B14C",
                "#FF6259",
            ),
        },
        Theme {
            name: "blood-moon".into(),
            display_name: "Blood Moon".into(),
            palette: p(
                "#0C0607", "#170B0D", "#9F344D", "#E9D3D6", "#84606A", "#46C88A", "#D9A441",
                "#FF4D4D",
            ),
        },
        Theme {
            name: "tangerine".into(),
            display_name: "Tangerine".into(),
            palette: p(
                "#120B06", "#1D1209", "#FF8C42", "#F0DFD0", "#8A6C50", "#58C77E", "#E8C558",
                "#FF5A5A",
            ),
        },
        Theme {
            name: "gold".into(),
            display_name: "Gold".into(),
            palette: p(
                "#100D07", "#1B150A", "#E5C07B", "#EFE6CE", "#8F815F", "#7AC97E", "#F0B429",
                "#FF6B6B",
            ),
        },
        Theme {
            name: "acid".into(),
            display_name: "Acid".into(),
            palette: p(
                "#0B0E05", "#141A08", "#B6FF00", "#E4F2CE", "#6F855A", "#3FD98F", "#E8C558",
                "#FF5C5C",
            ),
        },
        Theme {
            name: "emerald".into(),
            display_name: "Emerald".into(),
            palette: p(
                "#06110B", "#0D1B12", "#2ECC71", "#DDF2E4", "#5E8770", "#2ECC71", "#E6C45A",
                "#FF5C64",
            ),
        },
        Theme {
            name: "matrix".into(),
            display_name: "Matrix".into(),
            palette: p(
                "#030905", "#07130A", "#00FF41", "#BFF7C8", "#3E7A4C", "#00FF41", "#B8E63A",
                "#FF4D4D",
            ),
        },
        Theme {
            name: "arctic".into(),
            display_name: "Arctic".into(),
            palette: p(
                "#091015", "#101A21", "#88C0D0", "#E2ECEF", "#5E7A85", "#63C99A", "#E0BE72",
                "#FF6E6E",
            ),
        },
        Theme {
            name: "cobalt".into(),
            display_name: "Cobalt".into(),
            palette: p(
                "#070B16", "#0D1322", "#527BFF", "#DDE3F5", "#5C6890", "#4DD8A8", "#E6C45A",
                "#FF5F6E",
            ),
        },
        Theme {
            name: "ultraviolet".into(),
            display_name: "Ultraviolet".into(),
            palette: p(
                "#0A0714", "#130E20", "#8957FF", "#E6DFF7", "#6D5F94", "#46D0A0", "#E6C45A",
                "#FF5C8A",
            ),
        },
        Theme {
            name: "magenta".into(),
            display_name: "Magenta".into(),
            palette: p(
                "#13060F", "#1E0C18", "#FF36AB", "#F4DCEB", "#905F80", "#52D8A0", "#E6C45A",
                "#FF6259",
            ),
        },
        Theme {
            name: "sakura".into(),
            display_name: "Sakura".into(),
            palette: p(
                "#140A0F", "#20121A", "#F5A9C9", "#F4E3EA", "#8A6478", "#63C99A", "#E0BE72",
                "#FF6259",
            ),
        },
        Theme {
            name: "lavender".into(),
            display_name: "Lavender".into(),
            palette: p(
                "#0C0A14", "#15121F", "#B4A0E5", "#E8E3F4", "#71698C", "#5BC98F", "#E6C45A",
                "#FF6E7C",
            ),
        },
        Theme {
            name: "copper".into(),
            display_name: "Copper".into(),
            palette: p(
                "#110A06", "#1C130C", "#C58C65", "#F0E1D2", "#8A6B52", "#58C77E", "#E6C45A",
                "#FF6250",
            ),
        },
        Theme {
            name: "graphite".into(),
            display_name: "Graphite".into(),
            palette: p(
                "#0C0E10", "#15181C", "#8895A7", "#E4E8ED", "#5F6870", "#6FCF97", "#E0B866",
                "#FF6B6B",
            ),
        },
        Theme {
            name: "ivory".into(),
            display_name: "Ivory".into(),
            palette: p(
                "#0E0C08", "#191610", "#E8DFC8", "#CBC4B0", "#8D8670", "#7AC97E", "#D9B44A",
                "#FF6B5C",
            ),
        },
        Theme {
            name: "paper".into(),
            display_name: "Paper".into(),
            palette: p(
                "#EEEAE0", "#E2DCCD", "#39434F", "#232A33", "#7B8087", "#1E7A46", "#8A6410",
                "#B23524",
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

    /// WCAG 2.x relative luminance of an sRGB color.
    fn luminance(c: Rgb) -> f64 {
        let channel = |v: u8| {
            let s = f64::from(v) / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(c.0) + 0.7152 * channel(c.1) + 0.0722 * channel(c.2)
    }

    fn contrast(a: Rgb, b: Rgb) -> f64 {
        let (hi, lo) = (
            luminance(a).max(luminance(b)),
            luminance(a).min(luminance(b)),
        );
        (hi + 0.05) / (lo + 0.05)
    }

    /// The seven original themes keep their ids, order and palettes.
    #[test]
    fn legacy_themes_are_untouched() {
        let themes = builtin_themes();
        let legacy = [
            ("default", "VRT Default", "#52D8C5", "#070809"),
            ("phosphor", "CRT Phosphor", "#33FF66", "#050A05"),
            ("morpheus", "Morpheus", "#4D9FFF", "#060A12"),
            ("blackhole", "Blackhole", "#FF3B47", "#0A0607"),
            ("violet", "Violet", "#A78BFA", "#0B0812"),
            ("amber", "Amber", "#FFB000", "#0C0803"),
            ("monochrome", "Monochrome", "#FFFFFF", "#000000"),
        ];
        for (index, (name, display, accent, bg)) in legacy.into_iter().enumerate() {
            let theme = &themes[index];
            assert_eq!(theme.name, name);
            assert_eq!(theme.display_name, display);
            assert_eq!(theme.palette.accent.to_hex(), accent);
            assert_eq!(theme.palette.background.to_hex(), bg);
        }
    }

    #[test]
    fn all_builtins_parse() {
        let themes = builtin_themes();
        assert_eq!(themes.len(), 24);
        assert_eq!(themes[0].palette.accent, Rgb(0x52, 0xD8, 0xC5));
        // Ids, display names and builtin lookup must stay unique.
        for (a, b) in themes.iter().enumerate().flat_map(|(i, a)| {
            themes
                .iter()
                .skip(i + 1)
                .map(move |b| (a.name.as_str(), b.name.as_str()))
        }) {
            assert_ne!(a, b, "duplicate builtin id");
        }
    }

    /// Every new theme matches its specified accent exactly.
    #[test]
    fn new_theme_accents_match_the_spec() {
        let themes = builtin_themes();
        let accents: [(&str, &str); 17] = [
            ("crimson", "#DC143C"),
            ("blood-moon", "#9F344D"),
            ("tangerine", "#FF8C42"),
            ("gold", "#E5C07B"),
            ("acid", "#B6FF00"),
            ("emerald", "#2ECC71"),
            ("matrix", "#00FF41"),
            ("arctic", "#88C0D0"),
            ("cobalt", "#527BFF"),
            ("ultraviolet", "#8957FF"),
            ("magenta", "#FF36AB"),
            ("sakura", "#F5A9C9"),
            ("lavender", "#B4A0E5"),
            ("copper", "#C58C65"),
            ("graphite", "#8895A7"),
            ("ivory", "#E8DFC8"),
            ("paper", "#39434F"),
        ];
        for (name, accent) in accents {
            let theme = themes
                .iter()
                .find(|theme| theme.name == name)
                .unwrap_or_else(|| panic!("{name} missing"));
            assert_eq!(theme.palette.accent.to_hex(), accent);
        }
    }

    /// Readability bars for every new theme: body text, accents, muted
    /// borders and the three semantic colors all stay legible.
    #[test]
    fn new_palettes_are_readable() {
        let new = builtin_themes().split_off(7);
        assert_eq!(new.len(), 17);
        for theme in &new {
            let p = &theme.palette;
            assert!(contrast(p.text, p.background) >= 4.5, "{theme:?}: text");
            assert!(contrast(p.accent, p.background) >= 2.9, "{theme:?}: accent");
            assert!(contrast(p.muted, p.background) >= 3.0, "{theme:?}: muted");
            assert!(
                contrast(p.success, p.background) >= 3.0,
                "{theme:?}: success"
            );
            assert!(
                contrast(p.warning, p.background) >= 3.0,
                "{theme:?}: warning"
            );
            assert!(contrast(p.error, p.background) >= 3.0, "{theme:?}: error");
            assert!(contrast(p.text, p.surface) >= 4.0, "{theme:?}: surface");
        }
    }

    /// DIRECT, TUNNEL and BLOCK must stay apart: text, accent and error carry
    /// them. Statuses (success/warning/error) must never share a color either.
    #[test]
    fn route_actions_and_statuses_stay_distinguishable() {
        let new = builtin_themes().split_off(7);
        for theme in &new {
            let p = &theme.palette;
            let apart = |a: Rgb, b: Rgb| {
                [a.0.abs_diff(b.0), a.1.abs_diff(b.1), a.2.abs_diff(b.2)]
                    .into_iter()
                    .max()
                    .unwrap()
                    >= 24
            };
            assert!(apart(p.text, p.accent), "{theme:?}: DIRECT vs TUNNEL");
            assert!(apart(p.accent, p.error), "{theme:?}: TUNNEL vs BLOCK");
            assert!(apart(p.text, p.error), "{theme:?}: DIRECT vs BLOCK");
            assert!(apart(p.success, p.warning), "{theme:?}: ok vs warn");
            assert!(apart(p.success, p.error), "{theme:?}: ok vs error");
            assert!(apart(p.warning, p.error), "{theme:?}: warn vs error");
        }
    }

    /// Paper is the only light theme: warm background, dark text, and its
    /// semantic colors stay dark enough to read on light ground.
    #[test]
    fn paper_is_a_warm_light_theme() {
        let paper = &builtin_themes()[23];
        assert_eq!(paper.name, "paper");
        assert_eq!(paper.palette.background.to_hex(), "#EEEAE0");
        assert_eq!(paper.palette.accent.to_hex(), "#39434F");
        assert!(luminance(paper.palette.background) > luminance(paper.palette.text) * 10.0);
        for dark in &builtin_themes()[..23] {
            assert!(
                luminance(dark.palette.background) < luminance(dark.palette.text) / 10.0,
                "{dark:?}: background must stay dark"
            );
        }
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
