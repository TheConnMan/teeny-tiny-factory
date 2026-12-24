mod sync;
mod jobs;
mod comments;
mod conflicts;
mod results;
mod ci;
mod actions;
mod merges;

use crate::ports::{
    Cluster, Comment, CodeHost, TicketTracker, Gate, Issue, JobStatus, PrState, PublishOutcome, Task, TaskComment,
    Workspace,
};
use crate::store::{MergeQueueRow, RunRow, Store};
use crate::view::{
    Check, EngineError, Message, Next, OutputEvent, OutputLine, Settings, SettingsInput, StageEntry,
    Ticket, TimelineEntry,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{Mutex, broadcast, oneshot, watch};

pub const DEFAULT_TIME_LIMIT_SECS: i64 = 30 * 60;
const PORT_ERROR_DEADLINE_SECS: i64 = 15 * 60;
const PR_TITLE_MAX: usize = 200;
const PR_BODY_MAX: usize = 60_000;
const PENDING_FAILURE_COMMENTS: &str = "pending_failure_comments";
const PENDING_JOB_DELETES: &str = "pending_job_deletes";
const PENDING_PR_LOOKUPS: &str = "pending_pr_lookups";
const JOB_DELETE_TIMEOUT: Duration = Duration::from_millis(500);
const WORKSPACE_REMOVE_TIMEOUT: Duration = Duration::from_millis(500);
const HARD_JOB_LIMIT: u64 = 3;

fn is_workflow_trigger(trigger: &str) -> bool {
    trigger.starts_with("label:") || trigger.starts_with("answer:") || trigger.starts_with("retry:")
}

fn format_timeout(secs: u64) -> String {
    if secs % 3600 == 0 {
        format!("{}h", secs / 3600)
    } else if secs % 60 == 0 {
        format!("{}m", secs / 60)
    } else {
        format!("{}s", secs)
    }
}

fn is_message_followup(run: &RunRow) -> bool {
    run.followup && !run.trigger.starts_with("conflict:") && !is_ci_fix_trigger(&run.trigger)
}

static MESSAGE_ID_SEQ: AtomicU64 = AtomicU64::new(0);

fn is_message_trigger(trigger: &str) -> bool {
    trigger.starts_with("message:")
}

fn is_ci_fix_trigger(trigger: &str) -> bool {
    trigger.starts_with("ci_fix:")
}

fn safe_message_id(id: &str) -> String {
    let clean: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
        .take(80)
        .collect();
    if clean.is_empty() {
        format!("m{:016x}", {
            let mut h: u64 = 0xcbf29ce484222325;
            for b in id.as_bytes() {
                h ^= *b as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
            h
        })
    } else {
        clean
    }
}

fn run_allowed_models(run: &RunRow) -> Vec<String> {
    let mut out = Vec::new();
    for m in [&run.planner_model, &run.implementer_model] {
        let full = m.trim();
        if full.is_empty() {
            continue;
        }
        for v in [full.to_string(), full.rsplit('/').next().unwrap_or("").trim().to_string()] {
            if !v.is_empty() && !out.contains(&v) {
                out.push(v);
            }
        }
    }
    out
}

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn one_line(s: &str) -> String {
    let line = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let chars: Vec<char> = line.chars().collect();
    if chars.len() <= 300 {
        return line.to_string();
    }
    let prefix: Vec<char> = chars.into_iter().take(299).collect();
    let mut cut = None;
    for i in (0..prefix.len()).rev() {
        if matches!(prefix[i], '.' | '!' | '?') {
            let next = prefix.get(i + 1).copied();
            if next.is_none() || next.is_some_and(|c| c.is_whitespace()) {
                cut = Some(i + 1);
                break;
            }
        }
    }
    if cut.is_none() {
        for i in (0..prefix.len()).rev() {
            if prefix[i].is_whitespace() {
                cut = Some(i);
                break;
            }
        }
    }
    let end = cut.unwrap_or(prefix.len());
    let mut out: String = prefix[..end].iter().collect::<String>().trim_end().to_string();
    if out.is_empty() {
        out = prefix.iter().collect();
    }
    if matches!(out.chars().last(), Some('.' | '!' | '?')) {
        return out;
    }
    out.push('…');
    out
}

fn first_sentence(s: &str) -> String {
    let line = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let chars: Vec<char> = line.chars().collect();
    for i in 0..chars.len() {
        if matches!(chars[i], '.' | '!' | '?') {
            let next = chars.get(i + 1).copied();
            if next.is_none() || next.is_some_and(|c| c.is_whitespace()) {
                let sentence: String = chars[..=i].iter().collect();
                return one_line(&sentence);
            }
        }
    }
    one_line(line)
}

fn is_usage_limit_text(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    l.contains("usage_limit_reached")
        || l.contains("usage limit reached")
        || l.contains("usagelimit")
        || (l.contains("usage limit") && (l.contains("reset") || l.contains("reached")))
}

fn find_reset_substring(s: &str) -> Option<String> {
    let lower = s.to_ascii_lowercase();
    for marker in ["resets on ", "resets at ", "reset on ", "reset at "] {
        if let Some(i) = lower.find(marker) {
            let rest = &s[i + marker.len()..];
            let mut end = rest.len();
            for (j, ch) in rest.char_indices() {
                if matches!(ch, '\n' | '\r' | '"' | '}' | '<' | '>' | ',') {
                    end = j;
                    break;
                }
            }
            let t = rest[..end]
                .trim()
                .trim_end_matches(|c: char| matches!(c, '.' | ';' | ')' | ']'))
                .trim()
                .to_string();
            if !t.is_empty() {
                return Some(t);
            }
        }
    }
    None
}

fn parse_date_ymd(s: &str) -> Option<(i64, u32, u32)> {
    let b = s.as_bytes();
    for i in 0..b.len().saturating_sub(9) {
        if b[i].is_ascii_digit()
            && b[i + 1].is_ascii_digit()
            && b[i + 2].is_ascii_digit()
            && b[i + 3].is_ascii_digit()
            && b[i + 4] == b'-'
            && b[i + 5].is_ascii_digit()
            && b[i + 6].is_ascii_digit()
            && b[i + 7] == b'-'
            && b[i + 8].is_ascii_digit()
            && b[i + 9].is_ascii_digit()
        {
            let year: i64 = s[i..i + 4].parse().ok()?;
            let month: u32 = s[i + 5..i + 7].parse().ok()?;
            let day: u32 = s[i + 8..i + 10].parse().ok()?;
            if (1..=12).contains(&month) && (1..=31).contains(&day) {
                return Some((year, month, day));
            }
        }
    }
    None
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u32;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe as i64 - 719468
}

fn parse_hhmm(s: &str) -> Option<(i64, i64, usize)> {
    let b = s.as_bytes();
    for i in 0..b.len().saturating_sub(4) {
        if b[i].is_ascii_digit()
            && b[i + 1].is_ascii_digit()
            && b[i + 2] == b':'
            && b[i + 3].is_ascii_digit()
            && b[i + 4].is_ascii_digit()
        {
            let h: i64 = s[i..i + 2].parse().ok()?;
            let m: i64 = s[i + 3..i + 5].parse().ok()?;
            if h <= 23 && m <= 59 {
                return Some((h, m, i));
            }
        }
    }
    None
}

fn extract_reset(raw: &str) -> Option<(String, Option<i64>)> {
    let sub = find_reset_substring(raw)?;
    let (mut h, mut m, pos) = match parse_hhmm(&sub) {
        Some(v) => v,
        None => {
            let display: String = sub.chars().take(60).collect();
            return Some((display, None));
        }
    };
    let after = &sub[pos + 5..];
    let after_trim = after.trim_start_matches(':');
    let mut offset_min: i64 = 0;
    let after_low = after.to_ascii_lowercase();
    if !(after_low.contains('z') || after_low.contains("utc") || after_low.contains("gmt")) {
        let b = after_trim.as_bytes();
        for i in 0..b.len().saturating_sub(5) {
            if (b[i] == b'+' || b[i] == b'-')
                && b[i + 1].is_ascii_digit()
                && b[i + 2].is_ascii_digit()
                && b[i + 3] == b':'
                && b[i + 4].is_ascii_digit()
                && b[i + 5].is_ascii_digit()
            {
                let oh: i64 = after_trim[i + 1..i + 3].parse().ok()?;
                let om: i64 = after_trim[i + 4..i + 6].parse().ok()?;
                offset_min = (oh * 60 + om) * if b[i] == b'+' { 1 } else { -1 };
                break;
            }
        }
        if offset_min == 0 {
            // A timestamp with no zone is treated as UTC.
        }
    }
    let total = h * 60 + m - offset_min;
    h = total.div_euclid(60).rem_euclid(24);
    m = total.rem_euclid(60);
    let display = format!("{:02}:{:02} UTC", h, m);
    let epoch = parse_date_ymd(&sub).map(|(y, mo, d)| {
        let days = days_from_civil(y, mo, d);
        let mut ts = days * 86400 + h * 3600 + m * 60;
        if offset_min != 0 {
            ts = days * 86400 + ((total.div_euclid(60).rem_euclid(24)) * 3600 + m * 60);
        }
        ts
    });
    Some((display, epoch))
}

fn usage_limit_sentence(raw: &str) -> String {
    match extract_reset(raw) {
        Some((display, _)) if !display.is_empty() => {
            format!("The model's usage limit is reached. It resets at {display}.")
        }
        _ => "The model's usage limit is reached.".to_string(),
    }
}

fn usage_limit_reset_unix(raw: &str, now: i64) -> Option<i64> {
    let (_, epoch) = extract_reset(raw)?;
    if let Some(ts) = epoch {
        return Some(ts);
    }
    let sub = find_reset_substring(raw)?;
    let (h, m, _) = parse_hhmm(&sub)?;
    let day = now.div_euclid(86400);
    let mut ts = day * 86400 + h * 3600 + m * 60;
    if ts <= now {
        ts += 86400;
    }
    Some(ts)
}

fn is_conflict_state(mergeable: Option<bool>, merge_state: &str) -> bool {
    mergeable == Some(false) && (merge_state == "dirty" || merge_state == "conflict")
}

fn neutralize_person_text(s: &str) -> String {
    s.replace("<!--", "<!--\u{200b}").replace('@', "@\u{200b}")
}

fn strip_hidden_markers(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("<!-- tf:") {
        out.push_str(&rest[..i]);
        if let Some(j) = rest[i..].find("-->") {
            rest = &rest[i + j + 3..];
        } else {
            rest = "";
        }
    }
    out.push_str(rest);
    out.trim().to_string()
}

fn merge_note_from(mergeable: Option<bool>, merge_state: &str, base_branch: &str) -> String {
    match mergeable {
        Some(true) => String::new(),
        None => "GitHub is still checking whether this pull request can be merged.".into(),
        Some(false) => match merge_state {
            "dirty" | "conflict" => format!("Conflicts with {base_branch}."),
            "blocked" => "A required check or review is still needed.".into(),
            "behind" => "The branch is behind the default branch and must be updated.".into(),
            "unstable" => "A required check is failing.".into(),
            "draft" => "The pull request is still a draft.".into(),
            _ => "GitHub reports that this pull request cannot be merged yet.".into(),
        },
    }
}

fn is_allowed(settings: &Settings, login: &str) -> bool {
    let login = login.trim();
    !login.is_empty()
        && settings
            .people
            .iter()
            .any(|p| p.github.trim().eq_ignore_ascii_case(login))
}

fn backoff_secs(count: i64, base: i64) -> i64 {
    let exp = (count - 1).clamp(0, 6) as u32;
    (base.saturating_mul(1i64 << exp)).min(300)
}

fn cap_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect()
    }
}

