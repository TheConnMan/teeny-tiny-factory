use super::*;

impl GitHub {
    pub async fn prepare_conflict(
        &self,
        branch: &str,
        sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
    ) -> Result<ConflictPrep, Error> {
        Ok(self
            .prepare_conflict_with_ci(branch, sha, repo_dir, git_dir, false)
            .await?
            .0)
    }

    pub async fn prepare_conflict_with_ci(
        &self,
        branch: &str,
        sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
        auto_ci: bool,
    ) -> Result<(ConflictPrep, bool), Error> {
        validate_branch(self, branch).await?;
        let token = self.installation_token().await?;
        let bot = self.bot_identity(&token).await?;
        let default = self.default_branch(&token).await?;
        fs::create_dir_all(repo_dir)
            .map_err(|_| Error::Refused("Could not create the work tree directory".into()))?;
        self.setup_git_remote(git_dir).await?;
        let reference = format!("refs/heads/{branch}");
        if self.remote_branch_sha(git_dir, &token, branch).await? != sha
            || self.fetch_ref_head(git_dir, &token, &reference).await? != sha {
            return Err(moved());
        }
        let main = format!("refs/heads/{default}");
        let default_sha = self.fetch_ref_head(git_dir, &token, &main).await?;
        let base = self.git_merge_base(git_dir, sha, &default_sha).await?;
        if base == default_sha {
            return Ok((ConflictPrep {
                clean: true,
                new_sha: sha.into(),
                conflict_files: vec![],
                default_changes: vec![],
                default_sha,
                up_to_date: true,
            }, false));
        }
        self.checkout_tree_at(repo_dir, git_dir, &reference, sha).await?;
        let range = format!("{base}..{default_sha}");
        let log = self.local(git_dir, &["log", "--format=%h %s", &range]).await?;
        let default_changes = String::from_utf8_lossy(&log).lines().map(str::trim)
            .filter(|l| !l.is_empty()).map(String::from).collect();
        let work = |args: &[&str]| git_base_args_with(Some(git_dir), Some(repo_dir), args);
        let args = work(&["merge", "--no-commit", "--no-ff", "-m", "Merge default branch", &default_sha]);
        let mut env = bot.env().to_vec();
        env.push(("GIT_MERGE_AUTOEDIT", "no"));
        let output = self.git_run(&args, None, None, &env, 60).await?;
        let clean = output.status.success();
        let mut conflict_files = Vec::new();
        let (new_sha, skipped) = if clean {
            let message = format!("Merge {default} into {branch}");
            let (tree, skip, _) = self.snapshot(repo_dir, git_dir, sha, Some(&default_sha), auto_ci).await?;
            let id = self.commit(git_dir, &tree, &[sha, &default_sha], &message, &bot, skip).await?;
            self.push_update(git_dir, &token, branch, sha, &id).await?;
            (id, skip)
        } else {
            let diff = work(&["diff", "--name-only", "--diff-filter=U", "-z"]);
            let out = self.git(&diff, None, None, &[], 30).await?;
            conflict_files.extend(String::from_utf8_lossy(&out).split_terminator('\0').map(String::from));
            if conflict_files.is_empty() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let line = stderr.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("merge failed");
                return Err(Error::Refused(format!("Could not merge the default branch: {line}")));
            }
            (String::new(), false)
        };
        Ok((ConflictPrep {
            clean,
            new_sha,
            conflict_files,
            default_changes,
            default_sha,
            up_to_date: false,
        }, skipped))
    }

    pub async fn finish_conflict(
        &self,
        branch: &str,
        sha: &str,
        message: &str,
        repo_dir: &Path,
        git_dir: &Path,
    ) -> Result<ConflictFinish, Error> {
        Ok(self
            .finish_conflict_with_ci(branch, sha, message, repo_dir, git_dir, false)
            .await?
            .0)
    }

    pub async fn finish_conflict_with_ci(
        &self,
        branch: &str,
        sha: &str,
        message: &str,
        repo_dir: &Path,
        git_dir: &Path,
        auto_ci: bool,
    ) -> Result<(ConflictFinish, bool), Error> {
        validate_branch(self, branch).await?;
        let token = self.installation_token().await?;
        let bot = self.bot_identity(&token).await?;
        let markers = find_conflict_markers(repo_dir)?;
        if !markers.is_empty() {
            return Err(Error::Refused(format!(
                "Conflict markers are still left in {}",
                markers.join(", ")
            )));
        }
        let merge_head = fs::read_to_string(git_dir.join("MERGE_HEAD"))
            .ok()
            .and_then(|s| s.lines().map(str::trim).find(|l| !l.is_empty()).map(String::from))
            .unwrap_or_default();
        if merge_head.is_empty() {
            self.setup_git_remote(git_dir).await?;
            let current_head = self.remote_branch_sha(git_dir, &token, branch).await?;
            if current_head.is_empty() {
                return Err(Error::Refused(
                    "The pull request branch could not be read".into(),
                ));
            }
            let (prep, skipped) = self
                .prepare_conflict_with_ci(branch, &current_head, repo_dir, git_dir, auto_ci)
                .await?;
            if prep.clean {
                return Ok((
                    ConflictFinish {
                        new_sha: prep.new_sha,
                        default_sha: prep.default_sha,
                        up_to_date: prep.up_to_date,
                    },
                    skipped,
                ));
            }
            return Err(Error::Refused(
                "The branch or default branch moved; the conflict was redone from the new heads".into(),
            ));
        }
        let (tree, skipped, _) = self.snapshot(repo_dir, git_dir, sha, Some(&merge_head), auto_ci).await?;
        let new_sha = self.commit(git_dir, &tree, &[sha, &merge_head], message, &bot, skipped).await?;
        self.push_update(git_dir, &token, branch, sha, &new_sha).await?;
        Ok((
            ConflictFinish {
                new_sha,
                default_sha: merge_head,
                up_to_date: false,
            },
            skipped,
        ))
    }
}
