#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() -> std::io::Result<()> {
    use std::{env, io, path::PathBuf, process::Command};

    let client = env::current_exe()?.with_file_name("vrt.exe");
    if !client.is_file() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "vrt.exe"));
    }
    let classic = env::args_os().skip(1).any(|arg| arg == "--conhost");
    if !classic && let Some(local) = env::var_os("LOCALAPPDATA") {
        let wt = PathBuf::from(local).join(r"Microsoft\WindowsApps\wt.exe");
        if Command::new(wt)
            .args([
                "-w",
                "new",
                "new-tab",
                "--title",
                "VRT Connect — BEYOND THE INTERFACE",
                "--suppressApplicationTitle",
            ])
            .arg(&client)
            .spawn()
            .is_ok()
        {
            return Ok(());
        }
    }
    let system =
        env::var_os("SystemRoot").ok_or_else(|| io::Error::other("SystemRoot is missing"))?;
    Command::new(PathBuf::from(system).join(r"System32\conhost.exe"))
        .arg(client)
        .spawn()?;
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Launch vrt from your terminal.");
}
