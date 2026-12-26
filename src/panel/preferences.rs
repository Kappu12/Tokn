//! Settings geometry is shared by the renderer, keyboard traversal and hit testing.
use super::*;
use crate::updates::State;

const OPACITY: [u8; 6] = [75, 80, 85, 90, 95, 100];
const OPACITY_LEFT: f32 = 28.;
const OPACITY_WIDTH: f32 = 390. - 2. * OPACITY_LEFT;
const INTERVAL: [u64; 4] = [5, 15, 30, 60];
const LEFT: f32 = 16.;
const WIDTH: f32 = 358.;
const TRAY_LABEL: &str = if MAC_EDITOR {
    "Menu bar"
} else {
    "Tray tooltip"
};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    #[default]
    Main,
    Tray(usize),
    Sync,
}

struct Layout {
    row: f32,
    usage: f32,
    updates: f32,
    footer: f32,
}
impl Layout {
    const WINDOW: f32 = 91.;
    fn new(height: f32) -> Self {
        let extra = height - 670.;
        let row = (49. + extra / 9.).round();
        let gap = (43. + extra / 15.).round();
        let usage = Self::WINDOW + 3. * row + 78. + (extra / 12.).round() + gap;
        Self {
            row,
            usage,
            updates: usage + 2. * row + gap,
            footer: height - 35.,
        }
    }
    fn opacity(&self) -> f32 {
        (Self::WINDOW + 3. * self.row + 55. + (self.row - 49.) * 0.5).round()
    }

    fn controls(&self, p: &Panel) -> Vec<Target> {
        let mut targets = vec![Target {
            action: Action::Menu,
            x: 10.,
            y: 29.,
            w: 47.,
            h: 46.,
        }];
        let mut add = |action, x, y, w, h| targets.push(Target { action, x, y, w, h });
        match p.page {
            Page::Main => {
                for (i, act) in [Action::Floating, Action::KeepIcon, Action::Startup]
                    .into_iter()
                    .enumerate()
                {
                    if act != Action::KeepIcon || p.config.floating {
                        add(
                            act,
                            LEFT,
                            Self::WINDOW + (i as f32 + 0.5) * self.row,
                            WIDTH,
                            self.row,
                        );
                    }
                }
                let slot = OPACITY_WIDTH / OPACITY.len() as f32;
                for (i, v) in OPACITY.into_iter().enumerate() {
                    add(
                        Action::Opacity(v),
                        OPACITY_LEFT + i as f32 * slot,
                        self.opacity(),
                        slot,
                        34.,
                    );
                }
                add(
                    Action::TrayOptions,
                    LEFT,
                    self.usage + self.row / 2.,
                    WIDTH,
                    self.row,
                );
                add(
                    Action::OpenSync,
                    LEFT,
                    self.usage + 1.5 * self.row,
                    WIDTH,
                    self.row,
                );
                add(
                    Action::DailyChecks,
                    LEFT,
                    self.updates + self.row / 2.,
                    WIDTH,
                    self.row,
                );
                if !matches!(crate::updates::state(), State::Installing | State::Checking) {
                    add(
                        Action::Update,
                        211.,
                        self.updates + 1.5 * self.row,
                        150.,
                        34.,
                    );
                }
                add(Action::Quit, 263., self.footer, 111., 36.);
            }
            Page::Tray(_) => {
                if MAC_EDITOR && p.config.lines != [0, 0] {
                    add(Action::Logo, 24., 129., 52., 64.)
                }
                for i in 0..2 {
                    add(Action::EditLine(i), LEFT + 179. * i as f32, 202., 179., 36.);
                }
                let step = metric_step(p.height());
                for i in 0..Settings::CHOICES.len() {
                    add(
                        Action::Choose(i),
                        LEFT,
                        238. + step * (i as f32 + 0.5),
                        WIDTH,
                        step,
                    );
                }
            }
            Page::Sync => {
                let sy = SyncLayout::new(p.height());
                add(Action::Address, 29., sy.server, 332., 40.);
                add(Action::Secret, 29., sy.key, 332., 40.);
                for (i, mins) in INTERVAL.into_iter().enumerate() {
                    add(
                        Action::Interval(mins),
                        29. + 83. * i as f32,
                        sy.interval,
                        83.,
                        36.,
                    );
                }
                add(Action::Connect, LEFT, sy.connect, WIDTH, 42.);
                if !p.data.sync.is_empty() {
                    add(Action::Disconnect, LEFT, sy.connect + 55., WIDTH, 36.);
                }
            }
        }
        targets
    }
}
struct Target {
    action: Action,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}
