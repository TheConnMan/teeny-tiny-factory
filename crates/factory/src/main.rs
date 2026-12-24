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

mod github_auth;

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

struct ForgeCfg {
    api: String,
    git_base: Option<String>,
    owner: String,
    name: String,
    app_id: u64,
    pem: String,
    bot_login: Option<String>,
}

struct ForgeAdapter {
    cfg: Option<ForgeCfg>,
    current: Mutex<Option<(String, Arc<tf_github::GitHub>)>>,
    oauth: Option<Arc<github_auth::OAuthRuntime>>,
}

impl ForgeAdapter {
    fn new(cfg: Config, oauth: Option<Arc<github_auth::OAuthRuntime>>) -> Self {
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
                git_base: env(&["TF_GIT_BASE", "TF_GITHUB_GIT_BASE"]),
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
        Self { cfg, current: Mutex::new(None), oauth }
    }

    fn gh(&self, label: &str) -> PortResult<Arc<tf_github::GitHub>> {
        let cfg = self.cfg.as_ref().ok_or("GitHub is not configured.")?;
        let mut cur = self.current.lock().unwrap();
        if let Some((l, gh)) = cur.as_ref() {
            if l == label {
                return Ok(gh.clone());
            }
        }
        let mut gh = tf_github::GitHub::new(&cfg.api, &cfg.owner, &cfg.name, label, cfg.app_id, &cfg.pem)
            .map_err(|e| e.to_string())?;
        if let Some(base) = &cfg.git_base {
            gh = gh.with_git_base(base.clone());
        }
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
        let bot_login = self.cfg.as_ref().and_then(|c| c.bot_login.clone());
        Ok(cs
            .into_iter()
            .map(|c| tf_core::Comment {
                id: c.id,
                is_bot: c.is_bot
                    || bot_login
                        .as_deref()
                        .is_some_and(|b| c.author.eq_ignore_ascii_case(b)),
                author: c.author,
                body: c.body,
                created_at: c.created_at,
                url: c.url,
            })
            .collect())
    }

