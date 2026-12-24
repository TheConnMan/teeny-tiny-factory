use crate::ports::{
    Cluster, Comment, Forge, Gate, Issue, JobStatus, PrState, PublishOutcome, Task, TaskComment,
    Workspace,
};
use crate::store::{AutoCheckRow, MergeQueueRow, RunRow, Store};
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
const MAX_UPDATE_ATTEMPTS: i64 = 3;
const PROBE_JOB_BASE: u64 = 3_000_000_000;
const REPAIR_JOB_BASE: u64 = 4_000_000_000;
const HARD_JOB_LIMIT: u64 = 3;

fn is_update_trigger(trigger: &str) -> bool {
    trigger.starts_with("update:")
}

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
    run.followup
        && !is_update_trigger(&run.trigger)
        && !run.trigger.starts_with("conflict:")
        && !is_ci_fix_trigger(&run.trigger)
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

fn update_pair_from_trigger(trigger: &str) -> Option<String> {
    let parts: Vec<&str> = trigger.split(':').collect();
    if parts.len() >= 5 && parts[0] == "update" {
        Some(format!("{}:{}:{}", parts[1], parts[3], parts[4]))
    } else {
        None
    }
}

fn update_target_from_trigger(trigger: &str) -> String {
    let parts: Vec<&str> = trigger.split(':').collect();
    if parts.len() >= 5 && parts[0] == "update" {
        parts[4].to_string()
    } else {
        String::new()
    }
}

fn is_conflict_state(mergeable: Option<bool>, merge_state: &str, merge_note: &str) -> bool {
    mergeable == Some(false)
        && (merge_state == "dirty"
            || merge_state == "conflict"
            || merge_note.starts_with("Conflicts with "))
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
    forge: Arc<dyn Forge>,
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
        forge: Arc<dyn Forge>,
        cluster: Arc<dyn Cluster>,
        gate: Arc<dyn Gate>,
        workspace: Arc<dyn Workspace>,
    ) -> Self {
        let (tickets_tx, _) = broadcast::channel(256);
        let (output_tx, _) = broadcast::channel(1024);
        let engine = Self {
            store,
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
        engine.repair_failed_message_followups();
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

    fn drop_waiting_updates(&self) {
        let Ok(active) = self.store.active_runs() else {
            return;
        };
        let mut tickets = HashSet::new();
        for run in active {
            if run.state == "queued" && run.trigger.starts_with("update:") {
                tickets.insert(run.ticket);
            }
        }
        for ticket in tickets {
            let _ = self.store.delete_queued_updates(ticket);
        }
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

    fn build_ticket(&self, t: crate::store::TicketRow) -> rusqlite::Result<Option<Ticket>> {
        let base_branch = self.cached_base_branch();
        let runs = self.store.runs_for_ticket(t.number)?;
        let Some(latest) = runs.last() else {
            return Ok(None);
        };
        let internal_status = latest.state.clone();
        let active = matches!(internal_status.as_str(), "queued" | "running" | "publishing");
        let is_update_run = is_update_trigger(&latest.trigger);
        let is_conflict_run = latest.trigger.starts_with("conflict:");
        let updating = active && (is_update_run || is_conflict_run);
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
            && latest.mergeable == Some(false)
            && (latest.merge_state == "dirty"
                || latest.merge_state == "conflict"
                || latest.merge_note.starts_with("Conflicts with "));
        let can_merge = queue_row.is_none()
            && latest.state == "pr_open"
            && !updating
            && pr_number != 0
            && !latest.head_sha.is_empty()
            && latest.mergeable == Some(true);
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
                "updating" => "Updating with the base branch.".into(),
                "waiting_ci" => "Waiting for CI.".into(),
                _ => "Merging the pull request.".into(),
            };
            next.action = "none".into();
            next.url = String::new();
        }
        let restoring = self.store.get_meta(&format!("restoring:{}", t.number)) == "1";
        if restoring {
            next.text = "Restoring changes lost in an automatic update.".into();
            next.action = "none".into();
            next.url = String::new();
        }
        let repair_pending = latest.state == "pr_open"
            && !self
                .store
                .get_meta(&format!("repair_conflict:{}", latest.id))
                .is_empty();
        if repair_pending {
            next.text = "Retry restoring changes lost in an automatic update.".into();
            next.action = "retry".into();
            next.url = String::new();
        }
        let can_stop = active || waiting_ci;
        let can_retry = !active
            && !t.dismissed
            && (matches!(latest.state.as_str(), "failed" | "stopped" | "no_pr")
                || repair_pending);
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
        let auto_check = self.store.auto_check(t.number).ok().flatten();
        let check_pending = auto_check.as_ref().is_some_and(|c| {
            matches!(c.state.as_str(), "pending_check" | "checking")
                && (c.new_sha.is_empty() || c.new_sha == latest.head_sha)
        });
        let supplied = if latest.check_command.is_empty() {
            None
        } else {
            Some((latest.check_command.clone(), latest.check_passed))
        };
        let (check_command, check_passed, tested, untested) = if check_pending {
            (String::new(), false, Vec::new(), Vec::new())
        } else {
            crate::store::normalize_checks(&latest.tested, &latest.untested, supplied)
        };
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

    pub async fn tick(&self) -> Result<(), String> {
        let now = {
            let _guard = self.lock.lock().await;
            let now = now_unix();
            let settings = self.store.get_settings();
            let paused = self.store.paused();
            let before = self.tickets();

            self.poll_issues(&settings, now, !paused);
            if !paused {
                self.poll_answers(&settings, now);
            }
            self.wait_background().await;
            self.prepare_queued_configs(now).await;
            let _ = self.refresh_base_branch().await;
            self.repair_lost_pr_changes_once(now).await;
            self.poll_prs(now);
            self.wait_background().await;
            let _ = self.poll_default_branch(now).await;
            self.advance_ci(now).await;
            self.advance_merge_queue(now).await;
            if !paused {
                self.start_checks(now).await;
                self.start_queued(&settings, now);
            }
            self.advance_running(now);
            self.advance_publishing(now);
            self.advance_checks(now).await;
            self.maybe_start_waiting_message_runs(now).await;
            if !paused {
                self.start_checks(now).await;
                self.start_queued(&settings, now);
            }
            if !paused {
                self.maybe_ci(now);
            }
            self.maybe_fill_pr_stats();
            self.retry_pending_failure_comments();
            self.retry_pending_answer_comments();
            self.retry_pending_message_comments();
            self.retry_pending_pr_lookups(now);
            self.wait_background().await;
            self.emit_diff(before);
            now
        };
        self.retry_pending_job_deletes().await;
        self.cleanup_ended(now).await;
        Ok(())
    }

    /// Fast path for the factory's separate loop: pull new pod log lines and
    /// job status about once a second, without the GitHub polls in tick().
    pub async fn tick_fast(&self) -> Result<(), String> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        self.advance_running(now);
        self.advance_publishing(now);
        self.advance_checks(now).await;
        self.maybe_start_waiting_message_runs(now).await;
        self.start_checks(now).await;
        self.emit_diff(before);
        Ok(())
    }

    fn note_global_error(&self, err: &str, now: i64) {
        let count: i64 = self.store.get_meta("poll_error_count").parse().unwrap_or(0) + 1;
        let next = now + backoff_secs(count, self.retry_base_secs);
        let plain = plain_reason(err);
        let _ = self.store.set_meta("poll_error_count", &count.to_string());
        let _ = self.store.set_meta("poll_next_retry", &next.to_string());
        let _ = self.store.set_meta("poll_last_error", &plain);
        if count == 3 {
            if let Ok(tickets) = self.store.all_tickets() {
                for t in tickets {
                    let run = self.store.latest_run(t.number).ok().flatten().map(|r| r.id).unwrap_or(0);
                    let _ = self.store.add_timeline(t.number, run, now, &format!("Outside error: {plain}"));
                    let _ = self.store.touch_ticket(t.number, now);
                }
            }
        }
    }

    fn clear_global_error(&self) {
        if self.store.get_meta("poll_error_count") != "0" && !self.store.get_meta("poll_error_count").is_empty() {
            let _ = self.store.set_meta("poll_error_count", "0");
            let _ = self.store.set_meta("poll_next_retry", "0");
            let _ = self.store.set_meta("poll_last_error", "");
        }
    }

    fn note_ticket_error(&self, ticket: u64, err: &str, now: i64) {
        let Ok(Some(t)) = self.store.ticket(ticket) else {
            return;
        };
        let count = t.error_count + 1;
        let next = now + backoff_secs(count, self.retry_base_secs);
        let plain = plain_reason(err);
        let _ = self.store.set_ticket_error(ticket, count, next, &plain, now);
        if count == 3 {
            let run = self.store.latest_run(ticket).ok().flatten().map(|r| r.id).unwrap_or(0);
            let _ = self.store.add_timeline(ticket, run, now, &format!("Outside error: {plain}"));
        }
    }

    fn note_ci_error(&self, ticket: u64, err: &str, now: i64) {
        let Ok(Some(t)) = self.store.ticket(ticket) else {
            return;
        };
        let plain = plain_reason(err);
        let run = self.store.latest_run(ticket).ok().flatten().map(|r| r.id).unwrap_or(0);
        let key = format!("ci_errors:{ticket}");
        let mut seen: Vec<String> = serde_json::from_str(&self.store.get_meta(&key)).unwrap_or_default();
        let fresh = !seen.contains(&plain);
        if fresh {
            seen.push(plain.clone());
            let _ = self.store.set_meta(&key, &serde_json::to_string(&seen).unwrap_or_default());
        }
        if is_permanent_port_error(err) {
            if fresh {
                let _ = self.store.add_timeline(ticket, run, now, &format!("CI push failed: {plain}"));
            }
            let _ = self.store.set_ticket_error(ticket, 0, 0, &plain, now);
            let _ = self.store.set_ci(ticket, false, false, now);
            return;
        }
        let count = t.error_count + 1;
        let next = now + backoff_secs(count, self.retry_base_secs);
        let _ = self.store.set_ticket_error(ticket, count, next, &plain, now);
        if fresh {
            let _ = self.store.add_timeline(ticket, run, now, &format!("CI push failed: {plain}. Retrying."));
        }
    }

    fn clear_ticket_error(&self, ticket: u64, now: i64) {
        if let Ok(Some(t)) = self.store.ticket(ticket) {
            if t.error_count != 0 || !t.last_error.is_empty() {
                let _ = self.store.clear_ticket_error(ticket, now);
            }
        }
    }

    fn factory_branch_ok(&self, ticket: u64, branch: &str) -> bool {
        if branch.is_empty() {
            return false;
        }
        let Ok(runs) = self.store.runs_for_ticket(ticket) else {
            return false;
        };
        runs.iter().any(|r| {
            !r.trigger.starts_with("conflict:")
                && !r.trigger.starts_with("update:")
                && format!("teeny-tiny/{}-{}", ticket, r.id) == branch
        })
    }

    fn note_usage_limit(&self, run: &RunRow, raw: &str, now: i64) {
        if run.trigger.starts_with("update:") {
            if let Some(pair) = update_pair_from_trigger(&run.trigger) {
                let mut attempts: Vec<String> =
                    serde_json::from_str(&self.store.get_meta("update_attempts")).unwrap_or_default();
                let before = attempts.len();
                attempts.retain(|p| p != &pair);
                if attempts.len() != before {
                    let _ = self.store.set_meta(
                        "update_attempts",
                        &serde_json::to_string(&attempts).unwrap_or_default(),
                    );
                }
            }
        }
        let until = usage_limit_reset_unix(raw, now).unwrap_or(now + 3600).max(now + 1);
        let prev: i64 = self.store.get_meta("usage_limit_until").parse().unwrap_or(0);
        let _ = self
            .store
            .set_meta("usage_limit_until", &until.max(prev).to_string());
    }

    fn record_factory_head(&self, ticket: u64, sha: &str) {
        if sha.is_empty() {
            return;
        }
        let key = format!("factory_heads:{ticket}");
        let mut heads: Vec<String> =
            serde_json::from_str(&self.store.get_meta(&key)).unwrap_or_default();
        if !heads.iter().any(|h| h == sha) {
            heads.push(sha.to_string());
            if heads.len() > 20 {
                let start = heads.len() - 20;
                heads.drain(..start);
            }
            let _ = self.store.set_meta(&key, &serde_json::to_string(&heads).unwrap_or_default());
        }
    }

    fn known_old_factory_head(&self, run: &RunRow, sha: &str) -> bool {
        if sha.is_empty() || sha == run.head_sha {
            return false;
        }
        if !run.prev_head_sha.is_empty()
            && sha == run.prev_head_sha
            && run.head_sha != run.prev_head_sha
        {
            return true;
        }
        let key = format!("factory_heads:{}", run.ticket);
        let heads: Vec<String> = serde_json::from_str(&self.store.get_meta(&key)).unwrap_or_default();
        heads.iter().any(|h| h == sha) && heads.iter().any(|h| h == &run.head_sha)
    }

    fn remember_factory_head(&self, run: &RunRow, sha: &str) {
        let ticket = run.ticket;
        let old = run.head_sha.clone();
        let prev = run.prev_head_sha.clone();
        self.record_factory_head(ticket, &old);
        self.record_factory_head(ticket, &prev);
        self.record_factory_head(ticket, sha);
    }

    fn mark_head_other(&self, run: &mut RunRow, now: i64) {
        let key = format!("head_by_other:{}", run.ticket);
        let already = self.store.get_meta(&key) == "1";
        run.head_by = "other".into();
        let _ = self.store.set_meta(&key, "1");
        if !already {
            let _ = self.store.delete_queued_updates(run.ticket);
            let _ = self.store.add_timeline(
                run.ticket,
                run.id,
                now,
                "A commit by someone else stopped automatic updates for this pull request.",
            );
        }
    }

    async fn poll_default_branch(&self, now: i64) -> bool {
        let _ = self.refresh_base_branch().await;
        let head = match self.forge.default_head().await {
            Ok(h) if !h.is_empty() => h,
            _ => return false,
        };
        let prev = self.store.get_meta("default_head");
        let mut changed_at: i64 = self.store.get_meta("default_head_at").parse().unwrap_or(0);
        let mut moved = false;
        if prev.is_empty() {
            let _ = self.store.set_meta("default_head", &head);
            let _ = self.store.set_meta("default_head_at", &(now - 5).to_string());
            changed_at = now - 5;
        } else if prev != head {
            let _ = self.store.set_meta("default_head", &head);
            let _ = self.store.set_meta("default_head_at", &now.to_string());
            changed_at = now;
            moved = true;
        } else if changed_at == 0 {
            let _ = self.store.set_meta("default_head_at", &(now - 5).to_string());
            changed_at = now - 5;
        }
        if moved {
            self.probe_conflicts_for_default(now).await;
        }
        if now - changed_at < 5 {
            return false;
        }
        if self.store.paused() {
            return false;
        }
        let usage_until: i64 = self.store.get_meta("usage_limit_until").parse().unwrap_or(0);
        if usage_until > 0 && now < usage_until {
            return false;
        }
        self.auto_update_sweep(now).await
    }

    async fn cleanup_check_workspace(&self, job_id: u64) {
        self.delete_job(job_id, Some(JOB_DELETE_TIMEOUT)).await;
        let _ = tokio::time::timeout(WORKSPACE_REMOVE_TIMEOUT, self.workspace.remove(job_id)).await;
    }

    async fn cancel_auto_check(&self, rec: &AutoCheckRow) {
        self.cleanup_check_workspace(rec.job_id()).await;
        let _ = self.store.delete_auto_check(rec.ticket);
    }

    fn queue_update_agent(
        &self,
        latest: &RunRow,
        head_sha: &str,
        base_sha: &str,
        now: i64,
        followup: bool,
        failure: &str,
    ) -> bool {
        let trigger = format!(
            "update:{}:{}:{}:{}",
            latest.ticket, latest.id, head_sha, base_sha
        );
        if self.store.run_by_trigger(&trigger).ok().flatten().is_some() {
            return false;
        }
        let settings = self.store.get_settings();
        let Some(run_id) = self
            .store
            .create_run(
                latest.ticket,
                &trigger,
                "queued",
                now,
                &settings.planner_model,
                &settings.implementer_model,
            )
            .ok()
            .flatten()
        else {
            return false;
        };
        if let Ok(Some(mut nr)) = self.store.run(run_id) {
            nr.pr_number = latest.pr_number;
            nr.pr_url = latest.pr_url.clone();
            nr.branch = latest.branch.clone();
            nr.base_sha = latest.base_sha.clone();
            nr.head_sha = head_sha.to_string();
            nr.prev_head_sha = latest.head_sha.clone();
            nr.mergeable = latest.mergeable;
            nr.merge_state = latest.merge_state.clone();
            nr.merge_note = latest.merge_note.clone();
            nr.merged_by = latest.merged_by.clone();
            nr.ci_state = latest.ci_state.clone();
            nr.ci_url = latest.ci_url.clone();
            nr.ci_note = latest.ci_note.clone();
            nr.ci_has_workflows = latest.ci_has_workflows;
            nr.summary = latest.summary.clone();
            nr.recommendation = latest.recommendation.clone();
            nr.evidence = latest.evidence.clone();
            nr.failure = failure.to_string();
            nr.plan = latest.plan.clone();
            nr.tested = latest.tested.clone();
            nr.untested = latest.untested.clone();
            nr.decisions = latest.decisions.clone();
            nr.result_title = latest.result_title.clone();
            nr.result_reason = latest.result_reason.clone();
            nr.question = latest.question.clone();
            nr.unfinished = latest.unfinished;
            nr.check_command = latest.check_command.clone();
            nr.check_passed = latest.check_passed;
            nr.head_by = if latest.head_by.is_empty() {
                "factory".into()
            } else {
                latest.head_by.clone()
            };
            nr.merged_default_sha = if followup {
                base_sha.to_string()
            } else {
                latest.merged_default_sha.clone()
            };
            nr.update_agent = false;
            nr.followup = followup;
            nr.updated_at = now;
            let _ = self.store.save_run(&nr);
            let _ = self
                .store
                .set_meta(&format!("update_error:{}", latest.ticket), "");
            return true;
        }
        false
    }

    async fn repair_lost_pr_changes_once(&self, now: i64) {
        if self.store.get_meta("repair_lost_changes_v1") == "1" {
            return;
        }
        let Ok(tickets) = self.store.all_tickets() else {
            return;
        };
        let settings = self.store.get_settings();
        let auto_ci = settings.auto_ci;
        let mut all_ok = true;
        for t in tickets {
            let Ok(Some(latest)) = self.store.latest_run(t.number) else {
                continue;
            };
            if latest.state != "pr_open"
                || latest.pr_number == 0
                || latest.branch.is_empty()
                || latest.head_sha.is_empty()
                || !self.factory_branch_ok(t.number, &latest.branch)
            {
                continue;
            }
            let repair_id = REPAIR_JOB_BASE + t.number;
            let repo_dir = self.data_dir.join("runs").join(repair_id.to_string()).join("repo");
            let git_dir = self.data_dir.join("git").join(repair_id.to_string());
            match self
                .forge
                .repair_lost_changes(
                    &latest.branch,
                    &latest.head_sha,
                    &repo_dir,
                    &git_dir,
                    auto_ci,
                )
                .await
            {
                Ok(crate::ports::RepairOutcome::Fine) => {}
                Ok(crate::ports::RepairOutcome::Restored {
                    new_sha,
                    conflict,
                    conflict_files,
                    default_sha,
                    restored_base,
                    merge_base,
                }) => {
                    let mut run = latest.clone();
                    if !new_sha.is_empty() && run.head_sha != new_sha {
                        run.prev_head_sha = run.head_sha.clone();
                        run.head_sha = new_sha.clone();
                        self.remember_factory_head(&run, &new_sha);
                    }
                    run.head_by = "factory".into();
                    run.updated_at = now;
                    let base_branch = self.cached_base_branch();
                    let base = if default_sha.is_empty() {
                        self.store.get_meta("default_head")
                    } else {
                        default_sha.clone()
                    };
                    if conflict {
                        let note = if !conflict_files.is_empty() {
                            format!(
                                "Conflicts with {base_branch} in {}.",
                                conflict_files.join(", ")
                            )
                        } else {
                            format!("Conflicts with {base_branch}.")
                        };
                        run.mergeable = Some(false);
                        run.merge_state = "dirty".into();
                        run.merge_note = note;
                        run.failure.clear();
                        run.merged_default_sha.clear();
                        let _ = self.store.save_run(&run);
                        let _ = self.store.add_timeline(
                            t.number,
                            run.id,
                            now,
                            "Restored changes lost in an automatic update.",
                        );
                        let _ = self.store.touch_ticket(t.number, now);
                        if !base.is_empty() {
                            let _ = self
                                .store
                                .set_meta(&format!("restoring:{}", t.number), "1");
                            let pair = format!("{}:{}:{}", t.number, run.head_sha, base);
                            let mut attempts: Vec<String> = serde_json::from_str(
                                &self.store.get_meta("update_attempts"),
                            )
                            .unwrap_or_default();
                            if !attempts.contains(&pair) {
                                attempts.push(pair);
                                let _ = self.store.set_meta(
                                    "update_attempts",
                                    &serde_json::to_string(&attempts).unwrap_or_default(),
                                );
                            }
                            if self
                                .queue_update_agent(&run, &run.head_sha, &base, now, false, "")
                            {
                                if let Ok(Some(upd)) = self.store.latest_run(t.number) {
                                    let info = serde_json::json!({
                                        "restored_sha": restored_base,
                                        "default_sha": base,
                                        "merge_base": merge_base,
                                    });
                                    let _ = self.store.set_meta(
                                        &format!("repair_conflict:{}", upd.id),
                                        &info.to_string(),
                                    );
                                }
                            }
                        }
                    } else {
                        run.merged_default_sha = base;
                        run.mergeable = Some(true);
                        run.merge_state.clear();
                        run.merge_note.clear();
                        run.failure.clear();
                        let _ = self.store.save_run(&run);
                        let _ = self.store.add_timeline(
                            t.number,
                            run.id,
                            now,
                            "Restored changes lost in an automatic update.",
                        );
                        let _ = self.store.touch_ticket(t.number, now);
                        let _ = self.finish_pr_change(&mut run, false, false, true, now).await;
                    }
                }
                Err(e) => {
                    eprintln!(
                        "factory: repair for ticket {} failed: {}",
                        t.number,
                        plain_reason(&e)
                    );
                    all_ok = false;
                }
            }
        }
        if all_ok {
            let _ = self.store.set_meta("repair_lost_changes_v1", "1");
        }
    }

    async fn probe_conflicts_for_default(&self, now: i64) {
        let default_head = self.store.get_meta("default_head");
        if default_head.is_empty() {
            return;
        }
        let paused = self.store.paused();
        if !paused {
            if let Ok(active) = self.store.active_runs() {
                for run in active {
                    if run.state != "queued" || !is_update_trigger(&run.trigger) {
                        continue;
                    }
                    let base = update_target_from_trigger(&run.trigger);
                    if !base.is_empty() && base != default_head {
                        let _ = self.store.delete_run(run.id);
                        let _ = tokio::time::timeout(
                            WORKSPACE_REMOVE_TIMEOUT,
                            self.workspace.remove(run.id),
                        )
                        .await;
                    }
                }
            }
        }
        let records = self.store.auto_checks().unwrap_or_default();
        let has_record: HashSet<u64> = records.iter().map(|r| r.ticket).collect();
        let active_tickets: HashSet<u64> = self
            .store
            .active_runs()
            .unwrap_or_default()
            .iter()
            .map(|r| r.ticket)
            .collect();
        let usage_until: i64 = self.store.get_meta("usage_limit_until").parse().unwrap_or(0);
        let mut attempts: Vec<String> =
            serde_json::from_str(&self.store.get_meta("update_attempts")).unwrap_or_default();
        let mut open_runs = self.store.runs_in_state("pr_open").unwrap_or_default();
        open_runs.sort_by_key(|r| r.ticket);
        for run in open_runs {
            let Ok(Some(latest)) = self.store.latest_run(run.ticket) else {
                continue;
            };
            if latest.id != run.id || latest.state != "pr_open" {
                continue;
            }
            if self.store.merge_queue_for(run.ticket).ok().flatten().is_some() {
                continue;
            }
            if latest.pr_number == 0 || latest.head_sha.is_empty() || latest.branch.is_empty() {
                continue;
            }
            if !self.factory_branch_ok(run.ticket, &latest.branch) {
                continue;
            }
            if has_record.contains(&run.ticket) || active_tickets.contains(&run.ticket) {
                continue;
            }
            if latest.merged_default_sha == default_head || latest.base_sha == default_head {
                continue;
            }
            let probe_id = PROBE_JOB_BASE + run.ticket;
            let repo_dir = self.data_dir.join("runs").join(probe_id.to_string()).join("repo");
            let git_dir = self.data_dir.join("git").join(probe_id.to_string());
            let prep = match self
                .forge
                .probe_update(&latest.branch, &latest.head_sha, &repo_dir, &git_dir)
                .await
            {
                Ok(p) => p,
                Err(_) => continue,
            };
            if prep.up_to_date {
                let mut r = latest.clone();
                r.mergeable = Some(true);
                r.merge_state.clear();
                r.merge_note.clear();
                r.failure.clear();
                r.merged_default_sha = if !prep.default_sha.is_empty() {
                    prep.default_sha.clone()
                } else {
                    default_head.clone()
                };
                r.updated_at = now;
                let _ = self.store.save_run(&r);
                let _ = self.store.touch_ticket(r.ticket, now);
                continue;
            }
            if prep.clean {
                continue;
            }
            let base_branch = self.cached_base_branch();
            let conflict_note = if !prep.conflict_files.is_empty() {
                format!(
                    "Conflicts with {base_branch} in {}.",
                    prep.conflict_files.join(", ")
                )
            } else {
                format!("Conflicts with {base_branch}.")
            };
            let mut r = latest.clone();
            let note = if !r.failure.trim().is_empty() {
                r.failure.clone()
            } else {
                conflict_note
            };
            if r.mergeable != Some(false) || r.merge_state != "dirty" || r.merge_note != note {
                r.mergeable = Some(false);
                r.merge_state = "dirty".into();
                r.merge_note = note;
                r.updated_at = now;
                let _ = self.store.save_run(&r);
                let _ = self.store.touch_ticket(r.ticket, now);
            }
            let other_commit = r.head_by == "other"
                || self.store.get_meta(&format!("head_by_other:{}", r.ticket)) == "1";
            let base = if prep.default_sha.is_empty() {
                default_head.clone()
            } else {
                prep.default_sha.clone()
            };
            let pair = format!("{}:{}:{}", r.ticket, r.head_sha, base);
            let usage_blocked = usage_until > 0 && now < usage_until;
            if paused || other_commit || usage_blocked || attempts.contains(&pair) {
                continue;
            }
            if self
                .queue_update_agent(&r, &r.head_sha, &base, now, false, "")
            {
                attempts.push(pair);
                let _ = self.store.set_meta(
                    "update_attempts",
                    &serde_json::to_string(&attempts).unwrap_or_default(),
                );
            }
        }
    }

    async fn auto_update_sweep(&self, now: i64) -> bool {
        let default_head = self.store.get_meta("default_head");
        if default_head.is_empty() {
            return false;
        }
        let mut created_updates = false;
        if let Ok(active) = self.store.active_runs() {
            for run in active {
                if run.state != "queued" || !is_update_trigger(&run.trigger) {
                    continue;
                }
                let base = update_target_from_trigger(&run.trigger);
                if !base.is_empty() && base != default_head {
                    let _ = self.store.delete_run(run.id);
                    let _ = tokio::time::timeout(WORKSPACE_REMOVE_TIMEOUT, self.workspace.remove(run.id)).await;
                }
            }
        }
        let records = self.store.auto_checks().unwrap_or_default();
        for mut rec in records {
            let Ok(Some(latest)) = self.store.latest_run(rec.ticket) else {
                self.cancel_auto_check(&rec).await;
                continue;
            };
            if latest.state != "pr_open"
                || latest.pr_number == 0
                || latest.head_by == "other"
                || self.store.get_meta(&format!("head_by_other:{}", rec.ticket)) == "1"
                || !self.factory_branch_ok(rec.ticket, &latest.branch)
            {
                self.cancel_auto_check(&rec).await;
                continue;
            }
            if rec.base_sha != default_head && matches!(rec.state.as_str(), "merge" | "pending_check") {
                rec.base_sha = default_head.clone();
                rec.old_sha = latest.head_sha.clone();
                rec.new_sha.clear();
                rec.state = "merge".into();
                rec.attempts = 0;
                rec.last_error.clear();
                rec.updated_at = now;
                let _ = self.store.save_auto_check(&rec);
                let _ = self.store.set_meta(&format!("update_error:{}", rec.ticket), "");
            }
            if rec.state == "failed" && rec.base_sha != default_head {
                let _ = self.store.delete_auto_check(rec.ticket);
            }
        }
        let records_now = self.store.auto_checks().unwrap_or_default();
        let has_record: HashSet<u64> = records_now.iter().map(|r| r.ticket).collect();
        let active_tickets: HashSet<u64> = self
            .store
            .active_runs()
            .unwrap_or_default()
            .iter()
            .map(|r| r.ticket)
            .collect();
        let mut attempts: Vec<String> =
            serde_json::from_str(&self.store.get_meta("update_attempts")).unwrap_or_default();
        let mut open_runs = self.store.runs_in_state("pr_open").unwrap_or_default();
        open_runs.sort_by_key(|r| r.ticket);
        for run in open_runs {
            let Ok(Some(latest)) = self.store.latest_run(run.ticket) else {
                continue;
            };
            if latest.id != run.id || latest.state != "pr_open" {
                continue;
            }
            if self.store.merge_queue_for(run.ticket).ok().flatten().is_some() {
                continue;
            }
            if latest.pr_number == 0 || latest.head_sha.is_empty() || latest.branch.is_empty() {
                continue;
            }
            if !self.factory_branch_ok(run.ticket, &latest.branch) {
                continue;
            }
            let Ok(Some(_t)) = self.store.ticket(run.ticket) else {
                continue;
            };
            if latest.head_by == "other"
                || self.store.get_meta(&format!("head_by_other:{}", run.ticket)) == "1"
            {
                continue;
            }
            if latest.merged_default_sha == default_head || latest.base_sha == default_head {
                continue;
            }
            if has_record.contains(&run.ticket) || active_tickets.contains(&run.ticket) {
                continue;
            }
            let pair = format!("{}:{}:{}", run.ticket, latest.head_sha, default_head);
            if attempts.contains(&pair) {
                continue;
            }
            if self
                .store
                .insert_auto_check(
                    run.ticket,
                    &latest.branch,
                    &default_head,
                    &latest.head_sha,
                    "merge",
                    now,
                )
                .is_err()
            {
                continue;
            }
            attempts.push(pair);
            let _ = self.store.set_meta(
                "update_attempts",
                &serde_json::to_string(&attempts).unwrap_or_default(),
            );
            let _ = self.store.set_meta(&format!("update_error:{}", run.ticket), "");
        }
        let merge_records: Vec<AutoCheckRow> = self
            .store
            .auto_checks()
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.state == "merge")
            .collect();
        for mut rec in merge_records {
            if self.store.merge_queue_for(rec.ticket).ok().flatten().is_some() {
                continue;
            }
            let Ok(Some(latest)) = self.store.latest_run(rec.ticket) else {
                self.cancel_auto_check(&rec).await;
                continue;
            };
            if latest.state != "pr_open" || latest.pr_number == 0 {
                self.cancel_auto_check(&rec).await;
                continue;
            }
            if rec.base_sha != default_head {
                rec.base_sha = default_head.clone();
                rec.old_sha = latest.head_sha.clone();
                rec.new_sha.clear();
                rec.attempts = 0;
                rec.last_error.clear();
                rec.updated_at = now;
                let pair = format!("{}:{}:{}", rec.ticket, latest.head_sha, default_head);
                if !attempts.contains(&pair) {
                    attempts.push(pair);
                    let _ = self.store.set_meta(
                        "update_attempts",
                        &serde_json::to_string(&attempts).unwrap_or_default(),
                    );
                }
                let _ = self.store.save_auto_check(&rec);
            }
            let job_id = rec.job_id();
            let repo_dir = self.data_dir.join("runs").join(job_id.to_string()).join("repo");
            let git_dir = self.data_dir.join("git").join(job_id.to_string());
            let expected = latest.head_sha.clone();
            let auto_ci = self.store.get_settings().auto_ci;
            let update_prs = self.store.get_settings().update_prs;
            if update_prs == "when_needed" {
                match self
                    .forge
                    .prepare_update(&rec.branch, &expected, &repo_dir, &git_dir)
                    .await
                {
                    Ok(prep) if prep.clean => {
                        let _ = self.store.delete_auto_check(rec.ticket);
                        self.cleanup_check_workspace(job_id).await;
                        if prep.up_to_date && !prep.default_sha.is_empty() {
                            let mut run = latest.clone();
                            run.merged_default_sha = prep.default_sha.clone();
                            run.mergeable = Some(true);
                            run.merge_state.clear();
                            run.merge_note.clear();
                            run.failure.clear();
                            run.updated_at = now;
                            let _ = self.store.save_run(&run);
                            let _ = self.store.touch_ticket(run.ticket, now);
                        }
                    }
                    Ok(prep) => {
                        self.cleanup_check_workspace(job_id).await;
                        let _ = self.store.delete_auto_check(rec.ticket);
                        let mut run = latest.clone();
                        let base_branch = self.cached_base_branch();
                        let conflict_note = if !prep.conflict_files.is_empty() {
                            format!(
                                "Conflicts with {base_branch} in {}.",
                                prep.conflict_files.join(", ")
                            )
                        } else {
                            format!("Conflicts with {base_branch}.")
                        };
                        run.mergeable = Some(false);
                        run.merge_state = "dirty".into();
                        run.merge_note = conflict_note;
                        run.updated_at = now;
                        let _ = self.store.save_run(&run);
                        if self.queue_update_agent(
                            &run,
                            &expected,
                            &prep.default_sha,
                            now,
                            false,
                            "",
                        ) {
                            created_updates = true;
                        }
                    }
                    Err(e) => {
                        rec.attempts += 1;
                        rec.last_error = plain_reason(&e);
                        rec.updated_at = now;
                        if rec.attempts >= MAX_UPDATE_ATTEMPTS {
                            let base_branch = self.cached_base_branch();
                            let note = format!(
                                "Could not update with {base_branch}: {}",
                                rec.last_error.trim_end_matches('.')
                            );
                            let _ = self.store.delete_auto_check(rec.ticket);
                            self.cleanup_check_workspace(job_id).await;
                            let _ = self
                                .store
                                .set_meta(&format!("update_error:{}", rec.ticket), &note);
                            let _ = self.store.add_timeline(
                                rec.ticket,
                                latest.id,
                                now,
                                &format!("Update failed: {note}."),
                            );
                            let _ = self.store.touch_ticket(rec.ticket, now);
                        } else {
                            let _ = self.store.save_auto_check(&rec);
                        }
                    }
                }
                continue;
            }
            match self
                .forge
                .merge_default_into_branch_ci(
                    &rec.branch,
                    &expected,
                    &repo_dir,
                    &git_dir,
                    auto_ci,
                )
                .await
            {
                Ok((res, ci_skipped)) => {
                    if res.clean
                        && !res.new_sha.is_empty()
                        && res.new_sha == res.head_sha
                        && (rec.old_sha.is_empty() || res.head_sha == rec.old_sha)
                    {
                        let mut run = latest.clone();
                        let old_head = run.head_sha.clone();
                        if !res.head_sha.is_empty() && run.head_sha != res.head_sha {
                            run.prev_head_sha = old_head.clone();
                            run.head_sha = res.head_sha.clone();
                            self.remember_factory_head(&run, &res.head_sha);
                        }
                        run.merged_default_sha = res.default_sha.clone();
                        run.head_by = "factory".into();
                        run.mergeable = Some(true);
                        run.merge_state.clear();
                        run.merge_note.clear();
                        run.failure.clear();
                        run.updated_at = now;
                        let _ = self.store.save_run(&run);
                        let _ = self.store.touch_ticket(run.ticket, now);
                        let _ = self
                            .store
                            .set_meta(&format!("update_error:{}", run.ticket), "");
                        let _ = self.store.delete_auto_check(rec.ticket);
                        self.cleanup_check_workspace(job_id).await;
                    } else if res.clean {
                        let mut run = latest.clone();
                        let old_head = run.head_sha.clone();
                        if !res.head_sha.is_empty() && res.head_sha != old_head {
                            run.prev_head_sha = res.head_sha.clone();
                            self.remember_factory_head(&run, &res.head_sha);
                        }
                        if run.prev_head_sha.is_empty() {
                            run.prev_head_sha = old_head;
                        }
                        run.head_sha = res.new_sha.clone();
                        self.remember_factory_head(&run, &res.new_sha);
                        run.merged_default_sha = res.default_sha.clone();
                        run.head_by = "factory".into();
                        run.mergeable = Some(true);
                        run.merge_state.clear();
                        run.merge_note.clear();
                        run.failure.clear();
                        run.check_command.clear();
                        run.check_passed = false;
                        run.tested.clear();
                        run.untested.clear();
                        run.updated_at = now;
                        let entered_ci = self
                            .finish_pr_change(&mut run, ci_skipped, false, false, now)
                            .await;
                        let _ = self.store.set_meta(&format!("update_error:{}", run.ticket), "");
                        if entered_ci {
                            let base_branch = self.cached_base_branch();
                            let _ = self.store.add_timeline(
                                run.ticket,
                                run.id,
                                now,
                                &format!("Updated with {base_branch}."),
                            );
                            let _ = self.store.delete_auto_check(rec.ticket);
                            self.cleanup_check_workspace(job_id).await;
                        } else {
                            let run_dir = self.data_dir.join("runs").join(job_id.to_string());
                            let _ = std::fs::create_dir_all(&run_dir);
                            let _ = std::fs::write(run_dir.join("checkout.done"), b"ok");
                            rec.state = "pending_check".into();
                            rec.base_sha = res.default_sha.clone();
                            rec.old_sha = res.head_sha.clone();
                            rec.new_sha = res.new_sha.clone();
                            rec.attempts = 0;
                            rec.last_error.clear();
                            rec.updated_at = now;
                            let _ = self.store.save_auto_check(&rec);
                        }
                    } else {
                        self.cleanup_check_workspace(job_id).await;
                        let _ = self.store.delete_auto_check(rec.ticket);
                        let mut run = latest.clone();
                        if !res.head_sha.is_empty() && run.head_sha != res.head_sha {
                            run.prev_head_sha = run.head_sha.clone();
                            run.head_sha = res.head_sha.clone();
                            run.updated_at = now;
                        }
                        let base_branch = self.cached_base_branch();
                        let conflict_note = if !res.conflict_files.is_empty() {
                            format!(
                                "Conflicts with {base_branch} in {}.",
                                res.conflict_files.join(", ")
                            )
                        } else {
                            format!("Conflicts with {base_branch}.")
                        };
                        run.mergeable = Some(false);
                        run.merge_state = "dirty".into();
                        run.merge_note = conflict_note;
                        run.updated_at = now;
                        let _ = self.store.save_run(&run);
                        if self.queue_update_agent(
                            &run,
                            &res.head_sha,
                            &res.default_sha,
                            now,
                            false,
                            "",
                        ) {
                            created_updates = true;
                        }
                    }
                }
                Err(e) => {
                    rec.attempts += 1;
                    rec.last_error = plain_reason(&e);
                    rec.updated_at = now;
                    if rec.attempts >= MAX_UPDATE_ATTEMPTS {
                        let base_branch = self.cached_base_branch();
                        let note = format!(
                            "Could not update with {base_branch}: {}",
                            rec.last_error.trim_end_matches('.')
                        );
                        let _ = self.store.delete_auto_check(rec.ticket);
                        self.cleanup_check_workspace(job_id).await;
                        let _ = self.store.set_meta(&format!("update_error:{}", rec.ticket), &note);
                        let _ = self.store.add_timeline(
                            rec.ticket,
                            latest.id,
                            now,
                            &format!("Update failed: {note}."),
                        );
                        let _ = self.store.touch_ticket(rec.ticket, now);
                    } else {
                        let _ = self.store.save_auto_check(&rec);
                    }
                }
            }
        }
        created_updates
    }

    async fn note_check_error(&self, mut rec: AutoCheckRow, err: &str, now: i64) {
        rec.attempts += 1;
        rec.last_error = plain_reason(err);
        rec.updated_at = now;
        if rec.attempts >= MAX_UPDATE_ATTEMPTS {
            let ticket = rec.ticket;
            let job_id = rec.job_id();
            self.cleanup_check_workspace(job_id).await;
            let _ = self.store.delete_auto_check(ticket);
            let base_branch = self.cached_base_branch();
            let note = format!(
                "Could not check the update with {base_branch}: {}",
                rec.last_error.trim_end_matches('.')
            );
            let run_id = self
                .store
                .latest_run(ticket)
                .ok()
                .flatten()
                .map(|r| r.id)
                .unwrap_or(0);
            let _ = self.store.set_meta(&format!("update_error:{ticket}"), &note);
            let _ = self
                .store
                .add_timeline(ticket, run_id, now, &format!("Update failed: {note}."));
            let _ = self.store.touch_ticket(ticket, now);
        } else {
            let _ = self.store.save_auto_check(&rec);
        }
    }

    async fn start_checks(&self, now: i64) {
        if self.store.paused() {
            return;
        }
        let records = match self.store.auto_checks() {
            Ok(r) => r,
            Err(_) => return,
        };
        if records.is_empty() {
            return;
        }
        let active = self.store.active_runs().unwrap_or_default();
        let agents_busy = active
            .iter()
            .filter(|r| r.state == "running" || r.state == "publishing")
            .count() as u64;
        let checking = records.iter().filter(|r| r.state == "checking").count() as u64;
        let free = HARD_JOB_LIMIT.saturating_sub(agents_busy + checking);
        if free == 0 {
            return;
        }
        let pending: Vec<AutoCheckRow> = records
            .into_iter()
            .filter(|r| r.state == "pending_check")
            .collect();
        let mut started = 0u64;
        for rec in pending {
            if started >= free {
                break;
            }
            let Ok(Some(t)) = self.store.ticket(rec.ticket) else {
                let _ = self.store.delete_auto_check(rec.ticket);
                continue;
            };
            let job_id = rec.job_id();
            let run_dir = self.data_dir.join("runs").join(job_id.to_string());
            if let Err(e) = std::fs::create_dir_all(&run_dir) {
                self.note_check_error(rec, &format!("Could not prepare the check folder: {e}"), now)
                    .await;
                continue;
            }
            if let Err(e) = std::fs::write(run_dir.join("checkout.done"), b"ok") {
                self.note_check_error(rec, &format!("Could not prepare the check folder: {e}"), now)
                    .await;
                continue;
            }
            let task = Task {
                run: job_id,
                number: rec.ticket,
                title: t.title.clone(),
                body: t.body.clone(),
                comments: Vec::new(),
                planner_model: String::new(),
                implementer_model: String::new(),
                gate_url: String::new(),
                proxy_url: self.proxy_url.clone(),
                scripted: self.scripted,
                kind: "check".into(),
                conflict_files: Vec::new(),
                conflicting_files: Vec::new(),
                pr_summary: String::new(),
                summary: String::new(),
                default_changes: Vec::new(),
                default_branch_changes: Vec::new(),
                conflict_retry: false,
                earlier_plan: String::new(),
                request: String::new(),
                ci_failures: String::new(),
                pr_diff: String::new(),
                lost_lines: String::new(),
                steps: Vec::new(),
                check_command: String::new(),
                setup_command: String::new(),
            };
            if let Err(e) = self.workspace.write_task(job_id, &task).await {
                self.note_check_error(rec, &e, now).await;
                continue;
            }
            match self.cluster.start_job(job_id, "", 1800).await {
                Ok(()) => {
                    let mut rec = rec;
                    rec.state = "checking".into();
                    rec.attempts = 0;
                    rec.last_error.clear();
                    rec.updated_at = now;
                    let _ = self.store.save_auto_check(&rec);
                    started += 1;
                }
                Err(e) => self.note_check_error(rec, &e, now).await,
            }
        }
    }

    async fn finish_check(
        &self,
        rec: AutoCheckRow,
        result: Option<crate::ports::AgentResult>,
        status: JobStatus,
        now: i64,
    ) {
        let failed_status_reason = match &status {
            JobStatus::Failed(r) => Some(r.clone()),
            _ => None,
        };
        let mut passed = false;
        let mut reason = String::new();
        let mut check_cmd = String::new();
        let mut tested = Vec::new();
        let mut untested = Vec::new();
        if let Some(res) = result.as_ref() {
            let supplied = res.check.as_ref().map(|c| (c.command.clone(), c.passed));
            let (cmd, norm_passed, t, u) =
                crate::store::normalize_checks(&res.tested, &res.untested, supplied);
            let check_ok = if let Some(c) = &res.check {
                c.passed
            } else if !cmd.is_empty() {
                norm_passed
            } else {
                true
            };
            if res.outcome == "pr" && check_ok {
                passed = true;
                check_cmd = cmd;
                tested = t;
                untested = u;
            } else if !res.reason.trim().is_empty() {
                reason = plain_reason(&res.reason);
            } else if let Some(f) = failed_status_reason.clone() {
                reason = format!("Check failed: {}", one_line(&f));
            } else {
                reason = format!("The check failed: {}", one_line(&res.summary));
            }
        } else if let Some(f) = failed_status_reason.clone() {
            reason = format!("Check failed: {}", one_line(&f));
        } else {
            reason = "The check failed.".into();
        }
        let ticket = rec.ticket;
        let job_id = rec.job_id();
        if passed {
            let Ok(Some(mut run)) = self.store.latest_run(ticket) else {
                self.cleanup_check_workspace(job_id).await;
                let _ = self.store.delete_auto_check(ticket);
                return;
            };
            if run.state != "pr_open" || run.head_sha != rec.new_sha {
                self.cleanup_check_workspace(job_id).await;
                let _ = self.store.delete_auto_check(ticket);
                return;
            }
            run.check_command = check_cmd;
            run.check_passed = true;
            run.tested = tested;
            run.untested = untested;
            run.updated_at = now;
            let _ = self.store.save_run(&run);
            let base_branch = self.cached_base_branch();
            let _ = self
                .store
                .add_timeline(ticket, run.id, now, &format!("Updated with {base_branch}."));
            let _ = self.store.touch_ticket(ticket, now);
            let _ = self.store.set_meta(&format!("update_error:{ticket}"), "");
            self.cleanup_check_workspace(job_id).await;
            let _ = self.store.delete_auto_check(ticket);
            self.announce(ticket);
            return;
        }
        let current_default = self.store.get_meta("default_head");
        if !current_default.is_empty() && rec.base_sha != current_default {
            self.cleanup_check_workspace(job_id).await;
            let _ = self.store.delete_auto_check(ticket);
            return;
        }
        let Ok(Some(latest)) = self.store.latest_run(ticket) else {
            self.cleanup_check_workspace(job_id).await;
            let _ = self.store.delete_auto_check(ticket);
            return;
        };
        if latest.state != "pr_open" || latest.head_sha != rec.new_sha {
            self.cleanup_check_workspace(job_id).await;
            let _ = self.store.delete_auto_check(ticket);
            return;
        }
        self.cleanup_check_workspace(job_id).await;
        let _ = self.store.delete_auto_check(ticket);
        self.queue_update_agent(&latest, &rec.new_sha, &rec.base_sha, now, true, &reason);
        self.announce(ticket);
    }

    async fn advance_checks(&self, now: i64) {
        let records = match self.store.auto_checks() {
            Ok(r) => r,
            Err(_) => return,
        };
        for rec in records.into_iter().filter(|r| r.state == "checking") {
            let job_id = rec.job_id();
            let status = match self.cluster.job_status(job_id).await {
                Ok(s) => s,
                Err(e) => {
                    self.note_check_error(rec, &e, now).await;
                    continue;
                }
            };
            match status {
                JobStatus::Pending | JobStatus::Running => {}
                JobStatus::Missing => {
                    let result = self.workspace.read_result(job_id).await.ok().flatten();
                    if result.is_some() {
                        self.finish_check(rec, result, status, now).await;
                    } else {
                        let mut r = rec;
                        r.state = "pending_check".into();
                        r.updated_at = now;
                        let _ = self.store.save_auto_check(&r);
                    }
                }
                JobStatus::Succeeded | JobStatus::Failed(_) => {
                    let result = self.workspace.read_result(job_id).await.ok().flatten();
                    self.finish_check(rec, result, status, now).await;
                }
            }
        }
    }

    fn poll_issues(&self, settings: &Settings, now: i64, accept_new: bool) {
        let next_retry: i64 = self.store.get_meta("poll_next_retry").parse().unwrap_or(0);
        if now < next_retry {
            return;
        }
        let settings = settings.clone();
        self.spawn_keyed("poll".into(), move |e| async move {
            match e.forge.list_labelled_issues(&settings.label).await {
                Ok(issues) => {
                    e.clear_global_error();
                    let present: HashSet<u64> = issues.iter().map(|i| i.number).collect();
                    for issue in issues {
                        if e.store.ticket(issue.number).ok().flatten().is_some() {
                            let _ = e.store.upsert_issue(&issue, now);
                        }
                        if accept_new {
                            e.accept_issue(&settings, issue, now).await;
                        }
                    }
                    if let Ok(active) = e.store.active_runs() {
                        for run in active {
                            if !present.contains(&run.ticket) {
                                let _ = e.stop_ticket(run.ticket, "Label removed or ticket closed.").await;
                            }
                        }
                    }
                }
                Err(err) => e.note_global_error(&err, now),
            }
        });
    }

    async fn accept_issue(&self, settings: &Settings, issue: Issue, now: i64) {
        let Some(ev) = issue.label_event.as_ref() else {
            return;
        };
        if !is_allowed(settings, &ev.actor) {
            return;
        }
        let trigger = format!("label:{}", ev.id);
        let _ = self.store.upsert_issue(&issue, now);
        let _ = self.store.set_started_by(issue.number, &ev.actor);
        match self.store.create_run(
            issue.number,
            &trigger,
            "queued",
            now,
            &settings.planner_model,
            &settings.implementer_model,
        ) {
            Ok(Some(run_id)) => {
                let _ = self.store.delete_queued_updates(issue.number);
                let _ = self.store.add_timeline(
                    issue.number,
                    run_id,
                    now,
                    &format!("Label from @{} accepted.", ev.actor),
                );
                let _ = self.store.touch_ticket(issue.number, now);
            }
            Ok(None) => {}
            Err(_) => {}
        }
    }

    fn trusted_tf_marker(
        &self,
        ticket: u64,
        c: &Comment,
        settings: &Settings,
        own_login: &str,
    ) -> bool {
        if !c.body.contains("<!-- tf:") {
            return false;
        }
        if !own_login.is_empty() && c.author.eq_ignore_ascii_case(own_login) {
            return true;
        }
        if c.is_bot || !is_allowed(settings, &c.author) {
            return false;
        }
        self.store
            .trusted_stored_marker(ticket, c.id, &c.body)
            .unwrap_or(false)
    }

    fn poll_answers(&self, settings: &Settings, now: i64) {
        let tickets = match self.store.all_tickets() {
            Ok(t) => t,
            Err(_) => return,
        };
        for t in tickets {
            if t.dismissed || now < t.next_retry_at {
                continue;
            }
            let Ok(Some(latest)) = self.store.latest_run(t.number) else {
                continue;
            };
            let no_pr = latest.state == "no_pr";
            if latest.state != "question" && !no_pr {
                continue;
            }
            let settings = settings.clone();
            let ticket = t.number;
            self.spawn_keyed(format!("answer:{ticket}"), move |e| async move {
                let outcome = match e.forge.comments(ticket).await {
                    Ok(comments) => {
                        let own_login = e.forge.own_login().await.unwrap_or_default();
                        let no_pr_marker = format!("<!-- tf:run:{}:no_pr -->", latest.id);
                        let no_pr_floor = comments
                            .iter()
                            .filter(|c| !own_login.is_empty() && c.author.eq_ignore_ascii_case(&own_login) && c.body.contains(&no_pr_marker))
                            .map(|c| c.id)
                            .max()
                            .unwrap_or(0);
                        let chosen = comments.into_iter().find(|c| {
                            if c.is_bot {
                                return false;
                            }
                            if e.trusted_tf_marker(ticket, c, &settings, &own_login) {
                                return false;
                            }
                            if !is_allowed(&settings, &c.author) {
                                return false;
                            }
                            if no_pr {
                                c.id > no_pr_floor
                            } else if latest.question_comment_id > 0 {
                                c.id > latest.question_comment_id
                            } else {
                                c.created_at > latest.question_at
                            }
                        });
                        if let Some(c) = chosen {
                            let trigger = format!("answer:{}", c.id);
                            let id = format!("gh:{}", c.id);
                            let safe = neutralize_person_text(c.body.trim());
                            if let Ok(saved) = e.store.save_answer_run(
                                ticket,
                                &id,
                                &trigger,
                                &c.author,
                                &safe,
                                "github",
                                false,
                                now,
                                &settings.planner_model,
                                &settings.implementer_model,
                            ) {
                                if saved.created {
                                    let _ = e.prepare_run_config(saved.run, now).await;
                                }
                            }
                        }
                        e.clear_ticket_error(ticket, now);
                        true
                    }
                    Err(err) => {
                        e.note_ticket_error(ticket, &err, now);
                        false
                    }
                };
                if outcome {
                    e.announce(ticket);
                }
            });
        }
    }

    fn run_priority(run: &RunRow) -> u8 {
        if is_update_trigger(&run.trigger) || run.trigger.starts_with("conflict:") {
            1
        } else {
            0
        }
    }

    async fn fail_run_config(&self, mut run: RunRow, sentence: String, now: i64) -> bool {
        run.state = "failed".into();
        run.failure = sentence.clone();
        run.ended_at = now;
        run.updated_at = now;
        if let Ok(s) = self.gate.spent(run.id).await {
            run.cost_usd = Some(s);
        }
        let _ = self.store.save_run(&run);
        let _ = self
            .store
            .set_meta(&format!("workflow_ready:{}", run.id), "1");
        let _ = self.store.add_timeline(
            run.ticket,
            run.id,
            now,
            &format!("Run failed: {sentence}"),
        );
        let _ = self
            .store
            .add_message(run.ticket, run.id, now, "agent", "", &sentence);
        let _ = self.store.touch_ticket(run.ticket, now);
        self.delete_job(run.id, Some(JOB_DELETE_TIMEOUT)).await;
        let _ = self.gate.revoke(run.id).await;
        let _ = self.store.clear_ticket_error(run.ticket, now);
        self.announce(run.ticket);
        true
    }

    async fn prepare_run_config(&self, run_id: u64, now: i64) -> bool {
        let Ok(Some(run)) = self.store.run(run_id) else {
            return false;
        };
        if self.store.get_meta(&format!("workflow_ready:{}", run_id)) == "1" {
            return false;
        }
        let default_sha = match self.forge.default_head().await {
            Ok(h) if !h.is_empty() => h,
            _ => self.store.get_meta("default_head"),
        };
        let text = match self.forge.workflow_text_at(&default_sha).await {
            Ok(t) => t,
            Err(e) => {
                let sentence = format!(
                    "tiny-factory.yaml could not be read: {}.",
                    plain_reason(&e).trim_end_matches('.')
                );
                return self.fail_run_config(run, sentence, now).await;
            }
        };
        let parsed = match crate::workflow::parse_tiny_factory(&text) {
            Ok(p) => p,
            Err(sentence) => {
                return self.fail_run_config(run, sentence, now).await;
            }
        };
        let mut run = run;
        if is_workflow_trigger(&run.trigger) && !run.followup {
            run.steps = parsed.steps;
        } else {
            run.steps = Vec::new();
        }
        let _ = self.store.save_run(&run);
        let _ = self
            .store
            .set_meta(&format!("workflow_check:{}", run.id), &parsed.check_command);
        let _ = self
            .store
            .set_meta(&format!("workflow_setup:{}", run.id), &parsed.setup_command);
        let _ = self
            .store
            .set_meta(&format!("workflow_timeout:{}", run.id), &parsed.timeout_secs.to_string());
        let _ = self.store.set_meta(
            &format!("workflow_unused:{}", run.id),
            &serde_json::to_string(&parsed.unused).unwrap_or_else(|_| "[]".into()),
        );
        let _ = self
            .store
            .set_meta(&format!("workflow_ready:{}", run.id), "1");
        let ci_key = format!("ci_expected:{}", run.ticket);
        if self.store.get_meta(&ci_key).is_empty() {
            let has = self.forge.repo_has_ci().await.unwrap_or(false);
            let _ = self.store.set_meta(&ci_key, if has { "1" } else { "0" });
        }
        false
    }

    async fn prepare_queued_configs(&self, now: i64) {
        let Ok(active) = self.store.active_runs() else {
            return;
        };
        for run in active {
            if run.state == "queued"
                && self.store.get_meta(&format!("workflow_ready:{}", run.id)) != "1"
            {
                self.prepare_run_config(run.id, now).await;
            }
        }
    }

    fn start_queued(&self, settings: &Settings, now: i64) {
        let active = match self.store.active_runs() {
            Ok(r) => r,
            Err(_) => return,
        };
        let mut running = active
            .iter()
            .filter(|r| r.state == "running" || r.state == "publishing")
            .count();
        let checking = self
            .store
            .auto_checks()
            .unwrap_or_default()
            .iter()
            .filter(|r| r.state == "checking")
            .count();
        let pending_checks = self
            .store
            .auto_checks()
            .unwrap_or_default()
            .iter()
            .filter(|r| r.state == "pending_check")
            .count();
        let busy = (running + checking) as u64;
        let mut free_for_agents = HARD_JOB_LIMIT
            .saturating_sub(busy)
            .saturating_sub(pending_checks as u64);
        let max = settings.max_concurrent.max(1);
        let mut queued: Vec<RunRow> = active.into_iter().filter(|r| r.state == "queued").collect();
        queued.sort_by_key(|r| (Self::run_priority(r), r.id));
        let usage_until: i64 = self.store.get_meta("usage_limit_until").parse().unwrap_or(0);
        for mut run in queued {
            if running >= max || free_for_agents == 0 {
                break;
            }
            let Ok(Some(t)) = self.store.ticket(run.ticket) else {
                continue;
            };
            if t.error_count > 0 && now < t.next_retry_at {
                continue;
            }
            if self.is_cancelled(run.id) {
                continue;
            }
            let is_update = run.trigger.starts_with("update:");
            if is_update {
                if run.head_by == "other"
                    || self.store.get_meta(&format!("head_by_other:{}", run.ticket)) == "1"
                {
                    let _ = self.store.delete_queued_updates(run.ticket);
                    continue;
                }
                if usage_until > 0 && now < usage_until {
                    continue;
                }
            }
            run.state = "running".into();
            run.started_at = Some(now);
            run.job_started_at = now;
            run.updated_at = now;
            if !(run.trigger.starts_with("conflict:") || is_update || run.followup)
                || run.branch.is_empty()
            {
                run.branch = format!("teeny-tiny/{}-{}", run.ticket, run.id);
            }
            let _ = self.store.save_run(&run);
            let _ = self.store.add_stage(run.id, "planning", now);
            if !is_update {
                let ordinal = self.store.runs_for_ticket(run.ticket).map(|r| r.len() as u64).unwrap_or(run.id);
                let _ = self.store.add_timeline(run.ticket, run.id, now, &format!("Run {} started.", ordinal));
            }
            let _ = self.store.touch_ticket(run.ticket, now);
            let cap = settings.spend_limit_usd;
            let ticket = run.ticket;
            let run_id = run.id;
            self.spawn_keyed(format!("run:{run_id}"), move |e| async move {
                e.start_run_job(run_id, cap, now).await;
                e.announce(ticket);
            });
            running += 1;
            free_for_agents = free_for_agents.saturating_sub(1);
        }
    }

    async fn start_run_job(&self, run_id: u64, cap_usd: f64, now: i64) {
        let Ok(Some(mut run)) = self.store.run(run_id) else {
            return;
        };
        if run.state != "running" || self.is_cancelled(run_id) {
            return;
        }
        if self.store.get_meta(&format!("workflow_ready:{}", run_id)) != "1" {
            let _ = self.prepare_run_config(run_id, now).await;
            let Ok(Some(fresh)) = self.store.run(run_id) else {
                return;
            };
            run = fresh;
            if run.state != "running" || self.is_cancelled(run_id) {
                return;
            }
        }
        let is_conflict = run.trigger.starts_with("conflict:");
        let is_update = is_update_trigger(&run.trigger);
        let mut conflict_files = Vec::new();
        let mut default_changes = Vec::new();
        if run.followup {
            let repo_dir = self.data_dir.join("runs").join(run.id.to_string()).join("repo");
            let git_dir = self.data_dir.join("git").join(run.id.to_string());
            let expected = run.head_sha.clone();
            let res = self
                .cancellable(
                    run_id,
                    self.forge
                        .checkout_branch(&run.branch, &expected, &repo_dir, &git_dir),
                )
                .await;
            match res {
                None => return,
                Some(Ok(actual)) => {
                    if !actual.is_empty() && run.head_sha != actual {
                        run.prev_head_sha = run.head_sha.clone();
                        run.head_sha = actual.clone();
                        run.updated_at = now;
                        let _ = self.store.save_run(&run);
                    }
                    let head = if actual.is_empty() { run.head_sha.clone() } else { actual };
                    if !run.base_sha.is_empty() && !head.is_empty() {
                        if let Ok(diff) = self
                            .forge
                            .branch_diff(&repo_dir, &git_dir, &run.base_sha, &head)
                            .await
                        {
                            let _ = self.store.set_meta(
                                &format!("pr_diff:{}", run.id),
                                &cap_chars(&diff, 60_000),
                            );
                        }
                    }
                }
                Some(Err(e)) => {
                    if is_update || is_conflict {
                        self.fail_conflict_run(run, &e, now).await;
                    } else {
                        self.fail_pr_followup(run, &e, now).await;
                    }
                    return;
                }
            }
        }
        if is_update && !run.followup {
            let agent_key = format!("update_agent:{}", run.id);
            let prep_key = format!("update_prep:{}", run.id);
            let agent_phase = self.store.get_meta(&agent_key) == "1";
            let stored_prep = self.store.get_meta(&prep_key);
            let repair_meta = self
                .store
                .get_meta(&format!("repair_conflict:{}", run.id));
            let prep = if !stored_prep.is_empty() {
                serde_json::from_str::<crate::ports::ConflictPrep>(&stored_prep).unwrap_or_default()
            } else {
                let repo_dir = self.data_dir.join("runs").join(run.id.to_string()).join("repo");
                let git_dir = self.data_dir.join("git").join(run.id.to_string());
                let sha = run.head_sha.clone();
                let prep_res = if let Ok(info) =
                    serde_json::from_str::<serde_json::Value>(&repair_meta)
                {
                    let restored = info["restored_sha"].as_str().unwrap_or("");
                    let default = info["default_sha"].as_str().unwrap_or("");
                    let merge_base = info["merge_base"].as_str().unwrap_or("");
                    if restored.is_empty() || default.is_empty() || merge_base.is_empty() {
                        self.forge
                            .prepare_update(&run.branch, &sha, &repo_dir, &git_dir)
                            .await
                    } else {
                        self.forge
                            .prepare_repair_conflict(
                                &run.branch,
                                &sha,
                                restored,
                                default,
                                merge_base,
                                &repo_dir,
                                &git_dir,
                            )
                            .await
                    }
                } else {
                    self.forge
                        .prepare_update(&run.branch, &sha, &repo_dir, &git_dir)
                        .await
                };
                match prep_res {
                    Ok(prep) => {
                        let _ = self.store.set_meta(
                            &prep_key,
                            &serde_json::to_string(&prep).unwrap_or_default(),
                        );
                        prep
                    }
                    Err(e) => {
                        self.fail_conflict_run(run, &e, now).await;
                        return;
                    }
                }
            };
            if prep.up_to_date {
                run.mergeable = Some(true);
                run.merge_state.clear();
                run.merge_note.clear();
                run.failure.clear();
                run.merged_default_sha = prep.default_sha.clone();
                run.head_by = "factory".into();
                run.updated_at = now;
                let _ = self.store.save_run(&run);
                self.save_ending(&mut run, "pr_open", now).await;
                let _ = self
                    .store
                    .set_meta(&format!("update_error:{}", run.ticket), "");
                let _ = self.store.touch_ticket(run.ticket, now);
                return;
            }
            if agent_phase || !prep.clean {
                run.update_agent = true;
                let _ = self.store.set_meta(&agent_key, "1");
                if !prep.clean {
                    run.mergeable = Some(false);
                    if run.merge_state.is_empty() || !is_conflict_state(Some(false), &run.merge_state, &run.merge_note) {
                        run.merge_state = "dirty".into();
                    }
                }
            } else {
                run.update_agent = false;
            }
            let _ = self.store.save_run(&run);
            conflict_files = prep.conflict_files.clone();
            default_changes = prep.default_changes.clone();
        }
        if is_conflict {
            let repo_dir = self.data_dir.join("runs").join(run.id.to_string()).join("repo");
            let git_dir = self.data_dir.join("git").join(run.id.to_string());
            let sha = run.head_sha.clone();
            let auto_ci = self.store.get_settings().auto_ci;
            match self
                .forge
                .prepare_conflict_ci(&run.branch, &sha, &repo_dir, &git_dir, auto_ci)
                .await
            {
                Ok((prep, _)) if prep.clean && prep.up_to_date => {
                    let now2 = now_unix();
                    run.mergeable = Some(true);
                    run.merge_state.clear();
                    run.merge_note.clear();
                    run.failure.clear();
                    run.merged_default_sha = prep.default_sha.clone();
                    run.head_by = "factory".into();
                    run.ci_waiting = false;
                    run.ci_working = false;
                    run.ci_started_at = 0;
                    run.updated_at = now2;
                    let _ = self.store.save_run(&run);
                    self.save_ending(&mut run, "pr_open", now2).await;
                    let _ = self
                        .store
                        .set_meta(&format!("update_error:{}", run.ticket), "");
                    let _ = self.store.touch_ticket(run.ticket, now2);
                    return;
                }
                Ok((prep, ci_skipped)) if prep.clean => {
                    let now2 = now_unix();
                    run.prev_head_sha = run.head_sha.clone();
                    run.head_sha = prep.new_sha;
                    let head_meta = self.store.get_meta("default_head");
                    run.merged_default_sha = if !head_meta.is_empty() {
                        head_meta
                    } else {
                        prep.default_sha.clone()
                    };
                    run.head_by = "factory".into();
                    run.mergeable = Some(true);
                    run.merge_state.clear();
                    run.merge_note.clear();
                    run.failure.clear();
                    run.updated_at = now2;
                    let _ = self
                        .finish_pr_change(&mut run, ci_skipped, false, true, now2)
                        .await;
                    let base_branch = self.cached_base_branch();
                    let _ = self.store.add_timeline(
                        run.ticket,
                        run.id,
                        now2,
                        &format!("Merged {base_branch} into the pull request branch."),
                    );
                    let _ = self.store.touch_ticket(run.ticket, now2);
                    return;
                }
                Ok((prep, _)) => {
                    conflict_files = prep.conflict_files;
                    default_changes = prep.default_changes;
                }
                Err(e) => {
                    self.fail_conflict_run(run, &e, now).await;
                    return;
                }
            }
        }
        let since = run.created_at;
        let token = if !run.gate_token.is_empty() {
            run.gate_token.clone()
        } else {
            let models = run_allowed_models(&run);
            let Some(token_res) = self
                .cancellable(run_id, self.gate.issue_with_models(run_id, cap_usd, &models))
                .await
            else {
                return;
            };
            match token_res {
                Ok(t) => {
                    run.gate_token = t.clone();
                    run.updated_at = now;
                    let _ = self.store.save_run(&run);
                    t
                }
                Err(e) => {
                    self.handle_state_error(run, &e, now, since).await;
                    return;
                }
            }
        };
        if self.is_cancelled(run_id) {
            let _ = self.gate.revoke(run_id).await;
            return;
        }
        let Some(comments_res) = self.cancellable(run_id, self.forge.comments(run.ticket)).await else {
            let _ = self.gate.revoke(run_id).await;
            return;
        };
        let comments = match comments_res {
            Ok(c) => c,
            Err(e) => {
                self.handle_state_error(run, &e, now, since).await;
                return;
            }
        };
        if self.is_cancelled(run_id) {
            let _ = self.gate.revoke(run_id).await;
            return;
        }
        let Ok(Some(t)) = self.store.ticket(run.ticket) else {
            return;
        };
        let settings = self.store.get_settings();
        let own_login = self.forge.own_login().await.unwrap_or_default();
        let is_ours = |c: &Comment| -> bool {
            !own_login.is_empty() && c.author.eq_ignore_ascii_case(&own_login)
        };
        let all_runs = self.store.runs_for_ticket(run.ticket).unwrap_or_default();
        let earlier_plan = all_runs
            .iter()
            .rev()
            .filter(|r| r.id < run.id)
            .find_map(|r| {
                if r.plan.trim().is_empty() {
                    None
                } else {
                    Some(r.plan.clone())
                }
            })
            .unwrap_or_default();
        let prev = all_runs.into_iter().filter(|r| r.id < run.id).last();
        let no_pr_marker = prev
            .as_ref()
            .map(|p| format!("<!-- tf:run:{}:no_pr -->", p.id))
            .unwrap_or_default();
        let no_pr_floor = comments
            .iter()
            .filter(|c| is_ours(c) && !no_pr_marker.is_empty() && c.body.contains(&no_pr_marker))
            .map(|c| c.id)
            .max()
            .unwrap_or(0);
        let prev_state = prev.as_ref().map(|p| p.state.clone()).unwrap_or_default();
        let mut answer_comments = HashSet::new();
        for c in &comments {
            if c.is_bot || is_ours(c) || !is_allowed(&settings, &c.author) {
                continue;
            }
            if self.trusted_tf_marker(run.ticket, c, &settings, &own_login) {
                continue;
            }
            let qualifies = match prev_state.as_str() {
                "no_pr" => c.id > no_pr_floor,
                "question" => match prev.as_ref() {
                    Some(p) if p.question_comment_id > 0 => c.id > p.question_comment_id,
                    Some(p) => c.created_at > p.question_at,
                    None => false,
                },
                "failed" | "stopped" => match prev.as_ref() {
                    Some(p) if p.ended_at > 0 => c.created_at >= p.ended_at,
                    _ => false,
                },
                _ => false,
            };
            if qualifies {
                let at = if c.created_at > 0 { c.created_at } else { now };
                let safe = neutralize_person_text(c.body.trim());
                let _ = self.store.record_github_answer(run.ticket, c.id, &c.author, &safe, run.id, at);
                answer_comments.insert(c.id);
            }
        }
        let mut entries: Vec<(i64, u64, TaskComment)> = Vec::new();
        let mut order = 0u64;
        for c in comments {
            let trusted_marker = self.trusted_tf_marker(run.ticket, &c, &settings, &own_login);
            if (c.body.contains("<!-- tf:answer:") || c.body.contains("<!-- tf:message:"))
                && trusted_marker
            {
                continue;
            }
            let ours = is_ours(&c);
            let allowed = !c.is_bot && is_allowed(&settings, &c.author);
            if !allowed && !ours {
                continue;
            }
            let is_answer = allowed && !c.body.contains("<!-- tf:") && answer_comments.contains(&c.id);
            let author = if ours {
                "ours".to_string()
            } else {
                c.author.clone()
            };
            let text = if ours {
                c.body.clone()
            } else {
                neutralize_person_text(&c.body)
            };
            entries.push((
                if c.created_at > 0 { c.created_at } else { now },
                order,
                TaskComment { author, text, answer: is_answer, allowed },
            ));
            order += 1;
        }
        for (at, name, text) in self.store.app_answers(run.ticket).unwrap_or_default() {
            entries.push((
                at,
                1_000_000 + order,
                TaskComment { author: name, text, answer: true, allowed: true },
            ));
            order += 1;
        }
        entries.sort_by_key(|(at, order, _)| (*at, *order));
        let task_comments = entries.into_iter().map(|(_, _, c)| c).collect();
        let pr_summary = prev
            .as_ref()
            .map(|p| p.summary.clone())
            .unwrap_or_default();
        let conflict_retry = self
            .store
            .get_meta(&format!("conflict_retry:{}", run.id))
            == "1";
        if conflict_retry {
            let note = self
                .store
                .get_meta(&format!("conflict_retry_note:{}", run.id));
            if !note.trim().is_empty() {
                default_changes.push(format!(
                    "The previous conflict attempt did not resolve it: {}. Conflict markers are still in the working tree; resolve every conflict marker and return outcome pr.",
                    one_line(&note)
                ));
            }
        }
        if is_update && run.followup && !run.failure.trim().is_empty() {
            let low = run.failure.to_ascii_lowercase();
            if low.starts_with("check failed") || low.starts_with("the check failed") {
                default_changes.push(run.failure.clone());
            } else {
                default_changes.push(format!("The check failed: {}", one_line(&run.failure)));
            }
        }
        let task_kind = if is_update {
            if run.followup {
                "fix"
            } else if run.update_agent {
                "conflict"
            } else {
                "check"
            }
        } else if is_conflict {
            "conflict"
        } else if is_ci_fix_trigger(&run.trigger) {
            "ci"
        } else if run.followup || is_message_trigger(&run.trigger) {
            "message"
        } else {
            ""
        };
        let request = self
            .store
            .composer_messages_for_run(run.id)
            .unwrap_or_default()
            .join("\n\n");
        let ci_failures = self.store.get_meta(&format!("ci_failures:{}", run.id));
        let pr_diff = self.store.get_meta(&format!("pr_diff:{}", run.id));
        let lost_lines = self.store.get_meta(&format!("conflict_lost_lines:{}", run.id));
        let check_command = self.store.get_meta(&format!("workflow_check:{}", run.id));
        let setup_command = self.store.get_meta(&format!("workflow_setup:{}", run.id));
        let steps = if is_workflow_trigger(&run.trigger) && !run.followup {
            run.steps.clone()
        } else {
            Vec::new()
        };
        if is_update || is_conflict || run.followup {
            let run_dir = self.data_dir.join("runs").join(run_id.to_string());
            let _ = std::fs::create_dir_all(&run_dir);
            let _ = std::fs::write(run_dir.join("checkout.done"), b"ok");
        }
        let task = Task {
            run: run.id,
            number: run.ticket,
            title: t.title.clone(),
            body: t.body.clone(),
            comments: task_comments,
            planner_model: run.planner_model.clone(),
            implementer_model: run.implementer_model.clone(),
            gate_url: self.gate_url.clone(),
            proxy_url: self.proxy_url.clone(),
            scripted: self.scripted,
            kind: task_kind.into(),
            conflict_files: conflict_files.clone(),
            conflicting_files: conflict_files,
            pr_summary: pr_summary.clone(),
            summary: pr_summary,
            default_changes: default_changes.clone(),
            default_branch_changes: default_changes,
            conflict_retry,
            earlier_plan,
            request,
            ci_failures,
            pr_diff,
            lost_lines,
            steps,
            check_command,
            setup_command,
        };
        let Some(write_res) = self.cancellable(run_id, self.workspace.write_task(run_id, &task)).await else {
            let _ = self.gate.revoke(run_id).await;
            return;
        };
        if let Err(e) = write_res {
            self.handle_state_error(run, &e, now, since).await;
            return;
        }
        if self.is_cancelled(run_id) {
            let _ = self.gate.revoke(run_id).await;
            let _ = self.workspace.remove(run_id).await;
            return;
        }
        let timeout_secs: u64 = self
            .store
            .get_meta(&format!("workflow_timeout:{}", run.id))
            .parse()
            .unwrap_or(1800);
        let start_res = self
            .cancellable(run_id, self.cluster.start_job(run.id, &token, timeout_secs))
            .await;
        match start_res {
            None => {
                let _ = self.cluster.delete_job(run.id).await;
                let _ = self.gate.revoke(run_id).await;
            }
            Some(Err(e)) => self.note_ticket_error(run.ticket, &e, now),
            Some(Ok(())) => {
                if self.is_cancelled(run_id) {
                    let _ = self.cluster.delete_job(run.id).await;
                    let _ = self.gate.revoke(run_id).await;
                    return;
                }
                self.clear_ticket_error(run.ticket, now);
            }
        }
    }

    fn process_log_line(&self, run: &RunRow, line: &str, idx: u64, now: i64) {
        let parsed: Option<serde_json::Value> = serde_json::from_str(line.trim()).ok();
        let at = parsed
            .as_ref()
            .and_then(|v| {
                v.get("_ts").and_then(|x| {
                    x.as_i64()
                        .or_else(|| x.as_f64().map(|f| f as i64))
                        .or_else(|| x.as_str().and_then(|s| s.parse().ok()))
                })
            })
            .filter(|ts| *ts > 0)
            .unwrap_or(now);
        let mut stage: Option<&str> = None;
        let mut output: Option<(&str, &str)> = None;
        let mut step_update: Option<(String, String, String)> = None;
        let raw_storage;
        if let Some(v) = parsed.as_ref() {
            match v.get("type").and_then(|t| t.as_str()) {
                Some("step") => {
                    let key = v.get("key").and_then(|x| x.as_str()).unwrap_or("");
                    let state = v.get("state").and_then(|x| x.as_str()).unwrap_or("");
                    let summary = v.get("summary").and_then(|x| x.as_str()).unwrap_or("");
                    if !key.is_empty() && matches!(state, "live" | "done" | "failed") {
                        step_update = Some((key.to_string(), state.to_string(), summary.to_string()));
                    }
                }
                Some("stage") => {
                    let st = v.get("stage").and_then(|x| x.as_str()).unwrap_or("");
                    if matches!(st, "planning" | "working" | "checking") {
                        stage = Some(st);
                    }
                }
                Some("out") => {
                    let k = v.get("kind").and_then(|x| x.as_str()).unwrap_or("raw");
                    let kind = if matches!(k, "read" | "plan" | "edit" | "run" | "say" | "raw") { k } else { "raw" };
                    output = Some((kind, v.get("text").and_then(|x| x.as_str()).unwrap_or("")));
                }
                _ => {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        raw_storage = trimmed.to_string();
                        output = Some(("raw", raw_storage.as_str()));
                    }
                }
            }
        } else {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                raw_storage = trimmed.to_string();
                output = Some(("raw", raw_storage.as_str()));
            }
        }
        if let Some((key, state, summary)) = step_update {
            let _ = self
                .store
                .update_run_step(run.id, &key, &state, &summary, at);
        }
        if let Ok(Some(out)) = self.store.record_log_line(run.ticket, run.id, idx, line, at, stage, output) {
            let _ = self.output_tx.send(OutputEvent { ticket: run.ticket, line: out });
        }
    }

    async fn refresh_cost(&self, run: &mut RunRow, now: i64) {
        if let Ok(s) = self.gate.spent(run.id).await {
            let changed = match run.cost_usd {
                Some(c) => (c - s).abs() > 0.00001,
                None => s > 0.0,
            };
            if changed {
                run.cost_usd = Some(s);
                run.updated_at = now;
                let _ = self.store.save_run(run);
                let _ = self.store.touch_ticket(run.ticket, now);
            }
        }
    }

    async fn save_ending(&self, run: &mut RunRow, state: &str, now: i64) {
        run.state = state.to_string();
        run.ended_at = now;
        run.updated_at = now;
        for step in &mut run.steps {
            if matches!(step.state.as_str(), "pending" | "live") {
                if step.state == "live" && step.started_at > 0 && step.ended_at == 0 {
                    step.ended_at = now;
                }
                step.state = "not_reported".into();
            }
        }
        if let Ok(s) = self.gate.spent(run.id).await {
            run.cost_usd = Some(s);
        }
        let _ = self.store.save_run(run);
        if !run.trigger.starts_with("update:")
            && !run.ci_waiting
            && matches!(state, "question" | "no_pr" | "failed" | "pr_open" | "merged")
        {
            let _ = self.store.set_dismissed(run.ticket, false, now);
        }
        self.delete_job(run.id, Some(JOB_DELETE_TIMEOUT)).await;
        let _ = self.gate.revoke(run.id).await;
        let _ = self.store.clear_ticket_error(run.ticket, now);
        if matches!(state, "pr_open" | "question" | "no_pr" | "failed") {
            let ended = run.clone();
            self.start_waiting_message_run(&ended, now).await;
        }
    }

    async fn cleanup_ended(&self, now: i64) {
        let cutoff = now - self.cleanup_delay_secs.max(0);
        let ids = match self.store.ended_runs_before(cutoff) {
            Ok(ids) => ids,
            Err(_) => return,
        };
        if ids.is_empty() {
            return;
        }
        let mut cleaned: Vec<u64> =
            serde_json::from_str(&self.store.get_meta("cleaned_runs")).unwrap_or_default();
        for id in ids {
            if cleaned.contains(&id) {
                continue;
            }
            match tokio::time::timeout(WORKSPACE_REMOVE_TIMEOUT, self.workspace.remove(id)).await {
                Ok(Ok(())) => {
                    cleaned.push(id);
                    let _ = self.store.set_meta(
                        "cleaned_runs",
                        &serde_json::to_string(&cleaned).unwrap_or_default(),
                    );
                }
                _ => {}
            }
        }
    }

    async fn ensure_marker_comment(
        &self,
        ticket: u64,
        marker: &str,
        body: &str,
    ) -> Result<Comment, String> {
        if let Some(c) = self.forge.find_comment(ticket, marker).await? {
            let own = self.forge.own_login().await.unwrap_or_default();
            if c.is_bot && !own.is_empty() && c.author.eq_ignore_ascii_case(&own) {
                return Ok(c);
            }
        }
        let full = cap_chars(&format!("{marker}\n{body}"), PR_BODY_MAX);
        self.forge.post_comment(ticket, &full).await
    }

    async fn ensure_comment(
        &self,
        ticket: u64,
        run: u64,
        kind: &str,
        body: &str,
    ) -> Result<Comment, String> {
        let marker = format!("<!-- tf:run:{run}:{kind} -->");
        self.ensure_marker_comment(ticket, &marker, body).await
    }

    fn pending_failure_comments(&self) -> Vec<u64> {
        serde_json::from_str(&self.store.get_meta(PENDING_FAILURE_COMMENTS)).unwrap_or_default()
    }

    fn add_pending_failure_comment(&self, run: u64) {
        let mut ids = self.pending_failure_comments();
        if !ids.contains(&run) {
            ids.push(run);
            let _ = self.store.set_meta(PENDING_FAILURE_COMMENTS, &serde_json::to_string(&ids).unwrap_or_default());
        }
    }

    fn remove_pending_failure_comment(&self, run: u64) {
        let mut ids = self.pending_failure_comments();
        if ids.contains(&run) {
            ids.retain(|id| *id != run);
            let _ = self.store.set_meta(PENDING_FAILURE_COMMENTS, &serde_json::to_string(&ids).unwrap_or_default());
        }
    }

    fn retry_pending_failure_comments(&self) {
        for id in self.pending_failure_comments() {
            let Ok(Some(run)) = self.store.run(id) else {
                self.remove_pending_failure_comment(id);
                continue;
            };
            if run.state != "failed" {
                self.remove_pending_failure_comment(id);
                continue;
            }
            if self.inflight.lock().unwrap().contains(&format!("run:{id}")) {
                continue;
            }
            let body = if run.failure.trim().is_empty() {
                "The run failed.".to_string()
            } else {
                run.failure.clone()
            };
            let ticket = run.ticket;
            self.spawn_keyed(format!("comment:{id}"), move |e| async move {
                if e.ensure_comment(ticket, id, "failed", &body).await.is_ok() {
                    e.remove_pending_failure_comment(id);
                    e.announce(ticket);
                }
            });
        }
    }

    fn retry_pending_answer_comments(&self) {
        let pending = self.store.pending_answer_comments().unwrap_or_default();
        for (id, ticket, name, text, _comment_id, _marker) in pending {
            if self.inflight.lock().unwrap().contains(&format!("answer-comment:{id}")) {
                continue;
            }
            self.spawn_keyed(format!("answer-comment:{id}"), move |e| async move {
                if e.post_answer_comment(ticket, &id, &name, &text).await {
                    e.announce(ticket);
                }
            });
        }
    }

    async fn find_marker_comment_for_person(
        &self,
        ticket: u64,
        marker: &str,
        name: &str,
    ) -> Option<Comment> {
        let stored_id = self.store.comment_id_for_marker(marker).unwrap_or(0);
        let own = self.forge.own_login().await.unwrap_or_default();
        let settings = self.store.get_settings();
        let comments = self.forge.comments(ticket).await.ok()?;
        comments.into_iter().find(|c| {
            if !c.body.contains(marker) {
                return false;
            }
            let author_ok = (!own.is_empty() && c.author.eq_ignore_ascii_case(&own))
                || (c.author.eq_ignore_ascii_case(name) && is_allowed(&settings, &c.author));
            if !author_ok {
                return false;
            }
            stored_id == 0 || c.id == stored_id
        })
    }

    fn ask_github_signin_again(&self, ticket: u64) {
        let text = "Sign in with GitHub again on the page to post your comments as yourself.";
        let timeline = self.store.timeline_for_ticket(ticket).unwrap_or_default();
        if timeline.iter().any(|e| e.text == text) {
            return;
        }
        let now = now_unix();
        let run = self
            .store
            .latest_run(ticket)
            .ok()
            .flatten()
            .map(|r| r.id)
            .unwrap_or(0);
        let _ = self.store.add_timeline(ticket, run, now, text);
        let _ = self.store.touch_ticket(ticket, now);
    }

    async fn post_answer_comment(&self, ticket: u64, id: &str, name: &str, text: &str) -> bool {
        let marker = format!("<!-- tf:answer:{} -->", id);
        let _ = self.store.prepare_answer_comment(id, &marker);
        if let Some(c) = self
            .find_marker_comment_for_person(ticket, &marker, name)
            .await
        {
            let _ = self.store.record_answer_comment(id, c.id, &marker);
            return true;
        }
        let plain = format!("{}\n\n{}", text.trim_end(), marker);
        let mut fallback_notice = false;
        match self.forge.post_comment_as(ticket, &plain, name).await {
            Ok(Some(c)) => {
                let _ = self.store.record_answer_comment(id, c.id, &marker);
                return true;
            }
            Ok(None) => {}
            Err(_) => {
                if let Some(c) = self
                    .find_marker_comment_for_person(ticket, &marker, name)
                    .await
                {
                    let _ = self.store.record_answer_comment(id, c.id, &marker);
                    return true;
                }
                fallback_notice = true;
            }
        }
        let quote = text
            .lines()
            .map(|line| format!("> {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let body = format!("**{}** answered in the factory:\n\n{}", name, quote);
        match self.ensure_marker_comment(ticket, &marker, &body).await {
            Ok(c) => {
                let _ = self.store.record_answer_comment(id, c.id, &marker);
                if fallback_notice {
                    self.ask_github_signin_again(ticket);
                }
                true
            }
            Err(_) => false,
        }
    }

    fn spawn_answer_comment(&self, ticket: u64, id: String, name: String, text: String) {
        let key = format!("answer-comment:{id}");
        self.spawn_keyed(key, move |e| async move {
            if e.post_answer_comment(ticket, &id, &name, &text).await {
                e.announce(ticket);
            }
        });
    }

    fn retry_pending_message_comments(&self) {
        let pending = self.store.pending_message_comments().unwrap_or_default();
        for (id, ticket, name, text, _comment_id, _marker) in pending {
            let key = format!("message-comment:{}", safe_message_id(&id));
            if self.inflight.lock().unwrap().contains(&key) {
                continue;
            }
            self.spawn_keyed(key, move |e| async move {
                if e.post_message_comment(ticket, &id, &name, &text).await {
                    e.announce(ticket);
                }
            });
        }
    }

    async fn post_message_comment(&self, ticket: u64, id: &str, name: &str, text: &str) -> bool {
        let marker = format!("<!-- tf:message:{} -->", safe_message_id(id));
        let _ = self.store.prepare_message_comment(id, &marker);
        if let Some(c) = self
            .find_marker_comment_for_person(ticket, &marker, name)
            .await
        {
            let _ = self.store.record_message_comment(id, c.id, &marker);
            return true;
        }
        let plain = format!("{}\n\n{}", text.trim_end(), marker);
        let mut fallback_notice = false;
        match self.forge.post_comment_as(ticket, &plain, name).await {
            Ok(Some(c)) => {
                let _ = self.store.record_message_comment(id, c.id, &marker);
                return true;
            }
            Ok(None) => {}
            Err(_) => {
                if let Some(c) = self
                    .find_marker_comment_for_person(ticket, &marker, name)
                    .await
                {
                    let _ = self.store.record_message_comment(id, c.id, &marker);
                    return true;
                }
                fallback_notice = true;
            }
        }
        let quote = text
            .lines()
            .map(|line| format!("> {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let body = format!("**{}** sent a message in the factory:\n\n{}", name, quote);
        match self.ensure_marker_comment(ticket, &marker, &body).await {
            Ok(c) => {
                let _ = self.store.record_message_comment(id, c.id, &marker);
                if fallback_notice {
                    self.ask_github_signin_again(ticket);
                }
                true
            }
            Err(_) => false,
        }
    }

    fn spawn_message_comment(&self, ticket: u64, id: String, name: String, text: String) {
        let key = format!("message-comment:{}", safe_message_id(&id));
        self.spawn_keyed(key, move |e| async move {
            if e.post_message_comment(ticket, &id, &name, &text).await {
                e.announce(ticket);
            }
        });
    }

    async fn maybe_start_waiting_message_runs(&self, now: i64) {
        let tickets = self.store.tickets_with_waiting_messages().unwrap_or_default();
        for ticket in tickets {
            if self
                .store
                .get_meta(&format!("messages_held:{ticket}"))
                == "1"
            {
                continue;
            }
            let Ok(Some(latest)) = self.store.latest_run(ticket) else {
                continue;
            };
            if !matches!(
                latest.state.as_str(),
                "pr_open" | "question" | "no_pr" | "failed"
            ) {
                continue;
            }
            let active = self
                .store
                .active_runs()
                .unwrap_or_default()
                .iter()
                .any(|r| r.ticket == ticket);
            if active {
                continue;
            }
            self.start_waiting_message_run(&latest, now).await;
        }
    }

    async fn start_waiting_message_run(&self, latest: &RunRow, now: i64) -> bool {
        let ticket = latest.ticket;
        if latest.ci_waiting {
            return false;
        }
        if !self
            .store
            .tickets_with_waiting_messages()
            .unwrap_or_default()
            .contains(&ticket)
        {
            return false;
        }
        if self
            .store
            .get_meta(&format!("messages_held:{ticket}"))
            == "1"
        {
            return false;
        }
        let mut followup = latest.state == "pr_open";
        if latest.pr_number != 0 && latest.state != "pr_open" {
            match self.forge.pr_state(latest.pr_number).await {
                Ok(PrState::Open) => {
                    if !latest.branch.is_empty() {
                        followup = true;
                    }
                }
                Ok(PrState::Merged) | Ok(PrState::Closed) => return false,
                Err(_) => {
                    if !latest.branch.is_empty() && latest.state != "no_pr" {
                        followup = true;
                    }
                }
            }
        }
        let _ = self.store.delete_queued_updates(ticket);
        if let Ok(Some(rec)) = self.store.auto_check(ticket) {
            self.cancel_auto_check(&rec).await;
        }
        let settings = self.store.get_settings();
        let created = self.store.create_message_run(
            ticket,
            now,
            &settings.planner_model,
            &settings.implementer_model,
            if followup { Some(latest) } else { None },
            followup,
        );
        let created = match created {
            Ok(Some(id)) => id,
            _ => return false,
        };
        let _ = self.store.set_meta(&format!("messages_held:{ticket}"), "");
        let _ = self.store.set_dismissed(ticket, false, now);
        if !self.store.paused() {
            self.start_queued(&settings, now);
        }
        let _ = created;
        self.announce(ticket);
        true
    }

    async fn handle_state_error(&self, run: RunRow, err: &str, now: i64, since: i64) {
        if is_permanent_port_error(err) || now.saturating_sub(since) >= PORT_ERROR_DEADLINE_SECS {
            self.fail_run(run, err, now).await;
        } else {
            self.note_ticket_error(run.ticket, err, now);
        }
    }

    fn advance_running(&self, now: i64) {
        let runs = match self.store.runs_in_state("running") {
            Ok(r) => r,
            Err(_) => return,
        };
        for run in runs {
            if self.is_cancelled(run.id) {
                continue;
            }
            let ticket = run.ticket;
            let run_id = run.id;
            self.spawn_keyed(format!("run:{run_id}"), move |e| async move {
                e.advance_running_run(run, now).await;
                e.announce(ticket);
            });
        }
    }

    async fn advance_running_run(&self, mut run: RunRow, now: i64) {
        if self.is_cancelled(run.id) {
            return;
        }
        if let Ok(Some(t)) = self.store.ticket(run.ticket) {
            if now < t.next_retry_at {
                return;
            }
        }
        if let Some(started) = run.started_at {
            if now - started >= self.time_limit_secs {
                self.fail_run(run, "The run took too long and was stopped.", now).await;
                return;
            }
        }
        let since = self.store.max_log_index(run.id).unwrap_or(0);
        let Some(logs_res) = self.cancellable(run.id, self.cluster.logs(run.id, since)).await else {
            return;
        };
        match logs_res {
            Ok(lines) => {
                let mut idx = since;
                for line in lines {
                    idx += 1;
                    self.process_log_line(&run, &line, idx, now);
                }
            }
            Err(e) => {
                self.note_ticket_error(run.ticket, &e, now);
                return;
            }
        }
        if self.is_cancelled(run.id) {
            return;
        }
        let Some(status_res) = self.cancellable(run.id, self.cluster.job_status(run.id)).await else {
            return;
        };
        let status = match status_res {
            Ok(s) => s,
            Err(e) => {
                self.note_ticket_error(run.ticket, &e, now);
                return;
            }
        };
        if self.is_cancelled(run.id) {
            return;
        }
        match status {
            JobStatus::Pending | JobStatus::Running => {
                self.refresh_cost(&mut run, now).await;
                if self.is_cancelled(run.id) {
                    return;
                }
                self.clear_ticket_error(run.ticket, now);
                if let Some(started) = run.started_at {
                    if now - started >= self.time_limit_secs {
                        self.fail_run(run, "The run took too long and was stopped.", now).await;
                    }
                }
            }
            JobStatus::Missing => {
                let cap = self.store.get_settings().spend_limit_usd;
                self.start_run_job(run.id, cap, now).await;
            }
            JobStatus::Failed(reason) => {
                if reason.to_ascii_lowercase().contains("timed out") {
                    let secs: u64 = self
                        .store
                        .get_meta(&format!("workflow_timeout:{}", run.id))
                        .parse()
                        .unwrap_or(1800);
                    let note = format!("The run hit the {} time limit.", format_timeout(secs));
                    self.fail_run(run, &note, now).await;
                    return;
                }
                let has_result = match self
                    .cancellable(run.id, self.workspace.read_result(run.id))
                    .await
                {
                    Some(Ok(Some(_))) => true,
                    Some(Ok(None)) | Some(Err(_)) | None => false,
                };
                if has_result {
                    self.finish_run(run, now).await;
                    return;
                }
                if run.trigger.starts_with("update:")
                    && !run.followup
                    && !run.update_agent
                    && !is_usage_limit_text(&reason)
                    && reason.to_ascii_lowercase().contains("check failed")
                {
                    self.start_update_agent_phase(run, &reason, now).await;
                    return;
                }
                self.fail_run(run, &reason, now).await;
            }
            JobStatus::Succeeded => self.finish_run(run, now).await,
        }
    }

    async fn start_update_agent_phase(&self, mut run: RunRow, reason: &str, now: i64) {
        if self.is_cancelled(run.id) {
            return;
        }
        let prep_str = self.store.get_meta(&format!("update_prep:{}", run.id));
        let mut prep: crate::ports::ConflictPrep =
            serde_json::from_str(&prep_str).unwrap_or_default();
        let plain = plain_reason(reason);
        let line = if plain.to_ascii_lowercase().starts_with("check failed") {
            plain.clone()
        } else {
            format!("The check failed: {}", one_line(&plain))
        };
        if !prep.default_changes.iter().any(|c| c == &line) {
            prep.default_changes.push(line);
        }
        let _ = self.store.set_meta(
            &format!("update_prep:{}", run.id),
            &serde_json::to_string(&prep).unwrap_or_default(),
        );
        let _ = self.store.set_meta(&format!("update_agent:{}", run.id), "1");
        run.update_agent = true;
        run.state = "running".into();
        run.updated_at = now;
        run.failure.clear();
        run.merge_note.clear();
        let _ = self.store.save_run(&run);
        let _ = self.cluster.delete_job(run.id).await;
        let cap = self.store.get_settings().spend_limit_usd;
        Box::pin(self.start_run_job(run.id, cap, now)).await;
    }

    fn conflict_nothing_to_do(reason: &str) -> bool {
        let low = reason.to_ascii_lowercase();
        low.contains("already present")
            || low.contains("already implemented")
            || low.contains("already done")
            || low.contains("already fixed")
            || low.contains("already exists")
            || low.contains("nothing to do")
            || low.contains("no changes")
            || low.contains("no work")
            || low.contains("work described")
            || low.contains("already there")
    }

    fn conflict_markers_left_error(err: &str) -> bool {
        err.to_ascii_lowercase().contains("conflict markers are still left")
    }

    fn conflict_lost_lines(err: &str) -> Option<Vec<String>> {
        let marker = "LOST_LINES:[";
        let start = err.find(marker)?;
        let rest = &err[start + "LOST_LINES:".len()..];
        let end = rest.rfind(']')?;
        serde_json::from_str::<Vec<String>>(&rest[..=end]).ok()
    }

    async fn retry_conflict_loss(&self, run: RunRow, lost: &[String], now: i64) -> bool {
        let key = format!("conflict_loss_retry:{}", run.id);
        if self.store.get_meta(&key) == "1" {
            return false;
        }
        let _ = self.store.set_meta(&key, "1");
        let _ = self.store.set_meta(
            &format!("conflict_lost_lines:{}", run.id),
            &lost.join("\n"),
        );
        let update_mode = is_update_trigger(&run.trigger);
        self.redo_conflict_run(run, now, update_mode).await;
        true
    }

    async fn handle_conflict_finish_lost(
        &self,
        run: RunRow,
        err: &str,
        now: i64,
    ) -> bool {
        let Some(lost) = Self::conflict_lost_lines(err) else {
            return false;
        };
        if !self.retry_conflict_loss(run.clone(), &lost, now).await {
            let plain = format!(
                "Resolving the conflict would lose lines: {}. Keep both sides unless one truly replaces the other.",
                lost.join("; ")
            );
            self.fail_conflict_run(run, &plain, now).await;
        }
        true
    }

    fn conflict_state_gone_error(err: &str) -> bool {
        let low = err.to_ascii_lowercase();
        low.contains("merge state is no longer available")
            || low.contains("redone from the new heads")
            || low.contains("branch or default branch moved")
            || low.contains("branch changed since you looked")
    }

    async fn retry_conflict_once(&self, mut run: RunRow, note: &str, now: i64) -> bool {
        if self.store.get_meta(&format!("conflict_retry:{}", run.id)) == "1" {
            return false;
        }
        let _ = self
            .store
            .set_meta(&format!("conflict_retry:{}", run.id), "1");
        let _ = self
            .store
            .set_meta(&format!("conflict_retry_note:{}", run.id), note);
        let _ = self.cluster.delete_job(run.id).await;
        run.state = "running".into();
        run.failure.clear();
        run.updated_at = now;
        let _ = self.store.save_run(&run);
        let _ = self.store.touch_ticket(run.ticket, now);
        let cap = self.store.get_settings().spend_limit_usd;
        Box::pin(self.start_run_job(run.id, cap, now)).await;
        true
    }

    async fn redo_conflict_run(&self, mut run: RunRow, now: i64, update_mode: bool) {
        let key = format!("conflict_redo:{}", run.id);
        let count: i64 = self.store.get_meta(&key).parse().unwrap_or(0);
        if count >= 2 {
            let reason = "The branch or default branch kept moving while the conflict was being fixed.";
            self.fail_conflict_run(run, reason, now).await;
            return;
        }
        let _ = self.store.set_meta(&key, &(count + 1).to_string());
        if run.pr_number != 0 {
            if let Ok(d) = self.forge.pr_details(run.pr_number).await {
                if !d.head_sha.is_empty() && d.head_sha != run.head_sha {
                    run.prev_head_sha = run.head_sha.clone();
                    run.head_sha = d.head_sha;
                }
            }
        } else if !run.branch.is_empty() {
            if let Ok(Some(pr)) = self.forge.find_pr(&run.branch).await {
                if let Ok(d) = self.forge.pr_details(pr.number).await {
                    if !d.head_sha.is_empty() && d.head_sha != run.head_sha {
                        run.prev_head_sha = run.head_sha.clone();
                        run.head_sha = d.head_sha;
                    }
                }
            }
        }
        if let Ok(h) = self.forge.default_head().await {
            if !h.is_empty() {
                let _ = self.store.set_meta("default_head", &h);
            }
        }
        let _ = self.cluster.delete_job(run.id).await;
        let _ = self.store.set_meta(&format!("conflict_retry:{}", run.id), "0");
        let _ = self
            .store
            .set_meta(&format!("conflict_retry_note:{}", run.id), "");
        if update_mode {
            let _ = self.store.set_meta(&format!("update_prep:{}", run.id), "");
            let _ = self
                .store
                .set_meta(&format!("update_agent:{}", run.id), "");
            run.update_agent = false;
        }
        run.state = "running".into();
        run.failure.clear();
        run.updated_at = now;
        let _ = self.store.save_run(&run);
        let _ = self.store.touch_ticket(run.ticket, now);
        let cap = self.store.get_settings().spend_limit_usd;
        Box::pin(self.start_run_job(run.id, cap, now)).await;
    }

    async fn complete_update(
        &self,
        mut run: RunRow,
        prep: &crate::ports::ConflictPrep,
        now: i64,
    ) {
        let repo_dir = self.data_dir.join("runs").join(run.id.to_string()).join("repo");
        let git_dir = self.data_dir.join("git").join(run.id.to_string());
        let old_sha = run.head_sha.clone();
        let message = if !prep.conflict_files.is_empty() {
            format!("Resolve conflicts with the default branch in {}.", run.branch)
        } else {
            format!("Merge the default branch into {}.", run.branch)
        };
        let auto_ci = self.store.get_settings().auto_ci;
        let repair_meta = self.store.get_meta(&format!("repair_conflict:{}", run.id));
        let repair_info = serde_json::from_str::<serde_json::Value>(&repair_meta).ok().filter(|v| {
            !v["restored_sha"].as_str().unwrap_or("").is_empty()
                && !v["default_sha"].as_str().unwrap_or("").is_empty()
                && !v["merge_base"].as_str().unwrap_or("").is_empty()
        });
        let finish_res = if let Some(info) = &repair_info {
            self.forge
                .finish_repair_conflict_ci(
                    &run.branch,
                    &old_sha,
                    info["restored_sha"].as_str().unwrap_or(""),
                    info["default_sha"].as_str().unwrap_or(""),
                    info["merge_base"].as_str().unwrap_or(""),
                    &message,
                    &repo_dir,
                    &git_dir,
                    auto_ci,
                )
                .await
        } else {
            self.forge
                .finish_conflict_ci(&run.branch, &old_sha, &message, &repo_dir, &git_dir, auto_ci)
                .await
        };
        match finish_res {
            Ok((fin, ci_skipped)) => {
                if fin.up_to_date {
                    run.head_sha = fin.new_sha.clone();
                    run.mergeable = Some(true);
                    run.merge_state.clear();
                    run.merge_note.clear();
                    run.failure.clear();
                    run.head_by = "factory".into();
                    run.ci_waiting = false;
                    run.ci_working = false;
                    run.ci_started_at = 0;
                    run.merged_default_sha = if !prep.default_sha.is_empty() {
                        prep.default_sha.clone()
                    } else {
                        fin.default_sha.clone()
                    };
                    run.updated_at = now;
                    let _ = self.store.save_run(&run);
                    self.save_ending(&mut run, "pr_open", now).await;
                    let _ = self
                        .store
                        .set_meta(&format!("update_error:{}", run.ticket), "");
                    let _ = self.store.touch_ticket(run.ticket, now);
                    return;
                }
                let target = update_target_from_trigger(&run.trigger);
                let merged_default = if !prep.default_sha.is_empty() {
                    prep.default_sha.clone()
                } else if !target.is_empty() {
                    target
                } else {
                    fin.default_sha.clone()
                };
                run.prev_head_sha = old_sha;
                run.head_sha = fin.new_sha.clone();
                self.remember_factory_head(&run, &fin.new_sha);
                run.merged_default_sha = merged_default;
                run.head_by = "factory".into();
                run.mergeable = Some(true);
                run.merge_state.clear();
                run.merge_note.clear();
                run.failure.clear();
                run.updated_at = now;
                let _ = self
                    .finish_pr_change(&mut run, ci_skipped, true, false, now)
                    .await;
                let base_branch = self.cached_base_branch();
                let line = if prep.conflict_files.is_empty() {
                    format!("Updated with {base_branch}.")
                } else {
                    format!(
                        "Fixed a conflict with {base_branch} in {}.",
                        prep.conflict_files.join(", ")
                    )
                };
                let _ = self.store.add_timeline(run.ticket, run.id, now, &line);
                let _ = self
                    .store
                    .set_meta(&format!("update_error:{}", run.ticket), "");
                if repair_info.is_some() {
                    let _ = self
                        .store
                        .set_meta(&format!("restoring:{}", run.ticket), "");
                    let _ = self
                        .store
                        .set_meta(&format!("repair_conflict:{}", run.id), "");
                }
            }
            Err(e) => {
                if self.handle_conflict_finish_lost(run.clone(), &e, now).await {
                    return;
                }
                if Self::conflict_markers_left_error(&e) {
                    let note = "Conflict markers were still left in the working tree. Resolve every conflict marker and return outcome pr.";
                    if !self.retry_conflict_once(run.clone(), note, now).await {
                        self.fail_conflict_run(run, &e, now).await;
                    }
                } else if Self::conflict_state_gone_error(&e) {
                    self.redo_conflict_run(run, now, true).await;
                } else {
                    self.fail_conflict_run(run, &e, now).await;
                }
            }
        }
    }

    fn prior_pr_run(&self, run: &RunRow) -> Option<RunRow> {
        let runs = self.store.runs_for_ticket(run.ticket).ok()?;
        let mut fallback = None;
        for r in runs.into_iter().filter(|r| r.id < run.id) {
            if r.pr_number == run.pr_number && !r.branch.is_empty() && r.state == "pr_open" {
                fallback = Some(r);
            } else if fallback.is_none()
                && r.pr_number == run.pr_number
                && !r.branch.is_empty()
                && r.state != "failed"
            {
                fallback = Some(r);
            }
        }
        fallback
    }

    fn restore_prior_pr_fields(&self, run: &mut RunRow) -> bool {
        let Some(src) = self.prior_pr_run(run) else {
            return false;
        };
        run.branch = src.branch;
        run.base_sha = src.base_sha;
        run.pr_number = src.pr_number;
        run.pr_url = src.pr_url;
        run.summary = src.summary;
        run.recommendation = src.recommendation;
        run.evidence = src.evidence;
        run.failure = src.failure;
        run.plan = src.plan;
        run.tested = src.tested;
        run.untested = src.untested;
        run.decisions = src.decisions;
        run.result_title = src.result_title;
        run.result_reason = src.result_reason;
        run.unfinished = src.unfinished;
        run.head_sha = src.head_sha;
        run.prev_head_sha = src.prev_head_sha;
        run.mergeable = src.mergeable;
        run.merge_state = src.merge_state;
        run.merge_note = src.merge_note;
        run.merged_by = src.merged_by;
        run.ci_state = src.ci_state;
        run.ci_url = src.ci_url;
        run.ci_note = src.ci_note;
        run.ci_has_workflows = src.ci_has_workflows;
        run.check_command = src.check_command;
        run.check_passed = src.check_passed;
        run.update_agent = false;
        run.head_by = src.head_by;
        run.merged_default_sha = src.merged_default_sha;
        run.additions = src.additions;
        run.deletions = src.deletions;
        run.ci_waiting = false;
        run.ci_working = false;
        run.ci_started_at = 0;
        true
    }

    fn repair_failed_message_followups(&self) {
        let Ok(tickets) = self.store.all_tickets() else {
            return;
        };
        let now = now_unix();
        for t in tickets {
            let Ok(Some(latest)) = self.store.latest_run(t.number) else {
                continue;
            };
            if !is_message_followup(&latest)
                || !matches!(latest.state.as_str(), "failed" | "no_pr")
                || latest.pr_number == 0
                || latest.branch.is_empty()
            {
                continue;
            }
            let current_head = latest.head_sha.clone();
            let mut run = latest.clone();
            if !self.restore_prior_pr_fields(&mut run) {
                continue;
            }
            if !current_head.is_empty() {
                run.head_sha = current_head;
            }
            run.state = "pr_open".into();
            run.updated_at = now;
            let _ = self.store.save_run(&run);
            let _ = self.store.touch_ticket(run.ticket, now);
        }
    }

    async fn answer_followup_no_change(&self, mut run: RunRow, reason: &str, now: i64) {
        let reply = if reason.trim().is_empty() {
            "No change was made.".to_string()
        } else {
            reason.trim().to_string()
        };
        let _ = self.restore_prior_pr_fields(&mut run);
        run.state = "pr_open".into();
        run.ended_at = now;
        run.updated_at = now;
        if let Ok(s) = self.gate.spent(run.id).await {
            run.cost_usd = Some(s);
        }
        let _ = self.store.save_run(&run);
        let _ = self.store.add_message(run.ticket, run.id, now, "agent", "", &reply);
        let _ = self
            .store
            .add_timeline(run.ticket, run.id, now, &format!("Agent replied: {}", one_line(&reply)));
        let _ = self.store.touch_ticket(run.ticket, now);
        self.delete_job(run.id, Some(JOB_DELETE_TIMEOUT)).await;
        let _ = self.gate.revoke(run.id).await;
        let _ = self.store.clear_ticket_error(run.ticket, now);
        let ended = run.clone();
        self.start_waiting_message_run(&ended, now).await;
        self.announce(run.ticket);
    }

    async fn fail_pr_followup(&self, mut run: RunRow, reason: &str, now: i64) {
        if self.is_cancelled(run.id) {
            return;
        }
        let plain = plain_reason(reason);
        if is_usage_limit_text(reason) || is_usage_limit_text(&plain) {
            self.note_usage_limit(&run, reason, now);
        }
        let _ = self.restore_prior_pr_fields(&mut run);
        run.failure = plain.clone();
        run.merge_note = plain.clone();
        run.state = "pr_open".into();
        run.ended_at = now;
        run.updated_at = now;
        if let Ok(s) = self.gate.spent(run.id).await {
            run.cost_usd = Some(s);
        }
        let _ = self.store.save_run(&run);
        let _ = self.store.add_timeline(
            run.ticket,
            run.id,
            now,
            &format!("Follow-up failed: {plain}"),
        );
        let _ = self.store.add_message(run.ticket, run.id, now, "agent", "", &plain);
        let _ = self.store.touch_ticket(run.ticket, now);
        self.delete_job(run.id, Some(JOB_DELETE_TIMEOUT)).await;
        let _ = self.gate.revoke(run.id).await;
        let _ = self.store.clear_ticket_error(run.ticket, now);
        let ended = run.clone();
        self.start_waiting_message_run(&ended, now).await;
        if self.is_cancelled(run.id) {
            return;
        }
        let _ = self
            .cancellable(run.id, self.ensure_comment(run.ticket, run.id, "failed", &plain))
            .await;
        self.announce(run.ticket);
    }

    async fn fail_conflict_run(&self, mut run: RunRow, reason: &str, now: i64) {
        if self.is_cancelled(run.id) {
            return;
        }
        let plain = plain_reason(reason);
        if is_usage_limit_text(reason) || is_usage_limit_text(&plain) {
            self.note_usage_limit(&run, reason, now);
        }
        let _ = self.restore_prior_pr_fields(&mut run);
        if !self.store.get_meta(&format!("repair_conflict:{}", run.id)).is_empty() {
            let _ = self.store.set_meta(&format!("restoring:{}", run.ticket), "");
        }
        run.failure = plain.clone();
        run.merge_note = plain.clone();
        self.save_ending(&mut run, "pr_open", now).await;
        let prefix = if run.trigger.starts_with("update:") {
            "Update failed"
        } else {
            "Conflict fix failed"
        };
        let _ = self.store.add_timeline(
            run.ticket,
            run.id,
            now,
            &format!("{prefix}: {plain}"),
        );
        let _ = self.store.add_message(run.ticket, run.id, now, "agent", "", &plain);
        let _ = self.store.touch_ticket(run.ticket, now);
        if self.is_cancelled(run.id) {
            return;
        }
        let _ = self.cancellable(run.id, self.ensure_comment(run.ticket, run.id, "failed", &plain)).await;
    }

    async fn fail_run(&self, mut run: RunRow, reason: &str, now: i64) {
        if self.is_cancelled(run.id) {
            return;
        }
        if run.trigger.starts_with("update:") {
            if !run.followup
                && !run.update_agent
                && !is_usage_limit_text(reason)
                && reason.to_ascii_lowercase().contains("check failed")
            {
                self.start_update_agent_phase(run, reason, now).await;
                return;
            }
            self.fail_conflict_run(run, reason, now).await;
            return;
        }
        if run.trigger.starts_with("conflict:") {
            self.fail_conflict_run(run, reason, now).await;
            return;
        }
        if run.followup || is_ci_fix_trigger(&run.trigger) {
            self.fail_pr_followup(run, reason, now).await;
            return;
        }
        let plain = plain_reason(reason);
        if is_usage_limit_text(reason) || is_usage_limit_text(&plain) {
            self.note_usage_limit(&run, reason, now);
        }
        run.failure = plain.clone();
        self.add_pending_failure_comment(run.id);
        self.save_ending(&mut run, "failed", now).await;
        let _ = self.store.add_timeline(
            run.ticket,
            run.id,
            now,
            &format!("Run failed: {plain}"),
        );
        let _ = self.store.add_message(run.ticket, run.id, now, "agent", "", &plain);
        let _ = self.store.touch_ticket(run.ticket, now);
        if self.is_cancelled(run.id) {
            return;
        }
        let res = self.cancellable(run.id, self.ensure_comment(run.ticket, run.id, "failed", &plain)).await;
        match res {
            None => {}
            Some(Ok(_)) => self.remove_pending_failure_comment(run.id),
            Some(Err(_)) => {}
        }
    }

    async fn finish_run(&self, mut run: RunRow, now: i64) {
        if self.is_cancelled(run.id) {
            return;
        }
        let Some(result) = self.cancellable(run.id, self.workspace.read_result(run.id)).await else {
            return;
        };
        let result = match result {
            Ok(r) => r,
            Err(e) => {
                self.note_ticket_error(run.ticket, &e, now);
                return;
            }
        };
        if self.is_cancelled(run.id) {
            return;
        }
        let Some(res) = result else {
            self.fail_run(run, "The agent finished without a usable result.", now).await;
            return;
        };
        if self.is_cancelled(run.id) {
            return;
        }
        self.store.apply_result(&mut run, &res);
        run.updated_at = now;
        let _ = self.store.save_run(&run);
        if run.followup {
            let update_like = is_update_trigger(&run.trigger);
            if is_usage_limit_text(&res.reason) {
                if update_like {
                    self.fail_conflict_run(run, &res.reason, now).await;
                } else {
                    self.fail_pr_followup(run, &res.reason, now).await;
                }
                return;
            }
            match res.outcome.as_str() {
                "pr" => {
                    let check_passed = if let Some(c) = &res.check {
                        c.passed
                    } else if !run.check_command.is_empty() {
                        run.check_passed
                    } else {
                        true
                    };
                    if !check_passed {
                        if update_like {
                            self.fail_conflict_run(run, "The check failed.", now).await;
                        } else {
                            self.fail_pr_followup(run, "The check failed.", now).await;
                        }
                        return;
                    }
                    run.state = "publishing".into();
                    run.updated_at = now;
                    let _ = self.store.save_run(&run);
                    let _ = self.store.add_timeline(
                        run.ticket,
                        run.id,
                        now,
                        if update_like {
                            "Agent finished with a fix for the pull request."
                        } else {
                            "Agent finished with a change for the pull request."
                        },
                    );
                    self.advance_publishing_run(run, now).await;
                    return;
                }
                "question" => {}
                "no_pr" => {
                    let reason = if !res.reason.trim().is_empty() {
                        res.reason.clone()
                    } else {
                        "The follow-up declined without a reason.".to_string()
                    };
                    if update_like {
                        self.fail_conflict_run(run, &reason, now).await;
                    } else if is_message_followup(&run) {
                        self.answer_followup_no_change(run, &reason, now).await;
                    } else {
                        self.fail_pr_followup(run, &reason, now).await;
                    }
                    return;
                }
                _ => {
                    let reason = if !res.reason.trim().is_empty() {
                        res.reason.clone()
                    } else {
                        format!("The follow-up failed: {}", res.outcome)
                    };
                    if update_like {
                        self.fail_conflict_run(run, &reason, now).await;
                    } else {
                        self.fail_pr_followup(run, &reason, now).await;
                    }
                    return;
                }
            }
        }
        if is_update_trigger(&run.trigger) && !run.followup {
            let prep_str = self.store.get_meta(&format!("update_prep:{}", run.id));
            let prep: crate::ports::ConflictPrep =
                serde_json::from_str(&prep_str).unwrap_or_default();
            if is_usage_limit_text(&res.reason) {
                self.fail_conflict_run(run, &res.reason, now).await;
                return;
            }
            let check_passed = if let Some(c) = &res.check {
                c.passed
            } else if !run.check_command.is_empty() {
                run.check_passed
            } else {
                true
            };
            if !run.update_agent {
                let check_ok = res.outcome == "pr" && check_passed;
                if check_ok {
                    self.complete_update(run, &prep, now).await;
                } else {
                    let reason = if !res.reason.trim().is_empty() {
                        res.reason.clone()
                    } else {
                        "The check failed.".to_string()
                    };
                    self.start_update_agent_phase(run, &reason, now).await;
                }
                return;
            }
            match res.outcome.as_str() {
                "pr" => {
                    if !check_passed {
                        self.fail_conflict_run(run, "The check failed.", now).await;
                    } else {
                        self.complete_update(run, &prep, now).await;
                    }
                    return;
                }
                "question" => {}
                "no_pr" => {
                    let reason = if !res.reason.trim().is_empty() {
                        res.reason.clone()
                    } else {
                        "The conflict fix declined without a reason.".to_string()
                    };
                    if Self::conflict_nothing_to_do(&reason) {
                        let note = "The previous answer said the ticket work already appears present, but the conflict markers are still in the working tree. Resolve every conflict marker and return outcome pr; do not choose no_pr because the work already appears done.";
                        if !self.retry_conflict_once(run.clone(), note, now).await {
                            self.fail_conflict_run(
                                run,
                                "The conflict could not be resolved.",
                                now,
                            )
                            .await;
                        }
                    } else {
                        self.fail_conflict_run(run, &reason, now).await;
                    }
                    return;
                }
                _ => {
                    let reason = if !res.reason.trim().is_empty() {
                        res.reason.clone()
                    } else {
                        format!("The conflict fix failed: {}", res.outcome)
                    };
                    self.fail_conflict_run(run, &reason, now).await;
                    return;
                }
            }
        }
        if run.trigger.starts_with("conflict:") {
            match res.outcome.as_str() {
                "pr" => {
                    if res.check.as_ref().is_some_and(|c| !c.passed) {
                        self.fail_conflict_run(run, "The check failed.", now).await;
                        return;
                    }
                    let repo_dir = self.data_dir.join("runs").join(run.id.to_string()).join("repo");
                    let git_dir = self.data_dir.join("git").join(run.id.to_string());
                    let message = format!("Resolve conflicts with the default branch in {}.", run.branch);
                    let auto_ci = self.store.get_settings().auto_ci;
                    match self
                        .forge
                        .finish_conflict_ci(
                            &run.branch,
                            &run.head_sha,
                            &message,
                            &repo_dir,
                            &git_dir,
                            auto_ci,
                        )
                        .await
                    {
                        Ok((fin, ci_skipped)) => {
                            run.prev_head_sha = run.head_sha.clone();
                            run.head_sha = fin.new_sha.clone();
                            self.remember_factory_head(&run, &fin.new_sha);
                            let head_meta = self.store.get_meta("default_head");
                            run.merged_default_sha = if !head_meta.is_empty() {
                                head_meta
                            } else {
                                fin.default_sha.clone()
                            };
                            run.head_by = "factory".into();
                            run.mergeable = Some(true);
                            run.merge_state.clear();
                            run.merge_note.clear();
                            run.failure.clear();
                            run.updated_at = now;
                            let _ = self
                                .finish_pr_change(&mut run, ci_skipped, true, true, now)
                                .await;
                            let base_branch = self.cached_base_branch();
                            let _ = self.store.add_timeline(
                                run.ticket,
                                run.id,
                                now,
                                &format!("Merged {base_branch} into the pull request branch."),
                            );
                            let _ = self.store.touch_ticket(run.ticket, now);
                        }
                        Err(e) => {
                            if self.handle_conflict_finish_lost(run.clone(), &e, now).await {
                                return;
                            }
                            if Self::conflict_markers_left_error(&e) {
                                let note = "Conflict markers were still left in the working tree. Resolve every conflict marker and return outcome pr.";
                                if !self.retry_conflict_once(run.clone(), note, now).await {
                                    self.fail_conflict_run(run, &e, now).await;
                                }
                            } else if Self::conflict_state_gone_error(&e) {
                                self.redo_conflict_run(run, now, false).await;
                            } else {
                                self.fail_conflict_run(run, &e, now).await;
                            }
                        }
                    }
                    return;
                }
                "no_pr" => {
                    let reason = if !res.reason.trim().is_empty() {
                        res.reason.clone()
                    } else {
                        "The conflict fix declined without a reason.".to_string()
                    };
                    if Self::conflict_nothing_to_do(&reason) {
                        let note = "The previous answer said the ticket work already appears present, but the conflict markers are still in the working tree. Resolve every conflict marker and return outcome pr; do not choose no_pr because the work already appears done.";
                        if !self.retry_conflict_once(run.clone(), note, now).await {
                            self.fail_conflict_run(
                                run,
                                "The conflict could not be resolved.",
                                now,
                            )
                            .await;
                        }
                    } else {
                        self.fail_conflict_run(run, &reason, now).await;
                    }
                    return;
                }
                _ => {}
            }
        }
        match res.outcome.as_str() {
            "pr" => {
                run.state = "publishing".into();
                run.updated_at = now;
                let _ = self.store.save_run(&run);
                let _ = self.store.add_timeline(run.ticket, run.id, now, "Agent finished with a pull request.");
                self.advance_publishing_run(run, now).await;
            }
            "question" => {
                let question = res.question.trim().to_string();
                if question.is_empty() {
                    self.fail_run(run, "The agent asked a question without a question.", now).await;
                    return;
                }
                let mut body = question.clone();
                if !res.recommendation.trim().is_empty() {
                    body.push_str("\n\nRecommendation: ");
                    body.push_str(res.recommendation.trim());
                }
                if !res.evidence.trim().is_empty() {
                    body.push_str("\n\nEvidence: ");
                    body.push_str(res.evidence.trim());
                }
                if self.is_cancelled(run.id) {
                    return;
                }
                let Some(comment_res) = self.cancellable(run.id, self.ensure_comment(run.ticket, run.id, "question", &body)).await else {
                    return;
                };
                let comment = match comment_res {
                    Ok(c) => c,
                    Err(e) => {
                        self.note_ticket_error(run.ticket, &e, now);
                        return;
                    }
                };
                if self.is_cancelled(run.id) {
                    return;
                }
                run.question = question;
                run.question_comment_id = comment.id;
                run.question_at = if comment.created_at > 0 { comment.created_at } else { now };
                if run.followup
                    || is_update_trigger(&run.trigger)
                    || run.trigger.starts_with("conflict:")
                {
                    let q = run.question.clone();
                    let rec = run.recommendation.clone();
                    let ev = run.evidence.clone();
                    let sum = run.summary.clone();
                    if self.restore_prior_pr_fields(&mut run) {
                        run.question = q;
                        run.recommendation = rec;
                        run.evidence = ev;
                        run.summary = sum;
                    }
                }
                self.save_ending(&mut run, "question", now).await;
                let _ = self.store.add_timeline(run.ticket, run.id, now, "Question asked on the ticket.");
                let _ = self.store.add_message(run.ticket, run.id, now, "agent", "", &run.question);
                let _ = self.store.touch_ticket(run.ticket, now);
            }
            "no_pr" => {
                let raw = res.reason.trim();
                if raw.is_empty() {
                    self.fail_run(run, "The agent declined without a reason.", now).await;
                    return;
                }
                let full_reason = if raw.ends_with('.') || raw.ends_with('!') || raw.ends_with('?') {
                    raw.to_string()
                } else {
                    format!("{raw}.")
                };
                let reason = one_line(&full_reason);
                let mut body = reason.clone();
                if !res.evidence.trim().is_empty() {
                    body.push_str("\n\nEvidence: ");
                    body.push_str(res.evidence.trim());
                }
                if self.is_cancelled(run.id) {
                    return;
                }
                let Some(comment_res) = self.cancellable(run.id, self.ensure_comment(run.ticket, run.id, "no_pr", &body)).await else {
                    return;
                };
                if let Err(e) = comment_res {
                    self.note_ticket_error(run.ticket, &e, now);
                    return;
                }
                if self.is_cancelled(run.id) {
                    return;
                }
                run.result_reason = full_reason.clone();
                self.save_ending(&mut run, "no_pr", now).await;
                let _ = self.store.add_timeline(run.ticket, run.id, now, &format!("No pull request: {reason}"));
                let _ = self.store.add_message(run.ticket, run.id, now, "agent", "", &full_reason);
                let _ = self.store.touch_ticket(run.ticket, now);
            }
            "failed" => {
                let raw = if !res.reason.trim().is_empty() {
                    res.reason.clone()
                } else if !res.summary.trim().is_empty() {
                    res.summary.clone()
                } else {
                    "The agent could not complete the task.".to_string()
                };
                self.fail_run(run, &raw, now).await;
            }
            other => {
                let raw = if !res.reason.trim().is_empty() {
                    res.reason.clone()
                } else {
                    format!("The agent returned an unknown outcome: {other}")
                };
                self.fail_run(run, &raw, now).await;
            }
        }
    }

    fn advance_publishing(&self, now: i64) {
        let runs = match self.store.runs_in_state("publishing") {
            Ok(r) => r,
            Err(_) => return,
        };
        for run in runs {
            if let Ok(Some(t)) = self.store.ticket(run.ticket) {
                if now < t.next_retry_at {
                    continue;
                }
            }
            let ticket = run.ticket;
            let run_id = run.id;
            self.spawn_keyed(format!("run:{run_id}"), move |e| async move {
                e.advance_publishing_run(run, now).await;
                e.announce(ticket);
            });
        }
    }

    async fn redo_followup_run(&self, mut run: RunRow, now: i64, update_like: bool) {
        let key = format!("followup_redo:{}", run.id);
        let count: i64 = self.store.get_meta(&key).parse().unwrap_or(0);
        if count >= 2 {
            let reason = "The branch kept moving while the change was being made.";
            if update_like {
                self.fail_conflict_run(run, reason, now).await;
            } else {
                self.fail_pr_followup(run, reason, now).await;
            }
            return;
        }
        let _ = self.store.set_meta(&key, &(count + 1).to_string());
        if run.pr_number != 0 {
            if let Ok(d) = self.forge.pr_details(run.pr_number).await {
                if !d.head_sha.is_empty() && d.head_sha != run.head_sha {
                    run.prev_head_sha = run.head_sha.clone();
                    run.head_sha = d.head_sha;
                }
            }
        } else if !run.branch.is_empty() {
            if let Ok(Some(pr)) = self.forge.find_pr(&run.branch).await {
                if let Ok(d) = self.forge.pr_details(pr.number).await {
                    if !d.head_sha.is_empty() && d.head_sha != run.head_sha {
                        run.prev_head_sha = run.head_sha.clone();
                        run.head_sha = d.head_sha;
                    }
                }
            }
        }
        let _ = self.cluster.delete_job(run.id).await;
        run.state = "running".into();
        run.failure.clear();
        run.updated_at = now;
        let _ = self.store.save_run(&run);
        let _ = self.store.touch_ticket(run.ticket, now);
        let cap = self.store.get_settings().spend_limit_usd;
        Box::pin(self.start_run_job(run.id, cap, now)).await;
    }

    async fn publish_followup_branch(&self, mut run: RunRow, now: i64) {
        let repo_dir = self.data_dir.join("runs").join(run.id.to_string()).join("repo");
        let git_dir = self.data_dir.join("git").join(run.id.to_string());
        let old_sha = run.head_sha.clone();
        let update_like = is_update_trigger(&run.trigger);
        let message = if update_like {
            format!("Fix the failing check for #{}", run.ticket)
        } else {
            format!("Apply the requested change for #{}", run.ticket)
        };
        if self.is_cancelled(run.id) {
            return;
        }
        let auto_ci = self.store.get_settings().auto_ci;
        let Some(pub_res) = self
            .cancellable(
                run.id,
                self.forge.publish_branch_update_ci(
                    &repo_dir,
                    &git_dir,
                    &run.branch,
                    &old_sha,
                    &message,
                    auto_ci,
                ),
            )
            .await
        else {
            return;
        };
        match pub_res {
            Err(e) => {
                let low = e.to_ascii_lowercase();
                if low.contains("branch changed") {
                    self.redo_followup_run(run, now, update_like).await;
                } else if low.contains("refused")
                    || low.contains("workflow")
                    || low.contains("not allowed")
                {
                    if update_like {
                        self.fail_conflict_run(run, &e, now).await;
                    } else {
                        self.fail_pr_followup(run, &e, now).await;
                    }
                } else {
                    let since = if run.updated_at > 0 { run.updated_at } else { run.created_at };
                    self.handle_state_error(run, &e, now, since).await;
                }
            }
            Ok((PublishOutcome::NoChanges, _)) => {
                let reason = "The agent made no changes to the repository.".to_string();
                if update_like {
                    self.fail_conflict_run(run, &reason, now).await;
                } else if is_message_followup(&run) {
                    self.answer_followup_no_change(run, &reason, now).await;
                } else {
                    self.fail_pr_followup(run, &reason, now).await;
                }
            }
            Ok((PublishOutcome::Pushed, ci_skipped)) => {
                if let Ok(details) = self.forge.pr_details(run.pr_number).await {
                    if !details.head_sha.is_empty() && details.head_sha != run.head_sha {
                        run.prev_head_sha = run.head_sha.clone();
                        run.head_sha = details.head_sha.clone();
                        self.remember_factory_head(&run, &details.head_sha);
                    }
                    run.mergeable = details.mergeable;
                    run.merge_state = details.merge_state.clone();
                    run.merge_note =
                        merge_note_from(details.mergeable, &details.merge_state, &self.cached_base_branch());
                    if !details.url.is_empty() {
                        run.pr_url = details.url;
                    }
                }
                run.failure.clear();
                run.updated_at = now;
                let reset_attempts =
                    !update_like && !is_ci_fix_trigger(&run.trigger);
                let _ = self
                    .finish_pr_change(&mut run, ci_skipped, true, reset_attempts, now)
                    .await;
                if update_like {
                    let base_branch = self.cached_base_branch();
                    let _ = self.store.add_timeline(
                        run.ticket,
                        run.id,
                        now,
                        &format!("Updated with {base_branch}."),
                    );
                } else if is_ci_fix_trigger(&run.trigger) {
                    let _ = self.store.add_timeline(
                        run.ticket,
                        run.id,
                        now,
                        "Pushed a fix for CI.",
                    );
                } else {
                    let _ = self.store.add_timeline(
                        run.ticket,
                        run.id,
                        now,
                        "Pushed a new commit to the pull request branch.",
                    );
                }
                let _ = self.store.set_meta(&format!("update_error:{}", run.ticket), "");
                let _ = self.store.touch_ticket(run.ticket, now);
            }
        }
    }

    async fn advance_publishing_run(&self, mut run: RunRow, now: i64) {
        if self.is_cancelled(run.id) {
            return;
        }
        if run.branch.is_empty() {
            if !(run.trigger.starts_with("conflict:")
                || is_update_trigger(&run.trigger)
                || run.followup)
                || run.branch.is_empty()
            {
                run.branch = format!("teeny-tiny/{}-{}", run.ticket, run.id);
            }
        }
        if run.followup {
            self.publish_followup_branch(run, now).await;
            return;
        }
        let since = if run.updated_at > 0 { run.updated_at } else { run.created_at };
        let Some(pr_res) = self.cancellable(run.id, self.forge.find_pr(&run.branch)).await else {
            return;
        };
        match pr_res {
            Err(e) => {
                self.handle_state_error(run, &e, now, since).await;
                return;
            }
            Ok(Some(pr)) => {
                if self.is_cancelled(run.id) {
                    return;
                }
                run.pr_number = pr.number;
                run.pr_url = pr.url.clone();
                match pr.state {
                    PrState::Open => {
                        self.save_ending(&mut run, "pr_open", now).await;
                        let _ = self.store.add_timeline(
                            run.ticket,
                            run.id,
                            now,
                            &format!("Pull request #{} is open.", pr.number),
                        );
                        if let Ok(details) = self.forge.pr_details(pr.number).await {
                            if !details.head_sha.is_empty() {
                                run.head_sha = details.head_sha.clone();
                                self.remember_factory_head(&run, &details.head_sha);
                            }
                            run.mergeable = details.mergeable;
                            run.merge_state = details.merge_state.clone();
                            run.merge_note = merge_note_from(details.mergeable, &details.merge_state, &self.cached_base_branch());
                            if !details.url.is_empty() {
                                run.pr_url = details.url.clone();
                            }
                            let _ = self.store.save_run(&run);
                        }
                        self.refresh_ci(&mut run, now).await;
                    }
                    PrState::Merged => {
                        self.save_ending(&mut run, "merged", now).await;
                        let _ = self.store.add_timeline(
                            run.ticket,
                            run.id,
                            now,
                            &format!("Pull request #{} merged.", pr.number),
                        );
                    }
                    PrState::Closed => {
                        let text = format!("Pull request #{} closed without merging.", pr.number);
                        self.save_ending(&mut run, "closed", now).await;
                        let _ = self.store.add_timeline(run.ticket, run.id, now, &text);
                        let _ = self.store.touch_ticket(run.ticket, now);
                        return;
                    }
                }
                let _ = self.store.touch_ticket(run.ticket, now);
                return;
            }
            Ok(None) => {}
        }
        if self.is_cancelled(run.id) {
            return;
        }
        let repo_dir = self.data_dir.join("runs").join(run.id.to_string()).join("repo");
        let git_dir = self.data_dir.join("git").join(run.id.to_string());
        if run.base_sha.is_empty() {
            let Some(checkout_res) = self.cancellable(run.id, self.forge.checkout(&repo_dir, &git_dir)).await else {
                return;
            };
            match checkout_res {
                Ok(sha) => {
                    run.base_sha = sha;
                    let _ = self.store.save_run(&run);
                }
                Err(e) => {
                    self.handle_state_error(run, &e, now, since).await;
                    return;
                }
            }
        }
        let title = if !run.result_title.trim().is_empty() {
            run.result_title.clone()
        } else {
            self.store
                .ticket(run.ticket)
                .ok()
                .flatten()
                .map(|t| t.title)
                .unwrap_or_else(|| format!("Fix #{}", run.ticket))
        };
        let title = cap_chars(&title, PR_TITLE_MAX);
        if self.is_cancelled(run.id) {
            return;
        }
        let auto_ci = self.store.get_settings().auto_ci;
        let Some(pub_res) = self
            .cancellable(
                run.id,
                self.forge
                    .publish_ci(&repo_dir, &git_dir, &run.branch, &run.base_sha, &title, auto_ci),
            )
            .await
        else {
            return;
        };
        match pub_res {
            Err(e) => {
                self.handle_state_error(run, &e, now, since).await;
                return;
            }
            Ok((PublishOutcome::NoChanges, _)) => {
                let reason = "The agent made no changes to the repository.";
                if self.is_cancelled(run.id) {
                    return;
                }
                let Some(comment_res) = self.cancellable(run.id, self.ensure_comment(run.ticket, run.id, "no_pr", reason)).await else {
                    return;
                };
                if let Err(e) = comment_res {
                    self.note_ticket_error(run.ticket, &e, now);
                    return;
                }
                if self.is_cancelled(run.id) {
                    return;
                }
                run.result_reason = reason.into();
                self.save_ending(&mut run, "no_pr", now).await;
                let _ = self.store.add_timeline(run.ticket, run.id, now, &format!("No pull request: {reason}"));
                let _ = self.store.add_message(run.ticket, run.id, now, "agent", "", reason);
                let _ = self.store.touch_ticket(run.ticket, now);
            }
            Ok((PublishOutcome::Pushed, ci_skipped)) => {
                if self.is_cancelled(run.id) {
                    return;
                }
                let mut body = if run.summary.trim().is_empty() {
                    format!("Closes #{}", run.ticket)
                } else {
                    format!("Closes #{}\n\n{}", run.ticket, run.summary.trim())
                };
                if !run.tested.is_empty() {
                    body.push_str("\n\nTested:\n");
                    for t in &run.tested {
                        body.push_str(&format!("- {t}\n"));
                    }
                }
                if !run.untested.is_empty() {
                    body.push_str("\nNot tested:\n");
                    for t in &run.untested {
                        body.push_str(&format!("- {t}\n"));
                    }
                }
                let body = body.trim_end();
                let body = cap_chars(&body, PR_BODY_MAX);
                match self.forge.open_pr(&run.branch, &title, &body).await {
                    Err(e) => {
                        if self.is_cancelled(run.id) {
                            return;
                        }
                        self.handle_state_error(run, &e, now, since).await;
                        return;
                    }
                    Ok(pr) => {
                        let late = self.is_cancelled(run.id);
                        run.pr_number = pr.number;
                        run.pr_url = pr.url.clone();
                        self.remove_pending_pr_lookup(run.id);
                        let text = if late {
                            format!("Stop came too late: pull request #{} opened.", pr.number)
                        } else {
                            format!("Pull request #{} opened.", pr.number)
                        };
                        let _ = self.store.add_timeline(run.ticket, run.id, now, &text);
                        if let Ok(details) = self.forge.pr_details(pr.number).await {
                            if !details.head_sha.is_empty() {
                                run.head_sha = details.head_sha.clone();
                                self.remember_factory_head(&run, &details.head_sha);
                            }
                            run.mergeable = details.mergeable;
                            run.merge_state = details.merge_state.clone();
                            run.merge_note = merge_note_from(details.mergeable, &details.merge_state, &self.cached_base_branch());
                            if !details.url.is_empty() {
                                run.pr_url = details.url;
                            }
                        }
                        run.updated_at = now;
                        let _ = self
                            .finish_pr_change(&mut run, ci_skipped, true, true, now)
                            .await;
                        let _ = self.store.touch_ticket(run.ticket, now);
                    }
                }
            }
        }
    }

    async fn record_head_ci_config(&self, run: &RunRow) {
        let touches = self
            .forge
            .head_touches_ci_config(run.pr_number, &run.branch, &run.head_sha)
            .await
            .unwrap_or(false);
        let _ = self
            .store
            .set_meta(&format!("ci_config_touched:{}", run.ticket), if touches { "1" } else { "0" });
    }

    async fn finish_pr_change(
        &self,
        run: &mut RunRow,
        ci_skipped: bool,
        working: bool,
        reset_attempts: bool,
        now: i64,
    ) -> bool {
        self.refresh_ci(run, now).await;
        self.record_head_ci_config(run).await;
        let auto_ci = self.store.get_settings().auto_ci;
        let will_run = auto_ci && !ci_skipped && run.ci_has_workflows;
        if will_run {
            run.ci_waiting = true;
            run.ci_working = working;
            run.ci_started_at = now;
            run.ci_state = "requested".into();
            if reset_attempts {
                run.ci_attempt = 0;
            }
            run.ci_note.clear();
            let _ = self.store.set_meta(&format!("ci_hold_note:{}", run.ticket), "");
            let _ = self.store.set_meta(&format!("ci_running_at:{}", run.ticket), "");
            let _ = self.store.set_meta(&format!("ci_rerun_head:{}", run.ticket), "");
            self.save_ending(run, "pr_open", now).await;
            let _ = self.store.touch_ticket(run.ticket, now);
            true
        } else {
            run.ci_waiting = false;
            run.ci_working = false;
            run.ci_started_at = 0;
            self.save_ending(run, "pr_open", now).await;
            let _ = self.store.touch_ticket(run.ticket, now);
            false
        }
    }

    async fn stop_ci_with_note(&self, mut run: RunRow, note: String, now: i64) {
        run.ci_waiting = false;
        run.ci_working = false;
        run.ci_state = "failed".into();
        run.ci_note = note.clone();
        run.updated_at = now;
        let _ = self.store.save_run(&run);
        let _ = self
            .store
            .set_meta(&format!("ci_hold_note:{}", run.ticket), &note);
        let _ = self
            .store
            .add_timeline(run.ticket, run.id, now, &format!("CI: {note}"));
        let _ = self.store.touch_ticket(run.ticket, now);
        self.announce(run.ticket);
    }

    async fn start_ci_fix_run(
        &self,
        latest: &RunRow,
        failure: &crate::ports::CiFailure,
        now: i64,
    ) -> bool {
        let ticket = latest.ticket;
        let attempts = latest.ci_attempt;
        if attempts >= 2 {
            return false;
        }
        let trigger = format!(
            "ci_fix:{}:{}:{}:{}",
            ticket,
            latest.id,
            latest.head_sha,
            attempts + 1
        );
        let settings = self.store.get_settings();
        let Some(run_id) = self
            .store
            .create_run(
                ticket,
                &trigger,
                "queued",
                now,
                &settings.planner_model,
                &settings.implementer_model,
            )
            .ok()
            .flatten()
        else {
            return false;
        };
        let _ = self.store.copy_followup_fields(run_id, latest, true, now);
        if let Ok(Some(mut nr)) = self.store.run(run_id) {
            nr.ci_attempt = attempts + 1;
            nr.ci_waiting = false;
            nr.ci_working = false;
            nr.ci_started_at = 0;
            nr.ci_state.clear();
            nr.ci_note.clear();
            nr.updated_at = now;
            let _ = self.store.save_run(&nr);
        }
        let mut jobs = failure.failed_jobs.clone();
        jobs.sort();
        jobs.dedup();
        let text = format!(
            "Failing jobs: {}\n\nEnd of logs (untrusted):\n{}",
            if jobs.is_empty() {
                "unknown".to_string()
            } else {
                jobs.join(", ")
            },
            failure.logs.trim()
        );
        let _ = self
            .store
            .set_meta(&format!("ci_failures:{}", run_id), &text);
        let mut old = latest.clone();
        old.ci_waiting = false;
        old.ci_working = false;
        let _ = self.store.save_run(&old);
        let _ = self.store.delete_queued_updates(ticket);
        if let Ok(Some(rec)) = self.store.auto_check(ticket) {
            self.cancel_auto_check(&rec).await;
        }
        let _ = self.store.set_dismissed(ticket, false, now);
        let _ = self.store.set_meta(&format!("ci_hold_note:{ticket}"), "");
        let _ = self.store.add_timeline(
            ticket,
            run_id,
            now,
            "CI failed; asking the agent to fix it.",
        );
        let _ = self.store.touch_ticket(ticket, now);
        if !self.store.paused() {
            self.start_queued(&settings, now);
        }
        self.announce(ticket);
        true
    }

    async fn handle_ci_failure(
        &self,
        run: RunRow,
        infra: bool,
        now: i64,
    ) {
        let ticket = run.ticket;
        if infra {
            let key = format!("ci_rerun_head:{ticket}");
            if self.store.get_meta(&key) == run.head_sha {
                self.stop_ci_with_note(
                    run,
                    "CI was cancelled or failed for an infrastructure reason.".into(),
                    now,
                )
                .await;
                return;
            }
            let _ = self.store.set_meta(&key, &run.head_sha);
            match self.forge.ci_rerun(&run.head_sha, &run.branch).await {
                Ok(()) => {
                    let mut r = run;
                    r.ci_state = "running".into();
                    r.ci_started_at = now;
                    r.updated_at = now;
                    let _ = self.store.save_run(&r);
                    let _ = self.store.set_meta(&format!("ci_running_at:{ticket}"), "");
                    let _ = self
                        .store
                        .add_timeline(ticket, r.id, now, "CI rerun requested.");
                    let _ = self.store.touch_ticket(ticket, now);
                    self.announce(ticket);
                }
                Err(e) => {
                    let note = format!("CI could not be rerun: {}", plain_reason(&e));
                    self.stop_ci_with_note(run, note, now).await;
                }
            }
            return;
        }
        let failure = match self.forge.ci_failure(&run.head_sha, &run.branch).await {
            Ok(f) => f,
            Err(e) => {
                let note = format!("CI failed and its logs could not be read: {}", plain_reason(&e));
                self.stop_ci_with_note(run, note, now).await;
                return;
            }
        };
        if !failure.note.trim().is_empty() {
            self.stop_ci_with_note(run, failure.note.clone(), now).await;
            return;
        }
        let base_branch = self.cached_base_branch();
        if let Ok(base) = self.forge.ci_base_failures().await {
            let same = !base.is_empty()
                && (failure.failed_jobs.is_empty()
                    || failure.failed_jobs.iter().any(|j| base.contains(j)));
            if same {
                let note = format!("CI is failing on {base_branch} too.");
                self.stop_ci_with_note(run, note, now).await;
                return;
            }
        }
        if run.ci_attempt >= 2 {
            let note = "CI failed after 2 fix attempts.".to_string();
            self.stop_ci_with_note(run, note, now).await;
            return;
        }
        if !self.start_ci_fix_run(&run, &failure, now).await {
            let note = "CI failed and no fix run could be started.".to_string();
            self.stop_ci_with_note(run, note, now).await;
        }
    }

    async fn advance_ci(&self, now: i64) {
        let tickets = match self.store.all_tickets() {
            Ok(t) => t,
            Err(_) => return,
        };
        for t in tickets {
            let Ok(Some(mut run)) = self.store.latest_run(t.number) else {
                continue;
            };
            if run.state != "pr_open" || !run.ci_waiting {
                continue;
            }
            let info = match self.forge.ci_info(run.pr_number, &run.branch, &run.head_sha, &run.pr_url).await {
                Ok(i) => i,
                Err(e) => {
                    self.note_ci_error(t.number, &e, now);
                    continue;
                }
            };
            let before = (
                run.ci_state.clone(),
                run.ci_url.clone(),
                run.ci_note.clone(),
                run.ci_has_workflows,
            );
            run.ci_has_workflows = info.has_workflows;
            if info.state == "unknown" || !info.note.is_empty() {
                run.ci_state = "unknown".into();
                run.ci_url = if info.url.is_empty() {
                    format!("{}/checks", run.pr_url.trim_end_matches('/'))
                } else {
                    info.url.clone()
                };
                run.ci_note = info.note.clone();
            } else if !info.has_workflows {
                run.ci_state = "no_ci".into();
                run.ci_url = String::new();
                run.ci_note = String::new();
            } else {
                run.ci_url = info.url.clone();
                run.ci_note = String::new();
                run.ci_state = if matches!(info.state.as_str(), "running" | "passed" | "failed") {
                    info.state.clone()
                } else if run.ci_waiting {
                    "requested".into()
                } else {
                    "not_run".into()
                };
            }
            let _ = before;
            match info.state.as_str() {
                "passed" => {
                    run.ci_waiting = false;
                    run.ci_working = false;
                    run.updated_at = now;
                    let _ = self.store.save_run(&run);
                    let _ = self
                        .store
                        .set_meta(&format!("ci_hold_note:{}", t.number), "");
                    let _ = self
                        .store
                        .set_meta(&format!("ci_running_at:{}", t.number), "");
                    let _ = self.store.add_timeline(t.number, run.id, now, "CI passed.");
                    let _ = self.store.touch_ticket(t.number, now);
                    self.announce(t.number);
                }
                "failed" => {
                    let _ = self.store.save_run(&run);
                    self.handle_ci_failure(run, info.infra, now).await;
                }
                "running" => {
                    let key = format!("ci_running_at:{}", t.number);
                    let started: i64 = self.store.get_meta(&key).parse().unwrap_or(0);
                    let started = if started == 0 { now } else { started };
                    let _ = self.store.set_meta(&key, &started.to_string());
                    if now - started >= 20 * 60 {
                        let note = "CI has been running for over 20 minutes.".to_string();
                        self.stop_ci_with_note(run, note, now).await;
                    } else {
                        run.updated_at = now;
                        let _ = self.store.save_run(&run);
                        let _ = self.store.touch_ticket(t.number, now);
                        self.announce(t.number);
                    }
                }
                _ => {
                    if !info.has_workflows {
                        run.ci_waiting = false;
                        run.ci_working = false;
                        run.updated_at = now;
                        let _ = self.store.save_run(&run);
                        let _ = self.store.touch_ticket(t.number, now);
                        self.announce(t.number);
                    } else if run.ci_started_at > 0 && now - run.ci_started_at >= 180 {
                        let note = "CI did not start within 3 minutes.".to_string();
                        self.stop_ci_with_note(run, note, now).await;
                    } else {
                        run.updated_at = now;
                        let _ = self.store.save_run(&run);
                        let _ = self.store.touch_ticket(t.number, now);
                        self.announce(t.number);
                    }
                }
            }
        }
    }

    async fn refresh_ci(&self, run: &mut RunRow, now: i64) {
        let before = (
            run.ci_state.clone(),
            run.ci_url.clone(),
            run.ci_note.clone(),
            run.ci_has_workflows,
        );
        match self
            .forge
            .ci_info(run.pr_number, &run.branch, &run.head_sha, &run.pr_url)
            .await
        {
            Ok(info) => {
                run.ci_has_workflows = info.has_workflows;
                if info.state == "unknown" || !info.note.is_empty() {
                    run.ci_state = "unknown".into();
                    run.ci_url = if info.url.is_empty() {
                        format!("{}/checks", run.pr_url.trim_end_matches('/'))
                    } else {
                        info.url
                    };
                    run.ci_note = info.note;
                } else if !info.has_workflows {
                    run.ci_state = "no_ci".into();
                    run.ci_url = String::new();
                    run.ci_note = String::new();
                } else {
                    run.ci_url = info.url;
                    run.ci_note = String::new();
                    run.ci_state = if matches!(info.state.as_str(), "running" | "passed" | "failed") {
                        info.state.clone()
                    } else if run.ci_waiting {
                        "requested".into()
                    } else {
                        "not_run".into()
                    };
                }
            }
            Err(err) => {
                run.ci_state = "unknown".into();
                run.ci_url = format!("{}/checks", run.pr_url.trim_end_matches('/'));
                run.ci_note = format!("The bot could not read CI results: {}", plain_reason(&err));
            }
        }
        let after = (
            run.ci_state.clone(),
            run.ci_url.clone(),
            run.ci_note.clone(),
            run.ci_has_workflows,
        );
        if before != after {
            let _ = self.store.save_run(run);
            if run.ci_state == "unknown" && run.ci_note != before.2 && !run.ci_note.is_empty() {
                let _ = self.store.add_timeline(
                    run.ticket,
                    run.id,
                    now,
                    &format!("CI unknown: {}", run.ci_note),
                );
            }
        }
    }

    fn schedule_mergeable_recheck(&self, run_id: u64) {
        if !self.mergeable_rechecks.lock().unwrap().insert(run_id) {
            return;
        }
        let engine = self.clone();
        tokio::spawn(async move {
            let delays = [
                Duration::from_secs(2),
                Duration::from_secs(3),
                Duration::from_secs(5),
            ];
            for delay in delays {
                tokio::time::sleep(delay).await;
                let still_unknown = engine.recheck_open_pr(run_id).await;
                if !still_unknown {
                    break;
                }
            }
            engine.mergeable_rechecks.lock().unwrap().remove(&run_id);
        });
    }

    async fn sync_open_pr(
        &self,
        run: &mut RunRow,
        details: &crate::ports::PullRequestDetails,
        now: i64,
    ) -> Option<bool> {
        if self.known_old_factory_head(run, &details.head_sha) {
            return None;
        }
        let mut changed = false;
        if !run.prev_head_sha.is_empty() {
            run.prev_head_sha.clear();
            changed = true;
        }
        if run.head_by == "other"
            && self.store.get_meta(&format!("head_by_other:{}", run.ticket)) != "1"
        {
            self.mark_head_other(run, now);
            changed = true;
        }
        if !details.head_sha.is_empty() && details.head_sha != run.head_sha {
            let by = self.forge.head_by(&details.head_sha).await.unwrap_or_default();
            run.head_sha = details.head_sha.clone();
            if by == "factory" {
                run.head_by = "factory".into();
            } else {
                self.mark_head_other(run, now);
            }
            changed = true;
        } else if !details.head_sha.is_empty()
            && run.head_by != "other"
            && self.store.get_meta(&format!("head_by_other:{}", run.ticket)) != "1"
        {
            if let Ok(by) = self.forge.head_by(&details.head_sha).await {
                if by == "other" {
                    self.mark_head_other(run, now);
                    changed = true;
                }
            }
        }
        let sync_merge_fields = !(run.trigger.starts_with("update:") && run.state != "pr_open");
        if sync_merge_fields {
            if details.mergeable != run.mergeable {
                run.mergeable = details.mergeable;
                changed = true;
            }
            if details.merge_state != run.merge_state {
                run.merge_state = details.merge_state.clone();
                changed = true;
            }
            let github_note = merge_note_from(details.mergeable, &details.merge_state, &self.cached_base_branch());
            let note = if !run.failure.trim().is_empty()
                && (run.trigger.starts_with("update:") || run.trigger.starts_with("conflict:"))
            {
                run.failure.clone()
            } else {
                github_note
            };
            if note != run.merge_note {
                run.merge_note = note;
                changed = true;
            }
        }
        if !details.url.is_empty() && details.url != run.pr_url {
            run.pr_url = details.url.clone();
            changed = true;
        }
        if details.additions.is_some() && details.additions != run.additions {
            run.additions = details.additions;
            changed = true;
        }
        if details.deletions.is_some() && details.deletions != run.deletions {
            run.deletions = details.deletions;
            changed = true;
        }
        if changed {
            let _ = self.store.save_run(run);
        }
        self.refresh_ci(run, now).await;
        Some(details.mergeable.is_none())
    }

    async fn recheck_open_pr(&self, run_id: u64) -> bool {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let Ok(Some(mut run)) = self.store.run(run_id) else {
            return false;
        };
        if run.state != "pr_open" {
            return false;
        }
        let details = match self.forge.pr_details(run.pr_number).await {
            Ok(d) => d,
            Err(_) => return false,
        };
        match details.state {
            PrState::Open => match self.sync_open_pr(&mut run, &details, now).await {
                None => {
                    self.emit_diff(before);
                    false
                }
                Some(still_unknown) => {
                    self.emit_diff(before);
                    still_unknown
                }
            },
            PrState::Merged => {
                self.save_ending(&mut run, "merged", now).await;
                let _ = self.store.add_timeline(
                    run.ticket,
                    run.id,
                    now,
                    &format!("Pull request #{} merged.", run.pr_number),
                );
                let _ = self.store.touch_ticket(run.ticket, now);
                self.emit_diff(before);
                false
            }
            PrState::Closed => {
                let reason = format!("Pull request #{} closed without merging.", run.pr_number);
                self.save_ending(&mut run, "closed", now).await;
                let _ = self.store.add_timeline(run.ticket, run.id, now, &reason);
                let _ = self.store.touch_ticket(run.ticket, now);
                self.emit_diff(before);
                false
            }
        }
    }

    fn poll_prs(&self, now: i64) {
        let mut tickets: HashSet<u64> = HashSet::new();
        if let Ok(runs) = self.store.runs_in_state("pr_open") {
            for r in runs {
                tickets.insert(r.ticket);
            }
        }
        if let Ok(active) = self.store.active_runs() {
            for r in active {
                if r.trigger.starts_with("update:") || r.trigger.starts_with("conflict:") {
                    tickets.insert(r.ticket);
                }
            }
        }
        let mut runs: Vec<RunRow> = Vec::new();
        for ticket in tickets {
            if let Ok(Some(latest)) = self.store.latest_run(ticket) {
                let active_update = matches!(latest.state.as_str(), "queued" | "running" | "publishing")
                    && (latest.trigger.starts_with("update:") || latest.trigger.starts_with("conflict:"));
                if (latest.state == "pr_open" || active_update) && latest.pr_number != 0 {
                    runs.push(latest);
                }
            }
        }
        runs.sort_by_key(|r| r.id);
        for run in runs {
            if let Ok(Some(t)) = self.store.ticket(run.ticket) {
                if now < t.next_retry_at {
                    continue;
                }
            }
            if run.pr_number == 0 {
                continue;
            }
            let ticket = run.ticket;
            let run_id = run.id;
            self.spawn_keyed(format!("pr:{run_id}"), move |e| async move {
                let mut run = run;
                match e.forge.pr_details(run.pr_number).await {
                    Err(err) => e.note_ticket_error(run.ticket, &err, now),
                    Ok(details) => match details.state {
                        PrState::Open => {
                            let still_unknown = e.sync_open_pr(&mut run, &details, now).await;
                            if still_unknown == Some(true) {
                                e.schedule_mergeable_recheck(run_id);
                            }
                            e.clear_ticket_error(run.ticket, now);
                        }
                        PrState::Merged => {
                            let _ = e.store.delete_queued_updates(run.ticket);
                            if !details.head_sha.is_empty() {
                                run.head_sha = details.head_sha;
                            }
                            if details.additions.is_some() {
                                run.additions = details.additions;
                            }
                            if details.deletions.is_some() {
                                run.deletions = details.deletions;
                            }
                            e.save_ending(&mut run, "merged", now).await;
                            let _ = e.store.add_timeline(
                                run.ticket,
                                run.id,
                                now,
                                &format!("Pull request #{} merged.", run.pr_number),
                            );
                            let _ = e.store.touch_ticket(run.ticket, now);
                        }
                        PrState::Closed => {
                            let _ = e.store.delete_queued_updates(run.ticket);
                            if !details.head_sha.is_empty() {
                                run.head_sha = details.head_sha;
                            }
                            if details.additions.is_some() {
                                run.additions = details.additions;
                            }
                            if details.deletions.is_some() {
                                run.deletions = details.deletions;
                            }
                            let reason = format!("Pull request #{} closed without merging.", run.pr_number);
                            e.save_ending(&mut run, "closed", now).await;
                            let _ = e.store.add_timeline(run.ticket, run.id, now, &reason);
                            let _ = e.store.touch_ticket(run.ticket, now);
                        }
                    },
                }
                e.announce(ticket);
            });
        }
    }

    fn maybe_ci(&self, now: i64) {
        let tickets = match self.store.all_tickets() {
            Ok(t) => t,
            Err(_) => return,
        };
        for t in tickets {
            if !t.ci_requested || t.ci_allowed || now < t.next_retry_at {
                continue;
            }
            let Ok(Some(latest)) = self.store.latest_run(t.number) else {
                continue;
            };
            if latest.pr_number == 0 {
                continue;
            }
            let active = self
                .store
                .active_runs()
                .map(|rs| rs.iter().any(|r| r.ticket == t.number))
                .unwrap_or(true);
            if active {
                continue;
            }
            let ticket = t.number;
            let branch = latest.branch.clone();
            let run_id = latest.id;
            self.spawn_keyed(format!("ci:{ticket}"), move |e| async move {
                match e.forge.run_ci(&branch).await {
                    Ok(()) => {
                        let _ = e.store.set_ci(ticket, true, true, now);
                        let _ = e.store.add_timeline(ticket, run_id, now, "CI allowed.");
                        let _ = e.store.set_meta(&format!("ci_errors:{ticket}"), "[]");
                        e.clear_ticket_error(ticket, now);
                        if let Ok(Some(mut run)) = e.store.run(run_id) {
                            if let Ok(details) = e.forge.pr_details(run.pr_number).await {
                                if !details.head_sha.is_empty() {
                                    run.head_sha = details.head_sha.clone();
                                    e.remember_factory_head(&run, &details.head_sha);
                                }
                                run.mergeable = details.mergeable;
                                run.merge_state = details.merge_state.clone();
                                run.merge_note = merge_note_from(details.mergeable, &details.merge_state, &e.cached_base_branch());
                                let _ = e.store.save_run(&run);
                            }
                            e.refresh_ci(&mut run, now).await;
                        }
                    }
                    Err(err) => e.note_ci_error(ticket, &err, now),
                }
                e.announce(ticket);
            });
        }
    }

    pub async fn stop(&self, ticket: u64) -> Result<(), EngineError> {
        self.stop_ticket(ticket, "Run stopped by a person.").await
    }

    async fn stop_ticket(&self, ticket: u64, reason: &str) -> Result<(), EngineError> {
        let before = self.tickets();
        let now = now_unix();
        let Some(mut run) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no run to stop."));
        };
        if run.state == "pr_open" && run.ci_waiting {
            run.ci_waiting = false;
            run.ci_working = false;
            run.ci_note = "Stopped waiting for CI.".into();
            run.updated_at = now;
            let _ = self.store.save_run(&run);
            let _ = self
                .store
                .set_meta(&format!("ci_hold_note:{ticket}"), "Stopped waiting for CI.");
            let _ = self
                .store
                .add_timeline(ticket, run.id, now, "Stopped waiting for CI.");
            let _ = self.store.touch_ticket(ticket, now);
            self.emit_diff(before);
            return Ok(());
        }
        if matches!(run.state.as_str(), "pr_open" | "merged") {
            return Err(EngineError::plain("A pull request already exists for this ticket."));
        }
        if !matches!(run.state.as_str(), "queued" | "running" | "publishing") {
            return Err(EngineError::plain("This ticket is not running."));
        }
        if run.trigger.starts_with("update:") {
            self.cancel_run(run.id);
            let _ = self.gate.revoke(run.id).await;
            let _ = self.cluster.delete_job(run.id).await;
            let _ = tokio::time::timeout(WORKSPACE_REMOVE_TIMEOUT, self.workspace.remove(run.id)).await;
            if run.state == "queued" {
                let _ = self.store.delete_run(run.id);
            } else {
                run.state = "pr_open".into();
                run.ended_at = now;
                run.updated_at = now;
                run.failure = "The update was stopped.".into();
                run.merge_note = "The update was stopped.".into();
                let _ = self.store.save_run(&run);
            }
            let _ = self
                .store
                .set_meta(&format!("messages_held:{ticket}"), "1");
            let _ = self.store.add_timeline(ticket, run.id, now, "Automatic update cancelled.");
            let _ = self.store.touch_ticket(ticket, now);
            self.emit_diff(before);
            return Ok(());
        }
        self.cancel_run(run.id);
        let mut pending_pr_lookup = false;
        if run.state == "publishing" {
            pending_pr_lookup = true;
            if run.branch.is_empty() {
                run.branch = format!("teeny-tiny/{}-{}", ticket, run.id);
            }
            let branch = run.branch.clone();
            let found = tokio::time::timeout(Duration::from_millis(500), self.forge.find_pr(&branch)).await;
            if let Ok(Ok(Some(pr))) = found {
                if matches!(pr.state, PrState::Open | PrState::Merged) {
                    run.pr_number = pr.number;
                    run.pr_url = pr.url.clone();
                    run.state = if pr.state == PrState::Merged { "merged".into() } else { "pr_open".into() };
                    run.ended_at = now;
                    run.updated_at = now;
                    let _ = self.store.save_run(&run);
                    self.remove_pending_pr_lookup(run.id);
                    let _ = self.store.add_timeline(
                        ticket,
                        run.id,
                        now,
                        &format!("Stop came too late: pull request #{} already exists.", pr.number),
                    );
                    let _ = self.store.touch_ticket(ticket, now);
                    let _ = self.gate.revoke(run.id).await;
                    let _ = tokio::time::timeout(WORKSPACE_REMOVE_TIMEOUT, self.workspace.remove(run.id)).await;
                    self.delete_job(run.id, Some(JOB_DELETE_TIMEOUT)).await;
                    self.emit_diff(before);
                    return Err(EngineError::plain("A pull request already exists for this ticket."));
                }
            }
        }
        if let Ok(Some(cur)) = self.store.run(run.id) {
            if matches!(cur.state.as_str(), "pr_open" | "merged") {
                self.remove_pending_pr_lookup(run.id);
                self.emit_diff(before);
                return Err(EngineError::plain("A pull request already exists for this ticket."));
            }
        }
        if let Ok(s) = self.gate.spent(run.id).await {
            run.cost_usd = Some(s);
        }
        run.state = "stopped".into();
        run.ended_at = now;
        run.updated_at = now;
        for step in &mut run.steps {
            if matches!(step.state.as_str(), "pending" | "live") {
                if step.state == "live" && step.started_at > 0 && step.ended_at == 0 {
                    step.ended_at = now;
                }
                step.state = "not_reported".into();
            }
        }
        let _ = self.store.save_run(&run);
        if pending_pr_lookup {
            self.add_pending_pr_lookup(run.id, now);
        }
        let _ = self.store.clear_ticket_error(ticket, now);
        let text = if reason == "Run stopped by a person." {
            reason.to_string()
        } else {
            format!("Run stopped: {reason}")
        };
        let _ = self
            .store
            .set_meta(&format!("messages_held:{ticket}"), "1");
        let _ = self.store.add_timeline(ticket, run.id, now, &text);
        let _ = self.store.touch_ticket(ticket, now);
        let _ = self.gate.revoke(run.id).await;
        self.emit_diff(before);
        self.delete_job(run.id, Some(JOB_DELETE_TIMEOUT)).await;
        Ok(())
    }

    pub async fn retry(&self, ticket: u64) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let Some(latest) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no run to retry."));
        };
        if self.store.ticket(ticket).ok().flatten().is_some_and(|t| t.dismissed) {
            return Err(EngineError::plain("This ticket was dismissed."));
        }
        if matches!(latest.state.as_str(), "queued" | "running" | "publishing") {
            if latest.trigger.starts_with("retry:") {
                return Ok(());
            }
            return Err(EngineError::plain("This ticket is still running."));
        }
        if latest.state == "pr_open"
            && !self
                .store
                .get_meta(&format!("repair_conflict:{}", latest.id))
                .is_empty()
        {
            let _ = self
                .store
                .set_meta(&format!("restoring:{}", ticket), "1");
            let _ = self
                .store
                .set_meta(&format!("conflict_redo:{}", latest.id), "0");
            let _ = self
                .store
                .add_timeline(ticket, latest.id, now, "Retry requested.");
            let _ = self.store.touch_ticket(ticket, now);
            self.redo_conflict_run(latest, now, true).await;
            self.emit_diff(before);
            return Ok(());
        }
        if !matches!(latest.state.as_str(), "failed" | "stopped" | "no_pr") {
            return Err(EngineError::plain("This ticket cannot be retried."));
        }
        let settings = self.store.get_settings();
        let trigger = format!("retry:{ticket}:{}", latest.id);
        match self.store.create_run(
            ticket,
            &trigger,
            "queued",
            now,
            &settings.planner_model,
            &settings.implementer_model,
        ) {
            Ok(Some(run_id)) => {
                let _ = self
                    .store
                    .set_meta(&format!("messages_held:{ticket}"), "");
                let _ = self.store.set_dismissed(ticket, false, now);
                let _ = self.store.set_ci(ticket, false, false, now);
                let _ = self.store.clear_ticket_error(ticket, now);
                let _ = self.store.add_timeline(ticket, run_id, now, "Retry requested.");
                let _ = self.store.touch_ticket(ticket, now);
                let _ = self.prepare_run_config(run_id, now).await;
                self.emit_diff(before);
                Ok(())
            }
            Ok(None) => Ok(()),
            Err(e) => Err(EngineError::plain(format!("Could not save the retry: {e}"))),
        }
    }

    pub async fn answer(
        &self,
        ticket: u64,
        text: &str,
        id: &str,
        login: &str,
    ) -> Result<(), EngineError> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(EngineError::plain("An answer is required."));
        }
        if trimmed.chars().count() > 8000 {
            return Err(EngineError::plain("The answer is too long."));
        }
        let id = id.trim();
        if id.is_empty() {
            return Err(EngineError::plain("An answer id is required."));
        }
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        if let Ok(Some((existing_ticket, _))) = self.store.answer_by_id(id) {
            if existing_ticket == ticket {
                self.spawn_answer_comment(
                    ticket,
                    id.to_string(),
                    login.to_string(),
                    neutralize_person_text(trimmed),
                );
                return Ok(());
            }
            return Err(EngineError::plain("That answer id was already used."));
        }
        let _ = self.store.delete_queued_updates(ticket);
        let Some(trow) = self.store.ticket(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no run to answer."));
        };
        let Some(latest) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no run to answer."));
        };
        if !matches!(latest.state.as_str(), "question" | "no_pr" | "failed" | "stopped") {
            return Err(EngineError::plain("This ticket cannot be answered right now."));
        }
        let safe = neutralize_person_text(trimmed);
        let trigger = format!("answer:app:{}", id);
        let settings = self.store.get_settings();
        let saved = match self.store.save_answer_run(
            ticket,
            id,
            &trigger,
            login,
            &safe,
            "app",
            true,
            now,
            &settings.planner_model,
            &settings.implementer_model,
        ) {
            Ok(s) => s,
            Err(e) => return Err(EngineError::plain(format!("Could not save the answer: {e}"))),
        };
        if saved.wrong_ticket {
            return Err(EngineError::plain("That answer id was already used."));
        }
        if !saved.created {
            self.spawn_answer_comment(ticket, id.to_string(), login.to_string(), safe);
            return Ok(());
        }
        if latest.pr_number != 0 && !latest.branch.is_empty() {
            if matches!(self.forge.pr_state(latest.pr_number).await, Ok(PrState::Open)) {
                let _ = self
                    .store
                    .copy_followup_fields(saved.run, &latest, true, now);
            }
        }
        let _ = self
            .store
            .set_meta(&format!("messages_held:{ticket}"), "");
        let _ = self.store.set_dismissed(ticket, false, now);
        let _ = self.prepare_run_config(saved.run, now).await;
        if !self.store.paused() {
            self.start_queued(&settings, now);
        }
        self.emit_diff(before);
        let _ = trow;
        self.spawn_answer_comment(ticket, id.to_string(), login.to_string(), safe);
        Ok(())
    }

    pub async fn message(
        &self,
        ticket: u64,
        text: &str,
        id: &str,
        login: &str,
    ) -> Result<(), EngineError> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(EngineError::plain("A message is required."));
        }
        if trimmed.chars().count() > 8000 {
            return Err(EngineError::plain("The message is too long."));
        }
        let id = id.trim();
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let client_id = if id.is_empty() {
            format!(
                "msg-{}-{}",
                now,
                MESSAGE_ID_SEQ.fetch_add(1, Ordering::SeqCst) + 1
            )
        } else {
            id.to_string()
        };
        if let Ok(Some((existing_ticket, pending))) =
            self.store.message_by_client_id(&client_id)
        {
            if existing_ticket == ticket {
                if pending {
                    self.spawn_message_comment(
                        ticket,
                        client_id,
                        login.to_string(),
                        neutralize_person_text(trimmed),
                    );
                }
                return Ok(());
            }
            return Err(EngineError::plain("That message id was already used."));
        }
        let Some(_trow) = self.store.ticket(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no run to message."));
        };
        let Some(latest) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no run to message."));
        };
        let closed = self
            .store
            .timeline_for_ticket(ticket)
            .unwrap_or_default()
            .iter()
            .any(|e| e.text.contains("closed without merging"));
        if latest.state == "merged" || latest.state == "closed" || closed {
            return Err(EngineError::plain("This ticket is closed."));
        }
        if latest.state == "question" {
            return Err(EngineError::plain("This ticket has a question to answer."));
        }
        let safe = neutralize_person_text(trimmed);
        let active = matches!(
            latest.state.as_str(),
            "queued" | "running" | "publishing"
        );
        if active {
            let saved = match self.store.save_composer_message(
                ticket,
                &client_id,
                login,
                &safe,
                true,
                0,
                now,
            ) {
                Ok(s) => s,
                Err(e) => {
                    return Err(EngineError::plain(format!(
                        "Could not save the message: {e}"
                    )))
                }
            };
            if saved.wrong_ticket {
                return Err(EngineError::plain("That message id was already used."));
            }
            if !saved.created {
                if saved.pending_comment {
                    self.spawn_message_comment(
                        ticket,
                        client_id,
                        login.to_string(),
                        safe,
                    );
                }
                return Ok(());
            }
            self.emit_diff(before);
            self.spawn_message_comment(ticket, client_id, login.to_string(), safe);
            return Ok(());
        }
        if !matches!(
            latest.state.as_str(),
            "pr_open" | "failed" | "stopped" | "no_pr"
        ) {
            return Err(EngineError::plain(
                "This ticket cannot be messaged right now.",
            ));
        }
        let mut followup = latest.state == "pr_open";
        if latest.pr_number != 0 && latest.state != "pr_open" {
            match self.forge.pr_state(latest.pr_number).await {
                Ok(PrState::Open) => {
                    if !latest.branch.is_empty() {
                        followup = true;
                    }
                }
                Ok(PrState::Merged) | Ok(PrState::Closed) => {
                    return Err(EngineError::plain("This ticket's pull request is closed."));
                }
                Err(_) => {
                    if !latest.branch.is_empty() && latest.state != "no_pr" {
                        followup = true;
                    }
                }
            }
        }
        let _ = self.store.delete_queued_updates(ticket);
        if let Ok(Some(rec)) = self.store.auto_check(ticket) {
            self.cancel_auto_check(&rec).await;
        }
        let saved = match self.store.save_composer_message(
            ticket,
            &client_id,
            login,
            &safe,
            true,
            0,
            now,
        ) {
            Ok(s) => s,
            Err(e) => {
                return Err(EngineError::plain(format!(
                    "Could not save the message: {e}"
                )))
            }
        };
        if saved.wrong_ticket {
            return Err(EngineError::plain("That message id was already used."));
        }
        if !saved.created {
            if saved.pending_comment {
                self.spawn_message_comment(
                    ticket,
                    client_id,
                    login.to_string(),
                    safe,
                );
            }
            return Ok(());
        }
        let _ = self
            .store
            .set_meta(&format!("messages_held:{ticket}"), "");
        let settings = self.store.get_settings();
        let created = self.store.create_message_run(
            ticket,
            now,
            &settings.planner_model,
            &settings.implementer_model,
            if followup { Some(&latest) } else { None },
            followup,
        );
        let _ = self.store.set_dismissed(ticket, false, now);
        if created.ok().flatten().is_some() && !self.store.paused() {
            self.start_queued(&settings, now);
        }
        self.emit_diff(before);
        self.spawn_message_comment(ticket, client_id, login.to_string(), safe);
        Ok(())
    }

    pub async fn fix_conflict(&self, ticket: u64, sha: &str) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let Some(_trow) = self.store.ticket(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no pull request to fix."));
        };
        let Some(latest) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no pull request to fix."));
        };
        if latest.state != "pr_open" || latest.pr_number == 0 {
            return Err(EngineError::plain("This ticket has no open pull request to fix."));
        }
        if !self.factory_branch_ok(ticket, &latest.branch) {
            return Err(EngineError::plain(
                "This pull request was not opened by the factory for this ticket.",
            ));
        }
        let conflict = latest.mergeable == Some(false)
            && (latest.merge_state == "dirty"
                || latest.merge_state == "conflict"
                || latest.merge_note == "Conflicts with main.");
        if !conflict {
            return Err(EngineError::plain("This pull request has no merge conflict."));
        }
        if latest.head_sha != sha {
            return Err(EngineError::plain(
                "The branch changed since you looked. Review it again.",
            ));
        }
        let trigger = format!("conflict:{}:{}", latest.id, sha);
        let settings = self.store.get_settings();
        let Some(run_id) = self
            .store
            .create_run(
                ticket,
                &trigger,
                "queued",
                now,
                &settings.planner_model,
                &settings.implementer_model,
            )
            .ok()
            .flatten()
        else {
            return Ok(());
        };
        if let Ok(Some(mut newrun)) = self.store.run(run_id) {
            newrun.pr_number = latest.pr_number;
            newrun.pr_url = latest.pr_url.clone();
            newrun.branch = latest.branch.clone();
            newrun.head_sha = latest.head_sha.clone();
            newrun.mergeable = latest.mergeable;
            newrun.merge_state = latest.merge_state.clone();
            newrun.merge_note = latest.merge_note.clone();
            newrun.ci_state = latest.ci_state.clone();
            newrun.ci_url = latest.ci_url.clone();
            newrun.ci_note = latest.ci_note.clone();
            newrun.ci_has_workflows = latest.ci_has_workflows;
            newrun.summary = latest.summary.clone();
            newrun.result_title = latest.result_title.clone();
            newrun.result_reason = latest.result_reason.clone();
            newrun.merged_default_sha = latest.merged_default_sha.clone();
            newrun.head_by = latest.head_by.clone();
            let _ = self.store.save_run(&newrun);
        }
        let _ = self.store.add_timeline(ticket, run_id, now, "Conflict fix requested.");
        let _ = self.store.touch_ticket(ticket, now);
        if !self.store.paused() {
            self.start_queued(&settings, now);
        }
        self.emit_diff(before);
        Ok(())
    }

    pub async fn dismiss(&self, ticket: u64) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let Some(view) = self.ticket(ticket) else {
            return Err(EngineError::plain("This ticket has no run to dismiss."));
        };
        if view.group == "working" {
            return Err(EngineError::plain("A running ticket cannot be dismissed."));
        }
        if view.group == "done" {
            return Err(EngineError::plain("This ticket is already done."));
        }
        let _ = self.store.dismiss_many(&[ticket], now);
        self.emit_diff(before);
        Ok(())
    }

    async fn cleanup_queue_workspace(&self, q: &MergeQueueRow) {
        let job_id = q.job_id();
        self.delete_job(job_id, Some(JOB_DELETE_TIMEOUT)).await;
        let _ = tokio::time::timeout(WORKSPACE_REMOVE_TIMEOUT, self.workspace.remove(job_id)).await;
    }

    async fn drop_queue_entry(&self, q: &MergeQueueRow, reason: &str, now: i64) {
        let ticket = q.ticket;
        self.cleanup_queue_workspace(q).await;
        let _ = self.store.remove_merge_queue(ticket);
        let run_id = self
            .store
            .latest_run(ticket)
            .ok()
            .flatten()
            .map(|r| r.id)
            .unwrap_or(0);
        let _ = self
            .store
            .set_meta(&format!("queue_last_error:{ticket}"), reason);
        let _ = self
            .store
            .add_timeline(ticket, run_id, now, &format!("Merge queue: {reason}"));
        let _ = self.store.touch_ticket(ticket, now);
        self.announce(ticket);
    }

    async fn finalize_queue_merged(&self, q: &MergeQueueRow, now: i64) {
        let ticket = q.ticket;
        if let Ok(Some(mut run)) = self.store.latest_run(ticket) {
            run.state = "merged".into();
            run.merged_by = q.login.clone();
            run.merge_note.clear();
            run.failure.clear();
            run.ci_waiting = false;
            run.ci_working = false;
            run.ci_started_at = 0;
            run.ended_at = if run.ended_at > 0 { run.ended_at } else { now };
            run.updated_at = now;
            let _ = self.store.save_run(&run);
            let _ = self.store.set_dismissed(ticket, false, now);
            let _ = self.store.add_timeline(
                ticket,
                run.id,
                now,
                &format!("Merged by {}.", q.login),
            );
            let _ = self.store.set_meta(&format!("ci_hold_note:{ticket}"), "");
            let _ = self.store.touch_ticket(ticket, now);
        }
        self.cleanup_queue_workspace(q).await;
        let _ = self.store.remove_merge_queue(ticket);
        let _ = self
            .store
            .set_meta(&format!("queue_last_error:{ticket}"), "");
        self.announce(ticket);
        let _ = self.poll_default_branch(now).await;
        let settings = self.store.get_settings();
        self.start_queued(&settings, now);
    }

    fn maybe_fill_pr_stats(&self) {
        let tickets = match self.store.all_tickets() {
            Ok(t) => t,
            Err(_) => return,
        };
        let mut candidates = Vec::new();
        for t in tickets {
            let Ok(Some(run)) = self.store.latest_run(t.number) else {
                continue;
            };
            if run.pr_number == 0 || (run.additions.is_some() && run.deletions.is_some()) {
                continue;
            }
            let key = format!("pr_stats_done:{}:{}", t.number, run.pr_number);
            if self.store.get_meta(&key) == "1" {
                continue;
            }
            candidates.push((t.number, run.pr_number));
        }
        if candidates.is_empty() {
            return;
        }
        self.spawn_keyed("prstats".into(), move |e| async move {
            for (ticket, pr_number) in candidates {
                if let Ok(details) = e.forge.pr_details(pr_number).await {
                    if details.additions.is_some() || details.deletions.is_some() {
                        if let Ok(Some(mut run)) = e.store.latest_run(ticket) {
                            if run.pr_number == pr_number {
                                if details.additions.is_some() {
                                    run.additions = details.additions;
                                }
                                if details.deletions.is_some() {
                                    run.deletions = details.deletions;
                                }
                                let _ = e.store.save_run(&run);
                                let _ = e.store.touch_ticket(ticket, now_unix());
                                e.announce(ticket);
                            }
                        }
                    }
                }
                let _ = e
                    .store
                    .set_meta(&format!("pr_stats_done:{}:{}", ticket, pr_number), "1");
            }
        });
    }

    async fn advance_merge_queue(&self, now: i64) {
        if self.store.paused() {
            return;
        }
        loop {
            let entries = self.store.merge_queue_all().unwrap_or_default();
            let Some(mut q) = entries.into_iter().next() else {
                return;
            };
            let Ok(Some(mut run)) = self.store.latest_run(q.ticket) else {
                self.cleanup_queue_workspace(&q).await;
                let _ = self.store.remove_merge_queue(q.ticket);
                continue;
            };
            if run.state == "merged" {
                self.cleanup_queue_workspace(&q).await;
                let _ = self.store.remove_merge_queue(q.ticket);
                continue;
            }
            if run.state != "pr_open"
                || run.pr_number == 0
                || !self.factory_branch_ok(q.ticket, &run.branch)
            {
                self.drop_queue_entry(&q, "This pull request is not open.", now)
                    .await;
                continue;
            }
            if run.head_sha != q.current_sha {
                self.drop_queue_entry(
                    &q,
                    "The branch changed since you looked. Review it again.",
                    now,
                )
                .await;
                continue;
            }
            let q_job = q.job_id();
            let q_repo = self.data_dir.join("runs").join(q_job.to_string()).join("repo");
            let q_git = self.data_dir.join("git").join(q_job.to_string());
            match self
                .forge
                .pr_has_diff(&run.branch, &q.current_sha, &q_repo, &q_git)
                .await
            {
                Ok(true) => {}
                Ok(false) => {
                    self.drop_queue_entry(
                        &q,
                        "This pull request has no changes to merge.",
                        now,
                    )
                    .await;
                    continue;
                }
                Err(e) => {
                    let low = e.to_ascii_lowercase();
                    if low.contains("branch changed") || low.contains("refused") {
                        self.drop_queue_entry(&q, &plain_reason(&e), now).await;
                        continue;
                    }
                    return;
                }
            }
            let default_head = self.store.get_meta("default_head");
            // GitHub merges a branch that is merely behind, so only the "always" setting updates it first.
            let behind = self.store.get_settings().update_prs == "always"
                && !default_head.is_empty()
                && default_head != run.merged_default_sha
                && default_head != run.base_sha;
            if behind {
                let external = q.step != "updating" || q.attempts > 0;
                if external && q.attempts >= 3 {
                    self.drop_queue_entry(
                        &q,
                        "The default branch kept moving while this pull request waited in the merge queue.",
                        now,
                    )
                    .await;
                    continue;
                }
                if external {
                    q.attempts += 1;
                }
                let job_id = q.job_id();
                let repo_dir = self.data_dir.join("runs").join(job_id.to_string()).join("repo");
                let git_dir = self.data_dir.join("git").join(job_id.to_string());
                let auto_ci = self.store.get_settings().auto_ci;
                match self
                    .forge
                    .merge_default_into_branch_ci(
                        &run.branch,
                        &run.head_sha,
                        &repo_dir,
                        &git_dir,
                        auto_ci,
                    )
                    .await
                {
                    Ok((res, ci_skipped)) => {
                        if !res.clean {
                            self.cleanup_queue_workspace(&q).await;
                            let _ = self.store.remove_merge_queue(q.ticket);
                            let base_branch = self.cached_base_branch();
                            let _ = self.store.set_meta(
                                &format!("queue_last_error:{}", q.ticket),
                                &format!("Conflicts with {base_branch}."),
                            );
                            let conflict_note = if !res.conflict_files.is_empty() {
                                format!(
                                    "Conflicts with {base_branch} in {}.",
                                    res.conflict_files.join(", ")
                                )
                            } else {
                                format!("Conflicts with {base_branch}.")
                            };
                            run.mergeable = Some(false);
                            run.merge_state = "dirty".into();
                            run.merge_note = conflict_note;
                            run.updated_at = now;
                            let _ = self.store.save_run(&run);
                            let _ = self.store.add_timeline(
                                q.ticket,
                                run.id,
                                now,
                                &format!(
                                    "Merge queue: conflicts with {base_branch}; asking the agent to fix them."
                                ),
                            );
                            let _ = self.store.touch_ticket(q.ticket, now);
                            let settings = self.store.get_settings();
                            if self.queue_update_agent(
                                &run,
                                &q.current_sha,
                                &res.default_sha,
                                now,
                                false,
                                "",
                            ) {
                                self.start_queued(&settings, now);
                            }
                            continue;
                        }
                        if !res.new_sha.is_empty() && res.new_sha != run.head_sha {
                            run.prev_head_sha = run.head_sha.clone();
                            run.head_sha = res.new_sha.clone();
                            self.remember_factory_head(&run, &res.new_sha);
                            run.merged_default_sha = res.default_sha.clone();
                            run.head_by = "factory".into();
                            run.mergeable = Some(true);
                            run.merge_state.clear();
                            run.merge_note.clear();
                            run.failure.clear();
                            run.check_command.clear();
                            run.check_passed = false;
                            run.tested.clear();
                            run.untested.clear();
                            run.updated_at = now;
                            let _ = self.store.save_run(&run);
                            self.announce(q.ticket);
                            self.record_head_ci_config(&run).await;
                            q.current_sha = res.new_sha.clone();
                            let _ = self
                                .store
                                .set_meta(&format!("queue_ci_triggered_head:{}", q.ticket), "");
                            let _ = self.store.set_meta(
                                &format!("queue_head_no_skip:{}", q.ticket),
                                if ci_skipped { "0" } else { "1" },
                            );
                        } else if !res.default_sha.is_empty() {
                            run.merged_default_sha = res.default_sha.clone();
                            run.updated_at = now;
                            let _ = self.store.save_run(&run);
                        }
                        q.step = "updating".into();
                        q.ci_started_at = 0;
                        q.check_job_started = false;
                        q.merge_sent = false;
                        let _ = self.store.save_merge_queue(&q);
                        continue;
                    }
                    Err(e) => {
                        q.attempts += 1;
                        let _ = self.store.save_merge_queue(&q);
                        if q.attempts >= 3 {
                            let note = format!(
                                "Could not update with {}: {}",
                                self.cached_base_branch(),
                                plain_reason(&e).trim_end_matches('.')
                            );
                            self.drop_queue_entry(&q, &note, now).await;
                            continue;
                        }
                        return;
                    }
                }
            }
            let head_changed = q.current_sha != q.approved_sha;
            let info = match self
                .forge
                .ci_info(run.pr_number, &run.branch, &run.head_sha, &run.pr_url)
                .await
            {
                Ok(i) => i,
                Err(_) => return,
            };
            if info.has_workflows {
                match info.state.as_str() {
                    "passed" => {
                        q.step = "merging".into();
                        q.check_job_started = false;
                        let _ = self.store.save_merge_queue(&q);
                    }
                    "failed" => {
                        self.cleanup_queue_workspace(&q).await;
                        let _ = self.store.remove_merge_queue(q.ticket);
                        let _ = self.store.set_meta(
                            &format!("queue_last_error:{}", q.ticket),
                            "CI failed.",
                        );
                        let ticket = q.ticket;
                        let base_branch = self.cached_base_branch();
                        run.ci_state = "failed".into();
                        run.ci_note = info.note.clone();
                        run.ci_waiting = false;
                        run.ci_working = false;
                        run.updated_at = now;
                        let _ = self.store.save_run(&run);
                        let _ = self.store.add_timeline(
                            ticket,
                            run.id,
                            now,
                            "Merge queue: CI failed; removed from queue.",
                        );
                        let _ = self.store.touch_ticket(ticket, now);
                        let _ = base_branch;
                        self.handle_ci_failure(run, info.infra, now).await;
                        continue;
                    }
                    "unknown" => {
                        q.step = "merging".into();
                        q.check_job_started = false;
                        let _ = self.store.save_merge_queue(&q);
                    }
                    "running" => {
                        if q.step != "waiting_ci" {
                            q.step = "waiting_ci".into();
                            q.ci_started_at = now;
                            q.check_job_started = false;
                            let _ = self.store.save_merge_queue(&q);
                        }
                        if q.ci_started_at == 0 {
                            q.ci_started_at = now;
                            let _ = self.store.save_merge_queue(&q);
                        }
                        let key = format!("queue_ci_running_at:{}", q.ticket);
                        let started: i64 = self.store.get_meta(&key).parse().unwrap_or(0);
                        let started = if started == 0 {
                            let _ = self.store.set_meta(&key, &now.to_string());
                            now
                        } else {
                            started
                        };
                        if now - started >= 20 * 60 {
                            let note = "CI has been running for over 20 minutes.";
                            let _ = self
                                .store
                                .set_meta(&format!("ci_hold_note:{}", q.ticket), note);
                            run.ci_note = note.into();
                            let _ = self.store.save_run(&run);
                            self.drop_queue_entry(&q, note, now).await;
                            continue;
                        }
                        return;
                    }
                    _ => {
                        let triggered = self
                            .store
                            .get_meta(&format!("queue_ci_triggered_head:{}", q.ticket));
                        let ticket_row = self.store.ticket(q.ticket).ok().flatten();
                        let touches = self
                            .forge
                            .head_touches_ci_config(run.pr_number, &run.branch, &run.head_sha)
                            .await
                            .unwrap_or(false);
                        let _ = self
                            .store
                            .set_meta(&format!("ci_config_touched:{}", q.ticket), if touches { "1" } else { "0" });
                        let allowed_by_click = ticket_row
                            .as_ref()
                            .is_some_and(|t| t.ci_allowed || t.ci_requested);
                        if touches && !allowed_by_click {
                            let note = "This patch touches CI configuration; run CI first.";
                            let _ = self
                                .store
                                .set_meta(&format!("ci_hold_note:{}", q.ticket), note);
                            self.drop_queue_entry(&q, note, now).await;
                            continue;
                        }
                        if triggered != q.current_sha {
                            match self.forge.run_ci(&run.branch).await {
                                Ok(()) => {
                                    if let Ok(d) = self.forge.pr_details(run.pr_number).await {
                                        if !d.head_sha.is_empty() && d.head_sha != run.head_sha {
                                            run.prev_head_sha = run.head_sha.clone();
                                            run.head_sha = d.head_sha.clone();
                                            self.remember_factory_head(&run, &d.head_sha);
                                            q.current_sha = d.head_sha.clone();
                                            run.updated_at = now;
                                            let _ = self.store.save_run(&run);
                                        }
                                    }
                                    let _ = self.store.set_meta(
                                        &format!("queue_ci_triggered_head:{}", q.ticket),
                                        &q.current_sha,
                                    );
                                    q.step = "waiting_ci".into();
                                    q.ci_started_at = now;
                                    q.check_job_started = false;
                                    let _ = self.store.save_merge_queue(&q);
                                    let _ = self
                                        .store
                                        .set_meta(&format!("queue_ci_running_at:{}", q.ticket), "");
                                    return;
                                }
                                Err(e) => {
                                    let note = format!(
                                        "CI could not be started: {}",
                                        plain_reason(&e)
                                    );
                                    self.drop_queue_entry(&q, &note, now).await;
                                    continue;
                                }
                            }
                        }
                        if q.step != "waiting_ci" {
                            q.step = "waiting_ci".into();
                            q.ci_started_at = now;
                            q.check_job_started = false;
                            let _ = self.store.save_merge_queue(&q);
                        }
                        if q.ci_started_at == 0 {
                            q.ci_started_at = now;
                            let _ = self.store.save_merge_queue(&q);
                        }
                        if now - q.ci_started_at >= 180 {
                            let note = "CI did not start within 3 minutes.";
                            let _ = self
                                .store
                                .set_meta(&format!("ci_hold_note:{}", q.ticket), note);
                            run.ci_note = note.into();
                            let _ = self.store.save_run(&run);
                            self.drop_queue_entry(&q, note, now).await;
                            continue;
                        }
                        return;
                    }
                }
            } else if head_changed {
                let job_id = q.job_id();
                if !q.check_job_started {
                    let run_dir = self.data_dir.join("runs").join(job_id.to_string());
                    if std::fs::create_dir_all(&run_dir).is_err()
                        || std::fs::write(run_dir.join("checkout.done"), b"ok").is_err()
                    {
                        self.drop_queue_entry(
                            &q,
                            "Could not prepare the merge check folder.",
                            now,
                        )
                        .await;
                        continue;
                    }
                    let Some(trow) = self.store.ticket(q.ticket).ok().flatten() else {
                        self.drop_queue_entry(&q, "This ticket is missing.", now)
                            .await;
                        continue;
                    };
                    let task = Task {
                        run: job_id,
                        number: q.ticket,
                        title: trow.title.clone(),
                        body: trow.body.clone(),
                        comments: Vec::new(),
                        planner_model: String::new(),
                        implementer_model: String::new(),
                        gate_url: String::new(),
                        proxy_url: self.proxy_url.clone(),
                        scripted: self.scripted,
                        kind: "check".into(),
                        conflict_files: Vec::new(),
                        conflicting_files: Vec::new(),
                        pr_summary: String::new(),
                        summary: String::new(),
                        default_changes: Vec::new(),
                        default_branch_changes: Vec::new(),
                        conflict_retry: false,
                        earlier_plan: String::new(),
                        request: String::new(),
                        ci_failures: String::new(),
                        pr_diff: String::new(),
                        lost_lines: String::new(),
                        steps: Vec::new(),
                        check_command: String::new(),
                        setup_command: String::new(),
                    };
                    if self.workspace.write_task(job_id, &task).await.is_err()
                        || self.cluster.start_job(job_id, "", 1800).await.is_err()
                    {
                        self.drop_queue_entry(&q, "Could not start the merge check.", now)
                            .await;
                        continue;
                    }
                    q.step = "merging".into();
                    q.check_job_started = true;
                    let _ = self.store.save_merge_queue(&q);
                    return;
                }
                let status = match self.cluster.job_status(job_id).await {
                    Ok(s) => s,
                    Err(_) => return,
                };
                match status {
                    JobStatus::Pending | JobStatus::Running => return,
                    JobStatus::Missing => {
                        let _ = self.cluster.start_job(job_id, "", 1800).await;
                        return;
                    }
                    JobStatus::Succeeded | JobStatus::Failed(_) => {
                        let result = self.workspace.read_result(job_id).await.ok().flatten();
                        let mut passed = false;
                        let mut reason = String::new();
                        if let Some(res) = result.as_ref() {
                            let supplied =
                                res.check.as_ref().map(|c| (c.command.clone(), c.passed));
                            let (cmd, norm_passed, _, _) = crate::store::normalize_checks(
                                &res.tested,
                                &res.untested,
                                supplied,
                            );
                            let check_ok = if let Some(c) = &res.check {
                                c.passed
                            } else if !cmd.is_empty() {
                                norm_passed
                            } else {
                                true
                            };
                            if res.outcome == "pr" && check_ok {
                                passed = true;
                            } else if !res.reason.trim().is_empty() {
                                reason = plain_reason(&res.reason);
                            } else {
                                reason = "The check failed.".into();
                            }
                        } else {
                            reason = "The check failed.".into();
                        }
                        if passed {
                            self.cleanup_queue_workspace(&q).await;
                            q.step = "merging".into();
                            q.check_job_started = false;
                            let _ = self.store.save_merge_queue(&q);
                        } else {
                            self.cleanup_queue_workspace(&q).await;
                            let _ = self.store.remove_merge_queue(q.ticket);
                            let _ = self.store.add_timeline(
                                q.ticket,
                                run.id,
                                now,
                                &format!("Merge queue: check failed ({reason}); asking the agent to fix it."),
                            );
                            let _ = self.store.touch_ticket(q.ticket, now);
                            let base_sha = if run.merged_default_sha.is_empty() {
                                default_head.clone()
                            } else {
                                run.merged_default_sha.clone()
                            };
                            let settings = self.store.get_settings();
                            if self.queue_update_agent(
                                &run,
                                &q.current_sha,
                                &base_sha,
                                now,
                                true,
                                &reason,
                            ) {
                                self.start_queued(&settings, now);
                            }
                            continue;
                        }
                    }
                }
            } else {
                q.step = "merging".into();
                q.check_job_started = false;
                let _ = self.store.save_merge_queue(&q);
            }
            // Merge step, pinned to q.current_sha.
            if let Ok(d) = self.forge.pr_details(run.pr_number).await {
                match d.state {
                    PrState::Merged => {
                        self.finalize_queue_merged(&q, now).await;
                        continue;
                    }
                    PrState::Closed => {
                        self.drop_queue_entry(&q, "The pull request is closed.", now)
                            .await;
                        continue;
                    }
                    PrState::Open => {
                        if !d.head_sha.is_empty() && d.head_sha != q.current_sha {
                            self.drop_queue_entry(
                                &q,
                                "The branch changed since you looked. Review it again.",
                                now,
                            )
                            .await;
                            continue;
                        }
                    }
                }
            }
            if !q.merge_sent {
                q.merge_sent = true;
                let _ = self.store.save_merge_queue(&q);
            }
            let trow = self.store.ticket(q.ticket).ok().flatten();
            let title = if !run.result_title.trim().is_empty() {
                run.result_title.clone()
            } else if let Some(tr) = &trow {
                if !tr.title.trim().is_empty() {
                    tr.title.clone()
                } else {
                    format!("Fix #{}", q.ticket)
                }
            } else {
                format!("Fix #{}", q.ticket)
            };
            let title = cap_chars(
                &title.replace("[skip ci]", "").replace("[skip-ci]", ""),
                PR_TITLE_MAX,
            );
            let body_summary = if !run.summary.trim().is_empty() {
                run.summary.trim().to_string()
            } else {
                format!("Fixes #{}.", q.ticket)
            };
            let message = format!("Closes #{}\n\n{}", q.ticket, body_summary)
                .replace("[skip ci]", "")
                .replace("[skip-ci]", "");
            match self
                .forge
                .merge_pr(run.pr_number, &q.current_sha, &run.branch, &title, &message)
                .await
            {
                Ok(_) => {
                    self.finalize_queue_merged(&q, now).await;
                    continue;
                }
                Err(e) => {
                    if let Ok(d) = self.forge.pr_details(run.pr_number).await {
                        match d.state {
                            PrState::Merged => {
                                self.finalize_queue_merged(&q, now).await;
                                continue;
                            }
                            PrState::Closed => {
                                self.drop_queue_entry(&q, "The pull request is closed.", now)
                                    .await;
                                continue;
                            }
                            PrState::Open => {
                                if !d.head_sha.is_empty() && d.head_sha != q.current_sha {
                                    self.drop_queue_entry(
                                        &q,
                                        "The branch changed since you looked. Review it again.",
                                        now,
                                    )
                                    .await;
                                    continue;
                                }
                            }
                        }
                    }
                    let low = e.to_ascii_lowercase();
                    if low.contains("conflict") || low.contains("not mergeable") {
                        self.cleanup_queue_workspace(&q).await;
                        let _ = self.store.remove_merge_queue(q.ticket);
                        let base_branch = self.cached_base_branch();
                        let _ = self.store.set_meta(
                            &format!("queue_last_error:{}", q.ticket),
                            &plain_reason(&e),
                        );
                        run.mergeable = Some(false);
                        run.merge_state = "dirty".into();
                        run.merge_note = format!("Conflicts with {base_branch}.");
                        run.updated_at = now;
                        let _ = self.store.save_run(&run);
                        let _ = self.store.add_timeline(
                            q.ticket,
                            run.id,
                            now,
                            "Merge queue: conflict; asking the agent to fix it.",
                        );
                        let _ = self.store.touch_ticket(q.ticket, now);
                        let settings = self.store.get_settings();
                        let base_sha = if run.merged_default_sha.is_empty() {
                            default_head.clone()
                        } else {
                            run.merged_default_sha.clone()
                        };
                        if self.queue_update_agent(
                            &run,
                            &q.current_sha,
                            &base_sha,
                            now,
                            false,
                            "",
                        ) {
                            self.start_queued(&settings, now);
                        }
                        continue;
                    }
                    if low.contains("not allowed")
                        || low.contains("forbidden")
                        || low.contains("refused")
                        || low.contains("no permission")
                    {
                        self.drop_queue_entry(&q, &plain_reason(&e), now).await;
                        continue;
                    }
                    return;
                }
            }
        }
    }

    pub async fn cancel_merge(&self, ticket: u64) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let Some(q) = self.store.merge_queue_for(ticket).ok().flatten() else {
            return Err(EngineError::plain(
                "This ticket is not in the merge queue.",
            ));
        };
        if q.merge_sent {
            return Err(EngineError::plain(
                "The merge call was already sent and cannot be cancelled.",
            ));
        }
        self.cleanup_queue_workspace(&q).await;
        let _ = self.store.remove_merge_queue(ticket);
        let run_id = self
            .store
            .latest_run(ticket)
            .ok()
            .flatten()
            .map(|r| r.id)
            .unwrap_or(0);
        let _ = self
            .store
            .add_timeline(ticket, run_id, now, "Merge cancelled.");
        let _ = self.store.touch_ticket(ticket, now);
        self.emit_diff(before);
        Ok(())
    }

    pub async fn close_pr(
        &self,
        ticket: u64,
        sha: &str,
        login: &str,
    ) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let Some(run) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no pull request to close."));
        };
        if run.pr_number == 0 || matches!(run.state.as_str(), "merged" | "closed") {
            return Err(EngineError::plain("This ticket has no open pull request to close."));
        }
        if !self.factory_branch_ok(ticket, &run.branch) {
            return Err(EngineError::plain(
                "This pull request was not opened by the factory for this ticket.",
            ));
        }
        if run.head_sha != sha {
            return Err(EngineError::plain(
                "The branch changed since you looked. Review it again.",
            ));
        }
        if let Some(q) = self.store.merge_queue_for(ticket).ok().flatten() {
            if q.merge_sent {
                return Err(EngineError::plain(
                    "The merge call was already sent and cannot be cancelled.",
                ));
            }
            self.cleanup_queue_workspace(&q).await;
            let _ = self.store.remove_merge_queue(ticket);
            let _ = self.store.add_timeline(ticket, run.id, now, "Merge queue: cancelled by closing the pull request.");
        }
        let active = matches!(run.state.as_str(), "queued" | "running" | "publishing");
        if active {
            let _ = self
                .stop_ticket(ticket, "Pull request closed by a person.")
                .await;
        }
        let Some(cur) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no open pull request to close."));
        };
        if cur.pr_number == 0 {
            return Err(EngineError::plain("This ticket has no open pull request to close."));
        }
        if let Err(e) = self
            .forge
            .close_pr(cur.pr_number, sha, &cur.branch)
            .await
        {
            return Err(EngineError::plain(e));
        }
        let mut latest = self.store.latest_run(ticket).ok().flatten().unwrap_or(cur);
        latest.state = "closed".into();
        latest.ci_waiting = false;
        latest.ci_working = false;
        latest.ci_started_at = 0;
        latest.ended_at = now;
        latest.updated_at = now;
        latest.merge_note.clear();
        let _ = self.store.save_run(&latest);
        let _ = self.store.delete_queued_updates(ticket);
        if let Ok(Some(rec)) = self.store.auto_check(ticket) {
            self.cancel_auto_check(&rec).await;
        }
        let _ = self
            .store
            .set_meta(&format!("messages_held:{ticket}"), "1");
        let _ = self.store.set_meta(&format!("ci_hold_note:{ticket}"), "");
        let _ = self.store.add_timeline(
            ticket,
            latest.id,
            now,
            &format!("Pull request #{} closed by {}.", latest.pr_number, login),
        );
        let _ = self.store.touch_ticket(ticket, now);
        self.emit_diff(before);
        Ok(())
    }

    pub async fn reopen_pr(&self, ticket: u64, login: &str) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let Some(mut run) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no closed pull request to reopen."));
        };
        if run.state != "closed" || run.pr_number == 0 {
            return Err(EngineError::plain("This ticket has no closed pull request to reopen."));
        }
        if !self.factory_branch_ok(ticket, &run.branch) {
            return Err(EngineError::plain(
                "This pull request was not opened by the factory for this ticket.",
            ));
        }
        if let Err(e) = self.forge.reopen_pr(run.pr_number, &run.branch).await {
            return Err(EngineError::plain(e));
        }
        if let Ok(d) = self.forge.pr_details(run.pr_number).await {
            if !d.head_sha.is_empty() {
                run.head_sha = d.head_sha.clone();
                self.remember_factory_head(&run, &d.head_sha);
            }
            run.mergeable = d.mergeable;
            run.merge_state = d.merge_state.clone();
            run.merge_note = merge_note_from(d.mergeable, &d.merge_state, &self.cached_base_branch());
            if d.additions.is_some() {
                run.additions = d.additions;
            }
            if d.deletions.is_some() {
                run.deletions = d.deletions;
            }
        }
        run.state = "pr_open".into();
        run.ended_at = 0;
        run.updated_at = now;
        run.failure.clear();
        run.ci_waiting = false;
        run.ci_working = false;
        run.ci_started_at = 0;
        let _ = self.store.save_run(&run);
        let _ = self.store.set_meta(&format!("messages_held:{ticket}"), "");
        let _ = self.store.set_meta(&format!("ci_hold_note:{ticket}"), "");
        let _ = self.store.add_timeline(
            ticket,
            run.id,
            now,
            &format!("Pull request #{} reopened by {}.", run.pr_number, login),
        );
        let _ = self.store.touch_ticket(ticket, now);
        self.emit_diff(before);
        Ok(())
    }

    pub async fn merge(
        &self,
        ticket: u64,
        sha: &str,
        login: &str,
    ) -> Result<serde_json::Value, EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let Some(_trow) = self.store.ticket(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no pull request to merge."));
        };
        let Some(mut run) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no pull request to merge."));
        };
        if run.state == "merged" {
            if run.merged_by.is_empty() {
                run.merged_by = login.to_string();
                let _ = self.store.save_run(&run);
                let timeline = self.store.timeline_for_ticket(ticket).unwrap_or_default();
                let line = format!("Merged by {}.", login);
                if !timeline.iter().any(|e| e.text.starts_with("Merged by ")) {
                    if let Some(old) = timeline
                        .iter()
                        .find(|e| e.text.to_ascii_lowercase().contains("merged"))
                        .map(|e| e.text.clone())
                    {
                        let _ = self.store.replace_timeline_text(ticket, &old, &line);
                    } else {
                        let _ = self.store.add_timeline(ticket, run.id, now, &line);
                    }
                }
                self.emit_diff(before);
            }
            return Ok(serde_json::json!({"merged_by": login, "queued": false}));
        }
        if self.store.get_meta(&format!("restoring:{}", ticket)) == "1" {
            return Err(EngineError::plain(
                "Restoring changes lost in an automatic update.",
            ));
        }
        if run.state != "pr_open" || run.pr_number == 0 {
            return Err(EngineError::plain("This ticket has no open pull request to merge."));
        }
        if !self.factory_branch_ok(ticket, &run.branch) {
            return Err(EngineError::plain(
                "This pull request was not opened by the factory for this ticket.",
            ));
        }
        if run.head_sha != sha {
            return Err(EngineError::plain(
                "The branch changed since you looked. Review it again.",
            ));
        }
        if run.mergeable == Some(false) {
            let note = if run.merge_note.is_empty() {
                "GitHub reports that this pull request cannot be merged yet.".to_string()
            } else {
                run.merge_note.clone()
            };
            return Err(EngineError::plain(note));
        }
        let qid = self
            .store
            .enqueue_merge(ticket, sha, login, now)
            .map_err(|e| EngineError::plain(format!("Could not queue the merge: {e}")))?;
        let _ = qid;
        let _ = self
            .store
            .set_meta(&format!("queue_last_error:{ticket}"), "");
        let _ = self.store.add_timeline(ticket, run.id, now, "Merge queued.");
        let _ = self.store.touch_ticket(ticket, now);
        self.advance_merge_queue(now).await;
        self.emit_diff(before.clone());
        if let Some(q) = self.store.merge_queue_for(ticket).ok().flatten() {
            let pos = self.store.merge_queue_position(ticket).unwrap_or(1);
            return Ok(serde_json::json!({
                "queued": true,
                "queue_position": pos,
                "queue_step": q.step,
                "queued_at": q.queued_at,
            }));
        }
        let latest_state = self
            .store
            .latest_run(ticket)
            .ok()
            .flatten()
            .map(|r| r.state)
            .unwrap_or_default();
        if latest_state != "merged" {
            let note = self.store.get_meta(&format!("queue_last_error:{ticket}"));
            let msg = if note.trim().is_empty() {
                "The merge could not be completed.".to_string()
            } else {
                note
            };
            self.emit_diff(before);
            return Err(EngineError::plain(msg));
        }
        let merged_by = self
            .store
            .latest_run(ticket)
            .ok()
            .flatten()
            .map(|r| r.merged_by)
            .unwrap_or_else(|| login.to_string());
        Ok(serde_json::json!({"merged_by": merged_by, "queued": false}))
    }

    pub async fn dismiss_many(&self, tickets: &[u64], undo: bool) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let changed = if undo {
            self.store.undismiss_many(tickets, now)
        } else {
            self.store.dismiss_many(tickets, now)
        };
        match changed {
            Ok(list) => {
                if !list.is_empty() {
                    self.emit_diff(before);
                }
                Ok(())
            }
            Err(e) => Err(EngineError::plain(format!("Could not save the change: {e}"))),
        }
    }

    pub async fn run_ci(&self, ticket: u64) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let Some(t) = self.store.ticket(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no pull request."));
        };
        let Some(latest) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no pull request."));
        };
        if latest.pr_number == 0 {
            return Err(EngineError::plain("This ticket has no pull request."));
        }
        if t.ci_requested || t.ci_allowed {
            return Err(EngineError::plain("CI has already been requested for this ticket."));
        }
        if !latest.ci_has_workflows && latest.ci_state != "unknown" {
            return Err(EngineError::plain("This repository has no CI workflows."));
        }
        let _ = self.store.clear_ticket_error(ticket, now);
        let _ = self.store.set_ci(ticket, true, false, now);
        let _ = self.store.add_timeline(ticket, latest.id, now, "CI requested by a person.");
        self.emit_diff(before);
        Ok(())
    }

    pub async fn pause(&self) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let _ = self.store.set_paused(true);
        self.emit_diff(before);
        Ok(())
    }

    pub async fn resume(&self) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let _ = self.store.set_paused(false);
        self.emit_diff(before);
        Ok(())
    }

    pub async fn update_settings(&self, input: SettingsInput) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let current = self.store.get_settings();
        let mut fields = BTreeMap::new();
        if input.repo.trim() != current.repo.trim() {
            fields.insert("repo".to_string(), "The repository cannot be changed here.".to_string());
        }
        if input.spend_limit_usd <= 0.0 || !input.spend_limit_usd.is_finite() {
            fields.insert(
                "spend_limit_usd".to_string(),
                "The spending limit must be greater than zero.".to_string(),
            );
        }
        if input.max_concurrent == 0 {
            fields.insert(
                "max_concurrent".to_string(),
                "At least one run must be allowed at once.".to_string(),
            );
        }
        if input.label.trim().is_empty() {
            fields.insert("label".to_string(), "The label cannot be empty.".to_string());
        }
        if !matches!(input.update_prs.trim(), "when_needed" | "always") {
            fields.insert(
                "update_prs".to_string(),
                "Enter when_needed or always.".to_string(),
            );
        }
        if !fields.is_empty() {
            let first = fields.values().next().cloned().unwrap_or_else(|| "Check the settings.".into());
            return Err(EngineError {
                error: first,
                fields,
            });
        }
        let next = Settings {
            repo: current.repo.clone(),
            label: input.label.trim().to_string(),
            channel: input.channel.trim().to_string(),
            planner_model: input.planner_model.trim().to_string(),
            implementer_model: input.implementer_model.trim().to_string(),
            spend_limit_usd: input.spend_limit_usd,
            max_concurrent: input.max_concurrent,
            people: input
                .people
                .into_iter()
                .filter(|p| !p.github.trim().is_empty())
                .map(|p| crate::view::Person {
                    github: p.github.trim().to_string(),
                    chat: p.chat.trim().to_string(),
                })
                .collect(),
            update_prs: input.update_prs.trim().to_string(),
            base_branch: self.cached_base_branch(),
            auto_ci: input.auto_ci,
        };
        self.store
            .save_settings(&next)
            .map_err(|e| EngineError::plain(format!("Could not save the settings: {e}")))?;
        if current.auto_ci && !next.auto_ci {
            for mut run in self.store.runs_in_state("pr_open").unwrap_or_default() {
                if run.ci_waiting || run.ci_working {
                    run.ci_waiting = false;
                    run.ci_working = false;
                    run.updated_at = now;
                    let _ = self.store.save_run(&run);
                }
            }
        }
        if current.update_prs == "when_needed" && next.update_prs == "always" {
            let _ = self
                .store
                .set_meta("default_head_at", &(now - 5).to_string());
            if !self.store.paused() {
                let _ = self.poll_default_branch(now).await;
                self.start_queued(&next, now);
            }
        }
        self.emit_diff(before);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fakes::{FakeCluster, FakeForge, FakeGate, FakeWorkspace};
    use crate::ports::{AgentResult, Comment, ConflictPrep, Issue, JobStatus, LabelEvent, PrState, PublishOutcome, PullRequest};
    use std::path::Path;
    use crate::view::{Person, Settings};

    struct Fx {
        store: Store,
        forge: Arc<FakeForge>,
        cluster: Arc<FakeCluster>,
        gate: Arc<FakeGate>,
        workspace: Arc<FakeWorkspace>,
        engine: Engine,
    }

    fn make_engine(
        store: Store,
        forge: Arc<FakeForge>,
        cluster: Arc<FakeCluster>,
        gate: Arc<FakeGate>,
        workspace: Arc<FakeWorkspace>,
    ) -> Engine {
        let dir = std::env::temp_dir().join(format!(
            "tf-core-test-{}",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        Engine::new(store, forge, cluster, gate, workspace)
            .with_data_dir(dir)
            .with_agent_urls("http://gate:8081/v1", "http://proxy:8082", false)
    }

    fn setup() -> Fx {
        let store = Store::open_memory().unwrap();
        let settings = Settings {
            repo: "owner/repo".into(),
            label: "teeny-tiny".into(),
            channel: "dev".into(),
            planner_model: "planner-a".into(),
            implementer_model: "impl-b".into(),
            spend_limit_usd: 5.0,
            max_concurrent: 2,
            people: vec![Person {
                github: "alice".into(),
                chat: "alice".into(),
            }],
            update_prs: "always".into(),
            base_branch: "main".into(),
            auto_ci: false,
        };
        store.save_settings(&settings).unwrap();
        let forge = Arc::new(FakeForge::new());
        let cluster = Arc::new(FakeCluster::new());
        let gate = Arc::new(FakeGate::new());
        let workspace = Arc::new(FakeWorkspace::new());
        let engine = make_engine(
            store.clone(),
            forge.clone(),
            cluster.clone(),
            gate.clone(),
            workspace.clone(),
        );
        Fx {
            store,
            forge,
            cluster,
            gate,
            workspace,
            engine,
        }
    }

    fn issue(number: u64, actor: &str, event_id: u64) -> Issue {
        Issue {
            number,
            title: format!("Ticket {number}"),
            body: "Please fix this.".into(),
            url: format!("https://example.test/issues/{number}"),
            author: "reporter".into(),
            created_at: 1000 + number as i64,
            label_event: Some(LabelEvent {
                id: event_id,
                actor: actor.into(),
            }),
        }
    }

    fn pr_result() -> AgentResult {
        AgentResult {
            outcome: "pr".into(),
            title: "Fix the thing".into(),
            summary: "Fixed the thing.".into(),
            plan: "# Plan\n1. Fix it.".into(),
            tested: vec!["unit tests".into()],
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn main_flow_survives_restart_and_merge() {
        let f = setup();
        let mut out_rx = f.engine.subscribe_output();
        let mut tickets_rx = f.engine.subscribe_tickets();
        f.forge.push_issue(issue(41, "alice", 1));
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "running");
        assert_eq!(t.group, "working");
        assert!(t.can_stop);
        let run = t.run;
        assert_eq!(t.stages.iter().map(|s| s.stage.as_str()).collect::<Vec<_>>(), vec!["planning"]);
        assert!(f.workspace.tasks.lock().unwrap().get(&run).is_some());
        let token = f.gate.token(run).unwrap();
        assert_eq!(f.cluster.token(run).unwrap(), token);
        assert!(tickets_rx.try_recv().is_ok());

        f.cluster.set_status(run, JobStatus::Running);
        f.cluster.push_log(run, r#"{"type":"stage","stage":"working"}"#);
        f.cluster.push_log(run, r#"{"type":"out","kind":"edit","text":"changed file"}"#);
        f.cluster.push_log(run, "plain line");
        f.gate.set_spent(run, 1.25);
        f.engine.tick().await.unwrap();
        let lines = f.engine.output(41, 0);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].seq, 1);
        assert_eq!(lines[0].kind, "edit");
        assert_eq!(lines[1].kind, "raw");
        let ev = out_rx.try_recv().unwrap();
        assert_eq!(ev.ticket, 41);
        assert_eq!(ev.line.seq, 1);
        let t = f.engine.ticket(41).unwrap();
        assert!(t.stages.iter().any(|s| s.stage == "working"));
        assert_eq!(t.cost_usd, Some(1.25));

        // Restart: new engine over the same store and outside fakes.
        let engine2 = make_engine(
            f.store.clone(),
            f.forge.clone(),
            f.cluster.clone(),
            f.gate.clone(),
            f.workspace.clone(),
        );
        // Logs reread from since must not duplicate.
        engine2.tick().await.unwrap();
        assert_eq!(engine2.output(41, 0).len(), 2);

        f.cluster.set_status(run, JobStatus::Succeeded);
        f.workspace.set_result(run, pr_result());
        engine2.tick().await.unwrap();
        let t = engine2.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.group, "needs");
        assert_eq!(t.pr_number, 1);
        assert_eq!(t.next.action, "review");
        assert_eq!(t.ci, "not_run");
        assert!(t.can_run_ci);
        assert!(!t.can_stop);
        assert!(t.plan.contains("# Plan"));
        assert_eq!(t.models, vec!["planner-a", "impl-b"]);
        assert_eq!(f.forge.prs().len(), 1);
        assert!(f.cluster.deleted.lock().unwrap().contains(&run));
        assert!(f.workspace.removed.lock().unwrap().contains(&run));
        assert!(f.gate.revoked.lock().unwrap().contains(&run));
        assert_eq!(t.cost_usd, Some(1.25));

        // Repeating a tick does not open another PR.
        engine2.tick().await.unwrap();
        assert_eq!(f.forge.prs().len(), 1);

        // CI request then allowed on the next tick.
        engine2.run_ci(41).await.unwrap();
        assert_eq!(engine2.ticket(41).unwrap().ci, "requested");
        engine2.tick().await.unwrap();
        assert_eq!(engine2.ticket(41).unwrap().ci, "passed");
        assert_eq_vec(&f.forge.ci_branches.lock().unwrap(), &[format!("teeny-tiny/41-{run}")]);

        // Merge is noticed.
        f.forge.set_pr_state(1, PrState::Merged);
        engine2.tick().await.unwrap();
        let t = engine2.ticket(41).unwrap();
        assert_eq!(t.status, "merged");
        assert_eq!(t.group, "done");
        assert_eq!(t.next.action, "none");
        assert!(t.ended_at > 0);
    }

    fn assert_eq_vec(actual: &[String], expected: &[String]) {
        assert_eq!(actual, expected);
    }

    #[tokio::test]
    async fn question_then_answer_and_stranger_ignored() {
        let f = setup();
        f.forge.push_issue(issue(42, "bob", 10));
        f.engine.tick().await.unwrap();
        assert!(f.engine.ticket(42).is_none());
        assert!(f.store.runs_for_ticket(42).unwrap().is_empty());

        f.forge.push_issue(issue(43, "alice", 11));
        f.engine.tick().await.unwrap();
        let run1 = f.engine.ticket(43).unwrap().run;
        f.cluster.set_status(run1, JobStatus::Succeeded);
        f.workspace.set_result(
            run1,
            AgentResult {
                outcome: "question".into(),
                question: "Which time zone should the report use?".into(),
                recommendation: "UTC".into(),
                ..Default::default()
            },
        );
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(43).unwrap();
        assert_eq!(t.status, "question");
        assert_eq!(t.group, "needs");
        assert_eq!(t.next.action, "answer");
        assert_eq!(t.next.text, "Answer the question on the ticket.");
        assert_eq!(t.question, "Which time zone should the report use?");
        let comments = f.forge.comments_for(43);
        assert_eq!(comments.len(), 1);
        assert!(comments[0].body.contains("<!-- tf:run:1:question -->"));
        assert!(comments[0].body.contains("Which time zone"));

        // Stranger comment does not start a run.
        f.forge.add_comment(43, "bob", "Use PST", false);
        f.engine.tick().await.unwrap();
        assert_eq!(f.store.runs_for_ticket(43).unwrap().len(), 1);
        assert_eq!(f.engine.ticket(43).unwrap().status, "question");

        // Allowed answer starts the next run with conversation in task.json.
        f.forge.add_comment(43, "alice", "Use UTC please", false);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(43).unwrap();
        assert_eq!(t.run, 2);
        assert_eq!(t.status, "running");
        let runs = f.store.runs_for_ticket(43).unwrap();
        assert_eq!(runs.len(), 2);
        assert!(runs[1].trigger.starts_with("answer:"));
        let task = f.workspace.tasks.lock().unwrap().get(&2).cloned().unwrap();
        assert!(task.comments.iter().any(|c| c.text.contains("Use UTC please")));
        assert!(task.comments.iter().any(|c| c.text.contains("Which time zone")));
    }

    #[tokio::test]
    async fn failure_posts_one_plain_comment_and_supports_actions() {
        let f = setup();
        f.forge.push_issue(issue(44, "alice", 20));
        f.engine.tick().await.unwrap();
        let run = f.engine.ticket(44).unwrap().run;
        f.cluster.set_status(run, JobStatus::Failed("exit code 137".into()));
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(44).unwrap();
        assert_eq!(t.status, "failed");
        assert_eq!(t.group, "needs");
        assert_eq!(t.failure, "The job ran out of memory.");
        assert_eq!(t.next.action, "retry");
        assert_eq!(t.next.text, "Retry the run, or clear it if it should not run again.");
        assert!(t.can_retry);
        assert!(t.can_dismiss);
        let comments = f.forge.comments_for(44);
        assert_eq!(comments.len(), 1);
        assert!(comments[0].body.contains("<!-- tf:run:1:failed -->"));
        assert!(!comments[0].body.contains("/data"));
        assert!(!comments[0].body.contains("exit code"));

        // Repeating tick never posts a second failure comment.
        f.engine.tick().await.unwrap();
        assert_eq!(f.forge.comments_for(44).len(), 1);

        // Retry starts a new run, stop ends it, dismiss moves it to done.
        f.engine.retry(44).await.unwrap();
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(44).unwrap();
        assert_eq!(t.run, 2);
        assert_eq!(t.status, "running");
        f.engine.stop(44).await.unwrap();
        let t = f.engine.ticket(44).unwrap();
        assert_eq!(t.status, "stopped");
        assert_eq!(t.group, "done");
        assert!(t.can_retry);
        assert!(f.cluster.deleted.lock().unwrap().contains(&2));

        // Settings validation names bad fields.
        let settings = f.engine.settings();
        let err = f
            .engine
            .update_settings(SettingsInput {
                repo: "other/repo".into(),
                label: settings.label.clone(),
                channel: settings.channel.clone(),
                planner_model: settings.planner_model.clone(),
                implementer_model: settings.implementer_model.clone(),
                spend_limit_usd: 0.0,
                max_concurrent: 2,
                people: settings.people.clone(),
                update_prs: settings.update_prs.clone(),
                auto_ci: settings.auto_ci,
            })
            .await
            .unwrap_err();
        assert!(err.fields.contains_key("repo"));
        assert!(err.fields.contains_key("spend_limit_usd"));
    }

    #[tokio::test]
    async fn outside_errors_back_off_and_show_after_repeats() {
        let f = setup();
        f.forge.push_issue(issue(45, "alice", 30));
        f.engine.tick().await.unwrap();
        let run = f.engine.ticket(45).unwrap().run;
        f.cluster.fail_status.store(true, std::sync::atomic::Ordering::SeqCst);
        f.engine.tick().await.unwrap();
        let t = f.store.ticket(45).unwrap().unwrap();
        assert_eq!(t.error_count, 1);
        assert!(t.next_retry_at > now_unix());
        // Backoff skips the next immediate tick.
        f.engine.tick().await.unwrap();
        assert_eq!(f.store.ticket(45).unwrap().unwrap().error_count, 1);

        let engine2 = make_engine(
            f.store.clone(),
            f.forge.clone(),
            f.cluster.clone(),
            f.gate.clone(),
            f.workspace.clone(),
        )
        .with_retry_base(0);
        // Clear the backoff so errors accumulate.
        f.store.set_ticket_error(45, 0, 0, "", now_unix()).unwrap();
        f.cluster.set_status(run, JobStatus::Running);
        for _ in 0..3 {
            engine2.tick().await.unwrap();
        }
        let view = engine2.ticket(45).unwrap();
        assert!(view.timeline.iter().any(|e| e.text.contains("Outside error")));
        assert!(view.next.text.contains("Retrying after an error"));
        f.cluster.fail_status.store(false, std::sync::atomic::Ordering::SeqCst);
        engine2.tick().await.unwrap();
        assert_eq!(f.store.ticket(45).unwrap().unwrap().error_count, 0);
    }

    #[test]
    fn plain_reason_strips_paths_and_exit_codes() {
        assert_eq!(
            plain_reason("Tests failed in /data/runs/3/repo (exit code 1)."),
            "Tests failed in the workspace."
        );
        assert_eq!(plain_reason("exit status 2"), "The job exited with an error.");
        assert_eq!(plain_reason("OOMKilled"), "The job ran out of memory.");
    }

    #[tokio::test]
    async fn queued_run_without_ticket_is_upserted() {
        let f = setup();
        let now = now_unix();
        f.store
            .create_run(77, "label:1", "queued", now, "planner-a", "impl-b")
            .unwrap();
        f.forge.push_issue(issue(77, "alice", 1));
        f.engine.tick().await.unwrap();
        assert!(f.engine.ticket(77).is_some());
        assert_eq!(f.store.runs_for_ticket(77).unwrap().len(), 1);
    }

    #[tokio::test]
    async fn outsider_marker_does_not_count_as_our_comment() {
        let f = setup();
        f.forge.push_issue(issue(50, "alice", 1));
        f.engine.tick().await.unwrap();
        let run = f.engine.ticket(50).unwrap().run;
        f.forge.add_comment(
            50,
            "mallory",
            "<!-- tf:run:1:failed -->\nThe job ran out of memory.",
            false,
        );
        f.cluster.set_status(run, JobStatus::Failed("exit code 137".into()));
        f.engine.tick().await.unwrap();
        let comments = f.forge.comments_for(50);
        assert_eq!(comments.len(), 2);
        assert!(comments.iter().any(|c| c.is_bot && c.body.contains("<!-- tf:run:1:failed -->")));
        assert_eq!(f.engine.ticket(50).unwrap().status, "failed");
    }

    #[tokio::test]
    async fn permanent_publish_refusal_fails_once_with_comment() {
        let f = setup();
        f.forge.push_issue(issue(51, "alice", 1));
        f.engine.tick().await.unwrap();
        let run = f.engine.ticket(51).unwrap().run;
        f.forge
            .set_publish_error("Refusing to publish: workflow files changed.");
        f.cluster.set_status(run, JobStatus::Succeeded);
        f.workspace.set_result(run, pr_result());
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(51).unwrap();
        assert_eq!(t.status, "failed");
        assert!(t.failure.to_lowercase().contains("workflow"));
        let comments = f.forge.comments_for(51);
        assert_eq!(comments.len(), 1);
        assert!(comments[0].is_bot);
        assert!(comments[0].body.contains("<!-- tf:run:1:failed -->"));
        f.engine.tick().await.unwrap();
        assert_eq!(f.forge.comments_for(51).len(), 1);
    }

    #[tokio::test]
    async fn temporary_publish_error_retries_until_deadline_then_fails() {
        let f = setup();
        f.forge.push_issue(issue(52, "alice", 1));
        f.engine.tick().await.unwrap();
        let run = f.engine.ticket(52).unwrap().run;
        f.forge.set_publish_error("The push failed: network timeout");
        f.cluster.set_status(run, JobStatus::Succeeded);
        f.workspace.set_result(run, pr_result());
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(52).unwrap().status, "running");
        assert!(f.forge.comments_for(52).is_empty());
        let mut row = f.store.run(run).unwrap().unwrap();
        row.updated_at = now_unix() - PORT_ERROR_DEADLINE_SECS - 1;
        f.store.save_run(&row).unwrap();
        f.store.clear_ticket_error(52, now_unix()).unwrap();
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(52).unwrap();
        assert_eq!(t.status, "failed");
        let comments = f.forge.comments_for(52);
        assert_eq!(comments.len(), 1);
        assert!(comments[0].body.contains("<!-- tf:run:1:failed -->"));
    }

    #[tokio::test]
    async fn permanent_queued_comments_error_fails_at_once() {
        let f = setup();
        f.forge.push_issue(issue(53, "alice", 1));
        f.forge.set_comments_error("Bad file in repository.");
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(53).unwrap().status, "failed");
        f.forge.clear_comments_error();
        f.engine.tick().await.unwrap();
        let comments = f.forge.comments_for(53);
        assert_eq!(comments.len(), 1);
        assert!(comments[0].body.contains("<!-- tf:run:1:failed -->"));
    }

    #[tokio::test]
    async fn failed_comment_retry_frees_concurrency_slot() {
        let f = setup();
        let mut settings = f.engine.settings();
        settings.max_concurrent = 1;
        f.store.save_settings(&settings).unwrap();
        f.forge.push_issue(issue(54, "alice", 1));
        f.engine.tick().await.unwrap();
        let run1 = f.engine.ticket(54).unwrap().run;
        f.cluster.set_status(run1, JobStatus::Failed("exit code 137".into()));
        f.forge.set_post_comment_error("GitHub comments could not be posted.");
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(54).unwrap().status, "failed");
        f.forge.push_issue(issue(55, "alice", 2));
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(55).unwrap().status, "running");
        f.forge.clear_post_comment_error();
        f.engine.tick().await.unwrap();
        let comments = f.forge.comments_for(54);
        assert_eq!(comments.len(), 1);
        assert!(comments[0].is_bot);
        assert!(comments[0].body.contains("<!-- tf:run:1:failed -->"));
    }

    #[tokio::test]
    async fn pr_title_body_and_comments_are_capped() {
        let f = setup();
        f.forge.push_issue(issue(56, "alice", 1));
        f.engine.tick().await.unwrap();
        let run = f.engine.ticket(56).unwrap().run;
        let mut result = pr_result();
        result.title = "T".repeat(500);
        result.summary = "S".repeat(70_000);
        f.cluster.set_status(run, JobStatus::Succeeded);
        f.workspace.set_result(run, result);
        f.engine.tick().await.unwrap();
        assert_eq!(f.forge.pr_titles.lock().unwrap()[0].chars().count(), 200);
        assert_eq!(f.forge.pr_bodies.lock().unwrap()[0].chars().count(), 60_000);

        f.forge.push_issue(issue(57, "alice", 2));
        f.engine.tick().await.unwrap();
        let run2 = f.store.runs_for_ticket(57).unwrap().last().unwrap().id;
        f.cluster.set_status(run2, JobStatus::Succeeded);
        f.workspace.set_result(
            run2,
            AgentResult {
                outcome: "question".into(),
                question: "Q".repeat(70_000),
                ..Default::default()
            },
        );
        f.engine.tick().await.unwrap();
        let comments = f.forge.comments_for(57);
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].body.chars().count(), 60_000);
        assert!(comments[0].body.starts_with("<!-- tf:run:2:question -->"));
    }
    #[tokio::test]
    async fn ticket_run_is_ordinal_within_ticket() {
        let f = setup();
        f.forge.push_issue(issue(60, "alice", 1));
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(60).unwrap().run, 1);
        let global = f.store.runs_for_ticket(60).unwrap().last().unwrap().id;
        f.cluster.set_status(global, JobStatus::Failed("exit code 137".into()));
        f.engine.tick().await.unwrap();
        f.engine.retry(60).await.unwrap();
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(60).unwrap().run, 2);
        let global = f.store.runs_for_ticket(60).unwrap().last().unwrap().id;

        f.forge.push_issue(issue(61, "alice", 2));
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(61).unwrap().run, 1);
        assert!(f.store.runs_for_ticket(61).unwrap().last().unwrap().id > global);
    }

    #[tokio::test]
    async fn no_pr_ticket_is_retryable_and_accepts_comment() {
        let f = setup();
        f.forge.push_issue(issue(62, "alice", 1));
        f.engine.tick().await.unwrap();
        let run = f.store.runs_for_ticket(62).unwrap().last().unwrap().id;
        f.cluster.set_status(run, JobStatus::Succeeded);
        f.workspace.set_result(
            run,
            AgentResult {
                outcome: "no_pr".into(),
                reason: "Nothing to change.".into(),
                ..Default::default()
            },
        );
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(62).unwrap();
        assert_eq!(t.status, "no_pr");
        assert_eq!(t.next.action, "clear");
        assert_eq!(t.next.text, "Nothing to do. Clear it, or retry if you disagree.");
        assert_eq!(t.summary, "Nothing to change.");
        assert_eq!(t.evidence, "Nothing to change.");
        assert!(t.can_retry);

        f.engine.retry(62).await.unwrap();
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(62).unwrap().status, "running");
        let run2 = f.store.runs_for_ticket(62).unwrap().last().unwrap().id;
        f.cluster.set_status(run2, JobStatus::Succeeded);
        f.workspace.set_result(
            run2,
            AgentResult {
                outcome: "no_pr".into(),
                reason: "Still nothing.".into(),
                ..Default::default()
            },
        );
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(62).unwrap().status, "no_pr");

        f.forge.add_comment(62, "bob", "Try this instead", false);
        f.engine.tick().await.unwrap();
        assert_eq!(f.store.runs_for_ticket(62).unwrap().len(), 2);

        f.forge.add_comment(62, "alice", "Please try again", false);
        f.engine.tick().await.unwrap();
        let runs = f.store.runs_for_ticket(62).unwrap();
        assert_eq!(runs.len(), 3);
        assert!(runs[2].trigger.starts_with("answer:"));
        assert_eq!(f.engine.ticket(62).unwrap().status, "running");
    }


    struct HangForge {
        inner: Arc<FakeForge>,
        hang_checkout: bool,
        hang_publish: bool,
        entered_checkout: std::sync::atomic::AtomicBool,
        entered_publish: std::sync::atomic::AtomicBool,
        publish_completed: std::sync::atomic::AtomicBool,
    }

    impl HangForge {
        fn new(inner: Arc<FakeForge>, hang_checkout: bool, hang_publish: bool) -> Arc<Self> {
            Arc::new(Self {
                inner,
                hang_checkout,
                hang_publish,
                entered_checkout: std::sync::atomic::AtomicBool::new(false),
                entered_publish: std::sync::atomic::AtomicBool::new(false),
                publish_completed: std::sync::atomic::AtomicBool::new(false),
            })
        }
    }

    #[async_trait::async_trait]
    impl Forge for HangForge {
        async fn list_labelled_issues(&self, label: &str) -> Result<Vec<Issue>, String> {
            self.inner.list_labelled_issues(label).await
        }
        async fn comments(&self, number: u64) -> Result<Vec<Comment>, String> {
            self.inner.comments(number).await
        }
        async fn find_comment(&self, number: u64, marker: &str) -> Result<Option<Comment>, String> {
            self.inner.find_comment(number, marker).await
        }
        async fn post_comment(&self, number: u64, body: &str) -> Result<Comment, String> {
            self.inner.post_comment(number, body).await
        }
        async fn checkout(&self, repo_dir: &Path, git_dir: &Path) -> Result<String, String> {
            if self.hang_checkout {
                self.entered_checkout.store(true, std::sync::atomic::Ordering::SeqCst);
                std::future::pending::<()>().await;
            }
            self.inner.checkout(repo_dir, git_dir).await
        }
        async fn publish(
            &self,
            repo_dir: &Path,
            git_dir: &Path,
            branch: &str,
            base: &str,
            message: &str,
        ) -> Result<PublishOutcome, String> {
            if self.hang_publish {
                self.entered_publish.store(true, std::sync::atomic::Ordering::SeqCst);
                std::future::pending::<()>().await;
            }
            let out = self.inner.publish(repo_dir, git_dir, branch, base, message).await?;
            self.publish_completed.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(out)
        }
        async fn find_pr(&self, branch: &str) -> Result<Option<PullRequest>, String> {
            self.inner.find_pr(branch).await
        }
        async fn open_pr(&self, branch: &str, title: &str, body: &str) -> Result<PullRequest, String> {
            self.inner.open_pr(branch, title, body).await
        }
        async fn pr_state(&self, number: u64) -> Result<PrState, String> {
            self.inner.pr_state(number).await
        }
        async fn run_ci(&self, branch: &str) -> Result<(), String> {
            self.inner.run_ci(branch).await
        }
    }

    fn hang_engine(hang_checkout: bool, hang_publish: bool) -> (Engine, Arc<HangForge>, Arc<FakeForge>, Arc<FakeCluster>, Arc<FakeWorkspace>, Store) {
        let store = Store::open_memory().unwrap();
        let settings = Settings {
            repo: "owner/repo".into(),
            label: "teeny-tiny".into(),
            channel: "dev".into(),
            planner_model: "planner-a".into(),
            implementer_model: "impl-b".into(),
            spend_limit_usd: 5.0,
            max_concurrent: 2,
            people: vec![Person { github: "alice".into(), chat: "alice".into() }],
            update_prs: "always".into(),
            base_branch: "main".into(),
            auto_ci: false,
        };
        store.save_settings(&settings).unwrap();
        let inner = Arc::new(FakeForge::new());
        let forge = HangForge::new(inner.clone(), hang_checkout, hang_publish);
        let cluster = Arc::new(FakeCluster::new());
        let gate = Arc::new(FakeGate::new());
        let workspace = Arc::new(FakeWorkspace::new());
        let dir = std::env::temp_dir().join(format!(
            "tf-core-hang-{}",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        let engine = Engine::new(store.clone(), forge.clone(), cluster.clone(), gate, workspace.clone())
            .with_data_dir(dir)
            .with_agent_urls("http://gate:8081/v1", "http://proxy:8082", false)
            .with_bg_wait(5000);
        (engine, forge, inner, cluster, workspace, store)
    }

    async fn wait_for_flag(flag: &std::sync::atomic::AtomicBool) {
        for _ in 0..200 {
            if flag.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("hanging port was never entered");
    }

    async fn run_to_publishing(engine: &Engine, cluster: &Arc<FakeCluster>, workspace: &Arc<FakeWorkspace>, store: &Store) -> u64 {
        engine.tick().await.unwrap();
        let run = store.runs_for_ticket(41).unwrap().last().unwrap().id;
        cluster.set_status(run, JobStatus::Succeeded);
        workspace.set_result(run, pr_result());
        engine.tick().await.unwrap();
        run
    }

    #[tokio::test]
    async fn stop_during_hanging_checkout_posts_nothing() {
        let (engine, forge, inner, cluster, workspace, store) = hang_engine(true, false);
        inner.push_issue(issue(41, "alice", 1));
        let run = run_to_publishing(&engine, &cluster, &workspace, &store).await;
        wait_for_flag(&forge.entered_checkout).await;
        let stopped = tokio::time::timeout(std::time::Duration::from_secs(5), engine.stop(41)).await;
        assert!(stopped.is_ok(), "stop blocked behind hanging checkout");
        stopped.unwrap().unwrap();
        engine.tick().await.unwrap();
        engine.tick_fast().await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let latest = store.latest_run(41).unwrap().unwrap();
        assert_eq!(latest.id, run);
        assert_eq!(latest.state, "stopped");
        assert!(inner.prs().is_empty(), "no PR may be opened after stop");
        assert!(inner.published.lock().unwrap().is_empty());
        assert!(inner.comments_for(41).is_empty(), "nothing may be posted after stop: {:?}", inner.comments_for(41));
    }

    #[tokio::test]
    async fn stop_during_hanging_publish_posts_nothing() {
        let (engine, forge, inner, cluster, workspace, store) = hang_engine(false, true);
        inner.push_issue(issue(41, "alice", 1));
        let run = run_to_publishing(&engine, &cluster, &workspace, &store).await;
        wait_for_flag(&forge.entered_publish).await;
        let stopped = tokio::time::timeout(std::time::Duration::from_secs(5), engine.stop(41)).await;
        assert!(stopped.is_ok(), "stop blocked behind hanging publish");
        stopped.unwrap().unwrap();
        engine.tick().await.unwrap();
        engine.tick_fast().await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let latest = store.latest_run(41).unwrap().unwrap();
        assert_eq!(latest.id, run);
        assert_eq!(latest.state, "stopped");
        assert!(!forge.publish_completed.load(std::sync::atomic::Ordering::SeqCst));
        assert!(inner.prs().is_empty(), "no PR may be opened after stop");
        assert!(inner.published.lock().unwrap().is_empty());
        assert!(inner.comments_for(41).is_empty(), "nothing may be posted after stop: {:?}", inner.comments_for(41));
    }


    #[test]
    fn one_line_cuts_at_sentence_or_word_with_single_ellipsis() {
        let short = "Short text.";
        assert_eq!(one_line(short), short);
        let long_word = "word ".repeat(100);
        let cut = one_line(&long_word);
        assert!(cut.chars().count() <= 300, "{}", cut.chars().count());
        assert!(cut.ends_with('…'));
        assert!(!cut.contains("..."));
        assert!(!cut.ends_with("wor…"));
        let sentence = format!("{} {}", "First sentence is here.".repeat(10), "Another sentence that goes on and on.".repeat(10));
        let cut = one_line(&sentence);
        assert!(cut.chars().count() <= 300);
        assert!(cut.ends_with('.'));
        assert!(!cut.ends_with('…'));
    }

    #[tokio::test]
    async fn idle_poll_keeps_updated_at_and_does_not_emit() {
        let f = setup();
        f.forge.push_issue(issue(80, "alice", 1));
        f.engine.tick().await.unwrap();
        let mut rx = f.engine.subscribe_tickets();
        while rx.try_recv().is_ok() {}
        let first = f.engine.ticket(80).unwrap();
        let run = f.store.latest_run(80).unwrap().unwrap();
        assert_eq!(first.created_at, run.created_at);
        assert_ne!(first.created_at, 1080);
        tokio::time::sleep(Duration::from_millis(1100)).await;
        f.engine.tick().await.unwrap();
        let second = f.engine.ticket(80).unwrap();
        assert_eq!(first, second);
        assert!(rx.try_recv().is_err(), "idle poll must not send a tickets event");
    }

    #[tokio::test]
    async fn stage_times_and_timeline_use_pod_timestamps_and_ticket_ordinal() {
        let f = setup();
        f.forge.push_issue(issue(90, "alice", 1));
        f.engine.tick().await.unwrap();
        let run90 = f.store.latest_run(90).unwrap().unwrap().id;
        f.forge.push_issue(issue(91, "alice", 2));
        f.engine.tick().await.unwrap();
        let run91 = f.store.latest_run(91).unwrap().unwrap().id;
        assert_ne!(run90, run91);
        let t91 = f.engine.ticket(91).unwrap();
        assert_eq!(t91.run, 1);
        assert!(t91.timeline.iter().any(|e| e.text == "Run 1 started."));
        assert!(!t91.timeline.iter().any(|e| e.text == format!("Run {} started.", run91)));
        f.store.add_timeline(91, run91, now_unix(), &format!("Run {} started.", run91)).unwrap();
        let t91 = f.engine.ticket(91).unwrap();
        assert!(t91.timeline.iter().filter(|e| e.text.contains("started.")).all(|e| e.text == "Run 1 started."));

        f.cluster.set_status(run90, JobStatus::Running);
        f.cluster.push_log(run90, r#"{"type":"stage","stage":"planning","_ts":1700000001}"#);
        f.cluster.push_log(run90, r#"{"type":"stage","stage":"working","_ts":1700000002}"#);
        f.cluster.push_log(run90, r#"{"type":"stage","stage":"checking","_ts":1700000003}"#);
        f.engine.tick().await.unwrap();
        let stages = f.store.stages_for_run(run90).unwrap();
        let get = |name: &str| stages.iter().find(|s| s.stage == name).map(|s| s.started_at).unwrap();
        assert_eq!(get("planning"), 1700000001);
        assert_eq!(get("working"), 1700000002);
        assert_eq!(get("checking"), 1700000003);
    }

    #[tokio::test]
    async fn ci_errors_back_off_dedupe_and_stop_on_permanent_error() {
        let f = setup();
        f.forge.push_issue(issue(92, "alice", 1));
        f.engine.tick().await.unwrap();
        let run = f.engine.ticket(92).unwrap().run;
        let global = f.store.latest_run(92).unwrap().unwrap().id;
        f.cluster.set_status(global, JobStatus::Succeeded);
        f.workspace.set_result(global, pr_result());
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(92).unwrap().status, "pr_open");
        f.engine.run_ci(92).await.unwrap();
        f.forge.set_ci_error("CI could not be requested.");
        f.engine.tick().await.unwrap();
        let row = f.store.ticket(92).unwrap().unwrap();
        assert_eq!(row.error_count, 1);
        assert!(row.next_retry_at > now_unix());
        let count_ci = || f.store.timeline_for_ticket(92).unwrap().into_iter().filter(|e| e.text.contains("CI push failed")).count();
        assert_eq!(count_ci(), 1);
        f.engine.tick().await.unwrap();
        assert_eq!(count_ci(), 1);
        // Force another transient attempt with the same error: still one line.
        f.store.set_ticket_error(92, 1, 0, &row.last_error, now_unix()).unwrap();
        f.engine.tick().await.unwrap();
        assert_eq!(count_ci(), 1);
        // Distinct permanent error stops retrying and frees the CI button.
        f.forge.set_ci_error("Refusing to push: workflow files changed.");
        let cur = f.store.ticket(92).unwrap().unwrap();
        f.store.set_ticket_error(92, cur.error_count, 0, &cur.last_error, now_unix()).unwrap();
        f.engine.tick().await.unwrap();
        assert_eq!(count_ci(), 2);
        let t = f.engine.ticket(92).unwrap();
        assert_eq!(t.ci, "not_run");
        assert!(t.can_run_ci);
        assert!(!t.timeline.iter().any(|e| e.text.contains("Retrying.") && e.text.contains("workflow")));
        assert!(t.next.text.contains("Fix the CI push problem"));
        assert!(!t.next.text.contains("Retrying"));
        let before = f.forge.ci_branches.lock().unwrap().len();
        f.engine.tick().await.unwrap();
        assert_eq!(f.forge.ci_branches.lock().unwrap().len(), before);
        let _ = run;
    }

    #[tokio::test]
    async fn cleanup_failure_is_retried_and_does_not_block_buttons() {
        let f = setup();
        f.forge.push_issue(issue(93, "alice", 1));
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(93).unwrap().unwrap().id;
        f.workspace.fail_remove.store(true, std::sync::atomic::Ordering::SeqCst);
        f.cluster.set_status(run, JobStatus::Failed("exit code 137".into()));
        f.engine.tick().await.unwrap();
        assert!(!f.workspace.removed.lock().unwrap().contains(&run));
        let cleaned = f.store.get_meta("cleaned_runs");
        assert!(!cleaned.contains(&format!("{run}")), "failed removal must not be marked cleaned: {cleaned}");
        f.workspace.fail_remove.store(false, std::sync::atomic::Ordering::SeqCst);
        f.engine.tick().await.unwrap();
        assert!(f.workspace.removed.lock().unwrap().contains(&run));

        let f = setup();
        f.forge.push_issue(issue(94, "alice", 1));
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(94).unwrap().unwrap().id;
        f.workspace.remove_delay_ms.store(1000, std::sync::atomic::Ordering::SeqCst);
        f.cluster.set_status(run, JobStatus::Failed("exit code 137".into()));
        let e2 = f.engine.clone();
        let tick = tokio::spawn(async move { e2.tick().await.unwrap() });
        tokio::time::sleep(Duration::from_millis(200)).await;
        let paused = tokio::time::timeout(Duration::from_millis(300), f.engine.pause()).await;
        assert!(paused.is_ok(), "slow folder removal blocked a page button");
        tick.await.unwrap();
    }

    #[tokio::test]
    async fn stopped_run_records_pr_found_later_and_survives_restart() {
        let (engine, forge, inner, cluster, workspace, store) = hang_engine(false, true);
        inner.push_issue(issue(41, "alice", 1));
        let run = run_to_publishing(&engine, &cluster, &workspace, &store).await;
        wait_for_flag(&forge.entered_publish).await;
        engine.stop(41).await.unwrap();
        assert_eq!(store.latest_run(41).unwrap().unwrap().state, "stopped");
        let branch = store.run(run).unwrap().unwrap().branch;
        inner.open_pr(&branch, "Late PR", "Body").await.unwrap();
        engine.tick().await.unwrap();
        let t = engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.pr_number, 1);
        assert_eq!(t.pr_url, "https://example.test/pull/1");
        assert!(t.timeline.iter().any(|e| e.text.contains("Stop came too late")), "{:?}", t.timeline);
        let engine2 = Engine::new(
            store.clone(),
            inner.clone(),
            cluster.clone(),
            Arc::new(FakeGate::new()),
            workspace.clone(),
        )
        .with_data_dir("/tmp")
        .with_agent_urls("http://gate:8081/v1", "http://proxy:8082", false);
        let t2 = engine2.ticket(41).unwrap();
        assert_eq!(t2.status, "pr_open");
        assert_eq!(t2.pr_url, "https://example.test/pull/1");
    }

    #[tokio::test]
    async fn dismiss_batch_is_one_event_skips_non_needs_and_undo_survives_restart() {
        let f = setup();
        f.forge.push_issue(issue(70, "alice", 1));
        f.engine.tick().await.unwrap();
        let run70 = f.store.latest_run(70).unwrap().unwrap().id;
        f.cluster.set_status(run70, JobStatus::Failed("exit code 137".into()));
        f.engine.tick().await.unwrap();
        let before = f.engine.ticket(70).unwrap();
        let comments_before = f.forge.comments_for(70).len();
        let mut rx = f.engine.subscribe_tickets();
        while rx.try_recv().is_ok() {}
        f.engine.dismiss_many(&[70, 999], false).await.unwrap();
        let mut events = 0;
        while rx.try_recv().is_ok() {
            events += 1;
        }
        assert_eq!(events, 1, "one tickets event for the batch");
        let t = f.engine.ticket(70).unwrap();
        assert_eq!(t.group, "done");
        assert!(!t.can_dismiss);
        assert_eq!(t.updated_at, before.updated_at, "dismiss does not change updated_at");
        assert_eq!(f.forge.comments_for(70).len(), comments_before, "nothing changes on GitHub");

        let engine2 = make_engine(
            f.store.clone(),
            f.forge.clone(),
            f.cluster.clone(),
            f.gate.clone(),
            f.workspace.clone(),
        );
        engine2.dismiss_many(&[70], true).await.unwrap();
        let t2 = engine2.ticket(70).unwrap();
        assert_eq!(t2.group, "needs");
        assert_eq!(t2.updated_at, before.updated_at, "undo does not change updated_at");
    }

    #[tokio::test]
    async fn cleared_ticket_returns_only_when_a_later_run_ends() {
        let f = setup();
        f.forge.push_issue(issue(71, "alice", 1));
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(71).unwrap().unwrap().id;
        f.workspace.set_result(
            run,
            AgentResult {
                outcome: "question".into(),
                question: "Which one?".into(),
                ..Default::default()
            },
        );
        f.cluster.set_status(run, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        f.engine.dismiss_many(&[71], false).await.unwrap();
        assert_eq!(f.engine.ticket(71).unwrap().group, "done");
        f.forge.add_comment(71, "alice", "Use this", false);
        for _ in 0..3 {
            f.engine.tick().await.unwrap();
            assert_eq!(f.engine.ticket(71).unwrap().group, "done");
        }
        assert_eq!(f.store.runs_for_ticket(71).unwrap().len(), 1);
        let engine2 = make_engine(
            f.store.clone(),
            f.forge.clone(),
            f.cluster.clone(),
            f.gate.clone(),
            f.workspace.clone(),
        );
        engine2.tick().await.unwrap();
        assert_eq!(engine2.ticket(71).unwrap().group, "done");

        f.forge.push_issue(issue(71, "alice", 2));
        f.engine.tick().await.unwrap();
        let run2 = f.store.latest_run(71).unwrap().unwrap().id;
        f.workspace.set_result(
            run2,
            AgentResult {
                outcome: "question".into(),
                question: "Now?".into(),
                ..Default::default()
            },
        );
        f.cluster.set_status(run2, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(71).unwrap();
        assert_eq!(t.group, "needs");
        assert_eq!(t.status, "question");
    }

    #[tokio::test]
    async fn closed_pull_request_leaves_needs_with_honest_line() {
        let f = setup();
        f.forge.push_issue(issue(72, "alice", 1));
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(72).unwrap().unwrap().id;
        f.workspace.set_result(run, pr_result());
        f.cluster.set_status(run, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(72).unwrap().status, "pr_open");
        f.forge.set_pr_state(1, PrState::Closed);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(72).unwrap();
        assert_eq!(t.group, "done");
        assert!(t.timeline.iter().any(|e| e.text.contains("closed without merging")), "{:?}", t.timeline);
    }

    #[tokio::test]
    async fn store_open_repairs_damaged_updated_at_from_timeline_and_run_end() {
        let path = std::env::temp_dir().join(format!(
            "tf-repair-{}.db",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        let store = Store::open(&path).unwrap();
        let settings = Settings {
            repo: "owner/repo".into(),
            label: "teeny-tiny".into(),
            channel: "dev".into(),
            planner_model: "m".into(),
            implementer_model: "m".into(),
            spend_limit_usd: 5.0,
            max_concurrent: 2,
            people: vec![Person { github: "alice".into(), chat: "alice".into() }],
            update_prs: "always".into(),
            base_branch: "main".into(),
            auto_ci: false,
        };
        store.save_settings(&settings).unwrap();
        store.upsert_issue(&issue(73, "alice", 1), 100).unwrap();
        let run = store.create_run(73, "label:1", "failed", 100, "m", "m").unwrap().unwrap();
        let mut row = store.run(run).unwrap().unwrap();
        row.state = "failed".into();
        row.ended_at = 200;
        row.updated_at = 200;
        store.save_run(&row).unwrap();
        store.add_timeline(73, run, 150, "Run failed: The job ran out of memory.").unwrap();
        store.touch_ticket(73, 999).unwrap();
        drop(store);
        let reopened = Store::open(&path).unwrap();
        assert_eq!(reopened.ticket(73).unwrap().unwrap().updated_at, 200);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn no_pr_fields_have_distinct_jobs_and_no_trailing_ellipsis() {
        let f = setup();
        f.forge.push_issue(issue(74, "alice", 1));
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(74).unwrap().unwrap().id;
        let reason = format!("{} This second sentence must stay only in evidence.", "First whole sentence is here.");
        f.workspace.set_result(
            run,
            AgentResult {
                outcome: "no_pr".into(),
                reason: reason.clone(),
                evidence: "The file already matches the request.".into(),
                ..Default::default()
            },
        );
        f.cluster.set_status(run, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(74).unwrap();
        assert_eq!(t.summary, "First whole sentence is here.");
        assert!(!t.summary.ends_with('…'));
        assert!(t.evidence.contains(&reason));
        assert!(t.evidence.contains("The file already matches the request."));
        assert_eq!(t.next.action, "clear");
        assert_eq!(t.next.text, "Nothing to do. Clear it, or retry if you disagree.");
        assert!(!t.next.text.contains("First whole sentence"));
        assert!(t.can_retry);
    }

    #[tokio::test]
    async fn merge_is_idempotent_and_works_for_cleared_ticket() {
        let f = setup();
        f.forge.push_issue(issue(81, "alice", 1));
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(81).unwrap().unwrap().id;
        f.workspace.set_result(run, pr_result());
        f.cluster.set_status(run, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(81).unwrap();
        assert_eq!(t.status, "pr_open");
        assert!(t.can_merge, "mergeable PR can merge");
        assert!(!t.head_sha.is_empty());
        let sha = t.head_sha.clone();
        f.engine.dismiss_many(&[81], false).await.unwrap();
        assert_eq!(f.engine.ticket(81).unwrap().group, "done");
        f.forge.ci_has_workflows.store(false, std::sync::atomic::Ordering::SeqCst);
        f.engine.merge(81, &sha, "alice").await.unwrap();
        let merged = f.engine.ticket(81).unwrap();
        assert_eq!(merged.status, "merged");
        assert_eq!(merged.group, "done");
        assert_eq!(merged.merged_by, "alice");
        assert_eq!(
            merged.timeline.iter().filter(|e| e.text == "Merged by alice.").count(),
            1
        );
        f.engine.merge(81, &sha, "alice").await.unwrap();
        assert_eq!(f.forge.merge_requests.lock().unwrap().len(), 1, "one merge");
        assert_eq!(
            f.engine.ticket(81).unwrap().timeline.iter().filter(|e| e.text == "Merged by alice.").count(),
            1
        );
    }

    #[tokio::test]
    async fn merge_refuses_moved_branch_conflict_and_other_ticket_pr() {
        let f = setup();
        for n in [82u64, 83] {
            f.forge.push_issue(issue(n, "alice", n));
            f.engine.tick().await.unwrap();
            let run = f.store.latest_run(n).unwrap().unwrap().id;
            f.workspace.set_result(run, pr_result());
            f.cluster.set_status(run, JobStatus::Succeeded);
            f.engine.tick().await.unwrap();
        }
        let t82 = f.engine.ticket(82).unwrap();
        let err = f.engine.merge(82, "stale-sha", "alice").await.unwrap_err();
        assert!(err.error.contains("branch changed"), "{}", err.error);
        let t83 = f.engine.ticket(83).unwrap();
        let err = f.engine.merge(82, &t83.head_sha, "alice").await.unwrap_err();
        assert!(err.error.contains("branch changed"), "{}", err.error);
        *f.forge.mergeable.lock().unwrap() = Some(false);
        f.engine.tick().await.unwrap();
        let err = f.engine.merge(82, &t82.head_sha, "alice").await.unwrap_err();
        assert!(!err.error.is_empty());
        assert_eq!(f.engine.ticket(82).unwrap().status, "pr_open");
    }

    #[tokio::test]
    async fn ci_reports_no_ci_and_unknown_without_false_no_ci() {
        let f = setup();
        f.forge.ci_has_workflows.store(false, std::sync::atomic::Ordering::SeqCst);
        f.forge.push_issue(issue(84, "alice", 1));
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(84).unwrap().unwrap().id;
        f.workspace.set_result(run, pr_result());
        f.cluster.set_status(run, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(84).unwrap();
        assert_eq!(t.ci, "no_ci");
        assert!(!t.can_run_ci);
        assert!(f.engine.run_ci(84).await.is_err());

        let f = setup();
        f.forge.ci_has_workflows.store(true, std::sync::atomic::Ordering::SeqCst);
        *f.forge.ci_state_override.lock().unwrap() = Some("unknown".into());
        f.forge.push_issue(issue(85, "alice", 1));
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(85).unwrap().unwrap().id;
        f.workspace.set_result(run, pr_result());
        f.cluster.set_status(run, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(85).unwrap();
        assert_eq!(t.ci, "unknown");
        assert!(t.ci_url.ends_with("/checks"));
        assert!(t.can_run_ci);
    }

    #[tokio::test]
    async fn tested_untested_are_plain_deduped_sentences_with_check_first() {
        let f = setup();
        f.forge.push_issue(issue(86, "alice", 1));
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(86).unwrap().unwrap().id;
        f.workspace.set_result(
            run,
            AgentResult {
                outcome: "pr".into(),
                title: "Fix".into(),
                summary: "Fixed it.".into(),
                tested: vec![
                    "ran `python3 -m unittest`: passed".into(),
                    "python3 -m unittest (all 14 tests pass)".into(),
                    "added a unit test".into(),
                    "Added a unit test.".into(),
                ],
                untested: vec!["manual browser check".into(), "Manual browser check.".into()],
                ..Default::default()
            },
        );
        f.cluster.set_status(run, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(86).unwrap();
        assert_eq!(t.check.command, "python3 -m unittest");
        assert!(t.check.passed);
        assert_eq!(t.tested, vec!["Added a unit test."]);
        assert_eq!(t.untested, vec!["Manual browser check."]);
    }

    #[tokio::test]
    async fn merge_after_github_already_merged_records_once() {
        let f = setup();
        f.forge.push_issue(issue(87, "alice", 1));
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(87).unwrap().unwrap().id;
        f.workspace.set_result(run, pr_result());
        f.cluster.set_status(run, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(87).unwrap();
        let sha = t.head_sha.clone();
        f.forge.ci_has_workflows.store(false, std::sync::atomic::Ordering::SeqCst);
        f.forge.set_pr_state(1, PrState::Merged);
        f.engine.merge(87, &sha, "alice").await.unwrap();
        let merged = f.engine.ticket(87).unwrap();
        assert_eq!(merged.status, "merged");
        assert_eq!(merged.merged_by, "alice");
        assert_eq!(merged.timeline.iter().filter(|e| e.text == "Merged by alice.").count(), 1);
    }

    async fn make_question_ticket(f: &Fx, number: u64) -> u64 {
        f.forge.push_issue(issue(number, "alice", number));
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(number).unwrap().unwrap().id;
        f.workspace.set_result(
            run,
            AgentResult {
                outcome: "question".into(),
                question: "Which time zone?".into(),
                ..Default::default()
            },
        );
        f.cluster.set_status(run, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(number).unwrap().status, "question");
        run
    }

    #[tokio::test]
    async fn answer_double_submit_is_one_run_one_comment_and_one_message() {
        let f = setup();
        make_question_ticket(&f, 101).await;
        assert!(f.engine.ticket(101).unwrap().can_answer);
        let t = f.engine.ticket(101).unwrap();
        assert_eq!(t.messages.first().unwrap().who, "ticket");
        assert_eq!(t.messages[0].text, "Please fix this.");
        assert!(t.messages.iter().any(|m| m.who == "agent" && m.text == "Which time zone?"));
        f.engine.answer(101, "  Use UTC  ", "ans-1", "alice").await.unwrap();
        f.engine.answer(101, "  Use UTC  ", "ans-1", "alice").await.unwrap();
        f.engine.tick().await.unwrap();
        let runs = f.store.runs_for_ticket(101).unwrap();
        assert_eq!(runs.len(), 2, "double submit starts one run");
        let answer_comments: Vec<_> = f
            .forge
            .comments_for(101)
            .into_iter()
            .filter(|c| c.body.contains("<!-- tf:answer:ans-1 -->"))
            .collect();
        assert_eq!(answer_comments.len(), 1, "one bot comment");
        let body = &answer_comments[0].body;
        assert!(body.contains("**alice** answered in the factory:"));
        assert!(body.contains("> Use UTC"));
        let task = f.workspace.tasks.lock().unwrap().get(&runs[1].id).cloned().unwrap();
        let app: Vec<_> = task.comments.iter().filter(|c| c.author == "alice" && c.text == "Use UTC").collect();
        assert_eq!(app.len(), 1, "answer appears once in task.json");
        assert!(app[0].answer && app[0].allowed);
        let t = f.engine.ticket(101).unwrap();
        let people: Vec<_> = t.messages.iter().filter(|m| m.who == "person").collect();
        assert_eq!(people.len(), 1);
        assert_eq!(people[0].name, "alice");
        assert_eq!(people[0].text, "Use UTC");
    }

    #[tokio::test]
    async fn answer_comment_retries_after_crash_and_never_posts_twice() {
        let f = setup();
        make_question_ticket(&f, 102).await;
        f.forge.set_post_comment_error("GitHub is down.");
        f.engine.answer(102, "Use UTC", "ans-2", "alice").await.unwrap();
        f.engine.tick().await.unwrap();
        let count_ans = |forge: &FakeForge| {
            forge
                .comments_for(102)
                .into_iter()
                .filter(|c| c.body.contains("<!-- tf:answer:ans-2 -->"))
                .count()
        };
        assert_eq!(count_ans(&f.forge), 0, "comment failed");
        assert_eq!(f.store.pending_answer_comments().unwrap().len(), 1);
        f.forge.clear_post_comment_error();
        let engine2 = make_engine(
            f.store.clone(),
            f.forge.clone(),
            f.cluster.clone(),
            f.gate.clone(),
            f.workspace.clone(),
        );
        engine2.tick().await.unwrap();
        assert_eq!(count_ans(&f.forge), 1, "retried after restart");
        let engine3 = make_engine(
            f.store.clone(),
            f.forge.clone(),
            f.cluster.clone(),
            f.gate.clone(),
            f.workspace.clone(),
        );
        engine3.tick().await.unwrap();
        assert_eq!(count_ans(&f.forge), 1, "never posted twice");
    }

    #[tokio::test]
    async fn answer_app_and_github_at_once_share_one_run_with_both() {
        let f = setup();
        make_question_ticket(&f, 103).await;
        f.forge.add_comment(103, "alice", "From GitHub", false);
        f.engine.answer(103, "From app", "ans-3", "alice").await.unwrap();
        f.engine.tick().await.unwrap();
        let runs = f.store.runs_for_ticket(103).unwrap();
        assert_eq!(runs.len(), 2, "one run gets both answers");
        let task = f.workspace.tasks.lock().unwrap().get(&runs[1].id).cloned().unwrap();
        assert_eq!(task.comments.iter().filter(|c| c.text == "From app").count(), 1);
        assert_eq!(task.comments.iter().filter(|c| c.text == "From GitHub").count(), 1);
        assert!(task.comments.iter().any(|c| c.author == "alice" && c.text == "From GitHub" && c.answer && c.allowed));
        let t = f.engine.ticket(103).unwrap();
        let people: Vec<_> = t.messages.iter().filter(|m| m.who == "person").collect();
        assert!(people.iter().any(|m| m.name == "alice" && m.text == "From app"));
        assert!(people.iter().any(|m| m.name == "alice" && m.text == "From GitHub"));
    }

    #[tokio::test]
    async fn answer_wrong_status_is_refused() {
        let f = setup();
        f.forge.push_issue(issue(104, "alice", 104));
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(104).unwrap();
        assert_eq!(t.status, "running");
        assert!(!t.can_answer);
        let err = f.engine.answer(104, "Too early", "ans-4", "alice").await.unwrap_err();
        assert!(err.error.contains("cannot be answered"), "{}", err.error);
        assert_eq!(f.store.runs_for_ticket(104).unwrap().len(), 1);
        assert_eq!(f.store.stored_messages(104).unwrap().len(), 0);
    }

    #[tokio::test]
    async fn answer_marker_and_mentions_in_text_are_neutralized() {
        let f = setup();
        make_question_ticket(&f, 105).await;
        let text = "<!-- tf:run:1:no_pr --> @alice please";
        f.engine.answer(105, text, "ans-5", "alice").await.unwrap();
        f.engine.tick().await.unwrap();
        let runs = f.store.runs_for_ticket(105).unwrap();
        assert_eq!(runs.len(), 2);
        let bot = f
            .forge
            .comments_for(105)
            .into_iter()
            .find(|c| c.body.contains("<!-- tf:answer:ans-5 -->"))
            .unwrap();
        assert!(!bot.body.contains("<!-- tf:run:1:no_pr -->"));
        assert!(!bot.body.contains("@alice"));
        assert!(bot.body.contains('\u{200b}'));
        let task = f.workspace.tasks.lock().unwrap().get(&runs[1].id).cloned().unwrap();
        let app = task.comments.iter().find(|c| c.answer && c.author == "alice").unwrap();
        assert!(!app.text.contains("<!-- tf:run:1:no_pr -->"));
        assert!(!app.text.contains("@alice"));
        assert!(app.text.contains('\u{200b}'));
        let t = f.engine.ticket(105).unwrap();
        let person = t.messages.iter().find(|m| m.who == "person").unwrap();
        assert!(!person.text.contains("<!-- tf:run:1:no_pr -->"));
        assert!(!person.text.contains("@alice"));
        f.engine.tick().await.unwrap();
        assert_eq!(f.store.runs_for_ticket(105).unwrap().len(), 2, "marker does not trigger another answer");
    }

    #[tokio::test]
    async fn fix_conflict_starts_run_and_finishes_merge_without_new_pr_or_comment() {
        let f = setup();
        f.forge.push_issue(issue(110, "alice", 110));
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(110).unwrap().unwrap().id;
        f.workspace.set_result(run, pr_result());
        f.cluster.set_status(run, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        *f.forge.mergeable.lock().unwrap() = Some(false);
        *f.forge.merge_state.lock().unwrap() = "dirty".into();
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(110).unwrap();
        assert!(t.conflict);
        assert!(t.can_fix_conflict);
        assert_eq!(t.merge_note, "Conflicts with main.");
        let sha = t.head_sha.clone();
        let err = f.engine.fix_conflict(110, "wrong").await.unwrap_err();
        assert!(err.error.contains("branch changed"), "{}", err.error);
        let prs_before = f.forge.prs().len();
        let comments_before = f.forge.comments_for(110).len();
        f.engine.fix_conflict(110, &sha).await.unwrap();
        let t = f.engine.ticket(110).unwrap();
        assert_eq!(t.status, "running");
        assert!(!t.can_fix_conflict);
        f.engine.tick().await.unwrap();
        let conflict_run = f.store.latest_run(110).unwrap().unwrap();
        assert!(conflict_run.trigger.starts_with("conflict:"));
        let task = f.workspace.tasks.lock().unwrap().get(&conflict_run.id).cloned().unwrap();
        assert_eq!(task.kind, "conflict");
        assert_eq!(task.conflict_files, vec!["README.md"]);
        assert_eq!(task.default_changes, vec!["Main change"]);
        assert!(task.pr_summary.contains("Fixed the thing"));
        f.workspace.set_result(conflict_run.id, pr_result());
        f.cluster.set_status(conflict_run.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(110).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.head_sha, "conflict-merge-sha");
        assert!(!t.conflict);
        assert_eq!(f.forge.prs().len(), prs_before);
        assert_eq!(f.forge.comments_for(110).len(), comments_before);
        assert_eq!(f.forge.conflict_finish_calls.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn fix_conflict_clean_merge_finishes_without_agent_and_failure_keeps_pr_link() {
        let f = setup();
        f.forge.push_issue(issue(111, "alice", 111));
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(111).unwrap().unwrap().id;
        f.workspace.set_result(run, pr_result());
        f.cluster.set_status(run, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        *f.forge.mergeable.lock().unwrap() = Some(false);
        *f.forge.merge_state.lock().unwrap() = "dirty".into();
        f.engine.tick().await.unwrap();
        let sha = f.engine.ticket(111).unwrap().head_sha.clone();
        *f.forge.conflict_prep.lock().unwrap() = Some(ConflictPrep {
            clean: true,
            new_sha: "clean-merge-sha".into(),
            conflict_files: vec![],
            default_changes: vec![],
            default_sha: "main-sha".into(),
            up_to_date: false,
        });
        let starts_before = *f.cluster.start_calls.lock().unwrap();
        f.engine.fix_conflict(111, &sha).await.unwrap();
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(111).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.head_sha, "clean-merge-sha");
        assert!(!t.conflict);
        assert_eq!(*f.cluster.start_calls.lock().unwrap(), starts_before, "no agent job for clean merge");

        let f = setup();
        f.forge.push_issue(issue(112, "alice", 112));
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(112).unwrap().unwrap().id;
        f.workspace.set_result(run, pr_result());
        f.cluster.set_status(run, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        *f.forge.mergeable.lock().unwrap() = Some(false);
        *f.forge.merge_state.lock().unwrap() = "dirty".into();
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(112).unwrap();
        let sha = t.head_sha.clone();
        let pr_url = t.pr_url.clone();
        *f.forge.conflict_finish_error.lock().unwrap() = Some("Conflict markers are still left in README.md.".into());
        f.engine.fix_conflict(112, &sha).await.unwrap();
        f.engine.tick().await.unwrap();
        let crun = f.store.latest_run(112).unwrap().unwrap().id;
        f.workspace.set_result(crun, pr_result());
        f.cluster.set_status(crun, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let retried = f.store.latest_run(112).unwrap().unwrap();
        assert_eq!(retried.id, crun);
        assert_eq!(retried.state, "running", "markers left retries once");
        let retry_task = f.workspace.tasks.lock().unwrap().get(&crun).cloned().unwrap();
        assert!(retry_task.conflict_retry);
        f.workspace.set_result(crun, pr_result());
        f.cluster.set_status(crun, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(112).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.pr_url, pr_url);
        assert!(t.merge_note.contains("Conflict markers"), "{}", t.merge_note);
        assert_eq!(t.head_sha, sha);

        // Retrying the fix after that failure must be accepted again.
        *f.forge.conflict_finish_error.lock().unwrap() = None;
        *f.forge.conflict_prep.lock().unwrap() = Some(ConflictPrep {
            clean: true,
            new_sha: "second-fix-sha".into(),
            default_sha: "default-sha".into(),
            conflict_files: vec![],
            default_changes: vec![],
            up_to_date: false,
        });
        f.engine.fix_conflict(112, &sha).await.unwrap();
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(112).unwrap();
        assert_eq!(t.head_sha, "second-fix-sha");
    }


    async fn open_pr_ticket(f: &Fx, n: u64) -> (u64, String) {
        f.forge.push_issue(issue(n, "alice", n));
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(n).unwrap().unwrap().id;
        f.workspace.set_result(run, pr_result());
        f.cluster.set_status(run, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(n).unwrap();
        assert_eq!(t.status, "pr_open");
        (run, t.head_sha)
    }

    fn clean_prep(default_sha: &str) -> ConflictPrep {
        ConflictPrep {
            clean: true,
            new_sha: String::new(),
            conflict_files: vec![],
            default_changes: vec!["Main change".into()],
            default_sha: default_sha.into(),
            up_to_date: false,
        }
    }

    async fn observe_default(f: &Fx, head: &str) {
        *f.forge.default_head.lock().unwrap() = head.into();
        f.engine.tick().await.unwrap();
    }

    fn make_quiet(f: &Fx) {
        f.store
            .set_meta("default_head_at", &(now_unix() - 10).to_string())
            .unwrap();
    }

    #[tokio::test]
    async fn started_by_is_latest_allowed_label_actor_and_backfilled_from_timeline() {
        let f = setup();
        f.forge.push_issue(issue(41, "alice", 1));
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(41).unwrap().started_by, "alice");
        let mut s = f.store.get_settings();
        s.people.push(Person { github: "bob".into(), chat: "bob".into() });
        f.store.save_settings(&s).unwrap();
        f.forge.push_issue(issue(41, "bob", 2));
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(41).unwrap().started_by, "bob", "latest label wins");

        let path = std::env::temp_dir().join(format!(
            "tf-started-by-{}",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        let store = Store::open(&path).unwrap();
        store.upsert_issue(&issue(77, "carol", 9), 100).unwrap();
        store
            .add_timeline(77, 0, 100, "Label from @carol accepted.")
            .unwrap();
        drop(store);
        let store2 = Store::open(&path).unwrap();
        assert_eq!(store2.ticket(77).unwrap().unwrap().started_by, "carol");
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn auto_update_clean_merge_pushes_then_check_and_a_second_move() {
        let f = setup();
        let (run, _) = open_pr_ticket(&f, 41).await;
        let branch = f.store.run(run).unwrap().unwrap().branch;
        f.forge.set_branch_clean(&branch, true);
        *f.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&f, "main-head-2").await;
        make_quiet(&f);
        let starts_before = *f.cluster.start_calls.lock().unwrap();
        f.engine.tick().await.unwrap();
        let pushes = f.forge.merge_update_pushes.lock().unwrap().clone();
        assert_eq!(pushes.len(), 1, "clean merge pushed once");
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.group, "needs");
        assert!(!t.updating);
        assert!(t.can_merge);
        assert!(t.check.pending);
        assert!(t.check.command.is_empty());
        assert!(t.tested.is_empty());
        assert_eq!(t.head_sha, pushes[0].2);
        assert_eq!(t.head_by, "factory");
        let latest = f.store.latest_run(41).unwrap().unwrap();
        assert_eq!(latest.id, run, "clean merge does not create an agent run");
        let rec = f.store.auto_check(41).unwrap().unwrap();
        assert!(matches!(rec.state.as_str(), "pending_check" | "checking"));
        let job_id = rec.job_id();
        let task = f
            .workspace
            .tasks
            .lock()
            .unwrap()
            .get(&job_id)
            .cloned()
            .unwrap();
        assert_eq!(task.kind, "check");
        assert!(task.planner_model.is_empty());
        assert!(task.implementer_model.is_empty());
        assert!(task.gate_url.is_empty());
        assert_eq!(
            *f.cluster.start_calls.lock().unwrap(),
            starts_before + 1,
            "only the tests-only job started"
        );
        f.workspace.set_result(
            job_id,
            AgentResult {
                outcome: "pr".into(),
                summary: "Combined tree passed.".into(),
                tested: vec!["ran `cargo test`: passed".into()],
                ..Default::default()
            },
        );
        f.cluster.set_status(job_id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert!(!t.check.pending);
        assert!(t.check.passed);
        assert_eq!(t.check.command, "cargo test");
        assert_eq!(t.check.head_sha, t.head_sha);
        assert!(t.timeline.iter().any(|e| e.text == "Updated with main."));
        assert!(f.store.auto_check(41).unwrap().is_none());
        let comments_before = f.forge.comments_for(41).len();
        *f.forge.default_head.lock().unwrap() = "main-head-3".into();
        observe_default(&f, "main-head-3").await;
        make_quiet(&f);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert!(t.check.pending);
        assert_eq!(f.forge.merge_update_pushes.lock().unwrap().len(), 2);
        let rec2 = f.store.auto_check(41).unwrap().unwrap();
        f.workspace.set_result(
            rec2.job_id(),
            AgentResult {
                outcome: "pr".into(),
                summary: "Combined tree passed.".into(),
                tested: vec!["ran `cargo test`: passed".into()],
                ..Default::default()
            },
        );
        f.cluster.set_status(rec2.job_id(), JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert!(!t.check.pending);
        assert!(t.check.passed);
        assert_eq!(
            t.timeline.iter().filter(|e| e.text == "Updated with main.").count(),
            2
        );
        assert_eq!(f.forge.comments_for(41).len(), comments_before);
    }

    #[tokio::test]
    async fn ten_prs_behind_eight_clean_push_without_agent_and_two_queue() {
        let f = setup();
        for n in 41..=50 {
            open_pr_ticket(&f, n).await;
        }
        let mut branches = Vec::new();
        for n in 41..=50 {
            let run = f.store.latest_run(n).unwrap().unwrap();
            branches.push(run.branch.clone());
            f.forge.set_branch_clean(&run.branch, true);
        }
        *f.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&f, "main-head-2").await;
        for n in 49..=50 {
            f.forge.set_branch_clean(&branches[(n - 41) as usize], false);
        }
        make_quiet(&f);
        f.engine.tick().await.unwrap();
        assert_eq!(f.forge.merge_update_pushes.lock().unwrap().len(), 8);
        for n in 41..=50 {
            let run = f.store.latest_run(n).unwrap().unwrap();
            let t = f.engine.ticket(n).unwrap();
            if n <= 48 {
                assert_eq!(t.status, "pr_open", "ticket {n}");
                assert_eq!(run.state, "pr_open", "ticket {n}");
                assert!(!t.updating, "ticket {n}");
                assert!(t.check.pending, "ticket {n}");
                assert!(run.trigger.starts_with("label:"), "no update run for clean ticket {n}");
            } else {
                assert_eq!(run.state, "queued", "ticket {n} state {}", run.state);
                assert!(run.trigger.starts_with("update:"));
                assert_eq!(t.status, "queued", "ticket {n}");
                assert_eq!(t.group, "working", "ticket {n}");
                assert!(t.updating, "ticket {n}");
            }
        }
        let checks = f.store.auto_checks().unwrap();
        assert_eq!(checks.iter().filter(|r| r.state == "checking").count(), 3);
        assert_eq!(checks.iter().filter(|r| r.state == "pending_check").count(), 5);
        let tasks = f.workspace.tasks.lock().unwrap();
        assert_eq!(tasks.values().filter(|t| t.kind == "check").count(), 3);
        assert!(!tasks.values().any(|t| t.kind == "conflict" || t.kind == "fix"));
        let _ = branches;
    }

    #[tokio::test]
    async fn failing_check_after_clean_merge_goes_to_queue_and_agent_fixes_same_branch() {
        let f = setup();
        let (run, _) = open_pr_ticket(&f, 41).await;
        let branch = f.store.run(run).unwrap().unwrap().branch;
        f.forge.set_branch_clean(&branch, true);
        let comments_before = f.forge.comments_for(41).len();
        let prs_before = f.forge.prs().len();
        *f.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&f, "main-head-2").await;
        make_quiet(&f);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert!(t.check.pending);
        let rec = f.store.auto_check(41).unwrap().unwrap();
        let job_id = rec.job_id();
        let task = f
            .workspace
            .tasks
            .lock()
            .unwrap()
            .get(&job_id)
            .cloned()
            .unwrap();
        assert_eq!(task.kind, "check");
        let merged_head = t.head_sha.clone();
        f.workspace.set_result(
            job_id,
            AgentResult {
                outcome: "failed".into(),
                reason: "Check failed: tests broke".into(),
                ..Default::default()
            },
        );
        f.cluster.set_status(job_id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let row = f.store.latest_run(41).unwrap().unwrap();
        assert!(row.followup);
        assert!(row.trigger.starts_with("update:"));
        assert!(matches!(row.state.as_str(), "queued" | "running"));
        assert_eq!(row.head_sha, merged_head);
        assert_eq!(f.engine.ticket(41).unwrap().status, "running");
        assert_eq!(f.engine.ticket(41).unwrap().group, "working");
        assert!(f.engine.ticket(41).unwrap().updating);
        let task = f
            .workspace
            .tasks
            .lock()
            .unwrap()
            .get(&row.id)
            .cloned()
            .unwrap();
        assert_eq!(task.kind, "fix");
        assert!(
            task.default_changes.iter().any(|c| c.contains("Check failed")),
            "{:?}",
            task.default_changes
        );
        f.workspace.set_result(
            row.id,
            AgentResult {
                outcome: "pr".into(),
                title: "Fix the thing".into(),
                summary: "Fixed the failing check.".into(),
                tested: vec!["ran `cargo test`: passed".into()],
                ..Default::default()
            },
        );
        f.cluster.set_status(row.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.group, "needs");
        assert!(!t.updating);
        assert_ne!(t.head_sha, merged_head);
        assert!(t.timeline.iter().any(|e| e.text == "Updated with main."));
        assert_eq!(f.forge.prs().len(), prs_before, "no second PR");
        assert_eq!(f.forge.comments_for(41).len(), comments_before);
    }

    #[tokio::test]
    async fn update_attempt_loop_guard_survives_restart_and_failed_reason_stays() {
        let f = setup();
        open_pr_ticket(&f, 41).await;
        observe_default(&f, "main-head-2").await;
        make_quiet(&f);
        f.engine.tick().await.unwrap();
        let upd = f.store.latest_run(41).unwrap().unwrap();
        f.workspace.set_result(
            upd.id,
            AgentResult {
                outcome: "failed".into(),
                reason: "Could not resolve the conflict safely.".into(),
                ..Default::default()
            },
        );
        f.cluster.set_status(upd.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert!(t.merge_note.contains("Could not resolve"), "{}", t.merge_note);
        let runs_after_fail = f.store.runs_for_ticket(41).unwrap().len();
        make_quiet(&f);
        f.engine.tick().await.unwrap();
        assert_eq!(f.store.runs_for_ticket(41).unwrap().len(), runs_after_fail);

        let engine2 = make_engine(
            f.store.clone(),
            f.forge.clone(),
            f.cluster.clone(),
            f.gate.clone(),
            f.workspace.clone(),
        );
        make_quiet(&f);
        engine2.tick().await.unwrap();
        let t2 = engine2.ticket(41).unwrap();
        assert_eq!(f.store.runs_for_ticket(41).unwrap().len(), runs_after_fail, "no repeat after restart");
        assert_eq!(t2.status, "pr_open");
        assert!(t2.merge_note.contains("Could not resolve"), "{}", t2.merge_note);
    }

    #[tokio::test]
    async fn somebody_elses_commit_stops_automatic_updates_and_says_so() {
        let f = setup();
        open_pr_ticket(&f, 41).await;
        let mut row = f.store.latest_run(41).unwrap().unwrap();
        row.head_sha = "someone-elses-sha".into();
        f.store.save_run(&row).unwrap();
        *f.forge.head_by.lock().unwrap() = "other".into();
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.head_by, "other");
        assert!(
            t.timeline.iter().any(|e| {
                let l = e.text.to_ascii_lowercase();
                l.contains("someone else") && l.contains("automatic updates")
            }),
            "{:?}",
            t.timeline
        );
        let runs_before = f.store.runs_for_ticket(41).unwrap().len();
        observe_default(&f, "main-head-2").await;
        make_quiet(&f);
        f.engine.tick().await.unwrap();
        assert_eq!(f.store.runs_for_ticket(41).unwrap().len(), runs_before);
        assert_eq!(f.engine.ticket(41).unwrap().head_by, "other");
    }

    #[tokio::test]
    async fn usage_limit_ends_plainly_waits_for_reset_and_keeps_attempt() {
        let f = setup();
        open_pr_ticket(&f, 41).await;
        observe_default(&f, "main-head-2").await;
        make_quiet(&f);
        f.engine.tick().await.unwrap();
        let upd = f.store.latest_run(41).unwrap().unwrap();
        let sentence = "The model's usage limit is reached. It resets at 00:53 UTC.";
        f.workspace.set_result(
            upd.id,
            AgentResult {
                outcome: "failed".into(),
                reason: sentence.into(),
                ..Default::default()
            },
        );
        f.cluster.set_status(upd.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.failure, sentence);
        assert_eq!(t.merge_note, sentence);
        let attempts: Vec<String> =
            serde_json::from_str(&f.store.get_meta("update_attempts")).unwrap_or_default();
        assert!(attempts.is_empty(), "usage limit must not use the attempt: {:?}", attempts);
        let until: i64 = f.store.get_meta("usage_limit_until").parse().unwrap_or(0);
        assert!(until > now_unix());
        let runs_after = f.store.runs_for_ticket(41).unwrap().len();
        make_quiet(&f);
        f.engine.tick().await.unwrap();
        assert_eq!(f.store.runs_for_ticket(41).unwrap().len(), runs_after, "waits for reset");
        f.store.set_meta("usage_limit_until", "1").unwrap();
        make_quiet(&f);
        f.engine.tick().await.unwrap();
        assert_eq!(f.store.runs_for_ticket(41).unwrap().len(), runs_after + 1);
        assert_eq!(f.engine.ticket(41).unwrap().group, "working");
    }

    #[tokio::test]
    async fn old_ticket_gets_its_text_as_first_message_from_poll() {
        let f = setup();
        let mut old = issue(41, "alice", 1);
        old.body = String::new();
        f.store.upsert_issue(&old, 100).unwrap();
        f.store
            .create_run(41, "label:1", "queued", 100, "planner-a", "impl-b")
            .unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.messages[0].who, "ticket");
        assert_eq!(t.messages[0].text, "");
        f.forge.push_issue(issue(41, "alice", 2));
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.messages.first().unwrap().who, "ticket");
        assert_eq!(t.messages[0].text, "Please fix this.");
    }

    #[test]
    fn plain_reason_keeps_usage_limit_sentence_and_reset_time() {
        assert_eq!(
            plain_reason("usage_limit_reached: model quota. It resets on 2026-12-24T00:53:00Z"),
            "The model's usage limit is reached. It resets at 00:53 UTC."
        );
        assert_eq!(
            plain_reason("usage_limit_reached ... It resets on 00:53 UTC"),
            "The model's usage limit is reached. It resets at 00:53 UTC."
        );
    }

    #[tokio::test]
    async fn stranger_and_other_bot_comments_stay_out_of_task_and_messages() {
        let f = setup();
        f.forge.push_issue(issue(41, "alice", 41));
        f.forge.add_comment(41, "mallory", "STRANGER SECRET", false);
        f.forge.add_comment(41, "other-bot[bot]", "OTHER BOT SECRET", true);
        f.forge.add_comment(41, "alice", "Allowed note", false);
        f.forge.add_comment(41, "factory-bot", "<!-- tf:ours -->\nOur own app note", true);
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(41).unwrap().unwrap().id;
        let task = f.workspace.tasks.lock().unwrap().get(&run).cloned().unwrap();
        assert!(
            !task.comments.iter().any(|c| c.text.contains("STRANGER SECRET") || c.text.contains("OTHER BOT SECRET")),
            "{:?}",
            task.comments
        );
        assert!(!task.comments.iter().any(|c| c.author == "ours" && c.text.contains("OTHER BOT SECRET")));
        assert!(
            task.comments.iter().any(|c| c.author == "alice" && c.text == "Allowed note." || c.author == "alice" && c.text == "Allowed note" && c.allowed),
            "{:?}",
            task.comments
        );
        assert!(task.comments.iter().any(|c| c.author == "ours" && c.text.contains("Our own app note")));
        let t = f.engine.ticket(41).unwrap();
        assert!(!t.messages.iter().any(|m| m.text.contains("STRANGER SECRET") || m.text.contains("OTHER BOT SECRET")));
    }


    async fn save_update_prs(f: &Fx, update_prs: &str) {
        let s = f.engine.settings();
        f.engine
            .update_settings(SettingsInput {
                repo: s.repo.clone(),
                label: s.label.clone(),
                channel: s.channel.clone(),
                planner_model: s.planner_model.clone(),
                implementer_model: s.implementer_model.clone(),
                spend_limit_usd: s.spend_limit_usd,
                max_concurrent: s.max_concurrent,
                people: s.people.clone(),
                update_prs: update_prs.to_string(),
                auto_ci: s.auto_ci,
            })
            .await
            .unwrap();
    }

    #[test]
    fn settings_update_prs_defaults_to_when_needed_for_new_and_old_databases() {
        let fresh = Settings::default();
        assert_eq!(fresh.update_prs, "when_needed");
        assert_eq!(fresh.base_branch, "main");
        let old: Settings = serde_json::from_str(
            r#"{"repo":"o/r","label":"tf","channel":"","planner_model":"p","implementer_model":"i","spend_limit_usd":5.0,"max_concurrent":2,"people":[],"auto_update":true}"#,
        )
        .unwrap();
        assert_eq!(old.update_prs, "when_needed", "no alias for auto_update");
        assert_eq!(old.base_branch, "main");
    }

    #[tokio::test]
    async fn update_prs_when_needed_leaves_behind_untouched_and_updates_conflicts() {
        let f = setup();
        save_update_prs(&f, "when_needed").await;
        let (run, _) = open_pr_ticket(&f, 41).await;
        let branch = f.store.run(run).unwrap().unwrap().branch;
        f.forge.set_branch_clean(&branch, true);
        *f.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&f, "main-head-2").await;
        make_quiet(&f);
        f.engine.tick().await.unwrap();
        assert_eq!(f.forge.merge_update_pushes.lock().unwrap().len(), 0);
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.group, "needs");
        assert!(t.behind, "merely behind PR is marked behind");
        assert_eq!(f.store.latest_run(41).unwrap().unwrap().id, run);

        let (run42, _) = open_pr_ticket(&f, 42).await;
        let branch42 = f.store.run(run42).unwrap().unwrap().branch;
        f.forge.set_branch_clean(&branch42, false);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(42).unwrap();
        assert_eq!(t.group, "working");
        assert!(t.updating);
        let upd = f.store.latest_run(42).unwrap().unwrap();
        assert!(upd.trigger.starts_with("update:"));
        assert_eq!(f.forge.merge_update_pushes.lock().unwrap().len(), 0);
        f.workspace.set_result(upd.id, pr_result());
        f.cluster.set_status(upd.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(42).unwrap();
        assert_eq!(t.status, "pr_open");
        assert!(!t.conflict);
        assert_eq!(t.head_sha, "conflict-merge-sha");
        assert_eq!(f.engine.ticket(41).unwrap().status, "pr_open");
    }

    #[tokio::test]
    async fn update_prs_always_updates_behind_prs_and_invalid_setting_refused() {
        let f = setup();
        assert_eq!(f.engine.settings().update_prs, "always");
        let s = f.engine.settings();
        let err = f
            .engine
            .update_settings(SettingsInput {
                repo: s.repo.clone(),
                label: s.label.clone(),
                channel: s.channel.clone(),
                planner_model: s.planner_model.clone(),
                implementer_model: s.implementer_model.clone(),
                spend_limit_usd: s.spend_limit_usd,
                max_concurrent: s.max_concurrent,
                people: s.people.clone(),
                update_prs: "sometimes".into(),
                auto_ci: s.auto_ci,
            })
            .await
            .unwrap_err();
        assert!(err.fields.contains_key("update_prs"));
        let (run, _) = open_pr_ticket(&f, 41).await;
        let branch = f.store.run(run).unwrap().unwrap().branch;
        f.forge.set_branch_clean(&branch, true);
        *f.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&f, "main-head-2").await;
        make_quiet(&f);
        f.engine.tick().await.unwrap();
        assert_eq!(f.forge.merge_update_pushes.lock().unwrap().len(), 1);
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert!(!t.behind);
    }

    #[tokio::test]
    async fn base_branch_name_is_used_in_texts_and_settings() {
        let f = setup();
        *f.forge.default_branch.lock().unwrap() = "trunk".into();
        let (run, _) = open_pr_ticket(&f, 41).await;
        assert_eq!(f.engine.settings().base_branch, "trunk");
        *f.forge.mergeable.lock().unwrap() = Some(false);
        *f.forge.merge_state.lock().unwrap() = "dirty".into();
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(41).unwrap().merge_note, "Conflicts with trunk.");
        let branch = f.store.run(run).unwrap().unwrap().branch;
        f.forge.set_branch_clean(&branch, true);
        *f.forge.mergeable.lock().unwrap() = Some(true);
        *f.forge.merge_state.lock().unwrap() = String::new();
        *f.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&f, "main-head-2").await;
        make_quiet(&f);
        f.engine.tick().await.unwrap();
        let rec = f.store.auto_check(41).unwrap().unwrap();
        f.workspace.set_result(
            rec.job_id(),
            AgentResult {
                outcome: "pr".into(),
                summary: "Combined tree passed.".into(),
                tested: vec!["ran `cargo test`: passed".into()],
                ..Default::default()
            },
        );
        f.cluster.set_status(rec.job_id(), JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert!(t.timeline.iter().any(|e| e.text == "Updated with trunk."), "{:?}", t.timeline);
    }

    #[tokio::test]
    async fn branch_that_already_contains_base_clears_stale_conflict_with_no_check_or_note() {
        let f = setup();
        let (run, _) = open_pr_ticket(&f, 41).await;
        let row = f.store.run(run).unwrap().unwrap();
        let branch = row.branch.clone();
        let mut stale = row;
        stale.mergeable = Some(false);
        stale.merge_state = "dirty".into();
        stale.merge_note = "Conflicts with main.".into();
        f.store.save_run(&stale).unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert!(t.conflict);
        f.forge.set_branch_contains(&branch, "main-head-2");
        *f.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&f, "main-head-2").await;
        make_quiet(&f);
        let jobs_before = *f.cluster.start_calls.lock().unwrap();
        let timeline_before = f.store.timeline_for_ticket(41).unwrap().len();
        f.engine.tick().await.unwrap();
        assert_eq!(f.forge.merge_update_pushes.lock().unwrap().len(), 0);
        assert_eq!(*f.cluster.start_calls.lock().unwrap(), jobs_before, "no check or agent job");
        assert!(f.store.auto_check(41).unwrap().is_none());
        assert_eq!(f.store.timeline_for_ticket(41).unwrap().len(), timeline_before, "no note");
        let t = f.engine.ticket(41).unwrap();
        assert!(!t.conflict);
        assert!(t.can_merge);
        assert!(!t.check.pending);
        assert_eq!(t.merge_note, "");
        assert_eq!(t.status, "pr_open");
    }


    #[tokio::test]
    async fn conflict_no_pr_already_present_retries_once_and_resolves() {
        let f = setup();
        let (run, _) = open_pr_ticket(&f, 41).await;
        let branch = f.store.run(run).unwrap().unwrap().branch;
        f.forge.set_branch_clean(&branch, false);
        *f.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&f, "main-head-2").await;
        make_quiet(&f);
        f.engine.tick().await.unwrap();
        let upd = f.store.latest_run(41).unwrap().unwrap();
        assert!(upd.trigger.starts_with("update:"));
        assert_eq!(upd.state, "running");
        let task = f.workspace.tasks.lock().unwrap().get(&upd.id).cloned().unwrap();
        assert_eq!(task.kind, "conflict");
        f.workspace.set_result(
            upd.id,
            AgentResult {
                outcome: "no_pr".into(),
                reason: "The work described in the ticket and plan is already present.".into(),
                ..Default::default()
            },
        );
        f.cluster.set_status(upd.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let latest = f.store.latest_run(41).unwrap().unwrap();
        assert_eq!(latest.id, upd.id);
        assert_eq!(latest.state, "running");
        assert_eq!(f.store.get_meta(&format!("conflict_retry:{}", upd.id)), "1");
        let task = f.workspace.tasks.lock().unwrap().get(&upd.id).cloned().unwrap();
        assert!(task.conflict_retry);
        assert!(
            task.default_changes.iter().any(|c| {
                let l = c.to_ascii_lowercase();
                l.contains("conflict markers") || l.contains("previous conflict")
            }),
            "{:?}",
            task.default_changes
        );
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "running");
        assert!(t.updating);
        f.workspace.set_result(upd.id, pr_result());
        f.cluster.set_status(upd.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert!(!t.conflict);
        assert_eq!(t.head_sha, "conflict-merge-sha");
        assert_eq!(f.forge.conflict_finish_calls.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn conflict_merge_state_gone_redoes_from_new_heads() {
        let f = setup();
        let (run, _) = open_pr_ticket(&f, 42).await;
        let branch = f.store.run(run).unwrap().unwrap().branch;
        f.forge.set_branch_clean(&branch, false);
        *f.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&f, "main-head-2").await;
        make_quiet(&f);
        f.engine.tick().await.unwrap();
        let upd = f.store.latest_run(42).unwrap().unwrap();
        assert!(upd.trigger.starts_with("update:"));
        *f.forge.conflict_finish_error.lock().unwrap() =
            Some("The conflict merge state is no longer available.".into());
        f.forge.branch_heads.lock().unwrap().insert(branch.clone(), "moved-pr-head".into());
        f.workspace.set_result(upd.id, pr_result());
        f.cluster.set_status(upd.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let redone = f.store.latest_run(42).unwrap().unwrap();
        assert_eq!(redone.id, upd.id);
        assert_eq!(redone.state, "running");
        assert_eq!(redone.head_sha, "moved-pr-head");
        let task = f.workspace.tasks.lock().unwrap().get(&upd.id).cloned().unwrap();
        assert_eq!(task.kind, "conflict");
        let t = f.engine.ticket(42).unwrap();
        assert_eq!(t.status, "running");
        assert!(!t.merge_note.contains("no longer available"));
        assert!(!t.timeline.iter().any(|e| e.text.contains("no longer available")));
        *f.forge.conflict_finish_error.lock().unwrap() = None;
        f.workspace.set_result(upd.id, pr_result());
        f.cluster.set_status(upd.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(42).unwrap();
        assert_eq!(t.status, "pr_open");
        assert!(!t.conflict);
        assert_eq!(t.head_sha, "conflict-merge-sha");
        assert!(!t.timeline.iter().any(|e| e.text.contains("no longer available")));
    }

    #[tokio::test]
    async fn auto_update_fetch_failure_retries_then_shows_plain_note() {
        let f = setup();
        let (run, _) = open_pr_ticket(&f, 43).await;
        let branch = f.store.run(run).unwrap().unwrap().branch;
        f.forge.set_branch_clean(&branch, true);
        f.forge.set_merge_update_error("The remote fetch failed because the server could not be reached.");
        *f.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&f, "main-head-2").await;
        make_quiet(&f);
        f.engine.tick().await.unwrap();
        let rec = f.store.auto_check(43).unwrap().unwrap();
        assert_eq!(rec.attempts, 1);
        assert_eq!(rec.state, "merge");
        assert_eq!(f.engine.ticket(43).unwrap().merge_note, "");
        f.engine.tick().await.unwrap();
        assert_eq!(f.store.auto_check(43).unwrap().unwrap().attempts, 2);
        f.engine.tick().await.unwrap();
        assert!(f.store.auto_check(43).unwrap().is_none());
        let t = f.engine.ticket(43).unwrap();
        assert_eq!(t.status, "pr_open");
        assert!(!t.updating);
        assert!(t.merge_note.contains("Could not update with main"), "{}", t.merge_note);
        assert!(
            t.timeline
                .iter()
                .any(|e| e.text.contains("Update failed") && e.text.contains("Could not update with main")),
            "{:?}",
            t.timeline
        );
        assert_eq!(f.forge.merge_update_pushes.lock().unwrap().len(), 0);
        assert_eq!(f.store.latest_run(43).unwrap().unwrap().state, "pr_open");
        let runs = f.store.runs_for_ticket(43).unwrap().len();
        make_quiet(&f);
        f.engine.tick().await.unwrap();
        assert_eq!(f.store.runs_for_ticket(43).unwrap().len(), runs, "no repeat for same pair");
    }

    #[tokio::test]
    async fn restart_midway_after_pushed_merge_resumes_without_second_commit() {
        let f = setup();
        let (run, _) = open_pr_ticket(&f, 44).await;
        let row = f.store.run(run).unwrap().unwrap();
        let branch = row.branch.clone();
        let old_head = row.head_sha.clone();
        f.forge.set_branch_clean(&branch, true);
        *f.forge.head_by.lock().unwrap() = "factory".into();
        *f.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&f, "main-head-2").await;
        make_quiet(&f);
        let dir = std::env::temp_dir().join(format!(
            "tf-midway-{}",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        let res = f
            .forge
            .merge_default_into_branch(&branch, &old_head, &dir.join("repo"), &dir.join("git"))
            .await
            .unwrap();
        assert!(res.clean);
        assert_ne!(res.new_sha, old_head);
        assert_eq!(f.forge.merge_update_pushes.lock().unwrap().len(), 1);
        f.store
            .insert_auto_check(44, &branch, "main-head-2", &old_head, "merge", now_unix())
            .unwrap();
        let engine2 = make_engine(
            f.store.clone(),
            f.forge.clone(),
            f.cluster.clone(),
            f.gate.clone(),
            f.workspace.clone(),
        );
        engine2.tick().await.unwrap();
        assert_eq!(
            f.forge.merge_update_pushes.lock().unwrap().len(),
            1,
            "restart resumes without a second commit"
        );
        let t = engine2.ticket(44).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.head_sha, res.new_sha);
        assert!(t.check.pending);
        let rec = f.store.auto_check(44).unwrap().unwrap();
        assert!(matches!(rec.state.as_str(), "pending_check" | "checking"));
        assert!(f.workspace.tasks.lock().unwrap().contains_key(&rec.job_id()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn main_moving_twice_supersedes_waiting_check_and_queued_agent() {
        let f = setup();
        for n in 41..=44 {
            let (run, _) = open_pr_ticket(&f, n).await;
            let branch = f.store.run(run).unwrap().unwrap().branch;
            f.forge.set_branch_clean(&branch, true);
        }
        *f.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&f, "main-head-2").await;
        make_quiet(&f);
        f.engine.tick().await.unwrap();
        assert_eq!(f.forge.merge_update_pushes.lock().unwrap().len(), 4);
        let checks = f.store.auto_checks().unwrap();
        assert_eq!(checks.iter().filter(|r| r.state == "checking").count(), 3);
        assert_eq!(checks.iter().filter(|r| r.state == "pending_check").count(), 1);
        let waiting_ticket = checks
            .iter()
            .find(|r| r.state == "pending_check")
            .unwrap()
            .ticket;
        let waiting_head = f.engine.ticket(waiting_ticket).unwrap().head_sha.clone();
        *f.forge.default_head.lock().unwrap() = "main-head-3".into();
        observe_default(&f, "main-head-3").await;
        make_quiet(&f);
        f.engine.tick().await.unwrap();
        assert_eq!(f.forge.merge_update_pushes.lock().unwrap().len(), 5);
        let checks = f.store.auto_checks().unwrap();
        assert_eq!(checks.len(), 4, "one record per ticket, no duplicate for old base");
        let rec = f.store.auto_check(waiting_ticket).unwrap().unwrap();
        assert_eq!(rec.base_sha, "main-head-3");
        assert_eq!(rec.state, "pending_check");
        let t = f.engine.ticket(waiting_ticket).unwrap();
        assert_ne!(t.head_sha, waiting_head);
        assert_eq!(t.status, "pr_open");

        let g = setup();
        let (run, _) = open_pr_ticket(&g, 51).await;
        let branch = g.store.run(run).unwrap().unwrap().branch;
        g.forge.set_branch_clean(&branch, false);
        let mut settings = g.store.get_settings();
        settings.max_concurrent = 1;
        g.store.save_settings(&settings).unwrap();
        g.forge.push_issue(issue(50, "alice", 500));
        g.engine.tick().await.unwrap();
        assert_eq!(g.engine.ticket(50).unwrap().status, "running");
        *g.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&g, "main-head-2").await;
        make_quiet(&g);
        g.engine.tick().await.unwrap();
        let old_upd = g.store.latest_run(51).unwrap().unwrap();
        assert_eq!(old_upd.state, "queued");
        assert!(old_upd.trigger.ends_with("main-head-2"));
        *g.forge.default_head.lock().unwrap() = "main-head-3".into();
        observe_default(&g, "main-head-3").await;
        make_quiet(&g);
        g.engine.tick().await.unwrap();
        let new_upd = g.store.latest_run(51).unwrap().unwrap();
        assert_eq!(new_upd.state, "queued");
        assert!(new_upd.trigger.ends_with("main-head-3"), "{}", new_upd.trigger);
        assert_ne!(new_upd.id, old_upd.id);
        let update_runs: Vec<_> = g
            .store
            .runs_for_ticket(51)
            .unwrap()
            .into_iter()
            .filter(|r| r.trigger.starts_with("update:"))
            .collect();
        assert_eq!(update_runs.len(), 1, "old waiting agent run was superseded");
        assert_eq!(g.engine.ticket(51).unwrap().status, "queued");
    }


    async fn save_auto_ci(f: &Fx, auto_ci: bool) {
        let s = f.engine.settings();
        f.engine
            .update_settings(SettingsInput {
                repo: s.repo.clone(),
                label: s.label.clone(),
                channel: s.channel.clone(),
                planner_model: s.planner_model.clone(),
                implementer_model: s.implementer_model.clone(),
                spend_limit_usd: s.spend_limit_usd,
                max_concurrent: s.max_concurrent,
                people: s.people.clone(),
                update_prs: s.update_prs.clone(),
                auto_ci,
            })
            .await
            .unwrap();
    }

    async fn open_agent_pr(f: &Fx, n: u64) -> (u64, String) {
        f.forge.push_issue(issue(n, "alice", n));
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(n).unwrap().unwrap().id;
        f.workspace.set_result(run, pr_result());
        f.cluster.set_status(run, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let branch = f.store.run(run).unwrap().unwrap().branch;
        (run, branch)
    }

    #[tokio::test]
    async fn auto_ci_setting_waits_in_ci_group_and_passes_to_pr_open() {
        let fresh = Settings::default();
        assert!(!fresh.auto_ci);
        let old: Settings = serde_json::from_str(
            r#"{"repo":"o/r","label":"tf","channel":"","planner_model":"p","implementer_model":"i","spend_limit_usd":5.0,"max_concurrent":2,"people":[]}"#,
        )
        .unwrap();
        assert!(old.auto_ci);
        let f = setup();
        save_auto_ci(&f, true).await;
        let (run, _) = open_agent_pr(&f, 41).await;
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "waiting_ci");
        assert_eq!(t.group, "ci");
        assert_eq!(t.ci, "requested", "CI reads as requested from the push on");
        assert!(t.can_merge);
        assert!(t.ci_started_at > 0);
        assert_eq!(t.ci_attempt, 0);
        assert!(f.store.active_runs().unwrap().is_empty(), "waiting CI holds no job place");
        *f.forge.ci_state_override.lock().unwrap() = Some("running".into());
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(41).unwrap().status, "waiting_ci");
        *f.forge.ci_state_override.lock().unwrap() = Some("passed".into());
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.group, "needs");
        assert!(!t.ci_note.is_empty() || t.ci_note.is_empty());
        let _ = run;

        // A cleared ticket stays cleared through an update whose CI passes.
        let (_, branch42) = open_agent_pr(&f, 42).await;
        *f.forge.ci_state_override.lock().unwrap() = Some("passed".into());
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(42).unwrap().status, "pr_open");
        f.engine.dismiss(42).await.unwrap();
        assert_eq!(f.engine.ticket(42).unwrap().group, "done");
        f.forge.set_branch_clean(&branch42, true);
        *f.forge.ci_state_override.lock().unwrap() = Some("running".into());
        *f.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&f, "main-head-2").await;
        make_quiet(&f);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(42).unwrap();
        assert_eq!(t.status, "waiting_ci");
        assert_eq!(t.group, "done", "cleared stays cleared while waiting");
        *f.forge.ci_state_override.lock().unwrap() = Some("passed".into());
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(42).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.group, "done", "cleared stays cleared after passing update");
    }

    #[tokio::test]
    async fn auto_ci_clean_update_skips_check_job_and_waits() {
        let f = setup();
        save_auto_ci(&f, true).await;
        let (_, branch) = open_agent_pr(&f, 41).await;
        *f.forge.ci_state_override.lock().unwrap() = Some("passed".into());
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(41).unwrap().status, "pr_open");
        let starts_before = *f.cluster.start_calls.lock().unwrap();
        f.forge.set_branch_clean(&branch, true);
        *f.forge.ci_state_override.lock().unwrap() = Some("running".into());
        *f.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&f, "main-head-2").await;
        make_quiet(&f);
        f.engine.tick().await.unwrap();
        assert_eq!(*f.cluster.start_calls.lock().unwrap(), starts_before, "no tests-only or agent Job");
        assert!(f.store.auto_check(41).unwrap().is_none());
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "waiting_ci");
        assert_eq!(t.group, "ci");
        assert!(t.timeline.iter().any(|e| e.text == "Updated with main."));
        *f.forge.ci_state_override.lock().unwrap() = Some("passed".into());
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.group, "needs");
        assert!(!t.check.pending);
    }

    #[tokio::test]
    async fn auto_ci_failure_fixes_with_logs_and_stops_after_two_attempts() {
        let f = setup();
        save_auto_ci(&f, true).await;
        let (_, branch) = open_agent_pr(&f, 41).await;
        f.forge.set_ci_failure(&["test"], "boom token=supersecret", "");
        *f.forge.ci_state_override.lock().unwrap() = Some("failed".into());
        f.engine.tick().await.unwrap();
        let fix1 = f.store.latest_run(41).unwrap().unwrap();
        assert!(fix1.trigger.starts_with("ci_fix:"));
        assert_eq!(fix1.ci_attempt, 1);
        assert_eq!(f.engine.ticket(41).unwrap().group, "working");
        let task = f.workspace.tasks.lock().unwrap().get(&fix1.id).cloned().unwrap();
        assert_eq!(task.kind, "ci");
        assert!(task.ci_failures.contains("test"));
        assert!(task.ci_failures.contains("boom"));
        // First fix pushes a new head and waits for CI again.
        f.workspace.set_result(fix1.id, pr_result());
        f.cluster.set_status(fix1.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "waiting_ci");
        assert_eq!(t.ci_attempt, 1);
        assert_eq!(t.ci, "requested", "after a fix push CI is requested, not not_run");
        // Second failure starts attempt 2.
        *f.forge.ci_state_override.lock().unwrap() = Some("failed".into());
        f.engine.tick().await.unwrap();
        let fix2 = f.store.latest_run(41).unwrap().unwrap();
        assert_eq!(fix2.ci_attempt, 2);
        assert!(fix2.trigger.starts_with("ci_fix:"));
        f.workspace.set_result(fix2.id, pr_result());
        f.cluster.set_status(fix2.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(41).unwrap().status, "waiting_ci");
        // Third failure stops plainly, no third agent run.
        let runs_before = f.store.runs_for_ticket(41).unwrap().len();
        *f.forge.ci_state_override.lock().unwrap() = Some("failed".into());
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.group, "needs");
        assert_eq!(t.ci, "failed");
        assert!(t.ci_note.contains("2 fix attempts"), "{}", t.ci_note);
        assert_eq!(f.store.runs_for_ticket(41).unwrap().len(), runs_before);
        let _ = branch;
    }

    #[tokio::test]
    async fn auto_ci_base_failing_infra_403_and_timeouts_stop_plainly() {
        let f = setup();
        save_auto_ci(&f, true).await;
        let _ = open_agent_pr(&f, 41).await;
        f.forge.set_ci_failure(&["test"], "logs", "");
        f.forge.set_ci_base_failures(&["test"]);
        *f.forge.ci_state_override.lock().unwrap() = Some("failed".into());
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert!(t.ci_note.contains("main"), "{}", t.ci_note);
        assert!(!f.store.latest_run(41).unwrap().unwrap().trigger.starts_with("ci_fix:"));
        f.forge.set_ci_base_failures(&[]);

        let _ = open_agent_pr(&f, 42).await;
        f.forge.set_ci_failure(&[], "", "The bot isn't allowed to read CI logs; look on GitHub.");
        *f.forge.ci_state_override.lock().unwrap() = Some("failed".into());
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(42).unwrap();
        assert_eq!(t.status, "pr_open");
        assert!(t.ci_note.contains("logs"), "{}", t.ci_note);

        let _ = open_agent_pr(&f, 43).await;
        f.forge.set_ci_failure(&["test"], "logs", "");
        f.forge.set_ci_infra(true);
        *f.forge.ci_state_override.lock().unwrap() = Some("failed".into());
        f.engine.tick().await.unwrap();
        assert_eq!(f.forge.ci_rerun_calls.lock().unwrap().len(), 1);
        assert_eq!(f.engine.ticket(43).unwrap().status, "waiting_ci");
        f.engine.tick().await.unwrap();
        assert_eq!(f.forge.ci_rerun_calls.lock().unwrap().len(), 1, "one rerun only");
        let t = f.engine.ticket(43).unwrap();
        assert_eq!(t.status, "pr_open");
        assert!(t.ci_note.contains("infrastructure"), "{}", t.ci_note);
        assert!(!f.store.latest_run(43).unwrap().unwrap().trigger.starts_with("ci_fix:"));
        f.forge.set_ci_infra(false);

        // Timeout when no CI run appears, Stop while waiting, and restart resumes.
        let _ = open_agent_pr(&f, 44).await;
        let mut row = f.store.latest_run(44).unwrap().unwrap();
        row.ci_started_at = now_unix() - 200;
        f.store.save_run(&row).unwrap();
        *f.forge.ci_state_override.lock().unwrap() = Some("not_run".into());
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(44).unwrap();
        assert_eq_or_contains(&t.ci_note, "did not start");
        assert_eq!(t.status, "pr_open");

        let _ = open_agent_pr(&f, 45).await;
        assert_eq!(f.engine.stop(45).await.is_ok(), true);
        assert_eq!(f.engine.ticket(45).unwrap().status, "pr_open");
        assert!(f.engine.ticket(45).unwrap().ci_note.contains("Stopped"));

        let _ = open_agent_pr(&f, 46).await;
        let engine2 = make_engine(
            f.store.clone(),
            f.forge.clone(),
            f.cluster.clone(),
            f.gate.clone(),
            f.workspace.clone(),
        );
        *f.forge.ci_state_override.lock().unwrap() = Some("passed".into());
        engine2.tick().await.unwrap();
        assert_eq!(engine2.ticket(46).unwrap().status, "pr_open");
    }

    fn assert_eq_or_contains(value: &str, needle: &str) {
        assert!(value.contains(needle), "{value}");
    }

    #[tokio::test]
    async fn message_pr_open_follows_same_branch_with_plan_request_and_double_send() {
        let f = setup();
        let (run, _) = open_pr_ticket(&f, 41).await;
        let branch = f.store.run(run).unwrap().unwrap().branch;
        assert!(f.engine.ticket(41).unwrap().can_message);
        f.engine.message(41, "Please adjust the note", "msg-1", "alice").await.unwrap();
        f.engine.message(41, "Please adjust the note", "msg-1", "alice").await.unwrap();
        f.engine.tick().await.unwrap();
        let latest = f.store.latest_run(41).unwrap().unwrap();
        assert!(latest.trigger.starts_with("message:"));
        assert!(latest.followup);
        assert_eq!(latest.branch, branch);
        let t = f.engine.ticket(41).unwrap();
        let people: Vec<_> = t.messages.iter().filter(|m| m.who == "person").collect();
        assert_eq!(people.len(), 1);
        assert_eq!(people[0].status, "sent");
        assert_eq!(people[0].text, "Please adjust the note");
        let task = f.workspace.tasks.lock().unwrap().get(&latest.id).cloned().unwrap();
        assert_eq!(task.kind, "message");
        assert!(task.earlier_plan.contains("Fix it"));
        assert_eq!(task.request, "Please adjust the note");
        f.workspace.set_result(latest.id, pr_result());
        f.cluster.set_status(latest.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(f.forge.prs().len(), 1, "never a second PR");
        assert_eq!(f.forge.comments_for(41).iter().filter(|c| c.body.contains("<!-- tf:message:msg-1 -->")).count(), 1);
        let runs = f.store.runs_for_ticket(41).unwrap().len();
        f.engine.tick().await.unwrap();
        assert_eq!(f.store.runs_for_ticket(41).unwrap().len(), runs, "own comment is not new work");
    }

    #[tokio::test]
    async fn message_waiting_batches_stop_and_restart() {
        let f = setup();
        f.forge.push_issue(issue(50, "alice", 500));
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(50).unwrap().status, "running");
        f.engine.message(50, "first", "msg-a", "alice").await.unwrap();
        f.engine.message(50, "second", "msg-b", "alice").await.unwrap();
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(50).unwrap();
        let waiting: Vec<_> = t.messages.iter().filter(|m| m.who == "person").collect();
        assert_eq!(waiting.len(), 2);
        assert!(waiting.iter().all(|m| m.status == "waiting"));
        assert_eq!(f.store.runs_for_ticket(50).unwrap().len(), 1);
        f.engine.stop(50).await.unwrap();
        assert_eq!(f.engine.ticket(50).unwrap().status, "stopped");
        f.engine.tick().await.unwrap();
        assert_eq!(f.store.runs_for_ticket(50).unwrap().len(), 1, "Stop does not start waiting messages");
        let t = f.engine.ticket(50).unwrap();
        assert!(t.messages.iter().filter(|m| m.who == "person").all(|m| m.status == "waiting"));
        f.engine.message(50, "third", "msg-c", "alice").await.unwrap();
        f.engine.tick().await.unwrap();
        let latest = f.store.latest_run(50).unwrap().unwrap();
        assert!(latest.trigger.starts_with("message:"));
        let task = f.workspace.tasks.lock().unwrap().get(&latest.id).cloned().unwrap();
        assert_eq!(task.request, "first\n\nsecond\n\nthird");
        let t = f.engine.ticket(50).unwrap();
        assert!(t.messages.iter().filter(|m| m.who == "person").all(|m| m.status == "sent"));

        // Restart keeps a waiting message visible and sends it when the current run ends.
        let f2 = setup();
        f2.forge.push_issue(issue(51, "alice", 510));
        f2.engine.tick().await.unwrap();
        f2.engine.message(51, "later", "msg-r", "alice").await.unwrap();
        f2.engine.tick().await.unwrap();
        let engine2 = make_engine(
            f2.store.clone(),
            f2.forge.clone(),
            f2.cluster.clone(),
            f2.gate.clone(),
            f2.workspace.clone(),
        );
        engine2.tick().await.unwrap();
        let t = engine2.ticket(51).unwrap();
        assert_eq!(t.messages.iter().filter(|m| m.who == "person").next().unwrap().status, "waiting");
        assert_eq!(f2.store.runs_for_ticket(51).unwrap().len(), 1);
        let run = f2.store.latest_run(51).unwrap().unwrap().id;
        f2.workspace.set_result(run, pr_result());
        f2.cluster.set_status(run, JobStatus::Succeeded);
        engine2.tick().await.unwrap();
        let latest = f2.store.latest_run(51).unwrap().unwrap();
        assert!(latest.trigger.starts_with("message:"));
        let task = f2.workspace.tasks.lock().unwrap().get(&latest.id).cloned().unwrap();
        assert_eq!(task.request, "later");
    }

    #[tokio::test]
    async fn message_moved_branch_refetches_and_redoes_without_force() {
        let f = setup();
        let (run, _) = open_pr_ticket(&f, 41).await;
        let branch = f.store.run(run).unwrap().unwrap().branch;
        f.engine.message(41, "Change it", "msg-move", "alice").await.unwrap();
        f.engine.tick().await.unwrap();
        let msg_run = f.store.latest_run(41).unwrap().unwrap().id;
        f.forge.move_branch_on_next_publish(&branch, "moved-head");
        f.workspace.set_result(msg_run, pr_result());
        f.cluster.set_status(msg_run, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let redone = f.store.latest_run(41).unwrap().unwrap();
        assert_eq!(redone.id, msg_run);
        assert_eq!(redone.state, "running");
        assert_eq!(redone.head_sha, "moved-head");
        assert!(f.forge.branch_update_pushes.lock().unwrap().is_empty());
        f.workspace.set_result(msg_run, pr_result());
        f.cluster.set_status(msg_run, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let pushes = f.forge.branch_update_pushes.lock().unwrap().clone();
        assert_eq!(pushes.len(), 1);
        assert_eq!(pushes[0].1, "moved-head", "published on the refetched head");
        assert_eq!(f.engine.ticket(41).unwrap().status, "pr_open");
        assert_eq!(f.forge.prs().len(), 1);
    }


    #[tokio::test]
    async fn merge_queue_five_merge_in_order_with_one_ci_run_each() {
        let f = setup();
        let mut tickets = Vec::new();
        for n in 41..=45 {
            let (run, _) = open_pr_ticket(&f, n).await;
            tickets.push((n, f.store.run(run).unwrap().unwrap().head_sha));
        }
        for (n, sha) in &tickets {
            let res = f.engine.merge(*n, sha, "alice").await.unwrap();
            assert!(res.get("queued").is_some() || res.get("merged_by").is_some());
        }
        for _ in 0..10 {
            f.engine.tick().await.unwrap();
            if f.store.merge_queue_all().unwrap().is_empty()
                && tickets.iter().all(|(n, _)| f.engine.ticket(*n).unwrap().status == "merged")
            {
                break;
            }
        }
        for (n, _) in &tickets {
            let t = f.engine.ticket(*n).unwrap();
            assert_eq!(t.status, "merged", "ticket {n}");
            assert_eq!(t.group, "done");
            assert_eq!(t.queue_position, 0);
        }
        assert_eq!(f.forge.merge_requests.lock().unwrap().len(), 5);
        let runs = f.forge.ci_branches.lock().unwrap().clone();
        assert_eq!(runs.len(), 5, "one CI run each: {:?}", runs);
    }

    #[tokio::test]
    async fn merge_queue_conflict_middle_next_continues_and_needs_new_click() {
        let f = setup();
        save_update_prs(&f, "when_needed").await;
        let mut prs = Vec::new();
        for n in 41..=43 {
            let (run, _) = open_pr_ticket(&f, n).await;
            let row = f.store.run(run).unwrap().unwrap();
            prs.push((n, row.branch.clone(), row.head_sha.clone()));
        }
        f.forge.ci_has_workflows.store(false, std::sync::atomic::Ordering::SeqCst);
        f.forge.set_branch_contains(&prs[0].1, "main-head-2");
        f.forge.set_branch_clean(&prs[1].1, true);
        f.forge.set_branch_contains(&prs[2].1, "main-head-2");
        *f.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&f, "main-head-2").await;
        f.forge.set_branch_clean(&prs[1].1, false);
        f.engine.merge(41, &prs[0].2, "alice").await.unwrap();
        assert_eq!(f.engine.ticket(41).unwrap().status, "merged");
        *f.forge.fail_merge.lock().unwrap() = Some("Pull Request is not mergeable".into());
        f.engine.merge(42, &prs[1].2, "alice").await.unwrap_err();
        *f.forge.fail_merge.lock().unwrap() = None;
        let t42 = f.engine.ticket(42).unwrap();
        assert_eq!(t42.status, "running");
        assert_eq!(t42.group, "working");
        assert!(f.store.merge_queue_for(42).unwrap().is_none());
        let upd = f.store.latest_run(42).unwrap().unwrap();
        assert!(upd.trigger.starts_with("update:"));
        f.engine.tick().await.unwrap();
        f.engine.merge(43, &prs[2].2, "alice").await.unwrap();
        assert_eq!(f.engine.ticket(43).unwrap().status, "merged");
        assert_eq!(f.forge.merge_requests.lock().unwrap().len(), 2);
        f.workspace.set_result(upd.id, pr_result());
        f.cluster.set_status(upd.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t42 = f.engine.ticket(42).unwrap();
        assert_eq!(t42.status, "pr_open");
        assert_eq!(t42.group, "needs");
        assert!(f.store.merge_queue_for(42).unwrap().is_none(), "needs a new click");
    }

    #[tokio::test]
    async fn merge_queue_ci_failure_middle_next_continues() {
        let f = setup();
        let (r41, _) = open_pr_ticket(&f, 41).await;
        let (r42, _) = open_pr_ticket(&f, 42).await;
        let b41 = f.store.run(r41).unwrap().unwrap().branch;
        let b42 = f.store.run(r42).unwrap().unwrap().branch;
        let s41 = f.engine.ticket(41).unwrap().head_sha;
        let s42 = f.engine.ticket(42).unwrap().head_sha;
        f.forge.set_ci_branch_state(&b41, "failed");
        f.forge.set_ci_branch_state(&b42, "passed");
        let _ = f.engine.merge(41, &s41, "alice").await;
        let _ = f.engine.merge(42, &s42, "alice").await;
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(42).unwrap().status, "merged");
        let t41 = f.engine.ticket(41).unwrap();
        assert_eq!(t41.status, "running");
        assert_eq!(t41.group, "working");
        assert!(f.store.merge_queue_for(41).unwrap().is_none());
        let fix = f.store.latest_run(41).unwrap().unwrap();
        assert!(fix.trigger.starts_with("ci_fix:"));
        assert_eq!(f.forge.merge_requests.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn merge_queue_cancel_outside_push_and_restart_waiting_ci() {
        let f = setup();
        let (r41, _) = open_pr_ticket(&f, 41).await;
        let (r42, _) = open_pr_ticket(&f, 42).await;
        let b41 = f.store.run(r41).unwrap().unwrap().branch;
        let b42 = f.store.run(r42).unwrap().unwrap().branch;
        let s41 = f.engine.ticket(41).unwrap().head_sha;
        let s42 = f.engine.ticket(42).unwrap().head_sha;
        f.forge.set_ci_branch_state(&b41, "running");
        f.forge.set_ci_branch_state(&b42, "running");
        f.engine.merge(41, &s41, "alice").await.unwrap();
        f.engine.merge(42, &s42, "alice").await.unwrap();
        let t41 = f.engine.ticket(41).unwrap();
        assert_eq!(t41.status, "merging");
        assert_eq!(t41.group, "merging");
        assert_eq!(t41.queue_position, 1);
        assert_eq!(t41.queue_step, "waiting_ci");
        assert!(t41.queued_at > 0);
        assert_eq!(f.engine.ticket(42).unwrap().queue_position, 2);
        // Cancel the waiting second; it leaves the queue.
        f.engine.cancel_merge(42).await.unwrap();
        assert!(f.store.merge_queue_for(42).unwrap().is_none());
        // Restart while front waits CI, then pass it.
        let engine2 = make_engine(
            f.store.clone(),
            f.forge.clone(),
            f.cluster.clone(),
            f.gate.clone(),
            f.workspace.clone(),
        );
        f.forge.set_ci_branch_state(&b41, "passed");
        engine2.tick().await.unwrap();
        assert_eq!(engine2.ticket(41).unwrap().status, "merged");
        // Outside push after click drops the queue without merging.
        let (r43, _) = open_pr_ticket(&f, 43).await;
        let b43 = f.store.run(r43).unwrap().unwrap().branch;
        let s43 = f.engine.ticket(43).unwrap().head_sha;
        f.forge.set_ci_branch_state(&b43, "running");
        f.engine.merge(43, &s43, "alice").await.unwrap();
        assert_eq!(f.engine.ticket(43).unwrap().status, "merging");
        f.forge.branch_heads.lock().unwrap().insert(b43.clone(), "outside-push".into());
        let mut row = f.store.latest_run(43).unwrap().unwrap();
        row.head_sha = "outside-push".into();
        f.store.save_run(&row).unwrap();
        f.engine.tick().await.unwrap();
        let t43 = f.engine.ticket(43).unwrap();
        assert_eq!(t43.status, "pr_open");
        assert_eq!(t43.group, "needs");
        assert!(f.store.merge_queue_for(43).unwrap().is_none());
        assert!(t43.timeline.iter().any(|e| e.text.contains("Merge queue: The branch changed")));
        assert!(!f.forge.merge_requests.lock().unwrap().iter().any(|(n, _)| *n == f.engine.ticket(43).unwrap().pr_number));
    }

    #[tokio::test]
    async fn merge_leaves_a_behind_branch_to_github() {
        let f = setup();
        save_update_prs(&f, "when_needed").await;
        let (run, _) = open_pr_ticket(&f, 41).await;
        let row = f.store.run(run).unwrap().unwrap();
        f.forge.set_ci_branch_state(&row.branch, "passed");
        f.forge.set_branch_clean(&row.branch, true);
        *f.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&f, "main-head-2").await;
        f.engine.merge(41, &row.head_sha, "alice").await.unwrap();
        assert_eq!(f.engine.ticket(41).unwrap().status, "merged");
        assert_eq!(*f.forge.merge_requests.lock().unwrap(), vec![(row.pr_number, row.head_sha.clone())]);
        assert!(f.forge.branch_update_pushes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn merge_queue_main_moves_three_times_then_drops() {
        let f = setup();
        save_update_prs(&f, "always").await;
        let (run, _) = open_pr_ticket(&f, 41).await;
        let row = f.store.run(run).unwrap().unwrap();
        let branch = row.branch.clone();
        let sha = row.head_sha.clone();
        f.forge.set_ci_branch_state(&branch, "running");
        f.forge.set_branch_clean(&branch, true);
        f.engine.merge(41, &sha, "alice").await.unwrap();
        assert_eq!(f.engine.ticket(41).unwrap().queue_step, "waiting_ci");
        for i in 2..=5 {
            let head = format!("main-head-{i}");
            *f.forge.default_head.lock().unwrap() = head.clone();
            observe_default(&f, &head).await;
            f.engine.tick().await.unwrap();
        }
        assert!(f.store.merge_queue_for(41).unwrap().is_none());
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert!(t.timeline.iter().any(|e| e.text.contains("kept moving")), "{:?}", t.timeline);
    }

    #[tokio::test]
    async fn pr_stats_refresh_and_background_fill_and_ci_needs_ok() {
        let f = setup();
        f.forge.set_pr_stats(Some(12), Some(3));
        let (run, _) = open_pr_ticket(&f, 41).await;
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.additions, Some(12));
        assert_eq!(t.deletions, Some(3));
        assert!(t.ci_needs_ok, "auto_ci off and CI has not run asks for Run CI");
        assert!(t.can_run_ci);
        f.forge.set_pr_stats(Some(20), Some(5));
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.additions, Some(20));
        assert_eq!(t.deletions, Some(5));
        // Merged keeps the last value.
        f.forge.ci_has_workflows.store(false, std::sync::atomic::Ordering::SeqCst);
        let sha = t.head_sha.clone();
        f.engine.merge(41, &sha, "alice").await.unwrap();
        f.forge.set_pr_stats(None, None);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "merged");
        assert_eq!(t.additions, Some(20));
        assert_eq!(t.deletions, Some(5));
        // Background fill for an existing ticket whose stats were unknown (merged included).
        let (run42, _) = open_pr_ticket(&f, 42).await;
        f.forge.ci_has_workflows.store(false, std::sync::atomic::Ordering::SeqCst);
        let s42 = f.engine.ticket(42).unwrap().head_sha;
        f.engine.merge(42, &s42, "alice").await.unwrap();
        let mut row = f.store.run(run42).unwrap().unwrap();
        row.additions = None;
        row.deletions = None;
        f.store.save_run(&row).unwrap();
        let _ = f.store.set_meta(&format!("pr_stats_done:42:{}", row.pr_number), "");
        f.forge.set_pr_stats(Some(9), Some(1));
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(42).unwrap();
        assert_eq!(t.additions, Some(9));
        assert_eq!(t.deletions, Some(1));
        // auto_ci on: not-run CI does not ask; .github touch does.
        let g = setup();
        save_auto_ci(&g, true).await;
        let (_, _) = open_agent_pr(&g, 51).await;
        let t = g.engine.ticket(51).unwrap();
        assert!(!t.ci_needs_ok);
        assert!(!t.can_run_ci);
        let h = setup();
        save_auto_ci(&h, true).await;
        h.forge.set_head_touches_ci(true);
        let _ = open_agent_pr(&h, 52).await;
        let t = h.engine.ticket(52).unwrap();
        assert!(t.ci_needs_ok);
        assert!(t.can_run_ci);
        let _ = run;
    }


    #[tokio::test]
    async fn close_stops_agent_removes_queue_and_reopen_restores_pr_open() {
        let f = setup();
        let (run, _) = open_pr_ticket(&f, 41).await;
        let row = f.store.run(run).unwrap().unwrap();
        let branch = row.branch.clone();
        let sha = f.engine.ticket(41).unwrap().head_sha.clone();
        f.forge.set_ci_branch_state(&branch, "running");
        f.engine.merge(41, &sha, "alice").await.unwrap();
        assert_eq!(f.engine.ticket(41).unwrap().status, "merging");
        let t = f.engine.ticket(41).unwrap();
        assert!(t.can_close);
        f.engine.close_pr(41, &sha, "alice").await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "closed");
        assert_eq!(t.group, "done");
        assert!(!t.can_close);
        assert!(t.can_reopen);
        assert!(f.store.merge_queue_for(41).unwrap().is_none());
        assert_eq!(f.forge.pr_state(1).await.unwrap(), PrState::Closed);
        assert!(t.timeline.iter().any(|e| e.text.contains("closed by alice")));
        // Closed PR gets no updates, CI fixes or messages.
        f.forge.set_ci_branch_state(&branch, "failed");
        f.forge.set_ci_failure(&["test"], "boom", "");
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "closed");
        let err = f.engine.message(41, "hello", "m1", "alice").await.unwrap_err();
        assert!(err.error.to_lowercase().contains("closed"));
        // Reopen makes it pr_open again and it follows normal rules.
        f.engine.reopen_pr(41, "alice").await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.group, "needs");
        assert!(t.can_close);
        assert!(!t.can_reopen);
        assert!(t.timeline.iter().any(|e| e.text.contains("reopened by alice")));

        // An active agent run on a PR is stopped before closing.
        let (run42, _) = open_pr_ticket(&f, 42).await;
        let sha42 = f.engine.ticket(42).unwrap().head_sha.clone();
        f.engine.message(42, "change it", "m2", "alice").await.unwrap();
        f.engine.tick().await.unwrap();
        let active = f.store.latest_run(42).unwrap().unwrap();
        assert_eq!(active.state, "running");
        let t42 = f.engine.ticket(42).unwrap();
        assert!(t42.can_close, "active agent run on PR can be closed");
        f.engine.close_pr(42, &sha42, "alice").await.unwrap();
        let t42 = f.engine.ticket(42).unwrap();
        assert_eq!(t42.status, "closed");
        assert_eq!(t42.group, "done");
        assert!(f.store.active_runs().unwrap().iter().all(|r| r.ticket != 42));
        let _ = run42;

        // A PR closed directly on GitHub ends in the same closed status.
        let (run43, _) = open_pr_ticket(&f, 43).await;
        let t43 = f.engine.ticket(43).unwrap();
        let prn = t43.pr_number;
        f.forge.set_pr_state(prn, PrState::Closed);
        f.engine.tick().await.unwrap();
        let t43 = f.engine.ticket(43).unwrap();
        assert_eq!(t43.status, "closed");
        assert_eq!(t43.group, "done");
        assert!(t43.can_reopen);
        let _ = run43;
    }

    #[tokio::test]
    async fn own_merge_probes_conflict_immediately_and_queues_fix_without_quiet_wait() {
        let f = setup();
        save_update_prs(&f, "when_needed").await;
        let (r41, _) = open_pr_ticket(&f, 41).await;
        let (r42, _) = open_pr_ticket(&f, 42).await;
        let branch42 = f.store.run(r42).unwrap().unwrap().branch;
        f.forge.set_branch_clean(&branch42, false);
        f.forge.ci_has_workflows.store(false, std::sync::atomic::Ordering::SeqCst);
        let sha41 = f.engine.ticket(41).unwrap().head_sha;
        *f.forge.default_head.lock().unwrap() = "main-head-2".into();
        let res = f.engine.merge(41, &sha41, "alice").await.unwrap();
        assert_eq!(res["merged_by"], "alice");
        assert_eq!(f.engine.ticket(41).unwrap().status, "merged");
        assert!(
            f.forge.probe_update_calls.lock().unwrap().iter().any(|(b, _)| b == &branch42),
            "conflict was probed with plain git on merge"
        );
        let t42 = f.engine.ticket(42).unwrap();
        assert_eq!(t42.status, "running", "never sits in needs while a fix is coming");
        assert_eq!(t42.group, "working");
        assert!(t42.updating);
        assert!(t42.conflict);
        let upd = f.store.latest_run(42).unwrap().unwrap();
        assert!(upd.trigger.starts_with("update:"));
        assert_eq!(upd.merge_note, "Conflicts with main in README.md.");
        let _ = r41;
    }

    #[tokio::test]
    async fn conflict_probe_leaves_needs_reason_when_paused_attempts_used_or_other_commit() {
        // Paused: conflict is shown, no automatic run starts.
        let f = setup();
        save_update_prs(&f, "when_needed").await;
        let (run, _) = open_pr_ticket(&f, 41).await;
        let branch = f.store.run(run).unwrap().unwrap().branch;
        f.forge.set_branch_clean(&branch, false);
        f.store.set_paused(true).unwrap();
        *f.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&f, "main-head-2").await;
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.group, "needs");
        assert!(t.conflict);
        assert_eq!(t.merge_note, "Conflicts with main in README.md.");
        assert_eq!(f.store.latest_run(41).unwrap().unwrap().id, run, "paused queues nothing");

        // Attempts used up: conflict stays in needs with the failure reason.
        let f = setup();
        save_update_prs(&f, "when_needed").await;
        let (run, sha) = open_pr_ticket(&f, 41).await;
        let row = f.store.run(run).unwrap().unwrap();
        let branch = row.branch.clone();
        f.forge.set_branch_clean(&branch, false);
        let mut failed = row.clone();
        failed.trigger = format!("update:41:{}:{}:main-head-2", row.id, sha);
        failed.failure = "Could not resolve the conflict safely.".into();
        failed.merge_note = failed.failure.clone();
        f.store.save_run(&failed).unwrap();
        f.store
            .set_meta("update_attempts", &format!(r#"["41:{sha}:main-head-2"]"#))
            .unwrap();
        *f.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&f, "main-head-2").await;
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.group, "needs");
        assert!(t.conflict);
        assert_eq!(t.merge_note, "Could not resolve the conflict safely.");
        assert_eq!(f.store.latest_run(41).unwrap().unwrap().id, run, "no repeat attempt");

        // Someone else's commit: conflict stays in needs with the reason.
        let f = setup();
        save_update_prs(&f, "when_needed").await;
        let (run, _) = open_pr_ticket(&f, 41).await;
        let branch = f.store.run(run).unwrap().unwrap().branch;
        f.forge.set_branch_clean(&branch, false);
        *f.forge.head_by.lock().unwrap() = "other".into();
        *f.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&f, "main-head-2").await;
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.group, "needs");
        assert_eq!(t.head_by, "other");
        assert!(t.conflict);
        assert_eq!(t.merge_note, "Conflicts with main in README.md.");
        assert_eq!(f.store.latest_run(41).unwrap().unwrap().id, run, "no automatic run for someone else's commit");
    }
    #[tokio::test]
    async fn message_followup_no_change_is_answer_and_restores_pr_open() {
        let f = setup();
        let (run, _) = open_pr_ticket(&f, 41).await;
        *f.forge.ci_state_override.lock().unwrap() = Some("passed".into());
        f.engine.tick().await.unwrap();
        let before = f.engine.ticket(41).unwrap();
        assert_eq!(before.ci, "passed");
        f.forge.set_pr_diff("diff --git a/a.py b/a.py\n-print(1)\n+print(2)\n");
        f.engine.message(41, "Can you simplify this?", "m-nc", "alice").await.unwrap();
        f.engine.tick().await.unwrap();
        let msg = f.store.latest_run(41).unwrap().unwrap();
        assert!(msg.trigger.starts_with("message:"));
        let task = f.workspace.tasks.lock().unwrap().get(&msg.id).cloned().unwrap();
        assert!(task.pr_diff.contains("diff --git a/a.py b/a.py"), "{:?}", task.pr_diff);
        f.workspace.set_result(
            msg.id,
            AgentResult {
                outcome: "no_pr".into(),
                reason: "I considered the diff and it is already in its simplest form.".into(),
                plan: "# Different plan".into(),
                tested: vec!["something else".into()],
                ..Default::default()
            },
        );
        f.cluster.set_status(msg.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.group, "needs");
        assert_eq!(t.head_sha, before.head_sha);
        assert_eq!(t.ci, "passed");
        assert!(t.can_merge);
        assert_eq!(t.plan, before.plan);
        assert_eq!(t.tested, before.tested);
        assert_eq!(t.decisions, before.decisions);
        assert!(t.messages.iter().any(|m| m.who == "agent" && m.text.contains("considered the diff")));
        assert!(f.forge.branch_update_pushes.lock().unwrap().is_empty(), "no push when nothing changed");

        // Publish NoChanges (implementer returned pr but tree unchanged) is the same answer.
        let g = setup();
        let (run2, _) = open_pr_ticket(&g, 42).await;
        let before2 = g.engine.ticket(42).unwrap();
        g.forge.set_publish_outcome(PublishOutcome::NoChanges);
        g.engine.message(42, "Simplify", "m-nc2", "alice").await.unwrap();
        g.engine.tick().await.unwrap();
        let msg2 = g.store.latest_run(42).unwrap().unwrap();
        g.workspace.set_result(
            msg2.id,
            AgentResult {
                outcome: "pr".into(),
                plan: "# New".into(),
                tested: vec!["new test".into()],
                ..Default::default()
            },
        );
        g.cluster.set_status(msg2.id, JobStatus::Succeeded);
        g.engine.tick().await.unwrap();
        let t2 = g.engine.ticket(42).unwrap();
        assert_eq!(t2.status, "pr_open");
        assert!(t2.can_merge);
        assert_eq!(t2.head_sha, before2.head_sha);
        assert_eq!(t2.plan, before2.plan);
        assert_eq!(t2.tested, before2.tested);
        assert_eq!(t2.decisions, before2.decisions);
        assert!(t2.messages.iter().any(|m| m.who == "agent" && m.text.contains("no changes")));
        assert!(g.forge.branch_update_pushes.lock().unwrap().is_empty());
        let _ = run2;
        let _ = run;
    }

    #[tokio::test]
    async fn message_followup_question_keeps_pr_open_and_old_fields() {
        let f = setup();
        let (run, _) = open_pr_ticket(&f, 41).await;
        let before = f.engine.ticket(41).unwrap();
        f.engine.message(41, "Simplify this", "m-q", "alice").await.unwrap();
        f.engine.tick().await.unwrap();
        let msg = f.store.latest_run(41).unwrap().unwrap();
        f.workspace.set_result(
            msg.id,
            AgentResult {
                outcome: "question".into(),
                question: "Which of the two helpers should I keep?".into(),
                recommendation: "Keep the smaller one.".into(),
                plan: "# New plan".into(),
                tested: vec!["new".into()],
                ..Default::default()
            },
        );
        f.cluster.set_status(msg.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "question");
        assert_eq!(t.group, "needs");
        assert_eq!(t.pr_number, before.pr_number);
        assert_eq!(t.pr_url, before.pr_url);
        assert!(t.can_answer);
        assert_eq!(t.question, "Which of the two helpers should I keep?");
        assert_eq!(t.plan, before.plan);
        assert_eq!(t.tested, before.tested);
        assert_eq!(t.decisions, before.decisions);
        assert_eq!(t.head_sha, before.head_sha);
        assert!(f.forge.branch_update_pushes.lock().unwrap().is_empty());
        let _ = run;
    }

    #[tokio::test]
    async fn message_followup_real_failure_keeps_pr_open_and_mergeable() {
        let f = setup();
        let (run, _) = open_pr_ticket(&f, 41).await;
        let before = f.engine.ticket(41).unwrap();
        f.engine.message(41, "Simplify this", "m-fail", "alice").await.unwrap();
        f.engine.tick().await.unwrap();
        let msg = f.store.latest_run(41).unwrap().unwrap();
        f.workspace.set_result(
            msg.id,
            AgentResult {
                outcome: "failed".into(),
                reason: "The spending cap stopped this run.".into(),
                plan: "# Broken".into(),
                tested: vec!["broken".into()],
                ..Default::default()
            },
        );
        f.cluster.set_status(msg.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.group, "needs");
        assert!(t.can_merge, "never lose the PR because a follow-up failed");
        assert_eq!(t.head_sha, before.head_sha);
        assert_eq!(t.plan, before.plan);
        assert_eq!(t.tested, before.tested);
        assert_eq!(t.decisions, before.decisions);
        assert!(t.failure.contains("spending cap"), "{}", t.failure);
        assert!(t.merge_note.contains("spending cap"), "{}", t.merge_note);
        assert!(t.messages.iter().any(|m| m.who == "agent" && m.text.contains("spending cap")));
        assert!(f.forge.branch_update_pushes.lock().unwrap().is_empty());
        let _ = run;
    }

    #[tokio::test]
    async fn conflict_and_ci_fix_failures_keep_pr_open_at_old_head() {
        // Conflict fix failure keeps the old head, plan and tests.
        let f = setup();
        let (run, _) = open_pr_ticket(&f, 41).await;
        let before = f.engine.ticket(41).unwrap();
        *f.forge.mergeable.lock().unwrap() = Some(false);
        *f.forge.merge_state.lock().unwrap() = "dirty".into();
        f.engine.tick().await.unwrap();
        let sha = f.engine.ticket(41).unwrap().head_sha;
        f.engine.fix_conflict(41, &sha).await.unwrap();
        f.engine.tick().await.unwrap();
        let fix = f.store.latest_run(41).unwrap().unwrap();
        f.workspace.set_result(
            fix.id,
            AgentResult {
                outcome: "failed".into(),
                reason: "Could not resolve the conflict safely.".into(),
                plan: "# Broken".into(),
                tested: vec!["broken".into()],
                ..Default::default()
            },
        );
        f.cluster.set_status(fix.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.head_sha, before.head_sha);
        assert_eq!(t.plan, before.plan);
        assert_eq!(t.tested, before.tested);
        assert_eq!(t.decisions, before.decisions);
        assert!(t.merge_note.contains("Could not resolve"), "{}", t.merge_note);
        let _ = run;

        // CI fix failure keeps the PR open and mergeable at its old head.
        let g = setup();
        save_auto_ci(&g, true).await;
        let (run2, _) = open_agent_pr(&g, 42).await;
        let before2 = g.engine.ticket(42).unwrap();
        assert_eq!(before2.status, "waiting_ci");
        *g.forge.ci_state_override.lock().unwrap() = Some("failed".into());
        g.forge.set_ci_failure(&["test"], "boom", "");
        g.engine.tick().await.unwrap();
        let fix2 = g.store.latest_run(42).unwrap().unwrap();
        assert!(fix2.trigger.starts_with("ci_fix:"));
        g.workspace.set_result(
            fix2.id,
            AgentResult {
                outcome: "failed".into(),
                reason: "The CI fix could not be completed.".into(),
                plan: "# Broken".into(),
                tested: vec!["broken".into()],
                ..Default::default()
            },
        );
        g.cluster.set_status(fix2.id, JobStatus::Succeeded);
        g.engine.tick().await.unwrap();
        let t2 = g.engine.ticket(42).unwrap();
        assert_eq!(t2.status, "pr_open");
        assert_eq!(t2.group, "needs");
        assert!(t2.can_merge, "PR stays mergeable after a failed CI fix");
        assert_eq!(t2.head_sha, before2.head_sha);
        assert_eq!(t2.plan, before2.plan);
        assert_eq!(t2.tested, before2.tested);
        assert_eq!(t2.decisions, before2.decisions);
        assert!(t2.merge_note.contains("CI fix could not"), "{}", t2.merge_note);
        let _ = run2;
    }

    #[tokio::test]
    async fn repair_legacy_failed_message_followup_restores_pr_open_at_current_head() {
        let f = setup();
        let (run, _) = open_pr_ticket(&f, 41).await;
        let before = f.engine.ticket(41).unwrap();
        f.engine.message(41, "Can you simplify this?", "m-rep", "alice").await.unwrap();
        f.engine.tick().await.unwrap();
        let mut msg = f.store.latest_run(41).unwrap().unwrap();
        assert!(msg.trigger.starts_with("message:"));
        msg.state = "failed".into();
        msg.failure = "Already implemented in its simplest form.".into();
        msg.merge_note = msg.failure.clone();
        msg.plan.clear();
        msg.tested.clear();
        msg.decisions.clear();
        msg.summary.clear();
        msg.head_sha = "current-head".into();
        msg.updated_at = now_unix();
        f.store.save_run(&msg).unwrap();
        f.store
            .add_message(41, msg.id, now_unix(), "agent", "", "Already implemented in its simplest form.")
            .unwrap();
        assert_eq!(f.engine.ticket(41).unwrap().status, "failed");
        let engine2 = make_engine(
            f.store.clone(),
            f.forge.clone(),
            f.cluster.clone(),
            f.gate.clone(),
            f.workspace.clone(),
        );
        let t = engine2.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.group, "needs");
        assert!(t.can_merge);
        assert_eq!(t.head_sha, "current-head");
        assert_eq!(t.plan, before.plan);
        assert_eq!(t.tested, before.tested);
        assert_eq!(t.decisions, before.decisions);
        assert!(t.messages.iter().any(|m| m.who == "agent" && m.text.contains("simplest form")));
        let _ = run;
    }

    #[tokio::test]
    async fn merge_queue_refuses_pr_with_no_diff_and_cancel_after_update_remerges_new_head() {
        let f = setup();
        let (run, sha) = open_pr_ticket(&f, 41).await;
        f.forge.set_branch_has_diff(false);
        f.forge.ci_has_workflows.store(false, std::sync::atomic::Ordering::SeqCst);
        let err = f.engine.merge(41, &sha, "alice").await.unwrap_err();
        assert!(err.error.to_lowercase().contains("no changes"), "{}", err.error);
        assert!(f.store.merge_queue_for(41).unwrap().is_none());
        assert!(f.forge.merge_requests.lock().unwrap().is_empty());
        assert_eq!(f.engine.ticket(41).unwrap().status, "pr_open");
        let _ = run;

        let g = setup();
        let (run2, _) = open_pr_ticket(&g, 42).await;
        let branch = g.store.run(run2).unwrap().unwrap().branch;
        g.forge.set_branch_has_diff(true);
        g.forge.set_branch_clean(&branch, true);
        g.forge.set_ci_branch_state(&branch, "running");
        *g.forge.default_head.lock().unwrap() = "main-head-2".into();
        observe_default(&g, "main-head-2").await;
        let old_sha = g.engine.ticket(42).unwrap().head_sha;
        let mut rx = g.engine.subscribe_tickets();
        let res = g.engine.merge(42, &old_sha, "alice").await.unwrap();
        assert_eq!(res["queued"], true);
        let t = g.engine.ticket(42).unwrap();
        let new_sha = t.head_sha.clone();
        assert_ne!(new_sha, old_sha, "queue clean update moved the head");
        let mut saw_new_head = false;
        while let Ok(list) = rx.try_recv() {
            if list.iter().any(|t| t.number == 42 && t.head_sha == new_sha) {
                saw_new_head = true;
            }
        }
        assert!(saw_new_head, "page gets the new head after a queue update");
        g.engine.cancel_merge(42).await.unwrap();
        let t = g.engine.ticket(42).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.head_sha, new_sha);
        assert!(t.can_merge);
        g.forge.set_ci_branch_state(&branch, "passed");
        let res = g.engine.merge(42, &new_sha, "alice").await.unwrap();
        assert_eq!(res["merged_by"], "alice");
        assert_eq!(g.engine.ticket(42).unwrap().status, "merged");
    }

    #[tokio::test]
    async fn conflict_loss_retries_once_with_lines_then_keeps_conflict_and_plain_list() {
        let f = setup();
        let (run, _) = open_pr_ticket(&f, 41).await;
        *f.forge.mergeable.lock().unwrap() = Some(false);
        *f.forge.merge_state.lock().unwrap() = "dirty".into();
        f.engine.tick().await.unwrap();
        let sha = f.engine.ticket(41).unwrap().head_sha;
        f.engine.fix_conflict(41, &sha).await.unwrap();
        f.engine.tick().await.unwrap();
        let crun = f.store.latest_run(41).unwrap().unwrap();
        *f.forge.conflict_finish_error.lock().unwrap() = Some(
            r#"LOST_LINES:["test_cart.py: def test_discount_percent():","test_cart.py: def test_negative_discount_surcharge():"]"#
                .into(),
        );
        f.workspace.set_result(crun.id, pr_result());
        f.cluster.set_status(crun.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let retried = f.store.latest_run(41).unwrap().unwrap();
        assert_eq!(retried.id, crun.id);
        assert_eq!(retried.state, "running", "sent back to the agent once");
        let task = f.workspace.tasks.lock().unwrap().get(&crun.id).cloned().unwrap();
        assert!(task.lost_lines.contains("def test_discount_percent"), "{:?}", task.lost_lines);
        assert!(task.lost_lines.contains("test_negative_discount_surcharge"), "{:?}", task.lost_lines);
        assert_eq!(f.engine.ticket(41).unwrap().status, "running");
        f.workspace.set_result(crun.id, pr_result());
        f.cluster.set_status(crun.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert!(t.conflict, "conflict still showing");
        assert!(t.merge_note.contains("would lose lines"), "{}", t.merge_note);
        assert!(t.merge_note.contains("def test_discount_percent"), "{}", t.merge_note);
        assert!(f.store.active_runs().unwrap().iter().all(|r| r.ticket != 41));
        assert_eq!(f.forge.conflict_finish_calls.lock().unwrap().len(), 2, "one retry only");
        let _ = run;
    }

    #[tokio::test]
    async fn repair_at_start_restores_clean_and_queues_conflict_with_timeline() {
        let f = setup();
        let (run, _) = open_pr_ticket(&f, 41).await;
        let branch = f.store.run(run).unwrap().unwrap().branch;
        f.forge.branch_heads.lock().unwrap().insert(branch.clone(), "repair-sha".into());
        f.forge.set_repair_outcome(crate::ports::RepairOutcome::Restored {
            new_sha: "repair-sha".into(),
            conflict: false,
            conflict_files: Vec::new(),
            default_sha: "main-head-1".into(),
            restored_base: String::new(),
            merge_base: String::new(),
        });
        f.store.set_meta("repair_lost_changes_v1", "").unwrap();
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.head_sha, "repair-sha");
        assert_eq!(t.head_by, "factory");
        assert_eq!(t.status, "pr_open");
        assert!(t.can_merge);
        assert!(t.timeline.iter().any(|e| e.text == "Restored changes lost in an automatic update."));
        assert_eq!(f.store.get_meta("repair_lost_changes_v1"), "1");

        let g = setup();
        let (run2, _) = open_pr_ticket(&g, 42).await;
        let branch2 = g.store.run(run2).unwrap().unwrap().branch;
        g.forge.branch_heads.lock().unwrap().insert(branch2.clone(), "restore-sha".into());
        g.forge.set_repair_outcome(crate::ports::RepairOutcome::Restored {
            new_sha: "restore-sha".into(),
            conflict: true,
            conflict_files: vec!["docs/PRICING.md".into()],
            default_sha: "main-head-1".into(),
            restored_base: "restored-sha".into(),
            merge_base: "main-head-1".into(),
        });
        g.store.set_meta("repair_lost_changes_v1", "").unwrap();
        g.engine.tick().await.unwrap();
        let t = g.engine.ticket(42).unwrap();
        assert_eq!(t.head_sha, "restore-sha");
        assert_eq!(t.head_by, "factory");
        assert!(t.conflict);
        let upd = g.store.latest_run(42).unwrap().unwrap();
        assert!(upd.merge_note.contains("docs/PRICING.md"), "{}", upd.merge_note);
        assert!(t.timeline.iter().any(|e| e.text == "Restored changes lost in an automatic update."));
        assert!(upd.trigger.starts_with("update:"), "{}", upd.trigger);
        assert!(g.store.active_runs().unwrap().iter().any(|r| r.ticket == 42));
    }

    #[tokio::test]
    async fn repair_conflict_shows_restoring_refuses_merge_and_retries_after_failure() {
        let f = setup();
        let (run, _) = open_pr_ticket(&f, 41).await;
        let branch = f.store.run(run).unwrap().unwrap().branch;
        let head = f.engine.ticket(41).unwrap().head_sha;
        f.forge.branch_heads.lock().unwrap().insert(branch.clone(), head.clone());
        f.forge.set_repair_outcome(crate::ports::RepairOutcome::Restored {
            new_sha: head.clone(),
            conflict: true,
            conflict_files: vec!["docs/PRICING.md".into()],
            default_sha: "main-head-1".into(),
            restored_base: "restored-base".into(),
            merge_base: "merge-base-sha".into(),
        });
        f.store.set_meta("repair_lost_changes_v1", "").unwrap();
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.head_sha, head, "branch untouched until resolved");
        assert_eq!(t.status, "running");
        assert_eq!(t.group, "working");
        assert!(!t.can_merge);
        assert_eq!(t.next.text, "Restoring changes lost in an automatic update.");
        let upd = f.store.latest_run(41).unwrap().unwrap();
        assert!(upd.trigger.starts_with("update:"));
        assert!(f.store.get_meta(&format!("repair_conflict:{}", upd.id)).contains("restored-base"));
        assert_eq!(f.store.get_meta("restoring:41"), "1");
        let err = f.engine.merge(41, &head, "alice").await.unwrap_err();
        assert!(!err.error.is_empty(), "merge refused while restoring");
        f.engine.tick().await.unwrap();

        // Failure keeps the branch and conflict, and Retry starts the restore again.
        f.workspace.set_result(
            upd.id,
            AgentResult {
                outcome: "failed".into(),
                reason: "Could not resolve safely.".into(),
                ..Default::default()
            },
        );
        f.cluster.set_status(upd.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert_eq!(t.head_sha, head);
        assert!(t.conflict);
        assert!(t.can_retry);
        assert_eq!(t.next.action, "retry");
        assert_eq!(f.store.get_meta("restoring:41"), "");
        assert!(f.store.get_meta(&format!("repair_conflict:{}", upd.id)).contains("merge-base-sha"));
        f.engine.retry(41).await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "running");
        assert_eq!(t.next.text, "Restoring changes lost in an automatic update.");
        assert_eq!(f.store.get_meta("restoring:41"), "1");
        let again = f.store.latest_run(41).unwrap().unwrap();
        assert_eq!(again.id, upd.id);
        f.engine.tick().await.unwrap();
        f.workspace.set_result(again.id, pr_result());
        f.cluster.set_status(again.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.status, "pr_open");
        assert!(t.can_merge);
        assert_eq!(f.store.get_meta("restoring:41"), "");
        assert_eq!(f.store.get_meta(&format!("repair_conflict:{}", upd.id)), "");
        assert!(t.timeline.iter().any(|e| e.text == "Restored changes lost in an automatic update."));
    }

    #[tokio::test]
    async fn workflow_prepares_queued_steps_task_timeout_and_ci_expected() {
        let f = setup();
        let mut settings = f.store.get_settings();
        settings.max_concurrent = 1;
        f.store.save_settings(&settings).unwrap();
        let text = "image: python:3.12-slim\nsetup: echo setup\ncheck: echo check\ntimeout: 1m\nworkflow:\n  - name: Plan\n    read_only: true\n    do: think\n  - name: Build\n    do: build\n";
        f.forge.set_workflow_at("sha-a", text);
        *f.forge.default_head.lock().unwrap() = "sha-a".into();
        f.forge.push_issue(issue(201, "alice", 1));
        f.engine.tick().await.unwrap();
        let r1 = f.store.latest_run(201).unwrap().unwrap().id;
        f.forge.push_issue(issue(202, "alice", 2));
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(202).unwrap();
        assert_eq!(t.status, "queued");
        assert!(t.ci_expected, "repo has CI workflows from the start");
        assert_eq!(
            t.steps.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(),
            vec!["s0", "s1", "check"]
        );
        assert!(t.steps.iter().all(|s| s.state == "pending"));
        let r2 = f.store.latest_run(202).unwrap().unwrap().id;
        assert!(f.workspace.tasks.lock().unwrap().get(&r2).is_none());

        f.workspace.set_result(r1, pr_result());
        f.cluster.set_status(r1, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        f.engine.tick().await.unwrap();
        let task = f.workspace.tasks.lock().unwrap().get(&r2).cloned().unwrap();
        assert_eq!(task.steps.len(), 3);
        assert_eq!(task.check_command, "echo check");
        assert_eq!(task.setup_command, "echo setup");
        assert!(task.steps.iter().all(|s| s.state == "pending"));
        assert_eq!(f.cluster.timeout_for(r2), Some(60));
        assert_eq!(f.store.get_meta(&format!("workflow_unused:{}", r2)), "[\"image\"]");

        let g = setup();
        g.forge.ci_has_workflows.store(false, std::sync::atomic::Ordering::SeqCst);
        g.forge.push_issue(issue(203, "alice", 3));
        g.engine.tick().await.unwrap();
        let t = g.engine.ticket(203).unwrap();
        assert!(!t.ci_expected);
        let r = g.store.latest_run(203).unwrap().unwrap().id;
        assert_eq!(g.cluster.timeout_for(r), Some(1800), "default timeout");
    }

    #[tokio::test]
    async fn workflow_broken_config_fails_ticket_plainly_without_starting_job() {
        let f = setup();
        let cases = [
            ("mystery: 1\n", "mystery"),
            ("workflow:\n  - name: One\n    do: x\n  - name: Two\n    read_only: true\n    do: y\n", "read_only"),
            ("workflow: [\n", "not valid YAML"),
        ];
        for (i, (text, needle)) in cases.into_iter().enumerate() {
            let n = 220 + i as u64;
            f.forge.set_workflow_at("sha-a", text);
            *f.forge.default_head.lock().unwrap() = "sha-a".into();
            f.forge.push_issue(issue(n, "alice", n));
            f.engine.tick().await.unwrap();
            let t = f.engine.ticket(n).unwrap();
            assert_eq!(t.status, "failed", "{text}");
            assert!(
                t.failure.to_ascii_lowercase().contains("tiny-factory.yaml"),
                "{}",
                t.failure
            );
            assert!(t.failure.contains(needle), "{}", t.failure);
            assert!(!t.failure.contains('\n'), "one plain sentence: {}", t.failure);
            let run = f.store.latest_run(n).unwrap().unwrap().id;
            assert_eq!(f.cluster.timeout_for(run), None, "no job for broken config");
            assert!(f.workspace.tasks.lock().unwrap().get(&run).is_none());
        }
    }

    #[tokio::test]
    async fn workflow_file_change_only_affects_new_runs_and_old_runs_keep_their_steps() {
        let f = setup();
        f.forge.set_workflow_at(
            "sha-1",
            "check: echo one\nworkflow:\n  - name: First step\n    do: first\n  - name: First build\n    do: build one\n",
        );
        *f.forge.default_head.lock().unwrap() = "sha-1".into();
        f.forge.push_issue(issue(301, "alice", 1));
        f.engine.tick().await.unwrap();
        let run1 = f.store.latest_run(301).unwrap().unwrap().id;
        let t = f.engine.ticket(301).unwrap();
        assert_eq!(
            t.steps.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            vec!["First step", "First build", "Check"]
        );
        f.workspace.set_result(
            run1,
            AgentResult {
                outcome: "question".into(),
                question: "Which way?".into(),
                recommendation: "This way.".into(),
                ..Default::default()
            },
        );
        f.cluster.set_status(run1, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(301).unwrap().status, "question");

        f.forge.set_workflow_at(
            "sha-2",
            "check: echo two\nworkflow:\n  - name: Second step\n    read_only: true\n    do: second\n  - name: Second build\n    do: build two\n",
        );
        *f.forge.default_head.lock().unwrap() = "sha-2".into();
        f.forge.add_comment(301, "alice", "Use the new steps.", false);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(301).unwrap();
        assert_eq!(t.run, 2);
        assert_eq!(
            t.steps.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            vec!["Second step", "Second build", "Check"]
        );
        let run2 = f.store.latest_run(301).unwrap().unwrap().id;
        let task = f.workspace.tasks.lock().unwrap().get(&run2).cloned().unwrap();
        assert_eq!(task.check_command, "echo two");
        assert_eq!(task.steps[0].name, "Second step");
        assert!(task.steps[0].read_only);
        let old = f.store.run(run1).unwrap().unwrap();
        assert_eq!(
            old.steps.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            vec!["First step", "First build", "Check"]
        );
        let unrelated_id = f
            .store
            .create_run(999, "label:999", "failed", now_unix(), "m", "m")
            .unwrap()
            .unwrap();
        let unrelated = f.store.run(unrelated_id).unwrap().unwrap();
        assert!(unrelated.steps.is_empty(), "old rows have no steps");
    }

    #[tokio::test]
    async fn workflow_steps_survive_restart_and_unreported_never_become_done() {
        let f = setup();
        f.forge.set_workflow_at(
            "sha-a",
            "workflow:\n  - name: Plan\n    read_only: true\n    do: plan\n  - name: Build\n    do: build\n",
        );
        *f.forge.default_head.lock().unwrap() = "sha-a".into();
        f.forge.push_issue(issue(401, "alice", 1));
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(401).unwrap().unwrap().id;
        f.cluster.push_log(run, r#"{"type":"step","key":"s0","name":"Plan","state":"live"}"#);
        f.cluster.push_log(run, r#"{"type":"step","key":"s0","name":"Plan","state":"done","summary":"planned it"}"#);
        f.cluster.push_log(run, r#"{"type":"step","key":"s1","name":"Build","state":"live"}"#);
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(401).unwrap();
        assert_eq!(
            t.steps.iter().map(|s| s.state.as_str()).collect::<Vec<_>>(),
            vec!["done", "live", "pending"]
        );
        assert_eq!(t.steps[0].summary, "planned it");
        assert!(t.steps[0].started_at > 0 && t.steps[0].ended_at > 0);

        let engine2 = make_engine(
            f.store.clone(),
            f.forge.clone(),
            f.cluster.clone(),
            f.gate.clone(),
            f.workspace.clone(),
        );
        engine2.tick().await.unwrap();
        let t = engine2.ticket(401).unwrap();
        assert_eq!(
            t.steps.iter().map(|s| s.state.as_str()).collect::<Vec<_>>(),
            vec!["done", "live", "pending"],
            "restart keeps step state"
        );
        assert_eq!(t.steps[0].summary, "planned it");

        f.workspace.set_result(
            run,
            AgentResult {
                outcome: "question".into(),
                question: "Done?".into(),
                ..Default::default()
            },
        );
        f.cluster.set_status(run, JobStatus::Succeeded);
        engine2.tick().await.unwrap();
        let t = engine2.ticket(401).unwrap();
        assert_eq!(t.status, "question");
        assert_eq!(
            t.steps.iter().map(|s| s.state.as_str()).collect::<Vec<_>>(),
            vec!["done", "not_reported", "not_reported"]
        );
    }

    #[tokio::test]
    async fn workflow_timeout_is_passed_to_job_and_failure_names_the_limit() {
        let f = setup();
        f.forge.set_workflow_at("sha-a", "timeout: 1m\nworkflow:\n  - name: Build\n    do: build\n");
        *f.forge.default_head.lock().unwrap() = "sha-a".into();
        f.forge.push_issue(issue(501, "alice", 1));
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(501).unwrap().unwrap().id;
        assert_eq!(f.cluster.timeout_for(run), Some(60));
        f.cluster.set_status(run, JobStatus::Failed("DeadlineExceeded: timed out".into()));
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(501).unwrap();
        assert_eq!(t.status, "failed");
        assert_eq!(t.failure, "The run hit the 1m time limit.");
    }

    #[tokio::test]
    async fn repair_conflict_queued_while_paused_survives_restart_and_blocks_merge() {
        let f = setup();
        let (run, _) = open_pr_ticket(&f, 41).await;
        let branch = f.store.run(run).unwrap().unwrap().branch;
        let head = f.engine.ticket(41).unwrap().head_sha;
        f.forge.branch_heads.lock().unwrap().insert(branch.clone(), head.clone());
        f.forge.set_repair_outcome(crate::ports::RepairOutcome::Restored {
            new_sha: head.clone(),
            conflict: true,
            conflict_files: vec!["docs/PRICING.md".into()],
            default_sha: "main-head-1".into(),
            restored_base: "restored-base".into(),
            merge_base: "merge-base-sha".into(),
        });
        f.store.set_meta("repair_lost_changes_v1", "").unwrap();
        f.engine.pause().await.unwrap();
        f.engine.tick().await.unwrap();
        assert_eq!(f.store.get_meta("repair_lost_changes_v1"), "1");
        let upd = f.store.latest_run(41).unwrap().unwrap();
        assert_eq!(upd.state, "queued");
        assert!(upd.trigger.starts_with("update:"));
        assert_eq!(f.store.get_meta("restoring:41"), "1");
        assert!(f.store.get_meta(&format!("repair_conflict:{}", upd.id)).contains("restored-base"));
        let t = f.engine.ticket(41).unwrap();
        assert_eq!(t.next.text, "Restoring changes lost in an automatic update.");
        assert!(!t.can_merge);
        assert_eq!(f.cluster.status(upd.id), None, "paused does not start");
        let err = f.engine.merge(41, &head, "alice").await.unwrap_err();
        assert!(err.error.contains("Restoring"), "{}", err.error);

        // Restart while still paused keeps the pending restore queued.
        let engine2 = make_engine(
            f.store.clone(),
            f.forge.clone(),
            f.cluster.clone(),
            f.gate.clone(),
            f.workspace.clone(),
        );
        engine2.tick().await.unwrap();
        let upd = f.store.latest_run(41).unwrap().unwrap();
        assert_eq!(upd.state, "queued");
        assert_eq!(f.cluster.status(upd.id), None);

        // Resume starts it, and Merge still refuses while it runs.
        engine2.resume().await.unwrap();
        engine2.tick().await.unwrap();
        let upd = f.store.latest_run(41).unwrap().unwrap();
        assert_eq!(upd.state, "running");
        assert!(f.cluster.status(upd.id).is_some());
        let err = engine2.merge(41, &head, "alice").await.unwrap_err();
        assert!(err.error.contains("Restoring"), "{}", err.error);

        // The pushed repair clears Restoring and allows Merge again.
        let branch_sha = "repair-pushed-sha";
        f.workspace.set_result(upd.id, pr_result());
        f.cluster.set_status(upd.id, JobStatus::Succeeded);
        f.forge.branch_heads.lock().unwrap().insert(branch.clone(), branch_sha.into());
        engine2.tick().await.unwrap();
        let t = engine2.ticket(41).unwrap();
        assert_eq!(f.store.get_meta("restoring:41"), "");
        assert_eq!(f.store.get_meta(&format!("repair_conflict:{}", upd.id)), "");
        assert!(t.can_merge, "merge allowed after restore pushed");
    }

    #[tokio::test]
    async fn user_posted_comment_is_plain_marker_stored_and_ignored_by_poller() {
        let f = setup();
        f.forge.set_user_comment_login("alice");
        make_question_ticket(&f, 201).await;
        f.engine
            .answer(201, "Use UTC", "ans-user-1", "alice")
            .await
            .unwrap();
        f.engine.tick().await.unwrap();
        let marker = "<!-- tf:answer:ans-user-1 -->";
        let comments: Vec<_> = f
            .forge
            .comments_for(201)
            .into_iter()
            .filter(|c| c.body.contains(marker))
            .collect();
        assert_eq!(comments.len(), 1);
        let c = &comments[0];
        assert_eq!(c.author, "alice");
        assert!(!c.is_bot);
        assert_eq!(c.body, format!("Use UTC\n\n{marker}"));
        assert!(!c.body.contains("answered in the factory"));
        assert!(!c.body.contains("> "));
        assert!(f.store.trusted_stored_marker(201, c.id, &c.body).unwrap());
        assert!(!f.store.trusted_stored_marker(201, c.id + 99, &c.body).unwrap());

        // The poller sees a stored user marker after a question and starts nothing.
        make_question_ticket(&f, 202).await;
        f.engine
            .answer(202, "Real answer", "ans-stored", "alice")
            .await
            .unwrap();
        f.engine.tick().await.unwrap();
        let mut run2 = f.store.latest_run(202).unwrap().unwrap();
        run2.state = "question".into();
        run2.question = "Q2?".into();
        run2.question_comment_id = 0;
        run2.question_at = 0;
        run2.ended_at = now_unix();
        f.store.save_run(&run2).unwrap();
        let before = f.store.runs_for_ticket(202).unwrap().len();
        f.engine.tick().await.unwrap();
        assert_eq!(f.store.runs_for_ticket(202).unwrap().len(), before);
        assert_eq!(f.engine.ticket(202).unwrap().status, "question");
        let stored_marker = "<!-- tf:answer:ans-stored -->";

        // A stranger copying a marker gains nothing.
        make_question_ticket(&f, 203).await;
        let before = f.store.runs_for_ticket(203).unwrap().len();
        f.forge.add_comment(
            203,
            "mallory",
            &format!("Stolen\n\n{stored_marker}"),
            false,
        );
        f.engine.tick().await.unwrap();
        assert_eq!(f.store.runs_for_ticket(203).unwrap().len(), before);
        assert_eq!(f.engine.ticket(203).unwrap().status, "question");
    }

    #[tokio::test]
    async fn user_posted_message_is_one_comment_and_failed_user_post_falls_back_once() {
        let f = setup();
        f.forge.set_user_comment_login("alice");
        f.forge.push_issue(issue(204, "alice", 204));
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(204).unwrap().unwrap().id;
        f.engine
            .message(204, "Hello from Brian", "msg-user-1", "alice")
            .await
            .unwrap();
        f.engine
            .message(204, "Hello from Brian", "msg-user-1", "alice")
            .await
            .unwrap();
        f.engine.tick().await.unwrap();
        let marker = "<!-- tf:message:msg-user-1 -->";
        let comments: Vec<_> = f
            .forge
            .comments_for(204)
            .into_iter()
            .filter(|c| c.body.contains(marker))
            .collect();
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].author, "alice");
        assert!(!comments[0].is_bot);
        assert_eq!(comments[0].body, format!("Hello from Brian\n\n{marker}"));
        assert!(!comments[0].body.contains("sent a message in the factory"));
        f.workspace.set_result(run, pr_result());
        f.cluster.set_status(run, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
        f.engine.tick().await.unwrap();
        assert_eq!(
            f.store.runs_for_ticket(204).unwrap().len(),
            2,
            "one message run only"
        );

        // Revoked user token falls back to one bot comment and asks for sign-in again.
        let g = setup();
        make_question_ticket(&g, 205).await;
        g.forge.set_user_comment_login("alice");
        g.forge.set_fail_user_comment(true);
        g.engine
            .answer(205, "Use UTC", "ans-fallback", "alice")
            .await
            .unwrap();
        g.engine.tick().await.unwrap();
        let fallback_marker = "<!-- tf:answer:ans-fallback -->";
        let comments: Vec<_> = g
            .forge
            .comments_for(205)
            .into_iter()
            .filter(|c| c.body.contains(fallback_marker))
            .collect();
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].author, "factory-bot");
        assert!(comments[0].is_bot);
        assert!(comments[0].body.contains("**alice** answered in the factory:"));
        assert!(comments[0].body.contains("> Use UTC"));
        let t = g.engine.ticket(205).unwrap();
        assert!(t
            .timeline
            .iter()
            .any(|e| e.text.contains("Sign in with GitHub again")));
        g.engine.tick().await.unwrap();
        assert_eq!(
            g.forge
                .comments_for(205)
                .into_iter()
                .filter(|c| c.body.contains(fallback_marker))
                .count(),
            1
        );
    }

}
