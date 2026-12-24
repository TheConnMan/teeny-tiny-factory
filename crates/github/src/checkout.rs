use super::*;

impl GitHub {
    pub(super) async fn setup_git_remote(&self, git_dir: &Path) -> Result<(), Error> {
        fs::create_dir_all(git_dir)
            .map_err(|_| Error::Refused("Could not create the git directory".into()))?;
        if !git_dir.join("HEAD").exists() {
            let mut args = git_base_args_with(None, None, &["init", "--bare"]);
            args.push(git_dir.as_os_str().to_os_string());
            self.git(&args, None, None, &[], 30).await?;
        }
        let remote = self.remote_url();
        let _ = self
            .git(&git_base_args_with(Some(git_dir), None, &["remote", "remove", "origin"]), None, None, &[], 30)
            .await;
        let mut add = git_base_args_with(Some(git_dir), None, &["remote", "add", "origin"]);
        add.push(remote.into());
        self.git(&add, None, None, &[], 30).await?;
        Ok(())
    }

    pub(super) async fn fetch_ref_head(&self, git_dir: &Path, token: &str, refspec: &str) -> Result<String, Error> {
        self.git(
            &git_base_args_with(Some(git_dir), None, &["fetch", "--no-tags", "origin", refspec]),
            None,
            Some(token),
            &[],
            GIT_TIMEOUT,
        )
        .await?;
        let out = self
            .git(&git_base_args_with(Some(git_dir), None, &["rev-parse", "FETCH_HEAD"]), None, None, &[], 30)
            .await?;
        let sha = String::from_utf8_lossy(&out).trim().to_string();
        if sha.is_empty() {
            return Err(Error::Git("Could not resolve the fetched commit".into()));
        }
        Ok(sha)
    }

