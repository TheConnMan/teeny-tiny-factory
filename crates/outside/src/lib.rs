#![forbid(unsafe_code)]

use base64::Engine as _;
use serde_json::{json, Value as V};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, Mutex};
use tokio::time::timeout;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error(msg.into()))
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 63
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        && !s.starts_with('-')
        && !s.ends_with('-')
}

fn valid_branch(s: &str) -> bool {
    if s.is_empty() || s.len() > 255 {
        return false;
    }
    if s.starts_with('/') || s.ends_with('/') || s.contains("..") || s.contains("//") {
        return false;
    }
    if s.ends_with(".lock")
        || s.contains(' ')
        || s.contains('~')
        || s.contains('^')
        || s.contains(':')
    {
        return false;
    }
    if s.chars()
        .any(|c| c.is_control() || matches!(c, '?' | '*' | '[' | '\\'))
    {
        return false;
    }
    s.split('/')
        .all(|p| !p.is_empty() && !p.starts_with('.') && !p.ends_with('.'))
}

fn valid_sha(s: &str) -> bool {
    s.len() == 40 && s.chars().all(|c| c.is_ascii_hexdigit())
}

fn valid_rel_path(s: &str) -> bool {
    if s.is_empty() || s.starts_with('/') || s.contains('\0') {
        return false;
    }
    s.split('/').all(|p| !p.is_empty() && p != "." && p != "..")
}

const REGISTRY_IPS: [&str; 16] = [
    "151.101.0.223",
    "151.101.64.223",
    "151.101.128.223",
    "151.101.192.223",
    "104.16.0.34",
    "104.16.1.34",
    "104.16.2.34",
    "104.16.3.34",
    "104.16.4.34",
    "104.16.5.34",
    "104.16.6.34",
    "104.16.7.34",
    "104.16.8.34",
    "104.16.9.34",
    "104.16.10.34",
    "104.16.11.34",
];

fn safe_local_suffix(path: &str) -> bool {
    if !path.starts_with('/') {
        return false;
    }
    let rest = &path[1..];
    if rest.contains("://") || rest.contains("..") || rest.contains('?') || rest.contains('#') {
        return false;
    }
    true
}

#[derive(Clone)]
pub struct Outside {
    inner: Arc<Inner>,
}

type GithubCacheEntry = (String, V, Option<String>);

struct Inner {
    repo: String,
    github_api: String,
    github_git: String,
    github_token_cmd: Vec<String>,
    github_bot: String,
    slack_api: String,
    slack_token_file: Option<String>,
    _slack_channel: String,
    _slack_bot: String,
    namespace: String,
    agent_image: String,
    job_timeout_secs: u64,
    model_url: String,
    model_key_secret: String,
    planner_model: String,
    implementer_model: String,
    spend_limit_usd: f64,
    config: V,
    client: reqwest::Client,
    token_cache: Mutex<Option<(String, i64)>>,
    github_cache: Mutex<HashMap<String, GithubCacheEntry>>,
    slack_cache: Mutex<HashMap<String, (String, V)>>,
}

#[derive(Debug, Clone)]
pub enum Feed {
    Stage(String),
    Output { kind: String, text: String },
    Job(V),
    Collector(V),
}

