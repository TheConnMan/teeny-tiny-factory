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
    AgentResult, Cluster, Engine, CodeHost, TicketTracker, Gate, Issue as CoreIssue, JobStatus, LabelEvent,
    Person, PortResult, PrState as CorePrState, PublishOutcome as CorePublish, PullRequest,
    Settings, SettingsInput, Task, Workspace,
};
use tf_gate::Ledger;
use tf_web::{Backend, Event, Login, PasswordLogin, Role, UserError, Web};

#[cfg(target_os = "linux")]
const O_NOFOLLOW: i32 = 0o400000;
#[cfg(not(target_os = "linux"))]
const O_NOFOLLOW: i32 = 0;
const MAX_RESULT_BYTES: u64 = 1_048_576;

mod backend;
mod github;
mod github_auth;
mod runtime;
mod webhook;

use backend::BackendAdapter;
use github::ForgeAdapter;
#[cfg(test)]
use github::ForgeCfg;
use runtime::{ClusterAdapter, GateAdapter, WorkspaceAdapter};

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

#[derive(Clone, Debug)]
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
    run_retention_secs: i64,
    web_port: u16,
    gate_port: u16,
    proxy_port: u16,
}

impl Config {
    fn from_env() -> Result<Self, String> {
        let (owner, name) = match (env(&["TF_REPO_OWNER", "TF_GITHUB_OWNER"]), env(&["TF_REPO_NAME", "TF_GITHUB_REPO"])) {
            (Some(owner), Some(name)) => (owner, name),
            (None, None) => match env(&["TF_REPO"]).and_then(|v| v.split_once('/').map(|(o, n)| (o.trim().to_string(), n.trim().to_string()))) {
                Some((owner, name)) if !owner.is_empty() && !name.is_empty() => (owner, name),
                _ => return Err("Set TF_REPO_OWNER and TF_REPO_NAME (or TF_REPO as owner/name) before starting the factory.".into()),
            },
            _ => return Err("Set both TF_REPO_OWNER and TF_REPO_NAME before starting the factory.".into()),
        };
        let allowed: Vec<String> = env(&["TF_ALLOWED_LOGINS"])
            .map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
            .unwrap_or_default();
        if allowed.is_empty() {
            return Err("Set TF_ALLOWED_LOGINS with at least one allowed GitHub login before starting the factory.".into());
        }
        let repo = format!("{owner}/{name}");
        let namespace = env(&["POD_NAMESPACE", "NAMESPACE"]).unwrap_or_else(|| {
            std::fs::read_to_string("/var/run/secrets/kubernetes.io/serviceaccount/namespace")
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "default".to_string())
        });
        Ok(Config {
            data_dir: PathBuf::from(env_or(&["TF_DATA_DIR", "DATA_DIR"], "/data")),
            secrets_dir: PathBuf::from(env_or(&["TF_SECRETS_DIR"], "/secrets")),
            scripted: env_bool(&["SCRIPTED", "TF_SCRIPTED"]),
            repo,
            label: env_or(&["TF_LABEL"], "teeny-tiny"),
            planner_model: env_or(
                &["TF_PLANNER_MODEL"],
                "go-deepseek-v4.1-flash",
            ),
            implementer_model: env_or(
                &["TF_IMPLEMENTER_MODEL"],
                "go-deepseek-v4.1-flash",
            ),
            spend_limit_usd: parse(&["TF_SPEND_LIMIT_USD"], 5.0),
            max_concurrent: parse(&["TF_MAX_CONCURRENT"], 3).max(1),
            allowed,
            channel: env_or(&["TF_CHANNEL"], ""),
            gate_ip: env_or(
                &["TF_GATE_IP", "GATE_IP", "FACTORY_SERVICE_HOST"],
                "127.0.0.1",
            ),
            namespace,
            agent_image: env_or(&["TF_AGENT_IMAGE", "AGENT_IMAGE"], "factory:latest"),
            poll_secs: parse(&["TF_POLL_SECS"], 15).max(1),
            run_retention_secs: parse(&["TF_RUN_RETENTION_SECS"], 600).max(0),
            web_port: parse(&["TF_WEB_PORT", "WEB_PORT"], 8080),
            gate_port: parse(&["TF_GATE_PORT", "GATE_PORT"], 8081),
            proxy_port: parse(&["TF_PROXY_PORT", "PROXY_PORT"], 8082),
        })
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
            update_prs: "when_needed".into(),
            base_branch: String::new(),
            auto_ci: false,
        }
    }
}

