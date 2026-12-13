use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Alignment, Constraint as C, Layout, Rect},
    style::{Color, Modifier, Style},
    symbols::Marker,
    text::{Line, Span},
    widgets::{
        Axis, Block, BorderType, Borders, Cell, Chart, Clear, Dataset, GraphType, Paragraph, Row,
        Table, TableState, Wrap,
    },
};
use std::time::Duration;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;
use vrt_config::{RouteAction, SplitMode};
use vrt_core::probe::state_name;
use vrt_themes::Rgb;

use crate::{
    app::{self, App, Confirm, Dialog, InputKind, Level, Page, Picker, ProfileRow, Setting},
    flags,
    i18n::Text,
};

const LOGO: &str = include_str!("../../../assets/ascii/vrt.txt");

#[derive(Clone, Copy)]
pub enum Target {
    Page(Page),
    Row(usize),
    Group(usize),
    DialogRow(usize),
    Connect,
    Disconnect,
    Accept,
    Cancel,
}

#[derive(Default)]
pub struct Hits(Vec<(Rect, Target)>, pub(crate) Vec<flags::Placement>);
impl Hits {
    fn add_flag(&mut self, frame: &mut Frame<'_>, x: u16, y: u16, code: &'static str) {
        if let Some(cell) = frame.buffer_mut().cell((x, y)) {
            let style = Style::new()
                .fg(cell.fg)
                .bg(cell.bg)
                .add_modifier(cell.modifier);
            self.1.push(flags::Placement { x, y, code, style });
        }
    }

    fn add(&mut self, region: Rect, hit: Target) {
        if !region.is_empty() {
            self.0.push((region, hit));
        }
    }
    pub fn at(&self, x: u16, y: u16) -> Option<Target> {
        self.0
            .iter()
            .rev()
            .find(|(area, _)| area.contains((x, y).into()))
            .map(|(_, hit)| *hit)
    }
}

/// Localized label for a probe state tag produced by vrt-core. The tags stay in
/// the core, the wording stays in the i18n table.
fn probe_state_text(tag: &str) -> Text {
    match tag {
        "ok" => Text::ProbeProxyDone,
        "timeout" => Text::ProbeTimeout,
        "tcp-only" => Text::ProbeTcpOnly,
        "no-core" | "insecure" | "invalid-url" | "unavailable" => Text::ProbeUnavailable,
        _ => Text::Na,
    }
}

#[derive(Clone, Copy)]
struct Colors {
    base: Style,
    surface: Style,
    text: Color,
    muted: Color,
    accent: Color,
    ok: Color,
    warn: Color,
    error: Color,
    reduced: bool,
}
impl Colors {
    /// Theme color honoring the reduced-colors (256-color) setting.
    fn color(&self, rgb: Rgb) -> Color {
        if self.reduced {
            Color::Indexed(vrt_themes::rgb_to_ansi256(rgb))
        } else {
            Color::Rgb(rgb.0, rgb.1, rgb.2)
        }
    }
    fn new(app: &App) -> Self {
        let p = app.palette();
        let reduced = app.settings.reduced_colors;
        let color = |Rgb(r, g, b)| {
            if reduced {
                Color::Indexed(vrt_themes::rgb_to_ansi256(Rgb(r, g, b)))
            } else {
                Color::Rgb(r, g, b)
            }
        };
        Self {
            base: Style::default().fg(color(p.text)).bg(color(p.background)),
            surface: Style::default().fg(color(p.text)).bg(color(p.surface)),
            text: color(p.text),
            muted: color(p.muted),
            accent: color(p.accent),
            ok: color(p.success),
            warn: color(p.warning),
            error: color(p.error),
            reduced,
        }
    }
    fn level(self, level: Level) -> Color {
        match level {
            Level::Info => self.accent,
            Level::Warn => self.warn,
            Level::Error => self.error,
        }
    }
    fn select(self) -> Style {
        self.surface.fg(self.accent).add_modifier(Modifier::BOLD)
    }
    fn border(self) -> Style {
        Style::default().fg(self.muted)
    }
    fn label(self) -> Style {
        Style::default().fg(self.muted)
    }
    fn value(self) -> Style {
        Style::default().fg(self.text)
    }
}

