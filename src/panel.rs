mod history;
mod preferences;
use crate::canvas::{Canvas, point};
use crate::settings::{Period, Settings};
use chrono::{Datelike, Days, Local, NaiveDate};
use preferences::Page;
use tokn::{Pace, collector::Snapshot, quota_forecast, quota_percent, usage::Limit};

const MAC_EDITOR: bool = cfg!(target_os = "macos");
const WHITE: u32 = 0xfff6f7fa;
const DIM: u32 = 0xffa7afbe;
const ICE: u32 = 0xff90c8ff;
const RULE: u32 = 0xff353942;
const COLORS: [u32; 3] = [0xff9ccfff, 0xffafaff0, 0xff8392a8];
const HEAT: [u32; 6] = [
    0xff30343c, 0xff294866, 0xff376791, 0xff508dc5, 0xff75b2e8, 0xffabdaff,
];

pub fn count(n: u64) -> String {
    // Promote rounded 1000K / 1000M to the next unit. Keep million-token
    // increments visible when a total reaches a billion.
    let (unit, suffix, precision) = match n {
        999_995_000.. => (1e9, "B", 3),
        999_995.. => (1e6, "M", 2),
        1_000.. => (1e3, "K", 2),
        _ => return n.to_string(),
    };
    let value = format!("{:.*}", precision, n as f64 / unit);
    format!(
        "{}{suffix}",
        value.trim_end_matches('0').trim_end_matches('.')
    )
}
fn model(s: &str) -> String {
    if s.is_empty() {
        return "Starting…".into();
    }
    for (prefix, name) in [
        ("claude-opus-", "Opus"),
        ("claude-sonnet-", "Sonnet"),
        ("claude-haiku-", "Haiku"),
    ] {
        if let Some(version) = s.strip_prefix(prefix) {
            let version = version
                .rsplit_once('-')
                .filter(|(_, tag)| tag.len() == 8 && tag.bytes().all(|b| b.is_ascii_digit()))
                .map_or(version, |(base, _)| base);
            if let Some((major, minor)) = version.split_once('-')
                && [major, minor]
                    .iter()
                    .all(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
            {
                return format!("{name} {major}.{minor}");
            }
            return format!("{name} {version}");
        }
    }
    s.replace("gpt-", "GPT-")
        .replace("claude-", "Claude ")
        .replace("-codex", " Codex")
        .replace("-mini", " mini")
}
fn duration(t: u64) -> String {
    if t < 60 {
        return "<1m".into();
    }
    if t >= 86400 {
        return format!("{}d {}h", t / 86400, t % 86400 / 3600);
    }
    if t >= 3600 {
        return format!("{}h {}m", t / 3600, t % 3600 / 60);
    }
    format!("{}m", t / 60)
}
fn session_icon(c: &mut Canvas, rings: &mut Vec<f32>, cy: f32, running: bool) {
    if running {
        rings.push(cy);
    } else {
        c.arc(21., cy - 5.5, 11., 0., 360., 1.2, DIM);
        c.line(26.5, cy - 3., 26.5, cy, 1., DIM);
        c.line(26.5, cy, 29., cy + 1., 1., DIM);
    }
}

fn reading(l: &Limit, history: &[Limit], now: i64) -> (Option<f32>, [String; 3]) {
    let left = l
        .reset
        .and_then(|t| u64::try_from(t.saturating_sub(now)).ok())
        .filter(|t| *t > 0);
    let expired = l.reset.is_some_and(|t| t <= now);
    let stale = l.stale(now);
    let r = quota_forecast(l, history, now);
    let (title, detail) = match r.pace {
        Pace::OnTrack {
            remaining_at_reset_pct,
        } => (
            "On track".into(),
            format!(
                "{} left at reset (est.)",
                quota_percent(remaining_at_reset_pct)
            ),
        ),
        Pace::Fast { until_exhaustion } if until_exhaustion.is_zero() => {
            ("Awaiting new reading".into(), "Estimate elapsed".into())
        }
        Pace::Fast { until_exhaustion } => {
            let seconds = until_exhaustion.as_secs();
            let eta = duration(seconds);
            (format!("Estimated to end in {eta}"), String::new())
        }
        Pace::Close => ("Close to the limit".into(), "Near 100% at reset".into()),
        Pace::Unused => ("No usage yet".into(), String::new()),
        Pace::Exhausted => ("Limit reached".into(), String::new()),
        Pace::Unavailable if expired => (
            "Waiting for a new reading".into(),
            "Reset time passed".into(),
        ),
        Pace::Unavailable if stale => (
            "Last known reading".into(),
            format!(
                "Checked {} ago",
                duration(now.saturating_sub(l.observed).max(0) as u64)
            ),
        ),
        Pace::Unavailable => ("Pace unavailable".into(), String::new()),
    };
    let mut usage = format!("{} used", quota_percent(l.used));
    if let Some(tick) = r.tick_pct {
        usage += &format!(" · {} elapsed", quota_percent(100. - tick))
    }
    let mut note = detail;
    if let Some(t) = left {
        if !note.is_empty() {
            note += " · "
        }
        note += &format!("Reset in {}", duration(t));
    }
    (r.tick_pct.map(|x| x as f32), [title, usage, note])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Action {
    #[default]
    None,
    Menu,
    Period(Period),
    Startup,
    Update,
    DailyChecks,
    Floating,
    KeepIcon,
    Opacity(u8),
    Interval(u64),
    TrayOptions,
    OpenSync,
    EditLine(usize),
    Choose(usize),
    Logo,
    Address,
    Secret,
    Connect,
    Disconnect,
    Quit,
    Drag,
    Quota(usize, usize),
    Row(usize),
    Sessions,
    HistoryPage(bool),
    HistoryRow(usize),
    HistoryPeriod(Period),
    Models,
    Today,
    Older,
    Newer,
    Day(NaiveDate),
    Trend(usize),
}
#[derive(Default)]
pub struct Panel {
    pub browsing: bool,
    pub startup: bool,
    pub(crate) page: Page,
    pub range: Period,
    pub history_page: usize,
    pub config: Settings,
    pub settings: bool,
    pub link: tokn::sync::Link,
    pub message: String,
    pub data: Snapshot,
    pub ready: bool,
    pub focus: Action,
    pub selected: Option<NaiveDate>,
    pub back: usize,
    pub model_page: usize,
    pub model_pages: usize,
    pub wheel: f32,
    pub rings: Vec<f32>,
}
impl Action {
    pub fn clickable(self) -> bool {
        !matches!(
            self,
            Self::None | Self::Drag | Self::Quota(..) | Self::Row(_) | Self::HistoryRow(_)
        )
    }
    pub fn same_chart(self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Day(_), Self::Day(_)) | (Self::Trend(_), Self::Trend(_))
        )
    }
}
impl Panel {
    pub fn reset_navigation(&mut self) {
        self.settings = false;
        self.browsing = false;
        self.page = Page::Main;
        self.link = Default::default();
        self.focus = Action::None;
        self.wheel = 0.;
        self.history_page = 0;
        self.message.clear();
    }