fn rfc3339_to_epoch(s: &str) -> Option<i64> {
    let (date, time) = s.split_once('T')?;
    let mut dparts = date.split('-');
    let year: i64 = dparts.next()?.parse().ok()?;
    let month: u32 = dparts.next()?.parse().ok()?;
    let day: u32 = dparts.next()?.parse().ok()?;
    // Days since Unix epoch for a civil date (Howard Hinnant's algorithm).
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u32;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe as i64 - 719468;
    let t = time.trim_end_matches('Z');
    let (hms, frac) = match t.split_once('.') {
        Some((h, f)) => (h, f),
        None => (t, ""),
    };
    let offset: i64 = if let Some(sign) = hms.find(['+', '-']) {
        let (base, off) = hms.split_at(sign);
        let digits: String = off.chars().filter(|c| c.is_ascii_digit()).collect();
        let hours: i64 = digits.get(0..2).and_then(|v| v.parse().ok()).unwrap_or(0);
        let mins: i64 = digits.get(2..4).and_then(|v| v.parse().ok()).unwrap_or(0);
        let total = hours * 3600 + mins * 60;
        let _ = base;
        if off.starts_with('-') { total } else { -total }
    } else {
        0
    };
    let mut it = hms.split(':');
    let h: i64 = it.next()?.parse().ok()?;
    let m: i64 = it.next().unwrap_or("0").parse().unwrap_or(0);
    let sec: i64 = it.next().unwrap_or("0").chars().filter(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0);
    let _ = frac;
    Some(days * 86400 + h * 3600 + m * 60 + sec + offset)
}

fn extract_marker(body: &str) -> Option<String> {
    let start = body.find("<!-- tf:")?;
    let rest = &body[start..];
    let end = rest.find("-->")?;
    Some(rest[..end + 3].to_string())
}

fn password_accounts(
    admin: Option<(String, String)>,
    team: &str,
) -> Result<(PasswordLogin, HashMap<String, Role>), &'static str> {
    let mut users = HashMap::new();
    let mut roles = HashMap::new();
    if let Some((name, pass)) = admin {
        roles.insert(name.clone(), Role::Admin);
        users.insert(name, pass);
    }
    for line in team.lines().filter(|l| !l.trim().is_empty()) {
        let mut fields = line.splitn(3, ':');
        let name = fields.next().unwrap().trim();
        let role = match fields.next() {
            Some("admin") => Role::Admin,
            Some("member") => Role::Member,
            Some("viewer") => Role::Viewer,
            _ => return Err("invalid team role"),
        };
        let pass = fields.next().unwrap_or_default();
        if name.is_empty() || pass.trim().is_empty() || roles.keys().any(|u| u.eq_ignore_ascii_case(name)) {
            return Err("missing or duplicate team credentials");
        }
        roles.insert(name.to_owned(), role);
        users.insert(name.to_owned(), pass.to_owned());
    }
    Ok((PasswordLogin::new(users), roles))
}

