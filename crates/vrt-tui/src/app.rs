use std::{
    collections::{HashMap, VecDeque},
    io,
    path::PathBuf,
    time::{Duration, Instant},
};

use crate::ProcessInfo;
use chrono::{DateTime, Local};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::widgets::TableState;
use tokio::task::JoinHandle;
use vrt_config::{
    AppSettings, DnsMode, Language, RouteAction, RoutingMode, SplitMode, SplitRule, Storage,
};
#[cfg(target_os = "linux")]
use vrt_core::linux::apps::InstalledApp;
#[cfg(windows)]
use vrt_core::local_network;
use vrt_core::{
    BackendError, CoreManager, RunningCore,
    local_network::LocalNetwork,
    metrics::{ConnectionSnapshot, MetricsClient, TrafficSnapshot, rates},
    probe::{ProbeCache, ProbeResult, ProbeUpdate, Prober},
};
use vrt_protocols::{Protocol, ServerProfile};
use vrt_shell_windows::{Tray, TrayEvent, TrayLabels, TrayState};
use vrt_subscriptions::{
    SubscriptionFetcher, SubscriptionStore, fetch::FetchError, store::StoreError,
};
use vrt_themes::{Palette, Theme};

use crate::{
    flags::{self, FlagStyle},
    i18n::{self, Text},
    tray::badge_colors,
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
            Self::Split => {
                if cfg!(target_os = "linux") {
                    Text::SplitKeysLinux
                } else {
                    Text::SplitKeys
                }
            }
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

#[derive(Clone, Copy, PartialEq, Eq)]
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
    ProxyCheck,
    UdpCheck,
    CheckUrl,
    CheckTimeout,
    CheckParallel,
    TrayEnabled,
    TrayMinimize,
    TrayClose,
    Theme,
    Language,
    Flags,
}
impl Setting {
    pub const ALL: [Self; 21] = [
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
        Self::ProxyCheck,
        Self::UdpCheck,
        Self::CheckUrl,
        Self::CheckTimeout,
        Self::CheckParallel,
        Self::TrayEnabled,
        Self::TrayMinimize,
        Self::TrayClose,
        Self::Theme,
        Self::Language,
        Self::Flags,
    ];
    /// Settings shown by this edition. The notification area exists only in a
    /// Windows session, and Linux keeps private ranges direct unconditionally,
    /// so those settings are not presented on Linux.
    pub fn visible() -> impl Iterator<Item = Self> {
        Self::ALL
            .into_iter()
            .filter(|setting| cfg!(windows) || !setting.windows_only())
    }
    fn windows_only(self) -> bool {
        matches!(
            self,
            Self::TrayEnabled | Self::TrayMinimize | Self::TrayClose | Self::LocalBypass
        )
    }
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
            Self::ProxyCheck => Text::ProxyCheck,
            Self::UdpCheck => Text::UdpCheck,
            Self::CheckUrl => Text::CheckUrl,
            Self::CheckTimeout => Text::CheckTimeout,
            Self::CheckParallel => Text::CheckParallel,
            Self::TrayEnabled => Text::TrayEnabled,
            Self::TrayMinimize => Text::MinimizeToTray,
            Self::TrayClose => Text::CloseToTray,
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
    /// Theme selector: browses `App::themes` with live preview. `original`
    /// holds the saved theme name restored by Esc.
    ThemePicker(ThemePicker),
}

#[derive(Debug, Default)]
pub struct ThemePicker {
    pub table: TableState,
    pub query: String,
    pub original: String,
}