    pub fn can_auto_hide(&self) -> bool {
        !self.config.floating && !(self.settings && self.page == Page::Sync)
    }

    pub fn next_focus(&self, reverse: bool) -> Action {
        let mut items = Vec::new();
        if self.settings {
            items = self.settings_actions();
        } else if self.browsing {
            items.push(Action::Sessions);
            items.extend(Period::ALL.map(Action::HistoryPeriod));
            for x in [50., 340.] {
                let action = self.history_hit(x, self.height() - 30.);
                if matches!(action, Action::HistoryPage(_)) {
                    items.push(action);
                }
            }
        } else {
            for (i, (_, limits)) in self.data.limits.iter().enumerate() {
                items.extend((0..limits.len().min(2)).map(|j| Action::Quota(i, j)));
            }
            items.extend(Period::ALL.map(Action::Period));
            items.extend([Action::Menu, Action::Sessions]);
            if self.selected.is_some() {
                items.push(Action::Today);
            }
            if self.model_pages > 1 {
                items.push(Action::Models);
            }
            if self.back < 24 {
                items.push(Action::Older);
            }
            if self.back > 0 {
                items.push(Action::Newer);
            }
        }
        if reverse {
            items.reverse();
        }
        let i = items
            .iter()
            .position(|v| *v == self.focus)
            .map_or(0, |i| i + 1);
        items[i % items.len()]
    }

