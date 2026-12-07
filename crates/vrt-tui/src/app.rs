use std::{
    collections::{HashMap, VecDeque},
    io,
    path::PathBuf,
    time::{Duration, Instant},
};

use chrono::{DateTime, Local};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::widgets::TableState;
use tokio::task::JoinHandle;
use vrt_config::{
    AppSettings, DnsMode, Language, RouteAction, RoutingMode, SplitMode, SplitRule, Storage,
};
use vrt_core::{
    BackendError, CoreManager, RunningCore,
    local_network::{self, LocalNetwork},
    metrics::{ConnectionSnapshot, MetricsClient, TrafficSnapshot, rates},
};
use vrt_network_windows::ProcessInfo;
use vrt_protocols::{Protocol, ServerProfile};
use vrt_subscriptions::{
    SubscriptionFetcher, SubscriptionStore, fetch::FetchError, store::StoreError,
};
use vrt_themes::{Palette, Theme};

use crate::{
    flags::{self, FlagStyle},
    i18n::{self, Text},
};

#[path = "input.rs"]
mod input;
pub use input::mode_name;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Dashboard,
    Profiles,
    Subscriptions,
    Split,
    Connections,
    Logs,
    Settings,
}

impl Page {
    pub const ALL: [Self; 7] = [
        Self::Dashboard,
        Self::Profiles,
        Self::Subscriptions,
        Self::Split,
        Self::Connections,
        Self::Logs,
        Self::Settings,
    ];
    pub fn title(self) -> Text {
        match self {
            Self::Dashboard => Text::Dashboard,
            Self::Profiles => Text::Profiles,
            Self::Subscriptions => Text::Subscriptions,
            Self::Split => Text::Split,
            Self::Connections => Text::Connections,
            Self::Logs => Text::Logs,
            Self::Settings => Text::Settings,
        }
    }
    pub fn keys(self) -> Text {
        match self {
            Self::Dashboard => Text::DashboardKeys,
            Self::Profiles => Text::ProfileKeys,
            Self::Subscriptions => Text::SubscriptionKeys,
            Self::Split => Text::SplitKeys,
            Self::Connections => Text::ConnectionKeys,
            Self::Logs => Text::LogKeys,
            Self::Settings => Text::SettingKeys,
        }
    }
    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|&page| page == self)
            .unwrap_or_default()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
}
impl Level {
    pub fn title(self) -> Text {
        match self {
            Self::Info => Text::Info,
            Self::Warn => Text::Warn,
            Self::Error => Text::Error,
        }
    }
}
pub struct Entry {
    pub time: DateTime<Local>,
    pub level: Level,
    pub message: Text,
}

