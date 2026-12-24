use crate::engine::now_unix;
use crate::ports::{
    AgentResult, Cluster, Comment, Forge, Gate, Issue, JobStatus, PrState, PublishOutcome,
    CiInfo, ConflictFinish, ConflictPrep, MergeOutcome, PullRequest, PullRequestDetails, Task,
    Workspace,
};
use async_trait::async_trait;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

#[derive(Default)]
pub struct FakeForge {
    pub issues: Mutex<Vec<Issue>>,
    pub comments: Mutex<HashMap<u64, Vec<Comment>>>,
    prs: Mutex<Vec<(String, PullRequest)>>,
    next_comment: Mutex<u64>,
    next_pr: Mutex<u64>,
    pub base_sha: Mutex<String>,
    pub publish_outcome: Mutex<Option<PublishOutcome>>,
    pub ci_branches: Mutex<Vec<String>>,
    pub fail_list: AtomicBool,
    pub fail_comments: AtomicBool,
    pub fail_post_comment: AtomicBool,
    pub fail_user_comment: AtomicBool,
    pub user_comment_login: Mutex<String>,
    pub fail_status: AtomicBool,
    pub fail_publish: AtomicBool,
    pub publish_error: Mutex<Option<String>>,
    pub comments_error: Mutex<Option<String>>,
    pub pr_titles: Mutex<Vec<String>>,
    pub pr_bodies: Mutex<Vec<String>>,
    pub fail_pr_state: AtomicBool,
    pub fail_ci: AtomicBool,
    pub ci_error: Mutex<Option<String>>,
    pub published: Mutex<Vec<String>>,
    pub merge_requests: Mutex<Vec<(u64, String)>>,
    pub fail_merge: Mutex<Option<String>>,
    pub mergeable: Mutex<Option<bool>>,
    pub merge_state: Mutex<String>,
    pub ci_has_workflows: AtomicBool,
    pub ci_state_override: Mutex<Option<String>>,
    pub conflict_prep: Mutex<Option<ConflictPrep>>,
    pub conflict_finish_error: Mutex<Option<String>>,
    pub conflict_prepare_calls: Mutex<Vec<(String, String)>>,
    pub conflict_finish_calls: Mutex<Vec<(String, String)>>,
    pub default_head: Mutex<String>,
    pub default_branch: Mutex<String>,
    pub head_by: Mutex<String>,
    pub prepare_update_calls: Mutex<Vec<(String, String)>>,
    pub probe_update_calls: Mutex<Vec<(String, String)>>,
    pub branch_clean: Mutex<HashMap<String, bool>>,
    pub merge_update_error: Mutex<Option<String>>,
    pub merge_update_calls: Mutex<Vec<(String, String)>>,
    pub merge_update_pushes: Mutex<Vec<(String, String, String)>>,
    pub merged_defaults: Mutex<HashMap<String, Vec<String>>>,
    pub branch_contains: Mutex<HashMap<String, Vec<String>>>,
    pub branch_heads: Mutex<HashMap<String, String>>,
    pub branch_update_pushes: Mutex<Vec<(String, String, String)>>,
    pub checkout_branch_calls: Mutex<Vec<(String, String)>>,
    pub ci_failure_info: Mutex<Option<crate::ports::CiFailure>>,
    pub ci_base_failure_names: Mutex<Vec<String>>,
    pub ci_rerun_calls: Mutex<Vec<(String, String)>>,
    pub ci_infra: AtomicBool,
    pub ci_skipped: AtomicBool,
    pub last_auto_ci: Mutex<Option<bool>>,
    pub branch_moved_once: Mutex<HashMap<String, String>>,
    pub head_touches_ci: AtomicBool,
    pub ci_trigger_heads: Mutex<Vec<String>>,
    pub pr_additions: Mutex<Option<i64>>,
    pub pr_deletions: Mutex<Option<i64>>,
    pub ci_branch_state: Mutex<HashMap<String, String>>,
    pub fail_close: Mutex<Option<String>>,
    pub fail_reopen: Mutex<Option<String>>,
    pub pr_diff: Mutex<String>,
    pub workflow_text: Mutex<String>,
    pub workflow_by_sha: Mutex<HashMap<String, String>>,
    pub repair_outcome: Mutex<Option<crate::ports::RepairOutcome>>,
    pub branch_has_diff: Mutex<Option<bool>>,
    merge_counter: AtomicU64,
}

impl FakeForge {
    pub fn new() -> Self {
        Self {
            base_sha: Mutex::new("main-head-1".into()),
            next_comment: Mutex::new(1),
            next_pr: Mutex::new(1),
            ci_has_workflows: AtomicBool::new(true),
            mergeable: Mutex::new(Some(true)),
            merge_state: Mutex::new(String::new()),
            default_head: Mutex::new("main-head-1".into()),
            default_branch: Mutex::new("main".into()),
            head_by: Mutex::new(String::new()),
            ..Default::default()
        }
    }

    pub fn push_issue(&self, issue: Issue) {
        self.issues.lock().unwrap().push(issue);
    }

    pub fn add_comment(&self, number: u64, author: &str, body: &str, is_bot: bool) -> Comment {
        let mut next = self.next_comment.lock().unwrap();
        let id = *next;
        *next += 1;
        let c = Comment {
            id,
            author: author.into(),
            is_bot,
            body: body.into(),
            created_at: now_unix(),
            url: format!("https://example.test/issues/{number}#comment-{id}"),
        };
        self.comments.lock().unwrap().entry(number).or_default().push(c.clone());
        c
    }

