//! Device-local sessions. A date filters activity, never the session token total.
use super::*;
use tokn::{collector::Row, usage::Agent};

const LIST_TOP: f32 = 126.;
const FOOTER: f32 = 58.;
const FILTER_X: f32 = 144.;
const FILTER_W: f32 = 76.;
const PAGE_BUTTONS: [(bool, f32, &str); 2] = [(false, 18., "Newer"), (true, 278., "Older")];

fn provider(c: &Canvas, agent: Agent, x: f32, cy: f32, size: f32) {
    let accent = match agent {
        Agent::Codex => ICE,
        Agent::Claude => COLORS[1],
        Agent::Omp => WHITE,
        Agent::Copilot => COLORS[0],
    };
    let u = size / 28.;
    let cx = x + size / 2.;
    c.box_fill(x, cy - size / 2., size, size, size * 0.31, 0x17c6daff);
    let line = |a: f32, b: f32, d: f32, e: f32| {
        c.line(
            cx + u * a,
            cy + u * b,
            cx + u * d,
            cy + u * e,
            (1.85 * u).max(1.25),
            accent,
        );
    };
    match agent {
        Agent::Codex => {
            line(-6.5, -5., -0.5, 0.5);
            line(-6.5, 5., -0.5, -0.5);
            line(1., 5., 7., 5.);
        }
        Agent::Claude => {
            for i in 0..6 {
                let (s, t) = ((i as f32 + 0.35) * std::f32::consts::PI / 6.).sin_cos();
                line(-8. * s, -8. * t, 8. * s, 8. * t);
            }
        }
        Agent::Omp => c.arc(cx - 6. * u, cy - 6. * u, 12. * u, 0., 360., 2. * u, accent),
        Agent::Copilot => {
            line(-6., 4., 0., -5.);
            line(0., -5., 6., 4.);
            line(-6., 4., 6., 4.);
        }
    }
}

/// One geometry for drawing, pointer targets, and all three paging inputs.
struct HistoryLayout {
    footer: f32,
    row_height: f32,
    per_page: usize,
    total: usize,
    pages: usize,
    page: usize,
}

impl HistoryLayout {
    fn new(height: f32, total: usize, page: usize) -> Self {
        let footer = height - FOOTER;
        let available = footer - LIST_TOP;
        let per_page = ((available / 54.) as usize).max(1);
        let pages = total.div_ceil(per_page).max(1);
        Self {
            footer,
            row_height: available / per_page as f32,
            per_page,
            total,
            pages,
            page: page.min(pages - 1),
        }
    }

    fn can_page(&self, next: bool) -> bool {
        if next {
            self.page + 1 < self.pages
        } else {
            self.page > 0
        }
    }
}

impl Panel {
    fn history_rows(&self, today: NaiveDate) -> impl Iterator<Item = &Row> {
        self.data.rows.iter().filter(move |s| match self.selected {
            Some(d) => s.activity.contains(&d),
            None => {
                self.range == Period::Total
                    || s.activity.iter().any(|d| self.range.contains(*d, today))
            }
        })
    }

    fn history_layout(&self, today: NaiveDate) -> HistoryLayout {
        let total = if self.selected.is_none() && self.range == Period::Total {
            self.data.rows.len()
        } else {
            self.history_rows(today).count()
        };
        HistoryLayout::new(self.height(), total, self.history_page)
    }

    pub(super) fn history_hit(&self, x: f32, y: f32) -> Action {
        if !(0. ..390.).contains(&x) || !(0. ..self.height()).contains(&y) {
            return Action::None;
        }
        if y < 60. {
            return if x < 52. && y < 56. {
                Action::Sessions
            } else {
                Action::Drag
            };
        }
        if (60. ..94.).contains(&y) && (FILTER_X..FILTER_X + 3. * FILTER_W).contains(&x) {
            return Action::HistoryPeriod(Period::ALL[((x - FILTER_X) / FILTER_W) as usize]);
        }
        if y < LIST_TOP || !(12. ..378.).contains(&x) {
            return Action::None;
        }
        let layout = self.history_layout(Local::now().date_naive());
        if y < layout.footer {
            let slot = ((y - LIST_TOP) / layout.row_height) as usize;
            if slot < layout.per_page && layout.page * layout.per_page + slot < layout.total {
                return Action::HistoryRow(slot);
            }
        } else if (layout.footer + 12. ..layout.footer + 46.).contains(&y) {
            for (next, left, _) in PAGE_BUTTONS {
                if (left..left + 94.).contains(&x) && layout.can_page(next) {
                    return Action::HistoryPage(next);
                }
            }
        }
        Action::None
    }