impl Target {
    fn contains(&self, x: f32, y: f32) -> bool {
        (self.x..self.x + self.w).contains(&x)
            && (self.y - self.h / 2. ..self.y + self.h / 2.).contains(&y)
    }
}

fn group(c: &Canvas, top: f32, height: f32) {
    c.box_fill(LEFT, top, WIDTH, height, 15., 0x21c9d9f9);
    c.box_fill(
        LEFT + 1.,
        top + 1.,
        WIDTH - 2.,
        height - 2.,
        14.,
        0xff232a35,
    );
}
fn divider(c: &Canvas, y: f32) {
    c.box_fill(60., y.round(), 300., 1., 0., 0x1acbdcff);
}
fn section(c: &mut Canvas, label: &str, top: f32) {
    c.label(label, 20., top - 18., 310., 13, true, false, 0xffcbd3df);
}
fn chevron(c: &Canvas, x: f32, y: f32, col: u32) {
    c.line(x - 2., y - 4., x + 2., y, 1.5, col);
    c.line(x + 2., y, x - 2., y + 4., 1.5, col);
}
fn switch(c: &Canvas, y: f32, on: bool, disabled: bool, over: bool) {
    let track = match (disabled, on, over) {
        (true, _, _) => 0xff38414e,
        (_, true, true) => 0xff87bff1,
        (_, true, false) => 0xff67adeb,
        (_, false, true) => 0xff636e80,
        _ => 0xff4b5565,
    };
    c.box_fill(324., y - 10., 36., 20., 10., track);
    let x = if on { 342. } else { 326. };
    c.box_fill(x, y - 7., 16., 16., 8., 0x35000000);
    c.box_fill(x, y - 8., 16., 16., 8., if disabled { DIM } else { WHITE });
}
fn hover(c: &Canvas, y: f32, h: f32) {
    c.box_fill(20., y - h / 2. + 3., 350., h - 6., 10., 0x18bad8ff);
}

fn glyph(c: &Canvas, action: Action, x: f32, y: f32, color: u32) {
    let line = |a: f32, b: f32, d: f32, e: f32| c.line(x + a, y + b, x + d, y + e, 1.65, color);
    let dot = |a: f32, b: f32| c.box_fill(x + a - 1., y + b - 1., 2., 2., 1., color);
    let rect = |a: f32, b: f32, w: f32, h: f32| {
        line(a + 1., b, a + w - 1., b);
        line(a + 1., b + h, a + w - 1., b + h);
        line(a, b + 1., a, b + h - 1.);
        line(a + w, b + 1., a + w, b + h - 1.);
        for (p, q, start) in [
            (a, b, 180.),
            (a + w - 2., b, 270.),
            (a + w - 2., b + h - 2., 0.),
            (a, b + h - 2., 90.),
        ] {
            c.arc(x + p, y + q, 2., start, 90., 1.4, color);
        }
    };
    match action {
        Action::Floating => {
            rect(-3., -7., 11., 10.);
            line(-5., -3., -8., -3.);
            line(-8., -3., -8., 7.);
            line(-8., 7., 3., 7.);
            line(3., 7., 3., 5.);
        }
        Action::KeepIcon => {
            line(-8., 1., -5., -5.);
            line(8., 1., 5., -5.);
            line(-5., -5., 5., -5.);
            line(-8., 1., -3., 1.);
            line(8., 1., 3., 1.);
            line(-3., 1., -2., 3.);
            line(3., 1., 2., 3.);
            line(-2., 3., 2., 3.);
            line(-8., 1., -8., 6.);
            line(8., 1., 8., 6.);
            line(-8., 6., 8., 6.);
        }
        Action::Startup | Action::Quit => {
            c.arc(x - 7., y - 6., 14., -55., 290., 1.6, color);
            line(0., -8., 0., 0.);
        }
        Action::Opacity(_) => {
            c.arc(x - 7., y - 7., 14., 0., 360., 1.45, color);
            let half = std::array::from_fn::<_, 17, _>(|i| {
                let (s, t) = (i as f32 * std::f32::consts::PI / 16.).sin_cos();
                point(x + 6.6 * s, y - 6.6 * t)
            });
            c.polygon(&half, color);
        }
        Action::TrayOptions => {
            rect(-8., -6., 16., 12.);
            line(-5., -2., 5., -2.);
            line(-5., 2., 2., 2.);
        }
        Action::OpenSync => {
            c.arc(x - 7., y - 7., 14., 190., 145., 1.45, color);
            line(6.5, -7.5, 6.5, -2.5);
            line(6.5, -2.5, 1.5, -2.5);
            c.arc(x - 7., y - 7., 14., 10., 145., 1.45, color);
            line(-6.5, 7.5, -6.5, 2.5);
            line(-6.5, 2.5, -1.5, 2.5);
        }
        Action::DailyChecks => {
            c.arc(x - 7., y - 7., 14., 0., 360., 1.45, color);
            line(0., -4.5, 0., 0.);
            line(0., 0., 3.5, 2.);
        }
        Action::Update => {
            c.arc(x - 7., y - 7., 14., 0., 360., 1.4, color);
            line(-3.5, 0., -1., 2.5);
            line(-1., 2.5, 4., -2.5);
        }
        Action::Secret | Action::Address => {
            rect(-6., -6., 12., 13.);
            c.box_fill(x - 3., y - 8., 6., 4., 1.5, color);
            line(-3., 0., 3., 0.);
            line(-3., 3., 1., 3.);
        }
        _ => {
            dot(-4., 0.);
            dot(0., 0.);
            dot(4., 0.);
        }
    }
}

