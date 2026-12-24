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
            .prepare_conflict_inner(branch, sha, repo_dir, git_dir, false)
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
        self.prepare_conflict_inner(branch, sha, repo_dir, git_dir, auto_ci)
            .await
    }

    pub(super) async fn prepare_conflict_inner(
        &self,
        branch: &str,
        sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
        auto_ci: bool,
    ) -> Result<(ConflictPrep, bool), Error> {
        validate_branch(self, branch).await?;
        let token = self.installation_token().await?;
        let _bot = self.bot_identity(&token).await?;
        let default = self.default_branch(&token).await?;
        fs::create_dir_all(repo_dir)
            .map_err(|_| Error::Refused("Could not create the work tree directory".into()))?;
        fs::create_dir_all(git_dir)
            .map_err(|_| Error::Refused("Could not create the git directory".into()))?;
        if !git_dir.join("HEAD").exists() {
            let mut args = git_base_args_with(None, None, &["init", "--bare"]);
            args.push(git_dir.as_os_str().to_os_string());
            self.git(&args, None, None, &[], 30).await?;
        }
        let remote = self.remote_url();
        let _ = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["remote", "remove", "origin"]),
                None,
                None,
                &[],
                30,
            )
            .await;
        let mut add = git_base_args_with(Some(git_dir), None, &["remote", "add", "origin"]);
        add.push(remote.into());
        self.git(&add, None, None, &[], 30).await?;
        let current = self.remote_branch_sha(git_dir, &token, branch).await?;
        if current != sha {
            return Err(Error::Refused(
                "The branch changed since you looked. Review it again".into(),
            ));
        }
        let refspec = format!("refs/heads/{}", branch);
        self.git(
            &git_base_args_with(Some(git_dir), None, &["fetch", "--no-tags", "origin", &refspec]),
            None,
            Some(&token),
            &[],
            GIT_TIMEOUT,
        )
        .await?;
        let fetched = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["rev-parse", "FETCH_HEAD"]),
                None,
                None,
                &[],
                30,
            )
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())?;
        if fetched != sha {
            return Err(Error::Refused(
                "The branch changed since you looked. Review it again".into(),
            ));
        }
        let default_ref = format!("refs/heads/{}", default);
        self.git(
            &git_base_args_with(Some(git_dir), None, &["fetch", "--no-tags", "origin", &default_ref]),
            None,
            Some(&token),
            &[],
            GIT_TIMEOUT,
        )
        .await?;
        let default_sha = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["rev-parse", "FETCH_HEAD"]),
                None,
                None,
                &[],
                30,
            )
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())?;
        let ancestor = self
            .git_run(
                &git_base_args_with(
                    Some(git_dir),
                    None,
                    &["merge-base", "--is-ancestor", &default_sha, sha],
                ),
                None,
                None,
                &[],
                30,
            )
            .await?;
        if ancestor.status.success() {
            return Ok((
                ConflictPrep {
                    clean: true,
                    new_sha: sha.to_string(),
                    conflict_files: Vec::new(),
                    default_changes: Vec::new(),
                    default_sha,
                    up_to_date: true,
                },
                false,
            ));
        }
        self.git(
            &git_base_args_with(Some(git_dir), None, &["update-ref", &refspec, sha]),
            None,
            None,
            &[],
            30,
        )
        .await?;
        self.git(
            &git_base_args_with(Some(git_dir), None, &["symbolic-ref", "HEAD", &refspec]),
            None,
            None,
            &[],
            30,
        )
        .await?;
        clear_dir(repo_dir)?;
        remove_any(&repo_dir.join(".git"));
        clear_merge_state(git_dir);
        self.git(
            &git_base_args_with(Some(git_dir), Some(repo_dir), &["read-tree", sha]),
            None,
            None,
            &[],
            30,
        )
        .await?;
        self.git(
            &git_base_args_with(Some(git_dir), Some(repo_dir), &["checkout-index", "-a", "-f"]),
            None,
            None,
            &[],
            GIT_TIMEOUT,
        )
        .await?;
        remove_any(&repo_dir.join(".git"));
        let merge_base = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["merge-base", sha, &default_sha]),
                None,
                None,
                &[],
                30,
            )
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())
            .unwrap_or_else(|_| sha.to_string());
        let log = self
            .git(
                &git_base_args_with(
                    Some(git_dir),
                    None,
                    &["log", "--format=%h %s", &format!("{merge_base}..{default_sha}")],
                ),
                None,
                None,
                &[],
                30,
            )
            .await?;
        let default_changes: Vec<String> = String::from_utf8_lossy(&log)
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect();
        let merge_out = self
            .git_run(
                &git_base_args_with(
                    Some(git_dir),
                    Some(repo_dir),
                    &[
                        "merge",
                        "--no-commit",
                        "--no-ff",
                        "-m",
                        "Merge default branch",
                        &default_sha,
                    ],
                ),
                None,
                None,
                &[
                    ("GIT_MERGE_AUTOEDIT", "no"),
                    ("GIT_AUTHOR_NAME", _bot.login.as_str()),
                    ("GIT_AUTHOR_EMAIL", _bot.email.as_str()),
                    ("GIT_COMMITTER_NAME", _bot.login.as_str()),
                    ("GIT_COMMITTER_EMAIL", _bot.email.as_str()),
                ],
                60,
            )
            .await?;
        if merge_out.status.success() {
            let bot = _bot;
            let (new_sha, skipped) = self
                .commit_conflict_worktree(
                    repo_dir,
                    git_dir,
                    sha,
                    &[sha, &default_sha],
                    &format!("Merge {} into {}", default, branch),
                    &bot,
                    auto_ci,
                )
                .await?;
            self.push_conflict_branch(git_dir, &token, branch, sha, &new_sha).await?;
            let _ = self
                .git(
                    &git_base_args_with(Some(git_dir), None, &["update-ref", &refspec, &new_sha]),
                    None,
                    None,
                    &[],
                    30,
                )
                .await;
            return Ok((
                ConflictPrep {
                    clean: true,
                    new_sha,
                    conflict_files: Vec::new(),
                    default_changes,
                    default_sha,
                    up_to_date: false,
                },
                skipped,
            ));
        }
        let files_out = self
            .git(
                &git_base_args_with(
                    Some(git_dir),
                    Some(repo_dir),
                    &["diff", "--name-only", "--diff-filter=U"],
                ),
                None,
                None,
                &[],
                30,
            )
            .await
            .unwrap_or_default();
        let conflict_files: Vec<String> = String::from_utf8_lossy(&files_out)
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect();
        if conflict_files.is_empty() {
            let stderr = String::from_utf8_lossy(&merge_out.stderr);
            let line = stderr.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("merge failed");
            return Err(Error::Refused(format!("Could not merge the default branch: {}", line)));
        }
        Ok((
            ConflictPrep {
                clean: false,
                new_sha: String::new(),
                conflict_files,
                default_changes,
                default_sha,
                up_to_date: false,
            },
            false,
        ))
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
                .prepare_conflict_inner(branch, &current_head, repo_dir, git_dir, auto_ci)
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
        let (new_sha, skipped) = self
            .commit_conflict_worktree(
                repo_dir,
                git_dir,
                sha,
                &[sha, &merge_head],
                message,
                &bot,
                auto_ci,
            )
            .await?;
        self.push_conflict_branch(git_dir, &token, branch, sha, &new_sha).await?;
        let refspec = format!("refs/heads/{}", branch);
        let _ = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["update-ref", &refspec, &new_sha]),
                None,
                None,
                &[],
                30,
            )
            .await;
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