#[derive(Clone, Copy)]
pub enum Sort {
    Country,
    Name,
    Protocol,
    Latency,
}
impl Sort {
    pub fn title(self) -> Text {
        match self {
            Self::Country => Text::Country,
            Self::Name => Text::Name,
            Self::Protocol => Text::Protocol,
            Self::Latency => Text::Latency,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ProfileGroup {
    pub id: String,
    pub title: String,
    pub kind: u8,
    /// Indices into `App::profiles`, already filtered and sorted.
    pub servers: Vec<usize>,
    pub collapsed: bool,
    pub active: bool,
    pub rename_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileRow {
    Group(usize),
    Server(usize),
}

#[derive(Clone, Copy)]
pub enum Setting {
    Core,
    Mode,
    Dns,
    Doh,
    Ipv6,
    LocalBypass,
    AutoSelect,
    Socks,
    Http,
    Mtu,
    Theme,
    Language,
    Flags,
}
impl Setting {
    pub const ALL: [Self; 13] = [
        Self::Core,
        Self::Mode,
        Self::Dns,
        Self::Doh,
        Self::Ipv6,
        Self::LocalBypass,
        Self::AutoSelect,
        Self::Socks,
        Self::Http,
        Self::Mtu,
        Self::Theme,
        Self::Language,
        Self::Flags,
    ];
    pub fn title(self) -> Text {
        match self {
            Self::Core => Text::Core,
            Self::Mode => Text::Mode,
            Self::Dns => Text::Dns,
            Self::Doh => Text::DohUrl,
            Self::Ipv6 => Text::Ipv6,
            Self::LocalBypass => Text::LocalBypass,
            Self::AutoSelect => Text::AutoSelect,
            Self::Socks => Text::Socks,
            Self::Http => Text::Http,
            Self::Mtu => Text::Mtu,
            Self::Theme => Text::Theme,
            Self::Language => Text::Language,
            Self::Flags => Text::FlagStyle,
        }
    }
}

const SHUTDOWN_START_GRACE: Duration = Duration::from_secs(2);
const SHUTDOWN_STOP_TIMEOUT: Duration = Duration::from_secs(8);

const PROTOCOLS: [Protocol; 9] = [
    Protocol::Vless,
    Protocol::Vmess,
    Protocol::Trojan,
    Protocol::Shadowsocks,
    Protocol::Hysteria2,
    Protocol::Tuic,
    Protocol::Socks,
    Protocol::Http,
    Protocol::Wireguard,
];
const ACTIONS: [RouteAction; 3] = [RouteAction::Direct, RouteAction::Tunnel, RouteAction::Block];
pub fn action_name(action: RouteAction) -> &'static str {
    match action {
        RouteAction::Direct => "DIRECT",
        RouteAction::Tunnel => "TUNNEL",
        RouteAction::Block => "BLOCK",
    }
}

pub enum InputKind {
    Search(Page),
    DomainRule(Option<usize>),
    Subscription,
    Rename(String),
    Setting(Setting),
}
pub enum Confirm {
    RemoveSubscription(String),
    RemoveRule(usize),
    RemoveDomainRule(usize),
    Quit,
}
pub enum Dialog {
    Help,
    Input {
        kind: InputKind,
        text: String,
        error: Option<Text>,
    },
    Confirm(Confirm),
    Rule {
        index: Option<usize>,
        path: String,
        action: RouteAction,
        enabled: bool,
        child: bool,
        field: usize,
        error: Option<Text>,
    },
    Picker(Picker),
}
pub enum Picker {
    Loading {
        path: Option<PathBuf>,
    },
    Files {
        path: PathBuf,
        entries: Vec<FileEntry>,
        table: TableState,
    },
    Processes {
        entries: Vec<ProcessInfo>,
        table: TableState,
    },
}
pub struct FileEntry {
    pub path: PathBuf,
    pub name: String,
    pub directory: bool,
}

pub struct Session {
    pub core: RunningCore,
    pub profile: ServerProfile,
    pub mode: RoutingMode,
    pub started: Instant,
    pub endpoint: String,
    metrics: MetricsClient,
}
type Observation = (TrafficSnapshot, Option<Vec<ConnectionSnapshot>>);
type SubscriptionResult = (Option<SubscriptionStore>, Result<Text, Text>);
type FileResult = (PathBuf, io::Result<Vec<FileEntry>>);

pub struct App {
    pub page: Page,
    pub tables: [TableState; 7],
    pub settings: AppSettings,
    pub theme: Theme,
    pub store: SubscriptionStore,
    pub profiles: Vec<ServerProfile>,
    pub flag_style: FlagStyle,
    pub(crate) image_flags: bool,
    pub profile_filter: Option<Protocol>,
    pub profile_search: String,
    pub(crate) split_domains: bool,
    /// Connected local subnets shown on the Settings page; None when detection failed.
    pub local_networks: Option<Vec<LocalNetwork>>,
    pub sort: Sort,
    pub latencies: HashMap<String, u64>,
    pub log_search: String,
    pub log_filter: Option<Level>,
    pub entries: VecDeque<Entry>,
    pub notice: Option<(Level, Text)>,
    pub dialog: Option<Dialog>,
    pub session: Option<Session>,
    pub sample: Option<(Instant, TrafficSnapshot)>,
    pub speeds: (Option<f64>, Option<f64>),
    pub history: VecDeque<(f64, f64)>,
    pub connections: Option<Vec<ConnectionSnapshot>>,
    pub quit: bool,
    manager: CoreManager,
    storage: Storage,
    start: Option<JoinHandle<Result<Session, Text>>>,
    stop: Option<JoinHandle<bool>>,
    reconnect_after_stop: Option<String>,
    observe: Option<JoinHandle<Option<Observation>>>,
    subscription: Option<JoinHandle<SubscriptionResult>>,
    latency: Option<JoinHandle<(String, Option<u64>)>>,
    files: Option<JoinHandle<FileResult>>,
    processes: Option<JoinHandle<Result<Vec<ProcessInfo>, Text>>>,
    next_sample: Instant,
    metrics_unavailable: bool,
    themes: Vec<Theme>,
}

impl App {
    pub fn new(
        manager: CoreManager,
        mut settings: AppSettings,
        store: SubscriptionStore,
        storage: Storage,
    ) -> Self {
        // SystemProxy was the old default and the TUI never installed a
        // system proxy for it. Preserve explicitly selected LocalSocks.
        if cfg!(windows) && settings.routing_mode == RoutingMode::SystemProxy {
            settings.routing_mode = RoutingMode::Tun;
        }
        let themes = available_themes(&storage);
        let loaded = vrt_themes::load_theme(&settings.theme, Some(&storage.themes_dir()));
        let invalid = loaded.is_err();
        let theme = loaded.unwrap_or_else(|_| themes[0].clone());
        let flag_style = FlagStyle::from_str(&settings.flag_style).unwrap_or(FlagStyle::Image);
        let profiles = store.all_servers();
        let mut app = Self {
            page: Page::Dashboard,
            tables: std::array::from_fn(|_| TableState::default()),
            settings,
            theme,
            store,
            profiles,
            flag_style,
            image_flags: false,
            profile_filter: None,
            profile_search: String::new(),
            split_domains: false,
            local_networks: None,
            sort: Sort::Name,
            latencies: HashMap::new(),
            log_search: String::new(),
            log_filter: None,
            entries: VecDeque::new(),
            notice: None,
            dialog: None,
            session: None,
            sample: None,
            speeds: (None, None),
            history: VecDeque::new(),
            connections: None,
            quit: false,
            manager,
            storage,
            start: None,
            stop: None,
            reconnect_after_stop: None,
            observe: None,
            subscription: None,
            latency: None,
            files: None,
            processes: None,
            next_sample: Instant::now(),
            metrics_unavailable: false,
            themes,
        };
        if invalid {
            app.event(Level::Warn, Text::ThemeFailed);
        }
        app
    }
    pub fn t(&self, text: Text) -> &'static str {
        i18n::get(self.settings.language, text)
    }
    pub fn palette(&self) -> &Palette {
        &self.theme.palette
    }
    pub fn status(&self) -> Text {
        if self.start.is_some() {
            Text::Starting
        } else if self.stop.is_some() {
            Text::Stopping
        } else if self.session.is_some() {
            Text::Online
        } else {
            Text::Offline
        }
    }
    pub fn selected_profile(&self) -> Option<&ServerProfile> {
        self.settings
            .active_profile
            .as_ref()
            .and_then(|id| self.profiles.iter().find(|p| p.dedup_key() == *id))
            .or_else(|| self.profiles.first())
    }
    pub fn profile_groups(&self) -> Vec<ProfileGroup> {
        let search = self.profile_search.to_lowercase();
        let active = self.selected_profile().map(ServerProfile::dedup_key);
        let mut buckets: Vec<ProfileGroup> = Vec::new();
        let mut positions = HashMap::new();
        for (index, profile) in self.profiles.iter().enumerate() {
            if !self
                .profile_filter
                .is_none_or(|filter| filter == profile.protocol)
                || (!search.is_empty()
                    && !profile.name.to_lowercase().contains(&search)
                    && !profile.address.to_lowercase().contains(&search)
                    && !profile.protocol.as_str().to_lowercase().contains(&search))
            {
                continue;
            }
            let membership = profile.subscription_id.as_deref().and_then(|id| {
                self.store.get(id).map(|subscription| {
                    if subscription.url.is_none() {
                        (
                            "group:manual".to_owned(),
                            self.t(Text::ManualProfiles).to_owned(),
                            None,
                            2u8,
                        )
                    } else {
                        let title = subscription.display_title().trim();
                        (
                            format!("group:subscription:{id}"),
                            if title.is_empty() {
                                self.t(Text::Subscriptions).to_owned()
                            } else {
                                title.to_owned()
                            },
                            Some(id.to_owned()),
                            0u8,
                        )
                    }
                })
            });
            let (id, title, rename_id, group_kind) = membership.unwrap_or_else(|| {
                (
                    "group:other".to_owned(),
                    self.t(Text::OtherProfiles).to_owned(),
                    None,
                    1u8,
                )
            });
            let bucket = positions.get(&id).copied().unwrap_or_else(|| {
                let index = buckets.len();
                positions.insert(id.clone(), index);
                buckets.push(ProfileGroup {
                    id,
                    title,
                    kind: group_kind,
                    servers: Vec::new(),
                    collapsed: false,
                    active: false,
                    rename_id,
                });
                index
            });
            buckets[bucket].servers.push(index);
        }
        for group in &mut buckets {
            group.servers.sort_by_cached_key(|&index| {
                let profile = &self.profiles[index];
                let name = flags::strip_emoji_flag(&profile.name).to_lowercase();
                match self.sort {
                    Sort::Country => (
                        0,
                        flags::country_code(profile.country_hint.as_deref(), &profile.name)
                            .unwrap_or("ZZ")
                            .to_owned(),
                        name,
                    ),
                    Sort::Name => (0, String::new(), name),
                    Sort::Protocol => (0, profile.protocol.as_str().to_owned(), name),
                    Sort::Latency => (
                        self.latencies
                            .get(&profile.dedup_key())
                            .copied()
                            .unwrap_or(u64::MAX),
                        String::new(),
                        name,
                    ),
                }
            });
            group.active = group
                .servers
                .iter()
                .any(|&index| active.as_ref() == Some(&self.profiles[index].dedup_key()));
            group.collapsed = self
                .settings
                .collapsed_groups
                .iter()
                .any(|id| id == &group.id);
        }
        buckets.sort_by(|a, b| {
            (a.kind, a.title.to_lowercase(), a.id.clone()).cmp(&(
                b.kind,
                b.title.to_lowercase(),
                b.id.clone(),
            ))
        });
        buckets
    }

    pub fn profile_rows(&self) -> Vec<ProfileRow> {
        let groups = self.profile_groups();
        Self::rows_for_groups(&groups)
    }

    pub(crate) fn rendered_flag_style(&self) -> FlagStyle {
        if self.flag_style == FlagStyle::Image && !self.image_flags {
            FlagStyle::Iso
        } else {
            self.flag_style
        }
    }

    pub(crate) fn rows_for_groups(groups: &[ProfileGroup]) -> Vec<ProfileRow> {
        let mut rows = Vec::new();
        for (group_index, group) in groups.iter().enumerate() {
            rows.push(ProfileRow::Group(group_index));
            if !group.collapsed {
                rows.extend(group.servers.iter().map(|&index| ProfileRow::Server(index)));
            }
        }
        rows
    }

    pub fn selected_group(&self) -> Option<usize> {
        let row = *self.profile_rows().get(self.selected_row()?)?;
        let groups = self.profile_groups();
        match row {
            ProfileRow::Group(index) => Some(index),
            ProfileRow::Server(profile) => groups
                .iter()
                .position(|group| group.servers.contains(&profile)),
        }
    }

    pub fn toggle_selected_group(&mut self) {
        let Some(index) = self.selected_group() else {
            return;
        };
        let groups = self.profile_groups();
        let Some(group) = groups.get(index) else {
            return;
        };
        let id = group.id.clone();
        let mut settings = self.settings.clone();
        if let Some(position) = settings
            .collapsed_groups
            .iter()
            .position(|value| value == &id)
        {
            settings.collapsed_groups.remove(position);
        } else {
            settings.collapsed_groups.push(id.clone());
        }
        if !self.save(settings, Text::SettingsSaved) {
            return;
        }
        let groups = self.profile_groups();
        if let Some(group_index) = groups.iter().position(|group| group.id == id)
            && let Some(row) = self
                .profile_rows()
                .iter()
                .position(|row| matches!(row, ProfileRow::Group(index) if *index == group_index))
        {
            self.tables[Page::Profiles.index()].select(Some(row));
        }
    }

    pub fn selected_group_rename(&self) -> Option<(String, String)> {
        let groups = self.profile_groups();
        let group = groups.get(self.selected_group()?)?;
        group
            .rename_id
            .as_ref()
            .map(|id| (id.clone(), group.title.clone()))
    }

    pub fn row_profile(&self) -> Option<&ServerProfile> {
        match self.profile_rows().get(self.selected_row()?)? {
            ProfileRow::Server(index) => self.profiles.get(*index),
            ProfileRow::Group(index) => {
                let groups = self.profile_groups();
                let first = *groups.get(*index)?.servers.first()?;
                self.profiles.get(first)
            }
        }
    }
    pub fn log_rows(&self) -> Vec<usize> {
        let query = self.log_search.to_lowercase();
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                self.log_filter.is_none_or(|level| level == entry.level)
                    && (query.is_empty() || self.t(entry.message).to_lowercase().contains(&query))
            })
            .map(|(i, _)| i)
            .collect()
    }
    pub fn page_len(&self) -> usize {
        match self.page {
            Page::Dashboard => 0,
            Page::Profiles => self.profile_rows().len(),
            Page::Subscriptions => self.store.list().len(),
            Page::Split if self.split_domains => self.settings.domain_routing.exceptions.len(),
            Page::Split => self.settings.split_rules.len(),
            Page::Connections => self.connections.as_ref().map_or(0, Vec::len),
            Page::Logs => self.log_rows().len(),
            Page::Settings => Setting::ALL.len(),
        }
    }
    pub fn set_page(&mut self, page: Page) {
        self.page = page;
        if page == Page::Settings {
            self.local_networks = local_network::detect().ok();
        }
        self.normalize_selection();
    }
    pub fn normalize_selection(&mut self) {
        let len = self.page_len();
        let state = &mut self.tables[self.page.index()];
        if len == 0 {
            state.select(None);
        } else if state.selected().is_none_or(|i| i >= len) {
            state.select(Some(state.selected().unwrap_or(0).min(len - 1)));
        }
    }
    pub fn move_row(&mut self, by: isize) {
        if let Some(Dialog::Picker(picker)) = &mut self.dialog {
            match picker {
                Picker::Files { entries, table, .. } => move_selection(table, entries.len(), by),
                Picker::Processes { entries, table } => move_selection(table, entries.len(), by),
                Picker::Loading { .. } => {}
            }
        } else if self.dialog.is_none() {
            let len = self.page_len();
            move_selection(&mut self.tables[self.page.index()], len, by);
        }
    }
    fn selected_row(&self) -> Option<usize> {
        self.tables[self.page.index()].selected()
    }
    fn event(&mut self, level: Level, message: Text) {
        let table = &self.tables[Page::Logs.index()];
        let follow = table
            .selected()
            .is_none_or(|index| index + 1 >= self.log_rows().len());
        if self.entries.len() == 500 {
            self.entries.pop_front();
        }
        self.entries.push_back(Entry {
            time: Local::now(),
            level,
            message,
        });
        if follow {
            let last = self.log_rows().len().checked_sub(1);
            self.tables[Page::Logs.index()].select(last);
        }
        self.notice = Some((level, message));
    }
    fn save(&mut self, settings: AppSettings, message: Text) -> bool {
        if self.storage.save_settings(&settings).is_err() {
            self.event(Level::Error, Text::SettingsFailed);
            return false;
        }
        self.settings = settings;
        self.event(Level::Info, message);
        true
    }
    pub fn set_flag_style(&mut self, style: FlagStyle) -> bool {
        let mut settings = self.settings.clone();
        settings.flag_style = style.as_str().to_owned();
        if self.save(settings, Text::SettingsSaved) {
            self.flag_style = style;
            true
        } else {
            false
        }
    }
    pub fn cycle_flag_style(&mut self) {
        self.set_flag_style(self.flag_style.next());
    }
    pub fn connect(&mut self) {
        if self.session.is_some() || self.start.is_some() || self.stop.is_some() {
            return;
        }
        let Some(profile) = self.selected_profile().cloned() else {
            self.event(Level::Warn, Text::NoProfiles);
            return;
        };
        let manager = CoreManager::new(
            self.manager.singbox_exe.clone(),
            self.manager.xray_exe.clone(),
            self.manager.state_dir.clone(),
        );
        let settings = self.settings.clone();
        // "Авто" selector nodes resolve to the fastest reachable server of
        // their subscription at connect time; the node itself stays fallback.
        let auto_candidates: Vec<ServerProfile> = if settings.auto_server_select {
            vrt_core::auto_select::candidates(&profile, &self.profiles)
        } else {
            Vec::new()
        };
        if !auto_candidates.is_empty() {
            self.event(Level::Info, Text::AutoProbe);
        }
        self.event(Level::Info, Text::Starting);
        self.start = Some(tokio::spawn(async move {
            let mut profile = profile;
            let mut auto_ms: Option<u64> = None;
            if !auto_candidates.is_empty()
                && let Some((fastest, elapsed)) = vrt_core::auto_select::pick_fastest(
                    &auto_candidates,
                    settings.latency_test_concurrency,
                    vrt_core::auto_select::PROBE_TIMEOUT,
                )
                .await
            {
                auto_ms = Some(elapsed.as_millis() as u64);
                profile = fastest;
            }
            let tun = settings.routing_mode == RoutingMode::Tun;
            let mode = if tun {
                RoutingMode::Tun
            } else {
                RoutingMode::LocalSocks
            };
            let result = if tun {
                #[cfg(windows)]
                {
                    if profile.tls.insecure {
                        return Err(Text::Insecure);
                    }
                    if settings.kill_switch {
                        return Err(Text::KillSwitchUnavailable);
                    }
                    let compiled =
                        vrt_core::compile_split_rules(settings.split_mode, &settings.split_rules);
                    if let Some(error) = compiled.error() {
                        return Err(match error {
                            vrt_core::split::SplitError::Ancestry(_) => Text::ChildNote,
                            vrt_core::split::SplitError::Path(_) => Text::InvalidPath,
                        });
                    }
                    vrt_network_windows::service::ensure_running()
                        .await
                        .map_err(|error| match error.raw_os_error() {
                            Some(1060) => Text::ServiceMissing,
                            Some(1223) => Text::ServiceCancelled,
                            Some(5) => Text::ServiceDenied,
                            _ => Text::ServiceStartFailed,
                        })?;
                    // Scoped destination routes are a CLI diagnostic. Connect
                    // in the TUI always requests the full system tunnel.
                    RunningCore::start_tun(&profile, &settings, Vec::new()).await
                }
                #[cfg(not(windows))]
                {
                    return Err(Text::TunFailed);
                }
            } else {
                let dns = if settings.dns_mode == DnsMode::System {
                    vrt_network_windows::system_dns_servers().map_err(|_| Text::StartFailed)?
                } else {
                    Vec::new()
                };
                manager.start_local(&profile, &settings, &dns).await
            };
            let (core, metrics) = result.map_err(|error| match error {
                BackendError::CoreMissing(_) => Text::CoreMissing,
                BackendError::Gen(vrt_core::GenError::SplitRequiresTun) => Text::RequiresTun,
                BackendError::Gen(vrt_core::GenError::DomainRules) => Text::InvalidDomain,
                BackendError::Validation { .. } | BackendError::Gen(_) => Text::CoreRejected,
                BackendError::InsecureProfile => Text::Insecure,
                BackendError::LocalNetworks(_) => Text::LocalNetworksFailed,
                BackendError::LocalBypassUnsupported => Text::LocalBypassUnsupported,
                BackendError::Io(error) if tun => tun_error(&error),
                _ if tun => Text::TunFailed,
                _ => Text::StartFailed,
            })?;
            let endpoint = if let Some(index) = core.interface_index() {
                format!("Wintun · #{index}")
            } else {
                format!(
                    "SOCKS 127.0.0.1:{}   HTTP 127.0.0.1:{}",
                    settings.local_socks_port, settings.local_http_port
                )
            };
            let endpoint = match auto_ms {
                Some(ms) => format!(
                    "{} · {ms} {} · {endpoint}",
                    profile.name,
                    if settings.language == Language::Ru {
                        "мс"
                    } else {
                        "ms"
                    }
                ),
                None => endpoint,
            };
            Ok(Session {
                core,
                profile,
                mode,
                started: Instant::now(),
                endpoint,
                metrics,
            })
        }));
    }
    fn select_profile(&mut self) {
        if self.start.is_some() || self.stop.is_some() {
            self.event(Level::Warn, Text::Busy);
            return;
        }
        let was_group = matches!(
            self.profile_rows()
                .get(self.selected_row().unwrap_or(usize::MAX)),
            Some(ProfileRow::Group(_))
        );
        let Some(profile) = self.row_profile() else {
            return;
        };
        let key = profile.dedup_key();
        let switching = self
            .session
            .as_ref()
            .is_some_and(|session| session.profile.dedup_key() != key);
        let mut settings = self.settings.clone();
        settings.active_profile = Some(key.clone());
        if self.save(settings, Text::Selected) {
            if was_group {
                let rows = self.profile_rows();
                if let Some(row) = rows.iter().position(|row| {
                    matches!(row, ProfileRow::Server(index) if self.profiles[*index].dedup_key() == key)
                }) {
                    self.tables[Page::Profiles.index()].select(Some(row));
                }
            }
            if switching {
                self.disconnect();
                self.reconnect_after_stop = Some(key);
                self.event(Level::Info, Text::Switching);
            }
        }
    }

