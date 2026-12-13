use std::io::IsTerminal;
use std::net::IpAddr;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use serde_json::{Value, json};
use vrt_config::{DnsMode, RoutingMode, Storage};
use vrt_core::backend::{CoreKind, CoreManager};
use vrt_core::config_gen::GenOptions;
use vrt_subscriptions::{SubscriptionFetcher, SubscriptionStore};

#[derive(Parser)]
#[command(name = "vrt", version, about = "VRT Connect")]
struct Args {
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Import profiles from a local subscription file.
    Import { file: PathBuf },
    /// Fetch and save a subscription URL read from standard input.
    Subscribe,
    /// Refresh the specified subscription, retaining its last successful import on error.
    Refresh { id: String },
    /// List stored profiles and their current selection numbers.
    Profiles,
    /// Measure TCP, proxy and UDP latency through an isolated local proxy.
    Check {
        /// Profile numbers as shown by `vrt profiles`; omit to check all.
        profiles: Vec<usize>,
        /// Override the configured check URL.
        #[arg(long)]
        url: Option<String>,
        /// Per-request timeout in milliseconds.
        #[arg(long)]
        timeout: Option<u64>,
        /// Concurrent checks.
        #[arg(long)]
        parallel: Option<usize>,
        /// Ignore cached results and measure every profile again.
        #[arg(long)]
        fresh: bool,
    },
    /// Start the selected profile until Ctrl+C.
    Run {
        profile: usize,
        #[arg(long)]
        tun: bool,
        #[arg(long = "route", requires = "tun")]
        scoped: Vec<IpAddr>,
    },
    /// Validate application split configuration with the installed sing-box binary.
    CheckSplit { profile: usize },
    /// Inspect the Windows route table or the best interface for a destination.
    #[cfg(windows)]
    Routes {
        destination: Option<IpAddr>,
        #[arg(long, conflicts_with = "destination")]
        all: bool,
    },
    /// List running applications and the executable paths visible to VRT.
    Apps,
    /// Inspect currently verifiable Windows process ancestry for a PID.
    #[cfg(windows)]
    AppTree { pid: u32 },
    /// Read network preflight diagnostics from the installed Windows service.
    #[cfg(windows)]
    TunPreflight,
    #[cfg(windows)]
    #[command(hide = true)]
    TunService { owner_sid: String },
    /// Render the notification-area icons for every session state into a
    /// directory as bitmaps. Development diagnostic, hidden from help.
    #[cfg(windows)]
    #[command(hide = true)]
    TrayPreview { dir: PathBuf },
    /// Diagnose the Linux environment, VRT service, permissions and cores.
    #[cfg(target_os = "linux")]
    Doctor,
    /// Request the current IPv4/IPv6 egress addresses from ipify.
    #[cfg(target_os = "linux")]
    PublicIp,
    #[cfg(target_os = "linux")]
    #[command(hide = true)]
    TunRecover,
    #[cfg(target_os = "linux")]
    #[command(hide = true)]
    TunDaemon {
        #[arg(long, default_value = "/run/vrt-tunnel/control.sock")]
        socket: PathBuf,
        #[arg(
            long,
            default_value = "/usr/lib/vrt-connect/cores/sing-box/1.14.6/sing-box"
        )]
        engine: PathBuf,
    },
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let args = Args::parse();
    let json_mode = args.json;
    match run(args).await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            if json_mode {
                eprintln!("{}", json!({"error": error.to_string()}));
            } else {
                eprintln!("{error:#}");
            }
            std::process::ExitCode::FAILURE
        }
    }
}