impl Panel {
    pub(super) fn preferences_hit(&self, x: f32, y: f32) -> Action {
        // The preview rows are pointer shortcuts for the two line selectors.
        // Keep only the selectors in the keyboard tab order.
        if MAC_EDITOR
            && matches!(self.page, Page::Tray(_))
            && (80. ..364.).contains(&x)
            && (105. ..153.).contains(&y)
        {
            return Action::EditLine(usize::from(y >= 129.));
        }
        if let Some(t) = Layout::new(self.height())
            .controls(self)
            .iter()
            .find(|t| t.contains(x, y))
        {
            return t.action;
        }
        if y < 56. { Action::Drag } else { Action::None }
    }

    pub(super) fn settings_actions(&self) -> Vec<Action> {
        Layout::new(self.height())
            .controls(self)
            .iter()
            .map(|t| t.action)
            .collect()
    }

    pub(super) fn preferences(&self, c: &mut Canvas) {
        match self.page {
            Page::Sync => self.sync_view(c),
            Page::Tray(index) => self.tray_view(c, index),
            Page::Main => self.settings_view(c),
        }
    }

    fn row(&self, c: &mut Canvas, action: Action, y: f32, label: &str, detail: &str) {
        let enabled = action != Action::KeepIcon || self.config.floating;
        let over = enabled && self.focus == action;
        let y = y.round();
        if over {
            hover(c, y, Layout::new(self.height()).row);
        }
        let col = if enabled { ICE } else { DIM };
        glyph(c, action, 39., y, col);
        let cy = if detail.is_empty() { y } else { y - 9. };
        c.label(
            label,
            60.,
            cy,
            251.,
            13,
            true,
            false,
            if enabled { WHITE } else { 0xffc2c9d4 },
        );
        if !detail.is_empty() {
            c.text(detail, 60., y + 10., 256., 11, DIM);
        }
        let value = match action {
            Action::Floating => self.config.floating,
            Action::KeepIcon => self.config.icon_visible(),
            Action::Startup => self.startup,
            Action::DailyChecks => self.config.check_daily,
            _ => {
                chevron(c, 350., y, if over { WHITE } else { DIM });
                return;
            }
        };
        switch(c, y, value, !enabled, over);
    }

