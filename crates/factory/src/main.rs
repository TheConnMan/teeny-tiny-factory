use std::collections::HashMap;
use std::io::Read as _;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::sync::{broadcast, Notify};
use tokio::time::sleep;

use tf_core::{
    AgentResult, Cluster, Engine, Forge, Gate, Issue as CoreIssue, JobStatus, LabelEvent,
    Person, PortResult, PrState as CorePrState, PublishOutcome as CorePublish, PullRequest,
    Settings, SettingsInput, Task, Workspace,
};
use tf_gate::Ledger;
use tf_web::{Backend, Event, Login, PasswordLogin, UserError, Web};

#[cfg(target_os = "linux")]
const O_NOFOLLOW: i32 = 0o400000;
#[cfg(not(target_os = "linux"))]
const O_NOFOLLOW: i32 = 0;
const MAX_RESULT_BYTES: u64 = 1_048_576;

fn env(keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|k| std::env::var(k).ok())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn env_or(keys: &[&str], default: &str) -> String {
    env(keys).unwrap_or_else(|| default.to_string())
}

fn env_bool(keys: &[&str]) -> bool {
    env(keys).is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1")
}

fn parse<T: std::str::FromStr>(keys: &[&str], default: T) -> T {
    env(keys)
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn read_secret(dir: &Path, name: &str) -> Option<String> {
    // Secret volumes present files as symlinks into a sibling data dir, so
    // follow links but require the target to stay under the secrets dir.
    let root = std::fs::canonicalize(dir).ok()?;
    let resolved = std::fs::canonicalize(dir.join(name)).ok()?;
    if !resolved.starts_with(&root) {
        return None;
    }
    let mut f = std::fs::File::open(&resolved).ok()?;
    let mut s = String::new();
    f.by_ref().take(1 << 20).read_to_string(&mut s).ok()?;
    Some(s.trim().to_string())
}

#[derive(Clone)]
struct Config {
    data_dir: PathBuf,
    secrets_dir: PathBuf,
    scripted: bool,
    repo: String,
    label: String,
    planner_model: String,
    implementer_model: String,
    spend_limit_usd: f64,
    max_concurrent: usize,
    allowed: Vec<String>,
    channel: String,
    gate_ip: String,
    namespace: String,
    agent_image: String,
    poll_secs: u64,
    web_port: u16,
    gate_port: u16,
    proxy_port: u16,
}

impl Config {
    fn from_env() -> Self {
        let repo = env_or(&["TF_REPO"], "TheConnMan/tiny-factory-practice");
        let owner = repo.split('/').next().unwrap_or("").to_string();
        let mut allowed: Vec<String> = env(&["TF_ALLOWED_LOGINS"])
            .map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
            .unwrap_or_default();
        if allowed.is_empty() && !owner.is_empty() {
            allowed.push(owner);
        }
        let namespace = env(&["POD_NAMESPACE", "NAMESPACE"]).unwrap_or_else(|| {
            std::fs::read_to_string("/var/run/secrets/kubernetes.io/serviceaccount/namespace")
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "default".to_string())
        });
        Config {
            data_dir: PathBuf::from(env_or(&["TF_DATA_DIR", "DATA_DIR"], "/data")),
            secrets_dir: PathBuf::from(env_or(&["TF_SECRETS_DIR"], "/secrets")),
            scripted: env_bool(&["SCRIPTED", "TF_SCRIPTED"]),
            repo,
            label: env_or(&["TF_LABEL"], "teeny-tiny"),
            planner_model: env_or(
                &["TF_PLANNER_MODEL"],
                "cpa/fw-deepseek-v4.1-flash-ultrafast",
            ),
            implementer_model: env_or(
                &["TF_IMPLEMENTER_MODEL"],
                "cpa/fw-deepseek-v4.1-flash-ultrafast",
            ),
            spend_limit_usd: parse(&["TF_SPEND_LIMIT_USD"], 5.0),
            max_concurrent: parse(&["TF_MAX_CONCURRENT"], 2).max(1),
            allowed,
            channel: env_or(&["TF_CHANNEL"], ""),
            gate_ip: env_or(
                &["TF_GATE_IP", "GATE_IP", "FACTORY_SERVICE_HOST"],
                "127.0.0.1",
            ),
            namespace,
            agent_image: env_or(&["TF_AGENT_IMAGE", "AGENT_IMAGE"], "factory:latest"),
            poll_secs: parse(&["TF_POLL_SECS"], 15).max(1),
            web_port: parse(&["TF_WEB_PORT", "WEB_PORT"], 8080),
            gate_port: parse(&["TF_GATE_PORT", "GATE_PORT"], 8081),
            proxy_port: parse(&["TF_PROXY_PORT", "PROXY_PORT"], 8082),
        }
    }
    fn gate_url(&self) -> String {
        format!("http://{}:{}/v1", self.gate_ip, self.gate_port)
    }
    fn proxy_url(&self) -> String {
        format!("http://{}:{}", self.gate_ip, self.proxy_port)
    }
    fn settings(&self) -> Settings {
        Settings {
            repo: self.repo.clone(),
            label: self.label.clone(),
            channel: self.channel.clone(),
            planner_model: self.planner_model.clone(),
            implementer_model: self.implementer_model.clone(),
            spend_limit_usd: self.spend_limit_usd,
            max_concurrent: self.max_concurrent,
            people: self
                .allowed
                .iter()
                .map(|g| Person { github: g.clone(), chat: String::new() })
                .collect(),
        }
    }
}

