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
    #[error("enabled application rule {0} requires an absolute executable path")]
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
        // System rules may name a symlink (e.g. /usr/bin/java); sing-box
        // compares against the resolved /proc/<pid>/exe target on Linux.
        let path = resolve_path(path);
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
        let mut pattern = String::new();
        if cfg!(windows) {
            // sing-box's exact process_path matcher is case-sensitive while
            // Windows paths are not.
            pattern.push_str("(?i)");
        }
        push_process_pattern(&mut pattern, &path);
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

#[cfg(windows)]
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

#[cfg(not(windows))]
fn is_full_exe_path(path: &str) -> bool {
    path.starts_with('/')
        && path.len() > 1
        && !path.ends_with('/')
        && !path
            .chars()
            .any(|ch| ch.is_control() || ch == '\\' || ch == '\0')
        && path
            .split('/')
            .skip(1)
            .all(|part| !part.is_empty() && part != "." && part != ".." && !part.contains('\0'))
}

/// Resolve symlinks so rules written against `/usr/bin/java` match the
/// resolved executable the kernel reports. Non-existent paths are kept
/// verbatim so rules can be prepared before an application is installed.
/// Snap revisions are folded back to `current`, which the compiler turns into
/// a revision-independent pattern.
#[cfg(not(windows))]
fn resolve_path(path: String) -> String {
    match std::fs::canonicalize(&path) {
        Ok(resolved) => normalize_linux_path(&resolved.to_string_lossy()),
        Err(_) => normalize_linux_path(&path),
    }
}

#[cfg(windows)]
fn resolve_path(path: String) -> String {
    path
}

/// Fold `/snap/<name>/<revision>/...` to `/snap/<name>/current/...` and strip
/// the kernel's ` (deleted)` marker. Pure string operation: the rule must stay
/// usable even when the application is currently removed.
pub fn normalize_linux_path(path: &str) -> String {
    let path = path.strip_suffix(" (deleted)").unwrap_or(path);
    match split_snap(path) {
        Some((name, revision, rest))
            if !revision.is_empty() && revision.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            format!("/snap/{name}/current/{rest}")
        }
        _ => path.to_owned(),
    }
}

/// Split `/snap/<name>/<revision>/<rest>` without allocating.
fn split_snap(path: &str) -> Option<(&str, &str, &str)> {
    let mut parts = path.splitn(5, '/');
    if parts.next() != Some("") || parts.next() != Some("snap") {
        return None;
    }
    let name = parts.next().filter(|part| !part.is_empty())?;
    let revision = parts.next().filter(|part| !part.is_empty())?;
    let rest = parts.next().filter(|part| !part.is_empty())?;
    Some((name, revision, rest))
}

/// Append an anchored process pattern. On Linux a `current` Snap path matches
/// any numeric revision, so refreshing the snap does not silently disable the
/// rule.
fn push_process_pattern(pattern: &mut String, path: &str) {
    pattern.push('^');
    #[cfg(not(windows))]
    if let Some((name, rest)) = snap_current(path) {
        pattern.push_str("/snap/");
        push_escaped(pattern, name);
        pattern.push_str("/[0-9]+/");
        push_escaped(pattern, rest);
        pattern.push('$');
        return;
    }
    push_escaped(pattern, path);
    pattern.push('$');
}

#[cfg(not(windows))]
fn snap_current(path: &str) -> Option<(&str, &str)> {
    split_snap(path)
        .and_then(|(name, revision, rest)| (revision == "current").then_some((name, rest)))
}