    fn settings_view(&self, c: &mut Canvas) {
        let l = Layout::new(self.height());
        let y = Layout::WINDOW;
        self.back_button(c, "Settings", Action::Menu);
        section(c, "Window", y);
        group(
            c,
            y,
            3. * l.row + 78. + ((self.height() - 670.) / 12.).round(),
        );
        self.row(
            c,
            Action::Floating,
            y + l.row * 0.5,
            "Floating window",
            "Keep Tokn open when you click away",
        );
        divider(c, y + l.row);
        self.row(
            c,
            Action::KeepIcon,
            y + l.row * 1.5,
            if MAC_EDITOR {
                "Show menu bar icon"
            } else {
                "Show tray icon"
            },
            if !self.config.floating {
                "Required when floating is off"
            } else {
                "Keep the icon visible while floating"
            },
        );
        divider(c, y + l.row * 2.);
        self.row(
            c,
            Action::Startup,
            y + l.row * 2.5,
            if MAC_EDITOR {
                "Start with macOS"
            } else {
                "Start with Windows"
            },
            if self.message.is_empty() {
                "Open Tokn when you sign in"
            } else {
                &self.message
            },
        );
        divider(c, y + l.row * 3.);
        let cy = l.opacity();
        glyph(c, Action::Opacity(0), 39., cy - 32., ICE);
        c.label("Opacity", 60., cy - 32., 180., 13, true, false, WHITE);
        // Preserve settings saved by earlier versions until the user picks a preset.
        if !OPACITY.contains(&self.config.opacity) {
            c.end(
                &format!("Current {}%", self.config.opacity),
                360.,
                cy - 32.,
                135.,
                12,
                DIM,
            );
        }
        self.segments(
            c,
            OPACITY_LEFT,
            cy,
            OPACITY_WIDTH,
            &OPACITY.map(Action::Opacity),
            Action::Opacity(self.config.opacity),
        );

        section(c, "Usage", l.usage);
        group(c, l.usage, l.row * 2.);
        let mut labels = self
            .config
            .lines
            .into_iter()
            .filter(|n| *n != 0)
            .map(|n| Settings::CHOICES[n])
            .collect::<Vec<_>>()
            .join("  ·  ");
        if labels.is_empty() {
            labels = "No metrics selected".into();
        }
        self.row(
            c,
            Action::TrayOptions,
            l.usage + l.row * 0.5,
            TRAY_LABEL,
            &labels,
        );
        divider(c, l.usage + l.row);
        self.row(
            c,
            Action::OpenSync,
            l.usage + l.row * 1.5,
            "Device sync",
            if self.data.sync.is_empty() {
                "This device only"
            } else {
                &self.data.sync
            },
        );
        section(c, "Updates", l.updates);
        group(c, l.updates, l.row * 2.);
        self.row(
            c,
            Action::DailyChecks,
            l.updates + l.row * 0.5,
            "Check daily",
            "Look for new releases on GitHub",
        );
        divider(c, l.updates + l.row);
        let update = crate::updates::state();
        let y = (l.updates + l.row * 1.5).round();
        let busy = matches!(update, State::Checking | State::Installing);
        let idle = matches!(update, State::Idle);
        let status = match &update {
            State::Current => "Up to date".to_owned(),
            State::Idle => "Not checked yet".to_owned(),
            _ => update.label(),
        };
        glyph(
            c,
            if matches!(update, State::Current) {
                Action::Update
            } else {
                Action::OpenSync
            },
            39.,
            y,
            if idle { DIM } else { ICE },
        );
        let size = if c.text_width(&status, 12, false) > 146. {
            11
        } else {
            12
        };
        c.text(
            &status,
            60.,
            y,
            146.,
            size,
            if matches!(update, State::Error(_)) {
                0xffffb1ae
            } else {
                WHITE
            },
        );
        let over = self.focus == Action::Update && !busy;
        c.box_fill(
            211.,
            y - 17.,
            150.,
            34.,
            9.,
            if over { 0xff455770 } else { 0xff344156 },
        );
        c.center(
            update.button(),
            211.,
            y,
            150.,
            12,
            true,
            if busy { DIM } else { ICE },
        );
        c.logo(19., l.footer - 12.);
        c.text(
            concat!("Tokn ", env!("CARGO_PKG_VERSION")),
            49.,
            l.footer,
            172.,
            12,
            DIM,
        );
        let over = self.focus == Action::Quit;
        if over {
            c.box_fill(263., l.footer - 18., 111., 36., 10., 0x20ff9999);
        }
        let col = if over { 0xffffb1ae } else { DIM };
        glyph(c, Action::Quit, 286., l.footer, col);
        c.label("Quit Tokn", 303., l.footer, 68., 13, true, false, col);
    }