pub fn draw(frame: &mut Frame<'_>, app: &mut App) -> Hits {
    let mut hits = Hits::default();
    let area = frame.area();
    let c = Colors::new(app);
    frame.render_widget(Block::default().style(c.base), area);
    if area.width < 38 || area.height < 12 {
        frame.render_widget(
            Paragraph::new(app.t(Text::Small))
                .style(c.base)
                .wrap(Wrap { trim: true }),
            area,
        );
        return hits;
    }
    let sidebar = area.width >= 105;
    let logo = area.height >= 25 && area.width >= 66;
    let tall = area.height >= 18;
    let [header, middle, footer] = Layout::vertical([
        C::Length(if logo { 9 } else { 2 }),
        C::Min(2),
        C::Length(if tall { 3 } else { 2 }),
    ])
    .areas(area);
    header_bar(frame, header, app, c, logo);
    let main = if sidebar {
        let [nav, main] = Layout::horizontal([C::Length(24), C::Min(1)]).areas(middle);
        side_nav(frame, nav, app, c, &mut hits);
        main
    } else {
        let [nav, main] = Layout::vertical([C::Length(2), C::Min(1)]).areas(middle);
        tab_nav(frame, nav, app, c, &mut hits);
        main
    };
    let block = Block::bordered()
        .border_type(BorderType::Plain)
        .border_style(c.border())
        .title(Line::styled(
            format!(" {} ", app.t(app.page.title())),
            Style::default().fg(c.accent).add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(main);
    frame.render_widget(block, main);
    if !inner.is_empty() {
        match app.page {
            Page::Dashboard => dashboard(frame, inner, app, c, &mut hits),
            _ => data_page(frame, inner, app, c, &mut hits),
        }
    }
    footer_bar(frame, footer, app, c, tall);
    if app.dialog.is_some() {
        hits = Hits::default();
        modal(frame, area, app, c, &mut hits);
    }
    hits
}

fn header_bar(frame: &mut Frame<'_>, area: Rect, app: &App, c: Colors, logo: bool) {
    let block = Block::default()
        .borders(Borders::BOTTOM)
        .border_style(c.border());
    let inside = block.inner(area);
    frame.render_widget(block, area);
    let [body, status] = Layout::horizontal([C::Min(1), C::Length(18)]).areas(inside);
    let headline = Span::styled(
        "VRT Connect",
        Style::default().fg(c.text).add_modifier(Modifier::BOLD),
    );
    if logo {
        let mut lines = Vec::with_capacity(8);
        for line in LOGO.trim_end().lines() {
            lines.push(Line::styled(line.to_owned(), Style::default().fg(c.accent)));
        }
        lines.push(Line::styled("Vector Runtime Technologies", c.label()));
        lines.push(Line::styled("BEYOND THE INTERFACE", c.label()));
        frame.render_widget(Paragraph::new(lines), body);
    } else {
        frame.render_widget(
            Paragraph::new(Line::from(vec![Span::raw(" "), headline])),
            body,
        );
    }
    let style = match app.status() {
        Text::Online => Style::default().fg(c.ok),
        Text::Starting | Text::Stopping => Style::default().fg(c.warn),
        _ => c.label(),
    };
    frame.render_widget(
        Paragraph::new(format!("{} ", app.t(app.status())))
            .style(style)
            .alignment(Alignment::Right),
        status,
    );
}

fn side_nav(frame: &mut Frame<'_>, area: Rect, app: &App, c: Colors, hits: &mut Hits) {
    for (row, page) in Page::ALL.into_iter().enumerate() {
        let y = area.y + row as u16;
        if y >= area.bottom() {
            break;
        }
        let region = Rect::new(area.x, y, area.width.saturating_sub(1), 1);
        let selected = page == app.page;
        let text = format!(
            "{}{}  {}",
            if selected { "▏" } else { " " },
            row + 1,
            app.t(page.title())
        );
        frame.render_widget(
            Paragraph::new(text).style(if selected { c.select() } else { c.label() }),
            region,
        );
        hits.add(region, Target::Page(page));
    }
}

fn short(page: Page) -> Text {
    match page {
        Page::Dashboard => Text::DashboardShort,
        Page::Profiles => Text::ProfilesShort,
        Page::Subscriptions => Text::SubsShort,
        Page::Split => Text::SplitShort,
        Page::Connections => Text::ConnectionsShort,
        Page::Logs => Text::LogsShort,
        Page::Settings => Text::SettingsShort,
    }
}
fn tab_nav(frame: &mut Frame<'_>, area: Rect, app: &App, c: Colors, hits: &mut Hits) {
    for (index, page) in Page::ALL.into_iter().enumerate() {
        let (row, col, width) = if index < 4 {
            (0, index as u16, area.width / 4)
        } else {
            (1, (index - 4) as u16, area.width / 3)
        };
        let bounds = Rect::new(area.x + width * col, area.y + row, width, 1);
        let label = format!("{} {}", index + 1, app.t(short(page)));
        frame.render_widget(
            Paragraph::new(label).style(if page == app.page {
                c.select()
            } else {
                c.label()
            }),
            bounds,
        );
        hits.add(bounds, Target::Page(page));
    }
}

fn footer_bar(frame: &mut Frame<'_>, area: Rect, app: &App, c: Colors, tall: bool) {
    const VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));
    let message = app.notice.map_or_else(
        || Line::styled(app.t(Text::GlobalKeys), c.label()),
        |(level, message)| Line::styled(app.t(message), Style::default().fg(c.level(level))),
    );
    let line = |y| Rect::new(area.x, y, area.width, 1);
    let base = if app.page == Page::Split && app.split_domains {
        Text::DomainKeys
    } else {
        app.page.keys()
    };
    // The notification-area tray exists only in the Windows session.
    let keys = if cfg!(windows) {
        format!("{}   {}", app.t(base), app.t(Text::TrayKey))
    } else {
        app.t(base).to_owned()
    };
    frame.render_widget(
        Paragraph::new(keys).style(Style::default().fg(c.accent)),
        line(area.y),
    );
    let [left, version] = Layout::horizontal([C::Min(0), C::Length(VERSION.len() as u16 + 2)])
        .areas(line(area.bottom() - 1));
    if tall {
        frame.render_widget(Paragraph::new(message), line(area.y + 1));
        if app.notice.is_some() {
            frame.render_widget(
                Paragraph::new(app.t(Text::GlobalKeys)).style(c.label()),
                left,
            );
        }
    } else {
        frame.render_widget(Paragraph::new(message), left);
    }
    frame.render_widget(
        Paragraph::new(format!("{VERSION} "))
            .style(c.label())
            .alignment(Alignment::Right),
        version,
    );
}

