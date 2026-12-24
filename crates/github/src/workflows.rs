use super::*;

impl GitHub {
    pub async fn head_touches_ci_config(
        &self,
        pr_number: u64,
        _branch: &str,
        _head_sha: &str,
    ) -> Result<bool, Error> {
        let token = self.installation_token().await?;
        let url = self.repo(&format!("pulls/{}/files?per_page=100&page=1", pr_number));
        let files = match self.get_paged(&url, &token).await {
            Ok(v) => v,
            Err(Error::Api { status: 403, .. }) => return Ok(false),
            Err(e) => return Err(e),
        };
        Ok(files.iter().any(|f| touches_ci_config(string(&f["filename"]))))
    }

    pub async fn workflow_text(&self) -> Result<String, Error> {
        self.workflow_text_at("").await
    }

    pub async fn workflow_text_at(&self, sha: &str) -> Result<String, Error> {
        let token = self.installation_token().await?;
        let default = self.default_branch(&token).await?;
        let ref_name = if sha.trim().is_empty() { default } else { sha.trim().to_string() };
        let url = self.repo(&format!("contents/tiny-factory.yaml?ref={}", enc(&ref_name)));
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
        let tmp = TempGuard::new()?;
        let dir = &tmp.0;
        self.setup_git_remote(dir).await?;
        let reference = format!("refs/heads/{branch}");
        self.network(dir, &token, &["fetch", "--no-tags", "--depth=1", "origin", &reference]).await?;
        let head = self.text(dir, &["rev-parse", "FETCH_HEAD"]).await?;
        let tree = self.text(dir, &["rev-parse", "FETCH_HEAD^{tree}"]).await?;
        let sha = self.commit(dir, &tree, &[&head], "Trigger CI", &bot, false).await?;
        self.network(dir, &token, &["push", "origin", &format!("{sha}:{reference}")]).await?;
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
        base_entries: &Tree,
        candidates: &[String],
    ) -> Result<HashSet<String>, Error> {
        let ignores = base_entries.iter().filter(|(p, _)| p.rsplit('/').next() == Some(".gitignore"));
        if candidates.is_empty() || ignores.clone().next().is_none() {
            return Ok(HashSet::new());
        }
        let tmp = TempGuard::new()?;
        let work = tmp.0.join("work");
        let bare = tmp.0.join("git.git");
        for (path, (_, sha)) in ignores {
            let rel = Path::new(path);
            if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
                continue;
            }
            let content = self.local(git_dir, &["cat-file", "blob", sha]).await?;
            let dest = work.join(rel);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)
                    .map_err(|_| Error::Refused("Could not create a temporary directory".into()))?;
            }
            fs::write(&dest, content)
                .map_err(|_| Error::Refused("Could not write a temporary file".into()))?;
        }
        let init = git_base_args_with(None, None, &["init", "--bare", "-q", &bare.to_string_lossy()]);
        self.git(&init, None, None, &[], 30).await?;
        let input = candidates.join("\0") + "\0";
        let args = git_base_args_with(
            Some(&bare),
            Some(&work),
            &["-c", "core.excludesFile=/dev/null", "check-ignore", "--no-index", "-z", "--stdin"],
        );
        let out = self.git_run(&args, Some(input.as_bytes()), None, &[], 30).await?;
        let code = out.status.code();
        if code != Some(0) && code != Some(1) {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let line = stderr.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("unknown error");
            return Err(Error::Git(line.to_string()));
        }
        Ok(String::from_utf8_lossy(&out.stdout).split_terminator('\0').map(String::from).collect())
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
        cmd.envs(extra_env.iter().copied());
        let execute = async {
            let mut child = cmd.spawn()?;
            if let Some(data) = stdin {
                use tokio::io::AsyncWriteExt;
                child.stdin.take().unwrap().write_all(data).await?;
            }
            child.wait_with_output().await
        };
        tokio::time::timeout(Duration::from_secs(timeout_secs), execute).await
            .map_err(|_| Error::Git("git command timed out".into()))?
            .map_err(|e| Error::Git(sanitize(&e.to_string(), &secrets)))
    }
}

impl TempGuard {
    fn new() -> Result<Self, Error> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let path = std::env::temp_dir().join(format!("tf-git-{}-{now}", std::process::id()));
        fs::create_dir(&path).map_err(|_| Error::Refused("Could not create a temporary directory".into()))?;
        Ok(Self(path))
    }
}
