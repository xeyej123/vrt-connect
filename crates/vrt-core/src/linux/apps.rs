//! Installed Linux applications and executable resolution for split rules.
//!
//! Desktop entries are read from the regular XDG locations, the Flatpak
//! exports and the Snap desktop directory. A desktop `Exec=` line is a
//! launcher description, not necessarily the executable the kernel reports in
//! `/proc/<pid>/exe`: it may be a symlink, a shell wrapper, `/usr/bin/env`, a
//! Flatpak command or a Snap launcher. This module follows those layers and
//! returns the path that `process_path_regex` must match.
//!
//! A launcher is never guessed. When the chain cannot be reduced to one
//! executable (for example a Python script), the entry is reported as
//! `NeedsRunning` and the user can pick the live process instead. Flatpak
//! applications report the sandbox path (`/app/bin/...`) because that is what
//! the kernel exposes on the host; Snap revisions are normalised to
//! `/snap/<name>/current/...` so a refresh does not invalidate the rule.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    io::Read,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use serde::Deserialize;

use crate::split::normalize_linux_path;

const MAX_WRAPPER_DEPTH: usize = 8;
const MAX_WRAPPER_BYTES: u64 = 1024 * 1024;
const DEFAULT_PATH: &str =
    "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/usr/games:/usr/local/games";
const SHELLS: [&str; 4] = ["sh", "bash", "dash", "zsh"];
const FLATPAK_VALUE_OPTIONS: [&str; 13] = [
    "--branch",
    "--arch",
    "--command",
    "--env",
    "--filesystem",
    "--installation",
    "--libdir",
    "--metadata",
    "--runtime",
    "--runtime-version",
    "--sdk",
    "--var",
    "--app-path",
];

/// Where an installed application came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppSource {
    Apt,
    Flatpak,
    Snap,
    System,
    User,
}

/// Whether the executable path can be used for a split rule right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppStatus {
    /// The executable is known and the rule can be applied.
    Ready,
    /// The launcher does not expose one executable; pick the live process.
    NeedsRunning,
    /// Several applications share the same kernel-visible path, so one rule
    /// cannot target only this entry.
    Ambiguous,
}

/// One application row for the Linux picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledApp {
    pub name: String,
    pub source: AppSource,
    /// Path matched against `/proc/<pid>/exe`; `None` when it is unresolved.
    pub executable: Option<String>,
    /// The same file on the host, when it is accessible outside a sandbox.
    pub location: Option<PathBuf>,
    pub status: AppStatus,
}

fn unresolved_status(error: &AppError) -> Option<AppStatus> {
    match error {
        AppError::Launcher | AppError::Unresolved => Some(AppStatus::NeedsRunning),
        AppError::Missing | AppError::NotExecutable => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AppError {
    #[error("the executable was not found")]
    Missing,
    #[error("the path is not an executable file")]
    NotExecutable,
    #[error("the file is a launcher script")]
    Launcher,
    #[error("the launcher does not resolve to one executable")]
    Unresolved,
}

/// Filesystem locations scanned for applications. Tests build this from a
/// temporary directory; production uses the system paths.
#[derive(Debug, Clone)]
pub struct AppRoots {
    pub desktop_dirs: Vec<PathBuf>,
    pub system_desktop_dirs: Vec<PathBuf>,
    pub flatpak_roots: Vec<PathBuf>,
    pub snap_root: PathBuf,
    pub path_env: String,
    pub home: Option<PathBuf>,
}

impl AppRoots {
    pub fn system() -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|home| home.join(".local/share")));
        let mut desktop_dirs = Vec::new();
        let mut system_desktop_dirs = Vec::new();
        let data_dirs = std::env::var("XDG_DATA_DIRS")
            .unwrap_or_else(|_| "/usr/local/share:/usr/share".to_owned());
        for directory in data_dirs
            .split(':')
            .filter(|directory| !directory.is_empty())
        {
            let applications = PathBuf::from(directory).join("applications");
            desktop_dirs.push(applications.clone());
            system_desktop_dirs.push(applications);
        }
        desktop_dirs.extend([
            PathBuf::from("/var/lib/flatpak/exports/share/applications"),
            PathBuf::from("/var/lib/snapd/desktop/applications"),
        ]);
        if let Some(data) = &data_home {
            desktop_dirs.push(data.join("applications"));
            desktop_dirs.push(data.join("flatpak/exports/share/applications"));
        }
        let mut flatpak_roots = vec![PathBuf::from("/var/lib/flatpak")];
        if let Some(home) = &home {
            flatpak_roots.push(home.join(".local/share/flatpak"));
        }
        if let Some(user_root) = std::env::var_os("FLATPAK_USER_DIR") {
            flatpak_roots.push(PathBuf::from(user_root));
        }
        Self {
            desktop_dirs,
            system_desktop_dirs,
            flatpak_roots,
            snap_root: PathBuf::from("/snap"),
            path_env: std::env::var("PATH").unwrap_or_else(|_| DEFAULT_PATH.to_owned()),
            home,
        }
    }
}

/// Enumerate installed applications. Unreadable directories and malformed
/// entries are skipped; an empty list is a valid result.
pub fn discover() -> Vec<InstalledApp> {
    let roots = AppRoots::system();
    let running = RunningApps::from_proc();
    discover_with(&roots, &running)
}

/// Strict resolver used by the file picker and the rule dialog. It rejects a
/// path that cannot be represented as one kernel-visible executable instead of
/// accepting text the backend would silently never match.
pub fn resolve_rule_path(input: &str) -> Result<String, AppError> {
    let roots = AppRoots::system();
    let running = RunningApps::from_proc();
    resolve_rule_path_with(&roots, &running, input)
}

fn resolve_rule_path_with(
    roots: &AppRoots,
    running: &RunningApps,
    input: &str,
) -> Result<String, AppError> {
    let input = input.trim().trim_matches('"');
    if input.is_empty() || !input.starts_with('/') || input.ends_with('/') {
        return Err(AppError::Missing);
    }
    if input.chars().any(|ch| ch.is_control() || ch == '\\')
        || input
            .split('/')
            .skip(1)
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(AppError::NotExecutable);
    }
    // Flatpak's `/app` tree exists only inside the application mount
    // namespace. The kernel reports those paths to the host, so they are valid
    // rule paths even though the client cannot stat them.
    if input.starts_with("/app/") {
        return Ok(normalize_linux_path(input));
    }
    // A file picked inside a Flatpak deployment is exposed to the kernel as
    // `/app/<relative>`, not as its host path. Map it back before resolving, or
    // the rule would never match the sandboxed process.
    if let Some(app_path) = flatpak_host_path(roots, Path::new(input)) {
        return Ok(app_path);
    }
    let resolver = Resolver { roots, running };
    // `resolve_tokens` recognises `/snap/bin/<app>` launchers. Resolving the
    // file directly would follow the `/snap/bin/<app>` symlink to the snap
    // daemon and create a rule for snapd instead of the application.
    resolver
        .resolve_tokens(&[input.to_owned()], None, 0)
        .map(|resolved| resolved.executable)
}

fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

/// Map a host path inside a Flatpak deployment to the `/app/...` path that the
/// kernel reports in `/proc/<pid>/exe` for a sandboxed process.
fn flatpak_host_path(roots: &AppRoots, path: &Path) -> Option<String> {
    // A script's `/proc/<pid>/exe` is its interpreter, not the script itself.
    // Only ELF deployments map directly to the sandbox executable path; scripts
    // are left to the wrapper resolver, which can follow their `exec` target.
    if !is_executable_file(path) || !is_elf(path) {
        return None;
    }
    let canonical = fs::canonicalize(path).ok()?;
    for root in &roots.flatpak_roots {
        let app_root = root.join("app");
        let canonical_root = fs::canonicalize(&app_root).unwrap_or(app_root);
        let Ok(relative) = canonical.strip_prefix(&canonical_root) else {
            continue;
        };
        let mut parts = relative.components();
        let id = parts.next()?.as_os_str().to_str()?;
        if id.is_empty() {
            continue;
        }
        let mut inside_files = false;
        let mut rest = Vec::new();
        for component in parts {
            let text = component.as_os_str().to_str()?;
            if inside_files {
                rest.push(text);
            } else if text == "files" {
                inside_files = true;
            }
        }
        if inside_files && !rest.is_empty() {
            return Some(normalize_linux_path(&format!("/app/{}", rest.join("/"))));
        }
    }
    None
}

fn discover_with(roots: &AppRoots, running: &RunningApps) -> Vec<InstalledApp> {
    let resolver = Resolver { roots, running };
    let mut candidates: BTreeMap<String, (String, InstalledApp)> = BTreeMap::new();
    for path in desktop_files(roots) {
        let Some(entry) = read_desktop_entry(&path) else {
            continue;
        };
        let Some((resolved, source, status)) = resolver.resolve_desktop(&entry, &path) else {
            continue;
        };
        let executable = resolved
            .as_ref()
            .map(|resolved| resolved.executable.clone());
        let location = resolved
            .as_ref()
            .and_then(|resolved| resolved.location.clone());
        let identity = resolved.as_ref().map_or_else(
            || format!("unresolved:{source:?}:{}", path.display()),
            |resolved| resolved.identity.clone(),
        );
        let key = format!("{identity}\u{1f}{}", executable.as_deref().unwrap_or(""));
        candidates.entry(key).or_insert((
            identity,
            InstalledApp {
                name: entry.name,
                source,
                location,
                executable,
                status,
            },
        ));
    }
    let mut apps: Vec<(String, InstalledApp)> = candidates.into_values().collect();
    // Different applications can expose the same kernel-visible path. A
    // Flatpak sandbox path like `/app/bin/app` is the common case. Such a rule
    // cannot select one application, so say so instead of pretending.
    let ambiguous: HashSet<String> = {
        let mut identities: HashMap<&str, HashSet<&str>> = HashMap::new();
        for (identity, app) in &apps {
            if let Some(executable) = app.executable.as_deref() {
                identities
                    .entry(executable)
                    .or_default()
                    .insert(identity.as_str());
            }
        }
        identities
            .into_iter()
            .filter(|(_, owners)| owners.len() > 1)
            .map(|(executable, _)| executable.to_owned())
            .collect()
    };
    for (_, app) in &mut apps {
        if app
            .executable
            .as_deref()
            .is_some_and(|executable| ambiguous.contains(executable))
        {
            app.status = AppStatus::Ambiguous;
        }
    }
    apps.sort_by_cached_key(|(_, app)| {
        (app.name.to_lowercase(), app.source as u8, app.name.clone())
    });
    apps.into_iter().map(|(_, app)| app).collect()
}

fn desktop_files(roots: &AppRoots) -> Vec<PathBuf> {
    let mut seen = BTreeSet::new();
    let mut files = Vec::new();
    for dir in &roots.desktop_dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path
                .extension()
                .is_none_or(|extension| extension != "desktop")
            {
                continue;
            }
            let identity = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if seen.insert(identity) {
                files.push(path);
            }
        }
    }
    files
}

#[derive(Debug, Default)]
struct DesktopEntry {
    name: String,
    exec: Vec<String>,
    try_exec: Option<String>,
    flatpak_id: Option<String>,
    snap_instance: Option<String>,
    snap_app: Option<String>,
}

fn read_desktop_entry(path: &Path) -> Option<DesktopEntry> {
    let text = fs::read_to_string(path).ok()?;
    let mut entry = DesktopEntry::default();
    let mut group = String::new();
    let mut visible = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            group = line[1..line.len() - 1].to_owned();
            continue;
        }
        if group != "Desktop Entry" || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key {
            "Type" => visible = value == "Application",
            "Hidden" | "NoDisplay" if value.eq_ignore_ascii_case("true") => return None,
            "Name" => entry.name = value.to_owned(),
            "Exec" => entry.exec = exec_arguments(value),
            "TryExec" => entry.try_exec = Some(value.to_owned()),
            "X-Flatpak" => entry.flatpak_id = Some(value.to_owned()),
            "X-SnapInstanceName" => entry.snap_instance = Some(value.to_owned()),
            "X-SnapAppName" => entry.snap_app = Some(value.to_owned()),
            _ => {}
        }
    }
    if !visible || entry.name.is_empty() {
        return None;
    }
    if entry.exec.is_empty()
        && entry.try_exec.is_none()
        && entry.flatpak_id.is_none()
        && entry.snap_instance.is_none()
    {
        return None;
    }
    Some(entry)
}

/// Split a desktop `Exec` value. Field codes are removed; `%%` becomes `%`.
fn exec_arguments(value: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for ch in value.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            ch if ch.is_whitespace() && !quoted => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            ch => current.push(ch),
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    args.into_iter()
        .map(|argument| strip_field_codes(&argument))
        .filter(|argument| !argument.is_empty())
        .collect()
}

fn strip_field_codes(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('%') => out.push('%'),
            Some(_) => {}
            None => out.push('%'),
        }
    }
    out
}