/// Case-insensitive name filter over the theme list: indexes into `themes`.
pub fn filtered_theme_rows(themes: &[Theme], query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    themes
        .iter()
        .enumerate()
        .filter(|(_, theme)| {
            query.is_empty()
                || theme.name.to_lowercase().contains(&query)
                || theme.display_name.to_lowercase().contains(&query)
        })
        .map(|(index, _)| index)
        .collect()
}
pub enum Picker {
    Loading {
        path: Option<PathBuf>,
    },
    #[cfg(target_os = "linux")]
    LoadingApps,
    Files {
        path: PathBuf,
        entries: Vec<FileEntry>,
        table: TableState,
    },
    Processes {
        entries: Vec<ProcessInfo>,
        table: TableState,
    },
    #[cfg(target_os = "linux")]
    Apps {
        entries: Vec<InstalledApp>,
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
    /// How Auto Server Select measured the chosen node, when it ran.
    pub auto: Option<(u64, vrt_core::auto_select::Basis)>,
    metrics: MetricsClient,
}
type Observation = (TrafficSnapshot, Option<Vec<ConnectionSnapshot>>);
type SubscriptionResult = (Option<SubscriptionStore>, Result<Text, Text>);
type FileResult = (PathBuf, io::Result<Vec<FileEntry>>);
/// A session plus the latency measurements taken while resolving it.
struct Started {
    session: Session,
    probes: HashMap<String, ProbeResult>,
}
type StartResult = Result<Started, Text>;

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
    /// Last measurement per profile, merged from the persisted cache.
    pub probes: HashMap<String, ProbeResult>,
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
    start: Option<JoinHandle<StartResult>>,
    stop: Option<JoinHandle<bool>>,
    reconnect_after_stop: Option<String>,
    observe: Option<JoinHandle<Option<Observation>>>,
    subscription: Option<JoinHandle<SubscriptionResult>>,
    probe: Option<JoinHandle<vrt_core::probe::Report>>,
    probe_updates: Option<tokio::sync::mpsc::UnboundedReceiver<ProbeUpdate>>,
    pub probe_progress: Option<(usize, usize)>,
    probe_cache: ProbeCache,
    tray: Option<Tray>,
    tray_events: Option<tokio::sync::mpsc::UnboundedReceiver<TrayEvent>>,
    /// Last state pushed to the tray, so an unchanged tick sends nothing.
    tray_pushed: Option<(TrayState, String)>,
    pub(crate) tray_hidden: bool,
    files: Option<JoinHandle<FileResult>>,
    processes: Option<JoinHandle<Result<Vec<ProcessInfo>, Text>>>,
    #[cfg(target_os = "linux")]
    applications: Option<JoinHandle<Result<Vec<InstalledApp>, Text>>>,
    next_sample: Instant,
    metrics_unavailable: bool,
    pub(crate) themes: Vec<Theme>,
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
        let probe_cache = ProbeCache::open(&storage);
        // Earlier measurements stay visible; the rows mark their own age.
        let probes = probe_cache.snapshot().clone();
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
            probes,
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
            probe: None,
            probe_updates: None,
            probe_progress: None,
            probe_cache,
            tray: None,
            tray_events: None,
            tray_pushed: None,
            tray_hidden: false,
            files: None,
            processes: None,
            #[cfg(target_os = "linux")]
            applications: None,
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
                        // Ranking follows proxy latency; TCP only when no proxy
                        // value exists for that node.
                        self.probes
                            .get(&profile.dedup_key())
                            .and_then(|result| result.rank_ms().or(result.tcp_ms))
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
            Page::Settings => Setting::visible().count(),
        }
    }
    pub fn set_page(&mut self, page: Page) {
        self.page = page;
        // Local network detection is a Windows adapter read. Linux keeps
        // private ranges direct without a catalog, so it has nothing to show.
        #[cfg(windows)]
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
        if let Some(Dialog::ThemePicker(picker)) = &mut self.dialog {
            let rows = filtered_theme_rows(&self.themes, &picker.query);
            move_selection(&mut picker.table, rows.len(), by);
            if let Some(selected) = picker.table.selected()
                && let Some(&index) = rows.get(selected)
            {
                self.theme = self.themes[index].clone();
            }
            return;
        }
        if let Some(Dialog::Picker(picker)) = &mut self.dialog {
            match picker {
                Picker::Files { entries, table, .. } => move_selection(table, entries.len(), by),
                Picker::Processes { entries, table } => move_selection(table, entries.len(), by),
                #[cfg(target_os = "linux")]
                Picker::Apps { entries, table } => move_selection(table, entries.len(), by),
                Picker::Loading { .. } => {}
                #[cfg(target_os = "linux")]
                Picker::LoadingApps => {}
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
    /// True while a latency check pass is running.
    pub fn is_checking(&self) -> bool {
        self.probe.is_some()
    }

    pub fn cycle_flag_style(&mut self) {
        self.set_flag_style(self.flag_style.next());
    }

    /// Open the theme selector on the saved theme. Arrow navigation previews
    /// instantly, Enter applies and saves, Esc restores `original`.
    pub fn open_theme_picker(&mut self) {
        let original = self.settings.theme.clone();
        let index = self
            .themes
            .iter()
            .position(|theme| theme.name == original)
            .unwrap_or(0);
        self.dialog = Some(Dialog::ThemePicker(ThemePicker {
            table: TableState::default().with_selected(Some(index)),
            query: String::new(),
            original,
        }));
    }

    /// Recompute the filtered list after a query change: clamp the selection
    /// and preview the theme under the cursor.
    fn theme_picker_filter(&mut self, picker: &mut ThemePicker) {
        let rows = filtered_theme_rows(&self.themes, &picker.query);
        let selected =
            (!rows.is_empty()).then(|| picker.table.selected().unwrap_or(0).min(rows.len() - 1));
        picker.table.select(selected);
        if let Some(selected) = selected
            && let Some(&index) = rows.get(selected)
        {
            self.theme = self.themes[index].clone();
        }
    }

    /// Restore the theme the selector was opened with (Esc, preview cancelled).
    fn restore_theme(&mut self, original: &str) {
        if self.theme.name == original {
            return;
        }
        self.theme = self
            .themes
            .iter()
            .find(|theme| theme.name == original)
            .cloned()
            .unwrap_or_else(|| {
                // The saved theme may come from user themes that are gone.
                vrt_themes::builtin_themes()
                    .into_iter()
                    .find(|theme| theme.name == "default")
                    .unwrap_or_else(|| self.themes[0].clone())
            });
        self.event(Level::Info, Text::ThemeRestored);
    }

    /// Localized tray strings built from the current language, session and theme.
    fn tray_labels(&self) -> TrayLabels {
        let server = self
            .session
            .as_ref()
            .map(|session| session.profile.name.clone())
            .or_else(|| self.selected_profile().map(|profile| profile.name.clone()));
        let active = match server {
            Some(name) => format!(
                "{}: {}",
                self.t(Text::TrayServer),
                flags::strip_emoji_flag(&name).trim()
            ),
            None => self.t(Text::TrayActiveNone).to_owned(),
        };
        let tooltip = format!("VRT Connect\n{active}\n{}", self.t(self.status()));
        TrayLabels {
            show: self.t(Text::TrayShow).to_owned(),
            connect: self.t(Text::Connect).to_owned(),
            disconnect: self.t(Text::Disconnect).to_owned(),
            active_server: active,
            exit: self.t(Text::TrayExit).to_owned(),
            tooltip,
        }
    }

    fn tray_state(&self) -> TrayState {
        match self.status() {
            Text::Online => TrayState::Online,
            Text::Starting => TrayState::Connecting,
            Text::Stopping => TrayState::Disconnecting,
            _ => TrayState::Offline,
        }
    }

    /// Start the notification-area icon. Called once before the first draw.
    /// The notification area only exists in a Windows desktop session, so on
    /// other platforms there is nothing to start and nothing to report.
    pub fn init_tray(&mut self) {
        #[cfg(windows)]
        {
            if !self.settings.tray_enabled || self.tray.is_some() {
                return;
            }
            match Tray::spawn(
                self.tray_labels(),
                badge_colors(&self.theme.palette),
                self.settings.tray_minimize_to_tray,
            ) {
                Ok((tray, events)) => {
                    match vrt_shell_windows::detect_terminal() {
                        Some(window) => tray.set_target(Some(window.raw())),
                        None => self.event(Level::Info, Text::TrayHostLimited),
                    }
                    self.tray_pushed = None;
                    self.tray = Some(tray);
                    self.tray_events = Some(events);
                }
                Err(error) => {
                    tracing::debug!(error = %error, "the notification area is unavailable");
                    self.event(Level::Warn, Text::TrayUnavailable);
                }
            }
        }
    }

    /// Hand the event stream to the caller's select loop.
    pub fn take_tray_events(&mut self) -> Option<tokio::sync::mpsc::UnboundedReceiver<TrayEvent>> {
        self.tray_events.take()
    }

    /// Push the session state to the icon. An unchanged tick sends nothing, so
    /// the tray costs nothing while the client is idle.
    pub fn sync_tray(&mut self) {
        if self.tray.is_none() {
            return;
        }
        let state = self.tray_state();
        let labels = self.tray_labels();
        let colors = badge_colors(&self.theme.palette);
        let minimize = self.settings.tray_minimize_to_tray;
        let signature = (state, labels.tooltip.clone());
        if self.tray_pushed.as_ref() == Some(&signature) {
            return;
        }
        if let Some(tray) = self.tray.as_ref() {
            tray.set_state(state);
            tray.set_labels(labels, colors);
            tray.set_minimize_to_tray(minimize);
        }
        self.tray_pushed = Some(signature);
    }

    /// Hide the terminal window. The VPN session and its core keep running.
    pub fn hide_to_tray(&mut self) -> bool {
        if self.tray.is_none() {
            self.event(Level::Warn, Text::TrayUnavailable);
            return false;
        }
        let hidden = self.tray.as_ref().is_some_and(|tray| tray.hide());
        if hidden {
            self.tray_hidden = true;
            self.event(Level::Info, Text::TrayHidden);
            return true;
        }
        // The window handle went away: re-detect before the next attempt.
        match vrt_shell_windows::detect_terminal() {
            Some(window) => {
                if let Some(tray) = self.tray.as_ref() {
                    tray.set_target(Some(window.raw()));
                }
            }
            None => self.event(Level::Warn, Text::TrayHostLimited),
        }
        false
    }

    pub fn show_from_tray(&mut self) {
        let shown = self.tray.as_ref().is_some_and(|tray| tray.show());
        if shown {
            self.tray_hidden = false;
        }
    }

    pub fn handle_tray_event(&mut self, event: TrayEvent) {
        match event {
            TrayEvent::Show => self.show_from_tray(),
            TrayEvent::ConnectToggle => {
                if self.session.is_some() {
                    self.disconnect();
                } else {
                    self.connect();
                }
            }
            // Exit always disconnects: the shutdown path restores the network.
            TrayEvent::Exit => {
                self.quit = true;
            }
            // Minimize-to-tray hid the window outside the TUI key path.
            TrayEvent::Hidden => self.tray_hidden = true,
        }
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
            self.event(
                Level::Info,
                if settings.proxy_latency_check {
                    Text::ProbeProxyStarted
                } else {
                    Text::AutoProbe
                },
            );
        }
        // The check reuses the latency cache so a node measured moments ago is
        // not probed again on every connect.
        let cache = self.probe_cache.clone_snapshot();
        let prober = Prober::from_manager(&self.manager, &settings);
        self.event(Level::Info, Text::Starting);
        self.start = Some(tokio::spawn(async move {
            let mut profile = profile;
            let mut auto: Option<(u64, vrt_core::auto_select::Basis)> = None;
            let mut probes = HashMap::new();
            if !auto_candidates.is_empty() {
                let mut store = ProbeCache::from_snapshot(cache);
                if let Some(selection) = vrt_core::auto_select::select(
                    &auto_candidates,
                    &prober,
                    &mut store,
                    prober.config.timeout,
                )
                .await
                {
                    auto = Some((selection.latency, selection.basis));
                    profile = selection.profile;
                }
                probes = store.into_entries();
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
                            vrt_core::split::SplitError::Ancestry(_) => {
                                if cfg!(target_os = "linux") {
                                    Text::ChildNoteLinux
                                } else {
                                    Text::ChildNote
                                }
                            }
                            vrt_core::split::SplitError::Path(_) => {
                                if cfg!(target_os = "linux") {
                                    Text::InvalidPathLinux
                                } else {
                                    Text::InvalidPath
                                }
                            }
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
                #[cfg(target_os = "linux")]
                {
                    if profile.tls.insecure {
                        return Err(Text::Insecure);
                    }
                    if settings.kill_switch {
                        return Err(Text::KillSwitchUnavailable);
                    }
                    RunningCore::start_linux_tun(&profile, &settings).await
                }
                #[cfg(not(any(windows, target_os = "linux")))]
                {
                    return Err(Text::TunUnavailable);
                }
            } else {
                let dns = if settings.dns_mode == DnsMode::System {
                    #[cfg(target_os = "linux")]
                    let servers =
                        vrt_core::linux::system_dns_servers().map_err(|_| Text::StartFailed)?;
                    #[cfg(not(target_os = "linux"))]
                    let servers =
                        vrt_network_windows::system_dns_servers().map_err(|_| Text::StartFailed)?;
                    servers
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
                #[cfg(target_os = "linux")]
                let endpoint = format!("TUN · #{index} · DNS → DoH");
                #[cfg(not(target_os = "linux"))]
                let endpoint = format!("Wintun · #{index}");
                endpoint
            } else {
                format!(
                    "SOCKS 127.0.0.1:{}   HTTP 127.0.0.1:{}",
                    settings.local_socks_port, settings.local_http_port
                )
            };
            let unit = if settings.language == Language::Ru {
                "мс"
            } else {
                "ms"
            };
            let endpoint = match auto {
                Some((ms, basis)) => {
                    // Technical unit labels only: never present a TCP ping as a
                    // proxy result.
                    let source = match basis {
                        vrt_core::auto_select::Basis::ProxyMeasured => "proxy",
                        vrt_core::auto_select::Basis::ProxyCached => "proxy · cache",
                        vrt_core::auto_select::Basis::TcpFallback => "TCP",
                    };
                    format!("{} · {ms} {unit} · {source} · {endpoint}", profile.name)
                }
                None => endpoint,
            };
            Ok(Started {
                session: Session {
                    core,
                    profile,
                    mode,
                    started: Instant::now(),
                    endpoint,
                    auto,
                    metrics,
                },
                probes,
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
                if let Ok(Ok(started)) = starting.await {
                    started.session.core.stop().await.is_ok()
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
    /// Check the selected profile through an isolated proxy.
    fn probe(&mut self) {
        let profile = if self.page == Page::Profiles {
            self.row_profile()
        } else {
            self.session
                .as_ref()
                .map(|session| &session.profile)
                .or_else(|| self.selected_profile())
        };
        let Some(profile) = profile.cloned() else {
            self.event(Level::Warn, Text::NoProfiles);
            return;
        };
        self.start_probe(vec![profile], Text::ProbeProxyStarted);
    }
    /// Check every profile listed on the Profiles page.
    fn probe_visible(&mut self) {
        let targets: Vec<ServerProfile> = self
            .profile_rows()
            .into_iter()
            .filter_map(|row| match row {
                ProfileRow::Server(index) => self.profiles.get(index).cloned(),
                ProfileRow::Group(_) => None,
            })
            .collect();
        self.start_probe(targets, Text::ProbeBatchStarted);
    }
    fn start_probe(&mut self, targets: Vec<ServerProfile>, started: Text) {
        if self.is_checking() {
            self.event(Level::Warn, Text::Busy);
            return;
        }
        if targets.is_empty() {
            self.event(Level::Warn, Text::NoProfiles);
            return;
        }
        let prober = Prober::from_manager(&self.manager, &self.settings);
        if prober.config.fell_back_to_default(&self.settings) {
            self.event(Level::Warn, Text::UrlInvalid);
        }
        let total = targets.len();
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        self.probe_updates = Some(receiver);
        self.probe_progress = Some((0, total));
        self.event(Level::Info, started);
        self.probe = Some(tokio::spawn(async move {
            prober.run_with_sink(&targets, Some(&sender)).await
        }));
    }
    pub async fn tick(&mut self) -> bool {
        let mut changed = false;
        if let Some(task) = finished(&mut self.start) {
            changed = true;
            match task.await.unwrap_or(Err(Text::StartFailed)) {
                Ok(started) => {
                    let Started { session, probes } = started;
                    for (id, result) in probes {
                        self.probe_cache.record(&id, &result);
                        self.probes.insert(id, result);
                    }
                    // The basis of an automatic choice is reported, not hidden.
                    match session.auto {
                        Some((_, vrt_core::auto_select::Basis::ProxyMeasured)) => {
                            self.event(Level::Info, Text::AutoViaProxy)
                        }
                        Some((_, vrt_core::auto_select::Basis::ProxyCached)) => {
                            self.event(Level::Info, Text::AutoViaCache)
                        }
                        Some((_, vrt_core::auto_select::Basis::TcpFallback)) => {
                            self.event(Level::Warn, Text::AutoViaTcp)
                        }
                        None => {}
                    }
                    let _ = self.probe_cache.flush();
                    self.next_sample = Instant::now();
                    let message = Text::Connected;
                    self.session = Some(session);
                    self.event(Level::Info, message);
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
        // Streamed results update the rows while the check is still running.
        if let Some(receiver) = self.probe_updates.as_mut() {
            let mut applied = false;
            while let Ok(update) = receiver.try_recv() {
                applied = true;
                match update {
                    ProbeUpdate::Measured(id, result) => {
                        self.probe_cache.record(&id, &result);
                        self.probes.insert(id, result);
                    }
                    ProbeUpdate::Progress { done, total } => {
                        self.probe_progress = Some((done, total));
                    }
                }
            }
            changed |= applied;
        }
        if let Some(task) = finished(&mut self.probe) {
            changed = true;
            self.probe_updates = None;
            self.probe_progress = None;
            match task.await {
                Ok(report) => {
                    self.probe_cache.merge_report(&report);
                    for (id, result) in &report.results {
                        self.probes.insert(id.clone(), result.clone());
                    }
                    if let Err(error) = self.probe_cache.flush() {
                        tracing::warn!(error = %error, "the latency cache could not be saved");
                    }
                    if report.proxy_measured > 0 {
                        self.event(Level::Info, Text::ProbeProxyDone);
                    } else {
                        self.event(Level::Warn, Text::ProbeProxyFailed);
                    }
                }
                Err(_) => self.event(Level::Warn, Text::ProbeProxyFailed),
            }
        }
        self.sync_tray();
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
        #[cfg(target_os = "linux")]
        if let Some(task) = finished(&mut self.applications) {
            let result = task.await;
            if matches!(&self.dialog, Some(Dialog::Picker(Picker::LoadingApps))) {
                changed = true;
                match result {
                    Ok(Ok(entries)) => {
                        self.dialog = Some(Dialog::Picker(Picker::Apps {
                            table: initial_table(entries.len()),
                            entries,
                        }))
                    }
                    _ => {
                        self.dialog = None;
                        self.event(Level::Error, Text::ApplicationsFailed);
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
        if let Some(task) = self.probe.take() {
            task.abort();
        }
        self.probe_updates = None;
        self.probe_progress = None;
        if let Err(error) = self.probe_cache.flush() {
            tracing::warn!(error = %error, "the latency cache could not be saved");
        }
        if let Some(task) = self.files.take() {
            task.abort();
        }
        if let Some(task) = self.processes.take() {
            task.abort();
        }
        #[cfg(target_os = "linux")]
        if let Some(task) = self.applications.take() {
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
                    if let Ok(Ok(started)) = result {
                        self.session = Some(started.session);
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
        // Bring the terminal window back before the icon disappears, so the
        // user is never left with a hidden window and no way to reach it.
        self.show_from_tray();
        if let Some(mut tray) = self.tray.take() {
            tray.shutdown();
        }
        self.tray_events = None;
        self.tray_pushed = None;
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

#[cfg(target_os = "linux")]
fn tun_error(error: &io::Error) -> Text {
    match error.kind() {
        io::ErrorKind::PermissionDenied => Text::ServiceDenied,
        io::ErrorKind::NotFound => Text::ServiceInactive,
        io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput => Text::TunLinuxSettings,
        _ => Text::TunLinuxFailed,
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn tun_error(_: &io::Error) -> Text {
    Text::TunUnavailable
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
