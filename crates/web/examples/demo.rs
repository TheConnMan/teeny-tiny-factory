#![recursion_limit = "256"]
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use serde_json::{json, Value};
use tf_web::{Backend, Event, PasswordLogin, UserError, Web};
use tokio::sync::broadcast;

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

struct Demo {
    tx: broadcast::Sender<Event>,
    tickets: Mutex<Vec<Value>>,
    settings: Mutex<Value>,
    outputs: Mutex<HashMap<i64, Vec<Value>>>,
    paused: Mutex<bool>,
}

fn ticket(number: i64, title: &str, status: &str) -> Value {
    let group = match status {
        "merged" | "stopped" => "done",
        "queued" | "running" => "working",
        _ => "needs",
    };
    let t = now() - (50 - number) * 60;
    let ended = if matches!(status, "merged" | "failed" | "stopped" | "no_pr") { t + 300 } else { 0 };
    let started = if status == "queued" { Value::Null } else { json!(t) };
    let pr_number = if matches!(status, "pr_open" | "merged") { 100 + number } else { 0 };
    let pr_url = if pr_number > 0 { format!("https://github.com/acme/widgets/pull/{}", pr_number) } else { String::new() };
    let ci = if pr_number == 0 { "none" } else if status == "merged" { "allowed" } else { "not_run" };
    let next = match status {
        "question" => json!({"text": "Which date format should the export use?", "action": "answer", "url": format!("https://github.com/acme/widgets/issues/{}", number)}),
        "no_pr" => json!({"text": "No change was needed for this ticket.", "action": "retry", "url": ""}),
        "failed" => json!({"text": "The checks failed and the run stopped.", "action": "retry", "url": ""}),
        "stopped" => json!({"text": "", "action": "none", "url": ""}),
        "pr_open" => json!({"text": "The pull request is open and waiting for review.", "action": "review", "url": pr_url}),
        _ => json!({"text": "Waiting for its turn.", "action": "none", "url": ""}),
    };
    let summary = match status {
        "question" => "I need one answer before I can finish.",
        "no_pr" => "The setting is already correct.",
        "failed" => "The test suite failed on the last change.",
        "stopped" => "The run was stopped by a person.",
        "merged" => "The change is merged.",
        "pr_open" => "Opened a pull request with the fix.",
        "running" => "Planning and editing now.",
        "queued" => "Queued and waiting.",
        _ => "",
    };
    json!({
        "number": number,
        "title": title,
        "group": group,
        "status": status,
        "run": 1,
        "updated_at": t + 120,
        "started_at": started,
        "created_at": t,
        "ended_at": ended,
        "cost_usd": if status == "queued" { Value::Null } else { json!(0.42) },
        "ticket_url": format!("https://github.com/acme/widgets/issues/{}", number),
        "pr_url": pr_url,
        "thread_url": "",
        "pr_number": pr_number,
        "unfinished": status == "stopped",
        "summary": summary,
        "question": if status == "question" { "Which date format should the export use?" } else { "" },
        "recommendation": if status == "question" { "ISO 8601, matching the rest of the API." } else { "" },
        "evidence": if status == "question" { "The export tests use two formats." } else { "" },
        "failure": if status == "failed" { "The tests did not pass." } else { "" },
        "plan": if status == "question" || status == "running" || status == "pr_open" || status == "merged" { "## Plan\n1. Read the export code.\n2. Update the date format." } else { "" },
        "tested": if status == "pr_open" || status == "merged" { json!(["cargo test"]) } else { json!([]) },
        "untested": json!([]),
        "decisions": if status == "question" { json!(["Keep the existing timezone handling."]) } else { json!([]) },
        "models": ["planner", "implementer"],
        "timeline": [
            {"at": t, "text": "Run started."},
            {"at": t + 120, "text": summary}
        ],
        "stages": if status == "queued" { json!([]) } else { json!([{"stage": "planning", "started_at": t}]) },
        "can_stop": status == "running",
        "can_retry": matches!(status, "failed" | "stopped" | "no_pr"),
        "can_dismiss": group == "needs",
        "ci": ci,
        "can_run_ci": pr_number > 0 && ci == "not_run",
        "next": next
    })
}

impl Demo {
    fn new() -> Self {
        let (tx, _) = broadcast::channel(256);
        let tickets = vec![
            ticket(41, "Export dates in the CSV report", "question"),
            ticket(42, "Fix the retry timer in the worker", "running"),
            ticket(43, "Add a dark mode toggle", "queued"),
            ticket(44, "Document the backup steps", "no_pr"),
            ticket(45, "Cache the repository listing", "pr_open"),
            ticket(46, "Bump the logging version", "merged"),
            ticket(47, "Rewrite the billing page", "failed"),
            ticket(48, "Rename the config key", "stopped"),
        ];
        let outputs = Mutex::new(HashMap::from([(
            42,
            vec![
                json!({"seq": 1, "at": now() - 20, "kind": "plan", "text": "Read the worker timer."}),
                json!({"seq": 2, "at": now() - 10, "kind": "edit", "text": "Fixed the retry delay."}),
            ],
        )]));
        Self {
            tx,
            tickets: Mutex::new(tickets),
            settings: Mutex::new(json!({
                "repo": "acme/widgets",
                "label": "teeny-tiny",
                "channel": "#factory",
                "planner_model": "planner",
                "implementer_model": "implementer",
                "spend_limit_usd": 2.0,
                "max_concurrent": 2,
                "people": [{"github": "octocat", "chat": "@octocat"}]
            })),
            outputs,
            paused: Mutex::new(false),
        }
    }
}

