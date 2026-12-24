use crate::ports::AgentResult;
use crate::view::{OutputLine, Settings, TimelineEntry};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
pub struct TicketRow {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub url: String,
    pub author: String,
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
               updated_at INTEGER NOT NULL DEFAULT 0);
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
               result_reason TEXT NOT NULL DEFAULT '', job_started_at INTEGER NOT NULL DEFAULT 0);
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
               PRIMARY KEY (run, idx));",
        )?;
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
                        error_count,next_retry_at,last_error,updated_at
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

    pub fn set_dismissed(&self, number: u64, d: bool, now: i64) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE tickets SET dismissed=?2, updated_at=?3 WHERE number=?1",
                params![number, if d { 1 } else { 0 }, now],
            )?;
            Ok(())
        })
    }

    pub fn set_ci(&self, number: u64, requested: bool, allowed: bool, now: i64) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE tickets SET ci_requested=?2, ci_allowed=?3, updated_at=?4 WHERE number=?1",
                params![number, if requested { 1 } else { 0 }, if allowed { 1 } else { 0 }, now],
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
        now: i64,
    ) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE tickets SET error_count=?2, next_retry_at=?3, last_error=?4, updated_at=?5 WHERE number=?1",
                params![number, count, next_retry_at, last_error, now],
            )?;
            Ok(())
        })
    }

    pub fn clear_ticket_error(&self, number: u64, now: i64) -> rusqlite::Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE tickets SET error_count=0, next_retry_at=0, last_error='', updated_at=?2 WHERE number=?1",
                params![number, now],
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
                        plan,tested,untested,decisions,result_title,result_reason,job_started_at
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
        })
    }

    pub fn runs_for_ticket(&self, ticket: u64) -> rusqlite::Result<Vec<RunRow>> {
        self.with(|c| {
            let mut st = c.prepare(
                "SELECT id,ticket,trigger,state,created_at,started_at,ended_at,updated_at,branch,base_sha,
                        pr_number,pr_url,gate_token,question,question_comment_id,question_at,cost_usd,
                        planner_model,implementer_model,unfinished,summary,recommendation,evidence,failure,
                        plan,tested,untested,decisions,result_title,result_reason,job_started_at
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
                        plan,tested,untested,decisions,result_title,result_reason,job_started_at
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
                        plan,tested,untested,decisions,result_title,result_reason,job_started_at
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
                   result_title=?26, result_reason=?27, job_started_at=?28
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
                    r.job_started_at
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
        r.tested = res.tested.clone();
        r.untested = res.untested.clone();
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
                "SELECT seq,at,kind,text FROM outputs WHERE ticket=?1 AND seq>?2 ORDER BY seq",
            )?;
            let rows = st.query_map(params![ticket, after], |r| {
                Ok(OutputLine {
                    seq: r.get::<_, i64>(0)? as u64,
                    at: r.get(1)?,
                    kind: r.get(2)?,
                    text: r.get(3)?,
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
