use rand::RngCore;
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Clone, Debug)]
pub struct Grant {
    pub run: i64,
    pub cap_usd: f64,
    pub spent_usd: f64,
    pub reserved_usd: f64,
    pub allowed_models: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReserveError {
    InvalidToken,
    CapReached,
}

pub trait Ledger: Send + Sync {
    fn issue(&self, run: i64, cap_usd: f64) -> String {
        self.issue_with_models(run, cap_usd, &[])
    }
    fn issue_with_models(&self, run: i64, cap_usd: f64, allowed_models: &[String]) -> String;
    fn spent(&self, run: i64) -> f64;
    fn revoke(&self, run: i64);
    fn resolve(&self, token: &str) -> Option<Grant>;
    fn reserve(&self, token: &str, amount: f64) -> Result<Grant, ReserveError>;
    fn settle(&self, run: i64, reserved: f64, actual: f64);
}

fn new_token() -> String {
    let mut b = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn hash_token(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

fn cap_ok(grant: &Grant, amount: f64) -> bool {
    grant.spent_usd + grant.reserved_usd + amount <= grant.cap_usd + 1e-12
}

struct MemRow {
    token_hash: Option<String>,
    cap_usd: f64,
    spent_usd: f64,
    reserved_usd: f64,
    allowed_models: Vec<String>,
}

#[derive(Default)]
pub struct MemoryLedger {
    rows: Mutex<HashMap<i64, MemRow>>,
    tokens: Mutex<HashMap<String, i64>>,
}

impl MemoryLedger {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Ledger for MemoryLedger {
    fn issue_with_models(&self, run: i64, cap_usd: f64, allowed_models: &[String]) -> String {
        let token = new_token();
        let hash = hash_token(&token);
        let mut rows = self.rows.lock().unwrap();
        let mut tokens = self.tokens.lock().unwrap();
        let row = rows.entry(run).or_insert(MemRow {
            token_hash: None,
            cap_usd,
            spent_usd: 0.0,
            reserved_usd: 0.0,
            allowed_models: Vec::new(),
        });
        if let Some(old) = row.token_hash.take() {
            tokens.remove(&old);
        }
        tokens.insert(hash.clone(), run);
        row.token_hash = Some(hash);
        row.cap_usd = cap_usd;
        row.allowed_models = allowed_models.to_vec();
        token
    }

    fn spent(&self, run: i64) -> f64 {
        self.rows.lock().unwrap().get(&run).map(|r| r.spent_usd).unwrap_or(0.0)
    }

    fn revoke(&self, run: i64) {
        let mut rows = self.rows.lock().unwrap();
        let mut tokens = self.tokens.lock().unwrap();
        if let Some(row) = rows.get_mut(&run) {
            if let Some(old) = row.token_hash.take() {
                tokens.remove(&old);
            }
        }
    }

    fn resolve(&self, token: &str) -> Option<Grant> {
        let hash = hash_token(token);
        let rows = self.rows.lock().unwrap();
        let tokens = self.tokens.lock().unwrap();
        let run = *tokens.get(&hash)?;
        let row = rows.get(&run)?;
        Some(Grant {
            run,
            cap_usd: row.cap_usd,
            spent_usd: row.spent_usd,
            reserved_usd: row.reserved_usd,
            allowed_models: row.allowed_models.clone(),
        })
    }

    fn reserve(&self, token: &str, amount: f64) -> Result<Grant, ReserveError> {
        let hash = hash_token(token);
        let mut rows = self.rows.lock().unwrap();
        let tokens = self.tokens.lock().unwrap();
        let run = *tokens.get(&hash).ok_or(ReserveError::InvalidToken)?;
        let row = rows.get_mut(&run).ok_or(ReserveError::InvalidToken)?;
        let grant = Grant {
            run,
            cap_usd: row.cap_usd,
            spent_usd: row.spent_usd,
            reserved_usd: row.reserved_usd,
            allowed_models: row.allowed_models.clone(),
        };
        if !cap_ok(&grant, amount) {
            return Err(ReserveError::CapReached);
        }
        row.reserved_usd += amount;
        Ok(Grant {
            run,
            cap_usd: row.cap_usd,
            spent_usd: row.spent_usd,
            reserved_usd: row.reserved_usd,
            allowed_models: row.allowed_models.clone(),
        })
    }

    fn settle(&self, run: i64, reserved: f64, actual: f64) {
        let mut rows = self.rows.lock().unwrap();
        if let Some(row) = rows.get_mut(&run) {
            row.reserved_usd = (row.reserved_usd - reserved).max(0.0);
            row.spent_usd += actual.max(0.0);
        }
    }
}

pub struct SqliteLedger {
    conn: Mutex<Connection>,
}

impl SqliteLedger {
    pub fn open(path: &str) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS tf_gate_runs (
                run INTEGER PRIMARY KEY,
                token_hash TEXT UNIQUE,
                cap_usd REAL NOT NULL,
                spent_usd REAL NOT NULL DEFAULT 0,
                reserved_usd REAL NOT NULL DEFAULT 0,
                allowed_models TEXT NOT NULL DEFAULT '[]'
            );",
        )?;
        let _ = conn.execute(
            "ALTER TABLE tf_gate_runs ADD COLUMN allowed_models TEXT NOT NULL DEFAULT '[]'",
            [],
        );
        Ok(Self { conn: Mutex::new(conn) })
    }
}

impl Ledger for SqliteLedger {
    fn issue_with_models(&self, run: i64, cap_usd: f64, allowed_models: &[String]) -> String {
        let token = new_token();
        let hash = hash_token(&token);
        let models = serde_json::to_string(allowed_models).unwrap_or_else(|_| "[]".into());
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO tf_gate_runs(run, token_hash, cap_usd, spent_usd, reserved_usd, allowed_models)
             VALUES(?1, ?2, ?3, 0, 0, ?4)
             ON CONFLICT(run) DO UPDATE SET token_hash = excluded.token_hash, cap_usd = excluded.cap_usd, allowed_models = excluded.allowed_models",
            params![run, hash, cap_usd, models],
        )
        .expect("issue token");
        token
    }

    fn spent(&self, run: i64) -> f64 {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT spent_usd FROM tf_gate_runs WHERE run = ?1",
            params![run],
            |r| r.get(0),
        )
        .unwrap_or(0.0)
    }

