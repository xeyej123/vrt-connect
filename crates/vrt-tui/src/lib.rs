mod app;
mod flags;
mod i18n;
#[cfg(any(test, feature = "terminal-preview"))]
pub mod preview;
#[cfg(all(unix, not(windows)))]
mod sixel;
mod terminal;
mod tray;
mod view;

pub use tray::badge_colors as tray_badge_colors;

/// One process-listing API for the application picker, implemented by the
/// platform backend rather than the interface.
#[cfg(target_os = "linux")]
pub(crate) use vrt_core::linux::process::{ProcessInfo, list_processes};
#[cfg(not(target_os = "linux"))]
pub(crate) use vrt_network_windows::{ProcessInfo, list_processes};

use std::{
    future::poll_fn,
    io,
    task::Poll,
    time::{Duration, Instant},
};

use crossterm::{
    event::{
        DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
        MouseEventKind,
    },
    execute,
    terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate},
};
use futures_util::StreamExt;
use ratatui::backend::CrosstermBackend;
use vrt_config::{AppSettings, Storage};
use vrt_core::CoreManager;
use vrt_subscriptions::SubscriptionStore;

use app::{App, Dialog, Picker};
use terminal::Screen;
use view::{Hits, Target};

pub async fn run(
    manager: CoreManager,
    settings: AppSettings,
    store: SubscriptionStore,
    storage: Storage,
) -> io::Result<()> {
    let mut app = App::new(manager, settings, store, storage);
    let result = run_screen(&mut app, handle_event, async |app| app.tick().await).await;
    let stopped = app.shutdown().await;
    result.and(stopped)
}

async fn run_screen(
    app: &mut App,
    input: impl FnMut(&mut App, &Hits, Event, &mut Click) -> bool,
    tick: impl AsyncFnMut(&mut App) -> bool,
) -> io::Result<()> {
    let mut terminal = ratatui::try_init()?;
    let configured = execute!(
        terminal.backend_mut(),
        EnableMouseCapture,
        EnableBracketedPaste
    );
    let mut screen = Screen::new(terminal).with_synchronization(|backend, begin| {
        if begin {
            execute!(backend, BeginSynchronizedUpdate)
        } else {
            execute!(backend, EndSynchronizedUpdate)
        }
    });
    let result = match configured {
        Ok(()) => {
            #[cfg(windows)]
            let cell = vrt_network_windows::console::sixel_cell_size();
            #[cfg(all(unix, not(windows)))]
            let cell = sixel::cell_size();
            #[cfg(not(any(unix, windows)))]
            let cell = None;
            app.image_flags = cell.is_some();
            let mut pictures = flags::Pictures::default();
            pictures.set_cell(cell);
            // The tray runs in this process: the same session, the same core,
            // no second instance and no polling.
            app.init_tray();
            let tray_events = app.take_tray_events();
            interact(&mut screen, app, input, tick, pictures, tray_events).await
        }
        Err(error) => Err(error),
    };
    let mut terminal = screen.into_terminal();
    let mouse = execute!(
        terminal.backend_mut(),
        DisableBracketedPaste,
        DisableMouseCapture
    );
    let restored = ratatui::try_restore();
    result.and(mouse).and(restored)
}

type Click = Option<(u16, u16, Instant)>;

