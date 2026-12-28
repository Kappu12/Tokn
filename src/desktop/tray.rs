//! Notification area registration, tooltip and shell callbacks.
use super::*;

const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;

pub(super) fn notification(hwnd: HWND, icon: HICON) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_TIP | NIF_MESSAGE | NIF_SHOWTIP,
        uCallbackMessage: TRAY,
        hIcon: icon,
        szTip: tip_text("Tokn"),
        Anonymous: NOTIFYICONDATAW_0 {
            uVersion: NOTIFYICON_VERSION_4,
        },
        ..Default::default()
    }
}

unsafe fn rect() -> Option<RECT> {
    let id = with(|a| NOTIFYICONIDENTIFIER {
        cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: a.notify.hWnd,
        uID: a.notify.uID,
        ..Default::default()
    });
    let mut r = RECT::default();
    (Shell_NotifyIconGetRect(&id, &mut r) == 0 && r.right > r.left && r.bottom > r.top).then_some(r)
}

pub(super) unsafe fn anchor() -> Option<POINT> {
    rect()
        .map(|r| POINT {
            x: r.left + (r.right - r.left) / 2,
            y: r.top + (r.bottom - r.top) / 2,
        })
        .or_else(|| with(|a| a.tray_point))
}

pub(super) unsafe fn appearance() {
    let (config, tray, present) = with(|app| (app.panel.config, app.notify, app.in_tray));
    if config.icon_visible() == present {
        return;
    }
    if present {
        if Shell_NotifyIconW(NIM_DELETE, &tray) != 0 {
            with(|a| a.in_tray = false);
        }
    } else if Shell_NotifyIconW(NIM_ADD, &tray) != 0 || Shell_NotifyIconW(NIM_MODIFY, &tray) != 0 {
        let v4 = Shell_NotifyIconW(NIM_SETVERSION, &tray) != 0;
        with(|a| {
            a.in_tray = true;
            a.tray_v4 = v4;
        });
    }
}
unsafe fn modify(tray: &NOTIFYICONDATAW) {
    if Shell_NotifyIconW(NIM_MODIFY, tray) == 0 {
        // Explorer can restart or reject a notification. Retry registration
        // on the next refresh even if the cached text hasn't changed.
        with(|a| a.in_tray = false);
    }
}
pub(super) unsafe fn refresh_icon() {
    let dpi = GetDpiForSystem();
    if with(|a| a.icon_dpi == dpi && !a.notify.hIcon.is_null()) {
        return;
    }
    let icon = canvas::icon();
    if icon.is_null() {
        return;
    }
    let (old, tray) = with(|a| {
        a.icon_dpi = dpi;
        let old = std::mem::replace(&mut a.notify.hIcon, icon);
        (old, a.in_tray.then_some(a.notify))
    });
    if let Some(tray) = tray {
        modify(&tray);
    }
    if !old.is_null() {
        DestroyIcon(old);
    }
}
pub(super) unsafe fn auto_hide(hwnd: HWND) {
    if with(|a| a.open && !a.in_menu && a.panel.can_auto_hide()) && GetForegroundWindow() != hwnd {
        hide(hwnd)
    }
}
pub(super) unsafe fn deactivate(hwnd: HWND) {
    if !with(|a| a.in_tray && a.open && !a.in_menu && a.panel.can_auto_hide()) {
        return;
    }
    // Explorer can take focus on button-down before delivering the icon's
    // select/context event. Keep that click a single toggle, even on a long hold.
    let p = cursor();
    if rect().is_none_or(|r| PtInRect(&r, p) != 0) && SetTimer(hwnd, DEACTIVATE, 45, None) != 0 {
        return;
    }
    hide(hwnd);
}

fn tip_text(text: &str) -> [u16; 128] {
    // Leave room for the terminator and keep surrogate pairs intact.
    let mut buffer = [0; 128];
    let mut len = 0;
    for ch in text.chars() {
        if len + ch.len_utf16() >= buffer.len() {
            break;
        }
        len += ch.encode_utf16(&mut buffer[len..]).len();
    }
    buffer
}
pub(super) unsafe fn tooltip() {
    let tray = with(|app| {
        if !app.panel.ready {
            return None;
        }
        let labels = app.panel.config.bar(&app.panel.data);
        let tip = tip_text(&app.panel.config.tooltip(&labels));
        if app.notify.szTip == tip {
            return None;
        }
        app.notify.szTip = tip;
        app.in_tray.then_some(app.notify)
    });
    if let Some(tray) = tray {
        modify(&tray);
    } else {
        appearance();
    }
}