fn is_permanent_port_error(err: &str) -> bool {
    let l = err.to_ascii_lowercase();
    if l.contains("rate limit")
        || l.contains("429")
        || l.contains("network")
        || l.contains("timeout")
        || l.contains("timed out")
        || l.contains("temporar")
        || l.contains("unavailable")
        || l.contains("try again")
        || l.contains("connection")
        || l.contains("500")
        || l.contains("502")
        || l.contains("503")
        || l.contains("504")
    {
        return false;
    }
    l.contains("workflow")
        || l.contains("bad file")
        || l.contains("rejected body")
        || l.contains("refused")
        || l.contains("refusal")
        || l.contains("permanent")
        || l.contains("not allowed")
        || l.contains("forbidden")
        || l.contains("invalid")
        || l.contains("too large")
        || l.contains("not permitted")
        || l.contains("422")
        || l.contains("400")
}

/// Turn a raw failure reason into one plain sentence without container paths or bare exit codes.
pub fn plain_reason(raw: &str) -> String {
    if is_usage_limit_text(raw) {
        return usage_limit_sentence(raw);
    }
    let line = raw.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if line.is_empty() {
        return "The run failed without a reason.".into();
    }
    if is_usage_limit_text(raw) || is_usage_limit_text(line) {
        return usage_limit_sentence(if is_usage_limit_text(raw) { raw } else { line });
    }
    let lower = line.to_ascii_lowercase();
    if lower.contains("oom") || lower.contains("out of memory") || lower.contains("137") {
        return "The job ran out of memory.".into();
    }
    // Drop parenthetical exit status notes.
    let mut cleaned = String::new();
    let mut depth = 0i32;
    let mut buf = String::new();
    for ch in line.chars() {
        if ch == '(' {
            depth += 1;
            buf.clear();
        } else if ch == ')' && depth > 0 {
            depth -= 1;
            let low = buf.to_ascii_lowercase();
            if !(low.contains("exit") || low.contains("status") || low.contains("code")) {
                cleaned.push('(');
                cleaned.push_str(&buf);
                cleaned.push(')');
            }
            buf.clear();
        } else if depth > 0 {
            buf.push(ch);
        } else {
            cleaned.push(ch);
        }
    }
    let mut out = String::new();
    let mut skip_num = false;
    let mut path_done = false;
    for token in cleaned.split_whitespace() {
        let bare = token.trim_matches(|c: char| ",;:()[]".contains(c));
        let low = bare.to_ascii_lowercase();
        if low == "exit" || low == "status" {
            skip_num = true;
            continue;
        }
        if skip_num && low == "code" {
            continue;
        }
        if skip_num && !bare.is_empty() && bare.chars().all(|c| c.is_ascii_digit()) {
            skip_num = false;
            continue;
        }
        if bare.starts_with('/') && bare.len() > 1 {
            if !path_done {
                out.push_str("the workspace ");
                path_done = true;
            }
            continue;
        }
        if bare.is_empty() || bare.chars().all(|c| ".,;:!?".contains(c)) {
            continue;
        }
        out.push_str(token.trim_matches(|c: char| ",;".contains(c)));
        out.push(' ');
    }
    let mut s = out.split_whitespace().collect::<Vec<_>>().join(" ");
    while s.ends_with(" with") || s.ends_with(" in") || s.ends_with(" at") || s.ends_with(" for") {
        if let Some(i) = s.rfind(' ') {
            s.truncate(i);
        } else {
            break;
        }
    }
    if s.is_empty() {
        s = "The job exited with an error.".into();
    }
    let lower = s.to_ascii_lowercase();
    let meaningful: Vec<&str> = lower
        .split_whitespace()
        .filter(|w| !matches!(*w, "the" | "job" | "container" | "exited" | "with" | "an" | "error" | "a"))
        .collect();
    if meaningful.is_empty() {
        s = "The job exited with an error.".into();
    }
    if let Some(idx) = s.find(". ") {
        s.truncate(idx + 1);
    }
    let mut chars = s.chars();
    if let Some(first) = chars.next() {
        if first.is_ascii_lowercase() {
            s = format!("{}{}", first.to_ascii_uppercase(), chars.as_str());
        }
    }
    if !s.ends_with('.') && !s.ends_with('!') && !s.ends_with('?') {
        s.push('.');
    }
    s
}

