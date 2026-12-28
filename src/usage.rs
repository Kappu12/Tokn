use chrono::{DateTime, Local, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    io::{self, BufRead},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Agent {
    Codex,
    Claude,
    Omp,
    Copilot,
}
impl Agent {
    pub fn name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude",
            Self::Omp => "OMP",
            Self::Copilot => "Copilot",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Limit {
    pub used: f64,
    pub minutes: Option<u32>,
    pub reset: Option<i64>,
    pub observed: i64,
}
impl Limit {
    pub fn remaining_at(&self, now: i64) -> Option<f64> {
        (self.observed <= now
            && self.reset.is_none_or(|t| t > now)
            && (0.0..=100.0).contains(&self.used))
        .then_some(100. - self.used)
    }
    pub fn stale(&self, now: i64) -> bool {
        self.observed > now
            || now.saturating_sub(self.observed) > 900
            || self.reset.is_some_and(|t| t <= now)
    }
    /// Concurrent responses can disagree by a few seconds about the same reset.
    pub fn same_window(&self, other: &Self) -> bool {
        self.minutes == other.minutes
            && match (self.reset, other.reset) {
                (Some(a), Some(b)) => a.abs_diff(b) <= 3,
                (None, None) => true,
                _ => false,
            }
    }
    /// A concurrent Codex stream can echo a lower value for a few seconds,
    /// or report a new, empty window while the current one is still active.
    /// Keep the previous observation time, so conflicts never refresh a reading.
    pub(crate) fn conflicts_with(&self, next: &Self) -> bool {
        self.minutes == next.minutes
            && self.used > next.used
            && !self.stale(next.observed)
            && (next.used == 0. || (self.same_window(next) && next.observed - self.observed <= 30))
    }
    /// Keep transitions and occasional unchanged readings for the forecast.
    /// Status hooks may be invoked many times per minute.
    pub(crate) fn record(&self, history: &mut Vec<Limit>) {
        if history
            .iter()
            .rev()
            .take(3)
            .find(|s| s.minutes == self.minutes)
            .is_none_or(|s| {
                s.used != self.used
                    || !s.same_window(self)
                    || self.observed.saturating_sub(s.observed) >= 900
            })
        {
            history.push(self.clone());
        }
    }
    pub fn label(&self) -> String {
        match self.minutes {
            Some(10080) => "Weekly".into(),
            Some(1440) => "Daily".into(),
            Some(m) if m % 60 == 0 => format!("{} hours", m / 60),
            Some(m) => format!("{m} min"),
            None => "Usage".into(),
        }
    }
}

pub fn limits(value: &Value, at: i64) -> Vec<Limit> {
    [
        ("primary", None),
        ("secondary", None),
        ("five_hour", Some(300)),
        ("seven_day", Some(10080)),
    ]
    .into_iter()
    .filter_map(|(key, default)| {
        let w = &value[key];
        let used = w["used_percent"]
            .as_f64()
            .or_else(|| w["used_percentage"].as_f64())?;
        if !(0.0..=100.0).contains(&used) {
            return None;
        }
        let minutes = match &w["window_minutes"] {
            Value::Null => default,
            v => Some(u32::try_from(v.as_u64()?).ok()?),
        };
        if minutes == Some(0) {
            return None;
        }
        let reset = match &w["resets_at"] {
            Value::Null => None,
            v => Some(v.as_i64()?),
        };
        if reset.is_some_and(|t| t <= at || DateTime::from_timestamp(t, 0).is_none()) {
            return None;
        }
        Some(Limit {
            used,
            minutes,
            reset,
            observed: at,
        })
    })
    .collect()
}
pub type Days = BTreeMap<NaiveDate, BTreeMap<String, u64>>;

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub model: String,
    pub last: i64,
    pub active: bool,
    pub total: u64,
    pub days: Days,
    pub costs: BTreeMap<NaiveDate, crate::pricing::Cost>,
    pub samples: Vec<Limit>,
    pub limits: Vec<Limit>,
    pub limit_at: i64,
    #[serde(default)]
    pub(crate) limit_nanos: Option<u32>,
    pub offset: u64,
    pub skipped: u64,
    modern: bool,
    checkpoint: u64,
    seen: HashSet<String>,
}

fn timestamp(s: &str) -> Option<DateTime<Local>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| t.with_timezone(&Local))
}
fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn num(v: &Value, k: &str) -> u64 {
    v[k].as_u64().unwrap_or_default()
}
fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(96).collect()
}
fn tokens(u: &Value) -> u64 {
    u["total_tokens"]
        .as_u64()
        .unwrap_or_else(|| num(u, "input_tokens").saturating_add(num(u, "output_tokens")))
}