pub(super) unsafe fn menu(hwnd: HWND, p: POINT) {
    if with(|a| a.in_menu) {
        return;
    }
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let visible = with(|a| a.open);
    AppendMenuW(
        menu,
        if visible && !with(|a| a.in_tray) {
            MF_GRAYED
        } else {
            MF_STRING
        },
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
    with(|a| a.in_menu = true);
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
    with(|a| a.in_menu = false);
    DestroyMenu(menu);
    PostMessageW(hwnd, WM_NULL, 0, 0);
    match action {
        1 if visible => hide(hwnd),
        1 => reveal(hwnd, true),
        2 => {
            with(|a| {
                a.panel.reset_navigation();
                a.panel.select(Action::Today);
                a.panel.config.header = crate::settings::Period::Day;
            });
            reveal(hwnd, true)
        }
        4 => {
            with(|a| {
                if !a.panel.settings {
                    a.panel.reset_navigation();
                    a.panel.select(Action::Menu)
                }
            });
            reveal(hwnd, true)
        }
        3 => {
            DestroyWindow(hwnd);
        }
        _ if !visible => {
            Shell_NotifyIconW(NIM_SETFOCUS, &with(|a| a.notify));
        }
        _ => auto_hide(hwnd),
    }
}
#[derive(Debug, PartialEq, Eq)]
enum TrayCommand {
    Toggle,
    Menu,
}
fn tray_command(v4: bool, lp: LPARAM) -> Option<TrayCommand> {
    // V4 includes the icon ID in the high word and sends both the raw mouse
    // notification and its semantic counterpart. Handle only one of them.
    match (v4, lp as u16 as u32) {
        (true, NIN_SELECT | NIN_KEYSELECT) | (false, WM_LBUTTONUP) => Some(TrayCommand::Toggle),
        (true, WM_CONTEXTMENU) | (false, WM_RBUTTONUP) => Some(TrayCommand::Menu),
        _ => None,
    }
}
pub(super) unsafe fn event(hwnd: HWND, wp: WPARAM, lp: LPARAM) {
    let v4 = with(|a| a.tray_v4);
    let Some(command) = tray_command(v4, lp) else {
        return;
    };
    KillTimer(hwnd, DEACTIVATE);
    // The overflow flyout may disappear before the panel can query its icon.
    // Keep the notification point as a fallback on the same display.
    let p = if v4 && wp as u32 != u32::MAX {
        unpack_point(wp as u32)
    } else if v4 {
        anchor().unwrap_or_else(|| cursor())
    } else {
        cursor()
    };
    with(|a| a.tray_point = Some(p));
    if command == TrayCommand::Menu {
        menu(hwnd, p);
        with(|a| {
            if !a.open {
                a.tray_point = None;
            }
        });
    } else if with(|a| a.open) {
        hide(hwnd)
    } else {
        reveal(hwnd, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shell_clicks_and_keyboard_selection_each_dispatch_once() {
        use TrayCommand::{Menu, Toggle};
        let v4 = |event: u32| tray_command(true, ((1 << 16) | event) as LPARAM);
        assert_eq!(v4(WM_LBUTTONUP), None);
        assert_eq!(v4(NIN_SELECT), Some(Toggle));
        assert_eq!(v4(NIN_KEYSELECT), Some(Toggle));
        assert_eq!(v4(WM_RBUTTONUP), None);
        assert_eq!(v4(WM_CONTEXTMENU), Some(Menu));
        assert_eq!(tray_command(false, WM_LBUTTONUP as LPARAM), Some(Toggle));
        assert_eq!(tray_command(false, WM_RBUTTONUP as LPARAM), Some(Menu));
    }

    #[test]
    fn oversized_tips_are_terminated_at_a_character_boundary() {
        let tip = tip_text(&format!("{}🪙", "x".repeat(126)));
        assert_eq!(&tip[126..], &[0, 0]);
        let tip = tip_text(&"x".repeat(200));
        assert_eq!(tip[126], b'x' as u16);
        assert_eq!(tip[127], 0);
    }
}
