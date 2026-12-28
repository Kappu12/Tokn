use crate::usage::{Agent, Days, Limit, Session};
use chrono::{Local, NaiveDate};
use notify::{RecursiveMode, Watcher};
use rusqlite::{Connection, params};

use std::{
    collections::{HashMap, HashSet},
    env,
    fs::{self, File},
    io::{self, BufReader, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant, SystemTime},
};
use walkdir::WalkDir;

#[derive(Clone, Debug)]
pub struct Roots {
    pub codex: PathBuf,
    pub claude: PathBuf,
    pub data: PathBuf,
}
impl Default for Roots {
    fn default() -> Self {
        let home = env::home_dir().unwrap_or_default();
        let path = |key: &str, fallback: PathBuf| {
            env::var_os(key)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .unwrap_or(fallback)
        };
        Self {
            codex: path("CODEX_HOME", home.join(".codex")),
            claude: path("CLAUDE_CONFIG_DIR", home.join(".claude")),
            data: path(
                "TOKN_DATA",
                if cfg!(target_os = "macos") {
                    home.join("Library/Application Support/Tokn")
                } else {
                    path("LOCALAPPDATA", home.join(".local/share")).join("Tokn")
                },
            ),
        }
    }
}
impl Roots {
    fn folders(&self) -> [(Agent, PathBuf); 4] {
        [
            (Agent::Codex, self.codex.join("sessions")),
            (Agent::Codex, self.codex.join("archived_sessions")),
            (Agent::Claude, self.claude.join("projects")),
            (Agent::Claude, self.claude.join("transcripts")),
        ]
    }
}
#[derive(Clone, Debug, serde::Deserialize)]
pub struct Row {
    pub activity: Vec<NaiveDate>,
    pub agent: Agent,
    pub title: String,
    pub model: String,
    pub total: u64,
    pub last: i64,
    pub active: bool,
}
impl Row {
    pub fn running(&self, now: i64) -> bool {
        self.active
            && (0..if self.agent == Agent::Claude {
                120
            } else {
                600
            })
                .contains(&(now - self.last))
    }
}
#[derive(Default, Debug, Clone)]
pub struct Snapshot {
    pub sync: String,
    pub devices: usize,
    pub days: Days,
    pub costs: std::collections::BTreeMap<NaiveDate, crate::pricing::Cost>,
    pub samples: HashMap<Agent, Vec<Limit>>,
    pub rows: Vec<Row>,
    pub limits: Vec<(Agent, Vec<Limit>)>,
    pub pending: usize,
    pub failed: usize,
    pub cached: bool,
    pub observing: bool,
    pub totals: [u64; 2],
}
impl Snapshot {
    pub fn day(&self, date: NaiveDate) -> u64 {
        self.days
            .get(&date)
            .map(|m| m.values().copied().fold(0, u64::saturating_add))
            .unwrap_or_default()
    }
    pub fn summary(&self) -> String {
        format!(
            "Codex {} · Claude {} · today {} · {} days · {} sessions · {} pending · {} errors · windows {:?}",
            self.totals[0],
            self.totals[1],
            self.day(Local::now().date_naive()),
            self.days.len(),
            self.rows.len(),
            self.pending,
            self.failed,
            self.limits
                .iter()
                .map(|(a, v)| (a.name(), v.iter().map(|l| l.minutes).collect::<Vec<_>>()))
                .collect::<Vec<_>>()
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: i64,
    created: i64,
}
fn stamp(path: &Path) -> io::Result<Stamp> {
    let m = path.metadata()?;
    let time = |t: io::Result<SystemTime>| {
        t.ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map_or(0, |t| t.as_nanos() as i64)
    };
    Ok(Stamp {
        len: m.len(),
        modified: time(m.modified()),
        created: time(m.created()),
    })
}

fn packed(p: &Path) -> bool {
    p.extension().is_some_and(|s| s == "zst")
}
fn valid(p: &Path) -> bool {
    p.file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.ends_with(".jsonl") || s.ends_with(".jsonl.zst"))
}
#[derive(Clone)]
struct Entry {
    agent: Agent,
    stamp: Stamp,
    session: Arc<Session>,
}
impl Entry {
    // Older readers dropped valid readings on empty events and retained
    // conflicting zeros. Reparse only a suspect *recent* source, keeping
    // its totals visible until the replacement has been read successfully.
    fn refresh_quota(&self, now: i64) -> bool {
        let s = &self.session;
        self.agent == Agent::Codex
            && s.limit_nanos.is_none()
            && s.limit_at >= now - 900
            && (s.limits.is_empty()
                || s.limit_at > now
                || s.limits
                    .iter()
                    .any(|w| w.used == 0. || w.remaining_at(w.observed).is_none()))
    }
}
fn collect(path: &Path, agent: Agent, old: Option<&Entry>) -> io::Result<Entry> {
    let mark = stamp(path)?;
    let mut f = File::open(path)?;
    let mut session = Session::default();
    if packed(path) {
        #[cfg(not(target_os = "macos"))]
        let reader = {
            let mut reader = zstd::stream::read::Decoder::new(f)?;
            reader.window_log_max(27)?;
            reader
        };
        #[cfg(target_os = "macos")]
        let reader = MacFrames::new(f)?;
        session.read(agent, BufReader::with_capacity(128 * 1024, reader), true)?;
    } else {
        if let Some(prev) = old.filter(|p| {
            p.stamp.created == mark.created
                && p.stamp.len < mark.len
                && p.session.offset <= mark.len
        }) {
            session = (*prev.session).clone();
            f.seek(SeekFrom::Start(session.offset))?;
        }
        session.read(agent, BufReader::with_capacity(128 * 1024, f), false)?;
    }
    Ok(Entry {
        agent,
        stamp: mark,
        session: Arc::new(session),
    })
}

fn open_cache(data: &Path) -> Option<Connection> {
    fs::create_dir_all(data).ok()?;
    let c = Connection::open(data.join("usage.sqlite")).ok()?;
    c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
        CREATE TABLE IF NOT EXISTS files_v1(path TEXT PRIMARY KEY, size INTEGER, mtime INTEGER, born INTEGER, summary BLOB);").ok()?;
    Some(c)
}
fn cached(c: &Connection, path: &Path, agent: Agent) -> Option<Entry> {
    let (mark, bytes) = c
        .query_row(
            "SELECT size,mtime,born,summary FROM files_v1 WHERE path=?1",
            [path.to_string_lossy().as_ref()],
            |r| {
                Ok((
                    Stamp {
                        len: r.get(0)?,
                        modified: r.get(1)?,
                        created: r.get(2)?,
                    },
                    r.get::<_, Vec<u8>>(3)?,
                ))
            },
        )
        .ok()?;
    let session: Session = serde_json::from_slice(&bytes).ok()?;
    // Invalidate older summaries that retained replayed parent metadata.
    if agent == Agent::Codex
        && let Some(name) = path.file_name().and_then(|n| n.to_str())
        && name.starts_with("rollout-")
        && session.id.len() == 36
        && !name
            .trim_end_matches(".zst")
            .trim_end_matches(".jsonl")
            .ends_with(&session.id)
    {
        return None;
    }
    Some(Entry {
        agent,
        stamp: mark,
        session: Arc::new(session),
    })
}
fn store(c: &Connection, path: &Path, e: &Entry) -> bool {
    let Ok(data) = serde_json::to_vec(&*e.session) else {
        return false;
    };
    c.execute(
        "INSERT OR REPLACE INTO files_v1 VALUES (?1,?2,?3,?4,?5)",
        params![
            path.to_string_lossy().as_ref(),
            e.stamp.len,
            e.stamp.modified,
            e.stamp.created,
            data
        ],
    )
    .is_ok()
}
fn titles(root: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    // Read the local thread list in memory only. Do not copy prompts or titles into sync.
    if let Ok(files) = fs::read_dir(root) {
        for entry in files.flatten() {
            let file = entry.file_name();
            let name = file.to_string_lossy();
            if !name.starts_with("state_") || !name.ends_with(".sqlite") {
                continue;
            }
            let Ok(db) = Connection::open_with_flags(
                entry.path(),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            ) else {
                continue;
            };
            let Ok(mut query) =
                db.prepare("SELECT id, substr(coalesce(nullif(name,''),title),1,96) FROM threads")
            else {
                continue;
            };
            if let Ok(rows) =
                query.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            {
                for (id, title) in rows.flatten() {
                    if !title.trim().is_empty() {
                        out.insert(id, title.chars().filter(|c| !c.is_control()).collect());
                    }
                }
            }
        }
    }
    if let Ok(data) = fs::read_to_string(root.join("session_index.jsonl")) {
        for l in data.lines() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(l)
                && let (Some(k), Some(name)) = (v["id"].as_str(), v["thread_name"].as_str())
            {
                out.insert(
                    k.to_owned(),
                    name.chars().filter(|c| !c.is_control()).take(96).collect(),
                );
            }
        }
    }
    out
}
pub fn claude_status(data: &Path, input: impl io::Read) -> io::Result<()> {
    let v: serde_json::Value = serde_json::from_reader(input)?;
    if !v["rate_limits"].is_object() {
        return Ok(());
    }
    fs::create_dir_all(data)?;
    // Status hooks from simultaneous sessions update the same history.
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(data.join("claude-limits.lock"))?;
    lock.lock()?;
    let now = Local::now().timestamp();
    let items = crate::usage::limits(&v["rate_limits"], now);
    if items.is_empty() {
        return Ok(());
    }
    let path = data.join("claude-limits.json");
    let tmp = data.join(format!("claude-{}.tmp", std::process::id()));
    let history_path = data.join("claude-history.json");
    let mut history: Vec<Limit> = fs::read(&history_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    history.retain(|l| (now - 16 * 86400..=now).contains(&l.observed));
    for item in &items {
        item.record(&mut history);
    }
    fs::write(&tmp, serde_json::to_vec(&history)?)?;
    fs::rename(&tmp, history_path)?;
    fs::write(&tmp, serde_json::to_vec(&items)?)?;
    fs::rename(tmp, path)
}

/// A device-local import replaces overlapping calendar days. Never add a
/// second copy of the same day's usage when the native log index catches up.
#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct History {
    days: Days,
    costs: std::collections::BTreeMap<NaiveDate, crate::pricing::Cost>,
    partial_day: Option<NaiveDate>,
    rows: Vec<Row>,
    samples: HashMap<Agent, Vec<Limit>>,
}
impl History {
    fn apply(&self, out: &mut Snapshot) {
        for (&day, models) in &self.days {
            // The final day may already contain new activity since export.
            if Some(day) == self.partial_day
                && out.day(day) >= models.values().copied().fold(0, u64::saturating_add)
            {
                continue;
            }
            out.days.insert(day, models.clone());
            out.costs.remove(&day);
            if let Some(cost) = self.costs.get(&day) {
                out.costs.insert(day, *cost);
            }
        }
        out.rows.extend(self.rows.iter().cloned());
        for (&agent, samples) in &self.samples {
            let points = out.samples.entry(agent).or_default();
            // The import and local logs may contain the same quota transitions.
            // Avoid counting a rise twice when one source recorded it later.
            let mut last = HashMap::new();
            for sample in samples {
                let t = last.entry(sample.minutes).or_insert(0);
                *t = (*t).max(sample.observed);
            }
            points.retain(|p| last.get(&p.minutes).is_none_or(|t| p.observed > *t));
            points.extend_from_slice(samples);
        }
    }
}

