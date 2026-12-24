use super::*;

impl GitHub {
    pub async fn head_touches_ci_config(
        &self,
        pr_number: u64,
        _branch: &str,
        _head_sha: &str,
    ) -> Result<bool, Error> {
        let token = self.installation_token().await?;
        let url = self.api_url(&format!(
            "repos/{}/{}/pulls/{}/files?per_page=100&page=1",
            enc(&self.owner),
            enc(&self.name),
            pr_number
        ));
        let files = match self.get_paged(&url, &token).await {
            Ok(v) => v,
            Err(Error::Api { status: 403, .. }) => return Ok(false),
            Err(e) => return Err(e),
        };
        Ok(files.iter().any(|f| {
            f.get("filename")
                .and_then(as_str)
                .map(touches_ci_config)
                .unwrap_or(false)
        }))
    }

    pub async fn workflow_text(&self) -> Result<String, Error> {
        self.workflow_text_at("").await
    }

    pub async fn workflow_text_at(&self, sha: &str) -> Result<String, Error> {
        let token = self.installation_token().await?;
        let default = self.default_branch(&token).await?;
        let ref_name = if sha.trim().is_empty() { default } else { sha.trim().to_string() };
        let url = self.api_url(&format!(
            "repos/{}/{}/contents/tiny-factory.yaml?ref={}",
            enc(&self.owner),
            enc(&self.name),
            enc(&ref_name)
        ));
        match self.get_with_bearer(&url, &token).await {
            Ok(value) => {
                let Some(content) = value.get("content").and_then(as_str) else {
                    return Ok(String::new());
                };
                let clean: String = content.chars().filter(|c| !c.is_whitespace()).collect();
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(clean.as_bytes())
                    .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(clean.as_bytes()));
                let Ok(bytes) = bytes else {
                    return Ok(String::new());
                };
                let cap = bytes.len().min(65_536);
                Ok(String::from_utf8_lossy(&bytes[..cap]).to_string())
            }
            Err(Error::Api { status: 404, .. }) => Ok(String::new()),
            Err(Error::Api { status: 403, .. }) => Ok(String::new()),
            Err(e) => Err(e),
        }
    }

    pub async fn repo_has_ci(&self) -> Result<bool, Error> {
        let token = self.installation_token().await?;
        let default = self.default_branch(&token).await?;
        let default_head = self.default_head().await.unwrap_or_default();
        let (has, _note) = self.workflows_at(&token, &default, &default_head).await?;
        Ok(has.unwrap_or(false))
    }

    pub async fn run_ci(&self, branch: &str) -> Result<(), Error> {
        validate_branch(self, branch).await?;
        let token = self.installation_token().await?;
        let bot = self.bot_identity(&token).await?;
        let remote = self.remote_url();
        let tmp = std::env::temp_dir().join(format!(
            "tf-ci-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos()
        ));
        fs::create_dir_all(&tmp).map_err(|_| Error::Refused("Could not create a temporary directory".into()))?;
        let _guard = TempGuard(tmp.clone());
        let tmp_str = tmp.to_string_lossy().to_string();
        let clone_args = git_base_args_with(None, None, &[
            "clone",
            "--depth=1",
            "--single-branch",
            "--branch",
            branch,
            &remote,
            &tmp_str,
        ]);
        self.git(&clone_args, None, Some(&token), &[], GIT_TIMEOUT).await?;
        let tmp_git = tmp.join(".git");
        let env = [
            ("GIT_AUTHOR_NAME", bot.login.as_str()),
            ("GIT_AUTHOR_EMAIL", bot.email.as_str()),
            ("GIT_COMMITTER_NAME", bot.login.as_str()),
            ("GIT_COMMITTER_EMAIL", bot.email.as_str()),
        ];
        self.git(
            &git_base_args_with(Some(&tmp_git), Some(&tmp), &["commit", "--allow-empty", "-m", "Trigger CI"]),
            None,
            None,
            &env,
            60,
        )
        .await?;
        let refspec = format!("HEAD:refs/heads/{}", branch);
        self.git(
            &git_base_args_with(Some(&tmp_git), Some(&tmp), &["push", "origin", &refspec]),
            None,
            Some(&token),
            &[],
            GIT_TIMEOUT,
        )
        .await?;
        self.etags.lock().unwrap().clear();
        self.ci_denials.lock().unwrap().clear();
        Ok(())
    }

    pub(super) async fn hash_object(&self, git_dir: &Path, content: &[u8]) -> Result<String, Error> {
        let args = git_base_args_with(Some(git_dir), None, &["hash-object", "-w", "--no-filters", "--stdin"]);
        let out = self.git(&args, Some(content), None, &[], 30).await?;
        Ok(String::from_utf8_lossy(&out).trim().to_string())
    }

    pub(super) async fn base_gitignored(
        &self,
        git_dir: &Path,
        base_entries: &HashMap<String, (String, String)>,
        candidates: &[String],
    ) -> Result<HashSet<String>, Error> {
        if candidates.is_empty() {
            return Ok(HashSet::new());
        }
        let has_ignore = base_entries
            .keys()
            .any(|p| p.rsplit('/').next() == Some(".gitignore"));
        if !has_ignore {
            return Ok(HashSet::new());
        }
        let tmp = std::env::temp_dir().join(format!(
            "tf-ignore-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos()
        ));
        let work = tmp.join("work");
        let bare = tmp.join("git.git");
        let _guard = TempGuard(tmp.clone());
        fs::create_dir_all(&work)
            .map_err(|_| Error::Refused("Could not create a temporary directory".into()))?;
        for (path, (_, sha)) in base_entries {
            if path.rsplit('/').next() != Some(".gitignore") {
                continue;
            }
            let rel = Path::new(path);
            if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
                continue;
            }
            let content = self
                .git(
                    &git_base_args_with(Some(git_dir), None, &["cat-file", "blob", sha]),
                    None,
                    None,
                    &[],
                    30,
                )
                .await?;
            let dest = work.join(rel);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)
                    .map_err(|_| Error::Refused("Could not create a temporary directory".into()))?;
            }
            fs::write(&dest, content)
                .map_err(|_| Error::Refused("Could not write a temporary file".into()))?;
        }
        let bare_str = bare.to_string_lossy().to_string();
        self.git(
            &git_base_args_with(None, None, &["init", "--bare", "-q", &bare_str]),
            None,
            None,
            &[],
            30,
        )
        .await?;
        let mut input = Vec::new();
        for candidate in candidates {
            input.extend_from_slice(candidate.as_bytes());
            input.push(0);
        }
        let args = git_base_args_with(
            Some(&bare),
            Some(&work),
            &["-c", "core.excludesFile=/dev/null", "check-ignore", "--no-index", "-z", "--stdin"],
        );
        let out = self.git_run(&args, Some(&input), None, &[], 30).await?;
        let code = out.status.code();
        if code != Some(0) && code != Some(1) {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let line = stderr.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("unknown error");
            return Err(Error::Git(line.to_string()));
        }
        let mut ignored = HashSet::new();
        for chunk in out.stdout.split(|b| *b == 0) {
            if !chunk.is_empty() {
                if let Ok(path) = std::str::from_utf8(chunk) {
                    ignored.insert(path.to_string());
                }
            }
        }
        Ok(ignored)
    }

    pub(super) async fn git(
        &self,
        args: &[OsString],
        stdin: Option<&[u8]>,
        token: Option<&str>,
        extra_env: &[(&str, &str)],
        timeout_secs: u64,
    ) -> Result<Vec<u8>, Error> {
        let secrets: Vec<&str> = token.into_iter().collect();
        let output = self.git_run(args, stdin, token, extra_env, timeout_secs).await?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let line = stderr
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("unknown error");
            return Err(Error::Git(sanitize(line, &secrets)));
        }
        Ok(output.stdout)
    }

    pub(super) async fn git_run(
        &self,
        args: &[OsString],
        stdin: Option<&[u8]>,
        token: Option<&str>,
        extra_env: &[(&str, &str)],
        timeout_secs: u64,
    ) -> Result<std::process::Output, Error> {
        let secrets: Vec<&str> = token.into_iter().collect();
        let mut cmd = Command::new("git");
        cmd.args(args);
        cmd.env("GIT_TERMINAL_PROMPT", "0");
        cmd.env("GIT_CONFIG_NOSYSTEM", "1");
        cmd.env("GIT_CONFIG_GLOBAL", "/dev/null");
        cmd.env("HOME", "/nonexistent");
        cmd.env("LC_ALL", "C");
        cmd.env_remove("GIT_CONFIG_PARAMETERS");
        cmd.env_remove("GIT_CONFIG_COUNT");
        cmd.env_remove("GIT_CONFIG_KEY_0");
        cmd.env_remove("GIT_CONFIG_VALUE_0");
        cmd.env_remove("GIT_ASKPASS");
        cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() });
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());
        cmd.kill_on_drop(true);
        if let Some(token) = token {
            let basic = base64::engine::general_purpose::STANDARD
                .encode(format!("x-access-token:{}", token));
            cmd.env("GIT_CONFIG_COUNT", "1");
            cmd.env("GIT_CONFIG_KEY_0", "http.extraHeader");
            cmd.env("GIT_CONFIG_VALUE_0", format!("Authorization: Basic {}", basic));
        }
        for (key, value) in extra_env {
            cmd.env(key, value);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| Error::Git(sanitize(&e.to_string(), &secrets)))?;
        if let Some(data) = stdin {
            if let Some(mut si) = child.stdin.take() {
                use tokio::io::AsyncWriteExt;
                let _ = si.write_all(data).await;
                let _ = si.shutdown().await;
            }
        } else {
            drop(child.stdin.take());
        }
        let output = match tokio::time::timeout(
            Duration::from_secs(timeout_secs),
            child.wait_with_output(),
        )
        .await
        {
            Ok(Ok(output)) => output,
            Ok(Err(e)) => return Err(Error::Git(sanitize(&e.to_string(), &secrets))),
            Err(_) => return Err(Error::Git("git command timed out".into())),
        };
        Ok(output)
    }
}