    pub(super) async fn checkout_tree_at(&self, repo_dir: &Path, git_dir: &Path, refspec: &str, sha: &str) -> Result<(), Error> {
        fs::create_dir_all(repo_dir)
            .map_err(|_| Error::Refused("Could not create the work tree directory".into()))?;
        self.git(
            &git_base_args_with(Some(git_dir), None, &["update-ref", refspec, sha]),
            None,
            None,
            &[],
            30,
        )
        .await?;
        self.git(
            &git_base_args_with(Some(git_dir), None, &["symbolic-ref", "HEAD", refspec]),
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
        Ok(())
    }

    pub(super) fn is_moved_branch_error(err: &Error) -> bool {
        let low = err.to_string().to_ascii_lowercase();
        low.contains("branch changed")
            || low.contains("non-fast-forward")
            || low.contains("fetch first")
            || low.contains("rejected")
            || low.contains("failed to push")
    }

    pub async fn checkout_branch(
        &self,
        branch: &str,
        _expected_sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
    ) -> Result<String, Error> {
        validate_branch(self, branch).await?;
        let token = self.installation_token().await?;
        let default = self.default_branch(&token).await?;
        if branch == default {
            return Err(Error::Refused("Refusing to check out the default branch".into()));
        }
        self.setup_git_remote(git_dir).await?;
        let refspec = format!("refs/heads/{}", branch);
        let branch_sha = self.fetch_ref_head(git_dir, &token, &refspec).await?;
        self.checkout_tree_at(repo_dir, git_dir, &refspec, &branch_sha).await?;
        Ok(branch_sha)
    }

    pub async fn branch_diff(
        &self,
        _repo_dir: &Path,
        git_dir: &Path,
        base_sha: &str,
        head_sha: &str,
    ) -> Result<String, Error> {
        let out = self
            .git(
                &git_base_args_with(
                    Some(git_dir),
                    None,
                    &["diff", "--no-color", "--no-ext-diff", "--unified=3", base_sha, head_sha],
                ),
                None,
                None,
                &[],
                GIT_TIMEOUT,
            )
            .await?;
        Ok(String::from_utf8_lossy(&out).to_string())
    }

    pub async fn publish_branch_update(
        &self,
        repo_dir: &Path,
        git_dir: &Path,
        branch: &str,
        old_sha: &str,
        message: &str,
    ) -> Result<PublishOutcome, Error> {
        Ok(self
            .publish_branch_update_with_ci(repo_dir, git_dir, branch, old_sha, message, false)
            .await?
            .0)
    }

    pub async fn publish_branch_update_with_ci(
        &self,
        repo_dir: &Path,
        git_dir: &Path,
        branch: &str,
        old_sha: &str,
        message: &str,
        auto_ci: bool,
    ) -> Result<(PublishOutcome, bool), Error> {
        validate_branch(self, branch).await?;
        let token = self.installation_token().await?;
        let bot = self.bot_identity(&token).await?;
        let old_sha = if old_sha.trim().is_empty() {
            self.git(&git_base_args_with(Some(git_dir), None, &["rev-parse", "HEAD"]), None, None, &[], 30)
                .await
                .map(|o| String::from_utf8_lossy(&o).trim().to_string())?
        } else {
            old_sha.to_string()
        };
        clean_untrusted(repo_dir, repo_dir)?;
        let base_tree = self
            .git(&git_base_args_with(Some(git_dir), None, &["rev-parse", &format!("{}^{{tree}}", old_sha)]), None, None, &[], 30)
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())?;
        let base_ls = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["ls-tree", "-r", "-z", "--full-tree", &old_sha]),
                None,
                None,
                &[],
                30,
            )
            .await?;
        let base_entries = parse_ls_tree(&base_ls)?;
        let files = collect_files(repo_dir)?;
        let mut new_entries: HashMap<String, (String, String)> = HashMap::new();
        for (path, mode, content) in files {
            let sha = self.hash_object(git_dir, &content).await?;
            new_entries.insert(path, (mode, sha));
        }
        let untracked: Vec<String> = new_entries
            .keys()
            .filter(|p| !base_entries.contains_key(*p))
            .cloned()
            .collect();
        let ignored = self.base_gitignored(git_dir, &base_entries, &untracked).await?;
        new_entries.retain(|path, _| {
            !is_generated_path(path) && !(ignored.contains(path) && !base_entries.contains_key(path))
        });
        for (path, entry) in &base_entries {
            if is_generated_path(path) {
                new_entries.insert(path.clone(), entry.clone());
            }
        }
        let mut all_paths: HashSet<&String> = base_entries.keys().collect();
        all_paths.extend(new_entries.keys());
        for path in all_paths {
            if path.starts_with(".github/workflows/")
                && base_entries.get(path) != new_entries.get(path)
            {
                return Err(Error::Refused(
                    "Changes under .github/workflows are not allowed".into(),
                ));
            }
        }
        self.git(
            &git_base_args_with(Some(git_dir), None, &["read-tree", "--empty"]),
            None,
            None,
            &[],
            30,
        )
        .await?;
        let mut entries: Vec<(&String, &(String, String))> = new_entries.iter().collect();
        entries.sort_by(|a, b| a.0.cmp(b.0));
        let mut index_data = Vec::new();
        for (path, (mode, sha)) in entries {
            index_data.extend_from_slice(format!("{} {}\t{}\0", mode, sha, path).as_bytes());
        }
        self.git(
            &git_base_args_with(Some(git_dir), None, &["update-index", "-z", "--index-info"]),
            Some(&index_data),
            None,
            &[],
            60,
        )
        .await?;
        let new_tree = self
            .git(&git_base_args_with(Some(git_dir), None, &["write-tree"]), None, None, &[], 30)
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())?;
        if new_tree == base_tree {
            return Ok((PublishOutcome::NoChanges, false));
        }
        let default = self.default_branch(&token).await?;
        if default != branch {
            let default_ref = format!("refs/heads/{}", default);
            let default_sha = self.fetch_ref_head(git_dir, &token, &default_ref).await?;
            let merge_base = self.git_merge_base(git_dir, &default_sha, &old_sha).await?;
            let before_pr = self.diff_name_list(git_dir, &merge_base, &old_sha).await?;
            let before_main = self.diff_name_list(git_dir, &default_sha, &old_sha).await?;
            let after_main = self.diff_name_list(git_dir, &default_sha, &new_tree).await?;
            if !before_main.is_empty() && after_main.is_empty() {
                return Err(Error::Refused(
                    "The update would drop all of the pull request's changes; refusing to push".into(),
                ));
            }
            if !before_pr.is_empty() {
                let new_entries = self.ls_tree_entries(git_dir, &new_tree).await?;
                let default_entries = self.ls_tree_entries(git_dir, &default_sha).await?;
                let kept = before_pr
                    .iter()
                    .any(|p| new_entries.get(p) != default_entries.get(p));
                if !kept {
                    return Err(Error::Refused(
                        "The update would drop all of the pull request's changes; refusing to push".into(),
                    ));
                }
            }
        }
        let skip_ci = !auto_ci || entries_touch_ci(&base_entries, &new_entries);
        let full_message = apply_skip_ci(message, skip_ci);
        let args = git_base_args_with(
            Some(git_dir),
            None,
            &["commit-tree", &new_tree, "-p", &old_sha, "-F", "-"],
        );
        let env = [
            ("GIT_AUTHOR_NAME", bot.login.as_str()),
            ("GIT_AUTHOR_EMAIL", bot.email.as_str()),
            ("GIT_COMMITTER_NAME", bot.login.as_str()),
            ("GIT_COMMITTER_EMAIL", bot.email.as_str()),
        ];
        let out = self.git(&args, Some(full_message.as_bytes()), None, &env, 60).await?;
        let new_sha = String::from_utf8_lossy(&out).trim().to_string();
        let current = self.remote_branch_sha(git_dir, &token, branch).await?;
        if current != old_sha {
            return Err(Error::Refused(
                "The branch changed since you looked. Review it again".into(),
            ));
        }
        let refspec = format!("{}:refs/heads/{}", new_sha, branch);
        self.git(
            &git_base_args_with(Some(git_dir), None, &["push", "origin", &refspec]),
            None,
            Some(&token),
            &[],
            GIT_TIMEOUT,
        )
        .await
        .map_err(|e| {
            if Self::is_moved_branch_error(&e) {
                Error::Refused("The branch changed since you looked. Review it again".into())
            } else {
                e
            }
        })?;
        let _ = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["update-ref", &format!("refs/heads/{}", branch), &new_sha]),
                None,
                None,
                &[],
                30,
            )
            .await;
        Ok((PublishOutcome::Pushed { sha: new_sha }, skip_ci))
    }
}