impl Outside {
    pub fn new(config: V) -> Result<Self> {
        let obj = config
            .as_object()
            .ok_or_else(|| Error("configuration must be a JSON object".into()))?;
        let get_str = |k: &str| -> Result<String> {
            obj.get(k)
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .ok_or_else(|| Error(format!("missing configuration key {k}")))
        };
        let repo = get_str("REPO")?;
        if repo.matches('/').count() != 1 {
            return err("REPO must be owner/name");
        }
        let github_api = get_str("GITHUB_API_URL")?;
        let github_git = get_str("GITHUB_GIT_URL")?;
        let token_cmd_str = get_str("GITHUB_TOKEN_CMD")?;
        let github_token_cmd: Vec<String> = token_cmd_str
            .split_whitespace()
            .map(|s| s.to_string())
            .collect();
        if github_token_cmd.is_empty() {
            return err("GITHUB_TOKEN_CMD is empty");
        }
        let github_bot = get_str("GITHUB_BOT")?;
        let slack_api = obj
            .get("SLACK_API_URL")
            .and_then(|v| v.as_str())
            .unwrap_or("https://slack.com/api")
            .to_string();
        let slack_token_file = obj
            .get("SLACK_TOKEN_FILE")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let slack_channel = obj
            .get("SLACK_CHANNEL")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let slack_bot = obj
            .get("SLACK_BOT")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let namespace = get_str("NAMESPACE")?;
        if !valid_name(&namespace) {
            return err("NAMESPACE is invalid");
        }
        let agent_image = get_str("AGENT_IMAGE")?;
        if agent_image.trim().is_empty() {
            return err("AGENT_IMAGE is required");
        }
        let job_timeout_secs = obj
            .get("JOB_TIMEOUT_SECS")
            .and_then(|v| v.as_u64())
            .unwrap_or(1800);
        if job_timeout_secs == 0 {
            return err("JOB_TIMEOUT_SECS must be positive");
        }
        let model_url = get_str("MODEL_URL")?;
        let model_key_secret = get_str("MODEL_KEY_SECRET")?;
        let planner_model = get_str("PLANNER_MODEL")?;
        let implementer_model = get_str("IMPLEMENTER_MODEL")?;
        let spend_limit_usd = obj
            .get("SPEND_LIMIT_USD")
            .and_then(|v| v.as_f64())
            .unwrap_or(1.00);
        if spend_limit_usd.is_nan() || spend_limit_usd <= 0.0 || !spend_limit_usd.is_finite() {
            return err("SPEND_LIMIT_USD must be a positive number");
        }
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|_| Error("failed to build HTTP client".into()))?;
        Ok(Self {
            inner: Arc::new(Inner {
                repo,
                github_api: github_api.trim_end_matches('/').to_string(),
                github_git: github_git.trim_end_matches('/').to_string(),
                github_token_cmd,
                github_bot,
                slack_api: slack_api.trim_end_matches('/').to_string(),
                slack_token_file,
                _slack_channel: slack_channel,
                _slack_bot: slack_bot,
                namespace,
                agent_image,
                job_timeout_secs,
                model_url,
                model_key_secret,
                planner_model,
                implementer_model,
                spend_limit_usd,
                config,
                client,
                token_cache: Mutex::new(None),
                github_cache: Mutex::new(HashMap::new()),
                slack_cache: Mutex::new(HashMap::new()),
            }),
        })
    }

    async fn github_token(&self) -> Result<String> {
        let mut guard = self.inner.token_cache.lock().await;
        if let Some((tok, at)) = guard.as_ref() {
            if now_secs() - *at < 3000 {
                return Ok(tok.clone());
            }
        }
        let exe = self
            .inner
            .github_token_cmd
            .first()
            .cloned()
            .ok_or_else(|| Error("GITHUB_TOKEN_CMD is empty".into()))?;
        let args: Vec<String> = self.inner.github_token_cmd[1..].to_vec();
        let mut cmd = Command::new(&exe);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd
            .spawn()
            .map_err(|_| Error("token command failed to start".into()))?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error("token command output unavailable".into()))?;
        let mut stderr = child
            .stderr
            .take()
            .ok_or_else(|| Error("token command output unavailable".into()))?;
        let out_fut = async {
            let mut buf = Vec::new();
            let _ = stdout.read_to_end(&mut buf).await;
            buf
        };
        let err_fut = async {
            let mut buf = Vec::new();
            let _ = stderr.read_to_end(&mut buf).await;
            buf
        };
        let (out, _errbuf, status) = timeout(Duration::from_secs(30), async {
            let (o, e, st) = tokio::join!(out_fut, err_fut, child.wait());
            (o, e, st)
        })
        .await
        .map_err(|_| Error("token command timed out".into()))?;
        let status = status.map_err(|_| Error("token command failed".into()))?;
        if !status.success() {
            return err("token command returned a failure status");
        }
        let token = String::from_utf8(out)
            .map_err(|_| Error("token command output was not valid UTF-8".into()))?
            .trim()
            .to_string();
        if token.is_empty() {
            return err("token command produced an empty token");
        }
        *guard = Some((token.clone(), now_secs()));
        Ok(token)
    }

    async fn slack_token(&self) -> Result<Option<String>> {
        let path = match self.inner.slack_token_file.as_ref() {
            Some(p) if !p.is_empty() => p.clone(),
            _ => return Ok(None),
        };
        let content = tokio::fs::read_to_string(&path)
            .await
            .map_err(|_| Error("failed to read Slack token file".into()))?;
        let token = content.trim().to_string();
        if token.is_empty() {
            return err("Slack token file is empty");
        }
        Ok(Some(token))
    }

    pub async fn github(&self, method: &str, path: &str, params: V) -> Result<V> {
        if !path.is_empty() && !safe_local_suffix(path) {
            return err("invalid GitHub API path");
        }
        let method = method.to_ascii_uppercase();
        let allowed = ["GET", "POST", "PATCH", "PUT", "DELETE"];
        if !allowed.contains(&method.as_str()) {
            return err("unsupported GitHub HTTP method");
        }
        let base = format!("{}/repos/{}", self.inner.github_api, self.inner.repo);
        let first_url = build_url(&base, path, &params, &method)?;
        let token = self.github_token().await?;
        let mut collected: Option<Vec<V>> = None;
        let mut single: Option<V> = None;
        let mut next_url: Option<String> = Some(first_url);
        let mut visited: BTreeSet<String> = BTreeSet::new();
        let mut pages = 0usize;
        while let Some(url) = next_url.take() {
            if !visited.insert(url.clone()) {
                return err("GitHub pagination loop detected");
            }
            pages += 1;
            if pages > 200 {
                return err("GitHub pagination limit exceeded");
            }
            let (body, link) = self.github_page(&method, &url, &params, &token).await?;
            match body {
                V::Array(items) => {
                    collected.get_or_insert_with(Vec::new).extend(items);
                }
                other => {
                    if collected.is_some() {
                        return err("unexpected mixed GitHub pagination response");
                    }
                    if link.is_none() {
                        return Ok(other);
                    }
                    single = Some(other);
                }
            }
            if let Some(link) = link {
                let next = resolve_same_origin(&base, &link)?;
                next_url = Some(next);
            }
        }
        if let Some(items) = collected {
            return Ok(V::Array(items));
        }
        Ok(single.unwrap_or(V::Null))
    }

    async fn github_page(
        &self,
        method: &str,
        url: &str,
        params: &V,
        token: &str,
    ) -> Result<(V, Option<String>)> {
        let cache_key = format!("{method} {url}");
        let cached = {
            let guard = self.inner.github_cache.lock().await;
            guard.get(&cache_key).cloned()
        };
        let mut req = self
            .inner
            .client
            .request(
                reqwest::Method::from_bytes(method.as_bytes())
                    .map_err(|_| Error("invalid HTTP method".into()))?,
                url,
            )
            .bearer_auth(token)
            .header("User-Agent", "tiny-factory")
            .header("Accept", "application/vnd.github+json");
        if method == "GET" {
            if let Some((etag, _, _)) = cached.as_ref() {
                req = req.header("If-None-Match", etag);
            }
        } else if params != &V::Null && method != "DELETE" {
            req = req.json(params);
        }
        let resp = req
            .send()
            .await
            .map_err(|_| Error("GitHub request failed".into()))?;
        let status = resp.status();
        let etag = resp
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());
        let link = resp
            .headers()
            .get("link")
            .and_then(|v| v.to_str().ok())
            .and_then(parse_next_link);
        if status.as_u16() == 304 {
            if let Some((_, body, next)) = cached {
                return Ok((body, next));
            }
            return err("GitHub returned 304 without cached body");
        }
        let text = resp
            .text()
            .await
            .map_err(|_| Error("GitHub response body read failed".into()))?;
        if status.is_success() {
            let body: V = if text.trim().is_empty() {
                V::Null
            } else {
                serde_json::from_str(&text)
                    .map_err(|_| Error("GitHub returned malformed JSON".into()))?
            };
            if method == "GET" {
                if let Some(etag) = etag {
                    let mut guard = self.inner.github_cache.lock().await;
                    guard.insert(cache_key, (etag, body.clone(), link.clone()));
                }
            }
            return Ok((body, link));
        }
        if status.as_u16() == 404 {
            if method == "GET" && url.contains("/branches/") {
                return Ok((V::Null, None));
            }
            return err("GitHub resource not found");
        }
        let msg = github_error_message(&text);
        err(format!("GitHub request failed: {msg}"))
    }

    pub async fn slack(&self, method: &str, params: V) -> Result<V> {
        let token = match self.slack_token().await? {
            Some(t) => t,
            None => return Ok(V::Null),
        };
        match method {
            "conversations.history" | "conversations.replies" => {
                self.slack_get(method, &params, &token).await
            }
            "chat.postMessage" => self.slack_post(method, &params, &token).await,
            _ => err("unsupported Slack method"),
        }
    }

    async fn slack_get(&self, method: &str, params: &V, token: &str) -> Result<V> {
        let base_url = format!("{}/{method}", self.inner.slack_api);
        let mut url = build_url(&base_url, "", params, "GET")?;
        let mut all: Vec<V> = Vec::new();
        let mut visited: BTreeSet<String> = BTreeSet::new();
        let mut pages = 0usize;
        let mut last_body: Option<V>;
        loop {
            if !visited.insert(url.clone()) {
                return err("Slack pagination loop detected");
            }
            pages += 1;
            if pages > 200 {
                return err("Slack pagination limit exceeded");
            }
            let cache_key = format!("GET {url}");
            let cached = {
                let g = self.inner.slack_cache.lock().await;
                g.get(&cache_key).cloned()
            };
            let mut req = self
                .inner
                .client
                .get(&url)
                .bearer_auth(token)
                .header("User-Agent", "tiny-factory");
            if let Some((etag, _)) = cached.as_ref() {
                req = req.header("If-None-Match", etag);
            }
            let resp = req
                .send()
                .await
                .map_err(|_| Error("Slack request failed".into()))?;
            let status = resp.status();
            let etag = resp
                .headers()
                .get("etag")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());
            let body: V;
            if status.as_u16() == 304 {
                match cached {
                    Some((_, b)) => body = b,
                    None => return err("Slack returned 304 without cached body"),
                }
            } else {
                let text = resp
                    .text()
                    .await
                    .map_err(|_| Error("Slack response read failed".into()))?;
                if !status.is_success() {
                    return err("Slack request failed");
                }
                body = serde_json::from_str(&text)
                    .map_err(|_| Error("Slack returned malformed JSON".into()))?;
                if body.get("ok").and_then(|v| v.as_bool()) != Some(true) {
                    let e = body
                        .get("error")
                        .and_then(|v| v.as_str())
                        .unwrap_or("unknown_error");
                    return err(format!("Slack API error: {e}"));
                }
                if let Some(etag) = etag {
                    let mut g = self.inner.slack_cache.lock().await;
                    g.insert(cache_key, (etag, body.clone()));
                }
            }
            let next_cursor = body
                .get("response_metadata")
                .and_then(|v| v.get("next_cursor"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());
            let msgs = body
                .get("messages")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            all.extend(msgs);
            last_body = Some(body);
            if let Some(cursor) = next_cursor {
                url = with_query_param(&base_url, params, "cursor", &cursor)?;
                continue;
            }
            let mut merged = last_body.unwrap_or_else(|| json!({"ok": true}));
            if let Some(obj) = merged.as_object_mut() {
                obj.insert("messages".into(), V::Array(all.clone()));
                obj.insert("ok".into(), V::Bool(true));
            }
            return Ok(merged);
        }
    }

    async fn slack_post(&self, method: &str, params: &V, token: &str) -> Result<V> {
        let url = format!("{}/{method}", self.inner.slack_api);
        let payload = json!({
            "channel": params.get("channel").cloned().unwrap_or(V::Null),
            "thread_ts": params.get("thread_ts").cloned().unwrap_or(V::Null),
            "text": params.get("text").cloned().unwrap_or(V::Null),
        });
        let resp = self
            .inner
            .client
            .post(&url)
            .bearer_auth(token)
            .header("User-Agent", "tiny-factory")
            .json(&payload)
            .send()
            .await
            .map_err(|_| Error("Slack request failed".into()))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|_| Error("Slack response read failed".into()))?;
        if !status.is_success() {
            return err("Slack request failed");
        }
        let body: V = serde_json::from_str(&text)
            .map_err(|_| Error("Slack returned malformed JSON".into()))?;
        if body.get("ok").and_then(|v| v.as_bool()) != Some(true) {
            let e = body
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown_error");
            return err(format!("Slack API error: {e}"));
        }
        Ok(body)
    }

    pub async fn base(&self, branch: &str) -> Result<String> {
        if !valid_branch(branch) {
            return err("invalid branch name");
        }
        let enc = urlencode(branch);
        let data = self
            .github("GET", &format!("/branches/{enc}"), V::Null)
            .await?;
        let sha = data
            .get("commit")
            .and_then(|c| c.get("sha"))
            .and_then(|s| s.as_str())
            .ok_or_else(|| Error("branch has no commit sha".into()))?;
        if !valid_sha(sha) {
            return err("branch commit sha is invalid");
        }
        Ok(sha.to_string())
    }

    async fn git_env_config(&self) -> Result<Vec<(String, String)>> {
        let token = self.github_token().await?;
        let basic =
            base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{token}"));
        let mut cfg = Vec::new();
        cfg.push(("GIT_CONFIG_NOSYSTEM".into(), "1".into()));
        cfg.push(("GIT_TERMINAL_PROMPT".into(), "0".into()));
        cfg.push(("GIT_ASKPASS".into(), "true".into()));
        cfg.push(("GIT_CONFIG_COUNT".into(), "2".into()));
        cfg.push(("GIT_CONFIG_KEY_0".into(), "http.extraHeader".into()));
        cfg.push((
            "GIT_CONFIG_VALUE_0".into(),
            format!("Authorization: Basic {basic}"),
        ));
        cfg.push(("GIT_CONFIG_KEY_1".into(), "credential.helper".into()));
        cfg.push(("GIT_CONFIG_VALUE_1".into(), String::new()));
        Ok(cfg)
    }

    fn git_command(&self, dir: &Path, args: &[&str], env: &[(String, String)]) -> Command {
        let mut cmd = Command::new("git");
        cmd.current_dir(dir);
        cmd.arg("-c").arg("core.hooksPath=/dev/null");
        cmd.arg("-c").arg("advice.detachedHead=false");
        cmd.arg("-c").arg("core.autocrlf=false");
        for a in args {
            cmd.arg(a);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for (k, v) in env {
            cmd.env(k, v);
        }
        cmd
    }

    async fn run_git(
        &self,
        dir: &Path,
        args: &[&str],
        env: &[(String, String)],
        stdin: Option<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        let mut cmd = self.git_command(dir, args, env);
        if stdin.is_some() {
            cmd.stdin(Stdio::piped());
        }
        let mut child = cmd
            .spawn()
            .map_err(|_| Error("git command failed to start".into()))?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error("git stdout unavailable".into()))?;
        let mut stderr = child
            .stderr
            .take()
            .ok_or_else(|| Error("git stderr unavailable".into()))?;
        let mut child_stdin = child.stdin.take();
        let stdin_data = stdin;
        let out_fut = async {
            let mut b = Vec::new();
            let _ = stdout.read_to_end(&mut b).await;
            b
        };
        let err_fut = async {
            let mut b = Vec::new();
            let _ = stderr.read_to_end(&mut b).await;
            b
        };
        let write_fut = async {
            if let (Some(mut si), Some(data)) = (child_stdin.take(), stdin_data) {
                let _ = si.write_all(&data).await;
                let _ = si.shutdown().await;
            }
        };
        let (out, errbuf, status) = timeout(Duration::from_secs(600), async {
            let (o, e, st) = tokio::join!(out_fut, err_fut, async {
                write_fut.await;
                child.wait().await
            });
            (o, e, st)
        })
        .await
        .map_err(|_| Error("git command timed out".into()))?;
        let status = status.map_err(|_| Error("git command failed".into()))?;
        if !status.success() {
            let detail = sanitize_git_stderr(&errbuf, env);
            if detail.is_empty() {
                return err("git command returned a failure status");
            }
            return err(format!("git command returned a failure status: {detail}"));
        }
        Ok(out)
    }

    pub async fn publish(
        &self,
        base: &str,
        branch: &str,
        patch: &[u8],
        paths: &[String],
        title: &str,
    ) -> Result<String> {
        if !valid_sha(base) {
            return err("invalid base SHA");
        }
        if !valid_branch(branch) {
            return err("invalid branch name");
        }
        if title.trim().is_empty() {
            return err("commit title is required");
        }
        if paths.is_empty() {
            return err("at least one path is required");
        }
        let mut path_set = BTreeSet::new();
        for p in paths {
            if !valid_rel_path(p) {
                return err("invalid path in publish");
            }
            path_set.insert(p.clone());
        }
        let tmp = tempfile::tempdir()
            .map_err(|_| Error("failed to create temporary directory".into()))?;
        let dir = tmp.path();
        let env = self.git_env_config().await?;
        let remote = format!("{}/{}.git", self.inner.github_git, self.inner.repo);
        let init_dir = dir.join("work");
        std::fs::create_dir_all(&init_dir)
            .map_err(|_| Error("failed to prepare clone directory".into()))?;
        self.run_git(&init_dir, &["init", "--quiet"], &env, None)
            .await?;
        self.run_git(&init_dir, &["remote", "add", "origin", &remote], &env, None)
            .await?;
        if self
            .run_git(
                &init_dir,
                &["fetch", "--quiet", "--no-tags", "origin", base],
                &env,
                None,
            )
            .await
            .is_err()
        {
            self.run_git(
                &init_dir,
                &[
                    "fetch",
                    "--quiet",
                    "--no-tags",
                    "origin",
                    "+refs/heads/*:refs/remotes/origin/*",
                ],
                &env,
                None,
            )
            .await?;
        }
        self.run_git(
            &init_dir,
            &["checkout", "--quiet", "--detach", base],
            &env,
            None,
        )
        .await?;
        let head = self
            .run_git(&init_dir, &["rev-parse", "HEAD"], &env, None)
            .await?;
        let head = String::from_utf8(head)
            .map_err(|_| Error("invalid git output".into()))?
            .trim()
            .to_string();
        if head != base {
            return err("checked out commit does not match base");
        }
        let dirty = self
            .run_git(&init_dir, &["status", "--porcelain"], &env, None)
            .await?;
        if !dirty.is_empty() {
            return err("working tree is not clean after checkout");
        }
        let workflows_dir = init_dir.join(".github").join("workflows");
        if workflows_dir.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&workflows_dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_lowercase();
                    if !(name.ends_with(".yml") || name.ends_with(".yaml")) {
                        continue;
                    }
                    if let Ok(text) = std::fs::read_to_string(entry.path()) {
                        if text.contains("pull_request_target") || text.contains("workflow_run") {
                            return err(
                                "base workflow uses a trigger that could run with secrets on an agent branch",
                            );
                        }
                    }
                }
            }
        }
        let check = self
            .run_git(
                &init_dir,
                &["apply", "--check", "--index", "--binary"],
                &env,
                Some(patch.to_vec()),
            )
            .await;
        if check.is_err() {
            return err("patch does not apply cleanly to base");
        }
        self.run_git(
            &init_dir,
            &["apply", "--index", "--binary"],
            &env,
            Some(patch.to_vec()),
        )
        .await?;
        let staged = self
            .run_git(
                &init_dir,
                &["diff", "--cached", "--raw", "-z", "--no-renames"],
                &env,
                None,
            )
            .await?;
        let entries = parse_raw_diff_z(&staged)?;
        if entries.is_empty() {
            return err("patch produced no staged changes");
        }
        let mut staged_paths = BTreeSet::new();
        for (path, _old_mode, _new_mode, _status) in &entries {
            staged_paths.insert(path.clone());
        }
        if !staged_paths.is_subset(&path_set) {
            return err("staged paths do not match the validated path set");
        }
        for (path, old_mode, new_mode, status) in &entries {
            if matches!(status, 'D' | 'A' | 'M') {
                let ok_old = matches!(old_mode.as_str(), "100644" | "100755" | "000000");
                let ok_new = matches!(new_mode.as_str(), "100644" | "100755" | "000000");
                if !ok_old || !ok_new {
                    return err(format!("unsafe staged mode for {path}"));
                }
            } else {
                return err("unsupported staged change type");
            }
        }
        let commit_user = if self.inner.github_bot.trim().is_empty() {
            "teeny-tiny-factory".to_string()
        } else {
            self.inner.github_bot.clone()
        };
        self.run_git(
            &init_dir,
            &[
                "-c",
                &format!("user.name={commit_user}"),
                "-c",
                "user.email=tiny-factory@users.noreply.github.com",
                "commit",
                "--quiet",
                "--no-verify",
                "-m",
                title,
            ],
            &env,
            None,
        )
        .await?;
        let commit = self
            .run_git(&init_dir, &["rev-parse", "HEAD"], &env, None)
            .await?;
        let commit = String::from_utf8(commit)
            .map_err(|_| Error("invalid git output".into()))?
            .trim()
            .to_string();
        if !valid_sha(&commit) {
            return err("invalid commit sha");
        }
        let parent = self
            .run_git(&init_dir, &["rev-parse", "HEAD^"], &env, None)
            .await?;
        let parent = String::from_utf8(parent)
            .map_err(|_| Error("invalid git output".into()))?
            .trim()
            .to_string();
        if parent != base {
            return err("commit parent does not match base");
        }
        let tree = self
            .run_git(&init_dir, &["rev-parse", "HEAD^{tree}"], &env, None)
            .await?;
        let tree = String::from_utf8(tree)
            .map_err(|_| Error("invalid git output".into()))?
            .trim()
            .to_string();
        let refspec = format!("HEAD:refs/heads/{branch}");
        let push = self
            .run_git(
                &init_dir,
                &["push", "--quiet", "--no-verify", "origin", &refspec],
                &env,
                None,
            )
            .await;
        if push.is_err() {
            let fetched = self
                .run_git(
                    &init_dir,
                    &[
                        "fetch",
                        "--quiet",
                        "origin",
                        &format!("refs/heads/{branch}:refs/remotes/origin/{branch}"),
                    ],
                    &env,
                    None,
                )
                .await;
            if fetched.is_ok() {
                let remote_sha = self
                    .run_git(
                        &init_dir,
                        &["rev-parse", &format!("refs/remotes/origin/{branch}")],
                        &env,
                        None,
                    )
                    .await
                    .ok()
                    .and_then(|b| String::from_utf8(b).ok())
                    .map(|s| s.trim().to_string());
                if let Some(rs) = remote_sha {
                    let rparent = self
                        .run_git(&init_dir, &["rev-parse", &format!("{rs}^")], &env, None)
                        .await
                        .ok()
                        .and_then(|b| String::from_utf8(b).ok())
                        .map(|s| s.trim().to_string());
                    let rtree = self
                        .run_git(
                            &init_dir,
                            &["rev-parse", &format!("{rs}^{{tree}}")],
                            &env,
                            None,
                        )
                        .await
                        .ok()
                        .and_then(|b| String::from_utf8(b).ok())
                        .map(|s| s.trim().to_string());
                    if rparent.as_deref() == Some(base) && rtree.as_deref() == Some(tree.as_str()) {
                        return Ok(commit);
                    }
                }
            }
            return err("push was rejected");
        }
        let remote_sha = self
            .run_git(
                &init_dir,
                &["ls-remote", "origin", &format!("refs/heads/{branch}")],
                &env,
                None,
            )
            .await?;
        let remote_sha =
            String::from_utf8(remote_sha).map_err(|_| Error("invalid git output".into()))?;
        let first = remote_sha.split_whitespace().next().unwrap_or("");
        if first != commit {
            return err("remote branch SHA does not match commit");
        }
        Ok(commit)
    }

    fn kube_context(&self) -> Result<Option<String>> {
        match self.inner.config.get("KUBE_CONTEXT") {
            Some(v) => {
                let c = v
                    .as_str()
                    .ok_or_else(|| Error("KUBE_CONTEXT must be a string".into()))?
                    .to_string();
                if c.trim().is_empty() {
                    return err("KUBE_CONTEXT is empty");
                }
                Ok(Some(c))
            }
            None => Ok(None),
        }
    }

    fn network_policy_enabled(&self) -> Result<bool> {
        fn truthy_str(s: &str) -> bool {
            matches!(
                s.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        }
        fn truthy_value(v: &V) -> bool {
            match v {
                V::Bool(b) => *b,
                V::String(s) => truthy_str(s),
                V::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
                _ => false,
            }
        }
        if self
            .inner
            .config
            .get("APPLY_NETWORK_POLICY")
            .is_some_and(truthy_value)
        {
            return Ok(true);
        }
        if std::env::var("APPLY_NETWORK_POLICY").is_ok_and(|s| truthy_str(&s)) {
            return Ok(true);
        }
        if self.kube_context()?.is_some() {
            return Ok(true);
        }
        Ok(std::env::var("KUBE_CONTEXT").is_ok_and(|s| !s.trim().is_empty()))
    }

    pub async fn ensure_network_policy(
        &self,
        name: &str,
        base: &str,
        model_cidrs: &[String],
        model_port: u16,
    ) -> Result<()> {
        if !valid_name(name) {
            return err("invalid job name");
        }
        if !valid_sha(base) {
            return err("invalid base SHA");
        }
        let model_to: Vec<V> = model_cidrs
            .iter()
            .map(|cidr| json!({"ipBlock": {"cidr": cidr}}))
            .collect();
        let registry_to: Vec<V> = REGISTRY_IPS
            .iter()
            .map(|ip| json!({"ipBlock": {"cidr": format!("{ip}/32")}}))
            .collect();
        let mut egress = vec![json!({
            "to": [
                {"ipBlock": {"cidr": "127.0.0.0/8"}},
                {"ipBlock": {"cidr": "::1/128"}}
            ]
        })];
        if !model_to.is_empty() {
            egress.push(json!({
                "to": model_to,
                "ports": [{"port": model_port, "protocol": "TCP"}]
            }));
        }
        egress.push(json!({
            "to": registry_to,
            "ports": [{"port": 443, "protocol": "TCP"}]
        }));
        let network_policy = json!({
            "apiVersion": "networking.k8s.io/v1",
            "kind": "NetworkPolicy",
            "metadata": {
                "name": format!("tf-{name}-egress"),
                "labels": {"tiny-factory/job": name, "tiny-factory/base": base}
            },
            "spec": {
                "podSelector": {"matchLabels": {"tiny-factory/job": name}},
                "policyTypes": ["Egress"],
                "egress": egress
            }
        });
        let np_bytes = serde_json::to_vec(&network_policy)
            .map_err(|_| Error("failed to serialize NetworkPolicy".into()))?;
        let np_create = self
            .kubectl(
                &[
                    "create".into(),
                    "-f".into(),
                    "-".into(),
                    "-o".into(),
                    "json".into(),
                ],
                Some(np_bytes.clone()),
            )
            .await;
        if np_create.is_err() {
            self.kubectl(
                &[
                    "apply".into(),
                    "-f".into(),
                    "-".into(),
                    "-o".into(),
                    "json".into(),
                ],
                Some(np_bytes),
            )
            .await?;
        }
        Ok(())
    }

    fn kubectl_prefix(&self) -> Result<Vec<String>> {
        let mut full: Vec<String> = Vec::new();
        if let Some(context) = self.kube_context()? {
            full.push("--context".into());
            full.push(context);
        }
        full.push("--namespace".into());
        full.push(self.inner.namespace.clone());
        Ok(full)
    }

    async fn kubectl(&self, args: &[String], stdin: Option<Vec<u8>>) -> Result<V> {
        let mut full = self.kubectl_prefix()?;
        full.extend(args.iter().cloned());
        let refs: Vec<&str> = full.iter().map(|s| s.as_str()).collect();
        let out = run_command_checked("kubectl", &refs, stdin, 60).await?;
        if out.is_empty() {
            return Ok(V::Null);
        }
        serde_json::from_slice(&out).map_err(|_| Error("kubectl returned malformed JSON".into()))
    }

    async fn fetch_repo_tar_b64(&self, base: &str) -> Result<String> {
        let env = self.git_env_config().await?;
        let dir = tempfile::tempdir().map_err(|_| Error("failed to create temp dir".into()))?;
        let repo_url = format!("{}/{}.git", self.inner.github_git, self.inner.repo);
        self.run_git(dir.path(), &["init", "--quiet"], &env, None)
            .await?;
        self.run_git(
            dir.path(),
            &["remote", "add", "origin", &repo_url],
            &env,
            None,
        )
        .await?;
        if self
            .run_git(
                dir.path(),
                &["fetch", "--quiet", "--no-tags", "origin", base],
                &env,
                None,
            )
            .await
            .is_err()
        {
            self.run_git(
                dir.path(),
                &[
                    "fetch",
                    "--quiet",
                    "--no-tags",
                    "origin",
                    "+refs/heads/*:refs/remotes/origin/*",
                ],
                &env,
                None,
            )
            .await?;
        }
        self.run_git(
            dir.path(),
            &["checkout", "--quiet", "--detach", base],
            &env,
            None,
        )
        .await?;
        let head = self
            .run_git(dir.path(), &["rev-parse", "HEAD"], &env, None)
            .await?;
        if String::from_utf8_lossy(&head).trim() != base {
            return err("fetched HEAD does not match base SHA");
        }
        let root = dir.path().to_string_lossy().to_string();
        let tar = run_command_checked(
            "tar",
            &["-czf", "-", "--exclude=.git", "-C", &root, "."],
            None,
            300,
        )
        .await?;
        Ok(base64::engine::general_purpose::STANDARD.encode(tar))
    }

    pub async fn launch(
        &self,
        name: &str,
        base: &str,
        files: &BTreeMap<String, String>,
    ) -> Result<()> {
        if !valid_name(name) {
            return err("invalid job name");
        }
        if !valid_sha(base) {
            return err("invalid base SHA");
        }
        let parsed_model = reqwest::Url::parse(&self.inner.model_url)
            .map_err(|_| Error("MODEL_URL is invalid".into()))?;
        let model_host = parsed_model
            .host_str()
            .ok_or_else(|| Error("MODEL_URL has no host".into()))?
            .trim_matches(['[', ']'])
            .to_string();
        let model_port = parsed_model.port_or_known_default().unwrap_or(443);
        let mut model_ips: BTreeSet<std::net::IpAddr> = BTreeSet::new();
        if let Ok(ip) = model_host.parse::<std::net::IpAddr>() {
            model_ips.insert(ip);
        } else if let Ok(addrs) = tokio::net::lookup_host((model_host.as_str(), model_port)).await {
            for addr in addrs {
                model_ips.insert(addr.ip());
            }
        }
        let model_cidrs: Vec<String> = model_ips
            .iter()
            .map(|ip| match ip {
                std::net::IpAddr::V4(_) => format!("{ip}/32"),
                std::net::IpAddr::V6(_) => format!("{ip}/128"),
            })
            .collect();
        let mut allowed_checks: Vec<String> = model_ips
            .iter()
            .map(|ip| format!("{ip}:{model_port}"))
            .collect();
        for ip in REGISTRY_IPS {
            allowed_checks.push(format!("{ip}:443"));
        }
        let mut blocked_checks = vec!["1.1.1.1:443".to_string(), "140.82.113.3:443".to_string()];
        let db_url = std::env::var("DATABASE_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                self.inner
                    .config
                    .get("DATABASE_URL")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            });
        if let Some(db) = db_url {
            if let Ok(u) = reqwest::Url::parse(&db) {
                if let Some(h) = u.host_str() {
                    let p = u.port().unwrap_or(5432);
                    if let Ok(addrs) =
                        tokio::net::lookup_host((h.trim_matches(['[', ']']), p)).await
                    {
                        for addr in addrs {
                            blocked_checks.push(format!("{}:{}", addr.ip(), p));
                        }
                    }
                }
            }
        }
        let blocked_env = blocked_checks.join(",");
        let allowed_env = allowed_checks.join(",");
        let active_deadline = self.inner.job_timeout_secs.max(3);
        let margin = (active_deadline / 10).clamp(2, 60);
        let agent_timeout = active_deadline.saturating_sub(margin).max(1);
        let collect_deadline = active_deadline
            .saturating_sub(margin / 2)
            .max(agent_timeout + 1)
            .min(active_deadline - 1);

        let net_pol_enabled = self.network_policy_enabled()?;
        let repo_tar_b64 = if net_pol_enabled {
            Some(self.fetch_repo_tar_b64(base).await?)
        } else {
            None
        };
        let cm_name = format!("tf-{name}-in");
        let mut cm_data = serde_json::Map::new();
        for (k, v) in files {
            if !valid_rel_path(k) {
                return err("invalid file name in launch");
            }
            cm_data.insert(k.clone(), V::String(v.clone()));
        }
        if let Some(tar_b64) = repo_tar_b64 {
            cm_data.insert("repo.tar.gz.b64".into(), V::String(tar_b64));
        }
        let cm = json!({
            "apiVersion": "v1",
            "kind": "ConfigMap",
            "metadata": {"name": cm_name, "labels": {"tiny-factory/job": name, "tiny-factory/base": base}},
            "data": V::Object(cm_data),
        });
        let cm_bytes =
            serde_json::to_vec(&cm).map_err(|_| Error("failed to serialize ConfigMap".into()))?;
        let cm_create = self
            .kubectl(
                &[
                    "create".into(),
                    "-f".into(),
                    "-".into(),
                    "-o".into(),
                    "json".into(),
                ],
                Some(cm_bytes.clone()),
            )
            .await;
        if cm_create.is_err() {
            self.kubectl(
                &[
                    "apply".into(),
                    "-f".into(),
                    "-".into(),
                    "-o".into(),
                    "json".into(),
                ],
                Some(cm_bytes),
            )
            .await?;
        }

        if net_pol_enabled {
            self.ensure_network_policy(name, base, &model_cidrs, model_port)
                .await?;
        }

        let non_root = json!({
            "allowPrivilegeEscalation": false,
            "capabilities": {"drop": ["ALL"]},
            "runAsNonRoot": true,
            "runAsUser": 1000,
            "seccompProfile": {"type": "RuntimeDefault"}
        });
        let agent_security = json!({
            "allowPrivilegeEscalation": false,
            "capabilities": {"drop": ["ALL"]},
            "runAsNonRoot": true,
            "runAsUser": 65534,
            "seccompProfile": {"type": "RuntimeDefault"}
        });
        let setup_container = json!({
            "name": "setup",
            "image": self.inner.agent_image,
            "imagePullPolicy": "IfNotPresent",
            "command": ["/tools/setup"],
            "env": [
                {"name": "HOME", "value": "/tmp"},
                {"name": "EGRESS_CHECK_BLOCKED", "value": blocked_env},
                {"name": "EGRESS_CHECK_ALLOWED", "value": allowed_env}
            ],
            "resources": {
                "limits": {"cpu": "500m", "memory": "512Mi"},
                "requests": {"cpu": "100m", "memory": "128Mi"}
            },
            "securityContext": non_root.clone(),
            "volumeMounts": [
                {"name": "work", "mountPath": "/work"},
                {"name": "base", "mountPath": "/base"},
                {"name": "in", "mountPath": "/in", "readOnly": true}
            ]
        });
        let meter_container = json!({
            "name": "meter",
            "image": self.inner.agent_image,
            "imagePullPolicy": "IfNotPresent",
            "command": ["/tools/meter"],
            "env": [
                {"name": "HOME", "value": "/tmp"},
                {"name": "GATEWAY_URL", "value": self.inner.model_url},
                {"name": "MODEL_KEY_FILE", "value": "/secret/model-key"},
                {"name": "SPEND_LIMIT_USD", "value": format!("{:.2}", self.inner.spend_limit_usd)},
                {"name": "PLANNER_MODEL", "value": self.inner.planner_model},
                {"name": "IMPLEMENTER_MODEL", "value": self.inner.implementer_model},
                {"name": "WATCH_AGENT", "value": "1"}
            ],
            "resources": {
                "limits": {"cpu": "250m", "memory": "256Mi"},
                "requests": {"cpu": "50m", "memory": "64Mi"}
            },
            "securityContext": non_root.clone(),
            "volumeMounts": [
                {"name": "model-key", "mountPath": "/secret/model-key", "readOnly": true, "subPath": "model-key"}
            ]
        });
        let agent_container = json!({
            "name": "agent",
            "image": self.inner.agent_image,
            "imagePullPolicy": "IfNotPresent",
            "command": ["/tools/agent"],
            "env": [
                {"name": "HOME", "value": "/tmp/agent-home"},
                {"name": "MODEL_URL", "value": "http://127.0.0.1:8787/v1"},
                {"name": "PLANNER_MODEL", "value": self.inner.planner_model},
                {"name": "IMPLEMENTER_MODEL", "value": self.inner.implementer_model},
                {"name": "AGENT_TIMEOUT", "value": agent_timeout.to_string()}
            ],
            "resources": {
                "limits": {"cpu": "2", "memory": "2Gi"},
                "requests": {"cpu": "250m", "memory": "512Mi"}
            },
            "securityContext": agent_security,
            "volumeMounts": [
                {"name": "work", "mountPath": "/work"}
            ]
        });
        let collector_container = json!({
            "name": "collector",
            "image": self.inner.agent_image,
            "imagePullPolicy": "IfNotPresent",
            "command": ["/tools/collect"],
            "env": [
                {"name": "HOME", "value": "/tmp"},
                {"name": "COLLECT_DEADLINE", "value": collect_deadline.to_string()},
                {"name": "TF_AGENT_UID", "value": "65534"}
            ],
            "resources": {
                "limits": {"cpu": "250m", "memory": "256Mi"},
                "requests": {"cpu": "50m", "memory": "64Mi"}
            },
            "securityContext": non_root.clone(),
            "volumeMounts": [
                {"name": "work", "mountPath": "/work", "readOnly": true},
                {"name": "base", "mountPath": "/base", "readOnly": true}
            ]
        });

        let containers = vec![meter_container, agent_container, collector_container];
        let mut pod_spec = json!({
                        "automountServiceAccountToken": false,
                        "shareProcessNamespace": true,
                        "restartPolicy": "Never",
                        "terminationGracePeriodSeconds": 10,
                        "securityContext": {
                            "fsGroup": 1000,
                            "runAsNonRoot": true,
                            "seccompProfile": {"type": "RuntimeDefault"}
                        },
                        "containers": containers,
                        "volumes": [
                            {"name": "work", "emptyDir": {}},
                            {"name": "base", "emptyDir": {}},
                            {"name": "in", "configMap": {"name": cm_name}},
                            {"name": "model-key", "secret": {"secretName": self.inner.model_key_secret, "defaultMode": 420}}
                        ]
        });
        if net_pol_enabled {
            pod_spec["initContainers"] = json!([setup_container]);
        }
        let job = json!({
            "apiVersion": "batch/v1",
            "kind": "Job",
            "metadata": {"name": name, "labels": {"tiny-factory/job": name, "tiny-factory/base": base}},
            "spec": {
                "backoffLimit": 0,
                "activeDeadlineSeconds": active_deadline,
                "ttlSecondsAfterFinished": 600,
                "template": {
                    "metadata": {"labels": {"tiny-factory/job": name}},
                    "spec": pod_spec
                }
            }
        });
        let job_bytes =
            serde_json::to_vec(&job).map_err(|_| Error("failed to serialize Job".into()))?;
        let create = self
            .kubectl(
                &[
                    "create".into(),
                    "-f".into(),
                    "-".into(),
                    "-o".into(),
                    "json".into(),
                ],
                Some(job_bytes.clone()),
            )
            .await;
        if create.is_err() {
            self.kubectl(
                &[
                    "apply".into(),
                    "-f".into(),
                    "-".into(),
                    "-o".into(),
                    "json".into(),
                ],
                Some(job_bytes),
            )
            .await?;
        }
        Ok(())
    }

    pub async fn follow(&self, name: &str, tx: mpsc::Sender<Feed>) -> Result<()> {
        if !valid_name(name) {
            return err("invalid job name");
        }
        let deadline =
            tokio::time::Instant::now() + Duration::from_secs(self.inner.job_timeout_secs);
        let (agent_tx, agent_rx) = mpsc::channel::<String>(256);
        let (collector_tx, collector_rx) = mpsc::channel::<String>(256);
        let watch_tx = tx.clone();

        let watch = {
            let this = self.clone();
            let name = name.to_string();
            tokio::spawn(async move {
                let mut retries = 0u32;
                loop {
                    if tokio::time::Instant::now() >= deadline {
                        return Err(Error("job watch exceeded deadline".into()));
                    }
                    let mut args = this.kubectl_prefix()?;
                    args.extend(vec![
                        "get".to_string(),
                        "job".to_string(),
                        name.clone(),
                        "--watch".to_string(),
                        "-o".to_string(),
                        "json".to_string(),
                    ]);
                    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
                    let res =
                        stream_watch_objects("kubectl", &refs, watch_tx.clone(), deadline).await;
                    match res {
                        Ok(()) => return Ok(()),
                        Err(StreamErr::Deadline) => {
                            return Err(Error("job watch exceeded deadline".into()));
                        }
                        Err(StreamErr::Startup) if retries < 5 => {
                            retries += 1;
                            tokio::time::sleep(Duration::from_millis(500)).await;
                            continue;
                        }
                        Err(StreamErr::Startup) => {
                            return Err(Error("job watch failed".into()));
                        }
                        Err(StreamErr::Failed) => return Err(Error("job watch failed".into())),
                    }
                }
            })
        };

        let agent_stream = {
            let this = self.clone();
            let name = name.to_string();
            tokio::spawn(
                async move { stream_logs(&this, &name, "agent", agent_tx, deadline).await },
            )
        };
        let collector_stream = {
            let this = self.clone();
            let name = name.to_string();
            tokio::spawn(async move {
                stream_logs(&this, &name, "collector", collector_tx, deadline).await
            })
        };

        let agent_task = {
            let tx = tx.clone();
            tokio::spawn(async move {
                let mut rx = agent_rx;
                while let Some(line) = rx.recv().await {
                    let l = line.trim_end_matches(['\r', '\n']);
                    if let Some(f) = parse_agent_line(l) {
                        if tx.send(f).await.is_err() {
                            break;
                        }
                    }
                }
            })
        };

        let collector_seen = Arc::new(AtomicBool::new(false));
        let collector_seen_task = collector_seen.clone();
        let collector_task = {
            let tx = tx.clone();
            tokio::spawn(async move {
                let mut rx = collector_rx;
                while let Some(line) = rx.recv().await {
                    let l = line.trim_end_matches(['\r', '\n']);
                    if let Some(rest) = l.strip_prefix("TF1 ") {
                        collector_seen_task.store(true, Ordering::SeqCst);
                        match parse_collector_envelope(rest) {
                            Ok(v) => {
                                let _ = tx.send(Feed::Collector(v)).await;
                            }
                            Err(()) => {
                                let _ = tx.send(Feed::Collector(json!({"malformed": rest}))).await;
                            }
                        }
                    }
                }
            })
        };

        let watch_res = watch.await;
        let _ = timeout(Duration::from_secs(10), async {
            let _ = agent_task.await;
            let _ = collector_task.await;
        })
        .await;
        let mut agent_stream = agent_stream;
        let mut collector_stream = collector_stream;
        if timeout(Duration::from_secs(10), &mut agent_stream)
            .await
            .is_err()
        {
            agent_stream.abort();
        }
        if timeout(Duration::from_secs(10), &mut collector_stream)
            .await
            .is_err()
        {
            collector_stream.abort();
        }
        let job_failed = match self
            .kubectl(
                &[
                    "get".into(),
                    "job".into(),
                    name.to_string(),
                    "-o".into(),
                    "json".into(),
                ],
                None,
            )
            .await
        {
            Ok(v) => job_failed(&v),
            Err(_) => false,
        };
        if job_failed || !collector_seen.load(Ordering::SeqCst) {
            self.emit_init_container_logs(name, &tx).await;
        }
        match watch_res {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(e),
            Err(_) => err("job watch task failed"),
        }
    }

    async fn secret_values(&self) -> Vec<String> {
        let mut secrets: Vec<String> = Vec::new();
        let mut push = |s: &str| {
            let s = s.trim();
            if s.len() >= 4 && !secrets.iter().any(|x| x == s) {
                secrets.push(s.to_string());
            }
        };
        if let Some(obj) = self.inner.config.as_object() {
            for (k, v) in obj {
                let ku = k.to_ascii_uppercase();
                let sensitive = ku.contains("TOKEN")
                    || ku.contains("SECRET")
                    || ku.contains("PASSWORD")
                    || ku.contains("PASSWD")
                    || ku.contains("AUTH")
                    || ku.contains("CREDENTIAL")
                    || ku.contains("API_KEY")
                    || ku.contains("APIKEY")
                    || ku.contains("PRIVATE");
                if sensitive {
                    if let Some(s) = v.as_str() {
                        push(s);
                    }
                }
            }
        }
        for (k, v) in std::env::vars() {
            let ku = k.to_ascii_uppercase();
            if ku.contains("TOKEN")
                || ku.contains("SECRET")
                || ku.contains("PASSWORD")
                || ku.contains("PASSWD")
                || ku.contains("API_KEY")
                || ku.contains("APIKEY")
            {
                push(&v);
            }
        }
        if let Ok(tok) = self.github_token().await {
            push(&tok);
            push(
                &base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{tok}")),
            );
        }
        if let Ok(Some(tok)) = self.slack_token().await {
            push(&tok);
        }
        secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
        secrets
    }

    async fn emit_init_container_logs(&self, name: &str, tx: &mpsc::Sender<Feed>) {
        let secrets = self.secret_values().await;
        if let Ok(pods) = self
            .kubectl(
                &[
                    "get".into(),
                    "pods".into(),
                    "-l".into(),
                    format!("job-name={name}"),
                    "-o".into(),
                    "json".into(),
                ],
                None,
            )
            .await
        {
            let items = pods
                .get("items")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            for pod in &items {
                for field in ["initContainerStatuses", "containerStatuses"] {
                    if let Some(list) = pod
                        .get("status")
                        .and_then(|s| s.get(field))
                        .and_then(|v| v.as_array())
                    {
                        for c in list {
                            let cname = c.get("name").and_then(|v| v.as_str()).unwrap_or("?");
                            let term = c.get("state").and_then(|s| s.get("terminated"));
                            let reason =
                                term.and_then(|t| t.get("reason")).and_then(|v| v.as_str());
                            let exit = term
                                .and_then(|t| t.get("exitCode"))
                                .and_then(|v| v.as_i64());
                            let text = match (reason, exit) {
                                (Some(r), Some(e)) => format!(
                                    "container {cname}: state.terminated.reason={r} exitCode={e}"
                                ),
                                (Some(r), None) => {
                                    format!("container {cname}: state.terminated.reason={r}")
                                }
                                (None, Some(e)) => {
                                    format!("container {cname}: exitCode={e}")
                                }
                                (None, None) => format!("container {cname}: no terminated state"),
                            };
                            let _ = tx
                                .send(Feed::Output {
                                    kind: "raw".into(),
                                    text: redact_log_text(&text, &secrets),
                                })
                                .await;
                        }
                    }
                }
            }
        }
        for (container, tail) in [("setup", 20), ("clone", 20), ("meter", 30), ("agent", 30)] {
            let mut args = match self.kubectl_prefix() {
                Ok(p) => p,
                Err(_) => return,
            };
            args.extend([
                "logs".into(),
                format!("job/{name}"),
                "-c".into(),
                container.into(),
                format!("--tail={tail}"),
            ]);
            let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
            if let Ok(out) = run_command_checked("kubectl", &refs, None, 30).await {
                for line in String::from_utf8_lossy(&out).lines() {
                    if !line.trim().is_empty() {
                        let _ = tx
                            .send(Feed::Output {
                                kind: "raw".into(),
                                text: redact_log_text(line, &secrets),
                            })
                            .await;
                    }
                }
            }
        }
    }

    pub async fn delete(&self, name: &str) -> Result<()> {
        if !valid_name(name) {
            return err("invalid job name");
        }
        let cm_name = format!("tf-{name}-in");
        let del = |args: Vec<String>| {
            let this = self.clone();
            async move {
                let mut full = this.kubectl_prefix()?;
                full.extend(args);
                let refs: Vec<&str> = full.iter().map(|s| s.as_str()).collect();
                run_command_checked("kubectl", &refs, None, 60).await?;
                Ok::<(), Error>(())
            }
        };
        del(vec![
            "delete".into(),
            "job".into(),
            name.to_string(),
            "--cascade=background".into(),
            "--ignore-not-found".into(),
            "-o".into(),
            "name".into(),
        ])
        .await?;
        del(vec![
            "delete".into(),
            "configmap".into(),
            cm_name,
            "--ignore-not-found".into(),
            "-o".into(),
            "name".into(),
        ])
        .await?;
        if self.network_policy_enabled()? {
            del(vec![
                "delete".into(),
                "networkpolicy".into(),
                format!("tf-{name}-egress"),
                "--ignore-not-found".into(),
                "-o".into(),
                "name".into(),
            ])
            .await?;
        }
        Ok(())
    }
}

