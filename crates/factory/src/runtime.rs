use super::*;

pub(super) struct ClusterAdapter {
    pub(super) kube: Option<tf_kube::Kube>,
    pub(super) scripted: bool,
    pub(super) forge: Arc<ForgeAdapter>,
    pub(super) data_dir: PathBuf,
}

#[async_trait]
impl Cluster for ClusterAdapter {
    async fn start_job(&self, run: u64, token: &str, timeout_secs: u64) -> PortResult<()> {
        let kube = self.kube.as_ref().ok_or("Kubernetes is not available.")?;
        let run_dir = self.data_dir.join("runs").join(run.to_string());
        let marker = run_dir.join("checkout.done");
        if !marker.exists() {
            let repo_dir = run_dir.join("repo");
            let git_dir = self.data_dir.join("git").join(run.to_string());
            self.forge.checkout(&repo_dir, &git_dir).await?;
            std::fs::create_dir_all(&run_dir).map_err(|e| e.to_string())?;
            let tmp = run_dir.join("checkout.done.tmp");
            std::fs::write(&tmp, b"ok").map_err(|e| e.to_string())?;
            std::fs::rename(&tmp, &marker).map_err(|e| e.to_string())?;
        }
        kube.start_job(&run.to_string(), token, self.scripted, timeout_secs)
            .await
            .map_err(|e| e.to_string())
    }

    async fn job_status(&self, run: u64) -> PortResult<JobStatus> {
        let kube = self.kube.as_ref().ok_or("Kubernetes is not available.")?;
        let st = kube.status(&run.to_string()).await.map_err(|e| e.to_string())?;
        Ok(match st {
            tf_kube::Status::Missing => JobStatus::Missing,
            tf_kube::Status::Pending => JobStatus::Pending,
            tf_kube::Status::Running => JobStatus::Running,
            tf_kube::Status::Succeeded => JobStatus::Succeeded,
            tf_kube::Status::Failed(r) => JobStatus::Failed(r),
        })
    }

    async fn logs(&self, run: u64, since: u64) -> PortResult<Vec<String>> {
        let kube = self.kube.as_ref().ok_or("Kubernetes is not available.")?;
        let lines = kube
            .logs(&run.to_string(), None, Some(since as usize))
            .await
            .map_err(|e| e.to_string())?;
        Ok(lines
            .into_iter()
            .map(|l| {
                if l.timestamp.is_empty() {
                    return l.line;
                }
                match serde_json::from_str::<Value>(&l.line) {
                    Ok(mut v) if v.is_object() => {
                        if let Some(ts) = rfc3339_to_epoch(&l.timestamp) {
                            v["_ts"] = json!(ts);
                        }
                        v.to_string()
                    }
                    _ => l.line,
                }
            })
            .collect())
    }

    async fn delete_job(&self, run: u64) -> PortResult<()> {
        match self.kube.as_ref() {
            Some(k) => k.delete(&run.to_string()).await.map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }
}

pub(super) struct GateAdapter {
    pub(super) ledger: Arc<dyn Ledger>,
    pub(super) tokens: Mutex<HashMap<u64, String>>,
}

#[async_trait]
impl Gate for GateAdapter {
    async fn issue(&self, run: u64, cap_usd: f64) -> PortResult<String> {
        self.issue_with_models(run, cap_usd, &[]).await
    }

    async fn issue_with_models(&self, run: u64, cap_usd: f64, models: &[String]) -> PortResult<String> {
        let mut tokens = self.tokens.lock().unwrap();
        if let Some(t) = tokens.get(&run) {
            return Ok(t.clone());
        }
        let token = self.ledger.issue_with_models(run as i64, cap_usd, models);
        tokens.insert(run, token.clone());
        Ok(token)
    }

    async fn spent(&self, run: u64) -> PortResult<f64> {
        Ok(self.ledger.spent(run as i64))
    }

    async fn revoke(&self, run: u64) -> PortResult<()> {
        self.tokens.lock().unwrap().remove(&run);
        self.ledger.revoke(run as i64);
        Ok(())
    }
}

pub(super) struct WorkspaceAdapter {
    pub(super) data_dir: PathBuf,
}

impl WorkspaceAdapter {
    fn run_dir(&self, run: u64) -> PathBuf {
        self.data_dir.join("runs").join(run.to_string())
    }
}

#[async_trait]
impl Workspace for WorkspaceAdapter {
    async fn write_task(&self, run: u64, task: &Task, checkout_ready: bool) -> PortResult<()> {
        let dir = self.run_dir(run);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        if checkout_ready {
            // A replacement pod reuses its task. Only a fresh checkout starts a new attempt.
            for name in ["result.json", "checkpoint.json"] {
                match std::fs::remove_file(dir.join(name)) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(format!("Cannot clear the previous attempt: {e}")),
                }
            }
            let tmp = dir.join("checkout.done.tmp");
            std::fs::write(&tmp, b"ok").map_err(|e| e.to_string())?;
            std::fs::rename(tmp, dir.join("checkout.done")).map_err(|e| e.to_string())?;
        }
        let data = serde_json::to_vec_pretty(task).map_err(|e| e.to_string())?;
        let tmp = dir.join("task.json.tmp");
        std::fs::write(&tmp, data).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, dir.join("task.json")).map_err(|e| e.to_string())
    }

    async fn read_result(&self, run: u64) -> PortResult<Option<AgentResult>> {
        let path = self.run_dir(run).join("result.json");
        let mut f = match std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(O_NOFOLLOW)
            .open(&path)
        {
            Ok(f) => f,
            Err(_) => return Ok(None),
        };
        let mut s = String::new();
        if f.by_ref().take(MAX_RESULT_BYTES).read_to_string(&mut s).is_err() {
            return Ok(None);
        }
        let Ok(mut v) = serde_json::from_str::<Value>(&s) else {
            return Ok(None);
        };
        for field in ["title", "summary", "question", "recommendation", "evidence", "reason", "plan"] {
            if let Some(Value::Array(items)) = v.get(field).cloned() {
                let text = items
                    .iter()
                    .map(|item| match item {
                        Value::String(t) => t.trim().to_string(),
                        other => other.to_string().trim().to_string(),
                    })
                    .filter(|t| !t.is_empty())
                    .map(|t| format!("- {t}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                v[field] = Value::String(text);
            }
        }
        Ok(serde_json::from_value::<AgentResult>(v).ok())
    }

    async fn remove(&self, run: u64) -> PortResult<()> {
        let dir = self.run_dir(run);
        let git_dir = self.data_dir.join("git").join(run.to_string());
        tokio::task::spawn_blocking(move || {
            let mut first_err = None;
            for path in [dir, git_dir] {
                match std::fs::remove_dir_all(&path) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => {
                        if first_err.is_none() {
                            first_err = Some(format!("Could not remove the run folder: {e}"));
                        }
                    }
                }
            }
            match first_err {
                Some(e) => Err(e),
                None => Ok(()),
            }
        })
        .await
        .map_err(|e| format!("Could not remove the run folder: {e}"))?
    }
}