    pub fn disconnect(&mut self) {
        self.reconnect_after_stop = None;
        if let Some(starting) = self.start.take() {
            self.event(Level::Info, Text::Stopping);
            self.stop = Some(tokio::spawn(async move {
                if let Ok(Ok(session)) = starting.await {
                    session.core.stop().await.is_ok()
                } else {
                    true
                }
            }));
        } else if let Some(session) = self.session.take() {
            self.clear_observation();
            self.event(Level::Info, Text::Stopping);
            self.stop = Some(tokio::spawn(
                async move { session.core.stop().await.is_ok() },
            ));
        }
    }
    fn clear_observation(&mut self) {
        if let Some(task) = self.observe.take() {
            task.abort();
        }
        self.sample = None;
        self.speeds = (None, None);
        self.history.clear();
        self.connections = None;
        self.metrics_unavailable = false;
    }
    fn probe(&mut self) {
        if self.latency.is_some() {
            self.event(Level::Warn, Text::Busy);
            return;
        }
        let profile = if self.page == Page::Profiles {
            self.row_profile()
        } else {
            self.session
                .as_ref()
                .map(|session| &session.profile)
                .or_else(|| self.selected_profile())
        };
        let Some(profile) = profile else {
            self.event(Level::Warn, Text::NoProfiles);
            return;
        };
        let (id, host, port) = (profile.dedup_key(), profile.address.clone(), profile.port);
        self.event(Level::Info, Text::ProbeStarted);
        self.latency = Some(tokio::spawn(async move {
            let elapsed = vrt_core::latency::probe_tcp(&host, port, Duration::from_secs(5)).await;
            (id, elapsed.map(|duration| duration.as_millis() as u64))
        }));
    }
    pub async fn tick(&mut self) -> bool {
        let mut changed = false;
        if let Some(task) = finished(&mut self.start) {
            changed = true;
            match task.await.unwrap_or(Err(Text::StartFailed)) {
                Ok(session) => {
                    self.session = Some(session);
                    self.next_sample = Instant::now();
                    self.event(Level::Info, Text::Connected);
                }
                Err(error) => self.event(Level::Error, error),
            }
        }
        if let Some(task) = finished(&mut self.stop) {
            changed = true;
            let ok = task.await.unwrap_or(false);
            let reconnect = std::mem::take(&mut self.reconnect_after_stop);
            self.event(
                if ok { Level::Info } else { Level::Error },
                if ok {
                    Text::Disconnected
                } else {
                    Text::StopFailed
                },
            );
            if ok && let Some(key) = reconnect {
                if self
                    .profiles
                    .iter()
                    .any(|profile| profile.dedup_key() == key)
                {
                    self.connect();
                } else {
                    self.event(Level::Warn, Text::SelectedUnavailable);
                }
            }
        }
        if self
            .session
            .as_mut()
            .is_some_and(|session| !session.core.is_running())
        {
            changed = true;
            self.session = None;
            self.clear_observation();
            self.event(Level::Warn, Text::Exited);
        }
        if let Some(task) = finished(&mut self.observe) {
            if let Some((sample, connections)) = task.await.ok().flatten() {
                changed |= matches!(self.page, Page::Dashboard | Page::Connections);
                let now = Instant::now();
                if self.metrics_unavailable {
                    self.event(Level::Info, Text::MetricsRestored);
                    changed = true;
                }
                self.metrics_unavailable = false;
                self.speeds = self.sample.as_ref().map_or((None, None), |(at, previous)| {
                    rates(previous, &sample, now.duration_since(*at))
                });
                self.sample = Some((now, sample));
                self.connections = connections;
                if let (Some(up), Some(down)) = self.speeds {
                    if self.history.len() == 60 {
                        self.history.pop_front();
                    }
                    self.history.push_back((up, down));
                } else {
                    self.history.clear();
                }
            } else if !self.metrics_unavailable {
                changed = true;
                self.clear_observation();
                self.metrics_unavailable = true;
                self.event(Level::Warn, Text::MetricsUnavailable);
            }
        }
        if let Some(session) = &self.session
            && self.observe.is_none()
            && Instant::now() >= self.next_sample
        {
            self.next_sample = Instant::now() + Duration::from_secs(1);
            let metrics = session.metrics.clone();
            self.observe = Some(tokio::spawn(async move { metrics.observe().await.ok() }));
        }
        if let Some(task) = finished(&mut self.subscription) {
            changed = true;
            match task.await {
                Ok((store, result)) => {
                    if let Some(store) = store {
                        self.store = store;
                        self.profiles = self.store.all_servers();
                    }
                    match result {
                        Ok(message) => self.event(Level::Info, message),
                        Err(message) => self.event(Level::Error, message),
                    }
                }
                Err(_) => self.event(Level::Error, Text::SubFailed),
            }
        }
        if let Some(task) = finished(&mut self.latency) {
            changed = true;
            match task.await {
                Ok((id, Some(ms))) => {
                    self.latencies.insert(id, ms);
                    self.event(Level::Info, Text::ProbeDone);
                }
                Ok((id, None)) => {
                    self.latencies.remove(&id);
                    self.event(Level::Warn, Text::ProbeFailed);
                }
                Err(_) => self.event(Level::Warn, Text::ProbeFailed),
            }
        }
        if let Some(task) = finished(&mut self.files) {
            let result = task.await;
            if matches!(
                &self.dialog,
                Some(Dialog::Picker(Picker::Loading { path: Some(_) }))
            ) {
                changed = true;
                match result {
                    Ok((path, Ok(entries))) => {
                        self.dialog = Some(Dialog::Picker(Picker::Files {
                            table: initial_table(entries.len()),
                            path,
                            entries,
                        }))
                    }
                    _ => {
                        self.dialog = None;
                        self.event(Level::Error, Text::BrowseFailed);
                    }
                }
            }
        }
        if let Some(task) = finished(&mut self.processes) {
            let result = task.await;
            if matches!(
                &self.dialog,
                Some(Dialog::Picker(Picker::Loading { path: None }))
            ) {
                changed = true;
                match result {
                    Ok(Ok(entries)) => {
                        self.dialog = Some(Dialog::Picker(Picker::Processes {
                            table: initial_table(entries.len()),
                            entries,
                        }))
                    }
                    _ => {
                        self.dialog = None;
                        self.event(Level::Error, Text::ProcessFailed);
                    }
                }
            }
        }
        if changed {
            self.normalize_selection();
        }
        changed
    }
    pub async fn shutdown(&mut self) -> io::Result<()> {
        if let Some(task) = self.subscription.take() {
            task.abort();
        }
        if let Some(task) = self.latency.take() {
            task.abort();
        }
        if let Some(task) = self.files.take() {
            task.abort();
        }
        if let Some(task) = self.processes.take() {
            task.abort();
        }
        self.clear_observation();

        // A start request owns the service pipe until it resolves. Give it a
        // short grace period so a just-started tunnel can be stopped cleanly,
        // then abandon it: the process must not stay alive just because the
        // service is slow to answer.
        if let Some(mut task) = self.start.take() {
            tokio::select! {
                result = &mut task => {
                    if let Ok(Ok(session)) = result {
                        self.session = Some(session);
                    }
                }
                _ = tokio::time::sleep(SHUTDOWN_START_GRACE) => {
                    task.abort();
                    let _ = task.await;
                }
            }
        }

        self.disconnect();
        if let Some(task) = self.stop.take() {
            let mut task = task;
            tokio::select! {
                result = &mut task => {
                    match result {
                        Ok(true) => {}
                        Ok(false) => return Err(io::Error::other(self.t(Text::StopFailed))),
                        Err(error) => return Err(io::Error::other(error)),
                    }
                }
                _ = tokio::time::sleep(SHUTDOWN_STOP_TIMEOUT) => {
                    task.abort();
                    let _ = task.await;
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "VRT shutdown timed out; exiting and letting the service recover",
                    ));
                }
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
fn tun_error(error: &io::Error) -> Text {
    // Older installed services return text on the authenticated pipe. Map
    // known startup stages and never put arbitrary core output in the UI.
    let message = error.to_string();
    if message.starts_with("Full TUN conflicts")
        || message.starts_with("Windows selected another route")
    {
        return Text::RouteConflict;
    }
    if message.starts_with("installing DNS leak protection") {
        return Text::DnsGuardFailed;
    }
    if message.starts_with("sing-box.exe is missing") {
        return Text::ServiceCoreMissing;
    }
    if message.starts_with("invalid domain routing exceptions") {
        return Text::InvalidDomain;
    }
    if message.contains("config validation failed") {
        return Text::CoreRejected;
    }
    match error.kind() {
        io::ErrorKind::PermissionDenied => Text::ServiceDenied,
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => Text::ServiceTimeout,
        _ => Text::TunFailed,
    }
}

#[cfg(not(windows))]
fn tun_error(_: &io::Error) -> Text {
    Text::TunFailed
}

fn finished<T>(task: &mut Option<JoinHandle<T>>) -> Option<JoinHandle<T>> {
    if task.as_ref().is_some_and(JoinHandle::is_finished) {
        task.take()
    } else {
        None
    }
}
fn initial_table(len: usize) -> TableState {
    TableState::default().with_selected((len > 0).then_some(0))
}
fn move_selection(table: &mut TableState, len: usize, by: isize) {
    table.select((len > 0).then(|| {
        table
            .selected()
            .unwrap_or(0)
            .saturating_add_signed(by)
            .min(len - 1)
    }));
}
fn available_themes(storage: &Storage) -> Vec<Theme> {
    let mut themes = vrt_themes::builtin_themes();
    let dir = storage.themes_dir();
    let mut custom: Vec<_> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension()?.to_str()? != "json" {
                return None;
            }
            let name = path.file_stem()?.to_str()?;
            let mut theme = vrt_themes::load_theme(name, Some(&dir)).ok()?;
            theme.name = name.to_owned();
            Some(theme)
        })
        .collect();
    custom.sort_by(|a, b| a.display_name.cmp(&b.display_name));
    for theme in custom {
        if let Some(index) = themes.iter().position(|t| t.name == theme.name) {
            themes[index] = theme;
        } else {
            themes.push(theme);
        }
    }
    themes
}