    pub fn comments_for(&self, number: u64) -> Vec<Comment> {
        self.comments.lock().unwrap().get(&number).cloned().unwrap_or_default()
    }

    pub fn prs(&self) -> Vec<PullRequest> {
        self.prs.lock().unwrap().iter().map(|(_, p)| p.clone()).collect()
    }

    pub fn set_pr_state(&self, number: u64, state: PrState) {
        for (_, p) in self.prs.lock().unwrap().iter_mut() {
            if p.number == number {
                p.state = state;
            }
        }
    }

    pub fn set_publish_outcome(&self, outcome: PublishOutcome) {
        *self.publish_outcome.lock().unwrap() = Some(outcome);
    }

    pub fn set_publish_error(&self, error: &str) {
        *self.publish_error.lock().unwrap() = Some(error.to_string());
        self.fail_publish.store(true, Ordering::SeqCst);
    }

    pub fn set_comments_error(&self, error: &str) {
        *self.comments_error.lock().unwrap() = Some(error.to_string());
        self.fail_comments.store(true, Ordering::SeqCst);
    }

    pub fn clear_publish_error(&self) {
        *self.publish_error.lock().unwrap() = None;
        self.fail_publish.store(false, Ordering::SeqCst);
    }

    pub fn clear_comments_error(&self) {
        *self.comments_error.lock().unwrap() = None;
        self.fail_comments.store(false, Ordering::SeqCst);
    }

    pub fn set_post_comment_error(&self, error: &str) {
        *self.comments_error.lock().unwrap() = Some(error.to_string());
        self.fail_post_comment.store(true, Ordering::SeqCst);
    }

    pub fn clear_post_comment_error(&self) {
        *self.comments_error.lock().unwrap() = None;
        self.fail_post_comment.store(false, Ordering::SeqCst);
    }

    pub fn set_user_comment_login(&self, login: &str) {
        *self.user_comment_login.lock().unwrap() = login.to_string();
    }

    pub fn set_fail_user_comment(&self, fail: bool) {
        self.fail_user_comment.store(fail, Ordering::SeqCst);
    }

    pub fn set_ci_error(&self, error: &str) {
        *self.ci_error.lock().unwrap() = Some(error.to_string());
        self.fail_ci.store(true, Ordering::SeqCst);
    }

    pub fn set_branch_clean(&self, branch: &str, clean: bool) {
        self.branch_clean.lock().unwrap().insert(branch.to_string(), clean);
    }

    pub fn set_merge_update_error(&self, error: &str) {
        *self.merge_update_error.lock().unwrap() = Some(error.to_string());
    }

    pub fn clear_merge_update_error(&self) {
        *self.merge_update_error.lock().unwrap() = None;
    }

    pub fn set_branch_head(&self, branch: &str, sha: &str) {
        self.branch_heads.lock().unwrap().insert(branch.to_string(), sha.to_string());
    }

    pub fn set_pr_diff(&self, diff: &str) {
        *self.pr_diff.lock().unwrap() = diff.to_string();
    }

    pub fn set_workflow_text(&self, text: &str) {
        *self.workflow_text.lock().unwrap() = text.to_string();
    }

    pub fn set_workflow_at(&self, sha: &str, text: &str) {
        self.workflow_by_sha
            .lock()
            .unwrap()
            .insert(sha.to_string(), text.to_string());
    }

    pub fn set_branch_has_diff(&self, has: bool) {
        *self.branch_has_diff.lock().unwrap() = Some(has);
    }

    pub fn set_repair_outcome(&self, outcome: crate::ports::RepairOutcome) {
        *self.repair_outcome.lock().unwrap() = Some(outcome);
    }

    pub fn set_branch_contains(&self, branch: &str, base_sha: &str) {
        let mut map = self.branch_contains.lock().unwrap();
        let list = map.entry(branch.to_string()).or_default();
        if !list.iter().any(|b| b == base_sha) {
            list.push(base_sha.to_string());
        }
    }

    pub fn branch_head(&self, branch: &str) -> Option<String> {
        self.branch_heads.lock().unwrap().get(branch).cloned()
    }

    pub fn set_ci_failure(&self, failed_jobs: &[&str], logs: &str, note: &str) {
        *self.ci_failure_info.lock().unwrap() = Some(crate::ports::CiFailure {
            failed_jobs: failed_jobs.iter().map(|s| s.to_string()).collect(),
            logs: logs.to_string(),
            note: note.to_string(),
        });
    }

    pub fn set_ci_base_failures(&self, jobs: &[&str]) {
        *self.ci_base_failure_names.lock().unwrap() =
            jobs.iter().map(|s| s.to_string()).collect();
    }

    pub fn set_ci_infra(&self, infra: bool) {
        self.ci_infra.store(infra, Ordering::SeqCst);
    }

    pub fn set_ci_skipped(&self, skipped: bool) {
        self.ci_skipped.store(skipped, Ordering::SeqCst);
    }

    pub fn set_close_error(&self, error: &str) {
        *self.fail_close.lock().unwrap() = Some(error.to_string());
    }

    pub fn set_reopen_error(&self, error: &str) {
        *self.fail_reopen.lock().unwrap() = Some(error.to_string());
    }

