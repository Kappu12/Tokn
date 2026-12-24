//! Windows tray and message loop. The UI thread owns every HWND and GDI object.
#![allow(unsafe_op_in_unsafe_fn)]
use crate::{
    canvas::{self, Buffer, Canvas},
    panel::{Action, Panel, count},
};
use chrono::Local;
use std::{
    cell::RefCell,
    mem::size_of,
    ptr::{null, null_mut},
    sync::{Arc, Mutex},
    time::Instant,
};
use tokn::collector::{self, Roots, Snapshot};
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
const ANIMATE: usize = 1;
const CLOCK: usize = 2;
const WIDTH: f32 = 390.;
type Inbox = Arc<Mutex<Option<Snapshot>>>;

struct Window {
    panel: Panel,
    inbox: Inbox,
    notify: NOTIFYICONDATAW,
    frame: Option<Buffer>,
    scale: f32,
    width: i32,
    height: i32,
    start: Instant,
    motion: bool,
    animated: bool,
    taskbar: u32,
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
unsafe fn layout(hwnd: HWND, anchor: bool) {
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
    SetWindowPos(hwnd, HWND_TOPMOST, x, y, width, height, SWP_NOACTIVATE);
    let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, corner, corner);
    if SetWindowRgn(hwnd, region, 1) == 0 {
        DeleteObject(region);
    }
    refresh(hwnd);
}
unsafe fn hide(hwnd: HWND) {
    ShowWindow(hwnd, SW_HIDE);
    KillTimer(hwnd, ANIMATE);
    KillTimer(hwnd, CLOCK);
    with(|app| {
        app.frame = None;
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
            app.panel.draw(&mut c);
            app.frame = Some(buffer);
            let animate = app.motion && !app.panel.rings.is_empty();
            if animate != app.animated {
                if animate {
                    SetTimer(hwnd, ANIMATE, 40, None);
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
            if !app.panel.rings.is_empty() {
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
    AppendMenuW(menu, MF_STRING, 2, w!("Back to today"));
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, 3, w!("Quit Tokn"));
    let p = cursor();
    SetForegroundWindow(hwnd);
    let action = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        p.x,
        p.y,
        0,
        hwnd,
        null(),
    );
    DestroyMenu(menu);
    match action {
        1 if visible => hide(hwnd),
        1 => reveal(hwnd, true),
        2 => {
            with(|a| {
                a.panel.select(Action::Today);
                a.panel.page = 0;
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
    if with(|app| {
        let old = app.panel.focus;
        app.panel.focus = action;
        old != action
    }) {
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
        let n = app.panel.data.day(Local::now().date_naive());
        let tip = wide(&format!("Tokn · {} tokens today", count(n)));
        app.notify.szTip[..tip.len()].copy_from_slice(&tip);
        app.notify
    });
    Shell_NotifyIconW(NIM_MODIFY, &tray);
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
                if IsWindowVisible(hwnd) != 0 {
                    hide(hwnd)
                } else {
                    reveal(hwnd, true)
                }
            }
            WM_RBUTTONUP => tray_menu(hwnd),
            _ => {}
        },
        UPDATED => update(hwnd),
        WM_TIMER if wp == ANIMATE => {
            let rect = with(|a| RECT {
                left: (17. * a.scale) as i32,
                top: ((a.panel.height() - 520.) * a.scale) as i32,
                right: (36. * a.scale) as i32,
                bottom: ((a.panel.height() - 447.) * a.scale) as i32,
            });
            InvalidateRect(hwnd, &rect, 0);
        }
        WM_TIMER if wp == CLOCK => update(hwnd),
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
        WM_RBUTTONUP => tray_menu(hwnd),
        WM_LBUTTONDOWN if hit(lp) == Action::Drag => {
            ReleaseCapture();
            SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
        }
        WM_LBUTTONUP => {
            let action = hit(lp);
            if action == Action::Menu {
                tray_menu(hwnd)
            } else {
                with(|a| a.panel.select(action));
                refresh(hwnd);
            }
        }
        WM_KEYDOWN => match wp as u16 {
            VK_ESCAPE => {
                if with(|a| matches!(a.panel.focus, Action::Quota(..) | Action::Row(_))) {
                    focus(hwnd, Action::None)
                } else {
                    hide(hwnd)
                }
            }
            VK_TAB => {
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
            VK_LEFT | VK_RIGHT | VK_HOME => {
                with(|app| {
                    let p = &mut app.panel;
                    let today = Local::now().date_naive();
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
            Shell_NotifyIconW(NIM_ADD, &tray);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

pub fn run(roots: Roots) {
    unsafe {
        let name = w!("Tokn.Native.Panel.1");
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
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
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
            panel: Panel::default(),
            inbox: inbox.clone(),
            notify,
            frame: None,
            scale: 1.,
            width: 390,
            height: 766,
            start: Instant::now(),
            motion: true,
            animated: false,
            taskbar,
        }));
        motion();
        let has_tray = Shell_NotifyIconW(NIM_ADD, &notify) != 0;
        if !has_tray || !std::env::args_os().any(|a| a == "--tray") {
            reveal(hwnd, false)
        }
        let target = hwnd as usize;
        std::thread::spawn(move || {
            collector::run(roots, true, |snapshot| {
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
