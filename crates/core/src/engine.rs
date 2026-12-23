use crate::ports::{
    Cluster, Comment, Forge, Gate, Issue, JobStatus, PrState, PublishOutcome, Task, TaskComment,
    Workspace,
};
use crate::store::{RunRow, Store};
use crate::view::{
    EngineError, Next, OutputEvent, OutputLine, Settings, SettingsInput, StageEntry, Ticket,
    TimelineEntry,
};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::{Mutex, broadcast};

pub const DEFAULT_TIME_LIMIT_SECS: i64 = 30 * 60;
const PORT_ERROR_DEADLINE_SECS: i64 = 15 * 60;
const PR_TITLE_MAX: usize = 200;
const PR_BODY_MAX: usize = 60_000;
const PENDING_FAILURE_COMMENTS: &str = "pending_failure_comments";

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn one_line(s: &str) -> String {
    let line = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if line.chars().count() > 180 {
        let mut out: String = line.chars().take(177).collect();
        out.push_str("...");
        out
    } else {
        line.to_string()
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
    let line = raw.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if line.is_empty() {
        return "The run failed without a reason.".into();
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

pub struct Engine {
    store: Store,
    forge: Arc<dyn Forge>,
    cluster: Arc<dyn Cluster>,
    gate: Arc<dyn Gate>,
    workspace: Arc<dyn Workspace>,
    tickets_tx: broadcast::Sender<Vec<Ticket>>,
    output_tx: broadcast::Sender<OutputEvent>,
    lock: Mutex<()>,
    time_limit_secs: i64,
    retry_base_secs: i64,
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
        Self {
            store,
            forge,
            cluster,
            gate,
            workspace,
            tickets_tx,
            output_tx,
            lock: Mutex::new(()),
            time_limit_secs: DEFAULT_TIME_LIMIT_SECS,
            retry_base_secs: 5,
            data_dir: PathBuf::from("/data"),
            gate_url: String::new(),
            proxy_url: String::new(),
            scripted: false,
        }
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

    pub fn settings(&self) -> Settings {
        self.store.get_settings()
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
        let changed: Vec<Ticket> = after
            .into_iter()
            .filter(|t| old.get(&t.number) != Some(t))
            .collect();
        if !changed.is_empty() {
            let _ = self.tickets_tx.send(changed);
        }
    }

    fn build_ticket(&self, t: crate::store::TicketRow) -> rusqlite::Result<Option<Ticket>> {
        let runs = self.store.runs_for_ticket(t.number)?;
        let Some(latest) = runs.last() else {
            return Ok(None);
        };
        let internal_status = latest.state.clone();
        let active = matches!(internal_status.as_str(), "queued" | "running" | "publishing");
        let status = if internal_status == "publishing" {
            "running".to_string()
        } else {
            internal_status.clone()
        };
        let group = if active {
            "working"
        } else if t.dismissed || matches!(internal_status.as_str(), "merged" | "stopped") {
            "done"
        } else {
            "needs"
        };
        let timeline: Vec<TimelineEntry> = self.store.timeline_for_ticket(t.number)?;
        let stages: Vec<StageEntry> = self.store.stages_for_run(latest.id)?;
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
        } else if t.ci_allowed {
            "allowed".to_string()
        } else if t.ci_requested {
            "requested".to_string()
        } else {
            "not_run".to_string()
        };
        let can_run_ci = pr_number != 0 && !t.ci_requested && !t.ci_allowed;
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
                    text: if latest.question.is_empty() {
                        "Answer the question on the ticket.".into()
                    } else {
                        one_line(&latest.question)
                    },
                    action: "answer".into(),
                    url: t.url.clone(),
                },
                "failed" => Next {
                    text: if failure.is_empty() {
                        "The run failed.".into()
                    } else {
                        one_line(&failure)
                    },
                    action: "retry".into(),
                    url: t.url.clone(),
                },
                "no_pr" => Next {
                    text: {
                        let s = if !latest.summary.is_empty() {
                            latest.summary.clone()
                        } else if !latest.result_reason.is_empty() {
                            latest.result_reason.clone()
                        } else {
                            "No pull request was opened.".into()
                        };
                        one_line(&s)
                    },
                    action: "retry".into(),
                    url: t.url.clone(),
                },
                "pr_open" => Next {
                    text: if latest.summary.is_empty() {
                        "Review the pull request.".into()
                    } else {
                        one_line(&latest.summary)
                    },
                    action: "review".into(),
                    url: latest.pr_url.clone(),
                },
                _ => Next {
                    text: String::new(),
                    action: "none".into(),
                    url: String::new(),
                },
            }
        };
        if active && t.error_count >= 3 && !t.last_error.is_empty() {
            next.text = format!("Retrying after an error: {}", one_line(&t.last_error));
        }
        let can_stop = active;
        let can_retry = !active && !t.dismissed && matches!(latest.state.as_str(), "failed" | "stopped" | "no_pr");
        let can_dismiss = group == "needs" && !t.dismissed;
        Ok(Some(Ticket {
            number: t.number,
            title: t.title,
            group: group.to_string(),
            status,
            run: runs.len() as u64,
            updated_at: latest.updated_at.max(t.updated_at),
            started_at: latest.started_at,
            created_at: t.created_at,
            ended_at: latest.ended_at,
            cost_usd,
            ticket_url: t.url,
            pr_url: latest.pr_url.clone(),
            thread_url: String::new(),
            pr_number,
            unfinished: latest.unfinished,
            summary: latest.summary.clone(),
            question: latest.question.clone(),
            recommendation: latest.recommendation.clone(),
            evidence: latest.evidence.clone(),
            failure,
            plan: latest.plan.clone(),
            tested: latest.tested.clone(),
            untested: latest.untested.clone(),
            decisions: latest.decisions.clone(),
            models,
            timeline,
            stages,
            can_stop,
            can_retry,
            can_dismiss,
            ci,
            can_run_ci,
            next,
        }))
    }

    pub async fn tick(&self) -> Result<(), String> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let settings = self.store.get_settings();
        let paused = self.store.paused();

        if !paused {
            self.poll_issues(&settings, now).await;
        }
        self.poll_answers(&settings, now).await;
        if !paused {
            self.start_queued(&settings, now).await;
        }
        self.advance_running(now).await;
        self.advance_publishing(now).await;
        self.poll_prs(now).await;
        self.maybe_ci(now).await;
        self.retry_pending_failure_comments().await;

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

    fn clear_ticket_error(&self, ticket: u64, now: i64) {
        if let Ok(Some(t)) = self.store.ticket(ticket) {
            if t.error_count != 0 || !t.last_error.is_empty() {
                let _ = self.store.clear_ticket_error(ticket, now);
            }
        }
    }

    async fn poll_issues(&self, settings: &Settings, now: i64) {
        let next_retry: i64 = self.store.get_meta("poll_next_retry").parse().unwrap_or(0);
        if now < next_retry {
            return;
        }
        match self.forge.list_labelled_issues(&settings.label).await {
            Ok(issues) => {
                self.clear_global_error();
                for issue in issues {
                    self.accept_issue(settings, issue, now);
                }
            }
            Err(e) => self.note_global_error(&e, now),
        }
    }

    fn accept_issue(&self, settings: &Settings, issue: Issue, now: i64) {
        let Some(ev) = issue.label_event.as_ref() else {
            return;
        };
        if !is_allowed(settings, &ev.actor) {
            return;
        }
        let trigger = format!("label:{}", ev.id);
        let _ = self.store.upsert_issue(&issue, now);
        match self.store.create_run(
            issue.number,
            &trigger,
            "queued",
            now,
            &settings.planner_model,
            &settings.implementer_model,
        ) {
            Ok(Some(run_id)) => {
                if let Ok(Some(t)) = self.store.ticket(issue.number) {
                    if t.dismissed {
                        let _ = self.store.set_dismissed(issue.number, false, now);
                    }
                }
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

    async fn poll_answers(&self, settings: &Settings, now: i64) {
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
            match self.forge.comments(t.number).await {
                Ok(comments) => {
                    let no_pr_marker = format!("<!-- tf:run:{}:no_pr -->", latest.id);
                    let no_pr_floor = comments
                        .iter()
                        .filter(|c| c.is_bot && c.body.contains(&no_pr_marker))
                        .map(|c| c.id)
                        .max()
                        .unwrap_or(0);
                    let chosen = comments.into_iter().find(|c| {
                        if c.is_bot || c.body.contains("<!-- tf:") {
                            return false;
                        }
                        if !is_allowed(settings, &c.author) {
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
                        if let Ok(Some(run_id)) = self.store.create_run(
                            t.number,
                            &trigger,
                            "queued",
                            now,
                            &settings.planner_model,
                            &settings.implementer_model,
                        ) {
                            let _ = self.store.add_timeline(
                                t.number,
                                run_id,
                                now,
                                &format!("Answer from @{} received.", c.author),
                            );
                            let _ = self.store.touch_ticket(t.number, now);
                        }
                    }
                    self.clear_ticket_error(t.number, now);
                }
                Err(e) => self.note_ticket_error(t.number, &e, now),
            }
        }
    }

    async fn start_queued(&self, settings: &Settings, now: i64) {
        let active = match self.store.active_runs() {
            Ok(r) => r,
            Err(_) => return,
        };
        let mut running = active
            .iter()
            .filter(|r| r.state == "running" || r.state == "publishing")
            .count();
        let max = settings.max_concurrent.max(1);
        let queued: Vec<RunRow> = active.into_iter().filter(|r| r.state == "queued").collect();
        for mut run in queued {
            if running >= max {
                break;
            }
            let Ok(Some(t)) = self.store.ticket(run.ticket) else {
                continue;
            };
            if t.error_count > 0 && now < t.next_retry_at {
                continue;
            }
            let since = run.created_at;
            let comments = match self.forge.comments(run.ticket).await {
                Ok(c) => c,
                Err(e) => {
                    self.handle_state_error(run, &e, now, since).await;
                    continue;
                }
            };
            let token = match self.gate.issue(run.id, settings.spend_limit_usd).await {
                Ok(t) => t,
                Err(e) => {
                    self.handle_state_error(run, &e, now, since).await;
                    continue;
                }
            };
            run.gate_token = token.clone();
            let _ = self.store.save_run(&run);
            let task = Task {
                run: run.id,
                number: run.ticket,
                title: t.title.clone(),
                body: t.body.clone(),
                comments: comments
                    .into_iter()
                    .map(|c| TaskComment {
                        author: c.author,
                        text: c.body,
                    })
                    .collect(),
                planner_model: run.planner_model.clone(),
                implementer_model: run.implementer_model.clone(),
                gate_url: self.gate_url.clone(),
                proxy_url: self.proxy_url.clone(),
                scripted: self.scripted,
            };
            if let Err(e) = self.workspace.write_task(run.id, &task).await {
                self.handle_state_error(run, &e, now, since).await;
                continue;
            }
            run.state = "running".into();
            run.started_at = Some(now);
            run.job_started_at = now;
            run.updated_at = now;
            run.branch = format!("teeny-tiny/{}-{}", run.ticket, run.id);
            let _ = self.store.save_run(&run);
            let _ = self.store.add_stage(run.id, "planning", now);
            let _ = self.store.add_timeline(run.ticket, run.id, now, &format!("Run {} started.", run.id));
            let _ = self.store.touch_ticket(run.ticket, now);
            if let Err(e) = self.cluster.start_job(run.id, &token).await {
                self.note_ticket_error(run.ticket, &e, now);
            } else {
                self.clear_ticket_error(run.ticket, now);
            }
            running += 1;
        }
    }

    fn process_log_line(&self, run: &RunRow, line: &str, now: i64) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return;
        }
        let parsed: Option<serde_json::Value> = serde_json::from_str(trimmed).ok();
        if let Some(v) = parsed {
            match v.get("type").and_then(|t| t.as_str()) {
                Some("stage") => {
                    let stage = v.get("stage").and_then(|s| s.as_str()).unwrap_or("");
                    if matches!(stage, "planning" | "working" | "checking") {
                        let _ = self.store.add_stage(run.id, stage, now);
                    }
                    return;
                }
                Some("out") => {
                    let raw_kind = v.get("kind").and_then(|k| k.as_str()).unwrap_or("raw");
                    let kind = if matches!(raw_kind, "read" | "plan" | "edit" | "run" | "say" | "raw") {
                        raw_kind
                    } else {
                        "raw"
                    };
                    let text = v.get("text").and_then(|t| t.as_str()).unwrap_or("");
                    if let Ok(out) = self.store.add_output(run.ticket, run.id, now, kind, text) {
                        let _ = self.output_tx.send(OutputEvent {
                            ticket: run.ticket,
                            line: out,
                        });
                    }
                    return;
                }
                _ => {}
            }
        }
        if let Ok(out) = self.store.add_output(run.ticket, run.id, now, "raw", trimmed) {
            let _ = self.output_tx.send(OutputEvent {
                ticket: run.ticket,
                line: out,
            });
        }
    }

    async fn refresh_cost(&self, run: &mut RunRow, now: i64) {
        if let Ok(s) = self.gate.spent(run.id).await {
            let changed = run
                .cost_usd
                .map(|c| (c - s).abs() > 0.00001)
                .unwrap_or(true);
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
        if let Ok(s) = self.gate.spent(run.id).await {
            run.cost_usd = Some(s);
        }
        let _ = self.store.save_run(run);
        let _ = self.cluster.delete_job(run.id).await;
        let _ = self.gate.revoke(run.id).await;
        let _ = self.workspace.remove(run.id).await;
        let _ = self.store.clear_ticket_error(run.ticket, now);
    }

    async fn ensure_comment(
        &self,
        ticket: u64,
        run: u64,
        kind: &str,
        body: &str,
    ) -> Result<Comment, String> {
        let marker = format!("<!-- tf:run:{run}:{kind} -->");
        if let Some(c) = self.forge.find_comment(ticket, &marker).await? {
            if c.is_bot {
                return Ok(c);
            }
        }
        let full = cap_chars(&format!("{marker}\n{body}"), PR_BODY_MAX);
        self.forge.post_comment(ticket, &full).await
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

    async fn retry_pending_failure_comments(&self) {
        for id in self.pending_failure_comments() {
            let Ok(Some(run)) = self.store.run(id) else {
                self.remove_pending_failure_comment(id);
                continue;
            };
            if run.state != "failed" {
                self.remove_pending_failure_comment(id);
                continue;
            }
            let body = if run.failure.trim().is_empty() {
                "The run failed.".to_string()
            } else {
                run.failure.clone()
            };
            match self.ensure_comment(run.ticket, run.id, "failed", &body).await {
                Ok(_) => self.remove_pending_failure_comment(id),
                Err(_) => {}
            }
        }
    }

    async fn handle_state_error(&self, run: RunRow, err: &str, now: i64, since: i64) {
        if is_permanent_port_error(err) || now.saturating_sub(since) >= PORT_ERROR_DEADLINE_SECS {
            self.fail_run(run, err, now).await;
        } else {
            self.note_ticket_error(run.ticket, err, now);
        }
    }

    async fn advance_running(&self, now: i64) {
        let runs = match self.store.runs_in_state("running") {
            Ok(r) => r,
            Err(_) => return,
        };
        for run in runs {
            if let Ok(Some(t)) = self.store.ticket(run.ticket) {
                if now < t.next_retry_at {
                    continue;
                }
            }
            if let Some(started) = run.started_at {
                if now - started >= self.time_limit_secs {
                    self.fail_run(run, "The run took too long and was stopped.", now).await;
                    continue;
                }
            }
            let since = self.store.max_log_index(run.id).unwrap_or(0);
            match self.cluster.logs(run.id, since).await {
                Ok(lines) => {
                    let mut idx = since;
                    for line in lines {
                        idx += 1;
                        if self.store.add_log_line(run.id, idx, &line).unwrap_or(false) {
                            self.process_log_line(&run, &line, now);
                        }
                    }
                }
                Err(e) => {
                    self.note_ticket_error(run.ticket, &e, now);
                    continue;
                }
            }
            let status = match self.cluster.job_status(run.id).await {
                Ok(s) => s,
                Err(e) => {
                    self.note_ticket_error(run.ticket, &e, now);
                    continue;
                }
            };
            match status {
                JobStatus::Pending | JobStatus::Running => {
                    let mut run = run;
                    self.refresh_cost(&mut run, now).await;
                    self.clear_ticket_error(run.ticket, now);
                    if let Some(started) = run.started_at {
                        if now - started >= self.time_limit_secs {
                            self.fail_run(run, "The run took too long and was stopped.", now).await;
                        }
                    }
                }
                JobStatus::Missing => {
                    if let Err(e) = self.cluster.start_job(run.id, &run.gate_token).await {
                        self.note_ticket_error(run.ticket, &e, now);
                    }
                }
                JobStatus::Failed(reason) => {
                    let plain = plain_reason(&reason);
                    self.fail_run(run, &plain, now).await;
                }
                JobStatus::Succeeded => self.finish_run(run, now).await,
            }
        }
    }

    async fn fail_run(&self, mut run: RunRow, reason: &str, now: i64) {
        let plain = plain_reason(reason);
        run.failure = plain.clone();
        self.save_ending(&mut run, "failed", now).await;
        let _ = self.store.add_timeline(
            run.ticket,
            run.id,
            now,
            &format!("Run failed: {plain}"),
        );
        let _ = self.store.touch_ticket(run.ticket, now);
        match self.ensure_comment(run.ticket, run.id, "failed", &plain).await {
            Ok(_) => self.remove_pending_failure_comment(run.id),
            Err(_) => self.add_pending_failure_comment(run.id),
        }
    }

    async fn finish_run(&self, mut run: RunRow, now: i64) {
        let result = match self.workspace.read_result(run.id).await {
            Ok(r) => r,
            Err(e) => {
                self.note_ticket_error(run.ticket, &e, now);
                return;
            }
        };
        let Some(res) = result else {
            self.fail_run(run, "The agent finished without a usable result.", now).await;
            return;
        };
        self.store.apply_result(&mut run, &res);
        run.updated_at = now;
        let _ = self.store.save_run(&run);
        match res.outcome.as_str() {
            "pr" => {
                run.state = "publishing".into();
                run.updated_at = now;
                let _ = self.store.save_run(&run);
                let _ = self.store.add_timeline(run.ticket, run.id, now, "Agent finished with a pull request.");
                self.advance_publishing_run(run, now).await;
            }
            "question" => {
                let question = if res.question.trim().is_empty() {
                    if res.summary.trim().is_empty() {
                        "Could you clarify what you want here?".to_string()
                    } else {
                        res.summary.trim().to_string()
                    }
                } else {
                    res.question.trim().to_string()
                };
                let mut body = question.clone();
                if !res.recommendation.trim().is_empty() {
                    body.push_str("\n\nRecommendation: ");
                    body.push_str(res.recommendation.trim());
                }
                let comment = match self.ensure_comment(run.ticket, run.id, "question", &body).await {
                    Ok(c) => c,
                    Err(e) => {
                        self.note_ticket_error(run.ticket, &e, now);
                        return;
                    }
                };
                run.question = question;
                run.question_comment_id = comment.id;
                run.question_at = if comment.created_at > 0 { comment.created_at } else { now };
                self.save_ending(&mut run, "question", now).await;
                let _ = self.store.add_timeline(run.ticket, run.id, now, "Question asked on the ticket.");
                let _ = self.store.touch_ticket(run.ticket, now);
            }
            "no_pr" => {
                let reason = if !res.reason.trim().is_empty() {
                    one_line(&res.reason)
                } else if !res.summary.trim().is_empty() {
                    one_line(&res.summary)
                } else {
                    "No pull request was opened.".to_string()
                };
                let reason = if reason.ends_with('.') || reason.ends_with('!') || reason.ends_with('?') {
                    reason
                } else {
                    format!("{reason}.")
                };
                if let Err(e) = self.ensure_comment(run.ticket, run.id, "no_pr", &reason).await {
                    self.note_ticket_error(run.ticket, &e, now);
                    return;
                }
                run.result_reason = reason.clone();
                self.save_ending(&mut run, "no_pr", now).await;
                let _ = self.store.add_timeline(run.ticket, run.id, now, &format!("No pull request: {reason}"));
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

    async fn advance_publishing(&self, now: i64) {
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
            self.advance_publishing_run(run, now).await;
        }
    }

    async fn advance_publishing_run(&self, mut run: RunRow, now: i64) {
        if run.branch.is_empty() {
            run.branch = format!("teeny-tiny/{}-{}", run.ticket, run.id);
        }
        let since = if run.updated_at > 0 { run.updated_at } else { run.created_at };
        match self.forge.find_pr(&run.branch).await {
            Err(e) => {
                self.handle_state_error(run, &e, now, since).await;
                return;
            }
            Ok(Some(pr)) => {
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
                        let reason = "The pull request was closed without merging.";
                        self.fail_run(run, reason, now).await;
                        return;
                    }
                }
                let _ = self.store.touch_ticket(run.ticket, now);
                return;
            }
            Ok(None) => {}
        }
        let repo_dir = self.data_dir.join("runs").join(run.id.to_string()).join("repo");
        let git_dir = self.data_dir.join("git").join(run.id.to_string());
        if run.base_sha.is_empty() {
            match self.forge.checkout(&repo_dir, &git_dir).await {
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
        match self
            .forge
            .publish(&repo_dir, &git_dir, &run.branch, &run.base_sha, &title)
            .await
        {
            Err(e) => {
                self.handle_state_error(run, &e, now, since).await;
                return;
            }
            Ok(PublishOutcome::NoChanges) => {
                let reason = "The agent made no changes to the repository.";
                if let Err(e) = self.ensure_comment(run.ticket, run.id, "no_pr", reason).await {
                    self.note_ticket_error(run.ticket, &e, now);
                    return;
                }
                run.result_reason = reason.into();
                self.save_ending(&mut run, "no_pr", now).await;
                let _ = self.store.add_timeline(run.ticket, run.id, now, &format!("No pull request: {reason}"));
                let _ = self.store.touch_ticket(run.ticket, now);
            }
            Ok(PublishOutcome::Pushed) => {
                let body = if run.summary.trim().is_empty() {
                    format!("Closes #{}", run.ticket)
                } else {
                    format!("Closes #{}\n\n{}", run.ticket, run.summary.trim())
                };
                let body = cap_chars(&body, PR_BODY_MAX);
                match self.forge.open_pr(&run.branch, &title, &body).await {
                    Err(e) => {
                        self.handle_state_error(run, &e, now, since).await;
                        return;
                    }
                    Ok(pr) => {
                        run.pr_number = pr.number;
                        run.pr_url = pr.url.clone();
                        self.save_ending(&mut run, "pr_open", now).await;
                        let _ = self.store.add_timeline(
                            run.ticket,
                            run.id,
                            now,
                            &format!("Pull request #{} opened.", pr.number),
                        );
                        let _ = self.store.touch_ticket(run.ticket, now);
                    }
                }
            }
        }
    }

    async fn poll_prs(&self, now: i64) {
        let runs = match self.store.runs_in_state("pr_open") {
            Ok(r) => r,
            Err(_) => return,
        };
        for mut run in runs {
            if let Ok(Some(t)) = self.store.ticket(run.ticket) {
                if now < t.next_retry_at {
                    continue;
                }
            }
            if run.pr_number == 0 {
                continue;
            }
            match self.forge.pr_state(run.pr_number).await {
                Err(e) => self.note_ticket_error(run.ticket, &e, now),
                Ok(PrState::Open) => self.clear_ticket_error(run.ticket, now),
                Ok(PrState::Merged) => {
                    self.save_ending(&mut run, "merged", now).await;
                    let _ = self.store.add_timeline(
                        run.ticket,
                        run.id,
                        now,
                        &format!("Pull request #{} merged.", run.pr_number),
                    );
                    let _ = self.store.touch_ticket(run.ticket, now);
                }
                Ok(PrState::Closed) => {
                    let reason = "The pull request was closed without merging.";
                    if let Err(e) = self.ensure_comment(run.ticket, run.id, "failed", reason).await {
                        self.note_ticket_error(run.ticket, &e, now);
                        continue;
                    }
                    run.failure = reason.into();
                    self.save_ending(&mut run, "failed", now).await;
                    let _ = self.store.add_timeline(run.ticket, run.id, now, reason);
                    let _ = self.store.touch_ticket(run.ticket, now);
                }
            }
        }
    }

    async fn maybe_ci(&self, now: i64) {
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
            match self.forge.run_ci(&latest.branch).await {
                Ok(()) => {
                    let _ = self.store.set_ci(t.number, true, true, now);
                    let _ = self.store.add_timeline(t.number, latest.id, now, "CI requested.");
                    self.clear_ticket_error(t.number, now);
                }
                Err(e) => self.note_ticket_error(t.number, &e, now),
            }
        }
    }

    pub async fn stop(&self, ticket: u64) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let Some(mut run) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no run to stop."));
        };
        if !matches!(run.state.as_str(), "queued" | "running" | "publishing") {
            return Err(EngineError::plain("This ticket is not running."));
        }
        if let Ok(s) = self.gate.spent(run.id).await {
            run.cost_usd = Some(s);
        }
        run.state = "stopped".into();
        run.ended_at = now;
        run.updated_at = now;
        let _ = self.store.save_run(&run);
        let _ = self.cluster.delete_job(run.id).await;
        let _ = self.gate.revoke(run.id).await;
        let _ = self.workspace.remove(run.id).await;
        let _ = self.store.clear_ticket_error(ticket, now);
        let _ = self.store.add_timeline(ticket, run.id, now, "Run stopped by a person.");
        let _ = self.store.touch_ticket(ticket, now);
        self.emit_diff(before);
        Ok(())
    }

    pub async fn retry(&self, ticket: u64) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let Some(latest) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no run to retry."));
        };
        if matches!(latest.state.as_str(), "queued" | "running" | "publishing") {
            return Err(EngineError::plain("This ticket is still running."));
        }
        if !matches!(latest.state.as_str(), "failed" | "stopped" | "no_pr") {
            return Err(EngineError::plain("This ticket cannot be retried."));
        }
        let settings = self.store.get_settings();
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let trigger = format!("retry:{ticket}:{now}:{stamp}");
        match self.store.create_run(
            ticket,
            &trigger,
            "queued",
            now,
            &settings.planner_model,
            &settings.implementer_model,
        ) {
            Ok(Some(run_id)) => {
                let _ = self.store.set_dismissed(ticket, false, now);
                let _ = self.store.add_timeline(ticket, run_id, now, "Retry requested.");
                let _ = self.store.touch_ticket(ticket, now);
                self.emit_diff(before);
                Ok(())
            }
            Ok(None) => Err(EngineError::plain("This retry was already saved.")),
            Err(e) => Err(EngineError::plain(format!("Could not save the retry: {e}"))),
        }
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
        let run_id = self.store.latest_run(ticket).ok().flatten().map(|r| r.id).unwrap_or(0);
        let _ = self.store.set_dismissed(ticket, true, now);
        let _ = self.store.add_timeline(ticket, run_id, now, "Dismissed.");
        self.emit_diff(before);
        Ok(())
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
        let _ = self.store.set_ci(ticket, true, false, now);
        let _ = self.store.add_timeline(ticket, latest.id, now, "CI requested by a person.");
        self.emit_diff(before);
        Ok(())
    }

    pub async fn pause(&self) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let _ = self.store.set_paused(true);
        Ok(())
    }

    pub async fn resume(&self) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let _ = self.store.set_paused(false);
        Ok(())
    }

    pub async fn update_settings(&self, input: SettingsInput) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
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
        };
        self.store
            .save_settings(&next)
            .map_err(|e| EngineError::plain(format!("Could not save the settings: {e}")))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fakes::{FakeCluster, FakeForge, FakeGate, FakeWorkspace};
    use crate::ports::{AgentResult, Issue, JobStatus, LabelEvent, PrState};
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
        assert_eq!(engine2.ticket(41).unwrap().ci, "allowed");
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
        assert_eq!(t.next.text, "Which time zone should the report use?");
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
        assert_eq!(t.next.text, "The job ran out of memory.");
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
        assert_eq!(t.next.action, "retry");
        assert_eq!(t.next.text, "Nothing to change.");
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
}