    pub fn set_ci_branch_state(&self, branch: &str, state: &str) {
        self.ci_branch_state
            .lock()
            .unwrap()
            .insert(branch.to_string(), state.to_string());
    }

    pub fn set_pr_stats(&self, additions: Option<i64>, deletions: Option<i64>) {
        *self.pr_additions.lock().unwrap() = additions;
        *self.pr_deletions.lock().unwrap() = deletions;
    }

    pub fn set_head_touches_ci(&self, touches: bool) {
        self.head_touches_ci.store(touches, Ordering::SeqCst);
    }

    pub fn move_branch_on_next_publish(&self, branch: &str, new_sha: &str) {
        self.branch_moved_once
            .lock()
            .unwrap()
            .insert(branch.to_string(), new_sha.to_string());
    }
}

#[async_trait]
impl Forge for FakeForge {
    async fn list_labelled_issues(&self, label: &str) -> Result<Vec<Issue>, String> {
        if self.fail_list.load(Ordering::SeqCst) {
            return Err("GitHub is unavailable right now.".into());
        }
        let _ = label;
        Ok(self.issues.lock().unwrap().clone())
    }

    async fn comments(&self, number: u64) -> Result<Vec<Comment>, String> {
        if self.fail_comments.load(Ordering::SeqCst) {
            return Err(self
                .comments_error
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| "GitHub comments could not be read.".into()));
        }
        Ok(self.comments_for(number))
    }

    async fn find_comment(&self, number: u64, marker: &str) -> Result<Option<Comment>, String> {
        let own = self.own_login().await.unwrap_or_default();
        Ok(self
            .comments_for(number)
            .into_iter()
            .find(|c| !own.is_empty() && c.author.eq_ignore_ascii_case(&own) && c.body.contains(marker)))
    }

    async fn post_comment(&self, number: u64, body: &str) -> Result<Comment, String> {
        if self.fail_comments.load(Ordering::SeqCst) || self.fail_post_comment.load(Ordering::SeqCst) {
            return Err(self
                .comments_error
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| "GitHub comments could not be posted.".into()));
        }
        let c = self.add_comment(number, "factory-bot", body, true);
        Ok(c)
    }

    async fn post_comment_as(
        &self,
        number: u64,
        body: &str,
        login: &str,
    ) -> Result<Option<Comment>, String> {
        if self.fail_user_comment.load(Ordering::SeqCst) {
            return Err("The GitHub sign-in expired. Sign in again.".into());
        }
        let allowed = self.user_comment_login.lock().unwrap().clone();
        if allowed.is_empty() || !allowed.eq_ignore_ascii_case(login) {
            return Ok(None);
        }
        let c = self.add_comment(number, login, body, false);
        Ok(Some(c))
    }

    async fn checkout(&self, repo_dir: &Path, git_dir: &Path) -> Result<String, String> {
        let _ = std::fs::create_dir_all(repo_dir);
        let _ = std::fs::create_dir_all(git_dir);
        Ok(self.base_sha.lock().unwrap().clone())
    }

    async fn publish(
        &self,
        _repo_dir: &Path,
        _git_dir: &Path,
        branch: &str,
        _base: &str,
        _message: &str,
    ) -> Result<PublishOutcome, String> {
        if self.fail_publish.load(Ordering::SeqCst) {
            return Err(self
                .publish_error
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| "The push failed.".into()));
        }
        self.published.lock().unwrap().push(branch.to_string());
        Ok(self
            .publish_outcome
            .lock()
            .unwrap()
            .unwrap_or(PublishOutcome::Pushed))
    }

    async fn find_pr(&self, branch: &str) -> Result<Option<PullRequest>, String> {
        Ok(self
            .prs
            .lock()
            .unwrap()
            .iter()
            .find(|(b, _)| b == branch)
            .map(|(_, p)| p.clone()))
    }

    async fn open_pr(&self, branch: &str, title: &str, body: &str) -> Result<PullRequest, String> {
        if self.fail_publish.load(Ordering::SeqCst) {
            return Err(self
                .publish_error
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| "The pull request could not be opened.".into()));
        }
        if let Some((_, p)) = self.prs.lock().unwrap().iter().find(|(b, _)| b == branch) {
            return Ok(p.clone());
        }
        let mut next = self.next_pr.lock().unwrap();
        let number = *next;
        *next += 1;
        let pr = PullRequest {
            number,
            url: format!("https://example.test/pull/{number}"),
            state: PrState::Open,
        };
        self.pr_titles.lock().unwrap().push(title.to_string());
        self.pr_bodies.lock().unwrap().push(body.to_string());
        self.prs.lock().unwrap().push((branch.to_string(), pr.clone()));
        Ok(pr)
    }

    async fn pr_state(&self, number: u64) -> Result<PrState, String> {
        if self.fail_pr_state.load(Ordering::SeqCst) {
            return Err("GitHub pull request state could not be read.".into());
        }
        self.prs
            .lock()
            .unwrap()
            .iter()
            .find(|(_, p)| p.number == number)
            .map(|(_, p)| p.state)
            .ok_or_else(|| "The pull request was not found.".to_string())
    }

    async fn pr_details(&self, number: u64) -> Result<PullRequestDetails, String> {
        if self.fail_pr_state.load(Ordering::SeqCst) {
            return Err("GitHub pull request state could not be read.".into());
        }
        let prs = self.prs.lock().unwrap();
        let (branch, pr) = prs
            .iter()
            .find(|(_, p)| p.number == number)
            .ok_or_else(|| "The pull request was not found.".to_string())?;
        let head_sha = self
            .branch_heads
            .lock()
            .unwrap()
            .get(branch)
            .cloned()
            .unwrap_or_else(|| format!("head-{number}"));
        Ok(PullRequestDetails {
            number: pr.number,
            url: pr.url.clone(),
            state: pr.state,
            head_sha,
            mergeable: *self.mergeable.lock().unwrap(),
            merge_state: self.merge_state.lock().unwrap().clone(),
            base_ref: "main".into(),
            head_ref: branch.clone(),
            additions: *self.pr_additions.lock().unwrap(),
            deletions: *self.pr_deletions.lock().unwrap(),
        })
    }

    async fn merge_pr(
        &self,
        number: u64,
        sha: &str,
        branch: &str,
        _title: &str,
        _message: &str,
    ) -> Result<MergeOutcome, String> {
        if let Some(err) = self.fail_merge.lock().unwrap().clone() {
            return Err(err);
        }
        let mut prs = self.prs.lock().unwrap();
        let Some((b, pr)) = prs.iter_mut().find(|(_, p)| p.number == number) else {
            return Err("The pull request was not found.".into());
        };
        if pr.state == PrState::Merged {
            return Ok(MergeOutcome::AlreadyMerged);
        }
        if pr.state != PrState::Open {
            return Err("The pull request is closed.".into());
        }
        if b != branch {
            return Err("This pull request was not opened by the factory for this ticket.".into());
        }
        let expected = self
            .branch_heads
            .lock()
            .unwrap()
            .get(branch)
            .cloned()
            .unwrap_or_else(|| format!("head-{number}"));
        if sha != expected {
            return Err("The branch changed since you looked. Review it again.".into());
        }
        self.merge_requests.lock().unwrap().push((number, sha.to_string()));
        pr.state = PrState::Merged;
        Ok(MergeOutcome::Merged)
    }

    async fn ci_info(
        &self,
        _number: u64,
        branch: &str,
        _head_sha: &str,
        pr_url: &str,
    ) -> Result<CiInfo, String> {
        if let Some(state) = self.ci_state_override.lock().unwrap().clone() {
            return Ok(CiInfo {
                has_workflows: self.ci_has_workflows.load(Ordering::SeqCst),
                state,
                url: format!("{}/checks", pr_url.trim_end_matches('/')),
                note: String::new(),
                infra: self.ci_infra.load(Ordering::SeqCst),
            });
        }
        let has = self.ci_has_workflows.load(Ordering::SeqCst);
        if let Some(state) = self.ci_branch_state.lock().unwrap().get(branch).cloned() {
            return Ok(CiInfo {
                has_workflows: has,
                state,
                url: if has { format!("{}/checks", pr_url.trim_end_matches('/')) } else { String::new() },
                note: String::new(),
                infra: self.ci_infra.load(Ordering::SeqCst),
            });
        }
        let state = if !has {
            "no_ci".to_string()
        } else if self.ci_branches.lock().unwrap().iter().any(|b| b == branch) {
            "passed".to_string()
        } else {
            String::new()
        };
        Ok(CiInfo {
            has_workflows: has,
            state,
            url: if has { format!("{}/checks", pr_url.trim_end_matches('/')) } else { String::new() },
            note: String::new(),
            infra: false,
        })
    }

    async fn prepare_conflict(
        &self,
        branch: &str,
        sha: &str,
        _repo_dir: &Path,
        _git_dir: &Path,
    ) -> Result<ConflictPrep, String> {
        self.conflict_prepare_calls
            .lock()
            .unwrap()
            .push((branch.to_string(), sha.to_string()));
        Ok(self.conflict_prep.lock().unwrap().clone().unwrap_or(ConflictPrep {
            clean: false,
            new_sha: String::new(),
            conflict_files: vec!["README.md".into()],
            default_changes: vec!["Main change".into()],
            default_sha: "main-sha".into(),
            up_to_date: false,
        }))
    }

    async fn prepare_update(
        &self,
        branch: &str,
        sha: &str,
        _repo_dir: &Path,
        _git_dir: &Path,
    ) -> Result<ConflictPrep, String> {
        self.prepare_update_calls
            .lock()
            .unwrap()
            .push((branch.to_string(), sha.to_string()));
        if let Some(&clean) = self.branch_clean.lock().unwrap().get(branch) {
            return Ok(ConflictPrep {
                clean,
                new_sha: String::new(),
                conflict_files: if clean {
                    Vec::new()
                } else {
                    vec!["README.md".into()]
                },
                default_changes: vec!["Main change".into()],
                default_sha: self.default_head.lock().unwrap().clone(),
                up_to_date: false,
            });
        }
        Ok(self.conflict_prep.lock().unwrap().clone().unwrap_or(ConflictPrep {
            clean: false,
            new_sha: String::new(),
            conflict_files: vec!["README.md".into()],
            default_changes: vec!["Main change".into()],
            default_sha: "main-sha".into(),
            up_to_date: false,
        }))
    }

    async fn probe_update(
        &self,
        branch: &str,
        sha: &str,
        _repo_dir: &Path,
        _git_dir: &Path,
    ) -> Result<ConflictPrep, String> {
        self.probe_update_calls
            .lock()
            .unwrap()
            .push((branch.to_string(), sha.to_string()));
        let default_sha = self.default_head.lock().unwrap().clone();
        if self
            .branch_contains
            .lock()
            .unwrap()
            .get(branch)
            .map(|v| v.iter().any(|b| b == &default_sha))
            .unwrap_or(false)
        {
            return Ok(ConflictPrep {
                clean: true,
                new_sha: sha.to_string(),
                conflict_files: Vec::new(),
                default_changes: Vec::new(),
                default_sha,
                up_to_date: true,
            });
        }
        if let Some(&clean) = self.branch_clean.lock().unwrap().get(branch) {
            return Ok(ConflictPrep {
                clean,
                new_sha: String::new(),
                conflict_files: if clean {
                    Vec::new()
                } else {
                    vec!["README.md".into()]
                },
                default_changes: vec!["Main change".into()],
                default_sha,
                up_to_date: false,
            });
        }
        let mut prep = self.conflict_prep.lock().unwrap().clone().unwrap_or(ConflictPrep {
            clean: false,
            new_sha: String::new(),
            conflict_files: vec!["README.md".into()],
            default_changes: vec!["Main change".into()],
            default_sha: "main-sha".into(),
            up_to_date: false,
        });
        prep.default_sha = default_sha;
        Ok(prep)
    }

    async fn default_head(&self) -> Result<String, String> {
        Ok(self.default_head.lock().unwrap().clone())
    }

    async fn default_branch(&self) -> Result<String, String> {
        Ok(self.default_branch.lock().unwrap().clone())
    }

    async fn head_by(&self, _sha: &str) -> Result<String, String> {
        Ok(self.head_by.lock().unwrap().clone())
    }

    async fn own_login(&self) -> Result<String, String> {
        Ok("factory-bot".into())
    }


    async fn finish_conflict(
        &self,
        branch: &str,
        sha: &str,
        _message: &str,
        _repo_dir: &Path,
        _git_dir: &Path,
    ) -> Result<ConflictFinish, String> {
        self.conflict_finish_calls
            .lock()
            .unwrap()
            .push((branch.to_string(), sha.to_string()));
        if let Some(err) = self.conflict_finish_error.lock().unwrap().clone() {
            return Err(err);
        }
        Ok(ConflictFinish { new_sha: "conflict-merge-sha".into(), default_sha: "main-sha".into(), up_to_date: false })
    }

    async fn merge_default_into_branch(
        &self,
        branch: &str,
        expected_sha: &str,
        _repo_dir: &Path,
        _git_dir: &Path,
    ) -> Result<crate::ports::UpdateMerge, String> {
        self.merge_update_calls
            .lock()
            .unwrap()
            .push((branch.to_string(), expected_sha.to_string()));
        if let Some(err) = self.merge_update_error.lock().unwrap().clone() {
            return Err(err);
        }
        let number = self
            .prs
            .lock()
            .unwrap()
            .iter()
            .find(|(b, _)| b == branch)
            .map(|(_, p)| p.number)
            .unwrap_or(0);
        let default_sha = self.default_head.lock().unwrap().clone();
        let actual_head = self
            .branch_heads
            .lock()
            .unwrap()
            .get(branch)
            .cloned()
            .unwrap_or_else(|| format!("head-{number}"));
        let prep = self.conflict_prep.lock().unwrap().clone();
        let clean = self
            .branch_clean
            .lock()
            .unwrap()
            .get(branch)
            .copied()
            .unwrap_or_else(|| prep.as_ref().map(|p| p.clean).unwrap_or(false));
        let conflict_files = prep
            .as_ref()
            .map(|p| p.conflict_files.clone())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| vec!["README.md".into()]);
        let default_changes = prep
            .as_ref()
            .map(|p| p.default_changes.clone())
            .unwrap_or_else(|| vec!["Main change".into()]);
        let already = self
            .merged_defaults
            .lock()
            .unwrap()
            .get(branch)
            .map(|v| v.iter().any(|b| b == &default_sha))
            .unwrap_or(false)
            || self
                .branch_contains
                .lock()
                .unwrap()
                .get(branch)
                .map(|v| v.iter().any(|b| b == &default_sha))
                .unwrap_or(false);
        if already {
            return Ok(crate::ports::UpdateMerge {
                clean: true,
                head_sha: actual_head.clone(),
                new_sha: actual_head,
                conflict_files: Vec::new(),
                default_changes,
                default_sha,
            });
        }
        if !clean {
            return Ok(crate::ports::UpdateMerge {
                clean: false,
                head_sha: actual_head,
                new_sha: String::new(),
                conflict_files,
                default_changes,
                default_sha,
            });
        }
        let n = self.merge_counter.fetch_add(1, Ordering::SeqCst) + 1;
        let new_sha = format!("{branch}-merge-{n}");
        self.branch_heads
            .lock()
            .unwrap()
            .insert(branch.to_string(), new_sha.clone());
        self.published.lock().unwrap().push(branch.to_string());
        self.merge_update_pushes.lock().unwrap().push((
            branch.to_string(),
            actual_head.clone(),
            new_sha.clone(),
        ));
        self.merged_defaults
            .lock()
            .unwrap()
            .entry(branch.to_string())
            .or_default()
            .push(default_sha.clone());
        Ok(crate::ports::UpdateMerge {
            clean: true,
            head_sha: actual_head,
            new_sha,
            conflict_files: Vec::new(),
            default_changes,
            default_sha,
        })
    }

    async fn checkout_branch(
        &self,
        branch: &str,
        expected_sha: &str,
        _repo_dir: &Path,
        _git_dir: &Path,
    ) -> Result<String, String> {
        self.checkout_branch_calls
            .lock()
            .unwrap()
            .push((branch.to_string(), expected_sha.to_string()));
        let number = self
            .prs
            .lock()
            .unwrap()
            .iter()
            .find(|(b, _)| b == branch)
            .map(|(_, p)| p.number)
            .unwrap_or(0);
        Ok(self
            .branch_heads
            .lock()
            .unwrap()
            .get(branch)
            .cloned()
            .unwrap_or_else(|| format!("head-{number}")))
    }

    async fn branch_diff(
        &self,
        _repo_dir: &Path,
        _git_dir: &Path,
        _base_sha: &str,
        _head_sha: &str,
    ) -> Result<String, String> {
        Ok(self.pr_diff.lock().unwrap().clone())
    }

    async fn workflow_text(&self) -> Result<String, String> {
        Ok(self.workflow_text.lock().unwrap().clone())
    }

    async fn workflow_text_at(&self, sha: &str) -> Result<String, String> {
        if let Some(text) = self.workflow_by_sha.lock().unwrap().get(sha) {
            return Ok(text.clone());
        }
        Ok(self.workflow_text.lock().unwrap().clone())
    }

    async fn repo_has_ci(&self) -> Result<bool, String> {
        Ok(self.ci_has_workflows.load(Ordering::SeqCst))
    }

    async fn pr_has_diff(
        &self,
        _branch: &str,
        _head_sha: &str,
        _repo_dir: &Path,
        _git_dir: &Path,
    ) -> Result<bool, String> {
        Ok(self.branch_has_diff.lock().unwrap().unwrap_or(true))
    }

    async fn repair_lost_changes(
        &self,
        _branch: &str,
        _head_sha: &str,
        _repo_dir: &Path,
        _git_dir: &Path,
        _auto_ci: bool,
    ) -> Result<crate::ports::RepairOutcome, String> {
        Ok(self
            .repair_outcome
            .lock()
            .unwrap()
            .clone()
            .unwrap_or(crate::ports::RepairOutcome::Fine))
    }

    async fn prepare_repair_conflict(
        &self,
        branch: &str,
        sha: &str,
        _restored_sha: &str,
        _default_sha: &str,
        _merge_base: &str,
        repo_dir: &Path,
        git_dir: &Path,
    ) -> Result<ConflictPrep, String> {
        self.prepare_conflict(branch, sha, repo_dir, git_dir).await
    }

    async fn finish_repair_conflict_ci(
        &self,
        branch: &str,
        head_sha: &str,
        _restored_sha: &str,
        _default_sha: &str,
        _merge_base: &str,
        message: &str,
        repo_dir: &Path,
        git_dir: &Path,
        auto_ci: bool,
    ) -> Result<(ConflictFinish, bool), String> {
        self.finish_conflict_ci(branch, head_sha, message, repo_dir, git_dir, auto_ci)
            .await
    }

    async fn publish_branch_update(
        &self,
        _repo_dir: &Path,
        _git_dir: &Path,
        branch: &str,
        old_sha: &str,
        _message: &str,
    ) -> Result<PublishOutcome, String> {
        if self.fail_publish.load(Ordering::SeqCst) {
            return Err(self
                .publish_error
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| "The push failed.".into()));
        }
        if let Some(moved) = self.branch_moved_once.lock().unwrap().remove(branch) {
            self.branch_heads
                .lock()
                .unwrap()
                .insert(branch.to_string(), moved);
            return Err("The branch changed since you looked. Review it again.".into());
        }
        match self
            .publish_outcome
            .lock()
            .unwrap()
            .clone()
            .unwrap_or(PublishOutcome::Pushed)
        {
            PublishOutcome::NoChanges => Ok(PublishOutcome::NoChanges),
            PublishOutcome::Pushed => {
                let n = self.merge_counter.fetch_add(1, Ordering::SeqCst) + 1;
                let new_sha = format!("{branch}-update-{n}");
                self.branch_heads
                    .lock()
                    .unwrap()
                    .insert(branch.to_string(), new_sha.clone());
                self.published.lock().unwrap().push(branch.to_string());
                self.branch_update_pushes.lock().unwrap().push((
                    branch.to_string(),
                    old_sha.to_string(),
                    new_sha,
                ));
                Ok(PublishOutcome::Pushed)
            }
        }
    }

    async fn publish_ci(
        &self,
        repo_dir: &Path,
        git_dir: &Path,
        branch: &str,
        base: &str,
        message: &str,
        auto_ci: bool,
    ) -> Result<(PublishOutcome, bool), String> {
        *self.last_auto_ci.lock().unwrap() = Some(auto_ci);
        let out = self.publish(repo_dir, git_dir, branch, base, message).await?;
        Ok((out, self.ci_skipped.load(Ordering::SeqCst)))
    }

    async fn publish_branch_update_ci(
        &self,
        repo_dir: &Path,
        git_dir: &Path,
        branch: &str,
        old_sha: &str,
        message: &str,
        auto_ci: bool,
    ) -> Result<(PublishOutcome, bool), String> {
        *self.last_auto_ci.lock().unwrap() = Some(auto_ci);
        let out = self
            .publish_branch_update(repo_dir, git_dir, branch, old_sha, message)
            .await?;
        Ok((out, self.ci_skipped.load(Ordering::SeqCst)))
    }

    async fn prepare_conflict_ci(
        &self,
        branch: &str,
        sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
        auto_ci: bool,
    ) -> Result<(ConflictPrep, bool), String> {
        *self.last_auto_ci.lock().unwrap() = Some(auto_ci);
        let prep = self.prepare_conflict(branch, sha, repo_dir, git_dir).await?;
        Ok((prep, self.ci_skipped.load(Ordering::SeqCst)))
    }

    async fn finish_conflict_ci(
        &self,
        branch: &str,
        sha: &str,
        message: &str,
        repo_dir: &Path,
        git_dir: &Path,
        auto_ci: bool,
    ) -> Result<(ConflictFinish, bool), String> {
        *self.last_auto_ci.lock().unwrap() = Some(auto_ci);
        let out = self
            .finish_conflict(branch, sha, message, repo_dir, git_dir)
            .await?;
        Ok((out, self.ci_skipped.load(Ordering::SeqCst)))
    }

    async fn merge_default_into_branch_ci(
        &self,
        branch: &str,
        expected_sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
        auto_ci: bool,
    ) -> Result<(crate::ports::UpdateMerge, bool), String> {
        *self.last_auto_ci.lock().unwrap() = Some(auto_ci);
        let out = self
            .merge_default_into_branch(branch, expected_sha, repo_dir, git_dir)
            .await?;
        Ok((out, self.ci_skipped.load(Ordering::SeqCst)))
    }

    async fn ci_failure(&self, _head_sha: &str, _branch: &str) -> Result<crate::ports::CiFailure, String> {
        Ok(self
            .ci_failure_info
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_default())
    }

    async fn ci_base_failures(&self) -> Result<Vec<String>, String> {
        Ok(self.ci_base_failure_names.lock().unwrap().clone())
    }

    async fn ci_rerun(&self, head_sha: &str, branch: &str) -> Result<(), String> {
        self.ci_rerun_calls
            .lock()
            .unwrap()
            .push((head_sha.to_string(), branch.to_string()));
        Ok(())
    }

    async fn run_ci(&self, branch: &str) -> Result<(), String> {
        if self.fail_ci.load(Ordering::SeqCst) {
            return Err(self
                .ci_error
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| "CI could not be requested.".into()));
        }
        self.ci_branches.lock().unwrap().push(branch.to_string());
        Ok(())
    }

    async fn head_touches_ci_config(
        &self,
        _pr_number: u64,
        _branch: &str,
        _head_sha: &str,
    ) -> Result<bool, String> {
        Ok(self.head_touches_ci.load(Ordering::SeqCst))
    }

    async fn close_pr(&self, number: u64, sha: &str, branch: &str) -> Result<(), String> {
        if let Some(err) = self.fail_close.lock().unwrap().clone() {
            return Err(err);
        }
        let mut prs = self.prs.lock().unwrap();
        let Some((b, pr)) = prs.iter_mut().find(|(_, p)| p.number == number) else {
            return Err("The pull request was not found.".into());
        };
        if pr.state != PrState::Open {
            return Err("This pull request is not open.".into());
        }
        if b != branch {
            return Err("This pull request was not opened by the factory for this ticket.".into());
        }
        let head = self
            .branch_heads
            .lock()
            .unwrap()
            .get(branch)
            .cloned()
            .unwrap_or_else(|| format!("head-{number}"));
        if head != sha {
            return Err("The branch changed since you looked. Review it again.".into());
        }
        pr.state = PrState::Closed;
        Ok(())
    }

    async fn reopen_pr(&self, number: u64, branch: &str) -> Result<(), String> {
        if let Some(err) = self.fail_reopen.lock().unwrap().clone() {
            return Err(err);
        }
        let mut prs = self.prs.lock().unwrap();
        let Some((b, pr)) = prs.iter_mut().find(|(_, p)| p.number == number) else {
            return Err("The pull request was not found.".into());
        };
        if b != branch {
            return Err("This pull request was not opened by the factory for this ticket.".into());
        }
        if pr.state == PrState::Merged {
            return Err("This pull request is already merged.".into());
        }
        pr.state = PrState::Open;
        Ok(())
    }
}

