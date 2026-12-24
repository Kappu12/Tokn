//! Optional snapshot sync. Only the explicit Totals schema crosses the wire.
use crate::{
    collector::{Roots, Snapshot},
    pricing::Cost,
    usage::Days,
};
use chacha20poly1305::{
    ChaCha20Poly1305, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::Path,
    sync::{Arc, Mutex, OnceLock, mpsc},
    thread,
    time::Duration,
};

pub const MAX: usize = 2_000_000;
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Link {
    pub address: String,
    pub secret: String,
    pub minutes: u64,
}
impl Link {
    pub fn load() -> Self {
        fs::read(Roots::default().data.join("sync.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(Self {
                minutes: 15,
                ..Self::default()
            })
    }
    pub fn save(&self) -> Result<()> {
        if !self.address.is_empty() {
            self.endpoint()?;
            key(&self.secret)?;
        }
        private_write(
            &Roots::default().data.join("sync.json"),
            &serde_json::to_vec(self)?,
        )?;
        trigger();
        Ok(())
    }
    fn endpoint(&self) -> Result<String> {
        let address = self.address.trim().trim_end_matches('/');
        let url = if address.contains("://") {
            address.to_owned()
        } else {
            format!(
                "http://{address}{}",
                if address.contains(':') { "" } else { ":7319" }
            )
        };
        let host = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
            .ok_or("Use HTTP or HTTPS")?;
        if host.is_empty()
            || host.contains(['@', '?', '#', '/', '\\'])
            || host.contains(char::is_whitespace)
        {
            return Err("Use server host and port".into());
        }
        Ok(format!("{url}/v1/usage"))
    }
}
pub fn private_write(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?
    }
    let mut opts = fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut f = opts.create(true).truncate(true).write(true).open(&temp)?;
    f.write_all(data)?;
    drop(f);
    fs::rename(temp, path)
}
fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    getrandom::fill(&mut b).expect("system randomness");
    b
}
pub fn identity(file: &Path, bytes: usize) -> Result<String> {
    if file.exists() {
        let value = fs::read_to_string(file)?.trim().to_owned();
        if hex::decode(&value)?.len() != bytes {
            return Err("Invalid stored key".into());
        }
        return Ok(value);
    }
    let value = hex::encode(&random::<32>()[..bytes]);
    private_write(file, value.as_bytes())?;
    Ok(value)
}
fn key(secret: &str) -> Result<[u8; 32]> {
    let bytes = hex::decode(secret.trim())?;
    if bytes.len() != 32 {
        return Err("Invalid secret".into());
    }
    Ok(blake3::derive_key("Tokn usage encryption v1", &bytes))
}
pub fn authorization(secret: &str) -> String {
    format!("Bearer {}", blake3::hash(secret.trim().as_bytes()).to_hex())
}
#[derive(Default, Clone, Serialize, Deserialize)]
struct Totals {
    days: Days,
    costs: BTreeMap<NaiveDate, Cost>,
}
#[derive(Serialize, Deserialize)]
pub struct Request {
    pub device: String,
    pub snapshot: Option<String>,
    pub known: BTreeMap<String, String>,
}
pub type Reply = BTreeMap<String, String>;