struct ForgeCfg {
    api: String,
    owner: String,
    name: String,
    app_id: u64,
    pem: String,
    bot_login: Option<String>,
}

struct ForgeAdapter {
    cfg: Option<ForgeCfg>,
    current: Mutex<Option<(String, Arc<tf_github::GitHub>)>>,
}

impl ForgeAdapter {
    fn new(cfg: Config) -> Self {
        let pem = read_secret(&cfg.secrets_dir, "app.pem")
            .or_else(|| env(&["TF_GITHUB_APP_PEM"]));
        let app_id = env(&["TF_GITHUB_APP_ID"])
            .and_then(|v| v.parse().ok())
            .or_else(|| {
                read_secret(&cfg.secrets_dir, "app.json").and_then(|s| {
                    serde_json::from_str::<Value>(&s)
                        .ok()
                        .and_then(|v| v.get("id").and_then(Value::as_u64))
                })
            });
        let (owner, name) = match cfg.repo.split_once('/') {
            Some((o, n)) => (o.to_string(), n.to_string()),
            None => (String::new(), cfg.repo.clone()),
        };
        let bot_login = read_secret(&cfg.secrets_dir, "app.json").and_then(|s| {
            serde_json::from_str::<Value>(&s)
                .ok()
                .and_then(|v| v.get("slug").and_then(Value::as_str).map(String::from))
                .filter(|slug| !slug.is_empty())
                .map(|slug| format!("{slug}[bot]"))
        });
        let cfg = match (pem, app_id) {
            (Some(pem), Some(app_id)) if !owner.is_empty() && !name.is_empty() => Some(ForgeCfg {
                api: env_or(&["TF_GITHUB_API"], "https://api.github.com"),
                owner,
                name,
                app_id,
                pem,
                bot_login,
            }),
            _ => None,
        };
        if cfg.is_none() {
            eprintln!("factory: GitHub secrets missing or unreadable; forge disabled");
        }
        Self { cfg, current: Mutex::new(None) }
    }