pub struct FakeCluster {
    jobs: Mutex<HashMap<u64, FakeJob>>,
    pub start_calls: Mutex<usize>,
    pub deleted: Mutex<Vec<u64>>,
    pub fail_status: AtomicBool,
    pub fail_logs: AtomicBool,
    pub fail_start: AtomicBool,
    pub fail_delete: AtomicBool,
    pub timeouts: Mutex<HashMap<u64, u64>>,
}

struct FakeJob {
    token: String,
    status: JobStatus,
    logs: Vec<String>,
}

impl Default for FakeCluster {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeCluster {
    pub fn new() -> Self {
        Self {
            jobs: Mutex::new(HashMap::new()),
            start_calls: Mutex::new(0),
            deleted: Mutex::new(Vec::new()),
            fail_status: AtomicBool::new(false),
            fail_logs: AtomicBool::new(false),
            fail_start: AtomicBool::new(false),
            fail_delete: AtomicBool::new(false),
            timeouts: Mutex::new(HashMap::new()),
        }
    }

    pub fn set_status(&self, run: u64, status: JobStatus) {
        if let Some(j) = self.jobs.lock().unwrap().get_mut(&run) {
            j.status = status;
        }
    }

    pub fn push_log(&self, run: u64, line: &str) {
        if let Some(j) = self.jobs.lock().unwrap().get_mut(&run) {
            j.logs.push(line.to_string());
        }
    }