    fn move_history(&mut self, steps: isize) -> bool {
        let layout = self.history_layout(Local::now().date_naive());
        let page = layout
            .page
            .saturating_add_signed(steps)
            .min(layout.pages - 1);
        if page == self.history_page {
            return false;
        }
        self.history_page = page;
        if matches!(self.focus, Action::HistoryRow(_)) {
            self.focus = Action::None;
        }
        true
    }

    pub fn first_history_page(&mut self) -> bool {
        if !self.browsing || self.settings {
            return false;
        }
        self.wheel = 0.;
        self.move_history(isize::MIN)
    }

    pub fn page_history(&mut self, next: bool) -> bool {
        if !self.browsing || self.settings {
            return false;
        }
        self.wheel = 0.;
        self.move_history(if next { 1 } else { -1 })
    }

    pub fn scroll(&mut self, delta: f32) -> bool {
        if !self.browsing || self.settings || !delta.is_finite() || delta == 0. {
            return false;
        }
        if self.wheel.signum() != delta.signum() {
            self.wheel = 0.;
        }
        self.wheel += delta;
        let steps = self.wheel.trunc();
        self.wheel -= steps;
        steps != 0. && self.move_history(steps.clamp(-4., 4.) as isize)
    }

    pub(super) fn session_history(&mut self, c: &mut Canvas, now: chrono::DateTime<Local>) {
        let today = now.date_naive();
        let layout = self.history_layout(today);
        self.history_page = layout.page;

        self.back_button(c, "Session history", Action::Sessions);
        let noun = if layout.total == 1 {
            "session"
        } else {
            "sessions"
        };
        c.end(
            &format!("{} {noun}", grouped(layout.total as u64)),
            370.,
            29.,
            156.,
            12,
            DIM,
        );
        self.history_filters(c);
        let activity = if self.selected.is_some() {
            "Last active · this device"
        } else {
            "Last active"
        };
        c.label(activity, 20., 111., 200., 11, true, false, DIM);
        c.label("Session tokens", 234., 111., 136., 11, true, true, DIM);
        c.box_fill(20., LIST_TOP - 1., 350., 1., 0., 0x32bed6ff);

        if layout.total == 0 {
            let (title, hint) = if !self.ready || self.data.pending > 0 {
                (
                    "Indexing local sessions…",
                    "Sessions will appear as Tokn reads your logs.",
                )
            } else if self.data.rows.is_empty() {
                (
                    "No sessions on this device",
                    "Start a Codex or Claude Code session to see usage.",
                )
            } else {
                (
                    "No activity in this range",
                    "Choose Total to see all sessions on this device.",
                )
            };
            let cy = (LIST_TOP + layout.footer) / 2.;
            c.arc(182., cy - 53., 26., 0., 360., 1.7, ICE);
            c.line(195., cy - 48., 195., cy - 40., 1.7, ICE);
            c.line(195., cy - 40., 201., cy - 36., 1.7, ICE);
            c.center(title, 20., cy - 3., 350., 15, true, WHITE);
            c.center(hint, 20., cy + 20., 350., 12, false, DIM);
            return;
        }

        let mut detail = None;
        let mut active = Vec::new();
        let rows = self
            .history_rows(today)
            .skip(layout.page * layout.per_page)
            .take(layout.per_page);
        for (slot, row) in rows.enumerate() {
            let y = LIST_TOP + slot as f32 * layout.row_height;
            let cy = (y + layout.row_height / 2.).round();
            let running = row.running(now.timestamp());
            let hovered = self.focus == Action::HistoryRow(slot);
            if slot > 0 {
                c.box_fill(60., y.round(), 310., 1., 0., 0x17c6daff);
            }
            if hovered {
                c.box_fill(12., y + 2., 366., layout.row_height - 4., 11., 0x17c6daff);
                detail = Some((row, cy));
            }
            provider(c, row.agent, 20., cy, 29.);
            if running {
                // Use the dashboard ring column so native animation invalidates only the badge.
                let y = cy + 12.;
                c.box_fill(18.5, y - 8., 16., 16., 8., 0xff212630);
                if matches!(self.focus, Action::HistoryRow(_)) {
                    // Pause rings behind the details popup.
                    c.box_fill(23., y - 3.5, 7., 7., 3.5, ICE);
                } else {
                    active.push(y);
                }
            }
            c.label(&row.title, 60., cy - 10., 232., 14, true, false, WHITE);
            c.label(
                &count(row.total),
                296.,
                cy - 10.,
                74.,
                14,
                true,
                true,
                if hovered { ICE } else { WHITE },
            );
            let source = format!("{} · {}", row.agent.name(), model(&row.model));
            c.text(&source, 60., cy + 10., 178., 12, DIM);
            let date = local_timestamp(row)
                .map(|d| {
                    if running {
                        format!("Running · {}", d.format("%H:%M"))
                    } else if d.date_naive() == today {
                        format!("Today · {}", d.format("%H:%M"))
                    } else if d.year() == today.year() {
                        d.format("%b %-d · %H:%M").to_string()
                    } else {
                        d.format("%b %-d, %Y · %H:%M").to_string()
                    }
                })
                .unwrap_or_else(|| "—".into());
            c.end(
                &date,
                370.,
                cy + 10.,
                126.,
                11,
                if running { ICE } else { DIM },
            );
        }
        self.history_footer(c, &layout);
        if let Some((row, cy)) = detail {
            row_detail(c, row, cy, &layout);
        }
        self.rings = active;
    }