    fn gh(&self, label: &str) -> PortResult<Arc<tf_github::GitHub>> {
        let cfg = self.cfg.as_ref().ok_or("GitHub is not configured.")?;
        let mut cur = self.current.lock().unwrap();
        if let Some((l, gh)) = cur.as_ref() {
            if l == label {
                return Ok(gh.clone());
            }
        }
        let gh = tf_github::GitHub::new(&cfg.api, &cfg.owner, &cfg.name, label, cfg.app_id, &cfg.pem)
            .map_err(|e| e.to_string())?;
        let arc = Arc::new(gh);
        *cur = Some((label.to_string(), arc.clone()));
        Ok(arc)
    }

    fn configured_label(&self) -> String {
        self.current
            .lock()
            .unwrap()
            .as_ref()
            .map(|(l, _)| l.clone())
            .unwrap_or_default()
    }
}

fn map_pr_state(s: tf_github::PrState) -> CorePrState {
    match s {
        tf_github::PrState::Open => CorePrState::Open,
        tf_github::PrState::Merged => CorePrState::Merged,
        tf_github::PrState::Closed => CorePrState::Closed,
    }
}

fn dir_nonempty(dir: &Path) -> bool {
    std::fs::read_dir(dir).map(|mut d| d.next().is_some()).unwrap_or(false)
}

