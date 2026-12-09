#![cfg_attr(windows, windows_subsystem = "windows")]

//! Launcher for the interactive TUI window.
//!
//! Preferred path: Windows Terminal opened as a separate framed window
//! (`wt -w new --size <c,r> new-tab -p "VRT Connect"`) driven by a JSON
//! fragment profile that this launcher provisions under
//! `%LOCALAPPDATA%\Microsoft\Windows Terminal\Fragments\VRT\vrt.json`.
//! The fragment is only written when its content actually changes, so
//! repeated launches do not force Windows Terminal to reload settings.
//! `vrt-window.exe --write-fragment` only provisions the fragment and exits,
//! which lets the installer prepare it without opening a window.
//!
//! Fallback path: when `wt.exe` is missing, the fragment cannot be written
//! or Windows Terminal cannot be started, the launcher records the reason in
//! `window.log` and starts the client in a classic `conhost` window instead.

#[cfg(windows)]
fn main() -> std::io::Result<()> {
    use std::{env, io, path::PathBuf, process::Command};

    let client = env::current_exe()?.with_file_name("vrt.exe");
    if !client.is_file() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "vrt.exe"));
    }
    let args: Vec<_> = env::args_os().skip(1).collect();
    let classic = args.iter().any(|arg| arg == "--conhost");
    let write_fragment = args.iter().any(|arg| arg == "--write-fragment");
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        let local = PathBuf::from(local);
        if write_fragment {
            // Provisioning must never fail the caller: without Windows
            // Terminal the launcher still falls back to conhost later.
            if let Err(error) = upsert_fragment(&local, &client) {
                append_log(
                    &local,
                    &format!("could not write the Windows Terminal fragment: {error}"),
                );
            }
            return Ok(());
        }
        if !classic {
            match launch_via_windows_terminal(&local, &client) {
                Ok(()) => return Ok(()),
                Err(reason) => {
                    terminal::append_log(&local, &reason);
                    terminal::append_log(&local, "falling back to a conhost window");
                }
            }
        }
    }
    let system =
        env::var_os("SystemRoot").ok_or_else(|| io::Error::other("SystemRoot is missing"))?;
    Command::new(PathBuf::from(system).join(r"System32\conhost.exe"))
        .arg(&client)
        .spawn()?;
    Ok(())
}

#[cfg(windows)]
mod terminal {
    use serde_json::{Value, json};
    use std::{
        fs,
        io::{self, Write},
        path::Path,
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };

    pub const PROFILE_NAME: &str = "VRT Connect";
    /// uuid5({f65ddb7e-706b-4499-8a50-40313caf510a} / "VRT" / "VRT Connect")
    pub const PROFILE_GUID: &str = "{c9a4c99c-ddac-5bc0-a0c9-a9116476cb2d}";
    pub const SCHEME_NAME: &str = "VRT Connect Dark";
    /// Columns and rows passed to `wt --size` as `<columns>,<rows>`.
    pub const WINDOW_SIZE: &str = "120,36";
    const FRAGMENT_DIR: &str = r"Microsoft\Windows Terminal\Fragments\VRT";
    const FRAGMENT_FILE: &str = "vrt.json";