    pub fn height(&self) -> f32 {
        670. + 88. * self.data.limits.len() as f32
    }
    fn origin(&self) -> f32 {
        self.height() - 527.
    }
    fn models(&self, today: NaiveDate) -> Vec<(&str, u64)> {
        let mut totals = std::collections::BTreeMap::new();
        for (day, items) in &self.data.days {
            if self
                .selected
                .map_or_else(|| self.config.header.contains(*day, today), |d| *day == d)
            {
                for (m, n) in items {
                    let total = totals.entry(m.as_str()).or_insert(0u64);
                    *total = total.saturating_add(*n);
                }
            }
        }
        let mut models: Vec<_> = totals.into_iter().filter(|(_, n)| *n > 0).collect();
        models.sort_by_key(|r| std::cmp::Reverse(r.1));
        models
    }
    pub fn hit(&self, x: f32, y: f32) -> Action {
        if !(0. ..390.).contains(&x) || !(0. ..self.height()).contains(&y) {
            return Action::None;
        }
        if self.settings {
            return self.preferences_hit(x, y);
        }
        if self.browsing {
            return self.history_hit(x, y);
        }
        if y < 51. {
            return if (331. ..376.).contains(&x) && y >= 6. {
                Action::Menu
            } else if (114. ..329.).contains(&x) && y >= 6. {
                Action::Period(Period::ALL[(((x - 118.) / 69.) as usize).min(2)])
            } else {
                Action::Drag
            };
        }

        for (i, (_, limits)) in self.data.limits.iter().enumerate() {
            let top = 143. + i as f32 * 88.;
            if (top + 27. ..top + 79.).contains(&y) && (20. ..370.).contains(&x) {
                return Action::Quota(i, if limits.len() > 1 && x >= 195. { 1 } else { 0 });
            }
        }
        let y = y - self.origin();
        if !(12. ..378.).contains(&x) {
            return Action::None;
        }
        if (3. ..37.).contains(&y) {
            return Action::Sessions;
        }
        if (37. ..109.).contains(&y) {
            let i = ((y - 37.) / 24.) as usize;
            if i < self.data.rows.len() {
                return Action::Row(i);
            }
        }
        if (121. ..154.).contains(&y) && x > 215. && self.selected.is_some() {
            return Action::Today;
        }
        if (154. ..244.).contains(&y) && self.model_pages > 1 {
            return Action::Models;
        }
        if (251. ..281.).contains(&y) {
            if (320. ..347.).contains(&x) && self.back < 24 {
                return Action::Older;
            }
            if (347. ..374.).contains(&x) && self.back > 0 {
                return Action::Newer;
            }
        }
        if (302. ..386.).contains(&y) && (19. ..368.).contains(&x) {
            let col = (((x - 19.) / 12.) as usize).min(28);
            let row = ((y - 302.) / 12.) as usize;
            let today = Local::now().date_naive();
            let offset =
                (28 - col + self.back) * 7 + today.weekday().num_days_from_sunday() as usize;
            if offset >= row && offset - row <= 364 {
                return Action::Day(today - Days::new((offset - row) as u64));
            }
        }
        if (420. ..496.).contains(&y) && (17. ..373.).contains(&x) {
            return Action::Trend(((x - 24.) / 342. * 44.).round().clamp(0., 44.) as usize);
        }
        Action::None
    }
    pub fn select(&mut self, action: Action) {
        let today = Local::now().date_naive();
        match action {
            Action::Period(p) => {
                self.config.header = p;
                self.selected = None;
                self.model_page = 0;
                self.config.save();
            }
            Action::Menu => {
                if self.page == Page::Main {
                    self.settings = !self.settings;
                    if self.settings {
                        self.startup = crate::startup::enabled();
                    }
                }
                self.page = Page::Main;
                self.link = Default::default();
                self.message.clear();
                self.focus = Action::None;
            }
            Action::TrayOptions => {
                self.page = Page::Tray(0);
                self.focus = Action::None;
            }
            Action::OpenSync => {
                self.link = tokn::sync::Link::load();
                self.message.clear();
                self.page = Page::Sync;
                self.focus = Action::None;
            }
            Action::EditLine(i) => self.page = Page::Tray(i),
            Action::Choose(choice) => {
                if let Page::Tray(i) = self.page {
                    self.config.lines[i] = choice;
                    if self.config.lines == [0, 0] {
                        self.config.logo = true;
                    }
                    self.config.save();
                }
            }
            Action::Floating | Action::KeepIcon | Action::Opacity(_) | Action::Logo => {
                match action {
                    Action::Floating => self.config.floating = !self.config.floating,
                    Action::KeepIcon => self.config.hide_icon = !self.config.hide_icon,
                    Action::Opacity(v) => self.config.opacity = v,
                    Action::Logo if self.config.lines != [0, 0] => {
                        self.config.logo = !self.config.logo
                    }
                    _ => {}
                }
                self.config.save();
            }
            Action::DailyChecks => {
                self.config.check_daily = !self.config.check_daily;
                self.config.save();
                crate::updates::preferences_changed();
            }
            Action::Update => crate::updates::action(),
            Action::Startup => {
                if crate::startup::set(!self.startup).is_err() {
                    self.message = "Could not change startup settings".into();
                } else {
                    self.startup = crate::startup::enabled();
                    self.message.clear();
                }
            }
            Action::Interval(v) => {
                self.link.minutes = v;
                let mut current = tokn::sync::Link::load();
                if !current.address.is_empty() {
                    current.minutes = v;
                    if current.save().is_err() {
                        self.message = "Could not save interval".into();
                    }
                }
            }
            Action::Connect => {
                self.message = if self.link.address.is_empty() || self.link.secret.is_empty() {
                    "Paste the server address and pairing key.".into()
                } else if self.link.save().is_ok() {
                    "Connecting…".into()
                } else {
                    "Check the server address and pairing key.".into()
                };
            }
            Action::Disconnect => {
                let cleared = tokn::sync::Link {
                    minutes: 15,
                    ..Default::default()
                };
                self.message = if cleared.save().is_ok() {
                    self.link = cleared;
                    "Disconnected".into()
                } else {
                    "Could not save settings".into()
                };
            }
            Action::Day(d) => {
                self.selected = (d != today || self.config.header != Period::Day).then_some(d);
                self.model_page = 0
            }
            Action::Trend(i) => {
                self.select(Action::Day(today - Days::new((44 - i) as u64)));
                self.back = 0
            }
            Action::Older => self.back = (self.back + 12).min(24),
            Action::Newer => self.back = self.back.saturating_sub(12),
            Action::Today => {
                self.selected = None;
                self.back = 0;
                self.model_page = 0
            }
            Action::Sessions => {
                self.browsing = !self.browsing;
                self.wheel = 0.;
                self.history_page = 0;
                self.range = Period::Total;
                self.focus = Action::None;
            }
            Action::HistoryPeriod(p) => {
                self.range = p;
                self.wheel = 0.;
                self.selected = None;
                self.model_page = 0;
                self.history_page = 0;
            }
            Action::HistoryPage(next) => {
                self.page_history(next);
            }
            Action::Models => self.model_page = (self.model_page + 1) % self.model_pages.max(1),
            _ => {}
        }
    }
    pub fn draw(&mut self, c: &mut Canvas) {
        let now = Local::now();
        let today = now.date_naive();
        let time = now.timestamp();
        let data = &self.data;
        self.rings.clear();
        let h = self.height();
        c.background(h, self.config.opacity);
        if self.settings {
            self.preferences(c);
            return;
        }
        if self.browsing {
            self.session_history(c, now);
            return;
        }
        c.logo(18., 16.);
        c.label("Tokn", 48., 28., 69., 17, true, false, WHITE);
        c.box_fill(116., 9., 211., 38., 12., 0x33d0e0ff);
        c.box_fill(117., 10., 209., 36., 11., 0xff171b22);
        for (i, p) in Period::ALL.iter().enumerate() {
            let x = 118. + i as f32 * 69.;
            let current = self.config.header == *p;
            if current || self.focus == Action::Period(*p) {
                c.box_fill(
                    x + 1.,
                    12.,
                    67.,
                    32.,
                    9.,
                    if current && self.focus == Action::Period(*p) {
                        0xff53667d
                    } else if current {
                        0xff485364
                    } else {
                        0xff2b323e
                    },
                );
                if current {
                    c.box_fill(x + 8., 12., 53., 1., 0., 0x32ffffff);
                }
            }
            c.center(
                p.label(),
                x,
                28.,
                69.,
                13,
                current,
                if current || self.focus == Action::Period(*p) {
                    WHITE
                } else {
                    DIM
                },
            );
        }
        settings_button(c, self.focus == Action::Menu);
        if matches!(crate::updates::state(), crate::updates::State::Available(_)) {
            c.box_fill(362., 8., 10., 10., 5., ICE);
        }
        let period = self.config.header;
        c.text(
            match period {
                Period::Day => "Tokens today",
                Period::Month => "Tokens this month",
                Period::Total => "Total tokens",
            },
            20.,
            62.,
            190.,
            12,
            DIM,
        );
        let scope = if data.failed > 0 {
            format!("{} files unavailable", data.failed)
        } else if data.pending > 0 {
            format!("Indexing · {} left", data.pending)
        } else if period == Period::Total && self.ready {
            if data.devices > 1 {
                format!("{} devices", data.devices)
            } else {
                "This device".into()
            }
        } else {
            String::new()
        };
        c.end(&scope, 370., 62., 158., 12, DIM);
        let (n, cost) = period.total_on(data, today);
        let number = grouped(n);
        c.label(
            if self.ready { &number } else { "…" },
            19.,
            91.,
            350.,
            if number.len() > 13 { 32 } else { 37 },
            true,
            false,
            WHITE,
        );
        if self.ready {
            c.text(&cost, 20., 124., 227., 12, DIM)
        }
        let previous = data.day(today - Days::new(1));
        if previous > 0 && period == Period::Day {
            let change = 100. * (n as f64 / previous as f64 - 1.);
            c.end(
                &format!("{change:+.1}% vs yesterday"),
                370.,
                124.,
                141.,
                11,
                ICE,
            );
        }
        let mut quota = None;
        let mut tooltip = None;
        for (i, (agent, windows)) in data.limits.iter().enumerate() {
            let y = 143. + i as f32 * 88.;
            c.box_fill(20., y, 350., 1., 0., RULE);
            c.label(
                &format!("{} limits", agent.name()),
                20.,
                y + 20.,
                151.,
                13,
                true,
                false,
                WHITE,
            );
            let all_stale = windows.iter().all(|l| l.stale(time));
            c.end(
                if windows.iter().all(|l| l.remaining_at(time).is_none()) {
                    "Awaiting new reading"
                } else if all_stale {
                    "Last known · remaining"
                } else {
                    "Remaining"
                },
                370.,
                y + 20.,
                175.,
                12,
                DIM,
            );
            let w = if windows.len() == 1 { 350. } else { 165. };
            for (j, l) in windows.iter().take(2).enumerate() {
                let x = 20. + j as f32 * 185.;
                let focused = self.focus == Action::Quota(i, j);
                let tick = if focused {
                    let samples = data.samples.get(agent).map_or(&[][..], Vec::as_slice);
                    let (tick, tip) = reading(l, samples, time);
                    quota = Some((y + 77., *agent, l, samples, tip));
                    tick
                } else {
                    quota_forecast(l, &[], time).tick_pct.map(|t| t as f32)
                };
                let value = l.remaining_at(time);
                let stale = l.stale(time);
                let mut label = l.label();
                if stale && !all_stale && value.is_some() {
                    label.push_str(" · last");
                }
                c.text(
                    &label,
                    x,
                    y + 45.,
                    w - 49.,
                    12,
                    if focused { ICE } else { DIM },
                );
                c.label(
                    &value.map_or_else(|| "—".into(), quota_percent),
                    x + w - 52.,
                    y + 45.,
                    52.,
                    12,
                    true,
                    true,
                    WHITE,
                );
                c.box_fill(x, y + 60., w, 5., 2.5, 0xff444951);
                if let Some(value) = value {
                    c.box_fill(
                        x,
                        y + 60.,
                        w * value as f32 / 100.,
                        5.,
                        2.5,
                        if stale { DIM } else { WHITE },
                    )
                }
                if let Some(t) = tick {
                    let u = x + w * t / 100.;
                    c.box_fill(u - 2., y + 56., 4., 13., 1., 0xff23282e);
                    c.box_fill(u - 1., y + 57., 2., 11., 1., ICE);
                }
            }
        }
        let y = self.origin();
        for top in [0., 121., 248.] {
            c.box_fill(20., y + top, 350., 1., 0., RULE)
        }
        let over = self.focus == Action::Sessions;
        if over {
            c.box_fill(13., y + 5., 364., 31., 9., 0x17c6daff);
        }
        c.heading("Sessions", y + 21.);
        let running = data.rows.iter().filter(|s| s.running(time)).count();
        if running > 0 {
            c.text(&format!("{running} running"), 90., y + 21., 118., 12, ICE);
        }
        let color = if over { WHITE } else { ICE };
        c.label("Show all", 267., y + 21., 85., 12, true, true, color);
        c.line(362., y + 17., 366., y + 21., 1.6, color);
        c.line(366., y + 21., 362., y + 25., 1.6, color);
        if data.rows.is_empty() {
            c.text(
                if !self.ready || data.pending > 0 {
                    "Reading local sessions…"
                } else {
                    "Start a Codex or Claude Code session to see usage."
                },
                20.,
                y + 65.,
                350.,
                13,
                DIM,
            );
        }
        for (i, s) in data.rows.iter().take(3).enumerate() {
            let cy = y + 49. + 24. * i as f32;
            session_icon(c, &mut self.rings, cy, s.running(time));
            let hovered = self.focus == Action::Row(i);
            if hovered {
                tooltip = Some((
                    cy - 94.,
                    [
                        format!(
                            "{} · {}",
                            s.agent.name(),
                            if s.running(time) { "Running" } else { "Recent" }
                        ),
                        s.title.clone(),
                        format!("{} · {} tokens", model(&s.model), grouped(s.total)),
                    ],
                ));
            }
            c.text(
                &s.title,
                43.,
                cy,
                145.,
                12,
                if hovered { ICE } else { WHITE },
            );
            c.end(&model(&s.model), 309., cy, 115., 11, DIM);
            c.end(&count(s.total), 370., cy, 59., 12, WHITE);
        }
        c.heading("Model share", y + 141.);
        let day = self.selected.unwrap_or(today);
        let sum = if self.selected.is_some() {
            data.day(day)
        } else {
            n
        };
        let models = self.models(today);
        let pages = models.len().div_ceil(3);
        let page = if self.model_page < pages {
            self.model_page
        } else {
            0
        };
        let start = page * 3;
        let suffix = if pages > 1 {
            format!("   {}/{} ›", start / 3 + 1, pages)
        } else {
            String::new()
        };
        let date = if self.selected.is_none() {
            match period {
                Period::Day => "Today",
                Period::Month => "This month",
                Period::Total => "All time",
            }
            .into()
        } else {
            format!("{} · {}  ↩", day.format("%b %-d"), count(sum))
        };
        if self.focus == Action::Models && pages > 1 {
            c.box_fill(13., y + 154., 364., 88., 10., 0x12c6daff);
        }
        c.end(
            &(date + &suffix),
            370.,
            y + 141.,
            225.,
            12,
            if self.focus == Action::Today {
                WHITE
            } else if day == today {
                DIM
            } else {
                ICE
            },
        );
        if sum == 0 {
            c.text(
                "No usage recorded for this period",
                20.,
                y + 190.,
                350.,
                13,
                DIM,
            )
        }
        let mut x = 20.;
        for (j, (_, n)) in models.iter().enumerate() {
            let w = 350. * (*n as f32 / sum as f32);
            c.box_fill(
                x,
                y + 161.,
                if j + 1 == models.len() {
                    w
                } else {
                    (w - 3.).max(0.)
                },
                6.,
                1.,
                COLORS[j % 3],
            );
            x += w;
        }
        for (j, (name, n)) in models.iter().skip(start).take(3).enumerate() {
            let cy = y + 185. + j as f32 * 22.;
            c.box_fill(20., cy - 3.5, 7., 7., 3.5, COLORS[j]);
            c.text(&model(name), 35., cy, 190., 12, WHITE);
            c.end(&count(*n), 313., cy, 75., 12, DIM);
            c.end(
                &format!("{:.1}%", 100. * *n as f64 / sum as f64),
                370.,
                cy,
                56.,
                12,
                WHITE,
            );
        }
        self.model_page = page;
        self.model_pages = pages;
        self.history(c, today, y);
        if let Some((top, agent, l, samples, tip)) = quota {
            crate::quota::popup(c, top, agent, l, samples, tip);
            self.rings.clear();
        }
        if let Some((top, lines)) = tooltip {
            c.box_fill(79., top + 3., 292., 81., 11., 0x55000000);
            c.box_fill(78., top, 292., 81., 11., 0xff4b5767);
            c.box_fill(79., top + 1., 290., 79., 10., 0xff303742);
            for (j, line) in lines.iter().enumerate() {
                c.label(
                    line,
                    91.,
                    top + 20. + 20. * j as f32,
                    266.,
                    if j == 0 { 13 } else { 12 },
                    j == 0,
                    false,
                    if j == 0 { ICE } else { WHITE },
                );
            }
        }
    }
    // Paint only the moving chart annotations when scrubbing across a series.
    pub fn chart_overlay(&self, c: &mut Canvas) {
        let y = self.origin();
        match self.focus {
            Action::Day(day) => {
                let today = Local::now().date_naive();
                let row = day.weekday().num_days_from_sunday() as i64;
                let col = 28 + self.back as i64 - ((today - day).num_days() + row) / 7;
                if !(0..29).contains(&col) {
                    return;
                }
                let x = 18.6 + col as f32 * 12.;
                let top = y + 301.6 + row as f32 * 12.;
                c.line(x + 1., top, x + 11., top, 1.3, WHITE);
                c.line(x + 1., top + 12., x + 11., top + 12., 1.3, WHITE);
                c.line(x, top + 1., x, top + 11., 1.3, WHITE);
                c.line(x + 12., top + 1., x + 12., top + 11., 1.3, WHITE);
                let label = format!("{} tokens", grouped(self.data.day(day)));
                let width = (label.len() as f32 * 7.3 + 22.).clamp(128., 214.);
                // Keep both the hovered cell and the chart labels clear.
                let left = if x + 22. + width <= 380. {
                    x + 22.
                } else {
                    (x - width - 10.).max(10.)
                };
                let ty = (top - 19.).clamp(y + 300., y + 339.);
                c.box_fill(left, ty + 3., width, 48., 10., 0x70000000);
                c.box_fill(left, ty, width, 48., 10., 0xff71859e);
                c.box_fill(left + 1., ty + 1., width - 2., 46., 9., 0xff252e3c);
                c.text(
                    &day.format("%b %-d, %Y").to_string(),
                    left + 10.,
                    ty + 14.,
                    width - 18.,
                    11,
                    ICE,
                );
                c.label(
                    &label,
                    left + 10.,
                    ty + 32.,
                    width - 18.,
                    13,
                    true,
                    false,
                    WHITE,
                );
            }
            Action::Trend(i) => {
                let today = Local::now().date_naive();
                let d = today - Days::new((44 - i) as u64);
                let n = self.data.day(d);
                let peak = (0..45)
                    .map(|k| self.data.day(today - Days::new(k)))
                    .max()
                    .unwrap_or(1)
                    .max(1);
                c.end(
                    &format!("{} · {}", d.format("%b %-d"), count(n)),
                    370.,
                    y + 407.,
                    195.,
                    12,
                    ICE,
                );
                let px = 24. + i as f32 * 342. / 44.;
                let py = y + 485. - 55. * n as f32 / peak as f32;
                c.line(px, y + 423., px, y + 490., 1., 0x7790c8ff);
                c.box_fill(px - 4., py - 4., 8., 8., 4., 0xff18191c);
                c.box_fill(px - 3., py - 3., 6., 6., 3., ICE);
            }
            _ => {}
        }
    }
    fn history(&self, c: &mut Canvas, today: NaiveDate, y: f32) {
        let data = &self.data;
        let values: Vec<_> = (0..365).map(|i| data.day(today - Days::new(i))).collect();
        let max = values.iter().max().copied().unwrap_or(0).max(1);
        let active = data
            .days
            .range(..=today)
            .map(|(_, m)| m)
            .filter(|m| m.values().any(|n| *n > 0))
            .count();
        c.heading("Activity", y + 266.);
        let info = format!("{active} active day{}", if active == 1 { "" } else { "s" });
        c.end(&info, 314., y + 266., 175., 12, DIM);
        for (x, action, dir, enabled) in [
            (333.5, Action::Older, -1., self.back < 24),
            (360.5, Action::Newer, 1., self.back > 0),
        ] {
            let over = enabled && self.focus == action;
            if over {
                c.box_fill(x - 12., y + 254., 24., 24., 7., 0x22c6daff);
            }
            let color = if over {
                ICE
            } else if enabled {
                WHITE
            } else {
                0xff505866
            };
            c.line(x - 2. * dir, y + 262., x + 2. * dir, y + 266., 1.6, color);
            c.line(x + 2. * dir, y + 266., x - 2. * dir, y + 270., 1.6, color);
        }
        let chosen = self.selected.unwrap_or(today);
        let weekday = today.weekday().num_days_from_sunday() as i32;
        for col in 0..29 {
            for row in 0..7 {
                let ix = (28 - col + self.back as i32) * 7 + weekday - row;
                if !(0..365).contains(&ix) {
                    continue;
                }
                let day = today - Days::new(ix as u64);
                let x = 20. + col as f32 * 12.;
                let cy = y + 303. + row as f32 * 12.;
                if day.day() == 1 && col < 27 {
                    c.text(&day.format("%b").to_string(), x, y + 288., 38., 11, DIM)
                }
                let shade =
                    (5. * (values[ix as usize] as f32 / max as f32).powf(0.65)).ceil() as usize;
                if chosen == day {
                    c.box_fill(x - 1.6, cy - 1.6, 12.2, 12.2, 3., WHITE);
                    c.box_fill(x - 0.7, cy - 0.7, 10.4, 10.4, 2., 0xff17191d);
                }
                c.box_fill(x, cy, 9., 9., 2., HEAT[shade])
            }
        }
        c.heading("Trend", y + 407.);
        c.text("45 days", 63., y + 407., 68., 11, DIM);
        let peak = values[..45].iter().copied().max().unwrap_or_default();
        let pin = if matches!(self.focus, Action::Trend(_)) {
            None
        } else {
            c.end(
                &format!("Peak {}", count(peak)),
                370.,
                y + 407.,
                195.,
                12,
                DIM,
            );
            (44 - (today - chosen).num_days())
                .try_into()
                .ok()
                .filter(|i: &usize| *i <= 44)
        };
        let top = y + 423.;
        for off in [8., 35., 62.] {
            for i in 0..49 {
                c.box_fill(24. + i as f32 * 7., top + off, 3., 1., 0., 0xff2c2f35)
            }
        }
        let points: Vec<_> = (0..45)
            .map(|j| {
                point(
                    24. + j as f32 * 342. / 44.,
                    top + 62. - 55. * values[44 - j] as f32 / peak.max(1) as f32,
                )
            })
            .collect();
        c.trend(&points, top, ICE);
        if let Some(i) = pin {
            let p = points[i];
            #[cfg(windows)]
            let (px, py) = (p.X, p.Y);
            #[cfg(target_os = "macos")]
            let (px, py) = (p.x as f32, p.y as f32);
            c.line(px, top, px, top + 67., 1., 0x7790c8ff);
            c.box_fill(px - 4., py - 4., 8., 8., 4., 0xff18191c);
            c.box_fill(px - 3., py - 3., 6., 6., 3., ICE);
        }
        for (i, x) in [(44, 20.), (22, 177.)] {
            c.text(
                &(today - Days::new(i)).format("%b %-d").to_string(),
                x,
                y + 508.,
                80.,
                11,
                DIM,
            );
        }
        c.end("Today", 370., y + 508., 80., 11, DIM);
    }
}
fn settings_button(c: &Canvas, hovered: bool) {
    let bg = if hovered { 0xff485364 } else { 0xff303641 };
    let fg = if hovered { WHITE } else { 0xffdae2ed };
    c.box_fill(
        334.,
        9.,
        38.,
        38.,
        12.,
        if hovered { 0x8890c8ff } else { 0x44d0dfff },
    );
    c.box_fill(335., 10., 36., 36., 11., bg);
    // Eight short, bevelled teeth around a circular hub.
    let tooth = [
        (-0.31, 7.4),
        (-0.23, 7.7),
        (-0.18, 9.3),
        (-0.11, 9.8),
        (0.11, 9.8),
        (0.18, 9.3),
        (0.23, 7.7),
        (0.31, 7.4),
    ];
    let gear = std::array::from_fn::<_, 64, _>(|i| {
        let (offset, r) = tooth[i % 8];
        let (dy, dx) = (std::f32::consts::FRAC_PI_4 * (i / 8) as f32 + offset).sin_cos();
        point(353. + dx * r, 28. + dy * r)
    });
    c.polygon(&gear, fg);
    c.box_fill(349.4, 24.4, 7.2, 7.2, 3.6, bg);
}

