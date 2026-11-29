//! Small, deterministic pixel flags for the terminal UI.
//!
//! Source patterns are 5×4 colour grids. They are rendered as six terminal
//! cells across two lines: three colour rows plus a half-row background gap.
//! `▀` carries the upper pair, `▄` the lower colour and gap, and `█` equal
//! pixels. No images, fonts or network access are used.

use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};

pub const MICRO_WIDTH: u16 = 6;
pub const MICRO_HEIGHT: u16 = 2;

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlagStyle {
    Iso,
    Half,
    Chips,
    Fractional,
    Micro,
}

#[allow(dead_code)]
impl FlagStyle {
    pub const ALL: [Self; 5] = [
        Self::Iso,
        Self::Half,
        Self::Chips,
        Self::Fractional,
        Self::Micro,
    ];

    pub fn next(self) -> Self {
        match self {
            Self::Iso => Self::Half,
            Self::Half => Self::Chips,
            Self::Chips => Self::Fractional,
            Self::Fractional => Self::Micro,
            Self::Micro => Self::Iso,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Iso => "iso",
            Self::Half => "half",
            Self::Chips => "chips",
            Self::Fractional => "frac",
            Self::Micro => "micro",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|style| style.as_str().eq_ignore_ascii_case(value.trim()))
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Iso => "ISO",
            Self::Half => "HALF",
            Self::Chips => "CHIPS",
            Self::Fractional => "FRAC",
            Self::Micro => "MICRO",
        }
    }

    pub fn width(self) -> u16 {
        match self {
            Self::Iso => 3,
            Self::Half => 4,
            Self::Chips => 3,
            Self::Fractional => 4,
            Self::Micro => MICRO_WIDTH,
        }
    }

    pub fn row_height(self) -> u16 {
        match self {
            Self::Micro => MICRO_HEIGHT,
            _ => 1,
        }
    }
}

type Rgb = (u8, u8, u8);