    fn segments(
        &self,
        c: &mut Canvas,
        x: f32,
        y: f32,
        width: f32,
        actions: &[Action],
        selected: Action,
    ) {
        let w = width / actions.len() as f32;
        c.box_fill(x, y - 17., width, 34., 10., 0xff161c25);
        for (i, &action) in actions.iter().enumerate() {
            let left = x + w * i as f32;
            let on = selected == action;
            let over = self.focus == action;
            if on || over {
                c.box_fill(
                    left + 2.,
                    y - 15.,
                    w - 4.,
                    30.,
                    8.,
                    if on && over {
                        0xff53667d
                    } else if on {
                        0xff43536a
                    } else {
                        0xff2e3a4b
                    },
                );
            }
            let label = match action {
                Action::Opacity(v) => format!("{v}%"),
                Action::Interval(v) => format!("{v} min"),
                Action::EditLine(0) => "Top line".into(),
                Action::EditLine(_) => "Bottom line".into(),
                _ => unreachable!(),
            };
            c.center(
                &label,
                left,
                y,
                w,
                12,
                on,
                if on || over { WHITE } else { DIM },
            );
        }
    }
}

fn metric_step(height: f32) -> f32 {
    ((height - 254.) / Settings::CHOICES.len() as f32).floor()
}

struct SyncLayout {
    server: f32,
    key: f32,
    interval: f32,
    connect: f32,
}
impl SyncLayout {
    fn new(height: f32) -> Self {
        let gap = ((height - 670.) / 5.).round();
        let server = 200. + gap;
        let key = server + 85. + gap;
        let interval = key + 81. + gap;
        let connect = interval + 74. + gap;
        Self {
            server,
            key,
            interval,
            connect,
        }
    }
}
impl Panel {
    fn tray_view(&self, c: &mut Canvas, index: usize) {
        self.back_button(c, TRAY_LABEL, Action::Menu);
        section(c, "Preview", 90.);
        let mac_toggle = MAC_EDITOR && self.config.lines != [0, 0];
        if mac_toggle {
            c.end("Click the logo to toggle it", 370., 72., 220., 12, DIM);
        }
        group(c, 90., 78.);
        let visible = !MAC_EDITOR || self.config.logo || self.config.lines == [0, 0];
        c.box_fill(
            29.,
            108.,
            42.,
            42.,
            12.,
            if self.focus == Action::Logo {
                0xff44546c
            } else {
                0xff171c25
            },
        );
        if visible {
            c.logo(38., 117.);
        } else {
            glyph(c, Action::Logo, 50., 129., DIM);
        }
        let values = self.config.bar(&self.data);
        for (i, &choice) in self.config.lines.iter().enumerate() {
            let y = 117. + 24. * i as f32;
            let col = if choice == 0 { DIM } else { WHITE };
            let text = &values[i];
            c.text(Settings::CHOICES[choice], 88., y, 136., 13, col);
            c.end(
                if text.is_empty() { "—" } else { text },
                356.,
                y,
                128.,
                13,
                if text.is_empty() { DIM } else { ICE },
            );
        }
        self.segments(
            c,
            LEFT,
            202.,
            WIDTH,
            &[Action::EditLine(0), Action::EditLine(1)],
            Action::EditLine(index),
        );
        let step = metric_step(self.height());
        group(c, 238., Settings::CHOICES.len() as f32 * step);
        for (i, name) in Settings::CHOICES.iter().enumerate() {
            let y = 238. + (i as f32 + 0.5) * step;
            let on = self.config.lines[index] == i;
            if self.focus == Action::Choose(i) {
                hover(c, y, step);
            }
            if i > 0 {
                c.box_fill(31., (y - step / 2.).round(), 328., 1., 0., 0x16cbdcff);
            }
            c.label(
                name,
                33.,
                y,
                260.,
                13,
                on,
                false,
                if on { ICE } else { WHITE },
            );
            if on {
                c.line(339., y, 343., y + 4., 1.9, ICE);
                c.line(343., y + 4., 351., y - 5., 1.9, ICE);
            }
        }
    }

