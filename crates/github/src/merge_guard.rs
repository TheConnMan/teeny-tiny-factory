use super::*;

impl GitHub {
    pub(super) async fn remote_branch_sha(&self, git_dir: &Path, token: &str, branch: &str) -> Result<String, Error> {
        let out = self
            .git(
                &git_base_args_with(
                    Some(git_dir),
                    None,
                    &["ls-remote", "origin", &format!("refs/heads/{branch}")],
                ),
                None,
                Some(token),
                &[],
                GIT_TIMEOUT,
            )
            .await?;
        let text = String::from_utf8_lossy(&out);
        Ok(text
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().next())
            .unwrap_or("")
            .to_string())
    }

    pub(super) async fn git_merge_base(&self, git_dir: &Path, a: &str, b: &str) -> Result<String, Error> {
        self.git(
            &git_base_args_with(Some(git_dir), None, &["merge-base", a, b]),
            None,
            None,
            &[],
            30,
        )
        .await
        .map(|o| String::from_utf8_lossy(&o).trim().to_string())
    }

    pub(super) async fn merge_tree_probe_with_base(
        &self,
        git_dir: &Path,
        base: &str,
        other: &str,
        merge_base: Option<&str>,
    ) -> Result<(bool, String, Vec<String>), Error> {
        let mut args: Vec<OsString> = vec!["merge-tree".into(), "--write-tree".into(), "--name-only".into(), "-z".into()];
        if let Some(mb) = merge_base {
            args.push(format!("--merge-base={}", mb).into());
        }
        args.push(base.into());
        args.push(other.into());
        let out = self
            .git_run(
                &{
                    let mut a = git_base_args_with(Some(git_dir), None, &[]);
                    a.extend(args);
                    a
                },
                None,
                None,
                &[],
                60,
            )
            .await?;
        if !out.status.success() && out.status.code() != Some(1) {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let line = stderr.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("merge failed");
            return Err(Error::Refused(format!("Could not merge the default branch: {}", line)));
        }
        let clean = out.status.success();
        let raw = String::from_utf8_lossy(&out.stdout);
        let mut parts = raw.split('\0');
        let tree = parts.next().unwrap_or("").trim().to_string();
        let mut conflicts = Vec::new();
        if !clean {
            for part in parts {
                if part.is_empty() {
                    break;
                }
                conflicts.push(part.to_string());
            }
        }
        if tree.is_empty() {
            return Err(Error::Git("git merge-tree returned no tree".into()));
        }
        Ok((clean, tree, conflicts))
    }

    pub(super) async fn diff_name_list(&self, git_dir: &Path, from: &str, to: &str) -> Result<Vec<String>, Error> {
        let out = self
            .git(
                &git_base_args_with(
                    Some(git_dir),
                    None,
                    &["diff", "--name-only", "--no-ext-diff", from, to],
                ),
                None,
                None,
                &[],
                30,
            )
            .await?;
        Ok(String::from_utf8_lossy(&out)
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect())
    }

    pub(super) async fn added_lines_in_diff(
        &self,
        git_dir: &Path,
        from: &str,
        to: &str,
        path: &str,
    ) -> Result<Vec<String>, Error> {
        let out = self
            .git_run(
                &git_base_args_with(
                    Some(git_dir),
                    None,
                    &["diff", "--unified=0", "--no-color", "--no-ext-diff", from, to, "--", path],
                ),
                None,
                None,
                &[],
                30,
            )
            .await?;
        if !out.status.success() {
            return Ok(Vec::new());
        }
        let raw = String::from_utf8_lossy(&out.stdout);
        let mut lines = Vec::new();
        for line in raw.split('\n') {
            let line = line.strip_suffix('\r').unwrap_or(line);
            if line.starts_with("+++ b/") || !line.starts_with('+') {
                continue;
            }
            let content = &line[1..];
            if content.trim().is_empty() {
                continue;
            }
            lines.push(content.to_string());
        }
        Ok(lines)
    }

    pub(super) async fn tree_file_lines(
        &self,
        git_dir: &Path,
        treeish: &str,
        path: &str,
    ) -> Result<Vec<String>, Error> {
        let out = self
            .git_run(
                &git_base_args_with(
                    Some(git_dir),
                    None,
                    &["show", &format!("{}:{}", treeish, path)],
                ),
                None,
                None,
                &[],
                30,
            )
            .await?;
        if !out.status.success() {
            return Ok(Vec::new());
        }
        let raw = String::from_utf8_lossy(&out.stdout);
        Ok(raw
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
            .collect())
    }

    pub(super) async fn ls_tree_entries(
        &self,
        git_dir: &Path,
        treeish: &str,
    ) -> Result<HashMap<String, (String, String)>, Error> {
        let out = self
            .git(
                &git_base_args_with(
                    Some(git_dir),
                    None,
                    &["ls-tree", "-r", "-z", "--full-tree", treeish],
                ),
                None,
                None,
                &[],
                30,
            )
            .await?;
        parse_ls_tree(&out)
    }

    pub(super) async fn conflict_lost_items(
        &self,
        git_dir: &Path,
        base_sha: &str,
        default_sha: &str,
        new_tree: &str,
        merge_tree: &str,
        conflict_files: &[String],
        merge_base_override: Option<&str>,
    ) -> Result<Vec<String>, Error> {
        let merge_base = match merge_base_override {
            Some(mb) => mb.to_string(),
            None => self.git_merge_base(git_dir, base_sha, default_sha).await?,
        };
        let mut lost: Vec<String> = Vec::new();
        let new_entries = self.ls_tree_entries(git_dir, new_tree).await?;
        let merged_entries = self.ls_tree_entries(git_dir, merge_tree).await?;
        for (path, entry) in &merged_entries {
            if conflict_files.contains(path) || is_generated_path(path) || new_entries.get(path) == Some(entry) {
                continue;
            }
            // A newly supported value may need inserting in an existing expected list.
            // Require unchanged mode, line count, surrounding code, and prior values in order.
            if !path.starts_with(".github/") && entry.0 == "100644" && new_entries.get(path).is_some_and(|e| e.0 == entry.0) {
                let before = self.tree_file_lines(git_dir, merge_tree, path).await?;
                let after = self.tree_file_lines(git_dir, new_tree, path).await?;
                if !before.is_empty() && before.len() == after.len()
                    && before.iter().zip(&after).all(|(a,b)| a == b || extends_string_list(a,b)) {
                    continue;
                }
            }
            lost.push(format!("{}: merged content was lost", path));
        }
        for path in conflict_files {
            let resolved = self.tree_file_lines(git_dir, new_tree, path).await?;
            let pr_file = self.tree_file_lines(git_dir, base_sha, path).await?;
            let main_file = self.tree_file_lines(git_dir, default_sha, path).await?;
            let mut side_lines: std::collections::HashSet<&str> = std::collections::HashSet::new();
            for l in &pr_file { side_lines.insert(l.as_str()); }
            for l in &main_file { side_lines.insert(l.as_str()); }
            let mut counts: HashMap<&str, usize> = HashMap::new();
            for line in &resolved {
                *counts.entry(line.as_str()).or_insert(0) += 1;
            }
            let merged_candidates: Vec<&str> = resolved
                .iter()
                .map(String::as_str)
                .filter(|l| !side_lines.contains(l))
                .collect();
            let pr_lines = self.added_lines_in_diff(git_dir, &merge_base, base_sha, path).await?;
            let main_lines = self.added_lines_in_diff(git_dir, &merge_base, default_sha, path).await?;
            for side in [pr_lines, main_lines] {
                let mut need: HashMap<&str, usize> = HashMap::new();
                for line in &side {
                    *need.entry(line.as_str()).or_insert(0) += 1;
                }
                for (line, count) in need {
                    let have = counts.get(line).copied().unwrap_or(0);
                    if have >= count {
                        continue;
                    }
                    let stripped = strip_ws(line);
                    if resolved.iter().filter(|l| strip_ws(l) == stripped).count() >= count {
                        continue;
                    }
                    let tokens = word_tokens(line);
                    if count == 1 && line.trim_start().starts_with("from ") && line.contains(" import ") && !tokens.is_empty()
                        && merged_candidates.iter().any(|cand| {
                            if !cand.starts_with(line.split_once(" import ").unwrap().0) || !cand.contains(" import ") { return false; }
                            let ct = word_tokens(cand);
                            tokens.iter().all(|t| ct.contains(t))
                        })
                    {
                        continue;
                    }
                    let item = format!("{}: {}", path, line.trim());
                    if !lost.iter().any(|x| x == &item) {
                        lost.push(item);
                    }
                }
            }
        }
        Ok(lost)
    }

    pub(super) async fn guard_merge_result(
        &self,
        git_dir: &Path,
        base_sha: &str,
        default_sha: &str,
        new_tree: &str,
        merge_base_override: Option<&str>,
    ) -> Result<(), Error> {
        let base_override = merge_base_override.map(String::from);
        let (clean, merge_tree, conflicts) = self
            .merge_tree_probe_with_base(git_dir, base_sha, default_sha, base_override.as_deref())
            .await?;
        if clean {
            if new_tree != merge_tree {
                return Err(Error::Refused(
                    "The merge result does not match git's own merge; refusing to push".into(),
                ));
            }
            let merge_base = match base_override.as_deref() {
                Some(mb) => mb.to_string(),
                None => self.git_merge_base(git_dir, base_sha, default_sha).await?,
            };
            let before = self.diff_name_list(git_dir, &merge_base, base_sha).await?;
            let after = self.diff_name_list(git_dir, default_sha, new_tree).await?;
            if !before.is_empty() && after.is_empty() {
                return Err(Error::Refused(
                    "The merge would drop all of the pull request's changes; refusing to push".into(),
                ));
            }
            return Ok(());
        }
        let conflicts: Vec<String> = conflicts.into_iter().filter(|p| !is_generated_path(p)).collect();
        let lost = self
            .conflict_lost_items(
                git_dir,
                base_sha,
                default_sha,
                new_tree,
                &merge_tree,
                &conflicts,
                base_override.as_deref(),
            )
            .await?;
        if !lost.is_empty() {
            let payload = serde_json::to_string(&lost).unwrap_or_else(|_| "[]".into());
            return Err(Error::Refused(format!("LOST_LINES:{}", payload)));
        }
        Ok(())
    }

    pub(super) async fn commit_conflict_worktree(
        &self,
        repo_dir: &Path,
        git_dir: &Path,
        base_sha: &str,
        parents: &[&str],
        message: &str,
        bot: &BotIdentity,
        auto_ci: bool,
    ) -> Result<(String, bool), Error> {
        let default = parents.get(1).copied().unwrap_or(base_sha);
        self.commit_conflict_worktree_guarded(
            repo_dir,
            git_dir,
            base_sha,
            base_sha,
            default,
            None,
            parents,
            message,
            bot,
            auto_ci,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn commit_conflict_worktree_guarded(
        &self,
        repo_dir: &Path,
        git_dir: &Path,
        base_sha: &str,
        guard_base_sha: &str,
        guard_default_sha: &str,
        guard_merge_base: Option<&str>,
        parents: &[&str],
        message: &str,
        bot: &BotIdentity,
        auto_ci: bool,
    ) -> Result<(String, bool), Error> {
        clean_untrusted(repo_dir, repo_dir)?;
        let base_ls = self
            .git(
                &git_base_args_with(
                    Some(git_dir),
                    None,
                    &["ls-tree", "-r", "-z", "--full-tree", base_sha],
                ),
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
        let default_sha = parents.get(1).copied().unwrap_or(base_sha);
        let default_ls = self
            .git(
                &git_base_args_with(
                    Some(git_dir),
                    None,
                    &["ls-tree", "-r", "-z", "--full-tree", default_sha],
                ),
                None,
                None,
                &[],
                30,
            )
            .await?;
        let default_entries = parse_ls_tree(&default_ls)?;
        // Generated files come from git's own merge, never from the work folder.
        let (_, merge_tree, merge_conflicts) = self
            .merge_tree_probe_with_base(git_dir, guard_base_sha, guard_default_sha, guard_merge_base)
            .await?;
        let merge_ls = self
            .git(
                &git_base_args_with(
                    Some(git_dir),
                    None,
                    &["ls-tree", "-r", "-z", "--full-tree", &merge_tree],
                ),
                None,
                None,
                &[],
                30,
            )
            .await?;
        for (path, entry) in parse_ls_tree(&merge_ls)? {
            if is_generated_path(&path) && !merge_conflicts.contains(&path) {
                new_entries.insert(path, entry);
            }
        }
        for path in merge_conflicts.iter().filter(|p| is_generated_path(p)) {
            if let Some(entry) = default_entries.get(path) {
                new_entries.insert(path.clone(), entry.clone());
            }
        }
        let workflows = |entries: &HashMap<String, (String, String)>| -> Vec<(String, String, String)> {
            let mut out: Vec<(String, String, String)> = entries
                .iter()
                .filter(|(path, _)| path.starts_with(".github/workflows/"))
                .map(|(path, (mode, sha))| (path.clone(), mode.clone(), sha.clone()))
                .collect();
            out.sort();
            out
        };
        if workflows(&new_entries) != workflows(&default_entries) {
            return Err(Error::Refused(
                "Changes under .github/workflows must match the default branch".into(),
            ));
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
            .git(
                &git_base_args_with(Some(git_dir), None, &["write-tree"]),
                None,
                None,
                &[],
                30,
            )
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())?;
        if parents.len() >= 2 {
            self.guard_merge_result(
                git_dir,
                guard_base_sha,
                guard_default_sha,
                &new_tree,
                guard_merge_base,
            )
            .await?;
        }
        let mut args = git_base_args_with(Some(git_dir), None, &["commit-tree", &new_tree]);
        for parent in parents {
            args.push(OsString::from("-p"));
            args.push(OsString::from(parent));
        }
        args.push(OsString::from("-F"));
        args.push(OsString::from("-"));
        let skip_ci = !auto_ci || entries_touch_ci(&base_entries, &new_entries);
        let full_message = apply_skip_ci(message, skip_ci);
        let env = [
            ("GIT_AUTHOR_NAME", bot.login.as_str()),
            ("GIT_AUTHOR_EMAIL", bot.email.as_str()),
            ("GIT_COMMITTER_NAME", bot.login.as_str()),
            ("GIT_COMMITTER_EMAIL", bot.email.as_str()),
        ];
        let out = self
            .git(&args, Some(full_message.as_bytes()), None, &env, 60)
            .await?;
        Ok((String::from_utf8_lossy(&out).trim().to_string(), skip_ci))
    }

    pub(super) async fn push_conflict_branch(
        &self,
        git_dir: &Path,
        token: &str,
        branch: &str,
        old_sha: &str,
        new_sha: &str,
    ) -> Result<(), Error> {
        let current = self.remote_branch_sha(git_dir, token, branch).await?;
        if current != old_sha {
            return Err(Error::Refused(
                "The branch changed since you looked. Review it again".into(),
            ));
        }
        let refspec = format!("{}:refs/heads/{}", new_sha, branch);
        match self
            .git(
                &git_base_args_with(Some(git_dir), None, &["push", "origin", &refspec]),
                None,
                Some(token),
                &[],
                GIT_TIMEOUT,
            )
            .await
        {
            Ok(_) => Ok(()),
            Err(e) => {
                let low = e.to_string().to_ascii_lowercase();
                if low.contains("non-fast-forward")
                    || low.contains("fetch first")
                    || low.contains("rejected")
                    || low.contains("failed to push")
                {
                    Err(Error::Refused(
                        "The branch changed since you looked. Review it again".into(),
                    ))
                } else {
                    Err(e)
                }
            }
        }
    }
}

fn extends_string_list(before: &str, after: &str) -> bool {
    fn list(line: &str) -> Option<(&str, Vec<String>, &str)> {
        let start = line.find('[')?;
        let end = line.rfind(']')?;
        let items = serde_json::from_str(line.get(start..=end)?).ok()?;
        Some((&line[..start], items, &line[end+1..]))
    }
    let (Some((prefix, old, suffix)), Some((head, new, tail))) = (list(before), list(after)) else {
        return false;
    };
    let assertion = prefix.trim_start();
    if !(assertion.starts_with("self.assertEqual(") || assertion.starts_with("assert_eq(")) {
        return false;
    }
    if prefix != head || suffix != tail || old.is_empty() || old.len() >= new.len() {
        return false;
    }
    let mut remaining = new.iter();
    old.iter().all(|item| remaining.any(|next| next == item))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_extensions_preserve_expected_values_and_assertions() {
        for i in 0..100 {
            let old = format!(r#"assert_eq(values(), ["a", "{i}", "b"])"#);
            let added = old.replace("[", r#"["more", "#);
            assert!(extends_string_list(&old, &added));
            for bad in [added.replace("assert_eq","skip"), added.replace(&format!(r#""{i}""#), r#""x""#),
                        added.replace(r#""a""#,r#""b""#), added.replace("values()", "[]")] {
                assert!(!extends_string_list(&old, &bad));
            }
        }
    }
}
