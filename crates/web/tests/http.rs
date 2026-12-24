#![recursion_limit = "256"]
use std::collections::{HashMap, VecDeque};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use serde_json::{json, Value};
use tf_web::{Backend, Event, Login, PasswordLogin, Role, UserError, Web};
use tokio::net::TcpListener;
use tokio::sync::broadcast;

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; img-src 'self' data:; connect-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'";

struct Fake {
    audit: Mutex<Vec<Value>>,
    tx: broadcast::Sender<Event>,
    messages: Mutex<Vec<(u64, String)>>,
    entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
    settings: Mutex<Value>,
    outputs: Mutex<HashMap<i64, Vec<Value>>>,
    commands: Mutex<Vec<(String, Option<i64>)>>,
    saved: Mutex<Vec<HashMap<String, String>>>,
}

impl Fake {
    fn new() -> Arc<Self> {
        let (tx, _) = broadcast::channel(64);
        Arc::new(Self {
            tx,
            audit: Mutex::default(),
            messages: Mutex::default(),
            entered: Default::default(),
            release: Default::default(),
            settings: Mutex::new(json!({
                "repo": "acme/widgets",
                "label": "tiny",
                "channel": "#factory",
                "planner_model": "p1",
                "implementer_model": "i1",
                "spend_limit_usd": 2.0,
                "max_concurrent": 2,
                "people": [{"github": "octocat", "chat": "@octocat"}]
            })),
            outputs: Mutex::new(HashMap::from([(
                41,
                vec![
                    json!({"seq": 1, "at": 10, "kind": "plan", "text": "one"}),
                    json!({"seq": 2, "at": 20, "kind": "edit", "text": "two"}),
                    json!({"seq": 3, "at": 30, "kind": "run", "text": "three"}),
                ],
            )])),
            commands: Mutex::new(Vec::new()),
            saved: Mutex::new(Vec::new()),
        })
    }
    fn push_line(&self, ticket: i64, seq: i64, text: &str) {
        let line = json!({"seq": seq, "at": 100 + seq, "kind": "say", "text": text});
        self.outputs.lock().unwrap().entry(ticket).or_default().push(line.clone());
        let _ = self.tx.send(Event::Output { ticket, line });
    }
    fn changed(&self, list: Vec<Value>) {
        let _ = self.tx.send(Event::TicketsChanged(list));
    }
}

