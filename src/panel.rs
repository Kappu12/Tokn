use crate::canvas::{Canvas, point};
use crate::settings::{Period, Settings};
use chrono::{Datelike, Days, Local, NaiveDate};
use std::time::Duration;
use tokn::{FixedWindow, Pace, collector::Snapshot, quota_pace, usage::Limit};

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
fn session_icon(c: &mut Canvas, rings: &mut Vec<f32>, cy: f32, running: bool) {
    if running {
        rings.push(cy);
    } else {
        c.arc(21., cy - 5.5, 11., 0., 360., 1.2, DIM);
        c.line(26.5, cy - 3., 26.5, cy, 1., DIM);
        c.line(26.5, cy, 29., cy + 1., 1., DIM);
    }
}

fn reading(l: &Limit, now: i64) -> (Option<f32>, [String; 3]) {
    let left = l
        .reset
        .and_then(|t| u64::try_from(t - now).ok())
        .filter(|t| *t > 0);
    let expired = l.reset.is_some_and(|t| t <= now);
    let stale = l.stale(now);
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
    Startup,
    Update,
    DailyChecks,
    Floating,
    KeepIcon,
    Opacity(u8),
    Interval(u64),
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
    pub edit_line: Option<usize>,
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
    pub fn same_chart(self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Day(_), Self::Day(_)) | (Self::Trend(_), Self::Trend(_))
        )
    }
}
impl Panel {
    pub fn height(&self) -> f32 {
        (670. + 88. * self.data.limits.len() as f32).max(if self.settings && MAC_EDITOR {
            784.
        } else {
            0.
        })
    }
    fn origin(&self) -> f32 {
        self.height() - 527.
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
    fn controls_y() -> f32 {
        if MAC_EDITOR { 189. } else { 80. }
    }
    fn preview_hit(&self, x: f32, y: f32) -> Action {
        if x < 70. {
            return Action::Logo;
        }
        if x < 203. {
            let values = self.config.bar(&self.data);
            if values[0].is_empty() != values[1].is_empty() {
                return Action::EditLine(usize::from(values[0].is_empty()));
            }
        }
        Action::EditLine(usize::from(y >= 125.))
    }
    fn preferences_hit(&self, x: f32, y: f32) -> Action {
        if y < 52. {
            return if x < 62. { Action::Menu } else { Action::Drag };
        }
        if MAC_EDITOR && (87. ..163.).contains(&y) && (20. ..370.).contains(&x) {
            return self.preview_hit(x, y);
        }
        if self.edit_line.is_some() {
            return if (207. ..627.).contains(&y) {
                Action::Choose(((y - 207.) / 42.) as usize)
            } else {
                Action::None
            };
        }
        if y > self.height() - 55. && x >= 188. {
            return Action::DailyChecks;
        }
        if y > self.height() - 55. && x < 144. {
            return Action::Quit;
        }
        if !(12. ..378.).contains(&x) {
            return Action::None;
        }
        let dy = y - Self::controls_y();
        let col = |n: usize| (((x - 111.) / 259. * n as f32) as usize).min(n - 1);
        match dy as i32 {
            488..=528 if x >= 211. => Action::Update,
            20..=60 => Action::Floating,
            61..=102 if self.config.floating => Action::KeepIcon,
            103..=144 => Action::Startup,
            149..=185 if x >= 111. => Action::Opacity([76, 82, 88, 94, 100][col(5)]),
            248..=289 if x >= 111. => Action::Address,
            290..=333 if x >= 111. => Action::Secret,
            337..=377 if x >= 111. => Action::Interval([5, 15, 30, 60][col(4)]),
            388..=426 => Action::Connect,
            429..=466 if x > 265. && !self.data.sync.is_empty() => Action::Disconnect,
            _ => Action::None,
        }
    }
    pub fn hit(&self, x: f32, y: f32) -> Action {
        if self.settings {
            return self.preferences_hit(x, y);
        }
        if self.browsing {
            if y < 50. {
                return if x < 62. {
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
        if y < 51. {
            return if x >= 332. {
                Action::Menu
            } else if x >= 116. {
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
        if (0. ..38.).contains(&y) {
            return Action::Sessions;
        }
        if (37. ..109.).contains(&y) {
            return Action::Row(((y - 37.) / 24.) as usize);
        }
        if (121. ..155.).contains(&y) && x > 215. {
            return Action::Today;
        }
        if (154. ..244.).contains(&y) && self.model_pages > 1 {
            return Action::Models;
        }
        if (249. ..287.).contains(&y) && x > 317. {
            return if x < 345. {
                Action::Older
            } else {
                Action::Newer
            };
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
    pub fn scroll(&mut self, delta: f32) -> bool {
        if !self.browsing {
            return false;
        }
        if self.wheel.signum() != delta.signum() {
            self.wheel = 0.;
        }
        self.wheel += delta;
        let steps = self.wheel.trunc();
        if steps == 0. {
            return false;
        }
        self.wheel -= steps;
        let prev = self.history_page;
        self.history_page = prev.saturating_add_signed(steps.clamp(-4., 4.) as isize);
        prev != self.history_page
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
            Action::Menu if self.edit_line.is_some() => {
                self.edit_line = None;
                self.focus = Action::None
            }
            Action::Menu => {
                self.settings = !self.settings;
                if self.settings {
                    self.startup = crate::startup::enabled();
                    self.message.clear();
                    self.link = tokn::sync::Link::load();
                }
                self.focus = Action::None
            }
            Action::EditLine(i) => self.edit_line = Some(i),
            Action::Choose(choice) => {
                if let Some(i) = self.edit_line.take() {
                    self.config.lines[i] = choice;
                    if self.config.lines == [0, 0] {
                        self.config.logo = true;
                    }
                    self.config.save();
                    self.focus = Action::None;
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
                    self.message = "Could not update login settings".into();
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
                self.wheel = 0.;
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
                    if current { 0xff485364 } else { 0xff2b323e },
                );
                if current {
                    c.box_fill(x + 8., 12., 53., 1., 0., 0x32ffffff);
                }
            }
            c.label(
                p.label(),
                x + [23., 15., 20.][i],
                28.,
                51.,
                13,
                current,
                false,
                if current { WHITE } else { DIM },
            );
        }
        c.box_fill(334., 9., 38., 38., 12., 0x44d0dfff);
        c.box_fill(
            335.,
            10.,
            36.,
            36.,
            11.,
            if self.focus == Action::Menu {
                0xff485364
            } else {
                0xff303641
            },
        );
        c.arc(346.7, 21.7, 12.6, 0., 360., 1.65, WHITE);
        c.arc(350.5, 25.5, 5., 0., 360., 1.5, WHITE);
        for i in 0..8 {
            let (dy, dx) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
            c.line(
                353. + dx * 6.,
                28. + dy * 6.,
                353. + dx * 8.6,
                28. + dy * 8.6,
                2.,
                WHITE,
            )
        }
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
        let (n, cost) = period.total(data);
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
            let stale = windows.iter().any(|l| l.stale(time));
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
        for top in [0., 121., 248.] {
            c.box_fill(20., y + top, 350., 1., 0., RULE)
        }
        c.heading("Sessions", y + 21.);
        c.text(
            "Show all  ›",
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
        self.model_pages = pages;
        self.history(c, today, y);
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
        c.text(
            "‹",
            330.,
            y + 265.,
            18.,
            19,
            if self.back < 24 { WHITE } else { RULE },
        );
        c.text(
            "›",
            357.,
            y + 265.,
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
            (44 - (today - self.date()).num_days())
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
    fn back_button(&self, c: &mut Canvas, title: &str, action: Action) {
        c.box_fill(
            18.,
            12.,
            34.,
            32.,
            10.,
            if self.focus == action {
                0xff495363
            } else {
                0xff363e4b
            },
        );
        for (x, y) in [(36., 22.), (36., 34.)] {
            c.line(30., 28., x, y, 1.8, WHITE)
        }
        c.line(30., 28., 41., 28., 1.8, WHITE);
        c.label(title, 64., 28., 260., 17, true, false, WHITE);
    }

    fn menu_preview(&self, c: &mut Canvas) {
        c.heading("Menu bar", 68.);
        c.end("Click to customize", 370., 68., 189., 12, DIM);
        c.box_fill(20., 87., 350., 76., 16., 0x32bed6ff);
        c.box_fill(21., 88., 348., 74., 15., 0xff212630);
        let s = self.config;
        let values = s.bar(&self.data);
        let visible = values.iter().filter(|v| !v.is_empty()).count();
        let show_logo = s.logo || visible == 0;
        if self.focus == Action::Logo {
            c.box_fill(29., 103., 39., 44., 11., 0xff404857)
        }
        if show_logo {
            c.logo(36., 113.);
        } else {
            c.arc(37., 113., 23., 0., 360., 1.2, DIM);
            c.line(43., 124.5, 54., 124.5, 1.3, DIM);
            c.line(48.5, 119., 48.5, 130., 1.3, DIM)
        }
        for (i, value) in values.iter().enumerate() {
            let y = 108. + 34. * i as f32;
            let focus = self.focus == Action::EditLine(i);
            if focus {
                c.box_fill(209., y - 15., 152., 30., 8., 0xff394457)
            }
            c.text(if i == 0 { "Top" } else { "Bottom" }, 217., y, 52., 11, DIM);
            c.end(
                if s.lines[i] == 0 {
                    "Hidden"
                } else {
                    Settings::CHOICES[s.lines[i]]
                },
                349.,
                y,
                90.,
                12,
                if focus { WHITE } else { ICE },
            );
            if !value.is_empty() {
                c.label(
                    value,
                    76.,
                    if visible == 1 {
                        125.
                    } else {
                        112. + i as f32 * 26.
                    },
                    119.,
                    if visible == 1 { 20 } else { 16 },
                    true,
                    false,
                    if focus { ICE } else { WHITE },
                )
            }
        }
        c.box_fill(201., 99., 1., 52., 0., 0xff434954);
    }
    fn preferences(&self, c: &mut Canvas) {
        if let Some(i) = self.edit_line {
            self.back_button(
                c,
                if i == 0 { "Top value" } else { "Bottom value" },
                Action::Menu,
            );
            self.menu_preview(c);
            c.text(
                "Choose what appears in the menu bar",
                20.,
                190.,
                340.,
                13,
                DIM,
            );
            for (j, name) in Settings::CHOICES.iter().enumerate() {
                let y = 228. + 42. * j as f32;
                let on = self.config.lines[i] == j;
                if on || self.focus == Action::Choose(j) {
                    c.box_fill(
                        20.,
                        y - 19.,
                        350.,
                        38.,
                        10.,
                        if on { 0xff334967 } else { 0xff333944 },
                    );
                }
                c.text(
                    if j == 0 { "Hide this value" } else { name },
                    34.,
                    y,
                    228.,
                    14,
                    if on { ICE } else { WHITE },
                );
                c.arc(337., y - 7., 14., 0., 360., 1.3, if on { ICE } else { DIM });
                if on {
                    c.box_fill(340., y - 4., 8., 8., 4., ICE)
                }
            }
            return;
        }
        self.back_button(c, "Settings", Action::Menu);
        if MAC_EDITOR {
            self.menu_preview(c)
        }
        let s = self.config;
        let y = Self::controls_y();
        c.heading("Window", y);
        for (i, (action, label, on)) in [
            (Action::Floating, "Floating window", s.floating),
            (
                Action::KeepIcon,
                if MAC_EDITOR {
                    "Keep in menu bar"
                } else {
                    "Keep in system tray"
                },
                s.icon_visible(),
            ),
            (Action::Startup, "Launch at login", self.startup),
        ]
        .into_iter()
        .enumerate()
        {
            let cy = y + 40. + i as f32 * 42.;
            let disabled = action == Action::KeepIcon && !s.floating;
            if self.focus == action && !disabled {
                c.box_fill(12., cy - 19., 366., 38., 10., 0x13ffffff)
            }
            c.text(label, 20., cy, 240., 14, if disabled { DIM } else { WHITE });
            c.box_fill(
                332.,
                cy - 10.,
                38.,
                20.,
                10.,
                if disabled {
                    0xff46505d
                } else if on {
                    0xff67adeb
                } else {
                    0xff454b55
                },
            );
            c.box_fill(
                if on { 352. } else { 334. },
                cy - 8.,
                16.,
                16.,
                8.,
                if disabled { DIM } else { WHITE },
            );
        }
        c.text("Opacity", 20., y + 167., 125., 14, WHITE);
        self.segments(c, y + 167., &[76, 82, 88, 94, 100], s.opacity as u64, true);
        c.box_fill(20., y + 197., 350., 1., 0., RULE);
        let sync = y + 226.;
        c.heading("Device sync", sync);
        c.end("Click fields to paste", 370., sync, 171., 12, DIM);
        for (i, (label, value, action)) in [
            (
                "Server",
                if self.link.address.is_empty() {
                    "Paste address"
                } else {
                    &self.link.address
                },
                Action::Address,
            ),
            (
                "Secret",
                if self.link.secret.is_empty() {
                    "Paste secret"
                } else {
                    "••••••••••••"
                },
                Action::Secret,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let cy = sync + 42. + i as f32 * 44.;
            c.text(label, 20., cy, 90., 14, WHITE);
            c.box_fill(
                111.,
                cy - 17.,
                259.,
                34.,
                9.,
                if self.focus == action {
                    0xff363e4b
                } else {
                    0x670d1016
                },
            );
            c.end(value, 358., cy, 237., 13, ICE);
        }
        c.text("Interval", 20., sync + 132., 90., 14, WHITE);
        self.segments(c, sync + 132., &[5, 15, 30, 60], self.link.minutes, false);
        c.box_fill(
            20.,
            sync + 163.,
            350.,
            36.,
            10.,
            if self.focus == Action::Connect {
                0xff42648a
            } else {
                0xff334b68
            },
        );
        let paired = !self.data.sync.is_empty();
        c.label(
            if paired { "Sync now" } else { "Connect" },
            if paired { 164. } else { 168. },
            sync + 181.,
            120.,
            14,
            true,
            false,
            WHITE,
        );
        let msg = if self.data.failed > 0 {
            format!("{} files unavailable", self.data.failed)
        } else if self.data.pending > 0 {
            format!("Indexing · {} files remaining", self.data.pending)
        } else if !self.message.is_empty() && (self.message != "Connecting…" || !paired) {
            self.message.clone()
        } else if paired {
            self.data.sync.clone()
        } else {
            "Local only".to_string()
        };
        c.text(&msg, 20., sync + 223., 254., 12, ICE);
        if paired {
            c.end(
                "Disconnect",
                370.,
                sync + 223.,
                92.,
                12,
                if self.focus == Action::Disconnect {
                    WHITE
                } else {
                    DIM
                },
            );
        }
        c.text(
            "Only daily model totals and costs are shared.",
            20.,
            sync + 248.,
            350.,
            12,
            DIM,
        );
        let update = crate::updates::state();
        let cy = y + 509.;
        c.box_fill(20., cy - 24., 350., 1., 0., RULE);
        c.text(
            &update.label(),
            20.,
            cy,
            190.,
            12,
            if matches!(update, crate::updates::State::Available(_)) {
                ICE
            } else {
                WHITE
            },
        );
        c.box_fill(
            213.,
            cy - 17.,
            157.,
            34.,
            9.,
            if self.focus == Action::Update {
                0xff44546c
            } else {
                0xff343e50
            },
        );
        c.end(
            update.button(),
            if matches!(update, crate::updates::State::Available(_)) {
                314.
            } else {
                351.
            },
            cy,
            136.,
            13,
            ICE,
        );
        let bottom = self.height() - 30.;
        c.end("Check daily", 318., bottom, 125., 13, DIM);
        c.box_fill(
            332.,
            bottom - 10.,
            38.,
            20.,
            10.,
            if s.check_daily {
                0xff67adeb
            } else {
                0xff454b55
            },
        );
        c.box_fill(
            if s.check_daily { 352. } else { 334. },
            bottom - 8.,
            16.,
            16.,
            8.,
            WHITE,
        );
        c.box_fill(20., self.height() - 59., 350., 1., 0., RULE);
        c.text(
            "Quit Tokn",
            20.,
            self.height() - 30.,
            180.,
            13,
            if self.focus == Action::Quit {
                0xffffb1ae
            } else {
                WHITE
            },
        );
    }
    fn segments(&self, c: &mut Canvas, y: f32, values: &[u64], current: u64, opacity: bool) {
        let w = 259. / values.len() as f32;
        c.box_fill(111., y - 16., 259., 32., 10., 0x670d1016);
        for (i, &v) in values.iter().enumerate() {
            let x = 111. + w * i as f32;
            let hover = self.focus
                == if opacity {
                    Action::Opacity(v as u8)
                } else {
                    Action::Interval(v)
                };
            if v == current || hover {
                c.box_fill(
                    x + 2.,
                    y - 14.,
                    w - 4.,
                    28.,
                    8.,
                    if v == current { 0xff444f60 } else { 0xff313946 },
                );
            }
            let label = if opacity {
                format!("{v}%")
            } else {
                format!("{v} min")
            };
            c.text(
                &label,
                x + if opacity { 11. } else { 12. },
                y,
                w - 6.,
                12,
                if v == current { WHITE } else { DIM },
            );
        }
    }
    fn session_history(&mut self, c: &mut Canvas, now: chrono::DateTime<Local>) {
        let today = now.date_naive();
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
        self.back_button(c, "Sessions", Action::Sessions);
        let title = self
            .selected
            .map(|d| d.format("%b %-d, %Y").to_string())
            .unwrap_or_else(|| format!("{} sessions", grouped(rows.len() as u64)));
        c.text(&title, 20., 75., 125., 12, DIM);
        for (j, p) in Period::ALL.iter().enumerate() {
            let x = 151. + j as f32 * 73.;
            let on = self.selected.is_none() && *p == self.range;
            if on || self.focus == Action::HistoryPeriod(*p) {
                c.box_fill(
                    x,
                    61.,
                    70.,
                    28.,
                    7.,
                    if on { 0xff445267 } else { 0xff353e4c },
                );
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
            session_icon(c, &mut self.rings, y + 26., s.running(now.timestamp()));
            c.text(&s.title, 43., y + 16., 224., 13, WHITE);
            c.end(&count(s.total), 370., y + 16., 90., 13, WHITE);
            c.text(
                &format!("{} · {}", s.agent.name(), model(&s.model)),
                43.,
                y + 36.,
                170.,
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

#[cfg(test)]
mod tests {
    use super::*;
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
        assert_eq!(p.hit(312., Panel::controls_y() + 509.), Action::Update);
        assert_eq!(p.hit(340., p.height() - 30.), Action::DailyChecks);
        assert_eq!(p.hit(345., 28.), Action::Drag);
        assert_eq!(p.hit(342., Panel::controls_y() + 124.), Action::Startup);
        assert_eq!(p.hit(291., Panel::controls_y() + 167.), Action::Opacity(94));
        p.settings = false;
        let show_all = p.hit(117., p.origin() + 21.);
        assert_eq!(show_all, Action::Sessions);
        p.select(show_all);
        assert!(p.browsing);
        assert_eq!(p.range, Period::Total);
        assert_eq!(p.hit(32., 28.), Action::Sessions);
        assert!(!p.scroll(0.5));
        assert!(p.scroll(0.5));
        assert_eq!(p.history_page, 1);
    }
    #[test]
    fn single_preview_value_stays_selectable_and_hidden_slot_can_be_restored() {
        let mut p = Panel::default();
        p.config.lines = [0, 2];
        assert_eq!(p.preview_hit(44., 125.), Action::Logo);
        assert_eq!(p.preview_hit(92., 116.), Action::EditLine(1));
        assert_eq!(p.preview_hit(282., 108.), Action::EditLine(0));
        p.config.lines = [3, 2];
        assert_eq!(p.preview_hit(92., 108.), Action::EditLine(0));
        assert_eq!(p.preview_hit(92., 140.), Action::EditLine(1));
        p.settings = true;
        p.edit_line = Some(0);
        assert_eq!(p.hit(116., 228.), Action::Choose(0));
        assert_eq!(p.hit(116., 606.), Action::Choose(9));
    }
}
