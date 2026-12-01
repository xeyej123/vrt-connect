use serde_json::Value;
use vrt_config::{RouteAction, SplitMode, SplitRule};

/// Rules for the sing-box TUN inbound, in user-defined priority order.
#[derive(Debug, Clone, Default)]
pub struct CompiledSplit {
    pub rules: Vec<Value>,
    pub(crate) mode: SplitMode,
    pub(crate) unsupported: Option<SplitError>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SplitError {
    #[error("enabled application rule {0} requires a drive-qualified Windows executable path")]
    Path(usize),
    #[error("enabled application rule {0} requires process ancestry matching")]
    Ancestry(usize),
}

impl CompiledSplit {
    pub fn error(&self) -> Option<&SplitError> {
        self.unsupported.as_ref()
    }
}

pub fn compile_split_rules(mode: SplitMode, rules: &[SplitRule]) -> CompiledSplit {
    let mut out = CompiledSplit {
        mode,
        ..Default::default()
    };
    for (i, rule) in rules.iter().enumerate().filter(|(_, rule)| rule.enabled) {
        let path = clean_exe_path(&rule.path);
        let error = if rule.include_children {
            Some(SplitError::Ancestry(i + 1))
        } else if !is_full_exe_path(&path) {
            Some(SplitError::Path(i + 1))
        } else {
            None
        };
        if let Some(error) = error {
            out.unsupported = Some(error);
            return out;
        }
        // sing-box's exact process_path matcher is case-sensitive. Quote the
        // Windows path as a literal and anchor both ends of the Go regexp.
        let mut pattern = String::from("(?i)^");
        for ch in path.chars() {
            if r"\.+*?()|[]{}^$".contains(ch) {
                pattern.push('\\');
            }
            pattern.push(ch);
        }
        pattern.push('$');
        let mut native = serde_json::json!({"inbound": "tun-in", "process_path_regex": [pattern]});
        match rule.action {
            RouteAction::Direct => {
                native["action"] = "route".into();
                native["outbound"] = "direct".into();
            }
            RouteAction::Tunnel => {
                native["action"] = "route".into();
                native["outbound"] = "proxy".into();
            }
            RouteAction::Block => native["action"] = "reject".into(),
        }
        out.rules.push(native);
    }
    out
}

fn is_full_exe_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() > 7
        && bytes[0].is_ascii_alphabetic()
        && &bytes[1..3] == b":\\"
        && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".exe")
        && !path[3..]
            .chars()
            .any(|ch| ch.is_control() || "<>:\"|?*".contains(ch))
        && path[3..]
            .split('\\')
            .all(|part| !part.is_empty() && !part.ends_with(['.', ' ']))
}

/// Effective action for a process under the current mode, given matched rules.
pub fn effective_action(mode: SplitMode, matched: Option<RouteAction>) -> RouteAction {
    match matched {
        Some(a) => a,
        None => match mode {
            SplitMode::Exclude => RouteAction::Tunnel,
            SplitMode::Include => RouteAction::Direct,
        },
    }
}

/// Normalize a Windows executable path for rule matching:
/// lowercase, backslashes, no `\??\` NT prefix, no surrounding quotes.
pub fn normalize_exe_path(path: &str) -> String {
    clean_exe_path(path).to_lowercase()
}

fn clean_exe_path(path: &str) -> String {
    let p = path.trim().trim_matches('"');
    let p = p
        .strip_prefix(r"\??\")
        .or_else(|| p.strip_prefix(r"\\?\"))
        .unwrap_or(p);
    p.replace('/', "\\")
}

/// Match a process path against a rule. Bare image names only match when the
/// rule explicitly opts in via a `*\name.exe` pattern; plain names never match.
pub fn rule_matches(rule: &SplitRule, process_path: &str) -> bool {
    if !rule.enabled {
        return false;
    }
    let rp = normalize_exe_path(&rule.path);
    let pp = normalize_exe_path(process_path);
    if let Some(suffix) = rp.strip_prefix("*\\") {
        pp.ends_with(&format!("\\{suffix}")) || pp == suffix
    } else {
        // Full-path rules only: a bare image name must never match anything.
        rp.contains('\\') && rp == pp
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(path: &str, action: RouteAction) -> SplitRule {
        SplitRule {
            path: path.into(),
            action,
            enabled: true,
            include_children: false,
            label: None,
        }
    }

    #[test]
    fn full_path_match_case_insensitive() {
        let r = rule(r"C:\Program Files\Java\bin\javaw.exe", RouteAction::Direct);
        assert!(rule_matches(&r, r"c:\program files\java\bin\JAVAW.EXE"));
        assert!(!rule_matches(&r, r"D:\other\javaw.exe"));
    }

    #[test]
    fn bare_name_never_matches_by_default() {
        let r = rule("javaw.exe", RouteAction::Direct);
        assert!(!rule_matches(&r, r"C:\x\javaw.exe"));
        assert!(!rule_matches(&r, "javaw.exe"));
    }

    #[test]
    fn explicit_wildcard_suffix_matches() {
        let r = rule(r"*\bin\javaw.exe", RouteAction::Direct);
        assert!(rule_matches(&r, r"C:\Program Files\Java\bin\javaw.exe"));
        assert!(!rule_matches(&r, r"C:\evil\javaw.exe"));
    }

    #[test]
    fn nt_prefix_and_slashes_normalized() {
        let r = rule(r"C:/Games/Minecraft/java.exe", RouteAction::Direct);
        assert!(rule_matches(&r, r"\??\C:\Games\Minecraft\java.exe"));
    }

    #[test]
    fn disabled_rule_skipped() {
        let mut r = rule(r"C:\a\b.exe", RouteAction::Direct);
        r.enabled = false;
        assert!(!rule_matches(&r, r"C:\a\b.exe"));
        let compiled = compile_split_rules(SplitMode::Exclude, &[r]);
        assert!(compiled.rules.is_empty());
        assert_eq!(compiled.unsupported, None);
    }

    #[test]
    fn effective_action_defaults() {
        assert_eq!(
            effective_action(SplitMode::Exclude, None),
            RouteAction::Tunnel
        );
        assert_eq!(
            effective_action(SplitMode::Include, None),
            RouteAction::Direct
        );
        assert_eq!(
            effective_action(SplitMode::Exclude, Some(RouteAction::Block)),
            RouteAction::Block
        );
    }

    #[test]
    fn app_rules_use_literal_paths_and_first_match_order() {
        let rules = [
            rule(r"C:\Apps (x86)\app.exe", RouteAction::Block),
            rule(r"C:\Apps (x86)\app.exe", RouteAction::Direct),
        ];
        let c = compile_split_rules(SplitMode::Include, &rules);
        assert_eq!(c.unsupported, None);
        assert_eq!(
            c.rules[0]["process_path_regex"][0],
            r"(?i)^C:\\Apps \(x86\)\\app\.exe$"
        );
        assert_eq!(c.rules[0]["inbound"], "tun-in");
        assert_eq!(c.rules[0]["action"], "reject");
        assert_eq!(c.rules[1]["outbound"], "direct");
    }

    #[test]
    fn ancestry_and_wildcards_require_explicit_support() {
        let mut r = rule(r"C:\Games\Minecraft.exe", RouteAction::Direct);
        r.include_children = true;
        assert_eq!(
            compile_split_rules(SplitMode::Exclude, &[r]).unsupported,
            Some(SplitError::Ancestry(1))
        );
        let r = rule(r"*\javaw.exe", RouteAction::Direct);
        assert_eq!(
            compile_split_rules(SplitMode::Exclude, &[r]).unsupported,
            Some(SplitError::Path(1))
        );
    }
}