fn push_escaped(pattern: &mut String, value: &str) {
    for ch in value.chars() {
        if r"\.+*?()|[]{}^$".contains(ch) {
            pattern.push('\\');
        }
        pattern.push(ch);
    }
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

/// Normalize an executable path for rule matching: on Windows lowercase,
/// backslashes and no `\??\` NT prefix; on Unix strip the kernel's
/// ` (deleted)` marker and surrounding quotes, keeping case.
pub fn normalize_exe_path(path: &str) -> String {
    let cleaned = clean_exe_path(path);
    if cfg!(windows) {
        cleaned.to_lowercase()
    } else {
        normalize_linux_path(&cleaned)
    }
}

fn clean_exe_path(path: &str) -> String {
    let p = path.trim().trim_matches('"');
    #[cfg(windows)]
    {
        let p = p
            .strip_prefix(r"\??\")
            .or_else(|| p.strip_prefix(r"\\?\"))
            .unwrap_or(p);
        p.replace('/', "\\")
    }
    #[cfg(not(windows))]
    {
        p.strip_suffix(" (deleted)").unwrap_or(p).to_owned()
    }
}

/// Match a process path against a rule. Bare image names only match when the
/// rule explicitly opts in via a `*\name.exe` pattern; plain names never match.
#[cfg(windows)]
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

/// Unix paths are case-sensitive and absolute-only. Snap revisions compare
/// equal to the stable `current` form.
#[cfg(not(windows))]
pub fn rule_matches(rule: &SplitRule, process_path: &str) -> bool {
    if !rule.enabled {
        return false;
    }
    let rp = normalize_linux_path(&clean_exe_path(&rule.path));
    let pp = normalize_linux_path(&clean_exe_path(process_path));
    rp.starts_with('/') && rp == pp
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

    #[cfg(windows)]
    #[test]
    fn full_path_match_case_insensitive() {
        let r = rule(r"C:\Program Files\Java\bin\javaw.exe", RouteAction::Direct);
        assert!(rule_matches(&r, r"c:\program files\java\bin\JAVAW.EXE"));
        assert!(!rule_matches(&r, r"D:\other\javaw.exe"));
    }

    #[cfg(not(windows))]
    #[test]
    fn linux_paths_are_case_sensitive() {
        let r = rule("/usr/bin/Java", RouteAction::Direct);
        assert!(rule_matches(&r, "/usr/bin/Java"));
        assert!(!rule_matches(&r, "/usr/bin/java"));
    }

    #[cfg(not(windows))]
    #[test]
    fn linux_rejects_relative_and_unsafe_paths() {
        for bad in [
            "java",
            "./java",
            "/usr/bin/../java",
            "//x",
            "/usr/bin/",
            r"C:\x.exe",
        ] {
            assert!(
                !is_full_exe_path(bad),
                "{bad} must be rejected as an application path"
            );
        }
        for good in ["/usr/bin/java", "/opt/My App/app", "/snap/x/1/usr/lib/y"] {
            assert!(is_full_exe_path(good), "{good} must be accepted");
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn deleted_binary_still_matches_after_upgrade() {
        let r = rule("/usr/lib/jvm/java/bin/java", RouteAction::Tunnel);
        assert!(rule_matches(&r, "/usr/lib/jvm/java/bin/java (deleted)"));
        let compiled = compile_split_rules(SplitMode::Include, &[r]);
        assert_eq!(compiled.rules[0]["inbound"], "tun-in");
        let pattern = compiled.rules[0]["process_path_regex"][0].as_str().unwrap();
        assert!(
            pattern.starts_with("^/usr/lib/jvm/java/bin/java$"),
            "{pattern}"
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn linux_patterns_escape_regex_metacharacters_literally() {
        let r = rule("/opt/My App (x86)/tool+1", RouteAction::Tunnel);
        let compiled = compile_split_rules(SplitMode::Include, &[r]);
        assert_eq!(compiled.error(), None);
        assert_eq!(
            compiled.rules[0]["process_path_regex"][0],
            r"^/opt/My App \(x86\)/tool\+1$"
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn snap_current_rule_matches_every_revision() {
        let r = rule(
            "/snap/firefox/current/usr/lib/firefox/firefox",
            RouteAction::Tunnel,
        );
        let compiled = compile_split_rules(SplitMode::Include, std::slice::from_ref(&r));
        assert_eq!(compiled.error(), None);
        assert_eq!(
            compiled.rules[0]["process_path_regex"][0],
            "^/snap/firefox/[0-9]+/usr/lib/firefox/firefox$"
        );
        assert!(rule_matches(
            &r,
            "/snap/firefox/9036/usr/lib/firefox/firefox"
        ));
        // A rule written against a concrete revision keeps working after a
        // refresh, and a snapshot install is still a distinct path.
        let revision = rule(
            "/snap/firefox/9036/usr/lib/firefox/firefox",
            RouteAction::Direct,
        );
        assert!(rule_matches(
            &revision,
            "/snap/firefox/9100/usr/lib/firefox/firefox"
        ));
        assert!(!rule_matches(
            &revision,
            "/snap/firefox/9036/usr/lib/firefox/crashhelper"
        ));
    }

    #[cfg(not(windows))]
    #[test]
    fn symlinked_rule_resolves_to_the_kernel_executable_target() {
        let root = std::env::temp_dir().join(format!("vrt-split-symlink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let real = root.join("real-app");
        let link = root.join("app-link");
        std::fs::write(&real, b"\x7fELF").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let r = rule(link.to_str().unwrap(), RouteAction::Tunnel);
        let compiled = compile_split_rules(SplitMode::Include, &[r]);
        let pattern = compiled.rules[0]["process_path_regex"][0].as_str().unwrap();
        let mut expected = String::from("^");
        push_escaped(&mut expected, real.to_str().unwrap());
        expected.push('$');
        assert_eq!(pattern, expected);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(not(windows))]
    #[test]
    fn minecraft_launchers_are_distinguished_by_their_jre() {
        // Historical paths from the Linux TLauncher/Minecraft report. They are
        // examples, not configuration: matching must work for any JRE path.
        let launcher = "/usr/lib/jvm/java-21-openjdk-amd64/bin/java";
        let minecraft =
            "/home/user/.tlauncher/mojang_jre/java-runtime-delta/linux/java-runtime-delta/bin/java";
        let rules = [
            rule(launcher, RouteAction::Direct),
            rule(minecraft, RouteAction::Tunnel),
        ];
        let compiled = compile_split_rules(SplitMode::Include, &rules);
        assert_eq!(compiled.error(), None);
        assert_eq!(compiled.rules.len(), 2);
        assert_eq!(compiled.rules[0]["outbound"], "direct");
        assert_eq!(compiled.rules[1]["outbound"], "proxy");
        // Each rule only matches its own JRE: the two `java` binaries differ.
        assert!(rule_matches(&rules[0], launcher));
        assert!(!rule_matches(&rules[0], minecraft));
        assert!(rule_matches(&rules[1], minecraft));
        assert!(!rule_matches(&rules[1], launcher));
        assert!(!rule_matches(&rules[1], "/usr/bin/java"));
    }

    #[test]
    fn bare_name_never_matches_by_default() {
        let r = rule("javaw.exe", RouteAction::Direct);
        assert!(!rule_matches(&r, r"C:\x\javaw.exe"));
        assert!(!rule_matches(&r, "javaw.exe"));
    }

    #[cfg(windows)]
    #[test]
    fn explicit_wildcard_suffix_matches() {
        let r = rule(r"*\bin\javaw.exe", RouteAction::Direct);
        assert!(rule_matches(&r, r"C:\Program Files\Java\bin\javaw.exe"));
        assert!(!rule_matches(&r, r"C:\evil\javaw.exe"));
    }

    #[cfg(windows)]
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

    #[cfg(windows)]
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