async fn run(args: Args) -> Result<()> {
    let json_mode = args.json;
    match &args.command {
        #[cfg(target_os = "linux")]
        Some(Command::Doctor) => {
            let report = vrt_core::linux::diagnostics().await;
            if json_mode {
                return emit(serde_json::to_value(&report)?, true);
            }
            print_diagnostics(&report);
            if report.issues > 0 {
                use std::io::Write;
                let _ = std::io::stdout().flush();
                std::process::exit(1);
            }
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        Some(Command::PublicIp) => {
            return emit(vrt_core::linux::public_addresses().await?, json_mode);
        }
        #[cfg(target_os = "linux")]
        Some(Command::TunRecover) => {
            vrt_core::linux::tunnel::recover().await?;
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        Some(Command::TunDaemon { socket, engine }) => {
            vrt_core::linux::tunnel::daemon(socket, engine).await?;
            return Ok(());
        }
        #[cfg(windows)]
        Some(Command::Routes { destination, all }) => {
            return match destination {
                Some(ip) => emit(
                    json!({
                        "destination": ip, "interface_index": vrt_network_windows::routes::route_interface(*ip)?
                    }),
                    json_mode,
                ),
                None if *all => emit(
                    serde_json::to_value(vrt_network_windows::routes::list_ip_routes()?)?,
                    json_mode,
                ),
                None => emit(
                    serde_json::to_value(vrt_network_windows::list_ipv4_routes()?)?,
                    json_mode,
                ),
            };
        }
        Some(Command::Apps) => {
            #[cfg(target_os = "linux")]
            let apps = vrt_core::linux::process::list_processes()?;
            #[cfg(not(target_os = "linux"))]
            let apps = vrt_network_windows::list_processes()?;
            return emit(serde_json::to_value(apps)?, json_mode);
        }
        #[cfg(windows)]
        Some(Command::AppTree { pid }) => {
            return emit(
                serde_json::to_value(vrt_network_windows::process::process_lineage(*pid)?)?,
                json_mode,
            );
        }
        #[cfg(windows)]
        Some(Command::TunPreflight) => {
            let diagnostics = vrt_network_windows::service::preflight().await?;
            return emit(serde_json::to_value(diagnostics)?, json_mode);
        }
        #[cfg(windows)]
        Some(Command::TunService { owner_sid }) => {
            let owner_sid = owner_sid.clone();
            tokio::task::spawn_blocking(move || vrt_core::tun::dispatch(owner_sid)).await??;
            return Ok(());
        }
        _ => {}
    }
    let storage = match args.data_dir {
        Some(path) => Storage::open_at(path)?,
        None => Storage::open_default()?,
    };
    let mut store = SubscriptionStore::open(&storage.subscriptions_dir())?;
    match args.command {
        Some(Command::Import { file }) => {
            let title = file
                .file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("Import");
            let body = tokio::fs::read_to_string(&file).await?;
            let id = store
                .import_text(title, &body)
                .map_err(|_| anyhow::anyhow!("profile import failed"))?;
            return emit(json!({"subscription_id": id}), json_mode);
        }
        Some(Command::Subscribe) => {
            let mut url = String::new();
            std::io::stdin().read_line(&mut url)?;
            let id = store
                .add_url(url.trim(), "Subscription", &subscription_fetcher(&storage)?)
                .await
                .map_err(subscription_error)?;
            return emit(json!({"subscription_id": id}), json_mode);
        }
        Some(Command::Refresh { id }) => {
            let count = store
                .update(&id, &subscription_fetcher(&storage)?)
                .await
                .map_err(subscription_error)?;
            return emit(
                json!({"subscription_id": id, "profile_count": count}),
                json_mode,
            );
        }
        _ => {}
    }

    let profiles = store.all_servers();
    if matches!(args.command, Some(Command::Profiles)) {
        let values: Vec<_> = profiles
            .iter()
            .enumerate()
            .map(|(i, profile)| json!({"number": i + 1, "profile": profile.redacted()}))
            .collect();
        return emit(json!(values), json_mode);
    }
    let settings = storage.load_settings()?;
    let mut manager = CoreManager::discover(&std::env::current_dir()?, storage.state_dir());
    if args.command.is_none()
        && (manager.singbox_exe.is_none() || manager.xray_exe.is_none())
        && let Ok(exe) = std::env::current_exe()
        && let Some(directory) = exe.parent()
    {
        let root = directory
            .parent()
            .filter(|parent| parent.file_name().is_some_and(|name| name == "target"))
            .and_then(|target| target.parent())
            .unwrap_or(directory);
        let adjacent = CoreManager::discover(root, storage.state_dir());
        manager.singbox_exe = manager.singbox_exe.or(adjacent.singbox_exe);
        manager.xray_exe = manager.xray_exe.or(adjacent.xray_exe);
    }
    #[cfg(windows)]
    manager
        .prune_legacy_runtime_configs()
        .context("removing legacy runtime configurations")?;
    if let Some(path) = &settings.core_paths.sing_box {
        manager.singbox_exe = Some(path.into());
    }
    if let Some(path) = &settings.core_paths.xray {
        manager.xray_exe = Some(path.into());
    }
    #[cfg(target_os = "linux")]
    manager.use_system_fallback();
    let local_dns = || {
        if settings.dns_mode == DnsMode::System {
            #[cfg(target_os = "linux")]
            let servers = vrt_core::linux::system_dns_servers();
            #[cfg(not(target_os = "linux"))]
            let servers = vrt_network_windows::system_dns_servers();
            servers
        } else {
            Ok(Vec::new())
        }
    };
    match args.command {
        #[cfg(windows)]
        Some(Command::TrayPreview { dir }) => {
            let theme = vrt_themes::load_theme(&settings.theme, Some(&storage.themes_dir()))
                .or_else(|_| {
                    vrt_themes::builtin_themes()
                        .into_iter()
                        .next()
                        .ok_or_else(|| vrt_themes::ThemeError::NotFound(settings.theme.clone()))
                })
                .map_err(|error| anyhow::anyhow!("no theme to render the tray icons: {error}"))?;
            let colors = vrt_tui::tray_badge_colors(&theme.palette);
            let written = vrt_shell_windows::render_previews(&dir, colors)?;
            emit(
                json!({
                    "size": vrt_shell_windows::icon_size(),
                    "theme": theme.name,
                    "colors": {
                        "online": colors.online,
                        "pending": colors.pending,
                        "offline": colors.offline,
                        "outline": colors.outline,
                    },
                    "files": written.iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
                }),
                json_mode,
            )
        }
        Some(Command::Check {
            profiles: numbers,
            url,
            timeout,
            parallel,
            fresh,
        }) => {
            let chosen: Vec<(usize, vrt_protocols::ServerProfile)> = if numbers.is_empty() {
                profiles
                    .iter()
                    .enumerate()
                    .map(|(index, profile)| (index + 1, profile.clone()))
                    .collect()
            } else {
                numbers
                    .iter()
                    .filter_map(|number| {
                        profiles
                            .get(number.checked_sub(1)?)
                            .map(|profile| (*number, profile.clone()))
                    })
                    .collect()
            };
            if chosen.is_empty() {
                bail!("no profile matched; run `vrt profiles` for the numbers");
            }
            let mut config = vrt_core::probe::ProbeConfig::from_settings(&settings);
            if let Some(url) = url {
                if !vrt_core::probe::probe_url_ok(&url) {
                    bail!("the check URL must be an absolute http(s) URL");
                }
                config.url = url;
            }
            if let Some(timeout) = timeout {
                if !vrt_config::probe_timeout_valid(timeout) {
                    bail!(
                        "the timeout must be between {} and {} ms",
                        vrt_config::PROBE_TIMEOUT_MIN_MS,
                        vrt_config::PROBE_TIMEOUT_MAX_MS
                    );
                }
                config.timeout = Duration::from_millis(timeout);
            }
            if let Some(parallel) = parallel {
                if !vrt_config::probe_concurrency_valid(parallel) {
                    bail!(
                        "parallel checks must be between {} and {}",
                        vrt_config::PROBE_CONCURRENCY_MIN,
                        vrt_config::PROBE_CONCURRENCY_MAX
                    );
                }
                config.concurrency = parallel;
            }
            let ttl = config.cache_ttl;
            let mut cache = vrt_core::probe::ProbeCache::open(&storage);
            let prober = vrt_core::probe::Prober::from_config(&manager, config);
            let pending: Vec<vrt_protocols::ServerProfile> = chosen
                .iter()
                .filter(|(_, profile)| {
                    fresh
                        || !cache
                            .get(&profile.dedup_key())
                            .is_some_and(|result| result.proxy_fresh(ttl))
                })
                .map(|(_, profile)| profile.clone())
                .collect();
            if !pending.is_empty() {
                let report = prober.run(&pending).await;
                cache.merge_report(&report);
            }
            let mut rows = Vec::with_capacity(chosen.len());
            for (number, profile) in &chosen {
                let result = cache.get(&profile.dedup_key());
                rows.push(json!({
                    "number": number,
                    "name": profile.name,
                    "protocol": profile.protocol.as_str(),
                    "state": vrt_core::probe::state_name(result),
                    "tcp_ms": result.and_then(|r| r.tcp_ms),
                    "proxy_ms": result.and_then(|r| r.proxy_ms),
                    "udp_ms": result.and_then(|r| r.udp_ms),
                    "http_status": result.and_then(|r| r.status),
                    "error": result.and_then(|r| r.error.clone()),
                    "age_secs": result.map(|r| r.age().as_secs()),
                }));
            }
            cache.flush()?;
            let measured = rows.iter().any(|row| !row["proxy_ms"].is_null());
            emit(json!({"results": rows}), json_mode)?;
            if !json_mode && !measured {
                eprintln!(
                    "no proxy latency was measured: check the core binaries, the URL and the timeout"
                );
            }
            Ok(())
        }
        Some(Command::CheckSplit { profile }) => {
            let profile = profile
                .checked_sub(1)
                .and_then(|i| profiles.get(i))
                .context("profile number is out of range")?;
            let mut options = GenOptions::from_settings(&settings, RoutingMode::Tun);
            options.system_dns_servers = local_dns()?;
            if settings.bypass_local_network {
                options.local_networks = vrt_core::local_network::detect()?;
            }
            let config = manager.generate(CoreKind::SingBox, profile, &options)?;
            manager.validate(CoreKind::SingBox, &config).await?;
            emit(
                json!({"config_valid": true, "rules": options.split.rules.len()}),
                json_mode,
            )
        }
        Some(Command::Run {
            profile,
            tun,
            scoped,
        }) => {
            let profile = profile
                .checked_sub(1)
                .and_then(|i| profiles.get(i))
                .context("profile number is out of range")?;
            let (mut core, metrics) = if tun || settings.routing_mode == RoutingMode::Tun {
                #[cfg(windows)]
                {
                    let scoped = if scoped.is_empty() {
                        settings.tun_route_targets.clone()
                    } else {
                        scoped
                    };
                    vrt_core::RunningCore::start_tun(profile, &settings, scoped).await?
                }
                #[cfg(target_os = "linux")]
                {
                    if !scoped.is_empty() {
                        bail!("Linux TUN requires full system routing");
                    }
                    vrt_core::RunningCore::start_linux_tun(profile, &settings).await?
                }
                #[cfg(not(any(windows, target_os = "linux")))]
                {
                    let _ = scoped;
                    bail!("TUN is unavailable in this build");
                }
            } else {
                manager
                    .start_local(profile, &settings, &local_dns()?)
                    .await?
            };
            let outcome = async {
                let info = match core.interface_index() {
                    Some(index) => json!({"status":"tun_running", "core":core.kind.as_str(), "pid":core.pid(), "interface_index":index}),
                    None => json!({"status": "core_running", "core": core.kind.as_str(), "pid": core.pid(), "socks_port": settings.local_socks_port, "http_port": settings.local_http_port}),
                };
                emit(info, json_mode)?;
                let mut tick = tokio::time::interval(Duration::from_secs(2));
                let shutdown = tokio::signal::ctrl_c();
                tokio::pin!(shutdown);
                loop {
                    tokio::select! {
                        result = &mut shutdown => break result.map_err(anyhow::Error::from),
                        _ = tick.tick() => {
                            if !core.is_running() {
                                bail!("proxy core exited");
                            }
                            let sample = match metrics.snapshot().await {
                                Ok(sample) => json!(sample),
                                Err(_) => Value::Null,
                            };
                            emit(json!({"metrics": sample}), json_mode)?;
                        }
                    }
                }
            }.await;
            let stop = core.stop().await;
            outcome?;
            stop?;
            emit(json!({"status": "stopped"}), json_mode)
        }
        None if !json_mode && std::io::stdout().is_terminal() && std::io::stdin().is_terminal() => {
            #[cfg(windows)]
            {
                acquire_tui_instance()?;
                set_console_title();
            }
            let result = vrt_tui::run(manager, settings, store, storage).await;
            if let Err(error) = &result {
                eprintln!("{error:#}");
            }
            // The interactive client owns the singleton mutex and may have
            // aborted a slow stop task. Exit the process explicitly instead of
            // letting a lingering Tokio blocking thread keep vrt.exe alive and
            // block the next launch.
            std::process::exit(if result.is_ok() { 0 } else { 1 });
        }
        None => bail!("an interactive terminal or a subcommand is required; see vrt --help"),
        _ => unreachable!("dispatched above"),
    }
}

/// A TUI process holds this mutex for its lifetime. The installer uses the
/// same name through AppMutex, and a second interactive instance exits with a
/// clear error instead of competing for the service session and local ports.
#[cfg(windows)]
fn another_tui_is_running() -> bool {
    let me = std::process::id();
    vrt_network_windows::process::list_processes()
        .map(|processes| {
            processes.into_iter().any(|process| {
                if process.pid == me || !process.name.eq_ignore_ascii_case("vrt.exe") {
                    return false;
                }
                match process.path.as_deref() {
                    // The LocalSystem service runs from its protected directory.
                    // Protected processes without a queryable path are ignored;
                    // the mutex still covers another copy started from this build.
                    Some(path) => !path.to_ascii_lowercase().contains("vrt connect service"),
                    None => false,
                }
            })
        })
        .unwrap_or(false)
}

#[cfg(windows)]
fn acquire_tui_instance() -> Result<()> {
    use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::core::PCWSTR;

    if another_tui_is_running() {
        // A tray-bearing instance can show itself instead of being blocked.
        if vrt_shell_windows::reveal_running_instance() {
            bail!("VRT Connect is already running; its window has been brought to the front");
        }
        bail!(
            "VRT Connect is already running from another copy; close the portable or installed client first"
        );
    }

    let name: Vec<u16> = "Local\\VRTConnectTui\0".encode_utf16().collect();
    let handle = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }
        .map_err(|error| anyhow::anyhow!("could not create the instance mutex: {error}"))?;
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe {
            let _ = CloseHandle(handle);
        }
        if vrt_shell_windows::reveal_running_instance() {
            bail!("VRT Connect is already running; its window has been brought to the front");
        }
        bail!("VRT Connect is already running in this Windows session");
    }
    // HANDLE has no Drop implementation: the kernel object stays alive until
    // the process exits, which is the lifetime we need for the lock.
    let _ = handle;
    Ok(())
}