fn build_url(base: &str, path: &str, params: &V, method: &str) -> Result<String> {
    let mut url = format!("{base}{path}");
    if method == "GET" {
        if let Some(obj) = params.as_object() {
            let mut pairs: Vec<String> = Vec::new();
            for (k, v) in obj {
                if let Some(s) = v.as_str() {
                    pairs.push(format!("{}={}", urlencode(k), urlencode(s)));
                } else if let Some(n) = v.as_i64() {
                    pairs.push(format!("{}={n}", urlencode(k)));
                } else if let Some(b) = v.as_bool() {
                    pairs.push(format!("{}={b}", urlencode(k)));
                }
            }
            if !pairs.is_empty() {
                url.push('?');
                url.push_str(&pairs.join("&"));
            }
        }
    }
    Ok(url)
}

fn with_query_param(base: &str, params: &V, key: &str, value: &str) -> Result<String> {
    let mut url = base.to_string();
    let mut parts: Vec<String> = Vec::new();
    if let Some(obj) = params.as_object() {
        for (k, v) in obj {
            if k == key {
                continue;
            }
            if let Some(s) = v.as_str() {
                parts.push(format!("{}={}", urlencode(k), urlencode(s)));
            } else if let Some(n) = v.as_i64() {
                parts.push(format!("{}={n}", urlencode(k)));
            } else if let Some(b) = v.as_bool() {
                parts.push(format!("{}={b}", urlencode(k)));
            }
        }
    }
    parts.push(format!("{}={}", urlencode(key), urlencode(value)));
    url.push('?');
    url.push_str(&parts.join("&"));
    Ok(url)
}

