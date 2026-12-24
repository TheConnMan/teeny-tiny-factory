use super::*;
use axum::extract::{Path as AxPath, Query, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tf_core::JobStatus;
use tf_gate::SqliteLedger;

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct Standin {
    issues: Mutex<Vec<Value>>,
    comments: Mutex<HashMap<u64, Vec<Value>>>,
    next_id: AtomicU64,
}

impl Standin {
    fn new() -> Self {
        Self {
            issues: Mutex::new(Vec::new()),
            comments: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(100),
        }
    }
    fn add_issue(&self, number: u64, body: &str) {
        self.issues.lock().unwrap().push(json!({
            "number": number,
            "title": format!("Ticket {number}"),
            "body": body,
            "html_url": format!("https://github.com/o/r/issues/{number}"),
            "user": {"login": "reporter", "type": "User"},
            "created_at": "2026-01-01T00:00:00Z",
            "labels": [{"name": "teeny-tiny"}]
        }));
    }
    fn add_comment(&self, number: u64, login: &str, kind: &str, body: &str) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let c = json!({
            "id": id,
            "body": body,
            "created_at": "2026-01-01T00:00:01Z",
            "html_url": format!("https://github.com/o/r/issues/{number}#issuecomment-{id}"),
            "user": {"login": login, "type": kind}
        });
        self.comments.lock().unwrap().entry(number).or_default().push(c);
        id
    }
    fn edit_comment(&self, number: u64, id: u64, body: &str) {
        let mut map = self.comments.lock().unwrap();
        for c in map.entry(number).or_default().iter_mut() {
            if c.get("id").and_then(Value::as_u64) == Some(id) {
                c["body"] = json!(body);
            }
        }
    }
    fn comments_for(&self, number: u64) -> Vec<Value> {
        self.comments.lock().unwrap().get(&number).cloned().unwrap_or_default()
    }
}

async fn installation() -> Json<Value> {
    Json(json!({"id": 42}))
}
async fn access_token() -> Json<Value> {
    Json(json!({"token": "tok-secret", "expires_at": "2099-01-01T00:00:00Z"}))
}
async fn user() -> Json<Value> {
    Json(json!({"login": "tf-bot[bot]", "id": 999, "type": "Bot"}))
}
async fn repo() -> Json<Value> {
    Json(json!({"default_branch": "main"}))
}
async fn issues(State(st): State<Arc<Standin>>) -> Json<Value> {
    Json(Value::Array(st.issues.lock().unwrap().clone()))
}
async fn events(AxPath((_o, _r, number)): AxPath<(String, String, u64)>) -> Json<Value> {
    Json(json!([{
        "id": number * 10,
        "event": "labeled",
        "created_at": "2026-01-02T00:00:00Z",
        "actor": {"login": "alice"},
        "label": {"name": "teeny-tiny"}
    }]))
}
async fn comments(
    State(st): State<Arc<Standin>>,
    AxPath((_o, _r, number)): AxPath<(String, String, u64)>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let all = st.comments_for(number);
    let page: usize = q.get("page").and_then(|p| p.parse().ok()).unwrap_or(1).max(1);
    let per = 2usize;
    let start = (page - 1) * per;
    let slice: Vec<Value> = all.iter().skip(start).take(per).cloned().collect();
    let mut resp = Json(Value::Array(slice)).into_response();
    if start + per < all.len() {
        let link = format!(
            "</repos/o/r/issues/{number}/comments?per_page=100&page={}>; rel=\"next\"",
            page + 1
        );
        resp.headers_mut().insert(header::LINK, HeaderValue::from_str(&link).unwrap());
    }
    resp
}
async fn post_comment(
    State(st): State<Arc<Standin>>,
    AxPath((_o, _r, number)): AxPath<(String, String, u64)>,
    Json(body): Json<Value>,
) -> Json<Value> {
    let text = body.get("body").and_then(Value::as_str).unwrap_or("").to_string();
    let id = st.add_comment(number, "tf-bot[bot]", "Bot", &text);
    let c = st
        .comments_for(number)
        .into_iter()
        .find(|c| c.get("id").and_then(Value::as_u64) == Some(id))
        .unwrap();
    Json(c)
}