fn dashboard(frame: &mut Frame<'_>, area: Rect, app: &App, c: Colors, hits: &mut Hits) {
    let wide = area.width >= 65;
    let [summary, data, graph] = Layout::vertical([
        C::Length(if wide { 4 } else { 3 }),
        C::Length(if wide { 4 } else { 3 }),
        C::Min(0),
    ])
    .areas(area);
    let [about, control] =
        Layout::horizontal([C::Min(1), C::Length(if wide { 19 } else { 15 })]).areas(summary);
    let [flag_area, about] = Layout::horizontal([C::Length(flags::COLUMN), C::Min(1)]).areas(about);
    let active = app.session.as_ref();
    let profile = active
        .map(|session| &session.profile)
        .or_else(|| app.selected_profile());
    let name = profile
        .map(|p| visible(&flags::strip_emoji_flag(&p.name)))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| app.t(Text::Na).into());
    let country = profile.and_then(|p| flags::country_code(p.country_hint.as_deref(), &p.name));
    let flag_style = app.rendered_flag_style();
    frame.render_widget(
        Paragraph::new(profile.map_or_else(Vec::new, |_| {
            vec![flags::line(flag_style, country, c.muted)]
        })),
        flag_area,
    );
    if flag_style == flags::FlagStyle::Image
        && flag_area.width == flags::COLUMN
        && !flag_area.is_empty()
        && let Some(code) = country
    {
        hits.add_flag(frame, flag_area.x, flag_area.y, code);
    }
    let protocol = profile
        .map(|p| p.protocol.as_str())
        .unwrap_or_else(|| app.t(Text::Na));
    let core = active
        .map(|session| session.core.kind.as_str())
        .unwrap_or_else(|| app.t(Text::Na));
    let mode = app::mode_name(
        app,
        active.map_or(app.settings.routing_mode, |session| session.mode),
    );
    let mut headline = vec![
        Line::from(vec![
            Span::styled(format!(" {}  ", app.t(Text::Server)), c.label()),
            Span::styled(
                name,
                Style::default().fg(c.accent).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::styled(format!(" {protocol}  /  {core}  /  {mode}"), c.value()),
    ];
    if let Some(session) = active {
        headline.push(Line::styled(format!(" {}", session.endpoint), c.label()));
    }
    frame.render_widget(Paragraph::new(headline), about);
    let (key, target, enabled) = match app.status() {
        Text::Online => (Text::Disconnect, Target::Disconnect, true),
        Text::Starting => (Text::Cancel, Target::Disconnect, true),
        Text::Offline => (Text::Connect, Target::Connect, profile.is_some()),
        status => (status, Target::Connect, false),
    };
    let button = Rect::new(control.x, control.y, control.width, control.height.min(3));
    frame.render_widget(
        Paragraph::new(app.t(key))
            .alignment(Alignment::Center)
            .style(if enabled {
                c.select()
            } else {
                c.surface.fg(c.muted)
            })
            .block(Block::bordered().border_style(if enabled {
                Style::default().fg(c.accent)
            } else {
                c.border()
            })),
        button,
    );
    if enabled {
        hits.add(button, target);
    }
    let totals = app.sample.as_ref().map(|(_, sample)| sample);
    let speed = |value: Option<f64>| {
        value
            .map(|n| format!("{}/s", bytes(n as u64)))
            .unwrap_or_else(|| app.t(Text::Na).into())
    };
    let measured = profile.and_then(|p| app.probes.get(&p.dedup_key()));
    let ttl = Duration::from_secs(app.settings.probe_cache_ttl_secs);
    let value = |column: Option<u64>, fresh: bool| match (column, fresh) {
        (Some(ms), true) => format!("{ms} ms"),
        // Out of date numbers are shown muted elsewhere; here they read as N/A.
        _ if measured.is_some_and(|result| result.is_timeout()) => {
            app.t(Text::ProbeTimeout).to_owned()
        }
        _ if measured.is_some_and(|result| result.error.is_some()) => {
            app.t(Text::ProbeUnavailable).to_owned()
        }
        _ => app.t(Text::Na).into(),
    };
    let values = [
        (Text::Download, speed(app.speeds.1)),
        (Text::Upload, speed(app.speeds.0)),
        (
            Text::Latency,
            value(
                measured
                    .filter(|result| result.tcp_fresh(ttl))
                    .and_then(|result| result.tcp_ms),
                true,
            ),
        ),
        (
            Text::ProxyLatency,
            value(
                measured
                    .filter(|result| result.proxy_fresh(ttl))
                    .and_then(|result| result.proxy_ms),
                true,
            ),
        ),
        (
            Text::Memory,
            amount(totals.and_then(|sample| sample.memory_bytes), app),
        ),
        (
            Text::Uptime,
            active
                .map(|session| {
                    let s = session.started.elapsed().as_secs();
                    format!("{:02}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
                })
                .unwrap_or_else(|| app.t(Text::Na).into()),
        ),
        (
            Text::Connections,
            totals
                .and_then(|sample| sample.active_connections)
                .map_or_else(|| app.t(Text::Na).into(), |n| n.to_string()),
        ),
    ];
    let groups = if wide { 3 } else { 2 };
    let stride = data.width / groups;
    for (i, (title, value)) in values.into_iter().enumerate() {
        let x = data.x + (i as u16 % groups) * stride;
        let y = data.y + (i as u16 / groups) * if wide { 2 } else { 1 };
        if y >= data.bottom() {
            break;
        }
        let cell = Rect::new(x, y, stride, if wide { 2 } else { 1 });
        let label = Span::styled(format!(" {} ", app.t(title)), c.label());
        let value = Span::styled(value, c.value().add_modifier(Modifier::BOLD));
        let lines = if wide {
            vec![Line::from(label), Line::from(vec![Span::raw(" "), value])]
        } else {
            vec![Line::from(vec![label, value])]
        };
        frame.render_widget(Paragraph::new(lines), cell);
    }
    if !graph.is_empty() {
        let [caption, plot] = Layout::vertical([C::Length(1), C::Min(0)]).areas(graph);
        let label = Line::from(vec![
            Span::styled(
                format!(" {} · {}   ", app.t(Text::Traffic), app.t(Text::Total)),
                c.label(),
            ),
            Span::styled(
                format!(
                    "↓ {}   ",
                    amount(totals.and_then(|m| m.download_total), app)
                ),
                Style::default().fg(c.accent),
            ),
            Span::styled(
                format!("↑ {}", amount(totals.and_then(|m| m.upload_total), app)),
                Style::default().fg(c.warn),
            ),
        ]);
        frame.render_widget(Paragraph::new(label), caption);
        if plot.height < 3 || app.history.len() < 2 {
            if !plot.is_empty() {
                frame.render_widget(
                    Paragraph::new(if active.is_some() {
                        app.t(Text::Waiting)
                    } else {
                        app.t(Text::Unavailable)
                    })
                    .style(c.label()),
                    plot,
                );
            }
        } else {
            let down: Vec<_> = app
                .history
                .iter()
                .enumerate()
                .map(|(i, p)| (i as f64, p.1))
                .collect();
            let up: Vec<_> = app
                .history
                .iter()
                .enumerate()
                .map(|(i, p)| (i as f64, p.0))
                .collect();
            let max = app
                .history
                .iter()
                .fold(1.0_f64, |max, (up, down)| max.max(*up).max(*down))
                * 1.08;
            let data = vec![
                Dataset::default()
                    .marker(Marker::Braille)
                    .graph_type(GraphType::Line)
                    .style(Style::default().fg(c.accent))
                    .data(&down),
                Dataset::default()
                    .marker(Marker::Braille)
                    .graph_type(GraphType::Line)
                    .style(Style::default().fg(c.warn))
                    .data(&up),
            ];
            frame.render_widget(
                Chart::new(data)
                    .x_axis(
                        Axis::default()
                            .style(c.border())
                            .bounds([0., (app.history.len() - 1) as f64]),
                    )
                    .y_axis(
                        Axis::default()
                            .style(c.border())
                            .bounds([0., max])
                            .labels(vec![
                                Line::from("0"),
                                Line::from(format!("{}/s", bytes(max as u64))),
                            ]),
                    ),
                plot,
            );
        }
    }
}

struct Data {
    heading: Vec<Line<'static>>,
    header: Vec<&'static str>,
    widths: Vec<C>,
    rows: Vec<Row<'static>>,
    row_targets: Option<Vec<(Target, Option<&'static str>)>>,
    first_profile_row: usize,
    empty: Option<Text>,
    details: Option<String>,
}

fn data_page(frame: &mut Frame<'_>, area: Rect, app: &mut App, c: Colors, hits: &mut Hits) {
    if app.page != Page::Profiles {
        app.normalize_selection();
    }
    let mut data = page_data(app, area, c);
    let has_details = data.details.is_some() && area.height >= 5;
    let [heading, table, details] = Layout::vertical([
        C::Length((data.heading.len() as u16).min(area.height.saturating_sub(2))),
        C::Min(0),
        C::Length(u16::from(has_details)),
    ])
    .areas(area);
    if !heading.is_empty() {
        frame.render_widget(Paragraph::new(data.heading).style(c.label()), heading);
    }
    if data.rows.is_empty() {
        if app.page == Page::Profiles {
            app.tables[Page::Profiles.index()].select(None);
        }
        frame.render_widget(
            Paragraph::new(app.t(data.empty.unwrap_or(Text::NoMatches)))
                .style(c.label())
                .wrap(Wrap { trim: true }),
            table,
        );
    } else {
        let count = data.rows.len();
        let row_targets = data.row_targets.take();
        let state = &mut app.tables[app.page.index()];
        let mut local = TableState::default();
        let state = if row_targets.is_some() {
            let first = data.first_profile_row;
            let selected = state
                .selected()
                .unwrap_or(first)
                .clamp(first, first + count - 1);
            *state.offset_mut() = first;
            state.select(Some(selected));
            local.select(Some(selected - first));
            &mut local
        } else {
            state
        };
        render_table(
            frame,
            table,
            TableSpec {
                header: data.header,
                widths: data.widths,
                rows: data.rows,
                highlight: if row_targets.is_some() {
                    Style::default()
                } else {
                    c.select()
                },
            },
            c,
            state,
        );
        if let Some(targets) = row_targets {
            for (y, (target, country)) in (1..table.height).zip(targets) {
                hits.add(Rect::new(table.x, table.y + y, table.width, 1), target);
                if let Some(country) = country {
                    // The table's one-cell selection gutter precedes the flag column.
                    hits.add_flag(frame, table.x + 1, table.y + y, country);
                }
            }
        } else {
            table_hits(hits, table, state.offset(), count, false);
        }
    }
    if has_details && let Some(details_line) = data.details {
        frame.render_widget(Paragraph::new(details_line).style(c.label()), details);
    }
}

fn page_data(app: &App, area: Rect, c: Colors) -> Data {
    let t = |text| app.t(text);
    let state = &app.tables[app.page.index()];
    let selected = state.selected().unwrap_or(0);
    let width = area.width;
    let compact = width < 77;
    let mut data = Data {
        heading: Vec::new(),
        header: Vec::new(),
        widths: Vec::new(),
        rows: Vec::new(),
        row_targets: None,
        first_profile_row: 0,
        empty: None,
        details: None,
    };
    match app.page {
        Page::Profiles => {
            let flag_style = app.rendered_flag_style();
            let filter = app
                .profile_filter
                .map(|protocol| protocol.as_str())
                .unwrap_or_else(|| t(Text::All));
            data.heading = vec![Line::from(format!(
                " {} {}   {} {}   {} {}{}",
                t(Text::Search),
                search_text(&app.profile_search),
                t(Text::Protocol),
                filter,
                t(Text::Sort),
                t(app.sort.title()),
                if cfg!(feature = "terminal-preview") {
                    let style = app.rendered_flag_style();
                    if style == app.flag_style {
                        format!("   Flags {}", style.label())
                    } else {
                        format!("   Flags {}/{}", app.flag_style.label(), style.label())
                    }
                } else {
                    String::new()
                }
            ))];
            let latency_width = if compact { 7 } else { 11 };
            let proxy_width = if compact { 8 } else { 15 };
            data.header = vec![
                "",
                t(Text::Server),
                t(Text::Protocol),
                t(Text::Latency),
                t(Text::ProxyLatency),
            ];
            data.widths = vec![
                C::Length(flags::COLUMN),
                C::Min(8),
                C::Length(if compact { 10 } else { 14 }),
                C::Length(latency_width),
                C::Length(proxy_width),
            ];
            let progress = app
                .probe_progress
                .map(|(done, total)| format!(" · {done}/{total}"))
                .unwrap_or_default();
            let active = app.selected_profile().map(|p| p.dedup_key());
            let groups = app.profile_groups();
            let rows = App::rows_for_groups(&groups);
            let selected = selected.min(rows.len().saturating_sub(1));
            let capacity =
                usize::from(area.height.saturating_sub(2 + u16::from(area.height >= 5))).max(1);
            // Convert only visible rows to Ratatui cells. Mouse targets keep global indexes.
            let first = state
                .offset()
                .min(selected)
                .max((selected + 1).saturating_sub(capacity))
                .min(rows.len().saturating_sub(capacity));
            data.first_profile_row = first;
            data.row_targets = Some(Vec::with_capacity(capacity));
            for (row, item) in rows.into_iter().enumerate().skip(first).take(capacity) {
                // Apply selection before rendering cells so the flag retains its own colors.
                let row_style = if row == selected {
                    c.select()
                } else {
                    Style::default()
                };
                match item {
                    ProfileRow::Group(group_index) => {
                        let group = &groups[group_index];
                        let marker = if group.collapsed { "▸" } else { "▾" };
                        let title = visible(&group.title);
                        if row == selected {
                            data.details = Some(format!(
                                " {}  ·  {} {}{progress}",
                                title,
                                group.servers.len(),
                                t(Text::Count)
                            ));
                        }
                        data.rows.push(
                            Row::new(vec![
                                Cell::from(marker).style(Style::default().fg(c.accent)),
                                Cell::from(format!(
                                    "{} ({}){}",
                                    title,
                                    group.servers.len(),
                                    if group.active { "  ●" } else { "" }
                                ))
                                .style(Style::default().fg(c.accent)),
                                Cell::from(""),
                                Cell::from(""),
                                Cell::from(""),
                            ])
                            .height(1)
                            .style(row_style),
                        );
                        data.row_targets
                            .as_mut()
                            .expect("profile targets")
                            .push((Target::Group(group_index), None));
                    }
                    ProfileRow::Server(index) => {
                        let p = &app.profiles[index];
                        let id = p.dedup_key();
                        let on = active.as_ref() == Some(&id);
                        let measured = app.probes.get(&id);
                        let ttl = Duration::from_secs(app.settings.probe_cache_ttl_secs);
                        let cell = |value: Option<u64>, fresh: bool| -> (String, Style) {
                            match (value, fresh) {
                                (Some(ms), true) => {
                                    (format!("{ms} ms"), Style::default().fg(c.text))
                                }
                                // A value outside its lifetime is marked, not hidden.
                                (Some(ms), false) => {
                                    (format!("{ms} ms"), Style::default().fg(c.muted))
                                }
                                (None, _) if measured.is_some_and(|r| r.is_timeout()) => (
                                    t(Text::ProbeTimeout).to_owned(),
                                    Style::default().fg(c.warn),
                                ),
                                (None, _) if measured.is_some_and(|r| r.error.is_some()) => (
                                    t(Text::ProbeUnavailable).to_owned(),
                                    Style::default().fg(c.muted),
                                ),
                                (None, _) => (t(Text::Na).to_owned(), Style::default().fg(c.muted)),
                            }
                        };
                        let tcp = measured.filter(|result| result.tcp_fresh(ttl));
                        let proxy = measured.filter(|result| result.proxy_fresh(ttl));
                        let (tcp_text, tcp_style) = cell(tcp.and_then(|r| r.tcp_ms), tcp.is_some());
                        let (proxy_text, proxy_style) =
                            cell(proxy.and_then(|r| r.proxy_ms), proxy.is_some());
                        let udp = proxy.and_then(|result| result.udp_ms);
                        if row == selected {
                            let age = measured
                                .and_then(|result| result.proxy_age())
                                .filter(|age| *age >= Duration::from_secs(60))
                                .map(|age| {
                                    format!(
                                        " · {} {} {}",
                                        t(Text::ProbeCached),
                                        age.as_secs() / 60,
                                        t(Text::Minutes)
                                    )
                                })
                                .unwrap_or_default();
                            let state = measured.map_or_else(
                                || format!(" · {}", t(Text::Na)),
                                |result| {
                                    let label = probe_state_text(state_name(Some(result)));
                                    format!(" · {}", t(label))
                                },
                            );
                            let udp_text = udp
                                .map(|ms| format!(" · {} {ms} ms", t(Text::UdpLatency)))
                                .unwrap_or_default();
                            data.details = Some(format!(
                                " {}{}:{}{state}{age}{udp_text}{progress}",
                                if on {
                                    format!("{}  ·  ", t(Text::Active))
                                } else {
                                    String::new()
                                },
                                visible(&p.address),
                                p.port
                            ));
                        }
                        let country = flags::country_code(p.country_hint.as_deref(), &p.name);
                        let name = flags::strip_emoji_flag(&p.name);
                        let name = if name.trim().is_empty() {
                            country.unwrap_or_else(|| t(Text::Na)).to_owned()
                        } else {
                            visible(&name)
                        };
                        data.rows.push(
                            Row::new(vec![
                                Cell::from(flags::line(flag_style, country, c.muted)),
                                Cell::from(format!("{} {}", if on { "●" } else { " " }, name)),
                                Cell::from(p.protocol.as_str()),
                                Cell::from(tcp_text).style(tcp_style),
                                Cell::from(proxy_text).style(proxy_style),
                            ])
                            .height(1)
                            .style(row_style),
                        );
                        data.row_targets.as_mut().expect("profile targets").push((
                            Target::Row(row),
                            country.filter(|_| flag_style == flags::FlagStyle::Image),
                        ));
                    }
                }
            }
            data.empty = Some(if app.profiles.is_empty() {
                Text::NoProfiles
            } else {
                Text::NoMatches
            });
        }
        Page::Subscriptions => {
            data.header = vec![t(Text::Name), t(Text::Count), t(Text::Updated)];
            data.widths = vec![
                C::Min(8),
                C::Length(7),
                C::Length(if compact { 13 } else { 17 }),
            ];
            if !compact {
                data.header.push(t(Text::Source));
                data.widths.push(C::Length(14));
            }
            for (index, sub) in app.store.list().iter().enumerate() {
                let source = if let Some(url) = &sub.url {
                    if url.starts_with("https://") {
                        "https://•••"
                    } else {
                        "http://•••"
                    }
                } else {
                    t(Text::File)
                };
                let date = sub
                    .last_updated
                    .and_then(|stamp| chrono::DateTime::from_timestamp(stamp, 0))
                    .map(|date| {
                        date.with_timezone(&chrono::Local)
                            .format(if width < 53 {
                                "%d.%m %H:%M"
                            } else {
                                "%Y-%m-%d %H:%M"
                            })
                            .to_string()
                    })
                    .unwrap_or_else(|| t(Text::Na).into());
                let title = if sub.last_error.is_some() {
                    format!("! {}", visible(sub.display_title()))
                } else {
                    visible(sub.display_title())
                };
                let mut row = vec![
                    Cell::from(title),
                    Cell::from(sub.servers.len().to_string()),
                    Cell::from(date),
                ];
                if !compact {
                    row.push(Cell::from(source));
                }
                if index == selected {
                    data.details = Some(if sub.last_error.is_some() {
                        format!(" {source}  ·  {}", t(Text::SubHasError))
                    } else {
                        format!(" {source}")
                    });
                }
                data.rows.push(Row::new(row));
            }
            data.empty = Some(Text::NoSubscriptions);
        }
        Page::Split => {
            let policy = &app.settings.domain_routing;
            let state = |enabled| t(if enabled { Text::On } else { Text::Off });
            data.heading = vec![
                Line::from(format!(
                    " B {} [{}]",
                    t(Text::RussianBypass),
                    state(policy.enabled)
                )),
                Line::from(format!(
                    " G GeoIP [{}]  O GeoSite [{}]  V {}",
                    state(policy.geoip_ru),
                    state(policy.geosite_ru),
                    t(if app.split_domains {
                        Text::Application
                    } else {
                        Text::DomainRules
                    })
                )),
            ];
            if app.split_domains {
                data.header = vec![t(Text::DomainSuffix), t(Text::Route)];
                data.widths = vec![C::Min(8), C::Length(9)];
                data.rows = policy
                    .exceptions
                    .iter()
                    .map(|rule| {
                        Row::new([
                            Cell::from(visible(&rule.suffix)),
                            Cell::from(app::action_name(rule.action)),
                        ])
                    })
                    .collect();
                data.empty = Some(Text::NoDomainRules);
                return data;
            }
            data.heading.push(Line::from(format!(
                " {}   ·   {}",
                t(if policy.enabled {
                    Text::DomainDefault
                } else if app.settings.split_mode == SplitMode::Exclude {
                    Text::Exclude
                } else {
                    Text::Include
                }),
                t(if cfg!(target_os = "linux") {
                    Text::SplitLinuxHint
                } else {
                    Text::ChildNote
                })
            )));
            data.header = vec![t(Text::Application), t(Text::Route), t(Text::Enabled)];
            data.widths = vec![
                C::Min(8),
                C::Length(9),
                C::Length(if compact { 10 } else { 16 }),
            ];
            // Ancestry matching is not implemented on Linux, and the UI never
            // sets the flag, so the column would only ever read "Disabled".
            if !compact && cfg!(windows) {
                data.header.push(t(Text::Children));
                data.widths.push(C::Length(18));
            }
            for (index, rule) in app.settings.split_rules.iter().enumerate() {
                let label = rule
                    .label
                    .as_deref()
                    .filter(|label| !label.is_empty())
                    .unwrap_or_else(|| rule.path.rsplit(['\\', '/']).next().unwrap_or(&rule.path));
                let action_style = Style::default().fg(match rule.action {
                    RouteAction::Direct => c.text,
                    RouteAction::Tunnel => c.accent,
                    RouteAction::Block => c.error,
                });
                let enabled = t(if rule.enabled {
                    Text::Enabled
                } else {
                    Text::Disabled
                });
                let mut row = vec![
                    Cell::from(visible(label)),
                    Cell::from(app::action_name(rule.action)).style(action_style),
                    Cell::from(enabled),
                ];
                if !compact && cfg!(windows) {
                    row.push(
                        Cell::from(if rule.include_children {
                            t(Text::Unsupported)
                        } else {
                            t(Text::Disabled)
                        })
                        .style(c.label()),
                    );
                }
                if index == selected {
                    data.details = Some(format!(" {}", visible(&rule.path)));
                }
                data.rows.push(Row::new(row));
            }
            data.empty = Some(Text::NoRules);
        }
        Page::Connections => {
            data.header = vec![
                t(Text::Application),
                t(Text::Destination),
                t(Text::Protocol),
            ];
            data.widths = vec![C::Percentage(35), C::Min(10), C::Length(8)];
            if !compact {
                data.header
                    .extend([t(Text::Route), t(Text::Download), t(Text::Upload)]);
                data.widths
                    .extend([C::Length(12), C::Length(10), C::Length(10)]);
            }
            if let Some(connections) = &app.connections {
                for (index, flow) in connections.iter().enumerate() {
                    let val = |value: Option<&str>| visible(value.unwrap_or_else(|| t(Text::Na)));
                    let route = val(flow.route.as_deref());
                    let down = amount(flow.download, app);
                    let up = amount(flow.upload, app);
                    let mut row = vec![
                        Cell::from(val(flow.application.as_deref())),
                        Cell::from(val(flow.destination.as_deref())),
                        Cell::from(val(flow.protocol.as_deref()).to_ascii_uppercase()),
                    ];
                    if !compact {
                        row.extend([
                            Cell::from(route.clone()),
                            Cell::from(down.clone()),
                            Cell::from(up.clone()),
                        ]);
                    }
                    if index == selected {
                        data.details = Some(format!(
                            " {}  ·  {}   ↓ {down}  ↑ {up}",
                            val(flow.destination.as_deref()),
                            route
                        ));
                    }
                    data.rows.push(Row::new(row));
                }
            }
            data.empty = Some(if app.connections.is_none() {
                Text::Unavailable
            } else {
                Text::NoConnections
            });
        }
        Page::Logs => {
            data.heading = vec![Line::from(format!(
                " {} {}   {} {}",
                t(Text::Level),
                app.log_filter
                    .map(|level| t(level.title()))
                    .unwrap_or_else(|| t(Text::All)),
                t(Text::Search),
                search_text(&app.log_search)
            ))];
            data.header = vec![t(Text::Time), t(Text::Level), t(Text::Event)];
            data.widths = vec![
                C::Length(8),
                C::Length(if compact { 7 } else { 10 }),
                C::Min(8),
            ];
            for (row, index) in app.log_rows().into_iter().enumerate() {
                let entry = &app.entries[index];
                data.rows.push(Row::new(vec![
                    Cell::from(entry.time.format("%H:%M:%S").to_string()).style(c.label()),
                    Cell::from(t(entry.level.title()))
                        .style(Style::default().fg(c.level(entry.level))),
                    Cell::from(t(entry.message)),
                ]));
                if selected == row {
                    data.details = Some(format!(" {}", t(entry.message)));
                }
            }
            data.empty = Some(Text::NoLogs);
        }
        Page::Settings => {
            // The adapter catalog belongs to the Windows Local Network Bypass
            // setting. Linux routes private ranges directly and shows neither.
            if cfg!(windows) {
                match &app.local_networks {
                    None => data
                        .heading
                        .push(Line::from(format!(" {}", t(Text::LocalNetworksFailed)))),
                    Some(networks) if networks.is_empty() => data
                        .heading
                        .push(Line::from(format!(" {}", t(Text::NoLocalNetworks)))),
                    Some(networks) => {
                        data.heading
                            .push(Line::from(format!(" {}", t(Text::LocalNetworks))));
                        for network in networks.iter().take(3) {
                            data.heading.push(Line::from(format!(
                                "   {:<9} {:<39} {:<20} {}",
                                t(if network.wireless {
                                    Text::WiFi
                                } else {
                                    Text::Ethernet
                                }),
                                visible(&network.interface),
                                network.address,
                                network.cidr()
                            )));
                        }
                        if networks.len() > 3 {
                            data.heading
                                .push(Line::from(format!("   +{}", networks.len() - 3)));
                        }
                    }
                }
            }
            data.header = vec![t(Text::Settings), ""];
            data.widths = vec![C::Length(if compact { 18 } else { 24 }), C::Min(8)];
            for setting in Setting::visible() {
                let value = if matches!(setting, Setting::Doh) {
                    "https://•••".into()
                } else {
                    visible(&app.setting_value(setting))
                };
                data.rows.push(Row::new(vec![
                    Cell::from(t(setting.title())),
                    Cell::from(value),
                ]));
            }
            let selected = Setting::visible().nth(selected);
            if matches!(selected, Some(Setting::LocalBypass)) {
                data.details = Some(format!(" {}", t(Text::LocalBypassHint)));
            } else if matches!(selected, Some(Setting::Theme)) {
                data.details = Some(format!(" {}", t(Text::ThemeHint)));
            } else if matches!(selected, Some(Setting::AutoSelect)) {
                data.details = Some(format!(" {}", t(Text::AutoSelectHint)));
            } else if matches!(selected, Some(Setting::TrayClose)) {
                data.details = Some(format!(" {}", t(Text::CloseToTrayHint)));
            } else if matches!(
                selected,
                Some(Setting::ProxyCheck | Setting::UdpCheck | Setting::CheckUrl)
            ) {
                data.details = Some(format!(" · {}", t(Text::ProbeProxyStarted)));
            } else if matches!(
                selected,
                Some(Setting::CheckTimeout | Setting::CheckParallel)
            ) {
                data.details = Some(format!(" {}", t(Text::ProbeRunning)));
            } else if app.session.is_some() {
                data.details = Some(format!(" {}", t(Text::Reconnect)));
            }
        }
        Page::Dashboard => {}
    }
    data
}

struct TableSpec {
    header: Vec<&'static str>,
    widths: Vec<C>,
    rows: Vec<Row<'static>>,
    highlight: Style,
}
fn render_table(
    frame: &mut Frame<'_>,
    area: Rect,
    data: TableSpec,
    c: Colors,
    state: &mut TableState,
) {
    if area.height < 2 {
        return;
    }
    let header = Row::new(data.header).style(c.surface.fg(c.muted));
    let table = Table::new(data.rows, data.widths)
        .header(header)
        .column_spacing(1)
        .row_highlight_style(data.highlight)
        .highlight_symbol("▏");
    frame.render_stateful_widget(table, area, state);
}
fn table_hits(hits: &mut Hits, area: Rect, offset: usize, count: usize, modal: bool) {
    for y in 1..area.height {
        let index = offset + y as usize - 1;
        if index >= count {
            break;
        }
        hits.add(
            Rect::new(area.x, area.y + y, area.width, 1),
            if modal {
                Target::DialogRow(index)
            } else {
                Target::Row(index)
            },
        );
    }
}

fn modal(frame: &mut Frame<'_>, area: Rect, app: &mut App, c: Colors, hits: &mut Hits) {
    let lang = app.settings.language;
    let t = |text| crate::i18n::get(lang, text);
    let Some(dialog) = &mut app.dialog else {
        return;
    };
    let (title, height, width) = match dialog {
        Dialog::Help => (Text::Help, 14, 85),
        Dialog::Confirm(_) => (Text::Confirm, 7, 72),
        Dialog::Input { kind, .. } => (
            match kind {
                InputKind::Subscription => Text::AddUrl,
                InputKind::Rename(_) => Text::RenameSub,
                InputKind::Search(_) => Text::Search,
                InputKind::DomainRule(_) => Text::DomainSuffix,
                InputKind::Setting(setting) => setting.title(),
            },
            7,
            74,
        ),
        Dialog::Rule { .. } => (Text::Rule, 12, 81),
        Dialog::ThemePicker(_) => (Text::Theme, 21, 64),
        #[cfg(target_os = "linux")]
        Dialog::Picker(Picker::LoadingApps) => {
            (Text::Applications, area.height.saturating_sub(5), 95)
        }
        #[cfg(target_os = "linux")]
        Dialog::Picker(Picker::Apps { .. }) => {
            (Text::Applications, area.height.saturating_sub(5), 95)
        }
        Dialog::Picker(Picker::Processes { .. } | Picker::Loading { path: None }) => {
            (Text::ProcessList, area.height.saturating_sub(5), 95)
        }
        Dialog::Picker(_) => (Text::Files, area.height.saturating_sub(5), 89),
    };
    let width = width.min(area.width.saturating_sub(2));
    let height = height.min(area.height.saturating_sub(2));
    let dialog_area = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    clear_dialog_edges(frame.buffer_mut(), dialog_area, c.base);
    frame.render_widget(Clear, dialog_area);
    let box_widget = Block::bordered()
        .style(c.surface)
        .border_style(Style::default().fg(c.accent))
        .title(format!(" {} ", t(title)));
    let inner = box_widget.inner(dialog_area);
    frame.render_widget(box_widget, dialog_area);
    let [body, footer] = Layout::vertical([C::Min(1), C::Length(1)]).areas(inner);
    let mut hint = t(Text::InputKeys);
    match dialog {
        Dialog::Help => {
            let mut lines: Vec<_> = Page::ALL
                .into_iter()
                .enumerate()
                .map(|(index, page)| {
                    Line::from(format!(
                        "{}  {}  ·  {}",
                        index + 1,
                        t(page.title()),
                        t(page.keys())
                    ))
                })
                .collect();
            lines.push(Line::from(t(Text::GlobalKeys)));
            lines.push(Line::from(t(Text::HelpPointer)));
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), body);
            hint = t(Text::Back);
        }
        Dialog::Confirm(confirm) => {
            let message = match confirm {
                Confirm::RemoveRule(_) => Text::DeleteRule,
                Confirm::RemoveDomainRule(_) => Text::DeleteDomain,
                Confirm::RemoveSubscription(_) => Text::DeleteSub,
                Confirm::Quit => Text::QuitConfirm,
            };
            frame.render_widget(Paragraph::new(t(message)).wrap(Wrap { trim: true }), body);
            hint = t(Text::ConfirmKeys);
        }
        Dialog::Input { kind, text, error } => {
            let label = if matches!(kind, InputKind::Subscription) {
                t(Text::UrlPrompt)
            } else {
                ""
            };
            let [label_area, field, note] = Layout::vertical([
                C::Length(u16::from(!label.is_empty())),
                C::Length(1),
                C::Min(0),
            ])
            .areas(body);
            if !label.is_empty() {
                frame.render_widget(Paragraph::new(label).style(c.label()), label_area);
            }
            let masked = matches!(
                kind,
                InputKind::Subscription | InputKind::Setting(Setting::Doh)
            );
            input_field(frame, field, text, masked, true, c);
            if let Some(error) = error {
                frame.render_widget(
                    Paragraph::new(t(*error))
                        .style(Style::default().fg(c.error))
                        .wrap(Wrap { trim: true }),
                    note,
                );
            }
        }
        Dialog::Rule {
            path,
            action,
            enabled,
            child,
            field,
            error,
            ..
        } => {
            let [label, input, action_row, state, note] = Layout::vertical([
                C::Length(1),
                C::Length(1),
                C::Length(1),
                C::Length(1),
                C::Min(0),
            ])
            .areas(body);
            let path_label = if cfg!(target_os = "linux") {
                Text::ExecutablePath
            } else {
                Text::Path
            };
            frame.render_widget(Paragraph::new(t(path_label)).style(c.label()), label);
            input_field(frame, input, path, false, *field == 0, c);
            frame.render_widget(
                Paragraph::new(format!(
                    " {}   {} ",
                    t(Text::Route),
                    app::action_name(*action)
                ))
                .style(if *field == 1 { c.select() } else { c.base }),
                action_row,
            );
            frame.render_widget(
                Paragraph::new(format!(
                    " {} ",
                    t(if *enabled {
                        Text::Enabled
                    } else {
                        Text::Disabled
                    })
                ))
                .style(if *field == 2 { c.select() } else { c.base }),
                state,
            );
            let message = error.map(&t).unwrap_or_else(|| {
                if *child {
                    t(Text::ClearChildren)
                } else if cfg!(target_os = "linux") {
                    t(Text::SplitLinuxHint)
                } else {
                    t(Text::ChildNote)
                }
            });
            frame.render_widget(
                Paragraph::new(message)
                    .style(Style::default().fg(if error.is_some() { c.error } else { c.muted }))
                    .wrap(Wrap { trim: true }),
                note,
            );
            hint = t(Text::RuleKeys);
        }
        Dialog::ThemePicker(picker) => {
            let [search, hint, list] =
                Layout::vertical([C::Length(1), C::Length(1), C::Min(1)]).areas(body);
            let cursor = if picker.query.is_empty() { "▏" } else { "" };
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(format!(" {} ", t(Text::Search)), c.label()),
                    Span::styled(
                        format!("{}{cursor}", visible(&picker.query)),
                        c.value().add_modifier(Modifier::BOLD),
                    ),
                ])),
                search,
            );
            frame.render_widget(
                Paragraph::new(t(Text::ThemePickerKeys)).style(Style::default().fg(c.muted)),
                hint,
            );
            let rows: Vec<_> = app::filtered_theme_rows(&app.themes, &picker.query)
                .into_iter()
                .map(|index| {
                    let theme = &app.themes[index];
                    // One cell per role so the selector doubles as a palette
                    // legend: background+text, accent, success, warn, error.
                    let swatch = |rgb: Rgb, backdrop: Option<Rgb>| {
                        let style = match backdrop {
                            Some(bg) => Style::default().fg(c.color(rgb)).bg(c.color(bg)),
                            None => Style::default().fg(c.color(rgb)),
                        };
                        Cell::from("██").style(style)
                    };
                    let current = app.settings.theme == theme.name;
                    Row::new(vec![
                        swatch(theme.palette.text, Some(theme.palette.background)),
                        swatch(theme.palette.accent, None),
                        swatch(theme.palette.success, None),
                        swatch(theme.palette.warning, None),
                        swatch(theme.palette.error, None),
                        Cell::from(format!(
                            " {}{}",
                            theme.display_name,
                            if current { " ●" } else { "" }
                        ))
                        .style(if current {
                            Style::default().fg(c.accent).add_modifier(Modifier::BOLD)
                        } else {
                            c.value()
                        }),
                    ])
                })
                .collect();
            let count = rows.len();
            if count == 0 {
                frame.render_widget(Paragraph::new(t(Text::NoMatches)).style(c.label()), list);
            } else {
                render_table(
                    frame,
                    list,
                    TableSpec {
                        header: vec!["", "", "", "", "", t(Text::Theme)],
                        widths: vec![
                            C::Length(2),
                            C::Length(2),
                            C::Length(2),
                            C::Length(2),
                            C::Length(2),
                            C::Min(16),
                        ],
                        rows,
                        highlight: c.select(),
                    },
                    c,
                    &mut picker.table,
                );
                table_hits(hits, list, picker.table.offset(), count, true);
            }
        }
        Dialog::Picker(picker) => match picker {
            Picker::Loading { .. } => {
                frame.render_widget(Paragraph::new(t(Text::Loading)).style(c.label()), body)
            }
            #[cfg(target_os = "linux")]
            Picker::LoadingApps => {
                frame.render_widget(Paragraph::new(t(Text::Loading)).style(c.label()), body)
            }
            Picker::Files {
                path,
                entries,
                table,
            } => {
                let [path_area, list] = Layout::vertical([C::Length(1), C::Min(1)]).areas(body);
                frame.render_widget(
                    Paragraph::new(visible(&path.to_string_lossy())).style(c.label()),
                    path_area,
                );
                if entries.is_empty() {
                    frame.render_widget(
                        Paragraph::new(t(if cfg!(target_os = "linux") {
                            Text::NoExecutablesLinux
                        } else {
                            Text::NoExecutables
                        }))
                        .style(c.label()),
                        list,
                    );
                } else {
                    let rows = entries
                        .iter()
                        .map(|entry| {
                            Row::new(vec![Cell::from(format!(
                                "{}{}",
                                visible(&entry.name),
                                if entry.directory { "/" } else { "" }
                            ))])
                            .style(if entry.directory {
                                Style::default().fg(c.accent)
                            } else {
                                c.value()
                            })
                        })
                        .collect();
                    render_table(
                        frame,
                        list,
                        TableSpec {
                            header: vec![t(Text::Name)],
                            widths: vec![C::Min(1)],
                            rows,
                            highlight: c.select(),
                        },
                        c,
                        table,
                    );
                    table_hits(hits, list, table.offset(), entries.len(), true);
                }
                hint = t(Text::PickerKeys);
            }
            Picker::Processes { entries, table } => {
                if entries.is_empty() {
                    frame
                        .render_widget(Paragraph::new(t(Text::NoProcesses)).style(c.label()), body);
                } else {
                    let rows = entries
                        .iter()
                        .map(|entry| {
                            Row::new(vec![
                                Cell::from(entry.pid.to_string()),
                                Cell::from(visible(&entry.name)),
                                Cell::from(
                                    entry
                                        .path
                                        .as_deref()
                                        .map(visible)
                                        .unwrap_or_else(|| t(Text::Na).into()),
                                ),
                            ])
                        })
                        .collect();
                    render_table(
                        frame,
                        body,
                        TableSpec {
                            header: vec![
                                "PID",
                                t(Text::Application),
                                t(if cfg!(target_os = "linux") {
                                    Text::ExecutablePath
                                } else {
                                    Text::Path
                                }),
                            ],
                            widths: vec![C::Length(7), C::Percentage(27), C::Min(10)],
                            rows,
                            highlight: c.select(),
                        },
                        c,
                        table,
                    );
                    table_hits(hits, body, table.offset(), entries.len(), true);
                }
                hint = t(Text::PickerKeys);
            }
            #[cfg(target_os = "linux")]
            Picker::Apps { entries, table } => {
                if entries.is_empty() {
                    frame.render_widget(
                        Paragraph::new(t(Text::NoApplications)).style(c.label()),
                        body,
                    );
                } else {
                    let rows = entries
                        .iter()
                        .map(|entry| {
                            let source = match entry.source {
                                vrt_core::linux::apps::AppSource::Apt => t(Text::SourceApt),
                                vrt_core::linux::apps::AppSource::Flatpak => t(Text::SourceFlatpak),
                                vrt_core::linux::apps::AppSource::Snap => t(Text::SourceSnap),
                                vrt_core::linux::apps::AppSource::System => t(Text::SourceSystem),
                                vrt_core::linux::apps::AppSource::User => t(Text::SourceUser),
                            };
                            let executable = match (&entry.executable, entry.status) {
                                (_, vrt_core::linux::apps::AppStatus::NeedsRunning) => {
                                    t(Text::AppNeedsRunningShort).to_owned()
                                }
                                (_, vrt_core::linux::apps::AppStatus::Ambiguous) => {
                                    t(Text::AppAmbiguousShort).to_owned()
                                }
                                (Some(path), _) => visible(path),
                                (None, _) => t(Text::Na).to_owned(),
                            };
                            Row::new(vec![
                                Cell::from(visible(&entry.name)),
                                Cell::from(source).style(c.label()),
                                Cell::from(executable),
                            ])
                        })
                        .collect();
                    render_table(
                        frame,
                        body,
                        TableSpec {
                            header: vec![
                                t(Text::Application),
                                t(Text::Source),
                                t(Text::Executable),
                            ],
                            widths: vec![C::Percentage(28), C::Length(9), C::Min(12)],
                            rows,
                            highlight: c.select(),
                        },
                        c,
                        table,
                    );
                    table_hits(hits, body, table.offset(), entries.len(), true);
                }
                hint = t(Text::AppPickerKeys);
            }
        },
    }
    frame.render_widget(
        Paragraph::new(hint).style(Style::default().fg(c.accent)),
        footer,
    );
    if matches!(
        dialog,
        Dialog::Confirm(_) | Dialog::Input { .. } | Dialog::ThemePicker(_)
    ) {
        let (width, _) = hint
            .split_once("   ")
            .map_or((hint.width(), ""), |(first, second)| {
                (first.width(), second)
            });
        let accept = Rect::new(
            footer.x,
            footer.y,
            (width as u16).min(footer.width),
            footer.height,
        );
        hits.add(accept, Target::Accept);
        hits.add(
            Rect::new(
                footer.x + accept.width,
                footer.y,
                footer.width - accept.width,
                footer.height,
            ),
            Target::Cancel,
        );
    }
}