#[async_trait]
impl Backend for Demo {
    fn record_action(&self, event: Value) { eprintln!("{event}"); }
    async fn state(&self) -> Value {
        let paused = *self.paused.lock().unwrap();
        json!({
            "repo": self.settings.lock().unwrap().get("repo").cloned().unwrap_or(json!("acme/widgets")),
            "paused": paused,
            "now": now(),
            "tickets": self.tickets.lock().unwrap().clone()
        })
    }
    async fn settings(&self) -> Value {
        self.settings.lock().unwrap().clone()
    }
    async fn save_settings(&self, fields: HashMap<String, String>) -> Result<(), UserError> {
        let mut s = self.settings.lock().unwrap();
        for key in ["label", "channel", "planner_model", "implementer_model"] {
            if let Some(v) = fields.get(key) {
                s[key] = json!(v);
            }
        }
        if let Some(v) = fields.get("spend_limit_usd").and_then(|v| v.parse::<f64>().ok()) {
            s["spend_limit_usd"] = json!(v);
        }
        if let Some(v) = fields.get("max_concurrent").and_then(|v| v.parse::<u64>().ok()) {
            s["max_concurrent"] = json!(v);
        }
        if let Some(people) = fields.get("people") {
            let list: Vec<Value> = people
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| {
                    let mut parts = l.splitn(2, ',');
                    json!({"github": parts.next().unwrap_or("").trim(), "chat": parts.next().unwrap_or("").trim()})
                })
                .collect();
            s["people"] = Value::Array(list);
        }
        Ok(())
    }
    async fn command(&self, command: &str, ticket: Option<i64>) -> Result<(), UserError> {
        match command {
            "pause" => {
                *self.paused.lock().unwrap() = true;
                return Ok(());
            }
            "resume" => {
                *self.paused.lock().unwrap() = false;
                return Ok(());
            }
            _ => {}
        }
        if let Some(n) = ticket {
            let mut tickets = self.tickets.lock().unwrap();
            let Some(t) = tickets.iter_mut().find(|t| t["number"].as_i64() == Some(n)) else {
                return Err(UserError::new("That ticket is not here."));
            };
            let ts = now();
            let timeline_add = |t: &mut Value, text: &str| {
                let entry = json!({"at": ts, "text": text});
                match t["timeline"].as_array_mut() {
                    Some(list) => list.push(entry),
                    None => t["timeline"] = json!([entry]),
                }
            };
            match command {
                "stop" => {
                    t["status"] = json!("stopped");
                    t["group"] = json!("done");
                    t["can_stop"] = json!(false);
                    t["can_retry"] = json!(true);
                    t["can_dismiss"] = json!(false);
                    t["ended_at"] = json!(ts);
                    t["summary"] = json!("The run was stopped by a person.");
                    t["next"] = json!({"text": "", "action": "none", "url": ""});
                    timeline_add(t, "Run stopped by a person.");
                }
                "retry" => {
                    let run = t["run"].as_i64().unwrap_or(1) + 1;
                    t["status"] = json!("queued");
                    t["group"] = json!("working");
                    t["run"] = json!(run);
                    t["can_stop"] = json!(false);
                    t["can_retry"] = json!(false);
                    t["can_dismiss"] = json!(false);
                    t["started_at"] = Value::Null;
                    t["created_at"] = json!(ts);
                    t["ended_at"] = json!(0);
                    t["stages"] = json!([]);
                    t["summary"] = json!("Retry queued. The result appears here when it finishes.");
                    t["next"] = json!({"text": "Retry queued. The result appears here when it finishes.", "action": "none", "url": ""});
                    timeline_add(t, "Retry queued by you");
                }
                "dismiss" => {
                    t["group"] = json!("done");
                    t["can_dismiss"] = json!(false);
                    t["can_retry"] = json!(false);
                    t["summary"] = json!("Cleared by you.");
                    t["next"] = json!({"text": "", "action": "none", "url": ""});
                    timeline_add(t, "Cleared by you");
                }
                "run_ci" => {
                    t["ci"] = json!("requested");
                    t["can_run_ci"] = json!(false);
                    timeline_add(t, "CI requested by you");
                }
                _ => return Err(UserError::new("Unknown action.")),
            }
            t["updated_at"] = json!(ts);
            let changed = t.clone();
            let _ = self.tx.send(Event::TicketsChanged(vec![changed]));
        }
        Ok(())
    }
    async fn output(&self, ticket: i64, after: i64) -> Vec<Value> {
        self.outputs
            .lock()
            .unwrap()
            .get(&ticket)
            .map(|lines| lines.iter().filter(|l| l["seq"].as_i64().unwrap_or(0) > after).cloned().collect())
            .unwrap_or_default()
    }
    fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }
}

#[tokio::main]
async fn main() {
    let demo = Arc::new(Demo::new());
    let backend: Arc<dyn Backend> = demo.clone();
    let login = Arc::new(PasswordLogin::new([("demo", "demo")]));
    let router = Web::new(backend, login)
        .origins(["http://127.0.0.1:18599", "https://factory.example"])
        .into_router();

    let bg = demo.clone();
    tokio::spawn(async move {
        let mut seq = 2i64;
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(3));
        tick.tick().await;
        loop {
            tick.tick().await;
            seq += 1;
            let line = json!({"seq": seq, "at": now(), "kind": "say", "text": format!("Still working, step {}.", seq)});
            bg.outputs.lock().unwrap().entry(42).or_default().push(line.clone());
            let _ = bg.tx.send(Event::Output { ticket: 42, line });
        }
    });

    let listener = tokio::net::TcpListener::bind("127.0.0.1:18599").await.expect("bind 127.0.0.1:18599");
    println!("demo on http://127.0.0.1:18599 (demo / demo)");
    axum::serve(listener, router).await.expect("serve");
}