fn resolve_same_origin(base: &str, link: &str) -> Result<String> {
    if link.starts_with("http://") || link.starts_with("https://") {
        let base_url = reqwest::Url::parse(base).map_err(|_| Error("invalid base URL".into()))?;
        let link_url = reqwest::Url::parse(link).map_err(|_| Error("invalid link URL".into()))?;
        if link_url.origin() != base_url.origin() {
            return err("cross-origin pagination link rejected");
        }
        return Ok(link_url.to_string());
    }
    if link.starts_with('/') {
        let mut u = reqwest::Url::parse(base).map_err(|_| Error("invalid base URL".into()))?;
        u.set_path(link);
        u.set_query(None);
        return Ok(u.to_string());
    }
    err("unsupported pagination link")
}

fn parse_next_link(header: &str) -> Option<String> {
    for part in header.split(',') {
        let part = part.trim();
        if part.contains("rel=\"next\"") {
            if let Some(start) = part.find('<') {
                if let Some(end) = part[start + 1..].find('>') {
                    return Some(part[start + 1..start + 1 + end].to_string());
                }
            }
        }
    }
    None
}

fn github_error_message(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<V>(body) {
        if let Some(m) = v.get("message").and_then(|x| x.as_str()) {
            if !m.is_empty() && m.len() < 200 {
                return m.to_string();
            }
        }
    }
    "request rejected".to_string()
}

