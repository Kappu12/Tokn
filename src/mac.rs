//! AppKit status item and borderless panel. All Cocoa calls except posting a
//! selector to the main queue are made on the application thread.
#![allow(unsafe_op_in_unsafe_fn)]
use crate::{
    canvas::{Canvas, Id, rect},
    panel::{Action, Panel},
    settings::Settings,
};
use objc2::{
    class, msg_send,
    rc::autoreleasepool,
    runtime::{AnyObject, Bool, ClassBuilder, Sel},
    sel,
};
use objc2_foundation::{
    NSCalendarDayChangedNotification, NSPoint, NSRect, NSSize, NSString,
    NSSystemClockDidChangeNotification, NSSystemTimeZoneDidChangeNotification,
};
use std::{cell::RefCell, ptr::null_mut, sync::Mutex, time::Instant};
use tokn::collector::{Roots, Snapshot};

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}
struct App {
    panel: Panel,
    status: Id,
    drawn_lines: Option<[String; 2]>,
    window: Id,
    view: Id,
    clock: Instant,
    motion: bool,
    keyboard_focus: bool,
    timer: Id,
    frame: Id,
    prior: Id,
    started: Instant,
}
thread_local! {static APP:RefCell<Option<App>>=const{RefCell::new(None)};}
static INBOX: Mutex<Option<Snapshot>> = Mutex::new(None);
fn with<T>(f: impl FnOnce(&mut App) -> T) -> T {
    APP.with_borrow_mut(|s| f(s.as_mut().unwrap()))
}
unsafe fn application() -> Id {
    msg_send![class!(NSApplication), sharedApplication]
}
unsafe fn repaint() {
    let view = with(|a| {
        release_image(&mut a.frame);
        a.view
    });
    let _: () = msg_send![view,setNeedsDisplay:true];
}
unsafe fn visible() -> bool {
    let win = with(|a| a.window);
    msg_send![win, isVisible]
}
unsafe fn hide() {
    let (win, can) = with(|a| (a.window, a.panel.config.icon_visible()));
    if can {
        with(|a| {
            a.panel.reset_navigation();
            a.keyboard_focus = false;
            release_image(&mut a.frame);
            release_image(&mut a.prior);
            if !a.timer.is_null() {
                let _: () = msg_send![a.timer, invalidate];
                a.timer = null_mut();
            }
        });
        let _: () = msg_send![win,orderOut:null_mut::<AnyObject>()];
    }
}
unsafe fn apply() {
    let (win, status, config) = with(|a| {
        // A logo, visibility or metric change can leave both strings identical.
        a.drawn_lines = None;
        (a.window, a.status, a.panel.config)
    });
    let blur: Id = msg_send![win, contentView];
    let _: () = msg_send![blur,setState:if config.opacity==100 {2isize}else{1isize}];
    let _: () = msg_send![status,setVisible:config.icon_visible()];
    refresh_status();
}
fn status_change(panel: &Panel, drawn: Option<&[String; 2]>) -> Option<[String; 2]> {
    if !panel.config.icon_visible() {
        return None;
    }
    // Until the first snapshot, show the mark instead of reporting zero tokens.
    let values = if panel.ready {
        panel.config.bar(&panel.data)
    } else {
        Default::default()
    };
    (drawn != Some(&values)).then_some(values)
}
unsafe fn refresh_status() {
    let Some((status, config, values)) = with(|a| {
        let values = status_change(&a.panel, a.drawn_lines.as_ref())?;
        Some((a.status, a.panel.config, values))
    }) else {
        return;
    };
    let button: Id = msg_send![status, button];
    if button.is_null() {
        return;
    }
    let rows: Vec<_> = values.iter().filter(|v| !v.is_empty()).collect();
    let logo = config.logo || rows.is_empty();
    let size = if rows.len() == 2 { 9 } else { 13 };
    let text_width = rows
        .iter()
        .map(|s| Canvas::measure(s, size))
        .fold(0., f32::max);
    let offset = if logo {
        if rows.is_empty() { 19. } else { 22. }
    } else {
        1.
    };
    let width = offset + text_width + 2.;
    let image: Id = msg_send![class!(NSImage), alloc];
    let image: Id = msg_send![image,initWithSize:NSSize::new(width as f64,22.)];
    let _: () = msg_send![image,lockFocusFlipped:true];
    let mut c = Canvas;
    if logo {
        c.mark(0., 1.5, 0.79, 0xff000000);
    }
    for (i, s) in rows.iter().enumerate() {
        let cy = if rows.len() == 1 {
            11.
        } else {
            5.8 + i as f32 * 10.4
        };
        c.label(
            s,
            offset,
            cy,
            text_width + 1.,
            size,
            true,
            false,
            0xff000000,
        );
    }
    let _: () = msg_send![image, unlockFocus];
    let _: () = msg_send![image,setTemplate:true];
    let _: () = msg_send![button,setImage:image];
    let _: () = msg_send![button,setToolTip:&*NSString::from_str(&config.tooltip(&values))];
    let _: () = msg_send![status,setLength:width as f64+10.];
    let _: () = msg_send![image, release];
    with(|a| a.drawn_lines = Some(values));
}
unsafe fn layout(anchor: bool) {
    let (win, view, status, h) = with(|a| (a.window, a.view, a.status, a.panel.height()));
    let btn: Id = msg_send![status, button];
    let bar_window: Id = if btn.is_null() {
        null_mut()
    } else {
        msg_send![btn, window]
    };
    // Keep a dragged floating panel on its own screen when quota rows change.
    let mut screen: Id = if !anchor {
        msg_send![win, screen]
    } else if !bar_window.is_null() {
        msg_send![bar_window, screen]
    } else {
        null_mut()
    };
    if screen.is_null() {
        screen = msg_send![class!(NSScreen), mainScreen];
        if screen.is_null() {
            return;
        }
    }
    let area: NSRect = msg_send![screen, visibleFrame];
    let scale = ((area.size.height - 16.) / h as f64)
        .min((area.size.width - 12.) / 390.)
        .min(1.);
    if scale <= 0. {
        return;
    }
    let (width, height) = (390. * scale, h as f64 * scale);
    let prev: NSRect = msg_send![win, frame];
    let right = area.origin.x + area.size.width;
    let top = area.origin.y + area.size.height;
    let mut x = prev.origin.x;
    let mut y = prev.origin.y + prev.size.height - height;
    if anchor {
        x = if bar_window.is_null() {
            right - width - 8.
        } else {
            let bar: NSRect = msg_send![bar_window, frame];
            bar.origin.x + (bar.size.width - width) / 2.
        };
        y = top - height - 6.;
    }
    x = x.min(right - width - 6.).max(area.origin.x + 6.);
    y = y.min(top - height - 4.).max(area.origin.y + 4.);
    let frame = NSRect::new(NSPoint::new(x, y), NSSize::new(width, height));
    let _: () = msg_send![win,setFrame:frame,display:false];
    let _: () = msg_send![view,setBounds:rect(0.,0.,390.,h)];
}
unsafe fn show() {
    refresh_status();
    layout(true);
    let win = with(|a| a.window);
    let _: () = msg_send![application(),activateIgnoringOtherApps:true];
    let _: () = msg_send![win,makeKeyAndOrderFront:null_mut::<AnyObject>()];
    repaint();
}
extern "C-unwind" fn yes(_: &AnyObject, _: Sel) -> Bool {
    Bool::YES
}
unsafe extern "C-unwind" fn toggle(_: &AnyObject, _: Sel, _: Id) {
    if visible() { hide() } else { show() }
}
unsafe extern "C-unwind" fn resign(_: &AnyObject, _: Sel, _: Id) {
    if with(|a| a.panel.can_auto_hide()) {
        hide()
    }
}
unsafe fn release_image(slot: &mut Id) {
    if !slot.is_null() {
        let _: () = msg_send![*slot, release];
        *slot = null_mut();
    }
}
unsafe fn request_display() {
    let view = with(|a| a.view);
    let _: () = msg_send![view,setNeedsDisplay:true];
}
unsafe fn transition() {
    with(|a| {
        if a.motion && !a.frame.is_null() {
            release_image(&mut a.prior);
            a.prior = std::mem::replace(&mut a.frame, null_mut());
            a.started = Instant::now();
        } else {
            release_image(&mut a.frame);
        }
    });
    request_display()
}
unsafe fn composite(image: Id, h: f32, fraction: f64) {
    let target = rect(0., 0., 390., h);
    let _: () = msg_send![image,drawInRect:target,fromRect:target,operation:2usize,fraction:fraction,respectFlipped:true,hints:null_mut::<AnyObject>()];
}
unsafe extern "C-unwind" fn draw(_: &AnyObject, _: Sel, _: NSRect) {
    with(|a| {
        let mut c = Canvas;
        let h = a.panel.height();
        if a.frame.is_null() {
            let image: Id = msg_send![class!(NSImage), alloc];
            a.frame = msg_send![image,initWithSize:NSSize::new(390.,h as f64)];
            let _: () = msg_send![a.frame,lockFocusFlipped:true];
            a.panel.draw(&mut c);
            let _: () = msg_send![a.frame, unlockFocus];
        }
        composite(a.frame, h, 1.);
        a.panel.chart_overlay(&mut c);
        if !a.prior.is_null() {
            let t = (a.started.elapsed().as_secs_f64() / 0.135).min(1.);
            if t < 1. {
                composite(a.prior, h, (1. - t).powi(3))
            } else {
                release_image(&mut a.prior)
            }
        }
        let animate = a.motion && (!a.panel.rings.is_empty() || !a.prior.is_null());
        if animate && a.timer.is_null() {
            a.timer = msg_send![class!(NSTimer),scheduledTimerWithTimeInterval:(1.0f64/60.),target:a.view,selector:sel!(toknTick:),userInfo:null_mut::<AnyObject>(),repeats:true];
        } else if !animate && !a.timer.is_null() {
            let _: () = msg_send![a.timer, invalidate];
            a.timer = null_mut();
        }
        let angle = if a.motion {
            a.clock.elapsed().as_secs_f32() * 310. % 360.
        } else {
            0.
        };
        for y in &a.panel.rings {
            c.arc(21., y - 5.5, 11., 0., 360., 1.8, 0xff374759);
            c.arc(21., y - 5.5, 11., angle, 220., 1.8, 0xff90c8ff);
        }
    });
}
unsafe extern "C-unwind" fn release_changed(_: &AnyObject, _: Sel, _: Id) {
    if visible() {
        repaint()
    }
}
unsafe extern "C-unwind" fn restart(_: &AnyObject, _: Sel, _: Id) {
    let _: () = msg_send![application(),terminate:null_mut::<AnyObject>()];
}
unsafe extern "C-unwind" fn updated(_: &AnyObject, _: Sel, _: Id) {
    // Time alone changes reset labels, stale readings, active sessions and
    // daily totals. Never wait for another log append to refresh these.
    let snapshot = INBOX.lock().unwrap().take();
    let resize = snapshot.is_some_and(|snapshot| {
        with(|a| {
            let old = a.panel.height();
            a.panel.data = snapshot;
            a.panel.ready = true;
            old != a.panel.height()
        })
    });
    refresh_status();
    if visible() {
        if resize {
            layout(false)
        }
        repaint()
    }
}
unsafe extern "C-unwind" fn clock_changed(view: &AnyObject, _: Sel, _: Id) {
    // Foundation can post clock notifications off the application thread.
    let _: () = msg_send![view,performSelectorOnMainThread:sel!(toknUpdate:),withObject:null_mut::<AnyObject>(),waitUntilDone:false];
}
unsafe extern "C-unwind" fn tick(_: &AnyObject, _: Sel, _: Id) {
    if visible() {
        request_display()
    }
}
unsafe fn action(view: &AnyObject, e: Id) -> Action {
    let p: NSPoint = msg_send![e, locationInWindow];
    let local: NSPoint = msg_send![view,convertPoint:p,fromView:null_mut::<AnyObject>()];
    with(|a| a.panel.hit(local.x as f32, local.y as f32))
}
unsafe extern "C-unwind" fn moved(view: &AnyObject, _: Sel, e: Id) {
    let hit = action(view, e);
    let old = with(|a| {
        a.keyboard_focus = false;
        std::mem::replace(&mut a.panel.focus, hit)
    });
    if old != hit {
        if old.same_chart(hit) {
            request_display()
        } else {
            repaint()
        }
    }
}
unsafe extern "C-unwind" fn scroll(_: &AnyObject, _: Sel, e: Id) {
    let precise: bool = msg_send![e, hasPreciseScrollingDeltas];
    let dy: f64 = msg_send![e, scrollingDeltaY];
    let delta = if precise {
        -dy as f32 / 190.
    } else {
        -(dy as f32).signum()
    };
    if dy != 0. && with(|a| a.panel.scroll(delta)) {
        transition();
    }
}
unsafe fn select(hit: Action) {
    let resize = with(|a| {
        let h = a.panel.height();
        a.panel.select(hit);
        a.panel.height() != h
    });
    if matches!(
        hit,
        Action::Choose(_) | Action::Logo | Action::Opacity(_) | Action::KeepIcon | Action::Floating
    ) {
        apply();
    }
    if resize {
        layout(false);
        repaint()
    } else {
        transition()
    }
}
unsafe extern "C-unwind" fn leave(_: &AnyObject, _: Sel, _: Id) {
    with(|a| {
        if !a.keyboard_focus {
            a.panel.focus = Action::None;
        }
    });
    repaint();
}
unsafe extern "C-unwind" fn click(view: &AnyObject, _: Sel, e: Id) {
    with(|a| a.keyboard_focus = false);
    let hit = action(view, e);
    if hit == Action::Drag {
        let win = with(|a| a.window);
        let _: () = msg_send![win,performWindowDragWithEvent:e];
    } else {
        activate(hit);
    }
}
unsafe fn activate(hit: Action) {
    if !hit.clickable() {
        return;
    }
    match hit {
        Action::Quit => {
            let _: () = msg_send![application(),terminate:null_mut::<AnyObject>()];
        }
        Action::Address | Action::Secret => {
            let board: Id = msg_send![class!(NSPasteboard), generalPasteboard];
            let value: *const NSString =
                msg_send![board,stringForType:&*NSString::from_str("public.utf8-plain-text")];
            let text = value.as_ref().map(ToString::to_string).unwrap_or_default();
            with(|a| a.panel.paste(hit, text));
        }
        _ => {
            select(hit);
            return;
        }
    }
    repaint();
}
unsafe extern "C-unwind" fn key(_: &AnyObject, _: Sel, e: Id) {
    let code: u16 = msg_send![e, keyCode];
    let repeating: bool = msg_send![e, isARepeat];
    match code {
        // Escape backs out one level. Tab is the only way to arm keyboard activation.
        53 if !repeating => {
            if with(|a| a.panel.settings) {
                select(Action::Menu)
            } else if with(|a| a.panel.browsing) {
                select(Action::Sessions)
            } else {
                hide()
            }
        }
        48 => {
            let flags: usize = msg_send![e, modifierFlags];
            let reverse = flags & (1 << 17) != 0;
            with(|a| {
                a.keyboard_focus = true;
                a.panel.focus = a.panel.next_focus(reverse);
            });
            repaint()
        }
        36 | 49 | 76 if !repeating && with(|a| a.keyboard_focus) => {
            activate(with(|a| a.panel.focus))
        }
        115 => {
            if with(|a| a.panel.first_history_page()) {
                transition()
            }
        }
        116 | 121 | 123 | 124 => {
            let older = matches!(code, 121 | 124);
            if with(|a| a.panel.page_history(older)) {
                transition()
            }
        }
        _ => {}
    }
}
pub fn run(roots: Roots) {
    autoreleasepool(|_| unsafe {
        let app = application();
        let _: bool = msg_send![app,setActivationPolicy:1isize];
        let mut cls = ClassBuilder::new(c"ToknWindow", class!(NSWindow)).unwrap();
        cls.add_method(
            sel!(canBecomeKeyWindow),
            yes as extern "C-unwind" fn(_, _) -> _,
        );
        let wclass = cls.register();
        let mut cls = ClassBuilder::new(c"ToknView", class!(NSView)).unwrap();
        cls.add_method(sel!(isFlipped), yes as extern "C-unwind" fn(_, _) -> _);
        cls.add_method(
            sel!(acceptsFirstResponder),
            yes as extern "C-unwind" fn(_, _) -> _,
        );
        cls.add_method(
            sel!(drawRect:),
            draw as unsafe extern "C-unwind" fn(_, _, NSRect),
        );
        cls.add_method(
            sel!(toknToggle:),
            toggle as unsafe extern "C-unwind" fn(_, _, Id),
        );
        cls.add_method(
            sel!(toknResign:),
            resign as unsafe extern "C-unwind" fn(_, _, Id),
        );
        cls.add_method(
            sel!(toknUpdate:),
            updated as unsafe extern "C-unwind" fn(_, _, Id),
        );
        cls.add_method(
            sel!(toknClockChanged:),
            clock_changed as unsafe extern "C-unwind" fn(_, _, Id),
        );
        cls.add_method(
            sel!(toknTick:),
            tick as unsafe extern "C-unwind" fn(_, _, Id),
        );
        cls.add_method(
            sel!(mouseMoved:),
            moved as unsafe extern "C-unwind" fn(_, _, Id),
        );
        cls.add_method(
            sel!(mouseExited:),
            leave as unsafe extern "C-unwind" fn(_, _, Id),
        );
        cls.add_method(
            sel!(mouseDown:),
            click as unsafe extern "C-unwind" fn(_, _, Id),
        );
        cls.add_method(
            sel!(scrollWheel:),
            scroll as unsafe extern "C-unwind" fn(_, _, Id),
        );
        cls.add_method(sel!(keyDown:), key as unsafe extern "C-unwind" fn(_, _, Id));
        cls.add_method(
            sel!(toknRelease:),
            release_changed as unsafe extern "C-unwind" fn(_, _, Id),
        );
        cls.add_method(
            sel!(toknRestart:),
            restart as unsafe extern "C-unwind" fn(_, _, Id),
        );
        let vclass = cls.register();
        let frame = rect(0., 0., 390., 790.);
        let window: Id = msg_send![wclass, alloc];
        let window: Id =
            msg_send![window,initWithContentRect:frame,styleMask:0usize,backing:2usize,defer:false];
        let clear: Id = msg_send![class!(NSColor), clearColor];
        let _: () = msg_send![window,setOpaque:false];
        let _: () = msg_send![window,setBackgroundColor:clear];
        let _: () = msg_send![window,setHasShadow:true];
        let _: () = msg_send![window,setLevel:3isize];
        let _: () = msg_send![window,setReleasedWhenClosed:false];
        let _: () = msg_send![window,setAcceptsMouseMovedEvents:true];
        let view: Id = msg_send![vclass, alloc];
        let view: Id = msg_send![view,initWithFrame:frame];
        let blur: Id = msg_send![class!(NSVisualEffectView), alloc];
        let blur: Id = msg_send![blur,initWithFrame:frame];
        let _: () = msg_send![blur,setBlendingMode:0isize];
        let _: () = msg_send![blur,setMaterial:13isize];
        let _: () = msg_send![blur,setWantsLayer:true];
        let layer: Id = msg_send![blur, layer];
        let _: () = msg_send![layer,setCornerRadius:19f64];
        let _: () = msg_send![layer,setMasksToBounds:true];
        let _: () = msg_send![window,setContentView:blur];
        let _: () = msg_send![view,setAutoresizingMask:18usize];
        let _: () = msg_send![blur,addSubview:view];
        let _: bool = msg_send![window,makeFirstResponder:view];
        let tracking: Id = msg_send![class!(NSTrackingArea), alloc];
        let tracking: Id = msg_send![tracking,initWithRect:frame,options:0x283usize,owner:view,userInfo:null_mut::<AnyObject>()];
        let _: () = msg_send![view,addTrackingArea:tracking];
        let bar: Id = msg_send![class!(NSStatusBar), systemStatusBar];
        let status: Id = msg_send![bar,statusItemWithLength:-1f64];
        let _: Id = msg_send![status, retain];
        let button: Id = msg_send![status, button];
        let _: () = msg_send![button,setTarget:view];
        let _: () = msg_send![button,setAction:sel!(toknToggle:)];
        let workspace: Id = msg_send![class!(NSWorkspace), sharedWorkspace];
        let reduce: bool = msg_send![workspace, accessibilityDisplayShouldReduceMotion];
        let config = Settings::load();
        APP.set(Some(App {
            panel: Panel {
                config,
                ..Default::default()
            },
            status,
            drawn_lines: None,
            view,
            window,
            clock: Instant::now(),
            motion: !reduce,
            keyboard_focus: false,
            timer: null_mut(),
            frame: null_mut(),
            prior: null_mut(),
            started: Instant::now(),
        }));
        let center: Id = msg_send![class!(NSNotificationCenter), defaultCenter];
        let _: () = msg_send![center,addObserver:view,selector:sel!(toknResign:),name:&*NSString::from_str("NSApplicationDidResignActiveNotification"),object:app];
        for name in [
            NSCalendarDayChangedNotification,
            NSSystemClockDidChangeNotification,
            NSSystemTimeZoneDidChangeNotification,
        ] {
            let _: () = msg_send![center,addObserver:view,selector:sel!(toknClockChanged:),name:name,object:null_mut::<AnyObject>()];
        }
        let events: Id = msg_send![workspace, notificationCenter];
        let _: () = msg_send![events,addObserver:view,selector:sel!(toknClockChanged:),name:&*NSString::from_str("NSWorkspaceDidWakeNotification"),object:null_mut::<AnyObject>()];
        // Separate from the animation timer, which stops with the panel hidden.
        let _: Id = msg_send![class!(NSTimer),scheduledTimerWithTimeInterval:15f64,target:view,selector:sel!(toknUpdate:),userInfo:null_mut::<AnyObject>(),repeats:true];

        apply();
        if config.floating || std::env::args_os().any(|a| a == "--show") {
            show()
        }
        let target = view as usize;
        crate::updates::start(move |quit| {
            autoreleasepool(|_| {
                let selector = if quit {
                    sel!(toknRestart:)
                } else {
                    sel!(toknRelease:)
                };
                let _: () = msg_send![target as Id,performSelectorOnMainThread:selector,withObject:null_mut::<AnyObject>(),waitUntilDone:false];
            })
        });
        std::thread::spawn(move || {
            tokn::sync::monitor(roots, move |s| {
                *INBOX.lock().unwrap() = Some(s);
                autoreleasepool(|_| {
                    let target = target as Id;
                    let _: () = msg_send![target,performSelectorOnMainThread:sel!(toknUpdate:),withObject:null_mut::<AnyObject>(),waitUntilDone:false];
                });
                true
            })
        });
        let _: () = msg_send![app, run];
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokn::usage::{Agent, Limit};

    #[test]
    fn menu_bar_avoids_premature_zero_and_clears_an_expired_line() {
        let mut panel = Panel::default();
        let blank = status_change(&panel, None).unwrap();
        assert_eq!(blank, ["", ""]);
        panel.ready = true;
        let now = chrono::Local::now().timestamp();
        panel.data.limits.push((
            Agent::Codex,
            vec![Limit {
                used: 23.,
                minutes: Some(300),
                reset: Some(now + 600),
                observed: now - 60,
            }],
        ));
        let live = status_change(&panel, Some(&blank)).unwrap();
        assert_eq!(live, ["77%", "0"]);
        assert!(status_change(&panel, Some(&live)).is_none());
        panel.data.limits[0].1[0].reset = Some(now - 1);
        assert_eq!(status_change(&panel, Some(&live)).unwrap(), ["", "0"]);
        panel.config.floating = true;
        panel.config.hide_icon = true;
        assert!(status_change(&panel, None).is_none());
    }
}