fn git_head_sha(git_dir: &Path) -> Option<String> {
    let out = std::process::Command::new("git")
        .args(["--git-dir", &git_dir.to_string_lossy(), "rev-parse", "HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

#[async_trait]
impl Forge for ForgeAdapter {
    async fn list_labelled_issues(&self, label: &str) -> PortResult<Vec<CoreIssue>> {
        let gh = self.gh(label)?;
        let issues = gh.labelled_issues().await.map_err(|e| e.to_string())?;
        Ok(issues
            .into_iter()
            .map(|i| CoreIssue {
                number: i.number,
                title: i.title,
                body: i.body,
                url: i.url,
                author: i.author,
                created_at: i.created_at,
                label_event: Some(LabelEvent { id: i.labeled.id, actor: i.labeled.actor }),
            })
            .collect())
    }

    async fn comments(&self, number: u64) -> PortResult<Vec<tf_core::Comment>> {
        let gh = self.gh(&self.configured_label())?;
        let cs = gh.comments(number).await.map_err(|e| e.to_string())?;
        Ok(cs
            .into_iter()
            .map(|c| tf_core::Comment {
                id: c.id,
                author: c.author,
                is_bot: c.is_bot,
                body: c.body,
                created_at: c.created_at,
                url: c.url,
            })
            .collect())
    }

    async fn find_comment(&self, number: u64, marker: &str) -> PortResult<Option<tf_core::Comment>> {
        let all = self.comments(number).await?;
        let bot_login = self.cfg.as_ref().and_then(|c| c.bot_login.clone());
        Ok(all.into_iter().find(|c| {
            if !c.body.contains(marker) {
                return false;
            }
            match &bot_login {
                Some(login) => c.author.eq_ignore_ascii_case(login),
                None => c.is_bot,
            }
        }))
    }

    async fn post_comment(&self, number: u64, body: &str) -> PortResult<tf_core::Comment> {
        let gh = self.gh(&self.configured_label())?;
        let marker = extract_marker(body).unwrap_or_else(|| body.to_string());
        let c = gh
            .post_comment_once(number, &marker, body)
            .await
            .map_err(|e| e.to_string())?;
        Ok(tf_core::Comment {
            id: c.id,
            author: c.author,
            is_bot: c.is_bot,
            body: c.body,
            created_at: c.created_at,
            url: c.url,
        })
    }

    async fn checkout(&self, repo_dir: &Path, git_dir: &Path) -> PortResult<String> {
        if dir_nonempty(repo_dir) {
            if let Some(sha) = git_head_sha(git_dir) {
                return Ok(sha);
            }
        }
        let gh = self.gh(&self.configured_label())?;
        gh.checkout(repo_dir, git_dir).await.map_err(|e| e.to_string())
    }

    async fn publish(
        &self,
        repo_dir: &Path,
        git_dir: &Path,
        branch: &str,
        _base: &str,
        message: &str,
    ) -> PortResult<CorePublish> {
        let gh = self.gh(&self.configured_label())?;
        let out = gh
            .publish(repo_dir, git_dir, branch, message)
            .await
            .map_err(|e| e.to_string())?;
        Ok(match out {
            tf_github::PublishOutcome::Pushed { .. } => CorePublish::Pushed,
            tf_github::PublishOutcome::NoChanges => CorePublish::NoChanges,
        })
    }

    async fn find_pr(&self, branch: &str) -> PortResult<Option<PullRequest>> {
        let gh = self.gh(&self.configured_label())?;
        let pr = gh.find_pr(branch).await.map_err(|e| e.to_string())?;
        Ok(pr.map(|p| PullRequest {
            number: p.number,
            url: p.url,
            state: map_pr_state(p.state),
        }))
    }

    async fn open_pr(&self, branch: &str, title: &str, body: &str) -> PortResult<PullRequest> {
        let gh = self.gh(&self.configured_label())?;
        let p = gh.open_pr_once(branch, title, body).await.map_err(|e| e.to_string())?;
        Ok(PullRequest { number: p.number, url: p.url, state: map_pr_state(p.state) })
    }

    async fn pr_state(&self, number: u64) -> PortResult<CorePrState> {
        let gh = self.gh(&self.configured_label())?;
        gh.pr_state(number).await.map(map_pr_state).map_err(|e| e.to_string())
    }

    async fn run_ci(&self, branch: &str) -> PortResult<()> {
        let gh = self.gh(&self.configured_label())?;
        gh.run_ci(branch).await.map_err(|e| e.to_string())
    }
}

fn extract_marker(body: &str) -> Option<String> {
    let start = body.find("<!-- tf:")?;
    let rest = &body[start..];
    let end = rest.find("-->")?;
    Some(rest[..end + 3].to_string())
}

struct ClusterAdapter {
    kube: Option<tf_kube::Kube>,
    scripted: bool,
    forge: Arc<ForgeAdapter>,
    data_dir: PathBuf,
}

#[async_trait]
impl Cluster for ClusterAdapter {
    async fn start_job(&self, run: u64, token: &str) -> PortResult<()> {
        let kube = self.kube.as_ref().ok_or("Kubernetes is not available.")?;
        let repo_dir = self.data_dir.join("runs").join(run.to_string()).join("repo");
        if !dir_nonempty(&repo_dir) {
            let git_dir = self.data_dir.join("git").join(run.to_string());
            self.forge.checkout(&repo_dir, &git_dir).await?;
        }
        kube.start_job(&run.to_string(), token, self.scripted)
            .await
            .map_err(|e| e.to_string())
    }

    async fn job_status(&self, run: u64) -> PortResult<JobStatus> {
        let kube = self.kube.as_ref().ok_or("Kubernetes is not available.")?;
        let st = kube.status(&run.to_string()).await.map_err(|e| e.to_string())?;
        Ok(match st {
            tf_kube::Status::Missing => JobStatus::Missing,
            tf_kube::Status::Pending => JobStatus::Pending,
            tf_kube::Status::Running => JobStatus::Running,
            tf_kube::Status::Succeeded => JobStatus::Succeeded,
            tf_kube::Status::Failed(r) => JobStatus::Failed(r),
        })
    }

    async fn logs(&self, run: u64, since: u64) -> PortResult<Vec<String>> {
        let kube = self.kube.as_ref().ok_or("Kubernetes is not available.")?;
        let lines = kube
            .logs(&run.to_string(), None, Some(since as usize))
            .await
            .map_err(|e| e.to_string())?;
        Ok(lines.into_iter().map(|l| l.line).collect())
    }

    async fn delete_job(&self, run: u64) -> PortResult<()> {
        match self.kube.as_ref() {
            Some(k) => k.delete(&run.to_string()).await.map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }
}

struct GateAdapter {
    ledger: Arc<dyn Ledger>,
    tokens: Mutex<HashMap<u64, String>>,
}

#[async_trait]
impl Gate for GateAdapter {
    async fn issue(&self, run: u64, cap_usd: f64) -> PortResult<String> {
        let mut tokens = self.tokens.lock().unwrap();
        if let Some(t) = tokens.get(&run) {
            return Ok(t.clone());
        }
        let token = self.ledger.issue(run as i64, cap_usd);
        tokens.insert(run, token.clone());
        Ok(token)
    }

    async fn spent(&self, run: u64) -> PortResult<f64> {
        Ok(self.ledger.spent(run as i64))
    }

    async fn revoke(&self, run: u64) -> PortResult<()> {
        self.tokens.lock().unwrap().remove(&run);
        self.ledger.revoke(run as i64);
        Ok(())
    }
}

struct WorkspaceAdapter {
    data_dir: PathBuf,
}

impl WorkspaceAdapter {
    fn run_dir(&self, run: u64) -> PathBuf {
        self.data_dir.join("runs").join(run.to_string())
    }
}

#[async_trait]
impl Workspace for WorkspaceAdapter {
    async fn write_task(&self, run: u64, task: &Task) -> PortResult<()> {
        let dir = self.run_dir(run);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let data = serde_json::to_vec_pretty(task).map_err(|e| e.to_string())?;
        let tmp = dir.join("task.json.tmp");
        std::fs::write(&tmp, data).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, dir.join("task.json")).map_err(|e| e.to_string())
    }

    async fn read_result(&self, run: u64) -> PortResult<Option<AgentResult>> {
        let path = self.run_dir(run).join("result.json");
        let mut f = match std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(O_NOFOLLOW)
            .open(&path)
        {
            Ok(f) => f,
            Err(_) => return Ok(None),
        };
        let mut s = String::new();
        if f.by_ref().take(MAX_RESULT_BYTES).read_to_string(&mut s).is_err() {
            return Ok(None);
        }
        Ok(serde_json::from_str::<AgentResult>(&s).ok())
    }

    async fn remove(&self, run: u64) -> PortResult<()> {
        let dir = self.run_dir(run);
        let _ = std::fs::remove_file(dir.join("task.json"));
        let _ = std::fs::remove_file(dir.join("result.json"));
        let _ = std::fs::remove_file(dir.join("opencode.json"));
        let _ = std::fs::remove_file(dir.join("plan.json"));
        let _ = std::fs::remove_file(dir.join("implement.json"));
        Ok(())
    }
}

struct BackendAdapter {
    engine: Arc<Engine>,
    tx: broadcast::Sender<Event>,
}

impl BackendAdapter {
    fn new(engine: Arc<Engine>) -> Arc<Self> {
        let (tx, _) = broadcast::channel(256);
        let adapter = Arc::new(Self { engine: engine.clone(), tx: tx.clone() });
        let mut tickets_rx = engine.subscribe_tickets();
        let mut output_rx = engine.subscribe_output();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    r = tickets_rx.recv() => {
                        match r {
                            Ok(list) => {
                                let vals: Vec<Value> = list.iter().map(|t| serde_json::to_value(t).unwrap_or(Value::Null)).collect();
                                let _ = tx.send(Event::TicketsChanged(vals));
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(_) => break,
                        }
                    }
                    r = output_rx.recv() => {
                        match r {
                            Ok(ev) => {
                                let line = serde_json::to_value(&ev.line).unwrap_or(Value::Null);
                                let _ = tx.send(Event::Output { ticket: ev.ticket as i64, line });
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(_) => break,
                        }
                    }
                }
            }
        });
        adapter
    }
}

fn engine_err(e: tf_core::EngineError) -> UserError {
    let mut err = UserError::new(e.error);
    err.fields = e.fields.into_iter().collect();
    err
}

#[async_trait]
impl Backend for BackendAdapter {
    async fn state(&self) -> Value {
        let settings = self.engine.settings();
        json!({
            "tickets": self.engine.tickets(),
            "paused": self.engine.paused(),
            "repo": settings.repo,
            "now": tf_core::engine::now_unix(),
        })
    }

    async fn settings(&self) -> Value {
        serde_json::to_value(self.engine.settings()).unwrap_or_else(|_| json!({}))
    }

    async fn save_settings(&self, fields: HashMap<String, String>) -> Result<(), UserError> {
        let cur = self.engine.settings();
        let get = |k: &str, fallback: String| fields.get(k).cloned().unwrap_or(fallback);
        let people = match fields.get("people") {
            Some(raw) => raw
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| {
                    let mut parts = l.splitn(2, ',');
                    Person {
                        github: parts.next().unwrap_or("").trim().to_string(),
                        chat: parts.next().unwrap_or("").trim().to_string(),
                    }
                })
                .collect(),
            None => cur.people.clone(),
        };
        let input = SettingsInput {
            repo: get("repo", cur.repo.clone()),
            label: get("label", cur.label.clone()),
            channel: get("channel", cur.channel.clone()),
            planner_model: get("planner_model", cur.planner_model.clone()),
            implementer_model: get("implementer_model", cur.implementer_model.clone()),
            spend_limit_usd: fields
                .get("spend_limit_usd")
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(cur.spend_limit_usd),
            max_concurrent: fields
                .get("max_concurrent")
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(cur.max_concurrent),
            people,
        };
        self.engine.update_settings(input).await.map_err(engine_err)
    }

    async fn command(&self, command: &str, ticket: Option<i64>) -> Result<(), UserError> {
        let t = ticket.unwrap_or(0) as u64;
        let r = match command {
            "stop" => self.engine.stop(t).await,
            "retry" => self.engine.retry(t).await,
            "dismiss" => self.engine.dismiss(t).await,
            "run_ci" => self.engine.run_ci(t).await,
            "pause" => self.engine.pause().await,
            "resume" => self.engine.resume().await,
            other => {
                return Err(UserError::new(format!("Unknown command {other}.")));
            }
        };
        r.map_err(engine_err)
    }

    async fn output(&self, ticket: i64, after: i64) -> Vec<Value> {
        self.engine
            .output(ticket.max(0) as u64, after.max(0) as u64)
            .iter()
            .map(|l| serde_json::to_value(l).unwrap_or(Value::Null))
            .collect()
    }

    fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }
}

