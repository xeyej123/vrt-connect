//! Offline country identification for untrusted profile labels.

use std::{collections::HashMap, sync::OnceLock};

pub struct Country {
    pub code: &'static str,
    pub english: &'static str,
    pub russian: &'static str,
    pub index: usize,
}

struct Countries {
    entries: Vec<Country>,
    codes: HashMap<&'static str, usize>,
    names: HashMap<String, Option<usize>>,
    max_words: usize,
}

fn countries() -> &'static Countries {
    static DATA: OnceLock<Countries> = OnceLock::new();
    DATA.get_or_init(|| {
        let mut data = Countries {
            entries: Vec::new(),
            codes: HashMap::new(),
            names: HashMap::new(),
            max_words: 0,
        };
        for line in include_str!("countries.tsv").lines() {
            let mut fields = line.split('\t');
            let (code, alpha3, english, russian) = (
                fields.next().unwrap(),
                fields.next().unwrap(),
                fields.next().unwrap(),
                fields.next().unwrap(),
            );
            let index = data.entries.len();
            data.entries.push(Country {
                code,
                english,
                russian,
                index,
            });
            data.codes.extend([(code, index), (alpha3, index)]);
            for name in [english, russian].into_iter().chain(fields) {
                data.add(name, index);
            }
        }
        data.codes.insert("UK", data.codes["GB"]);
        for (code, names) in [
            (
                "GB",
                &[
                    "great britain",
                    "britain",
                    "england",
                    "великая британия",
                    "англия",
                ][..],
            ),
            (
                "US",
                &["сша", "соединенные штаты америки", "u s a", "new mexico"],
            ),
            ("AE", &["оаэ", "uae", "арабские эмираты"]),
            ("ZA", &["юар", "южно африканская республика"]),
            ("RU", &["российская федерация", "рф", "russian federation"]),
            ("NL", &["holland", "голландия"]),
            ("TR", &["turkiye", "turkey"]),
            ("CZ", &["czech", "czech republic", "чешская республика"]),
            (
                "KR",
                &["южная корея", "республика корея", "republic of korea"],
            ),
            ("KP", &["северная корея", "кндр", "north korea"]),
            ("TW", &["тайвань", "taiwan"]),
            (
                "CI",
                &["cote d ivoire", "ivory coast", "берег слоновой кости"],
            ),
            (
                "TZ",
                &[
                    "united republic of tanzania",
                    "объединенная республика танзания",
                ],
            ),
            (
                "TT",
                &["trinidad and tobago", "port of spain", "порт оф спейн"],
            ),
            ("VN", &["viet nam", "вьет нам"]),
            ("MM", &["burma", "бирма"]),
            ("SZ", &["swaziland", "свазиленд"]),
            ("CV", &["cape verde", "кабо верде"]),
            ("AX", &["aland islands", "аландские острова"]),
            ("CD", &["dr congo", "congo kinshasa", "др конго"]),
            ("CG", &["republic of congo", "республика конго"]),
        ] {
            for name in names {
                data.add(name, data.codes[code]);
            }
        }
        for ambiguous in [
            "congo",
            "конго",
            "korea",
            "корея",
            "virgin islands",
            "america",
            "америка",
        ] {
            data.names.remove(ambiguous);
        }
        data
    })
}

impl Countries {
    fn add(&mut self, name: &str, index: usize) {
        let name = normalize(name);
        self.max_words = self.max_words.max(name.split_whitespace().count());
        self.names
            .entry(name)
            .and_modify(|old| {
                if *old != Some(index) {
                    *old = None;
                }
            })
            .or_insert(Some(index));
    }

    fn code(&self, code: &str) -> Option<&Country> {
        if !matches!(code.len(), 2 | 3) || !code.bytes().all(|ch| ch.is_ascii_alphabetic()) {
            return None;
        }
        let mut upper = [0u8; 3];
        for (back, ch) in upper.iter_mut().zip(code.bytes()) {
            *back = ch.to_ascii_uppercase();
        }
        let index = self
            .codes
            .get(std::str::from_utf8(&upper[..code.len()]).ok()?)?;
        Some(&self.entries[*index])
    }
}

