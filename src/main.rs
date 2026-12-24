#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
mod canvas;
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod panel;

fn main() {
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
    #[cfg(windows)]
    desktop::run(roots);
    #[cfg(not(windows))]
    tokn::collector::run(roots, true, |s| {
        println!("{}", s.summary());
        true
    });
}
