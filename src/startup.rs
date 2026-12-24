//! Per-user login registration. Query the OS when Settings opens.
#[cfg(windows)]
mod platform {
    use std::{io, os::windows::ffi::OsStrExt, ptr::null_mut};
    use windows_sys::{Win32::System::Registry::*, w};
    const RUN: *const u16 = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    const NAME: *const u16 = w!("Tokn");
    pub fn enabled() -> bool {
        unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                RUN,
                NAME,
                RRF_RT_REG_SZ,
                null_mut(),
                null_mut(),
                null_mut(),
            ) == 0
        }
    }
    pub fn set(enabled: bool) -> io::Result<()> {
        let path = std::env::current_exe()?;
        let command: Vec<u16> = std::iter::once(34)
            .chain(path.as_os_str().encode_wide())
            .chain([34, 0])
            .collect();
        let status = unsafe {
            if enabled {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    RUN,
                    NAME,
                    REG_SZ,
                    command.as_ptr().cast(),
                    (command.len() * 2) as u32,
                )
            } else {
                RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME)
            }
        };
        if status == 0 {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(status as i32))
        }
    }
}
#[cfg(target_os = "macos")]
mod platform {
    use std::{env, fs, io, path::PathBuf};
    fn file() -> io::Result<PathBuf> {
        Ok(env::home_dir()
            .ok_or_else(|| io::Error::other("Missing home directory"))?
            .join("Library/LaunchAgents/io.github.kappu12.tokn.plist"))
    }
    pub fn enabled() -> bool {
        file().is_ok_and(|f| f.is_file())
    }
    pub fn set(enabled: bool) -> io::Result<()> {
        let path = file()?;
        if !enabled {
            return fs::remove_file(path);
        }
        let binary = env::current_exe()?;
        let name = binary
            .to_str()
            .ok_or_else(|| io::Error::other("Invalid path"))?
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>io.github.kappu12.tokn</string>
<key>ProgramArguments</key><array><string>{name}</string></array>
<key>RunAtLoad</key><true/>
<key>LimitLoadToSessionType</key><string>Aqua</string>
</dict></plist>"#
        );
        tokn::sync::private_write(&path, plist.as_bytes())
    }
}
pub use platform::{enabled, set};