    pub fn token(&self, run: u64) -> Option<String> {
        self.jobs.lock().unwrap().get(&run).map(|j| j.token.clone())
    }

    pub fn status(&self, run: u64) -> Option<JobStatus> {
        self.jobs.lock().unwrap().get(&run).map(|j| j.status.clone())
    }

    pub fn timeout_for(&self, run: u64) -> Option<u64> {
        self.timeouts.lock().unwrap().get(&run).copied()
    }
}

#[async_trait]
impl Cluster for FakeCluster {
    async fn start_job(&self, run: u64, token: &str, timeout_secs: u64) -> Result<(), String> {
        if self.fail_start.load(Ordering::SeqCst) {
            return Err("The cluster could not start the job.".into());
        }
        self.timeouts.lock().unwrap().insert(run, timeout_secs);
        *self.start_calls.lock().unwrap() += 1;
        let mut jobs = self.jobs.lock().unwrap();
        jobs.entry(run).or_insert_with(|| FakeJob {
            token: token.to_string(),
            status: JobStatus::Pending,
            logs: Vec::new(),
        });
        Ok(())
    }

    async fn job_status(&self, run: u64) -> Result<JobStatus, String> {
        if self.fail_status.load(Ordering::SeqCst) {
            return Err("The cluster status could not be read.".into());
        }
        Ok(self
            .jobs
            .lock()
            .unwrap()
            .get(&run)
            .map(|j| j.status.clone())
            .unwrap_or(JobStatus::Missing))
    }