/// Shell-like tokenizer used for wrapper scripts and `sh -c` arguments.
fn shell_tokens(value: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut escaped = false;
    for ch in value.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match (quote, ch) {
            (Some('\''), '\'') | (Some('"'), '"') => quote = None,
            (Some('\''), ch) => current.push(ch),
            (Some('"'), '\\') => escaped = true,
            (Some('"'), ch) => current.push(ch),
            (None, '\\') => escaped = true,
            (None, '\'' | '"') => quote = Some(ch),
            (None, ch) if ch.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            (None, ch) => current.push(ch),
            (Some(_), ch) => current.push(ch),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

struct Resolver<'a> {
    roots: &'a AppRoots,
    running: &'a RunningApps,
}

#[derive(Debug)]
struct ResolvedExec {
    executable: String,
    location: Option<PathBuf>,
    identity: String,
}

impl Resolver<'_> {
    fn resolve_desktop(
        &self,
        entry: &DesktopEntry,
        path: &Path,
    ) -> Option<(Option<ResolvedExec>, AppSource, AppStatus)> {
        if let Some(id) = &entry.flatpak_id {
            let command = flatpak_command(&entry.exec);
            return Some(match self.resolve_flatpak(id, command.as_deref()) {
                Ok(resolved) => (Some(resolved), AppSource::Flatpak, AppStatus::Ready),
                Err(error) => (None, AppSource::Flatpak, unresolved_status(&error)?),
            });
        }
        if let Some(instance) = &entry.snap_instance {
            return Some(
                match self.resolve_snap(instance, entry.snap_app.as_deref(), None) {
                    Ok(resolved) => (Some(resolved), AppSource::Snap, AppStatus::Ready),
                    Err(error) => (None, AppSource::Snap, unresolved_status(&error)?),
                },
            );
        }
        let source = if flatpak_run(&entry.exec).is_ok() {
            AppSource::Flatpak
        } else if snap_exec_instance(&entry.exec).is_some() {
            AppSource::Snap
        } else {
            self.desktop_source(path)
        };
        let resolved = match self.resolve_tokens(&entry.exec, None, 0) {
            Err(AppError::Missing) => entry
                .try_exec
                .as_deref()
                .ok_or(AppError::Missing)
                .and_then(|try_exec| self.resolve_command(try_exec, None, 0)),
            other => other,
        };
        Some(match resolved {
            Ok(resolved) => (Some(resolved), source, AppStatus::Ready),
            Err(error) => (None, source, unresolved_status(&error)?),
        })
    }

    fn desktop_source(&self, path: &Path) -> AppSource {
        if self
            .roots
            .system_desktop_dirs
            .iter()
            .any(|dir| path.starts_with(dir))
        {
            if Path::new("/var/lib/dpkg/status").is_file() {
                AppSource::Apt
            } else {
                AppSource::System
            }
        } else {
            AppSource::User
        }
    }

    fn resolve_tokens(
        &self,
        tokens: &[String],
        directory: Option<&Path>,
        depth: usize,
    ) -> Result<ResolvedExec, AppError> {
        if depth > MAX_WRAPPER_DEPTH || tokens.is_empty() {
            return Err(AppError::Unresolved);
        }
        let first = tokens[0].as_str();
        let base = Path::new(first)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(first);
        if base == "env" {
            return self.resolve_tokens(env_command(tokens)?, directory, depth + 1);
        }
        if let Some(name) = first.strip_prefix("/snap/bin/") {
            if name.is_empty() || name.contains('/') {
                return Err(AppError::Missing);
            }
            let (instance, app) = snap_bin_name(name);
            return self.resolve_snap(instance, app, None);
        }
        if base == "snap" {
            return self.snap_command(tokens);
        }
        if base == "flatpak" {
            let (id, command) = flatpak_run(tokens)?;
            return self.resolve_flatpak(&id, command.as_deref());
        }
        if SHELLS.contains(&base)
            && let Some(position) = tokens.iter().position(|token| token == "-c")
        {
            let script = tokens.get(position + 1).ok_or(AppError::Unresolved)?;
            let mut inner = shell_tokens(script);
            if inner.first().is_some_and(|token| token == "exec") {
                inner.remove(0);
            }
            return self.resolve_tokens(&inner, directory, depth + 1);
        }
        // Wrappers whose command line is not a plain exec would otherwise
        // produce a rule for the wrapper itself, which matches every app that
        // uses it. Refuse them and let the process picker provide evidence.
        if matches!(
            base,
            "nice"
                | "ionice"
                | "taskset"
                | "chrt"
                | "stdbuf"
                | "setsid"
                | "nohup"
                | "firejail"
                | "bwrap"
                | "dbus-run-session"
                | "gamemoderun"
                | "prime-run"
                | "mangohud"
        ) {
            return Err(AppError::Unresolved);
        }
        self.resolve_command(first, directory, depth)
    }

    fn snap_command(&self, tokens: &[String]) -> Result<ResolvedExec, AppError> {
        let run = tokens
            .iter()
            .position(|token| token == "run")
            .ok_or(AppError::Unresolved)?;
        let mut index = run + 1;
        while tokens
            .get(index)
            .is_some_and(|token| token.starts_with('-'))
        {
            index += 1;
        }
        let target = tokens.get(index).ok_or(AppError::Unresolved)?;
        // `snap run <snap>[.<app>] [args]`: the application is the optional
        // dot suffix, never the following argument.
        let (instance, app) = snap_bin_name(target);
        self.resolve_snap(instance, app, None)
    }

    fn resolve_command(
        &self,
        command: &str,
        directory: Option<&Path>,
        depth: usize,
    ) -> Result<ResolvedExec, AppError> {
        if depth > MAX_WRAPPER_DEPTH {
            return Err(AppError::Unresolved);
        }
        let path = self.find_command(command, directory)?;
        self.resolve_file(&path, depth)
    }

    fn find_command(&self, command: &str, directory: Option<&Path>) -> Result<PathBuf, AppError> {
        if command.contains('/') {
            let path = if command.starts_with('/') {
                PathBuf::from(command)
            } else {
                directory.unwrap_or_else(|| Path::new("/")).join(command)
            };
            return path.is_file().then_some(path).ok_or(AppError::Missing);
        }
        for directory in self.roots.path_env.split(':') {
            let directory = if directory.is_empty() {
                Path::new(".")
            } else {
                Path::new(directory)
            };
            let path = directory.join(command);
            if path.is_file() {
                return Ok(path);
            }
        }
        Err(AppError::Missing)
    }

    fn resolve_file(&self, path: &Path, depth: usize) -> Result<ResolvedExec, AppError> {
        if depth > MAX_WRAPPER_DEPTH {
            return Err(AppError::Unresolved);
        }
        // A desktop entry or the file picker may hand us a symlink to a Snap
        // launcher. Follow the chain ourselves: canonicalize() would resolve
        // `/snap/bin/<app>` to the snapd binary and lose the snap identity.
        let mut current = path.to_path_buf();
        let mut followed = 0;
        loop {
            if let Some(name) = current
                .to_str()
                .and_then(|text| text.strip_prefix("/snap/bin/"))
            {
                if name.is_empty() || name.contains('/') {
                    return Err(AppError::Missing);
                }
                let (instance, app) = snap_bin_name(name);
                return self.resolve_snap(instance, app, None);
            }
            let link = fs::symlink_metadata(&current).map_err(|_| AppError::Missing)?;
            if !link.file_type().is_symlink() {
                break;
            }
            followed += 1;
            if followed > MAX_WRAPPER_DEPTH {
                return Err(AppError::Unresolved);
            }
            let target = fs::read_link(&current).map_err(|_| AppError::Missing)?;
            current = if target.is_absolute() {
                target
            } else {
                current
                    .parent()
                    .unwrap_or_else(|| Path::new("/"))
                    .join(target)
            };
        }
        let canonical = fs::canonicalize(&current).map_err(|_| AppError::Missing)?;
        let metadata = fs::metadata(&canonical).map_err(|_| AppError::Missing)?;
        if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
            return Err(AppError::NotExecutable);
        }
        let mut magic = [0u8; 4];
        let mut file = fs::File::open(&canonical).map_err(|_| AppError::Missing)?;
        if file.read_exact(&mut magic).is_err() {
            return Err(AppError::NotExecutable);
        }
        if &magic == b"\x7fELF" {
            let host = self.logical_path(&canonical);
            return Ok(ResolvedExec {
                identity: format!("file:{host}"),
                executable: host,
                location: Some(canonical),
            });
        }
        if &magic[..2] != b"#!" {
            return Err(AppError::NotExecutable);
        }
        if metadata.len() > MAX_WRAPPER_BYTES {
            return Err(AppError::Unresolved);
        }
        let bytes = fs::read(&canonical).map_err(|_| AppError::Missing)?;
        let text = String::from_utf8_lossy(&bytes);
        let mut targets: Vec<ResolvedExec> = Vec::new();
        for line in text.lines() {
            let Some(mut tokens) = exec_command_line(line) else {
                continue;
            };
            let expanded = expand_variables(&tokens[0], self.roots, &canonical)?;
            tokens[0] = expanded;
            let resolved = if tokens[0].starts_with("/app/") {
                ResolvedExec {
                    executable: normalize_linux_path(&tokens[0]),
                    location: None,
                    identity: format!("sandbox:{}", tokens[0]),
                }
            } else {
                self.resolve_tokens(&tokens, canonical.parent(), depth + 1)?
            };
            // A wrapper that starts a shared interpreter (`python3 main.py`,
            // `sh -c ...`, `java -jar ...`) is reported as unresolved. Its
            // kernel path names every application using that interpreter, so
            // accepting it would silently create a much broader rule.
            if is_shared_interpreter(&resolved.executable) {
                continue;
            }
            if !targets
                .iter()
                .any(|target| target.executable == resolved.executable)
            {
                targets.push(resolved);
            }
        }
        match targets.len() {
            1 => Ok(targets.pop().expect("one target")),
            0 => Err(AppError::Launcher),
            _ => Err(AppError::Unresolved),
        }
    }

    fn resolve_snap(
        &self,
        instance: &str,
        app: Option<&str>,
        command: Option<&str>,
    ) -> Result<ResolvedExec, AppError> {
        let current = self.roots.snap_root.join(instance).join("current");
        let manifest = fs::read_to_string(current.join("meta/snap.yaml"))
            .ok()
            .and_then(|text| serde_yaml_ng::from_str::<SnapManifest>(&text).ok())
            .unwrap_or_default();
        // A named app that the manifest does not declare is an error; quietly
        // resolving it to the snap's default app would route the wrong binary.
        let chosen = match app {
            Some(app) => manifest.apps.get(app),
            None => manifest
                .apps
                .get(instance)
                .or_else(|| manifest.apps.values().next()),
        };
        let app_id = app
            .map(str::to_owned)
            .or_else(|| {
                manifest
                    .apps
                    .contains_key(instance)
                    .then(|| instance.to_owned())
            })
            .or_else(|| {
                manifest
                    .apps
                    .iter()
                    .find(|(_, app)| app.command.as_deref() == command)
                    .map(|(name, _)| name.clone())
            });
        let command = command
            .map(str::to_owned)
            .or_else(|| chosen.and_then(|app| app.command.clone()))
            .ok_or(AppError::Unresolved)?;
        let program = shell_tokens(&command)
            .into_iter()
            .next()
            .ok_or(AppError::Unresolved)?;
        let file = current.join(&program);
        let static_target = self.resolve_file(&file, 0).ok().filter(|resolved| {
            resolved
                .executable
                .starts_with(&format!("/snap/{instance}/current/"))
        });
        // The declared launcher is the strongest evidence. A live process is
        // only consulted when the launcher itself cannot be reduced to one
        // executable; otherwise a helper process could be mistaken for the app.
        if let Some(target) = static_target {
            return Ok(ResolvedExec {
                identity: format!("snap:{instance}:{}", app_id.as_deref().unwrap_or(instance)),
                ..target
            });
        }
        if let Some(paths) = self.running.snap.get(instance) {
            let actual = best_running(paths, |_| false).filter(|path| {
                normalize_linux_path(path).starts_with(&format!("/snap/{instance}/"))
                    && !is_shared_interpreter(path)
            });
            if let Some(actual) = actual {
                return Ok(ResolvedExec {
                    executable: normalize_linux_path(actual),
                    location: Some(PathBuf::from(actual)),
                    identity: format!("snap:{instance}:{}", app_id.as_deref().unwrap_or(instance)),
                });
            }
        }
        Err(AppError::Unresolved)
    }

    fn resolve_flatpak(&self, id: &str, command: Option<&str>) -> Result<ResolvedExec, AppError> {
        let deployment = self
            .roots
            .flatpak_roots
            .iter()
            .map(|root| root.join("app").join(id).join("current/active"))
            .find(|deployment| deployment.join("metadata").is_file())
            .ok_or(AppError::Missing)?;
        let command = command
            .map(str::to_owned)
            .or_else(|| flatpak_metadata_command(&deployment.join("metadata")))
            .unwrap_or_else(|| id.to_owned());
        let command = shell_tokens(&command)
            .into_iter()
            .next()
            .ok_or(AppError::Unresolved)?;
        let (internal, host) = if command.contains('/') {
            (
                format!("/app/{command}"),
                deployment.join("files").join(&command),
            )
        } else {
            (
                format!("/app/bin/{command}"),
                deployment.join("files/bin").join(&command),
            )
        };
        // An exact running match confirms the declared command. Static
        // metadata comes next; an arbitrary running process is only evidence
        // when the command itself cannot be resolved, so a helper process is
        // never silently promoted to the application's identity.
        if let Some(actual) = self.running.flatpak.get(id).and_then(|paths| {
            paths
                .iter()
                .find(|(_, path)| normalize_linux_path(path) == internal)
                .map(|(_, path)| path.as_str())
        }) {
            return Ok(ResolvedExec {
                executable: normalize_linux_path(actual),
                location: None,
                identity: format!("flatpak:{id}"),
            });
        }
        if host.is_file() {
            if is_elf(&host) {
                return Ok(ResolvedExec {
                    executable: normalize_linux_path(&internal),
                    location: Some(host),
                    identity: format!("flatpak:{id}"),
                });
            }
            if let Ok(resolved) = self.resolve_file(&host, 0)
                && resolved.executable.starts_with("/app/")
            {
                return Ok(ResolvedExec {
                    identity: format!("flatpak:{id}"),
                    ..resolved
                });
            }
        }
        if let Some(actual) = self
            .running
            .flatpak
            .get(id)
            .and_then(|paths| best_running(paths, |_| false))
            .filter(|path| path.starts_with("/app/") && !is_shared_interpreter(path))
        {
            return Ok(ResolvedExec {
                executable: normalize_linux_path(actual),
                location: None,
                identity: format!("flatpak:{id}"),
            });
        }
        Err(AppError::Unresolved)
    }

    /// Map a host path under a custom Snap root (tests) back to the logical
    /// `/snap/...` path the kernel exposes in production.
    fn logical_path(&self, host: &Path) -> String {
        let text = host.to_string_lossy();
        if self.roots.snap_root != Path::new("/snap")
            && let Ok(relative) = host.strip_prefix(&self.roots.snap_root)
        {
            return normalize_linux_path(&format!("/snap/{}", relative.to_string_lossy()));
        }
        normalize_linux_path(&text)
    }
}

