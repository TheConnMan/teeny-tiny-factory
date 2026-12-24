use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Person {
    pub github: String,
    pub chat: String,
}

fn default_auto_update_existing() -> bool {
    true
}

fn default_base_branch() -> String {
    "main".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub repo: String,
    pub label: String,
    pub channel: String,
    pub planner_model: String,
    pub implementer_model: String,
    pub spend_limit_usd: f64,
    pub max_concurrent: usize,
    pub people: Vec<Person>,
    #[serde(default = "default_auto_update_existing")]
    pub auto_update: bool,
    #[serde(default = "default_base_branch")]
    pub base_branch: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            repo: String::new(),
            label: "teeny-tiny".into(),
            channel: String::new(),
            planner_model: String::new(),
            implementer_model: String::new(),
            spend_limit_usd: 5.0,
            max_concurrent: 3,
            people: Vec::new(),
            auto_update: false,
            base_branch: default_base_branch(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineEntry {
    pub at: i64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StageEntry {
    pub stage: String,
    pub started_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub command: String,
    pub passed: bool,
    #[serde(default)]
    pub pending: bool,
    #[serde(default)]
    pub head_sha: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub at: i64,
    pub who: String,
    pub name: String,
    pub text: String,
    pub run: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Next {
    pub text: String,
    pub action: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ticket {
    pub number: u64,
    pub title: String,
    pub group: String,
    pub status: String,
    pub run: u64,
    pub updated_at: i64,
    pub started_at: Option<i64>,
    pub created_at: i64,
    pub ended_at: i64,
    pub cost_usd: Option<f64>,
    pub ticket_url: String,
    pub pr_url: String,
    pub thread_url: String,
    pub pr_number: u64,
    pub can_merge: bool,
    pub conflict: bool,
    pub can_fix_conflict: bool,
    pub updating: bool,
    pub head_by: String,
    pub head_sha: String,
    pub merge_note: String,
    pub merged_by: String,
    pub unfinished: bool,
    pub summary: String,
    pub question: String,
    pub recommendation: String,
    pub evidence: String,
    pub failure: String,
    pub plan: String,
    pub check: Check,
    pub tested: Vec<String>,
    pub untested: Vec<String>,
    pub decisions: Vec<String>,
    pub models: Vec<String>,
    pub timeline: Vec<TimelineEntry>,
    pub stages: Vec<StageEntry>,
    pub can_stop: bool,
    pub can_retry: bool,
    pub can_dismiss: bool,
    pub can_answer: bool,
    pub ci: String,
    pub ci_url: String,
    pub ci_note: String,
    pub can_run_ci: bool,
    pub next: Next,
    pub messages: Vec<Message>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputLine {
    pub seq: u64,
    pub at: i64,
    pub kind: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputEvent {
    pub ticket: u64,
    pub line: OutputLine,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsInput {
    pub repo: String,
    pub label: String,
    pub channel: String,
    pub planner_model: String,
    pub implementer_model: String,
    pub spend_limit_usd: f64,
    pub max_concurrent: usize,
    pub people: Vec<Person>,
    pub auto_update: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineError {
    pub error: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, String>,
}

impl EngineError {
    pub fn plain(error: impl Into<String>) -> Self {
        Self {
            error: error.into(),
            fields: BTreeMap::new(),
        }
    }

    pub fn field(error: impl Into<String>, name: &str, problem: impl Into<String>) -> Self {
        let mut fields = BTreeMap::new();
        fields.insert(name.to_string(), problem.into());
        Self {
            error: error.into(),
            fields,
        }
    }
}