fn login_from_config(cfg: &Config) -> Arc<dyn Login> {
    if let Some(raw) = read_secret(&cfg.secrets_dir, "admin-login") {
        if let Some((user, pass)) = raw.lines().next().and_then(|l| l.split_once(':')) {
            let user = user.trim();
            let pass = pass.trim();
            if !user.is_empty() && !pass.is_empty() {
                return Arc::new(PasswordLogin::new([(user.to_string(), pass.to_string())]));
            }
        }
    }
    if let (Some(u), Some(p)) = (env(&["TF_ADMIN_USER"]), env(&["TF_ADMIN_PASSWORD"])) {
        return Arc::new(PasswordLogin::new([(u, p)]));
    }
    eprintln!("factory: no admin login secret found; page login is disabled");
    Arc::new(PasswordLogin::new(Vec::<(String, String)>::new()))
}

fn stripped_model(m: &str) -> String {
    m.rsplit('/').next().unwrap_or(m).to_string()
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut s) => {
                tokio::select! {
                    _ = s.recv() => {}
                    _ = tokio::signal::ctrl_c() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

#[tokio::main(flavor = "multi_thread")]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("agent") {
        let code = tf_agent::run().await;
        std::process::exit(code);
    }

    let cfg = Config::from_env();
    let _ = std::fs::create_dir_all(&cfg.data_dir);

    let store = match tf_core::Store::open(&cfg.data_dir.join("factory.db")) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("factory: could not open store: {e}");
            std::process::exit(1);
        }
    };
    if store.get_settings().repo.trim().is_empty() {
        let _ = store.save_settings(&cfg.settings());
    }

    let forge = Arc::new(ForgeAdapter::new(cfg.clone()));
    let ledger: Arc<dyn Ledger> = match tf_gate::SqliteLedger::open(
        &cfg.data_dir.join("gate.db").to_string_lossy(),
    ) {
        Ok(l) => Arc::new(l),
        Err(e) => {
            eprintln!("factory: gate ledger fell back to memory: {e}");
            Arc::new(tf_gate::MemoryLedger::new())
        }
    };
    let gate = Arc::new(GateAdapter { ledger: ledger.clone(), tokens: Mutex::new(HashMap::new()) });

    let kube = tf_kube::Kube::in_cluster(tf_kube::Config {
        namespace: cfg.namespace.clone(),
        agent_image: cfg.agent_image.clone(),
        pvc_name: env_or(&["TF_PVC_NAME"], "factory-data"),
        limits: tf_kube::Limits { cpu: env_or(&["TF_AGENT_CPU"], "2"), memory: env_or(&["TF_AGENT_MEMORY"], "2Gi") },
    })
    .ok()
    .or_else(|| {
        env(&["KUBECONFIG"]).and_then(|path| {
            // Local development against a kubeconfig file.
            let cfg_text = std::fs::read_to_string(&path).ok()?;
            let _ = cfg_text;
            None::<tf_kube::Kube>
        })
    });
    if kube.is_none() {
        eprintln!("factory: not running in a cluster; jobs disabled");
    }
    let cluster = Arc::new(ClusterAdapter {
        kube,
        scripted: cfg.scripted,
        forge: forge.clone(),
        data_dir: cfg.data_dir.clone(),
    });
    let workspace = Arc::new(WorkspaceAdapter { data_dir: cfg.data_dir.clone() });

    let engine = Arc::new(
        Engine::new(store, forge.clone(), cluster, gate, workspace)
            .with_data_dir(cfg.data_dir.clone())
            .with_agent_urls(cfg.gate_url(), cfg.proxy_url(), cfg.scripted),
    );

    let stop = Arc::new(Notify::new());
    let engine_tick = engine.clone();
    let poll = Duration::from_secs(cfg.poll_secs);
    let stop_tick = stop.clone();
    let tick_task = tokio::spawn(async move {
        loop {
            if let Err(e) = engine_tick.tick().await {
                eprintln!("factory: tick error: {e}");
            }
            tokio::select! {
                _ = stop_tick.notified() => break,
                _ = sleep(poll) => {}
            }
        }
    });

    // Web.
    let backend = BackendAdapter::new(engine.clone());
    let mut origins: Vec<String> = vec![
        "http://127.0.0.1:18590".into(),
        "http://localhost:18590".into(),
        "http://127.0.0.1:8080".into(),
        "http://localhost:8080".into(),
    ];
    if let Some(extra) = env(&["TF_ORIGINS"]) {
        origins.extend(
            extra
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && !s.contains('_')),
        );
    }
    let web = Web::new(backend, login_from_config(&cfg))
        .origins(origins)
        .session_file(cfg.data_dir.join("sessions.json"));
    let stop_web = stop.clone();
    let web_task = tokio::spawn(async move {
        let listener = match tokio::net::TcpListener::bind(("0.0.0.0", cfg.web_port)).await {
            Ok(l) => l,
            Err(e) => {
                eprintln!("factory: web bind failed: {e}");
                return;
            }
        };
        let shutdown = async move {
            stop_web.notified().await;
        };
        if let Err(e) = axum::serve(listener, web.into_router())
            .with_graceful_shutdown(shutdown)
            .await
        {
            eprintln!("factory: web server stopped: {e}");
        }
    });

    // Model gate.
    let model_key = read_secret(&cfg.secrets_dir, "model-key")
        .or_else(|| env(&["TF_MODEL_KEY", "MODEL_KEY"]))
        .unwrap_or_default();
    let mut allowed_models: Vec<String> = Vec::new();
    for m in [&cfg.planner_model, &cfg.implementer_model] {
        for v in [m.clone(), stripped_model(m)] {
            if !v.is_empty() && !allowed_models.contains(&v) {
                allowed_models.push(v);
            }
        }
    }
    if let Some(extra) = env(&["TF_MODELS"]) {
        for v in extra.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            if !allowed_models.contains(&v) {
                allowed_models.push(v);
            }
        }
    }
    // Prices default to a deliberately high estimate (about 7x the model's
    // published flash rates) so the spending cap binds early; override by env.
    let upstream = env_or(&["TF_MODEL_UPSTREAM", "MODEL_UPSTREAM"], "");
    let prices = tf_gate::Prices {
        input_per_m: parse(&["TF_PRICE_INPUT_PER_M"], 1.0),
        cached_input_per_m: parse(&["TF_PRICE_CACHED_INPUT_PER_M"], 0.1),
        output_per_m: parse(&["TF_PRICE_OUTPUT_PER_M"], 2.0),
    };
    let max_tokens: u32 = parse(&["TF_MODEL_MAX_TOKENS"], 16384);
    let gate_ready = !upstream.is_empty()
        && !upstream.contains('_')
        && prices.input_per_m > 0.0
        && prices.cached_input_per_m > 0.0
        && prices.output_per_m > 0.0
        && max_tokens > 0
        && !model_key.is_empty();
    if !gate_ready {
        eprintln!("factory: model gate not configured (upstream, positive prices, max tokens, and key are required); refusing model calls");
    }
    let gate_state = Arc::new(tf_gate::GateState::new(
        ledger,
        tf_gate::ModelGateConfig {
            upstream_base: upstream,
            api_key: model_key,
            allowed_models,
            max_tokens,
            prices,
            retries: 2,
            backoff_ms: 500,
        },
    ));
    let gate_port = cfg.gate_port;
    let gate_task = tokio::spawn(async move {
        match tokio::net::TcpListener::bind(("0.0.0.0", gate_port)).await {
            Ok(listener) => {
                if gate_ready {
                    if let Err(e) = tf_gate::serve_model_gate(listener, gate_state).await {
                        eprintln!("factory: model gate stopped: {e}");
                    }
                } else {
                    let refusal = axum::Router::new().fallback(|| async {
                        (
                            axum::http::StatusCode::SERVICE_UNAVAILABLE,
                            "Model gate is not configured.",
                        )
                    });
                    if let Err(e) = axum::serve(listener, refusal).await {
                        eprintln!("factory: model gate refusal server stopped: {e}");
                    }
                }
            }
            Err(e) => eprintln!("factory: model gate bind failed: {e}"),
        }
    });

    // Registry proxy.
    let proxy_port = cfg.proxy_port;
    let proxy_task = tokio::spawn(async move {
        match tokio::net::TcpListener::bind(("0.0.0.0", proxy_port)).await {
            Ok(listener) => {
                if let Err(e) = tf_gate::serve_proxy(listener, tf_gate::ProxyConfig::default()).await {
                    eprintln!("factory: proxy stopped: {e}");
                }
            }
            Err(e) => eprintln!("factory: proxy bind failed: {e}"),
        }
    });

    eprintln!(
        "factory: repo={} label={} scripted={} gate={} namespace={}",
        cfg.repo, cfg.label, cfg.scripted, cfg.gate_url(), cfg.namespace
    );

    shutdown_signal().await;
    eprintln!("factory: shutting down");
    stop.notify_waiters();
    let _ = tokio::time::timeout(Duration::from_secs(10), web_task).await;
    tick_task.abort();
    gate_task.abort();
    proxy_task.abort();
}