    async fn logs(&self, run: u64, since: u64) -> Result<Vec<String>, String> {
        if self.fail_logs.load(Ordering::SeqCst) {
            return Err("The cluster logs could not be read.".into());
        }
        Ok(self
            .jobs
            .lock()
            .unwrap()
            .get(&run)
            .map(|j| j.logs.iter().skip(since as usize).cloned().collect())
            .unwrap_or_default())
    }

    async fn delete_job(&self, run: u64) -> Result<(), String> {
        if self.fail_delete.load(Ordering::SeqCst) {
            return Err("The cluster could not delete the job.".into());
        }
        self.jobs.lock().unwrap().remove(&run);
        self.deleted.lock().unwrap().push(run);
        Ok(())
    }
}

#[derive(Default)]
pub struct FakeGate {
    tokens: Mutex<HashMap<u64, String>>,
    spent: Mutex<HashMap<u64, f64>>,
    pub revoked: Mutex<Vec<u64>>,
    counter: AtomicU64,
}

impl FakeGate {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_spent(&self, run: u64, usd: f64) {
        self.spent.lock().unwrap().insert(run, usd);
    }

    pub fn token(&self, run: u64) -> Option<String> {
        self.tokens.lock().unwrap().get(&run).cloned()
    }
}

#[async_trait]
impl Gate for FakeGate {
    async fn issue(&self, run: u64, _cap_usd: f64) -> Result<String, String> {
        let mut tokens = self.tokens.lock().unwrap();
        if let Some(t) = tokens.get(&run) {
            return Ok(t.clone());
        }
        let n = self.counter.fetch_add(1, Ordering::SeqCst) + 1;
        let t = format!("tok-{run}-{n}");
        tokens.insert(run, t.clone());
        Ok(t)
    }

