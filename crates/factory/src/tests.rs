use super::*;
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::process::Command as StdCommand;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::extract::{Path as AxPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use serde_json::{json, Value};

#[derive(Default)]
struct Gh {
    issues: Mutex<Vec<Value>>,
    comments: Mutex<HashMap<u64, Vec<Value>>>,
    prs: Mutex<Vec<Value>>,
    next_comment: AtomicU64,
    next_pr: AtomicU64,
    allow_ci: AtomicBool,
    no_workflows: AtomicBool,
    ci_fail: AtomicBool,
    merge_conflict: AtomicBool,
    merge_calls: Mutex<Vec<Value>>,
    workflow_b64: Mutex<String>,
    oauth_token: Mutex<String>,
    oauth_refresh: Mutex<String>,
    oauth_login: Mutex<String>,
    user_token_revoked: AtomicBool,
    oauth_token_requests: Mutex<Vec<String>>,
    refresh_calls: AtomicU64,
    user_comment_calls: AtomicU64,
}

impl Gh {
    fn add_issue(&self, n: u64) {
        self.issues.lock().unwrap().push(json!({
            "number": n,
            "title": format!("Ticket {n}"),
            "body": "Please fix this.",
            "html_url": format!("https://example.test/o/r/issues/{n}"),
            "user": {"login": "reporter", "type": "User"},
            "created_at": "2026-01-01T00:00:00Z",
            "labels": [{"name": "tf"}]
        }));
    }
    fn remove_issue(&self, n: u64) {
        self.issues.lock().unwrap().retain(|i| i["number"].as_u64() != Some(n));
    }
    fn comments_for(&self, n: u64) -> Vec<Value> {
        self.comments.lock().unwrap().get(&n).cloned().unwrap_or_default()
    }
    fn pr_count(&self) -> usize {
        self.prs.lock().unwrap().len()
    }
    fn user_token(&self) -> String {
        let t = self.oauth_token.lock().unwrap().clone();
        if t.is_empty() { "user-token-1".into() } else { t }
    }
    fn refresh_token(&self) -> String {
        let t = self.oauth_refresh.lock().unwrap().clone();
        if t.is_empty() { "refresh-1".into() } else { t }
    }
    fn user_login(&self) -> String {
        let l = self.oauth_login.lock().unwrap().clone();
        if l.is_empty() { "alice".into() } else { l }
    }
}

async fn gh_installation() -> Json<Value> {
    Json(json!({"id": 42}))
}
async fn gh_token() -> Json<Value> {
    Json(json!({"token": "ghs-test", "expires_at": "2099-01-01T00:00:00Z"}))
}
async fn gh_user(State(st): State<Arc<Gh>>, headers: HeaderMap) -> Response {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if auth == format!("Bearer {}", st.user_token()) {
        if st.user_token_revoked.load(Ordering::SeqCst) {
            return (StatusCode::UNAUTHORIZED, Json(json!({"message": "Bad credentials"})))
                .into_response();
        }
        return Json(json!({"login": st.user_login(), "id": 10, "type": "User"}))
            .into_response();
    }
    Json(json!({"login": "tf-bot[bot]", "id": 9, "type": "Bot"})).into_response()
}

async fn gh_oauth_token(State(st): State<Arc<Gh>>, body: Bytes) -> Response {
    let text = String::from_utf8_lossy(&body).to_string();
    st.oauth_token_requests.lock().unwrap().push(text.clone());
    if text.contains("grant_type=refresh_token") {
        let n = st.refresh_calls.fetch_add(1, Ordering::SeqCst) + 2;
        *st.oauth_token.lock().unwrap() = format!("user-token-{n}");
        return Json(json!({
            "access_token": st.user_token(),
            "token_type": "bearer",
            "refresh_token": st.refresh_token(),
            "expires_in": 3600,
            "refresh_token_expires_in": 86400,
        }))
        .into_response();
    }
    if !text.contains("code=good-code") || !text.contains("code_verifier=") {
        return Json(json!({
            "error": "bad_verification_code",
            "error_description": "The code passed is incorrect or expired."
        }))
        .into_response();
    }
    Json(json!({
        "access_token": st.user_token(),
        "token_type": "bearer",
        "refresh_token": st.refresh_token(),
        "expires_in": 3600,
        "refresh_token_expires_in": 86400,
    }))
    .into_response()
}
async fn gh_repo() -> Json<Value> {
    Json(json!({"default_branch": "main"}))
}
async fn gh_issues(State(st): State<Arc<Gh>>) -> Json<Value> {
    Json(Value::Array(st.issues.lock().unwrap().clone()))
}
async fn gh_events(AxPath((_o, _r, n)): AxPath<(String, String, u64)>) -> Json<Value> {
    Json(json!([{
        "id": 100 + n,
        "event": "labeled",
        "created_at": "2026-01-02T00:00:00Z",
        "actor": {"login": "alice"},
        "label": {"name": "tf"}
    }]))
}
async fn gh_comments(
    State(st): State<Arc<Gh>>,
    AxPath((_o, _r, n)): AxPath<(String, String, u64)>,
) -> Json<Value> {
    Json(Value::Array(st.comments_for(n)))
}
async fn gh_post_comment(
    State(st): State<Arc<Gh>>,
    AxPath((_o, _r, n)): AxPath<(String, String, u64)>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let as_user = auth == format!("Bearer {}", st.user_token());
    if as_user && st.user_token_revoked.load(Ordering::SeqCst) {
        return (StatusCode::UNAUTHORIZED, Json(json!({"message": "Bad credentials"})))
            .into_response();
    }
    let (login, kind) = if as_user {
        st.user_comment_calls.fetch_add(1, Ordering::SeqCst);
        (st.user_login(), "User")
    } else {
        ("tf-bot[bot]".to_string(), "Bot")
    };
    let id = st.next_comment.fetch_add(1, Ordering::SeqCst) + 1;
    let c = json!({
        "id": id,
        "body": body.get("body").and_then(Value::as_str).unwrap_or(""),
        "created_at": "2026-01-03T00:00:00Z",
        "html_url": format!("https://example.test/o/r/issues/{n}#c{id}"),
        "user": {"login": login, "type": kind}
    });
    st.comments.lock().unwrap().entry(n).or_default().push(c.clone());
    Json(c).into_response()
}
async fn gh_list_pulls(
    State(st): State<Arc<Gh>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let head = q.get("head").cloned().unwrap_or_default();
    let branch = head.split(':').nth(1).unwrap_or("").to_string();
    let list: Vec<Value> = st
        .prs
        .lock()
        .unwrap()
        .iter()
        .filter(|p| p["head"]["ref"].as_str() == Some(branch.as_str()))
        .cloned()
        .collect();
    Json(Value::Array(list))
}
async fn gh_create_pull(State(st): State<Arc<Gh>>, Json(body): Json<Value>) -> Json<Value> {
    let n = st.next_pr.fetch_add(1, Ordering::SeqCst) + 1;
    let branch = body.get("head").and_then(Value::as_str).unwrap_or("");
    let pr = json!({
        "number": n,
        "html_url": format!("https://example.test/o/r/pull/{n}"),
        "state": "open",
        "merged": false,
        "mergeable": true,
        "mergeable_state": "clean",
        "head": {"ref": branch, "sha": format!("sha-{n}")},
        "base": {"ref": "main"},
        "draft": false
    });
    st.prs.lock().unwrap().push(pr.clone());
    Json(pr)
}
async fn gh_get_pull(
    State(st): State<Arc<Gh>>,
    AxPath((_o, _r, n)): AxPath<(String, String, u64)>,
) -> Json<Value> {
    if let Some(pr) = st
        .prs
        .lock()
        .unwrap()
        .iter()
        .find(|p| p["number"].as_u64() == Some(n))
    {
        return Json(pr.clone());
    }
    Json(json!({"number": n, "state": "closed", "merged": false}))
}
async fn gh_workflow_file(State(st): State<Arc<Gh>>) -> Response {
    let content = st.workflow_b64.lock().unwrap().clone();
    Json(json!({
        "name": "tiny-factory.yaml",
        "encoding": "base64",
        "content": content,
    }))
    .into_response()
}
async fn gh_workflows(State(st): State<Arc<Gh>>) -> Response {
    if st.no_workflows.load(Ordering::SeqCst) {
        return (StatusCode::NOT_FOUND, Json(json!({"message": "Not Found"}))).into_response();
    }
    Json(json!([{"name": "ci.yml", "type": "file"}])).into_response()
}
async fn gh_runs(State(st): State<Arc<Gh>>) -> Response {
    if !st.allow_ci.load(Ordering::SeqCst) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"message": "Resource not accessible by integration"})),
        )
            .into_response();
    }
    let conclusion = if st.ci_fail.load(Ordering::SeqCst) { "failure" } else { "success" };
    Json(json!({
        "total_count": 1,
        "workflow_runs": [{"status": "completed", "conclusion": conclusion}]
    }))
    .into_response()
}
async fn gh_checks(State(st): State<Arc<Gh>>) -> Response {
    if !st.allow_ci.load(Ordering::SeqCst) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"message": "Resource not accessible by integration"})),
        )
            .into_response();
    }
    Json(json!({"total_count": 0, "check_runs": []})).into_response()
}
async fn gh_merge(
    State(st): State<Arc<Gh>>,
    AxPath((_o, _r, n)): AxPath<(String, String, u64)>,
    Json(body): Json<Value>,
) -> Response {
    let mut prs = st.prs.lock().unwrap();
    let Some(pr) = prs.iter_mut().find(|p| p["number"].as_u64() == Some(n)) else {
        return (StatusCode::NOT_FOUND, Json(json!({"message": "Not Found"}))).into_response();
    };
    if pr["merged"].as_bool() == Some(true) {
        return (
            StatusCode::METHOD_NOT_ALLOWED,
            Json(json!({"message": "Pull request is already merged"})),
        )
            .into_response();
    }
    if st.merge_conflict.load(Ordering::SeqCst) {
        return (
            StatusCode::CONFLICT,
            Json(json!({"message": "Merge conflict"})),
        )
            .into_response();
    }
    let head = pr["head"]["sha"].as_str().unwrap_or("");
    let sha = body.get("sha").and_then(Value::as_str).unwrap_or("");
    if sha != head {
        return (
            StatusCode::CONFLICT,
            Json(json!({"message": "Head branch was modified. Review and resubmit the pull request."})),
        )
            .into_response();
    }
    st.merge_calls.lock().unwrap().push(body);
    pr["state"] = json!("closed");
    pr["merged"] = json!(true);
    Json(json!({"merged": true, "message": "Pull request successfully merged"})).into_response()
}