#[cfg(windows)]
fn set_console_title() {
    use windows::Win32::System::Console::{GetConsoleWindow, SetConsoleTitleW};
    use windows::Win32::UI::WindowsAndMessaging::{SW_RESTORE, SetForegroundWindow, ShowWindow};
    use windows::core::PCWSTR;

    let title: Vec<u16> = "VRT Connect — BEYOND THE INTERFACE\0"
        .encode_utf16()
        .collect();
    unsafe {
        let _ = SetConsoleTitleW(PCWSTR(title.as_ptr()));
        let window = GetConsoleWindow();
        if !window.is_invalid() && std::env::var_os("WT_SESSION").is_none() {
            let _ = ShowWindow(window, SW_RESTORE);
            let _ = SetForegroundWindow(window);
        }
    }
}

fn subscription_fetcher(storage: &Storage) -> Result<SubscriptionFetcher> {
    Ok(SubscriptionFetcher::default()
        .with_installation(&storage.secrets_dir(), vrt_network_windows::os_version())?)
}

fn subscription_error(error: vrt_subscriptions::store::StoreError) -> anyhow::Error {
    match error {
        vrt_subscriptions::store::StoreError::Fetch(ref error) => anyhow::anyhow!("{error}"),
        _ => anyhow::anyhow!("subscription fetch or import failed"),
    }
}

