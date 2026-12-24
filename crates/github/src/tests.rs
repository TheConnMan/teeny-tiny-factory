use super::*;
use axum::extract::{Path as AxPath, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::process::Command as StdCommand;

fn test_key() -> String {
    static KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    KEY.get_or_init(|| {
        let out = StdCommand::new("openssl")
            .args(["genpkey", "-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:2048"])
            .output()
            .expect("openssl genpkey");
        assert!(out.status.success(), "openssl genpkey failed");
        String::from_utf8(out.stdout).expect("key is utf8")
    })
    .clone()
}

#[derive(Default)]
struct Standin {
    issue_requests: AtomicUsize,
    not_modified: AtomicUsize,
    posts: AtomicUsize,
    prs: StdMutex<Vec<Value>>,
    merge_calls: StdMutex<Vec<Value>>,
    update_calls: StdMutex<Vec<Value>>,
    rerun_calls: StdMutex<Vec<Value>>,
    conflict: AtomicBool,
    deny_ci: AtomicBool,
    no_workflows: AtomicBool,
    ci_requests: AtomicUsize,
}

async fn spawn_standin() -> (String, Arc<Standin>) {
    spawn_standin_with_user("tf-bot[bot]").await
}

async fn spawn_standin_with_user(login: &str) -> (String, Arc<Standin>) {
    let state = Arc::new(Standin::default());
    let login = login.to_string();
    let user_handler = move || {
        let login = login.clone();
        async move { Json(json!({"login": login, "id": 999, "type": "Bot"})) }
    };
    let app = Router::new()
        .route("/repos/{owner}/{repo}/installation", get(installation))
        .route("/app/installations/{id}/access_tokens", post(access_token))
        .route("/user", get(user_handler))
        .route("/repos/{owner}/{repo}", get(repo))
        .route("/repos/{owner}/{repo}/issues", get(issues))
        .route("/repos/{owner}/{repo}/issues/{number}/events", get(events))
        .route(
            "/repos/{owner}/{repo}/issues/{number}/comments",
            get(comments).post(post_comment),
        )
        .route("/repos/{owner}/{repo}/pulls", get(list_pulls).post(create_pull))
        .route("/repos/{owner}/{repo}/pulls/{number}", get(get_pull))
        .route("/repos/{owner}/{repo}/pulls/{number}/merge", axum::routing::put(merge_pull))
        .route("/repos/{owner}/{repo}/pulls/{number}/update-branch", axum::routing::put(update_branch))
        .route("/repos/{owner}/{repo}/contents/.github/workflows", get(workflows))
        .route("/repos/{owner}/{repo}/contents/tiny-factory.yaml", get(workflow_file))
        .route("/repos/{owner}/{repo}/actions/runs", get(workflow_runs))
        .route("/repos/{owner}/{repo}/actions/runs/{id}/rerun", post(rerun_workflow))
        .route("/repos/{owner}/{repo}/commits/{sha}/check-runs", get(check_runs))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{}", addr), state)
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
    Json(json!({"default_branch": "main", "allow_squash_merge": true, "allow_merge_commit": true, "allow_rebase_merge": true}))
}

async fn issues(
    State(state): State<Arc<Standin>>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    state.issue_requests.fetch_add(1, Ordering::SeqCst);
    let page = q.get("page").cloned().unwrap_or_else(|| "1".into());
    let (etag, value, link) = if page == "2" {
        (
            "\"p2\"",
            json!([{
                "number": 2,
                "title": "Two",
                "body": "second",
                "html_url": "https://github.com/o/r/issues/2",
                "user": {"login": "carol", "type": "User"},
                "created_at": "2026-01-03T00:00:00Z",
                "labels": [{"name": "tf"}]
            }]),
            None,
        )
    } else {
        (
            "\"p1\"",
            json!([
                {
                    "number": 3,
                    "title": "PR",
                    "body": "",
                    "html_url": "https://github.com/o/r/pull/3",
                    "user": {"login": "alice", "type": "User"},
                    "created_at": "2026-01-01T00:00:00Z",
                    "labels": [{"name": "tf"}],
                    "pull_request": {}
                },
                {
                    "number": 1,
                    "title": "One",
                    "body": "first",
                    "html_url": "https://github.com/o/r/issues/1",
                    "user": {"login": "alice", "type": "User"},
                    "created_at": "2026-01-02T03:04:05Z",
                    "labels": [{"name": "tf"}]
                }
            ]),
            Some("</repos/o/r/issues?state=open&labels=tf&per_page=100&page=2>; rel=\"next\""),
        )
    };
    if headers
        .get("if-none-match")
        .and_then(|v| v.to_str().ok())
        == Some(etag)
    {
        state.not_modified.fetch_add(1, Ordering::SeqCst);
        let mut resp = StatusCode::NOT_MODIFIED.into_response();
        resp.headers_mut().insert("etag", HeaderValue::from_static(etag));
        return resp;
    }
    let mut resp = Json(value).into_response();
    resp.headers_mut().insert("etag", HeaderValue::from_str(etag).unwrap());
    if let Some(link) = link {
        resp.headers_mut().insert("link", HeaderValue::from_str(link).unwrap());
    }
    resp
}

async fn events(AxPath((_owner, _repo, number)): AxPath<(String, String, u64)>) -> Json<Value> {
    if number == 1 {
        Json(json!([
            {"id": 10, "event": "labeled", "created_at": "2026-01-02T03:04:05Z", "actor": {"login": "alice"}, "label": {"name": "tf"}},
            {"id": 12, "event": "labeled", "created_at": "2026-01-04T00:00:00Z", "actor": {"login": "zed"}, "label": {"name": "other"}},
            {"id": 11, "event": "labeled", "created_at": "2026-01-05T00:00:00Z", "actor": {"login": "bob"}, "label": {"name": "tf"}}
        ]))
    } else {
        Json(json!([
            {"id": 20, "event": "labeled", "created_at": "2026-01-03T00:00:00Z", "actor": {"login": "carol"}, "label": {"name": "tf"}}
        ]))
    }
}

async fn comments(AxPath((_owner, _repo, number)): AxPath<(String, String, u64)>) -> Json<Value> {
    if number == 1 {
        Json(json!([
            {"id": 5, "body": "existing <!-- m -->", "created_at": "2026-01-02T00:00:00Z", "html_url": "https://github.com/o/r/issues/1#c5", "user": {"login": "tf-bot[bot]", "type": "Bot"}},
            {"id": 6, "body": "human <!-- m -->", "created_at": "2026-01-02T00:01:00Z", "html_url": "https://github.com/o/r/issues/1#c6", "user": {"login": "alice", "type": "User"}}
        ]))
    } else if number == 2 {
        Json(json!([
            {"id": 8, "body": "other bot <!-- x -->", "created_at": "2026-01-02T00:00:00Z", "html_url": "https://github.com/o/r/issues/2#c8", "user": {"login": "other-bot[bot]", "type": "Bot"}}
        ]))
    } else {
        Json(json!([]))
    }
}

async fn post_comment(
    State(state): State<Arc<Standin>>,
    AxPath((_owner, _repo, _number)): AxPath<(String, String, u64)>,
    Json(body): Json<Value>,
) -> Json<Value> {
    let n = state.posts.fetch_add(1, Ordering::SeqCst);
    Json(json!({
        "id": 7 + n as u64,
        "body": body.get("body").and_then(as_str).unwrap_or(""),
        "created_at": "2026-01-06T00:00:00Z",
        "html_url": "https://github.com/o/r/issues/1#c7",
        "user": {"login": "tf-bot[bot]", "type": "Bot"}
    }))
}

async fn list_pulls(
    State(state): State<Arc<Standin>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let head = q.get("head").cloned().unwrap_or_default();
    let branch = head.split(':').nth(1).unwrap_or("");
    let prs = state.prs.lock().unwrap();
    let out: Vec<Value> = prs
        .iter()
        .filter(|p| p.get("head").and_then(|h| h.get("ref")).and_then(as_str) == Some(branch))
        .cloned()
        .collect();
    Json(Value::Array(out))
}

async fn create_pull(
    State(state): State<Arc<Standin>>,
    Json(body): Json<Value>,
) -> Json<Value> {
    let number = 12u64;
    let pr = json!({
        "number": number,
        "html_url": format!("https://github.com/o/r/pull/{}", number),
        "state": "open",
        "merged": false,
        "mergeable": true,
        "mergeable_state": "clean",
        "head": {"ref": body.get("head").and_then(as_str).unwrap_or(""), "sha": "head-12"},
        "base": {"ref": body.get("base").and_then(as_str).unwrap_or("main")},
        "draft": body.get("draft").and_then(as_bool).unwrap_or(false)
    });
    state.prs.lock().unwrap().push(pr.clone());
    Json(pr)
}

async fn get_pull(
    State(state): State<Arc<Standin>>,
    AxPath((_owner, _repo, number)): AxPath<(String, String, u64)>,
) -> Response {
    let prs = state.prs.lock().unwrap();
    if let Some(pr) = prs.iter().find(|p| p.get("number").and_then(as_u64) == Some(number)) {
        return Json(pr.clone()).into_response();
    }
    Json(json!({"number": number, "state": "closed", "merged": false})).into_response()
}

async fn merge_pull(
    State(state): State<Arc<Standin>>,
    AxPath((_owner, _repo, number)): AxPath<(String, String, u64)>,
    Json(body): Json<Value>,
) -> Response {
    let mut prs = state.prs.lock().unwrap();
    let Some(pr) = prs.iter_mut().find(|p| p.get("number").and_then(as_u64) == Some(number)) else {
        return (StatusCode::NOT_FOUND, Json(json!({"message": "Not Found"}))).into_response();
    };
    if pr.get("merged").and_then(as_bool) == Some(true) {
        return (
            StatusCode::METHOD_NOT_ALLOWED,
            Json(json!({"message": "Pull request is already merged"})),
        )
            .into_response();
    }
    if state.conflict.load(Ordering::SeqCst) {
        return (
            StatusCode::METHOD_NOT_ALLOWED,
            Json(json!({"message": "Pull Request is not mergeable: merge conflict"})),
        )
            .into_response();
    }
    let head = pr.pointer("/head/sha").and_then(as_str).unwrap_or("");
    if body.get("sha").and_then(as_str) != Some(head) {
        return (
            StatusCode::CONFLICT,
            Json(json!({"message": "Head branch was modified. Review and resubmit the pull request."})),
        )
            .into_response();
    }
    state.merge_calls.lock().unwrap().push(body);
    pr["state"] = json!("closed");
    pr["merged"] = json!(true);
    Json(json!({"merged": true, "message": "Pull request successfully merged"})).into_response()
}

async fn update_branch(
    State(state): State<Arc<Standin>>,
    AxPath((_o, _r, _n)): AxPath<(String, String, u64)>,
    Json(body): Json<Value>,
) -> Json<Value> {
    state.update_calls.lock().unwrap().push(body);
    Json(json!({"message": "Updating pull request branch."}))
}

async fn rerun_workflow(
    State(state): State<Arc<Standin>>,
    AxPath((_o, _r, id)): AxPath<(String, String, u64)>,
) -> Json<Value> {
    state.rerun_calls.lock().unwrap().push(json!({"id": id}));
    Json(json!({"message": "Rerun requested"}))
}

async fn workflow_file() -> Json<Value> {
    Json(json!({
        "name": "tiny-factory.yaml",
        "encoding": "base64",
        "content": "Y2hlY2s6IGNhcmdvIHRlc3QK\n",
    }))
}

async fn workflows(State(state): State<Arc<Standin>>) -> Response {
    if state.no_workflows.load(Ordering::SeqCst) {
        return (StatusCode::NOT_FOUND, Json(json!({"message": "Not Found"}))).into_response();
    }
    Json(json!([{"name": "ci.yml", "type": "file"}])).into_response()
}

async fn workflow_runs(State(state): State<Arc<Standin>>) -> Response {
    state.ci_requests.fetch_add(1, Ordering::SeqCst);
    if state.deny_ci.load(Ordering::SeqCst) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"message": "Resource not accessible by integration"})),
        )
            .into_response();
    }
    Json(json!({"total_count": 1, "workflow_runs": [{"id": 77, "status": "completed", "conclusion": "success"}]}))
        .into_response()
}