    fn history_filters(&self, c: &mut Canvas) {
        if let Some(day) = self.selected {
            c.label(
                &day.format("%b %-d, %Y").to_string(),
                20.,
                77.,
                120.,
                13,
                true,
                false,
                ICE,
            );
        } else {
            c.box_fill(20., 70., 16., 11., 2.5, DIM);
            c.box_fill(21.5, 71.5, 13., 8., 1., 0xff313946);
            c.line(28., 81., 28., 83., 1.5, DIM);
            c.line(24., 83., 32., 83., 1.5, DIM);
            c.text("This device", 44., 77., 96., 13, WHITE);
        }

        c.box_fill(FILTER_X - 1., 59., FILTER_W * 3. + 2., 36., 11., 0x33d0e0ff);
        c.box_fill(FILTER_X, 60., FILTER_W * 3., 34., 10., 0xff171b22);
        for (i, p) in Period::ALL.into_iter().enumerate() {
            let x = FILTER_X + i as f32 * FILTER_W;
            let selected = self.selected.is_none() && self.range == p;
            let hovered = self.focus == Action::HistoryPeriod(p);
            if selected || hovered {
                c.box_fill(
                    x + 2.,
                    62.,
                    FILTER_W - 4.,
                    30.,
                    8.,
                    if selected && hovered {
                        0xff42648a
                    } else if selected {
                        0xff485364
                    } else {
                        0xff2b323e
                    },
                );
            }
            c.center(
                p.label(),
                x,
                77.,
                FILTER_W,
                13,
                selected,
                if selected || hovered { WHITE } else { DIM },
            );
        }
    }

    fn history_footer(&self, c: &mut Canvas, layout: &HistoryLayout) {
        let cy = layout.footer + FOOTER / 2.;
        c.box_fill(20., layout.footer, 350., 1., 0., 0x32bed6ff);
        let page = format!(
            "Page {} of {}",
            grouped(layout.page as u64 + 1),
            grouped(layout.pages as u64)
        );
        c.center(&page, 114., cy, 162., 12, false, DIM);
        for (next, x, label) in PAGE_BUTTONS {
            let enabled = layout.can_page(next);
            let hovered = enabled && self.focus == Action::HistoryPage(next);
            let color = if hovered {
                WHITE
            } else if enabled {
                ICE
            } else {
                COLORS[2]
            };
            if enabled {
                c.box_fill(
                    x,
                    cy - 17.,
                    94.,
                    34.,
                    10.,
                    if hovered { 0x3a99ccff } else { 0x17c6daff },
                );
            }
            let tip = x + if next { 77. } else { 17. };
            let tail = tip + if next { -4.5 } else { 4.5 };
            for dy in [-4.5, 4.5] {
                c.line(tip, cy, tail, cy + dy, 1.5, color);
            }
            c.center(
                label,
                x + if next { 0. } else { 16. },
                cy,
                78.,
                13,
                true,
                color,
            );
        }
    }
}

