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
        let unknown = |note| CiInfo {
            has_workflows: true,
            state: "unknown".into(),
            url: checks_url.clone(),
            note,
            ..Default::default()
        };
        if let Some(note) = [def_note, head_note].into_iter().find(|s| !s.is_empty()) {
            return Ok(unknown(note));
        }
        if def_has != Some(true) && head_has != Some(true) {
            return Ok(CiInfo { state: "no_ci".into(), ..Default::default() });
        }
        let key = format!("ci:{number}:{}", if head_sha.is_empty() { branch } else { head_sha });
        if let Some((_, note)) = self.ci_denials.lock().unwrap().get(&key).filter(|(at, _)| unix_now() - at < 300) {
            return Ok(unknown(note.clone()));
        }
        let mut sources = vec![(self.runs_url(head_sha, branch, 100), "workflow_runs")];
        if !head_sha.is_empty() {
            let path = format!("commits/{}/check-runs?per_page=100&page=1", enc(head_sha));
            sources.push((self.repo(&path), "check_runs"));
        }
        let mut running = false;
        let mut failed = false;
        let mut infra = false;
        let mut passed = false;
        for (url, field) in sources {
            let items = match self.ci_items(&url, &token, field).await {
                Err(Error::Api { status: 403, .. }) => {
                    let note = "The bot isn't allowed to read CI results; look on GitHub.".to_owned();
                    self.ci_denials.lock().unwrap().insert(key, (unix_now(), note.clone()));
                    return Ok(unknown(note));
                }
                other => other?,
            };
            for item in items {
                if active(&item) {
                    running = true;
                    continue;
                }
                match conclusion(&item).as_str() {
                    "failure" | "timed_out" => failed = true,
                    "cancelled" | "action_required" | "startup_failure" | "stale" => infra = true,
                    "success" | "skipped" | "neutral" => passed = true,
                    _ => {}
                }
            }
        }
        let state = if running {
            "running"
        } else if failed || infra {
            "failed"
        } else if passed {
            "passed"
        } else {
            "not_run"
        };
        Ok(CiInfo {
            has_workflows: true,
            state: state.into(),
            url: checks_url,
            infra: infra && !failed,
            ..Default::default()
        })
    }

    fn runs_url(&self, sha: &str, branch: &str, count: usize) -> String {
        let filter = if sha.is_empty() {
            format!("branch={}", enc(branch))
        } else {
            format!("head_sha={}", enc(sha))
        };
        self.repo(&format!("actions/runs?{filter}&per_page={count}&page=1"))
    }

    async fn ci_items(&self, url: &str, token: &str, field: &str) -> Result<Vec<Value>, Error> {
        match self.get_paged_object(url, token, field).await {
            Err(Error::Api { status: 404, .. }) => Ok(vec![]),
            other => other,
        }
    }

    async fn jobs(&self, token: &str, run: &Value) -> Result<Vec<Value>, Error> {
        let Some(id) = run["id"].as_u64() else { return Ok(vec![]) };
        let url = self.repo(&format!("actions/runs/{id}/jobs?per_page=100&page=1"));
        self.ci_items(&url, token, "jobs").await
    }

    pub async fn ci_failure(&self, head_sha: &str, branch: &str) -> Result<CiFailure, Error> {
        let token = self.installation_token().await?;
        let url = self.runs_url(head_sha, branch, 100);
        match self.failure_logs(&token, &url).await {
            Err(Error::Api { status: 403, .. }) => Ok(CiFailure {
                note: "The bot isn't allowed to read CI logs; look on GitHub.".into(),
                ..Default::default()
            }),
            other => other,
        }
    }

    async fn failure_logs(&self, token: &str, url: &str) -> Result<CiFailure, Error> {
        let mut result = CiFailure::default();
        let mut logs = Vec::new();
        for run in self.ci_items(url, token, "workflow_runs").await? {
            if active(&run) || !failed(&run) {
                continue;
            }
            for job in self.jobs(token, &run).await? {
                if active(&job) || !failed(&job) {
                    continue;
                }
                let name = record_job(&mut result.failed_jobs, &job);
                let Some(id) = job["id"].as_u64() else { continue };
                let url = self.repo(&format!("actions/jobs/{id}/logs"));
                let req = self.request(self.client.get(url), token);
                let response = match self.send_checked(req, &[token]).await {
                    Err(Error::Api { status: 404, .. }) => continue,
                    other => other?,
                };
                let bytes = response.bytes().await.map_err(|_| Error::Http("Could not read the CI log".into()))?;
                let text = String::from_utf8_lossy(&bytes[..bytes.len().min(262_144)]);
                logs.push(format!("Job {name}:\n{}", tail_chars(&redact_ci_log(&text), 4000)));
            }
        }
        result.logs = tail_chars(&logs.join("\n\n"), 16000);
        Ok(result)
    }

    pub async fn ci_base_failures(&self) -> Result<Vec<String>, Error> {
        let token = self.installation_token().await?;
        let default = self.default_branch(&token).await?;
        let url = self.runs_url("", &default, 5);
        let runs = match self.ci_items(&url, &token, "workflow_runs").await {
            Err(Error::Api { status: 403, .. }) => return Ok(vec![]),
            other => other?,
        };
        let mut names = Vec::new();
        if let Some(run) = runs.iter().find(|r| r["status"] == "completed").filter(|r| failed(r)) {
            for job in self.jobs(&token, run).await.unwrap_or_default().iter().filter(|j| failed(j)) {
                record_job(&mut names, job);
            }
        }
        Ok(names)
    }

    pub async fn ci_rerun(&self, head_sha: &str, branch: &str) -> Result<(), Error> {
        let token = self.installation_token().await?;
        let url = self.runs_url(head_sha, branch, 20);
        let runs = match self.get_paged_object(&url, &token, "workflow_runs").await {
            Err(Error::Api { status: 403, .. }) => {
                return Err(Error::Refused("The bot isn't allowed to rerun CI; look on GitHub.".into()));
            }
            other => other?,
        };
        let run = runs.iter().find(|r| failed(r)).or_else(|| runs.first());
        let id = run.and_then(|r| r["id"].as_u64())
            .ok_or_else(|| Error::Refused("No CI run was found to rerun.".into()))?;
        let url = self.repo(&format!("actions/runs/{id}/rerun"));
        self.request_json(reqwest::Method::POST, &url, &token, &json!({})).await?;
        self.ci_denials.lock().unwrap().clear();
        Ok(())
    }
}

fn active(item: &Value) -> bool {
    let status = string(&item["status"]);
    !status.is_empty() && !status.eq_ignore_ascii_case("completed")
}

fn conclusion(item: &Value) -> String {
    string(&item["conclusion"]).to_ascii_lowercase()
}

fn failed(item: &Value) -> bool {
    !matches!(conclusion(item).as_str(), "success" | "skipped" | "neutral" | "")
}

fn record_job<'a>(names: &mut Vec<String>, job: &'a Value) -> &'a str {
    let name = job["name"].as_str().unwrap_or("job");
    if !names.iter().any(|n| n == name) {
        names.push(name.into());
    }
    name
}