pub(crate) struct FlagDef {
    code: &'static str,
    palette: &'static [Rgb],
    rows: [&'static str; 4],
}

const FLAGS: &[FlagDef] = &[
    // Europe
    FlagDef {
        code: "RU",
        palette: &[(255, 255, 255), (0, 57, 166), (213, 43, 30)],
        rows: ["00000", "00000", "11111", "22222"],
    },
    FlagDef {
        code: "UA",
        palette: &[(0, 87, 183), (255, 215, 0)],
        rows: ["00000", "00000", "11111", "11111"],
    },
    FlagDef {
        code: "BY",
        palette: &[(206, 23, 32), (0, 150, 70), (255, 255, 255)],
        rows: ["00000", "00000", "00000", "11111"],
    },
    FlagDef {
        code: "KZ",
        palette: &[(0, 171, 220), (251, 194, 0)],
        rows: ["00000", "00100", "01110", "00000"],
    },
    FlagDef {
        code: "DE",
        palette: &[(0, 0, 0), (221, 0, 0), (255, 206, 0)],
        rows: ["00000", "11111", "22222", "22222"],
    },
    FlagDef {
        code: "NL",
        palette: &[(174, 28, 40), (255, 255, 255), (33, 70, 139)],
        rows: ["00000", "11111", "22222", "22222"],
    },
    FlagDef {
        code: "FR",
        palette: &[(0, 35, 149), (255, 255, 255), (237, 41, 57)],
        rows: ["00122", "00122", "00122", "00122"],
    },
    FlagDef {
        code: "IT",
        palette: &[(0, 146, 70), (255, 255, 255), (206, 43, 55)],
        rows: ["00122", "00122", "00122", "00122"],
    },
    FlagDef {
        code: "ES",
        palette: &[(170, 21, 27), (241, 191, 0)],
        rows: ["00000", "11111", "11111", "00000"],
    },
    FlagDef {
        code: "PT",
        palette: &[(0, 102, 0), (255, 0, 0), (255, 204, 0)],
        rows: ["00111", "00211", "00111", "00111"],
    },
    FlagDef {
        code: "GB",
        palette: &[(1, 33, 105), (255, 255, 255), (200, 16, 46)],
        rows: ["02020", "22222", "02020", "01010"],
    },
    FlagDef {
        code: "IE",
        palette: &[(22, 155, 98), (255, 255, 255), (255, 136, 62)],
        rows: ["00122", "00122", "00122", "00122"],
    },
    FlagDef {
        code: "BE",
        palette: &[(0, 0, 0), (253, 218, 36), (239, 51, 64)],
        rows: ["00122", "00122", "00122", "00122"],
    },
    FlagDef {
        code: "LU",
        palette: &[(237, 41, 57), (255, 255, 255), (0, 161, 233)],
        rows: ["00000", "11111", "22222", "22222"],
    },
    FlagDef {
        code: "CH",
        palette: &[(255, 0, 0), (255, 255, 255)],
        rows: ["00100", "01110", "00100", "00100"],
    },
    FlagDef {
        code: "AT",
        palette: &[(237, 41, 57), (255, 255, 255)],
        rows: ["00000", "11111", "11111", "00000"],
    },
    FlagDef {
        code: "SE",
        palette: &[(0, 106, 167), (254, 204, 0)],
        rows: ["00100", "11111", "00100", "00100"],
    },
    FlagDef {
        code: "NO",
        palette: &[(186, 12, 47), (255, 255, 255), (0, 32, 91)],
        rows: ["00100", "11211", "00100", "00100"],
    },
    FlagDef {
        code: "DK",
        palette: &[(200, 16, 46), (255, 255, 255)],
        rows: ["00100", "11111", "00100", "00100"],
    },
    FlagDef {
        code: "FI",
        palette: &[(255, 255, 255), (0, 53, 128)],
        rows: ["00100", "11111", "00100", "00100"],
    },
    FlagDef {
        code: "IS",
        palette: &[(2, 61, 139), (255, 255, 255), (215, 40, 40)],
        rows: ["00100", "11211", "00100", "00100"],
    },
    FlagDef {
        code: "PL",
        palette: &[(255, 255, 255), (215, 40, 40)],
        rows: ["00000", "00000", "11111", "11111"],
    },
    FlagDef {
        code: "CZ",
        palette: &[(255, 255, 255), (215, 40, 40), (17, 69, 126)],
        rows: ["22000", "22220", "22000", "11111"],
    },
    FlagDef {
        code: "SK",
        palette: &[(255, 255, 255), (11, 78, 162), (238, 28, 37)],
        rows: ["00000", "11111", "22222", "22222"],
    },
    FlagDef {
        code: "HU",
        palette: &[(206, 41, 57), (255, 255, 255), (67, 111, 77)],
        rows: ["00000", "11111", "22222", "22222"],
    },
    FlagDef {
        code: "RO",
        palette: &[(0, 43, 127), (252, 209, 22), (206, 17, 38)],
        rows: ["00122", "00122", "00122", "00122"],
    },
    FlagDef {
        code: "BG",
        palette: &[(255, 255, 255), (0, 150, 110), (214, 38, 18)],
        rows: ["00000", "11111", "22222", "22222"],
    },
    FlagDef {
        code: "GR",
        palette: &[(13, 94, 175), (255, 255, 255)],
        rows: ["01010", "11111", "01010", "10101"],
    },
    FlagDef {
        code: "TR",
        palette: &[(227, 10, 23), (255, 255, 255)],
        rows: ["00000", "01100", "00100", "00000"],
    },
    FlagDef {
        code: "EE",
        palette: &[(0, 114, 206), (0, 0, 0), (255, 255, 255)],
        rows: ["00000", "11111", "22222", "22222"],
    },
    FlagDef {
        code: "LV",
        palette: &[(158, 30, 53), (255, 255, 255)],
        rows: ["00000", "11111", "11111", "00000"],
    },
    FlagDef {
        code: "LT",
        palette: &[(253, 185, 19), (0, 106, 68), (193, 39, 45)],
        rows: ["00000", "11111", "22222", "22222"],
    },
    FlagDef {
        code: "MD",
        palette: &[(0, 70, 174), (255, 210, 0), (204, 9, 47)],
        rows: ["00122", "00122", "00122", "00122"],
    },
    FlagDef {
        code: "GE",
        palette: &[(255, 255, 255), (255, 0, 0)],
        rows: ["00100", "11111", "00100", "00100"],
    },
    FlagDef {
        code: "AM",
        palette: &[(217, 0, 18), (0, 51, 160), (242, 168, 0)],
        rows: ["00000", "11111", "22222", "22222"],
    },
    FlagDef {
        code: "AZ",
        palette: &[(0, 181, 226), (227, 10, 23), (0, 151, 57), (255, 255, 255)],
        rows: ["00000", "11111", "22222", "22222"],
    },
    FlagDef {
        code: "RS",
        palette: &[(198, 54, 60), (12, 64, 118), (255, 255, 255)],
        rows: ["00000", "11111", "22222", "22222"],
    },
    FlagDef {
        code: "HR",
        palette: &[(255, 0, 0), (255, 255, 255), (23, 23, 150)],
        rows: ["00000", "11111", "22222", "22222"],
    },
    FlagDef {
        code: "SI",
        palette: &[(255, 255, 255), (0, 92, 230), (237, 27, 36)],
        rows: ["00000", "11111", "22222", "22222"],
    },
    FlagDef {
        code: "AL",
        palette: &[(229, 0, 0), (0, 0, 0)],
        rows: ["00000", "00100", "01110", "00000"],
    },
    FlagDef {
        code: "MK",
        palette: &[(216, 0, 0), (255, 214, 0)],
        rows: ["00100", "01110", "00100", "00000"],
    },
    FlagDef {
        code: "BA",
        palette: &[(0, 0, 255), (255, 204, 0), (255, 255, 255)],
        rows: ["00001", "00011", "00111", "01111"],
    },
    FlagDef {
        code: "ME",
        palette: &[(200, 0, 0), (255, 204, 0)],
        rows: ["00000", "00100", "01110", "00000"],
    },
    FlagDef {
        code: "CY",
        palette: &[(255, 255, 255), (255, 153, 0)],
        rows: ["00000", "01110", "00100", "00000"],
    },
    FlagDef {
        code: "MT",
        palette: &[(255, 255, 255), (207, 20, 43)],
        rows: ["00111", "00111", "00111", "00111"],
    },
    // Americas
    FlagDef {
        code: "US",
        palette: &[(255, 255, 255), (178, 34, 52), (60, 59, 110)],
        rows: ["22000", "22000", "10101", "01010"],
    },
    FlagDef {
        code: "CA",
        palette: &[(255, 255, 255), (215, 40, 40)],
        rows: ["10001", "11111", "11011", "10001"],
    },
    FlagDef {
        code: "MX",
        palette: &[(0, 104, 71), (255, 255, 255), (206, 17, 38)],
        rows: ["00122", "00122", "00122", "00122"],
    },
    FlagDef {
        code: "BR",
        palette: &[(0, 156, 59), (255, 223, 0), (0, 39, 118), (255, 255, 255)],
        rows: ["00000", "01110", "00200", "00000"],
    },
    FlagDef {
        code: "AR",
        palette: &[(116, 172, 223), (255, 255, 255), (247, 179, 43)],
        rows: ["00000", "11111", "00200", "00000"],
    },
    // Asia
    FlagDef {
        code: "JP",
        palette: &[(255, 255, 255), (188, 0, 45)],
        rows: ["00000", "00100", "00100", "00000"],
    },
    FlagDef {
        code: "KR",
        palette: &[(255, 255, 255), (205, 46, 58), (0, 71, 160)],
        rows: ["00000", "01100", "00110", "00000"],
    },
    FlagDef {
        code: "CN",
        palette: &[(222, 41, 16), (255, 222, 0)],
        rows: ["00100", "01110", "00100", "00000"],
    },
    FlagDef {
        code: "HK",
        palette: &[(222, 41, 16), (255, 255, 255)],
        rows: ["00000", "01110", "00100", "00000"],
    },
    FlagDef {
        code: "TW",
        palette: &[(254, 0, 0), (0, 0, 149), (255, 255, 255)],
        rows: ["22000", "22110", "22000", "00000"],
    },
    FlagDef {
        code: "SG",
        palette: &[(237, 41, 57), (255, 255, 255)],
        rows: ["00000", "11111", "11111", "00000"],
    },
    FlagDef {
        code: "IN",
        palette: &[(255, 153, 51), (255, 255, 255), (19, 136, 8), (0, 0, 128)],
        rows: ["00000", "11111", "22222", "00300"],
    },
    FlagDef {
        code: "AE",
        palette: &[(0, 115, 47), (255, 255, 255), (0, 0, 0), (255, 0, 0)],
        rows: ["00000", "11111", "22222", "33333"],
    },
    FlagDef {
        code: "IL",
        palette: &[(255, 255, 255), (0, 56, 184)],
        rows: ["00000", "11111", "00100", "11111"],
    },
    FlagDef {
        code: "IR",
        palette: &[(35, 159, 64), (255, 255, 255), (218, 0, 0)],
        rows: ["00000", "11111", "22222", "00000"],
    },
    FlagDef {
        code: "VN",
        palette: &[(218, 37, 29), (255, 255, 0)],
        rows: ["00100", "01110", "00100", "00000"],
    },
    FlagDef {
        code: "TH",
        palette: &[(165, 25, 49), (255, 255, 255), (36, 40, 112)],
        rows: ["00000", "11111", "22222", "00000"],
    },
    FlagDef {
        code: "ID",
        palette: &[(206, 17, 38), (255, 255, 255)],
        rows: ["00000", "00000", "11111", "11111"],
    },
    FlagDef {
        code: "MY",
        palette: &[(1, 0, 102), (204, 0, 1), (255, 204, 0)],
        rows: ["00000", "10101", "11111", "10101"],
    },
    FlagDef {
        code: "PH",
        palette: &[(0, 56, 168), (206, 17, 38), (255, 255, 255)],
        rows: ["22000", "22000", "11111", "11111"],
    },
    // Oceania / Africa
    FlagDef {
        code: "AU",
        palette: &[(0, 36, 125), (255, 255, 255), (255, 0, 0)],
        rows: ["00000", "01110", "00100", "00000"],
    },
    FlagDef {
        code: "NZ",
        palette: &[(0, 36, 125), (255, 255, 255), (204, 0, 0)],
        rows: ["00000", "01010", "00100", "00000"],
    },
    FlagDef {
        code: "ZA",
        palette: &[
            (0, 122, 77),
            (255, 179, 0),
            (222, 56, 49),
            (0, 35, 149),
            (255, 255, 255),
        ],
        rows: ["00000", "11111", "22222", "33333"],
    },
    FlagDef {
        code: "EG",
        palette: &[(206, 17, 38), (255, 255, 255), (0, 0, 0)],
        rows: ["00000", "11111", "22222", "00000"],
    },
];

/// Looks up a local flag by ISO 3166-1 alpha-2 code.
pub(crate) fn lookup(code: &str) -> Option<&'static FlagDef> {
    FLAGS
        .iter()
        .find(|flag| flag.code.eq_ignore_ascii_case(code))
}

