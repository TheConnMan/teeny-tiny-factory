use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{json, Value as V};
use tokio::process::Command;
use tokio::sync::{broadcast, mpsc, Mutex, Semaphore};
use ttf_outside::{Feed, Outside};

const USAGE: &str = "usage: ttf <work|web|hash-password>";
const PLANNER_PROMPT: &str = "You are the planner for this ticket.\nRead /work/in/ticket.md and the repository at /work/repo.\nDo not change repository files. Write a short plan to /work/out/plan.md covering whether the ticket is true, the cause, the files to change, how to prove the change, and the risks.\nIf the ticket needs a human decision, write /work/out/result.json with ending question. If no pull request is needed, write ending no_pr with evidence.\nIf the ticket contradicts written documentation or repository rules, do not change repository files: end with question or no_pr quoting the exact line from the documentation.\n";
const IMPLEMENTER_PROMPT: &str = "You are the implementer for this ticket.\nRead /work/in/ticket.md and the plan in /work/out/plan.md, then make the change in /work/repo and run the check named in /work/in/tiny-factory.yaml.\nWrite /work/out/result.json as valid JSON with keys: ending (\"pr\", \"question\", or \"no_pr\"), title (non-empty string for pr), summary (non-empty plain string for pr), question (non-empty for question), recommendation (non-empty for question), evidence (non-empty for no_pr), tested (string array), untested (string array), decisions (string array), cost_usd (null).\nNote any decision you made alone in decisions.\n";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    tracing_subscriber::fmt()
        .with_env_filter(
            match tracing_subscriber::EnvFilter::try_from_default_env() {
                Ok(filter) => filter,
                Err(_) => tracing_subscriber::EnvFilter::new("info"),
            },
        )
        .try_init()
        .map_err(|error| format!("could not start logging: {error}"))?;

    let mut args = std::env::args().skip(1);
    let command = args.next().ok_or_else(|| USAGE.to_string())?;
    match command.as_str() {
        "work" => build_runtime()?.block_on(run_work()),
        "web" => build_runtime()?.block_on(run_web()),
        "hash-password" => hash_password(),
        other => Err(format!("unknown command \"{other}\"\n{USAGE}")),
    }
}

fn build_runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("could not start runtime: {error}"))
}

fn env_or(name: &str, fallback: &str) -> String {
    match std::env::var(name) {
        Ok(value) => value,
        Err(_) => fallback.to_string(),
    }
}

fn s(v: &V, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

fn field<'a>(v: &'a V, key: &str) -> &'a V {
    v.get(key).unwrap_or(&V::Null)
}

fn arr<'a>(v: &'a V, key: &str) -> Vec<&'a V> {
    v.get(key)
        .and_then(|x| x.as_array())
        .map(|a| a.iter().collect())
        .unwrap_or_default()
}

#[derive(Clone)]
struct Cfg {
    repo: String,
    label: String,
    bot: String,
    slack_bot: String,
    channel: String,
    people: Vec<(String, String)>,
    slack_enabled: bool,
    poll_ms: u64,
    token_cmd: String,
    git_url: String,
    planner_model: String,
    implementer_model: String,
    spend_limit_usd: f64,
}

impl Cfg {
    fn from_env() -> Cfg {
        let people = env_or("PEOPLE", "")
            .split(',')
            .filter_map(|part| {
                let part = part.trim();
                let (login, chat) = part.split_once(':')?;
                let login = login.trim().to_string();
                let chat = chat.trim().to_string();
                if login.is_empty() || chat.is_empty() {
                    // A people entry without a chat id still authorizes by login.
                    if chat.is_empty() && !login.is_empty() {
                        return Some((login, String::new()));
                    }
                    return None;
                }
                Some((login, chat))
            })
            .collect();
        Cfg {
            repo: env_or("REPO", ""),
            label: env_or("LABEL", ""),
            bot: env_or("GITHUB_BOT", ""),
            slack_bot: env_or("SLACK_BOT", ""),
            channel: env_or("SLACK_CHANNEL", ""),
            people,
            slack_enabled: std::env::var_os("SLACK_TOKEN_FILE").is_some(),
            poll_ms: env_or("POLL_MS", "250")
                .parse::<u64>()
                .unwrap_or(250)
                .max(20),
            token_cmd: env_or("GITHUB_TOKEN_CMD", ""),
            git_url: env_or("GITHUB_GIT_URL", ""),
            planner_model: env_or("PLANNER_MODEL", ""),
            implementer_model: env_or("IMPLEMENTER_MODEL", ""),
            spend_limit_usd: spend_from_env().ok().flatten().unwrap_or(1.0),
        }
    }

    fn allowed_login(&self, login: &str) -> bool {
        let wanted = login.trim().to_ascii_lowercase();
        !wanted.is_empty()
            && self
                .people
                .iter()
                .any(|(l, _)| l.trim().to_ascii_lowercase() == wanted)
    }

    fn login_for_chat(&self, chat: &str) -> Option<String> {
        self.people
            .iter()
            .find(|(_, c)| !c.is_empty() && c == chat)
            .map(|(l, _)| l.clone())
    }

    fn is_bot(&self, login: &str) -> bool {
        !self.bot.is_empty() && login.trim().eq_ignore_ascii_case(&self.bot)
    }
}

struct Worker {
    store: ttf_store::Store,
    outside: Outside,
    outside_config: V,
    cfg: Arc<std::sync::RwLock<Cfg>>,
    sem: Arc<Semaphore>,
    followed: Arc<Mutex<HashSet<(i64, i64)>>>,
    pr_inflight: Arc<Mutex<HashSet<String>>>,
    follow_handles: Arc<Mutex<HashMap<(i64, i64), tokio::task::AbortHandle>>>,
}

#[derive(Default)]
struct PollState {
    labelled: HashMap<i64, bool>,
    known: HashSet<i64>,
    thread_map: HashMap<String, i64>,
    recover_at: HashMap<(i64, i64), Instant>,
    pulls: HashMap<i64, V>,
}

fn spend_from_env() -> Result<Option<f64>, String> {
    match std::env::var("SPEND_LIMIT_USD") {
        Ok(raw) => {
            let value: f64 = raw
                .trim()
                .parse()
                .map_err(|_| "SPEND_LIMIT_USD is not a number".to_string())?;
            if !value.is_finite() || value <= 0.0 {
                return Err("SPEND_LIMIT_USD must be greater than zero".to_string());
            }
            Ok(Some(value))
        }
        Err(_) => Ok(None),
    }
}

async fn run_work() -> Result<(), String> {
    let database_url = env_or("DATABASE_URL", "");
    if database_url.trim().is_empty() {
        return Err("DATABASE_URL is not set".to_string());
    }
    let spend = spend_from_env()?;
    let cfg = Arc::new(Cfg::from_env());
    let defaults = json!({
        "repo": cfg.repo,
        "label": cfg.label,
        "channel": cfg.channel,
        "planner_model": cfg.planner_model,
        "implementer_model": cfg.implementer_model,
        "spend_limit_usd": spend.unwrap_or(1.0),
        "max_concurrent": env_or("MAX_CONCURRENT", "1").parse::<i64>().unwrap_or(1).max(1),
        "people": cfg.people.iter().map(|(login, chat)| json!({"github": login, "chat": chat})).collect::<Vec<V>>(),
    });
    let store = ttf_store::Store::connect(&database_url, defaults)
        .await
        .map_err(|error| error.to_string())?;

    let mut config = serde_json::Map::new();
    let mut put = |key: &str, value: V| {
        config.insert(key.to_string(), value);
    };
    put("REPO", V::String(cfg.repo.clone()));
    put(
        "GITHUB_API_URL",
        V::String(env_or("GITHUB_API_URL", "https://api.github.com")),
    );
    put("GITHUB_GIT_URL", V::String(cfg.git_url.clone()));
    put("GITHUB_TOKEN_CMD", V::String(cfg.token_cmd.clone()));
    put("GITHUB_BOT", V::String(cfg.bot.clone()));
    put(
        "SLACK_API_URL",
        V::String(env_or("SLACK_API_URL", "https://slack.com/api")),
    );
    if let Ok(value) = std::env::var("SLACK_TOKEN_FILE") {
        put("SLACK_TOKEN_FILE", V::String(value));
    }
    put("SLACK_CHANNEL", V::String(cfg.channel.clone()));
    put("SLACK_BOT", V::String(cfg.slack_bot.clone()));
    put("NAMESPACE", V::String(env_or("NAMESPACE", "default")));
    put("AGENT_IMAGE", V::String(env_or("AGENT_IMAGE", "")));
    put(
        "JOB_TIMEOUT_SECS",
        json!(env_or("JOB_TIMEOUT_SECS", "1800")
            .parse::<u64>()
            .unwrap_or(1800)),
    );
    put("MODEL_URL", V::String(env_or("MODEL_URL", "")));
    put(
        "MODEL_KEY_SECRET",
        V::String(env_or("MODEL_KEY_SECRET", "")),
    );
    put("PLANNER_MODEL", V::String(cfg.planner_model.clone()));
    put(
        "IMPLEMENTER_MODEL",
        V::String(cfg.implementer_model.clone()),
    );
    if let Some(value) = spend {
        put("SPEND_LIMIT_USD", json!(value));
    }
    if let Ok(value) = std::env::var("KUBE_CONTEXT") {
        if !value.trim().is_empty() {
            put("KUBE_CONTEXT", V::String(value));
        }
    }
    let outside_config = V::Object(config.clone());
    let outside = Outside::new(outside_config.clone()).map_err(|error| error.to_string())?;

    let worker = Arc::new(Worker {
        store: store.clone(),
        outside,
        outside_config,
        cfg: Arc::new(std::sync::RwLock::new((*cfg).clone())),
        sem: Arc::new(Semaphore::new(8)),
        followed: Arc::new(Mutex::new(HashSet::new())),
        pr_inflight: Arc::new(Mutex::new(HashSet::new())),
        follow_handles: Arc::new(Mutex::new(HashMap::new())),
    });
    let (wakes, _rx) = broadcast::channel::<()>(64);
    let listen_store = store.clone();
    let listen_wakes = wakes.clone();
    tokio::spawn(async move {
        let _ = listen_store.listen(listen_wakes).await;
    });

    tracing::info!("work loop starting");
    let mut st = PollState::default();
    let mut wake_rx = wakes.subscribe();
    loop {
        worker.pass(&mut st).await;
        match tokio::time::timeout(Duration::from_millis(cfg.poll_ms.max(20)), wake_rx.recv()).await
        {
            Ok(Ok(())) => {}
            Ok(Err(_)) => {
                wake_rx = wakes.subscribe();
            }
            Err(_) => {}
        }
    }
}