#[derive(Debug, Default, Deserialize)]
struct SnapManifest {
    #[serde(default)]
    apps: BTreeMap<String, SnapApp>,
}

#[derive(Debug, Default, Deserialize)]
struct SnapApp {
    command: Option<String>,
}

/// Interpreters a wrapper may exec instead of an application-specific binary.
/// Their `/proc/<pid>/exe` path is shared by every program they run.
fn is_shared_interpreter(path: &str) -> bool {
    let Some(name) = Path::new(path).file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    SHELLS.contains(&name)
        || [
            "python", "perl", "ruby", "node", "gjs", "java", "wish", "tclsh",
        ]
        .iter()
        .any(|prefix| name.strip_prefix(prefix).is_some())
}

fn is_elf(path: &Path) -> bool {
    let mut magic = [0u8; 4];
    fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut magic))
        .is_ok()
        && &magic == b"\x7fELF"
}

fn flatpak_metadata_command(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let mut in_application = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_application = line == "[Application]";
            continue;
        }
        if in_application && let Some(value) = line.strip_prefix("command=") {
            let value = value.trim();
            return (!value.is_empty()).then(|| value.to_owned());
        }
    }
    None
}

fn flatpak_command(tokens: &[String]) -> Option<String> {
    flatpak_run(tokens).ok().and_then(|(_, command)| command)
}