async fn interact(
    screen: &mut Screen<CrosstermBackend<io::Stdout>>,
    app: &mut App,
    mut input: impl FnMut(&mut App, &Hits, Event, &mut Click) -> bool,
    mut update: impl AsyncFnMut(&mut App) -> bool,
    mut pictures: flags::Pictures,
    mut tray_events: Option<tokio::sync::mpsc::UnboundedReceiver<vrt_shell_windows::TrayEvent>>,
) -> io::Result<()> {
    let mut events = EventStream::new();
    let mut tick = tokio::time::interval(Duration::from_millis(150));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_click = None;
    let mut hits = Hits::default();
    let mut dirty = true;
    let mut uptime = None;
    use vrt_shell_windows::TrayEvent;
    while !app.quit {
        let graphics = app.image_flags
            && (matches!(app.page, app::Page::Dashboard | app::Page::Profiles)
                || pictures.has_visible());
        // A window nobody can see is not worth repainting: while it is hidden in
        // the tray the client renders nothing and writes nothing.
        if !app.tray_hidden
            && let Some((next_hits, rebuilt)) = screen.paint_with(
                dirty,
                graphics,
                &mut pictures,
                |pictures, frame, rebuilt| {
                    let hits = view::draw(frame, app);
                    pictures.erase(&hits.1, rebuilt, &mut io::stdout().lock())?;
                    Ok(hits)
                },
                |pictures, hits, backend| pictures.paint(&hits.1, backend),
            )?
        {
            hits = next_hits;
            if rebuilt {
                last_click = None;
            }
        }
        dirty = false;
        tokio::select! {
            _ = tick.tick() => {
                dirty = update(app).await;
                let visible_uptime = (app.page == app::Page::Dashboard && !app.tray_hidden)
                    .then(|| app.session.as_ref().map(|session| session.started.elapsed().as_secs())).flatten();
                dirty |= visible_uptime != uptime;
                uptime = visible_uptime;
            }
            event = events.next() => {
                let Some(mut event) = event else { break };
                // Apply a bounded batch, then draw the final geometry once.
                for count in 1..=64 {
                    match event? {
                        Event::Resize(..) => {
                            screen.invalidate();
                            last_click = None;
                        }
                        Event::Mouse(_) if !screen.geometry_matches()? => {
                            last_click = None;
                        }
                        event => dirty |= input(app, &hits, event, &mut last_click),
                    }
                    if dirty || app.quit || count == 64 { break; }
                    // Keep the executor's real waker when the queue is empty.
                    // A no-op waker can leave the next keystroke waiting for the maintenance tick.
                    let pending = poll_fn(|cx| Poll::Ready(match events.poll_next_unpin(cx) {
                        Poll::Ready(event) => event,
                        Poll::Pending => None,
                    })).await;
                    if let Some(next) = pending {
                        event = next;
                    } else { break; }
                }
            }
            tray_event = async {
                match tray_events.as_mut() {
                    Some(receiver) => receiver.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                match tray_event {
                    Some(TrayEvent::Show) => {
                        app.show_from_tray();
                        dirty = true;
                    }
                    Some(TrayEvent::Hidden) => dirty = true,
                    Some(other) => app.handle_tray_event(other),
                    None => {}
                }
            }
        }
    }
    Ok(())
}

fn handle_event(app: &mut App, hits: &Hits, event: Event, last_click: &mut Click) -> bool {
    match event {
        Event::Key(key)
            if key.kind == KeyEventKind::Press
                || key.kind == KeyEventKind::Repeat
                    && matches!(key.code, KeyCode::Up | KeyCode::Down | KeyCode::Backspace) =>
        {
            app.key(key)
        }
        Event::Paste(text) => app.paste(&text),
        Event::Mouse(event)
            if matches!(
                event.kind,
                MouseEventKind::ScrollUp
                    | MouseEventKind::ScrollDown
                    | MouseEventKind::Down(MouseButton::Left)
            ) =>
        {
            mouse(app, hits, event, last_click)
        }
        _ => return false,
    }
    true
}

fn mouse(
    app: &mut App,
    hits: &Hits,
    event: MouseEvent,
    last_click: &mut Option<(u16, u16, Instant)>,
) {
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    match event.kind {
        MouseEventKind::ScrollUp => app.move_row(-3),
        MouseEventKind::ScrollDown => app.move_row(3),
        MouseEventKind::Down(MouseButton::Left) => {
            let now = Instant::now();
            let pos = (event.column, event.row);
            let double = last_click.is_some_and(|(x, y, at)| {
                (x, y) == pos && now.duration_since(at) < Duration::from_millis(400)
            });
            *last_click = Some((pos.0, pos.1, now));
            match hits.at(pos.0, pos.1) {
                Some(Target::Page(page)) => app.set_page(page),
                Some(Target::Connect) => app.connect(),
                Some(Target::Disconnect) => app.disconnect(),
                Some(Target::Accept) => app.key(key(KeyCode::Enter)),
                Some(Target::Cancel) => app.key(key(KeyCode::Esc)),
                Some(Target::Row(row)) => {
                    app.tables[app.page.index()].select(Some(row));
                    if double {
                        app.key(key(KeyCode::Enter));
                    }
                }
                Some(Target::Group(row)) => {
                    app.tables[app.page.index()].select(Some(row));
                    if !double {
                        app.toggle_selected_group();
                    }
                }
                Some(Target::DialogRow(row)) => {
                    let table = match &mut app.dialog {
                        Some(Dialog::Picker(
                            Picker::Files { table, .. } | Picker::Processes { table, .. },
                        )) => Some(table),
                        #[cfg(target_os = "linux")]
                        Some(Dialog::Picker(Picker::Apps { table, .. })) => Some(table),
                        _ => None,
                    };
                    if let Some(table) = table {
                        table.select(Some(row));
                        if double {
                            app.key(key(KeyCode::Enter));
                        }
                    } else if let Some(Dialog::ThemePicker(picker)) = &mut app.dialog {
                        picker.table.select(Some(row));
                        if double {
                            app.key(key(KeyCode::Enter));
                        } else {
                            // Clicking a row previews it, like the arrow keys.
                            app.move_row(0);
                        }
                    }
                }
                None => {}
            }
            if double {
                *last_click = None;
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::{Confirm, InputKind, Page, Setting},
        i18n::Text,
    };
    #[cfg(target_os = "linux")]
    use ratatui::widgets::TableState;
    use ratatui::{Terminal, backend::TestBackend, style::Color};
    use std::{
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };
    use vrt_config::Language;

    struct Scratch {
        root: PathBuf,
        parent: PathBuf,
    }
    impl Scratch {
        fn create() -> Self {
            let parent = std::env::temp_dir().canonicalize().unwrap();
            let id = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = parent.join(format!("vrt-tui-{}-{id}", std::process::id()));
            std::fs::create_dir(&root).unwrap();
            Self { root, parent }
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            if let Ok(path) = self.root.canonicalize()
                && path.parent() == Some(self.parent.as_path())
            {
                let _ = std::fs::remove_dir_all(path);
            }
        }
    }

    fn draw_text(app: &mut App, w: u16, h: u16) -> (String, Color) {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        terminal
            .draw(|frame| {
                view::draw(frame, app);
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let text = buffer
            .content
            .chunks(w as usize)
            .map(|row| {
                row.iter()
                    .map(ratatui::buffer::Cell::symbol)
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        (text, buffer.content[0].bg)
    }

    fn fixture(scratch: &Scratch) -> (App, Storage) {
        let storage = Storage::open_at(scratch.root.clone()).unwrap();
        let mut store = SubscriptionStore::open(&storage.subscriptions_dir()).unwrap();
        store.import_text(
            "Workstations",
            "vless://b831381d-6324-4d53-ad4f-8cda48b30811@server.example:443?security=tls#North%20relay",
        ).unwrap();
        let manager = CoreManager::new(None, None, storage.state_dir());
        (
            App::new(manager, AppSettings::default(), store, storage.clone()),
            storage,
        )
    }

    #[test]
    fn split_domain_hotkeys_persist_independent_flags_and_exceptions() {
        use vrt_config::RouteAction;

        let scratch = Scratch::create();
        let (mut app, storage) = fixture(&scratch);
        app.set_page(Page::Split);
        let key = |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE));
        key(&mut app, KeyCode::Char('b'));
        key(&mut app, KeyCode::Char('g'));
        assert!(app.settings.domain_routing.geoip_ru && !app.settings.domain_routing.geosite_ru);
        key(&mut app, KeyCode::Char('o'));
        key(&mut app, KeyCode::Char('v'));
        key(&mut app, KeyCode::Char('i'));
        app.paste(".Пример.рф");
        key(&mut app, KeyCode::Enter);
        let first = &app.settings.domain_routing.exceptions[0];
        assert_eq!(first.suffix, "xn--e1afmkfd.xn--p1ai");
        assert_eq!(first.action, RouteAction::Direct);
        key(&mut app, KeyCode::Char(' '));
        assert_eq!(
            app.settings.domain_routing.exceptions[0].action,
            RouteAction::Tunnel
        );
        key(&mut app, KeyCode::Char(' '));
        let persisted = storage.load_settings().unwrap().domain_routing;
        assert!(persisted.enabled && persisted.geoip_ru && persisted.geosite_ru);
        assert_eq!(persisted.exceptions[0].action, RouteAction::Block);
        let (screen, _) = draw_text(&mut app, 80, 24);
        assert!(screen.contains("Bypass Russian Domains") && screen.contains("BLOCK"));
        key(&mut app, KeyCode::Char('b'));
        assert!(!storage.load_settings().unwrap().domain_routing.enabled);
        assert_eq!(
            storage.load_settings().unwrap().domain_routing.exceptions,
            persisted.exceptions
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_split_screen_uses_linux_terms_and_an_application_catalog() {
        use vrt_core::linux::apps::{AppSource, AppStatus, InstalledApp};

        let scratch = Scratch::create();
        let (mut app, _) = fixture(&scratch);
        app.settings.language = Language::Ru;
        app.set_page(Page::Split);
        let (screen, _) = draw_text(&mut app, 118, 30);
        assert!(screen.contains("Приложения"), "{screen}");
        assert!(screen.contains("Путь"), "{screen}");
        assert!(!screen.contains("EXE"), "{screen}");
        assert!(!screen.contains("C:\\"), "{screen}");

        app.dialog = Some(Dialog::Picker(Picker::Apps {
            entries: vec![InstalledApp {
                name: "Firefox".into(),
                source: AppSource::Snap,
                executable: Some("/snap/firefox/current/usr/lib/firefox/firefox".into()),
                location: None,
                status: AppStatus::Ready,
            }],
            table: TableState::default().with_selected(Some(0)),
        }));
        let (screen, _) = draw_text(&mut app, 118, 30);
        assert!(screen.contains("Установленные приложения"), "{screen}");
        assert!(
            screen.contains("Firefox") && screen.contains("Snap"),
            "{screen}"
        );
        assert!(
            screen.contains("/snap/firefox/current/usr/lib/firefox/firefox"),
            "{screen}"
        );

        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(
            app.dialog,
            Some(Dialog::Rule {
                ref path,
                ..
            }) if path == "/snap/firefox/current/usr/lib/firefox/firefox"
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_rule_dialog_rejects_relative_and_launcher_paths() {
        let scratch = Scratch::create();
        let (mut app, storage) = fixture(&scratch);
        app.set_page(Page::Split);
        app.dialog = Some(Dialog::Rule {
            index: None,
            path: "firefox".into(),
            action: vrt_config::RouteAction::Tunnel,
            enabled: true,
            child: false,
            field: 0,
            error: None,
        });
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(
            app.dialog,
            Some(Dialog::Rule {
                error: Some(Text::ExecutableMissing),
                ..
            })
        ));
        assert!(storage.load_settings().unwrap().split_rules.is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_settings_hide_the_windows_tray_rows() {
        let scratch = Scratch::create();
        let (mut app, _) = fixture(&scratch);
        app.set_page(Page::Settings);
        let (screen, _) = draw_text(&mut app, 118, 44);
        assert!(!screen.contains("System tray"), "{screen}");
        assert!(!screen.contains("Minimize to tray"), "{screen}");
        assert!(!screen.contains("Close to tray"), "{screen}");
        // Linux keeps private ranges direct unconditionally, so the Windows
        // bypass setting and its adapter catalog have no meaning here.
        assert!(!screen.contains("Bypass Local Network"), "{screen}");
        assert!(
            !screen.contains("Could not read network interfaces"),
            "{screen}"
        );
        assert!(screen.contains("Theme"), "{screen}");
    }

    #[cfg(windows)]
    #[test]
    fn local_bypass_toggle_persists_and_lists_detected_networks() {
        let scratch = Scratch::create();
        let (mut app, storage) = fixture(&scratch);
        app.set_page(Page::Settings);
        app.local_networks = Some(vrt_core::local_network::derive(&[
            vrt_core::local_network::LocalAddress {
                interface: "Ethernet".into(),
                wireless: false,
                address: "192.168.50.23".parse().unwrap(),
                prefix_len: 24,
                dns_servers: Vec::new(),
            },
            vrt_core::local_network::LocalAddress {
                interface: "Wi-Fi".into(),
                wireless: true,
                address: "10.20.0.8".parse().unwrap(),
                prefix_len: 16,
                dns_servers: Vec::new(),
            },
        ]));
        let row = Setting::visible()
            .position(|setting| matches!(setting, Setting::LocalBypass))
            .unwrap();
        app.tables[Page::Settings.index()].select(Some(row));
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.settings.bypass_local_network);
        assert!(storage.load_settings().unwrap().bypass_local_network);
        let (screen, _) = draw_text(&mut app, 118, 30);
        assert!(screen.contains("Bypass Local Network"), "{screen}");
        assert!(screen.contains("192.168.50.0/24"), "{screen}");
        assert!(screen.contains("10.20.0.0/16"), "{screen}");
        assert!(
            screen.contains("Ethernet") && screen.contains("Wi-Fi"),
            "{screen}"
        );
        assert!(screen.contains("Detected subnets go DIRECT"), "{screen}");
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(!storage.load_settings().unwrap().bypass_local_network);
    }

    #[test]
    fn seven_screens_render_with_localization_and_masked_input() {
        let scratch = Scratch::create();
        let (mut app, _) = fixture(&scratch);
        for language in [Language::En, Language::Ru] {
            app.settings.language = language;
            for size in [(38, 12), (72, 22), (118, 30)] {
                for page in Page::ALL {
                    app.set_page(page);
                    let (image, bg) = draw_text(&mut app, size.0, size.1);
                    assert!(image.contains(app.t(page.title())), "{image}");
                    assert_eq!(bg, Color::Rgb(7, 8, 9));
                }
            }
        }
        app.set_page(Page::Subscriptions);
        app.dialog = Some(Dialog::Input {
            kind: InputKind::Subscription,
            text: "https://vpn.example/confidential-token".into(),
            error: None,
        });
        let (image, _) = draw_text(&mut app, 72, 22);
        assert!(image.contains("••••"));
        assert!(!image.contains("confidential-token") && !image.contains("vpn.example"));
    }

    #[test]
    #[cfg(windows)]
    fn dashboard_defaults_to_tun_and_persists_explicit_local_mode() {
        use vrt_config::RoutingMode;

        let scratch = Scratch::create();
        let (mut app, storage) = fixture(&scratch);
        assert_eq!(app.settings.routing_mode, RoutingMode::Tun);
        app.key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE));
        assert_eq!(
            storage.load_settings().unwrap().routing_mode,
            RoutingMode::LocalSocks
        );
        app.key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE));
        assert_eq!(
            storage.load_settings().unwrap().routing_mode,
            RoutingMode::Tun
        );
    }

    #[tokio::test]
    async fn selecting_a_new_profile_replaces_the_live_proxy_in_tui() {
        use std::{net::TcpListener, path::Path};
        use vrt_config::{DnsMode, RoutingMode};

        let scratch = Scratch::create();
        let storage = Storage::open_at(scratch.root.clone()).unwrap();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let manager = CoreManager::discover(&root, storage.state_dir());
        if manager.singbox_exe.is_none() {
            eprintln!("sing-box not installed; skipping");
            return;
        }
        let mut store = SubscriptionStore::open(&storage.subscriptions_dir()).unwrap();
        store
            .import_text(
                "Loopback",
                "socks://127.0.0.1:9#First\nsocks://127.0.0.1:19#Second",
            )
            .unwrap();
        let socks = TcpListener::bind("127.0.0.1:0").unwrap();
        let http = TcpListener::bind("127.0.0.1:0").unwrap();
        let settings = AppSettings {
            routing_mode: RoutingMode::LocalSocks,
            dns_mode: DnsMode::Vpn,
            local_socks_port: socks.local_addr().unwrap().port(),
            local_http_port: http.local_addr().unwrap().port(),
            ..Default::default()
        };
        drop((socks, http));
        let mut app = App::new(manager, settings, store, storage);
        app.set_page(Page::Profiles);
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        app.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
        let wait = async |app: &mut App| {
            tokio::time::timeout(Duration::from_secs(20), async {
                while app.status() == Text::Starting || app.status() == Text::Stopping {
                    app.tick().await;
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            })
            .await
            .unwrap();
        };
        wait(&mut app).await;
        let first = app.session.as_ref().expect("first proxy session");
        assert_eq!(first.profile.name, "First");
        let old_pid = first.core.pid();
        app.move_row(1);
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.status(), Text::Stopping);
        wait(&mut app).await;
        let second = app.session.as_ref().expect("replacement proxy session");
        assert_eq!(second.profile.name, "Second");
        assert_ne!(second.core.pid(), old_pid);
        app.shutdown().await.unwrap();
    }

    #[test]
    fn theme_language_and_active_profile_survive_session_restart() {
        let scratch = Scratch::create();
        let (mut app, storage) = fixture(&scratch);
        app.set_page(Page::Profiles);
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        app.set_page(Page::Settings);
        app.tables[Page::Settings.index()]
            .select(Setting::visible().position(|setting| matches!(setting, Setting::Theme)));
        app.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        app.tables[Page::Settings.index()]
            .select(Setting::visible().position(|setting| matches!(setting, Setting::Language)));
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let result = storage.load_settings().unwrap();
        assert_eq!(
            result.active_profile.as_deref(),
            app.settings.active_profile.as_deref()
        );
        assert!(result.active_profile.is_some());
        assert_eq!(result.theme, "phosphor");
        assert_eq!(app.theme.display_name, "CRT Phosphor");
        assert_eq!(result.language, Language::Ru);

        app.set_page(Page::Subscriptions);
        app.key(KeyEvent::new(KeyCode::Delete, KeyModifiers::NONE));
        assert!(matches!(
            app.dialog,
            Some(Dialog::Confirm(Confirm::RemoveSubscription(_)))
        ));
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.store.list().len(), 1);
        assert_eq!(app.status(), Text::Offline);
    }

    /// The theme selector previews instantly, filters by name, applies on
    /// Enter and restores the previous theme on Esc without saving.
    #[test]
    fn theme_selector_previews_restores_and_applies() {
        let scratch = Scratch::create();
        let (mut app, storage) = fixture(&scratch);
        app.set_page(Page::Settings);
        let row = Setting::visible()
            .position(|setting| matches!(setting, Setting::Theme))
            .unwrap();
        app.tables[Page::Settings.index()].select(Some(row));
        let key = |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE));
        let type_text = |app: &mut App, text: &str| {
            for ch in text.chars() {
                app.key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
            }
        };

        key(&mut app, KeyCode::Enter);
        assert!(matches!(app.dialog, Some(Dialog::ThemePicker(_))));
        // The list is present with the saved theme marked.
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        terminal
            .draw(|frame| {
                crate::view::draw(frame, &mut app);
            })
            .unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content
            .chunks(100)
            .map(|row| {
                row.iter()
                    .map(ratatui::buffer::Cell::symbol)
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(screen.contains("Crimson"), "{screen}");
        assert!(screen.contains("●"), "{screen}: current theme unmarked");

        // Typing filters and previews instantly, without touching settings.
        type_text(&mut app, "paper");
        assert_eq!(app.theme.name, "paper");
        assert_eq!(app.settings.theme, "default");
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        terminal
            .draw(|frame| {
                crate::view::draw(frame, &mut app);
            })
            .unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content
            .chunks(100)
            .map(|row| {
                row.iter()
                    .map(ratatui::buffer::Cell::symbol)
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(screen.contains("Paper"), "{screen}");
        // Esc restores the theme the selector was opened with.
        key(&mut app, KeyCode::Esc);
        assert!(app.dialog.is_none());
        assert_eq!(app.theme.name, "default");
        assert_eq!(app.settings.theme, "default");
        assert_eq!(storage.load_settings().unwrap().theme, "default");

        // Reopen, filter again and apply with Enter: saved and live.
        key(&mut app, KeyCode::Enter);
        type_text(&mut app, "paper");
        key(&mut app, KeyCode::Enter);
        assert!(app.dialog.is_none());
        assert_eq!(app.settings.theme, "paper");
        assert_eq!(app.theme.name, "paper");
        assert_eq!(storage.load_settings().unwrap().theme, "paper");

        // A query that matches nothing keeps the dialog open and harmless.
        key(&mut app, KeyCode::Enter);
        type_text(&mut app, "zzz");
        assert_eq!(app.theme.name, "paper");
        key(&mut app, KeyCode::Enter);
        assert!(matches!(app.dialog, Some(Dialog::ThemePicker(_))));
        assert_eq!(app.settings.theme, "paper");
        key(&mut app, KeyCode::Esc);
        assert_eq!(app.theme.name, "paper");

        // Arrow navigation previews every theme in both directions.
        key(&mut app, KeyCode::Right);
        assert_eq!(app.settings.theme, "default");
        key(&mut app, KeyCode::Left);
        assert_eq!(app.settings.theme, "paper");
    }

    /// The light Paper theme repaints the whole surface with its warm
    /// background; nothing falls back to a hardcoded dark ground.
    #[test]
    fn paper_theme_recolors_all_pages() {
        let scratch = Scratch::create();
        let (mut app, _) = fixture(&scratch);
        let paper = vrt_themes::builtin_themes()
            .into_iter()
            .find(|theme| theme.name == "paper")
            .unwrap();
        app.theme = paper;
        for page in Page::ALL {
            app.set_page(page);
            let (_, bg) = draw_text(&mut app, 80, 24);
            assert_eq!(
                bg,
                Color::Rgb(0xEE, 0xEA, 0xE0),
                "{}: background must stay warm paper",
                app.t(page.title())
            );
        }
        // The theme selector applies it with the same guarantee.
        app.open_theme_picker();
        app.paste("paper");
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        app.set_page(Page::Dashboard);
        let (_, bg) = draw_text(&mut app, 80, 24);
        assert_eq!(bg, Color::Rgb(0xEE, 0xEA, 0xE0));
    }

    /// The Profiles table must show TCP and proxy latency as separate columns,
    /// and label a server that never answered instead of inventing a number.
    #[test]
    fn profiles_show_tcp_and_proxy_latency_as_separate_measurements() {
        use vrt_core::probe::{ERROR_TIMEOUT, ProbeResult};

        let scratch = Scratch::create();
        let (mut app, _) = fixture(&scratch);
        let key = app.profiles[0].dedup_key();
        app.probes.insert(
            key.clone(),
            ProbeResult {
                at: vrt_core::probe::ProbeResult::now(),
                tcp_at: vrt_core::probe::ProbeResult::now(),
                proxy_at: vrt_core::probe::ProbeResult::now(),
                tcp_ms: Some(11),
                udp_at: 0,
                proxy_ms: Some(148),
                udp_ms: Some(131),
                status: Some(204),
                error: None,
            },
        );
        app.set_page(Page::Profiles);
        let (screen, _) = draw_text(&mut app, 118, 30);
        assert!(screen.contains("11 ms"), "{screen}");
        assert!(screen.contains("148 ms"), "{screen}");
        // Both column titles are present in the active language.
        assert!(screen.contains("TCP latency") && screen.contains("Proxy latency"));

        // A silent server is labelled, never shown as a fast one.
        app.probes.insert(
            key.clone(),
            ProbeResult {
                at: vrt_core::probe::ProbeResult::now(),
                error: Some(ERROR_TIMEOUT.to_owned()),
                ..Default::default()
            },
        );
        let (screen, _) = draw_text(&mut app, 118, 30);
        assert!(screen.contains("Timeout"), "{screen}");
        assert!(!screen.contains(" 0 ms"), "{screen}");

        app.settings.language = Language::Ru;
        let (screen, _) = draw_text(&mut app, 118, 30);
        assert!(screen.contains("Тайм-аут"), "{screen}");
    }

    #[test]
    fn stale_proxy_values_still_render_and_report_their_age() {
        use vrt_core::probe::ProbeResult;

        let scratch = Scratch::create();
        let (mut app, _) = fixture(&scratch);
        let key = app.profiles[0].dedup_key();
        app.probes.insert(
            key,
            ProbeResult {
                at: vrt_core::probe::ProbeResult::now() - 3_600,
                proxy_at: vrt_core::probe::ProbeResult::now() - 3_600,
                proxy_ms: Some(90),
                ..Default::default()
            },
        );
        app.set_page(Page::Profiles);
        // Row 0 is the subscription group; the server is the row below it.
        app.tables[Page::Profiles.index()].select(Some(1));
        let (screen, _) = draw_text(&mut app, 118, 30);
        // The cache lifetime is 900 s by default: the row marks the value stale.
        assert!(screen.contains("from cache"), "{screen}");
        assert!(screen.contains("60 min"), "{screen}");
    }

    #[tokio::test]
    async fn check_keys_start_a_proxy_pass_and_persist_the_new_settings() {
        let scratch = Scratch::create();
        let (mut app, storage) = fixture(&scratch);
        app.set_page(Page::Profiles);
        let key = |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE));

        // T starts a batch pass over the visible servers.
        key(&mut app, KeyCode::Char('t'));
        assert!(app.is_checking());
        assert_eq!(app.probe_progress, Some((0, 1)));
        // The fixture has no core binaries, so the pass reports no-core and
        // never a fabricated latency.
        tokio::time::timeout(Duration::from_secs(20), async {
            while app.is_checking() {
                app.tick().await;
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the check finishes");
        let result = app.probes.values().next().expect("one profile measured");
        assert_eq!(result.proxy_ms, None);
        assert_eq!(
            result.error.as_deref(),
            Some(vrt_core::probe::ERROR_NO_CORE)
        );
        // A finished pass clears its progress line.
        assert_eq!(app.probe_progress, None);

        // Settings: toggles and validated edits.
        app.set_page(Page::Settings);
        let row = |setting: Setting| {
            Setting::visible()
                .position(|value| value == setting)
                .unwrap()
        };
        app.tables[Page::Settings.index()].select(Some(row(Setting::ProxyCheck)));
        key(&mut app, KeyCode::Enter);
        assert!(!storage.load_settings().unwrap().proxy_latency_check);
        key(&mut app, KeyCode::Enter);
        assert!(storage.load_settings().unwrap().proxy_latency_check);

        #[cfg(windows)]
        {
            app.tables[Page::Settings.index()].select(Some(row(Setting::TrayMinimize)));
            key(&mut app, KeyCode::Enter);
            assert!(!storage.load_settings().unwrap().tray_minimize_to_tray);
        }

        app.tables[Page::Settings.index()].select(Some(row(Setting::CheckTimeout)));
        key(&mut app, KeyCode::Enter);
        for _ in 0..12 {
            key(&mut app, KeyCode::Backspace);
        }
        app.paste("999999");
        key(&mut app, KeyCode::Enter);
        // Out of range is refused, not clamped into the stored settings.
        assert_eq!(
            storage.load_settings().unwrap().proxy_probe_timeout_ms,
            5_000
        );
        key(&mut app, KeyCode::Esc);
        key(&mut app, KeyCode::Enter);
        // The editor opens with the stored value: clear it before typing.
        for _ in 0..12 {
            key(&mut app, KeyCode::Backspace);
        }
        app.paste("7000");
        key(&mut app, KeyCode::Enter);
        assert_eq!(
            storage.load_settings().unwrap().proxy_probe_timeout_ms,
            7_000
        );

        app.tables[Page::Settings.index()].select(Some(row(Setting::CheckUrl)));
        key(&mut app, KeyCode::Enter);
        for _ in 0..40 {
            key(&mut app, KeyCode::Backspace);
        }
        app.paste("ftp://unusable.invalid");
        key(&mut app, KeyCode::Enter);
        assert_eq!(
            storage.load_settings().unwrap().latency_test_url,
            "https://www.gstatic.com/generate_204"
        );
        key(&mut app, KeyCode::Esc);
        key(&mut app, KeyCode::Enter);
        for _ in 0..40 {
            key(&mut app, KeyCode::Backspace);
        }
        app.paste("https://example.com/generate_204");
        key(&mut app, KeyCode::Enter);
        assert_eq!(
            storage.load_settings().unwrap().latency_test_url,
            "https://example.com/generate_204"
        );
    }

    #[test]
    fn tray_only_languages_and_state_helpers_stay_localized() {
        let scratch = Scratch::create();
        let (mut app, _) = fixture(&scratch);
        for language in [Language::En, Language::Ru] {
            app.settings.language = language;
            for text in [
                Text::ProxyLatency,
                Text::UdpLatency,
                Text::ProbeTimeout,
                Text::ProbeUnavailable,
                Text::ProbeTcpOnly,
                Text::ProbeCached,
                Text::MinimizeToTray,
                Text::CloseToTray,
                Text::TrayEnabled,
                Text::TrayShow,
                Text::TrayExit,
                Text::TrayHidden,
                Text::AutoViaProxy,
                Text::AutoViaTcp,
            ] {
                let rendered = app.t(text);
                assert!(!rendered.is_empty());
                assert_ne!(rendered, "?");
            }
        }
        // The key hints advertise the check actions; the tray is Windows-only.
        assert!(app.t(Text::ProfileKeys).contains('T'));
        assert!(!app.t(Text::ProfileKeys).contains("H Tray"));
        assert_eq!(i18n::get(Language::En, Text::TrayKey), "H Tray");
        let ru = i18n::get(Language::Ru, Text::ProfileKeys);
        assert!(ru.contains("Проверка") && !ru.contains("трей"), "{ru}");
        assert_eq!(i18n::get(Language::Ru, Text::TrayKey), "H В трей");
    }
}