pub fn all() -> &'static [Country] {
    &countries().entries
}

pub fn by_code(code: &str) -> Option<&'static Country> {
    countries().code(code)
}

fn normalize(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    let mut boundary = false;
    for ch in value.chars().flat_map(char::to_lowercase) {
        if ch.is_alphabetic() {
            if boundary && !result.is_empty() {
                result.push(' ');
            }
            result.push(if ch == 'ё' { 'е' } else { ch });
            boundary = false;
        } else {
            boundary = true;
        }
    }
    result
}

pub fn is_regional_indicator(ch: char) -> bool {
    ('🇦'..='🇿').contains(&ch)
}

/// Only complete ISO regional-indicator pairs. Conflicting pairs are ambiguous.
pub fn emoji_country(label: &str) -> Option<&'static Country> {
    let mut found: Option<&Country> = None;
    let mut chars = label.chars().peekable();
    while let Some(ch) = chars.next() {
        if is_regional_indicator(ch)
            && chars
                .peek()
                .is_some_and(|&next| is_regional_indicator(next))
        {
            let second = chars.next().unwrap();
            let code = [
                b'A' + (ch as u32 - '🇦' as u32) as u8,
                b'A' + (second as u32 - '🇦' as u32) as u8,
            ];
            if let Some(country) = by_code(std::str::from_utf8(&code).ok()?) {
                if found.is_some_and(|old| old.code != country.code) {
                    return None;
                }
                found = Some(country);
            }
        }
    }
    found
}

pub fn from_metadata(value: &str) -> Option<&'static Country> {
    let data = countries();
    data.code(value.trim())
        .or_else(|| emoji_country(value))
        .or_else(|| {
            let index = data.names.get(&normalize(value)).copied().flatten()?;
            Some(&data.entries[index])
        })
}

fn explicit_code(label: &str) -> Option<&'static Country> {
    // Only match uppercase ISO labels at an explicit boundary. Never match
    // ordinary words such as "in", "to" and "no" as country codes.
    for field in label.split(['[', ']', '(', ')', '|', '·', ':', '#', '_', '-', '–', '—']) {
        let field = field.trim();
        let end = field
            .find(|ch: char| !ch.is_ascii_uppercase())
            .unwrap_or(field.len());
        let tail = field[end..].trim_start();
        if (tail.is_empty() || tail.starts_with(|ch: char| ch.is_ascii_digit()))
            && let Some(country) = by_code(&field[..end])
        {
            return Some(country);
        }
    }
    None
}

pub fn resolve(hint: Option<&str>, label: &str) -> Option<&'static Country> {
    if let Some(country) = hint
        .and_then(from_metadata)
        .or_else(|| emoji_country(label))
        .or_else(|| explicit_code(label))
    {
        return Some(country);
    }
    let data = countries();
    let normalized = normalize(label);
    let starts: Vec<_> = std::iter::once(0)
        .chain(normalized.match_indices(' ').map(|(index, _)| index + 1))
        .collect();
    for size in (1..=starts.len().min(data.max_words)).rev() {
        let mut found = None;
        for (word, &first) in starts.iter().take(starts.len() + 1 - size).enumerate() {
            let end = starts
                .get(word + size)
                .map_or(normalized.len(), |next| next - 1);
            if let Some(index) = data.names.get(&normalized[first..end]).copied().flatten() {
                if found.is_some_and(|old| old != index) {
                    return None;
                }
                found = Some(index);
            }
        }
        if let Some(index) = found {
            return Some(&data.entries[index]);
        }
    }
    city_code(&normalized)
}