/// Split a Snap launcher name. `/snap/bin/firefox` is the default app;
/// `/snap/bin/firefox.geckodriver` selects the `geckodriver` app of that snap.
fn snap_bin_name(name: &str) -> (&str, Option<&str>) {
    match name.split_once('.') {
        Some((instance, app)) if !instance.is_empty() && !app.is_empty() => (instance, Some(app)),
        _ => (name, None),
    }
}

fn snap_exec_instance(tokens: &[String]) -> Option<&str> {
    let first = tokens.first()?;
    if let Some(name) = first.strip_prefix("/snap/bin/") {
        let (instance, _) = snap_bin_name(name);
        return (!instance.is_empty()).then_some(instance);
    }
    let base = Path::new(first)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(first);
    if base != "snap" {
        return None;
    }
    let run = tokens.iter().position(|token| token == "run")?;
    tokens[run + 1..]
        .iter()
        .find(|token| !token.starts_with('-'))
        .map(|token| snap_bin_name(token).0)
}

fn flatpak_run(tokens: &[String]) -> Result<(String, Option<String>), AppError> {
    let first = tokens.first().ok_or(AppError::Unresolved)?;
    let base = Path::new(first)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(first);
    if base != "flatpak" {
        return Err(AppError::Unresolved);
    }
    let run = tokens
        .iter()
        .position(|token| token == "run")
        .ok_or(AppError::Unresolved)?;
    let mut index = run + 1;
    let mut command = None;
    let mut id = None;
    let mut after_separator = false;
    while let Some(token) = tokens.get(index) {
        if after_separator {
            break;
        }
        if token == "--" {
            after_separator = true;
            index += 1;
            continue;
        }
        if let Some(value) = token.strip_prefix("--command=") {
            command = Some(value.to_owned());
            index += 1;
            continue;
        }
        if token == "--command" {
            command = tokens.get(index + 1).cloned();
            index += 2;
            continue;
        }
        if FLATPAK_VALUE_OPTIONS.contains(&token.as_str()) {
            index += 2;
            continue;
        }
        if token.starts_with('-') {
            index += 1;
            continue;
        }
        id = Some(token.clone());
        break;
    }
    id.map(|id| (id, command)).ok_or(AppError::Unresolved)
}

fn env_command(tokens: &[String]) -> Result<&[String], AppError> {
    let mut index = 1;
    while let Some(token) = tokens.get(index) {
        if matches!(
            token.as_str(),
            "-i" | "--ignore-environment" | "-0" | "--null"
        ) {
            index += 1;
            continue;
        }
        if matches!(token.as_str(), "-u" | "--unset") {
            index += 2;
            continue;
        }
        if token.starts_with("--unset=") || token.starts_with("--chdir=") {
            index += 1;
            continue;
        }
        if token == "--" {
            index += 1;
            break;
        }
        if token.contains('=') {
            index += 1;
            continue;
        }
        if token.starts_with('-') {
            // `-C dir` and similar options consume an argument.
            index += 2;
            continue;
        }
        break;
    }
    let command = tokens.get(index..).filter(|rest| !rest.is_empty());
    command.ok_or(AppError::Unresolved)
}

/// Return the command and arguments of a simple `exec ...` script line.
fn exec_command_line(line: &str) -> Option<Vec<String>> {
    let line = line.trim();
    let line = line.strip_prefix("command ").unwrap_or(line);
    let rest = line.strip_prefix("exec")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let tokens = shell_tokens(rest.trim());
    let mut index = 0;
    while let Some(token) = tokens.get(index) {
        if token == "-a" {
            index += 2;
        } else if token.starts_with('-') || (token.contains('=') && !token.starts_with('/')) {
            index += 1;
        } else {
            break;
        }
    }
    let command = tokens.get(index..)?;
    (!command.is_empty()).then(|| command.to_vec())
}

fn expand_variables(command: &str, roots: &AppRoots, script: &Path) -> Result<String, AppError> {
    let mut variables: HashMap<&str, String> = HashMap::new();
    if let Some(home) = &roots.home {
        variables.insert("HOME", home.to_string_lossy().into_owned());
    }
    if let Some((snap, instance, revision)) = snap_install(script) {
        variables.insert("SNAP", snap);
        variables.insert("SNAP_NAME", instance.clone());
        variables.insert("SNAP_INSTANCE_NAME", instance);
        variables.insert("SNAP_REVISION", revision);
    }
    let mut out = String::with_capacity(command.len());
    let mut chars = command.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '$' {
            out.push(ch);
            continue;
        }
        if chars.peek() == Some(&'$') {
            chars.next();
            out.push('$');
            continue;
        }
        let braced = chars.peek() == Some(&'{');
        if braced {
            chars.next();
        }
        let mut name = String::new();
        while let Some(&next) = chars.peek() {
            if next.is_ascii_alphanumeric() || next == '_' {
                name.push(next);
                chars.next();
            } else {
                break;
            }
        }
        if braced && chars.next() != Some('}') {
            return Err(AppError::Unresolved);
        }
        if name.is_empty() {
            // Positional and special parameters cannot identify an executable.
            return Err(AppError::Unresolved);
        }
        let value = variables.get(name.as_str()).ok_or(AppError::Unresolved)?;
        out.push_str(value);
    }
    Ok(out)
}

