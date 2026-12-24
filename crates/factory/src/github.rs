use super::*;

pub(super) struct ForgeCfg {
    pub(super) api: String,
    pub(super) git_base: Option<String>,
    pub(super) owner: String,
    pub(super) name: String,
    pub(super) app_id: u64,
    pub(super) pem: String,
    pub(super) bot_login: Option<String>,
}

pub(super) struct ForgeAdapter {
    pub(super) cfg: Option<ForgeCfg>,
    pub(super) current: Mutex<Option<(String, Arc<tf_github::GitHub>)>>,
    pub(super) oauth: Option<Arc<github_auth::OAuthRuntime>>,
}

impl ForgeAdapter {
    pub(super) fn new(cfg: Config, oauth: Option<Arc<github_auth::OAuthRuntime>>) -> Self {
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
impl TicketTracker for ForgeAdapter {
    async fn list_labelled_issues(&self, label: &str) -> PortResult<Vec<tf_core::ListedIssue>> {
        let gh = self.gh(label)?;
        let issues = gh.labelled_issues().await.map_err(|e| e.to_string())?;
        Ok(issues
            .into_iter()
            .map(|i| tf_core::ListedIssue {
                has_comments: i.has_comments,
                issue: CoreIssue {
                    number: i.number,
                    title: i.title,
                    body: i.body,
                    url: i.url,
                    author: i.author,
                    created_at: i.created_at,
                    label_event: Some(LabelEvent { id: i.labeled.id, actor: i.labeled.actor }),
                },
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
        if login.starts_with("local:") {
            return Ok(None);
        }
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
    async fn own_login(&self) -> PortResult<String> {
        if let Some(login) = self.cfg.as_ref().and_then(|c| c.bot_login.clone()) {
            if !login.is_empty() {
                return Ok(login);
            }
        }
        let gh = self.gh(&self.configured_label())?;
        gh.own_login().await.map_err(|e| e.to_string())
    }
}

#[async_trait]
impl CodeHost for ForgeAdapter {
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

    async fn factory_prs(&self) -> PortResult<Vec<(String, PullRequest)>> {
        let gh = self.gh(&self.configured_label())?;
        let login = self.own_login().await?;
        let prs = gh.factory_prs(&login).await.map_err(|e| e.to_string())?;
        Ok(prs.into_iter().map(|p| (p.head_ref, PullRequest {
            number: p.number,
            url: p.url,
            state: map_pr_state(p.state),
        })).collect())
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
            merged_by: p.merged_by,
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

    async fn update_branch(&self, number: u64, expected_head_sha: &str) -> PortResult<()> {
        let gh = self.gh(&self.configured_label())?;
        gh.update_branch(number, expected_head_sha)
            .await
            .map_err(|e| e.to_string())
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