fn resolve_static_dir() -> std::path::PathBuf {
    if let Ok(value) = std::env::var("STATIC_DIR") {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return std::path::PathBuf::from(trimmed);
        }
    }
    let cwd_static = std::path::PathBuf::from("crates/web/static");
    if cwd_static.is_dir() {
        return cwd_static;
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            for candidate in [
                exe_dir.join("../../crates/web/static"),
                exe_dir.join("../crates/web/static"),
                exe_dir.join("crates/web/static"),
                exe_dir.join("web/static"),
                exe_dir.join("static"),
            ] {
                if candidate.is_dir() {
                    return candidate;
                }
            }
        }
    }
    let manifest_static =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../web/static");
    if manifest_static.is_dir() {
        return manifest_static;
    }
    manifest_static
}

async fn run_web() -> Result<(), String> {
    let database_url = env_or("DATABASE_URL", "");
    if database_url.trim().is_empty() {
        return Err("DATABASE_URL is not set".to_string());
    }
    let cfg_env = Cfg::from_env();
    let spend = spend_from_env().ok().flatten().unwrap_or(1.0);
    let defaults = json!({
        "repo": cfg_env.repo,
        "label": cfg_env.label,
        "channel": cfg_env.channel,
        "planner_model": cfg_env.planner_model,
        "implementer_model": cfg_env.implementer_model,
        "spend_limit_usd": spend,
        "max_concurrent": env_or("MAX_CONCURRENT", "1").parse::<i64>().unwrap_or(1).max(1),
        "people": cfg_env.people.iter().map(|(login, chat)| json!({"github": login, "chat": chat})).collect::<Vec<V>>(),
    });
    let store = ttf_store::Store::connect(&database_url, defaults)
        .await
        .map_err(|error| error.to_string())?;
    let (wakes, _rx) = broadcast::channel::<()>(64);
    let listen_store = store.clone();
    let listen_wakes = wakes.clone();
    tokio::spawn(async move {
        let _ = listen_store.listen(listen_wakes).await;
    });
    let listen: std::net::SocketAddr = env_or("LISTEN", "127.0.0.1:8080")
        .trim()
        .parse()
        .map_err(|_| "LISTEN is not a valid socket address".to_string())?;
    let github_client_id = {
        let value = env_or("GITHUB_CLIENT_ID", "");
        let value = value.trim().to_string();
        if value.is_empty() {
            None
        } else {
            Some(value)
        }
    };
    let github_client_secret_file = {
        let value = env_or("GITHUB_CLIENT_SECRET_FILE", "");
        let value = value.trim().to_string();
        if value.is_empty() {
            None
        } else {
            Some(std::path::PathBuf::from(value))
        }
    };
    let public_origin = {
        let value = env_or("PUBLIC_ORIGIN", "");
        let value = value.trim().to_string();
        if value.is_empty() {
            None
        } else {
            Some(value)
        }
    };
    let config = ttf_web::Config {
        listen,
        assets: resolve_static_dir(),
        passwords_file: std::path::PathBuf::from(env_or("PASSWORDS_FILE", "passwords.txt")),
        github_client_id,
        github_client_secret_file,
        public_origin,
    };
    let call_store = store.clone();
    let call: ttf_web::Call = Arc::new(move |op, args| {
        let store = call_store.clone();
        Box::pin(async move {
            store
                .call(op, args)
                .await
                .map_err(|error| ttf_web::Error(error.to_string()))
        })
    });
    ttf_web::serve(config, call, wakes)
        .await
        .map_err(|error| error.to_string())
}

fn hash_password() -> Result<(), String> {
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|error| format!("could not read password from stdin: {error}"))?;
    let password = input.trim_end_matches(['\r', '\n']);
    if password.is_empty() {
        return Err("password on stdin is empty".to_string());
    }
    let hash = ttf_web::hash_password(password).map_err(|error| error.to_string())?;
    println!("{hash}");
    Ok(())
}

fn issue_number_from_url(url: &str) -> Option<i64> {
    let trimmed = url.trim_end_matches('/');
    let tail = trimmed.rsplit('/').next()?;
    tail.parse::<i64>().ok()
}

fn event_issue_number(event: &V) -> Option<i64> {
    if let Some(n) = field(event, "issue").get("number").and_then(|v| v.as_i64()) {
        if n > 0 {
            return Some(n);
        }
    }
    for key in ["html_url", "url"] {
        let url = s(field(event, "issue"), key);
        if let Some(pos) = url.rfind("/issues/") {
            let rest = &url[pos + "/issues/".len()..];
            let first = rest.split('/').next().unwrap_or("");
            if let Ok(n) = first.parse::<i64>() {
                if n > 0 {
                    return Some(n);
                }
            }
        }
    }
    if let Some(n) = issue_number_from_url(&s(event, "issue_url")) {
        return Some(n);
    }
    let url = s(event, "url");
    if let Some(pos) = url.rfind("/issues/") {
        let rest = &url[pos + "/issues/".len()..];
        let first = rest.split('/').next().unwrap_or("");
        if let Ok(n) = first.parse::<i64>() {
            if n > 0 {
                return Some(n);
            }
        }
    }
    None
}

fn job_terminal(v: &V) -> Option<&'static str> {
    let status = field(v, "status");
    if let Some(conds) = status.get("conditions").and_then(|c| c.as_array()) {
        for cond in conds {
            if s(cond, "status") == "True" {
                if s(cond, "type") == "Failed" {
                    return Some("failed");
                }
                if s(cond, "type") == "Complete" {
                    return Some("complete");
                }
            }
        }
    }
    if status.get("failed").and_then(|x| x.as_i64()).unwrap_or(0) > 0 {
        return Some("failed");
    }
    if status
        .get("succeeded")
        .and_then(|x| x.as_i64())
        .unwrap_or(0)
        > 0
    {
        return Some("complete");
    }
    None
}

fn issue_data(issue: &V) -> V {
    json!({
        "title": s(issue, "title"),
        "ticket_url": s(issue, "html_url"),
    })
}

fn slack_marker_ts(body: &str) -> Option<String> {
    let start = body.find("ttf-slack:")? + "ttf-slack:".len();
    let rest = &body[start..];
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-'))
        .unwrap_or(rest.len());
    let ts = &rest[..end];
    if ts.is_empty() {
        None
    } else {
        Some(ts.to_string())
    }
}