/// Extracts the first regional-indicator pair from a display name.
pub(crate) fn emoji_code(name: &str) -> Option<&'static str> {
    let chars: Vec<char> = name.chars().collect();
    for pair in chars.windows(2) {
        let a = pair[0] as u32;
        let b = pair[1] as u32;
        if (0x1F1E6..=0x1F1FF).contains(&a) && (0x1F1E6..=0x1F1FF).contains(&b) {
            let code =
                String::from_utf8(vec![b'A' + (a - 0x1F1E6) as u8, b'A' + (b - 0x1F1E6) as u8])
                    .ok()?;
            return lookup(&code).map(|flag| flag.code);
        }
    }
    None
}

/// Removes Unicode flag emoji from a server name; other text and emoji stay.
pub(crate) fn strip_emoji_flag(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut chars = name.chars().peekable();
    while let Some(ch) = chars.next() {
        let value = ch as u32;
        if (0x1F1E6..=0x1F1FF).contains(&value)
            && let Some(next) = chars.peek()
        {
            let next_value = *next as u32;
            if (0x1F1E6..=0x1F1FF).contains(&next_value) {
                chars.next();
                continue;
            }
        }
        out.push(ch);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Resolves metadata, an emoji flag or a country name in the server label.
pub(crate) fn country_code(metadata: Option<&str>, name: &str) -> Option<&'static str> {
    if let Some(code) = metadata.and_then(|value| {
        let value = value.trim();
        lookup(value)
            .map(|flag| flag.code)
            .or_else(|| hint_code(value))
    }) {
        return Some(code);
    }
    if let Some(code) = emoji_code(name) {
        return Some(code);
    }
    hint_code(name)
}

const HINTS: &[(&str, &[&str])] = &[
    (
        "RU",
        &[
            "russia",
            "russian",
            "россия",
            "москва",
            "moscow",
            "спб",
            "saint petersburg",
        ],
    ),
    ("UA", &["ukraine", "украина", "киев", "kyiv", "kharkiv"]),
    ("BY", &["belarus", "беларусь", "минск", "minsk"]),
    ("KZ", &["kazakhstan", "казахстан", "алматы", "almaty"]),
    (
        "US",
        &[
            "united states",
            "usa",
            "сша",
            "america",
            "new york",
            "miami",
            "los angeles",
            "seattle",
        ],
    ),
    ("CA", &["canada", "канада", "toronto", "montreal"]),
    (
        "GB",
        &[
            "united kingdom",
            "great britain",
            "england",
            "англия",
            "великобритания",
            "london",
            "лондон",
        ],
    ),
    (
        "DE",
        &[
            "germany",
            "германия",
            "frankfurt",
            "франкфурт",
            "berlin",
            "берлин",
        ],
    ),
    (
        "NL",
        &[
            "netherlands",
            "нидерланды",
            "holland",
            "amsterdam",
            "амстердам",
        ],
    ),
    ("FR", &["france", "франция", "paris", "париж", "marseille"]),
    ("IT", &["italy", "италия", "milan", "милан", "rome", "рим"]),
    ("ES", &["spain", "испания", "madrid", "мадрид"]),
    ("PT", &["portugal", "португалия", "lisbon", "лиссабон"]),
    ("SE", &["sweden", "швеция", "stockholm", "стокгольм"]),
    ("NO", &["norway", "норвегия", "oslo", "осло"]),
    ("DK", &["denmark", "дания", "copenhagen", "копенгаген"]),
    ("FI", &["finland", "финляндия", "helsinki", "хельсинки"]),
    ("IS", &["iceland", "исландия", "reykjavik", "рейкьявик"]),
    ("PL", &["poland", "польша", "warsaw", "варшава"]),
    ("CZ", &["czech", "чехия", "prague", "прага"]),
    ("SK", &["slovakia", "словакия", "bratislava"]),
    ("HU", &["hungary", "венгрия", "budapest", "будапешт"]),
    ("RO", &["romania", "румыния", "bucharest", "бухарест"]),
    ("BG", &["bulgaria", "болгария", "sofia", "софия"]),
    ("GR", &["greece", "греция", "athens", "афины"]),
    ("TR", &["turkey", "турция", "istanbul", "стамбул"]),
    ("CH", &["switzerland", "швейцария", "zurich", "цюрих"]),
    ("AT", &["austria", "австрия", "vienna", "вена"]),
    ("BE", &["belgium", "бельгия", "brussels", "брюссель"]),
    ("IE", &["ireland", "ирландия", "dublin", "дублин"]),
    (
        "JP",
        &["japan", "япония", "tokyo", "токио", "osaka", "осака"],
    ),
    ("KR", &["south korea", "korea", "корея", "seoul", "сеул"]),
    (
        "CN",
        &["china", "китай", "beijing", "пекин", "shanghai", "шанхай"],
    ),
    ("HK", &["hong kong", "гонконг"]),
    ("TW", &["taiwan", "тайвань", "taipei", "тайбэй"]),
    ("SG", &["singapore", "сингапур"]),
    ("IN", &["india", "индия", "mumbai", "мумбаи"]),
    ("AE", &["emirates", "uae", "оаэ", "dubai", "дубай"]),
    ("IL", &["israel", "израиль", "tel aviv", "тель-авив"]),
    ("IR", &["iran", "иран", "tehran", "тегеран"]),
    ("VN", &["vietnam", "вьетнам", "hanoi", "ханой"]),
    ("TH", &["thailand", "таиланд", "bangkok", "бангкок"]),
    ("ID", &["indonesia", "индонезия", "jakarta", "джакарта"]),
    ("MY", &["malaysia", "малайзия", "kuala lumpur"]),
    ("PH", &["philippines", "филиппины", "manila", "манила"]),
    ("AU", &["australia", "австралия", "sydney", "сидней"]),
    ("NZ", &["new zealand", "новая зеландия", "auckland"]),
    ("BR", &["brazil", "бразилия", "sao paulo", "сан-паулу"]),
    ("AR", &["argentina", "аргентина", "buenos aires"]),
    ("MX", &["mexico", "мексика", "mexico city"]),
    ("ZA", &["south africa", "юар", "johannesburg", "cape town"]),
    ("EG", &["egypt", "египет", "cairo", "каир"]),
];

fn hint_code(name: &str) -> Option<&'static str> {
    let text = name.to_lowercase();
    HINTS
        .iter()
        .find(|(_, words)| words.iter().any(|word| text.contains(word)))
        .map(|(code, _)| *code)
}