impl Session {
    fn add(&mut self, when: DateTime<Local>, count: u64, usage: &Value, claude: bool) {
        if count == 0 {
            return;
        }
        self.total = self.total.saturating_add(count);
        let model = if self.model.is_empty() {
            "Unknown"
        } else {
            &self.model
        };
        let slot = self
            .days
            .entry(when.date_naive())
            .or_default()
            .entry(model.to_owned())
            .or_default();
        *slot = slot.saturating_add(count);
        let rate = crate::pricing::estimate(model, usage, claude, count);
        let cost = self.costs.entry(when.date_naive()).or_default();
        cost.usd += rate.usd;
        cost.covered = cost.covered.saturating_add(rate.covered);
    }
    fn model(&mut self, s: &str) {
        if !s.is_empty() && s != "<synthetic>" && self.model != s {
            self.model = clean(s)
        }
    }
    fn codex_limits(&mut self, r: &Value, when: DateTime<Local>) {
        let at = when.timestamp();
        let nanos = when.timestamp_subsec_nanos();
        let now = chrono::Utc::now().timestamp();
        if !r.is_object()
            || !(r["limit_id"].is_null() || matches!(r["limit_id"].as_str(), Some("" | "codex")))
            || at > now
            || (self.limit_at <= now && (at, Some(nanos)) < (self.limit_at, self.limit_nanos))
        {
            return;
        }
        let mut next = limits(r, at);
        next.retain(|w| w.used != 0. || w.minutes.is_some() || w.reset.is_some());
        if next.is_empty() {
            return;
        }
        for w in &mut next {
            if let Some(prev) = self.limits.iter().find(|prev| prev.conflicts_with(w)) {
                *w = prev.clone();
                continue;
            }
            if at >= now - 16 * 86400 {
                w.record(&mut self.samples);
            }
        }
        self.limit_at = at;
        self.limit_nanos = Some(nanos);
        self.limits = next;
    }
    fn codex(&mut self, v: &Value, when: DateTime<Local>) {
        let p = &v["payload"];
        let at = when.timestamp();
        match text(v, "type") {
            "session_meta" => {
                // Forks may replay their parent's session_meta after their own.
                // Keep the outer identity to attribute subsequent responses.
                if !self.id.is_empty() {
                    return;
                }
                let id = text(p, "id");
                if !id.is_empty() {
                    self.id = clean(id)
                }
                if let Some(name) = text(p, "cwd").rsplit(['\\', '/']).next() {
                    self.title = clean(name)
                }
                self.model(text(p, "model"));
            }
            "turn_context" => self.model(text(p, "model")),
            "token_usage_record" => {
                let source = text(p, "thread_id");
                if !source.is_empty() && !self.id.is_empty() && self.id != source {
                    self.modern = true;
                    return;
                }
                let u = &p["usage"];
                if !u.is_object() {
                    return;
                }
                let id = text(p, "response_id");
                if !id.is_empty() && !self.seen.insert(id.to_owned()) {
                    return;
                }
                self.modern = true;
                self.model(text(p, "model"));
                self.add(when, tokens(u), u, false);
                self.last = self.last.max(at);
                self.checkpoint = tokens(&p["thread_token_usage"]);
            }
            "event_msg" => match text(p, "type") {
                "task_started" | "turn_started" => {
                    self.active = true;
                    self.last = at
                }
                "task_complete" | "turn_complete" | "turn_aborted" | "task_aborted" => {
                    self.active = false;
                    self.last = at
                }
                "token_count" => {
                    self.codex_limits(&p["rate_limits"], when);
                    // Recent Codex writes both a per-response record and a counter notification.
                    if self.modern {
                        return;
                    }
                    let info = &p["info"];
                    let cumulative = tokens(&info["total_token_usage"]);
                    let last = tokens(&info["last_token_usage"]);
                    if cumulative > 0 && cumulative == self.checkpoint {
                        return;
                    }
                    let amount = if last != 0 {
                        last
                    } else {
                        cumulative.saturating_sub(self.checkpoint)
                    };
                    // A quota-only event carries no counter. It must not
                    // reset the deduplication checkpoint for the next echo.
                    if cumulative > 0 {
                        self.checkpoint = cumulative;
                    }
                    if amount > 0 {
                        self.last = self.last.max(at);
                        self.add(when, amount, &info["last_token_usage"], false)
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
    fn claude(&mut self, v: &Value, when: DateTime<Local>) {
        let at = when.timestamp();
        let kind = text(v, "type");
        let msg = &v["message"];
        if !matches!(kind, "user" | "assistant" | "progress" | "system") {
            return;
        }
        if self.id.is_empty() {
            self.id = clean(text(v, "sessionId"));
            if self.title.is_empty()
                && let Some(name) = text(v, "cwd").rsplit(['\\', '/']).next()
            {
                self.title = clean(name)
            }
        }
        let agent = text(v, "agentId");
        if !agent.is_empty() {
            self.id = format!("{}:{}", text(v, "sessionId"), agent)
        }
        let uuid = text(v, "uuid");
        if !uuid.is_empty() && !self.seen.insert(format!("line:{uuid}")) {
            return;
        }
        if at >= self.last {
            self.last = at;
            match kind {
                "user" | "progress" => self.active = true,
                "assistant" => {
                    self.active = !matches!(
                        text(msg, "stop_reason"),
                        "end_turn" | "stop_sequence" | "max_tokens" | "refusal"
                    ) && !v["isApiErrorMessage"].as_bool().unwrap_or(false)
                }
                "system" if matches!(text(v, "subtype"), "turn_duration" | "stop_hook_summary") => {
                    self.active = false
                }
                _ => {}
            }
        }
        if kind != "assistant" {
            return;
        }
        self.model(text(msg, "model"));
        let u = &msg["usage"];
        let count = [
            "input_tokens",
            "output_tokens",
            "cache_read_input_tokens",
            "cache_creation_input_tokens",
        ]
        .iter()
        .fold(0u64, |sum, k| sum.saturating_add(num(u, k)));
        if count == 0 {
            return;
        }
        let mut id = text(msg, "id");
        if id.is_empty() {
            id = text(v, "requestId")
        }
        if !id.is_empty() && !self.seen.insert(format!("msg:{id}")) {
            return;
        }
        self.add(when, count, u, true);
    }

    fn line(&mut self, agent: Agent, line: &[u8]) {
        // Skip large tool outputs and message bodies before allocating a JSON tree.
        if agent == Agent::Codex {
            let prefix = &line[..line.len().min(300)];
            let has = |k: &[u8]| memchr::memmem::find(prefix, k).is_some();
            if !has(b"token_usage_record")
                && !has(b"token_count")
                && !has(b"turn_context")
                && !has(b"session_meta")
                && !has(b"task_started")
                && !has(b"task_complete")
                && !has(b"turn_aborted")
                && !has(b"turn_started")
                && !has(b"turn_complete")
                && !has(b"task_aborted")
            {
                return;
            }
        }
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            self.skipped += 1;
            return;
        };
        if agent == Agent::Claude && matches!(text(&v, "type"), "custom-title" | "ai-title") {
            let t = if v["customTitle"].is_string() {
                text(&v, "customTitle")
            } else {
                text(&v, "aiTitle")
            };
            if !t.is_empty() {
                self.title = clean(t)
            }
            return;
        }
        let Some(when) = timestamp(text(&v, "timestamp")) else {
            return;
        };
        match agent {
            Agent::Codex => self.codex(&v, when),
            Agent::Claude => self.claude(&v, when),
            Agent::Omp | Agent::Copilot => {} // Imported summaries only
        }
    }

    /// Keep a cursor at the last complete newline. A concurrent partial write is retried.
    pub fn read(&mut self, agent: Agent, mut input: impl BufRead, closed: bool) -> io::Result<()> {
        const MAX: usize = 4 * 1024 * 1024;
        let mut pending = Vec::new();
        let mut bytes = 0u64;
        loop {
            let buf = input.fill_buf()?;
            if buf.is_empty() {
                if closed && bytes > 0 && bytes <= MAX as u64 {
                    self.line(agent, &pending);
                    self.offset += bytes
                }
                break;
            }
            let end = memchr::memchr(b'\n', buf);
            let n = end.map_or(buf.len(), |i| i + 1);
            bytes += n as u64;
            if bytes <= MAX as u64 {
                if end.is_some() && pending.is_empty() {
                    self.line(agent, &buf[..n]);
                } else {
                    pending.extend_from_slice(&buf[..n]);
                    if end.is_some() {
                        self.line(agent, &pending)
                    }
                }
            }
            input.consume(n);
            if end.is_some() {
                if bytes > MAX as u64 {
                    self.skipped += 1
                }
                self.offset += bytes;
                bytes = 0;
                pending.clear();
            }
        }
        if closed {
            self.seen.clear();
            self.seen.shrink_to_fit()
        }
        Ok(())
    }
}
