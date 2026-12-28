//! Public, stable GitHub Releases. Checks never trigger installation.
use crate::settings::Settings;
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Write},
    path::Path,
    process::Command,
    sync::{
        Mutex, OnceLock,
        mpsc::{self, RecvTimeoutError, Sender},
    },
    thread,
    time::Duration,
};
use tokn::collector::Roots;
const REPO: &str = "Kappu12/Tokn";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_BYTES: u64 = 96 * 1024 * 1024;
const DAY: u64 = 86400;
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}
#[derive(Clone, Debug)]
pub struct Package {
    version: Version,
    url: String,
    size: u64,
    hash: [u8; 32],
}
#[derive(Default, Clone, Debug)]
pub enum State {
    #[default]
    Idle,
    Checking,
    Current,
    Available(Package),
    Installing,
    Error(&'static str),
}
impl State {
    pub fn label(&self) -> String {
        match self {
            Self::Idle => format!("Tokn {VERSION}"),
            Self::Checking => "Checking GitHub…".into(),
            Self::Current => format!("Tokn {VERSION} · Up to date"),
            Self::Available(p) => format!("Tokn {} available", p.version),
            Self::Installing => "Updating…".into(),
            Self::Error(e) => e.to_string(),
        }
    }
    pub fn button(&self) -> &'static str {
        match self {
            Self::Available(_) => "Update",
            Self::Installing => "Updating…",
            Self::Checking => "Checking…",
            _ => "Check for updates",
        }
    }
}
enum Job {
    Check,
    Install(Package),
    Preferences,
}
static JOBS: OnceLock<Sender<Job>> = OnceLock::new();
static STATUS: Mutex<State> = Mutex::new(State::Idle);
pub fn state() -> State {
    STATUS.lock().unwrap().clone()
}
pub fn action() {
    let Some(tx) = JOBS.get() else { return };
    let mut status = STATUS.lock().unwrap();
    let job = match &*status {
        State::Checking | State::Installing => return,
        State::Available(p) => Job::Install(p.clone()),
        _ => Job::Check,
    };
    *status = if matches!(job, Job::Check) {
        State::Checking
    } else {
        State::Installing
    };
    let _ = tx.send(job);
}
pub fn preferences_changed() {
    if let Some(tx) = JOBS.get() {
        let _ = tx.send(Job::Preferences);
    }
}
fn artifact() -> String {
    if cfg!(windows) {
        format!("tokn-windows-{}.exe", env::consts::ARCH)
    } else {
        format!("tokn-macos-{}.zip", env::consts::ARCH)
    }
}
fn select(r: Release, current: &Version) -> Result<State> {
    let tag = &r.tag_name;
    let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag))
        .map_err(|_| "Invalid release version")?;
    if r.draft || r.prerelease || !version.pre.is_empty() || version.cmp_precedence(current).is_le()
    {
        return Ok(State::Current);
    }
    let wanted = artifact();
    let a = r
        .assets
        .into_iter()
        .find(|a| a.name.eq_ignore_ascii_case(&wanted))
        .ok_or("No compatible build")?;
    let url = format!(
        "https://github.com/{REPO}/releases/download/{tag}/{}",
        a.name
    );
    if url != a.browser_download_url || !(1..=MAX_BYTES).contains(&a.size) {
        return Err("Invalid release asset");
    }
    let hash = a
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .and_then(|h| hex::decode(h).ok())
        .and_then(|b| b.try_into().ok())
        .ok_or("Missing release checksum")?;
    Ok(State::Available(Package {
        version,
        url,
        size: a.size,
        hash,
    }))
}
fn get(url: &str, download: bool) -> Result<ureq::http::Response<ureq::Body>> {
    let config = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .build(),
        )
        .https_only(true)
        .max_redirects(if download { 4 } else { 0 })
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(if download { 180 } else { 15 })))
        .build();
    ureq::Agent::new_with_config(config)
        .get(url)
        .header("User-Agent", concat!("Tokn/", env!("CARGO_PKG_VERSION")))
        .header(
            "Accept",
            if download {
                "application/octet-stream"
            } else {
                "application/vnd.github+json"
            },
        )
        .call()
        .map_err(|_| "Connection failed")
}
fn check() -> Result<State> {
    let mut response = get(
        &format!("https://api.github.com/repos/{REPO}/releases/latest"),
        false,
    )?;
    match response.status().as_u16() {
        404 => return Ok(State::Current),
        200 => {}
        403 | 429 => return Err("Try again later"),
        _ => return Err("GitHub unavailable"),
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(2_000_000)
        .read_to_vec()
        .map_err(|_| "Release check failed")?;
    select(
        serde_json::from_slice(&bytes).map_err(|_| "Invalid release data")?,
        &Version::parse(VERSION).unwrap(),
    )
}
fn verify(package: &Package, reader: impl Read, file: &mut fs::File) -> Result<()> {
    let mut reader = reader.take(package.size + 1);
    let mut digest = Sha256::new();
    let mut bytes = 0;
    let mut buffer = [0; 32768];
    loop {
        let n = reader
            .read(&mut buffer)
            .map_err(|_| "Download interrupted")?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        digest.update(&buffer[..n]);
        file.write_all(&buffer[..n])
            .map_err(|_| "Cannot write download")?;
    }
    if bytes != package.size || digest.finalize()[..] != package.hash {
        return Err("Checksum failed");
    }
    file.sync_all().map_err(|_| "Cannot save download")
}
fn install(p: &Package) -> Result<()> {
    let mut response = get(&p.url, true)?;
    if response.status() != 200 {
        return Err("Download failed");
    }
    install_from(p, response.body_mut().as_reader())
}
fn install_from(p: &Package, reader: impl Read) -> Result<()> {
    let exe = env::current_exe().map_err(|_| "Cannot locate app")?;
    #[cfg(windows)]
    let target = exe;
    #[cfg(target_os = "macos")]
    let target = exe
        .ancestors()
        .nth(3)
        .filter(|path| path.extension().is_some_and(|ext| ext == "app"))
        .ok_or("Use the app bundle")?
        .to_owned();
    let parent = target.parent().ok_or("Cannot locate app")?;
    let stage = tempfile::Builder::new()
        .prefix(".tokn-")
        .tempdir_in(parent)
        .map_err(|_| "App folder is read-only")?;
    let path = stage.path().join(artifact());
    {
        let mut file = fs::File::create_new(&path).map_err(|_| "Cannot save update")?;
        verify(p, reader, &mut file)?;
    }
    let result = replace(&target, &path, stage.path());
    if result.is_err() && needs_recovery(&target, stage.path()) {
        // If a file lock even prevented rollback, preserve the original.
        let _ = stage.keep();
    }
    result
}
fn needs_recovery(target: &Path, stage: &Path) -> bool {
    !target.exists() || stage.join("previous.app").exists() || stage.join("previous.exe").exists()
}
#[cfg(windows)]
fn replace(target: &Path, download: &Path, stage: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;
    let mut header = [0; 2];
    fs::File::open(download)
        .and_then(|mut f| f.read_exact(&mut header))
        .map_err(|_| "Invalid update")?;
    if &header != b"MZ" {
        return Err("Invalid application");
    }
    let backup = stage.join("previous.exe");
    if fs::copy(target, &backup).is_err() {
        let _ = fs::remove_file(&backup);
        return Err("Cannot back up app");
    }
    if self_replace::self_replace(download).is_err() {
        if !target.exists() {
            fs::rename(backup, target).map_err(|_| "Could not restore app")?;
        } else {
            let _ = fs::remove_file(backup);
        }
        return Err("Update failed");
    }
    if Command::new(target)
        .args(["--after-update", "--show"])
        .creation_flags(0x08000000)
        .spawn()
        .is_err()
    {
        fs::rename(&backup, target).map_err(|_| "Could not restore app")?;
        return Err("Could not start update");
    }
    Ok(())
}
#[cfg(target_os = "macos")]
fn replace(target: &Path, download: &Path, stage: &Path) -> Result<()> {
    let unpacked = stage.join("expanded");
    if !Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(download)
        .arg(&unpacked)
        .status()
        .is_ok_and(|s| s.success())
    {
        return Err("Invalid app archive");
    }
    let app = unpacked.join("Tokn.app");
    let bin = app.join("Contents/MacOS/Tokn");
    if app.is_symlink()
        || app.join("Contents").is_symlink()
        || app.join("Contents/MacOS").is_symlink()
        || !bin.is_file()
        || bin.is_symlink()
        || !Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict", "--deep"])
            .arg(&app)
            .status()
            .is_ok_and(|s| s.success())
    {
        return Err("App verification failed");
    }
    install_bundle(target, &app, &stage.join("previous.app"), relaunch)
}

#[cfg(target_os = "macos")]
fn install_bundle(
    target: &Path,
    app: &Path,
    backup: &Path,
    launch: impl FnOnce(&Path) -> bool,
) -> Result<()> {
    fs::rename(target, backup).map_err(|_| "Cannot replace app")?;
    if fs::rename(app, target).is_err() {
        if fs::rename(backup, target).is_err() {
            return Err("Could not restore app");
        }
        return Err("Update failed");
    }
    // A login agent's process group is torn down when the old instance exits.
    // Let Launch Services own the new instance and wait for the launch request
    // to succeed before telling the old instance to quit.
    if !launch(target) {
        fs::rename(target, app).map_err(|_| "Cannot move failed update")?;
        fs::rename(backup, target).map_err(|_| "Could not restore app")?;
        return Err("Could not start update");
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn relaunch(target: &Path) -> bool {
    let mut open = Command::new("/usr/bin/open");
    open.arg("-n");
    // Launch Services doesn't inherit custom log and data directories.
    for key in ["TOKN_DATA", "CODEX_HOME", "CLAUDE_CONFIG_DIR"] {
        if let Some(value) = env::var_os(key).filter(|v| !v.is_empty()) {
            let mut assignment = std::ffi::OsString::from(key);
            assignment.push("=");
            assignment.push(value);
            open.arg("--env").arg(assignment);
        }
    }
    open.arg(target)
        .args(["--args", "--after-update", "--show"])
        .status()
        .is_ok_and(|s| s.success())
}

fn last_success(stamp: &Path) -> u64 {
    // Other versions can share this data folder. Their "up to date" result
    // says nothing about whether this executable needs an update.
    if fs::read(stamp).ok().as_deref() != Some(VERSION.as_bytes()) {
        return DAY;
    }
    fs::metadata(stamp)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|m| m.elapsed().ok())
        .map_or(DAY, |d| d.as_secs())
}

pub fn start(wake: impl Fn(bool) + Send + 'static) {
    let (tx, rx) = mpsc::channel();
    if JOBS.set(tx).is_err() {
        return;
    }
    thread::spawn(move || {
        let stamp = Roots::default().data.join("update-check");
        // A successful check is already persisted for the daily schedule.
        // Show that result after a restart without overriding a new request.
        if last_success(&stamp) < DAY {
            let mut status = STATUS.lock().unwrap();
            if matches!(*status, State::Idle) {
                *status = State::Current;
                drop(status);
                wake(false);
            }
        }
        let mut last_attempt = None;
        loop {
            let job = if Settings::load().check_daily {
                let age = last_attempt.map_or_else(
                    || last_success(&stamp),
                    |at: std::time::Instant| at.elapsed().as_secs(),
                );
                let wait = Duration::from_secs(DAY.saturating_sub(age).max(5));
                match rx.recv_timeout(wait) {
                    Ok(job) => job,
                    Err(RecvTimeoutError::Disconnected) => return,
                    Err(RecvTimeoutError::Timeout) => {
                        if !Settings::load().check_daily {
                            continue;
                        }
                        let mut status = STATUS.lock().unwrap();
                        if matches!(*status, State::Checking | State::Installing) {
                            continue;
                        }
                        *status = State::Checking;
                        Job::Check
                    }
                }
            } else if let Ok(job) = rx.recv() {
                job
            } else {
                return;
            };
            let next = match job {
                Job::Preferences => continue,
                Job::Check => {
                    wake(false);
                    let result = check();
                    last_attempt = Some(std::time::Instant::now());
                    if matches!(result, Ok(State::Current)) {
                        let _ = tokn::sync::private_write(&stamp, VERSION.as_bytes());
                    } else if matches!(result, Ok(State::Available(_))) {
                        // Check promptly on next launch if an update was offered.
                        let _ = fs::remove_file(&stamp);
                    }
                    result
                }
                Job::Install(p) => match install(&p) {
                    Ok(()) => {
                        wake(true);
                        return;
                    }
                    Err(e) => Err(e),
                },
            };
            *STATUS.lock().unwrap() = next.unwrap_or_else(State::Error);
            wake(false);
        }
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_success_stamp_only_applies_to_the_checked_build() {
        let dir = tempfile::tempdir().unwrap();
        let stamp = dir.path().join("update-check");
        assert_eq!(last_success(&stamp), DAY);
        for value in ["", "other"] {
            fs::write(&stamp, value).unwrap();
            assert_eq!(last_success(&stamp), DAY);
        }
        fs::write(&stamp, VERSION).unwrap();
        assert!(last_success(&stamp) < DAY);
    }

    #[test]
    fn failed_rollback_keeps_the_backup_even_if_the_new_target_exists() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        assert!(needs_recovery(&target, dir.path()));
        fs::write(&target, b"new").unwrap();
        assert!(!needs_recovery(&target, dir.path()));
        for backup in ["previous.exe", "previous.app"] {
            let path = dir.path().join(backup);
            fs::write(&path, b"previous").unwrap();
            assert!(needs_recovery(&target, dir.path()));
            fs::remove_file(path).unwrap();
        }
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn failed_relaunch_restores_the_installed_bundle() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("Tokn.app");
        let app = dir.path().join("new.app");
        let backup = dir.path().join("previous.app");
        fs::create_dir(&target).unwrap();
        fs::create_dir(&app).unwrap();
        fs::write(target.join("old"), b"").unwrap();
        fs::write(app.join("new"), b"").unwrap();
        let result = install_bundle(&target, &app, &backup, |path| {
            assert_eq!(path, target);
            assert!(path.join("new").exists());
            false
        });
        assert_eq!(result, Err("Could not start update"));
        assert!(target.join("old").exists());
        assert!(app.join("new").exists());
        assert!(!backup.exists());
    }

    fn release(tag: &str) -> Release {
        let name = artifact();
        let asset = Asset {
            browser_download_url: format!(
                "https://github.com/{REPO}/releases/download/{tag}/{name}"
            ),
            name,
            size: 3,
            digest: Some(format!("sha256:{}", hex::encode(Sha256::digest(b"abc")))),
        };
        Release {
            tag_name: tag.into(),
            prerelease: false,
            draft: false,
            assets: vec![asset],
        }
    }
    #[test]
    fn only_new_stable_versions_for_this_platform() {
        let v = Version::new(1, 9, 0);
        for tag in ["v1.9.0", "1.8.9", "v1.10.0-beta.1", "1.9.0+build"] {
            assert!(matches!(select(release(tag), &v), Ok(State::Current)));
        }
        let mut r = release("v1.10.0");
        r.assets[0].name = "other".into();
        assert!(select(r, &v).is_err());
        let mut r = release("v1.10.0");
        r.assets[0].browser_download_url = "https://example.org/asset".into();
        assert!(select(r, &v).is_err());
        let mut r = release("v1.10.0");
        r.assets[0].digest = None;
        assert!(select(r, &v).is_err());
    }
    #[test]
    fn verifies_before_installation() {
        let State::Available(p) = select(release("v1.10.0"), &Version::new(1, 9, 0)).unwrap()
        else {
            panic!()
        };
        for body in ["ab", "abcd", "xyz", "abc"] {
            let mut f = tempfile::tempfile().unwrap();
            assert_eq!(verify(&p, body.as_bytes(), &mut f).is_ok(), body == "abc");
        }
    }
}