fn color(flag: &FlagDef, digit: u8) -> Color {
    let index = digit.checked_sub(b'0').map(usize::from).unwrap_or_default();
    let (r, g, b) = flag.palette.get(index).copied().unwrap_or((80, 80, 80));
    Color::Rgb(r, g, b)
}

pub(crate) fn width(style: FlagStyle) -> u16 {
    style.width()
}

pub(crate) fn row_height(style: FlagStyle) -> u16 {
    style.row_height()
}

/// Returns the horizontal colour bands if every source row is uniform.
fn band_runs(flag: &FlagDef) -> Option<Vec<u8>> {
    let mut runs = Vec::new();
    for row in flag.rows {
        let bytes = row.as_bytes();
        let first = *bytes.first()?;
        if bytes.iter().any(|value| *value != first) {
            return None;
        }
        if runs.last() != Some(&first) {
            runs.push(first);
        }
    }
    Some(runs)
}

fn iso_line(code: Option<&str>, muted: Color, width: u16) -> Line<'static> {
    let label = code.unwrap_or("?");
    let width = usize::from(width);
    Line::from(Span::styled(
        format!("{label:<width$}"),
        Style::default().fg(muted),
    ))
}

fn two_band(flag: &FlagDef) -> Option<[Color; 2]> {
    if flag.palette.len() != 2 {
        return None;
    }
    let runs = band_runs(flag)?;
    (runs.len() == 2).then(|| [color(flag, runs[0]), color(flag, runs[1])])
}