    fn sync_view(&self, c: &mut Canvas) {
        self.back_button(c, "Device sync", Action::Menu);
        let s = SyncLayout::new(self.height());
        let paired = !self.data.sync.is_empty();
        let status = if !self.message.is_empty() && (self.message != "Connecting…" || !paired) {
            self.message.clone()
        } else if self.data.failed > 0 {
            format!("{} files unavailable", self.data.failed)
        } else if self.data.pending > 0 {
            format!("Indexing · {} files remaining", self.data.pending)
        } else if paired {
            self.data.sync.clone()
        } else {
            "This device only".into()
        };
        group(c, 70., 64.);
        glyph(c, Action::OpenSync, 40., 102., ICE);
        c.label("Sync status", 63., 92., 285., 13, true, false, WHITE);
        c.text(&status, 63., 112., 300., 12, ICE);
        let top = s.server - 49.;
        group(c, top, s.interval + 32. - top);
        for (action, cy, label, value, prompt) in [
            (
                Action::Address,
                s.server,
                "Server address",
                self.link.address.as_str(),
                "Click to paste address",
            ),
            (
                Action::Secret,
                s.key,
                "Pairing key",
                if self.link.secret.is_empty() {
                    ""
                } else {
                    "••••••••••••••••"
                },
                "Click to paste key",
            ),
        ] {
            c.label(label, 30., cy - 32., 310., 13, true, false, WHITE);
            let over = self.focus == action;
            c.box_fill(
                29.,
                cy - 20.,
                332.,
                40.,
                9.,
                if over { 0x7790c8ff } else { 0x17c6daff },
            );
            c.box_fill(30., cy - 19., 330., 38., 8., 0xff171c25);
            c.text(
                if value.is_empty() { prompt } else { value },
                41.,
                cy,
                276.,
                13,
                if value.is_empty() { DIM } else { WHITE },
            );
            glyph(c, action, 341., cy, if over { WHITE } else { ICE });
        }
        c.label(
            "Sync every",
            30.,
            s.interval - 32.,
            280.,
            13,
            true,
            false,
            WHITE,
        );
        self.segments(
            c,
            29.,
            s.interval,
            332.,
            &INTERVAL.map(Action::Interval),
            Action::Interval(self.link.minutes),
        );
        c.box_fill(
            LEFT,
            s.connect - 21.,
            WIDTH,
            42.,
            11.,
            if self.focus == Action::Connect {
                0xff42648a
            } else {
                0xff334b68
            },
        );
        c.center(
            if paired { "Sync now" } else { "Connect" },
            LEFT,
            s.connect,
            WIDTH,
            14,
            true,
            WHITE,
        );
        if paired {
            let over = self.focus == Action::Disconnect;
            if over {
                hover(c, s.connect + 55., 42.);
            }
            c.center(
                "Disconnect",
                LEFT,
                s.connect + 55.,
                WIDTH,
                13,
                true,
                if over { WHITE } else { DIM },
            );
        }
        let y = self.height() - 90.;
        c.box_fill(20., y - 20., 350., 1., 0., RULE);
        c.label("What gets shared", 20., y, 350., 13, true, false, WHITE);
        c.text(
            "Only daily token totals and costs for each model.",
            20.,
            y + 24.,
            350.,
            12,
            DIM,
        );
        c.text(
            "Session titles and messages stay on this device.",
            20.,
            y + 44.,
            350.,
            12,
            DIM,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokn::usage::Agent;

    fn panel() -> Panel {
        Panel {
            settings: true,
            ..Default::default()
        }
    }

    #[test]
    fn settings_controls_follow_the_drawn_rows_at_each_height() {
        let mut p = panel();
        for n in 0..=2 {
            p.data.limits.resize(n, (Agent::Codex, Vec::new()));
            let l = Layout::new(p.height());
            let update = l.updates + 1.5 * l.row;
            assert_eq!(p.hit(286., update), Action::Update);
            assert_eq!(p.hit(190., update), Action::None);
            assert_eq!(p.hit(343., update - l.row), Action::DailyChecks);
            assert_eq!(p.hit(340., p.height() - 35.), Action::Quit);
            assert_eq!(p.hit(300., Layout::WINDOW + 2.5 * l.row), Action::Startup);
            for (i, value) in [75, 80, 85, 90, 95, 100].into_iter().enumerate() {
                let x = 28. + (i as f32 + 0.5) * 334. / 6.;
                assert_eq!(p.hit(x, l.opacity()), Action::Opacity(value));
            }
            assert!(update + 17. < l.footer - 18.);
            for page in [Page::Main, Page::Tray(0), Page::Sync] {
                p.page = page;
                let controls = l.controls(&p);
                p.focus = Action::None;
                for t in controls {
                    assert_eq!(p.hit(t.x + t.w / 2., t.y), t.action);
                    assert_eq!(p.next_focus(false), t.action);
                    p.focus = t.action;
                }
                assert_eq!(p.next_focus(false), Action::Menu);
            }
            p.page = Page::Main;
        }
    }

    #[test]
    fn old_opacity_is_preserved_and_new_defaults_match_a_preset() {
        let mut p = panel();
        assert_eq!(p.config.opacity, 95);
        assert!(
            p.settings_actions()
                .contains(&Action::Opacity(p.config.opacity))
        );
        let legacy: Settings = serde_json::from_str(r#"{"opacity":94}"#).unwrap();
        p.config = legacy;
        assert!(!p.settings_actions().contains(&Action::Opacity(94)));
        assert_eq!(p.config.opacity, 94);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn preview_values_and_labels_select_the_same_line_even_when_hidden() {
        let mut p = panel();
        p.config.lines = [0, 2];
        p.select(Action::TrayOptions);
        for x in [100., 320.] {
            assert_eq!(p.hit(x, 117.), Action::EditLine(0));
            assert_eq!(p.hit(x, 141.), Action::EditLine(1));
        }
        assert_eq!(p.hit(50., 129.), Action::Logo);
        p.select(Action::Menu);
        assert_eq!(p.hit(100., 117.), Action::Floating);
    }

    #[test]
    fn only_enabled_tray_controls_receive_focus() {
        let mut p = panel();
        p.focus = Action::Floating;
        assert_eq!(p.next_focus(false), Action::Startup);
        assert!(p.config.icon_visible());
        p.config.floating = true;
        assert_eq!(p.next_focus(false), Action::KeepIcon);
        assert!(!p.can_auto_hide());
        p.config.lines = [0, 2];
        p.select(Action::TrayOptions);
        assert_eq!(p.hit(68., 201.), Action::EditLine(0));
        assert_eq!(p.hit(271., 201.), Action::EditLine(1));
        assert_eq!(p.hit(130., 256.), Action::Choose(0));
        assert_eq!(p.hit(112., 630.), Action::Choose(9));
        p.select(Action::EditLine(1));
        assert_eq!(p.page, Page::Tray(1));
        p.select(Action::Menu);
        assert!(p.settings);
        assert_eq!(p.page, Page::Main);
        p.select(Action::Menu);
        assert!(!p.settings);
    }

    #[test]
    fn the_address_field_never_displays_a_pasted_pairing_key() {
        let mut p = panel();
        p.paste(Action::Address, "tokn.local:7319".into());
        for value in [
            "a".repeat(64),
            String::new(),
            "https://user:pass@tokn.local".to_string(),
        ] {
            p.paste(Action::Address, value);
            assert_eq!(p.link.address, "tokn.local:7319");
            assert!(!p.message.is_empty());
        }
    }

    #[test]
    fn sync_stays_open_for_pasting_and_clears_the_draft_on_exit() {
        let mut p = panel();
        assert!(p.can_auto_hide());
        p.page = Page::Sync;
        assert!(!p.can_auto_hide());
        assert!(!p.settings_actions().contains(&Action::Disconnect));
        p.data.sync = "Synced".into();
        assert!(p.settings_actions().contains(&Action::Disconnect));
        p.paste(Action::Secret, "a".repeat(64));
        assert!(!p.link.secret.is_empty());
        p.select(Action::Menu);
        assert!(p.link.secret.is_empty());
        assert!(p.message.is_empty());
        assert!(p.settings && p.can_auto_hide());
    }
}