    async fn spent(&self, run: u64) -> Result<f64, String> {
        Ok(self.spent.lock().unwrap().get(&run).copied().unwrap_or(0.0))
    }

    async fn revoke(&self, run: u64) -> Result<(), String> {
        self.revoked.lock().unwrap().push(run);
        Ok(())
    }
}

#[derive(Default)]
pub struct FakeWorkspace {
    pub tasks: Mutex<HashMap<u64, Task>>,
    results: Mutex<HashMap<u64, AgentResult>>,
    pub removed: Mutex<Vec<u64>>,
    pub fail_remove: AtomicBool,
    pub remove_delay_ms: AtomicU64,
}

impl FakeWorkspace {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_result(&self, run: u64, result: AgentResult) {
        self.results.lock().unwrap().insert(run, result);
    }
}

#[async_trait]
impl Workspace for FakeWorkspace {
    async fn write_task(&self, run: u64, task: &Task) -> Result<(), String> {
        self.tasks.lock().unwrap().insert(run, task.clone());
        Ok(())
    }

    async fn read_result(&self, run: u64) -> Result<Option<AgentResult>, String> {
        Ok(self.results.lock().unwrap().get(&run).cloned())
    }

    async fn remove(&self, run: u64) -> Result<(), String> {
        let delay = self.remove_delay_ms.load(Ordering::SeqCst);
        if delay > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
        }
        if self.fail_remove.load(Ordering::SeqCst) {
            return Err("Could not remove the run folder.".into());
        }
        self.tasks.lock().unwrap().remove(&run);
        self.results.lock().unwrap().remove(&run);
        self.removed.lock().unwrap().push(run);
        Ok(())
    }
}