#[derive(Default)]
struct KubeSt {
    jobs: Mutex<HashMap<String, Value>>,
    pods: Mutex<HashMap<String, Value>>,
    logs: Mutex<HashMap<String, Vec<String>>>,
    fail_delete: AtomicBool,
    delete_calls: Mutex<Vec<String>>,
}

impl KubeSt {
    fn job_for_run(&self, run: &str) -> Option<String> {
        self.jobs.lock().unwrap().iter().find_map(|(name, job)| {
            (job["metadata"]["labels"]["run"].as_str() == Some(run)).then(|| name.clone())
        })
    }
    fn set_pod(&self, run: &str, status: Value) {
        for pod in self.pods.lock().unwrap().values_mut() {
            if pod["metadata"]["labels"]["run"].as_str() == Some(run) {
                pod["status"] = status.clone();
            }
        }
    }
}

async fn kube_start_job(
    State(st): State<Arc<KubeSt>>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let meta = body.get("metadata").cloned().unwrap_or_else(|| json!({}));
    let name = meta["name"].as_str().unwrap_or("job").to_string();
    let labels = meta.get("labels").cloned().unwrap_or_else(|| json!({}));
    let run = labels["run"].as_str().unwrap_or("").to_string();
    st.jobs.lock().unwrap().insert(
        name.clone(),
        json!({"metadata": meta, "status": {"active": 1}}),
    );
    let pod = json!({
        "metadata": {
            "name": format!("{name}-pod"),
            "labels": labels,
            "creationTimestamp": "2026-01-01T00:00:00Z"
        },
        "status": {
            "phase": "Running",
            "containerStatuses": [{"state": {"running": {}}}]
        }
    });
    st.pods.lock().unwrap().insert(format!("{name}-pod"), pod);
    st.logs.lock().unwrap().entry(run).or_default();
    (StatusCode::CREATED, Json(json!({})))
}

async fn kube_get_job(
    State(st): State<Arc<KubeSt>>,
    AxPath((_ns, name)): AxPath<(String, String)>,
) -> (StatusCode, Json<Value>) {
    match st.jobs.lock().unwrap().get(&name) {
        Some(j) => (StatusCode::OK, Json(j.clone())),
        None => (StatusCode::NOT_FOUND, Json(json!({}))),
    }
}

async fn kube_pods(
    State(st): State<Arc<KubeSt>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let sel = q.get("labelSelector").cloned().unwrap_or_default();
    let run = sel
        .split(',')
        .find_map(|p| p.strip_prefix("run="))
        .unwrap_or("")
        .to_string();
    let items: Vec<Value> = st
        .pods
        .lock()
        .unwrap()
        .values()
        .filter(|p| p["metadata"]["labels"]["run"].as_str() == Some(run.as_str()))
        .cloned()
        .collect();
    Json(json!({"items": items}))
}

async fn kube_log(
    State(st): State<Arc<KubeSt>>,
    AxPath((_ns, name)): AxPath<(String, String)>,
) -> String {
    let run = st
        .pods
        .lock()
        .unwrap()
        .get(&name)
        .and_then(|p| p["metadata"]["labels"]["run"].as_str().map(String::from))
        .unwrap_or_default();
    let lines = st.logs.lock().unwrap().get(&run).cloned().unwrap_or_default();
    lines
        .iter()
        .map(|l| format!("2026-01-01T00:00:01Z {l}\n"))
        .collect()
}

