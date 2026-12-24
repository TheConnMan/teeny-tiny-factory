mod reconstruction;

    use super::*;
    use axum::extract::{Path as AxPath, Query, State};
    use axum::http::StatusCode;
    use axum::response::{IntoResponse, Response};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use std::collections::{HashMap, HashSet};
    use std::path::Path as StdPath;
    use std::process::Command as StdCommand;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};


    fn temp_dir(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "tf-factory-test-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn git_cmd(args: &[&str], cwd: &StdPath) -> String {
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

    fn make_remote(root: &StdPath) -> PathBuf {
        let seed = root.join("seed");
        std::fs::create_dir_all(&seed).unwrap();
        std::fs::write(seed.join("README.md"), "# Demo\nline one\nline two\n").unwrap();
        let bare = root.join("remotes/o/r.git");
        std::fs::create_dir_all(bare.parent().unwrap()).unwrap();
        git_cmd(&["init", "--bare", bare.to_str().unwrap()], root);
        git_cmd(&["init", "-b", "main"], &seed);
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "initial"], &seed);
        git_cmd(&["remote", "add", "origin", bare.to_str().unwrap()], &seed);
        git_cmd(&["push", "origin", "main"], &seed);
        bare
    }

    fn test_key() -> String {
        static KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        KEY.get_or_init(|| {
            let out = StdCommand::new("openssl")
                .args(["genpkey", "-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:2048"])
                .output()
                .expect("openssl genpkey");
            assert!(out.status.success(), "openssl genpkey failed");
            String::from_utf8(out.stdout).unwrap()
        })
        .clone()
    }

    // ---------- fake cluster ----------

    #[derive(Clone, Copy)]
    enum Behavior {
        Auto,
        Manual,
        HangStart,
        FailJob,
    }

    #[derive(Clone)]
    struct Job {
        token: String,
        status: String,
        reason: String,
        logs: Vec<String>,
    }

    struct ClusterState {
        jobs: Mutex<HashMap<u64, Job>>,
        post_attempts: Mutex<HashMap<u64, usize>>,
        behaviors: Mutex<HashMap<u64, Behavior>>,
        data_dir: PathBuf,
    }

    impl ClusterState {
        fn new(data_dir: PathBuf) -> Self {
            Self {
                jobs: Mutex::new(HashMap::new()),
                post_attempts: Mutex::new(HashMap::new()),
                behaviors: Mutex::new(HashMap::new()),
                data_dir,
            }
        }
        fn behavior(&self, ticket: u64, b: Behavior) {
            self.behaviors.lock().unwrap().insert(ticket, b);
        }
        fn attempts(&self, run: u64) -> usize {
            *self.post_attempts.lock().unwrap().get(&run).unwrap_or(&0)
        }
        fn job(&self, run: u64) -> Option<Job> {
            self.jobs.lock().unwrap().get(&run).cloned()
        }
        fn runs_with_jobs(&self) -> Vec<u64> {
            let mut v: Vec<u64> = self.jobs.lock().unwrap().keys().copied().collect();
            v.sort();
            v
        }
        fn attempted_runs(&self) -> Vec<u64> {
            let mut v: Vec<u64> = self.post_attempts.lock().unwrap().keys().copied().collect();
            v.sort();
            v
        }
        fn set_status(&self, run: u64, status: &str) {
            if let Some(j) = self.jobs.lock().unwrap().get_mut(&run) {
                j.status = status.to_string();
            }
        }
        fn push_log(&self, run: u64, line: &str) {
            if let Some(j) = self.jobs.lock().unwrap().get_mut(&run) {
                j.logs.push(line.to_string());
            }
        }
        fn write_result(&self, run: u64, ticket: u64, result: Value) {
            let dir = self.data_dir.join("runs").join(run.to_string());
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("result.json"), serde_json::to_vec(&result).unwrap()).unwrap();
            let _ = ticket;
        }
        fn complete_pr(&self, run: u64, ticket: u64) {
            let repo = self.data_dir.join("runs").join(run.to_string()).join("repo");
            let readme = repo.join("README.md");
            let old = std::fs::read_to_string(&readme).unwrap_or_default();
            let rest: String = old.lines().skip(1).map(|l| format!("{l}\n")).collect();
            std::fs::write(&readme, format!("# Demo ticket {ticket}\n{rest}")).unwrap();
            self.write_result(
                run,
                ticket,
                json!({
                    "outcome": "pr",
                    "title": format!("Fix ticket {ticket}"),
                    "summary": format!("Changed the first line for ticket {ticket}."),
                    "tested": ["scripted check"],
                    "untested": [],
                    "decisions": [],
                    "unfinished": false,
                    "question": "",
                    "recommendation": "",
                    "evidence": "",
                    "reason": "",
                    "plan": ""
                }),
            );
            let mut logs = self.jobs.lock().unwrap();
            if let Some(j) = logs.get_mut(&run) {
                j.logs.push(r#"{"type":"stage","stage":"planning"}"#.into());
                j.logs.push(format!(
                    r#"{{"type":"out","kind":"edit","text":"Edited README.md for ticket {ticket}"}}"#
                ));
                j.logs.push(format!(
                    r#"{{"type":"out","kind":"say","text":"Done ticket {ticket}"}}"#
                ));
                j.logs.push(format!("raw line ticket {ticket}"));
                j.status = "succeeded".into();
            }
        }
        fn fail(&self, run: u64, reason: &str) {
            if let Some(j) = self.jobs.lock().unwrap().get_mut(&run) {
                j.status = "failed".into();
                j.reason = reason.to_string();
            }
        }
    }

    fn auto_simulate(state: Arc<ClusterState>, run: u64, ticket: u64, behavior: Behavior) {
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(5)).await;
            match behavior {
                Behavior::FailJob => state.fail(run, "OOMKilled"),
                _ => state.complete_pr(run, ticket),
            }
        });
    }

    async fn cluster_start(
        State(st): State<Arc<ClusterState>>,
        Json(body): Json<Value>,
    ) -> Response {
        let name = body
            .pointer("/metadata/name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let run: u64 = name.strip_prefix("agent-").and_then(|s| s.parse().ok()).unwrap_or(0);
        *st.post_attempts.lock().unwrap().entry(run).or_insert(0) += 1;
        let task_path = st.data_dir.join("runs").join(run.to_string()).join("task.json");
        let task: Value = std::fs::read_to_string(&task_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null);
        let ticket = task.get("number").and_then(Value::as_u64).unwrap_or(0);
        let behavior = st
            .behaviors
            .lock()
            .unwrap()
            .get(&ticket)
            .copied()
            .unwrap_or(Behavior::Auto);
        match behavior {
            Behavior::HangStart => {
                tokio::time::sleep(Duration::from_secs(3600)).await;
                return (StatusCode::INTERNAL_SERVER_ERROR, "{}").into_response();
            }
            _ => {}
        }
        let token = body
            .pointer("/spec/template/spec/containers/0/env")
            .and_then(Value::as_array)
            .and_then(|a| a.iter().find(|e| e.get("name").and_then(Value::as_str) == Some("MODEL_TOKEN")))
            .and_then(|e| e.get("value"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        {
            let mut jobs = st.jobs.lock().unwrap();
            if jobs.contains_key(&run) {
                return (StatusCode::CONFLICT, "{}").into_response();
            }
            jobs.insert(
                run,
                Job {
                    token,
                    status: "pending".into(),
                    reason: String::new(),
                    logs: Vec::new(),
                },
            );
        }
        if matches!(behavior, Behavior::Auto | Behavior::FailJob) {
            auto_simulate(st.clone(), run, ticket, behavior);
        }
        (StatusCode::CREATED, Json(json!({}))).into_response()
    }

    async fn cluster_get_job(
        State(st): State<Arc<ClusterState>>,
        AxPath((_ns, name)): AxPath<(String, String)>,
    ) -> Response {
        let run: u64 = name.strip_prefix("agent-").and_then(|s| s.parse().ok()).unwrap_or(0);
        let job = st.jobs.lock().unwrap().get(&run).cloned();
        match job {
            None => (StatusCode::NOT_FOUND, Json(json!({}))).into_response(),
            Some(j) => {
                let status = match j.status.as_str() {
                    "succeeded" => json!({"succeeded": 1}),
                    "failed" => json!({"conditions": [{"type": "Failed", "status": "True", "reason": "BackoffLimitExceeded", "message": j.reason}]}),
                    _ => json!({"active": 1}),
                };
                Json(json!({"metadata": {"name": name}, "status": status})).into_response()
            }
        }
    }

    fn pod_json(run: u64, status: &str) -> Value {
        let phase = match status {
            "running" => json!({"phase": "Running", "containerStatuses": [{"state": {"running": {}}}]}),
            "succeeded" => json!({"phase": "Succeeded"}),
            "failed" => json!({"phase": "Failed", "reason": "DeadlineExceeded"}),
            _ => json!({"phase": "Pending"}),
        };
        json!({
            "metadata": {"name": format!("pod-{run}"), "creationTimestamp": "2026-01-01T00:00:00Z"},
            "status": phase
        })
    }

    async fn cluster_pods(
        State(st): State<Arc<ClusterState>>,
        AxPath(_ns): AxPath<String>,
        Query(q): Query<HashMap<String, String>>,
    ) -> Json<Value> {
        let sel = q.get("labelSelector").cloned().unwrap_or_default();
        let run: u64 = sel
            .split(',')
            .find_map(|p| p.strip_prefix("run="))
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let items: Vec<Value> = st
            .jobs
            .lock()
            .unwrap()
            .get(&run)
            .map(|j| vec![pod_json(run, &j.status)])
            .unwrap_or_default();
        Json(json!({"items": items}))
    }

    async fn cluster_logs(
        State(st): State<Arc<ClusterState>>,
        AxPath((_ns, pod)): AxPath<(String, String)>,
    ) -> Response {
        let run: u64 = pod.strip_prefix("pod-").and_then(|s| s.parse().ok()).unwrap_or(0);
        let logs = st
            .jobs
            .lock()
            .unwrap()
            .get(&run)
            .map(|j| j.logs.clone())
            .unwrap_or_default();
        let text: String = logs
            .iter()
            .map(|l| format!("2026-01-01T00:00:00Z {l}\n"))
            .collect();
        (StatusCode::OK, text).into_response()
    }

    async fn cluster_delete(
        State(st): State<Arc<ClusterState>>,
        AxPath((_ns, name)): AxPath<(String, String)>,
    ) -> Response {
        let run: u64 = name.strip_prefix("agent-").and_then(|s| s.parse().ok()).unwrap_or(0);
        st.jobs.lock().unwrap().remove(&run);
        (StatusCode::OK, Json(json!({}))).into_response()
    }

    async fn spawn_cluster(data_dir: PathBuf) -> (String, Arc<ClusterState>) {
        let state = Arc::new(ClusterState::new(data_dir));
        let app = Router::new()
            .route("/apis/batch/v1/namespaces/{ns}/jobs", post(cluster_start))
            .route("/apis/batch/v1/namespaces/{ns}/jobs/{name}", get(cluster_get_job).delete(cluster_delete))
            .route("/api/v1/namespaces/{ns}/pods", get(cluster_pods))
            .route("/api/v1/namespaces/{ns}/pods/{pod}/log", get(cluster_logs))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), state)
    }

    // ---------- local GitHub stand-in ----------

    #[derive(Clone)]
    struct GhIssue {
        number: u64,
        title: String,
        body: String,
        event_id: u64,
        actor: String,
    }

    #[derive(Clone)]
    struct GhComment {
        id: u64,
        body: String,
        author: String,
        is_bot: bool,
        created_at: String,
    }

    #[derive(Clone)]
    struct GhPr {
        number: u64,
        branch: String,
        title: String,
        body: String,
        state: String,
        merged: bool,
    }

    struct GhState {
        issues: Mutex<Vec<GhIssue>>,
        comments: Mutex<HashMap<u64, Vec<GhComment>>>,
        prs: Mutex<Vec<GhPr>>,
        next_comment: AtomicU64,
        next_pr: AtomicU64,
        create_calls: AtomicUsize,
        post_comment_calls: AtomicUsize,
        fail_pr_before: AtomicBool,
        fail_pr_after: AtomicBool,
        fail_comment_before: AtomicBool,
        fail_comment_after: AtomicBool,
        slow_comments: Mutex<HashMap<u64, Arc<tokio::sync::Notify>>>,
        comments_started: tokio::sync::Notify,
    }

    impl GhState {
        fn new() -> Self {
            Self {
                issues: Mutex::new(Vec::new()),
                comments: Mutex::new(HashMap::new()),
                prs: Mutex::new(Vec::new()),
                next_comment: AtomicU64::new(1),
                next_pr: AtomicU64::new(1),
                create_calls: AtomicUsize::new(0),
                post_comment_calls: AtomicUsize::new(0),
                fail_pr_before: AtomicBool::new(false),
                fail_pr_after: AtomicBool::new(false),
                fail_comment_before: AtomicBool::new(false),
                fail_comment_after: AtomicBool::new(false),
                slow_comments: Mutex::new(HashMap::new()),
                comments_started: tokio::sync::Notify::new(),
            }
        }
        fn add_issue(&self, number: u64, event_id: u64) {
            self.issues.lock().unwrap().push(GhIssue {
                number,
                title: format!("Ticket {number}"),
                body: "Please change the first line.".into(),
                event_id,
                actor: "alice".into(),
            });
        }
        fn comments_for(&self, number: u64) -> Vec<GhComment> {
            self.comments.lock().unwrap().get(&number).cloned().unwrap_or_default()
        }
        fn prs(&self) -> Vec<GhPr> {
            self.prs.lock().unwrap().clone()
        }
    }

    fn comment_json(c: &GhComment) -> Value {
        json!({
            "id": c.id,
            "body": c.body,
            "created_at": c.created_at,
            "html_url": format!("https://example.test/comment/{}", c.id),
            "user": {"login": c.author, "type": if c.is_bot { "Bot" } else { "User" }}
        })
    }

    fn pr_json(p: &GhPr) -> Value {
        json!({
            "number": p.number,
            "html_url": format!("https://example.test/pull/{}", p.number),
            "state": p.state,
            "merged": p.merged,
            "title": p.title,
            "body": p.body,
            "user": {"login": "tf-bot[bot]", "type": "Bot"},
            "head": {"ref": p.branch, "repo": {"full_name": "o/r"}},
            "draft": false
        })
    }

    async fn gh_installation() -> Json<Value> {
        Json(json!({"id": 42}))
    }
    async fn gh_access_token() -> Json<Value> {
        Json(json!({"token": "tok", "expires_at": "2099-01-01T00:00:00Z"}))
    }
    async fn gh_user() -> Json<Value> {
        Json(json!({"login": "tf-bot[bot]", "id": 999, "type": "Bot"}))
    }
    async fn gh_repo() -> Json<Value> {
        Json(json!({"default_branch": "main"}))
    }
    async fn gh_issues(State(st): State<Arc<GhState>>) -> Json<Value> {
        let list: Vec<Value> = st
            .issues
            .lock()
            .unwrap()
            .iter()
            .map(|i| {
                json!({
                    "number": i.number,
                    "title": i.title,
                    "comments": st.comments_for(i.number).len(),
                    "body": i.body,
                    "html_url": format!("https://example.test/issues/{}", i.number),
                    "user": {"login": "reporter", "type": "User"},
                    "created_at": "2026-01-01T00:00:00Z",
                    "labels": [{"name": "tf"}]
                })
            })
            .collect();
        Json(Value::Array(list))
    }
    async fn gh_events(
        State(st): State<Arc<GhState>>,
        AxPath((_o, _r, number)): AxPath<(String, String, u64)>,
    ) -> Json<Value> {
        let issue = st.issues.lock().unwrap().iter().find(|i| i.number == number).cloned();
        match issue {
            Some(i) => Json(json!([{
                "id": i.event_id,
                "event": "labeled",
                "created_at": "2026-01-01T00:00:00Z",
                "actor": {"login": i.actor},
                "label": {"name": "tf"}
            }])),
            None => Json(json!([])),
        }
    }
    async fn gh_get_comments(
        State(st): State<Arc<GhState>>,
        AxPath((_o, _r, number)): AxPath<(String, String, u64)>,
    ) -> Json<Value> {
        let delay = st.slow_comments.lock().unwrap().remove(&number);
        if let Some(release) = delay {
            st.comments_started.notify_one();
            release.notified().await;
        }
        let list: Vec<Value> = st.comments_for(number).iter().map(comment_json).collect();
        Json(Value::Array(list))
    }
    async fn gh_post_comment(
        State(st): State<Arc<GhState>>,
        AxPath((_o, _r, number)): AxPath<(String, String, u64)>,
        Json(body): Json<Value>,
    ) -> Response {
        st.post_comment_calls.fetch_add(1, Ordering::SeqCst);
        if st.fail_comment_before.load(Ordering::SeqCst) {
            return (StatusCode::INTERNAL_SERVER_ERROR, "{}").into_response();
        }
        let id = st.next_comment.fetch_add(1, Ordering::SeqCst);
        let c = GhComment {
            id,
            body: body.get("body").and_then(Value::as_str).unwrap_or("").to_string(),
            author: "tf-bot[bot]".into(),
            is_bot: true,
            created_at: "2026-01-02T00:00:00Z".into(),
        };
        st.comments.lock().unwrap().entry(number).or_default().push(c.clone());
        if st.fail_comment_after.swap(false, Ordering::SeqCst) {
            return (StatusCode::INTERNAL_SERVER_ERROR, "{}").into_response();
        }
        Json(comment_json(&c)).into_response()
    }
    async fn gh_list_pulls(
        State(st): State<Arc<GhState>>,
        Query(q): Query<HashMap<String, String>>,
    ) -> Json<Value> {
        let head = q.get("head").cloned().unwrap_or_default();
        let branch = head.split_once(':').map(|(_, b)| b).unwrap_or(&head);
        let list: Vec<Value> = st
            .prs
            .lock()
            .unwrap()
            .iter()
            .filter(|p| head.is_empty() || p.branch == branch)
            .map(pr_json)
            .collect();
        Json(Value::Array(list))
    }
    async fn gh_create_pull(
        State(st): State<Arc<GhState>>,
        Json(body): Json<Value>,
    ) -> Response {
        st.create_calls.fetch_add(1, Ordering::SeqCst);
        if st.fail_pr_before.load(Ordering::SeqCst) {
            return (StatusCode::INTERNAL_SERVER_ERROR, "{}").into_response();
        }
        let branch = body.get("head").and_then(Value::as_str).unwrap_or("").to_string();
        if let Some(p) = st.prs.lock().unwrap().iter().find(|p| p.branch == branch).cloned() {
            return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"message": "exists", "pr": pr_json(&p)}))).into_response();
        }
        let number = st.next_pr.fetch_add(1, Ordering::SeqCst);
        let pr = GhPr {
            number,
            branch,
            title: body.get("title").and_then(Value::as_str).unwrap_or("").to_string(),
            body: body.get("body").and_then(Value::as_str).unwrap_or("").to_string(),
            state: "open".into(),
            merged: false,
        };
        st.prs.lock().unwrap().push(pr.clone());
        if st.fail_pr_after.swap(false, Ordering::SeqCst) {
            return (StatusCode::INTERNAL_SERVER_ERROR, "{}").into_response();
        }
        Json(pr_json(&pr)).into_response()
    }
    async fn gh_get_pull(
        State(st): State<Arc<GhState>>,
        AxPath((_o, _r, number)): AxPath<(String, String, u64)>,
    ) -> Response {
        match st.prs.lock().unwrap().iter().find(|p| p.number == number).cloned() {
            Some(p) => Json(pr_json(&p)).into_response(),
            None => (StatusCode::NOT_FOUND, Json(json!({"message": "not found"}))).into_response(),
        }
    }

    async fn spawn_github() -> (String, Arc<GhState>) {
        let state = Arc::new(GhState::new());
        let app = Router::new()
            .route("/repos/{owner}/{repo}/installation", get(gh_installation))
            .route("/app/installations/{id}/access_tokens", post(gh_access_token))
            .route("/user", get(gh_user))
            .route("/repos/{owner}/{repo}", get(gh_repo))
            .route("/repos/{owner}/{repo}/issues", get(gh_issues))
            .route("/repos/{owner}/{repo}/issues/{number}/events", get(gh_events))
            .route(
                "/repos/{owner}/{repo}/issues/{number}/comments",
                get(gh_get_comments).post(gh_post_comment),
            )
            .route("/repos/{owner}/{repo}/pulls", get(gh_list_pulls).post(gh_create_pull))
            .route("/repos/{owner}/{repo}/pulls/{number}", get(gh_get_pull))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), state)
    }

    // ---------- harness ----------

    struct Harness {
        root: PathBuf,
        data_dir: PathBuf,
        secrets_dir: PathBuf,
        cluster_base: String,
        cluster: Arc<ClusterState>,
        gh: Arc<GhState>,
        bare: PathBuf,
    }

    impl Harness {
        async fn new(name: &str) -> Self {
            let root = temp_dir(name);
            let data_dir = root.join("data");
            let secrets_dir = root.join("secrets");
            std::fs::create_dir_all(&data_dir).unwrap();
            std::fs::create_dir_all(&secrets_dir).unwrap();
            std::fs::write(secrets_dir.join("app.pem"), test_key()).unwrap();
            let bare = make_remote(&root);
            let (cluster_base, cluster) = spawn_cluster(data_dir.clone()).await;
            let (gh_base, gh) = spawn_github().await;
            let git_base = format!("file://{}", root.join("remotes").to_str().unwrap());
            unsafe {
                std::env::set_var("TF_GITHUB_API", &gh_base);
                std::env::set_var("TF_GITHUB_APP_ID", "12345");
                std::env::set_var("TF_GIT_BASE", &git_base);
            }
            Self {
                root,
                data_dir,
                secrets_dir,
                cluster_base,
                cluster,
                gh,
                bare,
            }
        }

        fn config(&self, max_concurrent: usize) -> Config {
            Config {
                data_dir: self.data_dir.clone(),
                secrets_dir: self.secrets_dir.clone(),
                scripted: true,
                repo: "o/r".into(),
                label: "tf".into(),
                planner_model: "m".into(),
                implementer_model: "m".into(),
                spend_limit_usd: 5.0,
                max_concurrent,
                allowed: vec!["alice".into()],
                channel: String::new(),
                gate_ip: "127.0.0.1".into(),
                namespace: "factory".into(),
                agent_image: "factory:test".into(),
                poll_secs: 1,
                run_retention_secs: 600,
                web_port: 0,
                gate_port: 0,
                proxy_port: 0,
            }
        }

        fn settings(&self, max_concurrent: usize) -> Settings {
            let cfg = self.config(max_concurrent);
            cfg.settings()
        }

        fn engine(&self, max_concurrent: usize, retention: i64) -> Engine {
            let cfg = self.config(max_concurrent);
            let store = tf_core::Store::open(&self.data_dir.join("factory.db")).unwrap();
            let cur = store.get_settings();
            if cur.repo.is_empty() {
                store.save_settings(&cfg.settings()).unwrap();
            } else if cur.max_concurrent != max_concurrent {
                let mut s = cur;
                s.max_concurrent = max_concurrent;
                store.save_settings(&s).unwrap();
            }
            let forge = Arc::new(ForgeAdapter::new(cfg.clone(), None));
            let ledger: Arc<dyn Ledger> = Arc::new(
                tf_gate::SqliteLedger::open(&self.data_dir.join("gate.db").to_string_lossy()).unwrap(),
            );
            let gate = Arc::new(GateAdapter { ledger, tokens: Mutex::new(HashMap::new()) });
            let kube = tf_kube::Kube::with_base_url(
                &self.cluster_base,
                tf_kube::Config {
                    namespace: "factory".into(),
                    agent_image: "factory:test".into(),
                    pvc_name: "factory-data".into(),
                    limits: tf_kube::Limits { cpu: "1".into(), memory: "1Gi".into() },
                },
            )
            .unwrap();
            let cluster = Arc::new(ClusterAdapter {
                kube: Some(kube),
                scripted: true,
                forge: forge.clone(),
                data_dir: self.data_dir.clone(),
            });
            let workspace = Arc::new(WorkspaceAdapter { data_dir: self.data_dir.clone() });
            Engine::new(store, forge.clone(), forge, cluster, gate, workspace)
                .with_data_dir(self.data_dir.clone())
                .with_cleanup_delay(retention)
                .with_retry_base(0)
                .with_bg_wait(250)
                .with_agent_urls("http://127.0.0.1:1/v1", "http://127.0.0.1:1", true)
        }

        fn seed_settings(&self, max_concurrent: usize) {
            let store = tf_core::Store::open(&self.data_dir.join("factory.db")).unwrap();
            store.save_settings(&self.settings(max_concurrent)).unwrap();
        }
    }

    async fn drive(engine: &Engine, mut done: impl FnMut(&Engine) -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while std::time::Instant::now() < deadline {
            engine.tick().await.unwrap();
            if done(engine) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        let ts: Vec<_> = engine.tickets().into_iter().map(|t| format!("{}:{}", t.number, t.status)).collect();
        panic!("condition not reached within 15 seconds: {ts:?}");
    }

    fn ticket_status(engine: &Engine, number: u64) -> String {
        engine.ticket(number).map(|t| t.status).unwrap_or_default()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn five_tickets_two_slots_wait_and_never_duplicate() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let h = Harness::new("five-slots").await;
        h.seed_settings(2);
        for n in 1..=5 {
            h.gh.add_issue(n, n * 10);
            h.cluster.behavior(n, Behavior::Manual);
        }
        let engine = h.engine(2, 600);
        drive(&engine, |_| h.cluster.runs_with_jobs().len() >= 2).await;
        let jobs = h.cluster.runs_with_jobs();
        assert_eq!(jobs.len(), 2, "only two slots may start: {jobs:?}");
        assert_eq!(ticket_status(&engine, 1), "running");
        assert_eq!(ticket_status(&engine, 2), "running");
        assert_eq!(ticket_status(&engine, 3), "queued");
        assert_eq!(ticket_status(&engine, 5), "queued");
        let runs: Vec<_> = (1..=5).map(|n| engine.ticket(n).unwrap().run).collect();
        let store = engine.store();
        let mut tokens = HashSet::new();
        let mut branches = HashSet::new();
        for n in 1..=2 {
            let run = store.runs_for_ticket(n).unwrap().pop().unwrap();
            assert!(!run.gate_token.is_empty());
            assert!(tokens.insert(run.gate_token.clone()), "tokens must differ");
            assert!(branches.insert(run.branch.clone()), "branches must differ");
            assert!(h.data_dir.join("runs").join(run.id.to_string()).join("task.json").is_file());
            assert!(h.data_dir.join("git").join(run.id.to_string()).join("HEAD").is_file());
        }
        assert_eq!(runs.len(), 5);

        // Finish 1; slot frees and 3 starts (not 4 or 5).
        let r1 = store.runs_for_ticket(1).unwrap().pop().unwrap().id;
        h.cluster.complete_pr(r1, 1);
        drive(&engine, |e| ticket_status(e, 1) == "pr_open").await;
        engine.tick().await.unwrap();
        let r3 = store.runs_for_ticket(3).unwrap().pop().unwrap().id;
        assert_eq!(h.cluster.attempts(r3), 1, "third run should start");
        let r5 = store.runs_for_ticket(5).unwrap().pop().unwrap().id;
        assert_eq!(h.cluster.attempts(r5), 0);
        assert_eq!(ticket_status(&engine, 5), "queued");

        // Finish 2; 4 starts.
        let r2 = store.runs_for_ticket(2).unwrap().pop().unwrap().id;
        h.cluster.complete_pr(r2, 2);
        drive(&engine, |e| ticket_status(e, 2) == "pr_open").await;
        engine.tick().await.unwrap();
        let r4 = store.runs_for_ticket(4).unwrap().pop().unwrap().id;
        assert_eq!(h.cluster.attempts(r4), 1);
        assert_eq!(h.cluster.attempts(r5), 0);

        // Finish 3 and 4; 5 starts.
        h.cluster.complete_pr(r3, 3);
        drive(&engine, |e| ticket_status(e, 3) == "pr_open").await;
        engine.tick().await.unwrap();
        assert_eq!(h.cluster.attempts(r5), 1);
        h.cluster.complete_pr(r4, 4);
        drive(&engine, |e| ticket_status(e, 4) == "pr_open").await;
        h.cluster.complete_pr(r5, 5);
        drive(&engine, |e| (1..=5).all(|n| ticket_status(e, n) == "pr_open")).await;

        let prs = h.gh.prs();
        assert_eq!(prs.len(), 5);
        let mut branches: Vec<_> = prs.iter().map(|p| p.branch.clone()).collect();
        branches.sort();
        branches.dedup();
        assert_eq!(branches.len(), 5);
        assert!(prs.iter().all(|p| p.state == "open"));
        for n in 1..=5 {
            let body = prs.iter().find(|p| p.branch.starts_with(&format!("teeny-tiny/{n}-"))).unwrap();
            assert!(body.body.contains(&format!("Closes #{n}")));
            // Each ticket's output only mentions its own ticket.
            let outs = engine.output(n, 0);
            assert_eq!(outs.len(), 3, "ticket {n} outputs: {outs:?}");
            assert!(outs.iter().all(|l| !l.text.contains(&format!("ticket {}", (n % 5) + 1))));
        }
        // Same first line in every branch, each with its own value; all PRs still open.
        for n in 1..=5 {
            let branch = &prs.iter().find(|p| p.branch.starts_with(&format!("teeny-tiny/{n}-"))).unwrap().branch;
            let line = git_cmd(&["--git-dir", h.bare.to_str().unwrap(), "show", &format!("{branch}:README.md")], &h.root);
            assert!(line.starts_with(&format!("# Demo ticket {n}")));
        }
        // Extra ticks never create or run anything twice.
        for _ in 0..3 {
            engine.tick().await.unwrap();
        }
        assert_eq!(h.gh.prs().len(), 5);
        for n in 1..=5 {
            let run = store.runs_for_ticket(n).unwrap().pop().unwrap().id;
            assert_eq!(h.cluster.attempts(run), 1, "run {run} started twice");
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn slow_github_and_hanging_job_do_not_block_others_or_page() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let h = Harness::new("slow-hang").await;
        h.seed_settings(2);
        for n in 1..=5 {
            h.gh.add_issue(n, n * 10);
        }
        // Ticket 1's start is stuck in a slow GitHub comments call; ticket 4 fails.
        let release = Arc::new(tokio::sync::Notify::new());
        h.gh.slow_comments.lock().unwrap().insert(1, release.clone());
        h.cluster.behavior(4, Behavior::FailJob);
        let engine = h.engine(2, 600);
        let e2 = engine.clone();
        let tick = tokio::spawn(async move { e2.tick().await.unwrap() });
        let limit = Duration::from_secs(10);
        tokio::time::timeout(limit, h.gh.comments_started.notified()).await.expect("no comments request");
        assert!(engine.ticket(2).is_some());
        assert!(engine.tickets().len() >= 2);
        tokio::time::timeout(limit, tick).await.expect("tick waited for GitHub").unwrap();
        release.notify_one();
        drive(&engine, |e| {
            (2..=5).all(|n| matches!(ticket_status(e, n).as_str(), "pr_open" | "failed"))
                && ticket_status(e, 1) == "pr_open"
        })
        .await;
        assert_eq!(ticket_status(&engine, 4), "failed");
        assert_eq!(ticket_status(&engine, 1), "pr_open");
        assert_eq!(h.gh.prs().len(), 4);
        let comments = h.gh.comments_for(4);
        assert_eq!(comments.iter().filter(|c| c.is_bot).count(), 1);

        // A permanently hanging start must not stop the other slot.
        let h2 = Harness::new("hang-slot").await;
        h2.seed_settings(2);
        for n in 1..=3 {
            h2.gh.add_issue(n, n * 10);
        }
        h2.cluster.behavior(1, Behavior::HangStart);
        let engine2 = h2.engine(2, 600);
        tokio::time::timeout(limit, engine2.tick()).await.expect("hang blocked tick").unwrap();
        drive(&engine2, |e| {
            ticket_status(e, 2) == "pr_open" && ticket_status(e, 3) == "pr_open"
        })
        .await;
        assert_eq!(ticket_status(&engine2, 1), "running");
        assert_eq!(h2.gh.prs().len(), 2);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn restart_boundaries_keep_one_run_one_pr_one_comment() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let h = Harness::new("restart").await;
        h.seed_settings(2);
        h.cluster.behavior(10, Behavior::Manual);
        h.gh.add_issue(10, 100);

        // 1) After the run is saved queued (before any engine starts it).
        {
            let store = tf_core::Store::open(&h.data_dir.join("factory.db")).unwrap();
            store.upsert_issue(
                &CoreIssue {
                    number: 10,
                    title: "Ticket 10".into(),
                    body: "Please change the first line.".into(),
                    url: "https://example.test/issues/10".into(),
                    author: "reporter".into(),
                    created_at: 1,
                    label_event: Some(LabelEvent { id: 100, actor: "alice".into() }),
                },
                1,
            )
            .unwrap();
            store
                .create_run(10, "label:100", "queued", 1, "m", "m")
                .unwrap();
        }
        let engine = h.engine(2, 600);
        drive(&engine, |_| h.cluster.attempted_runs().len() == 1).await;
        let run10 = engine.store().runs_for_ticket(10).unwrap().pop().unwrap().id;
        assert_eq!(h.cluster.attempts(run10), 1);
        drop(engine);

        // 2) After the Job is created, with the token still valid after restart.
        let token = h.cluster.job(run10).unwrap().token;
        let ledger = tf_gate::SqliteLedger::open(&h.data_dir.join("gate.db").to_string_lossy()).unwrap();
        assert!(ledger.resolve(&token).is_some(), "token must survive restart");
        let gate_ledger: Arc<dyn Ledger> = Arc::new(
            tf_gate::SqliteLedger::open(&h.data_dir.join("gate.db").to_string_lossy()).unwrap(),
        );
        let gate_state = Arc::new(tf_gate::GateState::new(
            gate_ledger,
            tf_gate::ModelGateConfig {
                upstream_base: "http://127.0.0.1:1".into(),
                api_key: "key".into(),
                allowed_models: vec!["m".into()],
                max_tokens: 100,
                prices: tf_gate::Prices {
                    input_per_m: 1.0,
                    cached_input_per_m: 1.0,
                    output_per_m: 1.0,
                },
                retries: 0,
                backoff_ms: 1,
            },
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let gate_addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = tf_gate::serve_model_gate(listener, gate_state).await;
        });
        let mut sock = tokio::net::TcpStream::connect(gate_addr).await.unwrap();
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        sock.write_all(
            format!("GET /v1/models HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n").as_bytes(),
        )
        .await
        .unwrap();
        let mut resp = Vec::new();
        sock.read_to_end(&mut resp).await.unwrap();
        let text = String::from_utf8_lossy(&resp);
        assert!(text.starts_with("HTTP/1.1 200"), "gate rejected token: {text}");

        let engine = h.engine(2, 600);
        engine.tick().await.unwrap();
        assert_eq!(h.cluster.attempts(run10), 1, "job must not be started twice");
        drop(engine);

        // 3) Mid-output: restart after some lines, continue with no duplicates.
        h.cluster.push_log(run10, r#"{"type":"out","kind":"say","text":"first line"}"#);
        h.cluster.push_log(run10, r#"{"type":"out","kind":"say","text":"second line"}"#);
        let engine = h.engine(2, 600);
        engine.tick().await.unwrap();
        assert_eq!(engine.output(10, 0).len(), 2);
        drop(engine);
        h.cluster.push_log(run10, r#"{"type":"out","kind":"say","text":"third line"}"#);
        let engine = h.engine(2, 600);
        engine.tick().await.unwrap();
        let outs = engine.output(10, 0);
        assert_eq!(outs.len(), 3, "output lines: {outs:?}");
        assert_eq!(outs.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), vec!["first line", "second line", "third line"]);
        drop(engine);

        // 4) After Job succeeded (result written, engine not yet processed it).
        h.cluster.complete_pr(run10, 10);
        let engine = h.engine(2, 600);
        drive(&engine, |e| ticket_status(e, 10) == "pr_open").await;
        assert_eq!(h.gh.prs().len(), 1);
        assert_eq!(engine.output(10, 0).len(), 6);
        let texts: Vec<_> = engine.output(10, 0).into_iter().map(|l| l.text).collect();
        assert_eq!(texts.iter().filter(|t| *t == "first line").count(), 1);
        assert_eq!(texts.iter().filter(|t| *t == "second line").count(), 1);
        assert_eq!(texts.iter().filter(|t| *t == "third line").count(), 1);
        drop(engine);

        // 5) After the commit but before the push (push rejected by remote hook).
        h.cluster.behavior(11, Behavior::Manual);
        h.gh.add_issue(11, 110);
        let engine = h.engine(2, 600);
        drive(&engine, |_| h.cluster.attempted_runs().len() == 2).await;
        let run11 = engine.store().runs_for_ticket(11).unwrap().pop().unwrap().id;
        h.cluster.complete_pr(run11, 11);
        let hook = h.bare.join("hooks/pre-receive");
        std::fs::write(&hook, "#!/bin/sh\ntouch \"$GIT_DIR/push-rejected\"\necho 'temporary push failure' >&2\nexit 1\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        drive(&engine, |e| ticket_status(e, 11) == "running" && h.gh.prs().len() == 1).await;
        drive(&engine, |_| h.bare.join("push-rejected").exists()).await;
        let branch11 = format!("teeny-tiny/11-{run11}");
        let git_dir11 = h.data_dir.join("git").join(run11.to_string());
        let commit = git_cmd(&["--git-dir", git_dir11.to_str().unwrap(), "rev-parse", &format!("refs/heads/{branch11}")], &h.root);
        assert!(!commit.is_empty());
        std::fs::remove_file(&hook).unwrap();
        drop(engine);
        let engine = h.engine(2, 600);
        drive(&engine, |e| ticket_status(e, 11) == "pr_open").await;
        assert_eq!(
            git_cmd(&["--git-dir", h.bare.to_str().unwrap(), "rev-parse", &format!("refs/heads/{branch11}")], &h.root),
            commit,
            "restart must reuse the same commit"
        );
        assert_eq!(h.gh.prs().len(), 2);
        drop(engine);

        // 6) After the push but before the PR exists.
        h.cluster.behavior(12, Behavior::Manual);
        h.gh.add_issue(12, 120);
        let engine = h.engine(2, 600);
        drive(&engine, |_| h.cluster.attempted_runs().len() == 3).await;
        let run12 = engine.store().runs_for_ticket(12).unwrap().pop().unwrap().id;
        h.cluster.complete_pr(run12, 12);
        h.gh.fail_pr_before.store(true, Ordering::SeqCst);
        let before = h.gh.create_calls.load(Ordering::SeqCst);
        drive(&engine, |_| h.gh.create_calls.load(Ordering::SeqCst) > before).await;
        let branch12 = format!("teeny-tiny/12-{run12}");
        assert!(git_cmd(&["--git-dir", h.bare.to_str().unwrap(), "rev-parse", "--verify", &format!("refs/heads/{branch12}")], &h.root).len() >= 40);
        assert_eq!(h.gh.prs().len(), 2);
        drop(engine);
        h.gh.fail_pr_before.store(false, Ordering::SeqCst);
        let engine = h.engine(2, 600);
        drive(&engine, |e| ticket_status(e, 12) == "pr_open").await;
        assert_eq!(h.gh.prs().len(), 3);
        drop(engine);

        // 7) After the PR was opened on GitHub but before the engine saved it.
        h.cluster.behavior(13, Behavior::Manual);
        h.gh.add_issue(13, 130);
        let engine = h.engine(2, 600);
        drive(&engine, |_| h.cluster.attempted_runs().len() == 4).await;
        let run13 = engine.store().runs_for_ticket(13).unwrap().pop().unwrap().id;
        h.cluster.complete_pr(run13, 13);
        h.gh.fail_pr_after.store(true, Ordering::SeqCst);
        drive(&engine, |_| !h.gh.fail_pr_after.load(Ordering::SeqCst)).await;
        assert_eq!(h.gh.prs().len(), 4);
        drop(engine);
        let engine = h.engine(2, 600);
        drive(&engine, |e| ticket_status(e, 13) == "pr_open").await;
        assert_eq!(h.gh.prs().len(), 4, "PR must not be doubled");
        drop(engine);

        // 8) After the comment (question) was posted but before the run state saved.
        h.cluster.behavior(14, Behavior::Manual);
        h.gh.add_issue(14, 140);
        let engine = h.engine(2, 600);
        drive(&engine, |_| h.cluster.attempted_runs().len() == 5).await;
        let run14 = engine.store().runs_for_ticket(14).unwrap().pop().unwrap().id;
        h.cluster.write_result(
            run14,
            14,
            json!({"outcome": "question", "question": "Which one?", "recommendation": "This one."}),
        );
        h.cluster.set_status(run14, "succeeded");
        h.gh.fail_comment_after.store(true, Ordering::SeqCst);
        drive(&engine, |_| !h.gh.fail_comment_after.load(Ordering::SeqCst)).await;
        assert_eq!(h.gh.comments_for(14).len(), 1);
        assert_eq!(ticket_status(&engine, 14), "running");
        drop(engine);
        let engine = h.engine(2, 600);
        drive(&engine, |e| ticket_status(e, 14) == "question").await;
        assert_eq!(h.gh.comments_for(14).len(), 1, "comment must not be doubled");
        drop(engine);

        // 9) Failure comment lost if killed after saving failed state is recovered.
        h.cluster.behavior(15, Behavior::Manual);
        h.gh.add_issue(15, 150);
        let engine = h.engine(2, 600);
        drive(&engine, |_| h.cluster.attempted_runs().len() == 6).await;
        let run15 = engine.store().runs_for_ticket(15).unwrap().pop().unwrap().id;
        h.cluster.fail(run15, "OOMKilled");
        h.gh.fail_comment_before.store(true, Ordering::SeqCst);
        let before = h.gh.post_comment_calls.load(Ordering::SeqCst);
        drive(&engine, |_| h.gh.post_comment_calls.load(Ordering::SeqCst) > before).await;
        assert_eq!(ticket_status(&engine, 15), "failed");
        assert_eq_comments(&h.gh.comments_for(15), 0);
        drop(engine);
        h.gh.fail_comment_before.store(false, Ordering::SeqCst);
        let engine = h.engine(2, 600);
        drive(&engine, |_| h.gh.comments_for(15).iter().any(|c| c.is_bot)).await;
        assert_eq!(h.gh.comments_for(15).iter().filter(|c| c.is_bot).count(), 1);
        drop(engine);
    }

    fn assert_eq_comments(c: &[GhComment], n: usize) {
        assert_eq!(c.iter().filter(|x| x.is_bot).count(), n);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn partial_checkout_is_redone_and_old_folders_are_cleaned() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let h = Harness::new("checkout-cleanup").await;
        h.seed_settings(1);
        h.cluster.behavior(20, Behavior::Manual);
        h.gh.add_issue(20, 200);
        // Seed a running run whose checkout was killed halfway (no marker, junk tree).
        let run;
        {
            let store = tf_core::Store::open(&h.data_dir.join("factory.db")).unwrap();
            store.upsert_issue(
                &CoreIssue {
                    number: 20,
                    title: "Ticket 20".into(),
                    body: "Please change the first line.".into(),
                    url: "https://example.test/issues/20".into(),
                    author: "reporter".into(),
                    created_at: 1,
                    label_event: Some(LabelEvent { id: 200, actor: "alice".into() }),
                },
                1,
            )
            .unwrap();
            run = store.create_run(20, "label:200", "queued", 1, "m", "m").unwrap().unwrap();
            let mut row = store.run(run).unwrap().unwrap();
            row.state = "running".into();
            row.started_at = Some(tf_core::engine::now_unix());
            row.job_started_at = tf_core::engine::now_unix();
            row.updated_at = tf_core::engine::now_unix();
            row.branch = format!("teeny-tiny/20-{run}");
            store.save_run(&row).unwrap();
            let run_dir = h.data_dir.join("runs").join(run.to_string());
            std::fs::create_dir_all(run_dir.join("repo")).unwrap();
            std::fs::write(run_dir.join("repo/junk.txt"), "partial").unwrap();
            std::fs::write(
                run_dir.join("task.json"),
                serde_json::to_vec(&json!({
                    "run": run, "number": 20, "title": "Ticket 20", "body": "Please change the first line.",
                    "comments": [], "planner_model": "m", "implementer_model": "m",
                    "gate_url": "http://127.0.0.1:1/v1", "proxy_url": "http://127.0.0.1:1", "scripted": true
                }))
                .unwrap(),
            )
            .unwrap();
        }
        let engine = h.engine(1, 60);
        drive(&engine, |_| h.cluster.runs_with_jobs().contains(&run)).await;
        let repo = h.data_dir.join("runs").join(run.to_string()).join("repo");
        assert!(repo.join("README.md").is_file(), "checkout must be redone");
        assert!(!repo.join("junk.txt").exists(), "partial tree must be replaced");
        assert_eq!(h.cluster.attempts(run), 1);

        // Complete run, then verify delayed cleanup of both run and git dirs.
        h.cluster.complete_pr(run, 20);
        drive(&engine, |e| ticket_status(e, 20) == "pr_open").await;
        let run_dir = h.data_dir.join("runs").join(run.to_string());
        let git_dir = h.data_dir.join("git").join(run.to_string());
        assert!(run_dir.exists(), "run folder should remain for a while");
        assert!(git_dir.exists(), "git dir should remain for a while");
        drop(engine);
        let engine = h.engine(1, 60);
        {
            let store = engine.store();
            let mut row = store.run(run).unwrap().unwrap();
            row.ended_at = tf_core::engine::now_unix() - 61;
            store.save_run(&row).unwrap();
        }
        engine.tick().await.unwrap();
        assert!(!run_dir.exists(), "old run folder must be removed");
        assert!(!git_dir.exists(), "old git dir must be removed");
        assert!(engine.ticket(20).is_some());
    }