#[derive(Clone)]
pub struct Engine {
    store: Store,
    tracker: Arc<dyn TicketTracker>,
    forge: Arc<dyn CodeHost>,
    cluster: Arc<dyn Cluster>,
    gate: Arc<dyn Gate>,
    workspace: Arc<dyn Workspace>,
    tickets_tx: broadcast::Sender<Vec<Ticket>>,
    last_announced: Arc<StdMutex<HashMap<u64, Ticket>>>,
    output_tx: broadcast::Sender<OutputEvent>,
    lock: Arc<Mutex<()>>,
    cancels: Arc<StdMutex<HashMap<u64, watch::Sender<bool>>>>,
    inflight: Arc<StdMutex<HashSet<String>>>,
    pending_bg: Arc<StdMutex<Vec<oneshot::Receiver<()>>>>,
    mergeable_rechecks: Arc<StdMutex<HashSet<u64>>>,
    time_limit_secs: i64,
    retry_base_secs: i64,
    cleanup_delay_secs: i64,
    bg_wait_ms: u64,
    data_dir: PathBuf,
    gate_url: String,
    proxy_url: String,
    scripted: bool,
}

impl Engine {
    pub fn new(
        store: Store,
        tracker: Arc<dyn TicketTracker>,
        forge: Arc<dyn CodeHost>,
        cluster: Arc<dyn Cluster>,
        gate: Arc<dyn Gate>,
        workspace: Arc<dyn Workspace>,
    ) -> Self {
        let (tickets_tx, _) = broadcast::channel(256);
        let (output_tx, _) = broadcast::channel(1024);
        let engine = Self {
            store,
            tracker,
            forge,
            cluster,
            gate,
            workspace,
            tickets_tx,
            last_announced: Arc::new(StdMutex::new(HashMap::new())),
            output_tx,
            lock: Arc::new(Mutex::new(())),
            inflight: Arc::new(StdMutex::new(HashSet::new())),
            pending_bg: Arc::new(StdMutex::new(Vec::new())),
            mergeable_rechecks: Arc::new(StdMutex::new(HashSet::new())),
            cancels: Arc::new(StdMutex::new(HashMap::new())),
            time_limit_secs: DEFAULT_TIME_LIMIT_SECS,
            retry_base_secs: 5,
            cleanup_delay_secs: 0,
            bg_wait_ms: 100,
            data_dir: PathBuf::from("/data"),
            gate_url: String::new(),
            proxy_url: String::new(),
            scripted: false,
        };
        engine.migrate_merge_queue_legacy();
        engine.backfill_ended_run_steps();
        engine
    }