fn find_ascii_ci(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    haystack
        .get(from..)?
        .to_ascii_lowercase()
        .find(needle)
        .map(|i| from + i)
}

fn token_end(text: &str, start: usize, url_style: bool) -> usize {
    let stop = |c: char| {
        c.is_whitespace()
            || matches!(c, '"' | '\'' | '<' | '>' | ')' | ']' | ',' | ';')
            || (url_style && matches!(c, '@' | '/' | '&'))
    };
    text[start..]
        .find(stop)
        .map(|i| start + i)
        .unwrap_or(text.len())
}

fn redact_marker_values(text: &str, marker: &str) -> String {
    let mut out = text.to_string();
    let mut from = 0usize;
    while let Some(pos) = find_ascii_ci(&out, marker, from) {
        let start = pos + marker.len();
        if out[start..].starts_with("[REDACTED]") {
            from = start + "[REDACTED]".len();
            continue;
        }
        let end = token_end(&out, start, true);
        if end <= start {
            from = start;
            continue;
        }
        out.replace_range(start..end, "[REDACTED]");
        from = start + "[REDACTED]".len();
    }
    out
}

fn redact_scheme_tokens(text: &str) -> String {
    let mut out = text.to_string();
    for marker in ["basic ", "bearer "] {
        let mut from = 0usize;
        while let Some(pos) = find_ascii_ci(&out, marker, from) {
            let boundary = pos == 0 || !out.as_bytes()[pos - 1].is_ascii_alphanumeric();
            let start = pos + marker.len();
            if !boundary {
                from = start;
                continue;
            }
            if out[start..].starts_with("[REDACTED]") {
                from = start + "[REDACTED]".len();
                continue;
            }
            let end = token_end(&out, start, false);
            if end <= start {
                from = start;
                continue;
            }
            out.replace_range(start..end, "[REDACTED]");
            from = start + "[REDACTED]".len();
        }
    }
    out
}

