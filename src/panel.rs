use crate::canvas::{Canvas, point};
use crate::settings::{Period, Settings};
use chrono::{Datelike, Days, Local, NaiveDate};
use std::time::Duration;
use tokn::{FixedWindow, Pace, collector::Snapshot, quota_pace, usage::Limit};

const WHITE: u32 = 0xfff6f7fa;
const DIM: u32 = 0xffa7afbe;
const ICE: u32 = 0xff90c8ff;
const RULE: u32 = 0xff353942;
const COLORS: [u32; 3] = [0xff9ccfff, 0xffafaff0, 0xff8392a8];
const HEAT: [u32; 6] = [
    0xff30343c, 0xff294866, 0xff376791, 0xff508dc5, 0xff75b2e8, 0xffabdaff,
];

pub fn count(n: u64) -> String {
    for (unit, suffix) in [(1_000_000_000, "B"), (1_000_000, "M"), (1_000, "K")] {
        if n >= unit {
            let value = format!("{:.2}", n as f64 / unit as f64);
            return format!(
                "{}{suffix}",
                value.trim_end_matches('0').trim_end_matches('.')
            );
        }
    }
    n.to_string()
}
fn model(s: &str) -> String {
    if s.is_empty() {
        return "Starting…".into();
    }
    s.replace("claude-opus-", "Opus ")
        .replace("claude-sonnet-", "Sonnet ")
        .replace("claude-haiku-", "Haiku ")
        .replace("gpt-", "GPT-")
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
fn reading(l: &Limit, now: i64) -> (Option<f32>, [String; 3]) {
    let left = l
        .reset
        .and_then(|t| u64::try_from(t - now).ok())
        .filter(|t| *t > 0);
    let expired = l.reset.is_some_and(|t| t <= now);
    let stale = now - l.observed > 900 || expired;
    let window = l.minutes.zip(left).map(|(m, t)| FixedWindow {
        duration: Duration::from_secs(m as u64 * 60),
        until_reset: Duration::from_secs(t),
    });
    let r = quota_pace(l.used, window, stale);
    let (title, detail) = match r.pace {
        Pace::OnTrack {
            remaining_at_reset_pct,
        } => (
            "On track",
            format!("~{remaining_at_reset_pct:.0}% left at reset"),
        ),
        Pace::Fast { until_exhaustion } => (
            "Likely to run out",
            format!("Limit in ~{}", duration(until_exhaustion.as_secs())),
        ),
        Pace::Close => ("Close to the limit", "Near 100% at reset".into()),
        Pace::Unused => ("No usage yet", "".into()),
        Pace::Exhausted => ("Limit reached", "".into()),
        Pace::TooEarly => ("Too early to estimate", "".into()),
        Pace::Unavailable if expired => ("Waiting for a new reading", "Reset time passed".into()),
        Pace::Unavailable if stale => (
            "Last known reading",
            format!("Checked {} ago", duration((now - l.observed).max(0) as u64)),
        ),
        Pace::Unavailable => ("Pace unavailable", "".into()),
    };
    let mut usage = format!("{:.0}% used", l.used);
    if let Some(tick) = r.tick_pct {
        usage += &format!(" · {:.0}% of time elapsed", 100. - tick)
    }
    let mut note = detail;
    if let Some(t) = left {
        if !note.is_empty() {
            note += " · "
        }
        note += &format!("Reset in {}", duration(t));
    }
    (r.tick_pct.map(|x| x as f32), [title.into(), usage, note])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Action {
    #[default]
    None,
    Menu,
    Period(Period),
    Setting(usize),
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
    pub rings: Vec<f32>,
}
impl Panel {
    pub fn height(&self) -> f32 {
        702. + 88. * self.data.limits.len() as f32
    }
    fn origin(&self) -> f32 {
        self.height() - 559.
    }
    fn date(&self) -> NaiveDate {
        self.selected.unwrap_or_else(|| Local::now().date_naive())
    }
    fn models(&self) -> Vec<(&str, u64)> {
        let mut totals = std::collections::BTreeMap::new();
        let today = Local::now().date_naive();
        for (day, items) in &self.data.days {
            if self
                .selected
                .map_or_else(|| self.config.header.contains(*day, today), |d| *day == d)
            {
                for (m, n) in items {
                    *totals.entry(m.as_str()).or_insert(0u64) += n
                }
            }
        }
        let mut models: Vec<_> = totals.into_iter().collect();
        models.sort_by_key(|r| std::cmp::Reverse(r.1));
        models
    }
    pub fn hit(&self, x: f32, y: f32) -> Action {
        if self.settings {
            return match y as i32 {
                0..=50 if x > 265. => Action::Menu,
                0..=50 => Action::Drag,
                76..=327 => Action::Setting(((y - 76.) / 36.) as usize),
                370..=413 => Action::Address,
                415..=461 => Action::Secret,
                462..=507 => Action::Setting(7),
                515..=556 if x < 220. => Action::Connect,
                515..=556 => Action::Disconnect,
                636..=680 => Action::Quit,
                _ => Action::None,
            };
        }
        if self.browsing {
            if y < 50. {
                return if x > 270. {
                    Action::Sessions
                } else {
                    Action::Drag
                };
            }
            if y < 98. && x >= 150. {
                return Action::HistoryPeriod(Period::ALL[(((x - 150.) / 73.) as usize).min(2)]);
            }
            if y >= self.height() - 67. {
                return Action::HistoryPage(x > 195.);
            }
            return Action::None;
        }
        if y < 46. {
            return if x > 338. {
                Action::Menu
            } else if x >= 151. {
                Action::Period(Period::ALL[(((x - 151.) / 60.) as usize).min(2)])
            } else {
                Action::Drag
            };
        }
        if y > self.height() - 30. && x > 260. {
            return Action::Menu;
        }
        for (i, (_, limits)) in self.data.limits.iter().enumerate() {
            let top = 143. + i as f32 * 88.;
            if (top + 27. ..top + 79.).contains(&y) && (20. ..370.).contains(&x) {
                return Action::Quota(i, if limits.len() > 1 && x >= 195. { 1 } else { 0 });
            }
        }
        let y = y - self.origin();
        if (0. ..38.).contains(&y) {
            return Action::Sessions;
        }
        if (37. ..109.).contains(&y) {
            return Action::Row(((y - 37.) / 24.) as usize);
        }
        if (121. ..155.).contains(&y) && x > 215. {
            return Action::Today;
        }
        if (154. ..244.).contains(&y) && self.models().len() > 3 {
            return Action::Models;
        }
        if (249. ..287.).contains(&y) && x > 317. {
            return if x < 345. {
                Action::Older
            } else {
                Action::Newer
            };
        }
        if (294. ..378.).contains(&y) && (19. ..368.).contains(&x) {
            let col = (((x - 19.) / 12.) as usize).min(28);
            let row = ((y - 294.) / 12.) as usize;
            let today = Local::now().date_naive();
            let offset =
                (28 - col + self.back) * 7 + today.weekday().num_days_from_sunday() as usize;
            if offset >= row && offset - row <= 364 {
                return Action::Day(today - Days::new((offset - row) as u64));
            }
        }
        if (413. ..489.).contains(&y) && (17. ..373.).contains(&x) {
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
                self.settings = !self.settings;
                self.message.clear();
                self.link = tokn::sync::Link::load();
                self.focus = Action::None
            }
            Action::Setting(i) => {
                match i {
                    0 => self.config.floating = !self.config.floating,
                    1 => {
                        self.config.opacity = match self.config.opacity {
                            88 => 94,
                            94 => 100,
                            100 => 76,
                            76 => 82,
                            _ => 88,
                        }
                    }
                    2 | 3 => {
                        self.config.lines[i - 2] =
                            (self.config.lines[i - 2] + 1) % Settings::CHOICES.len()
                    }
                    4 if cfg!(target_os = "macos") => self.config.logo = !self.config.logo,
                    5 if self.config.floating => self.config.hide_icon = !self.config.hide_icon,
                    6 => self.config.lines.swap(0, 1),
                    7 => {
                        self.link.minutes = match self.link.minutes {
                            5 => 15,
                            15 => 30,
                            30 => 60,
                            _ => 5,
                        }
                    }
                    _ => {}
                }
                self.config.save();
            }
            Action::Connect => {
                self.message = if self.link.address.is_empty() || self.link.secret.is_empty() {
                    "Paste the address and pairing secret.".into()
                } else if self.link.save().is_ok() {
                    "Connecting…".into()
                } else {
                    "Check server address and 64-digit key.".into()
                };
            }
            Action::Disconnect => {
                self.link = tokn::sync::Link {
                    minutes: 15,
                    ..Default::default()
                };
                self.message = if self.link.save().is_ok() {
                    "Disconnected".into()
                } else {
                    "Could not save settings".into()
                };
            }
            Action::Day(d) => {
                self.selected = (d != today).then_some(d);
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
                self.history_page = 0;
                self.range = Period::Total;
                self.focus = Action::None;
            }
            Action::HistoryPeriod(p) => {
                self.range = p;
                self.selected = None;
                self.history_page = 0;
            }
            Action::HistoryPage(next) => {
                self.history_page = if next {
                    self.history_page.saturating_add(1)
                } else {
                    self.history_page.saturating_sub(1)
                };
            }
            Action::Models => {
                self.model_page = (self.model_page + 1) % self.models().len().div_ceil(3).max(1)
            }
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
        c.background(h);
        if self.settings {
            self.preferences(c);
            return;
        }
        if self.browsing {
            self.session_history(c);
            return;
        }
        c.logo(18., 12.);
        c.label("Tokn", 48., 24., 100., 17, true, false, WHITE);
        c.box_fill(151., 10., 180., 28., 8., 0xff141820);
        for (i, p) in Period::ALL.iter().enumerate() {
            let x = 151. + i as f32 * 60.;
            let current = self.config.header == *p;
            if current {
                c.box_fill(x + 2., 12., 56., 24., 6., 0xff3b414d);
            }
            c.label(
                p.label(),
                x + [20., 13., 17.][i],
                24.,
                47.,
                12,
                current,
                false,
                if current { WHITE } else { DIM },
            );
        }
        c.text(
            "⚙",
            348.,
            24.,
            25.,
            19,
            if self.focus == Action::Menu {
                ICE
            } else {
                WHITE
            },
        );
        let period = self.config.header;
        c.text(
            match period {
                Period::Day => "Tokens today",
                Period::Month => "Tokens this month",
                Period::Total => "Total tokens",
            },
            20.,
            55.,
            190.,
            12,
            DIM,
        );
        let (n, cost) = period.total(data);
        let number = grouped(n);
        c.label(
            if self.ready { &number } else { "…" },
            19.,
            86.,
            350.,
            if number.len() > 13 { 32 } else { 37 },
            true,
            false,
            WHITE,
        );
        if self.ready {
            c.text(&format!("{cost} · API estimate"), 20., 120., 227., 12, DIM)
        }
        let previous = data.day(today - Days::new(1));
        if previous > 0 && period == Period::Day {
            let change = 100. * (n as f64 / previous as f64 - 1.);
            c.end(
                &format!("{change:+.1}% vs yesterday"),
                370.,
                120.,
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
            let stale = windows
                .iter()
                .any(|l| time - l.observed > 900 || l.reset.is_some_and(|t| t <= time));
            c.end(
                if stale {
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
                let (tick, tip) = reading(l, time);
                let focused = self.focus == Action::Quota(i, j);
                if focused {
                    quota = Some((y + 77., *agent, l, tip))
                }
                c.text(
                    &l.label(),
                    x,
                    y + 45.,
                    w - 49.,
                    12,
                    if focused { ICE } else { DIM },
                );
                let expired = l.reset.is_some_and(|r| r <= time);
                let value = (100. - l.used).clamp(0., 100.);
                c.label(
                    &if expired {
                        "—".to_string()
                    } else {
                        format!("{value:.0}%")
                    },
                    x + w - 52.,
                    y + 45.,
                    52.,
                    12,
                    true,
                    true,
                    WHITE,
                );
                c.box_fill(x, y + 60., w, 5., 2.5, 0xff444951);
                if !expired {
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
        for top in [0., 121., 248., 529.] {
            c.box_fill(20., y + top, 350., 1., 0., RULE)
        }
        c.heading("Sessions", y + 21.);
        c.text(
            "History  ›",
            92.,
            y + 21.,
            84.,
            12,
            if self.focus == Action::Sessions {
                WHITE
            } else {
                DIM
            },
        );
        let running = data.rows.iter().filter(|s| s.running(time)).count();
        let status = format!("{running} running");
        c.end(&status, 370., y + 21., 155., 12, ICE);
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
            if s.running(time) {
                self.rings.push(cy)
            } else {
                c.arc(21., cy - 5.5, 11., 0., 360., 1.2, DIM);
                c.line(26.5, cy - 3., 26.5, cy, 1., DIM);
                c.line(26.5, cy, 29., cy + 1., 1., DIM);
            }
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
                        format!("{} · {} tokens", model(&s.model), s.total),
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
        let day = self.date();
        let sum = if self.selected.is_some() {
            data.day(day)
        } else {
            n
        };
        let models = self.models();
        let pages = models.len().div_ceil(3);
        let start = if self.model_page < pages {
            self.model_page * 3
        } else {
            0
        };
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
        c.end(
            &(date + &suffix),
            370.,
            y + 141.,
            225.,
            12,
            if day == today { DIM } else { ICE },
        );
        if sum == 0 {
            c.text(
                "No usage recorded for this day",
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
        self.history(c, today, y);
        c.box_fill(20., y + 542., 5., 5., 2.5, ICE);
        let status = if !self.ready {
            "Loading…".into()
        } else if data.pending > 0 {
            format!("Indexing · {} files remaining", data.pending)
        } else if data.failed > 0 {
            format!("{} files unavailable", data.failed)
        } else if !data.cached {
            "Cache unavailable".into()
        } else if !data.sync.is_empty() {
            data.sync.clone()
        } else if data.observing {
            "Live · This device".into()
        } else {
            "Local · Checking for changes".into()
        };
        c.text(&status, 32., y + 545., 230., 11, DIM);
        c.end("Settings  ›", 370., y + 545., 94., 12, DIM);
        if let Some((top, agent, l, tip)) = quota {
            crate::quota::popup(
                c,
                top,
                agent,
                l,
                data.samples.get(&agent).map_or(&[], Vec::as_slice),
                tip,
            );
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
    fn history(&self, c: &mut Canvas, today: NaiveDate, y: f32) {
        let data = &self.data;
        let values: Vec<_> = (0..365).map(|i| data.day(today - Days::new(i))).collect();
        let max = values.iter().max().copied().unwrap_or(0).max(1);
        let active = values.iter().filter(|n| **n > 0).count();
        c.heading("Activity", y + 270.);
        let info = if let Action::Day(d) = self.focus {
            format!("{} · {}", d.format("%b %-d"), count(data.day(d)))
        } else {
            format!("{active} active day{}", if active == 1 { "" } else { "s" })
        };
        c.end(&info, 314., y + 270., 175., 12, DIM);
        c.text(
            "‹",
            330.,
            y + 269.,
            18.,
            19,
            if self.back < 24 { WHITE } else { RULE },
        );
        c.text(
            "›",
            357.,
            y + 269.,
            18.,
            19,
            if self.back > 0 { WHITE } else { RULE },
        );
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
                let cy = y + 295. + row as f32 * 12.;
                if day.day() == 1 && col < 27 {
                    c.text(&day.format("%b").to_string(), x, y + 283., 38., 11, DIM)
                }
                let shade =
                    (5. * (values[ix as usize] as f32 / max as f32).powf(0.65)).ceil() as usize;
                if chosen == day || self.focus == Action::Day(day) {
                    c.box_fill(x - 1.6, cy - 1.6, 12.2, 12.2, 3., WHITE);
                    c.box_fill(x - 0.7, cy - 0.7, 10.4, 10.4, 2., 0xff17191d);
                }
                c.box_fill(x, cy, 9., 9., 2., HEAT[shade])
            }
        }
        c.heading("Trend", y + 400.);
        c.text("45 days", 63., y + 400., 68., 11, DIM);
        let peak = values[..45].iter().copied().max().unwrap_or_default();
        let mut pin = (44 - (today - self.date()).num_days())
            .try_into()
            .ok()
            .filter(|i: &usize| *i <= 44);
        let note = if let Action::Trend(i) = self.focus {
            pin = Some(i);
            format!(
                "{} · {}",
                (today - Days::new((44 - i) as u64)).format("%b %-d"),
                count(values[44 - i])
            )
        } else {
            format!("Peak {}", count(peak))
        };
        c.end(&note, 370., y + 400., 195., 12, DIM);
        let top = y + 416.;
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
                y + 501.,
                80.,
                11,
                DIM,
            );
        }
        c.end("Today", 370., y + 501., 80., 11, DIM);
    }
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
        if action == Action::Secret {
            if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
                self.link.secret = s.into();
                self.message = "Key ready · Click Connect".into()
            } else {
                self.message = "Paste a 64-digit pairing key.".into()
            }
        } else if s.len() <= 256 && !s.contains(['@', '?', '#']) && !s.contains(char::is_whitespace)
        {
            self.link.address = s.into();
            self.message.clear();
        } else {
            self.message = "Paste a server address without credentials.".into()
        }
    }
    fn preferences(&self, c: &mut Canvas) {
        let s = self.config;
        c.label("Settings", 20., 27., 212., 18, true, false, WHITE);
        c.end("Done", 370., 27., 76., 14, ICE);
        c.text(
            if cfg!(windows) {
                "WINDOWS TRAY · TOOLTIP"
            } else {
                "MAC MENU BAR"
            },
            20.,
            61.,
            300.,
            11,
            DIM,
        );
        for (i, (label, value)) in [
            (
                "Window mode",
                if s.floating {
                    "Floating"
                } else {
                    "Click away to hide"
                },
            ),
            ("Opacity", &format!("{}%", s.opacity)),
            ("Top value", Settings::CHOICES[s.lines[0]]),
            ("Bottom value", Settings::CHOICES[s.lines[1]]),
            (
                "Tokn icon",
                if cfg!(windows) {
                    "Windows tray"
                } else if s.logo {
                    "On"
                } else {
                    "Off"
                },
            ),
            (
                "Keep in bar when floating",
                if !s.floating {
                    "Floating only"
                } else if s.hide_icon {
                    "No"
                } else {
                    "Yes"
                },
            ),
            ("Order", "Swap values"),
        ]
        .into_iter()
        .enumerate()
        {
            let y = 94. + i as f32 * 36.;
            c.text(label, 20., y, 177., 13, WHITE);
            c.end(
                value,
                370.,
                y,
                160.,
                13,
                if self.focus == Action::Setting(i) {
                    WHITE
                } else {
                    ICE
                },
            );
            c.box_fill(20., y + 18., 350., 1., 0., RULE);
        }
        c.heading("Device sync", 348.);
        c.end("Click fields to paste", 370., 348., 174., 11, DIM);
        c.text("Server IP or HTTPS URL", 20., 385., 161., 12, DIM);
        c.end(
            if self.link.address.is_empty() {
                "Paste address"
            } else {
                &self.link.address
            },
            370.,
            385.,
            183.,
            12,
            ICE,
        );
        c.text("Pairing secret", 20., 438., 144., 12, DIM);
        c.end(
            if self.link.secret.is_empty() {
                "Paste secret"
            } else {
                "••••••••••••"
            },
            370.,
            438.,
            158.,
            12,
            ICE,
        );
        c.text("Sync interval", 20., 486., 143., 13, WHITE);
        c.end(
            &format!("{} min", self.link.minutes),
            370.,
            486.,
            110.,
            13,
            ICE,
        );
        c.box_fill(20., 515., 189., 38., 9., 0xff344661);
        c.label(
            "Connect / Sync now",
            52.,
            534.,
            155.,
            13,
            true,
            false,
            WHITE,
        );
        c.end("Disconnect", 352., 534., 124., 13, DIM);
        let msg = if self.message == "Connecting…" && !self.data.sync.is_empty()
            || self.message.is_empty()
        {
            &self.data.sync
        } else {
            &self.message
        };
        c.text(
            if msg.is_empty() { "Local only" } else { msg },
            20.,
            577.,
            350.,
            12,
            ICE,
        );
        c.text(
            "Only daily model totals and estimates are shared.",
            20.,
            602.,
            350.,
            12,
            DIM,
        );
        c.text(
            "Chat content, titles and credentials stay local.",
            20.,
            620.,
            350.,
            12,
            DIM,
        );
        c.text("Quit Tokn", 20., 658., 144., 13, WHITE);
        c.end("Select a value to cycle", 370., 658., 208., 11, DIM);
    }
}
impl Panel {
    fn session_history(&mut self, c: &mut Canvas) {
        let today = Local::now().date_naive();
        let h = self.height();
        let rows: Vec<_> = self
            .data
            .rows
            .iter()
            .filter(|s| {
                if let Some(d) = self.selected {
                    return s.activity.contains(&d);
                }
                self.range == Period::Total
                    || s.activity.iter().any(|d| self.range.contains(*d, today))
            })
            .collect();
        let per_page = ((h - 174.) / 52.).floor() as usize;
        let pages = rows.len().div_ceil(per_page).max(1);
        self.history_page = self.history_page.min(pages - 1);
        c.label("Session history", 20., 27., 231., 18, true, false, WHITE);
        c.end("Done", 370., 27., 76., 14, ICE);
        let title = self
            .selected
            .map(|d| d.format("%b %-d, %Y").to_string())
            .unwrap_or_else(|| format!("{} sessions", grouped(rows.len() as u64)));
        c.text(&title, 20., 75., 125., 12, DIM);
        for (j, p) in Period::ALL.iter().enumerate() {
            let x = 151. + j as f32 * 73.;
            let on = self.selected.is_none() && *p == self.range;
            if on {
                c.box_fill(x, 61., 70., 28., 7., 0xff384456);
            }
            c.label(
                p.label(),
                x + 17.,
                75.,
                52.,
                12,
                on,
                false,
                if on { WHITE } else { DIM },
            );
        }
        c.text("Last active · this device", 20., 110., 210., 11, DIM);
        c.end("Session tokens", 370., 110., 120., 11, DIM);
        if rows.is_empty() {
            c.text("No local sessions in this range", 20., 160., 348., 13, DIM);
        }
        for (i, s) in rows
            .iter()
            .skip(self.history_page * per_page)
            .take(per_page)
            .enumerate()
        {
            let y = 126. + i as f32 * 52.;
            c.box_fill(20., y, 350., 1., 0., RULE);
            c.text(&s.title, 20., y + 16., 247., 13, WHITE);
            c.end(&count(s.total), 370., y + 16., 90., 13, WHITE);
            c.text(
                &format!("{} · {}", s.agent.name(), model(&s.model)),
                20.,
                y + 36.,
                200.,
                11,
                DIM,
            );
            let date = chrono::DateTime::from_timestamp(s.last, 0)
                .map(|d| {
                    d.with_timezone(&Local)
                        .format("%b %-d, %Y %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            c.end(&date, 370., y + 36., 151., 11, DIM);
        }
        c.box_fill(20., h - 62., 350., 1., 0., RULE);
        c.text(
            "‹  Newer",
            20.,
            h - 32.,
            99.,
            13,
            if self.history_page > 0 { ICE } else { DIM },
        );
        c.text(
            &format!("{} / {pages}", self.history_page + 1),
            164.,
            h - 32.,
            108.,
            12,
            DIM,
        );
        c.end(
            "Older  ›",
            370.,
            h - 32.,
            99.,
            13,
            if self.history_page + 1 < pages {
                ICE
            } else {
                DIM
            },
        );
    }
}