    pub fn with_time_limit(mut self, secs: i64) -> Self {
        self.time_limit_secs = secs;
        self
    }

    pub fn with_data_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.data_dir = dir.into();
        self
    }

    pub fn with_retry_base(mut self, secs: i64) -> Self {
        self.retry_base_secs = secs;
        self
    }

    pub fn with_cleanup_delay(mut self, secs: i64) -> Self {
        self.cleanup_delay_secs = secs;
        self
    }

    pub fn with_bg_wait(mut self, ms: u64) -> Self {
        self.bg_wait_ms = ms;
        self
    }

    fn claim(&self, key: &str) -> bool {
        self.inflight.lock().unwrap().insert(key.to_string())
    }

    fn release(&self, key: &str) {
        self.inflight.lock().unwrap().remove(key);
    }

    fn spawn_keyed<F, Fut>(&self, key: String, f: F)
    where
        F: FnOnce(Engine) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        if !self.claim(&key) {
            return;
        }
        let (tx, rx) = oneshot::channel();
        let engine = self.clone();
        tokio::spawn(async move {
            f(engine.clone()).await;
            engine.release(&key);
            let _ = tx.send(());
        });
        self.pending_bg.lock().unwrap().push(rx);
    }

    fn announce(&self, ticket: u64) {
        if let Some(t) = self.ticket(ticket) {
            let mut last = self.last_announced.lock().unwrap();
            if last.get(&ticket) == Some(&t) {
                return;
            }
            last.insert(ticket, t.clone());
            let _ = self.tickets_tx.send(vec![t]);
        }
    }

    async fn wait_background(&self) {
        let receivers: Vec<_> = self.pending_bg.lock().unwrap().drain(..).collect();
        if receivers.is_empty() {
            return;
        }
        let wait = Duration::from_millis(self.bg_wait_ms);
        let _ = tokio::time::timeout(wait, async {
            for rx in receivers {
                if rx.await.is_err() {
                    break;
                }
            }
        })
        .await;
    }

    pub fn with_agent_urls(mut self, gate_url: impl Into<String>, proxy_url: impl Into<String>, scripted: bool) -> Self {
        self.gate_url = gate_url.into();
        self.proxy_url = proxy_url.into();
        self.scripted = scripted;
        self
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn subscribe_tickets(&self) -> broadcast::Receiver<Vec<Ticket>> {
        self.tickets_tx.subscribe()
    }

    pub fn subscribe_output(&self) -> broadcast::Receiver<OutputEvent> {
        self.output_tx.subscribe()
    }

    fn cancel_tx(&self, run: u64) -> watch::Sender<bool> {
        let mut map = self.cancels.lock().unwrap();
        map.entry(run).or_insert_with(|| watch::channel(false).0).clone()
    }

    fn cancel_run(&self, run: u64) {
        let _ = self.cancel_tx(run).send(true);
    }

    fn is_cancelled(&self, run: u64) -> bool {
        *self.cancel_tx(run).borrow()
    }

    async fn cancellable<T>(&self, run: u64, fut: impl std::future::Future<Output = T>) -> Option<T> {
        let mut rx = self.cancel_tx(run).subscribe();
        if *rx.borrow() {
            return None;
        }
        tokio::select! {
            biased;
            _ = rx.changed() => None,
            out = fut => Some(out),
        }
    }

    fn pending_job_deletes(&self) -> Vec<u64> {
        serde_json::from_str(&self.store.get_meta(PENDING_JOB_DELETES)).unwrap_or_default()
    }

    fn add_pending_job_delete(&self, run: u64) {
        let mut ids = self.pending_job_deletes();
        if !ids.contains(&run) {
            ids.push(run);
            let _ = self.store.set_meta(PENDING_JOB_DELETES, &serde_json::to_string(&ids).unwrap_or_default());
        }
    }

    fn remove_pending_job_delete(&self, run: u64) {
        let mut ids = self.pending_job_deletes();
        if ids.contains(&run) {
            ids.retain(|id| *id != run);
            let _ = self.store.set_meta(PENDING_JOB_DELETES, &serde_json::to_string(&ids).unwrap_or_default());
        }
    }

    async fn delete_job(&self, run: u64, timeout: Option<Duration>) {
        let d = timeout.unwrap_or(JOB_DELETE_TIMEOUT);
        let res = match tokio::time::timeout(d, self.cluster.delete_job(run)).await {
            Ok(r) => r,
            Err(_) => Err("The job delete timed out.".to_string()),
        };
        match res {
            Ok(()) => self.remove_pending_job_delete(run),
            Err(_) => self.add_pending_job_delete(run),
        }
    }

    async fn retry_pending_job_deletes(&self) {
        for run in self.pending_job_deletes() {
            self.delete_job(run, Some(JOB_DELETE_TIMEOUT)).await;
        }
    }

    fn pending_pr_lookups(&self) -> Vec<(u64, i64)> {
        serde_json::from_str(&self.store.get_meta(PENDING_PR_LOOKUPS)).unwrap_or_default()
    }

    fn add_pending_pr_lookup(&self, run: u64, now: i64) {
        let mut ids = self.pending_pr_lookups();
        if !ids.iter().any(|(id, _)| *id == run) {
            ids.push((run, now + 900));
            let _ = self.store.set_meta(PENDING_PR_LOOKUPS, &serde_json::to_string(&ids).unwrap_or_default());
        }
    }

    fn remove_pending_pr_lookup(&self, run: u64) {
        let mut ids = self.pending_pr_lookups();
        if ids.iter().any(|(id, _)| *id == run) {
            ids.retain(|(id, _)| *id != run);
            let _ = self.store.set_meta(PENDING_PR_LOOKUPS, &serde_json::to_string(&ids).unwrap_or_default());
        }
    }

    fn retry_pending_pr_lookups(&self, now: i64) {
        let all = self.pending_pr_lookups();
        let mut keep = Vec::new();
        for (id, expires) in &all {
            if now > *expires {
                continue;
            }
            let Ok(Some(run)) = self.store.run(*id) else {
                continue;
            };
            if run.state != "stopped" || run.branch.is_empty() {
                continue;
            }
            keep.push((*id, *expires));
            let branch = run.branch.clone();
            let ticket = run.ticket;
            let run_id = *id;
            self.spawn_keyed(format!("prlookup:{run_id}"), move |e| async move {
                match e.forge.find_pr(&branch).await {
                    Ok(Some(pr)) if matches!(pr.state, PrState::Open | PrState::Merged) => {
                        if let Ok(Some(mut run)) = e.store.run(run_id) {
                            if run.state == "stopped" {
                                run.pr_number = pr.number;
                                run.pr_url = pr.url.clone();
                                run.state = if pr.state == PrState::Merged { "merged".into() } else { "pr_open".into() };
                                run.updated_at = now;
                                if run.ended_at == 0 {
                                    run.ended_at = now;
                                }
                                let _ = e.store.save_run(&run);
                                let text = if pr.state == PrState::Merged {
                                    format!("Stop came too late: pull request #{} was merged.", pr.number)
                                } else {
                                    format!("Stop came too late: pull request #{} opened.", pr.number)
                                };
                                let _ = e.store.add_timeline(ticket, run_id, now, &text);
                                let _ = e.store.touch_ticket(ticket, now);
                                e.remove_pending_pr_lookup(run_id);
                                let _ = e.gate.revoke(run_id).await;
                                e.announce(ticket);
                            } else {
                                e.remove_pending_pr_lookup(run_id);
                            }
                        }
                    }
                    Ok(Some(pr)) if pr.state == PrState::Closed => {
                        e.remove_pending_pr_lookup(run_id);
                    }
                    _ => {}
                }
            });
        }
        if keep.len() != all.len() {
            let _ = self.store.set_meta(PENDING_PR_LOOKUPS, &serde_json::to_string(&keep).unwrap_or_default());
        }
    }

    pub fn settings(&self) -> Settings {
        let mut s = self.store.get_settings();
        let meta = self.store.get_meta("base_branch");
        if !meta.trim().is_empty() {
            s.base_branch = meta.trim().to_string();
        } else if s.base_branch.trim().is_empty() {
            s.base_branch = "main".into();
        }
        s
    }

    fn cached_base_branch(&self) -> String {
        let meta = self.store.get_meta("base_branch");
        if !meta.trim().is_empty() {
            return meta.trim().to_string();
        }
        let s = self.store.get_settings();
        if !s.base_branch.trim().is_empty() {
            return s.base_branch.trim().to_string();
        }
        "main".into()
    }

    pub async fn workflow_text(&self) -> String {
        self.forge.workflow_text().await.unwrap_or_default()
    }

    pub async fn refresh_base_branch(&self) -> String {
        if let Ok(name) = self.forge.default_branch().await {
            let name = name.trim();
            if !name.is_empty() {
                let _ = self.store.set_meta("base_branch", name);
                return name.to_string();
            }
        }
        self.cached_base_branch()
    }

    pub fn paused(&self) -> bool {
        self.store.paused()
    }

    pub fn tickets(&self) -> Vec<Ticket> {
        let rows = match self.store.all_tickets() {
            Ok(r) => r,
            Err(_) => return Vec::new(),
        };
        rows.into_iter()
            .filter_map(|t| self.build_ticket(t).ok().flatten())
            .collect()
    }

    pub fn ticket(&self, number: u64) -> Option<Ticket> {
        let row = self.store.ticket(number).ok().flatten()?;
        self.build_ticket(row).ok().flatten()
    }

    pub fn output(&self, ticket: u64, after: u64) -> Vec<OutputLine> {
        self.store.outputs_for_ticket(ticket, after).unwrap_or_default()
    }

    fn emit_diff(&self, before: Vec<Ticket>) {
        let after = self.tickets();
        let old: BTreeMap<u64, Ticket> = before.into_iter().map(|t| (t.number, t)).collect();
        let mut last = self.last_announced.lock().unwrap();
        let changed: Vec<Ticket> = after
            .into_iter()
            .filter(|t| old.get(&t.number) != Some(t) && last.get(&t.number) != Some(t))
            .collect();
        for t in &changed {
            last.insert(t.number, t.clone());
        }
        drop(last);
        if !changed.is_empty() {
            let _ = self.tickets_tx.send(changed);
        }
    }

    fn build_ticket(&self, t: crate::store::TicketRow) -> Result<Option<Ticket>, crate::store::StoreError> {
        let base_branch = self.cached_base_branch();
        let runs = self.store.runs_for_ticket(t.number)?;
        let Some(latest) = runs.last() else {
            return Ok(None);
        };
        let internal_status = latest.state.clone();
        let active = matches!(internal_status.as_str(), "queued" | "running" | "publishing");
        let is_conflict_run = latest.trigger.starts_with("conflict:");
        let updating = active && is_conflict_run;
        let waiting_ci = latest.state == "pr_open" && latest.ci_waiting;
        let queue_row = self.store.merge_queue_for(t.number).ok().flatten();
        let queue_position = if queue_row.is_some() {
            self.store.merge_queue_position(t.number).unwrap_or(1)
        } else {
            0
        };
        let mut status = if internal_status == "publishing" {
            "running".to_string()
        } else if waiting_ci {
            "waiting_ci".to_string()
        } else {
            internal_status.clone()
        };
        let mut group = if active {
            "working"
        } else if t.dismissed || matches!(internal_status.as_str(), "merged" | "stopped" | "closed") {
            "done"
        } else if waiting_ci {
            "ci"
        } else {
            "needs"
        };
        if queue_row.is_some() {
            status = "merging".into();
            group = "merging";
        }
        let timeline: Vec<TimelineEntry> = self.store.timeline_for_ticket(t.number)?;
        let ordinals: HashMap<u64, u64> = runs
            .iter()
            .enumerate()
            .map(|(i, r)| (r.id, (i + 1) as u64))
            .collect();
        let mut messages = vec![Message {
            at: t.created_at,
            who: "ticket".into(),
            name: t.author.clone(),
            text: strip_hidden_markers(&t.body),
            run: 0,
            status: "sent".into(),
        }];
        for m in self.store.stored_messages(t.number)? {
            messages.push(Message {
                at: m.at,
                who: m.who,
                name: m.name,
                text: strip_hidden_markers(&m.text),
                run: ordinals.get(&m.run).copied().unwrap_or(m.run),
                status: m.status,
            });
        }
        let stages: Vec<StageEntry> = self.store.stages_for_run(latest.id)?;
        let steps: Vec<crate::view::StepEntry> = runs
            .iter()
            .rev()
            .find(|r| !r.steps.is_empty())
            .map(|r| {
                r.steps
                    .iter()
                    .map(|st| crate::view::StepEntry {
                        key: st.key.clone(),
                        name: st.name.clone(),
                        state: st.state.clone(),
                        started_at: st.started_at,
                        ended_at: st.ended_at,
                        summary: st.summary.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let ci_expected = match self.store.get_meta(&format!("ci_expected:{}", t.number)).as_str() {
            "1" => true,
            "0" => false,
            _ => latest.ci_has_workflows,
        };
        let mut models = Vec::new();
        for r in &runs {
            for m in [&r.planner_model, &r.implementer_model] {
                if !m.is_empty() && !models.contains(m) {
                    models.push(m.clone());
                }
            }
        }
        let costs: Vec<f64> = runs.iter().filter_map(|r| r.cost_usd).collect();
        let cost_usd = if costs.is_empty() {
            None
        } else {
            Some(costs.iter().sum())
        };
        let failure = if latest.state == "failed" {
            plain_reason(&latest.failure)
        } else {
            latest.failure.clone()
        };
        let pr_number = latest.pr_number;
        let ci = if pr_number == 0 {
            "none".to_string()
        } else if t.ci_requested && !t.ci_allowed {
            "requested".to_string()
        } else if latest.ci_state == "unknown" {
            "unknown".to_string()
        } else if !latest.ci_has_workflows {
            "no_ci".to_string()
        } else if matches!(latest.ci_state.as_str(), "running" | "passed" | "failed") {
            latest.ci_state.clone()
        } else if latest.ci_waiting || latest.ci_state == "requested" {
            "requested".to_string()
        } else if t.ci_requested || t.ci_allowed {
            "running".to_string()
        } else {
            "not_run".to_string()
        };
        let ci_url = if pr_number == 0 || ci == "no_ci" {
            String::new()
        } else {
            latest.ci_url.clone()
        };
        let hold_note = self.store.get_meta(&format!("ci_hold_note:{}", t.number));
        let ci_note = if pr_number == 0 || ci == "no_ci" {
            String::new()
        } else if !hold_note.trim().is_empty() {
            hold_note.trim().to_string()
        } else {
            latest.ci_note.clone()
        };
        let auto_ci = self.store.get_settings().auto_ci;
        let ci_touched = self
            .store
            .get_meta(&format!("ci_config_touched:{}", t.number))
            == "1";
        let ci_not_run = !matches!(
            latest.ci_state.as_str(),
            "running" | "passed" | "failed"
        ) && !t.ci_requested
            && !t.ci_allowed;
        let ci_needs_ok = pr_number != 0
            && latest.ci_has_workflows
            && ci_not_run
            && (ci_touched || !auto_ci);
        let can_run_ci = ci_needs_ok;
        let conflict = matches!(latest.state.as_str(), "pr_open" | "running" | "queued" | "publishing")
            && is_conflict_state(latest.mergeable, &latest.merge_state);
        let can_merge = queue_row.is_none()
            && latest.state == "pr_open"
            && !updating
            && pr_number != 0
            && !latest.head_sha.is_empty()
            && (latest.mergeable == Some(true) || conflict);
        let can_fix_conflict =
            conflict && !updating && !latest.head_sha.is_empty() && pr_number != 0;
        let default_head_meta = self.store.get_meta("default_head");
        let behind = latest.state == "pr_open"
            && pr_number != 0
            && !latest.head_sha.is_empty()
            && !default_head_meta.is_empty()
            && latest.merged_default_sha != default_head_meta
            && latest.base_sha != default_head_meta;
        let head_by = if latest.head_by == "other"
            || self.store.get_meta(&format!("head_by_other:{}", t.number)) == "1"
        {
            "other".to_string()
        } else if latest.head_by.is_empty() {
            "factory".to_string()
        } else {
            latest.head_by.clone()
        };
        let update_error = self.store.get_meta(&format!("update_error:{}", t.number));
        let merge_note = if latest.state == "pr_open" {
            if conflict && latest.merge_note.is_empty() {
                format!("Conflicts with {base_branch}.")
            } else if !conflict && !update_error.trim().is_empty() {
                update_error.trim().to_string()
            } else {
                latest.merge_note.clone()
            }
        } else {
            String::new()
        };
        let no_pr_reason = latest.result_reason.trim().to_string();
        let no_pr_summary = if latest.state == "no_pr" {
            if !no_pr_reason.is_empty() {
                first_sentence(&no_pr_reason)
            } else if !latest.summary.trim().is_empty() {
                first_sentence(&latest.summary)
            } else {
                "No pull request was opened.".to_string()
            }
        } else {
            latest.summary.clone()
        };
        let mut next = if active {
            if internal_status == "queued" {
                Next {
                    text: "Waiting for a worker.".into(),
                    action: "none".into(),
                    url: String::new(),
                }
            } else {
                Next {
                    text: "Working on it.".into(),
                    action: "none".into(),
                    url: String::new(),
                }
            }
        } else if t.dismissed {
            Next {
                text: String::new(),
                action: "none".into(),
                url: String::new(),
            }
        } else {
            match latest.state.as_str() {
                "question" => Next {
                    text: "Answer the question on the ticket.".into(),
                    action: "answer".into(),
                    url: t.url.clone(),
                },
                "failed" => Next {
                    text: "Retry the run, or clear it if it should not run again.".into(),
                    action: "retry".into(),
                    url: t.url.clone(),
                },
                "no_pr" => Next {
                    text: "Nothing to do. Clear it, or retry if you disagree.".into(),
                    action: "clear".into(),
                    url: String::new(),
                },
                "pr_open" => Next {
                    text: "Review the pull request.".into(),
                    action: "review".into(),
                    url: latest.pr_url.clone(),
                },
                "closed" => Next {
                    text: "Reopen the pull request or leave it closed.".into(),
                    action: "none".into(),
                    url: latest.pr_url.clone(),
                },
                _ => Next {
                    text: String::new(),
                    action: "none".into(),
                    url: String::new(),
                },
            }
        };
        if waiting_ci {
            next.text = "Waiting for CI.".into();
            next.action = "none".into();
            next.url = String::new();
        }
        if latest.state == "pr_open" && !t.ci_allowed && !t.last_error.is_empty() {
            if t.ci_requested {
                next.text = "Fix the CI push problem; CI will retry.".into();
            } else {
                next.text = "Fix the CI push problem, then ask for CI again.".into();
            }
        }
        if active && t.error_count >= 3 && !t.last_error.is_empty() {
            next.text = format!("Retrying after an error: {}", one_line(&t.last_error));
        }
        if updating {
            next.text = format!("Updating with {base_branch}.");
            next.action = "none".into();
            next.url = String::new();
        }
        if let Some(qr) = &queue_row {
            next.text = match qr.step.as_str() {
                "waiting_ci" => "Waiting for CI.".into(),
                _ => "Merging the pull request.".into(),
            };
            next.action = "none".into();
            next.url = String::new();
        }
        let can_stop = active || waiting_ci;
        let can_retry = !active
            && !t.dismissed
            && matches!(latest.state.as_str(), "failed" | "stopped" | "no_pr");
        let can_dismiss = group == "needs" && !t.dismissed;
        let can_answer = matches!(latest.state.as_str(), "question" | "no_pr" | "failed" | "stopped");
        let can_message = !matches!(latest.state.as_str(), "merged" | "stopped" | "closed") && !can_answer;
        let queue_merge_sent = queue_row.as_ref().is_some_and(|q| q.merge_sent);
        let open_factory_pr = pr_number != 0
            && !latest.branch.is_empty()
            && self.factory_branch_ok(t.number, &latest.branch);
        let can_close = !queue_merge_sent
            && open_factory_pr
            && (latest.state == "pr_open"
                || (active && latest.pr_number != 0));
        let can_reopen = latest.state == "closed" && pr_number != 0;
        let evidence = if latest.state == "no_pr" {
            let reason = latest.result_reason.trim();
            let ev = latest.evidence.trim();
            if reason.is_empty() {
                latest.evidence.clone()
            } else if ev.is_empty() {
                latest.result_reason.clone()
            } else {
                format!("{reason}\n\n{ev}")
            }
        } else {
            latest.evidence.clone()
        };
        let supplied = if latest.check_command.is_empty() {
            None
        } else {
            Some((latest.check_command.clone(), latest.check_passed))
        };
        let (check_command, check_passed, tested, untested) =
            crate::store::normalize_checks(&latest.tested, &latest.untested, supplied);
        let check_pending = false;
        let check_head_sha = latest.head_sha.clone();
        Ok(Some(Ticket {
            number: t.number,
            title: t.title,
            started_by: t.started_by,
            group: group.to_string(),
            status,
            run: runs.len() as u64,
            updated_at: latest.updated_at.max(t.updated_at),
            started_at: latest.started_at,
            created_at: latest.created_at,
            ended_at: latest.ended_at,
            cost_usd,
            ticket_url: t.url,
            pr_url: latest.pr_url.clone(),
            thread_url: String::new(),
            pr_number,
            can_merge,
            conflict,
            can_fix_conflict,
            updating,
            head_by,
            head_sha: latest.head_sha.clone(),
            merge_note,
            merged_by: latest.merged_by.clone(),
            unfinished: latest.unfinished,
            summary: no_pr_summary,
            question: latest.question.clone(),
            recommendation: latest.recommendation.clone(),
            evidence: evidence.clone(),
            failure,
            plan: latest.plan.clone(),
            tested,
            untested,
            decisions: latest.decisions.clone(),
            models,
            check: Check {
                command: check_command,
                passed: check_passed,
                pending: check_pending,
                head_sha: check_head_sha,
            },
            timeline,
            stages,
            steps,
            ci_expected,
            can_stop,
            can_retry,
            can_dismiss,
            can_answer,
            can_message,
            can_close,
            can_reopen,
            ci_attempt: latest.ci_attempt,
            ci_started_at: latest.ci_started_at,
            behind,
            queue_position,
            queue_step: queue_row
                .as_ref()
                .map(|q| q.step.clone())
                .unwrap_or_default(),
            queued_at: queue_row.as_ref().map(|q| q.queued_at).unwrap_or(0),
            ci_needs_ok,
            additions: latest.additions,
            deletions: latest.deletions,
            ci,
            ci_url,
            ci_note,
            can_run_ci,
            next,
            messages,
        }))
    }
}

#[cfg(test)]
mod tests;