async fn kube_delete_job(
    State(st): State<Arc<KubeSt>>,
    AxPath((_ns, name)): AxPath<(String, String)>,
) -> (StatusCode, Json<Value>) {
    if st.fail_delete.load(Ordering::SeqCst) {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"message": "nope"})));
    }
    let run = st
        .jobs
        .lock()
        .unwrap()
        .remove(&name)
        .and_then(|j| j["metadata"]["labels"]["run"].as_str().map(String::from));
    st.delete_calls.lock().unwrap().push(name);
    if let Some(run) = run {
        st.pods
            .lock()
            .unwrap()
            .retain(|_, p| p["metadata"]["labels"]["run"].as_str() != Some(run.as_str()));
    }
    (StatusCode::OK, Json(json!({})))
}

async fn kube_delete_pod(
    State(st): State<Arc<KubeSt>>,
    AxPath((_ns, name)): AxPath<(String, String)>,
) -> (StatusCode, Json<Value>) {
    st.pods.lock().unwrap().remove(&name);
    (StatusCode::OK, Json(json!({})))
}

fn test_key() -> String {
    static KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    KEY.get_or_init(|| {
        let out = StdCommand::new("openssl")
            .args(["genpkey", "-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:2048"])
            .output()
            .expect("openssl");
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    })
    .clone()
}

fn git(cwd: &Path, args: &[&str]) -> String {
    let out = StdCommand::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("HOME", "/nonexistent")
        .env("GIT_AUTHOR_NAME", "seed")
        .env("GIT_AUTHOR_EMAIL", "seed@example.com")
        .env("GIT_COMMITTER_NAME", "seed")
        .env("GIT_COMMITTER_EMAIL", "seed@example.com")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn files_containing(root: &Path, needle: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    fn walk(root: &Path, dir: &Path, needle: &str, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return; };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(root, &p, needle, out);
            } else if let Ok(bytes) = std::fs::read(&p) {
                if bytes.windows(needle.len()).any(|w| w == needle.as_bytes()) {
                    out.push(p.strip_prefix(root).unwrap_or(&p).to_path_buf());
                }
            }
        }
    }
    walk(root, root, needle, &mut out);
    out
}

