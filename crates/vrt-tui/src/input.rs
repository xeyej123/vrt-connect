use super::*;
use unicode_segmentation::UnicodeSegmentation;
#[cfg(target_os = "linux")]
use vrt_core::linux::apps::{AppError, AppStatus};

enum SubscriptionAction {
    Add(String),
    Refresh(String),
    Remove(String),
    Rename(String, String),
}

impl App {
    pub fn key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.request_quit();
            return;
        }
        if self.dialog.is_some() {
            self.dialog_key(key);
            return;
        }
        match key.code {
            KeyCode::Tab => self.set_page(Page::ALL[(self.page.index() + 1) % Page::ALL.len()]),
            KeyCode::BackTab => self
                .set_page(Page::ALL[(self.page.index() + Page::ALL.len() - 1) % Page::ALL.len()]),
            KeyCode::Char(n @ '1'..='7') => self.set_page(Page::ALL[n as usize - '1' as usize]),
            KeyCode::F(1) | KeyCode::Char('?') => self.dialog = Some(Dialog::Help),
            KeyCode::Char('q' | 'Q') => self.request_quit(),
            KeyCode::Esc => self.set_page(Page::Dashboard),
            KeyCode::Char('c' | 'C') => self.connect(),
            KeyCode::Char('d' | 'D') => self.disconnect(),
            KeyCode::Down => self.move_row(1),
            KeyCode::Up => self.move_row(-1),
            KeyCode::PageDown => self.move_row(10),
            KeyCode::PageUp => self.move_row(-10),
            KeyCode::Home => self.move_row(isize::MIN),
            KeyCode::End => self.move_row(isize::MAX),
            KeyCode::Char('/') if matches!(self.page, Page::Profiles | Page::Logs) => {
                let current = if self.page == Page::Profiles {
                    &self.profile_search
                } else {
                    &self.log_search
                };
                self.input(InputKind::Search(self.page), current.clone());
            }
            _ => self.page_key(key.code),
        }
    }

    fn page_key(&mut self, code: KeyCode) {
        let code = match code {
            KeyCode::Char(ch) => KeyCode::Char(ch.to_ascii_lowercase()),
            other => other,
        };
        if self.page == Page::Split && self.domain_split_key(code) {
            return;
        }
        match (self.page, code) {
            (Page::Dashboard, KeyCode::Enter) => self.connect(),
            (Page::Dashboard, KeyCode::Char('m')) => {
                self.change_setting(Setting::Mode, true, false)
            }
            (Page::Dashboard | Page::Profiles, KeyCode::Char('p')) => self.probe(),
            (Page::Dashboard | Page::Profiles, KeyCode::Char('t')) => self.probe_visible(),
            (Page::Dashboard | Page::Profiles, KeyCode::Char('h')) => {
                self.hide_to_tray();
            }
            (Page::Profiles, KeyCode::Enter) => self.select_profile(),
            (Page::Profiles, KeyCode::Char(' ')) => self.toggle_selected_group(),
            (Page::Profiles, KeyCode::Char('n')) => {
                if let Some((id, title)) = self.selected_group_rename() {
                    self.input(InputKind::Rename(id), title);
                }
            }
            (Page::Profiles, KeyCode::Char('g')) => self.cycle_flag_style(),
            (Page::Profiles, KeyCode::Char('s')) => {
                self.sort = match self.sort {
                    Sort::Country => Sort::Name,
                    Sort::Name => Sort::Protocol,
                    Sort::Protocol => Sort::Latency,
                    Sort::Latency => Sort::Country,
                };
                self.tables[self.page.index()] = TableState::default();
            }
            (Page::Profiles, KeyCode::Char('f')) => {
                let mut filters = [None]
                    .into_iter()
                    .chain(PROTOCOLS.into_iter().map(Some))
                    .cycle();
                self.profile_filter = filters
                    .find(|value| *value == self.profile_filter)
                    .and_then(|_| filters.next())
                    .flatten();
                self.tables[self.page.index()] = TableState::default();
            }
            (Page::Subscriptions, KeyCode::Char('a')) => {
                self.input(InputKind::Subscription, String::new())
            }
            (Page::Subscriptions, KeyCode::Char('n')) => {
                if let Some(sub) = self.selected_row().and_then(|i| self.store.list().get(i))
                    && sub.url.is_some()
                {
                    self.input(
                        InputKind::Rename(sub.id.clone()),
                        sub.display_title().to_owned(),
                    );
                }
            }
            (Page::Subscriptions, KeyCode::Char('r') | KeyCode::Delete) => {
                if let Some(sub) = self.selected_row().and_then(|i| self.store.list().get(i)) {
                    let id = sub.id.clone();
                    if code == KeyCode::Delete {
                        self.dialog = Some(Dialog::Confirm(Confirm::RemoveSubscription(id)));
                    } else if sub.url.is_some() {
                        self.subscriptions(SubscriptionAction::Refresh(id));
                    } else {
                        self.event(Level::Warn, Text::File);
                    }
                }
            }
            #[cfg(target_os = "linux")]
            (Page::Split, KeyCode::Char('a')) => self.open_applications(),
            #[cfg(not(target_os = "linux"))]
            (Page::Split, KeyCode::Char('a')) => {
                let home = std::env::var_os("USERPROFILE")
                    .map(PathBuf::from)
                    .or_else(|| std::env::current_dir().ok());
                if let Some(home) = home {
                    self.browse(home);
                } else {
                    self.event(Level::Error, Text::BrowseFailed);
                }
            }
            #[cfg(target_os = "linux")]
            (Page::Split, KeyCode::Char('f')) => match home_directory() {
                Some(home) => self.browse(home),
                None => self.event(Level::Error, Text::BrowseFailed),
            },
            (Page::Split, KeyCode::Char('i')) => self.rule(None, String::new()),
            (Page::Split, KeyCode::Char('p')) => self.open_processes(),
            (Page::Split, KeyCode::Enter | KeyCode::Char('e')) => {
                if let Some(index) = self.selected_row() {
                    self.rule(Some(index), String::new());
                }
            }
            (Page::Split, KeyCode::Delete) => {
                if let Some(index) = self.selected_row() {
                    self.dialog = Some(Dialog::Confirm(Confirm::RemoveRule(index)));
                }
            }
            (Page::Split, KeyCode::Char(' ')) => {
                let mut settings = self.settings.clone();
                if let Some(rule) = self
                    .selected_row()
                    .and_then(|i| settings.split_rules.get_mut(i))
                {
                    if rule.include_children && !rule.enabled {
                        self.event(
                            Level::Warn,
                            if cfg!(target_os = "linux") {
                                Text::ChildNoteLinux
                            } else {
                                Text::ChildNote
                            },
                        );
                    } else {
                        rule.enabled = !rule.enabled;
                        self.save(settings, Text::RuleSaved);
                    }
                }
            }
            (Page::Split, KeyCode::Char('m')) => {
                let mut settings = self.settings.clone();
                settings.split_mode = if settings.split_mode == SplitMode::Exclude {
                    SplitMode::Include
                } else {
                    SplitMode::Exclude
                };
                self.save(settings, Text::SettingsSaved);
            }
            (Page::Logs, KeyCode::Char('f')) => {
                self.log_filter = match self.log_filter {
                    None => Some(Level::Info),
                    Some(Level::Info) => Some(Level::Warn),
                    Some(Level::Warn) => Some(Level::Error),
                    Some(Level::Error) => None,
                };
                self.tables[self.page.index()] = TableState::default();
            }
            (Page::Settings, KeyCode::Enter | KeyCode::Right | KeyCode::Left) => {
                if let Some(setting) = self.selected_row().and_then(|i| Setting::visible().nth(i)) {
                    self.change_setting(setting, code != KeyCode::Left, code == KeyCode::Enter);
                }
            }
            _ => {}
        }
        self.normalize_selection();
    }
    fn request_quit(&mut self) {
        // Close to tray: the client's own quit action hides the window and keeps
        // the session alive. The terminal host's own close button cannot be
        // intercepted from a console process, so it still disconnects safely.
        if self.settings.tray_close_to_tray
            && self.tray.is_some()
            && (self.session.is_some() || self.start.is_some())
            && self.hide_to_tray()
        {
            return;
        }
        if self.session.is_some() || self.start.is_some() || self.stop.is_some() {
            self.dialog = Some(Dialog::Confirm(Confirm::Quit));
        } else {
            self.quit = true;
        }
    }
    fn input(&mut self, kind: InputKind, text: String) {
        self.dialog = Some(Dialog::Input {
            kind,
            text,
            error: None,
        });
    }
    fn domain_split_key(&mut self, code: KeyCode) -> bool {
        if code == KeyCode::Char('v') {
            self.split_domains = !self.split_domains;
            self.tables[Page::Split.index()] = TableState::default();
            self.normalize_selection();
            return true;
        }
        if let KeyCode::Char(key @ ('b' | 'g' | 'o')) = code {
            let mut settings = self.settings.clone();
            let flag = match key {
                'b' => &mut settings.domain_routing.enabled,
                'g' => &mut settings.domain_routing.geoip_ru,
                _ => &mut settings.domain_routing.geosite_ru,
            };
            *flag = !*flag;
            self.save(
                settings,
                if self.session.is_some() {
                    Text::Reconnect
                } else {
                    Text::SettingsSaved
                },
            );
            return true;
        }
        if !self.split_domains {
            return false;
        }
        let row = self.selected_row();
        match code {
            KeyCode::Char('i') => self.input(InputKind::DomainRule(None), String::new()),
            KeyCode::Enter | KeyCode::Char('e') => {
                if let Some((index, suffix)) = row.and_then(|index| {
                    self.settings
                        .domain_routing
                        .exceptions
                        .get(index)
                        .map(|rule| (index, rule.suffix.clone()))
                }) {
                    self.input(InputKind::DomainRule(Some(index)), suffix);
                }
            }
            KeyCode::Char(' ') => {
                let mut settings = self.settings.clone();
                if let Some(rule) =
                    row.and_then(|index| settings.domain_routing.exceptions.get_mut(index))
                {
                    rule.action =
                        cycle(&ACTIONS, &rule.action, true).unwrap_or(RouteAction::Direct);
                    self.save(
                        settings,
                        if self.session.is_some() {
                            Text::Reconnect
                        } else {
                            Text::SettingsSaved
                        },
                    );
                }
            }
            KeyCode::Delete => {
                if let Some(index) = row {
                    self.dialog = Some(Dialog::Confirm(Confirm::RemoveDomainRule(index)));
                }
            }
            _ => {}
        }
        true
    }

    pub fn paste(&mut self, text: &str) {
        if let Some(Dialog::Input {
            text: input, error, ..
        }) = &mut self.dialog
        {
            append(input, text);
            *error = None;
        }
        if let Some(Dialog::Rule {
            path,
            field: 0,
            error,
            ..
        }) = &mut self.dialog
        {
            append(path, text);
            *error = None;
        }
        // Pasting into the theme search filters and previews in one step.
        if matches!(self.dialog, Some(Dialog::ThemePicker(_)))
            && let Some(Dialog::ThemePicker(mut picker)) = self.dialog.take()
        {
            append(&mut picker.query, text);
            self.theme_picker_filter(&mut picker);
            self.dialog = Some(Dialog::ThemePicker(picker));
        }
    }
    fn dialog_key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Esc {
            // The theme selector restores the theme it was opened with.
            if let Some(Dialog::ThemePicker(picker)) = self.dialog.take() {
                self.restore_theme(&picker.original);
            }
            self.dialog = None;
            return;
        }
        if matches!(
            key.code,
            KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown
        ) && matches!(
            self.dialog,
            Some(Dialog::Picker(_)) | Some(Dialog::ThemePicker(_))
        ) {
            self.move_row(match key.code {
                KeyCode::Up => -1,
                KeyCode::Down => 1,
                KeyCode::PageUp => -10,
                _ => 10,
            });
            return;
        }
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        match dialog {
            Dialog::Help => {
                if key.code != KeyCode::Enter && key.code != KeyCode::F(1) {
                    self.dialog = Some(Dialog::Help);
                }
            }
            Dialog::Confirm(confirm) => {
                if key.code == KeyCode::Enter {
                    self.confirm(confirm);
                } else {
                    self.dialog = Some(Dialog::Confirm(confirm));
                }
            }
            Dialog::Input {
                kind,
                mut text,
                mut error,
            } => {
                if key.code == KeyCode::Enter {
                    if let Err(message) = self.submit(&kind, &text) {
                        error = Some(message);
                    } else {
                        return;
                    }
                } else if edit_text(&mut text, key) {
                    error = None;
                }
                self.dialog = Some(Dialog::Input { kind, text, error });
            }
            Dialog::Rule {
                index,
                mut path,
                mut action,
                mut enabled,
                mut child,
                mut field,
                mut error,
            } => {
                match key.code {
                    KeyCode::Enter => match self.save_rule(index, &path, action, enabled, child) {
                        Ok(()) => return,
                        Err(message) => error = Some(message),
                    },
                    KeyCode::Tab => field = (field + 1) % 3,
                    KeyCode::BackTab => field = (field + 2) % 3,
                    KeyCode::Left | KeyCode::Right | KeyCode::Char(' ') if field == 1 => {
                        action = cycle(&ACTIONS, &action, key.code != KeyCode::Left)
                            .unwrap_or(RouteAction::Tunnel);
                        error = None;
                    }
                    KeyCode::Left | KeyCode::Right | KeyCode::Char(' ') if field == 2 => {
                        enabled = !enabled;
                        error = None;
                    }
                    KeyCode::Char('x' | 'X') if child && field != 0 => {
                        child = false;
                        error = None;
                    }
                    _ if field == 0 && edit_text(&mut path, key) => error = None,
                    _ => {}
                }
                self.dialog = Some(Dialog::Rule {
                    index,
                    path,
                    action,
                    enabled,
                    child,
                    field,
                    error,
                });
            }
            Dialog::Picker(picker) => match picker {
                Picker::Files {
                    path,
                    entries,
                    table,
                } => {
                    if key.code == KeyCode::Backspace
                        && let Some(parent) = path.parent()
                    {
                        self.browse(parent.to_owned());
                        return;
                    }
                    if key.code == KeyCode::Enter
                        && let Some(entry) = table.selected().and_then(|i| entries.get(i))
                    {
                        if entry.directory {
                            self.browse(entry.path.clone());
                        } else {
                            self.rule(None, entry.path.to_string_lossy().into_owned());
                        }
                        return;
                    }
                    self.dialog = Some(Dialog::Picker(Picker::Files {
                        path,
                        entries,
                        table,
                    }));
                }
                Picker::Processes { entries, table } => {
                    if key.code == KeyCode::Enter
                        && let Some(entry) = table.selected().and_then(|i| entries.get(i))
                    {
                        if let Some(path) = &entry.path {
                            #[cfg(target_os = "linux")]
                            let path = vrt_core::split::normalize_exe_path(path);
                            #[cfg(not(target_os = "linux"))]
                            let path = path.clone();
                            self.rule(None, path);
                            return;
                        }
                        self.event(
                            Level::Warn,
                            if cfg!(target_os = "linux") {
                                Text::NoProcessPathLinux
                            } else {
                                Text::NoProcessPath
                            },
                        );
                    }
                    self.dialog = Some(Dialog::Picker(Picker::Processes { entries, table }));
                }
                #[cfg(target_os = "linux")]
                Picker::Apps { entries, table } => {
                    if key.code == KeyCode::Enter
                        && let Some(app) = table.selected().and_then(|i| entries.get(i))
                    {
                        match (&app.executable, app.status) {
                            (Some(path), AppStatus::Ready) => {
                                self.rule(None, path.clone());
                                return;
                            }
                            (_, AppStatus::NeedsRunning) => {
                                self.event(Level::Warn, Text::AppNeedsRunning)
                            }
                            (_, AppStatus::Ambiguous) => {
                                self.event(Level::Warn, Text::AppAmbiguous)
                            }
                            (None, AppStatus::Ready) => {
                                self.event(Level::Warn, Text::ExecutableMissing)
                            }
                        }
                    }
                    self.dialog = Some(Dialog::Picker(Picker::Apps { entries, table }));
                }
                loading => self.dialog = Some(Dialog::Picker(loading)),
            },
            Dialog::ThemePicker(mut picker) => {
                match key.code {
                    KeyCode::Enter => {
                        let rows = filtered_theme_rows(&self.themes, &picker.query);
                        if let Some(&index) = picker
                            .table
                            .selected()
                            .and_then(|selected| rows.get(selected))
                        {
                            let theme = self.themes[index].clone();
                            let mut settings = self.settings.clone();
                            settings.theme = theme.name.clone();
                            self.theme = theme;
                            self.save(settings, Text::ThemeApplied);
                            return;
                        }
                    }
                    KeyCode::Backspace => {
                        picker.query.pop();
                        self.theme_picker_filter(&mut picker);
                    }
                    KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                        picker.query.push(ch);
                        self.theme_picker_filter(&mut picker);
                    }
                    _ => {}
                }
                self.dialog = Some(Dialog::ThemePicker(picker));
            }
        }
    }
    fn submit(&mut self, kind: &InputKind, value: &str) -> Result<(), Text> {
        let value = value.trim();
        match kind {
            InputKind::DomainRule(index) => {
                let suffix =
                    vrt_config::normalize_domain_suffix(value).ok_or(Text::InvalidDomain)?;
                let mut settings = self.settings.clone();
                let exceptions = &mut settings.domain_routing.exceptions;
                if exceptions.iter().enumerate().any(|(i, rule)| {
                    Some(i) != *index
                        && vrt_config::normalize_domain_suffix(&rule.suffix).as_deref()
                            == Some(&suffix)
                }) {
                    return Err(Text::DuplicateDomain);
                }
                if let Some(index) = index {
                    exceptions
                        .get_mut(*index)
                        .ok_or(Text::InvalidDomain)?
                        .suffix = suffix;
                } else {
                    if exceptions.len() >= vrt_config::DomainRouting::MAX_EXCEPTIONS {
                        return Err(Text::TooManyDomains);
                    }
                    exceptions.push(vrt_config::DomainRule {
                        suffix,
                        action: RouteAction::Direct,
                    });
                }
                if !self.save(
                    settings,
                    if self.session.is_some() {
                        Text::Reconnect
                    } else {
                        Text::SettingsSaved
                    },
                ) {
                    return Err(Text::SettingsFailed);
                }
                self.normalize_selection();
            }
            InputKind::Search(Page::Profiles) => {
                self.profile_search = value.to_owned();
                self.tables[Page::Profiles.index()] = TableState::default();
            }
            InputKind::Search(_) => {
                self.log_search = value.to_owned();
                self.tables[Page::Logs.index()] = TableState::default();
            }
            InputKind::Subscription => {
                if self.subscription.is_some() {
                    return Err(Text::Busy);
                }
                if !http_url(value) {
                    return Err(Text::UrlInvalid);
                }
                if self
                    .store
                    .list()
                    .iter()
                    .any(|sub| sub.url.as_deref() == Some(value))
                {
                    return Err(Text::SubDuplicate);
                }
                self.subscriptions(SubscriptionAction::Add(value.to_owned()));
            }
            InputKind::Rename(id) => {
                if self.subscription.is_some() {
                    return Err(Text::Busy);
                }
                if value.is_empty() || value.len() > 120 {
                    return Err(Text::InvalidValue);
                }
                self.subscriptions(SubscriptionAction::Rename(id.clone(), value.to_owned()));
            }
            InputKind::Setting(setting) => {
                let mut settings = self.settings.clone();
                match setting {
                    Setting::Doh => {
                        if !value.starts_with("https://") || !http_url(value) {
                            return Err(Text::InvalidValue);
                        }
                        settings.doh_server = value.into();
                    }
                    Setting::Socks | Setting::Http => {
                        let port = value
                            .parse::<u16>()
                            .ok()
                            .filter(|p| *p > 0)
                            .ok_or(Text::InvalidValue)?;
                        if matches!(setting, Setting::Socks) && port != settings.local_http_port {
                            settings.local_socks_port = port;
                        } else if matches!(setting, Setting::Http)
                            && port != settings.local_socks_port
                        {
                            settings.local_http_port = port;
                        } else {
                            return Err(Text::InvalidValue);
                        }
                    }
                    Setting::Mtu => {
                        settings.tun_mtu = value
                            .parse::<u32>()
                            .ok()
                            .filter(|p| (1280..=9000).contains(p))
                            .ok_or(Text::InvalidValue)?
                    }
                    Setting::CheckUrl => {
                        if !vrt_core::probe::probe_url_ok(value.trim()) {
                            return Err(Text::InvalidValue);
                        }
                        settings.latency_test_url = value.trim().to_owned();
                    }
                    Setting::CheckTimeout => {
                        let ms = value
                            .parse::<u64>()
                            .ok()
                            .filter(|value| vrt_config::probe_timeout_valid(*value))
                            .ok_or(Text::InvalidValue)?;
                        settings.proxy_probe_timeout_ms = ms;
                    }
                    Setting::CheckParallel => {
                        let parallel = value
                            .parse::<usize>()
                            .ok()
                            .filter(|value| vrt_config::probe_concurrency_valid(*value))
                            .ok_or(Text::InvalidValue)?;
                        settings.latency_test_concurrency = parallel;
                    }
                    _ => return Err(Text::InvalidValue),
                }
                if !self.save(settings, Text::SettingsSaved) {
                    return Err(Text::SettingsFailed);
                }
            }
        }
        self.normalize_selection();
        Ok(())
    }
    fn change_setting(&mut self, setting: Setting, forward: bool, edit: bool) {
        let mut settings = self.settings.clone();
        match setting {
            Setting::Core => {
                let values = [None, Some("sing-box"), Some("xray")];
                settings.preferred_core =
                    cycle(&values, &settings.preferred_core.as_deref(), forward)
                        .flatten()
                        .map(str::to_owned);
            }
            Setting::Mode => {
                settings.routing_mode = cycle(
                    &[RoutingMode::LocalSocks, RoutingMode::Tun],
                    &settings.routing_mode,
                    forward,
                )
                .unwrap_or(RoutingMode::Tun)
            }
            Setting::Dns => {
                settings.dns_mode = if settings.routing_mode == RoutingMode::Tun {
                    cycle(
                        &[DnsMode::Vpn, DnsMode::Doh],
                        &settings.dns_mode.for_full_tun(),
                        forward,
                    )
                    .unwrap_or(DnsMode::Vpn)
                } else {
                    cycle(
                        &[DnsMode::System, DnsMode::Vpn, DnsMode::Doh],
                        &settings.dns_mode,
                        forward,
                    )
                    .unwrap_or_default()
                }
            }
            Setting::Ipv6 => settings.ipv6 = !settings.ipv6,
            Setting::LocalBypass => settings.bypass_local_network = !settings.bypass_local_network,
            Setting::AutoSelect => settings.auto_server_select = !settings.auto_server_select,
            Setting::ProxyCheck => settings.proxy_latency_check = !settings.proxy_latency_check,
            Setting::UdpCheck => settings.udp_latency_check = !settings.udp_latency_check,
            Setting::TrayMinimize => {
                settings.tray_minimize_to_tray = !settings.tray_minimize_to_tray
            }
            Setting::TrayClose => settings.tray_close_to_tray = !settings.tray_close_to_tray,
            Setting::TrayEnabled => settings.tray_enabled = !settings.tray_enabled,
            Setting::Language => {
                settings.language = if settings.language == Language::En {
                    Language::Ru
                } else {
                    Language::En
                }
            }
            Setting::Theme => {
                if edit {
                    self.open_theme_picker();
                    return;
                }
                let index = self
                    .themes
                    .iter()
                    .position(|theme| theme.name == self.settings.theme);
                let count = self.themes.len();
                let index = index.map_or(0, |i| (i + if forward { 1 } else { count - 1 }) % count);
                let theme = self.themes[index].clone();
                settings.theme = theme.name.clone();
                if self.save(settings, Text::ThemeApplied) {
                    self.theme = theme;
                }
                return;
            }
            Setting::Flags => {
                let style = cycle(&crate::flags::FlagStyle::ALL, &self.flag_style, forward)
                    .unwrap_or(crate::flags::FlagStyle::Image);
                settings.flag_style = style.as_str().to_owned();
                if self.save(settings, Text::SettingsSaved) {
                    self.flag_style = style;
                }
                return;
            }
            Setting::Doh
            | Setting::Socks
            | Setting::Http
            | Setting::Mtu
            | Setting::CheckUrl
            | Setting::CheckTimeout
            | Setting::CheckParallel => {
                if edit {
                    let current = match setting {
                        Setting::Doh => settings.doh_server,
                        Setting::Socks => settings.local_socks_port.to_string(),
                        Setting::Http => settings.local_http_port.to_string(),
                        Setting::CheckUrl => settings.latency_test_url.clone(),
                        Setting::CheckTimeout => settings.proxy_probe_timeout_ms.to_string(),
                        Setting::CheckParallel => settings.latency_test_concurrency.to_string(),
                        _ => settings.tun_mtu.to_string(),
                    };
                    self.input(InputKind::Setting(setting), current);
                }
                return;
            }
        }
        // Toggling the tray takes effect immediately, without a restart.
        if matches!(setting, Setting::TrayEnabled)
            && self.save(settings.clone(), Text::SettingsSaved)
        {
            if settings.tray_enabled {
                self.init_tray();
            } else {
                if let Some(mut tray) = self.tray.take() {
                    tray.shutdown();
                }
                self.tray_events = None;
                self.tray_pushed = None;
                self.tray_hidden = false;
            }
            return;
        }
        self.save(settings, Text::SettingsSaved);
    }
    pub fn setting_value(&self, setting: Setting) -> String {
        let settings = &self.settings;
        let on_off = |value: bool| self.t(if value { Text::On } else { Text::Off }).to_owned();
        match setting {
            Setting::Core => settings
                .preferred_core
                .clone()
                .unwrap_or_else(|| self.t(Text::Auto).into()),
            Setting::Mode => mode_name(self, settings.routing_mode).into(),
            Setting::Dns => match if settings.routing_mode == RoutingMode::Tun {
                settings.dns_mode.for_full_tun()
            } else {
                settings.dns_mode
            } {
                DnsMode::System => self.t(Text::System),
                DnsMode::Vpn => self.t(Text::Vpn),
                DnsMode::Doh => "DoH",
            }
            .into(),
            Setting::Doh => settings.doh_server.clone(),
            Setting::Ipv6 => self
                .t(if settings.ipv6 {
                    Text::Enabled
                } else {
                    Text::Disabled
                })
                .into(),
            Setting::LocalBypass => self
                .t(if settings.bypass_local_network {
                    Text::On
                } else {
                    Text::Off
                })
                .into(),
            Setting::AutoSelect => self
                .t(if settings.auto_server_select {
                    Text::On
                } else {
                    Text::Off
                })
                .into(),
            Setting::Socks => settings.local_socks_port.to_string(),
            Setting::Http => settings.local_http_port.to_string(),
            Setting::Mtu => settings.tun_mtu.to_string(),
            Setting::ProxyCheck => on_off(settings.proxy_latency_check),
            Setting::UdpCheck => on_off(settings.udp_latency_check),
            Setting::CheckUrl => settings.latency_test_url.clone(),
            Setting::CheckTimeout => settings.proxy_probe_timeout_ms.to_string(),
            Setting::CheckParallel => settings.latency_test_concurrency.to_string(),
            Setting::TrayEnabled => on_off(settings.tray_enabled),
            Setting::TrayMinimize => on_off(settings.tray_minimize_to_tray),
            Setting::TrayClose => on_off(settings.tray_close_to_tray),
            Setting::Theme => self.theme.display_name.clone(),
            Setting::Language => if settings.language == Language::En {
                "English"
            } else {
                "Русский"
            }
            .into(),
            Setting::Flags => {
                let rendered = self.rendered_flag_style();
                if rendered == self.flag_style {
                    rendered.label().to_owned()
                } else {
                    format!("{} / {}", self.flag_style.label(), rendered.label())
                }
            }
        }
    }
    fn confirm(&mut self, confirm: Confirm) {
        match confirm {
            Confirm::Quit => self.quit = true,
            Confirm::RemoveSubscription(id) => self.subscriptions(SubscriptionAction::Remove(id)),
            Confirm::RemoveDomainRule(index) => {
                let mut settings = self.settings.clone();
                if index < settings.domain_routing.exceptions.len() {
                    settings.domain_routing.exceptions.remove(index);
                    self.save(
                        settings,
                        if self.session.is_some() {
                            Text::Reconnect
                        } else {
                            Text::RuleDeleted
                        },
                    );
                    self.normalize_selection();
                }
            }
            Confirm::RemoveRule(index) => {
                let mut settings = self.settings.clone();
                if index < settings.split_rules.len() {
                    settings.split_rules.remove(index);
                    self.save(settings, Text::RuleDeleted);
                    self.normalize_selection();
                }
            }
        }
    }
    fn subscriptions(&mut self, action: SubscriptionAction) {
        if self.subscription.is_some() {
            self.event(Level::Warn, Text::Busy);
            return;
        }
        let storage = self.storage.clone();
        let title = self.t(Text::Subscriptions);
        self.event(Level::Info, Text::Updating);
        self.subscription = Some(tokio::spawn(async move {
            let Ok(mut store) = SubscriptionStore::open(&storage.subscriptions_dir()) else {
                return (None, Err(Text::SubFailed));
            };
            let result = async {
                match action {
                    SubscriptionAction::Remove(id) => store
                        .remove(&id)
                        .map(|_| Text::SubDeleted)
                        .map_err(subscription_message),
                    SubscriptionAction::Rename(id, title) => store
                        .rename(&id, &title)
                        .map(|_| Text::SubRenamed)
                        .map_err(subscription_message),
                    operation => {
                        let fetcher = SubscriptionFetcher::default()
                            .with_installation(
                                &storage.secrets_dir(),
                                vrt_network_windows::os_version(),
                            )
                            .map_err(|_| Text::SubFailed)?;
                        match operation {
                            SubscriptionAction::Add(url) => store
                                .add_url(&url, title, &fetcher)
                                .await
                                .map(|_| Text::SubAdded),
                            SubscriptionAction::Refresh(id) => {
                                store.update(&id, &fetcher).await.map(|_| Text::SubUpdated)
                            }
                            SubscriptionAction::Remove(_) | SubscriptionAction::Rename(_, _) => {
                                unreachable!()
                            }
                        }
                        .map_err(subscription_message)
                    }
                }
            }
            .await;
            (Some(store), result)
        }));
    }
    fn rule(&mut self, index: Option<usize>, input: String) {
        let selected = index.and_then(|i| self.settings.split_rules.get(i));
        let mut path = selected.map_or(input, |rule| rule.path.clone());
        // Show the executable the kernel will report, not the symlink or
        // launcher the file picker happened to expose. An invalid path stays
        // as typed so the dialog can explain the problem on save.
        #[cfg(target_os = "linux")]
        if selected.is_none()
            && !path.trim().is_empty()
            && let Ok(resolved) = vrt_core::linux::apps::resolve_rule_path(&path)
        {
            path = resolved;
        }
        self.dialog = Some(Dialog::Rule {
            index,
            path,
            action: selected.map_or(RouteAction::Tunnel, |rule| rule.action),
            enabled: selected.is_none_or(|rule| rule.enabled),
            child: selected.is_some_and(|rule| rule.include_children),
            field: usize::from(selected.is_some()),
            error: None,
        });
    }
    fn save_rule(
        &mut self,
        index: Option<usize>,
        path: &str,
        action: RouteAction,
        enabled: bool,
        child: bool,
    ) -> Result<(), Text> {
        let path = path.trim().trim_matches('"');
        // Linux rules must name one kernel-visible executable. Reject launcher
        // scripts and missing files here, before settings are saved, so the UI
        // never accepts a path the backend cannot match.
        #[cfg(target_os = "linux")]
        let path = vrt_core::linux::apps::resolve_rule_path(path).map_err(app_error_text)?;
        #[cfg(not(target_os = "linux"))]
        let path = path.to_owned();
        let mut rule = SplitRule {
            path: path.clone(),
            action,
            enabled: true,
            include_children: false,
            label: index
                .and_then(|i| self.settings.split_rules.get(i))
                .and_then(|r| r.label.clone()),
        };
        if vrt_core::compile_split_rules(self.settings.split_mode, std::slice::from_ref(&rule))
            .rules
            .is_empty()
        {
            return Err(if cfg!(target_os = "linux") {
                Text::InvalidPathLinux
            } else {
                Text::InvalidPath
            });
        }
        if enabled && child {
            return Err(if cfg!(target_os = "linux") {
                Text::ChildNoteLinux
            } else {
                Text::ChildNote
            });
        }
        let normal = vrt_core::split::normalize_exe_path(&path);
        if self.settings.split_rules.iter().enumerate().any(|(i, r)| {
            Some(i) != index && vrt_core::split::normalize_exe_path(&r.path) == normal
        }) {
            return Err(if cfg!(target_os = "linux") {
                Text::DuplicateRuleLinux
            } else {
                Text::DuplicateRule
            });
        }
        rule.enabled = enabled;
        rule.include_children = child;
        let mut settings = self.settings.clone();
        if let Some(existing) = index.and_then(|i| settings.split_rules.get_mut(i)) {
            *existing = rule;
        } else {
            settings.split_rules.push(rule);
        }
        if !self.save(settings, Text::RuleSaved) {
            return Err(Text::SettingsFailed);
        }
        self.normalize_selection();
        Ok(())
    }
    fn browse(&mut self, path: PathBuf) {
        if self.files.is_some() {
            self.event(Level::Warn, Text::Busy);
            return;
        }
        self.dialog = Some(Dialog::Picker(Picker::Loading {
            path: Some(path.clone()),
        }));
        self.files = Some(tokio::task::spawn_blocking(move || {
            let result = read_directory(&path);
            (path, result)
        }));
    }
    fn open_processes(&mut self) {
        if self.processes.is_some() {
            self.event(Level::Warn, Text::Busy);
            return;
        }
        self.dialog = Some(Dialog::Picker(Picker::Loading { path: None }));
        self.processes = Some(tokio::task::spawn_blocking(|| {
            let mut list = crate::list_processes().map_err(|_| Text::ProcessFailed)?;
            list.sort_by_cached_key(|p| (p.name.to_lowercase(), p.pid));
            Ok(list)
        }));
    }
    #[cfg(target_os = "linux")]
    fn open_applications(&mut self) {
        if self.applications.is_some() {
            self.event(Level::Warn, Text::Busy);
            return;
        }
        self.dialog = Some(Dialog::Picker(Picker::LoadingApps));
        self.applications = Some(tokio::task::spawn_blocking(|| {
            Ok(vrt_core::linux::apps::discover())
        }));
    }
}

