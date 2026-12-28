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
const REFLOW: u32 = WM_APP + 4;
const RELEASE: u32 = WM_APP + 5;
const ANIMATE: usize = 1;
const CLOCK: usize = 2;
const TRANSITION: usize = 3;
const FADE: usize = 4;
const DEACTIVATE: usize = 5;
mod placement;
mod tray;
use placement::Anchor;
type Inbox = Arc<Mutex<Option<Snapshot>>>;

struct Window {
    panel: Panel,
    inbox: Inbox,
    notify: NOTIFYICONDATAW,
    icon_dpi: u32,
    frame: Option<Buffer>,
    background: canvas::Backdrop,
    previous: Option<(Buffer, Instant)>,
    scale: f32,
    width: i32,
    height: i32,
    anchored: bool,
    tray_point: Option<POINT>,
    open: bool,
    alpha: u8,
    fade: Option<(u8, Instant)>,
    pressed: Action,
    keyboard_origin: Option<POINT>,
    start: Instant,
    motion: bool,
    animated: bool,
    taskbar: u32,
    tray_v4: bool,
    in_menu: bool,
    in_tray: bool,
}
thread_local! {static APP:RefCell<Option<Window>>=const{RefCell::new(None)};}
fn with<T>(f: impl FnOnce(&mut Window) -> T) -> T {
    APP.with_borrow_mut(|state| f(state.as_mut().expect("window initialized")))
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
unsafe fn layout(hwnd: HWND, opening: bool) {
    KillTimer(hwnd, TRANSITION);
    with(|app| app.previous = None);
    let anchored = with(|a| {
        if opening {
            a.anchored = true;
        }
        a.anchored && a.in_tray
    });
    let icon = if anchored { tray::anchor() } else { None };
    let (mon, anchor) = if let Some(p) = icon {
        (
            MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST),
            Anchor::Tray(p),
        )
    } else if opening {
        (
            MonitorFromPoint(cursor(), MONITOR_DEFAULTTONEAREST),
            Anchor::Corner,
        )
    } else {
        let mut current = RECT::default();
        GetWindowRect(hwnd, &mut current);
        (
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
            Anchor::Moved(current),
        )
    };
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(mon, &mut mi) == 0 {
        return;
    }
    let mut dx = 96;
    let mut dy = 96;
    if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) < 0 || dx == 0 {
        dx = GetDpiForWindow(hwnd).max(96);
    }
    let placement::Placement {
        x,
        y,
        width,
        height,
        scale,
    } = placement::fit(
        mi.rcWork,
        mi.rcMonitor,
        dx,
        with(|a| a.panel.height()),
        anchor,
    );
    let corner = (40. * scale).round() as i32;
    with(|app| {
        app.scale = scale;
        app.width = width;
        app.height = height;
        app.frame = None;
    });
    if opening && IsWindowVisible(hwnd) == 0 {
        // Sample before showing the window even at 100%. The user can lower
        // opacity while it is open, when sampling would capture Tokn itself.
        let frost = canvas::Frost::sample(x, y, width, height);
        with(|a| a.background = canvas::Backdrop::new(frost));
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
fn eased_alpha(from: u8, opening: bool, elapsed: f32) -> u8 {
    let (to, duration) = if opening { (255., 0.125) } else { (0., 0.095) };
    let t = (elapsed / duration).min(1.);
    (to + (from as f32 - to) * (1. - t).powi(3)).round() as u8
}
unsafe fn fade_tick(hwnd: HWND) {
    let Some((alpha, target)) = with(|a| {
        let (from, start) = a.fade?;
        let target = if a.open { 255 } else { 0 };
        let alpha = if a.motion {
            eased_alpha(from, a.open, start.elapsed().as_secs_f32())
        } else {
            target
        };
        Some((alpha, target))
    }) else {
        return;
    };
    if alpha == target {
        finish_fade(hwnd);
    } else {
        with(|a| a.alpha = alpha);
        SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
    }
}
unsafe fn finish_fade(hwnd: HWND) {
    KillTimer(hwnd, FADE);
    let alpha = with(|a| {
        a.fade = None;
        a.alpha = if a.open { 255 } else { 0 };
        a.alpha
    });
    SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
    if alpha == 0 {
        ShowWindow(hwnd, SW_HIDE);
        with(|a| {
            a.frame = None;
            a.background = canvas::Backdrop::default();
        });
    }
}
unsafe fn fade(hwnd: HWND) {
    let animate = with(|a| {
        a.fade = Some((a.alpha, Instant::now()));
        a.motion && a.alpha != if a.open { 255 } else { 0 }
    });
    if !animate || SetTimer(hwnd, FADE, 15, None) == 0 {
        finish_fade(hwnd);
    }
}
unsafe fn hide(hwnd: HWND) {
    if !with(|a| a.open && a.in_tray) {
        return;
    }
    cancel_press(hwnd);
    with(|a| {
        a.open = false;
        a.previous = None;
        a.animated = false;
        a.keyboard_origin = None;
        a.tray_point = None;
        a.panel.reset_navigation();
    });
    KillTimer(hwnd, ANIMATE);
    KillTimer(hwnd, TRANSITION);
    KillTimer(hwnd, DEACTIVATE);
    fade(hwnd);
}
unsafe fn reveal(hwnd: HWND, activate: bool) {
    tray::tooltip();
    let opening = with(|a| !std::mem::replace(&mut a.open, true));
    if opening {
        // The first visible frame must contain the new page, even when animations
        // are disabled. Reversing a dismissal keeps its last composited opacity.
        SetLayeredWindowAttributes(hwnd, 0, with(|a| a.alpha), LWA_ALPHA);
    }
    layout(hwnd, opening);
    ShowWindow(hwnd, if activate { SW_SHOW } else { SW_SHOWNOACTIVATE });
    UpdateWindow(hwnd);
    if opening {
        fade(hwnd);
    }
    if activate {
        SetForegroundWindow(hwnd);
    }
}
unsafe fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(hwnd, &mut ps);
    with(|app| {
        if !app.open {
            return;
        }
        let scale = app.scale;
        if app.frame.is_none() {
            let buffer = Buffer::new(dc, app.width, app.height);
            app.background
                .paint(&buffer, app.width, app.height, app.panel.config.opacity);
            let mut c = Canvas::new(buffer.dc, scale);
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
fn hit_at(x: i32, y: i32) -> Action {
    with(|app| {
        if !app.open || !(0..app.width).contains(&x) || !(0..app.height).contains(&y) {
            return Action::None;
        }
        app.panel.hit(x as f32 / app.scale, y as f32 / app.scale)
    })
}
fn unpack_point(packed: u32) -> POINT {
    POINT {
        x: packed as i16 as i32,
        y: (packed >> 16) as i16 as i32,
    }
}
fn hit(lp: LPARAM) -> Action {
    let p = unpack_point(lp as u32);
    hit_at(p.x, p.y)
}
unsafe fn cancel_press(hwnd: HWND) {
    with(|a| a.pressed = Action::None);
    if GetCapture() == hwnd {
        ReleaseCapture();
    }
}
fn released(pressed: Action, over: Action) -> bool {
    pressed.clickable() && pressed == over
}
fn navigate(panel: &mut Panel, key: u16) -> bool {
    if panel.settings {
        return false;
    }
    if panel.browsing {
        return match key {
            VK_HOME => panel.first_history_page(),
            VK_PRIOR | VK_LEFT => panel.page_history(false),
            VK_NEXT | VK_RIGHT => panel.page_history(true),
            _ => false,
        };
    }
    let today = chrono::Local::now().date_naive();
    let age = (today - panel.selected.unwrap_or(today)).num_days();
    let days = match key {
        VK_LEFT => age + 1,
        VK_RIGHT => age - 1,
        VK_HOME => 0,
        _ => return false,
    }
    .clamp(0, 364);
    panel.select(Action::Day(today - chrono::Days::new(days as u64)));
    panel.back = ((days as usize) / 7).saturating_sub(14).min(24);
    panel.focus = Action::None;
    true
}
unsafe fn activate(hwnd: HWND, action: Action) {
    if !action.clickable() {
        return;
    }
    let before = with(|a| a.panel.height());
    match action {
        Action::Quit => {
            DestroyWindow(hwnd);
            return;
        }
        Action::Address | Action::Secret => {
            let value = clipboard(hwnd);
            with(|a| a.panel.paste(action, value));
        }
        Action::HistoryPage(next) => {
            if !with(|a| a.panel.page_history(next)) {
                return;
            }
        }
        _ => with(|a| a.panel.select(action)),
    }
    match action {
        Action::Floating | Action::KeepIcon => tray::appearance(),
        Action::Choose(_) => tray::tooltip(),
        _ => {}
    }
    if with(|a| a.panel.height() != before) {
        layout(hwnd, false)
    } else {
        transition(hwnd)
    }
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
    tray::tooltip();
    if with(|a| a.open) {
        if changed {
            layout(hwnd, false)
        } else {
            refresh(hwnd)
        }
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
        WM_NCHITTEST if !with(|a| a.open) => return HTTRANSPARENT as i16 as LRESULT,
        WM_PAINT => paint(hwnd),
        WM_ACTIVATE if wp as u16 == WA_INACTIVE as u16 => tray::deactivate(hwnd),
        WM_ACTIVATE => {
            KillTimer(hwnd, DEACTIVATE);
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_CLOSE => hide(hwnd),
        WM_DESTROY => {
            let tray = with(|a| a.notify);
            Shell_NotifyIconW(NIM_DELETE, &tray);
            PostQuitMessage(0);
        }
        WM_SETTINGCHANGE => {
            motion();
            tray::refresh_icon();
            if with(|a| !a.motion && a.fade.is_some()) {
                finish_fade(hwnd)
            }
            if with(|a| a.open) {
                layout(hwnd, false)
            }
        }
        WM_ENTERSIZEMOVE => with(|a| a.anchored = false),
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            PostMessageW(hwnd, REFLOW, 0, 0);
        }
        REFLOW => {
            tray::refresh_icon();
            if with(|a| a.open) {
                layout(hwnd, false)
            }
        }
        SHOW => reveal(hwnd, true),
        TRAY => tray::event(hwnd, wp, lp),
        RELEASE if wp != 0 => {
            DestroyWindow(hwnd);
        }
        RELEASE => {
            if with(|a| a.open) {
                refresh(hwnd)
            }
        }
        UPDATED | WM_TIMECHANGE => update(hwnd),
        WM_POWERBROADCAST if wp == PBT_APMRESUMEAUTOMATIC as usize => {
            update(hwnd);
            return 1;
        }
        WM_TIMER if wp == DEACTIVATE => {
            if GetAsyncKeyState(VK_LBUTTON as i32) >= 0 && GetAsyncKeyState(VK_RBUTTON as i32) >= 0
            {
                KillTimer(hwnd, DEACTIVATE);
                tray::auto_hide(hwnd);
            }
        }
        WM_TIMER if wp == FADE => fade_tick(hwnd),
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
            let mut p = cursor();
            ScreenToClient(hwnd, &mut p);
            let shape = match hit_at(p.x, p.y) {
                Action::Drag => IDC_SIZEALL,
                a if a.clickable() => IDC_HAND,
                _ => IDC_ARROW,
            };
            SetCursor(LoadCursorW(null_mut(), shape));
            return 1;
        }
        WM_MOUSEMOVE => {
            // Layered-window updates can generate a move at a stationary cursor.
            // Leave Tab focus in place until the pointer actually moves.
            if let Some(origin) = with(|a| a.keyboard_origin) {
                let p = cursor();
                if p.x == origin.x && p.y == origin.y {
                    return 0;
                }
                with(|a| a.keyboard_origin = None);
            }
            let mut t = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            TrackMouseEvent(&mut t);
            let over = hit(lp);
            let pressed = with(|a| a.pressed);
            focus(
                hwnd,
                if pressed == Action::None || pressed == over {
                    over
                } else {
                    Action::None
                },
            );
        }
        WM_MOUSELEAVE if with(|a| a.keyboard_origin.is_none()) => focus(hwnd, Action::None),
        WM_MOUSEWHEEL if with(|a| a.open && a.panel.browsing && !a.panel.settings) => {
            if with(|a| a.panel.scroll(-((wp >> 16) as i16 as f32) / 120.)) {
                transition(hwnd)
            }
        }
        WM_CONTEXTMENU if with(|a| a.open) => {
            let p = if lp == -1 {
                // Keyboard invocation belongs beside the panel header, even
                // when the pointer is on a different monitor.
                let mut p = with(|a| POINT {
                    x: a.width / 2,
                    y: (32. * a.scale) as i32,
                });
                ClientToScreen(hwnd, &mut p);
                p
            } else {
                unpack_point(lp as u32)
            };
            tray::menu(hwnd, p)
        }
        WM_CAPTURECHANGED => with(|a| a.pressed = Action::None),
        WM_CANCELMODE => {
            cancel_press(hwnd);
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_LBUTTONDOWN => {
            with(|a| a.keyboard_origin = None);
            let action = hit(lp);
            focus(hwnd, action);
            if action == Action::Drag {
                cancel_press(hwnd);
                SendMessageW(
                    hwnd,
                    WM_NCLBUTTONDOWN,
                    HTCAPTION as usize,
                    GetMessagePos() as LPARAM,
                );
            } else if action.clickable() {
                SetCapture(hwnd);
                with(|a| a.pressed = action);
            }
        }
        WM_LBUTTONUP => {
            let pressed = with(|a| a.pressed);
            let over = hit(lp);
            cancel_press(hwnd);
            if released(pressed, over) {
                activate(hwnd, over);
            } else {
                focus(hwnd, over)
            }
        }
        WM_KEYDOWN if !with(|a| a.open) => return 0,
        WM_KEYDOWN => match wp as u16 {
            VK_RETURN | VK_SPACE | VK_ESCAPE if lp & (1 << 30) != 0 => {}
            VK_ESCAPE => {
                if with(|a| a.pressed != Action::None) {
                    cancel_press(hwnd);
                } else if with(|a| a.panel.settings) {
                    activate(hwnd, Action::Menu);
                } else if with(|a| a.panel.browsing) {
                    activate(hwnd, Action::Sessions);
                } else if with(|a| {
                    matches!(
                        a.panel.focus,
                        Action::Quota(..) | Action::Row(_) | Action::Day(_) | Action::Trend(_)
                    )
                }) {
                    focus(hwnd, Action::None)
                } else {
                    hide(hwnd)
                }
            }
            VK_RETURN | VK_SPACE if with(|a| a.keyboard_origin.is_some()) => {
                activate(hwnd, with(|a| a.panel.focus))
            }
            VK_TAB => {
                let reverse = GetKeyState(VK_SHIFT as i32) < 0;
                let p = cursor();
                with(|a| a.keyboard_origin = Some(p));
                focus(hwnd, with(|a| a.panel.next_focus(reverse)));
            }
            key @ (VK_PRIOR | VK_NEXT | VK_LEFT | VK_RIGHT | VK_HOME) => {
                if with(|a| navigate(&mut a.panel, key)) {
                    if with(|a| a.panel.browsing) {
                        transition(hwnd)
                    } else {
                        refresh(hwnd)
                    }
                }
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        },
        m if m != 0 && m == with(|a| a.taskbar) => {
            with(|a| a.in_tray = false);
            tray::refresh_icon();
            tray::appearance();
            if with(|a| !a.in_tray && !a.open) {
                reveal(hwnd, false)
            } else {
                tray::auto_hide(hwnd)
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
            // The class and the tray have independent lifetimes when DPI changes.
            hIcon: CopyIcon(icon),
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
            UnregisterClassW(name, class.hInstance);
            DestroyIcon(class.hIcon);
            DestroyIcon(icon);
            GdiplusShutdown(token);
            return;
        }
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
            notify: tray::notification(hwnd, icon),
            icon_dpi: GetDpiForSystem(),
            frame: None,
            background: canvas::Backdrop::default(),
            previous: None,
            scale: 1.,
            width: 390,
            height: 766,
            anchored: true,
            tray_point: None,
            open: false,
            alpha: 0,
            fade: None,
            pressed: Action::None,
            keyboard_origin: None,
            start: Instant::now(),
            motion: true,
            animated: false,
            taskbar,
            tray_v4: false,
        }));
        motion();
        tray::appearance();
        // The tooltip also needs to age readings, retire reset windows and
        // roll daily totals over while the dashboard is closed.
        SetTimer(hwnd, CLOCK, 15000, None);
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
                // A full message queue is transient. CLOCK can drain the inbox
                // even if this post failed, so only stop for a closed window.
                PostMessageW(target as HWND, UPDATED, 0, 0) != 0 || IsWindow(target as HWND) != 0
            })
        });
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        DestroyIcon(with(|a| a.notify.hIcon));
        APP.set(None);
        UnregisterClassW(name, class.hInstance);
        DestroyIcon(class.hIcon);
        GdiplusShutdown(token);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_and_settings_never_change_the_calendar_behind_them() {
        let day = chrono::Local::now().date_naive() - chrono::Days::new(2);
        let mut p = Panel {
            selected: Some(day),
            settings: true,
            ..Default::default()
        };
        for key in [VK_HOME, VK_RIGHT, VK_LEFT, VK_NEXT, VK_PRIOR] {
            assert!(!navigate(&mut p, key));
        }
        assert_eq!(p.selected, Some(day));
        p.settings = false;
        p.select(Action::Sessions);
        p.data.rows = vec![
            tokn::collector::Row {
                activity: vec![day],
                agent: tokn::usage::Agent::Codex,
                title: String::new(),
                model: String::new(),
                total: 0,
                last: 0,
                active: false,
            };
            30
        ];
        for (key, page) in [(VK_NEXT, 1), (VK_RIGHT, 2), (VK_LEFT, 1), (VK_PRIOR, 0)] {
            assert!(navigate(&mut p, key));
            assert_eq!(p.history_page, page);
        }
        assert!(!navigate(&mut p, VK_HOME));
        assert!(navigate(&mut p, VK_RIGHT));
        assert!(navigate(&mut p, VK_HOME));
        assert_eq!(p.history_page, 0);
        assert_eq!(p.selected, Some(day));
        p.select(Action::Sessions);
        assert!(navigate(&mut p, VK_HOME));
        assert_eq!(p.selected, None);
    }

    #[test]
    fn releasing_over_another_button_or_passive_row_cannot_activate_it() {
        assert!(released(Action::Menu, Action::Menu));
        assert!(!released(Action::None, Action::Quit));
        assert!(!released(Action::Menu, Action::Quit));
        assert!(!released(Action::Drag, Action::Drag));
        assert!(!released(Action::Row(1), Action::Row(1)));
        assert!(!released(Action::HistoryRow(0), Action::HistoryRow(0)));
        assert!(!released(Action::Opacity(80), Action::Opacity(85)));
    }

    #[test]
    fn flyout_eases_out_and_can_reverse_without_an_opacity_jump() {
        assert_eq!(eased_alpha(0, true, 0.), 0);
        let half = eased_alpha(0, true, 0.0625);
        assert!(half > 200 && half < 255);
        assert_eq!(eased_alpha(half, false, 0.), half);
        let closing = eased_alpha(half, false, 0.045);
        assert!(closing > 0 && closing < 50);
        assert_eq!(eased_alpha(closing, true, 0.), closing);
        assert_eq!(eased_alpha(closing, true, 0.125), 255);
        assert_eq!(eased_alpha(255, false, 0.095), 0);
    }

    #[test]
    fn signed_message_points_survive_negative_monitor_origins_and_mouse_capture() {
        let p = unpack_point(((-240i16 as u16 as u32) << 16) | (-1210i16 as u16 as u32));
        assert_eq!((p.x, p.y), (-1210, -240));
    }
}