fn snap_install(script: &Path) -> Option<(String, String, String)> {
    let parts: Vec<_> = script
        .to_string_lossy()
        .split('/')
        .map(str::to_owned)
        .collect();
    let position = parts.iter().position(|part| part == "snap")?;
    let instance = parts.get(position + 1)?.clone();
    let revision = parts.get(position + 2)?.clone();
    if instance.is_empty()
        || revision.is_empty()
        || (revision != "current" && !revision.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return None;
    }
    let snap = parts[..=position + 2].join("/");
    Some((snap, instance, revision))
}

fn best_running(paths: &[(u32, String)], preferred: impl Fn(&str) -> bool) -> Option<&str> {
    paths
        .iter()
        .find(|(_, path)| preferred(path))
        .or_else(|| paths.iter().min_by_key(|(pid, _)| *pid))
        .map(|(_, path)| path.as_str())
}

/// Running applications grouped by their sandbox identity. The kernel paths
/// are the strongest evidence for wrappers that cannot be resolved statically.
#[derive(Debug, Default)]
struct RunningApps {
    flatpak: HashMap<String, Vec<(u32, String)>>,
    snap: HashMap<String, Vec<(u32, String)>>,
}

impl RunningApps {
    fn from_proc() -> Self {
        let mut running = Self::default();
        let Ok(processes) = crate::linux::process::list_processes() else {
            return running;
        };
        for process in processes {
            let Some(path) = process.path else {
                continue;
            };
            let cgroup = fs::read_to_string(format!("/proc/{}/cgroup", process.pid)).ok();
            if let Some(id) = cgroup.as_deref().and_then(flatpak_id_from_cgroup) {
                push_running(&mut running.flatpak, id, process.pid, path);
                continue;
            }
            if let Some(instance) = cgroup.as_deref().and_then(snap_instance_from_cgroup) {
                push_running(&mut running.snap, instance, process.pid, path);
                continue;
            }
            if let Some(instance) = snap_instance_from_path(&path) {
                push_running(&mut running.snap, instance, process.pid, path);
            }
        }
        for paths in running
            .flatpak
            .values_mut()
            .chain(running.snap.values_mut())
        {
            paths.sort_by_key(|(pid, _)| *pid);
            paths.dedup_by(|left, right| left.1 == right.1);
        }
        running
    }
}

fn push_running(
    map: &mut HashMap<String, Vec<(u32, String)>>,
    key: String,
    pid: u32,
    path: String,
) {
    let paths = map.entry(key).or_default();
    if !paths.iter().any(|(_, known)| known == &path) {
        paths.push((pid, path));
    }
}

fn flatpak_id_from_cgroup(cgroup: &str) -> Option<String> {
    cgroup.lines().find_map(|line| {
        let scope = line.rsplit('/').next()?;
        let rest = scope.strip_prefix("app-flatpak-")?.strip_suffix(".scope")?;
        let (escaped, hash) = rest.rsplit_once('-')?;
        if hash.len() < 6 || !hash.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        Some(systemd_unescape(escaped))
    })
}

fn systemd_unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek() == Some(&'x') {
            chars.next();
            let digits: String = chars.by_ref().take(2).collect();
            if let Ok(byte) = u8::from_str_radix(&digits, 16) {
                out.push(byte as char);
                continue;
            }
            out.push_str("\\x");
            out.push_str(&digits);
        } else {
            out.push(ch);
        }
    }
    out
}

fn snap_instance_from_cgroup(cgroup: &str) -> Option<String> {
    cgroup.lines().find_map(|line| {
        let scope = line.rsplit('/').next()?;
        let rest = scope.strip_prefix("snap.")?.strip_suffix(".scope")?;
        let instance = rest.split_once('.')?.0;
        (!instance.is_empty()).then(|| instance.to_owned())
    })
}