async fn check_runs(State(state): State<Arc<Standin>>) -> Response {
    if state.deny_ci.load(Ordering::SeqCst) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"message": "Resource not accessible by integration"})),
        )
            .into_response();
    }
    Json(json!({"total_count": 0, "check_runs": []})).into_response()
}

fn git_cmd(args: &[&str], cwd: &Path) -> String {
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
    assert!(out.status.success(), "git {:?} failed: {}", args, String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn make_remote(root: &Path) -> (String, PathBuf) {
    let seed = root.join("seed");
    fs::create_dir_all(seed.join(".github/workflows")).unwrap();
    fs::create_dir_all(seed.join("pkg/__pycache__")).unwrap();
    fs::write(seed.join("hello.txt"), "hello\n").unwrap();
    fs::write(seed.join(".gitignore"), "ignored.log\n").unwrap();
    fs::write(seed.join("pkg/__pycache__/a.pyc"), "base pyc").unwrap();
    fs::write(seed.join(".github/workflows/ci.yml"), "name: ci\n").unwrap();
    let bare = root.join("remotes/o/r.git");
    fs::create_dir_all(bare.parent().unwrap()).unwrap();
    git_cmd(&["init", "--bare", bare.to_str().unwrap()], root);
    git_cmd(&["init", "-b", "main"], &seed);
    git_cmd(&["add", "."], &seed);
    git_cmd(&["commit", "-m", "initial"], &seed);
    let base = git_cmd(&["rev-parse", "HEAD"], &seed);
    git_cmd(&["remote", "add", "origin", bare.to_str().unwrap()], &seed);
    git_cmd(&["push", "origin", "main"], &seed);
    (base, bare)
}

#[tokio::test]
async fn api_lists_comments_prs_and_etag() {
    let (url, state) = spawn_standin().await;
    let gh = GitHub::new(&url, "o", "r", "tf", 12345, test_key()).unwrap();
    let issues = gh.labelled_issues().await.unwrap();
    assert_eq!(issues.len(), 2);
    assert_eq!(issues[0].number, 1);
    assert_eq!(issues[0].body, "first");
    assert_eq!(issues[0].created_at, 1767323045);
    assert_eq!(issues[0].labeled, LabelEvent { id: 11, actor: "bob".into() });
    assert_eq!(issues[1].number, 2);
    assert_eq!(issues[1].labeled, LabelEvent { id: 20, actor: "carol".into() });
    let again = gh.labelled_issues().await.unwrap();
    assert_eq!(again.len(), 2);
    assert!(state.not_modified.load(Ordering::SeqCst) > 0);

    let comments = gh.comments(1).await.unwrap();
    assert_eq!(comments.len(), 2);
    assert!(comments[0].is_bot);
    assert!(!comments[1].is_bot);
    let existing = gh.post_comment_once(1, "<!-- m -->", "new body").await.unwrap();
    assert_eq!(existing.id, 5);
    assert_eq!(state.posts.load(Ordering::SeqCst), 0);
    let posted = gh.post_comment_once(1, "<!-- n -->", "fresh").await.unwrap();
    assert_eq!(posted.id, 7);
    assert_eq!(state.posts.load(Ordering::SeqCst), 1);
    assert!(posted.body.contains("<!-- n -->"));
    let posted2 = gh.post_comment_once(2, "<!-- x -->", "ours").await.unwrap();
    assert_eq!(posted2.id, 8);
    assert_eq!(state.posts.load(Ordering::SeqCst), 2);
    assert!(posted2.body.contains("<!-- x -->"));

    let pr = gh.open_pr_once("feature/x", "Title", "Body").await.unwrap();
    assert_eq!(pr.number, 12);
    assert_eq!(pr.state, PrState::Open);
    let found = gh.find_pr("feature/x").await.unwrap().unwrap();
    assert_eq!(found.number, 12);
    let state_open = gh.pr_state(12).await.unwrap();
    assert_eq!(state_open, PrState::Open);
    let state_closed = gh.pr_state(99).await.unwrap();
    assert_eq!(state_closed, PrState::Closed);
}

#[tokio::test]
async fn checkout_publish_and_run_ci_are_safe_and_idempotent() {
    let tmp = tempfile::tempdir().unwrap();
    let (base, bare) = make_remote(tmp.path());
    let (url, state) = spawn_standin().await;
    let git_base = format!("file://{}", tmp.path().join("remotes").to_str().unwrap());
    let gh = GitHub::new(&url, "o", "r", "tf", 12345, test_key())
        .unwrap()
        .with_git_base(git_base);
    let repo_dir = tmp.path().join("run/repo");
    let git_dir = tmp.path().join("run/git");
    let checked_out = gh.checkout(&repo_dir, &git_dir).await.unwrap();
    assert_eq!(checked_out, base);
    assert!(!repo_dir.join(".git").exists());
    assert_eq!(fs::read_to_string(repo_dir.join("hello.txt")).unwrap(), "hello\n");

    // Escaping symlink is refused.
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc/passwd", repo_dir.join("escape")).unwrap();
    let err = gh.publish(&repo_dir, &git_dir, "teeny-tiny/1-a", "msg").await.unwrap_err();
    assert!(err.to_string().contains("symlink"), "{}", err);
    #[cfg(unix)]
    fs::remove_file(repo_dir.join("escape")).unwrap();

    // Workflow changes are refused.
    fs::write(repo_dir.join(".github/workflows/ci.yml"), "name: changed\n").unwrap();
    let err = gh.publish(&repo_dir, &git_dir, "teeny-tiny/1-a", "msg").await.unwrap_err();
    assert!(err.to_string().contains(".github/workflows"), "{}", err);
    fs::write(repo_dir.join(".github/workflows/ci.yml"), "name: ci\n").unwrap();

    // Malicious nested .git and junk are dropped; real change is committed.
    fs::create_dir_all(repo_dir.join(".git")).unwrap();
    fs::write(repo_dir.join(".git/config"), "[core]\n\thooksPath = /tmp/evil\n").unwrap();
    fs::create_dir_all(repo_dir.join("__pycache__")).unwrap();
    fs::write(repo_dir.join("__pycache__/x.pyc"), "junk").unwrap();
    fs::create_dir_all(repo_dir.join("build")).unwrap();
    fs::write(repo_dir.join("build/out"), "junk").unwrap();
    fs::write(repo_dir.join("hello.txt"), "hello changed\n").unwrap();
    fs::write(repo_dir.join("new.txt"), "new\n").unwrap();
    let out = gh.publish(&repo_dir, &git_dir, "teeny-tiny/1-a", "Do the thing").await.unwrap();
    let sha = match out {
        PublishOutcome::Pushed { sha } => sha,
        PublishOutcome::NoChanges => panic!("expected pushed"),
    };
    assert!(!repo_dir.join(".git").exists());
    let log = git_cmd(&["--git-dir", git_dir.to_str().unwrap(), "log", "-1", "--format=%an%n%B", &sha], tmp.path());
    assert!(log.starts_with("tf-bot[bot]\n"), "{}", log);
    assert!(log.contains("[skip ci]"), "auto_ci off holds CI: {log}");
    let files = git_cmd(&["--git-dir", git_dir.to_str().unwrap(), "show", "--name-only", "--format=", &sha], tmp.path());
    let names: HashSet<&str> = files.lines().collect();
    assert!(names.contains("hello.txt"));
    assert!(names.contains("new.txt"));
    assert!(names.contains("build/out"));
    assert!(!names.iter().any(|n| n.contains("__pycache__") || n.contains(".git")));
    assert!(repo_dir.join("__pycache__/x.pyc").exists());
    assert!(repo_dir.join("build/out").exists());
    assert_eq!(git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/teeny-tiny/1-a"], tmp.path()), sha);

    // Repeated publish reuses the same commit.
    let again = gh.publish(&repo_dir, &git_dir, "teeny-tiny/1-a", "Do the thing").await.unwrap();
    assert_eq!(again, PublishOutcome::Pushed { sha: sha.clone() });

    // Run CI on a held head pushes an empty Trigger CI commit without [skip ci].
    gh.run_ci("teeny-tiny/1-a").await.unwrap();
    let new_sha = git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/teeny-tiny/1-a"], tmp.path());
    assert_ne!(new_sha, sha, "Run CI on a held head adds an empty Trigger CI commit");
    let ci_log = git_cmd(&["--git-dir", bare.to_str().unwrap(), "log", "-1", "--format=%s", &new_sha], tmp.path());
    assert!(ci_log.contains("Trigger CI"), "{ci_log}");
    assert!(!ci_log.contains("[skip ci]"), "the Trigger CI commit lets GitHub start CI: {ci_log}");
    assert_eq!(state.rerun_calls.lock().unwrap().len(), 0, "held Run CI does not use the rerun API");

    // Reverting to base yields NoChanges.
    fs::write(repo_dir.join("hello.txt"), "hello\n").unwrap();
    fs::remove_file(repo_dir.join("new.txt")).unwrap();
    fs::remove_file(repo_dir.join("build/out")).unwrap();
    let clean = gh.publish(&repo_dir, &git_dir, "teeny-tiny/2-b", "nothing").await.unwrap();
    assert_eq!(clean, PublishOutcome::NoChanges);
}

#[tokio::test]
async fn publish_with_auto_ci_marks_only_ci_config_patches_skip() {
    let tmp = tempfile::tempdir().unwrap();
    let (base, bare) = make_remote(tmp.path());
    let (url, _state) = spawn_standin().await;
    let git_base = format!("file://{}", tmp.path().join("remotes").to_str().unwrap());
    let gh = GitHub::new(&url, "o", "r", "tf", 12345, test_key())
        .unwrap()
        .with_git_base(git_base);
    let repo_dir = tmp.path().join("run/repo");
    let git_dir = tmp.path().join("run/git");
    let checked_out = gh.checkout(&repo_dir, &git_dir).await.unwrap();
    assert_eq!(checked_out, base);

    // auto_ci on and a normal patch lets GitHub start CI.
    fs::write(repo_dir.join("hello.txt"), "hello normal\n").unwrap();
    let (out, skipped) = gh
        .publish_with_ci(&repo_dir, &git_dir, "teeny-tiny/1-normal", "Normal change", true)
        .await
        .unwrap();
    assert!(!skipped);
    let sha = match out {
        PublishOutcome::Pushed { sha } => sha,
        PublishOutcome::NoChanges => panic!("expected pushed"),
    };
    let log = git_cmd(&["--git-dir", git_dir.to_str().unwrap(), "log", "-1", "--format=%B", &sha], tmp.path());
    assert!(!log.contains("[skip ci]"), "auto_ci on normal patch must not skip CI: {log}");
    assert_eq!(git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/teeny-tiny/1-normal"], tmp.path()), sha);

    // auto_ci on and a .github/ patch is still held with [skip ci].
    fs::create_dir_all(repo_dir.join(".github")).unwrap();
    fs::write(repo_dir.join(".github/config.yml"), "enabled: true\n").unwrap();
    let (out, skipped) = gh
        .publish_with_ci(&repo_dir, &git_dir, "teeny-tiny/1-ci-config", "CI config change", true)
        .await
        .unwrap();
    assert!(skipped, "a .github/ patch never starts CI by itself");
    let sha = match out {
        PublishOutcome::Pushed { sha } => sha,
        PublishOutcome::NoChanges => panic!("expected pushed"),
    };
    let log = git_cmd(&["--git-dir", git_dir.to_str().unwrap(), "log", "-1", "--format=%B", &sha], tmp.path());
    assert!(log.contains("[skip ci]"), "auto_ci on .github patch must skip CI: {log}");
    assert_eq!(git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/teeny-tiny/1-ci-config"], tmp.path()), sha);
}

#[tokio::test]
async fn publish_ignores_generated_and_gitignored_files() {
    let tmp = tempfile::tempdir().unwrap();
    let (base, bare) = make_remote(tmp.path());
    let (url, _state) = spawn_standin().await;
    let git_base = format!("file://{}", tmp.path().join("remotes").to_str().unwrap());
    let gh = GitHub::new(&url, "o", "r", "tf", 12345, test_key())
        .unwrap()
        .with_git_base(git_base);
    let repo_dir = tmp.path().join("run/repo");
    let git_dir = tmp.path().join("run/git");
    gh.checkout(&repo_dir, &git_dir).await.unwrap();

    // Tracked .pyc modified, deleted, and new generated files only.
    fs::write(repo_dir.join("pkg/__pycache__/a.pyc"), "changed pyc").unwrap();
    assert_eq!(
        gh.publish(&repo_dir, &git_dir, "teeny-tiny/1-a", "m").await.unwrap(),
        PublishOutcome::NoChanges
    );
    fs::remove_file(repo_dir.join("pkg/__pycache__/a.pyc")).unwrap();
    fs::write(repo_dir.join("pkg/__pycache__/b.pyc"), "new pyc").unwrap();
    fs::write(repo_dir.join("ignored.log"), "noise\n").unwrap();
    fs::write(repo_dir.join(".coverage"), "cov").unwrap();
    assert_eq!(
        gh.publish(&repo_dir, &git_dir, "teeny-tiny/1-b", "m").await.unwrap(),
        PublishOutcome::NoChanges
    );

    // Real source and build/ files commit; generated changes do not.
    fs::write(repo_dir.join("pkg/__pycache__/a.pyc"), "changed again").unwrap();
    fs::write(repo_dir.join("new.py"), "print(1)\n").unwrap();
    fs::create_dir_all(repo_dir.join("build")).unwrap();
    fs::write(repo_dir.join("build/out"), "artifact\n").unwrap();
    let out = gh.publish(&repo_dir, &git_dir, "teeny-tiny/1-c", "m").await.unwrap();
    let sha = match out {
        PublishOutcome::Pushed { sha } => sha,
        PublishOutcome::NoChanges => panic!("expected pushed"),
    };
    let names = git_cmd(
        &["--git-dir", git_dir.to_str().unwrap(), "show", "--name-only", "--format=", &sha],
        tmp.path(),
    );
    assert!(names.lines().any(|n| n == "new.py"));
    assert!(names.lines().any(|n| n == "build/out"));
    assert!(!names.lines().any(|n| n.contains("__pycache__") || n == "ignored.log" || n == ".coverage"));
    assert_eq!(
        git_cmd(
            &["--git-dir", git_dir.to_str().unwrap(), "show", &format!("{}:pkg/__pycache__/a.pyc", sha)],
            tmp.path()
        ),
        "base pyc"
    );

    // Crash after update-ref before push: repeating publish reuses the commit.
    git_cmd(
        &["--git-dir", bare.to_str().unwrap(), "update-ref", "-d", "refs/heads/teeny-tiny/1-c"],
        tmp.path(),
    );
    let again = gh.publish(&repo_dir, &git_dir, "teeny-tiny/1-c", "m").await.unwrap();
    assert_eq!(again, PublishOutcome::Pushed { sha: sha.clone() });
    assert_eq!(
        git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/teeny-tiny/1-c"], tmp.path()),
        sha
    );
    assert_eq!(git_cmd(&["--git-dir", git_dir.to_str().unwrap(), "rev-parse", "HEAD"], tmp.path()), base);
}
#[tokio::test]
async fn merge_and_ci_against_standin_including_unkind_answers() {
    let (api, state) = spawn_standin().await;
    let gh = GitHub::new(&api, "o", "r", "tf", 1, test_key()).unwrap();
    let pr = gh.open_pr_once("feature/x", "Title", "Body").await.unwrap();
    assert_eq!(pr.number, 12);
    let details = gh.pr_details(12).await.unwrap();
    assert_eq!(details.head_sha, "head-12");
    assert_eq!(details.mergeable, Some(true));
    assert_eq!(details.base_ref, "main");
    assert_eq!(details.head_ref, "feature/x");

    let err = gh.merge_pr(12, "old-sha", "feature/x", "T [skip ci]", "M [skip ci]").await.unwrap_err();
    assert!(err.to_string().contains("branch changed"), "{err}");
    state.conflict.store(true, Ordering::SeqCst);
    let err = gh.merge_pr(12, "head-12", "feature/x", "T", "M").await.unwrap_err();
    assert!(err.to_string().contains("conflict"), "{err}");
    state.conflict.store(false, Ordering::SeqCst);
    let err = gh.merge_pr(12, "head-12", "other-branch", "T", "M").await.unwrap_err();
    assert!(err.to_string().contains("not opened by the factory"), "{err}");
    gh.update_branch(12, "head-12").await.unwrap();
    assert_eq!(state.update_calls.lock().unwrap()[0]["expected_head_sha"], "head-12");
    let out = gh.merge_pr(12, "head-12", "feature/x", "T [skip ci]", "M [skip ci]").await.unwrap();
    assert_eq!(out, MergeOutcome::Merged);
    assert_eq!(gh.merge_pr(12, "head-12", "feature/x", "T", "M").await.unwrap(), MergeOutcome::AlreadyMerged);
    let calls = state.merge_calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 1, "one merge");
    assert_eq!(calls[0]["sha"], "head-12");
    assert_eq!(calls[0]["merge_method"], "squash");
    assert!(!calls[0]["commit_title"].as_str().unwrap().contains("skip ci"));
    assert!(!calls[0]["commit_message"].as_str().unwrap().contains("skip ci"));

    let info = gh.ci_info(12, "feature/x", "head-12", &pr.url).await.unwrap();
    assert!(info.has_workflows);
    assert_eq!(info.state, "passed");
    assert!(info.url.ends_with("/checks"));

    let gh2 = GitHub::new(&api, "o", "r", "tf", 1, test_key()).unwrap();
    state.deny_ci.store(true, Ordering::SeqCst);
    let info = gh2.ci_info(12, "feature/x", "head-12", &pr.url).await.unwrap();
    assert_eq!(info.state, "unknown");
    assert_eq!(info.note, "The bot isn't allowed to read CI results; look on GitHub.");
    let before = state.ci_requests.load(Ordering::SeqCst);
    let _ = gh2.ci_info(12, "feature/x", "head-12", &pr.url).await.unwrap();
    assert_eq!(state.ci_requests.load(Ordering::SeqCst), before, "403 is not retried every poll");

    let gh3 = GitHub::new(&api, "o", "r", "tf", 1, test_key()).unwrap();
    state.no_workflows.store(true, Ordering::SeqCst);
    let info = gh3.ci_info(12, "feature/x", "head-12", &pr.url).await.unwrap();
    assert!(!info.has_workflows);
    assert_eq!(info.state, "no_ci");
}

#[tokio::test]
async fn conflict_prepare_finish_clean_and_moved_branch_on_real_bare_repo() {
    let root = std::env::temp_dir().join(format!(
        "tf-conflict-test-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let seed = root.join("seed");
    std::fs::create_dir_all(&seed).unwrap();
    let bare = root.join("remotes/o/r.git");
    std::fs::create_dir_all(bare.parent().unwrap()).unwrap();
    git_cmd(&["init", "--bare", bare.to_str().unwrap()], &root);
    git_cmd(&["init", "-b", "main"], &seed);
    std::fs::write(seed.join("README.md"), "base\nline\n").unwrap();
    std::fs::write(seed.join("mod.py"), "from cart import total, item_count\n").unwrap();
    std::fs::write(seed.join("ws.py"), "x = 0\n").unwrap();
    git_cmd(&["add", "."], &seed);
    git_cmd(&["commit", "-m", "initial"], &seed);
    git_cmd(&["remote", "add", "origin", bare.to_str().unwrap()], &seed);
    git_cmd(&["push", "origin", "main"], &seed);

    // Feature branch conflicts with main.
    git_cmd(&["checkout", "-b", "feature/x"], &seed);
    std::fs::write(seed.join("README.md"), "branch\nline\n").unwrap();
    git_cmd(&["add", "."], &seed);
    git_cmd(&["commit", "-m", "branch change"], &seed);
    git_cmd(&["push", "origin", "feature/x"], &seed);
    let branch_sha = git_cmd(&["rev-parse", "HEAD"], &seed);
    git_cmd(&["checkout", "main"], &seed);
    std::fs::write(seed.join("README.md"), "main\nline\n").unwrap();
    git_cmd(&["add", "."], &seed);
    git_cmd(&["commit", "-m", "main change"], &seed);
    git_cmd(&["push", "origin", "main"], &seed);
    let main_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

    let (api, _state) = spawn_standin().await;
    let gh = GitHub::new(&api, "o", "r", "tf", 1, test_key())
        .unwrap()
        .with_git_base(format!("file://{}", root.join("remotes").display()));
    let repo_dir = root.join("runs/1/repo");
    let git_dir = root.join("git/1");
    let prep = gh.prepare_conflict("feature/x", &branch_sha, &repo_dir, &git_dir).await.unwrap();
    assert!(!prep.clean);
    assert_eq!(prep.conflict_files, vec!["README.md"]);
    assert!(prep.default_changes.iter().any(|c| c.contains("main change")), "{:?}", prep.default_changes);
    let conflicted = std::fs::read_to_string(repo_dir.join("README.md")).unwrap();
    assert!(conflicted.contains("<<<<<<<"));
    std::fs::create_dir_all(repo_dir.join("node_modules")).unwrap();
    std::fs::write(repo_dir.join("node_modules/generated.js"), "junk\n").unwrap();
    std::fs::write(repo_dir.join("README.md"), "branch\nmain\nline\n").unwrap();
    let fin = gh
        .finish_conflict("feature/x", &branch_sha, "Resolve conflict in README", &repo_dir, &git_dir)
        .await
        .unwrap();
    let remote_head = git_cmd(&["rev-parse", "refs/heads/feature/x"], &bare);
    assert_eq!(remote_head, fin.new_sha);
    let parents = git_cmd(&["rev-list", "--parents", "-n", "1", &fin.new_sha], &bare);
    let parts: Vec<&str> = parents.split_whitespace().collect();
    assert_eq!(parts.len(), 3, "real merge commit with two parents: {parents}");
    assert_eq!(parts[1], branch_sha);
    assert_eq!(parts[2], main_sha);
    let msg = git_cmd(&["log", "-1", "--format=%B", &fin.new_sha], &bare);
    assert!(msg.contains("[skip ci]"), "auto_ci off holds CI on conflict merge: {msg}");
    let tree = git_cmd(&["ls-tree", "-r", "--name-only", &fin.new_sha], &bare);
    assert!(tree.contains("README.md"));
    assert!(!tree.contains("node_modules"), "{tree}");
    assert_eq!(
        git_cmd(&["show", &format!("{}:README.md", fin.new_sha)], &bare),
        "branch\nmain\nline"
    );

    // Clean merge path pushes a merge commit without an agent.
    git_cmd(&["checkout", "-b", "feature/clean", "main~1"], &seed);
    std::fs::write(seed.join("CLEAN.md"), "clean\n").unwrap();
    git_cmd(&["add", "."], &seed);
    git_cmd(&["commit", "-m", "clean branch"], &seed);
    git_cmd(&["push", "origin", "feature/clean"], &seed);
    let clean_sha = git_cmd(&["rev-parse", "HEAD"], &seed);
    let clean_prep = gh
        .prepare_conflict("feature/clean", &clean_sha, &root.join("runs/2/repo"), &root.join("git/2"))
        .await
        .unwrap();
    assert!(clean_prep.clean);
    assert_eq!(git_cmd(&["rev-parse", "refs/heads/feature/clean"], &bare), clean_prep.new_sha);
    let clean_parents = git_cmd(&["rev-list", "--parents", "-n", "1", &clean_prep.new_sha], &bare);
    assert_eq!(clean_parents.split_whitespace().count(), 3);

    // A moved branch is refused.
    let moved_err = gh
        .prepare_conflict("feature/clean", &clean_sha, &root.join("runs/3/repo"), &root.join("git/3"))
        .await
        .unwrap_err();
    assert!(moved_err.to_string().contains("branch changed"), "{moved_err}");
    let _ = std::fs::remove_dir_all(&root);
}


#[tokio::test]
async fn conflict_merge_restores_tracked_generated_file_to_default_version() {
    let root = std::env::temp_dir().join(format!(
        "tf-generated-merge-test-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let seed = root.join("seed");
    std::fs::create_dir_all(seed.join("pkg/__pycache__")).unwrap();
    let bare = root.join("remotes/o/r.git");
    std::fs::create_dir_all(bare.parent().unwrap()).unwrap();
    git_cmd(&["init", "--bare", bare.to_str().unwrap()], &root);
    git_cmd(&["init", "-b", "main"], &seed);
    std::fs::write(seed.join("README.md"), "base\n").unwrap();
    std::fs::write(seed.join("pkg/__pycache__/a.pyc"), "branch pyc v1").unwrap();
    std::fs::write(seed.join("pkg/__pycache__/gone.pyc"), "to be deleted by main").unwrap();
    git_cmd(&["add", "."], &seed);
    git_cmd(&["commit", "-m", "initial"], &seed);
    git_cmd(&["remote", "add", "origin", bare.to_str().unwrap()], &seed);
    git_cmd(&["push", "origin", "main"], &seed);

    git_cmd(&["checkout", "-b", "feature/x"], &seed);
    std::fs::write(seed.join("README.md"), "branch\n").unwrap();
    git_cmd(&["add", "."], &seed);
    git_cmd(&["commit", "-m", "branch change"], &seed);
    git_cmd(&["push", "origin", "feature/x"], &seed);
    let branch_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

    git_cmd(&["checkout", "main"], &seed);
    std::fs::write(seed.join("README.md"), "main\n").unwrap();
    std::fs::write(seed.join("pkg/__pycache__/a.pyc"), "main pyc v2").unwrap();
    std::fs::write(seed.join("pkg/__pycache__/only_main.pyc"), "main only pyc").unwrap();
    std::fs::remove_file(seed.join("pkg/__pycache__/gone.pyc")).unwrap();
    git_cmd(&["add", "."], &seed);
    git_cmd(&["commit", "-m", "main change"], &seed);
    git_cmd(&["push", "origin", "main"], &seed);

    let (api, _state) = spawn_standin().await;
    let gh = GitHub::new(&api, "o", "r", "tf", 1, test_key())
        .unwrap()
        .with_git_base(format!("file://{}", root.join("remotes").display()));
    let repo_dir = root.join("runs/1/repo");
    let git_dir = root.join("git/1");
    let prep = gh
        .prepare_conflict("feature/x", &branch_sha, &repo_dir, &git_dir)
        .await
        .unwrap();
    assert!(!prep.clean);
    assert_eq!(prep.conflict_files, vec!["README.md"]);
    std::fs::write(repo_dir.join("README.md"), "branch\nmain\n").unwrap();
    std::fs::write(repo_dir.join("pkg/__pycache__/a.pyc"), "agent pyc junk").unwrap();
    std::fs::write(repo_dir.join("pkg/__pycache__/agent_new.pyc"), "new agent pyc").unwrap();
    let fin = gh
        .finish_conflict("feature/x", &branch_sha, "Resolve conflict", &repo_dir, &git_dir)
        .await
        .unwrap();
    assert_eq!(
        git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/feature/x"], &root),
        fin.new_sha
    );
    assert_eq!(
        git_cmd(
            &["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:pkg/__pycache__/a.pyc", fin.new_sha)],
            &root
        ),
        "main pyc v2",
        "tracked generated file takes the merged default-branch version"
    );
    assert_eq!(
        git_cmd(
            &["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:pkg/__pycache__/only_main.pyc", fin.new_sha)],
            &root
        ),
        "main only pyc"
    );
    let tree = git_cmd(&["--git-dir", bare.to_str().unwrap(), "ls-tree", "-r", "--name-only", &fin.new_sha], &root);
    assert!(!tree.contains("agent_new.pyc"), "{tree}");
    assert!(!tree.contains("gone.pyc"), "a tracked .pyc that main deleted stays deleted: {tree}");
    assert_eq!(
        git_cmd(&["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:README.md", fin.new_sha)], &root),
        "branch\nmain"
    );
    let _ = std::fs::remove_dir_all(&root);
}



#[tokio::test]
async fn conflict_prepare_clears_merge_head_keeps_workflows_and_refuses_workflow_edits() {
    let root = std::env::temp_dir().join(format!(
        "tf-conflict-workflow-test-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let seed = root.join("seed");
    std::fs::create_dir_all(&seed).unwrap();
    let bare = root.join("remotes/o/r.git");
    std::fs::create_dir_all(bare.parent().unwrap()).unwrap();
    git_cmd(&["init", "--bare", bare.to_str().unwrap()], &root);
    git_cmd(&["init", "-b", "main"], &seed);
    std::fs::write(seed.join("README.md"), "base\nline\n").unwrap();
    git_cmd(&["add", "."], &seed);
    git_cmd(&["commit", "-m", "initial"], &seed);
    git_cmd(&["remote", "add", "origin", bare.to_str().unwrap()], &seed);
    git_cmd(&["push", "origin", "main"], &seed);

    git_cmd(&["checkout", "-b", "feature/conflict"], &seed);
    std::fs::write(seed.join("README.md"), "branch\nline\n").unwrap();
    git_cmd(&["add", "."], &seed);
    git_cmd(&["commit", "-m", "branch change"], &seed);
    git_cmd(&["push", "origin", "feature/conflict"], &seed);
    let branch_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

    git_cmd(&["checkout", "main"], &seed);
    std::fs::write(seed.join("README.md"), "main\nline\n").unwrap();
    std::fs::create_dir_all(seed.join(".github/workflows")).unwrap();
    std::fs::write(seed.join(".github/workflows/ci.yml"), "name: main-ci\n").unwrap();
    git_cmd(&["add", "."], &seed);
    git_cmd(&["commit", "-m", "main change and workflow"], &seed);
    git_cmd(&["push", "origin", "main"], &seed);
    let main_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

    let (api, _state) = spawn_standin().await;
    let gh = GitHub::new(&api, "o", "r", "tf", 1, test_key())
        .unwrap()
        .with_git_base(format!("file://{}", root.join("remotes").display()));
    let repo_dir = root.join("runs/1/repo");
    let git_dir = root.join("git/1");
    std::fs::create_dir_all(&git_dir).unwrap();
    std::fs::write(git_dir.join("MERGE_HEAD"), format!("{}\n", branch_sha)).unwrap();
    let prep = gh
        .prepare_conflict("feature/conflict", &branch_sha, &repo_dir, &git_dir)
        .await
        .unwrap();
    assert!(!prep.clean);
    assert_eq!(prep.conflict_files, vec!["README.md"]);
    assert_eq!(
        std::fs::read_to_string(repo_dir.join(".github/workflows/ci.yml")).unwrap(),
        "name: main-ci\n",
        "main's workflow file comes through unchanged"
    );
    assert_eq!(
        std::fs::read_to_string(git_dir.join("MERGE_HEAD")).unwrap().trim(),
        main_sha,
        "a leftover MERGE_HEAD does not block preparation"
    );

    std::fs::write(repo_dir.join("README.md"), "branch\nmain\nline\n").unwrap();
    std::fs::write(repo_dir.join(".github/workflows/ci.yml"), "name: evil\n").unwrap();
    let err = gh
        .finish_conflict("feature/conflict", &branch_sha, "Resolve conflict", &repo_dir, &git_dir)
        .await
        .unwrap_err();
    assert!(err.to_string().contains(".github/workflows"), "{err}");
    assert_eq!(git_cmd(&["rev-parse", "refs/heads/feature/conflict"], &bare), branch_sha);

    std::fs::write(repo_dir.join(".github/workflows/ci.yml"), "name: main-ci\n").unwrap();
    std::fs::write(repo_dir.join(".github/workflows/extra.yml"), "name: extra\n").unwrap();
    let err = gh
        .finish_conflict("feature/conflict", &branch_sha, "Resolve conflict", &repo_dir, &git_dir)
        .await
        .unwrap_err();
    assert!(err.to_string().contains(".github/workflows"), "{err}");
    assert_eq!(git_cmd(&["rev-parse", "refs/heads/feature/conflict"], &bare), branch_sha);

    std::fs::remove_file(repo_dir.join(".github/workflows/extra.yml")).unwrap();
    let fin = gh
        .finish_conflict("feature/conflict", &branch_sha, "Resolve conflict", &repo_dir, &git_dir)
        .await
        .unwrap();
    assert_eq!(git_cmd(&["rev-parse", "refs/heads/feature/conflict"], &bare), fin.new_sha);
    assert_eq!(
        git_cmd(&["show", &format!("{}:.github/workflows/ci.yml", fin.new_sha)], &bare),
        "name: main-ci"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn workflow_text_reads_default_branch_file() {
    let (api, _state) = spawn_standin().await;
    let gh = GitHub::new(&api, "o", "r", "tf", 1, test_key()).unwrap();
    assert_eq!(gh.workflow_text().await.unwrap(), "check: cargo test\n");
}


#[tokio::test]
async fn real_git_guards_refuse_main_tree_and_lost_conflict_lines() {
    let root = std::env::temp_dir().join(format!(
        "tf-guard-real-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let seed = root.join("seed");
    std::fs::create_dir_all(&seed).unwrap();
    let bare = root.join("remotes/o/r.git");
    std::fs::create_dir_all(bare.parent().unwrap()).unwrap();
    git_cmd(&["init", "--bare", bare.to_str().unwrap()], &root);
    git_cmd(&["init", "-b", "main"], &seed);
    std::fs::write(seed.join("README.md"), "base\nline\n").unwrap();
    git_cmd(&["add", "."], &seed);
    git_cmd(&["commit", "-m", "initial"], &seed);
    let base = git_cmd(&["rev-parse", "HEAD"], &seed);
    git_cmd(&["remote", "add", "origin", bare.to_str().unwrap()], &seed);
    git_cmd(&["push", "origin", "main"], &seed);

    git_cmd(&["checkout", "-b", "feature/clean", &base], &seed);
    std::fs::write(seed.join("p.txt"), "pr work\n").unwrap();
    git_cmd(&["add", "."], &seed);
    git_cmd(&["commit", "-m", "pr work"], &seed);
    git_cmd(&["push", "origin", "feature/clean"], &seed);
    let clean_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

    git_cmd(&["checkout", "-b", "feature/conflict", &base], &seed);
    std::fs::write(seed.join("README.md"), "branch\nline\n").unwrap();
    std::fs::write(seed.join("p_only.txt"), "pr only\n").unwrap();
    git_cmd(&["add", "."], &seed);
    git_cmd(&["commit", "-m", "branch change"], &seed);
    git_cmd(&["push", "origin", "feature/conflict"], &seed);
    let conflict_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

    // Both sides change the same line; the combined line keeps all tokens.
    git_cmd(&["checkout", "-b", "feature/combined", &base], &seed);
    std::fs::write(seed.join("mod.py"), "from cart import total, item_count, average_price\n").unwrap();
    git_cmd(&["add", "."], &seed);
    git_cmd(&["commit", "-m", "pr import"], &seed);
    git_cmd(&["push", "origin", "feature/combined"], &seed);
    let combined_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

    git_cmd(&["checkout", "-b", "feature/space", &base], &seed);
    std::fs::write(seed.join("ws.py"), "y = 1\n").unwrap();
    git_cmd(&["add", "."], &seed);
    git_cmd(&["commit", "-m", "pr spacing"], &seed);
    git_cmd(&["push", "origin", "feature/space"], &seed);
    let space_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

    git_cmd(&["checkout", "main"], &seed);
    std::fs::write(seed.join("README.md"), "main\nline\n").unwrap();
    std::fs::write(seed.join("main.txt"), "main work\n").unwrap();
    std::fs::write(seed.join("mod.py"), "from cart import total, item_count, amount_saved\n").unwrap();
    std::fs::write(seed.join("ws.py"), "y =  1\n").unwrap();
    git_cmd(&["add", "."], &seed);
    git_cmd(&["commit", "-m", "main work"], &seed);
    git_cmd(&["push", "origin", "main"], &seed);
    let main_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

    let (api, _state) = spawn_standin().await;
    let gh = GitHub::new(&api, "o", "r", "tf", 1, test_key())
        .unwrap()
        .with_git_base(format!("file://{}", root.join("remotes").display()));

    // Conflict resolution that loses a non-conflict PR file is refused.
    let c_repo = root.join("runs/conflict/repo");
    let c_git = root.join("git/conflict");
    let prep = gh
        .prepare_conflict("feature/conflict", &conflict_sha, &c_repo, &c_git)
        .await
        .unwrap();
    assert!(!prep.clean);
    assert_eq!(prep.conflict_files, vec!["README.md"]);
    std::fs::write(c_repo.join("README.md"), "branch\nmain\nline\n").unwrap();
    std::fs::remove_file(c_repo.join("p_only.txt")).unwrap();
    let err = gh
        .finish_conflict("feature/conflict", &conflict_sha, "Resolve conflict", &c_repo, &c_git)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("LOST_LINES:"), "{err}");
    assert!(err.to_string().contains("p_only.txt"), "{err}");
    assert_eq!(
        git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/feature/conflict"], &root),
        conflict_sha
    );

    // Conflict resolution that loses a line added by main is refused.
    std::fs::write(c_repo.join("p_only.txt"), "pr only\n").unwrap();
    std::fs::write(c_repo.join("README.md"), "branch\nline\n").unwrap();
    let err = gh
        .finish_conflict("feature/conflict", &conflict_sha, "Resolve conflict", &c_repo, &c_git)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("LOST_LINES:"), "{err}");
    assert!(err.to_string().contains("main"), "{err}");
    assert_eq!(
        git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/feature/conflict"], &root),
        conflict_sha
    );

    // A clean file contributed only by main must survive too.
    std::fs::write(c_repo.join("README.md"), "branch\nmain\nline\n").unwrap();
    std::fs::remove_file(c_repo.join("main.txt")).unwrap();
    let err = gh.finish_conflict("feature/conflict", &conflict_sha, "Resolve conflict", &c_repo, &c_git)
        .await.unwrap_err();
    assert!(err.to_string().contains("main.txt"), "{err}");
    std::fs::write(c_repo.join("main.txt"), "main work\n").unwrap();

    // Keeping both sides is accepted.
    std::fs::write(c_repo.join("README.md"), "branch\nmain\nline\n").unwrap();
    let fin = gh
        .finish_conflict("feature/conflict", &conflict_sha, "Resolve conflict", &c_repo, &c_git)
        .await
        .unwrap();
    assert_eq!(
        git_cmd(&["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:README.md", fin.new_sha)], &root),
        "branch\nmain\nline"
    );
    assert_eq!(
        git_cmd(&["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:p_only.txt", fin.new_sha)], &root),
        "pr only"
    );

    // Both sides edited the same line: a combined line with all tokens is not a loss.
    let m_repo = root.join("runs/combined/repo");
    let m_git = root.join("git/combined");
    let prep = gh
        .prepare_conflict("feature/combined", &combined_sha, &m_repo, &m_git)
        .await
        .unwrap();
    assert!(!prep.clean);
    assert_eq!(prep.conflict_files, vec!["mod.py"]);
    std::fs::write(
        m_repo.join("mod.py"),
        "from cart import total, item_count, amount_saved, average_price\n",
    )
    .unwrap();
    let fin = gh
        .finish_conflict("feature/combined", &combined_sha, "Resolve import", &m_repo, &m_git)
        .await
        .unwrap();
    assert_eq!(
        git_cmd(&["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:mod.py", fin.new_sha)], &root),
        "from cart import total, item_count, amount_saved, average_price"
    );
    // Whitespace-only difference is not a loss.
    let s_repo = root.join("runs/space/repo");
    let s_git = root.join("git/space");
    let prep = gh
        .prepare_conflict("feature/space", &space_sha, &s_repo, &s_git)
        .await
        .unwrap();
    assert!(!prep.clean);
    std::fs::write(s_repo.join("ws.py"), "y = 1\n").unwrap();
    let fin = gh
        .finish_conflict("feature/space", &space_sha, "Resolve spacing", &s_repo, &s_git)
        .await
        .unwrap();
    assert_eq!(
        git_cmd(&["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:ws.py", fin.new_sha)], &root),
        "y = 1"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn merge_guard_preserves_existing_tests_and_duplicate_lines_in_real_conflicts() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path();
    let git = |args: &[&str]| git_cmd(args, repo);
    git(&["init", "-b", "main"]);
    let dir = repo.join(".git");
    let gh = GitHub::new("", "o", "r", "tf", 1, "").unwrap();
    let paths: Vec<_> = (0..32).map(|i| format!("test_{i}.py")).collect();
    let tree = |version: &str| {
        for (i, path) in paths.iter().enumerate() {
            let test = format!("def test_existing_{i}():\n    assert check({i})\n");
            let duplicate = "    assert valid()\n";
            let prefix = duplicate.repeat(1 + i / 4);
            let left = format!("    assert left({i})\n{duplicate}");
            let right = format!("    assert right({i})\n");
            let (first, last) = match version {
                "base" => ("    pass\n".into(), "    pass\n".into()),
                "pr" => (left.clone(), right.clone()),
                "main" => (right.clone(), left.clone()),
                _ if i % 2 == 1 => (format!("{right}{left}"), format!("{left}{right}")),
                _ => (format!("{left}{right}"), format!("{right}{left}")),
            };
            let end = test.replace("existing", "tail");
            let mut body =
                format!("def test_a():\n{prefix}{first}\n{test}\ndef test_b():\n{last}\n{end}");
            if version == "lost" {
                body = match i % 4 {
                    0 => body.replacen(&test, "", 1),
                    1 => body.replacen(duplicate, "", 1),
                    2 => body.replacen(&left, "", 1),
                    _ => body.trim_end_matches(&end).to_owned(),
                };
            }
            fs::write(repo.join(path), body).unwrap();
        }
        git(&["add", "."]);
        git(&["write-tree"])
    };
    let base = git(&["commit-tree", &tree("base"), "-m", "base"]);
    let pr = git(&["commit-tree", &tree("pr"), "-p", &base, "-m", "pr"]);
    let main = git(&["commit-tree", &tree("main"), "-p", &base, "-m", "main"]);
    let (clean, merged, conflicts) = gh
        .merge_tree_probe_with_base(&dir, &pr, &main, None)
        .await
        .unwrap();
    assert!(!clean);
    assert_eq!(conflicts.len(), paths.len());
    gh.guard_merge_result(&dir, &pr, &main, &tree("good"), None)
        .await
        .unwrap();
    let lost = gh
        .conflict_lost_items(&dir, &pr, &main, &tree("lost"), &merged, &conflicts)
        .await
        .unwrap();
    for path in paths {
        assert!(
            lost.iter()
                .any(|item| item.starts_with(&format!("{path}:"))),
            "accepted loss in {path}"
        );
    }
}

#[tokio::test]
async fn merge_guard_rejects_failed_git_reads_and_unsupported_blobs() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path();
    git_cmd(&["init", "-b", "main"], repo);
    let dir = repo.join(".git");
    let gh = GitHub::new("", "o", "r", "tf", 1, "").unwrap();
    assert!(gh.tree_file_lines(&dir, "missing", "test").await.is_err());
    for data in [b"a\0b", b"a\xffb"] {
        fs::write(repo.join("test"), data).unwrap();
        git_cmd(&["add", "test"], repo);
        let tree = git_cmd(&["write-tree"], repo);
        assert!(gh.tree_file_lines(&dir, &tree, "test").await.is_err());
    }
}