fn seal(secret: &str, id: &str, data: &[u8]) -> Result<String> {
    let cipher = ChaCha20Poly1305::new(&key(secret)?.into());
    let nonce = random::<12>();
    let bytes = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: data,
                aad: id.as_bytes(),
            },
        )
        .map_err(|_| "Encryption failed")?;
    Ok(hex::encode([nonce.as_slice(), &bytes].concat()))
}
fn open(secret: &str, id: &str, encoded: &str) -> Result<Totals> {
    let bytes = hex::decode(encoded)?;
    if bytes.len() < 28 {
        return Err("Truncated snapshot".into());
    }
    let cipher = ChaCha20Poly1305::new(&key(secret)?.into());
    let plain = cipher
        .decrypt(
            Nonce::from_slice(&bytes[..12]),
            Payload {
                msg: &bytes[12..],
                aad: id.as_bytes(),
            },
        )
        .map_err(|_| "Invalid snapshot")?;
    Ok(serde_json::from_slice(&plain)?)
}
#[derive(Default)]
struct State {
    local: Option<Snapshot>,
    peers: BTreeMap<String, Totals>,
    known: BTreeMap<String, String>,
    sent: Option<blake3::Hash>,
    status: String,
}
impl State {
    fn merged(&self) -> Option<Snapshot> {
        let mut out = self.local.clone()?;
        for totals in self.peers.values() {
            for (day, models) in &totals.days {
                let target = out.days.entry(*day).or_default();
                for (m, n) in models {
                    let sum = target.entry(m.clone()).or_default();
                    *sum = sum.saturating_add(*n);
                }
            }
            for (day, c) in &totals.costs {
                let sum = out.costs.entry(*day).or_default();
                sum.usd += c.usd;
                sum.covered = sum.covered.saturating_add(c.covered);
            }
        }
        out.sync = self.status.clone();
        out.devices = 1 + self.peers.len();
        Some(out)
    }
}
type Shared = Arc<Mutex<State>>;
fn exchange(state: &Shared, link: &Link, dir: &Path) -> Result<()> {
    let url = link.endpoint()?;
    let device = identity(&dir.join("device.id"), 16)?;
    let (known, sent, bytes) = {
        let guard = state.lock().unwrap();
        let data = guard.local.as_ref().ok_or("Loading")?;
        if data.pending > 0 || data.failed > 0 {
            return Err("Index incomplete".into());
        }
        (
            guard.known.clone(),
            guard.sent,
            serde_json::to_vec(&Totals {
                days: data.days.clone(),
                costs: data.costs.clone(),
            })?,
        )
    };
    let hash = blake3::hash(&bytes);
    let snapshot = if sent == Some(hash) {
        None
    } else {
        Some(seal(&link.secret, &device, &bytes)?)
    };
    let request = serde_json::to_vec(&Request {
        device: device.clone(),
        snapshot,
        known,
    })?;
    if request.len() > MAX {
        return Err("Usage too large".into());
    }
    let config = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .build(),
        )
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(12)))
        .build();
    let mut response = ureq::Agent::new_with_config(config)
        .post(url)
        .header("Authorization", authorization(&link.secret))
        .header("Content-Type", "application/json")
        .send(request.as_slice())?;
    if response.status() != 200 {
        return Err("Unexpected server response".into());
    }
    let reply: Reply = serde_json::from_slice(
        &response
            .body_mut()
            .with_config()
            .limit(32_000_000)
            .read_to_vec()?,
    )?;
    let mut next = Vec::new();
    for (id, s) in &reply {
        if id == &device {
            continue;
        }
        if !s.is_empty() {
            next.push((
                id.clone(),
                blake3::hash(s.as_bytes()).to_hex().to_string(),
                open(&link.secret, id, s)?,
            ));
        }
    }
    let mut g = state.lock().unwrap();
    g.peers.retain(|d, _| reply.contains_key(d));
    g.known.retain(|d, _| reply.contains_key(d));
    for (id, hash, totals) in next {
        g.known.insert(id.clone(), hash);
        g.peers.insert(id, totals);
    }
    g.sent = Some(hash);
    Ok(())
}
/// Explicit one-shot exchange, also useful in headless environments.
pub fn sync_once(roots: &Roots, link: &Link, local: Snapshot) -> Result<Snapshot> {
    let state = Shared::default();
    state.lock().unwrap().local = Some(local);
    exchange(&state, link, &roots.data)?;
    let snapshot = state.lock().unwrap().merged().unwrap();
    Ok(snapshot)
}
static WAKE: OnceLock<mpsc::Sender<()>> = OnceLock::new();
pub fn trigger() {
    if let Some(tx) = WAKE.get() {
        let _ = tx.send(());
    }
}

pub fn monitor(roots: Roots, publish: impl Fn(Snapshot) -> bool + Send + Sync + 'static) {
    let state = Shared::default();
    let (tx, rx) = mpsc::channel();
    let _ = WAKE.set(tx.clone());
    let publish = Arc::new(publish);
    let shared = state.clone();
    let callback = publish.clone();
    let dir = roots.data.clone();
    thread::spawn(move || {
        let mut wait = Duration::from_secs(86400);
        let mut last = Link::default();
        loop {
            if let Err(mpsc::RecvTimeoutError::Disconnected) = rx.recv_timeout(wait) {
                return;
            }
            while rx.try_recv().is_ok() {}
            let link = Link::load();
            let ready = {
                let mut g = shared.lock().unwrap();
                if (link.address.as_str(), link.secret.as_str())
                    != (last.address.as_str(), last.secret.as_str())
                {
                    g.peers.clear();
                    g.known.clear();
                    g.sent = None;
                }
                let ready = g
                    .local
                    .as_ref()
                    .is_some_and(|s| s.pending == 0 && s.failed == 0);
                g.status = if link.address.is_empty() {
                    String::new()
                } else if ready {
                    "Syncing…".into()
                } else {
                    "Waiting for local index".into()
                };
                if let Some(v) = g.merged() {
                    callback(v);
                }
                ready
            };
            last = link;
            wait = Duration::from_secs(86400);
            if last.address.is_empty() {
                continue;
            }
            if !ready {
                wait = Duration::from_secs(last.minutes.clamp(5, 1440) * 60);
                continue;
            }
            let result = exchange(&shared, &last, &dir);
            if result.is_err() {
                shared.lock().unwrap().sent = None;
            }
            let mut g = shared.lock().unwrap();
            g.status = match result {
                Ok(()) => format!(
                    "Synced {} · {} device{}",
                    chrono::Local::now().format("%H:%M"),
                    1 + g.peers.len(),
                    if g.peers.is_empty() { "" } else { "s" }
                ),
                Err(e) if e.to_string().contains("401") => "Sync failed · Check secret".into(),
                Err(_) => "Sync failed · Check connection".into(),
            };
            if let Some(v) = g.merged() {
                callback(v);
            }
            wait = Duration::from_secs(last.minutes.clamp(5, 1440) * 60);
        }
    });
    let mut started = false;
    crate::collector::run(roots, true, move |s| {
        let mut g = state.lock().unwrap();
        if !started && s.pending == 0 && s.failed == 0 {
            started = true;
            let _ = tx.send(());
        }
        g.local = Some(s);
        publish(g.merged().unwrap())
    });
}
