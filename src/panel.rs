use crate::canvas::{Canvas, point};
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
    Drag,
    Quota(usize, usize),
    Row(usize),
    Sessions,
    Models,
    Today,
    Older,
    Newer,
    Day(NaiveDate),
    Trend(usize),
}
#[derive(Default)]
pub struct Panel {
    pub data: Snapshot,
    pub ready: bool,
    pub focus: Action,
    pub selected: Option<NaiveDate>,
    pub back: usize,
    pub page: usize,
    pub model_page: usize,
    pub rings: Vec<f32>,
}
impl Panel {
    pub fn height(&self) -> f32 {
        678. + 88. * self.data.limits.len() as f32
    }
    fn origin(&self) -> f32 {
        self.height() - 559.
    }
    fn date(&self) -> NaiveDate {
        self.selected.unwrap_or_else(|| Local::now().date_naive())
    }
    fn models(&self) -> Vec<(&str, u64)> {
        let mut models: Vec<_> = self
            .data
            .days
            .get(&self.date())
            .into_iter()
            .flat_map(|m| m.iter().map(|(k, v)| (k.as_str(), *v)))
            .collect();
        models.sort_by_key(|r| std::cmp::Reverse(r.1));
        models
    }
    pub fn hit(&self, x: f32, y: f32) -> Action {
        if y < 46. {
            return if x >= 238. {
                Action::Menu
            } else {
                Action::Drag
            };
        }
        for (i, (_, limits)) in self.data.limits.iter().enumerate() {
            let top = 119. + i as f32 * 88.;
            if (top + 27. ..top + 79.).contains(&y) && (20. ..370.).contains(&x) {
                return Action::Quota(i, if limits.len() > 1 && x >= 195. { 1 } else { 0 });
            }
        }
        let y = y - self.origin();
        if (0. ..38.).contains(&y) && x > 215. && self.data.rows.len() > 3 {
            return Action::Sessions;
        }
        if (37. ..109.).contains(&y) {
            return Action::Row(self.page * 3 + ((y - 37.) / 24.) as usize);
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
                self.page = (self.page + 1) % self.data.rows.len().div_ceil(3).max(1)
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
        c.logo(18., 12.);
        c.label("Tokn", 48., 24., 100., 17, true, false, WHITE);
        c.box_fill(263., 19., 14., 9., 2., DIM);
        c.box_fill(264., 20., 12., 7., 1., 0xff222732);
        c.line(270., 28., 270., 30., 1., DIM);
        c.line(267., 30., 273., 30., 1., DIM);
        c.end("This device", 352., 24., 76., 12, DIM);
        c.line(359., 23., 363., 27., 1.4, DIM);
        c.line(363., 27., 367., 23., 1.4, DIM);
        c.text("Tokens today", 20., 55., 155., 12, DIM);
        let n = data.day(today);
        let previous = data.day(today - Days::new(1));
        c.label(
            &if self.ready { count(n) } else { "…".into() },
            19.,
            84.,
            206.,
            38,
            true,
            false,
            WHITE,
        );
        if previous > 0 {
            let delta = 100. * (n as f64 / previous as f64 - 1.);
            c.label(
                &format!("{} {delta:+.1}%", if delta >= 0. { "↗" } else { "↘" }),
                220.,
                76.,
                150.,
                14,
                true,
                true,
                ICE,
            );
            c.end("vs yesterday", 370., 96., 158., 12, DIM);
        }
        let mut tooltip = None;
        for (i, (agent, windows)) in data.limits.iter().enumerate() {
            let y = 119. + i as f32 * 88.;
            c.box_fill(20., y, 350., 79., 12., 0xff2a2e36);
            c.label(
                &format!("{} limits", agent.name()),
                33.,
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
                357.,
                y + 20.,
                175.,
                12,
                DIM,
            );
            let w = if windows.len() == 1 { 324. } else { 152. };
            for (j, l) in windows.iter().take(2).enumerate() {
                let x = 33. + j as f32 * 172.;
                let (tick, tip) = reading(l, time);
                let focused = self.focus == Action::Quota(i, j);
                if focused {
                    tooltip = Some((y - 85., tip))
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
        let running = data.rows.iter().filter(|s| s.running(time)).count();
        let pages = data.rows.len().div_ceil(3);
        if self.page >= pages {
            self.page = 0
        }
        let status = if self.page != 0 {
            format!("Page {} of {pages}  ›", self.page + 1)
        } else {
            format!("{running} running{}", if pages > 1 { "   ›" } else { "" })
        };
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
        for (i, s) in data.rows.iter().skip(3 * self.page).take(3).enumerate() {
            let cy = y + 49. + 24. * i as f32;
            if s.running(time) {
                self.rings.push(cy)
            } else {
                c.arc(21., cy - 5.5, 11., 0., 360., 1.2, DIM);
                c.line(26.5, cy - 3., 26.5, cy, 1., DIM);
                c.line(26.5, cy, 29., cy + 1., 1., DIM);
            }
            let hovered = self.focus == Action::Row(self.page * 3 + i);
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
        let sum = data.day(day);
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
        let date = if day == today {
            "Today".into()
        } else {
            format!("{} · {}  ↩ Today", day.format("%b %-d"), count(sum))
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
        } else if data.observing {
            "Live · This device".into()
        } else {
            "Local · Checking for changes".into()
        };
        c.text(&status, 32., y + 545., 230., 11, DIM);
        c.end("Tokn  0.1", 370., y + 545., 94., 11, DIM);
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
            format!("{active} active days")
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
            c.line(p.X, top, p.X, top + 67., 1., 0x7790c8ff);
            c.box_fill(p.X - 4., p.Y - 4., 8., 8., 4., 0xff18191c);
            c.box_fill(p.X - 3., p.Y - 3., 6., 6., 3., ICE);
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
