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
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use std::{cell::RefCell, ptr::null_mut, sync::Mutex, time::Instant};
use tokn::collector::{Roots, Snapshot};

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}
struct App {
    panel: Panel,
    status: Id,
    window: Id,
    view: Id,
    clock: Instant,
    motion: bool,
    timer: Id,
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
    let view = with(|a| a.view);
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
            if !a.timer.is_null() {
                let _: () = msg_send![a.timer, invalidate];
                a.timer = null_mut();
            }
        });
        let _: () = msg_send![win,orderOut:null_mut::<AnyObject>()];
    }
}
unsafe fn apply() {
    let (win, status, config, values) = with(|a| {
        (
            a.window,
            a.status,
            a.panel.config,
            a.panel.config.bar(&a.panel.data),
        )
    });
    let _: () = msg_send![win,setAlphaValue:config.opacity as f64/100.];
    let _: () = msg_send![status,setVisible:config.icon_visible()];
    let button: Id = msg_send![status, button];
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
    let _: () = msg_send![status,setLength:width as f64+10.];
    let _: () = msg_send![image, release];
}
unsafe fn layout(anchor: bool) {
    let (win, view, status, h) = with(|a| (a.window, a.view, a.status, a.panel.height()));
    let btn: Id = msg_send![status, button];
    let bar_window: Id = msg_send![btn, window];
    let mut screen: Id = if bar_window.is_null() {
        null_mut()
    } else {
        msg_send![bar_window, screen]
    };
    if screen.is_null() {
        screen = msg_send![class!(NSScreen), mainScreen];
    }
    let area: NSRect = msg_send![screen, visibleFrame];
    let scale = ((area.size.height - 16.) / h as f64).min(1.);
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
    if with(|a| !a.panel.config.floating && !a.panel.settings) {
        hide()
    }
}
unsafe extern "C-unwind" fn draw(_: &AnyObject, _: Sel, _: NSRect) {
    with(|a| {
        let mut c = Canvas;
        a.panel.draw(&mut c);
        let animate = a.motion && !a.panel.rings.is_empty();
        if animate && a.timer.is_null() {
            a.timer = msg_send![class!(NSTimer),scheduledTimerWithTimeInterval:0.05f64,target:a.view,selector:sel!(toknTick:),userInfo:null_mut::<AnyObject>(),repeats:true];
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
unsafe extern "C-unwind" fn updated(_: &AnyObject, _: Sel, _: Id) {
    if let Some(snapshot) = INBOX.lock().unwrap().take() {
        let resize = with(|a| {
            let old = a.panel.height();
            a.panel.data = snapshot;
            a.panel.ready = true;
            old != a.panel.height()
        });
        apply();
        if visible() {
            if resize {
                layout(false)
            }
            repaint()
        }
    }
}
unsafe extern "C-unwind" fn tick(_: &AnyObject, _: Sel, _: Id) {
    if visible() && with(|a| a.motion && !a.panel.rings.is_empty()) {
        repaint()
    }
}
unsafe fn action(view: &AnyObject, e: Id) -> Action {
    let p: NSPoint = msg_send![e, locationInWindow];
    let local: NSPoint = msg_send![view,convertPoint:p,fromView:null_mut::<AnyObject>()];
    with(|a| a.panel.hit(local.x as f32, local.y as f32))
}
unsafe extern "C-unwind" fn moved(view: &AnyObject, _: Sel, e: Id) {
    let hit = action(view, e);
    if with(|a| {
        let old = a.panel.focus;
        a.panel.focus = hit;
        old != hit
    }) {
        repaint()
    }
}
unsafe extern "C-unwind" fn leave(_: &AnyObject, _: Sel, _: Id) {
    with(|a| a.panel.focus = Action::None);
    repaint();
}
unsafe extern "C-unwind" fn click(view: &AnyObject, _: Sel, e: Id) {
    let hit = action(view, e);
    match hit {
        Action::Drag => {
            let win = with(|a| a.window);
            let _: () = msg_send![win,performWindowDragWithEvent:e];
        }
        Action::Quit => {
            let _: () = msg_send![application(),terminate:null_mut::<AnyObject>()];
        }
        Action::Address | Action::Secret => {
            let board: Id = msg_send![class!(NSPasteboard), generalPasteboard];
            let value: *const NSString =
                msg_send![board,stringForType:&*NSString::from_str("public.utf8-plain-text")];
            if let Some(value) = value.as_ref() {
                with(|a| a.panel.paste(hit, value.to_string()));
            }
        }
        _ => {
            with(|a| a.panel.select(hit));
            apply();
        }
    }
    repaint();
}
unsafe extern "C-unwind" fn key(_: &AnyObject, _: Sel, e: Id) {
    let code: u16 = msg_send![e, keyCode];
    if code == 53 {
        if with(|a| a.panel.settings) {
            with(|a| a.panel.select(Action::Menu));
            repaint()
        } else {
            hide()
        }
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
        cls.add_method(sel!(keyDown:), key as unsafe extern "C-unwind" fn(_, _, Id));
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
        let _: () = msg_send![window,setContentView:view];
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
            view,
            window,
            clock: Instant::now(),
            motion: !reduce,
            timer: null_mut(),
        }));
        let center: Id = msg_send![class!(NSNotificationCenter), defaultCenter];
        let _: () = msg_send![center,addObserver:view,selector:sel!(toknResign:),name:&*NSString::from_str("NSApplicationDidResignActiveNotification"),object:app];

        apply();
        if config.floating || std::env::args_os().any(|a| a == "--show") {
            show()
        }
        let target = view as usize;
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
