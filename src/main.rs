#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
mod canvas;
#[cfg(target_os = "macos")]
#[path = "mac_canvas.rs"]
mod canvas;
#[cfg(windows)]
mod desktop;
#[cfg(target_os = "macos")]
#[path = "mac.rs"]
mod desktop;
#[cfg(any(windows, target_os = "macos"))]
mod panel;
#[cfg(any(windows, target_os = "macos"))]
mod quota;
#[cfg(any(windows, target_os = "macos"))]
mod settings;
#[cfg(any(windows, target_os = "macos"))]
mod startup;
#[cfg(any(windows, target_os = "macos"))]
mod updates;

fn main() {
    #[cfg(any(windows, target_os = "macos"))]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--enable-startup")
    {
        if startup::set(true).is_err() {
            std::process::exit(1)
        }
        return;
    }
    let roots = tokn::collector::Roots::default();
    if std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--claude-status")
    {
        if tokn::collector::claude_status(&roots.data, std::io::stdin().lock()).is_err() {
            std::process::exit(1)
        }
        return;
    }
    #[cfg(any(windows, target_os = "macos"))]
    desktop::run(roots);
    #[cfg(not(any(windows, target_os = "macos")))]
    tokn::collector::run(roots, true, |s| {
        println!("{}", s.summary());
        true
    });
}