fn grouped(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',')
        }
        out.push(ch)
    }
    out
}
impl Panel {
    pub fn paste(&mut self, action: Action, value: String) {
        let s = value.trim();
        let key = s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
        if s.is_empty() {
            self.message = "Copy text first, then click the field.".into();
        } else if action == Action::Secret {
            if key {
                self.link.secret = s.into();
                self.message = "Pairing key pasted".into()
            } else {
                self.message = "Paste a 64-character hexadecimal key.".into()
            }
        } else if key {
            self.message = "Paste the key in the pairing key field.".into();
        } else if action == Action::Address
            && s.len() <= 256
            && !s.contains(['@', '?', '#'])
            && !s.contains(char::is_whitespace)
        {
            self.link.address = s.into();
            self.message.clear();
        } else {
            self.message = "Paste a server address without credentials.".into()
        }
    }
    fn back_button(&self, c: &mut Canvas, title: &str, action: Action) {
        let hover = self.focus == action;
        c.box_fill(
            16.,
            12.,
            34.,
            34.,
            11.,
            if hover { 0x3a99ccff } else { 0x17c6daff },
        );
        let color = if hover { ICE } else { WHITE };
        c.line(35.5, 23., 29.5, 29., 1.8, color);
        c.line(29.5, 29., 35.5, 35., 1.8, color);
        c.label(title, 62., 29., 205., 18, true, false, WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_counts_promote_rounded_totals_and_keep_large_updates_visible() {
        assert_eq!(count(999), "999");
        assert_eq!(count(999_994), "999.99K");
        assert_eq!(count(999_995), "1M");
        assert_eq!(count(999_995_000), "1B");
        assert_eq!(count(1_001_000_000), "1.001B");
    }

    #[test]
    fn today_in_a_longer_period_filters_the_model_list_and_history() {
        let today = Local::now().date_naive();
        let yesterday = today - Days::new(1);
        let mut p = Panel::default();
        p.config.header = Period::Total;
        p.data.days.insert(yesterday, [("A".into(), 80)].into());
        p.data.days.insert(today, [("B".into(), 20)].into());
        assert_eq!(p.models(today), [("A", 80), ("B", 20)]);
        p.select(Action::Trend(44));
        assert_eq!(p.selected, Some(today));
        assert_eq!(p.models(today), [("B", 20)]);
        assert_eq!(p.config.header.total_on(&p.data, today).0, 100);
        p.select(Action::Today);
        assert_eq!(p.models(today), [("A", 80), ("B", 20)]);
    }

    #[test]
    fn fractional_usage_and_elapsed_time_never_claim_a_full_window() {
        let w = Limit {
            minutes: Some(300),
            used: 0.1,
            observed: 1,
            reset: Some(18_000),
        };
        assert_eq!(reading(&w, &[], 1).1[1], "<1% used · <1% elapsed");
        let almost_full = Limit { used: 99.9, ..w };
        assert_eq!(
            reading(&almost_full, &[], 1).1[1],
            ">99% used · <1% elapsed"
        );
        assert_eq!(
            reading(&almost_full, &[], 18_000).1[0],
            "Waiting for a new reading"
        );
    }

    #[test]
    fn quota_popup_shows_an_early_eta_and_preserves_reset_time() {
        let w = Limit {
            minutes: Some(10080),
            used: 25.,
            observed: 229 * 60,
            reset: Some(10080 * 60),
        };
        let (_, [title, usage, note]) = reading(&w, &[], w.observed);
        assert_eq!(title, "Estimated to end in 11h 27m");
        assert_eq!(usage, "25% used · 2% elapsed");
        assert_eq!(note, "Reset in 6d 20h");
        assert_eq!(
            reading(&w, &[], w.observed + 901).1[0],
            "Last known reading"
        );
    }

    #[test]
    fn readable_models_keep_unrecognised_versions_intact() {
        assert_eq!(model("claude-sonnet-4-5-20250929"), "Sonnet 4.5");
        assert_eq!(model("claude-opus-4-6"), "Opus 4.6");
        assert_eq!(model("claude-haiku-4-preview"), "Haiku 4-preview");
        assert_eq!(model("gpt-5.4-mini"), "GPT-5.4 mini");
    }
    #[test]
    fn disabled_arrows_and_empty_rows_are_inert() {
        let mut p = Panel::default();
        let top = p.origin();
        assert_eq!(p.hit(400., 28.), Action::None);
        assert_eq!(p.hit(120., top + 49.), Action::None);
        assert_eq!(p.hit(360., top + 266.), Action::None);
        assert_eq!(p.hit(333., top + 266.), Action::Older);
        assert_eq!(p.hit(333., top + 141.), Action::None);
        p.back = 24;
        assert_eq!(p.hit(333., top + 266.), Action::None);
        assert_eq!(p.hit(360., top + 266.), Action::Newer);
    }
    #[test]
    fn header_and_back_targets_match_drawn_controls() {
        let mut p = Panel::default();
        for (i, period) in Period::ALL.iter().enumerate() {
            assert_eq!(p.hit(151. + 69. * i as f32, 28.), Action::Period(*period));
        }
        assert_eq!(p.hit(353., 28.), Action::Menu);
        assert_eq!(p.hit(342., p.height() - 14.), Action::None);
        p.settings = true;
        assert_eq!(p.hit(32., 28.), Action::Menu);
        assert_eq!(p.hit(345., 28.), Action::Drag);
        p.settings = false;
        let show_all = p.hit(117., p.origin() + 21.);
        assert_eq!(show_all, Action::Sessions);
        p.select(show_all);
        assert!(p.browsing);
        assert_eq!(p.range, Period::Total);
        assert_eq!(p.hit(32., 28.), Action::Sessions);
        assert!(!p.scroll(1.));
    }
}