#[async_trait]
impl Backend for Fake {
    fn record_action(&self, event: Value) { self.audit.lock().unwrap().push(event); }
    async fn state(&self) -> Value {
        json!({
            "repo": "acme/widgets",
            "paused": false,
            "now": 0,
            "tickets": [{
                "number": 41,
                "title": "A ticket",
                "group": "needs",
                "status": "question",
                "run": 1,
                "updated_at": 50,
                "started_at": 10,
                "created_at": 5,
                "ended_at": 0,
                "cost_usd": 0.5,
                "ticket_url": "https://github.com/acme/widgets/issues/41",
                "pr_url": "",
                "thread_url": "",
                "pr_number": 0,
                "unfinished": false,
                "summary": "s",
                "question": "q",
                "recommendation": "r",
                "evidence": "e",
                "failure": "",
                "plan": "",
                "tested": [],
                "untested": [],
                "decisions": [],
                "models": [],
                "timeline": [{"at": 10, "text": "started"}],
                "stages": [],
                "can_stop": false,
                "can_retry": false,
                "can_dismiss": true,
                "ci": "none",
                "can_run_ci": false,
                "next": {"text": "Answer it.", "action": "answer", "url": ""}
            }]
        })
    }
    async fn settings(&self) -> Value {
        self.settings.lock().unwrap().clone()
    }
    async fn save_settings(&self, fields: HashMap<String, String>) -> Result<(), UserError> {
        if fields.get("label").map(String::as_str) == Some("bad") {
            return Err(UserError::new("That label is not allowed.").field("label", "Pick another label."));
        }
        self.saved.lock().unwrap().push(fields.clone());
        Ok(())
    }
    async fn command(&self, command: &str, ticket: Option<i64>) -> Result<(), UserError> {
        if ticket == Some(999) {
            return Err(UserError::new("That ticket cannot do this.").field("ticket", "Nothing to retry."));
        }
        self.commands.lock().unwrap().push((command.to_string(), ticket));
        Ok(())
    }
    async fn message(&self, ticket: u64, _: String, _: String, login: String) -> Result<(), UserError> {
        self.messages.lock().unwrap().push((ticket, login));
        self.entered.notify_one();
        self.release.notified().await;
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

struct Server {
    base: String,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn spawn(web_builder: impl FnOnce(String) -> Web) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let router = web_builder(base.clone()).into_router();
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Server { base, task }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

async fn login_at(base: &str, user: &str, pass: &str) -> (String, String) {
    let c = client();
    let res = c
        .post(format!("{base}/login"))
        .header("origin", base)
        .form(&[("username", user), ("password", pass)])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303, "login should redirect");
    let set = res.headers().get("set-cookie").unwrap().to_str().unwrap().to_string();
    let cookie = set.split(';').next().unwrap().to_string();
    let state: Value = c
        .get(format!("{base}/api/state"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let csrf = state["csrf"].as_str().unwrap().to_string();
    (cookie, csrf)
}

#[derive(Debug, Clone)]
struct SseEvent {
    event: String,
    id: Option<String>,
    data: String,
    comment: bool,
}

struct SseReader {
    stream: Pin<Box<dyn Stream<Item = reqwest::Result<Bytes>> + Send>>,
    buf: String,
    events: VecDeque<SseEvent>,
}

impl SseReader {
    fn new(resp: reqwest::Response) -> Self {
        Self { stream: Box::pin(resp.bytes_stream()), buf: String::new(), events: VecDeque::new() }
    }
    fn parse(&mut self) {
        loop {
            let sep = match (self.buf.find("\n\n"), self.buf.find("\r\n\r\n")) {
                (Some(a), Some(b)) => Some((a, 2, a <= b)),
                (Some(a), None) => Some((a, 2, true)),
                (None, Some(b)) => Some((b, 4, false)),
                (None, None) => None,
            };
            let Some((idx, len, _)) = sep else { return };
            let block = self.buf[..idx].to_string();
            self.buf.drain(..idx + len);
            let mut ev = SseEvent { event: "message".into(), id: None, data: String::new(), comment: false };
            let mut data_lines = Vec::new();
            for line in block.lines() {
                let line = line.trim_end_matches('\r');
                if line.starts_with(':') {
                    ev.comment = true;
                } else if let Some(v) = line.strip_prefix("event:") {
                    ev.event = v.trim().to_string();
                } else if let Some(v) = line.strip_prefix("id:") {
                    ev.id = Some(v.trim().to_string());
                } else if let Some(v) = line.strip_prefix("data:") {
                    data_lines.push(v.strip_prefix(' ').unwrap_or(v).to_string());
                }
            }
            ev.data = data_lines.join("\n");
            self.events.push_back(ev);
        }
    }
    async fn next_any(&mut self, timeout: Duration) -> Result<Option<SseEvent>, ()> {
        self.parse();
        if let Some(ev) = self.events.pop_front() {
            return Ok(Some(ev));
        }
        match tokio::time::timeout(timeout, self.stream.next()).await {
            Err(_) => Err(()),
            Ok(None) => Ok(None),
            Ok(Some(Err(_))) => Ok(None),
            Ok(Some(Ok(chunk))) => {
                self.buf.push_str(&String::from_utf8_lossy(&chunk));
                self.parse();
                Ok(self.events.pop_front())
            }
        }
    }
    async fn next_event(&mut self, timeout: Duration) -> Result<Option<SseEvent>, ()> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                return Err(());
            }
            match self.next_any(left).await? {
                None => return Ok(None),
                Some(ev) if ev.comment => continue,
                Some(ev) => return Ok(Some(ev)),
            }
        }
    }
}

fn assert_common_headers(headers: &reqwest::header::HeaderMap) {
    assert_eq!(headers.get("content-security-policy").unwrap(), CSP);
    assert_eq!(headers.get("x-content-type-options").unwrap(), "nosniff");
}

#[tokio::test]
async fn pages_login_static_and_state_etag() {
    let fake = Fake::new();
    let srv = spawn(|base| {
        Web::new(fake.clone(), Arc::new(PasswordLogin::new([("alice", "secret")])))
            .origins([base, "https://public.example".to_string()])
    })
    .await;
    let base = srv.base.clone();
    let c = client();

    let res = c.get(format!("{base}/healthz")).send().await.unwrap();
    assert_eq!(res.status(), 200);
    assert_common_headers(res.headers());

    let res = c.get(format!("{base}/")).send().await.unwrap();
    assert_eq!(res.status(), 303);
    assert_eq!(res.headers().get("location").unwrap(), "/login");

    let res = c.get(format!("{base}/api/state")).send().await.unwrap();
    assert_eq!(res.status(), 401);
    assert!(res.headers().get("content-type").unwrap().to_str().unwrap().starts_with("application/json"));
    assert_eq!(res.headers().get("cache-control").unwrap(), "no-store");
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["ok"], false);