fn input_field(
    frame: &mut Frame<'_>,
    area: Rect,
    text: &str,
    masked: bool,
    active: bool,
    c: Colors,
) {
    if area.is_empty() {
        return;
    }
    let value = if masked {
        "•".repeat(
            text.graphemes(true)
                .count()
                .min(area.width.saturating_sub(2) as usize),
        )
    } else {
        visible(text)
    };
    let max = area.width.saturating_sub(2) as usize;
    let (tail, width) = grapheme_tail(&value, max);
    frame.render_widget(
        Paragraph::new(format!(" {tail}")).style(if active { c.select() } else { c.base }),
        area,
    );
    if active {
        frame.set_cursor_position((area.x + (1 + width as u16).min(area.width - 1), area.y));
    }
}

fn grapheme_tail(value: &str, max: usize) -> (&str, usize) {
    let mut start = value.len();
    let mut width = 0;
    for (index, grapheme) in value.grapheme_indices(true).rev() {
        let next_width = width + grapheme.width();
        if next_width > max {
            break;
        }
        width = next_width;
        start = index;
    }
    (&value[start..], width)
}

// A modal can cut across a profile's wide glyph. Clear the whole glyph at
// either edge before painting the border, so the diff never skips the border
// as if it were still a continuation cell.
fn clear_dialog_edges(buffer: &mut Buffer, dialog: Rect, base: Style) {
    for y in dialog.top()..dialog.bottom() {
        for edge in [dialog.left(), dialog.right()] {
            let mut x = edge;
            while x > buffer.area.left() {
                x -= 1;
                let symbol = buffer[(x, y)].symbol();
                if symbol == " " {
                    continue;
                }
                let end = x
                    .saturating_add(symbol.width() as u16)
                    .min(buffer.area.right());
                if end > edge {
                    for col in x..end {
                        buffer[(col, y)].reset();
                        buffer[(col, y)].set_style(base);
                    }
                }
                break;
            }
        }
    }
}

