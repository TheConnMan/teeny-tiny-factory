use std::fmt;

use serde_json::{json, Value as V};
use sqlx::postgres::{PgListener, PgPoolOptions};
use sqlx::{PgPool, Postgres, Row, Transaction};
use tokio::sync::broadcast;

#[derive(Debug)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

fn err(msg: &str) -> Error {
    Error(msg.to_string())
}

fn db_err(e: sqlx::Error) -> Error {
    let _ = e;
    err("A storage operation failed.")
}

fn json_err(e: serde_json::Error) -> Error {
    let _ = e;
    err("A data conversion failed.")
}

const DDL: &str = r#"
CREATE TABLE IF NOT EXISTS control (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    settings JSONB NOT NULL,
    paused BOOLEAN NOT NULL DEFAULT FALSE
);
INSERT INTO control (id, settings, paused) VALUES (1, '{}'::jsonb, FALSE) ON CONFLICT (id) DO NOTHING;

CREATE TABLE IF NOT EXISTS tickets (
    number BIGINT PRIMARY KEY,
    status TEXT NOT NULL,
    current_run BIGINT NOT NULL DEFAULT 0,
    revision BIGINT NOT NULL DEFAULT 0,
    dismissed_revision BIGINT,
    ci TEXT NOT NULL DEFAULT 'not_run',
    data JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS runs (
    number BIGINT NOT NULL,
    run BIGINT NOT NULL,
    status TEXT NOT NULL,
    base TEXT,
    job TEXT,
    started_at BIGINT NOT NULL,
    ended_at BIGINT,
    cost_usd NUMERIC,
    result JSONB,
    PRIMARY KEY (number, run)
);
CREATE UNIQUE INDEX IF NOT EXISTS runs_one_running ON runs (number) WHERE status = 'running';

CREATE TABLE IF NOT EXISTS stages (
    number BIGINT NOT NULL,
    run BIGINT NOT NULL,
    stage TEXT NOT NULL,
    started_at BIGINT NOT NULL,
    PRIMARY KEY (number, run, stage)
);

CREATE TABLE IF NOT EXISTS timeline (
    id BIGSERIAL PRIMARY KEY,
    number BIGINT NOT NULL,
    run BIGINT NOT NULL,
    at BIGINT NOT NULL,
    text TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS timeline_number_id ON timeline (number, id);

CREATE TABLE IF NOT EXISTS events (
    key TEXT PRIMARY KEY,
    at BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS output (
    number BIGINT NOT NULL,
    seq BIGINT NOT NULL,
    run BIGINT NOT NULL,
    at BIGINT NOT NULL,
    kind TEXT NOT NULL,
    text TEXT NOT NULL,
    source_key TEXT NOT NULL,
    PRIMARY KEY (number, seq),
    UNIQUE (number, source_key)
);

CREATE TABLE IF NOT EXISTS sessions (
    sid TEXT PRIMARY KEY,
    login TEXT NOT NULL,
    csrf TEXT NOT NULL,
    expires BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS oauth_states (
    state TEXT PRIMARY KEY,
    expires BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS effects (
    key TEXT PRIMARY KEY,
    payload JSONB NOT NULL,
    receipt JSONB,
    at BIGINT NOT NULL
);
"#;

#[derive(Clone)]
pub struct Store {
    pool: PgPool,
}

impl Store {
    pub async fn connect(url: &str, defaults: V) -> Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(16)
            .connect(url)
            .await
            .map_err(db_err)?;

        let mut tx = pool.begin().await.map_err(db_err)?;
        sqlx::query("SELECT pg_advisory_xact_lock(727274001)")
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        sqlx::raw_sql(DDL).execute(&mut *tx).await.map_err(db_err)?;

        let defaults_text = serde_json::to_string(&defaults).map_err(json_err)?;
        sqlx::query(
            "UPDATE control SET settings = $1::jsonb WHERE id = 1 AND settings = '{}'::jsonb",
        )
        .bind(&defaults_text)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;

        Ok(Store { pool })
    }

    pub async fn settings(&self) -> Result<V> {
        sqlx::query_scalar("SELECT settings FROM control WHERE id = 1")
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)
    }

    pub async fn listen(&self, wakes: broadcast::Sender<()>) -> Result<()> {
        let mut listener = PgListener::connect_with(&self.pool).await.map_err(db_err)?;
        listener
            .listen_all(["ttf_state", "ttf_output"])
            .await
            .map_err(db_err)?;
        let _ = wakes.send(());
        loop {
            match listener.recv().await {
                Ok(_) => {
                    let _ = wakes.send(());
                }
                Err(_) => {
                    let _ = wakes.send(());
                    if let Ok(mut l) = PgListener::connect_with(&self.pool).await {
                        if l.listen_all(["ttf_state", "ttf_output"]).await.is_ok() {
                            listener = l;
                            let _ = wakes.send(());
                            continue;
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                }
            }
        }
    }

    async fn notify(tx: &mut Transaction<'_, Postgres>, channel: &str) -> Result<()> {
        let sql = match channel {
            "ttf_output" => "SELECT pg_notify('ttf_output', '')",
            _ => "SELECT pg_notify('ttf_state', '')",
        };
        sqlx::query(sql).execute(&mut **tx).await.map_err(db_err)?;
        Ok(())
    }

    async fn session_login(
        tx: &mut Transaction<'_, Postgres>,
        sid: &str,
        now: i64,
    ) -> Result<Option<(String, String)>> {
        let row = sqlx::query("SELECT login, csrf FROM sessions WHERE sid = $1 AND expires > $2")
            .bind(sid)
            .bind(now)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_err)?;
        match row {
            Some(r) => {
                let login: String = r.try_get("login").map_err(db_err)?;
                let csrf: String = r.try_get("csrf").map_err(db_err)?;
                Ok(Some((login, csrf)))
            }
            None => Ok(None),
        }
    }

    pub async fn call(&self, op: &'static str, args: V) -> Result<V> {
        let now: i64 = sqlx::query_scalar("SELECT EXTRACT(EPOCH FROM now())::bigint")
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?;

        match op {
            "session" => {
                let sid = args.get("sid").and_then(|v| v.as_str()).unwrap_or("");
                if sid.is_empty() {
                    return Ok(V::Null);
                }
                let mut tx = self.pool.begin().await.map_err(db_err)?;
                let s = Self::session_login(&mut tx, sid, now).await?;
                tx.commit().await.map_err(db_err)?;
                match s {
                    Some((login, csrf)) => Ok(json!({"login": login, "csrf": csrf})),
                    None => Ok(V::Null),
                }
            }
            "login" => {
                let sid = args.get("sid").and_then(|v| v.as_str()).unwrap_or("");
                let login = args.get("login").and_then(|v| v.as_str()).unwrap_or("");
                let csrf = args.get("csrf").and_then(|v| v.as_str()).unwrap_or("");
                let expires = args
                    .get("expires")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(now + 86400);
                let mut tx = self.pool.begin().await.map_err(db_err)?;
                sqlx::query(
                    "INSERT INTO sessions (sid, login, csrf, expires) VALUES ($1,$2,$3,$4)
                     ON CONFLICT (sid) DO UPDATE SET login = EXCLUDED.login, csrf = EXCLUDED.csrf, expires = EXCLUDED.expires",
                )
                .bind(sid)
                .bind(login)
                .bind(csrf)
                .bind(expires)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
                Self::notify(&mut tx, "ttf_state").await?;
                tx.commit().await.map_err(db_err)?;
                Ok(json!({"ok": true}))
            }
            "logout" => {
                let sid = args.get("sid").and_then(|v| v.as_str()).unwrap_or("");
                let mut tx = self.pool.begin().await.map_err(db_err)?;
                sqlx::query("DELETE FROM sessions WHERE sid = $1")
                    .bind(sid)
                    .execute(&mut *tx)
                    .await
                    .map_err(db_err)?;
                Self::notify(&mut tx, "ttf_state").await?;
                tx.commit().await.map_err(db_err)?;
                Ok(json!({"ok": true}))
            }
            "oauth_put" => {
                let state = args.get("state").and_then(|v| v.as_str()).unwrap_or("");
                let expires = args
                    .get("expires")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(now + 600);
                let mut tx = self.pool.begin().await.map_err(db_err)?;
                sqlx::query(
                    "INSERT INTO oauth_states (state, expires) VALUES ($1,$2)
                     ON CONFLICT (state) DO UPDATE SET expires = EXCLUDED.expires",
                )
                .bind(state)
                .bind(expires)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
                Self::notify(&mut tx, "ttf_state").await?;
                tx.commit().await.map_err(db_err)?;
                Ok(json!({"ok": true}))
            }
            "oauth_take" => {
                let state = args.get("state").and_then(|v| v.as_str()).unwrap_or("");
                let mut tx = self.pool.begin().await.map_err(db_err)?;
                let row = sqlx::query(
                    "DELETE FROM oauth_states WHERE state = $1 AND expires > $2 RETURNING state",
                )
                .bind(state)
                .bind(now)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_err)?;
                Self::notify(&mut tx, "ttf_state").await?;
                tx.commit().await.map_err(db_err)?;
                Ok(json!(row.is_some()))
            }
            "oauth_allowed" => {
                let login = args.get("login").and_then(|v| v.as_str()).unwrap_or("");
                let mut tx = self.pool.begin().await.map_err(db_err)?;
                let settings: V = sqlx::query_scalar("SELECT settings FROM control WHERE id = 1")
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db_err)?;
                tx.commit().await.map_err(db_err)?;
                let allowed = settings
                    .get("people")
                    .and_then(|p| p.as_array())
                    .map(|arr| {
                        arr.iter().any(|p| {
                            p.get("github")
                                .and_then(|g| g.as_str())
                                .map(|g| g.eq_ignore_ascii_case(login))
                                .unwrap_or(false)
                        })
                    })
                    .unwrap_or(false);
                Ok(json!(allowed))
            }
            "settings" => {
                let sid = args.get("sid").and_then(|v| v.as_str()).unwrap_or("");
                let mut tx = self.pool.begin().await.map_err(db_err)?;
                if Self::session_login(&mut tx, sid, now).await?.is_none() {
                    tx.rollback().await.map_err(db_err)?;
                    return Err(err("The session is not valid."));
                }
                let settings: V = sqlx::query_scalar("SELECT settings FROM control WHERE id = 1")
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db_err)?;
                tx.commit().await.map_err(db_err)?;
                Ok(settings)
            }
            "state" => {
                let sid = args.get("sid").and_then(|v| v.as_str()).unwrap_or("");
                let mut tx = self.pool.begin().await.map_err(db_err)?;
                let s = Self::session_login(&mut tx, sid, now).await?;
                let Some((login, _csrf)) = s else {
                    tx.rollback().await.map_err(db_err)?;
                    return Err(err("The session is not valid."));
                };
                let state = self.build_state(&mut tx, &login, now).await?;
                tx.commit().await.map_err(db_err)?;
                Ok(state)
            }
            "output" => {
                let sid = args.get("sid").and_then(|v| v.as_str()).unwrap_or("");
                let ticket = args.get("ticket").and_then(|v| v.as_i64()).unwrap_or(0);
                let after = args.get("after").and_then(|v| v.as_i64()).unwrap_or(0);
                let mut tx = self.pool.begin().await.map_err(db_err)?;
                if Self::session_login(&mut tx, sid, now).await?.is_none() {
                    tx.rollback().await.map_err(db_err)?;
                    return Err(err("The session is not valid."));
                }
                let rows = sqlx::query(
                    "SELECT seq, at, kind, text FROM output WHERE number = $1 AND seq > $2 ORDER BY seq ASC LIMIT 256",
                )
                .bind(ticket)
                .bind(after)
                .fetch_all(&mut *tx)
                .await
                .map_err(db_err)?;
                let mut lines = Vec::new();
                let mut last = after;
                for r in rows {
                    let seq: i64 = r.try_get("seq").map_err(db_err)?;
                    let at: i64 = r.try_get("at").map_err(db_err)?;
                    let kind: String = r.try_get("kind").map_err(db_err)?;
                    let text: String = r.try_get("text").map_err(db_err)?;
                    last = seq;
                    lines.push(json!({"seq": seq, "at": at, "kind": kind, "text": text}));
                }
                tx.commit().await.map_err(db_err)?;
                Ok(json!({"lines": lines, "next": last}))
            }
            "stop" | "retry" | "dismiss" | "run_ci" => self.web_ticket_op(op, &args, now).await,
            "pause" | "resume" => self.web_pause_op(op, &args, now).await,
            "save_settings" => self.web_save_settings(&args, now).await,
            _ => Err(err("The operation is not supported.")),
        }
    }

    async fn require_session_csrf(
        tx: &mut Transaction<'_, Postgres>,
        sid: &str,
        csrf: &str,
        now: i64,
    ) -> Result<String> {
        let Some((login, real_csrf)) = Self::session_login(tx, sid, now).await? else {
            return Err(err("The session is not valid."));
        };
        if real_csrf != csrf {
            return Err(err("The request could not be verified."));
        }
        Ok(login)
    }

    async fn web_pause_op(&self, op: &str, args: &V, now: i64) -> Result<V> {
        let sid = args.get("sid").and_then(|v| v.as_str()).unwrap_or("");
        let csrf = args.get("csrf").and_then(|v| v.as_str()).unwrap_or("");
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        Self::require_session_csrf(&mut tx, sid, csrf, now).await?;
        let paused = op == "pause";
        sqlx::query("UPDATE control SET paused = $1 WHERE id = 1")
            .bind(paused)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        Self::notify(&mut tx, "ttf_state").await?;
        tx.commit().await.map_err(db_err)?;
        Ok(json!({"ok": true}))
    }

    async fn web_save_settings(&self, args: &V, now: i64) -> Result<V> {
        let sid = args.get("sid").and_then(|v| v.as_str()).unwrap_or("");
        let csrf = args.get("csrf").and_then(|v| v.as_str()).unwrap_or("");
        let incoming = args.get("settings").cloned().unwrap_or(V::Null);
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let login = Self::require_session_csrf(&mut tx, sid, csrf, now).await?;
        let current: V = sqlx::query_scalar("SELECT settings FROM control WHERE id = 1 FOR UPDATE")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;

        let allowed = current
            .get("people")
            .and_then(|p| p.as_array())
            .map(|arr| {
                arr.iter().any(|p| {
                    p.get("github")
                        .and_then(|g| g.as_str())
                        .map(|g| g.eq_ignore_ascii_case(&login))
                        .unwrap_or(false)
                })
            })
            .unwrap_or(false);
        if !allowed {
            tx.rollback().await.map_err(db_err)?;
            return Err(err("The session is not permitted to change settings."));
        }

        let mut fields = serde_json::Map::new();
        let cur_repo = current.get("repo").and_then(|v| v.as_str()).unwrap_or("");
        let new_repo = incoming
            .get("repo")
            .and_then(|v| v.as_str())
            .unwrap_or(cur_repo);
        if !cur_repo.is_empty() && new_repo != cur_repo {
            fields.insert(
                "repo".to_string(),
                json!("The repository cannot be changed here."),
            );
        }

        let spend = incoming
            .get("spend_limit_usd")
            .and_then(|v| v.as_f64())
            .unwrap_or(1.0);
        if !(spend.is_finite()) || spend <= 0.0 {
            fields.insert(
                "spend_limit_usd".to_string(),
                json!("The spending limit must be greater than zero."),
            );
        }

        let max_conc = incoming
            .get("max_concurrent")
            .and_then(|v| v.as_i64())
            .unwrap_or(1);
        if max_conc <= 0 {
            fields.insert(
                "max_concurrent".to_string(),
                json!("The concurrency must be a positive whole number."),
            );
        }

        if !fields.is_empty() {
            tx.rollback().await.map_err(db_err)?;
            return Ok(json!({
                "ok": false,
                "error": "Some settings could not be saved.",
                "fields": V::Object(fields),
            }));
        }

        let mut merged = current.clone();
        if let (Some(obj), Some(inc)) = (merged.as_object_mut(), incoming.as_object()) {
            for (k, v) in inc {
                obj.insert(k.clone(), v.clone());
            }
        }
        let text = serde_json::to_string(&merged).map_err(json_err)?;
        sqlx::query("UPDATE control SET settings = $1::jsonb WHERE id = 1")
            .bind(&text)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        Self::notify(&mut tx, "ttf_state").await?;
        tx.commit().await.map_err(db_err)?;
        Ok(json!({"ok": true}))
    }

    async fn web_ticket_op(&self, op: &str, args: &V, now: i64) -> Result<V> {
        let sid = args.get("sid").and_then(|v| v.as_str()).unwrap_or("");
        let csrf = args.get("csrf").and_then(|v| v.as_str()).unwrap_or("");
        let ticket = args.get("ticket").and_then(|v| v.as_i64()).unwrap_or(0);
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let login = Self::require_session_csrf(&mut tx, sid, csrf, now).await?;

        let row = sqlx::query(
            "SELECT number, status, current_run, revision, dismissed_revision, ci, data FROM tickets WHERE number = $1 FOR UPDATE",
        )
        .bind(ticket)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(row) = row else {
            tx.rollback().await.map_err(db_err)?;
            return Ok(json!({
                "ok": false,
                "error": "The ticket could not be found.",
                "fields": {},
            }));
        };
        let status: String = row.try_get("status").map_err(db_err)?;
        let revision: i64 = row.try_get("revision").map_err(db_err)?;
        let current_run: i64 = row.try_get("current_run").map_err(db_err)?;
        let _dismissed_revision: Option<i64> = row.try_get("dismissed_revision").map_err(db_err)?;

        let mut reject: Option<(&str, &str)> = None;
        match op {
            "stop" => {
                if status != "queued" && status != "running" {
                    reject = Some(("ticket", "This ticket cannot be stopped now."));
                } else if status == "running" {
                    let result: Option<Option<V>> = sqlx::query_scalar(
                        "SELECT result FROM runs WHERE number = $1 AND run = $2 FOR UPDATE",
                    )
                    .bind(ticket)
                    .bind(current_run)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db_err)?;
                    let publishing = result
                        .as_ref()
                        .and_then(|v| v.as_ref())
                        .and_then(|r| r.get("publishing"))
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    if publishing {
                        reject = Some((
                            "ticket",
                            "This ticket cannot be stopped while a pull request is being published.",
                        ));
                    }
                }
            }
            "retry" => {
                if !matches!(status.as_str(), "failed" | "stopped" | "no_pr") {
                    reject = Some(("ticket", "This ticket cannot be retried now."));
                }
            }
            "dismiss" => {
                if !matches!(status.as_str(), "question" | "failed" | "no_pr" | "pr_open") {
                    reject = Some(("ticket", "This ticket cannot be dismissed now."));
                }
            }
            "run_ci" => {
                if status != "pr_open" {
                    reject = Some(("ticket", "This ticket has no open pull request."));
                } else {
                    let ci: String = row.try_get("ci").map_err(db_err)?;
                    if ci != "not_run" {
                        reject = Some(("ticket", "Continuous integration was already requested."));
                    } else {
                        let settings: V =
                            sqlx::query_scalar("SELECT settings FROM control WHERE id = 1")
                                .fetch_one(&mut *tx)
                                .await
                                .map_err(db_err)?;
                        let allowed = settings
                            .get("people")
                            .and_then(|p| p.as_array())
                            .map(|arr| {
                                arr.iter().any(|p| {
                                    p.get("github")
                                        .and_then(|g| g.as_str())
                                        .map(|g| g.eq_ignore_ascii_case(&login))
                                        .unwrap_or(false)
                                })
                            })
                            .unwrap_or(false);
                        if !allowed {
                            reject = Some((
                                "ticket",
                                "Continuous integration was not permitted for this account.",
                            ));
                        } else {
                            let data: V = row.try_get("data").map_err(db_err)?;
                            let pr_number =
                                data.get("pr_number").and_then(|v| v.as_i64()).unwrap_or(0);
                            let pr_head =
                                data.get("pr_head").and_then(|v| v.as_str()).unwrap_or("");
                            if pr_number <= 0 || pr_head.is_empty() {
                                reject = Some(("ticket", "This ticket has no open pull request."));
                            }
                        }
                    }
                }
            }
            _ => return Err(err("The operation is not supported.")),
        }

        if let Some((field, msg)) = reject {
            tx.rollback().await.map_err(db_err)?;
            let mut fields = serde_json::Map::new();
            fields.insert(field.to_string(), json!(msg));
            return Ok(json!({
                "ok": false,
                "error": msg,
                "fields": V::Object(fields),
            }));
        }

        match op {
            "stop" => {
                sqlx::query(
                    "UPDATE tickets SET status = 'stopped', updated_at = $2 WHERE number = $1",
                )
                .bind(ticket)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
                sqlx::query(
                    "UPDATE runs SET status = 'stopped', ended_at = $3 WHERE number = $1 AND run = $2 AND status = 'running'",
                )
                .bind(ticket)
                .bind(current_run)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
                let run_job: Option<String> =
                    sqlx::query_scalar("SELECT job FROM runs WHERE number = $1 AND run = $2")
                        .bind(ticket)
                        .bind(current_run)
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(db_err)?;
                let job = run_job
                    .filter(|j| !j.is_empty())
                    .unwrap_or_else(|| format!("ttf-{ticket}-{current_run}"));
                let ekey = format!("cleanup:{ticket}:{current_run}");
                let payload = json!({"number": ticket, "run": current_run, "job": job});
                let pt = serde_json::to_string(&payload).map_err(json_err)?;
                sqlx::query(
                    "INSERT INTO effects (key, payload, receipt, at) VALUES ($1,$2::jsonb,NULL,$3) ON CONFLICT (key) DO NOTHING",
                )
                .bind(&ekey)
                .bind(&pt)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            }
            "retry" => {
                sqlx::query(
                    "UPDATE tickets SET status = 'queued', dismissed_revision = NULL, ci = 'not_run', data = data - 'ci_requested_by' - 'ci_pr_number' - 'ci_pr_head', updated_at = $2 WHERE number = $1",
                )
                .bind(ticket)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            }
            "dismiss" => {
                sqlx::query(
                    "UPDATE tickets SET dismissed_revision = $2, updated_at = $3 WHERE number = $1",
                )
                .bind(ticket)
                .bind(revision)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            }
            "run_ci" => {
                let data: V = row.try_get("data").map_err(db_err)?;
                let binding = json!({
                    "ci_requested_by": login,
                    "ci_pr_number": data.get("pr_number").cloned().unwrap_or(V::Null),
                    "ci_pr_head": data.get("pr_head").cloned().unwrap_or(V::Null),
                });
                let bt = serde_json::to_string(&binding).map_err(json_err)?;
                sqlx::query("UPDATE tickets SET ci = 'requested', data = data || $3::jsonb, updated_at = $2 WHERE number = $1")
                    .bind(ticket)
                    .bind(now)
                    .bind(&bt)
                    .execute(&mut *tx)
                    .await
                    .map_err(db_err)?;
            }
            _ => {}
        }

        let timeline_text = match op {
            "stop" => "Stopped by you. No pull request was opened.",
            "retry" => "Retry queued by you.",
            "dismiss" => "Cleared by you.",
            "run_ci" => "CI requested by you.",
            _ => "Ticket updated.",
        };
        sqlx::query("INSERT INTO timeline (number, run, at, text) VALUES ($1,$2,$3,$4)")
            .bind(ticket)
            .bind(current_run)
            .bind(now)
            .bind(timeline_text)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;

        Self::notify(&mut tx, "ttf_state").await?;
        tx.commit().await.map_err(db_err)?;
        Ok(json!({"ok": true}))
    }

    async fn build_state(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        login: &str,
        now: i64,
    ) -> Result<V> {
        let row = sqlx::query("SELECT settings, paused FROM control WHERE id = 1")
            .fetch_one(&mut **tx)
            .await
            .map_err(db_err)?;
        let settings: V = row.try_get("settings").map_err(db_err)?;
        let paused: bool = row.try_get("paused").map_err(db_err)?;
        let repo = settings
            .get("repo")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let ticket_rows = sqlx::query(
            "SELECT number, status, current_run, revision, dismissed_revision, ci, data, created_at, updated_at FROM tickets ORDER BY updated_at DESC, number DESC",
        )
        .fetch_all(&mut **tx)
        .await
        .map_err(db_err)?;

        let mut tickets = Vec::new();
        for tr in ticket_rows {
            let number: i64 = tr.try_get("number").map_err(db_err)?;
            let status: String = tr.try_get("status").map_err(db_err)?;
            let current_run: i64 = tr.try_get("current_run").map_err(db_err)?;
            let revision: i64 = tr.try_get("revision").map_err(db_err)?;
            let dismissed_revision: Option<i64> =
                tr.try_get("dismissed_revision").map_err(db_err)?;
            let ci: String = tr.try_get("ci").map_err(db_err)?;
            let data: V = tr.try_get("data").map_err(db_err)?;
            let created_at: i64 = tr.try_get("created_at").map_err(db_err)?;
            let updated_at: i64 = tr.try_get("updated_at").map_err(db_err)?;

            let run_row = sqlx::query(
                "SELECT run, status, started_at, ended_at, result FROM runs WHERE number = $1 ORDER BY run DESC LIMIT 1",
            )
            .bind(number)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_err)?;

            let (run_num, run_status, started_at, ended_at, unfinished, result) = match run_row {
                Some(rr) => {
                    let rn: i64 = rr.try_get("run").map_err(db_err)?;
                    let rs: String = rr.try_get("status").map_err(db_err)?;
                    let sa: i64 = rr.try_get("started_at").map_err(db_err)?;
                    let ea: Option<i64> = rr.try_get("ended_at").map_err(db_err)?;
                    let res: Option<V> = rr.try_get("result").map_err(db_err)?;
                    (
                        rn,
                        rs,
                        sa,
                        ea.unwrap_or(0),
                        res.as_ref()
                            .and_then(|r| r.get("unfinished"))
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false),
                        res.unwrap_or(V::Null),
                    )
                }
                None => (0, String::new(), 0, 0, false, V::Null),
            };

            let cost: Option<f64> =
                sqlx::query_scalar("SELECT SUM(cost_usd)::float8 FROM runs WHERE number = $1")
                    .bind(number)
                    .fetch_one(&mut **tx)
                    .await
                    .map_err(db_err)?;

            let stage_rows = sqlx::query(
                "SELECT stage, started_at FROM stages WHERE number = $1 AND run = $2 ORDER BY CASE stage WHEN 'planning' THEN 0 WHEN 'working' THEN 1 WHEN 'checking' THEN 2 ELSE 3 END, started_at ASC",
            )
            .bind(number)
            .bind(current_run)
            .fetch_all(&mut **tx)
            .await
            .map_err(db_err)?;
            let mut stages = Vec::new();
            for sr in stage_rows {
                let st: String = sr.try_get("stage").map_err(db_err)?;
                let sa: i64 = sr.try_get("started_at").map_err(db_err)?;
                stages.push(json!({"stage": st, "started_at": sa}));
            }

            let tl_rows =
                sqlx::query("SELECT at, text FROM timeline WHERE number = $1 ORDER BY id ASC")
                    .bind(number)
                    .fetch_all(&mut **tx)
                    .await
                    .map_err(db_err)?;
            let mut timeline = Vec::new();
            for t in tl_rows {
                let at: i64 = t.try_get("at").map_err(db_err)?;
                let text: String = t.try_get("text").map_err(db_err)?;
                timeline.push(json!({"at": at, "text": text}));
            }

            let get_str = |k: &str| -> String {
                data.get(k)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            };
            let get_arr = |k: &str| -> Vec<V> {
                data.get(k)
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default()
            };

            let dismissed = dismissed_revision.map(|dr| dr >= revision).unwrap_or(false);

            let group = if dismissed {
                "done"
            } else if status == "question"
                || status == "failed"
                || status == "no_pr"
                || status == "pr_open"
            {
                "needs"
            } else if status == "queued" || status == "running" {
                "working"
            } else {
                "done"
            };

            let pr_number = data.get("pr_number").and_then(|v| v.as_i64()).unwrap_or(0);
            let pr_url = get_str("pr_url");
            let ticket_url = get_str("ticket_url");
            let thread_url = get_str("thread_url");
            let title = get_str("title");

            let ci_effective = if pr_number == 0 {
                "none"
            } else if ci == "allowed" {
                "allowed"
            } else if ci == "requested" {
                "requested"
            } else {
                "not_run"
            };
            let can_run_ci = status == "pr_open" && pr_number > 0 && ci == "not_run";

            let can_stop = status == "queued" || status == "running";
            let can_retry = status == "failed" || status == "stopped" || status == "no_pr";
            let can_dismiss = group == "needs";

            let next = match status.as_str() {
                "question" => json!({
                    "text": "A question is waiting for an answer.",
                    "action": "answer",
                    "url": thread_url,
                }),
                "failed" => json!({
                    "text": "The run failed and can be retried.",
                    "action": "retry",
                    "url": ticket_url,
                }),
                "no_pr" => json!({
                    "text": "No pull request was created; retry or review.",
                    "action": "retry",
                    "url": ticket_url,
                }),
                "pr_open" => json!({
                    "text": "A pull request is open for review.",
                    "action": "review",
                    "url": pr_url,
                }),
                _ => json!({
                    "text": "No action is needed.",
                    "action": "none",
                    "url": "",
                }),
            };

            tickets.push(json!({
                "number": number,
                "title": title,
                "group": group,
                "status": status,
                "run": run_num,
                "updated_at": updated_at,
                "started_at": if started_at > 0 { Some(started_at) } else { None },
                "created_at": created_at,
                "ended_at": ended_at,
                "cost_usd": cost,
                "ticket_url": ticket_url,
                "pr_url": pr_url,
                "thread_url": thread_url,
                "pr_number": pr_number,
                "unfinished": unfinished
                    || data
                        .get("unfinished")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                "summary": get_str("summary"),
                "question": get_str("question"),
                "recommendation": get_str("recommendation"),
                "evidence": get_str("evidence"),
                "failure": get_str("failure"),
                "plan": get_str("plan"),
                "tested": get_arr("tested"),
                "untested": get_arr("untested"),
                "decisions": get_arr("decisions"),
                "models": get_arr("models"),
                "timeline": timeline,
                "stages": stages,
                "can_stop": can_stop,
                "can_retry": can_retry,
                "can_dismiss": can_dismiss,
                "ci": ci_effective,
                "can_run_ci": can_run_ci,
                "next": next,
                "_run_status": run_status,
                "_result": result,
            }));
        }

        Ok(json!({
            "me": login,
            "repo": repo,
            "paused": paused,
            "now": now,
            "tickets": tickets,
        }))
    }

    pub async fn ingest(&self, key: &str, number: i64, change: V) -> Result<bool> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let now: i64 = sqlx::query_scalar("SELECT EXTRACT(EPOCH FROM now())::bigint")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;

        let inserted = sqlx::query(
            "INSERT INTO events (key, at) VALUES ($1, $2) ON CONFLICT (key) DO NOTHING RETURNING key",
        )
        .bind(key)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        if inserted.is_none() {
            tx.commit().await.map_err(db_err)?;
            return Ok(false);
        }

        let op = change.get("op").and_then(|v| v.as_str()).unwrap_or("");
        let existing = sqlx::query(
            "SELECT number, status, current_run, revision, dismissed_revision, data FROM tickets WHERE number = $1 FOR UPDATE",
        )
        .bind(number)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;

        let data_opt = change.get("data").cloned();
        let text_opt = change
            .get("text")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| match op {
                "queue" => Some("Ticket queued.".to_string()),
                "rerun" => Some("Ticket queued again.".to_string()),
                "stop" => Some("Ticket stopped.".to_string()),
                "closed" => Some("Ticket closed.".to_string()),
                "merged" => Some("Pull request merged.".to_string()),
                _ => None,
            });

        if existing.is_none() {
            let data = data_opt.clone().unwrap_or_else(|| json!({}));
            let status = match op {
                "closed" | "merged" => "stopped",
                _ => "queued",
            };
            let data_text = serde_json::to_string(&data).map_err(json_err)?;
            sqlx::query(
                "INSERT INTO tickets (number, status, current_run, revision, ci, data, created_at, updated_at) VALUES ($1,$2,0,0,'not_run',$3::jsonb,$4,$4)",
            )
            .bind(number)
            .bind(status)
            .bind(&data_text)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
            if let Some(text) = text_opt {
                sqlx::query("INSERT INTO timeline (number, run, at, text) VALUES ($1,0,$2,$3)")
                    .bind(number)
                    .bind(now)
                    .bind(text)
                    .execute(&mut *tx)
                    .await
                    .map_err(db_err)?;
            }
            Self::notify(&mut tx, "ttf_state").await?;
            tx.commit().await.map_err(db_err)?;
            return Ok(true);
        }

        let Some(row) = existing else {
            tx.commit().await.map_err(db_err)?;
            return Ok(true);
        };
        let status: String = row.try_get("status").map_err(db_err)?;
        let current_run: i64 = row.try_get("current_run").map_err(db_err)?;
        let revision: i64 = row.try_get("revision").map_err(db_err)?;
        let dismissed_revision: Option<i64> = row.try_get("dismissed_revision").map_err(db_err)?;
        let old_data: V = row.try_get("data").map_err(db_err)?;

        if matches!(op, "stop" | "closed") && status == "running" {
            let result: Option<Option<V>> = sqlx::query_scalar(
                "SELECT result FROM runs WHERE number = $1 AND run = $2 FOR UPDATE",
            )
            .bind(number)
            .bind(current_run)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
            let publishing = result
                .as_ref()
                .and_then(|v| v.as_ref())
                .and_then(|r| r.get("publishing"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if publishing {
                tx.rollback().await.map_err(db_err)?;
                return Ok(false);
            }
        }

        let mut new_data = old_data.clone();
        if let (Some(obj), Some(inc)) = (
            new_data.as_object_mut(),
            data_opt.as_ref().and_then(|v| v.as_object()),
        ) {
            for (k, v) in inc {
                obj.insert(k.clone(), v.clone());
            }
        }

        let meaningful = data_opt.is_some();
        let new_revision = if meaningful { revision + 1 } else { revision };
        let revival_op = matches!(op, "queue" | "refresh" | "rerun");
        let new_dismissed = if meaningful
            && (revival_op && dismissed_revision.is_some()
                || dismissed_revision.map(|dr| dr >= revision).unwrap_or(false))
        {
            None
        } else {
            dismissed_revision
        };

        let mut new_status = status.clone();
        let mut fence_running = false;

        match op {
            "queue" | "refresh" => {
                if status != "queued" && status != "running" {
                    new_status = "queued".to_string();
                }
            }
            "rerun" => {
                if status == "queued" || status == "running" {
                    // already live
                } else {
                    new_status = "queued".to_string();
                    if let Some(obj) = new_data.as_object_mut() {
                        obj.insert("rerun".to_string(), json!(true));
                    }
                }
            }
            "stop" => {
                if status == "running" {
                    fence_running = true;
                }
                new_status = "stopped".to_string();
            }
            "closed" => {
                if status == "running" {
                    fence_running = true;
                }
                new_status = "stopped".to_string();
            }
            "merged" => {
                if status == "running" {
                    fence_running = true;
                }
                new_status = "merged".to_string();
            }
            "info" => {
                let info_run = data_opt
                    .as_ref()
                    .and_then(|d| d.get("run"))
                    .and_then(|v| v.as_i64());
                let has_pr = data_opt
                    .as_ref()
                    .and_then(|d| d.get("pr_number"))
                    .and_then(|v| v.as_i64())
                    .map(|n| n > 0)
                    .unwrap_or(false);
                if has_pr
                    && info_run.map(|r| r == current_run).unwrap_or(true)
                    && matches!(status.as_str(), "failed" | "pr_open")
                {
                    new_status = "pr_open".to_string();
                }
            }
            _ => {}
        }

        if fence_running {
            let run_job: Option<String> =
                sqlx::query_scalar("SELECT job FROM runs WHERE number = $1 AND run = $2")
                    .bind(number)
                    .bind(current_run)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db_err)?;
            let job = run_job
                .filter(|j| !j.is_empty())
                .unwrap_or_else(|| format!("ttf-{number}-{current_run}"));
            let key = format!("cleanup:{number}:{current_run}");
            let payload = json!({"number": number, "run": current_run, "job": job});
            let pt = serde_json::to_string(&payload).map_err(json_err)?;
            sqlx::query(
                "INSERT INTO effects (key, payload, receipt, at) VALUES ($1,$2::jsonb,NULL,$3) ON CONFLICT (key) DO NOTHING",
            )
            .bind(&key)
            .bind(&pt)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
            sqlx::query(
                "UPDATE runs SET status = 'stopped', ended_at = $3 WHERE number = $1 AND run = $2 AND status = 'running'",
            )
            .bind(number)
            .bind(current_run)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }

        let data_text = serde_json::to_string(&new_data).map_err(json_err)?;
        sqlx::query(
            "UPDATE tickets SET status = $2, revision = $3, dismissed_revision = $4, data = $5::jsonb, updated_at = $6 WHERE number = $1",
        )
        .bind(number)
        .bind(&new_status)
        .bind(new_revision)
        .bind(new_dismissed)
        .bind(&data_text)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;

        if let Some(text) = text_opt {
            sqlx::query("INSERT INTO timeline (number, run, at, text) VALUES ($1,$2,$3,$4)")
                .bind(number)
                .bind(current_run)
                .bind(now)
                .bind(text)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
        }

        Self::notify(&mut tx, "ttf_state").await?;
        tx.commit().await.map_err(db_err)?;
        Ok(true)
    }

    pub async fn claim(&self) -> Result<Option<V>> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let ctl = sqlx::query("SELECT paused, settings FROM control WHERE id = 1 FOR UPDATE")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;
        let paused: bool = ctl.try_get("paused").map_err(db_err)?;
        let settings: V = ctl.try_get("settings").map_err(db_err)?;
        if paused {
            tx.commit().await.map_err(db_err)?;
            return Ok(None);
        }
        let max_concurrent = settings
            .get("max_concurrent")
            .and_then(|v| v.as_i64())
            .filter(|v| *v > 0)
            .unwrap_or(1);

        let running: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runs WHERE status = 'running'")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;
        if running >= max_concurrent {
            tx.commit().await.map_err(db_err)?;
            return Ok(None);
        }

        let cand = sqlx::query(
            "SELECT number, current_run, data FROM tickets WHERE status = 'queued' ORDER BY updated_at ASC, number ASC FOR UPDATE SKIP LOCKED LIMIT 1",
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(cand) = cand else {
            tx.commit().await.map_err(db_err)?;
            return Ok(None);
        };

        let number: i64 = cand.try_get("number").map_err(db_err)?;
        let current_run: i64 = cand.try_get("current_run").map_err(db_err)?;
        let data: V = cand.try_get("data").map_err(db_err)?;
        let run = current_run + 1;
        let job = format!("ttf-{number}-{run}");
        let base: Option<String> = None;
        let now: i64 = sqlx::query_scalar("SELECT EXTRACT(EPOCH FROM now())::bigint")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;

        sqlx::query(
            "UPDATE tickets SET status = 'running', current_run = $2, ci = 'not_run', data = data - 'ci_requested_by' - 'ci_pr_number' - 'ci_pr_head', updated_at = $3 WHERE number = $1",
        )
        .bind(number)
        .bind(run)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;

        sqlx::query(
            "INSERT INTO runs (number, run, status, base, job, started_at) VALUES ($1,$2,'running',$3,$4,$5)",
        )
        .bind(number)
        .bind(run)
        .bind(&base)
        .bind(&job)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;

        sqlx::query("DELETE FROM stages WHERE number = $1 AND run = $2")
            .bind(number)
            .bind(run)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;

        sqlx::query("INSERT INTO timeline (number, run, at, text) VALUES ($1,$2,$3,$4)")
            .bind(number)
            .bind(run)
            .bind(now)
            .bind(format!("Started run {run}."))
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;

        Self::notify(&mut tx, "ttf_state").await?;
        tx.commit().await.map_err(db_err)?;

        Ok(Some(json!({
            "number": number,
            "run": run,
            "job": job,
            "base": base,
            "data": data,
        })))
    }

    pub async fn advance(&self, number: i64, run: i64, key: &str, change: V) -> Result<bool> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let now: i64 = sqlx::query_scalar("SELECT EXTRACT(EPOCH FROM now())::bigint")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;

        let row = sqlx::query(
            "SELECT status, current_run, ci, data FROM tickets WHERE number = $1 FOR UPDATE",
        )
        .bind(number)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(row) = row else {
            tx.commit().await.map_err(db_err)?;
            return Ok(false);
        };
        let status: String = row.try_get("status").map_err(db_err)?;
        let current_run: i64 = row.try_get("current_run").map_err(db_err)?;
        let ci: String = row.try_get("ci").map_err(db_err)?;
        let data: V = row.try_get("data").map_err(db_err)?;

        let op = change.get("op").and_then(|v| v.as_str()).unwrap_or("");

        let new_status_peek = change.get("status").and_then(|v| v.as_str()).unwrap_or("");
        let expected_ok = match op {
            "base" => current_run == run && status == "running",
            "stage" => current_run == run && status == "running",
            "finish" => {
                current_run == run
                    && (status == "running"
                        || (status == "pr_open" && new_status_peek == "pr_open"))
            }
            "info" => {
                current_run == run && matches!(status.as_str(), "running" | "failed" | "pr_open")
            }
            "ci_allowed" => current_run == run && status == "pr_open" && ci == "requested",
            _ => false,
        };
        if !expected_ok {
            tx.commit().await.map_err(db_err)?;
            return Ok(false);
        }

        let mut stage_ts = now;
        if op == "stage" {
            let stage = change.get("stage").and_then(|v| v.as_str()).unwrap_or("");
            let rank = |s: &str| match s {
                "planning" => 0,
                "working" => 1,
                "checking" => 2,
                _ => 3,
            };
            let rows =
                sqlx::query("SELECT stage, started_at FROM stages WHERE number = $1 AND run = $2")
                    .bind(number)
                    .bind(run)
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(db_err)?;
            let mut backwards = false;
            for r in &rows {
                let existing: String = r.try_get("stage").map_err(db_err)?;
                let at: i64 = r.try_get("started_at").map_err(db_err)?;
                if at > stage_ts {
                    stage_ts = at;
                }
                if rank(&existing) >= rank(stage) && rank(stage) < 3 {
                    backwards = true;
                }
            }
            if backwards {
                tx.commit().await.map_err(db_err)?;
                return Ok(false);
            }
        }

        if op == "ci_allowed" {
            if let Some(want) = change.get("pr_number").and_then(|v| v.as_i64()) {
                let bound = data
                    .get("ci_pr_number")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
                if bound != 0 && bound != want {
                    tx.commit().await.map_err(db_err)?;
                    return Ok(false);
                }
            }
            if let Some(want) = change.get("pr_head").and_then(|v| v.as_str()) {
                let bound = data
                    .get("ci_pr_head")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if !bound.is_empty() && bound != want {
                    tx.commit().await.map_err(db_err)?;
                    return Ok(false);
                }
            }
        }

        let inserted = sqlx::query(
            "INSERT INTO events (key, at) VALUES ($1, $2) ON CONFLICT (key) DO NOTHING RETURNING key",
        )
        .bind(key)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        if inserted.is_none() {
            if op == "base" {
                let base = change.get("base").and_then(|v| v.as_str()).unwrap_or("");
                if !base.is_empty() {
                    sqlx::query("UPDATE runs SET base = $3 WHERE number = $1 AND run = $2 AND (base IS NULL OR base = '')")
                        .bind(number)
                        .bind(run)
                        .bind(base)
                        .execute(&mut *tx)
                        .await
                        .map_err(db_err)?;
                }
            }
            tx.commit().await.map_err(db_err)?;
            return Ok(false);
        }

        match op {
            "base" => {
                let base = change.get("base").and_then(|v| v.as_str()).unwrap_or("");
                sqlx::query("UPDATE runs SET base = $3 WHERE number = $1 AND run = $2 AND (base IS NULL OR base = '')")
                    .bind(number)
                    .bind(run)
                    .bind(base)
                    .execute(&mut *tx)
                    .await
                    .map_err(db_err)?;
            }
            "stage" => {
                let stage = change.get("stage").and_then(|v| v.as_str()).unwrap_or("");
                sqlx::query(
                    "INSERT INTO stages (number, run, stage, started_at) VALUES ($1,$2,$3,$4) ON CONFLICT (number, run, stage) DO NOTHING",
                )
                .bind(number)
                .bind(run)
                .bind(stage)
                .bind(stage_ts)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            }
            "finish" => {
                let new_status = change
                    .get("status")
                    .and_then(|v| v.as_str())
                    .unwrap_or("failed");
                let result = change.get("data").cloned().unwrap_or_else(|| json!({}));
                let cost = result.get("cost_usd").and_then(|v| v.as_f64());
                let result_text = serde_json::to_string(&result).map_err(json_err)?;
                sqlx::query(
                    "UPDATE runs SET status = $3, ended_at = $4, cost_usd = $5, result = $6::jsonb WHERE number = $1 AND run = $2",
                )
                .bind(number)
                .bind(run)
                .bind(new_status)
                .bind(now)
                .bind(cost)
                .bind(&result_text)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;

                let mut new_data = data.clone();
                if let (Some(obj), Some(inc)) = (new_data.as_object_mut(), result.as_object()) {
                    for (k, v) in inc {
                        if k != "job" && k != "base" {
                            obj.insert(k.clone(), v.clone());
                        }
                    }
                }
                let run_job: Option<String> =
                    sqlx::query_scalar("SELECT job FROM runs WHERE number = $1 AND run = $2")
                        .bind(number)
                        .bind(run)
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(db_err)?;
                let job_owned = run_job.filter(|j| !j.is_empty());
                if let Some(job) = job_owned.as_deref() {
                    let ekey = format!("cleanup:{number}:{run}");
                    let payload = json!({"number": number, "run": run, "job": job});
                    let pt = serde_json::to_string(&payload).map_err(json_err)?;
                    sqlx::query(
                        "INSERT INTO effects (key, payload, receipt, at) VALUES ($1,$2::jsonb,NULL,$3) ON CONFLICT (key) DO NOTHING",
                    )
                    .bind(&ekey)
                    .bind(&pt)
                    .bind(now)
                    .execute(&mut *tx)
                    .await
                    .map_err(db_err)?;
                }
                let dt = serde_json::to_string(&new_data).map_err(json_err)?;
                sqlx::query(
                    "UPDATE tickets SET status = $2, data = $3::jsonb, updated_at = $4 WHERE number = $1",
                )
                .bind(number)
                .bind(new_status)
                .bind(&dt)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            }
            "info" => {
                let mut new_data = data.clone();
                if let (Some(obj), Some(inc)) = (
                    new_data.as_object_mut(),
                    change.get("data").and_then(|v| v.as_object()),
                ) {
                    for (k, v) in inc {
                        if k != "job" && k != "base" {
                            obj.insert(k.clone(), v.clone());
                        }
                    }
                }
                let has_pr = new_data
                    .get("pr_number")
                    .and_then(|v| v.as_i64())
                    .map(|n| n > 0)
                    .unwrap_or(false);
                let run_status: Option<String> =
                    sqlx::query_scalar("SELECT status FROM runs WHERE number = $1 AND run = $2")
                        .bind(number)
                        .bind(run)
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(db_err)?;
                let target = if has_pr && run_status.as_deref() != Some("running") {
                    "pr_open"
                } else if status == "pr_open" && run_status.as_deref() == Some("running") {
                    "running"
                } else {
                    status.as_str()
                };
                let dt = serde_json::to_string(&new_data).map_err(json_err)?;
                sqlx::query(
                    "UPDATE tickets SET status = $2, data = $3::jsonb, updated_at = $4 WHERE number = $1",
                )
                .bind(number)
                .bind(target)
                .bind(&dt)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            }
            "ci_allowed" => {
                sqlx::query("UPDATE tickets SET ci = 'allowed', updated_at = $2 WHERE number = $1")
                    .bind(number)
                    .bind(now)
                    .execute(&mut *tx)
                    .await
                    .map_err(db_err)?;
            }
            _ => {}
        }

        let finish_default = if op == "finish" {
            match change.get("status").and_then(|v| v.as_str()).unwrap_or("") {
                "pr_open" => Some("Pull request opened."),
                "question" => Some("Question asked."),
                "no_pr" => Some("No pull request was created."),
                _ => Some("Run failed."),
            }
        } else {
            None
        };
        if let Some(text) = change
            .get("text")
            .and_then(|v| v.as_str())
            .or(finish_default)
        {
            sqlx::query("INSERT INTO timeline (number, run, at, text) VALUES ($1,$2,$3,$4)")
                .bind(number)
                .bind(run)
                .bind(now)
                .bind(text)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
        }

        Self::notify(&mut tx, "ttf_state").await?;
        tx.commit().await.map_err(db_err)?;
        Ok(true)
    }

    pub async fn ticket_state(&self, number: i64) -> Result<Option<V>> {
        let row = sqlx::query(
            "SELECT t.number, t.status, t.current_run, t.ci, t.data, r.base AS run_base, r.job AS run_job, r.status AS run_status FROM tickets t LEFT JOIN runs r ON r.number = t.number AND r.run = t.current_run WHERE t.number = $1",
        )
        .bind(number)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        match row {
            Some(r) => {
                let status: String = r.try_get("status").map_err(db_err)?;
                let current_run: i64 = r.try_get("current_run").map_err(db_err)?;
                let ci: String = r.try_get("ci").map_err(db_err)?;
                let data: V = r.try_get("data").map_err(db_err)?;
                let run_base: Option<String> = r.try_get("run_base").map_err(db_err)?;
                let run_job: Option<String> = r.try_get("run_job").map_err(db_err)?;
                let run_status: Option<String> = r.try_get("run_status").map_err(db_err)?;
                Ok(Some(json!({
                    "number": number,
                    "status": status,
                    "run": current_run,
                    "current_run": current_run,
                    "ci": ci,
                    "data": data,
                    "base": run_base.unwrap_or_default(),
                    "job": run_job.unwrap_or_default(),
                    "run_status": run_status.unwrap_or_default(),
                })))
            }
            None => Ok(None),
        }
    }

    pub async fn append(
        &self,
        number: i64,
        run: i64,
        key: &str,
        kind: &str,
        text: &str,
    ) -> Result<Option<i64>> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let now: i64 = sqlx::query_scalar("SELECT EXTRACT(EPOCH FROM now())::bigint")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;

        let row =
            sqlx::query("SELECT status, current_run FROM tickets WHERE number = $1 FOR UPDATE")
                .bind(number)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_err)?;
        let Some(row) = row else {
            tx.commit().await.map_err(db_err)?;
            return Ok(None);
        };
        let status: String = row.try_get("status").map_err(db_err)?;
        let current_run: i64 = row.try_get("current_run").map_err(db_err)?;
        if status != "running" || current_run != run {
            tx.commit().await.map_err(db_err)?;
            return Ok(None);
        }

        let existing: Option<i64> =
            sqlx::query_scalar("SELECT seq FROM output WHERE number = $1 AND source_key = $2")
                .bind(number)
                .bind(key)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_err)?;
        if let Some(seq) = existing {
            tx.commit().await.map_err(db_err)?;
            return Ok(Some(seq));
        }

        let next_seq: i64 =
            sqlx::query_scalar("SELECT COALESCE(MAX(seq), 0) + 1 FROM output WHERE number = $1")
                .bind(number)
                .fetch_one(&mut *tx)
                .await
                .map_err(db_err)?;

        sqlx::query(
            "INSERT INTO output (number, seq, run, at, kind, text, source_key) VALUES ($1,$2,$3,$4,$5,$6,$7)",
        )
        .bind(number)
        .bind(next_seq)
        .bind(run)
        .bind(now)
        .bind(kind)
        .bind(text)
        .bind(key)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;

        Self::notify(&mut tx, "ttf_output").await?;
        tx.commit().await.map_err(db_err)?;
        Ok(Some(next_seq))
    }

    pub async fn pending(&self) -> Result<Vec<V>> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let mut out = Vec::new();

        let active = sqlx::query(
            "SELECT t.number, t.status, t.current_run, t.ci, t.data, r.base AS run_base, r.job AS run_job, r.status AS run_status FROM tickets t LEFT JOIN runs r ON r.number = t.number AND r.run = t.current_run WHERE t.status IN ('queued','running','question','pr_open') OR t.ci = 'requested' OR EXISTS (SELECT 1 FROM effects e WHERE e.receipt IS NULL AND e.payload->>'number' = t.number::text)",
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        for r in active {
            let number: i64 = r.try_get("number").map_err(db_err)?;
            let status: String = r.try_get("status").map_err(db_err)?;
            let current_run: i64 = r.try_get("current_run").map_err(db_err)?;
            let ci: String = r.try_get("ci").map_err(db_err)?;
            let data: V = r.try_get("data").map_err(db_err)?;
            let run_base: Option<String> = r.try_get("run_base").map_err(db_err)?;
            let run_job: Option<String> = r.try_get("run_job").map_err(db_err)?;
            let run_status: Option<String> = r.try_get("run_status").map_err(db_err)?;
            out.push(json!({
                "kind": "ticket",
                "number": number,
                "status": status,
                "run": current_run,
                "ci": ci,
                "data": data,
                "run_base": run_base.unwrap_or_default(),
                "run_job": run_job.unwrap_or_default(),
                "run_status": run_status.unwrap_or_default(),
            }));
        }

        let effects =
            sqlx::query("SELECT key, payload FROM effects WHERE receipt IS NULL ORDER BY at ASC")
                .fetch_all(&mut *tx)
                .await
                .map_err(db_err)?;
        for r in effects {
            let key: String = r.try_get("key").map_err(db_err)?;
            let payload: V = r.try_get("payload").map_err(db_err)?;
            out.push(json!({
                "kind": "effect",
                "key": key,
                "payload": payload,
            }));
        }

        tx.commit().await.map_err(db_err)?;
        Ok(out)
    }

    pub async fn reserve(&self, key: &str, payload: V) -> Result<V> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let now: i64 = sqlx::query_scalar("SELECT EXTRACT(EPOCH FROM now())::bigint")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;
        let pt = serde_json::to_string(&payload).map_err(json_err)?;
        let inserted = sqlx::query(
            "INSERT INTO effects (key, payload, receipt, at) VALUES ($1,$2::jsonb,NULL,$3) ON CONFLICT (key) DO NOTHING",
        )
        .bind(key)
        .bind(&pt)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        let changed = inserted.rows_affected() > 0;
        let row = sqlx::query("SELECT payload, receipt FROM effects WHERE key = $1")
            .bind(key)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;
        let stored_payload: V = row.try_get("payload").map_err(db_err)?;
        let receipt: Option<V> = row.try_get("receipt").map_err(db_err)?;
        if changed {
            Self::notify(&mut tx, "ttf_state").await?;
        }
        tx.commit().await.map_err(db_err)?;
        Ok(json!({
            "key": key,
            "payload": stored_payload,
            "receipt": receipt,
        }))
    }

    pub async fn ack(&self, key: &str, receipt: V) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let rt = serde_json::to_string(&receipt).map_err(json_err)?;
        let updated = sqlx::query(
            "UPDATE effects SET receipt = $2::jsonb WHERE key = $1 AND receipt IS NULL",
        )
        .bind(key)
        .bind(&rt)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if updated.rows_affected() > 0 {
            Self::notify(&mut tx, "ttf_state").await?;
        }
        tx.commit().await.map_err(db_err)?;
        Ok(())
    }
    pub async fn peek_effect(&self, key: &str) -> Result<Option<V>> {
        let row = sqlx::query("SELECT payload, receipt FROM effects WHERE key = $1")
            .bind(key)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        match row {
            Some(r) => Ok(Some(json!({
                "key": key,
                "payload": r.try_get::<V, _>("payload").map_err(db_err)?,
                "receipt": r.try_get::<Option<V>, _>("receipt").map_err(db_err)?,
            }))),
            None => Ok(None),
        }
    }

    pub async fn run_state(&self, number: i64, run: i64) -> Result<Option<V>> {
        let row = sqlx::query(
            "SELECT number, run, status, base, job, result FROM runs WHERE number = $1 AND run = $2",
        )
        .bind(number)
        .bind(run)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        match row {
            Some(r) => {
                let result: Option<V> = r.try_get("result").map_err(db_err)?;
                let publishing = result
                    .as_ref()
                    .and_then(|v| v.get("publishing"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                Ok(Some(json!({
                    "number": r.try_get::<i64, _>("number").map_err(db_err)?,
                    "run": r.try_get::<i64, _>("run").map_err(db_err)?,
                    "status": r.try_get::<String, _>("status").map_err(db_err)?,
                    "base": r.try_get::<Option<String>, _>("base").map_err(db_err)?.unwrap_or_default(),
                    "job": r.try_get::<Option<String>, _>("job").map_err(db_err)?.unwrap_or_default(),
                    "result": result,
                    "publishing": publishing,
                })))
            }
            None => Ok(None),
        }
    }

    pub async fn begin_publishing(&self, number: i64, run: i64) -> Result<bool> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let row =
            sqlx::query("SELECT status, current_run FROM tickets WHERE number = $1 FOR UPDATE")
                .bind(number)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_err)?;
        let Some(row) = row else {
            tx.commit().await.map_err(db_err)?;
            return Ok(false);
        };
        let status: String = row.try_get("status").map_err(db_err)?;
        let current_run: i64 = row.try_get("current_run").map_err(db_err)?;
        if status != "running" || current_run != run {
            tx.commit().await.map_err(db_err)?;
            return Ok(false);
        }
        let rrow = sqlx::query("SELECT result FROM runs WHERE number = $1 AND run = $2 FOR UPDATE")
            .bind(number)
            .bind(run)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
        let Some(rrow) = rrow else {
            tx.commit().await.map_err(db_err)?;
            return Ok(false);
        };
        let result: Option<V> = rrow.try_get("result").map_err(db_err)?;
        if result
            .as_ref()
            .and_then(|v| v.get("publishing"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            tx.commit().await.map_err(db_err)?;
            return Ok(true);
        }
        let mut merged = result.unwrap_or_else(|| json!({}));
        if let Some(obj) = merged.as_object_mut() {
            obj.insert("publishing".to_string(), json!(true));
        }
        let mt = serde_json::to_string(&merged).map_err(json_err)?;
        sqlx::query("UPDATE runs SET result = $3::jsonb WHERE number = $1 AND run = $2")
            .bind(number)
            .bind(run)
            .bind(&mt)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        Self::notify(&mut tx, "ttf_state").await?;
        tx.commit().await.map_err(db_err)?;
        Ok(true)
    }

    pub async fn ingest_answer(&self, dedup_key: &str, number: i64, data: V) -> Result<bool> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let now: i64 = sqlx::query_scalar("SELECT EXTRACT(EPOCH FROM now())::bigint")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;
        let row = sqlx::query(
            "SELECT status, current_run, revision, data FROM tickets WHERE number = $1 FOR UPDATE",
        )
        .bind(number)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(row) = row else {
            tx.commit().await.map_err(db_err)?;
            return Ok(false);
        };
        let status: String = row.try_get("status").map_err(db_err)?;
        let current_run: i64 = row.try_get("current_run").map_err(db_err)?;
        let revision: i64 = row.try_get("revision").map_err(db_err)?;
        let old_data: V = row.try_get("data").map_err(db_err)?;

        if status == "running" {
            let result: Option<Option<V>> = sqlx::query_scalar(
                "SELECT result FROM runs WHERE number = $1 AND run = $2 FOR UPDATE",
            )
            .bind(number)
            .bind(current_run)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
            let publishing = result
                .as_ref()
                .and_then(|v| v.as_ref())
                .and_then(|r| r.get("publishing"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if publishing {
                tx.rollback().await.map_err(db_err)?;
                return Ok(false);
            }
        }

        let existing =
            sqlx::query_scalar::<_, Option<V>>("SELECT receipt FROM effects WHERE key = $1")
                .bind(dedup_key)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_err)?;
        if let Some(Some(_)) = existing {
            tx.commit().await.map_err(db_err)?;
            return Ok(false);
        }
        let eligible = status == "question" || status == "running";
        let receipt = if eligible {
            json!({"answered": true})
        } else {
            json!({"seen": true, "skipped": true})
        };
        let pt = serde_json::to_string(&json!({"number": number})).map_err(json_err)?;
        let rt = serde_json::to_string(&receipt).map_err(json_err)?;
        let inserted = sqlx::query(
            "INSERT INTO effects (key, payload, receipt, at) VALUES ($1,$2::jsonb,$3::jsonb,$4) ON CONFLICT (key) DO NOTHING",
        )
        .bind(dedup_key)
        .bind(&pt)
        .bind(&rt)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if inserted.rows_affected() == 0 {
            tx.commit().await.map_err(db_err)?;
            return Ok(false);
        }
        if !eligible {
            tx.commit().await.map_err(db_err)?;
            return Ok(false);
        }
        if status == "running" {
            let run_job: Option<String> =
                sqlx::query_scalar("SELECT job FROM runs WHERE number = $1 AND run = $2")
                    .bind(number)
                    .bind(current_run)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db_err)?;
            let job = run_job
                .filter(|j| !j.is_empty())
                .unwrap_or_else(|| format!("ttf-{number}-{current_run}"));
            let key = format!("cleanup:{number}:{current_run}");
            let payload = json!({"number": number, "run": current_run, "job": job});
            let cpt = serde_json::to_string(&payload).map_err(json_err)?;
            sqlx::query(
                "INSERT INTO effects (key, payload, receipt, at) VALUES ($1,$2::jsonb,NULL,$3) ON CONFLICT (key) DO NOTHING",
            )
            .bind(&key)
            .bind(&cpt)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
            sqlx::query(
                "UPDATE runs SET status = 'stopped', ended_at = $3 WHERE number = $1 AND run = $2 AND status = 'running'",
            )
            .bind(number)
            .bind(current_run)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        }
        let mut new_data = old_data.clone();
        if let (Some(obj), Some(inc)) = (new_data.as_object_mut(), data.as_object()) {
            for (k, v) in inc {
                if k != "job" && k != "base" {
                    obj.insert(k.clone(), v.clone());
                }
            }
        }
        let dt = serde_json::to_string(&new_data).map_err(json_err)?;
        sqlx::query(
            "UPDATE tickets SET status = 'queued', dismissed_revision = NULL, revision = $3, data = $4::jsonb, updated_at = $5 WHERE number = $1",
        )
        .bind(number)
        .bind(now)
        .bind(revision + 1)
        .bind(&dt)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        Self::notify(&mut tx, "ttf_state").await?;
        tx.commit().await.map_err(db_err)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> V {
        json!({
            "repo": "owner/name",
            "label": "agent",
            "channel": "C1",
            "planner_model": "planner",
            "implementer_model": "impl",
            "spend_limit_usd": 1.0,
            "max_concurrent": 2,
            "people": [{"github": "alice", "chat": "alice"}],
        })
    }

    fn test_url() -> Option<String> {
        std::env::var("TEST_DATABASE_URL")
            .ok()
            .filter(|s| !s.is_empty())
    }

    #[test]
    fn error_display() {
        let e = err("A safe message.");
        assert_eq!(format!("{}", e), "A safe message.");
        let _: &dyn std::error::Error = &e;
    }

    #[tokio::test]
    #[ignore]
    async fn integration_placeholder() {
        let Some(url) = test_url() else {
            return;
        };
        let store = Store::connect(&url, defaults()).await;
        assert!(store.is_ok());
    }
}