    let res = c.get(format!("{base}/login")).send().await.unwrap();
    assert_eq!(res.status(), 200);
    assert_common_headers(res.headers());
    let html = res.text().await.unwrap();
    assert!(html.contains("Sign in"));
    assert!(!html.contains("{{"));
    assert!(!html.contains("/auth/github"));
    assert!(!html.contains("<script"));

    let res = c
        .post(format!("{base}/login"))
        .header("origin", base.clone())
        .form(&[("username", "alice"), ("password", "wrong")])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 401);
    let html = res.text().await.unwrap();
    assert!(html.contains("Wrong username or password."));

    let res = c
        .post(format!("{base}/login"))
        .header("origin", base.clone())
        .form(&[("username", "alice"), ("password", "secret")])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);
    assert_eq!(res.headers().get("location").unwrap(), "/");
    let cookie = res.headers().get("set-cookie").unwrap().to_str().unwrap().to_string();
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("SameSite=Lax"));
    assert!(!cookie.contains("Secure"), "plain http must not mark Secure");

    let res = c
        .post(format!("{base}/login"))
        .header("origin", "https://public.example")
        .header("x-forwarded-proto", "https")
        .form(&[("username", "alice"), ("password", "secret")])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);
    assert!(res.headers().get("set-cookie").unwrap().to_str().unwrap().contains("Secure"));

    let cookie_pair = cookie.split(';').next().unwrap().to_string();
    for path in ["/", "/t/41", "/admin"] {
        let res = c.get(format!("{base}{path}")).header("cookie", &cookie_pair).send().await.unwrap();
        assert_eq!(res.status(), 200, "path {path}");
        assert_common_headers(res.headers());
        let html = res.text().await.unwrap();
        assert!(html.contains("/static/app.js"));
    }

    let res = c.get(format!("{base}/static/app.css")).send().await.unwrap();
    assert_eq!(res.status(), 200);
    assert!(res.headers().get("content-type").unwrap().to_str().unwrap().starts_with("text/css"));
    assert_common_headers(res.headers());
    let res = c.get(format!("{base}/static/app.js")).send().await.unwrap();
    assert_eq!(res.status(), 200);
    assert!(res.headers().get("content-type").unwrap().to_str().unwrap().contains("javascript"));
    let res = c.get(format!("{base}/static/geist-mono.woff2")).send().await.unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(res.headers().get("content-type").unwrap(), "font/woff2");

    let res = c.get(format!("{base}/api/state")).header("cookie", &cookie_pair).send().await.unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(res.headers().get("cache-control").unwrap(), "no-store");
    let etag = res.headers().get("etag").unwrap().to_str().unwrap().to_string();
    let state: Value = res.json().await.unwrap();
    assert_eq!(state["me"], "alice");
    assert!(state["csrf"].as_str().unwrap().len() >= 16);
    assert_eq!(state["repo"], "acme/widgets");
    assert!(state["now"].as_i64().unwrap() > 1_000_000_000);
    assert_eq!(state["tickets"][0]["number"], 41);

    let res = c
        .get(format!("{base}/api/state"))
        .header("cookie", &cookie_pair)
        .header("if-none-match", &etag)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 304);
    assert_eq!(res.headers().get("etag").unwrap().to_str().unwrap(), etag.as_str());
}


