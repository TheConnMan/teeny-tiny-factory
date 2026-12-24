use super::*;

impl GitHub {
    pub async fn ci_info(
        &self,
        number: u64,
        branch: &str,
        head_sha: &str,
        pr_url: &str,
    ) -> Result<CiInfo, Error> {
        let token = self.installation_token().await?;
        let checks_url = if pr_url.trim().is_empty() {
            format!(
                "https://github.com/{}/{}/pull/{}/checks",
                self.owner, self.name, number
            )
        } else {
            format!("{}/checks", pr_url.trim_end_matches('/'))
        };
        let default = self.default_branch(&token).await?;
        let default_head = self.default_head().await.unwrap_or_default();
        let (def_has, def_note) = self.workflows_at(&token, &default, &default_head).await?;
        let (head_has, head_note) = if branch.is_empty() || branch == default {
            (def_has, def_note.clone())
        } else {
            self.workflows_at(&token, branch, head_sha).await?
        };
        if !def_note.is_empty() || !head_note.is_empty() {
            let note = if !def_note.is_empty() { def_note } else { head_note };
            return Ok(CiInfo {
                has_workflows: true,
                state: "unknown".into(),
                url: checks_url,
                note,
                infra: false,
            });
        }
        let has_workflows = def_has.unwrap_or(false) || head_has.unwrap_or(false);
        if !has_workflows {
            return Ok(CiInfo {
                has_workflows: false,
                state: "no_ci".into(),
                url: String::new(),
                note: String::new(),
                infra: false,
            });
        }
        let denial_key = format!("ci:{number}:{}", if head_sha.is_empty() { branch } else { head_sha });
        if let Some((at, note)) = self.ci_denials.lock().unwrap().get(&denial_key).cloned() {
            if unix_now() - at < 300 {
                return Ok(CiInfo {
                    has_workflows: true,
                    state: "unknown".into(),
                    url: checks_url,
                    note,
                infra: false,
                });
            }
        }
        let deny_note = "The bot isn't allowed to read CI results; look on GitHub.".to_string();
        let runs_url = if !head_sha.is_empty() {
            self.api_url(&format!(
                "repos/{}/{}/actions/runs?head_sha={}&per_page=100&page=1",
                enc(&self.owner),
                enc(&self.name),
                enc(head_sha)
            ))
        } else {
            self.api_url(&format!(
                "repos/{}/{}/actions/runs?branch={}&per_page=100&page=1",
                enc(&self.owner),
                enc(&self.name),
                enc(branch)
            ))
        };
        let runs = match self.get_paged_object(&runs_url, &token, "workflow_runs").await {
            Ok(v) => v,
            Err(Error::Api { status: 403, .. }) => {
                self.ci_denials
                    .lock()
                    .unwrap()
                    .insert(denial_key, (unix_now(), deny_note.clone()));
                return Ok(CiInfo {
                    has_workflows: true,
                    state: "unknown".into(),
                    url: checks_url,
                    note: deny_note,
                infra: false,
                });
            }
            Err(Error::Api { status: 404, .. }) => Vec::new(),
            Err(e) => return Err(e),
        };
        let mut checks = Vec::new();
        if !head_sha.is_empty() {
            let checks_api = self.api_url(&format!(
                "repos/{}/{}/commits/{}/check-runs?per_page=100&page=1",
                enc(&self.owner),
                enc(&self.name),
                enc(head_sha)
            ));
            match self.get_paged_object(&checks_api, &token, "check_runs").await {
                Ok(v) => checks = v,
                Err(Error::Api { status: 403, .. }) => {
                    self.ci_denials
                        .lock()
                        .unwrap()
                        .insert(denial_key, (unix_now(), deny_note.clone()));
                    return Ok(CiInfo {
                        has_workflows: true,
                        state: "unknown".into(),
                        url: checks_url,
                        note: deny_note,
                infra: false,
                    });
                }
                Err(Error::Api { status: 404, .. }) => {}
                Err(e) => return Err(e),
            }
        }
        let mut any_running = false;
        let mut any_failed = false;
        let mut any_failed_code = false;
        let mut any_failed_infra = false;
        let mut any_passed = false;
        for item in runs.iter().chain(checks.iter()) {
            let status = item.get("status").and_then(as_str).unwrap_or("").to_ascii_lowercase();
            let conclusion = item
                .get("conclusion")
                .and_then(as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            if !status.is_empty() && status != "completed" {
                any_running = true;
            } else if matches!(conclusion.as_str(), "failure" | "timed_out") {
                any_failed = true;
                any_failed_code = true;
            } else if matches!(
                conclusion.as_str(),
                "cancelled" | "action_required" | "startup_failure" | "stale"
            ) {
                any_failed = true;
                any_failed_infra = true;
            } else if matches!(conclusion.as_str(), "success" | "skipped" | "neutral") {
                any_passed = true;
            }
        }
        let state = if any_running {
            "running"
        } else if any_failed {
            "failed"
        } else if any_passed {
            "passed"
        } else {
            "not_run"
        };
        Ok(CiInfo {
            has_workflows: true,
            state: state.into(),
            url: checks_url,
            note: String::new(),
            infra: any_failed_infra && !any_failed_code,
        })
    }

    pub async fn ci_failure(&self, head_sha: &str, branch: &str) -> Result<CiFailure, Error> {
        let token = self.installation_token().await?;
        let runs_url = if !head_sha.is_empty() {
            self.api_url(&format!(
                "repos/{}/{}/actions/runs?head_sha={}&per_page=100&page=1",
                enc(&self.owner),
                enc(&self.name),
                enc(head_sha)
            ))
        } else {
            self.api_url(&format!(
                "repos/{}/{}/actions/runs?branch={}&per_page=100&page=1",
                enc(&self.owner),
                enc(&self.name),
                enc(branch)
            ))
        };
        let note_403 = "The bot isn't allowed to read CI logs; look on GitHub.".to_string();
        let runs = match self.get_paged_object(&runs_url, &token, "workflow_runs").await {
            Ok(v) => v,
            Err(Error::Api { status: 403, .. }) => {
                return Ok(CiFailure {
                    note: note_403,
                    ..Default::default()
                })
            }
            Err(Error::Api { status: 404, .. }) => Vec::new(),
            Err(e) => return Err(e),
        };
        let mut failed_jobs: Vec<String> = Vec::new();
        let mut logs_parts: Vec<String> = Vec::new();
        for run in runs {
            let status = run.get("status").and_then(as_str).unwrap_or("").to_ascii_lowercase();
            let conclusion = run
                .get("conclusion")
                .and_then(as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            if !status.is_empty() && status != "completed" {
                continue;
            }
            if matches!(conclusion.as_str(), "success" | "skipped" | "neutral" | "") {
                continue;
            }
            let Some(run_id) = run.get("id").and_then(|v| v.as_u64()) else {
                continue;
            };
            let jobs_url = self.api_url(&format!(
                "repos/{}/{}/actions/runs/{}/jobs?per_page=100&page=1",
                enc(&self.owner),
                enc(&self.name),
                run_id
            ));
            let jobs = match self.get_paged_object(&jobs_url, &token, "jobs").await {
                Ok(v) => v,
                Err(Error::Api { status: 403, .. }) => {
                    return Ok(CiFailure {
                        note: note_403,
                        ..Default::default()
                    })
                }
                Err(Error::Api { status: 404, .. }) => Vec::new(),
                Err(e) => return Err(e),
            };
            for job in jobs {
                let jstatus = job.get("status").and_then(as_str).unwrap_or("").to_ascii_lowercase();
                let jconclusion = job
                    .get("conclusion")
                    .and_then(as_str)
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if !jstatus.is_empty() && jstatus != "completed" {
                    continue;
                }
                if matches!(jconclusion.as_str(), "success" | "skipped" | "neutral" | "") {
                    continue;
                }
                let name = job
                    .get("name")
                    .and_then(as_str)
                    .unwrap_or("job")
                    .to_string();
                if !failed_jobs.contains(&name) {
                    failed_jobs.push(name.clone());
                }
                if let Some(job_id) = job.get("id").and_then(|v| v.as_u64()) {
                    let log_url = self.api_url(&format!(
                        "repos/{}/{}/actions/jobs/{}/logs",
                        enc(&self.owner),
                        enc(&self.name),
                        job_id
                    ));
                    match self.ci_log_text(&log_url, &token).await {
                        Ok(text) => {
                            let red = redact_ci_log(&text);
                            let tail = tail_chars(&red, 4000);
                            logs_parts.push(format!("Job {name}:\n{tail}"));
                        }
                        Err(Error::Api { status: 403, .. }) => {
                            return Ok(CiFailure {
                                note: note_403,
                                ..Default::default()
                            })
                        }
                        Err(Error::Api { status: 404, .. }) => {}
                        Err(e) => return Err(e),
                    }
                }
            }
        }
        let joined = logs_parts.join("\n\n");
        let logs = tail_chars(&joined, 16000);
        Ok(CiFailure {
            failed_jobs,
            logs,
            note: String::new(),
        })
    }

    pub(super) async fn ci_log_text(&self, url: &str, token: &str) -> Result<String, Error> {
        let req = self
            .client
            .get(url)
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "tiny-factory");
        let resp = self.send_checked(req, &[token]).await?;
        let bytes = resp
            .bytes()
            .await
            .map_err(|_| Error::Http("Could not read the CI log".into()))?;
        let cap = bytes.len().min(262_144);
        Ok(String::from_utf8_lossy(&bytes[..cap]).to_string())
    }

    pub async fn ci_base_failures(&self) -> Result<Vec<String>, Error> {
        let token = self.installation_token().await?;
        let default = self.default_branch(&token).await?;
        let runs_url = self.api_url(&format!(
            "repos/{}/{}/actions/runs?branch={}&per_page=5&page=1",
            enc(&self.owner),
            enc(&self.name),
            enc(&default)
        ));
        let runs = match self.get_paged_object(&runs_url, &token, "workflow_runs").await {
            Ok(v) => v,
            Err(Error::Api { status: 403, .. }) => return Ok(Vec::new()),
            Err(Error::Api { status: 404, .. }) => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let Some(run) = runs.into_iter().find(|r| {
            let status = r.get("status").and_then(as_str).unwrap_or("");
            status == "completed"
        }) else {
            return Ok(Vec::new());
        };
        let conclusion = run
            .get("conclusion")
            .and_then(as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        if matches!(conclusion.as_str(), "success" | "skipped" | "neutral" | "") {
            return Ok(Vec::new());
        }
        let Some(run_id) = run.get("id").and_then(|v| v.as_u64()) else {
            return Ok(Vec::new());
        };
        let jobs_url = self.api_url(&format!(
            "repos/{}/{}/actions/runs/{}/jobs?per_page=100&page=1",
            enc(&self.owner),
            enc(&self.name),
            run_id
        ));
        let jobs = match self.get_paged_object(&jobs_url, &token, "jobs").await {
            Ok(v) => v,
            Err(_) => return Ok(Vec::new()),
        };
        let mut out = Vec::new();
        for job in jobs {
            let conclusion = job
                .get("conclusion")
                .and_then(as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(conclusion.as_str(), "success" | "skipped" | "neutral" | "") {
                continue;
            }
            let name = job.get("name").and_then(as_str).unwrap_or("job").to_string();
            if !out.contains(&name) {
                out.push(name);
            }
        }
        Ok(out)
    }

    pub async fn ci_rerun(&self, head_sha: &str, branch: &str) -> Result<(), Error> {
        let token = self.installation_token().await?;
        let runs_url = if !head_sha.is_empty() {
            self.api_url(&format!(
                "repos/{}/{}/actions/runs?head_sha={}&per_page=20&page=1",
                enc(&self.owner),
                enc(&self.name),
                enc(head_sha)
            ))
        } else {
            self.api_url(&format!(
                "repos/{}/{}/actions/runs?branch={}&per_page=20&page=1",
                enc(&self.owner),
                enc(&self.name),
                enc(branch)
            ))
        };
        let runs = match self.get_paged_object(&runs_url, &token, "workflow_runs").await {
            Ok(v) => v,
            Err(Error::Api { status: 403, .. }) => {
                return Err(Error::Refused(
                    "The bot isn't allowed to rerun CI; look on GitHub.".into(),
                ))
            }
            Err(e) => return Err(e),
        };
        let picked = runs
            .iter()
            .find(|r| {
                let conclusion = r
                    .get("conclusion")
                    .and_then(as_str)
                    .unwrap_or("")
                    .to_ascii_lowercase();
                !matches!(conclusion.as_str(), "success" | "skipped" | "neutral" | "")
            })
            .or_else(|| runs.first());
        let Some(run) = picked else {
            return Err(Error::Refused("No CI run was found to rerun.".into()));
        };
        let Some(run_id) = run.get("id").and_then(|v| v.as_u64()) else {
            return Err(Error::Refused("No CI run was found to rerun.".into()));
        };
        let url = self.api_url(&format!(
            "repos/{}/{}/actions/runs/{}/rerun",
            enc(&self.owner),
            enc(&self.name),
            run_id
        ));
        self.post_json(&url, &token, &json!({})).await?;
        self.ci_denials.lock().unwrap().clear();
        Ok(())
    }

    pub async fn checkout(&self, repo_dir: &Path, git_dir: &Path) -> Result<String, Error> {
        let token = self.installation_token().await?;
        fs::create_dir_all(repo_dir)
            .map_err(|_| Error::Refused("Could not create the work tree directory".into()))?;
        fs::create_dir_all(git_dir)
            .map_err(|_| Error::Refused("Could not create the git directory".into()))?;
        clear_dir(repo_dir)?;
        remove_any(&repo_dir.join(".git"));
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

        let out = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["ls-remote", "--symref", "origin", "HEAD"]),
                None,
                Some(&token),
                &[],
                GIT_TIMEOUT,
            )
            .await?;
        let text = String::from_utf8_lossy(&out);
        let mut branch = "main".to_string();
        let mut sha = String::new();
        let parse_remote = |text: &str, branch: &mut String, sha: &mut String| {
            for line in text.lines() {
                if let Some(rest) = line.strip_prefix("ref: refs/heads/") {
                    if let Some(name) = rest.split('\t').next() {
                        if !name.is_empty() && line.ends_with("\tHEAD") {
                            *branch = name.to_string();
                        }
                    }
                } else if let Some((first, tail)) = line.split_once('\t') {
                    if tail == "HEAD"
                        && first.len() >= 40
                        && first.chars().all(|c| c.is_ascii_hexdigit())
                    {
                        *sha = first.to_string();
                    } else if tail.starts_with("refs/heads/") && sha.is_empty() {
                        if let Some(name) = tail.strip_prefix("refs/heads/") {
                            if (name == "main" || name == "master" || branch.is_empty())
                                && first.len() >= 40
                                && first.chars().all(|c| c.is_ascii_hexdigit())
                            {
                                *branch = name.to_string();
                                *sha = first.to_string();
                            }
                        }
                    }
                }
            }
        };
        parse_remote(&text, &mut branch, &mut sha);
        if sha.is_empty() {
            let all = self
                .git(
                    &git_base_args_with(Some(git_dir), None, &["ls-remote", "--symref", "origin"]),
                    None,
                    Some(&token),
                    &[],
                    GIT_TIMEOUT,
                )
                .await?;
            let all_text = String::from_utf8_lossy(&all);
            parse_remote(&all_text, &mut branch, &mut sha);
        }
        if sha.is_empty() {
            return Err(Error::Git("Could not find the default branch commit".into()));
        }
        *self.default_branch.lock().await = Some(branch.clone());
        let refspec = format!("refs/heads/{}", branch);
        let fetch = git_base_args_with(Some(git_dir), None, &["fetch", "--no-tags", "--depth=1", "origin", &refspec]);
        self.git(&fetch, None, Some(&token), &[], GIT_TIMEOUT).await?;
        let fetch_out = self
            .git(&git_base_args_with(Some(git_dir), None, &["rev-parse", "FETCH_HEAD"]), None, None, &[], 30)
            .await?;
        let fetched = String::from_utf8_lossy(&fetch_out).trim().to_string();
        if fetched.is_empty() {
            return Err(Error::Git("Could not resolve the fetched commit".into()));
        }
        let update = git_base_args_with(Some(git_dir), None, &["update-ref", &refspec, &fetched]);
        self.git(&update, None, None, &[], 30).await?;
        let symref = format!("refs/heads/{}", branch);
        self.git(
            &git_base_args_with(Some(git_dir), None, &["symbolic-ref", "HEAD", &symref]),
            None,
            None,
            &[],
            30,
        )
        .await?;
        self.git(
            &git_base_args_with(Some(git_dir), Some(repo_dir), &["read-tree", &fetched]),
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
        Ok(fetched)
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
        let head_ref = self
            .git(&git_base_args_with(Some(git_dir), None, &["symbolic-ref", "--short", "HEAD"]), None, None, &[], 30)
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())
            .unwrap_or_default();
        if !head_ref.is_empty() && head_ref == branch {
            return Err(Error::Refused("Refusing to publish to the default branch".into()));
        }
        let token = self.installation_token().await?;
        let bot = self.bot_identity(&token).await?;
        clean_untrusted(repo_dir, repo_dir)?;
        let base_sha = self
            .git(&git_base_args_with(Some(git_dir), None, &["rev-parse", "HEAD"]), None, None, &[], 30)
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())?;
        let base_tree = self
            .git(&git_base_args_with(Some(git_dir), None, &["rev-parse", "HEAD^{tree}"]), None, None, &[], 30)
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())?;
        let base_ls = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["ls-tree", "-r", "-z", "--full-tree", "HEAD"]),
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
        if base_entries == new_entries {
            return Ok((PublishOutcome::NoChanges, false));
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
        let branch_ref = format!("refs/heads/{}", branch);
        let existing = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["rev-parse", "--verify", "--quiet", &branch_ref]),
                None,
                None,
                &[],
                30,
            )
            .await
            .ok()
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())
            .filter(|s| !s.is_empty());
        let mut commit_sha = None;
        if let Some(existing_sha) = existing.as_deref() {
            let existing_tree = self
                .git(
                    &git_base_args_with(Some(git_dir), None, &["rev-parse", &format!("{}^{{tree}}", existing_sha)]),
                    None,
                    None,
                    &[],
                    30,
                )
                .await
                .map(|o| String::from_utf8_lossy(&o).trim().to_string())
                .unwrap_or_default();
            let parents = self
                .git(
                    &git_base_args_with(Some(git_dir), None, &["rev-list", "--parents", "-n", "1", existing_sha]),
                    None,
                    None,
                    &[],
                    30,
                )
                .await
                .map(|o| String::from_utf8_lossy(&o).trim().to_string())
                .unwrap_or_default();
            let parent = parents.split_whitespace().nth(1).unwrap_or("");
            if existing_tree == new_tree && parent == base_sha {
                commit_sha = Some(existing_sha.to_string());
            }
        }
        let skip_ci = !auto_ci || entries_touch_ci(&base_entries, &new_entries);
        let sha = match commit_sha {
            Some(sha) => sha,
            None => {
                let full_message = apply_skip_ci(message, skip_ci);
                let args = git_base_args_with(
                    Some(git_dir),
                    None,
                    &["commit-tree", &new_tree, "-p", &base_sha, "-F", "-"],
                );
                let env = [
                    ("GIT_AUTHOR_NAME", bot.login.as_str()),
                    ("GIT_AUTHOR_EMAIL", bot.email.as_str()),
                    ("GIT_COMMITTER_NAME", bot.login.as_str()),
                    ("GIT_COMMITTER_EMAIL", bot.email.as_str()),
                ];
                let out = self
                    .git(&args, Some(full_message.as_bytes()), None, &env, 60)
                    .await?;
                let sha = String::from_utf8_lossy(&out).trim().to_string();
                self.git(
                    &git_base_args_with(Some(git_dir), None, &["update-ref", &branch_ref, &sha]),
                    None,
                    None,
                    &[],
                    30,
                )
                .await?;
                sha
            }
        };
        let refspec = format!("{}:{}", branch_ref, branch_ref);
        self.git(
            &git_base_args_with(Some(git_dir), None, &["push", "origin", &refspec]),
            None,
            Some(&token),
            &[],
            GIT_TIMEOUT,
        )
        .await?;
        Ok((PublishOutcome::Pushed { sha }, skip_ci))
    }
}