fn snap_instance_from_path(path: &str) -> Option<String> {
    let mut parts = path.split('/');
    if parts.next() != Some("") || parts.next() != Some("snap") {
        return None;
    }
    let instance = parts.next()?;
    let revision = parts.next()?;
    (!instance.is_empty() && !revision.is_empty()).then(|| instance.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn create(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("vrt-apps-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn executable(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"\x7fELF\x02\x01\x01\0rest").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn script(path: &Path, body: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn desktop(path: &Path, body: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }

    fn roots(scratch: &Scratch) -> AppRoots {
        AppRoots {
            desktop_dirs: vec![scratch.0.join("applications")],
            system_desktop_dirs: vec![scratch.0.join("applications")],
            flatpak_roots: vec![scratch.0.join("flatpak")],
            snap_root: scratch.0.join("snap"),
            path_env: scratch.0.join("bin").to_string_lossy().into_owned(),
            home: Some(scratch.0.join("home")),
        }
    }

    fn apps(roots: &AppRoots) -> Vec<InstalledApp> {
        discover_with(roots, &RunningApps::default())
    }

    #[test]
    fn regular_desktop_application_and_symlink_resolve_to_the_real_binary() {
        let scratch = Scratch::create("regular");
        let roots = roots(&scratch);
        let real = scratch.0.join("bin/real-app");
        executable(&real);
        let link = scratch.0.join("bin/app-link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        desktop(
            &scratch.0.join("applications/example.desktop"),
            "[Desktop Entry]\nType=Application\nName=Example\nExec=app-link --flag %U\n",
        );
        let list = apps(&roots);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Example");
        assert_eq!(list[0].executable.as_deref(), Some(real.to_str().unwrap()));
        assert_eq!(list[0].status, AppStatus::Ready);
        let expected = if Path::new("/var/lib/dpkg/status").is_file() {
            AppSource::Apt
        } else {
            AppSource::System
        };
        assert_eq!(list[0].source, expected);
    }

    #[test]
    fn shell_wrapper_resolves_to_its_exec_target() {
        let scratch = Scratch::create("wrapper");
        let roots = roots(&scratch);
        let real = scratch.0.join("lib/real-app");
        executable(&real);
        let wrapper = scratch.0.join("bin/wrapped-app");
        script(
            &wrapper,
            &format!("#!/bin/sh\nexec \"{}\" \"$@\"\n", real.display()),
        );
        desktop(
            &scratch.0.join("applications/wrapped.desktop"),
            "[Desktop Entry]\nType=Application\nName=Wrapped\nExec=/usr/bin/env VRT=1 wrapped-app\n",
        );
        let list = apps(&roots);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].executable.as_deref(), Some(real.to_str().unwrap()));
    }

    #[test]
    fn unresolved_launcher_is_reported_instead_of_matching_the_interpreter() {
        let scratch = Scratch::create("launcher");
        let roots = roots(&scratch);
        let wrapper = scratch.0.join("bin/python-app");
        script(
            &wrapper,
            "#!/usr/bin/env python3\nprint('not a shell wrapper')\n",
        );
        desktop(
            &scratch.0.join("applications/python.desktop"),
            "[Desktop Entry]\nType=Application\nName=Python tool\nExec=python-app\n",
        );
        let list = apps(&roots);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].status, AppStatus::NeedsRunning);
        assert_eq!(list[0].executable, None);
        let error =
            resolve_rule_path_with(&roots, &RunningApps::default(), wrapper.to_str().unwrap())
                .unwrap_err();
        assert_eq!(error, AppError::Launcher);
    }

    #[test]
    fn wrapper_that_uses_a_shared_interpreter_is_not_accepted() {
        let scratch = Scratch::create("interpreter");
        let roots = roots(&scratch);
        let wrapper = scratch.0.join("bin/python-wrapper");
        script(
            &wrapper,
            "#!/bin/sh\nexec /usr/bin/python3 /opt/tool/main.py \"$@\"\n",
        );
        assert_eq!(
            resolve_rule_path_with(&roots, &RunningApps::default(), wrapper.to_str().unwrap()),
            Err(AppError::Launcher)
        );
    }

    #[test]
    fn flatpak_metadata_yields_the_sandbox_executable() {
        let scratch = Scratch::create("flatpak");
        let roots = roots(&scratch);
        let deployment = scratch.0.join("flatpak/app/com.example.App/current/active");
        desktop(
            &deployment.join("metadata"),
            "[Application]\nname=com.example.App\ncommand=example\n",
        );
        executable(&deployment.join("files/bin/example"));
        desktop(
            &scratch.0.join("applications/com.example.App.desktop"),
            "[Desktop Entry]\nType=Application\nName=Example\nX-Flatpak=com.example.App\nExec=/usr/bin/flatpak run --command=example com.example.App\n",
        );
        let list = apps(&roots);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].source, AppSource::Flatpak);
        assert_eq!(list[0].executable.as_deref(), Some("/app/bin/example"));
        assert_eq!(list[0].status, AppStatus::Ready);
        let rule = crate::split::compile_split_rules(
            vrt_config::SplitMode::Include,
            &[vrt_config::SplitRule {
                path: list[0].executable.clone().unwrap(),
                action: vrt_config::RouteAction::Tunnel,
                enabled: true,
                include_children: false,
                label: None,
            }],
        );
        assert_eq!(
            rule.error(),
            None,
            "the backend must accept the picker path"
        );
    }

    #[test]
    fn flatpak_running_process_path_wins_over_a_wrapper_file() {
        let scratch = Scratch::create("flatpak-running");
        let roots = roots(&scratch);
        let deployment = scratch.0.join("flatpak/app/com.example.App/current/active");
        desktop(
            &deployment.join("metadata"),
            "[Application]\ncommand=launcher\n",
        );
        script(
            &deployment.join("files/bin/launcher"),
            "#!/bin/sh\nexit 0\n",
        );
        let mut running = RunningApps::default();
        running
            .flatpak
            .insert("com.example.App".into(), vec![(10, "/app/bin/real".into())]);
        desktop(
            &scratch.0.join("applications/com.example.App.desktop"),
            "[Desktop Entry]\nType=Application\nName=Example\nX-Flatpak=com.example.App\n",
        );
        let list = discover_with(&roots, &running);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].executable.as_deref(), Some("/app/bin/real"));
    }

    #[test]
    fn snap_launcher_follows_snap_variables_and_normalises_the_revision() {
        let scratch = Scratch::create("snap");
        let roots = roots(&scratch);
        let release = scratch.0.join("snap/firefox/9036");
        desktop(
            &release.join("meta/snap.yaml"),
            "name: firefox\napps:\n  firefox:\n    command: firefox.launcher\n",
        );
        executable(&release.join("usr/lib/firefox/firefox"));
        script(
            &release.join("firefox.launcher"),
            "#!/bin/sh\nexec \"$SNAP/usr/lib/firefox/firefox\" \"$@\"\n",
        );
        std::os::unix::fs::symlink("9036", scratch.0.join("snap/firefox/current")).unwrap();
        desktop(
            &scratch.0.join("applications/firefox_firefox.desktop"),
            "[Desktop Entry]\nType=Application\nName=Firefox\nX-SnapInstanceName=firefox\nX-SnapAppName=firefox\nExec=/snap/bin/firefox %u\n",
        );
        let list = apps(&roots);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].source, AppSource::Snap);
        assert_eq!(
            list[0].executable.as_deref(),
            Some("/snap/firefox/current/usr/lib/firefox/firefox")
        );
    }

    #[test]
    fn apt_wrapper_that_dispatches_to_snap_does_not_match_the_snap_daemon() {
        let scratch = Scratch::create("snap-wrapper");
        let roots = roots(&scratch);
        let release = scratch.0.join("snap/firefox/9036");
        desktop(
            &release.join("meta/snap.yaml"),
            "name: firefox\napps:\n  firefox:\n    command: usr/lib/firefox/firefox\n",
        );
        executable(&release.join("usr/lib/firefox/firefox"));
        std::os::unix::fs::symlink("9036", scratch.0.join("snap/firefox/current")).unwrap();
        script(
            &scratch.0.join("bin/distro-firefox"),
            "#!/bin/sh\nexec /usr/bin/snap run firefox \"$@\"\n",
        );
        desktop(
            &scratch.0.join("applications/distro-firefox.desktop"),
            "[Desktop Entry]\nType=Application\nName=Firefox\nExec=distro-firefox %u\n",
        );
        let list = apps(&roots);
        assert_eq!(list.len(), 1);
        assert_eq!(
            list[0].executable.as_deref(),
            Some("/snap/firefox/current/usr/lib/firefox/firefox")
        );
    }

    #[test]
    fn snap_running_process_identifies_a_script_that_cannot_be_followed() {
        let scratch = Scratch::create("snap-running");
        let roots = roots(&scratch);
        let release = scratch.0.join("snap/firefox/9036");
        desktop(
            &release.join("meta/snap.yaml"),
            "name: firefox\napps:\n  firefox:\n    command: opaque.sh\n",
        );
        script(
            &release.join("opaque.sh"),
            "#!/usr/bin/env python3\nprint(1)\n",
        );
        std::os::unix::fs::symlink("9036", scratch.0.join("snap/firefox/current")).unwrap();
        let mut running = RunningApps::default();
        running.snap.insert(
            "firefox".into(),
            vec![(20, "/snap/firefox/9036/usr/lib/firefox/firefox".into())],
        );
        desktop(
            &scratch.0.join("applications/firefox_firefox.desktop"),
            "[Desktop Entry]\nType=Application\nName=Firefox\nX-SnapInstanceName=firefox\n",
        );
        let list = discover_with(&roots, &running);
        assert_eq!(list.len(), 1);
        assert_eq!(
            list[0].executable.as_deref(),
            Some("/snap/firefox/current/usr/lib/firefox/firefox")
        );
    }

    #[test]
    fn snap_revision_and_current_paths_are_the_same_rule() {
        assert_eq!(
            normalize_linux_path("/snap/firefox/9036/usr/lib/firefox/firefox"),
            "/snap/firefox/current/usr/lib/firefox/firefox"
        );
        assert_eq!(
            normalize_linux_path("/snap/firefox/current/usr/lib/firefox/firefox"),
            "/snap/firefox/current/usr/lib/firefox/firefox"
        );
    }

    #[test]
    fn manual_snap_bin_launcher_resolves_to_the_application_not_snapd() {
        let scratch = Scratch::create("snap-bin-manual");
        let roots = roots(&scratch);
        let release = scratch.0.join("snap/firefox/9036");
        desktop(
            &release.join("meta/snap.yaml"),
            "name: firefox\napps:\n  firefox:\n    command: usr/lib/firefox/firefox\n  geckodriver:\n    command: usr/lib/firefox/geckodriver\n",
        );
        executable(&release.join("usr/lib/firefox/firefox"));
        executable(&release.join("usr/lib/firefox/geckodriver"));
        std::os::unix::fs::symlink("9036", scratch.0.join("snap/firefox/current")).unwrap();
        assert_eq!(
            resolve_rule_path_with(&roots, &RunningApps::default(), "/snap/bin/firefox").unwrap(),
            "/snap/firefox/current/usr/lib/firefox/firefox"
        );
        // The file picker commonly exposes a symlink to /snap/bin/<app>.
        let link = scratch.0.join("firefox-link");
        std::os::unix::fs::symlink("/snap/bin/firefox", &link).unwrap();
        assert_eq!(
            resolve_rule_path_with(&roots, &RunningApps::default(), link.to_str().unwrap())
                .unwrap(),
            "/snap/firefox/current/usr/lib/firefox/firefox"
        );
        assert_eq!(
            resolve_rule_path_with(
                &roots,
                &RunningApps::default(),
                "/snap/bin/firefox.geckodriver"
            )
            .unwrap(),
            "/snap/firefox/current/usr/lib/firefox/geckodriver"
        );
        assert_eq!(
            resolve_rule_path_with(&roots, &RunningApps::default(), "/snap/bin/firefox.unknown"),
            Err(AppError::Unresolved),
            "an undeclared app must not fall back to the snap's default app"
        );
    }

    #[test]
    fn manual_flatpak_deployment_path_maps_to_the_sandbox_path() {
        let scratch = Scratch::create("flatpak-landing");
        let roots = roots(&scratch);
        let deployment = scratch.0.join("flatpak/app/com.example.App/current/active");
        desktop(
            &deployment.join("metadata"),
            "[Application]\ncommand=example\n",
        );
        executable(&deployment.join("files/bin/example"));
        assert_eq!(
            resolve_rule_path_with(
                &roots,
                &RunningApps::default(),
                deployment.join("files/bin/example").to_str().unwrap()
            )
            .unwrap(),
            "/app/bin/example"
        );
    }

    #[test]
    fn a_running_helper_does_not_replace_the_declared_application() {
        let scratch = Scratch::create("helper");
        let roots = roots(&scratch);
        let deployment = scratch.0.join("flatpak/app/com.example.App/current/active");
        desktop(
            &deployment.join("metadata"),
            "[Application]\ncommand=example\n",
        );
        executable(&deployment.join("files/bin/example"));
        executable(&deployment.join("files/bin/example-helper"));
        desktop(
            &scratch.0.join("applications/com.example.App.desktop"),
            "[Desktop Entry]\nType=Application\nName=Example\nX-Flatpak=com.example.App\nExec=/usr/bin/flatpak run com.example.App\n",
        );
        let mut running = RunningApps::default();
        running.flatpak.insert(
            "com.example.App".into(),
            vec![(1, "/app/bin/example-helper".into())],
        );
        let list = discover_with(&roots, &running);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].executable.as_deref(), Some("/app/bin/example"));
        assert_eq!(list[0].status, AppStatus::Ready);
    }

    #[test]
    fn manual_flatpak_sandbox_path_is_accepted_but_relative_paths_are_not() {
        let scratch = Scratch::create("manual");
        let roots = roots(&scratch);
        assert_eq!(
            resolve_rule_path_with(&roots, &RunningApps::default(), "/app/bin/example").unwrap(),
            "/app/bin/example"
        );
        assert_eq!(
            resolve_rule_path_with(&roots, &RunningApps::default(), "bin/app"),
            Err(AppError::Missing)
        );
        assert_eq!(
            resolve_rule_path_with(&roots, &RunningApps::default(), "/usr/bin/../bin/app"),
            Err(AppError::NotExecutable)
        );
    }

    #[test]
    fn cgroup_and_path_identity_parsers_cover_flatpak_and_snap() {
        assert_eq!(
            flatpak_id_from_cgroup(
                "0::/user.slice/user-1000.slice/app.slice/app-flatpak-org.vinegarhq.Sober-4276845889.scope"
            )
            .as_deref(),
            Some("org.vinegarhq.Sober")
        );
        assert_eq!(
            flatpak_id_from_cgroup(
                "0::/user.slice/app.slice/app-flatpak-org.gnome.My\\x2dapp-123456.scope"
            )
            .as_deref(),
            Some("org.gnome.My-app")
        );
        assert_eq!(
            snap_instance_from_cgroup(
                "0::/user.slice/user-1000.slice/app.slice/snap.firefox.firefox-941a9039-c040.scope"
            )
            .as_deref(),
            Some("firefox")
        );
        assert_eq!(
            snap_instance_from_path("/snap/firefox/9036/usr/lib/firefox/firefox").as_deref(),
            Some("firefox")
        );
        assert_eq!(snap_instance_from_path("/usr/bin/firefox"), None);
    }

    #[test]
    fn two_flatpak_apps_with_one_sandbox_path_are_marked_ambiguous() {
        let scratch = Scratch::create("ambiguous");
        let roots = roots(&scratch);
        for id in ["com.example.One", "com.example.Two"] {
            let deployment = scratch
                .0
                .join("flatpak/app")
                .join(id)
                .join("current/active");
            desktop(&deployment.join("metadata"), "[Application]\ncommand=app\n");
            executable(&deployment.join("files/bin/app"));
            desktop(
                &scratch.0.join(format!("applications/{id}.desktop")),
                &format!(
                    "[Desktop Entry]\nType=Application\nName={id}\nX-Flatpak={id}\nExec=/usr/bin/flatpak run {id}\n"
                ),
            );
        }
        let list = apps(&roots);
        assert_eq!(list.len(), 2);
        assert!(list.iter().all(|app| app.status == AppStatus::Ambiguous));
    }

    #[test]
    fn desktop_exec_parsing_handles_quotes_environment_and_field_codes() {
        assert_eq!(
            exec_arguments(r#"/usr/bin/env A=1 "/opt/My App/app" --title=%c %U"#),
            ["/usr/bin/env", "A=1", "/opt/My App/app", "--title="]
        );
        assert_eq!(exec_arguments("app %% %f"), ["app", "%"]);
        assert_eq!(
            shell_tokens(r#"exec "$SNAP/usr/lib/firefox/firefox" "$@""#),
            ["exec", "$SNAP/usr/lib/firefox/firefox", "$@"]
        );
    }
}