fn local_timestamp(row: &Row) -> Option<chrono::DateTime<Local>> {
    chrono::DateTime::from_timestamp(row.last, 0).map(|d| d.with_timezone(&Local))
}

fn row_detail(c: &mut Canvas, row: &Row, cy: f32, layout: &HistoryLayout) {
    let lines = wrap_title(&row.title, |s| c.text_width(s, 13, true) <= 320.);
    let height = lines.len() as f32 * 18. + 49.;
    let edge = layout.row_height / 2. + 2.;
    let y = if cy + edge + height < layout.footer {
        cy + edge
    } else {
        cy - edge - height
    };
    c.box_fill(16., y + 4., 358., height + 4., 14., 0x55000000);
    c.box_fill(18., y, 354., height, 12., 0xff4b5767);
    c.box_fill(19., y + 1., 352., height - 2., 11., 0xff171b22);
    for (i, line) in lines.iter().enumerate() {
        c.label(
            line,
            33.,
            y + 21. + i as f32 * 18.,
            324.,
            13,
            true,
            false,
            WHITE,
        );
    }
    let info_y = y + height - 19.;
    c.label(
        &format!("{} tokens", grouped(row.total)),
        33.,
        info_y,
        183.,
        12,
        true,
        false,
        ICE,
    );
    if let Some(last) = local_timestamp(row) {
        c.end(
            &last.format("%b %-d, %Y · %H:%M").to_string(),
            357.,
            info_y,
            138.,
            12,
            DIM,
        );
    }
}

