use rand::RngCore;
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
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
    Unavailable,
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
        self.conn.lock().unwrap().query_row(
            "SELECT run, cap_usd, spent_usd, reserved_usd, allowed_models FROM tf_gate_runs WHERE token_hash = ?1",
            [hash_token(token)], grant,
        ).ok()
    }

    fn reserve(&self, token: &str, amount: f64) -> Result<Grant, ReserveError> {
        let conn = self.conn.lock().unwrap();
        let hash = hash_token(token);
        match conn.query_row(
            "UPDATE tf_gate_runs SET reserved_usd = reserved_usd + ?2
             WHERE token_hash = ?1 AND spent_usd + reserved_usd + ?2 <= cap_usd + 1e-12
             RETURNING run, cap_usd, spent_usd, reserved_usd, allowed_models",
            params![hash, amount], grant,
        ) {
            Ok(g) => Ok(g),
            Err(rusqlite::Error::QueryReturnedNoRows) => {
                match conn.query_row("SELECT EXISTS(SELECT 1 FROM tf_gate_runs WHERE token_hash = ?1)", [hash], |r| r.get(0)) {
                    Ok(true) => Err(ReserveError::CapReached),
                    Ok(false) => Err(ReserveError::InvalidToken),
                    Err(_) => Err(ReserveError::Unavailable),
                }
            }
            Err(_) => Err(ReserveError::Unavailable),
        }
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

fn grant(r: &rusqlite::Row<'_>) -> rusqlite::Result<Grant> {
    Ok(Grant {
        run: r.get(0)?,
        cap_usd: r.get(1)?,
        spent_usd: r.get(2)?,
        reserved_usd: r.get(3)?,
        allowed_models: serde_json::from_str(&r.get::<_, String>(4)?)
            .map_err(|_| rusqlite::Error::InvalidQuery)?,
    })
}
