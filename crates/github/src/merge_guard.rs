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
        let raw = std::str::from_utf8(&out.stdout).map_err(|_| Error::Git("Invalid merge-tree output".into()))?;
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
        if tree.is_empty() || (!clean && conflicts.is_empty()) {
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

    pub(super) async fn tree_file_lines(
        &self,
        git_dir: &Path,
        treeish: &str,
        path: &str,
    ) -> Result<Vec<String>, Error> {
        let out = self
            .git(
                &git_base_args_with(
                    Some(git_dir),
                    None,
                    &["cat-file", "blob", &format!("{treeish}:{path}")],
                ),
                None,
                None,
                &[],
                30,
            )
            .await?;
        let text = std::str::from_utf8(&out)
            .map_err(|_| Error::Refused(format!("Cannot verify non-UTF-8 file {path}")))?;
        if text.contains('\0') {
            return Err(Error::Refused(format!("Cannot verify binary file {path}")));
        }
        Ok(text.split_inclusive('\n').map(str::to_owned).collect())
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
    ) -> Result<Vec<String>, Error> {
        let mut lost: Vec<String> = Vec::new();
        let new_entries = self.ls_tree_entries(git_dir, new_tree).await?;
        let merged_entries = self.ls_tree_entries(git_dir, merge_tree).await?;
        for (path, entry) in &merged_entries {
            if conflict_files.contains(path)
                || is_generated_path(path)
                || new_entries.get(path) == Some(entry)
            {
                continue;
            }
            // A newly supported value may need inserting in an existing expected list.
            // Require unchanged mode, line count, surrounding code, and prior values in order.
            if !path.starts_with(".github/")
                && entry.0 == "100644"
                && new_entries.get(path).is_some_and(|e| e.0 == entry.0)
            {
                let before = self.tree_file_lines(git_dir, merge_tree, path).await?;
                let after = self.tree_file_lines(git_dir, new_tree, path).await?;
                let mut changes = before.iter().zip(&after).filter(|(a, b)| a != b);
                if before.len() == after.len()
                    && changes
                        .next()
                        .is_some_and(|(a, b)| extends_string_list(a, b))
                    && changes.next().is_none()
                {
                    continue;
                }
            }
            lost.push(format!("{}: merged content was lost", path));
        }
        let pr = self.ls_tree_entries(git_dir, base_sha).await?;
        let main = self.ls_tree_entries(git_dir, default_sha).await?;
        for path in conflict_files {
            let Some((mode, _)) = merged_entries.get(path) else {
                return Err(Error::Refused(format!("Unsupported conflict in {path}")));
            };
            if !matches!(mode.as_str(), "100644" | "100755")
                || [&pr, &main, &new_entries]
                    .iter()
                    .any(|tree| tree.get(path).map(|e| &e.0) != Some(mode))
            {
                lost.push(format!("{path}: missing file or incompatible modes"));
                continue;
            }
            // Only Git may introduce conflict markers. A literal marker in a parent
            // would make the boundaries ambiguous.
            for side in [base_sha, default_sha] {
                let lines = self.tree_file_lines(git_dir, side, path).await?;
                if lines.iter().any(|line| marker(line))
                    || lines.last().is_some_and(|l| !l.ends_with('\n'))
                {
                    return Err(Error::Refused(format!(
                        "Cannot verify conflict boundaries in {path}"
                    )));
                }
            }
            let merged = self.tree_file_lines(git_dir, merge_tree, path).await?;
            let resolved = self.tree_file_lines(git_dir, new_tree, path).await?;
            if !preserves_merge(&merged, &resolved, base_sha, default_sha) {
                lost.push(format!(
                    "{path}: expected both pull request and main changes and all surrounding lines"
                ));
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

fn marker(line: &str) -> bool {
    ["<<<<<<<", "=======", ">>>>>>>", "|||||||"]
        .iter()
        .any(|m| line.starts_with(m))
}

// Consume the entire result in order. An occurrence in another hunk (or in
// unchanged context) cannot stand in for a missing line here.
fn preserves_merge(mut merged: &[String], mut result: &[String], pr: &str, main: &str) -> bool {
    let start = format!("<<<<<<< {pr}\n");
    let end = format!(">>>>>>> {main}\n");
    let mut saw_conflict = false;
    while let Some((line, rest)) = merged.split_first() {
        if !marker(line) {
            if result.first() != Some(line) {
                return false;
            }
            result = &result[1..];
            merged = rest;
            continue;
        }
        if line != &start {
            return false;
        }
        let Some(mid) = rest.iter().position(|l| marker(l)) else {
            return false;
        };
        let left = &rest[..mid];
        let rest = &rest[mid + 1..];
        let Some(stop) = rest.iter().position(|l| marker(l)) else {
            return false;
        };
        let right = &rest[..stop];
        if merged[mid + 1] != "=======\n"
            || rest[stop] != end
            || left.is_empty()
            || right.is_empty()
        {
            return false;
        }
        saw_conflict = true;
        merged = &rest[stop + 1..];
        if let Some(tail) = result
            .strip_prefix(left)
            .and_then(|r| r.strip_prefix(right))
            .or_else(|| {
                result
                    .strip_prefix(right)
                    .and_then(|r| r.strip_prefix(left))
            })
        {
            result = tail;
        } else if let ([a], [b], [candidate, tail @ ..]) = (left, right, result)
            && combined_line(a, b, candidate)
        {
            result = tail;
        } else {
            return false;
        }
    }
    saw_conflict && result.is_empty()
}

fn combined_line(a: &str, b: &str, candidate: &str) -> bool {
    // Only normalize spaces in simple numeric assignments, never indentation or strings.
    fn assignment(line: &str) -> bool {
        line.split_once('=').is_some_and(|(name, value)| {
            identifier(name.trim_end_matches(' '))
                && !value.trim().is_empty()
                && value.trim().bytes().all(|c| c.is_ascii_digit())
        })
    }
    fn identifier(s: &str) -> bool {
        !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    }
    if (candidate == a || candidate == b)
        && assignment(a)
        && assignment(b)
        && strip_ws(a) == strip_ws(b)
    {
        return true;
    }
    fn import(line: &str) -> Option<(&str, &str)> {
        let (module, names) = line
            .strip_suffix('\n')?
            .strip_prefix("from ")?
            .split_once(" import ")?;
        (identifier(module) && names.split(", ").all(identifier)).then_some((module, names))
    }
    let (Some((ma, x)), Some((mb, y)), Some((mc, z))) = (import(a), import(b), import(candidate))
    else {
        return false;
    };
    let mut names = word_tokens(x);
    names.extend(word_tokens(y));
    ma == mb
        && mb == mc
        && [x, y, z]
            .iter()
            .all(|items| word_tokens(items).len() == items.split(", ").count())
        && names == word_tokens(z)
}

fn extends_string_list(before: &str, after: &str) -> bool {
    // A whole assertion with a simple actual value and a final literal list.
    // Compare raw elements: decoding escapes can erase source-level changes.
    fn list(line: &str) -> Option<(&str, Vec<&str>, &str)> {
        let (prefix, rest) = line.split_once('[')?;
        let (items, suffix) = rest.split_once(']')?;
        let call = prefix.trim_start();
        let actual = call
            .strip_prefix("self.assertEqual(")
            .or_else(|| call.strip_prefix("assert_eq("))?
            .strip_suffix(", ")?;
        let name = actual.strip_suffix("()").unwrap_or(actual);
        if !matches!(suffix, ")" | ")\n" | ")\r\n")
            || !name.split('.').all(|part| {
                !part.is_empty() && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            })
        {
            return None;
        }
        let values: Vec<_> = items.split(", ").collect();
        for value in &values {
            let text = value.strip_prefix('"')?.strip_suffix('"')?;
            if text.is_empty() || text.contains(['"', '\\']) || text.chars().any(char::is_control) {
                return None;
            }
        }
        Some((prefix, values, suffix))
    }
    let (Some((prefix, old, suffix)), Some((head, new, tail))) = (list(before), list(after)) else {
        return false;
    };
    if prefix != head || suffix != tail || new.len() != old.len() + 1 {
        return false;
    }
    let i = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    !old.contains(&new[i]) && old[i..] == new[i + 1..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_ambiguous_list_edits() {
        let before = r#"self.assertEqual(cart.values(), ["a", "b"])"#;
        assert!(extends_string_list(
            before,
            r#"self.assertEqual(cart.values(), ["a", "new", "b"])"#
        ));
        for after in [
            r#"self.assertEqual(cart.values(), ["a", "a", "b"])"#,
            r#"self.assertEqual(cart.values(), ["a", "c", "d", "b"])"#,
            r#"self.assertEqual(cart.values(), ["\u0061", "c", "b"])"#,
        ] {
            assert!(!extends_string_list(before, after));
        }
        for line in [
            r#"self.assertEqual(run(["a"]), expected)"#,
            r#"assert_eq(["a"], value)"#,
        ] {
            assert!(!extends_string_list(
                line,
                &line.replace("[", r#"["new", "#)
            ));
        }
    }

    #[test]
    fn rejects_unsupported_conflicts_and_lossy_combinations() {
        for text in [
            "no markers\n",
            "<<<<<<< pr\nx\n=======\ny\n",
            "<<<<<<< pr\n=======\ny\n>>>>>>> main\n",
        ] {
            let lines: Vec<_> = text.split_inclusive('\n').map(str::to_owned).collect();
            assert!(!preserves_merge(&lines, &["y\n".into()], "pr", "main"));
        }
        assert!(!combined_line("x = 'a b'\n", "x = 'ab'\n", "x = 'ab'\n"));
        assert!(!combined_line(
            "from m import a\n",
            "from m import b\n",
            "from m import a # b\n"
        ));
        assert!(!combined_line(
            "from m import a, a\n",
            "from m import b\n",
            "from m import a, b\n"
        ));
    }

    #[test]
    fn list_extensions_preserve_expected_values_and_assertions() {
        for i in 0..100 {
            let old = format!(r#"assert_eq(values(), ["a", "{i}", "b"])"#);
            let added = old.replace("[", r#"["more", "#);
            assert!(extends_string_list(&old, &added));
            for bad in [
                added.replace("assert_eq", "skip"),
                added.replace(&format!(r#""{i}""#), r#""x""#),
                added.replace(r#""a""#, r#""b""#),
                added.replace("values()", "[]"),
            ] {
                assert!(!extends_string_list(&old, &bad));
            }
        }
    }
}