#[cfg(target_os = "linux")]
fn home_directory() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
}

#[cfg(target_os = "linux")]
fn app_error_text(error: AppError) -> Text {
    match error {
        AppError::Missing => Text::ExecutableMissing,
        AppError::NotExecutable => Text::ExecutableNotRunnable,
        AppError::Launcher => Text::ExecutableLauncher,
        AppError::Unresolved => Text::ExecutableUnsupported,
    }
}

pub fn mode_name(app: &App, mode: RoutingMode) -> &'static str {
    if mode == RoutingMode::Tun {
        "TUN"
    } else {
        app.t(Text::Local)
    }
}

fn subscription_message(error: StoreError) -> Text {
    match error {
        StoreError::Fetch(FetchError::DeviceLimit | FetchError::DeviceRequired) => Text::SubLimit,
        StoreError::Fetch(FetchError::InvalidUrl(_)) => Text::UrlInvalid,
        StoreError::InvalidTitle => Text::InvalidValue,
        _ => Text::SubFailed,
    }
}

fn read_directory(path: &std::path::Path) -> io::Result<Vec<FileEntry>> {
    let mut entries: Vec<_> = std::fs::read_dir(path)?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let directory = entry.file_type().ok()?.is_dir();
            let path = entry.path();
            (directory || is_executable(&path)).then(|| FileEntry {
                path,
                name: entry.file_name().to_string_lossy().into_owned(),
                directory,
            })
        })
        .collect();
    entries.sort_by_cached_key(|entry| (!entry.directory, entry.name.to_lowercase()));
    if let Some(parent) = path.parent() {
        entries.insert(
            0,
            FileEntry {
                path: parent.to_owned(),
                name: "..".into(),
                directory: true,
            },
        );
    }
    Ok(entries)
}