/// Prefer complete words but allow long identifiers and scripts without spaces.
fn wrap_title(mut title: &str, mut fits: impl FnMut(&str) -> bool) -> Vec<&str> {
    let mut lines = Vec::new();
    while !title.is_empty() {
        if fits(title) {
            lines.push(title);
            break;
        }
        let boundaries: Vec<_> = title.char_indices().map(|(i, _)| i).collect();
        let end = boundaries
            .partition_point(|&i| fits(&title[..i]))
            .saturating_sub(1);
        let fit = boundaries[end].max(title.chars().next().unwrap().len_utf8());
        let split = if title[fit..].starts_with(char::is_whitespace) {
            fit
        } else {
            title[..fit]
                .rfind(char::is_whitespace)
                .filter(|&i| i > 0)
                .unwrap_or(fit)
        };
        lines.push(&title[..split]);
        title = title[split..].trim_start();
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history(count: usize) -> Panel {
        let mut p = Panel::default();
        p.select(Action::Sessions);
        p.data.rows = vec![
            Row {
                activity: vec![],
                agent: Agent::Codex,
                title: "Test session".into(),
                model: "gpt-5".into(),
                total: 34_567,
                last: 0,
                active: false,
            };
            count
        ];
        p
    }

    #[test]
    fn period_and_selected_date_match_activity_not_last_timestamp() {
        let today = Local::now().date_naive();
        let earlier = today.with_day(1).unwrap() - Days::new(1);
        let mut p = history(4);
        p.data.rows[0].activity = vec![earlier, today];
        p.data.rows[1].activity = vec![earlier];
        p.data.rows[2].activity = vec![today];
        assert_eq!(p.history_layout(today).total, 4);
        p.select(Action::HistoryPeriod(Period::Day));
        assert_eq!(p.history_layout(today).total, 2);
        p.selected = Some(earlier);
        let rows: Vec<_> = p.history_rows(today).collect();
        assert_eq!(rows.len(), 2);
        assert!(std::ptr::eq(rows[1], &p.data.rows[1]));
        assert_eq!(rows[0].total, 34_567);
        p.select(Action::HistoryPeriod(Period::Month));
        assert_eq!(p.selected, None);
        assert_eq!(p.history_layout(today).total, 2);
    }

    #[test]
    fn hit_targets_stay_inside_visible_controls() {
        let p = history(0);
        assert_eq!(p.hit(51., 55.), Action::Sessions);
        assert_eq!(p.hit(52., 55.), Action::Drag);
        assert_eq!(p.hit(10., 56.), Action::Drag);
        assert_eq!(p.hit(-1., 28.), Action::None);
        assert_eq!(p.hit(143., 77.), Action::None);
        for (i, period) in Period::ALL.into_iter().enumerate() {
            let x = FILTER_X + i as f32 * FILTER_W;
            assert_eq!(p.hit(x, 60.), Action::HistoryPeriod(period));
            assert_eq!(
                p.hit(x + FILTER_W - 0.1, 93.),
                Action::HistoryPeriod(period)
            );
        }
        assert_eq!(p.hit(372., 77.), Action::None);
        assert_eq!(p.hit(300., 94.), Action::None);
        assert_eq!(p.hit(20., LIST_TOP), Action::None);
        assert_eq!(p.hit(352., p.height() - 29.), Action::None);
    }

    #[test]
    fn partial_last_page_has_no_blank_row_or_disabled_button_targets() {
        let mut p = history(50);
        let layout = p.history_layout(Local::now().date_naive());
        p.data.rows.truncate(layout.per_page + 1);
        let y = p.height() - 29.;
        assert_eq!(p.hit(35., y), Action::None);
        assert_eq!(p.hit(195., y), Action::None);
        assert_eq!(p.hit(351., y), Action::HistoryPage(true));
        assert_eq!(p.hit(351., y + 17.), Action::None);
        assert_eq!(p.hit(378., LIST_TOP), Action::None);
        assert_eq!(p.hit(12., LIST_TOP), Action::HistoryRow(0));
        assert_eq!(
            p.hit(22., layout.footer - 1.),
            Action::HistoryRow(layout.per_page - 1)
        );
        assert_eq!(p.hit(22., layout.footer), Action::None);
        p.select(Action::HistoryPage(true));
        assert_eq!(p.hit(35., y), Action::HistoryPage(false));
        assert_eq!(p.hit(351., y), Action::None);
        assert_eq!(p.hit(300., LIST_TOP + 10.), Action::HistoryRow(0));
        assert_eq!(p.hit(300., LIST_TOP + layout.row_height + 1.), Action::None);
        assert!(!p.page_history(true));
        assert!(!p.scroll(1.));
        assert!(p.page_history(false));
        assert!(!p.page_history(false));
    }

    #[test]
    fn row_targets_follow_panel_height_and_a_shrinking_snapshot() {
        let today = Local::now().date_naive();
        let mut p = history(60);
        for agent in [Agent::Codex, Agent::Claude] {
            p.data.limits.push((agent, vec![]));
            let layout = p.history_layout(today);
            for slot in 0..layout.per_page {
                let center = LIST_TOP + (slot as f32 + 0.5) * layout.row_height;
                assert_eq!(p.hit(100., center), Action::HistoryRow(slot));
            }
            assert_eq!(p.hit(100., layout.footer), Action::None);
        }
        assert!(p.page_history(true));
        p.data.rows.truncate(1);
        assert_eq!(p.history_layout(today).page, 0);
        assert_eq!(p.hit(50., p.height() - 29.), Action::None);
        assert_eq!(p.hit(320., p.height() - 29.), Action::None);
    }

    #[test]
    fn wheel_accumulates_until_a_full_step_and_resets_on_reversal_or_keypress() {
        let mut p = history(120);
        p.focus = Action::HistoryRow(0);
        assert!(!p.scroll(0.5));
        assert!(p.scroll(0.5));
        assert_eq!(p.history_page, 1);
        assert_eq!(p.focus, Action::None);
        assert!(!p.scroll(0.75));
        assert!(!p.scroll(-0.5));
        assert!(p.scroll(-0.5));
        assert_eq!(p.history_page, 0);
        assert!(!p.scroll(-1.));
        assert!(!p.scroll(0.5));
        assert!(p.page_history(true));
        assert!(!p.scroll(0.5));
        assert!(p.scroll(100.));
        assert_eq!(p.history_page, 5);
        p.select(Action::HistoryPeriod(Period::Day));
        assert_eq!(p.history_page, 0);
        assert!(!p.scroll(1.));
        assert!(!p.page_history(true));
        p.select(Action::Sessions);
        assert!(!p.scroll(1.));
        assert!(!p.page_history(true));
    }

    #[test]
    fn full_titles_wrap_at_words_or_unicode_boundaries() {
        assert_eq!(
            wrap_title("one two three", |s| s.len() <= 7),
            ["one two", "three"]
        );
        assert_eq!(
            wrap_title("東京🙂作業", |s| s.chars().count() <= 2),
            ["東京", "🙂作", "業"]
        );
        assert_eq!(wrap_title("ÅB", |_| false), ["Å", "B"]);
    }
}