fn search_text(text: &str) -> String {
    if text.is_empty() {
        "—".into()
    } else {
        visible(text)
    }
}
fn amount(value: Option<u64>, app: &App) -> String {
    value.map(bytes).unwrap_or_else(|| app.t(Text::Na).into())
}
fn bytes(value: u64) -> String {
    match value {
        0..=1023 => format!("{value} B"),
        1024..=1_048_575 => format!("{:.1} KiB", value as f64 / 1024.),
        1_048_576..=1_073_741_823 => format!("{:.1} MiB", value as f64 / 1_048_576.),
        _ => format!("{:.1} GiB", value as f64 / 1_073_741_824.),
    }
}
fn visible(text: &str) -> String {
    let mut remaining = 4096usize;
    text.graphemes(true).map_while(|grapheme| {
        remaining = remaining.checked_sub(grapheme.chars().count())?;
        Some(grapheme)
    }).filter(|grapheme| {
        grapheme.width() > 0 && !grapheme.contains(|ch: char| {
            ch.is_control() || matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_modal_border_cannot_share_a_wide_glyphs_continuation_cell() {
        let area = Rect::new(0, 0, 12, 3);
        let dialog = Rect::new(4, 1, 4, 1);
        let before = Buffer::empty(area);
        let mut after = before.clone();
        after.set_string(3, 1, "界", Style::default());
        after[(4, 1)].set_symbol("│");
        assert!(
            !before
                .diff(&after)
                .iter()
                .any(|(x, y, _)| (*x, *y) == (4, 1))
        );

        clear_dialog_edges(&mut after, dialog, Style::default());
        after[(4, 1)].set_symbol("│");
        assert_eq!(after[(3, 1)].symbol(), " ");
        assert!(
            before
                .diff(&after)
                .iter()
                .any(|(x, y, cell)| (*x, *y, cell.symbol()) == (4, 1, "│"))
        );
    }

    #[test]
    fn field_clipping_preserves_whole_graphemes() {
        assert_eq!(grapheme_tail("🇷🇺e\u{301}", 1), ("e\u{301}", 1));
        assert_eq!(grapheme_tail("x👩🏽‍💻", 1), ("", 0));
        assert_eq!(grapheme_tail("x👩🏽‍💻", 2), ("👩🏽‍💻", 2));
        assert_eq!(visible("\u{301}a\x1b\u{202e} 🇯🇵 ✈️"), "a 🇯🇵 ✈️");
    }
}
