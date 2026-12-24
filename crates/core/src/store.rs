use crate::ports::{AgentResult, WorkflowStep};
use crate::view::{OutputLine, Settings, TimelineEntry};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
pub struct TicketRow {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub url: String,
    pub author: String,
    pub started_by: String,
    pub created_at: i64,
    pub dismissed: bool,
    pub ci_requested: bool,
    pub ci_allowed: bool,
    pub error_count: i64,
    pub next_retry_at: i64,
    pub last_error: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default)]
pub struct RunRow {
    pub id: u64,
    pub ticket: u64,
    pub trigger: String,
    pub state: String,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub ended_at: i64,
    pub updated_at: i64,
    pub branch: String,
    pub base_sha: String,
    pub pr_number: u64,
    pub pr_url: String,
    pub gate_token: String,
    pub question: String,
    pub question_comment_id: u64,
    pub question_at: i64,
    pub cost_usd: Option<f64>,
    pub planner_model: String,
    pub implementer_model: String,
    pub unfinished: bool,
    pub summary: String,
    pub recommendation: String,
    pub evidence: String,
    pub failure: String,
    pub plan: String,
    pub tested: Vec<String>,
    pub untested: Vec<String>,
    pub decisions: Vec<String>,
    pub result_title: String,
    pub result_reason: String,
    pub job_started_at: i64,
    pub head_sha: String,
    pub prev_head_sha: String,
    pub mergeable: Option<bool>,
    pub merge_state: String,
    pub merge_note: String,
    pub merged_by: String,
    pub ci_state: String,
    pub ci_url: String,
    pub ci_note: String,
    pub ci_has_workflows: bool,
    pub check_command: String,
    pub check_passed: bool,
    pub update_agent: bool,
    pub head_by: String,
    pub merged_default_sha: String,
    pub followup: bool,
    pub ci_attempt: i64,
    pub ci_started_at: i64,
    pub ci_waiting: bool,
    pub ci_working: bool,
    pub additions: Option<i64>,
    pub deletions: Option<i64>,
    pub steps: Vec<WorkflowStep>,
}

#[derive(Debug, Clone)]
pub struct StoredMessage {
    pub at: i64,
    pub who: String,
    pub name: String,
    pub text: String,
    pub run: u64,
    pub status: String,
}

#[derive(Debug, Clone)]
pub struct SavedMessage {
    pub created: bool,
    pub wrong_ticket: bool,
    pub pending_comment: bool,
}

pub const CHECK_JOB_BASE: u64 = 1_000_000_000;
pub const QUEUE_JOB_BASE: u64 = 2_000_000_000;

#[derive(Debug, Clone, Default)]
pub struct MergeQueueRow {
    pub id: u64,
    pub ticket: u64,
    pub approved_sha: String,
    pub current_sha: String,
    pub queued_at: i64,
    pub step: String,
    pub attempts: i64,
    pub ci_started_at: i64,
    pub check_job_started: bool,
    pub merge_sent: bool,
    pub login: String,
}

impl MergeQueueRow {
    pub fn job_id(&self) -> u64 {
        QUEUE_JOB_BASE + self.id
    }
}

#[derive(Debug, Clone, Default)]
pub struct AutoCheckRow {
    pub id: u64,
    pub ticket: u64,
    pub branch: String,
    pub base_sha: String,
    pub old_sha: String,
    pub new_sha: String,
    pub state: String,
    pub attempts: i64,
    pub last_error: String,
    pub created_at: i64,
    pub updated_at: i64,
}

impl AutoCheckRow {
    pub fn job_id(&self) -> u64 {
        CHECK_JOB_BASE + self.id
    }
}

#[derive(Debug, Clone)]
pub struct SavedAnswer {
    pub run: u64,
    pub created: bool,
    pub pending_comment: bool,
    pub wrong_ticket: bool,
}

#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
}

fn json_vec(v: &[String]) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "[]".into())
}

fn parse_vec(s: &str) -> Vec<String> {
    serde_json::from_str(s).unwrap_or_default()
}

fn harness_line(s: &str) -> Option<(String, bool)> {
    let t = s.trim();
    let low = t.to_ascii_lowercase();
    let rest = if low.starts_with("ran ") {
        t[4..].trim()
    } else if low.starts_with("run ") {
        t[4..].trim()
    } else {
        return None;
    };
    let rest = rest.strip_prefix('`')?;
    let end = rest.find('`')?;
    let cmd = rest[..end].trim().to_string();
    let tail = rest[end + 1..].trim().to_ascii_lowercase();
    if !tail.starts_with(':') {
        return None;
    }
    if tail.contains("pass") {
        Some((cmd, true))
    } else if tail.contains("fail") {
        Some((cmd, false))
    } else {
        None
    }
}

fn canonical_key(s: &str) -> String {
    let mut clean = s.to_ascii_lowercase().replace('`', "");
    while let (Some(a), Some(b)) = (clean.find('('), clean.find(')')) {
        if b > a {
            clean.replace_range(a..=b, " ");
        } else {
            break;
        }
    }
    let words: Vec<String> = clean
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_' && c != '.')
        .filter(|w| !w.is_empty())
        .filter(|w| {
            !matches!(
                *w,
                "ran" | "run" | "passed" | "passes" | "pass" | "failed" | "fails" | "failing"
                    | "all" | "tests" | "test" | "suite" | "ok" | "success" | "the" | "and"
                    | "with" | "that" | "for" | "it"
            )
        })
        .map(String::from)
        .collect();
    words.join(" ")
}

fn plain_sentence(s: &str) -> String {
    let clean = s
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('`', "");
    let clean = clean.trim();
    if clean.is_empty() {
        return String::new();
    }
    let mut out = clean.trim_end_matches(|c| c == '.' || c == '!' || c == '?').to_string();
    let mut chars = out.chars();
    if let Some(first) = chars.next() {
        if first.is_ascii_lowercase() {
            out = format!("{}{}", first.to_ascii_uppercase(), chars.as_str());
        }
    }
    if out.chars().count() > 160 {
        let mut cut = 0usize;
        for (i, ch) in out.char_indices() {
            if i > 160 {
                break;
            }
            if ch.is_whitespace() {
                cut = i;
            }
        }
        if cut > 0 {
            out.truncate(cut);
        } else {
            out = out.chars().take(160).collect();
        }
        out = out.trim_end().to_string();
        out.push('…');
        return out;
    }
    if !out.ends_with('.') && !out.ends_with('!') && !out.ends_with('?') {
        out.push('.');
    }
    out
}

pub fn normalize_checks(
    tested: &[String],
    untested: &[String],
    check: Option<(String, bool)>,
) -> (String, bool, Vec<String>, Vec<String>) {
    let mut have_check = false;
    let mut check_cmd = String::new();
    let mut check_passed = false;
    if let Some((cmd, passed)) = check {
        let cmd = cmd.trim().replace('`', "");
        if !cmd.is_empty() {
            have_check = true;
            check_cmd = cmd;
            check_passed = passed;
        }
    }
    if !have_check {
        for item in tested {
            if let Some((cmd, passed)) = harness_line(item) {
                have_check = true;
                check_cmd = cmd;
                check_passed = passed;
                break;
            }
        }
    }
    let check_key = if have_check { canonical_key(&check_cmd) } else { String::new() };
    let mut seen = HashSet::new();
    let mut out_tested = Vec::new();
    for item in tested {
        if harness_line(item).is_some() {
            continue;
        }
        let key = canonical_key(item);
        if key.is_empty() || seen.contains(&key) {
            continue;
        }
        if have_check && !check_key.is_empty() && key == check_key {
            continue;
        }
        seen.insert(key);
        let s = plain_sentence(item);
        if !s.is_empty() {
            out_tested.push(s);
        }
    }
    let mut seen_untested = HashSet::new();
    let mut out_untested = Vec::new();
    for item in untested {
        let key = canonical_key(item);
        if key.is_empty() || seen_untested.contains(&key) {
            continue;
        }
        seen_untested.insert(key);
        let s = plain_sentence(item);
        if !s.is_empty() {
            out_untested.push(s);
        }
    }
    (check_cmd, check_passed, out_tested, out_untested)
}

fn run_number(c: &Connection, ticket: u64, run: u64) -> rusqlite::Result<u64> {
    c.query_row(
        "SELECT COUNT(*) FROM runs WHERE ticket=?1 AND id<=?2",
        params![ticket, run],
        |r| r.get::<_, i64>(0),
    )
    .map(|n| n as u64)
}