async fn post_form(c: &reqwest::Client, url: &str, base: &str, cookie: &str, csrf: &str) -> Value {
    c.post(url)
        .header("cookie", cookie)
        .header("origin", base)
        .form(&[("csrf", csrf)])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

async fn get_state(c: &reqwest::Client, base: &str, cookie: &str) -> Value {
    c.get(format!("{base}/api/state"))
        .header("cookie", cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

fn ticket(state: &Value, n: u64) -> Option<Value> {
    state["tickets"]
        .as_array()?
        .iter()
        .find(|t| t["number"].as_u64() == Some(n))
        .cloned()
}

#[tokio::test]
async fn buttons_work_over_http_with_fake_cluster_and_github_standin() {
    let _g = crate::TEST_LOCK.lock().unwrap();
    let root = std::env::temp_dir().join(format!(
        "tf-factory-test-{}",
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
    ));
    let data_dir = root.join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    let seed = root.join("seed");
    std::fs::create_dir_all(&seed).unwrap();
    std::fs::write(seed.join("hello.txt"), "hello\n").unwrap();
    let bare = root.join("remotes/o/r.git");
    std::fs::create_dir_all(bare.parent().unwrap()).unwrap();
    git(&root, &["init", "--bare", bare.to_str().unwrap()]);
    git(&seed, &["init", "-b", "main"]);
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "-m", "initial"]);
    git(&seed, &["remote", "add", "origin", bare.to_str().unwrap()]);
    git(&seed, &["push", "origin", "main"]);
    let web_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", web_listener.local_addr().unwrap());

    let gh = Arc::new(Gh::default());
    let gh_app = Router::new()
        .route("/repos/{o}/{r}/installation", get(gh_installation))
        .route("/app/installations/{id}/access_tokens", post(gh_token))
        .route("/login/oauth/access_token", post(gh_oauth_token))
        .route("/user", get(gh_user))
        .route("/repos/{o}/{r}", get(gh_repo))
        .route("/repos/{o}/{r}/issues", get(gh_issues))
        .route("/repos/{o}/{r}/issues/{n}/events", get(gh_events))
        .route(
            "/repos/{o}/{r}/issues/{n}/comments",
            get(gh_comments).post(gh_post_comment),
        )
        .route(
            "/repos/{o}/{r}/pulls",
            get(gh_list_pulls).post(gh_create_pull),
        )
        .route("/repos/{o}/{r}/pulls/{n}", get(gh_get_pull))
        .route("/repos/{o}/{r}/pulls/{n}/merge", axum::routing::put(gh_merge))
        .route("/repos/{o}/{r}/contents/.github/workflows", get(gh_workflows))
        .route("/repos/{o}/{r}/contents/tiny-factory.yaml", get(gh_workflow_file))
        .route("/repos/{o}/{r}/actions/runs", get(gh_runs))
        .route("/repos/{o}/{r}/commits/{sha}/check-runs", get(gh_checks))
        .with_state(gh.clone());
    let gh_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gh_url = format!("http://{}", gh_listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(gh_listener, gh_app).await;
    });
    let oauth = crate::github_auth::OAuthRuntime::from_parts(
        "test-client",
        "client-secret-xyz",
        &base,
        vec!["alice".to_string()],
        &gh_url,
        "o/r",
        &data_dir,
    )
    .unwrap();

    let kube_st = Arc::new(KubeSt::default());
    let kube_app = Router::new()
        .route("/apis/batch/v1/namespaces/{ns}/jobs", post(kube_start_job))
        .route(
            "/apis/batch/v1/namespaces/{ns}/jobs/{name}",
            get(kube_get_job).delete(kube_delete_job),
        )
        .route("/api/v1/namespaces/{ns}/pods", get(kube_pods))
        .route(
            "/api/v1/namespaces/{ns}/pods/{name}",
            axum::routing::delete(kube_delete_pod),
        )
        .route("/api/v1/namespaces/{ns}/pods/{name}/log", get(kube_log))
        .with_state(kube_st.clone());
    let kube_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let kube_url = format!("http://{}", kube_listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(kube_listener, kube_app).await;
    });

    let forge = Arc::new(ForgeAdapter {
        cfg: Some(ForgeCfg {
            api: gh_url.clone(),
            git_base: Some(format!("file://{}", root.join("remotes").display())),
            owner: "o".into(),
            name: "r".into(),
            app_id: 12345,
            pem: test_key(),
            bot_login: Some("tf-bot[bot]".into()),
        }),
        current: Mutex::new(None),
        oauth: Some(oauth.clone()),
    });
    let kube = tf_kube::Kube::with_base_url(
        kube_url,
        tf_kube::Config {
            namespace: "factory".into(),
            agent_image: "img".into(),
            pvc_name: "data".into(),
            limits: tf_kube::Limits::default(),
        },
    )
    .unwrap();
    let cluster = Arc::new(ClusterAdapter {
        kube: Some(kube),
        scripted: false,
        forge: forge.clone(),
        data_dir: data_dir.clone(),
    });
    let ledger = Arc::new(tf_gate::MemoryLedger::new());
    let ledger_dyn: Arc<dyn Ledger> = ledger.clone();
    let gate = Arc::new(GateAdapter {
        ledger: ledger_dyn,
        tokens: Mutex::new(HashMap::new()),
    });
    let workspace = Arc::new(WorkspaceAdapter { data_dir: data_dir.clone() });
    let db_path = data_dir.join("factory.db");
    let store = tf_core::Store::open(&db_path).unwrap();
    store
        .save_settings(&Settings {
            repo: "o/r".into(),
            label: "tf".into(),
            channel: "dev".into(),
            planner_model: "p1".into(),
            implementer_model: "i1".into(),
            spend_limit_usd: 5.0,
            max_concurrent: 2,
            people: vec![Person { github: "alice".into(), chat: "alice".into() }],
            update_prs: "when_needed".into(),
            base_branch: "main".into(),
            auto_ci: false,
        })
        .unwrap();
    let engine = Arc::new(
        Engine::new(store, forge.clone(), cluster, gate.clone(), workspace)
            .with_data_dir(data_dir.clone())
            .with_agent_urls("http://gate:8081/v1", "http://proxy:8082", false)
            .with_retry_base(0),
    );
    let backend = BackendAdapter::new(engine.clone());
    let web = Web::new(
        backend,
        Arc::new(crate::github_auth::GitHubLogin::new(
            PasswordLogin::new([("alice", "secret")]),
            Some(oauth.clone()),
        )),
    )
    .origins([base.clone()])
    .into_router();
    let base_for_spawn = base.clone();
    tokio::spawn(async move {
        let _ = axum::serve(web_listener, web).await;
    });
    let c = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let res = c
        .post(format!("{base_for_spawn}/login"))
        .header("origin", &base_for_spawn)
        .form(&[("username", "alice"), ("password", "secret")])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);
    let cookie = res.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let state0 = get_state(&c, &base_for_spawn, &cookie).await;
    let csrf = state0["csrf"].as_str().unwrap().to_string();
    let post = |path: &str| {
        let c = c.clone();
        let base = base_for_spawn.clone();
        let cookie = cookie.clone();
        let csrf = csrf.clone();
        let url = format!("{base}{path}");
        async move { post_form(&c, &url, &base, &cookie, &csrf).await }
    };

    // Stop while planning/running.
    gh.add_issue(1);
    engine.tick().await.unwrap();
    let run1 = engine.store().latest_run(1).unwrap().unwrap().id;
    let token1 = gate.tokens.lock().unwrap().get(&run1).cloned().unwrap();
    assert!(kube_st.job_for_run(&run1.to_string()).is_some());
    let started = Instant::now();
    assert_eq!(post("/api/stop?t=1").await["ok"], true);
    assert!(started.elapsed() < Duration::from_secs(2));
    let st = get_state(&c, &base_for_spawn, &cookie).await;
    assert_eq!(ticket(&st, 1).unwrap()["status"], "stopped");
    assert!(kube_st.job_for_run(&run1.to_string()).is_none());
    assert!(gate.tokens.lock().unwrap().get(&run1).is_none());
    assert!(ledger.resolve(&token1).is_none());

    // Retry twice starts one new run.
    assert_eq!(post("/api/retry?t=1").await["ok"], true);
    assert_eq!(post("/api/retry?t=1").await["ok"], true);
    engine.tick().await.unwrap();
    assert_eq!(engine.store().runs_for_ticket(1).unwrap().len(), 2);
    let run1b = engine.store().latest_run(1).unwrap().unwrap().id;
    assert!(kube_st.job_for_run(&run1b.to_string()).is_some());

    // Failed job delete is retried until gone.
    kube_st.fail_delete.store(true, Ordering::SeqCst);
    assert_eq!(post("/api/stop?t=1").await["ok"], true);
    assert!(kube_st.job_for_run(&run1b.to_string()).is_some());
    kube_st.fail_delete.store(false, Ordering::SeqCst);
    engine.tick().await.unwrap();
    assert!(kube_st.job_for_run(&run1b.to_string()).is_none());

    // Dismiss moves to done and stays there.
    gh.add_issue(2);
    engine.tick().await.unwrap();
    let run2 = engine.store().latest_run(2).unwrap().unwrap().id;
    kube_st.set_pod(
        &run2.to_string(),
        json!({"phase": "Failed", "containerStatuses": [{"state": {"terminated": {"exitCode": 1, "reason": "Error"}}}]}),
    );
    engine.tick().await.unwrap();
    let st = get_state(&c, &base_for_spawn, &cookie).await;
    assert_eq!(ticket(&st, 2).unwrap()["group"], "needs");
    assert_eq!(post("/tickets/2/dismiss").await["ok"], true);
    engine.tick().await.unwrap();
    let st = get_state(&c, &base_for_spawn, &cookie).await;
    assert_eq!(ticket(&st, 2).unwrap()["group"], "done");
    assert_eq!(post("/api/retry?t=2").await["ok"], false);
    assert_eq!(engine.store().runs_for_ticket(2).unwrap().len(), 1);

    // Pause starts nothing new; resume carries on.
    assert_eq!(post("/api/pause").await["ok"], true);
    gh.add_issue(3);
    engine.tick().await.unwrap();
    let st = get_state(&c, &base_for_spawn, &cookie).await;
    assert_eq!(st["paused"], true);
    assert!(ticket(&st, 3).is_none());
    assert_eq!(post("/api/resume").await["ok"], true);
    engine.tick().await.unwrap();
    let st = get_state(&c, &base_for_spawn, &cookie).await;
    assert_eq!(ticket(&st, 3).unwrap()["status"], "running");

    // Settings refused by field name, then apply to next run and persist.
    let mut form = vec![
        ("csrf".to_string(), csrf.clone()),
        ("repo".to_string(), "o/r".to_string()),
        ("label".to_string(), "tf".to_string()),
        ("max_concurrent".to_string(), "0".to_string()),
    ];
    let body: Value = c
        .post(format!("{base_for_spawn}/api/settings"))
        .header("cookie", &cookie)
        .header("origin", &base_for_spawn)
        .form(&form)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body["ok"], false);
    assert!(body["fields"]["max_concurrent"].is_string());
    form[3].1 = "2".to_string();
    form.push(("spend_limit_usd".to_string(), "0".to_string()));
    let body: Value = c
        .post(format!("{base_for_spawn}/api/settings"))
        .header("cookie", &cookie)
        .header("origin", &base_for_spawn)
        .form(&form)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body["ok"], false);
    assert!(body["fields"]["spend_limit_usd"].is_string());
    form.pop();
    form.push(("spend_limit_usd".to_string(), "5".to_string()));
    form.push(("planner_model".to_string(), "p2".to_string()));
    form.push(("implementer_model".to_string(), "i2".to_string()));
    let body: Value = c
        .post(format!("{base_for_spawn}/api/settings"))
        .header("cookie", &cookie)
        .header("origin", &base_for_spawn)
        .form(&form)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body["ok"], true);
    let settings_body: Value = c
        .get(format!("{base_for_spawn}/api/settings"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(settings_body["update_prs"], "when_needed", "missing field keeps the current setting");
    assert_eq!(settings_body["auto_ci"], false);
    assert_eq!(settings_body["base_branch"], "main");
    assert_eq!(settings_body["workflow"], "", "no workflow file reads as empty");
    assert_eq!(settings_body["workflow_error"], "");
    assert_eq!(settings_body["workflow_unused"], json!([]));
    assert_eq!(settings_body["workflow_steps"][0]["name"], "Plan");
    assert_eq!(settings_body["workflow_steps"][0]["read_only"], true);
    assert_eq!(settings_body["workflow_steps"][1]["name"], "Implement");
    *gh.workflow_b64.lock().unwrap() = "aW1hZ2U6IHB5dGhvbjozLjEyLXNsaW0Kc2V0dXA6ICJ0cnVlIgpjaGVjazogcHl0aG9uMyAtbSB1bml0dGVzdAp0aW1lb3V0OiAzMG0Kd29ya2Zsb3c6CiAgLSBDaGVjayB0aGF0IHRoZSB0aWNrZXQgaXMgdHJ1ZSB0b2RheSBhbmQgbmVlZHMgYSBjb2RlIGNoYW5nZQogIC0gUmVwcm9kdWNlIHRoZSBwcm9ibGVtIHdpdGggYSBmYWlsaW5nIHRlc3QKICAtIE1ha2UgdGhlIHNtYWxsZXN0IGZpeAogIC0gUnVuIHRoZSBjaGVjayBhbmQgbGlzdCBhbnl0aGluZyB5b3UgY291bGRuJ3QgdGVzdAo=".to_string();
    let live_settings: Value = c
        .get(format!("{base_for_spawn}/api/settings"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(live_settings["workflow_error"], "");
    assert_eq!(live_settings["workflow_unused"], json!(["image"]));
    assert_eq!(live_settings["workflow_steps"].as_array().unwrap().len(), 4);
    assert_eq!(
        live_settings["workflow_steps"][0]["do"],
        "Check that the ticket is true today and needs a code change"
    );
    assert_eq!(live_settings["workflow_steps"][0]["read_only"], false);
    *gh.workflow_b64.lock().unwrap() = "bXlzdGVyeTogMQo=".to_string();
    let bad_settings: Value = c
        .get(format!("{base_for_spawn}/api/settings"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(bad_settings["workflow_steps"], json!([]));
    assert_eq!(bad_settings["workflow_unused"], json!([]));
    assert!(
        bad_settings["workflow_error"]
            .as_str()
            .unwrap()
            .to_ascii_lowercase()
            .contains("tiny-factory.yaml")
    );
    *gh.workflow_b64.lock().unwrap() = String::new();
    let mut bad_auto = form.clone();
    bad_auto.push(("update_prs".to_string(), "sometimes".to_string()));
    let body: Value = c
        .post(format!("{base_for_spawn}/api/settings"))
        .header("cookie", &cookie)
        .header("origin", &base_for_spawn)
        .form(&bad_auto)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body["ok"], false);
    assert!(body["fields"]["update_prs"].is_string());
    let mut on_auto = form.clone();
    on_auto.push(("update_prs".to_string(), "always".to_string()));
    on_auto.push(("auto_ci".to_string(), "true".to_string()));
    let body: Value = c
        .post(format!("{base_for_spawn}/api/settings"))
        .header("cookie", &cookie)
        .header("origin", &base_for_spawn)
        .form(&on_auto)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body["ok"], true);
    let settings_body: Value = c
        .get(format!("{base_for_spawn}/api/settings"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(settings_body["update_prs"], "always");
    assert_eq!(settings_body["auto_ci"], true);
    let mut bad_ci = form.clone();
    bad_ci.push(("auto_ci".to_string(), "maybe".to_string()));
    let body: Value = c
        .post(format!("{base_for_spawn}/api/settings"))
        .header("cookie", &cookie)
        .header("origin", &base_for_spawn)
        .form(&bad_ci)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body["ok"], false);
    assert!(body["fields"]["auto_ci"].is_string());
    let body: Value = c
        .post(format!("{base_for_spawn}/api/settings"))
        .header("cookie", &cookie)
        .header("origin", &base_for_spawn)
        .form(&form)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body["ok"], true);
    let settings_body: Value = c
        .get(format!("{base_for_spawn}/api/settings"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(settings_body["update_prs"], "always", "missing field leaves always unchanged");
    assert_eq!(settings_body["auto_ci"], true, "missing field leaves true unchanged");
    let mut off_ci = form.clone();
    off_ci.push(("auto_ci".to_string(), "false".to_string()));
    let body: Value = c
        .post(format!("{base_for_spawn}/api/settings"))
        .header("cookie", &cookie)
        .header("origin", &base_for_spawn)
        .form(&off_ci)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body["ok"], true);
    assert_eq!(post("/api/stop?t=3").await["ok"], true);
    assert_eq!(post("/api/retry?t=3").await["ok"], true);
    engine.tick().await.unwrap();
    let run3 = engine.store().latest_run(3).unwrap().unwrap().id;
    let task: Value = serde_json::from_str(
        &std::fs::read_to_string(data_dir.join("runs").join(run3.to_string()).join("task.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(task["planner_model"], "p2");
    assert_eq!(task["implementer_model"], "i2");
    assert_eq!(
        tf_core::Store::open(&db_path).unwrap().get_settings().planner_model,
        "p2"
    );

    // Removing the label stops the running ticket.
    let token3 = gate.tokens.lock().unwrap().get(&run3).cloned().unwrap();
    gh.remove_issue(3);
    engine.tick().await.unwrap();
    let st = get_state(&c, &base_for_spawn, &cookie).await;
    assert_eq!(ticket(&st, 3).unwrap()["status"], "stopped");
    assert!(kube_st.job_for_run(&run3.to_string()).is_none());
    assert!(ledger.resolve(&token3).is_none());

    // Closing the ticket stops its run.
    gh.add_issue(4);
    engine.tick().await.unwrap();
    let run4 = engine.store().latest_run(4).unwrap().unwrap().id;
    let token4 = gate.tokens.lock().unwrap().get(&run4).cloned().unwrap();
    gh.remove_issue(4);
    engine.tick().await.unwrap();
    let st = get_state(&c, &base_for_spawn, &cookie).await;
    assert_eq!(ticket(&st, 4).unwrap()["status"], "stopped");
    assert!(kube_st.job_for_run(&run4.to_string()).is_none());
    assert!(ledger.resolve(&token4).is_none());

    // PR, then CI requested -> failed push retried and shown -> allowed.
    gh.add_issue(5);
    engine.tick().await.unwrap();
    let run5 = engine.store().latest_run(5).unwrap().unwrap().id;
    std::fs::write(data_dir.join("runs").join(run5.to_string()).join("repo").join("hello.txt"), "changed\n").unwrap();
    std::fs::write(
        data_dir.join("runs").join(run5.to_string()).join("result.json"),
        r#"{"outcome":"pr","title":"Fix it","summary":"Done."}"#,
    )
    .unwrap();
    kube_st.set_pod(
        &run5.to_string(),
        json!({"phase": "Succeeded", "containerStatuses": [{"state": {"terminated": {"exitCode": 0, "reason": "Completed"}}}]}),
    );
    engine.tick().await.unwrap();
    let st = get_state(&c, &base_for_spawn, &cookie).await;
    assert_eq!(ticket(&st, 5).unwrap()["status"], "pr_open");
    assert_eq!(ticket(&st, 5).unwrap()["ci"], "unknown");
    assert!(ticket(&st, 5).unwrap()["ci_note"].as_str().unwrap().contains("isn't allowed"));
    assert!(ticket(&st, 5).unwrap()["ci_url"].as_str().unwrap().ends_with("/checks"));
    assert_eq!(post("/tickets/5/run-ci").await["ok"], true);
    let st = get_state(&c, &base_for_spawn, &cookie).await;
    assert_eq!(ticket(&st, 5).unwrap()["ci"], "requested");
    let hook = bare.join("hooks/pre-receive");
    std::fs::write(
        &hook,
        format!("#!/bin/sh\nif [ -f \"{}\" ]; then echo blocked >&2; exit 1; fi\nexit 0\n", root.join("block-push").display()),
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(root.join("block-push"), "x").unwrap();
    engine.tick().await.unwrap();
    let st = get_state(&c, &base_for_spawn, &cookie).await;
    assert_eq!(ticket(&st, 5).unwrap()["ci"], "requested");
    assert!(ticket(&st, 5).unwrap()["next"]["text"].as_str().unwrap().contains("Fix the CI push problem"));
    std::fs::remove_file(root.join("block-push")).unwrap();
    engine.tick().await.unwrap();
    let st = get_state(&c, &base_for_spawn, &cookie).await;
    assert_eq!(ticket(&st, 5).unwrap()["ci"], "unknown");

    // Stop on an existing PR says so instead of pretending.
    let body = post("/api/stop?t=5").await;
    assert_eq!(body["ok"], false);
    assert!(body["error"].as_str().unwrap().to_lowercase().contains("pull request"));
    let st = get_state(&c, &base_for_spawn, &cookie).await;
    assert_eq!(ticket(&st, 5).unwrap()["status"], "pr_open");

    // Stop right as the job finishes opens no PR or comment.
    gh.add_issue(6);
    engine.tick().await.unwrap();
    let run6 = engine.store().latest_run(6).unwrap().unwrap().id;
    std::fs::write(
        data_dir.join("runs").join(run6.to_string()).join("result.json"),
        r#"{"outcome":"pr","title":"Nope","summary":"Nope."}"#,
    )
    .unwrap();
    kube_st.set_pod(
        &run6.to_string(),
        json!({"phase": "Succeeded", "containerStatuses": [{"state": {"terminated": {"exitCode": 0, "reason": "Completed"}}}]}),
    );
    assert_eq!(post("/api/stop?t=6").await["ok"], true);
    engine.tick().await.unwrap();
    let st = get_state(&c, &base_for_spawn, &cookie).await;
    assert_eq!(ticket(&st, 6).unwrap()["status"], "stopped");
    assert_eq!(gh.pr_count(), 1);
    assert!(gh.comments_for(6).is_empty());

    // Stop a queued ticket.
    form[3].1 = "1".to_string();
    let body: Value = c
        .post(format!("{base_for_spawn}/api/settings"))
        .header("cookie", &cookie)
        .header("origin", &base_for_spawn)
        .form(&form)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body["ok"], true);
    gh.add_issue(7);
    gh.add_issue(8);
    engine.tick().await.unwrap();
    let st = get_state(&c, &base_for_spawn, &cookie).await;
    assert_eq!(ticket(&st, 8).unwrap()["status"], "queued");
    assert_eq!(post("/api/stop?t=8").await["ok"], true);
    let st = get_state(&c, &base_for_spawn, &cookie).await;
    assert_eq!(ticket(&st, 8).unwrap()["status"], "stopped");
    assert_eq!(post("/api/stop?t=7").await["ok"], true);

    // Batch dismiss, undo, and merge over HTTP, including a cleared ticket.
    let post_t = |url: String, t: String, sha: Option<String>| {
        let c = c.clone();
        let base = base_for_spawn.clone();
        let cookie = cookie.clone();
        let csrf = csrf.clone();
        async move {
            let mut form = vec![("csrf".to_string(), csrf), ("t".to_string(), t)];
            if let Some(sha) = sha {
                form.push(("sha".to_string(), sha));
            }
            c.post(format!("{base}{url}"))
                .header("cookie", &cookie)
                .header("origin", &base)
                .form(&form)
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };
    assert_eq!(post_t("/api/undismiss".into(), "2".into(), None).await["ok"], true);
    let st = get_state(&c, &base_for_spawn, &cookie).await;
    assert_eq!(ticket(&st, 2).unwrap()["group"], "needs");
    assert_eq!(post_t("/api/dismiss".into(), "2,5,999".into(), None).await["ok"], true);
    let st = get_state(&c, &base_for_spawn, &cookie).await;
    assert_eq!(ticket(&st, 2).unwrap()["group"], "done");
    assert_eq!(ticket(&st, 5).unwrap()["group"], "done");
    assert_eq!(post_t("/api/undismiss".into(), "2".into(), None).await["ok"], true);
    let st = get_state(&c, &base_for_spawn, &cookie).await;
    assert_eq!(ticket(&st, 2).unwrap()["group"], "needs");
    assert_eq!(ticket(&st, 5).unwrap()["group"], "done");

    gh.no_workflows.store(true, Ordering::SeqCst);
    gh.allow_ci.store(true, Ordering::SeqCst);
    let st = get_state(&c, &base_for_spawn, &cookie).await;
    let t5 = ticket(&st, 5).unwrap();
    let sha = t5["head_sha"].as_str().unwrap().to_string();
    assert!(t5["can_merge"].as_bool().unwrap_or(false), "{t5}");
    let body = post_t("/api/merge?t=5".into(), "5".into(), Some("stale".into())).await;
    assert_eq!(body["ok"], false);
    assert!(body["error"].as_str().unwrap().contains("branch changed"), "{body}");
    let body = post_t("/api/merge?t=2".into(), "2".into(), Some(sha.clone())).await;
    assert_eq!(body["ok"], false, "another ticket has no PR to merge");
    let body = post_t("/api/merge?t=5".into(), "5".into(), Some(sha.clone())).await;
    assert_eq!(body["ok"], true, "{body}");
    let st = get_state(&c, &base_for_spawn, &cookie).await;
    let t5 = ticket(&st, 5).unwrap();
    assert_eq!(t5["status"], "merged");
    assert_eq!(t5["group"], "done");
    assert_eq!(t5["merged_by"], "alice");
    assert!(t5["timeline"].as_array().unwrap().iter().any(|e| e["text"] == "Merged by alice."));
    let body = post_t("/api/merge?t=5".into(), "5".into(), Some(sha)).await;
    assert_eq!(body["ok"], true);
    assert_eq!(gh.merge_calls.lock().unwrap().len(), 1, "two clicks merge once");
    let merged_call = gh.merge_calls.lock().unwrap()[0].clone();
    assert!(!merged_call["commit_title"].as_str().unwrap().contains("skip ci"));
    assert!(!merged_call["commit_message"].as_str().unwrap().contains("skip ci"));
    assert_eq!(merged_call["merge_method"], "squash");

    // GitHub user sign-in, state/PKCE cookie, encrypted token storage, user comments and fallback.
    let login_page = c.get(format!("{base}/login")).send().await.unwrap().text().await.unwrap();
    assert!(login_page.contains("Continue with GitHub"));
    let qp = |url: &str, name: &str| -> String {
        let q = url.split_once('?').map(|(_, q)| q).unwrap_or("");
        for part in q.split('&') {
            let (k, v) = part.split_once('=').unwrap_or((part, ""));
            if k == name {
                return v.to_string();
            }
        }
        String::new()
    };
    let cookie_pair = |res: &reqwest::Response, name: &str| -> (String, String) {
        for v in res.headers().get_all("set-cookie") {
            let raw = v.to_str().unwrap();
            if raw.starts_with(&format!("{name}=")) {
                return (raw.split(';').next().unwrap().to_string(), raw.to_string());
            }
        }
        panic!("missing cookie {name}");
    };
    let start = c.get(format!("{base}/auth/github")).send().await.unwrap();
    assert_eq!(start.status(), 303);
    let loc = start.headers().get("location").unwrap().to_str().unwrap().to_string();
    assert!(loc.starts_with(&format!("{gh_url}/login/oauth/authorize?")), "{loc}");
    let encoded_redirect = format!(
        "{}%2Fauth%2Fgithub%2Fcallback",
        base.replace(':', "%3A").replace('/', "%2F")
    );
    assert!(loc.contains(&format!("redirect_uri={encoded_redirect}")), "{loc}");
    assert!(loc.contains("client_id=test-client"), "{loc}");
    assert!(loc.contains("code_challenge_method=S256"), "{loc}");
    let state = qp(&loc, "state");
    let challenge = qp(&loc, "code_challenge");
    assert!(!state.is_empty() && !challenge.is_empty());
    let (state_cookie, raw_state) = cookie_pair(&start, "tf_github_state");
    assert!(raw_state.contains("HttpOnly") && raw_state.contains("Secure") && raw_state.contains("SameSite=Lax"), "{raw_state}");
    let callback = c
        .get(format!("{base}/auth/github/callback?code=good-code&state={state}"))
        .header("cookie", &state_cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(callback.status(), 303);
    assert_eq!(callback.headers().get("location").unwrap().to_str().unwrap(), "/");
    let (session_cookie, raw_session) = cookie_pair(&callback, "tf_session");
    assert!(raw_session.contains("SameSite=Lax"), "{raw_session}");
    let token_reqs = gh.oauth_token_requests.lock().unwrap().clone();
    assert_eq!(token_reqs.len(), 1);
    let token_req = &token_reqs[0];
    assert!(token_req.contains("code=good-code"), "{token_req}");
    assert!(token_req.contains("client_id=test-client"), "{token_req}");
    assert!(token_req.contains(&format!("redirect_uri={encoded_redirect}")), "{token_req}");
    let verifier = token_req
        .split('&')
        .find_map(|p| p.strip_prefix("code_verifier="))
        .expect("code_verifier in token request");
    let digest = ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes());
    let expected_challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest.as_ref());
    assert_eq!(expected_challenge, challenge, "PKCE S256 verifier must match challenge");
    let gh_state: Value = c
        .get(format!("{base}/api/state"))
        .header("cookie", &session_cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(gh_state["me"], "alice");
    assert!(oauth.tokens().load("alice").is_some());
    let token_file = std::fs::read_to_string(data_dir.join("github-user-tokens.json")).unwrap();
    assert!(!token_file.contains("user-token-1"), "{token_file}");
    assert!(!token_file.contains("refresh-1"), "{token_file}");
    let state_json = serde_json::to_string(&gh_state).unwrap();
    assert!(!state_json.contains("user-token-1") && !state_json.contains("refresh-1"));
    let app_page = c
        .get(format!("{base}/"))
        .header("cookie", &session_cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!app_page.contains("user-token-1") && !app_page.contains("refresh-1"));
    let gh_csrf = gh_state["csrf"].as_str().unwrap().to_string();
    let logout = c
        .post(format!("{base}/logout"))
        .header("cookie", &session_cookie)
        .header("origin", &base)
        .form(&[("csrf", gh_csrf)])
        .send()
        .await
        .unwrap();
    assert_eq!(logout.status(), 303);
    assert!(oauth.tokens().load("alice").is_none(), "signing out deletes tokens");

    // Login not on the allowed people list is refused and its token is dropped at once.
    *gh.oauth_login.lock().unwrap() = "mallory".to_string();
    let start_na = c.get(format!("{base}/auth/github")).send().await.unwrap();
    let loc_na = start_na.headers().get("location").unwrap().to_str().unwrap().to_string();
    let state_na = qp(&loc_na, "state");
    let (cookie_na, _) = cookie_pair(&start_na, "tf_github_state");
    let cb_na = c
        .get(format!("{base}/auth/github/callback?code=good-code&state={state_na}"))
        .header("cookie", &cookie_na)
        .send()
        .await
        .unwrap();
    assert_eq!(cb_na.status(), 403);
    let na_body = cb_na.text().await.unwrap();
    assert!(na_body.contains("This GitHub account isn't allowed here."), "{na_body}");
    assert!(oauth.tokens().load("mallory").is_none());
    *gh.oauth_login.lock().unwrap() = "alice".to_string();

    // Sign in again for the user-comment flow.
    let start2 = c.get(format!("{base}/auth/github")).send().await.unwrap();
    let loc2 = start2.headers().get("location").unwrap().to_str().unwrap().to_string();
    let state2 = qp(&loc2, "state");
    let (cookie2, _) = cookie_pair(&start2, "tf_github_state");
    let cb2 = c
        .get(format!("{base}/auth/github/callback?code=good-code&state={state2}"))
        .header("cookie", &cookie2)
        .send()
        .await
        .unwrap();
    assert_eq!(cb2.status(), 303);
    let (gh_cookie, _) = cookie_pair(&cb2, "tf_session");
    let gh_state2: Value = c
        .get(format!("{base}/api/state"))
        .header("cookie", &gh_cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let gh_csrf2 = gh_state2["csrf"].as_str().unwrap().to_string();

    gh.add_issue(9);
    engine.tick().await.unwrap();
    let run9 = engine.store().latest_run(9).unwrap().unwrap().id;
    let send_message = |text: &str, id: &str| {
        let c = c.clone();
        let base = base.clone();
        let cookie = gh_cookie.clone();
        let csrf = gh_csrf2.clone();
        let text = text.to_string();
        let id = id.to_string();
        async move {
            c.post(format!("{base}/api/message"))
                .header("cookie", &cookie)
                .header("origin", &base)
                .form(&[
                    ("csrf", csrf.as_str()),
                    ("number", "9"),
                    ("text", text.as_str()),
                    ("id", id.as_str()),
                ])
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };
    let msg_body = send_message("Hello from Brian", "msg-user-1").await;
    assert_eq!(msg_body["ok"], true, "{msg_body}");
    assert_eq!(send_message("Hello from Brian", "msg-user-1").await["ok"], true);
    engine.tick().await.unwrap();
    engine.tick().await.unwrap();
    let user_comments: Vec<Value> = gh
        .comments_for(9)
        .into_iter()
        .filter(|c| c["body"].as_str().unwrap_or("").contains("<!-- tf:message:msg-user-1 -->"))
        .collect();
    assert_eq!(user_comments.len(), 1, "one user comment for a double-submitted message");
    assert_eq!(user_comments[0]["user"]["login"], "alice");
    assert_eq!(user_comments[0]["user"]["type"], "User");
    assert_eq!(
        user_comments[0]["body"],
        "Hello from Brian\n\n<!-- tf:message:msg-user-1 -->"
    );
    assert!(!user_comments[0]["body"].as_str().unwrap().contains("sent a message in the factory"));
    assert_eq!(
        engine.store().runs_for_ticket(9).unwrap().len(),
        1,
        "the comment poller does not start another run for the user's own comment"
    );

    // Expired access token refreshes before posting as the user.
    let now = tf_core::engine::now_unix();
    oauth
        .tokens()
        .save(
            "alice",
            &tf_github::UserTokens {
                access_token: "expired-access".into(),
                refresh_token: "refresh-1".into(),
                expires_at: now - 10,
                refresh_expires_at: now + 1000,
            },
        )
        .unwrap();
    assert_eq!(send_message("After refresh", "msg-user-refresh").await["ok"], true);
    engine.tick().await.unwrap();
    assert_eq!(gh.refresh_calls.load(Ordering::SeqCst), 1);
    assert_eq!(oauth.tokens().load("alice").unwrap().access_token, "user-token-2");
    let refreshed: Vec<Value> = gh
        .comments_for(9)
        .into_iter()
        .filter(|c| c["body"].as_str().unwrap_or("").contains("<!-- tf:message:msg-user-refresh -->"))
        .collect();
    assert_eq!(refreshed.len(), 1);
    assert_eq!(refreshed[0]["user"]["login"], "alice");
    assert_eq!(refreshed[0]["body"], "After refresh\n\n<!-- tf:message:msg-user-refresh -->");

    // Revoked token falls back once to the bot wording and asks for sign-in again.
    gh.user_token_revoked.store(true, Ordering::SeqCst);
    assert_eq!(send_message("Fallback message", "msg-user-fallback").await["ok"], true);
    engine.tick().await.unwrap();
    engine.tick().await.unwrap();
    let fallback: Vec<Value> = gh
        .comments_for(9)
        .into_iter()
        .filter(|c| c["body"].as_str().unwrap_or("").contains("<!-- tf:message:msg-user-fallback -->"))
        .collect();
    assert_eq!(fallback.len(), 1);
    assert_eq!(fallback[0]["user"]["login"], "tf-bot[bot]");
    let fallback_body = fallback[0]["body"].as_str().unwrap();
    assert!(fallback_body.contains("**alice** sent a message in the factory:"), "{fallback_body}");
    assert!(fallback_body.contains("> Fallback message"), "{fallback_body}");
    assert!(oauth.tokens().load("alice").is_none(), "revoked token dropped");
    let state9 = get_state(&c, &base, &gh_cookie).await;
    let t9 = ticket(&state9, 9).unwrap();
    assert!(t9["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["text"].as_str().unwrap_or("").contains("Sign in with GitHub again")));
    engine.tick().await.unwrap();
    assert_eq!(
        gh.comments_for(9)
            .into_iter()
            .filter(|c| c["body"].as_str().unwrap_or("").contains("<!-- tf:message:msg-user-fallback -->"))
            .count(),
        1,
        "fallback comment is not doubled"
    );
    assert_eq!(
        engine.store().runs_for_ticket(9).unwrap().len(),
        1,
        "messages sent while the ticket runs wait and the comments start no extra runs"
    );
    let _ = run9;

    // User tokens never appear in any file under the data directory.
    for needle in ["user-token-1", "user-token-2", "refresh-1"] {
        let hits = files_containing(&data_dir, needle);
        assert!(hits.is_empty(), "token text {needle} leaked into {hits:?}");
    }

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn github_login_is_enabled_only_with_client_id_public_url_and_secret_file() {
    let _g = crate::TEST_LOCK.lock().unwrap();
    let root = std::env::temp_dir().join(format!(
        "tf-oauth-gate-{}",
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
    ));
    let secrets = root.join("secrets");
    std::fs::create_dir_all(&secrets).unwrap();
    let keys = [
        "TF_REPO",
        "TF_REPO_OWNER",
        "TF_REPO_NAME",
        "TF_ALLOWED_LOGINS",
        "TF_SECRETS_DIR",
        "TF_DATA_DIR",
        "TF_GITHUB_CLIENT_ID",
        "TF_PUBLIC_URL",
        "TF_GITHUB_API",
    ];
    let old: Vec<(&str, Option<String>)> = keys.iter().map(|k| (*k, std::env::var(k).ok())).collect();
    unsafe {
        std::env::remove_var("TF_REPO");
        std::env::set_var("TF_REPO_OWNER", "o");
        std::env::set_var("TF_REPO_NAME", "r");
        std::env::set_var("TF_ALLOWED_LOGINS", "alice");
        std::env::set_var("TF_SECRETS_DIR", &secrets);
        std::env::set_var("TF_DATA_DIR", &root);
        std::env::set_var("TF_GITHUB_CLIENT_ID", "client-id");
        std::env::set_var("TF_PUBLIC_URL", "https://factory.example");
        std::env::remove_var("TF_GITHUB_API");
    }
    let cfg = Config::from_env().unwrap();
    assert!(crate::github_auth::oauth_runtime(&cfg).is_none(), "missing secret file");
    std::fs::write(secrets.join("github-client-secret"), "client-secret\n").unwrap();
    unsafe { std::env::remove_var("TF_GITHUB_CLIENT_ID"); }
    assert!(crate::github_auth::oauth_runtime(&cfg).is_none(), "missing client id");
    unsafe { std::env::set_var("TF_GITHUB_CLIENT_ID", "client-id"); std::env::remove_var("TF_PUBLIC_URL"); }
    assert!(crate::github_auth::oauth_runtime(&cfg).is_none(), "missing public url");
    unsafe { std::env::set_var("TF_PUBLIC_URL", "https://factory.example"); }
    assert!(crate::github_auth::oauth_runtime(&cfg).is_some(), "all three present");
    for (k, v) in old {
        match v {
            Some(v) => unsafe { std::env::set_var(k, v); },
            None => unsafe { std::env::remove_var(k); },
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}
