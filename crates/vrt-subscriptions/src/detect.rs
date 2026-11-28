use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use vrt_protocols::uri::{UriError, parse_uri};
use vrt_protocols::{Protocol, ServerProfile};

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("empty subscription body")]
    Empty,
    #[error("unrecognized subscription format")]
    UnrecognizedFormat,
    #[error("no valid servers found ({rejected} entries rejected)")]
    NoValidServers { rejected: usize },
    #[error(transparent)]
    Uri(#[from] UriError),
    #[error("json error: {0}")]
    Json(String),
    #[error("yaml error: {0}")]
    Yaml(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyFormat {
    UriList,
    Base64UriList,
    ClashYaml,
    XrayJson,
    SingboxJson,
    SingleUri,
}

#[derive(Debug)]
pub struct ImportOutcome {
    pub format: BodyFormat,
    pub servers: Vec<ServerProfile>,
    /// Per-entry errors: (line/entry hint, message). Never contains credentials.
    pub rejected: Vec<(String, String)>,
    /// Provider announce / profile title from headers or comments.
    pub profile_title: Option<String>,
}

const URI_SCHEMES: &[&str] = &[
    "vless://",
    "vmess://",
    "trojan://",
    "ss://",
    "hysteria2://",
    "hy2://",
    "tuic://",
    "socks://",
    "socks5://",
    "http://",
];

fn looks_like_uri(line: &str) -> bool {
    let l = line.to_lowercase();
    URI_SCHEMES.iter().any(|s| l.starts_with(s))
}

fn try_b64(body: &str) -> Option<String> {
    let compact: String = body.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.len() < 16 {
        return None;
    }
    // base64 alphabet check to avoid decoding random text
    if !compact.chars().all(|c| {
        c.is_ascii_alphanumeric() || c == '+' || c == '/' || c == '-' || c == '_' || c == '='
    }) {
        return None;
    }
    for engine in [&STANDARD, &STANDARD_NO_PAD, &URL_SAFE, &URL_SAFE_NO_PAD] {
        if let Ok(bytes) = engine.decode(&compact)
            && let Ok(text) = String::from_utf8(bytes)
            && text
                .chars()
                .all(|c| !c.is_control() || c == '\n' || c == '\r' || c == '\t')
        {
            return Some(text);
        }
    }
    None
}

/// Auto-detect format and import. Subscription bodies are untrusted input:
/// nothing here executes commands or trusts embedded file paths.
pub fn import_body(body: &str) -> Result<ImportOutcome, ImportError> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Err(ImportError::Empty);
    }

    // 1. JSON (Xray array/config or sing-box config)
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        let v: serde_json::Value =
            serde_json::from_str(trimmed).map_err(|e| ImportError::Json(e.to_string()))?;
        if let Some(out) = crate::singbox_json::try_import(&v)? {
            return Ok(out);
        }
        if let Some(out) = crate::xray_json::try_import(&v)? {
            return Ok(out);
        }
        return Err(ImportError::UnrecognizedFormat);
    }

    // 2. Clash/Mihomo YAML
    if trimmed.starts_with("proxies:")
        || trimmed.contains("\nproxies:")
        || trimmed.starts_with("mixed-port:")
        || trimmed.starts_with("port:")
    {
        return crate::clash::import_yaml(trimmed);
    }

    // 3. Plain URI list (possibly with comment lines)
    let lines: Vec<&str> = trimmed
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("//"))
        .collect();
    if !lines.is_empty() && lines.iter().all(|l| looks_like_uri(l)) {
        return import_uri_list(&lines, BodyFormat::UriList);
    }

    // 4. Base64-wrapped body (common subscription encoding)
    if let Some(decoded) = try_b64(trimmed) {
        let inner_lines: Vec<&str> = decoded
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect();
        if !inner_lines.is_empty() && inner_lines.iter().all(|l| looks_like_uri(l)) {
            return import_uri_list(&inner_lines, BodyFormat::Base64UriList);
        }
        // base64 of JSON/YAML — recurse once on decoded text
        if decoded.trim() != trimmed {
            return import_body(&decoded);
        }
    }

    // 5. Mixed list: some URIs, some junk — accept partial with rejection report
    let uri_lines: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| looks_like_uri(l))
        .collect();
    if !uri_lines.is_empty() {
        return import_uri_list(&uri_lines, BodyFormat::UriList);
    }

    Err(ImportError::UnrecognizedFormat)
}

fn import_uri_list(lines: &[&str], format: BodyFormat) -> Result<ImportOutcome, ImportError> {
    let mut servers = Vec::new();
    let mut rejected = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        match parse_uri(line) {
            Ok(p) => servers.push(p),
            Err(e) => {
                // hint = scheme + index only; never log the full URI (contains credentials)
                let scheme = line.split("://").next().unwrap_or("?");
                rejected.push((format!("{scheme}#{i}"), e.to_string()));
            }
        }
    }
    if servers.is_empty() {
        return Err(ImportError::NoValidServers {
            rejected: rejected.len(),
        });
    }
    let format = if servers.len() == 1 && lines.len() == 1 && format == BodyFormat::UriList {
        BodyFormat::SingleUri
    } else {
        format
    };
    Ok(ImportOutcome {
        format,
        servers,
        rejected,
        profile_title: None,
    })
}