impl Store {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path)?;
        let _ = conn.pragma_update(None, "journal_mode", "WAL");
        let _ = conn.pragma_update(None, "synchronous", "NORMAL");
        Self::init(conn)
    }

    pub fn open_memory() -> rusqlite::Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> rusqlite::Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS tickets (
               number INTEGER PRIMARY KEY, title TEXT NOT NULL DEFAULT '', body TEXT NOT NULL DEFAULT '',
               url TEXT NOT NULL DEFAULT '', author TEXT NOT NULL DEFAULT '', created_at INTEGER NOT NULL DEFAULT 0,
               dismissed INTEGER NOT NULL DEFAULT 0, ci_requested INTEGER NOT NULL DEFAULT 0,
               ci_allowed INTEGER NOT NULL DEFAULT 0, error_count INTEGER NOT NULL DEFAULT 0,
               next_retry_at INTEGER NOT NULL DEFAULT 0, last_error TEXT NOT NULL DEFAULT '',
               updated_at INTEGER NOT NULL DEFAULT 0, started_by TEXT NOT NULL DEFAULT '');
             CREATE TABLE IF NOT EXISTS runs (
               id INTEGER PRIMARY KEY AUTOINCREMENT, ticket INTEGER NOT NULL, trigger TEXT NOT NULL UNIQUE,
               state TEXT NOT NULL, created_at INTEGER NOT NULL, started_at INTEGER, ended_at INTEGER NOT NULL DEFAULT 0,
               updated_at INTEGER NOT NULL, branch TEXT NOT NULL DEFAULT '', base_sha TEXT NOT NULL DEFAULT '',
               pr_number INTEGER NOT NULL DEFAULT 0, pr_url TEXT NOT NULL DEFAULT '',
               gate_token TEXT NOT NULL DEFAULT '', question TEXT NOT NULL DEFAULT '',
               question_comment_id INTEGER NOT NULL DEFAULT 0, question_at INTEGER NOT NULL DEFAULT 0,
               cost_usd REAL, planner_model TEXT NOT NULL DEFAULT '', implementer_model TEXT NOT NULL DEFAULT '',
               unfinished INTEGER NOT NULL DEFAULT 0, summary TEXT NOT NULL DEFAULT '',
               recommendation TEXT NOT NULL DEFAULT '', evidence TEXT NOT NULL DEFAULT '',
               failure TEXT NOT NULL DEFAULT '', plan TEXT NOT NULL DEFAULT '',
               tested TEXT NOT NULL DEFAULT '[]', untested TEXT NOT NULL DEFAULT '[]',
               decisions TEXT NOT NULL DEFAULT '[]', result_title TEXT NOT NULL DEFAULT '',
               result_reason TEXT NOT NULL DEFAULT '', job_started_at INTEGER NOT NULL DEFAULT 0,
               head_sha TEXT NOT NULL DEFAULT '', prev_head_sha TEXT NOT NULL DEFAULT '', mergeable INTEGER, merge_state TEXT NOT NULL DEFAULT '', merge_note TEXT NOT NULL DEFAULT '',
               merged_by TEXT NOT NULL DEFAULT '', ci_state TEXT NOT NULL DEFAULT '',
               ci_url TEXT NOT NULL DEFAULT '', ci_note TEXT NOT NULL DEFAULT '',
               ci_has_workflows INTEGER NOT NULL DEFAULT 0, check_command TEXT NOT NULL DEFAULT '',
               check_passed INTEGER NOT NULL DEFAULT 0,
               update_agent INTEGER NOT NULL DEFAULT 0, head_by TEXT NOT NULL DEFAULT '',
               merged_default_sha TEXT NOT NULL DEFAULT '', followup INTEGER NOT NULL DEFAULT 0,
               ci_attempt INTEGER NOT NULL DEFAULT 0, ci_started_at INTEGER NOT NULL DEFAULT 0,
               ci_waiting INTEGER NOT NULL DEFAULT 0, ci_working INTEGER NOT NULL DEFAULT 0,
               additions INTEGER, deletions INTEGER, steps TEXT NOT NULL DEFAULT '[]');
             CREATE TABLE IF NOT EXISTS stages (
               run INTEGER NOT NULL, stage TEXT NOT NULL, started_at INTEGER NOT NULL,
               PRIMARY KEY (run, stage));
             CREATE TABLE IF NOT EXISTS timeline (
               id INTEGER PRIMARY KEY AUTOINCREMENT, ticket INTEGER NOT NULL, run INTEGER NOT NULL,
               at INTEGER NOT NULL, text TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS outputs (
               id INTEGER PRIMARY KEY AUTOINCREMENT, ticket INTEGER NOT NULL, run INTEGER NOT NULL,
               seq INTEGER NOT NULL, at INTEGER NOT NULL, kind TEXT NOT NULL, text TEXT NOT NULL,
               UNIQUE (ticket, seq));
             CREATE TABLE IF NOT EXISTS logs (
               run INTEGER NOT NULL, idx INTEGER NOT NULL, line TEXT NOT NULL,
               PRIMARY KEY (run, idx));
             CREATE TABLE IF NOT EXISTS dismiss_undo (
               ticket INTEGER PRIMARY KEY, at INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS answers (
               id TEXT PRIMARY KEY, ticket INTEGER NOT NULL, at INTEGER NOT NULL,
               name TEXT NOT NULL DEFAULT '', text TEXT NOT NULL DEFAULT '',
               run INTEGER NOT NULL DEFAULT 0, source TEXT NOT NULL DEFAULT 'app',
               comment_pending INTEGER NOT NULL DEFAULT 0,
               comment_id INTEGER NOT NULL DEFAULT 0, comment_marker TEXT NOT NULL DEFAULT '');
             CREATE TABLE IF NOT EXISTS messages (
               id INTEGER PRIMARY KEY AUTOINCREMENT, ticket INTEGER NOT NULL, run INTEGER NOT NULL,
               at INTEGER NOT NULL, who TEXT NOT NULL, name TEXT NOT NULL DEFAULT '', text TEXT NOT NULL,
               status TEXT NOT NULL DEFAULT 'sent', client_id TEXT NOT NULL DEFAULT '',
               comment_pending INTEGER NOT NULL DEFAULT 0,
               comment_id INTEGER NOT NULL DEFAULT 0, comment_marker TEXT NOT NULL DEFAULT '');
             CREATE TABLE IF NOT EXISTS merge_queue (
               id INTEGER PRIMARY KEY AUTOINCREMENT, ticket INTEGER NOT NULL UNIQUE,
               approved_sha TEXT NOT NULL DEFAULT '', current_sha TEXT NOT NULL DEFAULT '',
               queued_at INTEGER NOT NULL, step TEXT NOT NULL DEFAULT 'updating',
               attempts INTEGER NOT NULL DEFAULT 0, ci_started_at INTEGER NOT NULL DEFAULT 0,
               check_job_started INTEGER NOT NULL DEFAULT 0, merge_sent INTEGER NOT NULL DEFAULT 0,
               login TEXT NOT NULL DEFAULT '');
             CREATE TABLE IF NOT EXISTS auto_checks (
               id INTEGER PRIMARY KEY AUTOINCREMENT, ticket INTEGER NOT NULL UNIQUE,
               branch TEXT NOT NULL DEFAULT '', base_sha TEXT NOT NULL DEFAULT '',
               old_sha TEXT NOT NULL DEFAULT '', new_sha TEXT NOT NULL DEFAULT '',
               state TEXT NOT NULL, attempts INTEGER NOT NULL DEFAULT 0,
               last_error TEXT NOT NULL DEFAULT '', created_at INTEGER NOT NULL,
               updated_at INTEGER NOT NULL);",
        )?;
        for col in [
            "head_sha TEXT NOT NULL DEFAULT ''",
            "prev_head_sha TEXT NOT NULL DEFAULT ''",
            "mergeable INTEGER",
            "merge_state TEXT NOT NULL DEFAULT ''",
            "merge_note TEXT NOT NULL DEFAULT ''",
            "merged_by TEXT NOT NULL DEFAULT ''",
            "ci_state TEXT NOT NULL DEFAULT ''",
            "ci_url TEXT NOT NULL DEFAULT ''",
            "ci_note TEXT NOT NULL DEFAULT ''",
            "ci_has_workflows INTEGER NOT NULL DEFAULT 0",
            "check_command TEXT NOT NULL DEFAULT ''",
            "check_passed INTEGER NOT NULL DEFAULT 0",
            "update_agent INTEGER NOT NULL DEFAULT 0",
            "head_by TEXT NOT NULL DEFAULT ''",
            "merged_default_sha TEXT NOT NULL DEFAULT ''",
            "followup INTEGER NOT NULL DEFAULT 0",
            "ci_attempt INTEGER NOT NULL DEFAULT 0",
            "ci_started_at INTEGER NOT NULL DEFAULT 0",
            "ci_waiting INTEGER NOT NULL DEFAULT 0",
            "ci_working INTEGER NOT NULL DEFAULT 0",
            "additions INTEGER",
            "deletions INTEGER",
            "steps TEXT NOT NULL DEFAULT '[]'",
        ] {
            let _ = conn.execute(&format!("ALTER TABLE runs ADD COLUMN {col}"), []);
        }
        let _ = conn.execute(
            "ALTER TABLE tickets ADD COLUMN started_by TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = conn.execute(
            "UPDATE tickets SET started_by = COALESCE((
               SELECT substr(text, 13, length(text) - 22)
               FROM timeline
               WHERE timeline.ticket = tickets.number
                 AND text LIKE 'Label from @% accepted.'
               ORDER BY id DESC LIMIT 1
             ), '')
             WHERE started_by = ''
               AND EXISTS (
                 SELECT 1 FROM timeline
                 WHERE timeline.ticket = tickets.number
                   AND text LIKE 'Label from @% accepted.'
               )",
            [],
        );
        for col in [
            "status TEXT NOT NULL DEFAULT 'sent'",
            "client_id TEXT NOT NULL DEFAULT ''",
            "comment_pending INTEGER NOT NULL DEFAULT 0",
            "comment_id INTEGER NOT NULL DEFAULT 0",
            "comment_marker TEXT NOT NULL DEFAULT ''",
        ] {
            let _ = conn.execute(&format!("ALTER TABLE messages ADD COLUMN {col}"), []);
        }
        for col in [
            "comment_id INTEGER NOT NULL DEFAULT 0",
            "comment_marker TEXT NOT NULL DEFAULT ''",
        ] {
            let _ = conn.execute(&format!("ALTER TABLE answers ADD COLUMN {col}"), []);
        }
        let _ = conn.execute(
            "CREATE UNIQUE INDEX IF NOT EXISTS messages_client_id ON messages(client_id) WHERE client_id <> ''",
            [],
        );
        let _ = conn.execute_batch(
            "UPDATE tickets SET updated_at = MAX(
               COALESCE((SELECT MAX(at) FROM timeline WHERE timeline.ticket = tickets.number), 0),
               COALESCE((SELECT ended_at FROM runs WHERE runs.ticket = tickets.number ORDER BY id DESC LIMIT 1), 0),
               COALESCE((SELECT MAX(started_at) FROM stages WHERE stages.run = (SELECT id FROM runs WHERE runs.ticket = tickets.number ORDER BY id DESC LIMIT 1)), 0)
             )
             WHERE MAX(
               COALESCE((SELECT MAX(at) FROM timeline WHERE timeline.ticket = tickets.number), 0),
               COALESCE((SELECT ended_at FROM runs WHERE runs.ticket = tickets.number ORDER BY id DESC LIMIT 1), 0),
               COALESCE((SELECT MAX(started_at) FROM stages WHERE stages.run = (SELECT id FROM runs WHERE runs.ticket = tickets.number ORDER BY id DESC LIMIT 1)), 0)
             ) > 0",
        );
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    fn with<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> rusqlite::Result<T> {
        let conn = self.conn.lock().unwrap();
        f(&conn)
    }

    pub fn get_settings(&self) -> Settings {
        self.with(|c| {
            c.query_row(
                "SELECT value FROM settings WHERE key='settings'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()
        })
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
    }

    pub fn save_settings(&self, s: &Settings) -> rusqlite::Result<()> {
        let v = serde_json::to_string(s).unwrap();
        self.with(|c| {
            c.execute(
                "INSERT INTO settings(key,value) VALUES('settings',?1)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![v],
            )?;
            Ok(())
        })
    }

    pub fn paused(&self) -> bool {
        self.with(|c| {
            c.query_row(
                "SELECT value FROM settings WHERE key='paused'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()
        })
        .ok()
        .flatten()
        .map(|v| v == "1")
        .unwrap_or(false)
    }

    pub fn set_paused(&self, p: bool) -> rusqlite::Result<()> {
        let v = if p { "1" } else { "0" };
        self.with(|c| {
            c.execute(
                "INSERT INTO settings(key,value) VALUES('paused',?1)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![v],
            )?;
            Ok(())
        })
    }

    pub fn get_meta(&self, key: &str) -> String {
        self.with(|c| {
            c.query_row(
                "SELECT value FROM settings WHERE key=?1",
                params![key],
                |r| r.get::<_, String>(0),
            )
            .optional()
        })
        .ok()
        .flatten()
        .unwrap_or_default()
    }

    pub fn set_meta(&self, key: &str, value: &str) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO settings(key,value) VALUES(?1,?2)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![key, value],
            )?;
            Ok(())
        })
    }

    pub fn upsert_issue(&self, i: &crate::ports::Issue, now: i64) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO tickets(number,title,body,url,author,created_at,updated_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7)
                 ON CONFLICT(number) DO UPDATE SET title=excluded.title, body=excluded.body,
                   url=excluded.url, author=excluded.author",
                params![i.number, i.title, i.body, i.url, i.author, i.created_at, now],
            )?;
            Ok(())
        })
    }

    pub fn ticket(&self, number: u64) -> rusqlite::Result<Option<TicketRow>> {
        self.with(|c| {
            c.query_row(
                "SELECT number,title,body,url,author,created_at,dismissed,ci_requested,ci_allowed,
                        error_count,next_retry_at,last_error,updated_at,started_by
                 FROM tickets WHERE number=?1",
                params![number],
                |r| {
                    Ok(TicketRow {
                        number: r.get(0)?,
                        title: r.get(1)?,
                        body: r.get(2)?,
                        url: r.get(3)?,
                        author: r.get(4)?,
                        created_at: r.get(5)?,
                        dismissed: r.get::<_, i64>(6)? != 0,
                        ci_requested: r.get::<_, i64>(7)? != 0,
                        ci_allowed: r.get::<_, i64>(8)? != 0,
                        error_count: r.get(9)?,
                        next_retry_at: r.get(10)?,
                        last_error: r.get(11)?,
                        updated_at: r.get(12)?,
                        started_by: r.get(13)?,
                    })
                },
            )
            .optional()
        })
    }

    pub fn all_tickets(&self) -> rusqlite::Result<Vec<TicketRow>> {
        let nums: Vec<u64> = self.with(|c| {
            let mut st = c.prepare("SELECT number FROM tickets ORDER BY number")?;
            let rows = st.query_map([], |r| r.get(0))?;
            rows.collect()
        })?;
        let mut out = Vec::new();
        for n in nums {
            if let Some(t) = self.ticket(n)? {
                out.push(t);
            }
        }
        Ok(out)
    }

    pub fn touch_ticket(&self, number: u64, now: i64) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE tickets SET updated_at=?2 WHERE number=?1",
                params![number, now],
            )?;
            Ok(())
        })
    }

    pub fn set_started_by(&self, number: u64, login: &str) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE tickets SET started_by=?2 WHERE number=?1",
                params![number, login],
            )?;
            Ok(())
        })
    }

    pub fn set_dismissed(&self, number: u64, d: bool, _now: i64) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE tickets SET dismissed=?2 WHERE number=?1",
                params![number, if d { 1 } else { 0 }],
            )?;
            Ok(())
        })
    }

    pub fn answer_by_id(&self, id: &str) -> rusqlite::Result<Option<(u64, u64)>> {
        self.with(|c| {
            c.query_row(
                "SELECT ticket, run FROM answers WHERE id=?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
        })
    }

    pub fn save_answer_run(
        &self,
        ticket: u64,
        id: &str,
        trigger: &str,
        name: &str,
        text: &str,
        source: &str,
        pending_comment: bool,
        now: i64,
        planner_model: &str,
        implementer_model: &str,
    ) -> rusqlite::Result<SavedAnswer> {
        self.with(|c| {
            let tx = c.unchecked_transaction()?;
            if let Some((existing_ticket, existing_run)) = tx
                .query_row(
                    "SELECT ticket, run FROM answers WHERE id=?1",
                    params![id],
                    |r| Ok((r.get::<_, u64>(0)?, r.get::<_, u64>(1)?)),
                )
                .optional()?
            {
                tx.commit()?;
                return Ok(SavedAnswer {
                    run: existing_run,
                    created: false,
                    pending_comment: false,
                    wrong_ticket: existing_ticket != ticket,
                });
            }
            let active: Option<u64> = tx
                .query_row(
                    "SELECT id FROM runs WHERE ticket=?1 AND state IN ('queued','running','publishing')
                     AND trigger LIKE 'answer:%' ORDER BY id DESC LIMIT 1",
                    params![ticket],
                    |r| r.get(0),
                )
                .optional()?;
            let run_id = match active {
                Some(r) => r,
                None => {
                    let existing: Option<u64> = tx
                        .query_row(
                            "SELECT id FROM runs WHERE trigger=?1",
                            params![trigger],
                            |r| r.get(0),
                        )
                        .optional()?;
                    match existing {
                        Some(r) => r,
                        None => {
                            tx.execute(
                                "INSERT INTO runs(ticket,trigger,state,created_at,updated_at,planner_model,implementer_model)
                                 VALUES(?1,?2,'queued',?3,?3,?4,?5)",
                                params![ticket, trigger, now, planner_model, implementer_model],
                            )?;
                            tx.last_insert_rowid() as u64
                        }
                    }
                }
            };
            tx.execute(
                "INSERT INTO answers(id,ticket,at,name,text,run,source,comment_pending)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                params![
                    id,
                    ticket,
                    now,
                    name,
                    text,
                    run_id,
                    source,
                    if pending_comment { 1 } else { 0 }
                ],
            )?;
            tx.execute(
                "DELETE FROM runs WHERE ticket=?1 AND state='queued' AND trigger LIKE 'update:%'",
                params![ticket],
            )?;
            tx.execute(
                "INSERT INTO messages(ticket,run,at,who,name,text) VALUES(?1,?2,?3,'person',?4,?5)",
                params![ticket, run_id, now, name, text],
            )?;
            let timeline = if source == "github" {
                format!("Answer from @{} received.", name)
            } else {
                format!("Answer from {} received.", name)
            };
            tx.execute(
                "INSERT INTO timeline(ticket,run,at,text) VALUES(?1,?2,?3,?4)",
                params![ticket, run_id, now, timeline],
            )?;
            tx.execute(
                "UPDATE tickets SET updated_at = CASE WHEN updated_at > ?2 THEN updated_at ELSE ?2 END WHERE number=?1",
                params![ticket, now],
            )?;
            tx.commit()?;
            Ok(SavedAnswer {
                run: run_id,
                created: true,
                pending_comment,
                wrong_ticket: false,
            })
        })
    }

    pub fn record_github_answer(
        &self,
        ticket: u64,
        comment_id: u64,
        name: &str,
        text: &str,
        run: u64,
        at: i64,
    ) -> rusqlite::Result<bool> {
        self.with(|c| {
            let tx = c.unchecked_transaction()?;
            let id = format!("gh:{comment_id}");
            let n = tx.execute(
                "INSERT OR IGNORE INTO answers(id,ticket,at,name,text,run,source,comment_pending)
                 VALUES(?1,?2,?3,?4,?5,?6,'github',0)",
                params![id, ticket, at, name, text, run],
            )?;
            if n > 0 {
                tx.execute(
                    "INSERT INTO messages(ticket,run,at,who,name,text) VALUES(?1,?2,?3,'person',?4,?5)",
                    params![ticket, run, at, name, text],
                )?;
            }
            tx.commit()?;
            Ok(n > 0)
        })
    }

    pub fn add_message(
        &self,
        ticket: u64,
        run: u64,
        at: i64,
        who: &str,
        name: &str,
        text: &str,
    ) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO messages(ticket,run,at,who,name,text) VALUES(?1,?2,?3,?4,?5,?6)",
                params![ticket, run, at, who, name, text],
            )?;
            Ok(())
        })
    }

    pub fn stored_messages(&self, ticket: u64) -> rusqlite::Result<Vec<StoredMessage>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT at,who,name,text,run,status FROM messages WHERE ticket=?1 ORDER BY id",
            )?;
            let rows = st.query_map(params![ticket], |r| {
                Ok(StoredMessage {
                    at: r.get(0)?,
                    who: r.get(1)?,
                    name: r.get(2)?,
                    text: r.get(3)?,
                    run: r.get(4)?,
                    status: r.get(5)?,
                })
            })?;
            rows.collect()
        })
    }

    pub fn message_by_client_id(&self, client_id: &str) -> rusqlite::Result<Option<(u64, bool)>> {
        self.with(|c| {
            c.query_row(
                "SELECT ticket, comment_pending FROM messages WHERE client_id=?1",
                params![client_id],
                |r| Ok((r.get::<_, u64>(0)?, r.get::<_, i64>(1)? != 0)),
            )
            .optional()
        })
    }

    pub fn save_composer_message(
        &self,
        ticket: u64,
        client_id: &str,
        name: &str,
        text: &str,
        pending_comment: bool,
        run: u64,
        now: i64,
    ) -> rusqlite::Result<SavedMessage> {
        self.with(|c| {
            let tx = c.unchecked_transaction()?;
            if let Some((existing_ticket, pending)) = tx
                .query_row(
                    "SELECT ticket, comment_pending FROM messages WHERE client_id=?1",
                    params![client_id],
                    |r| Ok((r.get::<_, u64>(0)?, r.get::<_, i64>(1)? != 0)),
                )
                .optional()?
            {
                tx.commit()?;
                return Ok(SavedMessage {
                    created: false,
                    wrong_ticket: existing_ticket != ticket,
                    pending_comment: pending,
                });
            }
            tx.execute(
                "INSERT INTO messages(ticket,run,at,who,name,text,status,client_id,comment_pending)
                 VALUES(?1,?2,?3,'person',?4,?5,'waiting',?6,?7)",
                params![ticket, run, now, name, text, client_id, if pending_comment { 1 } else { 0 }],
            )?;
            tx.execute(
                "INSERT INTO timeline(ticket,run,at,text) VALUES(?1,?2,?3,?4)",
                params![ticket, run, now, format!("Message from {name} received.")],
            )?;
            tx.execute(
                "UPDATE tickets SET updated_at = CASE WHEN updated_at > ?2 THEN updated_at ELSE ?2 END WHERE number=?1",
                params![ticket, now],
            )?;
            tx.commit()?;
            Ok(SavedMessage {
                created: true,
                wrong_ticket: false,
                pending_comment,
            })
        })
    }

    pub fn create_message_run(
        &self,
        ticket: u64,
        now: i64,
        planner_model: &str,
        implementer_model: &str,
        copy_from: Option<&RunRow>,
        followup: bool,
    ) -> rusqlite::Result<Option<u64>> {
        self.with(|c| {
            let tx = c.unchecked_transaction()?;
            let first: Option<String> = tx
                .query_row(
                    "SELECT client_id FROM messages WHERE ticket=?1 AND status='waiting' ORDER BY id LIMIT 1",
                    params![ticket],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(first) = first else {
                tx.commit()?;
                return Ok(None);
            };
            let trigger = format!("message:{ticket}:{first}");
            let existing: Option<u64> = tx
                .query_row(
                    "SELECT id FROM runs WHERE trigger=?1",
                    params![trigger],
                    |r| r.get(0),
                )
                .optional()?;
            let run_id = match existing {
                Some(id) => id,
                None => {
                    tx.execute(
                        "INSERT INTO runs(ticket,trigger,state,created_at,updated_at,planner_model,implementer_model)
                         VALUES(?1,?2,'queued',?3,?3,?4,?5)",
                        params![ticket, trigger, now, planner_model, implementer_model],
                    )?;
                    tx.last_insert_rowid() as u64
                }
            };
            if let Some(src) = copy_from {
                tx.execute(
                    "UPDATE runs SET branch=?2, base_sha=?3, pr_number=?4, pr_url=?5,
                       summary=?6, recommendation=?7, evidence=?8, failure='', plan=?9,
                       tested=?10, untested=?11, decisions=?12, result_title=?13, result_reason=?14,
                       unfinished=?15, head_sha=?16, prev_head_sha=?17, mergeable=?18,
                       merge_state=?19, merge_note=?20, merged_by=?21, ci_state=?22, ci_url=?23,
                       ci_note=?24, ci_has_workflows=?25, check_command=?26, check_passed=?27,
                       update_agent=0, head_by=?28, merged_default_sha=?29, followup=?30,
                       additions=?31, deletions=?32, updated_at=?33
                     WHERE id=?1",
                    params![
                        run_id,
                        src.branch,
                        src.base_sha,
                        src.pr_number,
                        src.pr_url,
                        src.summary,
                        src.recommendation,
                        src.evidence,
                        src.plan,
                        json_vec(&src.tested),
                        json_vec(&src.untested),
                        json_vec(&src.decisions),
                        src.result_title,
                        src.result_reason,
                        src.unfinished as i64,
                        src.head_sha,
                        src.head_sha,
                        src.mergeable.map(|v| if v { 1i64 } else { 0i64 }),
                        src.merge_state,
                        src.merge_note,
                        src.merged_by,
                        src.ci_state,
                        src.ci_url,
                        src.ci_note,
                        src.ci_has_workflows as i64,
                        src.check_command,
                        src.check_passed as i64,
                        src.head_by,
                        src.merged_default_sha,
                        followup as i64,
                        src.additions,
                        src.deletions,
                        now
                    ],
                )?;
            }
            tx.execute(
                "UPDATE messages SET run=?2, status='sent' WHERE ticket=?1 AND status='waiting'",
                params![ticket, run_id],
            )?;
            tx.commit()?;
            Ok(Some(run_id))
        })
    }

    fn map_merge_queue(r: &rusqlite::Row<'_>) -> rusqlite::Result<MergeQueueRow> {
        Ok(MergeQueueRow {
            id: r.get(0)?,
            ticket: r.get(1)?,
            approved_sha: r.get(2)?,
            current_sha: r.get(3)?,
            queued_at: r.get(4)?,
            step: r.get(5)?,
            attempts: r.get(6)?,
            ci_started_at: r.get(7)?,
            check_job_started: r.get::<_, i64>(8)? != 0,
            merge_sent: r.get::<_, i64>(9)? != 0,
            login: r.get(10)?,
        })
    }

    pub fn merge_queue_all(&self) -> rusqlite::Result<Vec<MergeQueueRow>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT id,ticket,approved_sha,current_sha,queued_at,step,attempts,ci_started_at,check_job_started,merge_sent,login
                 FROM merge_queue ORDER BY id",
            )?;
            let rows = st.query_map([], Self::map_merge_queue)?;
            rows.collect()
        })
    }

    pub fn merge_queue_for(&self, ticket: u64) -> rusqlite::Result<Option<MergeQueueRow>> {
        self.with(|c| {
            c.query_row(
                "SELECT id,ticket,approved_sha,current_sha,queued_at,step,attempts,ci_started_at,check_job_started,merge_sent,login
                 FROM merge_queue WHERE ticket=?1",
                params![ticket],
                Self::map_merge_queue,
            )
            .optional()
        })
    }

    pub fn enqueue_merge(
        &self,
        ticket: u64,
        approved_sha: &str,
        login: &str,
        now: i64,
    ) -> rusqlite::Result<u64> {
        self.with(|c| {
            if let Some(id) = c
                .query_row(
                    "SELECT id FROM merge_queue WHERE ticket=?1",
                    params![ticket],
                    |r| r.get::<_, u64>(0),
                )
                .optional()?
            {
                return Ok(id);
            }
            c.execute(
                "INSERT INTO merge_queue(ticket,approved_sha,current_sha,queued_at,step,attempts,ci_started_at,check_job_started,merge_sent,login)
                 VALUES(?1,?2,?2,?3,'updating',0,0,0,0,?4)",
                params![ticket, approved_sha, now, login],
            )?;
            Ok(c.last_insert_rowid() as u64)
        })
    }

    pub fn save_merge_queue(&self, r: &MergeQueueRow) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE merge_queue SET approved_sha=?2, current_sha=?3, queued_at=?4,
                   step=?5, attempts=?6, ci_started_at=?7, check_job_started=?8,
                   merge_sent=?9, login=?10 WHERE id=?1",
                params![
                    r.id,
                    r.approved_sha,
                    r.current_sha,
                    r.queued_at,
                    r.step,
                    r.attempts,
                    r.ci_started_at,
                    r.check_job_started as i64,
                    r.merge_sent as i64,
                    r.login
                ],
            )?;
            Ok(())
        })
    }

    pub fn remove_merge_queue(&self, ticket: u64) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute("DELETE FROM merge_queue WHERE ticket=?1", params![ticket])?;
            Ok(())
        })
    }

    pub fn merge_queue_position(&self, ticket: u64) -> rusqlite::Result<u64> {
        self.with(|c| {
            let id: Option<u64> = c
                .query_row(
                    "SELECT id FROM merge_queue WHERE ticket=?1",
                    params![ticket],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(id) = id else { return Ok(0) };
            let n: u64 = c.query_row(
                "SELECT COUNT(*) FROM merge_queue WHERE id <= ?1",
                params![id],
                |r| r.get(0),
            )?;
            Ok(n)
        })
    }

    pub fn copy_followup_fields(
        &self,
        run_id: u64,
        src: &RunRow,
        followup: bool,
        now: i64,
    ) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE runs SET branch=?2, base_sha=?3, pr_number=?4, pr_url=?5,
                   summary=?6, recommendation=?7, evidence=?8, failure='', plan=?9,
                   tested=?10, untested=?11, decisions=?12, result_title=?13, result_reason=?14,
                   unfinished=?15, head_sha=?16, prev_head_sha=?17, mergeable=?18,
                   merge_state=?19, merge_note=?20, merged_by=?21, ci_state=?22, ci_url=?23,
                   ci_note=?24, ci_has_workflows=?25, check_command=?26, check_passed=?27,
                   update_agent=0, head_by=?28, merged_default_sha=?29, followup=?30,
                   additions=?31, deletions=?32, updated_at=?33
                 WHERE id=?1",
                params![
                    run_id,
                    src.branch,
                    src.base_sha,
                    src.pr_number,
                    src.pr_url,
                    src.summary,
                    src.recommendation,
                    src.evidence,
                    src.plan,
                    json_vec(&src.tested),
                    json_vec(&src.untested),
                    json_vec(&src.decisions),
                    src.result_title,
                    src.result_reason,
                    src.unfinished as i64,
                    src.head_sha,
                    src.head_sha,
                    src.mergeable.map(|v| if v { 1i64 } else { 0i64 }),
                    src.merge_state,
                    src.merge_note,
                    src.merged_by,
                    src.ci_state,
                    src.ci_url,
                    src.ci_note,
                    src.ci_has_workflows as i64,
                    src.check_command,
                    src.check_passed as i64,
                    src.head_by,
                    src.merged_default_sha,
                    followup as i64,
                    src.additions,
                    src.deletions,
                    now
                ],
            )?;
            Ok(())
        })
    }

    pub fn composer_messages_for_run(&self, run: u64) -> rusqlite::Result<Vec<String>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT text FROM messages WHERE run=?1 AND client_id <> '' ORDER BY id",
            )?;
            let rows = st.query_map(params![run], |r| r.get(0))?;
            rows.collect()
        })
    }

    pub fn pending_message_comments(&self) -> rusqlite::Result<Vec<(String, u64, String, String, u64, String)>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT client_id,ticket,name,text,comment_id,comment_marker FROM messages
                 WHERE client_id <> '' AND comment_pending=1 ORDER BY id",
            )?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?;
            rows.collect()
        })
    }

    pub fn prepare_message_comment(&self, client_id: &str, marker: &str) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE messages SET comment_marker=?2 WHERE client_id=?1",
                params![client_id, marker],
            )?;
            Ok(())
        })
    }

    pub fn record_message_comment(
        &self,
        client_id: &str,
        comment_id: u64,
        marker: &str,
    ) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE messages SET comment_pending=0, comment_id=?2, comment_marker=?3 WHERE client_id=?1",
                params![client_id, comment_id as i64, marker],
            )?;
            Ok(())
        })
    }

    pub fn tickets_with_waiting_messages(&self) -> rusqlite::Result<Vec<u64>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT DISTINCT ticket FROM messages WHERE status='waiting' ORDER BY ticket",
            )?;
            let rows = st.query_map([], |r| r.get(0))?;
            rows.collect()
        })
    }

    fn map_auto_check(r: &rusqlite::Row<'_>) -> rusqlite::Result<AutoCheckRow> {
        Ok(AutoCheckRow {
            id: r.get(0)?,
            ticket: r.get(1)?,
            branch: r.get(2)?,
            base_sha: r.get(3)?,
            old_sha: r.get(4)?,
            new_sha: r.get(5)?,
            state: r.get(6)?,
            attempts: r.get(7)?,
            last_error: r.get(8)?,
            created_at: r.get(9)?,
            updated_at: r.get(10)?,
        })
    }

    pub fn auto_checks(&self) -> rusqlite::Result<Vec<AutoCheckRow>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT id,ticket,branch,base_sha,old_sha,new_sha,state,attempts,last_error,created_at,updated_at
                 FROM auto_checks ORDER BY id",
            )?;
            let rows = st.query_map([], Self::map_auto_check)?;
            rows.collect()
        })
    }

    pub fn auto_check(&self, ticket: u64) -> rusqlite::Result<Option<AutoCheckRow>> {
        self.with(|c| {
            c.query_row(
                "SELECT id,ticket,branch,base_sha,old_sha,new_sha,state,attempts,last_error,created_at,updated_at
                 FROM auto_checks WHERE ticket=?1",
                params![ticket],
                Self::map_auto_check,
            )
            .optional()
        })
    }

    pub fn insert_auto_check(
        &self,
        ticket: u64,
        branch: &str,
        base_sha: &str,
        old_sha: &str,
        state: &str,
        now: i64,
    ) -> rusqlite::Result<u64> {
        self.with(|c| {
            c.execute(
                "INSERT INTO auto_checks(ticket,branch,base_sha,old_sha,new_sha,state,attempts,last_error,created_at,updated_at)
                 VALUES(?1,?2,?3,?4,'',?5,0,'',?6,?6)",
                params![ticket, branch, base_sha, old_sha, state, now],
            )?;
            Ok(c.last_insert_rowid() as u64)
        })
    }

    pub fn save_auto_check(&self, r: &AutoCheckRow) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE auto_checks SET branch=?2, base_sha=?3, old_sha=?4, new_sha=?5,
                   state=?6, attempts=?7, last_error=?8, updated_at=?9 WHERE id=?1",
                params![
                    r.id,
                    r.branch,
                    r.base_sha,
                    r.old_sha,
                    r.new_sha,
                    r.state,
                    r.attempts,
                    r.last_error,
                    r.updated_at
                ],
            )?;
            Ok(())
        })
    }

    pub fn delete_auto_check(&self, ticket: u64) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute("DELETE FROM auto_checks WHERE ticket=?1", params![ticket])?;
            Ok(())
        })
    }

    pub fn run_by_trigger(&self, trigger: &str) -> rusqlite::Result<Option<RunRow>> {
        self.with(|c| {
            c.query_row(
                "SELECT id,ticket,trigger,state,created_at,started_at,ended_at,updated_at,branch,base_sha,
                        pr_number,pr_url,gate_token,question,question_comment_id,question_at,cost_usd,
                        planner_model,implementer_model,unfinished,summary,recommendation,evidence,failure,
                        plan,tested,untested,decisions,result_title,result_reason,job_started_at,head_sha,prev_head_sha,mergeable,merge_state,merge_note,merged_by,ci_state,ci_url,ci_note,ci_has_workflows,check_command,check_passed,update_agent,head_by,merged_default_sha,followup,ci_attempt,ci_started_at,ci_waiting,ci_working,additions,deletions,steps
                 FROM runs WHERE trigger=?1",
                params![trigger],
                Self::map_run,
            )
            .optional()
        })
    }

    pub fn app_answers(&self, ticket: u64) -> rusqlite::Result<Vec<(i64, String, String)>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT at,name,text FROM answers WHERE ticket=?1 AND source='app' ORDER BY at, rowid",
            )?;
            let rows = st.query_map(params![ticket], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect()
        })
    }

    pub fn pending_answer_comments(&self) -> rusqlite::Result<Vec<(String, u64, String, String, u64, String)>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT id,ticket,name,text,comment_id,comment_marker FROM answers WHERE comment_pending=1 ORDER BY at, rowid",
            )?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?;
            rows.collect()
        })
    }

    pub fn prepare_answer_comment(&self, id: &str, marker: &str) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE answers SET comment_marker=?2 WHERE id=?1",
                params![id, marker],
            )?;
            Ok(())
        })
    }

    pub fn record_answer_comment(
        &self,
        id: &str,
        comment_id: u64,
        marker: &str,
    ) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE answers SET comment_pending=0, comment_id=?2, comment_marker=?3 WHERE id=?1",
                params![id, comment_id as i64, marker],
            )?;
            Ok(())
        })
    }

    pub fn comment_id_for_marker(&self, marker: &str) -> rusqlite::Result<u64> {
        self.with(|c| {
            let id: Option<i64> = c
                .query_row(
                    "SELECT comment_id FROM answers WHERE comment_marker=?1
                     UNION ALL
                     SELECT comment_id FROM messages WHERE comment_marker=?1
                     LIMIT 1",
                    params![marker],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(id.unwrap_or(0).max(0) as u64)
        })
    }

    pub fn trusted_stored_marker(
        &self,
        ticket: u64,
        comment_id: u64,
        body: &str,
    ) -> rusqlite::Result<bool> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT comment_marker, comment_id FROM answers WHERE ticket=?1 AND comment_marker <> ''
                 UNION ALL
                 SELECT comment_marker, comment_id FROM messages WHERE ticket=?1 AND comment_marker <> ''",
            )?;
            let rows = st.query_map(params![ticket], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            for row in rows {
                let (marker, stored_id) = row?;
                if !marker.is_empty()
                    && body.contains(&marker)
                    && (stored_id == 0 || stored_id.max(0) as u64 == comment_id)
                {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    pub fn dismiss_many(&self, tickets: &[u64], now: i64) -> rusqlite::Result<Vec<u64>> {
        self.with(|c| {
            let tx = c.unchecked_transaction()?;
            let mut changed = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for &ticket in tickets {
                if !seen.insert(ticket) {
                    continue;
                }
                let row: Option<(i64, Option<String>)> = tx
                    .query_row(
                        "SELECT dismissed, (SELECT state FROM runs WHERE runs.ticket = tickets.number ORDER BY id DESC LIMIT 1)
                         FROM tickets WHERE number=?1",
                        params![ticket],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let Some((dismissed, Some(state))) = row else {
                    continue;
                };
                if dismissed != 0
                    || matches!(state.as_str(), "queued" | "running" | "publishing" | "merged" | "stopped")
                {
                    continue;
                }
                tx.execute("UPDATE tickets SET dismissed=1 WHERE number=?1", params![ticket])?;
                tx.execute(
                    "INSERT INTO dismiss_undo(ticket,at) VALUES(?1,?2)
                     ON CONFLICT(ticket) DO UPDATE SET at=excluded.at",
                    params![ticket, now],
                )?;
                changed.push(ticket);
            }
            tx.commit()?;
            Ok(changed)
        })
    }

    pub fn undismiss_many(&self, tickets: &[u64], _now: i64) -> rusqlite::Result<Vec<u64>> {
        self.with(|c| {
            let tx = c.unchecked_transaction()?;
            let mut changed = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for &ticket in tickets {
                if !seen.insert(ticket) {
                    continue;
                }
                let row: Option<(i64, Option<i64>)> = tx
                    .query_row(
                        "SELECT dismissed, (SELECT at FROM dismiss_undo WHERE ticket=tickets.number)
                         FROM tickets WHERE number=?1",
                        params![ticket],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let Some((dismissed, Some(_))) = row else {
                    continue;
                };
                if dismissed == 0 {
                    continue;
                }
                tx.execute("UPDATE tickets SET dismissed=0 WHERE number=?1", params![ticket])?;
                tx.execute("DELETE FROM dismiss_undo WHERE ticket=?1", params![ticket])?;
                changed.push(ticket);
            }
            tx.commit()?;
            Ok(changed)
        })
    }

    pub fn set_ci(&self, number: u64, requested: bool, allowed: bool, _now: i64) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE tickets SET ci_requested=?2, ci_allowed=?3 WHERE number=?1",
                params![number, if requested { 1 } else { 0 }, if allowed { 1 } else { 0 }],
            )?;
            Ok(())
        })
    }

    pub fn set_ticket_error(
        &self,
        number: u64,
        count: i64,
        next_retry_at: i64,
        last_error: &str,
        _now: i64,
    ) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE tickets SET error_count=?2, next_retry_at=?3, last_error=?4 WHERE number=?1",
                params![number, count, next_retry_at, last_error],
            )?;
            Ok(())
        })
    }

    pub fn clear_ticket_error(&self, number: u64, _now: i64) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE tickets SET error_count=0, next_retry_at=0, last_error='' WHERE number=?1",
                params![number],
            )?;
            Ok(())
        })
    }

    pub fn create_run(
        &self,
        ticket: u64,
        trigger: &str,
        state: &str,
        now: i64,
        planner_model: &str,
        implementer_model: &str,
    ) -> rusqlite::Result<Option<u64>> {
        self.with(|c| {
            let exists: Option<i64> = c
                .query_row(
                    "SELECT id FROM runs WHERE trigger=?1",
                    params![trigger],
                    |r| r.get(0),
                )
                .optional()?;
            if exists.is_some() {
                return Ok(None);
            }
            c.execute(
                "INSERT INTO runs(ticket,trigger,state,created_at,updated_at,planner_model,implementer_model)
                 VALUES(?1,?2,?3,?4,?4,?5,?6)",
                params![ticket, trigger, state, now, planner_model, implementer_model],
            )?;
            Ok(Some(c.last_insert_rowid() as u64))
        })
    }

    pub fn run(&self, id: u64) -> rusqlite::Result<Option<RunRow>> {
        self.with(|c| {
            c.query_row(
                "SELECT id,ticket,trigger,state,created_at,started_at,ended_at,updated_at,branch,base_sha,
                        pr_number,pr_url,gate_token,question,question_comment_id,question_at,cost_usd,
                        planner_model,implementer_model,unfinished,summary,recommendation,evidence,failure,
                        plan,tested,untested,decisions,result_title,result_reason,job_started_at,head_sha,prev_head_sha,mergeable,merge_state,merge_note,merged_by,ci_state,ci_url,ci_note,ci_has_workflows,check_command,check_passed,update_agent,head_by,merged_default_sha,followup,ci_attempt,ci_started_at,ci_waiting,ci_working,additions,deletions,steps
                 FROM runs WHERE id=?1",
                params![id],
                Self::map_run,
            )
            .optional()
        })
    }

    fn map_run(r: &rusqlite::Row<'_>) -> rusqlite::Result<RunRow> {
        Ok(RunRow {
            id: r.get(0)?,
            ticket: r.get(1)?,
            trigger: r.get(2)?,
            state: r.get(3)?,
            created_at: r.get(4)?,
            started_at: r.get(5)?,
            ended_at: r.get(6)?,
            updated_at: r.get(7)?,
            branch: r.get(8)?,
            base_sha: r.get(9)?,
            pr_number: r.get(10)?,
            pr_url: r.get(11)?,
            gate_token: r.get(12)?,
            question: r.get(13)?,
            question_comment_id: r.get(14)?,
            question_at: r.get(15)?,
            cost_usd: r.get(16)?,
            planner_model: r.get(17)?,
            implementer_model: r.get(18)?,
            unfinished: r.get::<_, i64>(19)? != 0,
            summary: r.get(20)?,
            recommendation: r.get(21)?,
            evidence: r.get(22)?,
            failure: r.get(23)?,
            plan: r.get(24)?,
            tested: parse_vec(&r.get::<_, String>(25)?),
            untested: parse_vec(&r.get::<_, String>(26)?),
            decisions: parse_vec(&r.get::<_, String>(27)?),
            result_title: r.get(28)?,
            result_reason: r.get(29)?,
            job_started_at: r.get(30)?,
            head_sha: r.get(31)?,
            prev_head_sha: r.get(32)?,
            mergeable: r.get::<_, Option<i64>>(33)?.map(|v| v != 0),
            merge_state: r.get(34)?,
            merge_note: r.get(35)?,
            merged_by: r.get(36)?,
            ci_state: r.get(37)?,
            ci_url: r.get(38)?,
            ci_note: r.get(39)?,
            ci_has_workflows: r.get::<_, i64>(40)? != 0,
            check_command: r.get(41)?,
            check_passed: r.get::<_, i64>(42)? != 0,
            update_agent: r.get::<_, i64>(43)? != 0,
            head_by: r.get(44)?,
            merged_default_sha: r.get(45)?,
            followup: r.get::<_, i64>(46)? != 0,
            ci_attempt: r.get(47)?,
            ci_started_at: r.get(48)?,
            ci_waiting: r.get::<_, i64>(49)? != 0,
            ci_working: r.get::<_, i64>(50)? != 0,
            additions: r.get(51)?,
            deletions: r.get(52)?,
            steps: serde_json::from_str::<Vec<WorkflowStep>>(&r.get::<_, String>(53)?)
                .unwrap_or_default(),
        })
    }

    pub fn runs_for_ticket(&self, ticket: u64) -> rusqlite::Result<Vec<RunRow>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT id,ticket,trigger,state,created_at,started_at,ended_at,updated_at,branch,base_sha,
                        pr_number,pr_url,gate_token,question,question_comment_id,question_at,cost_usd,
                        planner_model,implementer_model,unfinished,summary,recommendation,evidence,failure,
                        plan,tested,untested,decisions,result_title,result_reason,job_started_at,head_sha,prev_head_sha,mergeable,merge_state,merge_note,merged_by,ci_state,ci_url,ci_note,ci_has_workflows,check_command,check_passed,update_agent,head_by,merged_default_sha,followup,ci_attempt,ci_started_at,ci_waiting,ci_working,additions,deletions,steps
                 FROM runs WHERE ticket=?1 ORDER BY id",
            )?;
            let rows = st.query_map(params![ticket], Self::map_run)?;
            rows.collect()
        })
    }

    pub fn latest_run(&self, ticket: u64) -> rusqlite::Result<Option<RunRow>> {
        Ok(self.runs_for_ticket(ticket)?.pop())
    }

    pub fn runs_in_state(&self, state: &str) -> rusqlite::Result<Vec<RunRow>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT id,ticket,trigger,state,created_at,started_at,ended_at,updated_at,branch,base_sha,
                        pr_number,pr_url,gate_token,question,question_comment_id,question_at,cost_usd,
                        planner_model,implementer_model,unfinished,summary,recommendation,evidence,failure,
                        plan,tested,untested,decisions,result_title,result_reason,job_started_at,head_sha,prev_head_sha,mergeable,merge_state,merge_note,merged_by,ci_state,ci_url,ci_note,ci_has_workflows,check_command,check_passed,update_agent,head_by,merged_default_sha,followup,ci_attempt,ci_started_at,ci_waiting,ci_working,additions,deletions,steps
                 FROM runs WHERE state=?1 ORDER BY id",
            )?;
            let rows = st.query_map(params![state], Self::map_run)?;
            rows.collect()
        })
    }

    pub fn active_runs(&self) -> rusqlite::Result<Vec<RunRow>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT id,ticket,trigger,state,created_at,started_at,ended_at,updated_at,branch,base_sha,
                        pr_number,pr_url,gate_token,question,question_comment_id,question_at,cost_usd,
                        planner_model,implementer_model,unfinished,summary,recommendation,evidence,failure,
                        plan,tested,untested,decisions,result_title,result_reason,job_started_at,head_sha,prev_head_sha,mergeable,merge_state,merge_note,merged_by,ci_state,ci_url,ci_note,ci_has_workflows,check_command,check_passed,update_agent,head_by,merged_default_sha,followup,ci_attempt,ci_started_at,ci_waiting,ci_working,additions,deletions,steps
                 FROM runs WHERE state IN ('queued','running','publishing') ORDER BY id",
            )?;
            let rows = st.query_map([], Self::map_run)?;
            rows.collect()
        })
    }

    pub fn save_run(&self, r: &RunRow) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE runs SET state=?2, started_at=?3, ended_at=?4, updated_at=?5, branch=?6,
                   base_sha=?7, pr_number=?8, pr_url=?9, gate_token=?10, question=?11,
                   question_comment_id=?12, question_at=?13, cost_usd=?14, planner_model=?15,
                   implementer_model=?16, unfinished=?17, summary=?18, recommendation=?19,
                   evidence=?20, failure=?21, plan=?22, tested=?23, untested=?24, decisions=?25,
                   result_title=?26, result_reason=?27, job_started_at=?28,
                   head_sha=?29, prev_head_sha=?30, mergeable=?31, merge_state=?32, merge_note=?33,
                   merged_by=?34, ci_state=?35, ci_url=?36, ci_note=?37, ci_has_workflows=?38,
                   check_command=?39, check_passed=?40,
                   update_agent=?41, head_by=?42, merged_default_sha=?43, followup=?44,
                   ci_attempt=?45, ci_started_at=?46, ci_waiting=?47, ci_working=?48,
                   additions=?49, deletions=?50, steps=?51
                 WHERE id=?1",
                params![
                    r.id,
                    r.state,
                    r.started_at,
                    r.ended_at,
                    r.updated_at,
                    r.branch,
                    r.base_sha,
                    r.pr_number,
                    r.pr_url,
                    r.gate_token,
                    r.question,
                    r.question_comment_id,
                    r.question_at,
                    r.cost_usd,
                    r.planner_model,
                    r.implementer_model,
                    r.unfinished as i64,
                    r.summary,
                    r.recommendation,
                    r.evidence,
                    r.failure,
                    r.plan,
                    json_vec(&r.tested),
                    json_vec(&r.untested),
                    json_vec(&r.decisions),
                    r.result_title,
                    r.result_reason,
                    r.job_started_at,
                    r.head_sha,
                    r.prev_head_sha,
                    r.mergeable.map(|v| if v { 1i64 } else { 0i64 }),
                    r.merge_state,
                    r.merge_note,
                    r.merged_by,
                    r.ci_state,
                    r.ci_url,
                    r.ci_note,
                    r.ci_has_workflows as i64,
                    r.check_command,
                    r.check_passed as i64,
                    r.update_agent as i64,
                    r.head_by,
                    r.merged_default_sha,
                    r.followup as i64,
                    r.ci_attempt,
                    r.ci_started_at,
                    r.ci_waiting as i64,
                    r.ci_working as i64,
                    r.additions,
                    r.deletions,
                    serde_json::to_string(&r.steps).unwrap_or_else(|_| "[]".into())
                ],
            )?;
            Ok(())
        })
    }

    pub fn apply_result(&self, r: &mut RunRow, res: &AgentResult) {
        r.unfinished = res.unfinished;
        r.summary = res.summary.clone();
        r.recommendation = res.recommendation.clone();
        r.evidence = res.evidence.clone();
        r.plan = res.plan.clone();
        let supplied = res
            .check
            .as_ref()
            .map(|c| (c.command.clone(), c.passed));
        let (cmd, passed, tested, untested) = normalize_checks(&res.tested, &res.untested, supplied);
        r.check_command = cmd;
        r.check_passed = passed;
        r.tested = tested;
        r.untested = untested;
        r.decisions = res.decisions.clone();
        r.result_title = res.title.clone();
        r.result_reason = res.reason.clone();
    }

    pub fn add_stage(&self, run: u64, stage: &str, at: i64) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT OR IGNORE INTO stages(run,stage,started_at) VALUES(?1,?2,?3)",
                params![run, stage, at],
            )?;
            Ok(())
        })
    }

    pub fn update_run_step(
        &self,
        run: u64,
        key: &str,
        state: &str,
        summary: &str,
        at: i64,
    ) -> rusqlite::Result<()> {
        self.with(|c| {
            let tx = c.unchecked_transaction()?;
            let raw: Option<String> = tx
                .query_row("SELECT steps FROM runs WHERE id=?1", params![run], |r| r.get(0))
                .optional()?;
            let Some(raw) = raw else {
                tx.commit()?;
                return Ok(());
            };
            let mut steps: Vec<WorkflowStep> = serde_json::from_str(&raw).unwrap_or_default();
            let mut changed = false;
            for step in &mut steps {
                if step.key != key {
                    continue;
                }
                match state {
                    "live" => {
                        if step.state != "live" {
                            step.state = "live".into();
                            if step.started_at == 0 {
                                step.started_at = at;
                            }
                            changed = true;
                        }
                    }
                    "done" | "failed" => {
                        step.state = state.into();
                        if step.started_at == 0 {
                            step.started_at = at;
                        }
                        step.ended_at = at;
                        if !summary.is_empty() {
                            step.summary = summary.to_string();
                        }
                        changed = true;
                    }
                    _ => {}
                }
                break;
            }
            if changed {
                tx.execute(
                    "UPDATE runs SET steps=?2 WHERE id=?1",
                    params![run, serde_json::to_string(&steps).unwrap_or_else(|_| "[]".into())],
                )?;
                tx.execute(
                    "UPDATE tickets SET updated_at = CASE WHEN updated_at > ?2 THEN updated_at ELSE ?2 END WHERE number=(SELECT ticket FROM runs WHERE id=?1)",
                    params![run, at],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn stages_for_run(&self, run: u64) -> rusqlite::Result<Vec<crate::view::StageEntry>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT stage,started_at FROM stages WHERE run=?1 ORDER BY started_at,rowid",
            )?;
            let rows = st.query_map(params![run], |r| {
                Ok(crate::view::StageEntry {
                    stage: r.get(0)?,
                    started_at: r.get(1)?,
                })
            })?;
            rows.collect()
        })
    }

    pub fn add_timeline_quiet(&self, ticket: u64, run: u64, at: i64, text: &str) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO timeline(ticket,run,at,text) VALUES(?1,?2,?3,?4)",
                params![ticket, run, at, text],
            )?;
            Ok(())
        })
    }

    pub fn delete_queued_updates(&self, ticket: u64) -> rusqlite::Result<usize> {
        self.with(|c| {
            let n = c.execute(
                "DELETE FROM runs WHERE ticket=?1 AND state='queued' AND trigger LIKE 'update:%'",
                params![ticket],
            )?;
            Ok(n)
        })
    }

    pub fn delete_run(&self, run: u64) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute("DELETE FROM runs WHERE id=?1", params![run])?;
            Ok(())
        })
    }

    pub fn add_timeline(&self, ticket: u64, run: u64, at: i64, text: &str) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO timeline(ticket,run,at,text) VALUES(?1,?2,?3,?4)",
                params![ticket, run, at, text],
            )?;
            c.execute(
                "UPDATE tickets SET updated_at = CASE WHEN updated_at > ?2 THEN updated_at ELSE ?2 END WHERE number=?1",
                params![ticket, at],
            )?;
            Ok(())
        })
    }

    pub fn replace_timeline_text(&self, ticket: u64, old: &str, new: &str) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE timeline SET text=?3 WHERE ticket=?1 AND text=?2",
                params![ticket, old, new],
            )?;
            Ok(())
        })
    }

    pub fn timeline_for_ticket(&self, ticket: u64) -> rusqlite::Result<Vec<TimelineEntry>> {
        let rows: Vec<(u64, i64, String)> = self.with(|c| {
            let mut st = c.prepare(
                "SELECT run,at,text FROM timeline WHERE ticket=?1 ORDER BY id",
            )?;
            let rows = st.query_map(params![ticket], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
            rows.collect()
        })?;
        let ordinals: HashMap<u64, u64> = self
            .runs_for_ticket(ticket)?
            .into_iter()
            .enumerate()
            .map(|(i, r)| (r.id, (i + 1) as u64))
            .collect();
        Ok(rows
            .into_iter()
            .map(|(run, at, text)| {
                let text = match ordinals.get(&run) {
                    Some(ordinal) if text == format!("Run {} started.", run) => {
                        format!("Run {} started.", ordinal)
                    }
                    _ => text,
                };
                TimelineEntry { at, text }
            })
            .collect())
    }

    pub fn add_output(
        &self,
        ticket: u64,
        run: u64,
        at: i64,
        kind: &str,
        text: &str,
    ) -> rusqlite::Result<OutputLine> {
        self.with(|c| {
            let seq: i64 = c.query_row(
                "SELECT COALESCE(MAX(seq),0)+1 FROM outputs WHERE ticket=?1",
                params![ticket],
                |r| r.get(0),
            )?;
            c.execute(
                "INSERT INTO outputs(ticket,run,seq,at,kind,text) VALUES(?1,?2,?3,?4,?5,?6)",
                params![ticket, run, seq, at, kind, text],
            )?;
            Ok(OutputLine {
                run: run_number(c, ticket, run)?,
                seq: seq as u64,
                at,
                kind: kind.to_string(),
                text: text.to_string(),
            })
        })
    }

    pub fn outputs_for_ticket(&self, ticket: u64, after: u64) -> rusqlite::Result<Vec<OutputLine>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT o.seq,o.at,o.kind,o.text,(SELECT COUNT(*) FROM runs r WHERE r.ticket=o.ticket AND r.id<=o.run)
                 FROM outputs o WHERE o.ticket=?1 AND o.seq>?2 ORDER BY o.seq",
            )?;
            let rows = st.query_map(params![ticket, after], |r| {
                Ok(OutputLine {
                    seq: r.get::<_, i64>(0)? as u64,
                    at: r.get(1)?,
                    kind: r.get(2)?,
                    text: r.get(3)?,
                    run: r.get::<_, i64>(4)? as u64,
                })
            })?;
            rows.collect()
        })
    }

    pub fn max_log_index(&self, run: u64) -> rusqlite::Result<u64> {
        self.with(|c| {
            let n: i64 = c.query_row(
                "SELECT COALESCE(MAX(idx),0) FROM logs WHERE run=?1",
                params![run],
                |r| r.get(0),
            )?;
            Ok(n as u64)
        })
    }

    pub fn add_log_line(&self, run: u64, idx: u64, line: &str) -> rusqlite::Result<bool> {
        self.with(|c| {
            let n = c.execute(
                "INSERT OR IGNORE INTO logs(run,idx,line) VALUES(?1,?2,?3)",
                params![run, idx, line],
            )?;
            Ok(n > 0)
        })
    }

    pub fn record_log_line(
        &self,
        ticket: u64,
        run: u64,
        idx: u64,
        line: &str,
        at: i64,
        stage: Option<&str>,
        output: Option<(&str, &str)>,
    ) -> rusqlite::Result<Option<OutputLine>> {
        self.with(|c| {
            let tx = c.unchecked_transaction()?;
            let n = tx.execute(
                "INSERT OR IGNORE INTO logs(run,idx,line) VALUES(?1,?2,?3)",
                params![run, idx, line],
            )?;
            if n == 0 {
                return Ok(None);
            }
            if let Some(stage) = stage {
                let changed = tx.execute(
                    "INSERT INTO stages(run,stage,started_at) VALUES(?1,?2,?3)
                     ON CONFLICT(run,stage) DO UPDATE SET started_at=excluded.started_at
                     WHERE stages.started_at != excluded.started_at",
                    params![run, stage, at],
                )?;
                if changed > 0 {
                    tx.execute(
                        "UPDATE tickets SET updated_at = CASE WHEN updated_at > ?2 THEN updated_at ELSE ?2 END WHERE number=?1",
                        params![ticket, at],
                    )?;
                }
            }
            let out = if let Some((kind, text)) = output {
                let seq: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(seq),0)+1 FROM outputs WHERE ticket=?1",
                    params![ticket],
                    |r| r.get(0),
                )?;
                tx.execute(
                    "INSERT INTO outputs(ticket,run,seq,at,kind,text) VALUES(?1,?2,?3,?4,?5,?6)",
                    params![ticket, run, seq, at, kind, text],
                )?;
                Some(OutputLine {
                    run: run_number(&tx, ticket, run)?,
                    seq: seq as u64,
                    at,
                    kind: kind.to_string(),
                    text: text.to_string(),
                })
            } else {
                None
            };
            tx.commit()?;
            Ok(out)
        })
    }

    pub fn ended_runs_before(&self, cutoff: i64) -> rusqlite::Result<Vec<u64>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT id FROM runs
                 WHERE state NOT IN ('queued','running','publishing')
                   AND ended_at > 0 AND ended_at <= ?1
                 ORDER BY id",
            )?;
            let rows = st.query_map(params![cutoff], |r| r.get(0))?;
            rows.collect()
        })
    }
}