fn city_code(label: &str) -> Option<&'static Country> {
    let mut found: Option<&Country> = None;
    for (code, cities) in [
        ("DE", "berlin|берлин|frankfurt|франкфурт"),
        ("NL", "amsterdam|амстердам"),
        ("RU", "moscow|москва|saint petersburg|санкт петербург|спб"),
        ("GB", "london|лондон"),
        (
            "US",
            "new york|нью йорк|los angeles|лос анджелес|miami|майами|seattle",
        ),
        ("JP", "tokyo|токио|osaka|осака|東京"),
        ("FR", "paris|париж|marseille"),
        ("FI", "helsinki|хельсинки"),
        ("SE", "stockholm|стокгольм"),
        ("NO", "oslo|осло"),
        ("DK", "copenhagen|копенгаген"),
        ("PL", "warsaw|варшава"),
        ("TR", "istanbul|стамбул"),
        ("IT", "milan|милан|rome|рим"),
        ("ES", "madrid|мадрид"),
        ("CH", "zurich|цюрих"),
        ("UA", "kyiv|kiev|киев|kharkiv|харьков"),
        ("BY", "minsk|минск"),
        ("KZ", "almaty|алматы"),
        ("BR", "sao paulo|сан паулу"),
        ("CA", "toronto|торонто|montreal|монреаль"),
        ("KR", "seoul|сеул"),
        ("HK", "hong kong|гонконг"),
        ("TW", "taipei|тайбэй"),
        ("AE", "dubai|дубай"),
        ("IL", "tel aviv|тель авив"),
        ("IN", "mumbai|мумбаи"),
        ("TZ", "dar es salaam|дар эс салам"),
        ("TG", "lome|ломе"),
        ("TT", "port of spain|порт оф спейн"),
        ("TM", "ashgabat|ашхабад"),
        ("UG", "kampala|кампала"),
        ("UZ", "tashkent|ташкент"),
        ("UY", "montevideo|монтевидео"),
        ("FJ", "suva|сува"),
        ("TD", "n djamena|нджамена"),
    ] {
        if cities.split('|').any(|name| {
            label.match_indices(name).any(|(at, text)| {
                (at == 0 || label.as_bytes()[at - 1] == b' ')
                    && (at + text.len() == label.len() || label.as_bytes()[at + text.len()] == b' ')
            })
        }) {
            if found.is_some_and(|old| old.code != code) {
                return None;
            }
            found = by_code(code);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(hint: Option<&str>, name: &str) -> Option<&'static str> {
        resolve(hint, name).map(|country| country.code)
    }

    #[test]
    fn covers_iso_codes_and_requested_bilingual_names() {
        assert_eq!(all().len(), 249);
        for country in all() {
            assert_eq!(by_code(country.code).unwrap().index, country.index);
        }
        for (iso, en, ru) in [
            ("TZ", "Tanzania", "Танзания"),
            ("TG", "Togo", "Того"),
            ("TT", "Trinidad and Tobago", "Тринидад и Тобаго"),
            ("TN", "Tunisia", "Тунис"),
            ("TM", "Turkmenistan", "Туркменистан"),
            ("UG", "Uganda", "Уганда"),
            ("UZ", "Uzbekistan", "Узбекистан"),
            ("UY", "Uruguay", "Уругвай"),
            ("FJ", "Fiji", "Фиджи"),
            ("TD", "Chad", "Чад"),
            ("CL", "Chile", "Чили"),
        ] {
            for name in [en, ru] {
                assert_eq!(code(None, &format!("node-{name}07 | Premium")), Some(iso));
            }
        }
    }

    #[test]
    fn uses_metadata_then_flags_and_distinguishes_tokens_and_ambiguous_labels() {
        assert_eq!(code(Some("uk"), "🇯🇵 Tokyo"), Some("GB"));
        assert_eq!(code(Some("invalid"), "🇿🇿 then 🇹🇿 Tanzania"), Some("TZ"));
        assert_eq!(code(None, "[FJ] 01"), Some("FJ"));
        assert_eq!(code(None, "Port of Spain #01"), Some("TT"));
        assert_eq!(code(None, "South Korea · Seoul"), Some("KR"));
        assert_eq!(code(None, "Côte d’Ivoire 4"), Some("CI"));
        assert_eq!(code(None, "Amsterdam 01"), Some("NL"));
        assert_eq!(code(None, "chadderton tornado brazilian usenet"), None);
        assert_eq!(code(None, "Germany or Japan"), None);
        assert_eq!(code(None, "🇫🇷 🇩🇪"), None);
    }
}