fn three_band(flag: &FlagDef) -> Option<[Color; 3]> {
    if flag.palette.len() < 3 {
        return None;
    }
    let runs = band_runs(flag)?;
    (runs.len() == 3).then(|| {
        [
            color(flag, runs[0]),
            color(flag, runs[1]),
            color(flag, runs[2]),
        ]
    })
}

fn half_line(code: Option<&str>, muted: Color) -> Line<'static> {
    let Some(flag) = code.and_then(lookup) else {
        return iso_line(None, muted, FlagStyle::Half.width());
    };
    let Some([top, bottom]) = two_band(flag) else {
        return iso_line(Some(flag.code), muted, FlagStyle::Half.width());
    };
    Line::from(
        (0..FlagStyle::Half.width() as usize)
            .map(|_| Span::styled("▀", Style::default().fg(top).bg(bottom)))
            .collect::<Vec<_>>(),
    )
}

fn chips_line(code: Option<&str>, muted: Color) -> Line<'static> {
    let Some(flag) = code.and_then(lookup) else {
        return iso_line(None, muted, FlagStyle::Chips.width());
    };
    let Some(colors) = three_band(flag) else {
        return iso_line(Some(flag.code), muted, FlagStyle::Chips.width());
    };
    Line::from(
        colors
            .into_iter()
            .map(|color| Span::styled("█", Style::default().fg(color)))
            .collect::<Vec<_>>(),
    )
}

