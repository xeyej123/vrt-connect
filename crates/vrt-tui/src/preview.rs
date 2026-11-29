//! The preview renders test fixtures through the real terminal loop. Its
//! input handler has no path to the VPN, processes, or subscription actions.
use super::*;
use crate::{
    app::{Confirm, Entry, FileEntry, InputKind, Level, Page},
    i18n::Text,
};
use ratatui::widgets::TableState;
use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use vrt_config::{Language, RouteAction, SplitRule};
use vrt_core::metrics::{ConnectionSnapshot, TrafficSnapshot};
use vrt_subscriptions::Subscription;

pub async fn run(idle_redraw: bool) -> io::Result<()> {
    let scratch = Scratch::create()?;
    let mut app = fixture(&scratch.0).map_err(io::Error::other)?;
    execute!(
        io::stdout(),
        crossterm::terminal::SetTitle("VRT Connect - Offline preview")
    )?;
    run_screen(&mut app, handle_preview, async move |_| idle_redraw).await
}

struct Scratch(PathBuf);
impl Scratch {
    fn create() -> io::Result<Self> {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let path = std::env::temp_dir()
            .canonicalize()?
            .join(format!("vrt-terminal-preview-{}-{id}", std::process::id()));
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn seed_provider(
    directory: &std::path::Path,
    title: &str,
    body: &str,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut store = SubscriptionStore::open(directory)?;
    let id = store.import_text(title, body)?;
    drop(store);
    let path = directory.join(format!("{id}.json"));
    let mut subscription: Subscription = serde_json::from_slice(&std::fs::read(&path)?)?;
    subscription.url = Some(format!("https://provider.invalid/{id}"));
    subscription.title = title.to_owned();
    subscription.custom_title = None;
    std::fs::write(&path, serde_json::to_vec_pretty(&subscription)?)?;
    Ok(())
}

fn fixture(root: &std::path::Path) -> Result<App, Box<dyn std::error::Error + Send + Sync>> {
    let storage = Storage::open_at(root.into())?;
    let directory = storage.subscriptions_dir();
    seed_provider(
        &directory,
        "Velvet VPN",
        "socks://127.0.0.1:1101#🇯🇵 Tokyo\nsocks://127.0.0.1:1102#🇷🇺 Moscow\nsocks://127.0.0.1:1103#🇳🇱 Amsterdam\nsocks://127.0.0.1:1104#🇺🇦 Kyiv",
    )?;
    seed_provider(
        &directory,
        "Quattro VPN",
        "socks://127.0.0.1:1201#🇩🇪 Frankfurt\nsocks://127.0.0.1:1202#🇺🇸 New York",
    )?;
    seed_provider(
        &directory,
        "Aurora Labs",
        "socks://127.0.0.1:1301#🇫🇮 Helsinki",
    )?;
    let mut store = SubscriptionStore::open(&directory)?;
    store.import_text("Manual entries", "socks://127.0.0.1:9#Manual node")?;
    let settings = AppSettings {
        split_rules: vec![SplitRule {
            path: long_path(),
            enabled: true,
            action: RouteAction::Direct,
            include_children: false,
            label: Some("Minecraft".into()),
        }],
        ..Default::default()
    };
    let manager = CoreManager::new(None, None, storage.state_dir());
    let mut app = App::new(manager, settings, store, storage);
    let template = app.profiles[0].clone();
    for (i, name) in [
        "🇯🇵 東京 · Сервер 👩🏽‍💻",
        "🇷🇺 Москва · VPN ✈️ e\u{301}",
        "🎮 🇺🇸 Wide preview · VRT",
        "⠿ Край строки · extremely long preview name",
    ]
    .into_iter()
    .enumerate()
    {
        let mut profile = template.clone();
        profile.port += i as u16;
        profile.name = name.repeat(6);
        app.profiles.push(profile);
    }
    app.profiles.remove(0);
    app.normalize_selection();
    app.history
        .extend((0..60).map(|i| ((i % 13) as f64 * 617.0, (i % 23) as f64 * 729.0)));
    app.speeds = (Some(2_048.0), Some(8_192.0));
    app.sample = Some((
        Instant::now(),
        TrafficSnapshot {
            upload_total: Some(5_000),
            download_total: Some(22_000),
            active_connections: Some(1),
            memory_bytes: Some(16 << 20),
        },
    ));
    app.connections = Some(vec![ConnectionSnapshot {
        application: Some(long_path()),
        destination: Some("[2001:db8::1]:443".into()),
        protocol: Some("tcp".into()),
        route: Some("proxy".into()),
        upload: Some(5000),
        download: Some(22000),
    }]);
    app.entries.push_back(Entry {
        time: chrono::Local::now(),
        level: Level::Info,
        message: Text::Selected,
    });
    Ok(app)
}

fn long_path() -> String {
    format!("C:\\Preview\\{}\\javaw.exe", "Каталог_東京_🎮\\".repeat(12))
}

fn preview_dialog(ch: char) -> Option<Dialog> {
    match ch {
        '?' => Some(Dialog::Help),
        'i' => Some(Dialog::Rule {
            index: None,
            path: long_path(),
            action: RouteAction::Block,
            enabled: true,
            child: false,
            field: 0,
            error: None,
        }),
        '/' => Some(Dialog::Input {
            kind: InputKind::Search(Page::Profiles),
            text: "Сервер 🇯🇵 👩🏽‍💻 e\u{301} ✈️ ".repeat(9),
            error: None,
        }),
        'a' => Some(Dialog::Input {
            kind: InputKind::Subscription,
            text: "https://preview.invalid/example".into(),
            error: None,
        }),
        'x' => Some(Dialog::Confirm(Confirm::RemoveRule(0))),
        'b' => Some(Dialog::Picker(Picker::Files {
            path: PathBuf::from(r"C:\Preview"),
            entries: vec![FileEntry {
                path: PathBuf::from(long_path()),
                name: long_path(),
                directory: false,
            }],
            table: TableState::default().with_selected(Some(0)),
        })),
        'p' => Some(Dialog::Picker(Picker::Processes {
            entries: vec![vrt_network_windows::process::ProcessInfo {
                pid: 123,
                parent_pid: 1,
                name: "javaw.exe".into(),
                path: Some(long_path()),
            }],
            table: TableState::default().with_selected(Some(0)),
        })),
        _ => None,
    }
}

fn handle_preview(app: &mut App, hits: &Hits, event: Event, _: &mut Click) -> bool {
    match event {
        Event::Key(key) if key.kind != KeyEventKind::Release => match key.code {
            KeyCode::Char('q') => app.quit = true,
            KeyCode::Esc => app.dialog = None,
            KeyCode::F(1) => app.dialog = Some(Dialog::Help),
            KeyCode::Char(n @ '1'..='7') => {
                app.dialog = None;
                app.set_page(Page::ALL[n as usize - '1' as usize]);
            }
            KeyCode::Char('l') => {
                app.settings.language = if app.settings.language == Language::En {
                    Language::Ru
                } else {
                    Language::En
                }
            }
            KeyCode::Char('t') => {
                let themes = vrt_themes::builtin_themes();
                let current = themes
                    .iter()
                    .position(|theme| theme.name == app.theme.name)
                    .unwrap_or(0);
                app.theme = themes[(current + 1) % themes.len()].clone();
            }
            KeyCode::Up => app.move_row(-1),
            KeyCode::Down => app.move_row(1),
            KeyCode::Char(' ') => app.toggle_selected_group(),
            KeyCode::Char('g') => app.cycle_flag_style(),
            KeyCode::Char(ch) => match preview_dialog(ch) {
                Some(dialog) => app.dialog = Some(dialog),
                None => return false,
            },
            _ => return false,
        },
        Event::Mouse(event) if event.kind == MouseEventKind::Down(MouseButton::Left) => {
            match hits.at(event.column, event.row) {
                Some(Target::Page(page)) => app.set_page(page),
                Some(Target::Row(row)) => app.tables[app.page.index()].select(Some(row)),
                Some(Target::Group(row)) => {
                    app.tables[app.page.index()].select(Some(row));
                    app.toggle_selected_group();
                }
                Some(Target::Cancel) => app.dialog = None,
                _ => return false,
            }
        }
        Event::Mouse(event) if event.kind == MouseEventKind::ScrollUp => app.move_row(-3),
        Event::Mouse(event) if event.kind == MouseEventKind::ScrollDown => app.move_row(3),
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{ProfileRow, Setting};
    use crate::flags::FlagStyle;
    use ratatui::{Terminal, backend::TestBackend};
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn provider_groups_collapse_persist_and_keep_the_active_marker() {
        let scratch = Scratch::create().unwrap();
        let mut app = fixture(&scratch.0).unwrap();
        app.set_page(Page::Profiles);
        let groups = app.profile_groups();
        assert!(groups.len() >= 4);
        assert!(groups.iter().any(|group| group.title == "Velvet VPN"));
        assert!(groups.iter().any(|group| group.title == "Quattro VPN"));
        assert!(
            groups
                .iter()
                .any(|group| group.title == app.t(Text::ManualProfiles))
        );

        app.tables[Page::Profiles.index()].select(Some(0));
        app.key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Enter,
            crossterm::event::KeyModifiers::NONE,
        ));
        assert!(app.profile_groups()[0].active);

        app.tables[Page::Profiles.index()].select(Some(0));
        app.toggle_selected_group();
        let collapsed = app.profile_groups()[0].id.clone();
        assert!(app.settings.collapsed_groups.contains(&collapsed));
        assert!(app.profile_groups()[0].active);
        assert!(!app.profile_rows().iter().any(|row| matches!(
            row,
            ProfileRow::Server(index) if app.profile_groups()[0].servers.contains(index)
        )));

        let persisted = Storage::open_at(scratch.0.clone())
            .unwrap()
            .load_settings()
            .unwrap();
        assert!(persisted.collapsed_groups.contains(&collapsed));

        app.tables[Page::Profiles.index()].select(Some(0));
        app.toggle_selected_group();
        assert!(!app.settings.collapsed_groups.contains(&collapsed));
    }

    #[tokio::test]
    async fn provider_rename_via_keyboard_updates_the_group() {
        let scratch = Scratch::create().unwrap();
        let mut app = fixture(&scratch.0).unwrap();
        app.set_page(Page::Profiles);
        app.tables[Page::Profiles.index()].select(Some(0));
        assert!(app.selected_group_rename().is_some());
        app.key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('n'),
            crossterm::event::KeyModifiers::NONE,
        ));
        assert!(matches!(
            app.dialog,
            Some(Dialog::Input {
                kind: InputKind::Rename(_),
                ..
            })
        ));
        if let Some(Dialog::Input { text, .. }) = &mut app.dialog {
            text.clear();
        }
        app.paste("Renamed via UI");
        app.key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Enter,
            crossterm::event::KeyModifiers::NONE,
        ));
        for _ in 0..100 {
            app.tick().await;
            if app
                .profile_groups()
                .iter()
                .any(|group| group.title == "Renamed via UI")
            {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("provider rename did not reach the group");
    }

    #[tokio::test]
    async fn flag_style_keyboard_and_settings_persist_across_restart() {
        let scratch = Scratch::create().unwrap();
        let mut app = fixture(&scratch.0).unwrap();
        assert_eq!(app.flag_style, FlagStyle::Half);
        app.set_page(Page::Profiles);
        app.key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('g'),
            crossterm::event::KeyModifiers::NONE,
        ));
        assert_eq!(app.flag_style, FlagStyle::Chips);
        let storage = Storage::open_at(scratch.0.clone()).unwrap();
        assert_eq!(storage.load_settings().unwrap().flag_style, "chips");
        let store = SubscriptionStore::open(&storage.subscriptions_dir()).unwrap();
        let restarted = App::new(
            vrt_core::CoreManager::new(None, None, storage.state_dir()),
            storage.load_settings().unwrap(),
            store,
            storage,
        );
        assert_eq!(restarted.flag_style, FlagStyle::Chips);

        app.set_page(Page::Settings);
        let index = Setting::ALL
            .iter()
            .position(|setting| matches!(setting, Setting::Flags))
            .unwrap();
        app.tables[Page::Settings.index()].select(Some(index));
        app.key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Right,
            crossterm::event::KeyModifiers::NONE,
        ));
        assert_eq!(app.flag_style, FlagStyle::Fractional);
        assert_eq!(
            Storage::open_at(scratch.0.clone())
                .unwrap()
                .load_settings()
                .unwrap()
                .flag_style,
            "frac"
        );
    }

    #[test]
    fn profile_list_scales_to_500_servers() {
        let scratch = Scratch::create().unwrap();
        let mut app = fixture(&scratch.0).unwrap();
        app.set_page(Page::Profiles);
        let base = app.profiles[0].clone();
        app.profiles = (0..500)
            .map(|index| {
                let mut profile = base.clone();
                profile.name = format!("Server {index:03} 🇷🇺");
                profile.address = format!("10.0.{}.{}", index / 250, index % 250 + 1);
                profile.port = 20_000 + index as u16;
                profile
            })
            .collect();
        let start = std::time::Instant::now();
        for _ in 0..20 {
            std::hint::black_box(app.profile_groups());
        }
        let groups = start.elapsed();
        let mut terminal = Terminal::new(TestBackend::new(160, 40)).unwrap();
        let start = std::time::Instant::now();
        for _ in 0..20 {
            terminal
                .draw(|frame| {
                    view::draw(frame, &mut app);
                })
                .unwrap();
        }
        let draw = start.elapsed();
        println!("500 profiles: groups {groups:?}, draw x20 {draw:?}");
        assert!(groups < std::time::Duration::from_secs(5));
        assert!(draw < std::time::Duration::from_secs(5));
    }

    #[test]
    fn all_flag_styles_render_in_the_profile_list() {
        let scratch = Scratch::create().unwrap();
        let mut app = fixture(&scratch.0).unwrap();
        app.set_page(Page::Profiles);
        let mut terminal = Terminal::new(TestBackend::new(160, 40)).unwrap();
        for style in FlagStyle::ALL {
            app.flag_style = style;
            terminal
                .draw(|frame| {
                    view::draw(frame, &mut app);
                })
                .unwrap();
            let buffer = terminal.backend().buffer();
            let text = (0..40)
                .map(|y| {
                    (0..160)
                        .map(|x| buffer[(x, y)].symbol())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                text.contains("Velvet VPN"),
                "{}: provider group missing",
                style.label()
            );
            match style {
                FlagStyle::Iso => assert!(text.contains("RU") || text.contains("UA")),
                FlagStyle::Half => assert!(text.contains('▀')),
                FlagStyle::Chips => assert!(text.contains('█')),
                FlagStyle::Fractional => {
                    assert!(text.contains('▔') || text.contains('▁'))
                }
                FlagStyle::Micro => assert!(text.contains('▀') || text.contains('▄')),
            };
        }
    }

    #[test]
    fn regrouping_after_a_store_reload_keeps_collapsed_state() {
        let scratch = Scratch::create().unwrap();
        let mut app = fixture(&scratch.0).unwrap();
        app.set_page(Page::Profiles);
        app.tables[Page::Profiles.index()].select(Some(0));
        let group_id = app.profile_groups()[0].id.clone();
        app.toggle_selected_group();
        app.store = SubscriptionStore::open(
            &Storage::open_at(scratch.0.clone())
                .unwrap()
                .subscriptions_dir(),
        )
        .unwrap();
        app.profiles = app.store.all_servers();
        app.normalize_selection();
        let groups = app.profile_groups();
        let group = groups.iter().find(|group| group.id == group_id).unwrap();
        assert!(group.collapsed);
        app.profile_search = "does-not-exist".into();
        assert!(app.profile_groups().is_empty());
        assert!(app.profile_rows().is_empty());
    }

    #[test]
    fn provider_rename_keeps_the_stable_subscription_and_group() {
        let scratch = Scratch::create().unwrap();
        let mut app = fixture(&scratch.0).unwrap();
        let subscription = app
            .store
            .list()
            .iter()
            .find(|subscription| subscription.url.is_some())
            .unwrap()
            .id
            .clone();
        app.store.rename(&subscription, "Renamed provider").unwrap();
        assert!(
            app.profile_groups()
                .iter()
                .any(|group| group.title == "Renamed provider")
        );
        let store = SubscriptionStore::open(
            &Storage::open_at(scratch.0.clone())
                .unwrap()
                .subscriptions_dir(),
        )
        .unwrap();
        assert_eq!(
            store.get(&subscription).unwrap().display_title(),
            "Renamed provider"
        );
    }

    #[test]
    fn repeated_resize_renders_each_screen_theme_language_and_dialog() {
        let scratch = Scratch::create().unwrap();
        let mut app = fixture(&scratch.0).unwrap();
        let mut screen = Screen::new(Terminal::new(TestBackend::new(80, 24)).unwrap());
        let sizes = [
            (40, 15),
            (60, 20),
            (80, 24),
            (120, 30),
            (160, 40),
            (240, 60),
            (20, 5),
            (40, 15),
            (240, 60),
            (40, 15),
            (240, 60),
        ];
        for theme in vrt_themes::builtin_themes() {
            app.theme = theme;
            for lang in [Language::En, Language::Ru] {
                app.settings.language = lang;
                for page in Page::ALL {
                    app.set_page(page);
                    for (w, h) in sizes {
                        screen.terminal_mut().backend_mut().resize(w, h);
                        screen.invalidate();
                        let dialogs = [
                            None,
                            Some('/'),
                            Some('i'),
                            Some('b'),
                            Some('p'),
                            Some('a'),
                            Some('x'),
                            Some('?'),
                        ];
                        // Themes change styles only. Exercise every overlay in both languages
                        // with the default palette, and every page with all palettes.
                        let dialogs = if app.theme.name == "default" {
                            &dialogs[..]
                        } else {
                            &dialogs[..1]
                        };
                        for &modal in dialogs {
                            app.dialog = modal.and_then(preview_dialog);
                            let mut logical = None;
                            let (hits, _) = screen
                                .paint(true, |frame| {
                                    let hits = view::draw(frame, &mut app);
                                    logical = Some(frame.buffer_mut().clone());
                                    hits
                                })
                                .unwrap()
                                .unwrap();
                            let logical = logical.unwrap();
                            let host = screen.terminal_mut().backend().buffer();
                            assert_eq!(logical.area, host.area);
                            for y in 0..h {
                                let mut x = 0;
                                while x < w {
                                    let cell = &logical[(x, y)];
                                    assert_eq!(
                                        cell.symbol(),
                                        host[(x, y)].symbol(),
                                        "{w}x{h} ({x},{y})"
                                    );
                                    let width = cell.symbol().width().max(1) as u16;
                                    assert!(x + width <= w);
                                    for tail in x + 1..x + width {
                                        assert_eq!(logical[(tail, y)].symbol(), " ");
                                    }
                                    x += width;
                                }
                            }
                            if modal.is_none() && w >= 38 && h >= 12 {
                                let rendered = (0..h)
                                    .map(|y| {
                                        (0..w).map(|x| logical[(x, y)].symbol()).collect::<String>()
                                    })
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                if w >= 66 && h >= 25 {
                                    assert!(
                                        rendered.contains("██╗   ██╗██████╗ ████████╗"),
                                        "{w}x{h}: logo missing"
                                    );
                                    assert!(
                                        rendered.contains("Vector Runtime Technologies"),
                                        "{w}x{h}: company line missing"
                                    );
                                    assert!(
                                        rendered.contains("BEYOND THE INTERFACE"),
                                        "{w}x{h}: slogan missing"
                                    );
                                    if app.page == Page::Profiles && w >= 160 && modal.is_none() {
                                        assert!(
                                            rendered.contains("Velvet VPN")
                                                && rendered.contains("Quattro VPN"),
                                            "{w}x{h}: provider groups missing"
                                        );
                                    }
                                } else {
                                    assert!(
                                        rendered.contains("VRT Connect"),
                                        "{w}x{h}: compact wordmark missing"
                                    );
                                }
                            }
                            if w < 38 || h < 12 {
                                assert!(hits.at(0, 0).is_none());
                            } else if modal.is_none() {
                                assert!(matches!(
                                    hits.at(0, if h >= 25 && w >= 66 { 9 } else { 2 }),
                                    Some(Target::Page(Page::Dashboard))
                                ));
                            }
                        }
                    }
                    app.dialog = None;
                }
            }
        }
    }
}