/// Reconcile across logs as well as within each one. An older response can
/// arrive last in another thread. Never advance the timestamp of a held value.
fn reconcile_codex(history: &mut Vec<Limit>, current: &mut [Limit]) {
    history.sort_by(|a, b| {
        a.observed
            .cmp(&b.observed)
            .then_with(|| b.used.total_cmp(&a.used))
    });
    let mut latest = HashMap::<_, Limit>::new();
    history.retain(|w| {
        if let Some(prev) = latest.get(&w.minutes)
            && (prev.conflicts_with(w)
                || (prev.observed == w.observed && prev.used == w.used && prev.same_window(w)))
        {
            return false;
        }
        latest.insert(w.minutes, w.clone());
        true
    });
    for w in current {
        if let Some(prev) = latest.get(&w.minutes)
            && (prev.observed > w.observed || prev.conflicts_with(w))
        {
            *w = prev.clone();
        }
    }
}

#[derive(Default)]
struct Index {
    history: History,
    invalid_history: bool,
    entries: HashMap<PathBuf, Entry>,
    running_order: HashMap<(Agent, String), usize>,
    failed: HashSet<PathBuf>,
    pending: HashSet<PathBuf>,
    names: HashMap<String, String>,
    watching: bool,
    cache: Option<Connection>,
}
impl Index {
    fn snapshot(&mut self, roots: &Roots) -> Snapshot {
        let now = Local::now().timestamp();
        let mut out = Snapshot {
            pending: self.pending.len(),
            failed: self.failed.len() + usize::from(self.invalid_history),
            cached: self.cache.is_some(),
            observing: self.watching,
            ..Default::default()
        };
        let mut selected = std::collections::BTreeMap::new();
        for (path, e) in &self.entries {
            let s = &e.session;
            let key = if s.id.is_empty() {
                path.to_string_lossy()
            } else {
                std::borrow::Cow::Borrowed(s.id.as_str())
            };
            // A rollout can briefly exist in both the active and archive directories.
            let prev = selected.entry((e.agent.name(), key)).or_insert(e);
            if (s.last, s.total, s.limit_at, s.limit_nanos, e.stamp.modified)
                > (
                    prev.session.last,
                    prev.session.total,
                    prev.session.limit_at,
                    prev.session.limit_nanos,
                    prev.stamp.modified,
                )
            {
                *prev = e
            }
        }
        let mut quota = None;
        let mut running = Vec::new();
        for ((_, id), e) in selected {
            let s = &e.session;
            if e.agent == Agent::Codex
                && !s.limits.is_empty()
                && (1..=now).contains(&s.limit_at)
                && quota.is_none_or(|q: &Session| {
                    (q.limit_at, q.limit_nanos) < (s.limit_at, s.limit_nanos)
                })
            {
                quota = Some(s)
            }
            if !s.samples.is_empty() || !s.limits.is_empty() {
                out.samples.entry(e.agent).or_default().extend(
                    s.samples
                        .iter()
                        .chain(&s.limits)
                        .filter(|w| (now - 16 * 86400..=now).contains(&w.observed))
                        .cloned(),
                );
            }
            if s.last == 0 && s.total == 0 {
                continue;
            }
            let total = &mut out.totals[usize::from(e.agent == Agent::Claude)];
            *total = total.saturating_add(s.total);
            for (day, c) in &s.costs {
                let sum = out.costs.entry(*day).or_default();
                sum.usd += c.usd;
                sum.covered = sum.covered.saturating_add(c.covered);
            }
            for (day, models) in &s.days {
                let target = out.days.entry(*day).or_default();
                for (model, value) in models {
                    let slot = target.entry(model.clone()).or_default();
                    *slot = slot.saturating_add(*value);
                }
            }
            let title = self.names.get(&s.id).unwrap_or(&s.title);
            // The first usage record may arrive well after a session starts or resumes.
            let mut activity: Vec<_> = s.days.keys().copied().collect();
            if let Some(last) = chrono::DateTime::from_timestamp(s.last, 0)
                && s.last > 0
            {
                let day = last.with_timezone(&Local).date_naive();
                if let Err(at) = activity.binary_search(&day) {
                    activity.insert(at, day);
                }
            }
            let row = Row {
                activity,
                agent: e.agent,
                title: if title.is_empty() {
                    format!(
                        "{} {}",
                        e.agent.name(),
                        s.id.chars().take(7).collect::<String>()
                    )
                } else {
                    title.clone()
                },
                model: s.model.clone(),
                total: s.total,
                last: s.last,
                active: s.active,
            };
            if row.running(now) {
                let key = (e.agent, id.into_owned());
                let rank = self.running_order.get(&key).copied().unwrap_or(usize::MAX);
                running.push((rank, key, row));
            } else {
                out.rows.push(row);
            }
        }
        if let Some(s) = quota {
            let mut windows = s.limits.clone();
            if let Some(samples) = out.samples.get_mut(&Agent::Codex) {
                reconcile_codex(samples, &mut windows);
            }
            out.limits.push((Agent::Codex, windows));
        }
        if let Ok(bytes) = fs::read(roots.data.join("claude-history.json"))
            && let Ok(history) = serde_json::from_slice::<Vec<Limit>>(&bytes)
        {
            out.samples.insert(Agent::Claude, history);
        }
        self.history.apply(&mut out);
        out.rows.sort_by_key(|r| std::cmp::Reverse(r.last));

        // Token updates change last activity, but must not rotate the visible three.
        // Keep existing runs in order, then append newly observed runs, newest first.
        running.sort_by_key(|(rank, _, row)| (*rank, std::cmp::Reverse(row.last)));
        self.running_order.clear();
        out.rows.splice(
            0..0,
            running.into_iter().enumerate().map(|(i, (_, key, row))| {
                self.running_order.insert(key, i);
                row
            }),
        );
        if let Ok(data) = fs::read(roots.data.join("claude-limits.json"))
            && let Ok(items) = serde_json::from_slice::<Vec<Limit>>(&data)
            && !items.is_empty()
        {
            let samples = out.samples.entry(Agent::Claude).or_default();
            for item in &items {
                if !samples.iter().rev().take(3).any(|p| {
                    p.observed == item.observed && p.same_window(item) && p.used == item.used
                }) {
                    samples.push(item.clone());
                }
            }
            out.limits.push((Agent::Claude, items))
        }
        for samples in out.samples.values_mut() {
            samples.sort_by_key(|s| s.observed);
        }
        out
    }
    fn finish(&mut self, path: PathBuf, result: io::Result<Entry>) {
        self.pending.remove(&path);
        match result {
            Ok(e) => {
                self.failed.remove(&path);
                if self.cache.as_ref().is_some_and(|c| !store(c, &path, &e)) {
                    self.cache = None
                }
                self.entries.insert(path, e);
            }
            Err(_) => {
                if path.exists() {
                    self.failed.insert(path);
                }
            }
        }
    }
}