impl Worker {
    fn cfg_snapshot(&self) -> Cfg {
        self.cfg
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    async fn reload_settings(&self) {
        let settings = match self.store.settings().await {
            Ok(value) => value,
            Err(error) => {
                tracing::warn!("settings reload failed: {error}");
                return;
            }
        };
        let mut next = self.cfg_snapshot();
        if let Some(value) = settings.get("label").and_then(|v| v.as_str()) {
            next.label = value.to_string();
        }
        if let Some(value) = settings.get("channel").and_then(|v| v.as_str()) {
            next.channel = value.to_string();
        }
        if let Some(value) = settings.get("planner_model").and_then(|v| v.as_str()) {
            next.planner_model = value.to_string();
        }
        if let Some(value) = settings.get("implementer_model").and_then(|v| v.as_str()) {
            next.implementer_model = value.to_string();
        }
        if let Some(value) = settings.get("spend_limit_usd").and_then(|v| v.as_f64()) {
            if value.is_finite() && value > 0.0 {
                next.spend_limit_usd = value;
            }
        }
        if let Some(people) = settings.get("people").and_then(|v| v.as_array()) {
            next.people = people
                .iter()
                .filter_map(|entry| {
                    let login = entry
                        .get("github")
                        .or_else(|| entry.get("login"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if login.is_empty() {
                        return None;
                    }
                    let chat = entry
                        .get("chat")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    Some((login, chat))
                })
                .collect();
        }
        *self.cfg.write().unwrap_or_else(|error| error.into_inner()) = next;
    }

    fn launch_outside(&self) -> Outside {
        let cfg = self.cfg_snapshot();
        let mut config = self.outside_config.clone();
        if let Some(obj) = config.as_object_mut() {
            obj.insert(
                "PLANNER_MODEL".to_string(),
                V::String(cfg.planner_model.clone()),
            );
            obj.insert(
                "IMPLEMENTER_MODEL".to_string(),
                V::String(cfg.implementer_model.clone()),
            );
            obj.insert("SPEND_LIMIT_USD".to_string(), json!(cfg.spend_limit_usd));
            obj.insert("SLACK_CHANNEL".to_string(), V::String(cfg.channel.clone()));
        }
        Outside::new(config).unwrap_or_else(|_| self.outside.clone())
    }

    async fn pass(self: &Arc<Self>, st: &mut PollState) {
        self.reload_settings().await;
        let pending = match self.store.pending().await {
            Ok(p) => p,
            Err(error) => {
                tracing::warn!("pending read failed: {error}");
                Vec::new()
            }
        };
        let mut tickets: HashMap<i64, V> = HashMap::new();
        for entry in &pending {
            if s(entry, "kind") == "ticket" {
                let n = entry.get("number").and_then(|v| v.as_i64()).unwrap_or(0);
                if n > 0 {
                    st.known.insert(n);
                    tickets.insert(n, entry.clone());
                }
            }
        }
        self.sweep_stopped(&tickets).await;
        self.finish_publication(&pending, &tickets).await;
        self.process_effects().await;
        self.poll_github(st, &tickets).await;
        self.poll_slack(st, &tickets).await;
        self.sweep_stopped(&tickets).await;
        self.claim_and_launch(st).await;
        self.recover_running(st, &tickets).await;
        self.process_ci(st).await;
    }

    async fn finish_publication(&self, pending: &[V], tickets: &HashMap<i64, V>) {
        for entry in pending {
            if s(entry, "kind") != "effect" {
                continue;
            }
            let key = s(entry, "key");
            let payload = entry.get("payload").cloned().unwrap_or(V::Null);
            let n = payload.get("number").and_then(|v| v.as_i64()).unwrap_or(0);
            let run = payload.get("run").and_then(|v| v.as_i64()).unwrap_or(0);
            if n <= 0 || run <= 0 {
                continue;
            }
            let Some(ticket) = tickets.get(&n) else {
                continue;
            };
            if ticket.get("run").and_then(|v| v.as_i64()) != Some(run) {
                continue;
            }
            if !matches!(
                s(ticket, "status").as_str(),
                "pr_open" | "question" | "failed" | "no_pr"
            ) {
                continue;
            }
            self.mark_done(&format!("finished:{n}:{run}")).await;
            if key.starts_with("pr:") {
                let data = ticket.get("data").cloned().unwrap_or(V::Null);
                let pr_number = data.get("pr_number").and_then(|v| v.as_i64()).unwrap_or(0);
                if pr_number > 0 {
                    let receipt = json!({
                        "number": pr_number,
                        "url": s(&data, "pr_url"),
                        "head": s(&data, "pr_head"),
                    });
                    let _ = self.store.ack(&key, receipt).await;
                }
            }
        }
    }

    async fn sweep_stopped(&self, tickets: &HashMap<i64, V>) {
        let followed: Vec<(i64, i64)> = self.followed.lock().await.iter().copied().collect();
        for (n, run) in followed {
            let live = tickets.get(&n).is_some_and(|t| {
                s(t, "status") == "running" && t.get("run").and_then(|v| v.as_i64()) == Some(run)
            });
            if live {
                continue;
            }
            if let Ok(state) = self.store.ticket_state(n).await {
                let still_live = state.as_ref().is_some_and(|st| {
                    s(st, "status") == "running"
                        && st.get("current_run").and_then(|v| v.as_i64()) == Some(run)
                });
                if still_live {
                    continue;
                }
            }
            if let Some(handle) = self.follow_handles.lock().await.remove(&(n, run)) {
                handle.abort();
            }
            self.followed.lock().await.remove(&(n, run));
            let job = tickets
                .get(&n)
                .and_then(|t| t.get("run_job"))
                .and_then(|v| v.as_str())
                .filter(|j| !j.is_empty())
                .map(|j| j.to_string())
                .unwrap_or_else(|| format!("ttf-{n}-{run}"));
            if let Err(error) = self.outside.delete(&job).await {
                tracing::warn!("stopped job delete failed: {error}");
            }
        }
    }

    async fn run_still_live(&self, number: i64, run: i64) -> bool {
        match self.store.ticket_state(number).await {
            Ok(Some(st)) => {
                s(&st, "status") == "running"
                    && st.get("current_run").and_then(|v| v.as_i64()) == Some(run)
            }
            _ => false,
        }
    }

    async fn run_superseded(&self, number: i64, run: i64) -> bool {
        match self.store.ticket_state(number).await {
            Ok(Some(st)) => {
                st.get("current_run").and_then(|v| v.as_i64()) != Some(run)
                    || matches!(
                        s(&st, "status").as_str(),
                        "stopped" | "merged" | "queued" | "failed"
                    )
            }
            Ok(None) => true,
            Err(_) => false,
        }
    }

    async fn mark_seen(&self, key: &str, payload: V) -> bool {
        match self.store.reserve(key, payload).await {
            Ok(row) => {
                if row.get("receipt").is_some_and(|r| !r.is_null()) {
                    return true;
                }
                match self.store.ack(key, json!({"seen": true})).await {
                    Ok(()) => false,
                    Err(error) => {
                        tracing::warn!("seen marker failed: {error}");
                        true
                    }
                }
            }
            Err(error) => {
                tracing::warn!("seen lookup failed: {error}");
                true
            }
        }
    }

    async fn snapshot_github_answers(&self, number: i64, comments: &[V]) {
        for comment in comments {
            let cid = comment.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
            if cid > 0 {
                self.mark_seen(&format!("answer:gh:{cid}"), json!({"number": number}))
                    .await;
            }
        }
    }

    async fn answer_ingest(&self, number: i64, dedup: &str, data: V) {
        if let Err(error) = self.store.ingest_answer(dedup, number, data).await {
            tracing::warn!("answer ingest failed: {error}");
        }
    }

    async fn poll_github(&self, st: &mut PollState, tickets: &HashMap<i64, V>) {
        let cfg = self.cfg_snapshot();
        let issues_v = match self
            .outside
            .github("GET", "/issues", json!({"state": "all"}))
            .await
        {
            Ok(v) => v,
            Err(error) => {
                tracing::warn!("issue poll failed: {error}");
                return;
            }
        };
        let events_v = self
            .outside
            .github("GET", "/issues/events", json!({}))
            .await
            .unwrap_or(V::Null);
        let comments_v = self
            .outside
            .github("GET", "/issues/comments", json!({}))
            .await
            .unwrap_or(V::Null);
        let pulls_v = self
            .outside
            .github("GET", "/pulls", json!({"state": "all"}))
            .await
            .unwrap_or(V::Null);

        st.pulls.clear();
        if let Some(pulls) = pulls_v.as_array() {
            for pull in pulls {
                let pn = pull.get("number").and_then(|v| v.as_i64()).unwrap_or(0);
                if pn > 0 {
                    st.pulls.insert(pn, pull.clone());
                }
            }
        }
        let mut events_by_issue: HashMap<i64, Vec<V>> = HashMap::new();
        if let Some(events) = events_v.as_array() {
            for event in events {
                if let Some(n) = event_issue_number(event) {
                    events_by_issue.entry(n).or_default().push(event.clone());
                }
            }
        }
        for list in events_by_issue.values_mut() {
            list.sort_by_key(|e| e.get("id").and_then(|v| v.as_i64()).unwrap_or(0));
        }
        let mut comments_by_issue: HashMap<i64, Vec<V>> = HashMap::new();
        if let Some(comments) = comments_v.as_array() {
            for comment in comments {
                if let Some(n) = issue_number_from_url(&s(comment, "issue_url")) {
                    comments_by_issue
                        .entry(n)
                        .or_default()
                        .push(comment.clone());
                }
            }
        }
        for list in comments_by_issue.values_mut() {
            list.sort_by_key(|c| c.get("id").and_then(|v| v.as_i64()).unwrap_or(0));
        }

        let issues = issues_v.as_array().cloned().unwrap_or_default();
        for issue in &issues {
            let n = issue.get("number").and_then(|v| v.as_i64()).unwrap_or(0);
            if n <= 0 {
                continue;
            }
            let labelled = arr(issue, "labels")
                .iter()
                .any(|label| s(label, "name") == cfg.label);
            let is_open = s(issue, "state") == "open";
            let was_labelled = st.labelled.get(&n).copied().unwrap_or(false);
            let events = events_by_issue.get(&n).cloned().unwrap_or_default();

            for event in &events {
                if s(event, "event") != "labeled" || s(field(event, "label"), "name") != cfg.label {
                    continue;
                }
                let eid = event.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
                let actor = s(field(event, "actor"), "login");
                let key = format!("gh-label:{eid}");
                if cfg.is_bot(&actor) {
                    let mut authorized = false;
                    let mut extra = json!({});
                    if let Some(ts) = slack_marker_ts(&s(issue, "body")) {
                        if let Ok(Some(row)) =
                            self.store.peek_effect(&format!("slack-req:{ts}")).await
                        {
                            let payload = row.get("payload").cloned().unwrap_or(V::Null);
                            let user = s(&payload, "user");
                            if cfg.login_for_chat(&user).is_some() {
                                authorized = true;
                                extra = json!({
                                    "thread_ts": s(&payload, "thread_ts"),
                                    "thread_url": payload.get("thread_url").cloned().unwrap_or(V::Null),
                                });
                            }
                        }
                    }
                    if authorized {
                        let bound = self
                            .store
                            .peek_effect(&format!("slack-ticket:{n}"))
                            .await
                            .ok()
                            .flatten()
                            .and_then(|row| row.get("payload").cloned())
                            .is_some_and(|p| p.get("ts").is_some());
                        if !bound {
                            let mut data = issue_data(issue);
                            if let (Some(obj), Some(extra_obj)) =
                                (data.as_object_mut(), extra.as_object())
                            {
                                for (k, v) in extra_obj {
                                    obj.insert(k.clone(), v.clone());
                                }
                            }
                            if let Err(error) = self
                                .store
                                .ingest(&key, n, json!({"op": "queue", "data": data, "text": "Ticket labelled and queued."}))
                                .await
                            {
                                tracing::warn!("bot label queue failed: {error}");
                            } else {
                                st.known.insert(n);
                            }
                        }
                    } else {
                        self.reserve_refusal(&key, n, eid).await;
                    }
                } else if cfg.allowed_login(&actor) {
                    match self
                        .store
                        .ingest(&key, n, json!({"op": "queue", "data": issue_data(issue), "text": "Ticket labelled and queued."}))
                        .await
                    {
                        Ok(false) => {}
                        Ok(true) => {
                            st.known.insert(n);
                            let snapshot = comments_by_issue.get(&n).cloned().unwrap_or_default();
                            self.snapshot_github_answers(n, &snapshot).await;
                        }
                        Err(error) => tracing::warn!("label queue failed: {error}"),
                    }
                } else {
                    self.reserve_refusal(&key, n, eid).await;
                }
            }

            if !labelled && was_labelled {
                let latest_unlabel = events
                    .iter()
                    .rev()
                    .find(|e| s(e, "event") == "unlabeled")
                    .and_then(|e| e.get("id").and_then(|v| v.as_i64()));
                let key = match latest_unlabel {
                    Some(eid) => format!("gh-unlabel:{eid}"),
                    None => format!("unlabel:{}:{}", n, s(issue, "updated_at")),
                };
                if st.known.contains(&n) {
                    if let Err(error) = self
                        .store
                        .ingest(
                            &key,
                            n,
                            json!({"op": "stop", "text": "Ticket unlabelled and stopped."}),
                        )
                        .await
                    {
                        tracing::warn!("unlabel stop failed: {error}");
                    }
                }
            }
            if !is_open && st.known.contains(&n) {
                let key = format!("closed:{}:{}", n, s(issue, "updated_at"));
                if let Err(error) = self
                    .store
                    .ingest(&key, n, json!({"op": "closed", "text": "Ticket closed."}))
                    .await
                {
                    tracing::warn!("close handling failed: {error}");
                }
            }
            st.labelled.insert(n, labelled);
        }

        for pull in st.pulls.values() {
            let pn = pull.get("number").and_then(|v| v.as_i64()).unwrap_or(0);
            let head_ref = s(field(pull, "head"), "ref");
            let Some(n) = branch_ticket(&head_ref) else {
                continue;
            };
            if !st.known.contains(&n) {
                continue;
            }
            let merged = pull
                .get("merged")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                || !s(pull, "merged_at").is_empty();
            let outcome = if merged {
                Some("merged")
            } else if s(pull, "state") == "closed" {
                Some("closed")
            } else {
                None
            };
            if let Some(op) = outcome {
                let key = format!("pull:{pn}:{op}");
                let text = if op == "merged" {
                    "Pull request merged."
                } else {
                    "Pull request closed."
                };
                if let Err(error) = self
                    .store
                    .ingest(&key, n, json!({"op": op, "text": text}))
                    .await
                {
                    tracing::warn!("pull change handling failed: {error}");
                }
            }
        }

        for issue in &issues {
            let n = issue.get("number").and_then(|v| v.as_i64()).unwrap_or(0);
            if n <= 0 || !st.known.contains(&n) {
                continue;
            }
            let Some(comments) = comments_by_issue.get(&n) else {
                continue;
            };
            let status = tickets.get(&n).map(|t| s(t, "status")).unwrap_or_default();
            let eligible =
                s(issue, "state") == "open" && matches!(status.as_str(), "question" | "running");
            for comment in comments {
                let cid = comment.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
                if cid <= 0 {
                    continue;
                }
                let login = s(field(comment, "user"), "login");
                if cfg.is_bot(&login) || !cfg.allowed_login(&login) {
                    self.mark_seen(&format!("answer:gh:{cid}"), json!({"number": n}))
                        .await;
                    continue;
                }
                if !eligible {
                    self.mark_seen(&format!("answer:gh:{cid}"), json!({"number": n}))
                        .await;
                    continue;
                }
                self.answer_ingest(n, &format!("answer:gh:{cid}"), issue_data(issue))
                    .await;
            }
        }
    }

    async fn reserve_refusal(&self, key: &str, number: i64, event_id: i64) {
        let effect_key = format!("refuse:{event_id}");
        let _ = key;
        let text = "This ticket was not started because the label was not applied by an authorized person.";
        if let Err(error) = self
            .store
            .reserve(
                &effect_key,
                json!({"kind": "bot_comment", "number": number, "text": text}),
            )
            .await
        {
            tracing::warn!("refusal reserve failed: {error}");
        }
    }
}

fn branch_ticket(branch: &str) -> Option<i64> {
    let rest = branch.strip_prefix("ttf-")?;
    let first = rest.split('-').next()?;
    first.parse::<i64>().ok()
}

impl Worker {
    async fn slack_replies(&self, thread_ts: &str) -> Vec<V> {
        let channel = self.cfg_snapshot().channel;
        match self
            .outside
            .slack(
                "conversations.replies",
                json!({"channel": channel, "ts": thread_ts}),
            )
            .await
        {
            Ok(v) => v
                .get("messages")
                .and_then(|m| m.as_array())
                .cloned()
                .unwrap_or_default(),
            Err(error) => {
                tracing::warn!("slack replies failed: {error}");
                Vec::new()
            }
        }
    }

    async fn poll_slack(&self, st: &mut PollState, tickets: &HashMap<i64, V>) {
        let cfg = self.cfg_snapshot();
        if !cfg.slack_enabled || cfg.channel.is_empty() {
            return;
        }
        let history = match self
            .outside
            .slack("conversations.history", json!({"channel": cfg.channel}))
            .await
        {
            Ok(v) => v
                .get("messages")
                .and_then(|m| m.as_array())
                .cloned()
                .unwrap_or_default(),
            Err(error) => {
                tracing::warn!("slack history failed: {error}");
                return;
            }
        };
        for entry in tickets.values() {
            let data = entry.get("data").cloned().unwrap_or(V::Null);
            let thread_ts = s(&data, "thread_ts");
            let n = entry.get("number").and_then(|v| v.as_i64()).unwrap_or(0);
            if !thread_ts.is_empty() && n > 0 {
                st.thread_map.insert(thread_ts, n);
            }
        }
        for msg in &history {
            let user = s(msg, "user");
            let ts = s(msg, "ts");
            if ts.is_empty() || user == cfg.slack_bot {
                continue;
            }
            let thread_ts = s(msg, "thread_ts");
            if !thread_ts.is_empty() && thread_ts != ts {
                continue;
            }
            let text = s(msg, "text");
            let mentioned =
                cfg.slack_bot.is_empty() || text.contains(&format!("<@{}>", cfg.slack_bot));
            if !mentioned {
                continue;
            }
            let req_key = format!("slack-req:{ts}");
            let payload = json!({
                "kind": "slack_request",
                "ts": ts,
                "user": user,
                "text": text,
                "thread_ts": ts,
            });
            let row = match self.store.reserve(&req_key, payload.clone()).await {
                Ok(r) => r,
                Err(error) => {
                    tracing::warn!("slack request reserve failed: {error}");
                    continue;
                }
            };
            let receipt = row.get("receipt").cloned().unwrap_or(V::Null);
            if let Some(n) = receipt.get("ticket").and_then(|v| v.as_i64()) {
                st.thread_map.insert(ts.clone(), n);
                st.known.insert(n);
                continue;
            }
            if receipt
                .get("refused")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                continue;
            }
            let stored = row.get("payload").cloned().unwrap_or(payload);
            let login = cfg.login_for_chat(&s(&stored, "user"));
            if login.is_none() {
                let refuse_key = format!("slack-refuse:{ts}");
                let text = "This request was not started because it did not come from an authorized person.";
                if let Err(error) = self
                    .store
                    .reserve(
                        &refuse_key,
                        json!({"kind": "slack_post", "thread_ts": ts, "text": text}),
                    )
                    .await
                {
                    tracing::warn!("slack refusal reserve failed: {error}");
                    continue;
                }
                let _ = self.store.ack(&req_key, json!({"refused": true})).await;
                continue;
            }
            // Reconcile an interrupted creation by the marker in the issue body.
            let mut bound: Option<i64> = None;
            if let Ok(list) = self
                .outside
                .github("GET", "/issues", json!({"state": "all"}))
                .await
            {
                if let Some(issues) = list.as_array() {
                    for issue in issues {
                        if s(issue, "body").contains(&format!("ttf-slack:{ts}")) {
                            bound = issue.get("number").and_then(|v| v.as_i64());
                            break;
                        }
                    }
                }
            }
            let number = match bound {
                Some(n) => Some(n),
                None => {
                    let clean: String = text
                        .replace(&format!("<@{}>", cfg.slack_bot), "")
                        .trim()
                        .to_string();
                    let mut title: String = clean.lines().next().unwrap_or("").trim().to_string();
                    if title.is_empty() {
                        title = "Slack request".to_string();
                    }
                    if title.chars().count() > 80 {
                        title = title.chars().take(80).collect();
                    }
                    let body = format!("{text}\n\n<!-- ttf-slack:{ts} -->");
                    match self
                        .outside
                        .github(
                            "POST",
                            "/issues",
                            json!({"title": title, "body": body, "labels": [cfg.label.clone()]}),
                        )
                        .await
                    {
                        Ok(created) => created.get("number").and_then(|v| v.as_i64()),
                        Err(error) => {
                            tracing::warn!("slack issue creation failed: {error}");
                            continue;
                        }
                    }
                }
            };
            let Some(n) = number else { continue };
            let _ = self.store.ack(&req_key, json!({"ticket": n})).await;
            let _ = self
                .store
                .reserve(
                    &format!("slack-ticket:{n}"),
                    json!({"ts": ts, "thread_ts": ts}),
                )
                .await;
            let clean_title: String = text
                .replace(&format!("<@{}>", cfg.slack_bot), "")
                .lines()
                .next()
                .unwrap_or("")
                .trim()
                .to_string();
            let data = json!({
                "title": clean_title,
                "thread_ts": ts,
                "ticket_url": format!("{}/issues/{n}", cfg.repo),
            });
            let mut data_obj = data;
            if let Ok(created) = self
                .outside
                .github("GET", &format!("/issues/{n}"), V::Null)
                .await
            {
                let ticket_url = s(&created, "html_url");
                if !ticket_url.is_empty() {
                    if let Some(obj) = data_obj.as_object_mut() {
                        obj.insert("ticket_url".to_string(), V::String(ticket_url));
                        obj.insert("title".to_string(), V::String(s(&created, "title")));
                    }
                }
            }
            if let Err(error) = self
                .store
                .ingest(
                    &format!("slack-queue:{ts}"),
                    n,
                    json!({"op": "queue", "data": data_obj, "text": "Ticket queued from Slack."}),
                )
                .await
            {
                tracing::warn!("slack queue failed: {error}");
                continue;
            }
            st.known.insert(n);
            st.thread_map.insert(ts.clone(), n);
            for reply in self.slack_replies(&ts).await {
                let rts = s(&reply, "ts");
                if !rts.is_empty() && rts != ts {
                    self.mark_seen(&format!("answer:slack:{rts}"), json!({"number": n}))
                        .await;
                }
            }
        }

        let threads: Vec<(String, i64)> =
            st.thread_map.iter().map(|(k, v)| (k.clone(), *v)).collect();
        for (thread_ts, n) in threads {
            let status = tickets.get(&n).map(|t| s(t, "status")).unwrap_or_default();
            let eligible = matches!(status.as_str(), "question" | "running");
            for reply in self.slack_replies(&thread_ts).await {
                let rts = s(&reply, "ts");
                let user = s(&reply, "user");
                if rts.is_empty() || rts == thread_ts || user == cfg.slack_bot {
                    continue;
                }
                if cfg.login_for_chat(&user).is_none() {
                    self.mark_seen(&format!("answer:slack:{rts}"), json!({"number": n}))
                        .await;
                    continue;
                }
                if !eligible {
                    self.mark_seen(&format!("answer:slack:{rts}"), json!({"number": n}))
                        .await;
                    continue;
                }
                self.answer_ingest(n, &format!("answer:slack:{rts}"), json!({}))
                    .await;
            }
        }
    }

    async fn publish_bot_comment(&self, key: &str, payload: &V) -> Result<(), String> {
        let number = payload.get("number").and_then(|v| v.as_i64()).unwrap_or(0);
        let run = payload.get("run").and_then(|v| v.as_i64());
        if let Some(run) = run {
            let marker_key = format!(
                "finished:{}:{run}",
                payload.get("number").and_then(|v| v.as_i64()).unwrap_or(0)
            );
            if !self.marker_done(&marker_key).await {
                return Err("completion not finished".to_string());
            }
        }
        if let Ok(Some(row)) = self.store.peek_effect(key).await {
            if row.get("receipt").is_some_and(|r| !r.is_null()) {
                return Ok(());
            }
        }
        let marker = format!("<!-- {key} -->");
        if let Ok(comments) = self
            .outside
            .github("GET", &format!("/issues/{number}/comments"), json!({}))
            .await
        {
            if let Some(list) = comments.as_array() {
                for comment in list {
                    let login = s(field(comment, "user"), "login");
                    if self.cfg_snapshot().is_bot(&login) && s(comment, "body").contains(&marker) {
                        let _ = self
                            .store
                            .ack(key, json!({"comment_id": comment.get("id").cloned().unwrap_or(V::Null)}))
                            .await;
                        return Ok(());
                    }
                }
            }
        }
        let mut text = s(payload, "text");
        if !text.contains(&marker) {
            text = format!("{text}\n{marker}");
        }
        let created = self
            .outside
            .github(
                "POST",
                &format!("/issues/{number}/comments"),
                json!({"body": text}),
            )
            .await
            .map_err(|e| e.to_string())?;
        let _ = self
            .store
            .ack(
                key,
                json!({"comment_id": created.get("id").cloned().unwrap_or(V::Null)}),
            )
            .await;
        Ok(())
    }

    async fn marker_done(&self, key: &str) -> bool {
        match self.store.peek_effect(key).await {
            Ok(Some(row)) => row.get("receipt").is_some_and(|r| !r.is_null()),
            _ => false,
        }
    }

    async fn mark_done(&self, key: &str) {
        let _ = self.store.reserve(key, json!({"kind": "marker"})).await;
        let _ = self.store.ack(key, json!({"done": true})).await;
    }

    async fn publish_create_pr(&self, key: &str, payload: &V) -> Result<V, String> {
        let number = payload.get("number").and_then(|v| v.as_i64()).unwrap_or(0);
        let run = payload.get("run").and_then(|v| v.as_i64()).unwrap_or(0);
        if payload.get("run").is_some() {
            let marker_key = format!("finished:{number}:{run}");
            if !self.marker_done(&marker_key).await {
                return Err("completion not finished".to_string());
            }
        }
        self.create_pr(key, payload).await
    }

    async fn create_pr(&self, key: &str, payload: &V) -> Result<V, String> {
        let mut waited = 0;
        loop {
            {
                let mut set = self.pr_inflight.lock().await;
                if !set.contains(key) {
                    set.insert(key.to_string());
                    break;
                }
            }
            waited += 1;
            if waited > 2400 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let result = self.create_pr_inner(key, payload).await;
        self.pr_inflight.lock().await.remove(key);
        result
    }

    async fn find_pull(&self, branch: &str) -> Result<Option<V>, String> {
        let head_filter = match self.cfg_snapshot().repo.split_once('/') {
            Some((owner, _)) if !owner.is_empty() => format!("{owner}:{branch}"),
            _ => branch.to_string(),
        };
        let pulls = self
            .outside
            .github(
                "GET",
                "/pulls",
                json!({"state": "all", "head": head_filter}),
            )
            .await
            .map_err(|e| e.to_string())?;
        let list = pulls
            .as_array()
            .ok_or_else(|| "pull request lookup returned an unexpected response".to_string())?;
        for pull in list {
            if s(field(pull, "head"), "ref") == branch
                && pull.get("number").and_then(|v| v.as_i64()).unwrap_or(0) > 0
            {
                return Ok(Some(pull.clone()));
            }
        }
        Ok(None)
    }

    async fn ack_pull(
        &self,
        key: &str,
        _number: i64,
        _run: i64,
        _stored: &V,
        _branch: &str,
        pull: &V,
    ) -> Result<V, String> {
        let pr_number = pull.get("number").and_then(|v| v.as_i64()).unwrap_or(0);
        if pr_number <= 0 {
            return Err("GitHub did not return a pull request number".to_string());
        }
        let receipt = json!({
            "number": pr_number,
            "url": s(pull, "html_url"),
            "head": s(field(pull, "head"), "sha"),
        });
        self.store
            .ack(key, receipt.clone())
            .await
            .map_err(|e| e.to_string())?;
        Ok(receipt)
    }

    async fn create_pr_inner(&self, key: &str, payload: &V) -> Result<V, String> {
        let number = payload.get("number").and_then(|v| v.as_i64()).unwrap_or(0);
        let run = payload.get("run").and_then(|v| v.as_i64()).unwrap_or(0);
        let row = self
            .store
            .reserve(key, payload.clone())
            .await
            .map_err(|e| e.to_string())?;
        if let Some(receipt) = row.get("receipt").filter(|r| !r.is_null()) {
            if receipt.get("number").and_then(|v| v.as_i64()).unwrap_or(0) > 0 {
                return Ok(receipt.clone());
            }
            let msg = receipt
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("pull request was not created")
                .to_string();
            return Err(msg);
        }
        let stored = row
            .get("payload")
            .cloned()
            .unwrap_or_else(|| payload.clone());
        let branch = s(&stored, "branch");
        let base = s(&stored, "base");
        let patch_text = s(&stored, "patch");
        let paths: Vec<String> = arr(&stored, "paths")
            .iter()
            .filter_map(|v| v.as_str().map(|x| x.to_string()))
            .collect();
        if let Some(pull) = self.find_pull(&branch).await? {
            return self
                .ack_pull(key, number, run, &stored, &branch, &pull)
                .await;
        }
        if run > 0 {
            match self.store.begin_publishing(number, run).await {
                Ok(true) => {}
                Ok(false) => return Err("run superseded".to_string()),
                Err(error) => return Err(error.to_string()),
            }
        }
        if !patch_text.is_empty() && !paths.is_empty() {
            let mut title = s(&stored, "commit_title");
            if title.is_empty() {
                title = s(&stored, "title");
            }
            if !title.contains("[skip ci]") {
                title = format!("{title} [skip ci]");
            }
            match self
                .outside
                .publish(&base, &branch, patch_text.as_bytes(), &paths, &title)
                .await
            {
                Ok(_) => {}
                Err(error) => return Err(error.to_string()),
            }
        }
        if run > 0 {
            match self.store.begin_publishing(number, run).await {
                Ok(true) => {}
                Ok(false) => return Err("run superseded".to_string()),
                Err(error) => return Err(error.to_string()),
            }
        }
        let pull = match self.find_pull(&branch).await? {
            Some(p) => p,
            None => {
                let pr_base = self.default_branch().await;
                self.outside
                    .github(
                        "POST",
                        "/pulls",
                        json!({
                            "title": s(&stored, "title"),
                            "body": s(&stored, "body"),
                            "head": branch,
                            "base": pr_base,
                        }),
                    )
                    .await
                    .map_err(|e| e.to_string())?
            }
        };
        self.ack_pull(key, number, run, &stored, &branch, &pull)
            .await
    }

    async fn publish_slack_post(&self, key: &str, payload: &V) -> Result<(), String> {
        if let Ok(Some(row)) = self.store.peek_effect(key).await {
            if row.get("receipt").is_some_and(|r| !r.is_null()) {
                return Ok(());
            }
        }
        let thread_ts = s(payload, "thread_ts");
        let marker = format!("<!-- {key} -->");
        for reply in self.slack_replies(&thread_ts).await {
            if s(&reply, "user") == self.cfg_snapshot().slack_bot
                && s(&reply, "text").contains(&marker)
            {
                let _ = self.store.ack(key, json!({"ts": s(&reply, "ts")})).await;
                return Ok(());
            }
        }
        let mut text = s(payload, "text");
        if !text.contains(&marker) {
            text = format!("{text}\n{marker}");
        }
        let posted = self
            .outside
            .slack(
                "chat.postMessage",
                json!({"channel": self.cfg_snapshot().channel, "thread_ts": thread_ts, "text": text}),
            )
            .await
            .map_err(|e| e.to_string())?;
        let _ = self.store.ack(key, json!({"ts": s(&posted, "ts")})).await;
        Ok(())
    }

    async fn process_effects(&self) {
        let pending = match self.store.pending().await {
            Ok(p) => p,
            Err(error) => {
                tracing::warn!("pending effects read failed: {error}");
                return;
            }
        };
        let mut effects: Vec<V> = pending
            .into_iter()
            .filter(|e| s(e, "kind") == "effect")
            .collect();
        effects.sort_by_key(|e| {
            if s(e, "key").starts_with("cleanup:") {
                0
            } else {
                1
            }
        });
        for effect in effects {
            let key = s(&effect, "key");
            let payload = effect.get("payload").cloned().unwrap_or(V::Null);
            if key.starts_with("cleanup:") {
                let job = s(&payload, "job");
                match self.outside.delete(&job).await {
                    Ok(()) => {
                        let _ = self.store.ack(&key, json!({"deleted": true})).await;
                    }
                    Err(error) => tracing::warn!("job delete failed: {error}"),
                }
                continue;
            }
            if !key.starts_with("cleanup:") {
                let n = payload.get("number").and_then(|v| v.as_i64()).unwrap_or(0);
                let r = payload.get("run").and_then(|v| v.as_i64());
                if n > 0 {
                    if let Some(r) = r {
                        if self.run_superseded(n, r).await {
                            let _ = self.store.ack(&key, json!({"skipped": true})).await;
                            continue;
                        }
                    }
                }
            }
            let result = match s(&payload, "kind").as_str() {
                "bot_comment" => self.publish_bot_comment(&key, &payload).await,
                "create_pr" => self.publish_create_pr(&key, &payload).await.map(|_| ()),
                "slack_post" => self.publish_slack_post(&key, &payload).await,
                _ => {
                    let _ = self.store.ack(&key, json!({"ignored": true})).await;
                    continue;
                }
            };
            if let Err(error) = result {
                if error != "completion not finished" {
                    tracing::warn!("effect {key} failed: {error}");
                }
            }
        }
    }

    async fn tiny_factory_yaml(&self, base: &str) -> String {
        if let Ok(v) = self
            .outside
            .github("GET", "/contents/tiny-factory.yaml", json!({"ref": base}))
            .await
        {
            if s(&v, "encoding") == "base64" {
                if let Ok(bytes) = base64::engine::general_purpose::STANDARD
                    .decode(s(&v, "content").replace('\n', ""))
                {
                    if let Ok(text) = String::from_utf8(bytes) {
                        if !text.trim().is_empty() {
                            return text;
                        }
                    }
                }
            }
        }
        "check: \"\"\n".to_string()
    }

    async fn build_ticket_md(&self, number: i64, data: &V) -> String {
        let mut title = s(data, "title");
        let mut body = String::new();
        let mut ticket_url = s(data, "ticket_url");
        if let Ok(issue) = self
            .outside
            .github("GET", &format!("/issues/{number}"), V::Null)
            .await
        {
            if !s(&issue, "title").is_empty() {
                title = s(&issue, "title");
            }
            body = s(&issue, "body");
            if !s(&issue, "html_url").is_empty() {
                ticket_url = s(&issue, "html_url");
            }
        }
        let mut out = format!("# {title}\n\n{ticket_url}\n\n{body}\n\n## Conversation\n");
        if let Ok(comments) = self
            .outside
            .github("GET", &format!("/issues/{number}/comments"), json!({}))
            .await
        {
            if let Some(list) = comments.as_array() {
                for comment in list {
                    let login = s(field(comment, "user"), "login");
                    out.push_str(&format!("- {login}: {}\n\n", s(comment, "body")));
                }
            }
        }
        let thread_ts = s(data, "thread_ts");
        if !thread_ts.is_empty() {
            let replies = self.slack_replies(&thread_ts).await;
            if !replies.is_empty() {
                out.push_str("\n## Slack thread\n");
                for reply in &replies {
                    out.push_str(&format!("- {}: {}\n\n", s(reply, "user"), s(reply, "text")));
                }
            }
        }
        out
    }

    async fn default_branch(&self) -> String {
        match self.outside.github("GET", "", V::Null).await {
            Ok(v) => {
                let branch = s(&v, "default_branch");
                if branch.is_empty() {
                    "main".to_string()
                } else {
                    branch
                }
            }
            Err(_) => "main".to_string(),
        }
    }

    async fn claim_and_launch(self: &Arc<Self>, st: &mut PollState) {
        loop {
            let claimed = match self.store.claim().await {
                Ok(c) => c,
                Err(error) => {
                    tracing::warn!("claim failed: {error}");
                    return;
                }
            };
            let Some(claimed) = claimed else { return };
            let n = claimed.get("number").and_then(|v| v.as_i64()).unwrap_or(0);
            let run = claimed.get("run").and_then(|v| v.as_i64()).unwrap_or(0);
            let job = s(&claimed, "job");
            let data = claimed.get("data").cloned().unwrap_or(V::Null);
            if n <= 0 || run <= 0 || job.is_empty() {
                continue;
            }
            let branch = self.default_branch().await;
            let base = match self.outside.base(&branch).await {
                Ok(b) => b,
                Err(error) => {
                    tracing::warn!("base lookup failed: {error}");
                    let _ = self
                        .store
                        .advance(
                            n,
                            run,
                            &format!("finish:{n}:{run}"),
                            json!({"op": "finish", "status": "failed", "text": "Run failed.", "data": {"failure": "The default branch could not be read, so no run was started."}}),
                        )
                        .await;
                    let _ = self
                        .store
                        .reserve(
                            &format!("comment:{n}:{run}"),
                            json!({"kind": "bot_comment", "number": n, "run": run, "text": "The run failed because the default branch could not be read."}),
                        )
                        .await;
                    self.mark_done(&format!("finished:{n}:{run}")).await;
                    continue;
                }
            };
            let _ = self
                .store
                .advance(
                    n,
                    run,
                    &format!("base:{n}:{run}"),
                    json!({"op": "base", "base": base}),
                )
                .await;
            let ticket_md = self.build_ticket_md(n, &data).await;
            let yaml = self.tiny_factory_yaml(&base).await;
            let mut files = BTreeMap::new();
            files.insert("ticket.md".to_string(), ticket_md);
            files.insert("planner.md".to_string(), PLANNER_PROMPT.to_string());
            files.insert("implementer.md".to_string(), IMPLEMENTER_PROMPT.to_string());
            files.insert("tiny-factory.yaml".to_string(), yaml);
            files.insert("base".to_string(), base.clone());
            match self.launch_outside().launch(&job, &base, &files).await {
                Ok(()) => {
                    self.spawn_follow(n, run, job.clone(), base.clone(), data.clone());
                }
                Err(error) => {
                    tracing::warn!("job launch failed: {error}");
                    st.recover_at
                        .insert((n, run), Instant::now() + Duration::from_secs(2));
                }
            }
        }
    }

    async fn recover_running(self: &Arc<Self>, st: &mut PollState, tickets: &HashMap<i64, V>) {
        for entry in tickets.values() {
            let n = entry.get("number").and_then(|v| v.as_i64()).unwrap_or(0);
            let run = entry.get("run").and_then(|v| v.as_i64()).unwrap_or(0);
            if s(entry, "status") != "running" || n <= 0 || run <= 0 {
                continue;
            }
            if self.followed.lock().await.contains(&(n, run)) {
                continue;
            }
            if let Some(at) = st.recover_at.get(&(n, run)) {
                if Instant::now() < *at {
                    continue;
                }
            }
            let data = entry.get("data").cloned().unwrap_or(V::Null);
            let job = {
                let stored = s(entry, "run_job");
                if stored.is_empty() {
                    format!("ttf-{n}-{run}")
                } else {
                    stored
                }
            };
            let mut base = s(entry, "run_base");
            if base.len() != 40 {
                let branch = self.default_branch().await;
                match self.outside.base(&branch).await {
                    Ok(resolved) => {
                        let _ = self
                            .store
                            .advance(
                                n,
                                run,
                                &format!("base:{n}:{run}"),
                                json!({"op": "base", "base": resolved}),
                            )
                            .await;
                        base = resolved;
                    }
                    Err(error) => {
                        tracing::warn!("base lookup failed: {error}");
                        st.recover_at
                            .insert((n, run), Instant::now() + Duration::from_secs(2));
                        continue;
                    }
                }
            }
            if !self.run_still_live(n, run).await {
                continue;
            }
            let ticket_md = self.build_ticket_md(n, &data).await;
            let yaml = self.tiny_factory_yaml(&base).await;
            let mut files = BTreeMap::new();
            files.insert("ticket.md".to_string(), ticket_md);
            files.insert("planner.md".to_string(), PLANNER_PROMPT.to_string());
            files.insert("implementer.md".to_string(), IMPLEMENTER_PROMPT.to_string());
            files.insert("tiny-factory.yaml".to_string(), yaml);
            files.insert("base".to_string(), base.clone());
            match self.launch_outside().launch(&job, &base, &files).await {
                Ok(()) => {
                    self.spawn_follow(n, run, job, base, data);
                }
                Err(error) => {
                    tracing::warn!("job recovery launch failed: {error}");
                    st.recover_at
                        .insert((n, run), Instant::now() + Duration::from_secs(2));
                }
            }
        }
    }

    fn spawn_follow(self: &Arc<Self>, number: i64, run: i64, job: String, base: String, data: V) {
        let worker = self.clone();
        let followed = self.followed.clone();
        let follow_handles = self.follow_handles.clone();
        let job_name = job.clone();
        let handle = tokio::spawn(async move {
            followed.lock().await.insert((number, run));
            let (tx, mut rx) = mpsc::channel::<Feed>(256);
            let outside = worker.outside.clone();
            let follow_job = job_name.clone();
            tokio::spawn(async move {
                let _ = outside.follow(&follow_job, tx).await;
            });
            let mut seen_lines: HashMap<String, u64> = HashMap::new();
            let mut completed = false;
            let mut abandoned = false;
            let mut job_terminal_reason: Option<String> = None;
            let mut stage_rank: i32 = -1;
            let rank_of = |stage: &str| match stage {
                "planning" => 0,
                "working" => 1,
                "checking" => 2,
                _ => 3,
            };
            while let Some(feed) = rx.recv().await {
                match feed {
                    Feed::Stage(stage) => {
                        if !worker.run_still_live(number, run).await {
                            abandoned = true;
                            let _ = worker.outside.delete(&job_name).await;
                            break;
                        }
                        let rank = rank_of(&stage);
                        if rank <= stage_rank {
                            continue;
                        }
                        stage_rank = rank;
                        let _ = worker
                            .store
                            .advance(
                                number,
                                run,
                                &format!("stage:{number}:{run}:{stage}"),
                                json!({"op": "stage", "stage": stage}),
                            )
                            .await;
                        let _ = worker
                            .store
                            .append(
                                number,
                                run,
                                &format!("out:{number}:{run}:stage:{stage}"),
                                "raw",
                                &format!("TFSTAGE {stage}"),
                            )
                            .await;
                    }
                    Feed::Output { kind, text } => {
                        let digest = fnv1a(&kind, &text);
                        let occurrence = seen_lines.entry(digest.clone()).or_insert(0);
                        *occurrence += 1;
                        let key = format!("out:{number}:{run}:{digest}:{}", *occurrence);
                        let _ = worker.store.append(number, run, &key, &kind, &text).await;
                    }
                    Feed::Collector(envelope) => {
                        if !worker.run_still_live(number, run).await {
                            abandoned = true;
                            let _ = worker.outside.delete(&job_name).await;
                            break;
                        }
                        if !completed {
                            completed = true;
                            if stage_rank < 2 {
                                stage_rank = 2;
                                let _ = worker
                                    .store
                                    .advance(
                                        number,
                                        run,
                                        &format!("stage:{number}:{run}:checking"),
                                        json!({"op": "stage", "stage": "checking"}),
                                    )
                                    .await;
                                let _ = worker
                                    .store
                                    .append(
                                        number,
                                        run,
                                        &format!("out:{number}:{run}:stage:checking"),
                                        "raw",
                                        "TFSTAGE checking",
                                    )
                                    .await;
                            }
                            let w2 = worker.clone();
                            let base2 = base.clone();
                            let data2 = data.clone();
                            let job2 = job_name.clone();
                            let sem = worker.sem.clone();
                            tokio::spawn(async move {
                                let Ok(_permit) = sem.acquire_owned().await else {
                                    return;
                                };
                                w2.handle_completion(number, run, &job2, &base2, &data2, envelope)
                                    .await;
                            });
                        }
                    }
                    Feed::Job(v) => {
                        if !completed && job_terminal_reason.is_none() {
                            if let Some(term) = job_terminal(&v) {
                                job_terminal_reason = Some(term.to_string());
                            }
                        }
                    }
                }
            }
            if !completed && !abandoned {
                if let Some(term) = job_terminal_reason.clone() {
                    if let Ok(_permit) = worker.sem.clone().acquire_owned().await {
                        let envelope = json!({
                            "exit": 1,
                            "job_terminal": term,
                            "failure_reason": format!("agent job ended {term} without a collector result"),
                        });
                        worker
                            .handle_completion(number, run, &job_name, &base, &data, envelope)
                            .await;
                    }
                }
            }
            followed.lock().await.remove(&(number, run));
            follow_handles.lock().await.remove(&(number, run));
        });
        let abort = handle.abort_handle();
        let handles = self.follow_handles.clone();
        tokio::spawn(async move {
            handles.lock().await.insert((number, run), abort);
        });
    }

    async fn handle_completion(
        &self,
        number: i64,
        run: i64,
        job: &str,
        base: &str,
        data: &V,
        envelope: V,
    ) {
        if !self.run_still_live(number, run).await {
            let _ = self.outside.delete(job).await;
            tracing::info!("late completion ignored for ticket {number} run {run}");
            return;
        }
        let _ = self
            .store
            .advance(
                number,
                run,
                &format!("stage:{number}:{run}:checking"),
                json!({"op": "stage", "stage": "checking"}),
            )
            .await;
        let exit = envelope.get("exit").and_then(|v| v.as_i64()).unwrap_or(1);
        let timed_out = envelope
            .get("timed_out")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let result_text = envelope
            .get("result")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let patch_text = envelope
            .get("patch")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let result_obj: Option<V> = if result_text.trim().is_empty() {
            None
        } else {
            serde_json::from_str::<V>(&result_text)
                .ok()
                .filter(|v| v.is_object())
        };
        let crashed = exit != 0 || timed_out || result_obj.is_none();
        let before_verdict = ttf_core::patch::validate(patch_text.as_bytes());
        let filtered = filter_generated(&patch_text);
        let effective_verdict = match &before_verdict {
            ttf_core::patch::Verdict::Refuse(reason) => {
                ttf_core::patch::Verdict::Refuse(reason.clone())
            }
            ttf_core::patch::Verdict::Empty => ttf_core::patch::Verdict::Empty,
            ttf_core::patch::Verdict::Allow(_) => ttf_core::patch::validate(filtered.as_bytes()),
        };

        let thread_ts = s(data, "thread_ts");
        let mut status = "failed";
        let mut finish_data = json!({"job": job, "base": base, "unfinished": false});
        let mut comment_text = String::new();
        let mut pr_spec: Option<V> = None;
        let mut slack_text: Option<String> = None;

        let result_fields = |obj: &V, data: &mut V| {
            let get = |k: &str| s(obj, k);
            let list = |k: &str| -> V { obj.get(k).cloned().unwrap_or_else(|| json!([])) };
            if let Some(map) = data.as_object_mut() {
                map.insert("summary".to_string(), V::String(get("summary")));
                map.insert("plan".to_string(), V::String(get("plan")));
                map.insert("question".to_string(), V::String(get("question")));
                map.insert(
                    "recommendation".to_string(),
                    V::String(get("recommendation")),
                );
                map.insert("evidence".to_string(), V::String(get("evidence")));
                map.insert("title".to_string(), V::String(get("title")));
                for key in ["tested", "untested", "decisions", "models"] {
                    map.insert(key.to_string(), list(key));
                }
                if obj.get("cost_usd").is_some() {
                    map.insert(
                        "cost_usd".to_string(),
                        obj.get("cost_usd").cloned().unwrap_or(V::Null),
                    );
                }
            }
        };

        let cfg = self.cfg_snapshot();
        let make_pr = |title: String, unfinished: bool, obj: Option<&V>| -> (String, String) {
            let (summary, plan, tested, untested, decisions, models, cost) = match obj {
                Some(o) => (
                    s(o, "summary"),
                    s(o, "plan"),
                    string_list(o, "tested"),
                    string_list(o, "untested"),
                    string_list(o, "decisions"),
                    string_list(o, "models"),
                    o.get("cost_usd").cloned().unwrap_or(V::Null),
                ),
                None => (
                    String::new(),
                    String::new(),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    V::Null,
                ),
            };
            let summary = if summary.is_empty() {
                "Changes produced by the agent run.".to_string()
            } else {
                summary
            };
            let mut model_parts: Vec<String> = models.clone();
            for m in [&cfg.planner_model, &cfg.implementer_model] {
                if !m.is_empty() && !model_parts.iter().any(|p| p.eq_ignore_ascii_case(m)) {
                    model_parts.push(m.clone());
                }
            }
            let models_line = model_parts.join(", ");
            let cost_line = match cost.as_f64() {
                Some(v) => format!("${v:.2}"),
                None => "unknown".to_string(),
            };
            let list_block = |items: &[String]| -> String {
                if items.is_empty() {
                    "- Nothing recorded.".to_string()
                } else {
                    items
                        .iter()
                        .map(|i| format!("- {i}"))
                        .collect::<Vec<String>>()
                        .join("\n")
                }
            };
            let mut body = String::new();
            if unfinished {
                body.push_str("This pull request is unfinished because the agent run ended unexpectedly with changes.\n\n");
            }
            body.push_str(&format!(
                "{summary}\n\nTested:\n{}\n\nNot tested:\n{}\n\nDecisions:\n{}\n\nModels: {models_line}\nCost: {cost_line}\n\n<details>\n{plan}\n</details>\n",
                list_block(&tested),
                list_block(&untested),
                list_block(&decisions),
            ));
            let pr_title = if unfinished {
                format!("Unfinished: {title}")
            } else {
                title
            };
            (pr_title, body)
        };

        if !crashed {
            let obj = result_obj.clone().unwrap_or(V::Null);
            match s(&obj, "ending").as_str() {
                "pr" => {
                    let title = s(&obj, "title");
                    let summary = s(&obj, "summary");
                    if title.is_empty() || summary.is_empty() {
                        comment_text =
                            "The agent result was incomplete, so no pull request was created."
                                .to_string();
                    } else {
                        match &effective_verdict {
                            ttf_core::patch::Verdict::Allow(paths) => {
                                status = "pr_open";
                                result_fields(&obj, &mut finish_data);
                                let (pr_title, pr_body) = make_pr(title.clone(), false, Some(&obj));
                                let branch = format!("ttf-{number}-{run}");
                                pr_spec = Some(json!({
                                    "branch": branch,
                                    "base": base,
                                    "patch": filtered,
                                    "paths": paths,
                                    "commit_title": format!("{title} [skip ci]"),
                                    "title": pr_title,
                                    "body": pr_body,
                                }));
                                comment_text =
                                    format!("A pull request was opened for this ticket: {title}");
                            }
                            ttf_core::patch::Verdict::Empty => {
                                comment_text =
                                    "The agent reported a pull request but produced no changes."
                                        .to_string();
                            }
                            ttf_core::patch::Verdict::Refuse(reason) => {
                                comment_text = format!("The patch was refused: {reason}");
                            }
                        }
                    }
                }
                "question" => {
                    let question = s(&obj, "question");
                    let recommendation = s(&obj, "recommendation");
                    if question.is_empty() || recommendation.is_empty() {
                        comment_text =
                            "The agent result was incomplete, so no pull request was created."
                                .to_string();
                    } else {
                        status = "question";
                        result_fields(&obj, &mut finish_data);
                        comment_text = format!("{question}\n\nRecommendation: {recommendation}");
                        if !thread_ts.is_empty() {
                            slack_text =
                                Some(format!("{question}\n\nRecommendation: {recommendation}"));
                        }
                    }
                }
                "no_pr" => {
                    let evidence = s(&obj, "evidence");
                    if evidence.is_empty() {
                        comment_text =
                            "The agent result was incomplete, so no pull request was created."
                                .to_string();
                    } else {
                        status = "no_pr";
                        result_fields(&obj, &mut finish_data);
                        comment_text = format!("No pull request was created. {evidence}");
                    }
                }
                _ => {
                    comment_text =
                        "The agent result was not understood, so no pull request was created."
                            .to_string();
                }
            }
        } else {
            let mut handled_pr = false;
            if !filtered.trim().is_empty() {
                if let ttf_core::patch::Verdict::Allow(paths) = &effective_verdict {
                    let title = result_obj
                        .as_ref()
                        .map(|o| s(o, "title"))
                        .filter(|t| !t.is_empty())
                        .unwrap_or_else(|| format!("Ticket {number} changes"));
                    status = "pr_open";
                    if let Some(obj) = &result_obj {
                        result_fields(obj, &mut finish_data);
                    }
                    if let Some(map) = finish_data.as_object_mut() {
                        map.insert("unfinished".to_string(), V::Bool(true));
                    }
                    let (pr_title, pr_body) = make_pr(title.clone(), true, result_obj.as_ref());
                    let branch = format!("ttf-{number}-{run}");
                    pr_spec = Some(json!({
                        "branch": branch,
                        "base": base,
                        "patch": filtered,
                        "paths": paths,
                        "commit_title": format!("{title} [skip ci]"),
                        "title": pr_title,
                        "body": pr_body,
                    }));
                    comment_text = "An unfinished pull request was opened with the changes produced before the run ended.".to_string();
                    handled_pr = true;
                }
            }
            if !handled_pr {
                comment_text = if timed_out {
                    "The agent timed out before finishing and produced no usable changes."
                        .to_string()
                } else if s(&envelope, "job_terminal") == "failed" {
                    "The agent job failed before finishing and produced no usable changes."
                        .to_string()
                } else if s(&envelope, "job_terminal") == "complete" {
                    "The agent finished without producing a result, so no changes were produced."
                        .to_string()
                } else if result_obj.is_none() {
                    "The agent result could not be read and no usable changes were produced."
                        .to_string()
                } else {
                    "The agent stopped unexpectedly and produced no usable changes.".to_string()
                };
            }
        }

        if status == "failed" {
            if let Some(map) = finish_data.as_object_mut() {
                map.insert("failure".to_string(), V::String(comment_text.clone()));
            }
            if let Some(obj) = &result_obj {
                result_fields(obj, &mut finish_data);
                if let Some(map) = finish_data.as_object_mut() {
                    map.insert("failure".to_string(), V::String(comment_text.clone()));
                }
            }
        }
        if let Some(map) = finish_data.as_object_mut() {
            if !thread_ts.is_empty() {
                map.insert("thread_ts".to_string(), V::String(thread_ts.clone()));
            }
            if !s(data, "ticket_url").is_empty() {
                map.insert("ticket_url".to_string(), V::String(s(data, "ticket_url")));
            }
        }

        if pr_spec.is_some() && !self.run_still_live(number, run).await {
            let _ = self.outside.delete(job).await;
            return;
        }
        let pr_key = format!("pr:{number}:{run}");
        if let Some(spec) = &pr_spec {
            let mut payload = json!({"kind": "create_pr", "number": number, "run": run});
            if let (Some(dst), Some(src)) = (payload.as_object_mut(), spec.as_object()) {
                for (k, v) in src {
                    dst.insert(k.clone(), v.clone());
                }
            }
            let _ = self.store.reserve(&pr_key, payload.clone()).await;
            match self.create_pr(&pr_key, &payload).await {
                Ok(receipt) if receipt.get("number").and_then(|v| v.as_i64()).unwrap_or(0) > 0 => {
                    if let Some(map) = finish_data.as_object_mut() {
                        map.insert(
                            "pr_number".to_string(),
                            receipt.get("number").cloned().unwrap_or(V::Null),
                        );
                        map.insert("pr_url".to_string(), V::String(s(&receipt, "url")));
                        map.insert("pr_head".to_string(), V::String(s(&receipt, "head")));
                        map.insert("branch".to_string(), V::String(s(spec, "branch")));
                    }
                }
                Ok(_) => {
                    let error = "GitHub did not return a pull request number".to_string();
                    eprintln!("error: {error}");
                    let failure = format!("The pull request could not be created: {error}");
                    status = "failed";
                    comment_text = failure.clone();
                    if let Some(map) = finish_data.as_object_mut() {
                        map.insert("failure".to_string(), V::String(failure.clone()));
                    }
                }
                Err(error) => {
                    eprintln!("error: {error}");
                    let failure = format!("The pull request could not be created: {error}");
                    status = "failed";
                    comment_text = failure.clone();
                    if let Some(map) = finish_data.as_object_mut() {
                        map.insert("failure".to_string(), V::String(failure.clone()));
                    }
                }
            }
        }
        let comment_key = format!("comment:{number}:{run}");
        let _ = self
            .store
            .reserve(
                &comment_key,
                json!({"kind": "bot_comment", "number": number, "run": run, "text": comment_text}),
            )
            .await;
        if let Some(text) = &slack_text {
            let _ = self
                .store
                .reserve(
                    &format!("slackpost:{number}:{run}"),
                    json!({"kind": "slack_post", "number": number, "run": run, "thread_ts": thread_ts, "text": text}),
                )
                .await;
        }

        let finish_text = match status {
            "pr_open" => "Pull request opened.",
            "question" => "Question asked.",
            "no_pr" => "No pull request was created.",
            _ => "Run failed.",
        };
        let finished = self
            .store
            .advance(
                number,
                run,
                &format!("finish:{number}:{run}"),
                json!({"op": "finish", "status": status, "text": finish_text, "data": finish_data}),
            )
            .await;
        match finished {
            Ok(true) => {}
            Ok(false) => {
                self.mark_done(&format!("finished:{number}:{run}")).await;
                tracing::info!("late completion ignored for ticket {number} run {run}");
                return;
            }
            Err(error) => {
                tracing::warn!("finish save failed: {error}");
                return;
            }
        }
        self.mark_done(&format!("finished:{number}:{run}")).await;

        let _ = self
            .publish_bot_comment(
                &comment_key,
                &json!({"kind": "bot_comment", "number": number, "run": run, "text": comment_text}),
            )
            .await;
        if let Some(text) = &slack_text {
            let _ = self
                .publish_slack_post(
                    &format!("slackpost:{number}:{run}"),
                    &json!({"kind": "slack_post", "number": number, "run": run, "thread_ts": thread_ts, "text": text}),
                )
                .await;
        }
    }

    async fn process_ci(&self, st: &PollState) {
        let pending = match self.store.pending().await {
            Ok(p) => p,
            Err(_) => return,
        };
        for entry in &pending {
            if s(entry, "kind") != "ticket" || s(entry, "ci") != "requested" {
                continue;
            }
            let n = entry.get("number").and_then(|v| v.as_i64()).unwrap_or(0);
            let run = entry.get("run").and_then(|v| v.as_i64()).unwrap_or(0);
            let data = entry.get("data").cloned().unwrap_or(V::Null);
            let pr_number = data.get("pr_number").and_then(|v| v.as_i64()).unwrap_or(0);
            let branch = s(&data, "branch");
            let head = s(&data, "pr_head");
            if n <= 0 || run <= 0 || pr_number <= 0 || branch.is_empty() || head.is_empty() {
                continue;
            }
            if let Some(bound) = data.get("ci_pr_number").and_then(|v| v.as_i64()) {
                if bound != 0 && bound != pr_number {
                    continue;
                }
            }
            let bound_head = s(&data, "ci_pr_head");
            if !bound_head.is_empty() && bound_head != head {
                continue;
            }
            let open = st
                .pulls
                .get(&pr_number)
                .is_some_and(|p| s(p, "state") == "open");
            if !open {
                continue;
            }
            let title = s(&data, "pr_title")
                .replace("[skip ci]", "")
                .trim()
                .to_string();
            let title = if title.is_empty() {
                "Ticket changes".to_string()
            } else {
                title
            };
            match self.ci_enable(&branch, &head, &title).await {
                Ok(()) => {
                    let _ = self
                        .store
                        .advance(
                            n,
                            run,
                            &format!("ciallow:{n}:{pr_number}:{head}"),
                            json!({"op": "ci_allowed", "pr_number": pr_number, "pr_head": head}),
                        )
                        .await;
                }
                Err(error) => tracing::warn!("ci allowance failed: {error}"),
            }
        }
    }

    async fn git_token_env(&self) -> Vec<(String, String)> {
        let cfg = self.cfg_snapshot();
        let parts: Vec<&str> = cfg.token_cmd.split_whitespace().collect();
        let mut env: Vec<(String, String)> = vec![
            ("GIT_CONFIG_NOSYSTEM".to_string(), "1".to_string()),
            ("GIT_TERMINAL_PROMPT".to_string(), "0".to_string()),
            ("GIT_ASKPASS".to_string(), "true".to_string()),
        ];
        if parts.is_empty() {
            return env;
        }
        let output = Command::new(parts[0]).args(&parts[1..]).output().await;
        if let Ok(out) = output {
            if out.status.success() {
                let token = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !token.is_empty() {
                    let basic = base64::engine::general_purpose::STANDARD
                        .encode(format!("x-access-token:{token}"));
                    env.push(("GIT_CONFIG_COUNT".to_string(), "2".to_string()));
                    env.push((
                        "GIT_CONFIG_KEY_0".to_string(),
                        "http.extraHeader".to_string(),
                    ));
                    env.push((
                        "GIT_CONFIG_VALUE_0".to_string(),
                        format!("Authorization: Basic {basic}"),
                    ));
                    env.push((
                        "GIT_CONFIG_KEY_1".to_string(),
                        "credential.helper".to_string(),
                    ));
                    env.push(("GIT_CONFIG_VALUE_1".to_string(), String::new()));
                }
            }
        }
        env
    }

    async fn git_run(
        &self,
        dir: &std::path::Path,
        args: &[&str],
        env: &[(String, String)],
    ) -> Result<String, String> {
        let output = {
            let mut cmd = Command::new("git");
            cmd.current_dir(dir)
                .arg("-c")
                .arg("core.hooksPath=/dev/null");
            for arg in args {
                cmd.arg(arg);
            }
            for (k, v) in env {
                cmd.env(k, v);
            }
            cmd.output().await
        }
        .map_err(|_| "git command failed to start".to_string())?;
        if !output.status.success() {
            return Err("git command failed".to_string());
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    async fn ci_enable(&self, branch: &str, head: &str, title: &str) -> Result<(), String> {
        let unique = format!(
            "ttf-ci-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).map_err(|_| "ci work directory failed".to_string())?;
        let result = self.ci_enable_in(&dir, branch, head, title).await;
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    async fn ci_enable_in(
        &self,
        dir: &std::path::Path,
        branch: &str,
        head: &str,
        title: &str,
    ) -> Result<(), String> {
        let env = self.git_token_env().await;
        let cfg = self.cfg_snapshot();
        let remote = format!("{}/{}.git", cfg.git_url.trim_end_matches('/'), cfg.repo);
        self.git_run(dir, &["init", "--quiet"], &env).await?;
        self.git_run(dir, &["remote", "add", "origin", &remote], &env)
            .await?;
        self.git_run(
            dir,
            &[
                "fetch",
                "--quiet",
                "origin",
                &format!("refs/heads/{branch}:refs/remotes/origin/{branch}"),
            ],
            &env,
        )
        .await?;
        if self
            .git_run(
                dir,
                &["checkout", "--quiet", "--detach", "FETCH_HEAD"],
                &env,
            )
            .await
            .is_err()
        {
            let fallback = format!("refs/remotes/origin/{branch}");
            self.git_run(dir, &["checkout", "--quiet", "--detach", &fallback], &env)
                .await?;
        }
        let current = self.git_run(dir, &["rev-parse", "HEAD"], &env).await?;
        if current != head {
            return Err("pull head changed since the request".to_string());
        }
        self.git_run(
            dir,
            &[
                "-c",
                &format!("user.name={}", cfg.bot),
                "-c",
                "user.email=tiny-factory@users.noreply.github.com",
                "commit",
                "--quiet",
                "--no-verify",
                "--allow-empty",
                "-m",
                title,
            ],
            &env,
        )
        .await?;
        self.git_run(
            dir,
            &[
                "push",
                "--quiet",
                "--no-verify",
                "origin",
                &format!("HEAD:refs/heads/{branch}"),
            ],
            &env,
        )
        .await?;
        Ok(())
    }
}

fn string_list(obj: &V, key: &str) -> Vec<String> {
    arr(obj, key)
        .iter()
        .filter_map(|v| v.as_str().map(|x| x.to_string()))
        .collect()
}

fn fnv1a(kind: &str, text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in kind.bytes().chain([0]).chain(text.bytes()) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn filter_generated(patch: &str) -> String {
    if patch.is_empty() {
        return String::new();
    }
    let mut sections: Vec<String> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in patch.split_inclusive('\n') {
        if line.starts_with("diff --git ") && !current.is_empty() {
            sections.push(current.concat());
            current = Vec::new();
        }
        current.push(line);
    }
    if !current.is_empty() {
        sections.push(current.concat());
    }
    sections
        .into_iter()
        .filter(|section| !section_is_generated(section))
        .collect()
}

fn is_generated_path(path: &str) -> bool {
    let path = path.trim().trim_matches('"');
    let path = path
        .strip_prefix("b/")
        .or_else(|| path.strip_prefix("a/"))
        .unwrap_or(path);
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".pyc") || lower.ends_with(".pyo") {
        return true;
    }
    path.split('/')
        .any(|part| part == "__pycache__" || part == "node_modules")
}

fn section_is_generated(section: &str) -> bool {
    for line in section.lines() {
        if let Some(p) = line.strip_prefix("+++ ") {
            if is_generated_path(p.trim()) {
                return true;
            }
        }
        if let Some(p) = line.strip_prefix("rename to ") {
            if is_generated_path(p.trim()) {
                return true;
            }
        }
        if let Some(p) = line.strip_prefix("copy to ") {
            if is_generated_path(p.trim()) {
                return true;
            }
        }
        if let Some(rest) = line.strip_prefix("diff --git ") {
            if let Some(pos) = rest.rfind(" b/") {
                if is_generated_path(&rest[pos + 3..]) {
                    return true;
                }
            }
            if let Some(pos) = rest.rfind(" \"b/") {
                if is_generated_path(&rest[pos + 4..]) {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    #[test]
    fn usage_names_all_subcommands() {
        for word in ["work", "web", "hash-password"] {
            assert!(super::USAGE.contains(word));
        }
    }

    #[test]
    fn generated_paths_are_filtered() {
        let patch = "diff --git a/src/fresh.py b/src/fresh.py\nnew file mode 100644\n--- /dev/null\n+++ b/src/fresh.py\n@@ -0,0 +1 @@\n+added\n\ndiff --git a/__pycache__/x.pyc b/__pycache__/x.pyc\nnew file mode 100644\n--- /dev/null\n+++ b/__pycache__/x.pyc\n@@ -0,0 +1 @@\n+x\n";
        let filtered = super::filter_generated(patch);
        assert!(filtered.contains("src/fresh.py"));
        assert!(!filtered.contains("__pycache__"));
    }

    #[test]
    fn binary_generated_sections_are_filtered() {
        let patch = "diff --git a/src/fresh.py b/src/fresh.py\nnew file mode 100644\n--- /dev/null\n+++ b/src/fresh.py\n@@ -0,0 +1 @@\n+added\n\ndiff --git a/__pycache__/x.pyc b/__pycache__/x.pyc\nindex 1234567..89abcde 100644\nGIT binary patch\nliteral 7\nOcmZQzWMcXMZzcc*xdNU5\n\n";
        let filtered = super::filter_generated(patch);
        assert!(filtered.contains("src/fresh.py"));
        assert!(!filtered.contains("__pycache__"));
        assert!(!filtered.contains("GIT binary patch"));
    }

    #[test]
    fn line_digest_is_stable_and_content_bound() {
        assert_eq!(super::fnv1a("read", "alpha"), super::fnv1a("read", "alpha"));
        assert_ne!(super::fnv1a("read", "alpha"), super::fnv1a("edit", "alpha"));
        assert_ne!(super::fnv1a("read", "alpha"), super::fnv1a("read", "beta"));
    }

    #[test]
    fn static_dir_resolves_to_existing_assets() {
        if std::env::var("STATIC_DIR").is_ok_and(|v| !v.trim().is_empty()) {
            return;
        }
        let dir = super::resolve_static_dir();
        assert!(dir.is_dir(), "static dir {dir:?} should exist");
        assert!(dir.join("login.html").is_file());
        assert!(dir.join("app.html").is_file());
    }

    #[test]
    fn branch_ticket_parses_run_branch() {
        assert_eq!(super::branch_ticket("ttf-41-2"), Some(41));
        assert_eq!(super::branch_ticket("main"), None);
    }
}