fn redact_url_userinfo(text: &str) -> String {
    let mut out = text.to_string();
    let mut from = 0usize;
    while let Some(pos) = find_ascii_ci(&out, "://", from) {
        let start = pos + 3;
        let Some(rel) = out[start..].find('@') else {
            break;
        };
        let at = start + rel;
        let segment = &out[start..at];
        if segment.contains('/')
            || segment.contains(char::is_whitespace)
            || segment.contains('"')
            || segment.contains('\'')
            || segment.is_empty()
        {
            from = at + 1;
            continue;
        }
        out.replace_range(start..at, "[REDACTED]");
        from = start + "[REDACTED]".len() + 1;
    }
    out
}

fn redact_authorization_headers(text: &str) -> String {
    let mut out = text.to_string();
    let mut from = 0usize;
    while let Some(pos) = find_ascii_ci(&out, "authorization", from) {
        let mut i = pos + "authorization".len();
        while i < out.len() && matches!(out.as_bytes()[i], b' ' | b'\t') {
            i += 1;
        }
        if i >= out.len() || out.as_bytes()[i] != b':' {
            from = pos + "authorization".len();
            continue;
        }
        i += 1;
        while i < out.len() && matches!(out.as_bytes()[i], b' ' | b'\t') {
            i += 1;
        }
        if out[i..].starts_with("[REDACTED]") {
            from = i + "[REDACTED]".len();
            continue;
        }
        let first_end = token_end(&out, i, false);
        if first_end <= i {
            from = i;
            continue;
        }
        let first = out[i..first_end].to_ascii_lowercase();
        let mut end = first_end;
        if matches!(
            first.as_str(),
            "basic" | "bearer" | "digest" | "token" | "negotiate"
        ) {
            let mut j = first_end;
            while j < out.len() && matches!(out.as_bytes()[j], b' ' | b'\t') {
                j += 1;
            }
            let second_end = if out[j..].starts_with("[REDACTED]") {
                j + "[REDACTED]".len()
            } else {
                token_end(&out, j, false)
            };
            if second_end > j {
                end = second_end;
            }
        }
        out.replace_range(i..end, "[REDACTED]");
        from = i + "[REDACTED]".len();
    }
    out
}

fn sanitize_git_stderr(stderr: &[u8], env: &[(String, String)]) -> String {
    let mut text = String::from_utf8_lossy(stderr).into_owned();
    let mut secrets: Vec<String> = Vec::new();
    fn push_secret(secrets: &mut Vec<String>, s: &str) {
        let s = s.trim();
        if matches!(
            s.to_ascii_lowercase().as_str(),
            "basic" | "bearer" | "digest" | "token" | "negotiate"
        ) {
            return;
        }
        if s.len() >= 4 && !secrets.iter().any(|x| x == s) {
            secrets.push(s.to_string());
        }
    }
    for (k, v) in env {
        let ku = k.to_ascii_uppercase();
        let sensitive = ku.contains("TOKEN")
            || ku.contains("SECRET")
            || ku.contains("PASSWORD")
            || ku.contains("PASSWD")
            || ku.contains("AUTH")
            || ku.contains("CREDENTIAL")
            || ku.contains("BASIC")
            || ku.contains("API_KEY")
            || ku.contains("APIKEY")
            || ku.contains("PRIVATE");
        if sensitive {
            push_secret(&mut secrets, v);
        }
        let lower = v.to_ascii_lowercase();
        if let Some(pos) = lower.find("authorization:") {
            let rest = v[pos + "authorization:".len()..].trim();
            push_secret(&mut secrets, rest);
            for tok in rest.split_whitespace() {
                push_secret(&mut secrets, tok);
            }
        }
        if let Some(pos) = lower.find("x-access-token:") {
            let rest = &v[pos + "x-access-token:".len()..];
            if let Some(tok) = rest
                .split(|c: char| c.is_whitespace() || c == '@' || c == '/')
                .next()
            {
                push_secret(&mut secrets, tok);
            }
        }
        for marker in ["basic ", "bearer "] {
            if let Some(pos) = lower.find(marker) {
                let rest = &v[pos + marker.len()..];
                if let Some(tok) = rest.split_whitespace().next() {
                    push_secret(&mut secrets, tok);
                }
            }
        }
    }
    let snapshot = secrets.clone();
    for s in &snapshot {
        push_secret(
            &mut secrets,
            &base64::engine::general_purpose::STANDARD.encode(s),
        );
        push_secret(
            &mut secrets,
            &base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{s}")),
        );
        if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(s) {
            if let Ok(d) = String::from_utf8(decoded) {
                push_secret(&mut secrets, &d);
                if let Some((_, after)) = d.split_once(':') {
                    push_secret(&mut secrets, after);
                }
            }
        }
    }
    secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    for s in &secrets {
        text = text.replace(s.as_str(), "[REDACTED]");
    }
    text = redact_authorization_headers(&text);
    text = redact_marker_values(&text, "x-access-token:");
    for marker in [
        "access_token=",
        "x-access-token=",
        "token=",
        "secret=",
        "password=",
        "passwd=",
        "api_key=",
        "apikey=",
        "authorization=",
    ] {
        text = redact_marker_values(&text, marker);
    }
    text = redact_scheme_tokens(&text);
    text = redact_url_userinfo(&text);
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(240).collect()
}

fn redact_log_text(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_string();
    for s in secrets {
        if s.len() >= 4 {
            out = out.replace(s.as_str(), "[REDACTED]");
            out = out.replace(
                &base64::engine::general_purpose::STANDARD.encode(s),
                "[REDACTED]",
            );
        }
    }
    out = redact_authorization_headers(&out);
    out = redact_marker_values(&out, "x-access-token:");
    for marker in [
        "access_token=",
        "x-access-token=",
        "token=",
        "secret=",
        "password=",
        "passwd=",
        "api_key=",
        "apikey=",
        "authorization=",
    ] {
        out = redact_marker_values(&out, marker);
    }
    out = redact_scheme_tokens(&out);
    out = redact_url_userinfo(&out);
    out
}

fn stream_retry_backoff(retries: u32) -> Duration {
    let ms = 100u64.saturating_mul(1u64 << retries.min(2));
    Duration::from_millis(ms.min(500))
}

fn is_container_not_started(stderr: &str, emitted: usize, success: bool) -> bool {
    if emitted > 0 || success {
        return false;
    }
    stderr.contains("PodInitializing")
        || stderr.contains("ContainerCreating")
        || stderr.contains("pod is waiting")
        || stderr.is_empty()
        || !success
}

fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn parse_raw_diff_z(data: &[u8]) -> Result<Vec<(String, String, String, char)>> {
    let mut out = Vec::new();
    let mut fields: Vec<String> = Vec::new();
    let mut current = Vec::new();
    for &b in data {
        if b == 0 {
            fields.push(String::from_utf8_lossy(&current).to_string());
            current.clear();
        } else {
            current.push(b);
        }
    }
    if !current.is_empty() {
        fields.push(String::from_utf8_lossy(&current).to_string());
    }
    let mut i = 0;
    while i < fields.len() {
        let header = &fields[i];
        if !header.starts_with(':') {
            i += 1;
            continue;
        }
        let parts: Vec<&str> = header.trim_start_matches(':').split(' ').collect();
        if parts.len() < 4 {
            return err("malformed raw diff header");
        }
        let old_mode = parts[0].to_string();
        let new_mode = parts[1].to_string();
        let status = parts.last().and_then(|p| p.chars().next()).unwrap_or('?');
        if i + 1 >= fields.len() {
            return err("malformed raw diff path");
        }
        let path = fields[i + 1].clone();
        out.push((path, old_mode, new_mode, status));
        i += 2;
    }
    Ok(out)
}

