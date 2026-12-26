//! Windows tray and message loop. The UI thread owns every HWND and GDI object.
#![allow(unsafe_op_in_unsafe_fn)]
use crate::{
    canvas::{self, Buffer, Canvas},
    panel::{Action, Panel},
};
use std::{
    cell::RefCell,
    mem::size_of,
    ptr::{null, null_mut},
    sync::{Arc, Mutex},
    time::Instant,
};
use tokn::collector::{Roots, Snapshot};
use windows_sys::Win32::System::{DataExchange::*, Memory::*};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::{
            Gdi::*,
            GdiPlus::{GdiplusShutdown, GdiplusStartup, GdiplusStartupInput},
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    w,
};

const WM_MOUSELEAVE: u32 = 0x02a3;
const TRAY: u32 = WM_APP + 1;
const UPDATED: u32 = WM_APP + 2;
const SHOW: u32 = WM_APP + 3;
const RELEASE: u32 = WM_APP + 5;
const ANIMATE: usize = 1;
const CLOCK: usize = 2;
const TRANSITION: usize = 3;
const WIDTH: f32 = 390.;
type Inbox = Arc<Mutex<Option<Snapshot>>>;

struct Window {
    panel: Panel,
    inbox: Inbox,
    notify: NOTIFYICONDATAW,
    frame: Option<Buffer>,
    frost: Option<canvas::Frost>,
    previous: Option<(Buffer, Instant)>,
    scale: f32,
    width: i32,
    height: i32,
    start: Instant,
    motion: bool,
    animated: bool,
    taskbar: u32,
    dismissed: Option<Instant>,
    in_menu: bool,
    in_tray: bool,
}
thread_local! {static APP:RefCell<Option<Window>>=const{RefCell::new(None)};}
fn with<T>(f: impl FnOnce(&mut Window) -> T) -> T {
    APP.with_borrow_mut(|state| f(state.as_mut().expect("window initialized")))
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
unsafe fn cursor() -> POINT {
    let mut p = POINT::default();
    GetCursorPos(&mut p);
    p
}
unsafe fn refresh(hwnd: HWND) {
    with(|app| app.frame = None);
    InvalidateRect(hwnd, null(), 0);
}
unsafe fn transition(hwnd: HWND) {
    let fading = with(|app| {
        if app.motion
            && let Some(frame) = app.frame.take()
        {
            app.previous = Some((frame, Instant::now()));
            return true;
        }
        false
    });
    if fading {
        SetTimer(hwnd, TRANSITION, 16, None);
    }
    refresh(hwnd);
}
unsafe fn layout(hwnd: HWND, anchor: bool) {
    KillTimer(hwnd, TRANSITION);
    with(|app| app.previous = None);
    let mon = if anchor {
        MonitorFromPoint(cursor(), MONITOR_DEFAULTTONEAREST)
    } else {
        MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
    };
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    GetMonitorInfoW(mon, &mut mi);
    let mut dx = 96;
    let mut dy = 96;
    GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    let area = mi.rcWork;
    let (width, height, corner) = with(|app| {
        let h = app.panel.height();
        app.scale = (dx as f32 / 96.)
            .min((area.bottom - area.top - 20) as f32 / h)
            .min((area.right - area.left - 20) as f32 / WIDTH)
            .max(0.5);
        app.width = (WIDTH * app.scale).round() as i32;
        app.height = (h * app.scale).round() as i32;
        app.frame = None;
        (app.width, app.height, (40. * app.scale) as i32)
    });
    let mut current = RECT::default();
    GetWindowRect(hwnd, &mut current);
    let x = if anchor {
        area.right - width - 10
    } else {
        current.left.min(area.right - width - 10).max(area.left)
    };
    let y = if anchor {
        area.bottom - height - 10
    } else {
        (current.bottom - height)
            .min(area.bottom - height - 10)
            .max(area.top)
    };
    if anchor && IsWindowVisible(hwnd) == 0 {
        let frost = if with(|a| a.panel.config.opacity < 100) {
            canvas::Frost::sample(x, y, width, height)
        } else {
            None
        };
        with(|a| a.frost = frost);
    }
    SetWindowPos(hwnd, HWND_TOPMOST, x, y, width, height, SWP_NOACTIVATE);
    let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, corner, corner);
    if SetWindowRgn(hwnd, region, 1) == 0 {
        DeleteObject(region);
    }
    refresh(hwnd);
}
unsafe fn clipboard(hwnd: HWND) -> String {
    if OpenClipboard(hwnd) == 0 {
        return String::new();
    }
    let h = GetClipboardData(13);
    let mut value = String::new();
    if !h.is_null() {
        let ptr = GlobalLock(h) as *const u16;
        if !ptr.is_null() {
            let units = std::slice::from_raw_parts(ptr, (GlobalSize(h) / 2).min(512));
            let n = units.iter().position(|v| *v == 0).unwrap_or(units.len());
            value = String::from_utf16_lossy(&units[..n]);
            GlobalUnlock(h);
        }
    }
    CloseClipboard();
    value
}
unsafe fn appearance(hwnd: HWND) {
    let (config, tray, present) = with(|app| (app.panel.config, app.notify, app.in_tray));
    SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
    if config.icon_visible() != present {
        let ok = Shell_NotifyIconW(if present { NIM_DELETE } else { NIM_ADD }, &tray) != 0;
        with(|app| app.in_tray = !present && ok);
    }
}
unsafe fn hide(hwnd: HWND) {
    if !with(|a| a.in_tray) {
        return;
    }

    ShowWindow(hwnd, SW_HIDE);
    KillTimer(hwnd, ANIMATE);
    KillTimer(hwnd, CLOCK);
    KillTimer(hwnd, TRANSITION);
    with(|app| app.previous = None);
    with(|app| {
        app.frame = None;
        app.frost = None;
        app.animated = false;
        app.panel.focus = Action::None
    });
}
unsafe fn reveal(hwnd: HWND, activate: bool) {
    layout(hwnd, true);
    ShowWindow(hwnd, if activate { SW_SHOW } else { SW_SHOWNOACTIVATE });
    if activate {
        SetForegroundWindow(hwnd);
    }
    SetTimer(hwnd, CLOCK, 15000, None);
}
unsafe fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(hwnd, &mut ps);
    with(|app| {
        let scale = app.scale;
        if app.frame.is_none() {
            let buffer = Buffer::new(dc, app.width, app.height);
            let mut c = Canvas::new(buffer.dc, scale);
            if app.panel.config.opacity < 100
                && let Some(backdrop) = &mut app.frost
            {
                backdrop.paint(&mut c, app.panel.height());
            }
            app.panel.draw(&mut c);
            app.frame = Some(buffer);
            let animate = app.motion && !app.panel.rings.is_empty();
            if animate != app.animated {
                if animate {
                    SetTimer(hwnd, ANIMATE, 16, None);
                } else {
                    KillTimer(hwnd, ANIMATE);
                }
                app.animated = animate;
            }
        }
        let r = ps.rcPaint;
        if let Some(frame) = &app.frame {
            BitBlt(
                dc,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                frame.dc,
                r.left,
                r.top,
                SRCCOPY,
            );
            if matches!(app.panel.focus, Action::Day(_) | Action::Trend(_))
                && r.bottom as f32 > (app.panel.height() - 275.) * scale
            {
                let mut overlay = Canvas::new(dc, scale);
                app.panel.chart_overlay(&mut overlay);
            }
            if let Some((old, started)) = &app.previous {
                let t = (started.elapsed().as_secs_f32() / 0.135).min(1.);
                let alpha = (255. * (1. - t).powi(3)) as u8;
                if alpha > 0 {
                    AlphaBlend(
                        dc,
                        0,
                        0,
                        app.width,
                        app.height,
                        old.dc,
                        0,
                        0,
                        app.width,
                        app.height,
                        BLENDFUNCTION {
                            BlendOp: 0,
                            BlendFlags: 0,
                            SourceConstantAlpha: alpha,
                            AlphaFormat: 0,
                        },
                    );
                } else {
                    app.previous = None;
                    KillTimer(hwnd, TRANSITION);
                }
            }
            if !app.panel.rings.is_empty() && (r.left as f32) < 36. * scale {
                let c = Canvas::new(dc, scale);
                let angle = if app.motion {
                    (app.start.elapsed().as_secs_f32() * 310.) % 360.
                } else {
                    0.
                };
                for &cy in &app.panel.rings {
                    c.arc(21., cy - 5.5, 11., 0., 360., 1.8, 0xff374759);
                    c.arc(21., cy - 5.5, 11., angle, 148., 1.8, 0xff659ac8);
                    c.arc(21., cy - 5.5, 11., angle + 147., 87., 1.8, 0xff9ad0ff);
                }
            }
        }
    });
    EndPaint(hwnd, &ps);
}
unsafe fn tray_menu(hwnd: HWND) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let visible = IsWindowVisible(hwnd) != 0;
    AppendMenuW(
        menu,
        MF_STRING,
        1,
        if visible {
            w!("Hide Tokn")
        } else {
            w!("Show Tokn")
        },
    );
    AppendMenuW(menu, MF_STRING, 4, w!("Settings…"));
    AppendMenuW(menu, MF_STRING, 2, w!("Back to today"));
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, 3, w!("Quit Tokn"));
    let p = cursor();
    SetForegroundWindow(hwnd);
    with(|a| a.in_menu = true);
    let action = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        p.x,
        p.y,
        0,
        hwnd,
        null(),
    );
    with(|a| a.in_menu = false);
    DestroyMenu(menu);
    match action {
        1 if visible => hide(hwnd),
        1 => reveal(hwnd, true),
        2 => {
            with(|a| {
                a.panel.select(Action::Today);
                a.panel.browsing = false;
                a.panel.settings = false;
                a.panel.config.header = crate::settings::Period::Day;
            });
            reveal(hwnd, true)
        }
        4 => {
            with(|a| {
                if !a.panel.settings {
                    a.panel.select(Action::Menu)
                }
            });
            reveal(hwnd, true)
        }
        3 => {
            DestroyWindow(hwnd);
        }
        _ => {}
    }
}
unsafe fn focus(hwnd: HWND, action: Action) {
    let (old, scale, height) = with(|app| {
        (
            std::mem::replace(&mut app.panel.focus, action),
            app.scale,
            app.panel.height(),
        )
    });
    if old == action {
        return;
    }
    if old.same_chart(action) {
        let (top, bottom) = if matches!(action, Action::Day(_)) {
            (233., 132.)
        } else {
            (136., 29.)
        };
        let dirty = RECT {
            left: (6. * scale) as i32,
            top: ((height - top) * scale) as i32,
            right: (385. * scale) as i32,
            bottom: ((height - bottom) * scale) as i32,
        };
        InvalidateRect(hwnd, &dirty, 0);
    } else {
        refresh(hwnd)
    }
}
fn hit(lp: LPARAM) -> Action {
    with(|app| {
        app.panel.hit(
            lp as i16 as f32 / app.scale,
            (lp >> 16) as i16 as f32 / app.scale,
        )
    })
}
unsafe fn update(hwnd: HWND) {
    let changed = with(|app| {
        let Some(data) = app.inbox.lock().ok().and_then(|mut slot| slot.take()) else {
            return false;
        };
        let height = app.panel.height();
        app.panel.ready = true;
        app.panel.data = data;
        app.panel.height() != height
    });
    let tray = with(|app| {
        let labels = app.panel.config.bar(&app.panel.data);
        let mut lines = vec!["Tokn".to_owned()];
        for (i, s) in labels.iter().enumerate() {
            if !s.is_empty() {
                lines.push(format!(
                    "{} · {}",
                    crate::settings::Settings::CHOICES[app.panel.config.lines[i]],
                    s
                ));
            }
        }
        let tip = wide(&lines.join("\n"));
        if app.notify.szTip.starts_with(&tip) {
            return None;
        }
        app.notify.szTip.fill(0);
        app.notify.szTip[..tip.len()].copy_from_slice(&tip);
        Some(app.notify)
    });
    if let Some(tray) = tray {
        Shell_NotifyIconW(NIM_MODIFY, &tray);
    }
    if IsWindowVisible(hwnd) != 0 {
        if changed {
            layout(hwnd, false)
        }
        refresh(hwnd)
    }
}
unsafe fn motion() {
    let mut enabled: i32 = 1;
    SystemParametersInfoW(
        SPI_GETCLIENTAREAANIMATION,
        0,
        (&mut enabled as *mut i32).cast(),
        0,
    );
    with(|app| app.motion = enabled != 0);
}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if !APP.with(|cell| cell.try_borrow().is_ok_and(|a| a.is_some())) {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => paint(hwnd),
        WM_ACTIVATE
            if wp as u16 == WA_INACTIVE as u16
                && with(|a| !a.in_menu && !a.panel.config.floating && !a.panel.settings) =>
        {
            with(|a| a.dismissed = Some(Instant::now()));
            hide(hwnd)
        }
        WM_CLOSE => hide(hwnd),
        WM_DESTROY => {
            let tray = with(|a| a.notify);
            Shell_NotifyIconW(NIM_DELETE, &tray);
            PostQuitMessage(0);
        }
        WM_SETTINGCHANGE => {
            motion();
            refresh(hwnd)
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            PostMessageW(hwnd, WM_APP + 4, 0, 0);
        }
        m if m == WM_APP + 4 => layout(hwnd, false),
        SHOW => reveal(hwnd, true),
        TRAY => match lp as u32 {
            WM_LBUTTONUP => {
                if with(|a| {
                    a.dismissed
                        .take()
                        .is_some_and(|t| t.elapsed().as_millis() < 240)
                }) {
                    return 0;
                }
                if IsWindowVisible(hwnd) != 0 {
                    hide(hwnd)
                } else {
                    reveal(hwnd, true)
                }
            }
            WM_RBUTTONUP => tray_menu(hwnd),
            _ => {}
        },
        RELEASE if wp != 0 => {
            DestroyWindow(hwnd);
        }
        RELEASE => {
            if IsWindowVisible(hwnd) != 0 {
                refresh(hwnd)
            }
        }
        UPDATED => update(hwnd),
        WM_TIMER if wp == TRANSITION => {
            InvalidateRect(hwnd, null(), 0);
        }
        WM_TIMER if wp == ANIMATE => {
            with(|a| {
                for &cy in &a.panel.rings {
                    let rect = RECT {
                        left: (17. * a.scale) as i32,
                        top: ((cy - 9.) * a.scale) as i32,
                        right: (36. * a.scale).ceil() as i32,
                        bottom: ((cy + 9.) * a.scale).ceil() as i32,
                    };
                    InvalidateRect(hwnd, &rect, 0);
                }
            });
        }
        WM_TIMER if wp == CLOCK => update(hwnd),
        WM_SETCURSOR if lp as u16 == HTCLIENT as u16 => {
            let actionable = with(|a| {
                !matches!(
                    a.panel.focus,
                    Action::None | Action::Drag | Action::Quota(..) | Action::Row(_)
                )
            });
            SetCursor(LoadCursorW(
                null_mut(),
                if actionable { IDC_HAND } else { IDC_ARROW },
            ));
            return 1;
        }
        WM_MOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            TrackMouseEvent(&mut t);
            focus(hwnd, hit(lp));
        }
        WM_MOUSELEAVE => focus(hwnd, Action::None),
        WM_MOUSEWHEEL if with(|a| a.panel.browsing) => {
            if with(|a| a.panel.scroll(-((wp >> 16) as i16 as f32) / 120.)) {
                transition(hwnd)
            }
        }
        WM_RBUTTONUP => tray_menu(hwnd),
        WM_LBUTTONDOWN if hit(lp) == Action::Drag => {
            ReleaseCapture();
            SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
        }
        WM_LBUTTONUP => {
            let action = hit(lp);
            if action == Action::Quit {
                DestroyWindow(hwnd);
            } else {
                if matches!(action, Action::Address | Action::Secret) {
                    let s = clipboard(hwnd);
                    with(|a| a.panel.paste(action, s));
                } else {
                    with(|a| a.panel.select(action));
                }
                if matches!(
                    action,
                    Action::Floating | Action::KeepIcon | Action::Opacity(_)
                ) {
                    appearance(hwnd);
                }
                if !matches!(
                    action,
                    Action::None | Action::Drag | Action::Quota(..) | Action::Row(_)
                ) {
                    transition(hwnd)
                }
            }
        }
        WM_KEYDOWN => match wp as u16 {
            VK_ESCAPE => {
                if with(|a| a.panel.settings || a.panel.browsing) {
                    with(|a| {
                        a.panel.select(if a.panel.settings {
                            Action::Menu
                        } else {
                            Action::Sessions
                        })
                    });
                    transition(hwnd);
                } else if with(|a| matches!(a.panel.focus, Action::Quota(..) | Action::Row(_))) {
                    focus(hwnd, Action::None)
                } else {
                    hide(hwnd)
                }
            }
            VK_TAB if with(|a| !a.panel.browsing && !a.panel.settings) => {
                let next = with(|a| {
                    let actions: Vec<_> = a
                        .panel
                        .data
                        .limits
                        .iter()
                        .enumerate()
                        .flat_map(|(i, (_, v))| (0..v.len()).map(move |j| Action::Quota(i, j)))
                        .collect();
                    let idx = actions
                        .iter()
                        .position(|v| *v == a.panel.focus)
                        .map_or(0, |i| i + 1);
                    actions.get(idx).copied().unwrap_or_default()
                });
                focus(hwnd, next);
            }
            VK_LEFT | VK_RIGHT | VK_HOME if with(|a| a.panel.browsing && !a.panel.settings) => {
                with(|a| match wp as u16 {
                    VK_HOME => a.panel.history_page = 0,
                    key => a.panel.select(Action::HistoryPage(key == VK_RIGHT)),
                });
                transition(hwnd);
            }
            VK_LEFT | VK_RIGHT | VK_HOME if with(|a| !a.panel.settings) => {
                with(|app| {
                    let p = &mut app.panel;
                    let today = chrono::Local::now().date_naive();
                    let day = p.selected.unwrap_or(today);
                    let offset = if wp as u16 == VK_LEFT { 1 } else { -1 };
                    let days = if wp as u16 == VK_HOME {
                        0
                    } else {
                        ((today - day).num_days() + offset).clamp(0, 364)
                    };
                    p.select(Action::Day(today - chrono::Days::new(days as u64)));
                    p.back = ((days as usize) / 7).saturating_sub(14).min(24);
                });
                refresh(hwnd)
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        },
        m if m == with(|a| a.taskbar) => {
            let tray = with(|a| a.notify);
            if with(|a| a.panel.config.icon_visible()) {
                let added = Shell_NotifyIconW(NIM_ADD, &tray) != 0;
                with(|a| a.in_tray = added);
                if added
                    && !with(|a| a.panel.config.floating)
                    && IsWindowVisible(hwnd) != 0
                    && GetForegroundWindow() != hwnd
                {
                    hide(hwnd)
                }
            }
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

pub fn run(roots: Roots) {
    unsafe {
        let name = w!("Tokn.Native.Panel.1");
        if std::env::args_os().any(|a| a == "--after-update") {
            for _ in 0..100 {
                if FindWindowW(name, null()).is_null() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        let existing = FindWindowW(name, null());
        if !existing.is_null() {
            PostMessageW(existing, SHOW, 0, 0);
            return;
        }
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut token = 0;
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        if GdiplusStartup(&mut token, &input, null_mut()) != 0 {
            return;
        }
        let icon = canvas::icon();
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: GetModuleHandleW(null()),
            hIcon: icon,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: name,
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
            name,
            w!("Tokn"),
            WS_POPUP,
            0,
            0,
            390,
            766,
            null_mut(),
            null_mut(),
            class.hInstance,
            null(),
        );
        if hwnd.is_null() {
            return;
        }
        let mut notify = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_TIP | NIF_MESSAGE,
            uCallbackMessage: TRAY,
            hIcon: icon,
            ..Default::default()
        };
        notify.szTip[..5].copy_from_slice(&wide("Tokn"));
        let inbox = Inbox::default();
        let taskbar = RegisterWindowMessageW(w!("TaskbarCreated"));
        APP.set(Some(Window {
            panel: Panel {
                config: crate::settings::Settings::load(),
                ..Default::default()
            },
            in_menu: false,
            in_tray: false,
            inbox: inbox.clone(),
            notify,
            frame: None,
            frost: None,
            previous: None,
            scale: 1.,
            width: 390,
            height: 766,
            start: Instant::now(),
            motion: true,
            animated: false,
            taskbar,
            dismissed: None,
        }));
        motion();
        appearance(hwnd);
        let has_tray = with(|a| a.in_tray);
        if !has_tray
            || with(|a| a.panel.config.floating)
            || std::env::args_os().any(|a| a == "--show")
        {
            reveal(hwnd, false)
        }
        let target = hwnd as usize;
        crate::updates::start(move |quit| {
            PostMessageW(target as HWND, RELEASE, usize::from(quit), 0);
        });
        std::thread::spawn(move || {
            tokn::sync::monitor(roots, move |snapshot| {
                if let Ok(mut slot) = inbox.lock() {
                    *slot = Some(snapshot);
                }
                PostMessageW(target as HWND, UPDATED, 0, 0) != 0
            })
        });
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        APP.set(None);
        DestroyIcon(icon);
        GdiplusShutdown(token);
    }
}