fn login_from_config(
    cfg: &Config,
    oauth: Option<Arc<github_auth::OAuthRuntime>>,
) -> (Arc<dyn Login>, HashMap<String, Role>) {
    let admin = env(&["TF_ADMIN_USER"]).zip(env(&["TF_ADMIN_PASSWORD"])).or_else(|| {
        let raw = read_secret(&cfg.secrets_dir, "admin-login")?;
        let (user, pass) = raw.lines().next()?.split_once(':')?;
        (!user.trim().is_empty() && !pass.trim().is_empty())
            .then(|| (user.trim().to_owned(), pass.trim().to_owned()))
    });
    let team = read_secret(&cfg.secrets_dir, "team-logins").unwrap_or_default();
    let (password, roles) = password_accounts(admin, &team).unwrap_or_else(|reason| {
        eprintln!("factory: {reason}");
        std::process::exit(1)
    });
    if oauth.is_none() && password.is_empty() {
        eprintln!("factory: no login configured");
    }
    (Arc::new(github_auth::GitHubLogin::new(password, oauth)), roles)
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


fn check_git_version() -> Result<(), String> {
    let out = std::process::Command::new("git")
        .args(["--version"])
        .output()
        .map_err(|e| format!("git is required but could not be run: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let version = text
        .split_whitespace()
        .find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .unwrap_or("");
    let mut parts = version.split('.');
    let major: u32 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let minor: u32 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    if (major, minor) < (2, 40) {
        return Err(format!(
            "git 2.40 or newer is required (found {version}); refusing to start"
        ));
    }
    Ok(())
}

fn reserve_workspaces(store: &tf_core::Store, data: &Path) -> Result<(), Box<dyn std::error::Error>> {
    // Leave room for a burst of allocations between successive database restores.
    let elapsed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    let mut floor = elapsed.as_micros() as u64;
    for root in ["runs", "git"] {
        let entries = match std::fs::read_dir(data.join(root)) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        for entry in entries {
            if let Ok(id) = entry?.file_name().to_string_lossy().parse::<u64>() {
                floor = floor.max(id);
            }
        }
    }
    store.reserve_run_ids(floor)?;
    Ok(())
}

fn listen_address() -> &'static str {
    if std::env::var_os("KUBERNETES_SERVICE_HOST").is_some() { "0.0.0.0" } else { "127.0.0.1" }
}

// All copies must see the same local filesystem and kernel locks. A standby
// never opens SQLite, handles traffic or starts an agent before taking the lock.
async fn claim_writer(path: &Path, port: u16) -> std::io::Result<tf_core::store::WriterClaim> {
    if let Some(claim) = tf_core::Store::try_claim_writer(path)? {
        return Ok(claim);
    }
    eprintln!("factory: standing by for the current writer");
    let listener = tokio::net::TcpListener::bind((listen_address(), port)).await?;
    let standby = axum::Router::new().fallback(|| async {
        (axum::http::StatusCode::SERVICE_UNAVAILABLE, "Standby")
    });
    let server = axum::serve(listener, standby).into_future();
    tokio::pin!(server);
    loop {
        tokio::select! {
            result = &mut server => {
                result?;
                return Err(std::io::Error::other("standby listener stopped"));
            }
            _ = sleep(Duration::from_millis(500)) => {
                if let Some(claim) = tf_core::Store::try_claim_writer(path)? {
                    return Ok(claim);
                }
            }
        }
    }
}

#[tokio::main(flavor = "multi_thread")]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("agent") {
        let code = tf_agent::run().await;
        std::process::exit(code);
    }

    if let Err(e) = check_git_version() {
        eprintln!("factory: {e}");
        std::process::exit(1);
    }

    let cfg = match Config::from_env() {
        Ok(cfg) => cfg,
        Err(e) => {
            eprintln!("factory: {e}");
            let port = parse(&["TF_WEB_PORT", "WEB_PORT"], 8080u16);
            let listener = match tokio::net::TcpListener::bind((listen_address(), port)).await {
                Ok(l) => l,
                Err(bind_err) => {
                    eprintln!("factory: web bind failed: {bind_err}");
                    return;
                }
            };
            let body = e.clone();
            let app = axum::Router::new().fallback(move || {
                let body = body.clone();
                async move {
                    (
                        axum::http::StatusCode::SERVICE_UNAVAILABLE,
                        [(axum::http::header::CONTENT_TYPE, "text/plain; charset=utf-8")],
                        body,
                    )
                }
            });
            eprintln!("factory: configuration error; serving the error page without polling");
            let _ = axum::serve(listener, app).await;
            return;
        }
    };
    let _ = std::fs::create_dir_all(&cfg.data_dir);

    let db_path = cfg.data_dir.join("factory.db");
    let claim = match claim_writer(&db_path, cfg.web_port).await {
        Ok(claim) => claim,
        Err(e) => {
            eprintln!("factory: cannot claim database ownership: {e}");
            std::process::exit(1);
        }
    };
    // Background tasks can outlive main during runtime shutdown. Release only at process exit.
    static WRITER: std::sync::OnceLock<tf_core::store::WriterClaim> = std::sync::OnceLock::new();
    WRITER.set(claim).expect("writer already initialized");
    let store = match tf_core::Store::open(&db_path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("factory: could not open store: {e}");
            std::process::exit(1);
        }
    };
    if let Err(e) = reserve_workspaces(&store, &cfg.data_dir) {
        eprintln!("factory: cannot reserve prior run identities: {e}");
        std::process::exit(1);
    }
    if store.get_settings().repo.trim().is_empty() {
        let _ = store.save_settings(&cfg.settings());
    }

    let oauth = github_auth::oauth_runtime(&cfg);
    let forge = Arc::new(ForgeAdapter::new(cfg.clone(), oauth.clone()));
    let ledger: Arc<dyn Ledger> = match tf_gate::SqliteLedger::open(
        &cfg.data_dir.join("gate.db").to_string_lossy(),
    ) {
        Ok(l) => Arc::new(l),
        Err(e) => {
            eprintln!("factory: cannot open the spend ledger: {e}");
            std::process::exit(1);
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
        Engine::new(store, forge.clone(), forge.clone(), cluster, gate, workspace)
            .with_data_dir(cfg.data_dir.clone())
            .with_cleanup_delay(cfg.run_retention_secs)
            .with_agent_urls(cfg.gate_url(), cfg.proxy_url(), cfg.scripted),
    );

    let stop = Arc::new(Notify::new());
    let engine_tick = engine.clone();
    let wake = Arc::new(Notify::new());
    let hooks = read_secret(&cfg.secrets_dir, "webhook-secret")
        .filter(|secret| !secret.is_empty())
        .map(|secret| webhook::route(secret, cfg.repo.clone(), wake.clone()));
    let poll = Duration::from_secs(if hooks.is_some() { cfg.poll_secs.max(300) } else { cfg.poll_secs });
    let stop_tick = stop.clone();
    let tick_task = tokio::spawn(async move {
        loop {
            if let Err(e) = engine_tick.tick().await {
                eprintln!("factory: tick error: {e}");
            }
            tokio::select! {
                _ = stop_tick.notified() => break,
                _ = sleep(poll) => {}
                _ = wake.notified() => sleep(Duration::from_secs(2)).await,
            }
        }
    });
    let engine_fast = engine.clone();
    let stop_fast = stop.clone();
    let fast_task = tokio::spawn(async move {
        loop {
            if let Err(e) = engine_fast.tick_fast().await {
                eprintln!("factory: fast tick error: {e}");
            }
            tokio::select! {
                _ = stop_fast.notified() => break,
                _ = sleep(Duration::from_secs(1)) => {}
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
    let (login, roles) = login_from_config(&cfg, oauth);
    let web = Web::new(backend, login)
        .password_roles(roles)
        .origins(origins)
        .session_file(cfg.data_dir.join("sessions.json"));
    let mut router = web.into_router();
    if let Some(hooks) = hooks {
        router = router.merge(hooks);
    }
    let stop_web = stop.clone();
    let web_task = tokio::spawn(async move {
        let listener = match tokio::net::TcpListener::bind((listen_address(), cfg.web_port)).await {
            Ok(l) => l,
            Err(e) => {
                eprintln!("factory: web bind failed: {e}");
                return;
            }
        };
        let shutdown = async move {
            stop_web.notified().await;
        };
        if let Err(e) = axum::serve(listener, router)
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
        match tokio::net::TcpListener::bind((listen_address(), gate_port)).await {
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
        match tokio::net::TcpListener::bind((listen_address(), proxy_port)).await {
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
    fast_task.abort();
    gate_task.abort();
    proxy_task.abort();
}


#[cfg(test)]
pub(crate) static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests;

#[cfg(test)]
mod restart_tests;

#[cfg(test)]
mod talk_tests;