#[cfg(target_os = "linux")]
fn print_diagnostics(report: &vrt_core::linux::Diagnostics) {
    use vrt_core::linux::Status;

    println!("VRT CONNECT DIAGNOSTICS\n");
    for check in &report.checks {
        let tag = match check.status {
            Status::Pass => "PASS",
            Status::Warn => "WARN",
            Status::Fail => "FAIL",
        };
        println!("[{tag}] {}: {}", check.name, check.detail);
        if let Some(fix) = &check.fix {
            println!("       → {fix}");
        }
        if let Some(requires) = &check.requires {
            let mut needs = Vec::new();
            if requires.root {
                needs.push("root");
            }
            if requires.relogin {
                needs.push("re-login");
            }
            if requires.restart_service {
                needs.push("service restart");
            }
            if !needs.is_empty() {
                println!("       (requires: {})", needs.join(", "));
            }
        }
    }
    match report.issues {
        0 => println!("\nSummary: no issues found."),
        1 => println!("\nSummary: 1 issue found."),
        n => println!("\nSummary: {n} issues found."),
    }
}

fn emit(value: Value, json_mode: bool) -> Result<()> {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    if json_mode {
        serde_json::to_writer(&mut out, &value)?;
    } else {
        serde_json::to_writer_pretty(&mut out, &value)?;
    }
    writeln!(out)?;
    Ok(())
}