/// Experimental one-line attempt: fractional top/bottom strokes expose the
/// limitation that a terminal cell has only foreground and background colours.
fn fractional_line(code: Option<&str>, muted: Color) -> Line<'static> {
    let Some(flag) = code.and_then(lookup) else {
        return iso_line(None, muted, FlagStyle::Fractional.width());
    };
    let Some([top, middle, bottom]) = three_band(flag) else {
        return iso_line(Some(flag.code), muted, FlagStyle::Fractional.width());
    };
    Line::from(vec![
        Span::styled("▔", Style::default().fg(top).bg(middle)),
        Span::styled("▀", Style::default().fg(top).bg(middle)),
        Span::styled("▄", Style::default().fg(bottom).bg(middle)),
        Span::styled("▁", Style::default().fg(bottom).bg(middle)),
    ])
}

fn micro_lines(code: Option<&str>, muted: Color, background: Color) -> [Line<'static>; 2] {
    let Some(flag) = code.and_then(lookup) else {
        return [
            Line::from(Span::styled("  ?   ", Style::default().fg(muted))),
            Line::from("      "),
        ];
    };
    let rows = if flag.rows[0] == flag.rows[1] {
        [flag.rows[0], flag.rows[2], flag.rows[3]]
    } else if flag.rows[2] == flag.rows[3] {
        [flag.rows[0], flag.rows[1], flag.rows[2]]
    } else {
        [flag.rows[0], flag.rows[1], flag.rows[3]]
    };
    let pixel = |row: usize, column: usize| -> Color {
        let source_column = column * 5 / MICRO_WIDTH as usize;
        let index = rows[row]
            .as_bytes()
            .get(source_column)
            .and_then(|value| value.checked_sub(b'0'))
            .unwrap_or(0) as usize;
        let (r, g, b) = flag.palette.get(index).copied().unwrap_or((80, 80, 80));
        Color::Rgb(r, g, b)
    };
    let top = Line::from(
        (0..MICRO_WIDTH as usize)
            .map(|column| {
                let upper = pixel(0, column);
                let lower = pixel(1, column);
                if upper == lower {
                    Span::styled("█", Style::default().fg(upper))
                } else {
                    Span::styled("▀", Style::default().fg(upper).bg(lower))
                }
            })
            .collect::<Vec<_>>(),
    );
    let bottom = Line::from(
        (0..MICRO_WIDTH as usize)
            .map(|column| {
                let upper = pixel(2, column);
                Span::styled("▄", Style::default().fg(background).bg(upper))
            })
            .collect::<Vec<_>>(),
    );
    [top, bottom]
}