enum Update {
    File(PathBuf, io::Result<Entry>),
    Change(Vec<PathBuf>),
    Rescan,
}
type Job = (PathBuf, Agent, Option<Entry>);

/// The backlog and newly appended events have independent readers so that a very
/// large compressed archive never delays a live turn. Only this loop writes SQLite.
pub fn run(roots: Roots, watch: bool, mut publish: impl FnMut(Snapshot) -> bool) {
    let (tx, rx) = mpsc::channel();
    let (history, invalid_history) = match fs::read(roots.data.join("history.json")) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(h) => (h, false),
            Err(_) => (History::default(), true),
        },
        Err(e) => (History::default(), e.kind() != io::ErrorKind::NotFound),
    };
    let mut index = Index {
        history,
        invalid_history,
        cache: open_cache(&roots.data),
        names: titles(&roots.codex),
        ..Default::default()
    };
    let worker = |tx: mpsc::Sender<Update>| {
        let (jobs, queue) = mpsc::channel::<Job>();
        thread::spawn(move || {
            #[cfg(windows)]
            unsafe {
                use windows_sys::Win32::System::Threading::*;
                SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
            }
            for (path, agent, prev) in queue {
                let result = collect(&path, agent, prev.as_ref());
                if tx.send(Update::File(path, result)).is_err() {
                    break;
                }
            }
        });
        jobs
    };
    let cold = worker(tx.clone());
    let live = worker(tx.clone());
    let folders = roots.folders();
    let notify_tx = tx.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let Ok(e) = event else {
            let _ = notify_tx.send(Update::Rescan);
            return;
        };
        if e.need_rescan() {
            let _ = notify_tx.send(Update::Rescan);
        } else if !e.kind.is_access() {
            let paths: Vec<_> = e
                .paths
                .into_iter()
                .filter(|p| valid(p) || p.ends_with("claude-limits.json"))
                .collect();
            if !paths.is_empty() {
                let _ = notify_tx.send(Update::Change(paths));
            }
        }
    })
    .ok();
    let mut watched = HashSet::new();
    let mut dirty = HashSet::new();
    let mut last_scan = None;
    let mut rescan = false;
    let mut discovery = Instant::now();
    let mut last_emit = Instant::now();
    let mut changed = false;
    let mut final_sent = false;
    loop {
        // New agent installations can create their first log directory after startup.
        let new_folder = if watch && discovery.elapsed() > Duration::from_secs(2) {
            discovery = Instant::now();
            // A watcher can silently coalesce the final write of a turn. Check
            // recently active logs without walking the entire archive.
            let cutoff = (Local::now().timestamp() - 900) * 1_000_000_000;
            for (p, entry) in &index.entries {
                if entry.stamp.modified >= cutoff
                    && !packed(p)
                    && !index.pending.contains(p)
                    && stamp(p).is_ok_and(|s| s != entry.stamp)
                {
                    dirty.insert(p.clone());
                }
            }
            folders
                .iter()
                .any(|(_, d)| !watched.contains(d) && d.is_dir())
        } else {
            false
        };
        let scan = new_folder
            || last_scan.is_none_or(|t: Instant| {
                t.elapsed()
                    > Duration::from_secs(if rescan {
                        1
                    } else if index.watching {
                        30
                    } else {
                        5
                    })
            });
        if scan {
            rescan = false;
            let first = last_scan.is_none();
            last_scan = Some(Instant::now());
            if watch && let Some(w) = &mut watcher {
                if !watched.contains(&roots.codex)
                    && roots.codex.is_dir()
                    && w.watch(&roots.codex, RecursiveMode::NonRecursive).is_ok()
                {
                    watched.insert(roots.codex.clone());
                }
                for dir in folders.iter().map(|(_, d)| d).chain([&roots.data]) {
                    if !watched.contains(dir)
                        && dir.is_dir()
                        && w.watch(dir, RecursiveMode::Recursive).is_ok()
                    {
                        watched.insert(dir.clone());
                    }
                }
                index.watching = folders
                    .iter()
                    .all(|(_, dir)| !dir.is_dir() || watched.contains(dir));
            }
            // Restore previously indexed sessions whose source agent has pruned the log.
            // Never mix caches for different configured roots.
            if first
                && let Some(cache) = &index.cache
                && let Ok(mut q) = cache.prepare("SELECT path FROM files_v1")
                && let Ok(paths) = q.query_map([], |r| r.get::<_, String>(0))
            {
                for path in paths.flatten().map(PathBuf::from) {
                    if let Some((agent, _)) = folders.iter().find(|(_, dir)| path.starts_with(dir))
                        && let Some(mut item) = cached(cache, &path, *agent)
                    {
                        if !path.is_file() {
                            Arc::make_mut(&mut item.session).active = false;
                        }
                        index.entries.insert(path, item);
                    }
                }
            }
            let mut list = Vec::new();
            for (agent, dir) in &folders {
                for file in WalkDir::new(dir)
                    .into_iter()
                    .flatten()
                    .filter(|f| f.file_type().is_file() && valid(f.path()))
                {
                    let path = file.into_path();
                    if let Ok(mark) = stamp(&path) {
                        list.push((mark, path, *agent))
                    }
                }
            }
            list.sort_by_key(|(mark, _, _)| std::cmp::Reverse(mark.modified));
            let now = Local::now().timestamp();
            for (mark, path, agent) in list {
                let prev = index.entries.get(&path).filter(|e| !e.refresh_quota(now));
                if prev.is_some_and(|e| e.stamp == mark) {
                    continue;
                }
                if !index.pending.insert(path.clone()) {
                    dirty.insert(path);
                    continue;
                }
                let queue = if packed(&path) { &cold } else { &live };
                let _ = queue.send((path, agent, prev.cloned()));
            }
            changed = true;
        }
        let event = rx.recv_timeout(if changed || !dirty.is_empty() {
            Duration::from_millis(100)
        } else {
            Duration::from_secs(2)
        });
        match event {
            Ok(Update::File(path, result)) => {
                index.finish(path, result);
                changed = true;
            }
            Ok(Update::Change(paths)) => {
                dirty.extend(paths);
            }
            Ok(Update::Rescan) => rescan = true,
            Err(_) => {}
        }
        if !dirty.is_empty() && last_emit.elapsed() >= Duration::from_millis(250) {
            dirty.retain(|p| {
                if p.ends_with("claude-limits.json") {
                    changed = true;
                    return false;
                }
                if p.ends_with("session_index.jsonl") {
                    index.names = titles(&roots.codex);
                    changed = true;
                    return false;
                }
                if index.pending.contains(p) {
                    return true;
                }
                if let Some((agent, _)) = folders.iter().find(|(_, dir)| p.starts_with(dir))
                    && let Ok(mark) = stamp(p)
                    && index.entries.get(p).is_none_or(|e| e.stamp != mark)
                {
                    index.pending.insert(p.clone());
                    let _ = live.send((p.clone(), *agent, index.entries.get(p).cloned()));
                }
                false
            });
        }
        if !index.pending.is_empty() {
            final_sent = false
        }
        if changed
            && (last_emit.elapsed() > Duration::from_millis(700)
                || index.pending.is_empty() && !final_sent)
        {
            let done = index.pending.is_empty();
            if !publish(index.snapshot(&roots)) || (!watch && done) {
                return;
            }
            last_emit = Instant::now();
            changed = false;
            final_sent = done;
        }
    }
}
#[cfg(target_os = "macos")]
struct MacFrames(
    Option<ruzstd::decoding::StreamingDecoder<BufReader<File>, ruzstd::decoding::FrameDecoder>>,
);
#[cfg(target_os = "macos")]
impl MacFrames {
    fn new(file: File) -> io::Result<Self> {
        Ok(Self(Some(
            ruzstd::decoding::StreamingDecoder::new(BufReader::new(file))
                .map_err(io::Error::other)?,
        )))
    }
}
#[cfg(target_os = "macos")]
impl io::Read for MacFrames {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        use std::io::BufRead;
        if buf.is_empty() {
            return Ok(0);
        }
        while let Some(d) = self.0.as_mut() {
            let n = d.read(buf)?;
            if n != 0 {
                return Ok(n);
            }
            let mut source = self.0.take().unwrap().into_inner();
            if source.fill_buf()?.is_empty() {
                return Ok(0);
            }
            self.0 =
                Some(ruzstd::decoding::StreamingDecoder::new(source).map_err(io::Error::other)?);
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_sessions_keep_their_slots_until_they_finish() {
        let mut index = Index::default();
        let roots = Roots {
            data: std::env::temp_dir().join(format!("tokn-empty-{}", std::process::id())),
            ..Roots::default()
        };
        let now = Local::now().timestamp();
        let add = |index: &mut Index, name: &str, agent, last, active| {
            let mut session = Session::default();
            session.id = name.into();
            session.model = name.into();
            session.title = "Same title".into();
            session.last = last;
            session.active = active;
            index.entries.insert(
                name.into(),
                Entry {
                    agent,
                    session: Arc::new(session),
                    stamp: Stamp {
                        len: 1,
                        modified: last,
                        created: 0,
                    },
                },
            );
        };
        let order = |index: &mut Index| {
            index
                .snapshot(&roots)
                .rows
                .into_iter()
                .map(|r| r.model)
                .collect::<Vec<_>>()
        };
        add(&mut index, "a", Agent::Codex, now - 20, true);
        add(&mut index, "b", Agent::Claude, now - 25, true);
        add(&mut index, "c", Agent::Codex, now - 30, true);
        add(&mut index, "d", Agent::Codex, now - 35, true);
        assert_eq!(order(&mut index), ["a", "b", "c", "d"]);
        add(&mut index, "d", Agent::Codex, now - 5, true);
        add(&mut index, "b", Agent::Claude, now - 4, true);
        add(&mut index, "e", Agent::Codex, now - 3, true);
        assert_eq!(order(&mut index), ["a", "b", "c", "d", "e"]);
        add(&mut index, "b", Agent::Claude, now - 2, false);
        assert_eq!(order(&mut index), ["a", "c", "d", "e", "b"]);
        add(&mut index, "a", Agent::Codex, now - 1, false);
        assert_eq!(order(&mut index), ["c", "d", "e", "a", "b"]);
        add(&mut index, "b", Agent::Claude, now, true);
        let snap = index.snapshot(&roots);
        assert_eq!(
            snap.rows[3].activity,
            [chrono::DateTime::from_timestamp(now, 0)
                .unwrap()
                .with_timezone(&Local)
                .date_naive()]
        );
        assert!(snap.days.is_empty());
        assert_eq!(order(&mut index), ["c", "d", "e", "b", "a"]);
    }
}
