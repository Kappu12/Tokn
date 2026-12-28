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
        Self::load_from(&Roots::default().data)
    }
    fn load_from(dir: &Path) -> Self {
        fs::read(dir.join("sync.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(Self {
                minutes: 15,
                ..Self::default()
            })
    }
    fn same_pair(&self, other: &Self) -> bool {
        self.address == other.address && self.secret == other.secret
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
        let (scheme, host, bare) = match address.split_once("://") {
            Some((scheme @ ("https" | "http"), host)) => (scheme, host, false),
            Some(_) => return Err("Use HTTP or HTTPS".into()),
            None => ("http", address, true),
        };
        let authority = host.parse::<ureq::http::uri::Authority>()?;
        if host.contains('@')
            || authority.host().is_empty()
            || (authority.host() != host && authority.port_u16().is_none_or(|p| p == 0))
        {
            return Err("Use server host and port".into());
        }
        let port = if bare && authority.port().is_none() {
            ":7319"
        } else {
            ""
        };
        Ok(format!("{scheme}://{host}{port}/v1/usage"))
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
    // Simultaneous saves must not truncate each other's temporary files.
    let temp = path.with_extension(format!("{}.tmp", hex::encode(random::<12>())));
    let mut f = opts.create_new(true).write(true).open(&temp)?;
    let result = f.write_all(data);
    drop(f);
    let result = result.and_then(|_| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    getrandom::fill(&mut b).expect("system randomness");
    b
}
pub fn identity(file: &Path, bytes: usize) -> Result<String> {
    if !(1..=32).contains(&bytes) {
        return Err("Invalid identity size".into());
    }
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
    waiting_for_index: bool,
}
struct Upload {
    totals: Totals,
    known: BTreeMap<String, String>,
    sent: Option<blake3::Hash>,
}
struct Download {
    updated: BTreeMap<String, Totals>,
    known: BTreeMap<String, String>,
    sent: blake3::Hash,
}
impl State {
    fn set_local(&mut self, snapshot: Snapshot) -> bool {
        // An exchange requested mid-index should resume as soon as the index
        // is ready, without syncing on every subsequent file event.
        let wake = self.local.is_none()
            || self.waiting_for_index && snapshot.pending == 0 && snapshot.failed == 0;
        if wake {
            self.waiting_for_index = false;
        }
        self.local = Some(snapshot);
        wake
    }
    fn upload(&mut self) -> Option<Upload> {
        self.waiting_for_index = true;
        let data = self.local.as_ref()?;
        if data.pending > 0 || data.failed > 0 || data.devices > 1 {
            return None;
        }
        self.waiting_for_index = false;
        Some(Upload {
            totals: Totals {
                days: data.days.clone(),
                costs: data.costs.clone(),
            },
            known: self.known.clone(),
            sent: self.sent,
        })
    }
    fn apply(&mut self, download: Download) {
        self.peers.retain(|d, _| download.known.contains_key(d));
        self.peers.extend(download.updated);
        self.known = download.known;
        self.sent = Some(download.sent);
    }
    fn clear_peers(&mut self) {
        self.waiting_for_index = false;
        self.peers.clear();
        self.known.clear();
        self.sent = None;
        self.status.clear();
    }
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
fn exchange(upload: Upload, link: &Link, dir: &Path) -> Result<Download> {
    let url = link.endpoint()?;
    let device = identity(&dir.join("device.id"), 16)?;
    let bytes = serde_json::to_vec(&upload.totals)?;
    let hash = blake3::hash(&bytes);
    let snapshot = if upload.sent == Some(hash) {
        None
    } else {
        Some(seal(&link.secret, &device, &bytes)?)
    };
    let request = Request {
        device: device.clone(),
        snapshot,
        known: upload.known,
    };
    let payload = serde_json::to_vec(&request)?;
    if payload.len() > MAX {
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
        .send(payload.as_slice())?;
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
    let mut known = request.known;
    known.retain(|d, _| reply.contains_key(d));
    let mut updated = BTreeMap::new();
    for (id, s) in &reply {
        if id == &device {
            continue;
        }
        if s.is_empty() {
            if !known.contains_key(id) {
                return Err("Missing peer snapshot".into());
            }
        } else {
            known.insert(id.clone(), blake3::hash(s.as_bytes()).to_hex().to_string());
            updated.insert(id.clone(), open(&link.secret, id, s)?);
        }
    }
    Ok(Download {
        updated,
        known,
        sent: hash,
    })
}
/// Explicit one-shot exchange, also useful in headless environments.
pub fn sync_once(roots: &Roots, link: &Link, local: Snapshot) -> Result<Snapshot> {
    let mut state = State::default();
    state.set_local(local);
    let upload = state.upload().ok_or("Expected a complete local index")?;
    state.apply(exchange(upload, link, &roots.data)?);
    Ok(state.merged().unwrap())
}
static WAKE: OnceLock<mpsc::Sender<()>> = OnceLock::new();
pub fn trigger() {
    if let Some(tx) = WAKE.get() {
        let _ = tx.send(());
    }
}

pub fn monitor(roots: Roots, publish: impl Fn(Snapshot) -> bool + Send + Sync + 'static) {
    let state = Arc::new(Mutex::new(State::default()));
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
            let link = Link::load_from(&dir);
            let upload = {
                let mut g = shared.lock().unwrap();
                if !link.same_pair(&last) {
                    g.clear_peers();
                }
                let upload = if link.address.is_empty() {
                    None
                } else {
                    g.upload()
                };
                g.status = if link.address.is_empty() {
                    String::new()
                } else if upload.is_some() {
                    "Syncing…".into()
                } else {
                    "Waiting for local index".into()
                };
                if let Some(v) = g.merged()
                    && !callback(v)
                {
                    return;
                }
                upload
            };
            last = link;
            wait = if last.address.is_empty() {
                Duration::from_secs(86400)
            } else {
                Duration::from_secs(last.minutes.clamp(5, 1440) * 60)
            };
            let Some(upload) = upload else { continue };
            let result = exchange(upload, &last, &dir);
            // A disconnect or server switch while the request was in flight
            // must never publish the previous server's result.
            let current = Link::load_from(&dir);
            let mut g = shared.lock().unwrap();
            if !last.same_pair(&current) {
                g.clear_peers();
                wait = Duration::ZERO;
                continue;
            }
            g.status = match result {
                Ok(download) => {
                    g.apply(download);
                    format!(
                        "Synced {} · {} device{}",
                        chrono::Local::now().format("%H:%M"),
                        1 + g.peers.len(),
                        if g.peers.is_empty() { "" } else { "s" }
                    )
                }
                Err(e) => {
                    g.sent = None;
                    match e.downcast_ref::<ureq::Error>() {
                        Some(ureq::Error::StatusCode(401)) => "Sync failed · Check secret".into(),
                        _ => "Sync failed · Check connection".into(),
                    }
                }
            };
            if let Some(v) = g.merged()
                && !callback(v)
            {
                return;
            }
        }
    });
    crate::collector::run(roots, true, move |s| {
        let mut g = state.lock().unwrap();
        let wake = g.set_local(s);
        if !publish(g.merged().unwrap()) {
            g.local = None;
            return false;
        }
        if wake {
            let _ = tx.send(());
        }
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sync_accepts_origins_and_defaults_bare_hosts_to_the_relay_port() {
        let endpoint = |address: &str| {
            Link {
                address: address.into(),
                ..Link::default()
            }
            .endpoint()
        };
        for (addr, expected) in [
            ("localhost", "http://localhost:7319/v1/usage"),
            ("[::1]", "http://[::1]:7319/v1/usage"),
            ("[::1]:4455", "http://[::1]:4455/v1/usage"),
            ("https://relay.example/", "https://relay.example/v1/usage"),
        ] {
            assert_eq!(endpoint(addr).unwrap(), expected);
        }
        for bad in [
            "",
            "/",
            ":7319",
            "relay:bad",
            "relay:0",
            "relay:65536",
            "user@relay",
            "relay/path",
            "relay?key",
            "relay#f",
            "relay\\path",
            "ftp://relay",
        ] {
            assert!(endpoint(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn sync_due_during_indexing_resumes_once_when_ready() {
        let mut state = State::default();
        assert!(state.set_local(Snapshot::default()));
        assert!(state.upload().is_some());
        assert!(!state.set_local(Snapshot {
            pending: 1,
            ..Snapshot::default()
        }));
        assert!(state.upload().is_none());
        assert!(!state.set_local(Snapshot {
            failed: 1,
            ..Snapshot::default()
        }));
        assert!(state.set_local(Snapshot::default()));
        assert!(!state.set_local(Snapshot::default()));
        assert!(state.upload().is_some());
    }

    #[test]
    fn late_reply_keeps_live_totals_and_never_resends_peer_data() {
        let day = chrono::Local::now().date_naive();
        let counts = |n| BTreeMap::from([(day, BTreeMap::from([("model".into(), n)]))]);
        let mut state = State::default();
        state.set_local(Snapshot {
            days: counts(5),
            ..Snapshot::default()
        });
        let upload = state.upload().unwrap();
        state.set_local(Snapshot {
            days: counts(8),
            ..Snapshot::default()
        });
        let peer = Totals {
            days: counts(12),
            ..Totals::default()
        };
        let known = BTreeMap::from([("peer".into(), "hash".into())]);
        let sent = blake3::hash(&serde_json::to_vec(&upload.totals).unwrap());
        state.apply(Download {
            updated: BTreeMap::from([("peer".into(), peer)]),
            known: known.clone(),
            sent,
        });
        assert_eq!(state.merged().unwrap().day(day), 20);
        assert_eq!(state.upload().unwrap().totals.days, counts(8));
        state.apply(Download {
            updated: BTreeMap::new(),
            known,
            sent,
        });
        assert_eq!(state.merged().unwrap().day(day), 20);
        state.apply(Download {
            updated: BTreeMap::new(),
            known: BTreeMap::new(),
            sent,
        });
        assert_eq!(state.merged().unwrap().day(day), 8);
    }
}