    fn revoke(&self, run: i64) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "UPDATE tf_gate_runs SET token_hash = NULL WHERE run = ?1",
            params![run],
        );
    }

    fn resolve(&self, token: &str) -> Option<Grant> {
        let hash = hash_token(token);
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT run, cap_usd, spent_usd, reserved_usd, allowed_models FROM tf_gate_runs WHERE token_hash = ?1",
            params![hash],
            |r| {
                let models: String = r.get(4)?;
                Ok(Grant {
                    run: r.get(0)?,
                    cap_usd: r.get(1)?,
                    spent_usd: r.get(2)?,
                    reserved_usd: r.get(3)?,
                    allowed_models: serde_json::from_str(&models).unwrap_or_default(),
                })
            },
        )
        .ok()
    }

    fn reserve(&self, token: &str, amount: f64) -> Result<Grant, ReserveError> {
        let hash = hash_token(token);
        let conn = self.conn.lock().unwrap();
        let grant = conn
            .query_row(
                "SELECT run, cap_usd, spent_usd, reserved_usd, allowed_models FROM tf_gate_runs WHERE token_hash = ?1",
                params![hash],
                |r| {
                    let models: String = r.get(4)?;
                    Ok(Grant {
                        run: r.get(0)?,
                        cap_usd: r.get(1)?,
                        spent_usd: r.get(2)?,
                        reserved_usd: r.get(3)?,
                        allowed_models: serde_json::from_str(&models).unwrap_or_default(),
                    })
                },
            )
            .map_err(|_| ReserveError::InvalidToken)?;
        if !cap_ok(&grant, amount) {
            return Err(ReserveError::CapReached);
        }
        conn.execute(
            "UPDATE tf_gate_runs SET reserved_usd = reserved_usd + ?1 WHERE run = ?2",
            params![amount, grant.run],
        )
        .ok();
        Ok(Grant {
            reserved_usd: grant.reserved_usd + amount,
            ..grant
        })
    }

    fn settle(&self, run: i64, reserved: f64, actual: f64) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "UPDATE tf_gate_runs
             SET reserved_usd = MAX(0, reserved_usd - ?1), spent_usd = spent_usd + ?2
             WHERE run = ?3",
            params![reserved, actual.max(0.0), run],
        );
    }
}
