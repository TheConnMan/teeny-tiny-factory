use super::*;

impl GitHub {
    pub(super) async fn local(&self, dir: &Path, args: &[&str]) -> Result<Vec<u8>, Error> {
        self.git(&git_base_args_with(Some(dir), None, args), None, None, &[], 30).await
    }

    pub(super) async fn text(&self, dir: &Path, args: &[&str]) -> Result<String, Error> {
        Ok(String::from_utf8_lossy(&self.local(dir, args).await?).trim().into())
    }

    pub(super) async fn network(&self, dir: &Path, token: &str, args: &[&str]) -> Result<Vec<u8>, Error> {
        self.git(&git_base_args_with(Some(dir), None, args), None, Some(token), &[], GIT_TIMEOUT).await
    }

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
        self.network(git_dir, token, &["fetch", "--no-tags", "origin", refspec]).await?;
        self.fetched(git_dir).await
    }

    async fn fetched(&self, dir: &Path) -> Result<String, Error> {
        let sha = self.text(dir, &["rev-parse", "FETCH_HEAD"]).await?;
        if sha.is_empty() {
            return Err(Error::Git("Could not resolve the fetched commit".into()));
        }
        Ok(sha)
    }

    pub(super) async fn checkout_tree_at(&self, repo_dir: &Path, git_dir: &Path, refspec: &str, sha: &str) -> Result<(), Error> {
        fs::create_dir_all(repo_dir)
            .map_err(|_| Error::Refused("Could not create the work tree directory".into()))?;
        self.local(git_dir, &["update-ref", refspec, sha]).await?;
        self.local(git_dir, &["symbolic-ref", "HEAD", refspec]).await?;
        clear_dir(repo_dir)?;
        clear_merge_state(git_dir);
        for args in [&["read-tree", sha][..], &["checkout-index", "-a", "-f"]] {
            let cmd = git_base_args_with(Some(git_dir), Some(repo_dir), args);
            self.git(&cmd, None, None, &[], GIT_TIMEOUT).await?;
        }
        remove_any(&repo_dir.join(".git"));
        Ok(())
    }

    pub async fn checkout(&self, repo_dir: &Path, git_dir: &Path) -> Result<String, Error> {
        let token = self.installation_token().await?;
        self.setup_git_remote(git_dir).await?;
        let mut branch = String::from("main");
        for query in [&["ls-remote", "--symref", "origin", "HEAD"][..], &["ls-remote", "--symref", "origin"]] {
            let out = self.network(git_dir, &token, query).await?;
            let mut found = false;
            for line in String::from_utf8_lossy(&out).lines() {
                let Some((id, target)) = line.split_once('\t') else { continue };
                if let Some(name) = id.strip_prefix("ref: refs/heads/") {
                    if target == "HEAD" && !name.is_empty() {
                        branch = name.into();
                    }
                } else if id.len() >= 40 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
                    if !found && matches!(target, "refs/heads/main" | "refs/heads/master") {
                        branch = target["refs/heads/".len()..].into();
                        found = true;
                    }
                    found |= target == "HEAD";
                }
            }
            if found {
                let reference = format!("refs/heads/{branch}");
                *self.default_branch.lock().await = Some(branch);
                self.network(git_dir, &token, &["fetch", "--no-tags", "--depth=1", "origin", &reference]).await?;
                let sha = self.fetched(git_dir).await?;
                self.checkout_tree_at(repo_dir, git_dir, &reference, &sha).await?;
                return Ok(sha);
            }
        }
        Err(Error::Git("Could not find the default branch commit".into()))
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
        let args = ["diff", "--no-color", "--no-ext-diff", "--unified=3", base_sha, head_sha];
        let cmd = git_base_args_with(Some(git_dir), None, &args);
        let out = self.git(&cmd, None, None, &[], GIT_TIMEOUT).await?;
        Ok(String::from_utf8_lossy(&out).into())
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
        let old = if old_sha.trim().is_empty() {
            self.text(git_dir, &["rev-parse", "HEAD"]).await?
        } else {
            old_sha.to_owned()
        };
        let (tree, skip, changed) = self.snapshot(repo_dir, git_dir, &old, None, auto_ci).await?;
        if !changed {
            return Ok((PublishOutcome::NoChanges, false));
        }
        let default = self.default_branch(&token).await?;
        if default != branch {
            let reference = format!("refs/heads/{default}");
            let main = self.fetch_ref_head(git_dir, &token, &reference).await?;
            let base = self.git_merge_base(git_dir, &main, &old).await?;
            let before = self.diff_name_list(git_dir, &base, &old).await?;
            let after = self.diff_name_list(git_dir, &main, &tree).await?;
            let dropped = if before.is_empty() {
                after.is_empty() && !self.diff_name_list(git_dir, &main, &old).await?.is_empty()
            } else {
                let updated = self.ls_tree_entries(git_dir, &tree).await?;
                let original = self.ls_tree_entries(git_dir, &main).await?;
                after.is_empty() || before.iter().all(|p| updated.get(p) == original.get(p))
            };
            if dropped {
                return Err(Error::Refused("The update would drop all of the pull request's changes; refusing to push".into()));
            }
        }
        let sha = self.commit(git_dir, &tree, &[&old], message, &bot, skip).await?;
        self.push_update(git_dir, &token, branch, &old, &sha).await?;
        Ok((PublishOutcome::Pushed { sha }, skip))
    }

    pub async fn publish(
        &self,
        repo_dir: &Path,
        git_dir: &Path,
        branch: &str,
        message: &str,
    ) -> Result<PublishOutcome, Error> {
        Ok(self
            .publish_with_ci(repo_dir, git_dir, branch, message, false)
            .await?
            .0)
    }

    pub async fn publish_with_ci(
        &self,
        repo_dir: &Path,
        git_dir: &Path,
        branch: &str,
        message: &str,
        auto_ci: bool,
    ) -> Result<(PublishOutcome, bool), Error> {
        validate_branch(self, branch).await?;
        let head = self.text(git_dir, &["symbolic-ref", "--short", "HEAD"]).await.unwrap_or_default();
        if head == branch {
            return Err(Error::Refused("Refusing to publish to the default branch".into()));
        }
        let token = self.installation_token().await?;
        let bot = self.bot_identity(&token).await?;
        let base = self.text(git_dir, &["rev-parse", "HEAD"]).await?;
        let (tree, skip, changed) = self.snapshot(repo_dir, git_dir, &base, None, auto_ci).await?;
        if !changed {
            return Ok((PublishOutcome::NoChanges, false));
        }
        let reference = format!("refs/heads/{branch}");
        let prior = self.text(git_dir, &["log", "-1", "--format=%H %T %P", &reference, "--"]).await.unwrap_or_default();
        let sha = match prior.split_whitespace().collect::<Vec<_>>().as_slice() {
            [id, t, parent, ..] if *t == tree && *parent == base => id.to_string(),
            _ => {
                let id = self.commit(git_dir, &tree, &[&base], message, &bot, skip).await?;
                self.local(git_dir, &["update-ref", &reference, &id]).await?;
                id
            }
        };
        self.network(git_dir, &token, &["push", "origin", &format!("{reference}:{reference}")]).await?;
        Ok((PublishOutcome::Pushed { sha }, skip))
    }

    pub(super) async fn snapshot(&self, work: &Path, dir: &Path, base: &str,
        merging: Option<&str>, auto_ci: bool,
    ) -> Result<(String, bool, bool), Error> {
        let original = self.ls_tree_entries(dir, base).await?;
        let mut files = Tree::new();
        for (path, mode, content) in collect_files(work)? {
            if !is_generated_path(&path) {
                files.insert(path, (mode, self.hash_object(dir, &content).await?));
            }
        }
        let added: Vec<_> = files.keys().filter(|p| !original.contains_key(*p)).cloned().collect();
        let ignored = self.base_gitignored(dir, &original, &added).await?;
        files.retain(|p, _| !ignored.contains(p));

        // Only trusted trees supply generated files and workflow definitions.
        let default;
        let trusted = if let Some(main) = merging {
            default = self.ls_tree_entries(dir, main).await?;
            let (_, tree, conflicts) = self.merge_tree_probe_with_base(dir, base, main, None).await?;
            for (path, entry) in self.ls_tree_entries(dir, &tree).await? {
                if is_generated_path(&path) && !conflicts.contains(&path) {
                    files.insert(path, entry);
                }
            }
            for path in conflicts.into_iter().filter(|p| is_generated_path(p)) {
                if let Some(entry) = default.get(&path) {
                    files.insert(path, entry.clone());
                }
            }
            &default
        } else {
            files.extend(original.iter().filter(|(p, _)| is_generated_path(p)).map(|(p,e)| (p.clone(), e.clone())));
            &original
        };
        if differs(trusted, &files, |p| p.starts_with(".github/workflows/")) {
            return Err(Error::Refused("Changes under .github/workflows are not allowed".into()));
        }
        let skip = !auto_ci || differs(&original, &files, touches_ci_config);
        if merging.is_none() && original == files {
            return Ok((String::new(), false, false));
        }
        self.local(dir, &["read-tree", "--empty"]).await?;
        let mut data = Vec::new();
        for (path, (mode, sha)) in files {
            data.extend_from_slice(format!("{mode} {sha}\t{path}\0").as_bytes());
        }
        let args = git_base_args_with(Some(dir), None, &["update-index", "-z", "--index-info"]);
        self.git(&args, Some(&data), None, &[], 60).await?;
        let tree = self.text(dir, &["write-tree"]).await?;
        if let Some(main) = merging {
            self.guard_merge_result(dir, base, main, &tree, None).await?;
        } else if tree == self.text(dir, &["rev-parse", &format!("{base}^{{tree}}")]).await? {
            return Ok((tree, false, false));
        }
        Ok((tree, skip, true))
    }

    pub(super) async fn commit(&self, dir: &Path, tree: &str, parents: &[&str],
        message: &str, bot: &BotIdentity, skip: bool,
    ) -> Result<String, Error> {
        let mut args = git_base_args_with(Some(dir), None, &["commit-tree", tree]);
        for parent in parents {
            args.extend([OsString::from("-p"), OsString::from(parent)]);
        }
        args.extend([OsString::from("-F"), OsString::from("-")]);
        let body = apply_skip_ci(message, skip);
        let out = self.git(&args, Some(body.as_bytes()), None, &bot.env(), 60).await?;
        Ok(String::from_utf8_lossy(&out).trim().into())
    }

    pub(super) async fn push_update(&self, dir: &Path, token: &str, branch: &str,
        old: &str, new: &str,
    ) -> Result<(), Error> {
        if self.remote_branch_sha(dir, token, branch).await? != old {
            return Err(moved());
        }
        let reference = format!("refs/heads/{branch}");
        self.network(dir, token, &["push", "origin", &format!("{new}:{reference}")]).await
            .map_err(|e| if Self::is_moved_branch_error(&e) { moved() } else { e })?;
        let _ = self.local(dir, &["update-ref", &reference, new]).await;
        Ok(())
    }
}

impl BotIdentity {
    pub(super) fn env(&self) -> [(&str, &str); 4] {
        [
            ("GIT_AUTHOR_NAME", &self.login),
            ("GIT_AUTHOR_EMAIL", &self.email),
            ("GIT_COMMITTER_NAME", &self.login),
            ("GIT_COMMITTER_EMAIL", &self.email),
        ]
    }
}