/// Guess a country hint from emoji flags or common name patterns. Purely cosmetic.
pub fn country_hint_from_name(name: &str) -> Option<String> {
    // Regional indicator symbols -> ISO code
    let chars: Vec<char> = name.chars().collect();
    for w in chars.windows(2) {
        let (a, b) = (w[0] as u32, w[1] as u32);
        if (0x1F1E6..=0x1F1FF).contains(&a) && (0x1F1E6..=0x1F1FF).contains(&b) {
            let c1 = (a - 0x1F1E6 + b'A' as u32) as u8 as char;
            let c2 = (b - 0x1F1E6 + b'A' as u32) as u8 as char;
            return Some(format!("{c1}{c2}"));
        }
    }
    None
}

pub fn apply_hints(servers: &mut [ServerProfile]) {
    for s in servers {
        if s.country_hint.is_none() {
            s.country_hint = country_hint_from_name(&s.name);
        }
    }
}

/// Dedup by stable key, keeping first occurrence; returns removed count.
pub fn dedup(servers: &mut Vec<ServerProfile>) -> usize {
    let mut seen = std::collections::HashSet::new();
    let before = servers.len();
    servers.retain(|s| seen.insert(s.dedup_key()));
    before - servers.len()
}

pub fn protocol_supported_by_any_core(p: Protocol) -> bool {
    // Both cores together cover all modeled protocols.
    matches!(
        p,
        Protocol::Vless
            | Protocol::Vmess
            | Protocol::Trojan
            | Protocol::Shadowsocks
            | Protocol::Hysteria2
            | Protocol::Tuic
            | Protocol::Socks
            | Protocol::Http
            | Protocol::Wireguard
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: &str = "b831381d-6324-4d53-ad4f-8cda48b30811";

    fn sample_uris() -> String {
        format!(
            "vless://{UUID}@a.test:443?security=tls&sni=a.test#A\n\
             trojan://pw@b.test:443?sni=b.test#B\n\
             ss://YWVzLTI1Ni1nY206cHc=@c.test:8388#C\n"
        )
    }

    #[test]
    fn plain_list() {
        let out = import_body(&sample_uris()).unwrap();
        assert_eq!(out.format, BodyFormat::UriList);
        assert_eq!(out.servers.len(), 3);
        assert!(out.rejected.is_empty());
    }

    #[test]
    fn base64_list() {
        let enc = STANDARD.encode(sample_uris());
        let out = import_body(&enc).unwrap();
        assert_eq!(out.format, BodyFormat::Base64UriList);
        assert_eq!(out.servers.len(), 3);
    }

    #[test]
    fn base64_urlsafe_nopad() {
        let enc = URL_SAFE_NO_PAD.encode(sample_uris());
        let out = import_body(&enc).unwrap();
        assert_eq!(out.servers.len(), 3);
    }

    #[test]
    fn single_uri() {
        let out = import_body(&format!("vless://{UUID}@x:443?security=tls#One")).unwrap();
        assert_eq!(out.format, BodyFormat::SingleUri);
    }

    #[test]
    fn partial_rejection_reported_without_secrets() {
        let body =
            format!("vless://{UUID}@good.test:443?security=tls#OK\nvless://broken-no-at:443\n");
        let out = import_body(&body).unwrap();
        assert_eq!(out.servers.len(), 1);
        assert_eq!(out.rejected.len(), 1);
        assert!(!out.rejected[0].0.contains("broken"));
    }

    #[test]
    fn empty_and_garbage() {
        assert!(matches!(import_body(""), Err(ImportError::Empty)));
        assert!(matches!(
            import_body("hello world this is not a subscription"),
            Err(ImportError::UnrecognizedFormat)
        ));
    }

    #[test]
    fn flag_emoji_hint() {
        assert_eq!(
            country_hint_from_name("🇳🇱 Amsterdam").as_deref(),
            Some("NL")
        );
        assert_eq!(country_hint_from_name("Germany 01"), None);
    }

    #[test]
    fn dedup_works() {
        let mut out = import_body(&sample_uris()).unwrap();
        let dup = out.servers[0].clone();
        out.servers.push(dup);
        assert_eq!(dedup(&mut out.servers), 1);
        assert_eq!(out.servers.len(), 3);
    }

    #[test]
    fn comment_lines_ignored() {
        let body = format!(
            "# provider announce\n// another comment\nvless://{UUID}@a:443?security=tls#X\n"
        );
        let out = import_body(&body).unwrap();
        assert_eq!(out.servers.len(), 1);
    }
}