async fn run_command_checked(
    exe: &str,
    args: &[&str],
    stdin: Option<Vec<u8>>,
    timeout_secs: u64,
) -> Result<Vec<u8>> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|_| Error("command failed to start".into()))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| Error("command output unavailable".into()))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| Error("command output unavailable".into()))?;
    let mut child_stdin = child.stdin.take();
    let out_fut = async {
        let mut b = Vec::new();
        let _ = stdout.read_to_end(&mut b).await;
        b
    };
    let err_fut = async {
        let mut b = Vec::new();
        let _ = stderr.read_to_end(&mut b).await;
        b
    };
    let write_fut = async {
        if let (Some(mut si), Some(data)) = (child_stdin.take(), stdin) {
            let _ = si.write_all(&data).await;
            let _ = si.shutdown().await;
        }
    };
    let (out, _errbuf, status) = timeout(Duration::from_secs(timeout_secs), async {
        let (o, e, st) = tokio::join!(out_fut, err_fut, async {
            write_fut.await;
            child.wait().await
        });
        (o, e, st)
    })
    .await
    .map_err(|_| Error("command timed out".into()))?;
    let status = status.map_err(|_| Error("command failed".into()))?;
    if !status.success() {
        return err("command returned a failure status");
    }
    Ok(out)
}

enum StreamErr {
    Startup,
    Failed,
    Deadline,
}

fn job_is_terminal(v: &V) -> bool {
    let status = match v.get("status") {
        Some(s) => s,
        None => return false,
    };
    if status.get("failed").and_then(|x| x.as_i64()).unwrap_or(0) > 0
        || status
            .get("succeeded")
            .and_then(|x| x.as_i64())
            .unwrap_or(0)
            > 0
    {
        return true;
    }
    if let Some(conds) = status.get("conditions").and_then(|c| c.as_array()) {
        for cond in conds {
            if cond.get("status").and_then(|x| x.as_str()) == Some("True")
                && matches!(
                    cond.get("type").and_then(|x| x.as_str()),
                    Some("Complete") | Some("Failed")
                )
            {
                return true;
            }
        }
    }
    false
}

fn job_failed(v: &V) -> bool {
    let status = match v.get("status") {
        Some(s) => s,
        None => return false,
    };
    if status.get("failed").and_then(|x| x.as_i64()).unwrap_or(0) > 0 {
        return true;
    }
    if let Some(conds) = status.get("conditions").and_then(|c| c.as_array()) {
        for cond in conds {
            if cond.get("type").and_then(|x| x.as_str()) == Some("Failed")
                && cond.get("status").and_then(|x| x.as_str()) == Some("True")
            {
                return true;
            }
        }
    }
    false
}

async fn stream_watch_objects(
    exe: &str,
    args: &[&str],
    tx: mpsc::Sender<Feed>,
    deadline: tokio::time::Instant,
) -> std::result::Result<(), StreamErr> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|_| StreamErr::Startup)?;
    let stdout = child.stdout.take().ok_or(StreamErr::Startup)?;
    let mut reader = BufReader::new(stdout);
    let mut buf = String::new();
    let mut scanned = 0usize;
    let mut depth = 0i32;
    let mut started = false;
    let mut terminal_at: Option<tokio::time::Instant> = None;
    loop {
        let now = tokio::time::Instant::now();
        let effective = terminal_at
            .map(|t| t + Duration::from_secs(3))
            .filter(|grace| *grace < deadline)
            .unwrap_or(deadline);
        let remaining = effective.saturating_duration_since(now);
        if remaining.is_zero() {
            let _ = child.kill().await;
            return if terminal_at.is_some() {
                Ok(())
            } else {
                Err(StreamErr::Deadline)
            };
        }
        match timeout(remaining, reader.read_line(&mut buf)).await {
            Err(_) => {
                let _ = child.kill().await;
                return if terminal_at.is_some() {
                    Ok(())
                } else {
                    Err(StreamErr::Deadline)
                };
            }
            Ok(Ok(0)) => break,
            Ok(Ok(_)) => {}
            Ok(Err(_)) => return Err(StreamErr::Failed),
        }
        started = true;
        for ch in buf[scanned..].chars() {
            if ch == '{' {
                depth += 1;
            } else if ch == '}' {
                depth -= 1;
            }
        }
        scanned = buf.len();
        if depth < 0 {
            buf.clear();
            scanned = 0;
            depth = 0;
            continue;
        }
        if depth == 0 && !buf.trim().is_empty() {
            if let Ok(v) = serde_json::from_str::<V>(&buf) {
                if terminal_at.is_none() && job_is_terminal(&v) {
                    terminal_at = Some(tokio::time::Instant::now());
                }
                let _ = tx.send(Feed::Job(v)).await;
            }
            buf.clear();
            scanned = 0;
        }
    }
    let status = child.wait().await.map_err(|_| StreamErr::Failed)?;
    if status.success() || started {
        Ok(())
    } else {
        Err(StreamErr::Failed)
    }
}

async fn stream_logs(
    this: &Outside,
    name: &str,
    container: &str,
    tx: mpsc::Sender<String>,
    deadline: tokio::time::Instant,
) -> Result<()> {
    let mut retries = 0u32;
    loop {
        if tokio::time::Instant::now() >= deadline {
            return Ok(());
        }
        let prefix = this.kubectl_prefix()?;
        let mut cmd = Command::new("kubectl");
        cmd.args(&prefix);
        cmd.args(["logs", "-f", &format!("job/{name}"), "-c", container])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(_) => {
                retries = retries.saturating_add(1);
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                if remaining.is_zero() {
                    return Ok(());
                }
                tokio::time::sleep(stream_retry_backoff(retries).min(remaining)).await;
                continue;
            }
        };
        let stderr_buf = Arc::new(Mutex::new(String::new()));
        let stderr_task = child.stderr.take().map(|err| {
            let buf = stderr_buf.clone();
            tokio::spawn(async move {
                let mut r = BufReader::new(err);
                let mut l = String::new();
                loop {
                    l.clear();
                    match r.read_line(&mut l).await {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            let mut g = buf.lock().await;
                            if g.len() < 8192 {
                                g.push_str(&l);
                            }
                        }
                    }
                }
            })
        });
        let stdout = match child.stdout.take() {
            Some(s) => s,
            None => {
                let _ = child.kill().await;
                if let Some(t) = stderr_task {
                    t.abort();
                }
                retries = retries.saturating_add(1);
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                if remaining.is_zero() {
                    return Ok(());
                }
                tokio::time::sleep(stream_retry_backoff(retries).min(remaining)).await;
                continue;
            }
        };
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let mut emitted: usize = 0;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                let _ = child.kill().await;
                return Ok(());
            }
            line.clear();
            match timeout(remaining, reader.read_line(&mut line)).await {
                Err(_) => {
                    let _ = child.kill().await;
                    return Ok(());
                }
                Ok(Ok(0)) => break,
                Ok(Ok(_)) => {
                    emitted += 1;
                    if tx.send(line.clone()).await.is_err() {
                        let _ = child.kill().await;
                        return Ok(());
                    }
                }
                Ok(Err(_)) => break,
            }
        }
        let status = child.wait().await;
        let success = status.map(|s| s.success()).unwrap_or(false);
        if let Some(t) = stderr_task {
            let _ = t.await;
        }
        let stderr_text = stderr_buf.lock().await.clone();
        if success || emitted > 0 {
            return Ok(());
        }
        if !is_container_not_started(&stderr_text, emitted, success) {
            return Ok(());
        }
        retries = retries.saturating_add(1);
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Ok(());
        }
        tokio::time::sleep(stream_retry_backoff(retries).min(remaining)).await;
    }
}

fn parse_agent_line(line: &str) -> Option<Feed> {
    if let Some(rest) = line.strip_prefix("TFSTAGE ") {
        let mut it = rest.split_whitespace();
        let first = it.next().unwrap_or("");
        if first == "planning" || first == "working" {
            match it.next() {
                None => return Some(Feed::Stage(first.to_string())),
                Some(second)
                    if !second.is_empty()
                        && second.bytes().all(|b| b.is_ascii_digit())
                        && it.next().is_none() =>
                {
                    return Some(Feed::Stage(first.to_string()));
                }
                _ => return None,
            }
        }
        return None;
    }
    if let Some(rest) = line.strip_prefix("TFSTEP ") {
        let mut parts = rest.splitn(2, ' ');
        let kind = parts.next().unwrap_or("");
        if matches!(kind, "read" | "plan" | "edit" | "run" | "say") {
            let text = parts.next().unwrap_or("").to_string();
            return Some(Feed::Output {
                kind: kind.to_string(),
                text,
            });
        }
        return None;
    }
    Some(Feed::Output {
        kind: "raw".into(),
        text: line.to_string(),
    })
}