    async fn find_comment(&self, number: u64, marker: &str) -> PortResult<Option<tf_core::Comment>> {
        let all = self.comments(number).await?;
        let mut bot_login = self.cfg.as_ref().and_then(|c| c.bot_login.clone());
        if bot_login.is_none() {
            if let Ok(gh) = self.gh(&self.configured_label()) {
                bot_login = gh.own_login().await.ok();
            }
        }
        Ok(all.into_iter().find(|c| {
            if !c.body.contains(marker) {
                return false;
            }
            match &bot_login {
                Some(login) if !login.is_empty() => c.author.eq_ignore_ascii_case(login),
                _ => false,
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

    async fn post_comment_as(
        &self,
        number: u64,
        body: &str,
        login: &str,
    ) -> PortResult<Option<tf_core::Comment>> {
        let Some(oauth) = self.oauth.as_ref() else {
            return Ok(None);
        };
        match oauth.post_comment_as(login, number, body).await? {
            None => Ok(None),
            Some(c) => Ok(Some(tf_core::Comment {
                id: c.id,
                author: c.author,
                is_bot: c.is_bot,
                body: c.body,
                created_at: c.created_at,
                url: c.url,
            })),
        }
    }

    async fn checkout(&self, repo_dir: &Path, git_dir: &Path) -> PortResult<String> {
        let done = repo_dir
            .parent()
            .map(|p| p.join("checkout.done").exists())
            .unwrap_or(true);
        if done && dir_nonempty(repo_dir) {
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

    async fn pr_details(&self, number: u64) -> PortResult<tf_core::PullRequestDetails> {
        let gh = self.gh(&self.configured_label())?;
        let p = gh.pr_details(number).await.map_err(|e| e.to_string())?;
        Ok(tf_core::PullRequestDetails {
            number: p.number,
            url: p.url,
            state: map_pr_state(p.state),
            head_sha: p.head_sha,
            mergeable: p.mergeable,
            merge_state: p.merge_state,
            base_ref: p.base_ref,
            head_ref: p.head_ref,
            additions: p.additions,
            deletions: p.deletions,
        })
    }

    async fn merge_pr(
        &self,
        number: u64,
        sha: &str,
        branch: &str,
        title: &str,
        message: &str,
    ) -> PortResult<tf_core::MergeOutcome> {
        let gh = self.gh(&self.configured_label())?;
        let out = gh
            .merge_pr(number, sha, branch, title, message)
            .await
            .map_err(|e| e.to_string())?;
        Ok(match out {
            tf_github::MergeOutcome::Merged => tf_core::MergeOutcome::Merged,
            tf_github::MergeOutcome::AlreadyMerged => tf_core::MergeOutcome::AlreadyMerged,
        })
    }

    async fn ci_info(
        &self,
        number: u64,
        branch: &str,
        head_sha: &str,
        pr_url: &str,
    ) -> PortResult<tf_core::CiInfo> {
        let gh = self.gh(&self.configured_label())?;
        let info = gh
            .ci_info(number, branch, head_sha, pr_url)
            .await
            .map_err(|e| e.to_string())?;
        Ok(tf_core::CiInfo {
            has_workflows: info.has_workflows,
            state: info.state,
            url: info.url,
            note: info.note,
            infra: info.infra,
        })
    }

    async fn prepare_conflict(
        &self,
        branch: &str,
        sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
    ) -> PortResult<tf_core::ConflictPrep> {
        let gh = self.gh(&self.configured_label())?;
        let prep = gh
            .prepare_conflict(branch, sha, repo_dir, git_dir)
            .await
            .map_err(|e| e.to_string())?;
        Ok(tf_core::ConflictPrep {
            clean: prep.clean,
            new_sha: prep.new_sha,
            conflict_files: prep.conflict_files,
            default_changes: prep.default_changes,
            default_sha: prep.default_sha,
            up_to_date: prep.up_to_date,
        })
    }

    async fn prepare_update(
        &self,
        branch: &str,
        sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
    ) -> PortResult<tf_core::ConflictPrep> {
        let gh = self.gh(&self.configured_label())?;
        let prep = gh
            .prepare_update(branch, sha, repo_dir, git_dir)
            .await
            .map_err(|e| e.to_string())?;
        Ok(tf_core::ConflictPrep {
            clean: prep.clean,
            new_sha: prep.new_sha,
            conflict_files: prep.conflict_files,
            default_changes: prep.default_changes,
            default_sha: prep.default_sha,
            up_to_date: prep.up_to_date,
        })
    }

    async fn probe_update(
        &self,
        branch: &str,
        sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
    ) -> PortResult<tf_core::ConflictPrep> {
        let gh = self.gh(&self.configured_label())?;
        let prep = gh
            .probe_update(branch, sha, repo_dir, git_dir)
            .await
            .map_err(|e| e.to_string())?;
        Ok(tf_core::ConflictPrep {
            clean: prep.clean,
            new_sha: prep.new_sha,
            conflict_files: prep.conflict_files,
            default_changes: prep.default_changes,
            default_sha: prep.default_sha,
            up_to_date: prep.up_to_date,
        })
    }

    async fn merge_default_into_branch(
        &self,
        branch: &str,
        expected_sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
    ) -> PortResult<tf_core::UpdateMerge> {
        let gh = self.gh(&self.configured_label())?;
        let out = gh
            .merge_default_into_branch(branch, expected_sha, repo_dir, git_dir)
            .await
            .map_err(|e| e.to_string())?;
        Ok(tf_core::UpdateMerge {
            clean: out.clean,
            head_sha: out.head_sha,
            new_sha: out.new_sha,
            conflict_files: out.conflict_files,
            default_changes: out.default_changes,
            default_sha: out.default_sha,
        })
    }

    async fn checkout_branch(
        &self,
        branch: &str,
        expected_sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
    ) -> PortResult<String> {
        let gh = self.gh(&self.configured_label())?;
        gh.checkout_branch(branch, expected_sha, repo_dir, git_dir)
            .await
            .map_err(|e| e.to_string())
    }

    async fn branch_diff(
        &self,
        repo_dir: &Path,
        git_dir: &Path,
        base_sha: &str,
        head_sha: &str,
    ) -> PortResult<String> {
        let gh = self.gh(&self.configured_label())?;
        gh.branch_diff(repo_dir, git_dir, base_sha, head_sha)
            .await
            .map_err(|e| e.to_string())
    }

    async fn pr_has_diff(
        &self,
        branch: &str,
        head_sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
    ) -> PortResult<bool> {
        let gh = self.gh(&self.configured_label())?;
        gh.pr_has_diff(branch, head_sha, repo_dir, git_dir)
            .await
            .map_err(|e| e.to_string())
    }

    async fn repair_lost_changes(
        &self,
        branch: &str,
        head_sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
        auto_ci: bool,
    ) -> PortResult<tf_core::RepairOutcome> {
        let gh = self.gh(&self.configured_label())?;
        Ok(match gh
            .repair_lost_changes(branch, head_sha, repo_dir, git_dir, auto_ci)
            .await
            .map_err(|e| e.to_string())?
        {
            tf_github::RepairOutcome::Fine => tf_core::RepairOutcome::Fine,
            tf_github::RepairOutcome::Restored {
                new_sha,
                conflict,
                conflict_files,
                default_sha,
                restored_base,
                merge_base,
            } => tf_core::RepairOutcome::Restored {
                new_sha,
                conflict,
                conflict_files,
                default_sha,
                restored_base,
                merge_base,
            },
        })
    }

    async fn prepare_repair_conflict(
        &self,
        branch: &str,
        sha: &str,
        restored_sha: &str,
        default_sha: &str,
        merge_base: &str,
        repo_dir: &Path,
        git_dir: &Path,
    ) -> PortResult<tf_core::ConflictPrep> {
        let gh = self.gh(&self.configured_label())?;
        let prep = gh
            .prepare_repair_conflict(
                branch,
                sha,
                restored_sha,
                default_sha,
                merge_base,
                repo_dir,
                git_dir,
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok(tf_core::ConflictPrep {
            clean: prep.clean,
            new_sha: prep.new_sha,
            conflict_files: prep.conflict_files,
            default_changes: prep.default_changes,
            default_sha: prep.default_sha,
            up_to_date: prep.up_to_date,
        })
    }

    async fn finish_repair_conflict_ci(
        &self,
        branch: &str,
        head_sha: &str,
        restored_sha: &str,
        default_sha: &str,
        merge_base: &str,
        message: &str,
        repo_dir: &Path,
        git_dir: &Path,
        auto_ci: bool,
    ) -> PortResult<(tf_core::ConflictFinish, bool)> {
        let gh = self.gh(&self.configured_label())?;
        let (out, skipped) = gh
            .finish_repair_conflict_ci(
                branch,
                head_sha,
                restored_sha,
                default_sha,
                merge_base,
                message,
                repo_dir,
                git_dir,
                auto_ci,
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok((
            tf_core::ConflictFinish {
                new_sha: out.new_sha,
                default_sha: out.default_sha,
                up_to_date: out.up_to_date,
            },
            skipped,
        ))
    }

    async fn publish_branch_update(
        &self,
        repo_dir: &Path,
        git_dir: &Path,
        branch: &str,
        old_sha: &str,
        message: &str,
    ) -> PortResult<CorePublish> {
        let gh = self.gh(&self.configured_label())?;
        let out = gh
            .publish_branch_update(repo_dir, git_dir, branch, old_sha, message)
            .await
            .map_err(|e| e.to_string())?;
        Ok(match out {
            tf_github::PublishOutcome::Pushed { .. } => CorePublish::Pushed,
            tf_github::PublishOutcome::NoChanges => CorePublish::NoChanges,
        })
    }

    async fn publish_ci(
        &self,
        repo_dir: &Path,
        git_dir: &Path,
        branch: &str,
        _base: &str,
        message: &str,
        auto_ci: bool,
    ) -> PortResult<(CorePublish, bool)> {
        let gh = self.gh(&self.configured_label())?;
        let (out, skipped) = gh
            .publish_with_ci(repo_dir, git_dir, branch, message, auto_ci)
            .await
            .map_err(|e| e.to_string())?;
        Ok((
            match out {
                tf_github::PublishOutcome::Pushed { .. } => CorePublish::Pushed,
                tf_github::PublishOutcome::NoChanges => CorePublish::NoChanges,
            },
            skipped,
        ))
    }

    async fn publish_branch_update_ci(
        &self,
        repo_dir: &Path,
        git_dir: &Path,
        branch: &str,
        old_sha: &str,
        message: &str,
        auto_ci: bool,
    ) -> PortResult<(CorePublish, bool)> {
        let gh = self.gh(&self.configured_label())?;
        let (out, skipped) = gh
            .publish_branch_update_with_ci(repo_dir, git_dir, branch, old_sha, message, auto_ci)
            .await
            .map_err(|e| e.to_string())?;
        Ok((
            match out {
                tf_github::PublishOutcome::Pushed { .. } => CorePublish::Pushed,
                tf_github::PublishOutcome::NoChanges => CorePublish::NoChanges,
            },
            skipped,
        ))
    }

    async fn prepare_conflict_ci(
        &self,
        branch: &str,
        sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
        auto_ci: bool,
    ) -> PortResult<(tf_core::ConflictPrep, bool)> {
        let gh = self.gh(&self.configured_label())?;
        let (prep, skipped) = gh
            .prepare_conflict_with_ci(branch, sha, repo_dir, git_dir, auto_ci)
            .await
            .map_err(|e| e.to_string())?;
        Ok((
            tf_core::ConflictPrep {
                clean: prep.clean,
                new_sha: prep.new_sha,
                conflict_files: prep.conflict_files,
                default_changes: prep.default_changes,
                default_sha: prep.default_sha,
                up_to_date: prep.up_to_date,
            },
            skipped,
        ))
    }

    async fn finish_conflict_ci(
        &self,
        branch: &str,
        sha: &str,
        message: &str,
        repo_dir: &Path,
        git_dir: &Path,
        auto_ci: bool,
    ) -> PortResult<(tf_core::ConflictFinish, bool)> {
        let gh = self.gh(&self.configured_label())?;
        let (out, skipped) = gh
            .finish_conflict_with_ci(branch, sha, message, repo_dir, git_dir, auto_ci)
            .await
            .map_err(|e| e.to_string())?;
        Ok((
            tf_core::ConflictFinish {
                new_sha: out.new_sha,
                default_sha: out.default_sha,
                up_to_date: out.up_to_date,
            },
            skipped,
        ))
    }

    async fn merge_default_into_branch_ci(
        &self,
        branch: &str,
        expected_sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
        auto_ci: bool,
    ) -> PortResult<(tf_core::UpdateMerge, bool)> {
        let gh = self.gh(&self.configured_label())?;
        let (out, skipped) = gh
            .merge_default_into_branch_with_ci(branch, expected_sha, repo_dir, git_dir, auto_ci)
            .await
            .map_err(|e| e.to_string())?;
        Ok((
            tf_core::UpdateMerge {
                clean: out.clean,
                head_sha: out.head_sha,
                new_sha: out.new_sha,
                conflict_files: out.conflict_files,
                default_changes: out.default_changes,
                default_sha: out.default_sha,
            },
            skipped,
        ))
    }

    async fn ci_failure(&self, head_sha: &str, branch: &str) -> PortResult<tf_core::CiFailure> {
        let gh = self.gh(&self.configured_label())?;
        let out = gh
            .ci_failure(head_sha, branch)
            .await
            .map_err(|e| e.to_string())?;
        Ok(tf_core::CiFailure {
            failed_jobs: out.failed_jobs,
            logs: out.logs,
            note: out.note,
        })
    }

    async fn ci_base_failures(&self) -> PortResult<Vec<String>> {
        let gh = self.gh(&self.configured_label())?;
        gh.ci_base_failures().await.map_err(|e| e.to_string())
    }

    async fn ci_rerun(&self, head_sha: &str, branch: &str) -> PortResult<()> {
        let gh = self.gh(&self.configured_label())?;
        gh.ci_rerun(head_sha, branch).await.map_err(|e| e.to_string())
    }

    async fn default_head(&self) -> PortResult<String> {
        let gh = self.gh(&self.configured_label())?;
        gh.default_head().await.map_err(|e| e.to_string())
    }

    async fn default_branch(&self) -> PortResult<String> {
        let gh = self.gh(&self.configured_label())?;
        gh.base_branch().await.map_err(|e| e.to_string())
    }

    async fn head_by(&self, sha: &str) -> PortResult<String> {
        let gh = self.gh(&self.configured_label())?;
        gh.head_by(sha).await.map_err(|e| e.to_string())
    }


    async fn own_login(&self) -> PortResult<String> {
        if let Some(login) = self.cfg.as_ref().and_then(|c| c.bot_login.clone()) {
            if !login.is_empty() {
                return Ok(login);
            }
        }
        let gh = self.gh(&self.configured_label())?;
        gh.own_login().await.map_err(|e| e.to_string())
    }


    async fn finish_conflict(
        &self,
        branch: &str,
        sha: &str,
        message: &str,
        repo_dir: &Path,
        git_dir: &Path,
    ) -> PortResult<tf_core::ConflictFinish> {
        let gh = self.gh(&self.configured_label())?;
        let out = gh
            .finish_conflict(branch, sha, message, repo_dir, git_dir)
            .await
            .map_err(|e| e.to_string())?;
        Ok(tf_core::ConflictFinish {
            new_sha: out.new_sha,
            default_sha: out.default_sha,
            up_to_date: out.up_to_date,
        })
    }

    async fn run_ci(&self, branch: &str) -> PortResult<()> {
        let gh = self.gh(&self.configured_label())?;
        gh.run_ci(branch).await.map_err(|e| e.to_string())
    }

    async fn close_pr(&self, number: u64, sha: &str, branch: &str) -> PortResult<()> {
        let gh = self.gh(&self.configured_label())?;
        gh.close_pr(number, sha, branch).await.map_err(|e| e.to_string())
    }

    async fn reopen_pr(&self, number: u64, branch: &str) -> PortResult<()> {
        let gh = self.gh(&self.configured_label())?;
        gh.reopen_pr(number, branch).await.map_err(|e| e.to_string())
    }

    async fn head_touches_ci_config(
        &self,
        pr_number: u64,
        branch: &str,
        head_sha: &str,
    ) -> PortResult<bool> {
        let gh = self.gh(&self.configured_label())?;
        gh.head_touches_ci_config(pr_number, branch, head_sha)
            .await
            .map_err(|e| e.to_string())
    }

    async fn workflow_text(&self) -> PortResult<String> {
        let gh = self.gh(&self.configured_label())?;
        gh.workflow_text().await.map_err(|e| e.to_string())
    }

    async fn workflow_text_at(&self, sha: &str) -> PortResult<String> {
        let gh = self.gh(&self.configured_label())?;
        gh.workflow_text_at(sha).await.map_err(|e| e.to_string())
    }

    async fn repo_has_ci(&self) -> PortResult<bool> {
        let gh = self.gh(&self.configured_label())?;
        gh.repo_has_ci().await.map_err(|e| e.to_string())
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

struct ClusterAdapter {
    kube: Option<tf_kube::Kube>,
    scripted: bool,
    forge: Arc<ForgeAdapter>,
    data_dir: PathBuf,
}

#[async_trait]
impl Cluster for ClusterAdapter {
    async fn start_job(&self, run: u64, token: &str, timeout_secs: u64) -> PortResult<()> {
        let kube = self.kube.as_ref().ok_or("Kubernetes is not available.")?;
        let run_dir = self.data_dir.join("runs").join(run.to_string());
        let marker = run_dir.join("checkout.done");
        if !marker.exists() {
            let repo_dir = run_dir.join("repo");
            let git_dir = self.data_dir.join("git").join(run.to_string());
            self.forge.checkout(&repo_dir, &git_dir).await?;
            std::fs::create_dir_all(&run_dir).map_err(|e| e.to_string())?;
            let tmp = run_dir.join("checkout.done.tmp");
            std::fs::write(&tmp, b"ok").map_err(|e| e.to_string())?;
            std::fs::rename(&tmp, &marker).map_err(|e| e.to_string())?;
        }
        kube.start_job(&run.to_string(), token, self.scripted, timeout_secs)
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
        Ok(lines
            .into_iter()
            .map(|l| {
                if l.timestamp.is_empty() {
                    return l.line;
                }
                match serde_json::from_str::<Value>(&l.line) {
                    Ok(mut v) if v.is_object() => {
                        if let Some(ts) = rfc3339_to_epoch(&l.timestamp) {
                            v["_ts"] = json!(ts);
                        }
                        v.to_string()
                    }
                    _ => l.line,
                }
            })
            .collect())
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
        self.issue_with_models(run, cap_usd, &[]).await
    }

    async fn issue_with_models(&self, run: u64, cap_usd: f64, models: &[String]) -> PortResult<String> {
        let mut tokens = self.tokens.lock().unwrap();
        if let Some(t) = tokens.get(&run) {
            return Ok(t.clone());
        }
        let token = self.ledger.issue_with_models(run as i64, cap_usd, models);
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
        let Ok(mut v) = serde_json::from_str::<Value>(&s) else {
            return Ok(None);
        };
        for field in ["title", "summary", "question", "recommendation", "evidence", "reason", "plan"] {
            if let Some(Value::Array(items)) = v.get(field).cloned() {
                let text = items
                    .iter()
                    .map(|item| match item {
                        Value::String(t) => t.trim().to_string(),
                        other => other.to_string().trim().to_string(),
                    })
                    .filter(|t| !t.is_empty())
                    .map(|t| format!("- {t}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                v[field] = Value::String(text);
            }
        }
        Ok(serde_json::from_value::<AgentResult>(v).ok())
    }

    async fn remove(&self, run: u64) -> PortResult<()> {
        let dir = self.run_dir(run);
        let git_dir = self.data_dir.join("git").join(run.to_string());
        tokio::task::spawn_blocking(move || {
            let mut first_err = None;
            for path in [dir, git_dir] {
                match std::fs::remove_dir_all(&path) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => {
                        if first_err.is_none() {
                            first_err = Some(format!("Could not remove the run folder: {e}"));
                        }
                    }
                }
            }
            match first_err {
                Some(e) => Err(e),
                None => Ok(()),
            }
        })
        .await
        .map_err(|e| format!("Could not remove the run folder: {e}"))?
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
        let _ = self.engine.refresh_base_branch().await;
        let mut v = serde_json::to_value(self.engine.settings()).unwrap_or_else(|_| json!({}));
        let workflow = self.engine.workflow_text().await;
        let (steps, error, unused) = tf_core::workflow::settings_workflow(&workflow);
        if let Some(obj) = v.as_object_mut() {
            obj.insert("workflow".into(), json!(workflow));
            obj.insert("workflow_steps".into(), json!(steps));
            obj.insert("workflow_error".into(), json!(error));
            obj.insert("workflow_unused".into(), json!(unused));
        }
        v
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
        let spend_limit_usd = match fields.get("spend_limit_usd") {
            Some(raw) => match raw.trim().parse::<f64>() {
                Ok(v) if v > 0.0 && v.is_finite() => v,
                _ => {
                    return Err(UserError::new("The spending limit must be above zero.")
                        .field("spend_limit_usd", "Enter an amount above zero."));
                }
            },
            None => cur.spend_limit_usd,
        };
        let max_concurrent = match fields.get("max_concurrent") {
            Some(raw) => match raw.trim().parse::<usize>() {
                Ok(v) if v > 0 => v,
                _ => {
                    return Err(UserError::new("At least one run must be allowed at once.")
                        .field("max_concurrent", "Enter a whole number of at least one."));
                }
            },
            None => cur.max_concurrent,
        };
        let update_prs = match fields.get("update_prs") {
            Some(raw) => match raw.trim() {
                "when_needed" | "always" => raw.trim().to_string(),
                _ => {
                    return Err(UserError::new(
                        "The update_prs setting must be when_needed or always.",
                    )
                    .field("update_prs", "Enter when_needed or always."));
                }
            },
            None => cur.update_prs.clone(),
        };
        let auto_ci = match fields.get("auto_ci") {
            Some(raw) => match raw.trim() {
                "true" => true,
                "false" => false,
                _ => {
                    return Err(UserError::new("The auto_ci setting must be true or false.")
                        .field("auto_ci", "Enter true or false."));
                }
            },
            None => cur.auto_ci,
        };
        let input = SettingsInput {
            repo: get("repo", cur.repo.clone()),
            label: get("label", cur.label.clone()),
            channel: get("channel", cur.channel.clone()),
            planner_model: get("planner_model", cur.planner_model.clone()),
            implementer_model: get("implementer_model", cur.implementer_model.clone()),
            spend_limit_usd,
            max_concurrent,
            people,
            update_prs,
            auto_ci,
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

    async fn dismiss(&self, tickets: Vec<u64>, undo: bool) -> Result<(), UserError> {
        self.engine.dismiss_many(&tickets, undo).await.map_err(engine_err)
    }

    async fn merge(&self, ticket: u64, sha: String, login: String) -> Result<Value, UserError> {
        self.engine
            .merge(ticket, &sha, &login)
            .await
            .map_err(engine_err)
    }

    async fn cancel_merge(&self, ticket: u64) -> Result<(), UserError> {
        self.engine.cancel_merge(ticket).await.map_err(engine_err)
    }

    async fn close_pr(&self, ticket: u64, sha: String, login: String) -> Result<(), UserError> {
        self.engine
            .close_pr(ticket, &sha, &login)
            .await
            .map_err(engine_err)
    }

    async fn reopen_pr(&self, ticket: u64, login: String) -> Result<(), UserError> {
        self.engine
            .reopen_pr(ticket, &login)
            .await
            .map_err(engine_err)
    }

    async fn answer(
        &self,
        ticket: u64,
        text: String,
        id: String,
        login: String,
    ) -> Result<(), UserError> {
        self.engine.answer(ticket, &text, &id, &login).await.map_err(engine_err)
    }

    async fn fix_conflict(&self, ticket: u64, sha: String) -> Result<(), UserError> {
        self.engine.fix_conflict(ticket, &sha).await.map_err(engine_err)
    }

    async fn message(
        &self,
        ticket: u64,
        text: String,
        id: String,
        login: String,
    ) -> Result<(), UserError> {
        self.engine
            .message(ticket, &text, &id, &login)
            .await
            .map_err(engine_err)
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

fn login_from_config(
    cfg: &Config,
    oauth: Option<Arc<github_auth::OAuthRuntime>>,
) -> Arc<dyn Login> {
    let mut password = PasswordLogin::new(Vec::<(String, String)>::new());
    if let Some(raw) = read_secret(&cfg.secrets_dir, "admin-login") {
        if let Some((user, pass)) = raw.lines().next().and_then(|l| l.split_once(':')) {
            let user = user.trim();
            let pass = pass.trim();
            if !user.is_empty() && !pass.is_empty() {
                password = PasswordLogin::new([(user.to_string(), pass.to_string())]);
            }
        }
    }
    if let (Some(u), Some(p)) = (env(&["TF_ADMIN_USER"]), env(&["TF_ADMIN_PASSWORD"])) {
        password = PasswordLogin::new([(u, p)]);
    }
    let has_password = !password.is_empty();
    if oauth.is_none() && !has_password {
        eprintln!("factory: no admin login secret found; page login is disabled");
    }
    Arc::new(github_auth::GitHubLogin::new(password, oauth))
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
            let listener = match tokio::net::TcpListener::bind(("0.0.0.0", port)).await {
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

    let oauth = github_auth::oauth_runtime(&cfg);
    let forge = Arc::new(ForgeAdapter::new(cfg.clone(), oauth.clone()));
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
            .with_cleanup_delay(cfg.run_retention_secs)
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
    let web = Web::new(backend, login_from_config(&cfg, oauth))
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
mod talk_tests {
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
    use tf_gate::MemoryLedger;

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
            ledger: Arc::new(MemoryLedger::new()) as Arc<dyn Ledger>,
            tokens: Mutex::new(HashMap::new()),
        });
        Engine::new(store, forge, cluster, gate, workspace)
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
        st.add_comment(41, "bob", "User", "Use UTC please");
        st.add_comment(41, "alice", "User", "Also ISO dates");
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
        assert!(task.comments.iter().any(|c| c.author == "bob" && c.text == "Use UTC please"));
        assert!(task.comments.iter().any(|c| c.author == "alice" && c.text == "Also ISO dates"));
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
        st.add_comment(42, "mallory", "User", "Please retry");
        engine2.tick().await.unwrap();
        assert_eq!(store.runs_for_ticket(42).unwrap().len(), 1);
        st.add_comment(42, "bob", "User", "Try again with X");
        engine2.tick().await.unwrap();
        let runs42 = store.runs_for_ticket(42).unwrap();
        assert_eq!(runs42.len(), 2);
        let run4 = runs42[1].id;
        assert_eq!(engine2.ticket(42).unwrap().status, "running");
        let task4: tf_core::Task = serde_json::from_str(
            &std::fs::read_to_string(data_dir.join("runs").join(run4.to_string()).join("task.json")).unwrap(),
        )
        .unwrap();
        assert!(task4.comments.iter().any(|c| c.author == "bob" && c.text == "Try again with X"));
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

}