#[tokio::test]
async fn session_survives_restart_logout_ends_access_and_throttle() {
    let dir = std::env::temp_dir().join(format!("tf-web-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("sessions.json");
    let fake = Fake::new();
    let login: Arc<dyn Login> = Arc::new(PasswordLogin::new([("alice", "secret")]).limits(5, 600, 60));
    let srv = spawn({
        let fake = fake.clone();
        let login = login.clone();
        let file = file.clone();
        move |base| {
            Web::new(fake.clone(), login.clone())
                .origins([base.clone(), "https://public.example".to_string()])
                .session_file(file.clone())
        }
    })
    .await;
    let (cookie, csrf) = login_at(&srv.base, "alice", "secret").await;
    drop(srv);

    let srv2 = spawn({
        let fake = fake.clone();
        let login = login.clone();
        let file = file.clone();
        move |base| {
            Web::new(fake.clone(), login.clone())
                .origins([base.clone(), "https://public.example".to_string()])
                .session_file(file.clone())
        }
    })
    .await;
    let base = srv2.base.clone();
    let c = client();
    let res = c.get(format!("{base}/api/state")).header("cookie", &cookie).send().await.unwrap();
    assert_eq!(res.status(), 200, "session should survive restart");

    let res = c
        .post(format!("{base}/logout"))
        .header("cookie", &cookie)
        .header("origin", base.clone())
        .form(&[("csrf", csrf.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);
    assert_eq!(res.headers().get("location").unwrap(), "/login");
    let res = c.get(format!("{base}/api/state")).header("cookie", &cookie).send().await.unwrap();
    assert_eq!(res.status(), 401);

    for _ in 0..5 {
        let res = c
            .post(format!("{base}/login"))
            .header("origin", base.clone())
            .form(&[("username", "bob"), ("password", "nope")])
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 401);
    }
    let res = c
        .post(format!("{base}/login"))
        .header("origin", base.clone())
        .form(&[("username", "bob"), ("password", "whatever")])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 429);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn csrf_origin_commands_settings_and_output() {
    let fake = Fake::new();
    let srv = spawn({
        let fake = fake.clone();
        move |base| {
            Web::new(fake.clone(), Arc::new(PasswordLogin::new([("alice", "secret")])))
                .origins([base.clone(), "https://public.example".to_string()])
        }
    })
    .await;
    let base = srv.base.clone();
    let c = client();
    let (cookie, csrf) = login_at(&base, "alice", "secret").await;

    let res = c
        .post(format!("{base}/api/stop?t=41"))
        .header("cookie", &cookie)
        .header("origin", base.clone())
        .form(&[("csrf", "wrong")])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);
    let res = c
        .post(format!("{base}/api/stop?t=41"))
        .header("cookie", &cookie)
        .header("origin", "https://evil.example")
        .form(&[("csrf", csrf.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);
    let res = c
        .post(format!("{base}/api/stop?t=41"))
        .header("cookie", &cookie)
        .form(&[("csrf", csrf.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);

    let res = c
        .post(format!("{base}/api/stop?t=41"))
        .header("cookie", &cookie)
        .header("origin", base.clone())
        .form(&[("csrf", csrf.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let body: Value = res.json().await.unwrap();
    assert_eq!(body, json!({"ok": true}));

    for (url, cmd, ticket) in [
        ("/api/retry?t=41", "retry", Some(41)),
        ("/api/pause", "pause", None),
        ("/api/resume", "resume", None),
        ("/tickets/41/dismiss", "dismiss", Some(41)),
        ("/tickets/41/run-ci", "run_ci", Some(41)),
    ] {
        let res = c
            .post(format!("{base}{url}"))
            .header("cookie", &cookie)
            .header("origin", base.clone())
            .form(&[("csrf", csrf.as_str())])
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200, "{url}");
        let body: Value = res.json().await.unwrap();
        assert_eq!(body["ok"], true, "{url}");
        assert_eq!(fake.commands.lock().unwrap().last().unwrap(), &(cmd.to_string(), ticket));
    }

    let res = c
        .post(format!("{base}/api/retry?t=999"))
        .header("cookie", &cookie)
        .header("origin", base.clone())
        .form(&[("csrf", csrf.as_str())])
        .send()
        .await
        .unwrap();
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["ok"], false);
    assert_eq!(body["error"], "That ticket cannot do this.");
    assert_eq!(body["fields"]["ticket"], "Nothing to retry.");

    let res = c.get(format!("{base}/api/settings")).send().await.unwrap();
    assert_eq!(res.status(), 401);
    let res = c.get(format!("{base}/api/settings")).header("cookie", &cookie).send().await.unwrap();
    assert_eq!(res.status(), 200);
    let settings: Value = res.json().await.unwrap();
    assert_eq!(settings["repo"], "acme/widgets");

    let post_settings = |form: Vec<(String, String)>| {
        let c = c.clone();
        let base = base.clone();
        let cookie = cookie.clone();
        async move {
            c.post(format!("{base}/api/settings"))
                .header("cookie", &cookie)
                .header("origin", base.clone())
                .form(&form)
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };

    let mut form = vec![
        ("csrf".to_string(), csrf.clone()),
        ("repo".to_string(), "other/repo".to_string()),
        ("spend_limit_usd".to_string(), "2".to_string()),
    ];
    let body = post_settings(form.clone()).await;
    assert_eq!(body["ok"], false);
    assert!(body["fields"]["repo"].is_string());

    form[1].1 = "acme/widgets".to_string();
    form[2].1 = "0".to_string();
    let body = post_settings(form.clone()).await;
    assert_eq!(body["ok"], false);
    assert!(body["fields"]["spend_limit_usd"].is_string());

    form[2].1 = "3.5".to_string();
    form.push(("label".to_string(), "bad".to_string()));
    let body = post_settings(form.clone()).await;
    assert_eq!(body["ok"], false);
    assert_eq!(body["fields"]["label"], "Pick another label.");

    form.pop();
    form.push(("label".to_string(), "good".to_string()));
    let body = post_settings(form.clone()).await;
    assert_eq!(body["ok"], true);
    let saved = fake.saved.lock().unwrap().clone();
    assert_eq!(saved.last().unwrap().get("label").map(String::as_str), Some("good"));
    assert!(saved.last().unwrap().get("csrf").is_none());

    let res = c.get(format!("{base}/api/output?ticket=41&after=0")).send().await.unwrap();
    assert_eq!(res.status(), 401);
    let res = c
        .get(format!("{base}/api/output?ticket=41&after=1"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let out: Value = res.json().await.unwrap();
    assert_eq!(out["lines"].as_array().unwrap().len(), 2);
    assert_eq!(out["lines"][0]["seq"], 2);
    assert_eq!(out["next"], 3);
}

#[tokio::test]
async fn sse_replay_resume_keepalive_limit_and_logout() {
    let fake = Fake::new();
    let srv = spawn({
        let fake = fake.clone();
        move |base| {
            Web::new(fake.clone(), Arc::new(PasswordLogin::new([("alice", "secret")])))
                .origins([base.clone(), "https://public.example".to_string()])
                .keepalive_secs(1)
        }
    })
    .await;
    let base = srv.base.clone();
    let c = client();
    let (cookie, csrf) = login_at(&base, "alice", "secret").await;

    let res = c.get(format!("{base}/api/stream")).send().await.unwrap();
    assert_eq!(res.status(), 401);
    assert!(res.headers().get("content-type").unwrap().to_str().unwrap().starts_with("application/json"));
    let res = c
        .get(format!("{base}/api/stream?ticket=41"))
        .header("cookie", &cookie)
        .header("origin", "https://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);
    assert!(res.headers().get("content-type").unwrap().to_str().unwrap().starts_with("application/json"));

    let res = c.get(format!("{base}/api/stream")).header("cookie", &cookie).send().await.unwrap();
    assert_eq!(res.status(), 200);
    assert!(res.headers().get("content-type").unwrap().to_str().unwrap().starts_with("text/event-stream"));
    let mut tickets_stream = SseReader::new(res);
    let ev = tickets_stream.next_event(Duration::from_secs(2)).await.unwrap().unwrap();
    assert_eq!(ev.event, "tickets");
    let initial: Value = serde_json::from_str(&ev.data).unwrap();
    assert_eq!(initial[0]["number"], 41);

    fake.changed(vec![json!({"number": 41, "status": "running"})]);
    let ev = tickets_stream.next_event(Duration::from_secs(2)).await.unwrap().unwrap();
    assert_eq!(ev.event, "tickets");
    let changed: Value = serde_json::from_str(&ev.data).unwrap();
    assert_eq!(changed[0]["status"], "running");

    let res = c
        .get(format!("{base}/api/stream?ticket=41"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    let mut stream = SseReader::new(res);
    for want in 1..=3 {
        let ev = stream.next_event(Duration::from_secs(2)).await.unwrap().unwrap();
        assert_eq!(ev.event, "output");
        assert_eq!(ev.id.as_deref(), Some(want.to_string().as_str()));
        let line: Value = serde_json::from_str(&ev.data).unwrap();
        assert_eq!(line["seq"], want);
        assert_eq!(line["kind"], ["plan", "edit", "run"][(want - 1) as usize]);
    }
    drop(stream);

    let res = c
        .get(format!("{base}/api/stream?ticket=41"))
        .header("cookie", &cookie)
        .header("last-event-id", "2")
        .send()
        .await
        .unwrap();
    let mut resumed = SseReader::new(res);
    let ev = resumed.next_event(Duration::from_secs(2)).await.unwrap().unwrap();
    assert_eq!(ev.event, "output");
    assert_eq!(ev.id.as_deref(), Some("3"));
    assert!(resumed.next_event(Duration::from_millis(150)).await.is_err(), "no duplicate line 3");

    fake.push_line(41, 4, "four");
    let ev = resumed.next_event(Duration::from_secs(2)).await.unwrap().unwrap();
    assert_eq!(ev.event, "output");
    assert_eq!(ev.id.as_deref(), Some("4"));
    let line: Value = serde_json::from_str(&ev.data).unwrap();
    assert_eq!(line["text"], "four");

    let mut saw_comment = false;
    for _ in 0..4 {
        match resumed.next_any(Duration::from_millis(1400)).await {
            Ok(Some(ev)) if ev.comment => {
                saw_comment = true;
                break;
            }
            Ok(Some(_)) => continue,
            _ => break,
        }
    }
    assert!(saw_comment, "expected a keepalive comment");

    let logout = c
        .post(format!("{base}/logout"))
        .header("cookie", &cookie)
        .header("origin", base.clone())
        .form(&[("csrf", csrf.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(logout.status(), 303);
    let mut ended = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
    while tokio::time::Instant::now() < deadline {
        match resumed.next_event(Duration::from_millis(500)).await {
            Ok(None) => {
                ended = true;
                break;
            }
            Ok(Some(_)) => continue,
            Err(_) => continue,
        }
    }
    assert!(ended, "logout should end the open stream");

    let srv20 = spawn({
        let fake = fake.clone();
        move |base| {
            Web::new(fake.clone(), Arc::new(PasswordLogin::new([("alice", "secret")])))
                .max_streams(20)
                .origins([base.clone(), "https://public.example".to_string()])
        }
    })
    .await;
    let base20 = srv20.base.clone();
    let (cookie20, _) = login_at(&base20, "alice", "secret").await;
    let mut held = Vec::new();
    for _ in 0..20 {
        let res = c
            .get(format!("{base20}/api/stream?ticket=41"))
            .header("cookie", &cookie20)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        held.push(res);
    }
    let res = c
        .get(format!("{base20}/api/stream?ticket=41"))
        .header("cookie", &cookie20)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 503);
    assert!(res.headers().get("content-type").unwrap().to_str().unwrap().starts_with("application/json"));
    let body: Value = res.json().await.unwrap();
    assert_eq!(body["ok"], false);
    drop(held);
}

#[tokio::test]
async fn github_button_renders_only_when_enabled() {
    struct GhLogin;
    #[async_trait]
    impl Login for GhLogin {
        async fn authenticate(&self, _u: &str, _p: &str) -> tf_web::LoginResult {
            tf_web::LoginResult::Invalid
        }
        fn github_enabled(&self) -> bool {
            true
        }
        async fn github_authorize_url(
            &self,
            state: &str,
            code_challenge: &str,
        ) -> Result<String, String> {
            Ok(format!(
                "https://github.example/login/oauth/authorize?state={state}&code_challenge={code_challenge}&code_challenge_method=S256"
            ))
        }
    }
    let fake = Fake::new();
    let srv = spawn(move |base| Web::new(fake.clone(), Arc::new(GhLogin)).origins([base.clone()]))
        .await;
    let html = client().get(format!("{}/login", srv.base)).send().await.unwrap().text().await.unwrap();
    assert!(html.contains(r#"<a class="btn" href="/auth/github">Continue with GitHub</a>"#));
    assert!(!html.contains("{{"));
    let res = client().get(format!("{}/auth/github", srv.base)).send().await.unwrap();
    assert_eq!(res.status(), 303);
    let loc = res.headers().get("location").unwrap().to_str().unwrap();
    assert!(loc.contains("code_challenge_method=S256"), "{loc}");
}

#[tokio::test]
async fn team_roles_attribution_and_overlapping_actions() {
    let fake = Fake::new();
    let srv = spawn(|base| {
        let passwords = PasswordLogin::new([
            ("alice", "a"), ("bob", "b"), ("eve", "e"), ("removed", "r"),
        ]);
        Web::new(fake.clone(), Arc::new(passwords))
            .origins([base])
            .password_roles(HashMap::from([
                ("alice".into(), Role::Admin),
                ("bob".into(), Role::Member),
                ("eve".into(), Role::Viewer),
            ]))
    }).await;
    let base = &srv.base;
    let c = client();
    let (alice, a) = login_at(base, "alice", "a").await;
    let (bob, b) = login_at(base, "bob", "b").await;
    let (eve, e) = login_at(base, "eve", "e").await;
    let removed = c.post(format!("{base}/login")).header("origin", base)
        .form(&[("username", "removed"), ("password", "r")]).send().await.unwrap();
    assert_eq!(removed.status(), 403);

    let post = |cookie: &str, csrf: &str, path: &str| {
        c.post(format!("{base}{path}"))
            .header("cookie", cookie)
            .header("origin", base)
            .form(&[("csrf", csrf), ("login", "alice"), ("role", "admin"), ("t", "42,41")])
            .send()
    };
    for path in ["/api/pause", "/api/resume", "/api/settings"] {
        assert_eq!(post(&bob, &b, path).await.unwrap().status(), 403);
    }
    assert_eq!(c.get(format!("{base}/api/settings")).header("cookie", &bob)
        .send().await.unwrap().status(), 403);
    for path in ["/api/retry?t=41", "/api/dismiss", "/api/answer?t=41", "/tickets/41/run-ci"] {
        assert_eq!(post(&eve, &e, path).await.unwrap().status(), 403);
    }
    assert!(fake.commands.lock().unwrap().is_empty());
    assert!(fake.saved.lock().unwrap().is_empty());

    let first = tokio::spawn(post(&bob, &b, "/api/message?t=41"));
    tokio::time::timeout(Duration::from_secs(3), fake.entered.notified()).await.unwrap();
    assert_eq!(post(&alice, &a, "/api/stop?t=41").await.unwrap().status(), 409);
    assert_eq!(post(&alice, &a, "/api/dismiss").await.unwrap().status(), 409);
    assert_eq!(post(&alice, &a, "/api/retry?t=42").await.unwrap().status(), 200);
    fake.release.notify_one();
    assert_eq!(first.await.unwrap().unwrap().status(), 200);
    assert_eq!(post(&alice, &a, "/api/stop?t=41").await.unwrap().status(), 200);
    assert_eq!(*fake.messages.lock().unwrap(), vec![(41, "local:bob".into())]);
    assert_eq!(*fake.commands.lock().unwrap(), vec![("retry".into(), Some(42)), ("stop".into(), Some(41))]);

    {
        let audit = fake.audit.lock().unwrap();
        assert_eq!(audit.len(), 3);
        assert_eq!(audit[1]["actor"], "bob");
        assert_eq!(audit[1]["tickets"], json!([41]));
        assert_eq!(audit[1]["outcome"], "ok");
    }
    let stream = |cookie: &str| c.get(format!("{base}/api/stream")).header("cookie", cookie).send();
    let mut reader = SseReader::new(stream(&alice).await.unwrap());
    let _second_tab = stream(&alice).await.unwrap();
    let _other = stream(&bob).await.unwrap();
    assert_eq!(reader.next_event(Duration::from_secs(3)).await.unwrap().unwrap().event, "tickets");
    let online = reader.next_event(Duration::from_secs(3)).await.unwrap().unwrap();
    assert_eq!(online.event, "online");
    assert_eq!(serde_json::from_str::<Value>(&online.data).unwrap(), json!(["alice", "bob"]));
    assert_eq!(post(&eve, &e, "/logout").await.unwrap().status(), 303);
}

#[tokio::test]
async fn restored_team_sessions_require_current_roles() {
    let file = std::env::temp_dir().join(format!("tf-team-{}.json", rand::random::<u64>()));
    let web = |base: String| {
        Web::new(Fake::new(), Arc::new(PasswordLogin::new([("team", "t")])))
            .origins([base])
            .session_file(&file)
    };
    let srv = spawn(|base| web(base).password_roles(HashMap::from([("team".into(), Role::Viewer)]))).await;
    let (cookie, _) = login_at(&srv.base, "team", "t").await;
    drop(srv);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }
    for roles in [Some(HashMap::new()), None] {
        let srv = spawn(|base| match roles {
            Some(roles) => web(base).password_roles(roles),
            None => web(base),
        }).await;
        let res = client().get(format!("{}/api/state", srv.base)).header("cookie", &cookie)
            .send().await.unwrap();
        assert_eq!(res.status(), 401);
    }
    std::fs::remove_file(file).unwrap();
}