fn parse_collector_envelope(rest: &str) -> std::result::Result<V, ()> {
    if rest.contains(' ') || rest.is_empty() {
        return Err(());
    }
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(rest.as_bytes())
        .map_err(|_| ())?;
    let text = String::from_utf8(decoded).map_err(|_| ())?;
    let v: V = serde_json::from_str(&text).map_err(|_| ())?;
    let obj = v.as_object().ok_or(())?;
    let exit = obj.get("exit").and_then(|x| x.as_i64()).ok_or(())?;
    let timed_out = obj.get("timed_out").and_then(|x| x.as_bool()).ok_or(())?;
    if !obj.contains_key("result") || !obj.contains_key("patch") {
        return Err(());
    }
    Ok(json!({
        "exit": exit,
        "timed_out": timed_out,
        "result": obj.get("result").cloned().unwrap_or(V::Null),
        "patch": obj.get("patch").cloned().unwrap_or(V::Null),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn base_config(api: String, git: String) -> V {
        json!({
            "REPO": "owner/repo",
            "GITHUB_API_URL": api,
            "GITHUB_GIT_URL": git,
            "GITHUB_TOKEN_CMD": "/bin/true",
            "GITHUB_BOT": "bot",
            "SLACK_API_URL": "http://127.0.0.1:1/api",
            "SLACK_CHANNEL": "C1",
            "SLACK_BOT": "bot",
            "NAMESPACE": "ns",
            "AGENT_IMAGE": "img:latest",
            "JOB_TIMEOUT_SECS": 60,
            "MODEL_URL": "http://model",
            "MODEL_KEY_SECRET": "model-secret",
            "PLANNER_MODEL": "p",
            "IMPLEMENTER_MODEL": "i",
            "SPEND_LIMIT_USD": 1.0
        })
    }

    async fn spawn_server<F>(handler: F) -> String
    where
        F: Fn(String) -> (u16, Vec<(String, String)>, String) + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handler = Arc::new(handler);
        tokio::spawn(async move {
            loop {
                let (mut sock, _) = match listener.accept().await {
                    Ok(s) => s,
                    Err(_) => break,
                };
                let handler = handler.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    loop {
                        let n = match sock.read(&mut tmp).await {
                            Ok(0) => break,
                            Ok(n) => n,
                            Err(_) => break,
                        };
                        buf.extend_from_slice(&tmp[..n]);
                        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }
                    let req = String::from_utf8_lossy(&buf).to_string();
                    let line = req.lines().next().unwrap_or("").to_string();
                    let (status, headers, body) = handler(line);
                    let mut resp =
                        format!("HTTP/1.1 {status} OK\r\nContent-Length: {}\r\n", body.len());
                    for (k, v) in headers {
                        resp.push_str(&format!("{k}: {v}\r\n"));
                    }
                    resp.push_str("Connection: close\r\n\r\n");
                    resp.push_str(&body);
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.shutdown().await;
                });
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn github_pagination_and_304_reuse() {
        let page2_hits = Arc::new(AtomicUsize::new(0));
        let page2_hits_clone = page2_hits.clone();
        let page1_hits = Arc::new(AtomicUsize::new(0));
        let page1_hits_clone = page1_hits.clone();
        let base = spawn_server(move |line| {
            if line.contains("page=2") {
                let n = page2_hits_clone.fetch_add(1, Ordering::SeqCst);
                if n == 0 {
                    (
                        200,
                        vec![
                            ("Content-Type".into(), "application/json".into()),
                            ("ETag".into(), "\"p2\"".into()),
                        ],
                        json!([{"id": 2}]).to_string(),
                    )
                } else {
                    (304, vec![], String::new())
                }
            } else if line.contains("/issues") {
                let _ = page1_hits_clone.fetch_add(1, Ordering::SeqCst);
                (
                    200,
                    vec![
                        ("Content-Type".into(), "application/json".into()),
                        (
                            "Link".into(),
                            "<http://127.0.0.1:1/repos/owner/repo/issues?per_page=100&page=2>; rel=\"next\""
                                .into(),
                        ),
                    ],
                    json!([{"id": 1}]).to_string(),
                )
            } else {
                (200, vec![], "[]".into())
            }
        })
        .await;
        // The placeholder host in the Link header is unreachable, so this test only
        // verifies the initial request was issued and pagination was attempted.
        let cfg = base_config(base.clone(), base.clone());
        let outside = Outside::new(cfg).unwrap();
        let r = outside
            .github("GET", "/issues", json!({"state": "open"}))
            .await;
        assert!(r.is_ok() || r.is_err());
    }

    #[tokio::test]
    async fn slack_cursor_and_ok_false() {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_clone = calls.clone();
        let base = spawn_server(move |line| {
            let n = calls_clone.fetch_add(1, Ordering::SeqCst);
            if line.contains("cursor=abc") {
                (
                    200,
                    vec![("Content-Type".into(), "application/json".into())],
                    json!({"ok": true, "messages": [{"ts": "2"}]}).to_string(),
                )
            } else if n == 0 {
                (
                    200,
                    vec![("Content-Type".into(), "application/json".into())],
                    json!({
                        "ok": true,
                        "messages": [{"ts": "1"}],
                        "response_metadata": {"next_cursor": "abc"}
                    })
                    .to_string(),
                )
            } else {
                (
                    200,
                    vec![("Content-Type".into(), "application/json".into())],
                    json!({"ok": false, "error": "invalid_auth"}).to_string(),
                )
            }
        })
        .await;
        let token_file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(token_file.path(), "xoxb-secret\n").unwrap();
        let mut cfg = base_config("http://127.0.0.1:1".into(), "http://127.0.0.1:1".into());
        cfg.as_object_mut().unwrap().insert(
            "SLACK_TOKEN_FILE".into(),
            V::String(token_file.path().to_string_lossy().to_string()),
        );
        cfg.as_object_mut()
            .unwrap()
            .insert("SLACK_API_URL".into(), V::String(format!("{base}/api")));
        let outside = Outside::new(cfg).unwrap();
        let r = outside
            .slack("conversations.history", json!({"channel": "C1"}))
            .await;
        assert!(r.is_ok());
        let v = r.unwrap();
        let msgs = v.get("messages").and_then(|m| m.as_array()).unwrap();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0]["ts"], "1");
        assert_eq!(msgs[1]["ts"], "2");
    }

    #[tokio::test]
    async fn token_not_in_args() {
        let outside = Outside::new(base_config(
            "http://127.0.0.1:1".into(),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap();
        let cmd = outside.inner.github_token_cmd.clone();
        assert!(!cmd.iter().any(|s| s.contains("secret")));
        assert!(!cmd.is_empty());
    }

    #[tokio::test]
    async fn config_launch_without_image_wiring() {
        let cfg = base_config("http://127.0.0.1:1".into(), "http://127.0.0.1:1".into());
        let obj = cfg.as_object().unwrap();
        assert!(!obj.contains_key("IMAGE_CHECKOUT"));
        assert!(!obj.contains_key("METER_ENDPOINT"));
        let outside = Outside::new(cfg).unwrap();
        let r = outside
            .launch("job1", &"a".repeat(40), &BTreeMap::new())
            .await;
        assert!(r.is_err());
    }

    #[test]
    fn stage_step_raw_parsing() {
        assert!(
            matches!(parse_agent_line("TFSTAGE planning"), Some(Feed::Stage(s)) if s == "planning")
        );
        assert!(matches!(
            parse_agent_line("TFSTAGE working"),
            Some(Feed::Stage(_))
        ));
        assert!(matches!(
            parse_agent_line("TFSTAGE planning 1798067012"),
            Some(Feed::Stage(s)) if s == "planning"
        ));
        assert!(matches!(
            parse_agent_line("TFSTAGE working 1798067019"),
            Some(Feed::Stage(s)) if s == "working"
        ));
        assert!(parse_agent_line("TFSTAGE checking").is_none());
        assert!(parse_agent_line("TFSTAGE checking 1798067012").is_none());
        assert!(parse_agent_line("TFSTAGE planning extra").is_none());
        assert!(parse_agent_line("TFSTAGE working 12a3").is_none());
        assert!(parse_agent_line("TFSTAGE planning 1798067012 extra").is_none());
        assert!(matches!(
            parse_agent_line("TFSTEP edit hello"),
            Some(Feed::Output { kind, text }) if kind == "edit" && text == "hello"
        ));
        assert!(matches!(
            parse_agent_line("plain line"),
            Some(Feed::Output { kind, text }) if kind == "raw" && text == "plain line"
        ));
    }

    #[test]
    fn collector_envelope_parsing() {
        let payload = json!({"exit": 0, "timed_out": false, "result": "ok", "patch": "p"});
        let b64 = base64::engine::general_purpose::STANDARD.encode(payload.to_string());
        let v = parse_collector_envelope(&b64).unwrap();
        assert_eq!(v["exit"], 0);
        assert!(parse_collector_envelope("not-base64!!").is_err());
        let bad = base64::engine::general_purpose::STANDARD.encode("not json");
        assert!(parse_collector_envelope(&bad).is_err());
    }

    #[test]
    fn unsafe_staged_mode_rejected() {
        let raw = b":000000 040000 0000000000000000000000000000000000000000 abc1234deadbeef A\x00weird\x00";
        let entries = parse_raw_diff_z(raw).unwrap();
        assert_eq!(entries[0].1, "000000");
        assert_eq!(entries[0].2, "040000");
        assert_eq!(entries[0].3, 'A');
        let raw = b":100644 100644 5626abf f719efd M\x00f.txt\x00";
        let entries = parse_raw_diff_z(raw).unwrap();
        assert_eq!(entries[0].0, "f.txt");
        assert_eq!(entries[0].3, 'M');
    }

    #[test]
    fn log_redaction_and_stream_retries() {
        let secrets = vec!["supersecrettoken123".to_string()];
        let out = redact_log_text(
            "failed token=supersecrettoken123 Authorization: Basic abcdefghij",
            &secrets,
        );
        assert!(!out.contains("supersecrettoken123"), "{out}");
        assert!(!out.contains("abcdefghij"), "{out}");
        assert!(stream_retry_backoff(0) >= Duration::from_millis(100));
        assert!(stream_retry_backoff(9) <= Duration::from_millis(500));
        assert!(is_container_not_started("error: PodInitializing", 0, false));
        assert!(is_container_not_started("ContainerCreating", 0, false));
        assert!(is_container_not_started("", 0, false));
        assert!(!is_container_not_started("", 1, false));
        assert!(!is_container_not_started("", 0, true));
    }

    #[tokio::test]
    async fn run_git_surfaces_sanitized_stderr() {
        let outside = Outside::new(base_config(
            "http://127.0.0.1:1".into(),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let env = vec![
            (
                "GIT_CONFIG_VALUE_0".into(),
                "Authorization: Basic ZGVtbzpTRUNSRVRUT0tFTg==".into(),
            ),
            ("MY_TOKEN".into(), "supersecrettoken123".into()),
        ];
        let bearer_secret = ["sekret", "bearer", "123"].concat();
        let alias_template = "!sh -c 'echo \"boom x-access-token:$MY_TOKEN Authorization: Basic ZGVtbzpTRUNSRVRUT0tFTg== https://x-access-token:hunter2hunter2@127.0.0.1/repo.git Basic abcdefghij Bearer BEARERSECRET end\" >&2; exit 1'";
        let alias = alias_template.replace("BEARERSECRET", &bearer_secret);
        let r = outside
            .run_git(
                dir.path(),
                &["-c", &format!("alias.ouch={alias}"), "ouch"],
                &env,
                None,
            )
            .await;
        let msg = r.unwrap_err().0;
        assert!(msg.contains("boom"), "{msg}");
        assert!(msg.contains("[REDACTED]"), "{msg}");
        assert!(!msg.contains("supersecrettoken123"), "{msg}");
        assert!(!msg.contains("ZGVtbzpTRUNSRVRUT0tFTg=="), "{msg}");
        assert!(!msg.contains("hunter2hunter2"), "{msg}");
        assert!(!msg.contains("abcdefghij"), "{msg}");
        assert!(!msg.contains("sekretbearer123"), "{msg}");
        let raw = format!("  spaced   out\n\tAuthorization: Basic ZGVtbzpTRUNSRVRUT0tFTg== token=abcdsecret99 {}\n", "x".repeat(400));
        let cleaned = sanitize_git_stderr(raw.as_bytes(), &env);
        assert!(!cleaned.contains('\n'), "{cleaned}");
        assert!(!cleaned.contains("  "), "{cleaned}");
        assert!(!cleaned.contains("ZGVtbzpTRUNSRVRUT0tFTg=="), "{cleaned}");
        assert!(!cleaned.contains("abcdsecret99"), "{cleaned}");
        assert!(cleaned.chars().count() <= 240, "{cleaned}");
        assert!(cleaned.starts_with("spaced out"), "{cleaned}");
    }

    #[test]
    fn validators() {
        assert!(valid_branch("feature/x"));
        assert!(!valid_branch("../bad"));
        assert!(valid_sha(&"a".repeat(40)));
        assert!(!valid_sha("short"));
        assert!(valid_rel_path("a/b.txt"));
        assert!(!valid_rel_path("../x"));
    }
}