    /// Launch the client through Windows Terminal as a separate window.
    pub fn launch_via_windows_terminal(local: &Path, client: &Path) -> Result<(), String> {
        let wt = local.join(r"Microsoft\WindowsApps\wt.exe");
        if !wt.is_file() {
            return Err(format!("wt.exe was not found at {}", wt.display()));
        }
        if let Err(error) = upsert_fragment(local, client) {
            return Err(format!(
                "could not write the Windows Terminal fragment: {error}"
            ));
        }
        Command::new(&wt)
            .args([
                "-w",
                "new",
                "--size",
                WINDOW_SIZE,
                "new-tab",
                "-p",
                PROFILE_NAME,
            ])
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("wt.exe could not be started: {error}"))
    }

    /// Create or update the JSON fragment profile. The write is skipped when
    /// the file already holds identical content, and it goes through a
    /// temporary file so Windows Terminal never reads a half-written profile.
    pub fn upsert_fragment(local: &Path, client: &Path) -> io::Result<()> {
        let dir = local.join(FRAGMENT_DIR);
        fs::create_dir_all(&dir)?;
        let icon = client
            .parent()
            .map(|parent| parent.join("assets").join("vrt.ico"))
            .filter(|icon| icon.is_file());
        let body = fragment_json(client, icon.as_deref());
        let body = format!("{}\n", serde_json::to_string_pretty(&body)?);
        let file = dir.join(FRAGMENT_FILE);
        if fs::read(&file).is_ok_and(|existing| existing == body.as_bytes()) {
            return Ok(());
        }
        let staging = dir.join(".vrt.json.tmp");
        fs::write(&staging, body)?;
        fs::rename(&staging, &file)?;
        Ok(())
    }

    /// The fragment adds both the profile and the color scheme derived from
    /// the VRT Default theme (`vrt-themes`). Emoji render through the
    /// terminal font fallback chain.
    pub fn fragment_json(client: &Path, icon: Option<&Path>) -> Value {
        let mut profile = json!({
            "name": PROFILE_NAME,
            "guid": PROFILE_GUID,
            "commandline": format!("\"{}\"", client.display()),
            "suppressApplicationTitle": true,
            "tabTitle": PROFILE_NAME,
            "closeOnExit": "always",
            "scrollbarState": "hidden",
            "colorScheme": SCHEME_NAME,
            "font": {
                "face": "Cascadia Code",
                "size": 12
            }
        });
        if let Some(icon) = icon {
            profile["icon"] = json!(icon.display().to_string());
        }
        json!({
            "profiles": [profile],
            "schemes": [{
                "name": SCHEME_NAME,
                "background": "#070809",
                "foreground": "#E5E9EF",
                "cursorColor": "#52D8C5",
                "selectionBackground": "#101416",
                "black": "#101416",
                "red": "#FF505A",
                "green": "#50D890",
                "yellow": "#E6C45A",
                "blue": "#52D8C5",
                "purple": "#849197",
                "cyan": "#52D8C5",
                "white": "#E5E9EF",
                "brightBlack": "#849197",
                "brightRed": "#FF505A",
                "brightGreen": "#50D890",
                "brightYellow": "#E6C45A",
                "brightBlue": "#52D8C5",
                "brightPurple": "#849197",
                "brightCyan": "#52D8C5",
                "brightWhite": "#E5E9EF"
            }]
        })
    }

    /// Best-effort append to the rotating logs directory. Failures are
    /// silently ignored: a missing log must never block the launch.
    pub fn append_log(local: &Path, message: &str) {
        let dir = local.join(r"VRT\VRTConnect\data\logs");
        if fs::create_dir_all(&dir).is_err() {
            return;
        }
        let line = format!("{} vrt-window: {}\n", timestamp(), message);
        let _ = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("window.log"))
            .and_then(|mut file| file.write_all(line.as_bytes()));
    }

    /// Current UTC time as `YYYY-MM-DDTHH:MM:SSZ`.
    pub fn timestamp() -> String {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or(0);
        let (year, month, day) = civil_from_days((secs / 86_400) as i64);
        let rem = secs % 86_400;
        format!(
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
            rem / 3600,
            rem % 3600 / 60,
            rem % 60
        )
    }

    /// Howard Hinnant's civil-from-days: converts days since the Unix epoch
    /// into a proleptic Gregorian date.
    fn civil_from_days(days: i64) -> (i64, u32, u32) {
        let z = days + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = (z - era * 146_097) as u64;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let year = yoe as i64 + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        (if month <= 2 { year + 1 } else { year }, month, day)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn temp_root(tag: &str) -> std::path::PathBuf {
            let dir =
                std::env::temp_dir().join(format!("vrt-window-test-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            dir
        }

        #[test]
        fn fragment_contains_required_profile_fields() {
            let client = Path::new(r"C:\Program Files\VRT Connect\vrt.exe");
            let value = fragment_json(client, None);
            let profile = &value["profiles"][0];
            assert_eq!(profile["name"], PROFILE_NAME);
            assert_eq!(profile["guid"], PROFILE_GUID);
            assert_eq!(
                profile["commandline"],
                json!(r#""C:\Program Files\VRT Connect\vrt.exe""#)
            );
            assert_eq!(profile["suppressApplicationTitle"], json!(true));
            assert_eq!(profile["tabTitle"], PROFILE_NAME);
            assert_eq!(profile["closeOnExit"], "always");
            assert_eq!(profile["scrollbarState"], "hidden");
            assert_eq!(profile["colorScheme"], SCHEME_NAME);
            assert_eq!(profile["font"]["face"], "Cascadia Code");
            assert!(profile.get("icon").is_none());
        }

        #[test]
        fn fragment_adds_icon_when_present() {
            let value = fragment_json(
                Path::new(r"C:\Program Files\VRT Connect\vrt.exe"),
                Some(Path::new(r"C:\Program Files\VRT Connect\assets\vrt.ico")),
            );
            assert_eq!(
                value["profiles"][0]["icon"],
                json!(r"C:\Program Files\VRT Connect\assets\vrt.ico")
            );
        }

        #[test]
        fn fragment_scheme_covers_the_full_color_table() {
            let value = fragment_json(Path::new("vrt.exe"), None);
            let scheme = &value["schemes"][0];
            for color in [
                "black",
                "red",
                "green",
                "yellow",
                "blue",
                "purple",
                "cyan",
                "white",
                "brightBlack",
                "brightRed",
                "brightGreen",
                "brightYellow",
                "brightBlue",
                "brightPurple",
                "brightCyan",
                "brightWhite",
            ] {
                assert_eq!(
                    scheme[color].as_str().map(str::len),
                    Some(7),
                    "color {color} must be #RRGGBB"
                );
            }
        }

        #[test]
        fn upsert_writes_rewrites_and_skips_unchanged_content() {
            let root = temp_root("upsert");
            let client = Path::new(r"C:\Program Files\VRT Connect\vrt.exe");
            upsert_fragment(&root, client).expect("first write");
            let file = root.join(FRAGMENT_DIR).join(FRAGMENT_FILE);
            let first = fs::read(&file).expect("fragment exists");
            assert!(!root.join(FRAGMENT_DIR).join(".vrt.json.tmp").exists());

            fs::write(&file, b"stale content").expect("stale write");
            upsert_fragment(&root, client).expect("rewrite");
            assert_eq!(fs::read(&file).expect("fragment"), first);

            upsert_fragment(&root, client).expect("unchanged rewrite");
            assert_eq!(fs::read(&file).expect("fragment"), first);
            fs::remove_dir_all(&root).expect("cleanup");
        }

        #[test]
        fn timestamp_is_utc_iso8601() {
            let stamp = timestamp();
            assert_eq!(stamp.len(), 20, "{stamp}");
            assert!(stamp.ends_with('Z'));
            assert_eq!(stamp.as_bytes()[4], b'-');
            assert_eq!(stamp.as_bytes()[10], b'T');
        }

        #[test]
        fn civil_from_days_maps_epoch_days() {
            assert_eq!(civil_from_days(0), (1970, 1, 1));
            assert_eq!(civil_from_days(19_723), (2024, 1, 1));
        }
    }
}

#[cfg(windows)]
use terminal::{append_log, launch_via_windows_terminal, upsert_fragment};

#[cfg(not(windows))]
fn main() {
    eprintln!("Launch vrt from your terminal.");
}