async fn spawn_standin(st: Arc<Standin>) -> String {
    let app = Router::new()
        .route("/repos/{o}/{r}/installation", get(installation))
        .route("/app/installations/{id}/access_tokens", post(access_token))
        .route("/user", get(user))
        .route("/repos/{o}/{r}", get(repo))
        .route("/repos/{o}/{r}/issues", get(issues))
        .route("/repos/{o}/{r}/pulls", get(|| async { Json(json!([])) }))
        .route("/repos/{o}/{r}/issues/{number}/events", get(events))
        .route(
            "/repos/{o}/{r}/issues/{number}/comments",
            get(comments).post(post_comment),
        )
        .with_state(st);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

struct TestCluster {
    jobs: Mutex<HashMap<u64, JobStatus>>,
}

impl TestCluster {
    fn new() -> Self {
        Self { jobs: Mutex::new(HashMap::new()) }
    }
    fn set_status(&self, run: u64, status: JobStatus) {
        self.jobs.lock().unwrap().insert(run, status);
    }
}

#[async_trait]
impl Cluster for TestCluster {
    async fn start_job(&self, run: u64, _token: &str, _timeout_secs: u64) -> PortResult<()> {
        self.jobs.lock().unwrap().entry(run).or_insert(JobStatus::Pending);
        Ok(())
    }
    async fn job_status(&self, run: u64) -> PortResult<JobStatus> {
        Ok(self.jobs.lock().unwrap().get(&run).cloned().unwrap_or(JobStatus::Missing))
    }
    async fn logs(&self, _run: u64, _since: u64) -> PortResult<Vec<String>> {
        Ok(Vec::new())
    }
    async fn delete_job(&self, run: u64) -> PortResult<()> {
        self.jobs.lock().unwrap().remove(&run);
        Ok(())
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let n = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("tf-factory-{name}-{n}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn test_pem() -> String {
    let out = std::process::Command::new("openssl")
        .args(["genpkey", "-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:2048"])
        .output()
        .expect("openssl genpkey");
    assert!(out.status.success(), "openssl genpkey failed");
    String::from_utf8(out.stdout).unwrap()
}

fn config(data_dir: PathBuf, secrets_dir: PathBuf) -> Config {
    Config {
        data_dir,
        secrets_dir,
        scripted: true,
        repo: "o/r".into(),
        label: "teeny-tiny".into(),
        planner_model: "planner-a".into(),
        implementer_model: "impl-b".into(),
        spend_limit_usd: 5.0,
        max_concurrent: 2,
        allowed: vec!["alice".into(), "bob".into()],
        channel: String::new(),
        gate_ip: "127.0.0.1".into(),
        namespace: "default".into(),
        agent_image: "x".into(),
        poll_secs: 15,
        run_retention_secs: 600,
        web_port: 0,
        gate_port: 0,
        proxy_port: 0,
    }
}

fn make_engine(
    cfg: &Config,
    store: tf_core::Store,
    forge: Arc<ForgeAdapter>,
    cluster: Arc<TestCluster>,
    workspace: Arc<WorkspaceAdapter>,
) -> Engine {
    let gate = Arc::new(GateAdapter {
        ledger: Arc::new(SqliteLedger::open(":memory:").unwrap()) as Arc<dyn Ledger>,
        tokens: Mutex::new(HashMap::new()),
    });
    Engine::new(store, forge.clone(), forge, cluster, gate, workspace)
        .with_data_dir(cfg.data_dir.clone())
        .with_agent_urls(cfg.gate_url(), cfg.proxy_url(), cfg.scripted)
}

#[tokio::test]
async fn joined_question_no_pr_and_answers_through_github() {
    let _g = crate::TEST_LOCK.lock().unwrap();
    let _env = ENV_LOCK.lock().unwrap();
    unsafe { std::env::set_var("TF_AGENT_NETWORK_CHECK", "0"); }
    let root = temp_dir("joined");
    let data_dir = root.join("data");
    let secrets = root.join("secrets");
    std::fs::create_dir_all(&data_dir).unwrap();
    std::fs::create_dir_all(&secrets).unwrap();
    std::fs::write(secrets.join("app.pem"), test_pem()).unwrap();
    std::fs::write(
        secrets.join("app.json"),
        r#"{"id":12345,"slug":"tf-bot"}"#,
    )
    .unwrap();
    let st = Arc::new(Standin::new());
    st.add_issue(41, "Please answer this.\nscripted: question");
    st.add_comment(41, "mallory", "User", "old stranger comment");
    let old_allowed = st.add_comment(41, "alice", "User", "old allowed comment");
    let base = spawn_standin(st.clone()).await;
    unsafe {
        std::env::set_var("TF_GITHUB_API", &base);
    }
    let cfg = config(data_dir.clone(), secrets);
    let forge = Arc::new(ForgeAdapter::new(cfg.clone(), None));
    let store = tf_core::Store::open_memory().unwrap();
    store.save_settings(&cfg.settings()).unwrap();
    let cluster = Arc::new(TestCluster::new());
    let workspace = Arc::new(WorkspaceAdapter { data_dir: data_dir.clone() });
    let engine = make_engine(&cfg, store.clone(), forge, cluster.clone(), workspace.clone());

    // First poll starts a run; the scripted agent asks a question.
    engine.tick().await.unwrap();
    let run1 = store.runs_for_ticket(41).unwrap().last().unwrap().id;
    assert_eq!(engine.ticket(41).unwrap().status, "running");
    cluster.set_status(run1, JobStatus::Succeeded);
    let run1_dir = data_dir.join("runs").join(run1.to_string());
    assert_eq!(tf_agent::run_in(&run1_dir).await, 0);
    engine.tick().await.unwrap();

    let view = engine.ticket(41).unwrap();
    assert_eq!(view.status, "question");
    assert_eq!(view.group, "needs");
    assert!(!view.question.is_empty());
    assert!(!view.recommendation.is_empty());
    assert!(!view.evidence.is_empty());
    assert_eq!(view.next.action, "answer");
    assert_eq!(view.ticket_url, "https://github.com/o/r/issues/41");
    let bot_comments: Vec<Value> = st
        .comments_for(41)
        .into_iter()
        .filter(|c| c["user"]["type"] == "Bot")
        .collect();
    assert_eq!(bot_comments.len(), 1, "exactly one question comment");
    let qbody = bot_comments[0]["body"].as_str().unwrap();
    assert!(qbody.contains("<!-- tf:run:"));
    assert!(qbody.contains(&view.question));
    assert!(qbody.contains("Recommendation:"));
    assert!(qbody.contains(&view.recommendation));
    assert!(qbody.contains("Evidence:"));
    assert!(qbody.contains(&view.evidence));
    let question_comment_id = bot_comments[0]["id"].as_u64().unwrap();

    // Stranger, bot's own comment, and editing an old comment do not start a run.
    st.add_comment(41, "mallory", "User", "Use PST");
    st.add_comment(41, "tf-bot[bot]", "Bot", "A note from the bot");
    st.edit_comment(41, old_allowed, "edited old allowed comment");
    engine.tick().await.unwrap();
    assert_eq!(store.runs_for_ticket(41).unwrap().len(), 1);
    assert_eq!(engine.ticket(41).unwrap().status, "question");

    // Two quick allowed answers while the service was down; a restarted
    // engine starts one run in a single poll whose task has both answers.
    st.add_comment(41, "bob", "User", "@tf-bot Use UTC please");
    st.add_comment(41, "alice", "User", "@tf-bot Also ISO dates");
    let forge2 = Arc::new(ForgeAdapter::new(cfg.clone(), None));
    let engine2 = make_engine(&cfg, store.clone(), forge2, cluster.clone(), workspace.clone());
    engine2.tick().await.unwrap();
    let runs = store.runs_for_ticket(41).unwrap();
    assert_eq!(runs.len(), 2, "one run for two quick answers");
    let run2 = runs[1].id;
    assert_eq!(engine2.ticket(41).unwrap().status, "running");
    let task: tf_core::Task = serde_json::from_str(
        &std::fs::read_to_string(data_dir.join("runs").join(run2.to_string()).join("task.json")).unwrap(),
    )
    .unwrap();
    assert!(task.comments.iter().any(|c| c.author == "ours" && c.text.contains(&view.question)));
    assert!(!task.comments.iter().any(|c| c.author == "mallory" || c.text == "old stranger comment"));
    assert!(!task.comments.iter().any(|c| c.text.contains("old stranger comment")));
    assert!(task.comments.iter().any(|c| c.author == "alice" && c.text == "edited old allowed comment"));
    assert!(task.comments.iter().any(|c| c.author == "bob" && c.text == "@\u{200b}tf-bot Use UTC please"));
    assert!(task.comments.iter().any(|c| c.author == "alice" && c.text == "@\u{200b}tf-bot Also ISO dates"));
    assert!(task.comments.iter().all(|c| c.text != "old allowed comment"));
    assert!(task.comments.iter().any(|c| c.author == "ours" && c.text.contains(&format!("<!-- tf:run:{}", run1))));
    assert!(question_comment_id > 0);

    // no_pr on a second ticket: one comment with reason and evidence, page shows both.
    st.add_issue(42, "Please decline this.\nscripted: no_pr");
    let old42 = st.add_comment(42, "alice", "User", "old comment on 42");
    engine2.tick().await.unwrap();
    let run3 = store.runs_for_ticket(42).unwrap().last().unwrap().id;
    cluster.set_status(run3, JobStatus::Succeeded);
    let run3_dir = data_dir.join("runs").join(run3.to_string());
    assert_eq!(tf_agent::run_in(&run3_dir).await, 0);
    engine2.tick().await.unwrap();
    let view42 = engine2.ticket(42).unwrap();
    assert_eq!(view42.status, "no_pr");
    assert!(!view42.evidence.is_empty());
    let reason_text = view42.evidence.split("\n\n").next().unwrap_or("").to_string();
    assert!(!reason_text.is_empty());
    assert_eq!(view42.next.action, "clear");
    assert!(view42.can_retry);
    let bot42: Vec<Value> = st
        .comments_for(42)
        .into_iter()
        .filter(|c| c["user"]["type"] == "Bot")
        .collect();
    assert_eq!(bot42.len(), 1, "exactly one no_pr comment");
    let nbody = bot42[0]["body"].as_str().unwrap();
    assert!(nbody.contains("<!-- tf:run:"));
    assert!(nbody.contains(&reason_text));
    assert!(nbody.contains("Evidence:"));
    if let Some(ev_part) = view42.evidence.split("\n\n").nth(1) {
        assert!(nbody.contains(ev_part));
    }

    // Old comment and stranger comment do not start work; allowed comment does.
    engine2.tick().await.unwrap();
    assert_eq!(store.runs_for_ticket(42).unwrap().len(), 1);
    st.edit_comment(42, old42, "edited old comment on 42");
    st.add_comment(42, "mallory", "User", "@tf-bot Please retry");
    st.add_comment(42, "bob", "User", "Just discussing this.");
    engine2.tick().await.unwrap();
    assert_eq!(store.runs_for_ticket(42).unwrap().len(), 1);
    st.add_comment(42, "bob", "User", "@tf-bot Try again with X");
    engine2.tick().await.unwrap();
    let runs42 = store.runs_for_ticket(42).unwrap();
    assert_eq!(runs42.len(), 2);
    let run4 = runs42[1].id;
    assert_eq!(engine2.ticket(42).unwrap().status, "running");
    let task4: tf_core::Task = serde_json::from_str(
        &std::fs::read_to_string(data_dir.join("runs").join(run4.to_string()).join("task.json")).unwrap(),
    )
    .unwrap();
    assert!(task4.comments.iter().any(|c| c.author == "bob" && c.text == "@\u{200b}tf-bot Try again with X"));
    assert!(task4.comments.iter().any(|c| c.author == "ours" && c.text.contains(&reason_text)));

    // Finish the second no_pr run, then Retry starts the next run too.
    cluster.set_status(run4, JobStatus::Succeeded);
    let run4_dir = data_dir.join("runs").join(run4.to_string());
    assert_eq!(tf_agent::run_in(&run4_dir).await, 0);
    engine2.tick().await.unwrap();
    assert_eq!(engine2.ticket(42).unwrap().status, "no_pr");
    engine2.retry(42).await.unwrap();
    engine2.tick().await.unwrap();
    assert_eq!(store.runs_for_ticket(42).unwrap().len(), 3);
    assert_eq!(engine2.ticket(42).unwrap().status, "running");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn config_requires_repo_owner_name_and_allowed_logins() {
    let _g = crate::TEST_LOCK.lock().unwrap();
    let _env = ENV_LOCK.lock().unwrap();
    let keys = ["TF_REPO", "TF_REPO_OWNER", "TF_REPO_NAME", "TF_ALLOWED_LOGINS"];
    let old: Vec<(&str, Option<String>)> = keys.iter().map(|k| (*k, std::env::var(k).ok())).collect();
    for k in keys {
        unsafe { std::env::remove_var(k); }
    }
    let err = Config::from_env().unwrap_err();
    assert!(err.contains("TF_REPO_OWNER") && err.contains("TF_REPO_NAME"), "{err}");
    unsafe {
        std::env::set_var("TF_REPO_OWNER", "o");
        std::env::set_var("TF_REPO_NAME", "r");
    }
    let err = Config::from_env().unwrap_err();
    assert!(err.contains("TF_ALLOWED_LOGINS"), "{err}");
    unsafe { std::env::set_var("TF_ALLOWED_LOGINS", "alice, bob"); }
    let cfg = Config::from_env().unwrap();
    assert_eq!(cfg.repo, "o/r");
    assert_eq!(cfg.allowed, vec!["alice".to_string(), "bob".to_string()]);
    for (k, v) in old {
        match v {
            Some(v) => unsafe { std::env::set_var(k, v); },
            None => unsafe { std::env::remove_var(k); },
        }
    }
}

#[tokio::test]
async fn workspace_remove_reports_folder_failure() {
    let _g = crate::TEST_LOCK.lock().unwrap();
    let root = temp_dir("remove-fail");
    std::fs::create_dir_all(root.join("runs")).unwrap();
    std::fs::write(root.join("runs/1"), "not a folder").unwrap();
    let ws = WorkspaceAdapter { data_dir: root.clone() };
    assert!(ws.remove(1).await.is_err());
    assert!(root.join("runs/1").exists());
    let _ = std::fs::remove_dir_all(&root);
}