/// Windows exposes executables by extension; Unix marks the mode bits.
#[cfg(windows)]
fn is_executable(path: &std::path::Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
}

#[cfg(not(windows))]
fn is_executable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

fn cycle<T: Copy + PartialEq>(values: &[T], current: &T, forward: bool) -> Option<T> {
    if values.is_empty() {
        return None;
    }
    let index = values
        .iter()
        .position(|item| item == current)
        .map_or(0, |i| {
            (i + if forward { 1 } else { values.len() - 1 }) % values.len()
        });
    Some(values[index])
}
fn http_url(value: &str) -> bool {
    value.split_once("://").is_some_and(|(scheme, tail)| {
        matches!(scheme, "http" | "https")
            && !tail.is_empty()
            && !value.chars().any(char::is_whitespace)
    })
}
fn append(value: &mut String, input: &str) {
    let mut available = 4096usize.saturating_sub(value.len());
    for grapheme in input
        .graphemes(true)
        .filter(|grapheme| !grapheme.contains(char::is_control))
    {
        let Some(remaining) = available.checked_sub(grapheme.len()) else {
            break;
        };
        value.push_str(grapheme);
        available = remaining;
    }
}
fn edit_text(value: &mut String, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Backspace => {
            if let Some((index, _)) = value.grapheme_indices(true).next_back() {
                value.truncate(index);
            }
            true
        }
        KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            value.clear();
            true
        }
        KeyCode::Char(ch)
            if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
        {
            if !ch.is_control() && value.len() + ch.len_utf8() <= 4096 {
                value.push(ch);
            }
            true
        }
        _ => false,
    }
}
