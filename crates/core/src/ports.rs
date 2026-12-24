use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub type PortResult<T> = Result<T, String>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LabelEvent {
    pub id: u64,
    pub actor: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub url: String,
    pub author: String,
    pub created_at: i64,
    pub label_event: Option<LabelEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comment {
    pub id: u64,
    pub author: String,
    pub is_bot: bool,
    pub body: String,
    pub created_at: i64,
    pub url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PrState {
    Open,
    Merged,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequest {
    pub number: u64,
    pub url: String,
    pub state: PrState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestDetails {
    pub number: u64,
    pub url: String,
    pub state: PrState,
    #[serde(default)]
    pub head_sha: String,
    #[serde(default)]
    pub mergeable: Option<bool>,
    #[serde(default)]
    pub merge_state: String,
    #[serde(default)]
    pub base_ref: String,
    #[serde(default)]
    pub head_ref: String,
    #[serde(default)]
    pub additions: Option<i64>,
    #[serde(default)]
    pub deletions: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeOutcome {
    Merged,
    AlreadyMerged,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ConflictPrep {
    pub clean: bool,
    pub new_sha: String,
    pub conflict_files: Vec<String>,
    pub default_changes: Vec<String>,
    #[serde(default)]
    pub default_sha: String,
    #[serde(default)]
    pub up_to_date: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct UpdateMerge {
    pub clean: bool,
    /// The branch head that was actually merged (may differ if the branch moved).
    pub head_sha: String,
    /// The new branch head after a clean merge, or the existing head when already merged.
    pub new_sha: String,
    pub conflict_files: Vec<String>,
    pub default_changes: Vec<String>,
    pub default_sha: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ConflictFinish {
    pub new_sha: String,
    #[serde(default)]
    pub default_sha: String,
    #[serde(default)]
    pub up_to_date: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CiInfo {
    pub has_workflows: bool,
    pub state: String,
    pub url: String,
    pub note: String,
    #[serde(default)]
    pub infra: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CiFailure {
    pub failed_jobs: Vec<String>,
    pub logs: String,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AgentCheck {
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub passed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepairOutcome {
    Fine,
    Restored {
        new_sha: String,
        conflict: bool,
        conflict_files: Vec<String>,
        default_sha: String,
        restored_base: String,
        merge_base: String,
    },
}

impl Default for RepairOutcome {
    fn default() -> Self {
        RepairOutcome::Fine
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PublishOutcome {
    Pushed,
    NoChanges,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "reason", rename_all = "lowercase")]
pub enum JobStatus {
    Pending,
    Running,
    Succeeded,
    Failed(String),
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskComment {
    pub author: String,
    pub text: String,
    #[serde(default)]
    pub answer: bool,
    #[serde(default)]
    pub allowed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct WorkflowStep {
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default, rename = "do")]
    pub do_text: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub started_at: i64,
    #[serde(default)]
    pub ended_at: i64,
    #[serde(default)]
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub run: u64,
    pub number: u64,
    pub title: String,
    pub body: String,
    pub comments: Vec<TaskComment>,
    pub planner_model: String,
    pub implementer_model: String,
    pub gate_url: String,
    pub proxy_url: String,
    pub scripted: bool,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub conflict_files: Vec<String>,
    #[serde(default)]
    pub conflicting_files: Vec<String>,
    #[serde(default)]
    pub pr_summary: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub default_changes: Vec<String>,
    #[serde(default)]
    pub default_branch_changes: Vec<String>,
    #[serde(default)]
    pub conflict_retry: bool,
    #[serde(default)]
    pub earlier_plan: String,
    #[serde(default)]
    pub request: String,
    #[serde(default)]
    pub ci_failures: String,
    #[serde(default)]
    pub pr_diff: String,
    #[serde(default)]
    pub lost_lines: String,
    #[serde(default)]
    pub steps: Vec<WorkflowStep>,
    #[serde(default)]
    pub check_command: String,
    #[serde(default)]
    pub setup_command: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AgentResult {
    #[serde(default)]
    pub outcome: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub question: String,
    #[serde(default)]
    pub recommendation: String,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub plan: String,
    #[serde(default)]
    pub tested: Vec<String>,
    #[serde(default)]
    pub untested: Vec<String>,
    #[serde(default)]
    pub decisions: Vec<String>,
    #[serde(default)]
    pub unfinished: bool,
    #[serde(default)]
    pub check: Option<AgentCheck>,
}

#[async_trait]
pub trait Forge: Send + Sync {
    /// Open issues carrying the label, each with the newest `labeled` event for it.
    async fn list_labelled_issues(&self, label: &str) -> PortResult<Vec<Issue>>;
    async fn comments(&self, number: u64) -> PortResult<Vec<Comment>>;
    /// The login of our own app bot, if known.
    async fn own_login(&self) -> PortResult<String> {
        Ok("factory-bot".into())
    }
    /// Find a comment carrying `marker` that was posted by the bot. Only bot-authored comments count as our own.
    async fn find_comment(&self, number: u64, marker: &str) -> PortResult<Option<Comment>>;
    async fn post_comment(&self, number: u64, body: &str) -> PortResult<Comment>;
    /// Post a comment as the signed-in GitHub person when their stored token is available.
    /// Ok(None) means no user token is available; Err means the user post failed.
    async fn post_comment_as(
        &self,
        _number: u64,
        _body: &str,
        _login: &str,
    ) -> PortResult<Option<Comment>> {
        Ok(None)
    }
    /// Clone the repo into repo_dir using the private git_dir; returns base sha.
    async fn checkout(&self, repo_dir: &Path, git_dir: &Path) -> PortResult<String>;
    async fn publish(
        &self,
        repo_dir: &Path,
        git_dir: &Path,
        branch: &str,
        base: &str,
        message: &str,
    ) -> PortResult<PublishOutcome>;
    async fn find_pr(&self, branch: &str) -> PortResult<Option<PullRequest>>;
    async fn open_pr(&self, branch: &str, title: &str, body: &str) -> PortResult<PullRequest>;
    async fn pr_state(&self, number: u64) -> PortResult<PrState>;
    async fn pr_details(&self, number: u64) -> PortResult<PullRequestDetails> {
        let state = self.pr_state(number).await?;
        Ok(PullRequestDetails {
            number,
            url: String::new(),
            state,
            head_sha: String::new(),
            mergeable: None,
            merge_state: String::new(),
            base_ref: String::new(),
            head_ref: String::new(),
            additions: None,
            deletions: None,
        })
    }
    async fn merge_pr(
        &self,
        _number: u64,
        _sha: &str,
        _branch: &str,
        _title: &str,
        _message: &str,
    ) -> PortResult<MergeOutcome> {
        Err("Merging is not available.".into())
    }
    async fn ci_info(
        &self,
        _number: u64,
        _branch: &str,
        _head_sha: &str,
        _pr_url: &str,
    ) -> PortResult<CiInfo> {
        Ok(CiInfo::default())
    }
    async fn prepare_conflict(
        &self,
        _branch: &str,
        _sha: &str,
        _repo_dir: &Path,
        _git_dir: &Path,
    ) -> PortResult<ConflictPrep> {
        Err("Fixing conflicts is not available.".into())
    }
    async fn prepare_update(
        &self,
        branch: &str,
        sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
    ) -> PortResult<ConflictPrep> {
        self.prepare_conflict(branch, sha, repo_dir, git_dir).await
    }
    /// Quick conflict probe in the trusted checkout using git merge-tree after
    /// one fetch. It never checks out files and never pushes.
    async fn probe_update(
        &self,
        branch: &str,
        sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
    ) -> PortResult<ConflictPrep> {
        self.prepare_update(branch, sha, repo_dir, git_dir).await
    }
    /// Deterministic merge of the default branch into an open PR branch in the
    /// trusted checkout. Clean merges are committed and pushed without force;
    /// a moved branch is refetched and redone. Conflicts are left for the queue.
    async fn merge_default_into_branch(
        &self,
        _branch: &str,
        _expected_sha: &str,
        _repo_dir: &Path,
        _git_dir: &Path,
    ) -> PortResult<UpdateMerge> {
        Err("Updating the default branch is not available.".into())
    }
    /// Check out an existing PR branch at its current remote head for a follow-up run.
    async fn checkout_branch(
        &self,
        _branch: &str,
        _expected_sha: &str,
        _repo_dir: &Path,
        _git_dir: &Path,
    ) -> PortResult<String> {
        Err("Checking out a branch is not available.".into())
    }
    /// The pull request's diff against its base commit in the trusted checkout.
    async fn branch_diff(
        &self,
        _repo_dir: &Path,
        _git_dir: &Path,
        _base_sha: &str,
        _head_sha: &str,
    ) -> PortResult<String> {
        Ok(String::new())
    }
    /// Whether the pull request branch has any own changes against the default branch.
    async fn pr_has_diff(
        &self,
        _branch: &str,
        _head_sha: &str,
        _repo_dir: &Path,
        _git_dir: &Path,
    ) -> PortResult<bool> {
        Ok(true)
    }
    /// One-time repair for a branch whose bot merge dropped changes.
    async fn repair_lost_changes(
        &self,
        _branch: &str,
        _head_sha: &str,
        _repo_dir: &Path,
        _git_dir: &Path,
        _auto_ci: bool,
    ) -> PortResult<RepairOutcome> {
        Ok(RepairOutcome::Fine)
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
    ) -> PortResult<ConflictPrep> {
        self.prepare_conflict(branch, sha, repo_dir, git_dir).await
    }
    async fn finish_repair_conflict_ci(
        &self,
        branch: &str,
        head_sha: &str,
        _restored_sha: &str,
        default_sha: &str,
        _merge_base: &str,
        message: &str,
        repo_dir: &Path,
        git_dir: &Path,
        auto_ci: bool,
    ) -> PortResult<(ConflictFinish, bool)> {
        let _ = default_sha;
        self.finish_conflict_ci(branch, head_sha, message, repo_dir, git_dir, auto_ci)
            .await
    }
    /// Publish the worktree changes on top of an existing PR branch without force.
    async fn publish_branch_update(
        &self,
        _repo_dir: &Path,
        _git_dir: &Path,
        _branch: &str,
        _old_sha: &str,
        _message: &str,
    ) -> PortResult<PublishOutcome> {
        Err("Updating a pull request branch is not available.".into())
    }
    async fn default_head(&self) -> PortResult<String> {
        Ok(String::new())
    }
    async fn default_branch(&self) -> PortResult<String> {
        Ok(String::new())
    }
    async fn head_by(&self, _sha: &str) -> PortResult<String> {
        Ok(String::new())
    }
    async fn finish_conflict(
        &self,
        _branch: &str,
        _sha: &str,
        _message: &str,
        _repo_dir: &Path,
        _git_dir: &Path,
    ) -> PortResult<ConflictFinish> {
        Err("Fixing conflicts is not available.".into())
    }
    async fn run_ci(&self, branch: &str) -> PortResult<()>;
    /// The repository's workflow file text on the default branch, size-capped, empty when absent.
    async fn workflow_text(&self) -> PortResult<String> {
        Ok(String::new())
    }
    async fn workflow_text_at(&self, _sha: &str) -> PortResult<String> {
        self.workflow_text().await
    }
    async fn repo_has_ci(&self) -> PortResult<bool> {
        Ok(false)
    }
    async fn ci_failure(&self, _head_sha: &str, _branch: &str) -> PortResult<CiFailure> {
        Ok(CiFailure::default())
    }
    async fn ci_base_failures(&self) -> PortResult<Vec<String>> {
        Ok(Vec::new())
    }
    async fn ci_rerun(&self, _head_sha: &str, _branch: &str) -> PortResult<()> {
        Err("Rerunning CI is not available.".into())
    }
    async fn head_touches_ci_config(
        &self,
        _pr_number: u64,
        _branch: &str,
        _head_sha: &str,
    ) -> PortResult<bool> {
        Ok(false)
    }
    async fn close_pr(&self, _number: u64, _sha: &str, _branch: &str) -> PortResult<()> {
        Err("Closing pull requests is not available.".into())
    }
    async fn reopen_pr(&self, _number: u64, _branch: &str) -> PortResult<()> {
        Err("Reopening pull requests is not available.".into())
    }
    /// CI-aware commit variants; the bool result is true when CI was skipped by the guard.
    async fn publish_ci(
        &self,
        repo_dir: &Path,
        git_dir: &Path,
        branch: &str,
        base: &str,
        message: &str,
        _auto_ci: bool,
    ) -> PortResult<(PublishOutcome, bool)> {
        Ok((self.publish(repo_dir, git_dir, branch, base, message).await?, false))
    }
    async fn publish_branch_update_ci(
        &self,
        repo_dir: &Path,
        git_dir: &Path,
        branch: &str,
        old_sha: &str,
        message: &str,
        _auto_ci: bool,
    ) -> PortResult<(PublishOutcome, bool)> {
        Ok((
            self.publish_branch_update(repo_dir, git_dir, branch, old_sha, message)
                .await?,
            false,
        ))
    }
    async fn prepare_conflict_ci(
        &self,
        branch: &str,
        sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
        _auto_ci: bool,
    ) -> PortResult<(ConflictPrep, bool)> {
        Ok((self.prepare_conflict(branch, sha, repo_dir, git_dir).await?, false))
    }
    async fn finish_conflict_ci(
        &self,
        branch: &str,
        sha: &str,
        message: &str,
        repo_dir: &Path,
        git_dir: &Path,
        _auto_ci: bool,
    ) -> PortResult<(ConflictFinish, bool)> {
        Ok((
            self.finish_conflict(branch, sha, message, repo_dir, git_dir)
                .await?,
            false,
        ))
    }
    async fn merge_default_into_branch_ci(
        &self,
        branch: &str,
        expected_sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
        _auto_ci: bool,
    ) -> PortResult<(UpdateMerge, bool)> {
        Ok((
            self.merge_default_into_branch(branch, expected_sha, repo_dir, git_dir)
                .await?,
            false,
        ))
    }
}

#[async_trait]
pub trait Cluster: Send + Sync {
    /// Idempotent by job name derived from run.
    async fn start_job(&self, run: u64, token: &str, timeout_secs: u64) -> PortResult<()>;
    async fn job_status(&self, run: u64) -> PortResult<JobStatus>;
    /// Lines strictly after `since` (a line index), safe to reread after restart.
    async fn logs(&self, run: u64, since: u64) -> PortResult<Vec<String>>;
    async fn delete_job(&self, run: u64) -> PortResult<()>;
}

#[async_trait]
pub trait Gate: Send + Sync {
    /// Returns a per-run token; same run returns the same token.
    async fn issue(&self, run: u64, cap_usd: f64) -> PortResult<String>;
    /// Returns a per-run token tied to exactly the models this run was started with.
    async fn issue_with_models(
        &self,
        run: u64,
        cap_usd: f64,
        _models: &[String],
    ) -> PortResult<String> {
        self.issue(run, cap_usd).await
    }
    async fn spent(&self, run: u64) -> PortResult<f64>;
    async fn revoke(&self, run: u64) -> PortResult<()>;
}

#[async_trait]
pub trait Workspace: Send + Sync {
    async fn write_task(&self, run: u64, task: &Task) -> PortResult<()>;
    /// Untrusted result.json; None when absent or unreadable.
    async fn read_result(&self, run: u64) -> PortResult<Option<AgentResult>>;
    async fn remove(&self, run: u64) -> PortResult<()>;
}