pub(crate) fn lines(
    style: FlagStyle,
    code: Option<&str>,
    muted: Color,
    background: Color,
) -> Vec<Line<'static>> {
    match style {
        FlagStyle::Iso => vec![iso_line(code, muted, FlagStyle::Iso.width())],
        FlagStyle::Half => vec![half_line(code, muted)],
        FlagStyle::Chips => vec![chips_line(code, muted)],
        FlagStyle::Fractional => vec![fractional_line(code, muted)],
        FlagStyle::Micro => micro_lines(code, muted, background).to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_have_the_same_geometry_and_known_colours() {
        let ru = lookup("RU").unwrap();
        let jp = lookup("JP").unwrap();
        assert!(ru.rows.iter().all(|row| row.len() == 5));
        assert!(jp.rows.iter().all(|row| row.len() == 5));
        assert_eq!(ru.palette[0], (255, 255, 255));
        assert_eq!(jp.palette[1], (188, 0, 45));
        let rendered = lines(FlagStyle::Micro, Some("RU"), Color::Gray, Color::Black);
        assert_eq!(rendered.len(), 2);
        assert_eq!(rendered[0].spans.len(), MICRO_WIDTH as usize);
        assert_eq!(rendered[1].spans.len(), MICRO_WIDTH as usize);
        assert_eq!(
            lines(FlagStyle::Iso, Some("RU"), Color::Gray, Color::Black)[0]
                .spans
                .len(),
            1
        );
        assert_eq!(
            lines(FlagStyle::Half, Some("UA"), Color::Gray, Color::Black)[0]
                .spans
                .len(),
            4
        );
        assert_eq!(
            lines(FlagStyle::Chips, Some("RU"), Color::Gray, Color::Black)[0]
                .spans
                .len(),
            3
        );
        assert_eq!(
            lines(FlagStyle::Fractional, Some("RU"), Color::Gray, Color::Black)[0]
                .spans
                .len(),
            4
        );
    }

    #[test]
    fn detects_metadata_emoji_and_names_without_using_the_system_emoji_font() {
        assert_eq!(country_code(Some("de"), "Relay"), Some("DE"));
        assert_eq!(country_code(None, "🇯🇵 Tokyo edge"), Some("JP"));
        assert_eq!(country_code(None, "Amsterdam 01"), Some("NL"));
        assert_eq!(country_code(None, "Unknown node"), None);
        assert_eq!(strip_emoji_flag("🇷🇺 Москва"), "Москва");
        let unknown = lines(FlagStyle::Micro, None, Color::Gray, Color::Black);
        assert!(
            unknown[0]
                .spans
                .iter()
                .any(|span| span.content.contains('?'))
        );
    }

    #[test]
    fn all_definitions_are_well_formed() {
        for flag in FLAGS {
            assert_eq!(flag.code.len(), 2, "{}", flag.code);
            assert!(flag.code.bytes().all(|byte| byte.is_ascii_uppercase()));
            assert!(flag.rows.iter().all(|row| row.len() == 5));
            for row in flag.rows {
                for byte in row.bytes() {
                    let index = (byte - b'0') as usize;
                    assert!(
                        index < flag.palette.len(),
                        "{} has palette index {index}",
                        flag.code
                    );
                }
            }
        }
    }
}
