use base64::Engine as _;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex as StdMutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::process::Command;
use tokio::sync::Mutex;

const MAX_FILE_SIZE: u64 = 8 * 1024 * 1024;
const GIT_TIMEOUT: u64 = 120;
const API_TIMEOUT: u64 = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Http(String),
    Api { status: u16, message: String },
    RateLimit { wait: Duration },
    Git(String),
    Refused(String),
    Invalid(String),
}

impl Error {
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Error::RateLimit { wait } => Some(*wait),
            _ => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Http(m) => write!(f, "HTTP request failed: {}.", trim_sentence(m)),
            Error::Api { status, message } => {
                write!(f, "GitHub API returned {}: {}.", status, trim_sentence(message))
            }
            Error::RateLimit { wait } => {
                write!(f, "GitHub rate limit reached; wait {} seconds.", wait.as_secs().max(1))
            }
            Error::Git(m) => write!(f, "Git command failed: {}.", trim_sentence(m)),
            Error::Refused(m) => write!(f, "{}.", trim_sentence(m)),
            Error::Invalid(m) => write!(f, "{}.", trim_sentence(m)),
        }
    }
}

impl std::error::Error for Error {}

fn trim_sentence(s: &str) -> &str {
    s.trim().trim_end_matches('.')
}

fn word_tokens(s: &str) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    let mut cur = String::new();
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            cur.push(ch);
        } else if !cur.is_empty() {
            out.insert(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.insert(cur);
    }
    out
}

fn strip_ws(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

fn sanitize(s: &str, secrets: &[&str]) -> String {
    let mut out = s.replace(['\r', '\n'], " ");
    for secret in secrets {
        if !secret.is_empty() {
            out = out.replace(secret, "[redacted]");
        }
    }
    let out = out.trim();
    if out.chars().count() > 200 {
        out.chars().take(200).collect()
    } else {
        out.to_string()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LabelEvent {
    pub id: u64,
    pub actor: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Issue {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub url: String,
    pub author: String,
    pub created_at: i64,
    pub labeled: LabelEvent,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Comment {
    pub id: u64,
    pub author: String,
    pub is_bot: bool,
    pub body: String,
    pub created_at: i64,
    pub url: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PrState {
    Open,
    Merged,
    Closed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Pr {
    pub number: u64,
    pub url: String,
    pub state: PrState,
    #[serde(default)]
    pub head_sha: String,
    #[serde(default)]
    pub mergeable: Option<bool>,
    #[serde(default)]
    pub merge_state: String,
    #[serde(default)]
    pub base_ref: String,
    #[serde(default)]
    pub head_ref: String,
    #[serde(default)]
    pub additions: Option<i64>,
    #[serde(default)]
    pub deletions: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeOutcome {
    Merged,
    AlreadyMerged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepairOutcome {
    Fine,
    Restored {
        new_sha: String,
        conflict: bool,
        conflict_files: Vec<String>,
        default_sha: String,
        restored_base: String,
        merge_base: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepairDetection {
    pub bad_commit: String,
    pub restored_sha: String,
    pub clean: bool,
    pub merge_tree: String,
    pub conflict_files: Vec<String>,
    pub default_sha: String,
    pub merge_base: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConflictPrep {
    pub clean: bool,
    pub new_sha: String,
    pub conflict_files: Vec<String>,
    pub default_changes: Vec<String>,
    pub default_sha: String,
    pub up_to_date: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConflictFinish {
    pub new_sha: String,
    pub default_sha: String,
    pub up_to_date: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UpdateMerge {
    pub clean: bool,
    pub head_sha: String,
    pub new_sha: String,
    pub conflict_files: Vec<String>,
    pub default_changes: Vec<String>,
    pub default_sha: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CiInfo {
    pub has_workflows: bool,
    pub state: String,
    pub url: String,
    pub note: String,
    pub infra: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CiFailure {
    pub failed_jobs: Vec<String>,
    pub logs: String,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublishOutcome {
    NoChanges,
    Pushed { sha: String },
}

struct CachedToken {
    token: String,
    expires_at: i64,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: i64,
    pub refresh_expires_at: i64,
}

#[derive(Clone)]
struct BotIdentity {
    login: String,
    email: String,
}

type CachedGet = (String, Value, Option<String>);

pub struct GitHub {
    api: String,
    git_base: Option<String>,
    owner: String,
    name: String,
    label: String,
    app_id: u64,
    private_key_pem: String,
    client: Client,
    token: Mutex<Option<CachedToken>>,
    install_id: Mutex<Option<u64>>,
    bot: Mutex<Option<BotIdentity>>,
    default_branch: Mutex<Option<String>>,
    etags: StdMutex<HashMap<String, CachedGet>>,
    workflows_cache: StdMutex<HashMap<String, (i64, bool, String)>>,
    ci_denials: StdMutex<HashMap<String, (i64, String)>>,
    default_head_kind: StdMutex<u8>,
}

impl GitHub {
    pub fn new(
        api_base: impl Into<String>,
        owner: impl Into<String>,
        name: impl Into<String>,
        label: impl Into<String>,
        app_id: u64,
        private_key_pem: impl Into<String>,
    ) -> Result<Self, Error> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(API_TIMEOUT))
            .build()
            .map_err(|e| Error::Http(sanitize(&e.to_string(), &[])))?;
        Ok(Self {
            api: api_base.into().trim_end_matches('/').to_string(),
            git_base: None,
            owner: owner.into(),
            name: name.into(),
            label: label.into(),
            app_id,
            private_key_pem: private_key_pem.into(),
            client,
            token: Mutex::new(None),
            install_id: Mutex::new(None),
            bot: Mutex::new(None),
            default_branch: Mutex::new(None),
            etags: StdMutex::new(HashMap::new()),
            workflows_cache: StdMutex::new(HashMap::new()),
            ci_denials: StdMutex::new(HashMap::new()),
            default_head_kind: StdMutex::new(0),
        })
    }

    pub fn with_git_base(mut self, base: impl Into<String>) -> Self {
        self.git_base = Some(base.into().trim_end_matches('/').to_string());
        self
    }

    fn api_url(&self, path: &str) -> String {
        format!("{}/{}", self.api, path.trim_start_matches('/'))
    }

    fn remote_url(&self) -> String {
        let base = self.git_base.clone().unwrap_or_else(|| {
            let host = self
                .api
                .split("://")
                .nth(1)
                .unwrap_or("")
                .split('/')
                .next()
                .unwrap_or("");
            if host.eq_ignore_ascii_case("api.github.com") {
                "https://github.com".to_string()
            } else {
                let scheme = self.api.split("://").next().unwrap_or("https");
                format!("{}://{}", scheme, host)
            }
        });
        format!("{}/{}/{}.git", base.trim_end_matches('/'), self.owner, self.name)
    }

    fn app_jwt(&self) -> Result<String, Error> {
        let key = EncodingKey::from_rsa_pem(self.private_key_pem.as_bytes()).map_err(|_| {
            Error::Invalid("The GitHub App private key is not a valid RSA PEM key".into())
        })?;
        let now = unix_now();
        let claims = json!({
            "iat": now - 60,
            "exp": now + 540,
            "iss": self.app_id,
        });
        jsonwebtoken::encode(&Header::new(Algorithm::RS256), &claims, &key)
            .map_err(|_| Error::Invalid("Could not sign the GitHub App JWT".into()))
    }

    async fn installation_token(&self) -> Result<String, Error> {
        let mut guard = self.token.lock().await;
        if let Some(cached) = guard.as_ref() {
            if cached.expires_at > unix_now() + 300 {
                return Ok(cached.token.clone());
            }
        }
        let jwt = self.app_jwt()?;
        let installation_id = {
            let mut id_guard = self.install_id.lock().await;
            if let Some(id) = *id_guard {
                id
            } else {
                let url = self.api_url(&format!(
                    "repos/{}/{}/installation",
                    enc(&self.owner),
                    enc(&self.name)
                ));
                let value = self.get_with_bearer(&url, &jwt).await?;
                let id = value
                    .get("id")
                    .and_then(as_u64)
                    .ok_or_else(|| Error::Invalid("GitHub did not return an installation id".into()))?;
                *id_guard = Some(id);
                id
            }
        };
        let url = self.api_url(&format!("app/installations/{}/access_tokens", installation_id));
        let req = self
            .client
            .post(&url)
            .bearer_auth(&jwt)
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "tiny-factory");
        let resp = self.send_checked(req, &[&jwt]).await?;
        let text = resp
            .text()
            .await
            .map_err(|_| Error::Http("Could not read the token response".into()))?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|_| Error::Invalid("GitHub returned invalid JSON for the installation token".into()))?;
        let token = value
            .get("token")
            .and_then(as_str)
            .ok_or_else(|| Error::Invalid("GitHub did not return an installation token".into()))?
            .to_string();
        let expires_at = value
            .get("expires_at")
            .and_then(as_str)
            .map(parse_rfc3339)
            .filter(|t| *t > 0)
            .unwrap_or_else(|| unix_now() + 3600);
        *guard = Some(CachedToken { token: token.clone(), expires_at });
        Ok(token)
    }

    async fn send_checked(&self, req: RequestBuilder, secrets: &[&str]) -> Result<Response, Error> {
        let resp = req
            .send()
            .await
            .map_err(|e| Error::Http(sanitize(&e.to_string(), secrets)))?;
        let status = resp.status();
        if status == StatusCode::NOT_MODIFIED || status.is_success() {
            return Ok(resp);
        }
        let headers = resp.headers().clone();
        let text = resp.text().await.unwrap_or_default();
        let lower = text.to_ascii_lowercase();
        let retry_after = headers
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());
        let reset = headers
            .get("x-ratelimit-reset")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<i64>().ok());
        let remaining_zero = headers
            .get("x-ratelimit-remaining")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim() == "0")
            .unwrap_or(false);
        let limited = status == StatusCode::TOO_MANY_REQUESTS
            || retry_after.is_some()
            || remaining_zero
            || (status == StatusCode::FORBIDDEN && lower.contains("rate limit"));
        if limited {
            let wait = if let Some(secs) = retry_after {
                Duration::from_secs(secs.max(1))
            } else if let Some(reset) = reset {
                Duration::from_secs(((reset - unix_now()).max(0) as u64) + 1)
            } else {
                Duration::from_secs(60)
            };
            return Err(Error::RateLimit { wait });
        }
        let message = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v.get("message").and_then(as_str).map(String::from))
            .unwrap_or_else(|| {
                if text.trim().is_empty() {
                    status.canonical_reason().unwrap_or("request failed").to_string()
                } else {
                    text.trim().chars().take(200).collect()
                }
            });
        Err(Error::Api { status: status.as_u16(), message: sanitize(&message, secrets) })
    }

    async fn get_with_bearer(&self, url: &str, bearer: &str) -> Result<Value, Error> {
        let req = self
            .client
            .get(url)
            .bearer_auth(bearer)
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "tiny-factory");
        let resp = self.send_checked(req, &[bearer]).await?;
        let text = resp
            .text()
            .await
            .map_err(|_| Error::Http("Could not read the response body".into()))?;
        serde_json::from_str(&text)
            .map_err(|_| Error::Invalid("GitHub returned a response that was not valid JSON".into()))
    }

    async fn get_cached(&self, url: &str, token: &str) -> Result<(Value, Option<String>), Error> {
        let cached = self.etags.lock().unwrap().get(url).cloned();
        let mut req = self
            .client
            .get(url)
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "tiny-factory");
        if let Some((etag, _, _)) = &cached {
            req = req.header("If-None-Match", etag);
        }
        let resp = self.send_checked(req, &[token]).await?;
        if resp.status() == StatusCode::NOT_MODIFIED {
            if let Some((_, value, link)) = cached {
                return Ok((value, link));
            }
            return Err(Error::Http("GitHub returned 304 without a cached response".into()));
        }
        let etag = resp
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(String::from);
        let link = resp
            .headers()
            .get("link")
            .and_then(|v| v.to_str().ok())
            .map(String::from);
        let text = resp
            .text()
            .await
            .map_err(|_| Error::Http("Could not read the response body".into()))?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|_| Error::Invalid("GitHub returned a response that was not valid JSON".into()))?;
        if let Some(etag) = etag {
            self.etags
                .lock()
                .unwrap()
                .insert(url.to_string(), (etag, value.clone(), link.clone()));
        }
        Ok((value, link))
    }

    async fn post_json(&self, url: &str, token: &str, body: &Value) -> Result<Value, Error> {
        self.request_json(reqwest::Method::POST, url, token, body).await
    }

    async fn put_json(&self, url: &str, token: &str, body: &Value) -> Result<Value, Error> {
        self.request_json(reqwest::Method::PUT, url, token, body).await
    }

    async fn patch_json(&self, url: &str, token: &str, body: &Value) -> Result<Value, Error> {
        self.request_json(reqwest::Method::PATCH, url, token, body).await
    }

    async fn request_json(
        &self,
        method: reqwest::Method,
        url: &str,
        token: &str,
        body: &Value,
    ) -> Result<Value, Error> {
        let req = self
            .client
            .request(method, url)
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "tiny-factory")
            .json(body);
        let resp = self.send_checked(req, &[token]).await?;
        let text = resp
            .text()
            .await
            .map_err(|_| Error::Http("Could not read the response body".into()))?;
        self.etags.lock().unwrap().clear();
        if text.trim().is_empty() {
            Ok(Value::Null)
        } else {
            serde_json::from_str(&text)
                .map_err(|_| Error::Invalid("GitHub returned a response that was not valid JSON".into()))
        }
    }

    async fn get_paged(&self, first_url: &str, token: &str) -> Result<Vec<Value>, Error> {
        let mut items = Vec::new();
        let mut next = Some(first_url.to_string());
        let mut page = 1u64;
        while let Some(url) = next.take() {
            let (value, link) = self.get_cached(&url, token).await?;
            let arr = value
                .as_array()
                .ok_or_else(|| Error::Invalid("GitHub returned a list response that was not a list".into()))?;
            let len = arr.len();
            items.extend(arr.iter().cloned());
            if let Some(next_url) = link.as_deref().and_then(next_link) {
                next = Some(resolve_link(&self.api, &next_url));
            } else if len >= 100 {
                page += 1;
                next = Some(with_page(&url, page));
            }
        }
        Ok(items)
    }

    async fn get_paged_object(&self, first_url: &str, token: &str, key: &str) -> Result<Vec<Value>, Error> {
        let mut items = Vec::new();
        let mut next = Some(first_url.to_string());
        let mut page = 1u64;
        while let Some(url) = next.take() {
            let (value, link) = self.get_cached(&url, token).await?;
            let arr = if let Some(a) = value.as_array() {
                a.clone()
            } else if let Some(a) = value.get(key).and_then(|v| v.as_array()) {
                a.clone()
            } else {
                Vec::new()
            };
            let len = arr.len();
            items.extend(arr);
            if let Some(next_url) = link.as_deref().and_then(next_link) {
                next = Some(resolve_link(&self.api, &next_url));
            } else if len >= 100 {
                page += 1;
                next = Some(with_page(&url, page));
            }
        }
        Ok(items)
    }

    async fn workflows_at(&self, token: &str, ref_name: &str, version: &str) -> Result<(Option<bool>, String), Error> {
        let cache_key = format!("workflows:{ref_name}:{version}");
        if let Some((at, has, note)) = self.workflows_cache.lock().unwrap().get(&cache_key).cloned() {
            if unix_now() - at < 300 {
                if note.is_empty() {
                    return Ok((Some(has), String::new()));
                }
                return Ok((None, note));
            }
        }
        let url = self.api_url(&format!(
            "repos/{}/{}/contents/.github/workflows?ref={}",
            enc(&self.owner),
            enc(&self.name),
            enc(ref_name)
        ));
        let req = self
            .client
            .get(&url)
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "tiny-factory");
        let result = match self.send_checked(req, &[token]).await {
            Ok(resp) => {
                let text = resp
                    .text()
                    .await
                    .map_err(|_| Error::Http("Could not read the response body".into()))?;
                let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                let has = if let Some(items) = value.as_array() {
                    items.iter().any(|item| {
                        let name = item.get("name").and_then(as_str).unwrap_or("");
                        let kind = item.get("type").and_then(as_str).unwrap_or("file");
                        kind == "file" && (name.ends_with(".yml") || name.ends_with(".yaml"))
                    })
                } else if let Some(name) = value.get("name").and_then(as_str) {
                    name.ends_with(".yml") || name.ends_with(".yaml")
                } else {
                    false
                };
                self.workflows_cache_insert(&cache_key, has, "");
                return Ok((Some(has), String::new()));
            }
            Err(Error::Api { status: 404, .. }) => {
                self.workflows_cache_insert(&cache_key, false, "");
                return Ok((Some(false), String::new()));
            }
            Err(Error::Api { status: 403, .. }) => {
                let note = "The bot isn't allowed to read workflow files; look on GitHub.".to_string();
                self.workflows_cache_insert(&cache_key, true, &note);
                return Ok((None, note));
            }
            Err(e) => Err(e),
        };
        result
    }

    fn workflows_cache_insert(&self, key: &str, has: bool, note: &str) {
        self.workflows_cache
            .lock()
            .unwrap()
            .insert(key.to_string(), (unix_now(), has, note.to_string()));
    }

    async fn default_branch(&self, token: &str) -> Result<String, Error> {
        {
            let guard = self.default_branch.lock().await;
            if let Some(branch) = guard.as_ref() {
                return Ok(branch.clone());
            }
        }
        let url = self.api_url(&format!("repos/{}/{}", enc(&self.owner), enc(&self.name)));
        let value = self.get_with_bearer(&url, token).await?;
        let branch = value
            .get("default_branch")
            .and_then(as_str)
            .unwrap_or("main")
            .to_string();
        *self.default_branch.lock().await = Some(branch.clone());
        Ok(branch)
    }

    async fn bot_identity(&self, token: &str) -> Result<BotIdentity, Error> {
        {
            let guard = self.bot.lock().await;
            if let Some(bot) = guard.as_ref() {
                return Ok(bot.clone());
            }
        }
        let url = self.api_url("user");
        if let Ok(value) = self.get_with_bearer(&url, token).await {
            if let Some(login) = value.get("login").and_then(as_str) {
                if !login.is_empty() {
                    let id = value.get("id").and_then(as_u64).unwrap_or(self.app_id);
                    let bot = BotIdentity {
                        login: login.to_string(),
                        email: format!("{}+{}@users.noreply.github.com", id, login),
                    };
                    *self.bot.lock().await = Some(bot.clone());
                    return Ok(bot);
                }
            }
        }
        let jwt = self.app_jwt()?;
        let slug = self
            .get_with_bearer(&self.api_url("app"), &jwt)
            .await
            .ok()
            .and_then(|v| v.get("slug").and_then(as_str).map(String::from))
            .unwrap_or_else(|| "tiny-factory".to_string());
        let login = format!("{}[bot]", slug);
        let bot = BotIdentity {
            email: format!("{}+{}@users.noreply.github.com", self.app_id, login),
            login,
        };
        *self.bot.lock().await = Some(bot.clone());
        Ok(bot)
    }

    pub async fn labelled_issues(&self) -> Result<Vec<Issue>, Error> {
        let token = self.installation_token().await?;
        let url = self.api_url(&format!(
            "repos/{}/{}/issues?state=open&labels={}&per_page=100&page=1",
            enc(&self.owner),
            enc(&self.name),
            enc(&self.label)
        ));
        let values = self.get_paged(&url, &token).await?;
        let mut issues = Vec::new();
        for value in values {
            if value.get("pull_request").is_some() {
                continue;
            }
            if value.get("state").and_then(as_str) == Some("closed") {
                continue;
            }
            if let Some(labels) = value.get("labels").and_then(|l| l.as_array()) {
                let has_label = labels.iter().any(|l| {
                    l.get("name")
                        .and_then(as_str)
                        .map(|n| n.eq_ignore_ascii_case(&self.label))
                        .unwrap_or(false)
                });
                if !has_label {
                    continue;
                }
            }
            let number = match value.get("number").and_then(as_u64) {
                Some(n) => n,
                None => continue,
            };
            let events_url = self.api_url(&format!(
                "repos/{}/{}/issues/{}/events?per_page=100&page=1",
                enc(&self.owner),
                enc(&self.name),
                number
            ));
            let events = self.get_paged(&events_url, &token).await?;
            let mut newest: Option<(i64, u64, String)> = None;
            for event in events {
                if event.get("event").and_then(as_str) != Some("labeled") {
                    continue;
                }
                let label_name = event
                    .get("label")
                    .and_then(|l| l.get("name").and_then(as_str).or_else(|| l.as_str()));
                if !label_name
                    .map(|n| n.eq_ignore_ascii_case(&self.label))
                    .unwrap_or(false)
                {
                    continue;
                }
                let id = event.get("id").and_then(as_u64).unwrap_or(0);
                let created = event
                    .get("created_at")
                    .and_then(as_str)
                    .map(parse_rfc3339)
                    .unwrap_or(0);
                let actor = event
                    .get("actor")
                    .and_then(|a| a.get("login"))
                    .and_then(as_str)
                    .unwrap_or("")
                    .to_string();
                let better = match &newest {
                    None => true,
                    Some((t, i, _)) => (created, id) > (*t, *i),
                };
                if better {
                    newest = Some((created, id, actor));
                }
            }
            let labeled = match newest {
                Some((_, id, actor)) => LabelEvent { id, actor },
                None => LabelEvent { id: 0, actor: String::new() },
            };
            issues.push(Issue {
                number,
                title: value.get("title").and_then(as_str).unwrap_or("").to_string(),
                body: value.get("body").and_then(as_str).unwrap_or("").to_string(),
                url: value
                    .get("html_url")
                    .and_then(as_str)
                    .or_else(|| value.get("url").and_then(as_str))
                    .unwrap_or("")
                    .to_string(),
                author: value
                    .get("user")
                    .and_then(|u| u.get("login"))
                    .and_then(as_str)
                    .unwrap_or("")
                    .to_string(),
                created_at: value
                    .get("created_at")
                    .and_then(as_str)
                    .map(parse_rfc3339)
                    .unwrap_or(0),
                labeled,
            });
        }
        Ok(issues)
    }

    pub async fn comments(&self, number: u64) -> Result<Vec<Comment>, Error> {
        let token = self.installation_token().await?;
        let url = self.api_url(&format!(
            "repos/{}/{}/issues/{}/comments?per_page=100&page=1",
            enc(&self.owner),
            enc(&self.name),
            number
        ));
        let values = self.get_paged(&url, &token).await?;
        Ok(values.iter().map(parse_comment).collect())
    }

    pub async fn post_comment_once(
        &self,
        number: u64,
        marker: &str,
        body: &str,
    ) -> Result<Comment, Error> {
        let token = self.installation_token().await?;
        let login = self.bot_identity(&token).await?.login;
        let existing = self.comments(number).await?;
        for comment in &existing {
            if comment.author.eq_ignore_ascii_case(&login) && comment.body.contains(marker) {
                return Ok(comment.clone());
            }
        }
        let full_body = if body.contains(marker) {
            body.to_string()
        } else {
            format!("{}\n\n{}", body.trim_end(), marker)
        };
        let url = self.api_url(&format!(
            "repos/{}/{}/issues/{}/comments",
            enc(&self.owner),
            enc(&self.name),
            number
        ));
        let value = self.post_json(&url, &token, &json!({ "body": full_body })).await?;
        Ok(parse_comment(&value))
    }

    fn oauth_base(&self) -> String {
        if self.api.eq_ignore_ascii_case("https://api.github.com")
            || self.api.starts_with("https://api.github.com/")
        {
            "https://github.com".to_string()
        } else {
            self.api.trim_end_matches('/').to_string()
        }
    }

    pub fn oauth_authorize_url(
        &self,
        client_id: &str,
        redirect_uri: &str,
        state: &str,
        code_challenge: &str,
    ) -> String {
        format!(
            "{}/login/oauth/authorize?response_type=code&client_id={}&redirect_uri={}&state={}&code_challenge={}&code_challenge_method=S256",
            self.oauth_base(),
            enc(client_id),
            enc(redirect_uri),
            enc(state),
            enc(code_challenge)
        )
    }

    async fn oauth_token_request(
        &self,
        params: &[(&str, &str)],
        secrets: &[&str],
    ) -> Result<Value, Error> {
        let url = format!("{}/login/oauth/access_token", self.oauth_base());
        let body = params
            .iter()
            .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
            .collect::<Vec<_>>()
            .join("&");
        let req = self
            .client
            .post(&url)
            .header("Accept", "application/json")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .header("User-Agent", "tiny-factory")
            .body(body);
        let resp = self.send_checked(req, secrets).await?;
        let text = resp
            .text()
            .await
            .map_err(|_| Error::Http("Could not read the GitHub sign-in response".into()))?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|_| Error::Invalid("GitHub returned an invalid sign-in response".into()))?;
        if value.get("access_token").and_then(as_str).is_none() {
            let detail = value
                .get("error_description")
                .and_then(as_str)
                .or_else(|| value.get("error").and_then(as_str))
                .unwrap_or("GitHub did not return an access token");
            return Err(Error::Refused(sanitize(detail, secrets)));
        }
        Ok(value)
    }

    fn parse_user_tokens(value: &Value, old_refresh: Option<&UserTokens>) -> Result<UserTokens, Error> {
        let access_token = value
            .get("access_token")
            .and_then(as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Invalid("GitHub did not return an access token".into()))?
            .to_string();
        let now = unix_now();
        let refresh_token = value
            .get("refresh_token")
            .and_then(as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| old_refresh.map(|o| o.refresh_token.clone()))
            .unwrap_or_default();
        let expires_in = value.get("expires_in").and_then(as_u64);
        let refresh_expires_in = value.get("refresh_token_expires_in").and_then(as_u64);
        let expires_at = match expires_in {
            Some(secs) => now + secs as i64,
            None => old_refresh.map(|o| o.expires_at).unwrap_or(0),
        };
        let refresh_expires_at = match refresh_expires_in {
            Some(secs) => now + secs as i64,
            None => old_refresh.map(|o| o.refresh_expires_at).unwrap_or(0),
        };
        Ok(UserTokens {
            access_token,
            refresh_token,
            expires_at,
            refresh_expires_at,
        })
    }

    pub async fn exchange_oauth_code(
        &self,
        client_id: &str,
        client_secret: &str,
        code: &str,
        code_verifier: &str,
        redirect_uri: &str,
    ) -> Result<UserTokens, Error> {
        let value = self
            .oauth_token_request(
                &[
                    ("client_id", client_id),
                    ("client_secret", client_secret),
                    ("code", code),
                    ("redirect_uri", redirect_uri),
                    ("code_verifier", code_verifier),
                ],
                &[client_secret, code, code_verifier],
            )
            .await?;
        Self::parse_user_tokens(&value, None)
    }

    pub async fn refresh_oauth_token(
        &self,
        client_id: &str,
        client_secret: &str,
        old: &UserTokens,
    ) -> Result<UserTokens, Error> {
        let value = self
            .oauth_token_request(
                &[
                    ("client_id", client_id),
                    ("client_secret", client_secret),
                    ("grant_type", "refresh_token"),
                    ("refresh_token", &old.refresh_token),
                ],
                &[client_secret, &old.refresh_token],
            )
            .await?;
        Self::parse_user_tokens(&value, Some(old))
    }

    pub async fn user_login_for_token(&self, token: &str) -> Result<String, Error> {
        let value = self.get_with_bearer(&self.api_url("user"), token).await?;
        value
            .get("login")
            .and_then(as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .ok_or_else(|| Error::Invalid("GitHub did not return a user login".into()))
    }

    pub async fn post_comment_as_token(
        &self,
        number: u64,
        token: &str,
        body: &str,
    ) -> Result<Comment, Error> {
        let url = self.api_url(&format!(
            "repos/{}/{}/issues/{}/comments",
            enc(&self.owner),
            enc(&self.name),
            number
        ));
        let value = self
            .post_json(&url, token, &json!({ "body": body }))
            .await?;
        Ok(parse_comment(&value))
    }

    pub async fn find_pr(&self, branch: &str) -> Result<Option<Pr>, Error> {
        let token = self.installation_token().await?;
        let url = self.api_url(&format!(
            "repos/{}/{}/pulls?state=all&head={}:{}&per_page=100&page=1",
            enc(&self.owner),
            enc(&self.name),
            enc(&self.owner),
            enc(branch)
        ));
        let values = self.get_paged(&url, &token).await?;
        let mut best: Option<Pr> = None;
        for value in values {
            let head_ref = value
                .get("head")
                .and_then(|h| h.get("ref"))
                .and_then(as_str)
                .unwrap_or("");
            if head_ref != branch {
                continue;
            }
            let pr = parse_pr(&value);
            if best.as_ref().map(|b| pr.number > b.number).unwrap_or(true) {
                best = Some(pr);
            }
        }
        Ok(best)
    }

    pub async fn open_pr_once(&self, branch: &str, title: &str, body: &str) -> Result<Pr, Error> {
        if let Some(pr) = self.find_pr(branch).await? {
            return Ok(pr);
        }
        let token = self.installation_token().await?;
        let base = self.default_branch(&token).await?;
        let url = self.api_url(&format!("repos/{}/{}/pulls", enc(&self.owner), enc(&self.name)));
        let payload = json!({
            "title": title,
            "body": body,
            "head": branch,
            "base": base,
            "draft": false,
        });
        match self.post_json(&url, &token, &payload).await {
            Ok(value) => Ok(parse_pr(&value)),
            Err(Error::Api { status: 422, .. }) => {
                if let Some(pr) = self.find_pr(branch).await? {
                    Ok(pr)
                } else {
                    Err(Error::Api {
                        status: 422,
                        message: "GitHub rejected the pull request".into(),
                    })
                }
            }
            Err(e) => Err(e),
        }
    }

    pub async fn pr_state(&self, number: u64) -> Result<PrState, Error> {
        Ok(self.pr_details(number).await?.state)
    }

    pub async fn pr_details(&self, number: u64) -> Result<Pr, Error> {
        let token = self.installation_token().await?;
        let url = self.api_url(&format!(
            "repos/{}/{}/pulls/{}",
            enc(&self.owner),
            enc(&self.name),
            number
        ));
        let (value, _) = self.get_cached(&url, &token).await?;
        Ok(parse_pr(&value))
    }

    pub async fn close_pr(&self, number: u64, sha: &str, branch: &str) -> Result<(), Error> {
        let token = self.installation_token().await?;
        let default = self.default_branch(&token).await?;
        let details = self.pr_details(number).await?;
        if details.state != PrState::Open {
            return Err(Error::Refused("This pull request is not open".into()));
        }
        if details.head_sha != sha {
            return Err(Error::Refused(
                "The branch changed since you looked. Review it again".into(),
            ));
        }
        if details.head_ref != branch || details.base_ref != default {
            return Err(Error::Refused(
                "This pull request was not opened by the factory for this ticket".into(),
            ));
        }
        let url = self.api_url(&format!(
            "repos/{}/{}/pulls/{}",
            enc(&self.owner),
            enc(&self.name),
            number
        ));
        self.patch_json(&url, &token, &json!({"state": "closed"})).await?;
        self.etags.lock().unwrap().remove(&url);
        Ok(())
    }

    pub async fn reopen_pr(&self, number: u64, branch: &str) -> Result<(), Error> {
        let token = self.installation_token().await?;
        let default = self.default_branch(&token).await?;
        let details = self.pr_details(number).await?;
        if details.state == PrState::Merged {
            return Err(Error::Refused("This pull request is already merged".into()));
        }
        if details.head_ref != branch || details.base_ref != default {
            return Err(Error::Refused(
                "This pull request was not opened by the factory for this ticket".into(),
            ));
        }
        let url = self.api_url(&format!(
            "repos/{}/{}/pulls/{}",
            enc(&self.owner),
            enc(&self.name),
            number
        ));
        match self.patch_json(&url, &token, &json!({"state": "open"})).await {
            Ok(_) => {
                self.etags.lock().unwrap().remove(&url);
                Ok(())
            }
            Err(Error::Api { status: 422, message }) => Err(Error::Refused(format!(
                "GitHub could not reopen the pull request: {}",
                message
            ))),
            Err(e) => Err(e),
        }
    }

    pub async fn merge_pr(
        &self,
        number: u64,
        sha: &str,
        branch: &str,
        title: &str,
        message: &str,
    ) -> Result<MergeOutcome, Error> {
        let token = self.installation_token().await?;
        let default = self.default_branch(&token).await.unwrap_or_else(|_| "main".into());
        let pr_url = self.api_url(&format!(
            "repos/{}/{}/pulls/{}",
            enc(&self.owner),
            enc(&self.name),
            number
        ));
        let value = self.get_with_bearer(&pr_url, &token).await?;
        let pr = parse_pr(&value);
        if pr.state == PrState::Merged {
            return Ok(MergeOutcome::AlreadyMerged);
        }
        if pr.state != PrState::Open {
            return Err(Error::Refused("The pull request is closed".into()));
        }
        if pr.head_ref != branch || pr.base_ref != default {
            return Err(Error::Refused(
                "This pull request was not opened by the factory for this ticket from its own branch into the default branch"
                    .into(),
            ));
        }
        let repo_url = self.api_url(&format!("repos/{}/{}", enc(&self.owner), enc(&self.name)));
        let repo = self.get_with_bearer(&repo_url, &token).await.unwrap_or_else(|_| json!({}));
        let mut methods: Vec<&str> = Vec::new();
        if repo.get("allow_squash_merge").and_then(as_bool).unwrap_or(true) {
            methods.push("squash");
        }
        if repo.get("allow_merge_commit").and_then(as_bool).unwrap_or(true) {
            methods.push("merge");
        }
        if repo.get("allow_rebase_merge").and_then(as_bool).unwrap_or(true) {
            methods.push("rebase");
        }
        if methods.is_empty() {
            return Err(Error::Refused(
                "The repository does not allow any merge method for this pull request".into(),
            ));
        }
        let merge_url = self.api_url(&format!(
            "repos/{}/{}/pulls/{}/merge",
            enc(&self.owner),
            enc(&self.name),
            number
        ));
        let clean_title = strip_skip_ci(title);
        let clean_message = strip_skip_ci(message);
        let mut last_err = None;
        for method in methods {
            let payload = json!({
                "commit_title": clean_title,
                "commit_message": clean_message,
                "sha": sha,
                "merge_method": method,
            });
            match self.put_json(&merge_url, &token, &payload).await {
                Ok(_) => return Ok(MergeOutcome::Merged),
                Err(Error::Api { status, message: msg }) => {
                    let low = msg.to_ascii_lowercase();
                    if (status == 405 || status == 422)
                        && (low.contains("merge method") || low.contains("not allowed") || low.contains("not enabled"))
                        && !low.contains("not mergeable")
                    {
                        last_err = Some(Error::Api { status, message: msg });
                        continue;
                    }
                    let fresh = self.get_with_bearer(&pr_url, &token).await.ok().map(|v| parse_pr(&v));
                    if fresh.as_ref().is_some_and(|p| p.state == PrState::Merged) {
                        return Ok(MergeOutcome::AlreadyMerged);
                    }
                    return map_merge_error(Error::Api { status, message: msg }, fresh.as_ref());
                }
                Err(e) => {
                    let fresh = self.get_with_bearer(&pr_url, &token).await.ok().map(|v| parse_pr(&v));
                    if fresh.as_ref().is_some_and(|p| p.state == PrState::Merged) {
                        return Ok(MergeOutcome::AlreadyMerged);
                    }
                    return map_merge_error(e, fresh.as_ref());
                }
            }
        }
        Err(last_err.unwrap_or_else(|| Error::Refused("GitHub refused to merge this pull request".into())))
    }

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

    async fn ci_log_text(&self, url: &str, token: &str) -> Result<String, Error> {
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
        let Some(run) = runs.into_iter().find(|r| {
            let conclusion = r
                .get("conclusion")
                .and_then(as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            !matches!(conclusion.as_str(), "success" | "skipped" | "neutral" | "")
        }) else {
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

    async fn remote_branch_sha(&self, git_dir: &Path, token: &str, branch: &str) -> Result<String, Error> {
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

    async fn git_tree_of(&self, git_dir: &Path, commitish: &str) -> Result<String, Error> {
        self.git(
            &git_base_args_with(
                Some(git_dir),
                None,
                &["rev-parse", &format!("{}^{{tree}}", commitish)],
            ),
            None,
            None,
            &[],
            30,
        )
        .await
        .map(|o| String::from_utf8_lossy(&o).trim().to_string())
    }

    async fn git_merge_base(&self, git_dir: &Path, a: &str, b: &str) -> Result<String, Error> {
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

    async fn merge_tree_probe(
        &self,
        git_dir: &Path,
        base: &str,
        other: &str,
    ) -> Result<(bool, String, Vec<String>), Error> {
        self.merge_tree_probe_with_base(git_dir, base, other, None).await
    }

    async fn merge_tree_probe_with_base(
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

    async fn diff_name_list(&self, git_dir: &Path, from: &str, to: &str) -> Result<Vec<String>, Error> {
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

    async fn added_lines_in_diff(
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
            if line.starts_with("+++") || !line.starts_with('+') {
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

    async fn tree_file_lines(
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

    async fn ls_tree_entries(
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

    async fn conflict_lost_items(
        &self,
        git_dir: &Path,
        base_sha: &str,
        default_sha: &str,
        new_tree: &str,
        merge_tree: &str,
        conflict_files: &[String],
        merge_base_override: Option<&str>,
        main_only: bool,
    ) -> Result<Vec<String>, Error> {
        let merge_base = match merge_base_override {
            Some(mb) => mb.to_string(),
            None => self.git_merge_base(git_dir, base_sha, default_sha).await?,
        };
        let mut lost: Vec<String> = Vec::new();
        let pr_changed = self.diff_name_list(git_dir, &merge_base, base_sha).await?;
        let new_entries = self.ls_tree_entries(git_dir, new_tree).await?;
        let merged_entries = self.ls_tree_entries(git_dir, merge_tree).await?;
        if !main_only {
            for path in &pr_changed {
                if conflict_files.iter().any(|c| c == path) {
                    continue;
                }
                if new_entries.get(path) != merged_entries.get(path) {
                    lost.push(format!("{}: merged content was lost", path));
                }
            }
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
            let pr_lines = if main_only {
                Vec::new()
            } else {
                self.added_lines_in_diff(git_dir, &merge_base, base_sha, path).await?
            };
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
                    if resolved.iter().any(|l| strip_ws(l) == stripped) {
                        continue;
                    }
                    let tokens = word_tokens(line);
                    if !tokens.is_empty()
                        && merged_candidates.iter().any(|cand| {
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

    async fn guard_merge_result(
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
                false,
            )
            .await?;
        if !lost.is_empty() {
            let payload = serde_json::to_string(&lost).unwrap_or_else(|_| "[]".into());
            return Err(Error::Refused(format!("LOST_LINES:{}", payload)));
        }
        Ok(())
    }

    async fn commit_tree_bot(
        &self,
        git_dir: &Path,
        tree: &str,
        parents: &[&str],
        message: &str,
        bot: &BotIdentity,
        auto_ci: bool,
    ) -> Result<String, Error> {
        let mut args = git_base_args_with(Some(git_dir), None, &["commit-tree", tree]);
        for parent in parents {
            args.push(OsString::from("-p"));
            args.push(OsString::from(parent));
        }
        args.push(OsString::from("-F"));
        args.push(OsString::from("-"));
        let full_message = apply_skip_ci(message, !auto_ci);
        let env = [
            ("GIT_AUTHOR_NAME", bot.login.as_str()),
            ("GIT_AUTHOR_EMAIL", bot.email.as_str()),
            ("GIT_COMMITTER_NAME", bot.login.as_str()),
            ("GIT_COMMITTER_EMAIL", bot.email.as_str()),
        ];
        let out = self
            .git(&args, Some(full_message.as_bytes()), None, &env, 60)
            .await?;
        Ok(String::from_utf8_lossy(&out).trim().to_string())
    }

    async fn commit_is_bot(
        &self,
        git_dir: &Path,
        commit: &str,
        bot: &BotIdentity,
    ) -> Result<bool, Error> {
        let out = self
            .git(
                &git_base_args_with(
                    Some(git_dir),
                    None,
                    &["show", "-s", "--format=%an%x00%ae%x00%cn%x00%ce", commit],
                ),
                None,
                None,
                &[],
                30,
            )
            .await?;
        let text = String::from_utf8_lossy(&out);
        let login = bot.login.to_ascii_lowercase();
        let email = bot.email.to_ascii_lowercase();
        let ours = text.split('\0').any(|f| {
            let low = f.trim().to_ascii_lowercase();
            !low.is_empty()
                && (low == login
                    || low == email
                    || low.ends_with(&format!("+{login}@users.noreply.github.com"))
                    || low == "tiny-factory[bot]")
        });
        Ok(ours)
    }

    pub async fn pr_has_diff(
        &self,
        branch: &str,
        head_sha: &str,
        _repo_dir: &Path,
        git_dir: &Path,
    ) -> Result<bool, Error> {
        validate_branch(self, branch).await?;
        let token = self.installation_token().await?;
        let default = self.default_branch(&token).await?;
        if branch == default {
            return Err(Error::Refused("Refusing to merge the default branch".into()));
        }
        self.setup_git_remote(git_dir).await?;
        let branch_ref = format!("refs/heads/{}", branch);
        let default_ref = format!("refs/heads/{}", default);
        let spec_branch = format!("+{}:refs/tf/check-branch", branch_ref);
        let spec_default = format!("+{}:refs/tf/check-default", default_ref);
        self.git(
            &git_base_args_with(
                Some(git_dir),
                None,
                &["fetch", "--no-tags", "origin", &spec_branch, &spec_default],
            ),
            None,
            Some(&token),
            &[],
            GIT_TIMEOUT,
        )
        .await?;
        let fetched = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["rev-parse", "refs/tf/check-branch"]),
                None,
                None,
                &[],
                30,
            )
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())?;
        let _ = head_sha;
        let default_sha = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["rev-parse", "refs/tf/check-default"]),
                None,
                None,
                &[],
                30,
            )
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())?;
        let merge_base = self.git_merge_base(git_dir, &default_sha, &fetched).await?;
        let diff = self.diff_name_list(git_dir, &merge_base, &fetched).await?;
        Ok(!diff.is_empty())
    }

    async fn find_bad_merge(
        &self,
        git_dir: &Path,
        branch_sha: &str,
        bot: &BotIdentity,
    ) -> Result<Option<(String, String)>, Error> {
        let out = self
            .git(
                &git_base_args_with(
                    Some(git_dir),
                    None,
                    &["rev-list", "--first-parent", "--parents", "--max-count=200", branch_sha],
                ),
                None,
                None,
                &[],
                30,
            )
            .await?;
        let mut commits: Vec<Vec<String>> = String::from_utf8_lossy(&out)
            .lines()
            .filter_map(|l| {
                let parts: Vec<String> = l.split_whitespace().map(String::from).collect();
                if parts.len() >= 3 {
                    Some(parts)
                } else {
                    None
                }
            })
            .collect();
        commits.reverse();
        for parts in commits {
            let commit = &parts[0];
            let p1 = &parts[1];
            let p2 = &parts[2];
            if !self.commit_is_bot(git_dir, commit, bot).await? {
                continue;
            }
            let (clean, merge_tree, conflicts) =
                self.merge_tree_probe(git_dir, p1, p2).await?;
            let commit_tree = self.git_tree_of(git_dir, commit).await?;
            let bad_found = if clean {
                commit_tree != merge_tree
            } else {
                let lost = self
                    .conflict_lost_items(git_dir, p1, p2, &commit_tree, &merge_tree, &conflicts, None, true)
                    .await?;
                !lost.is_empty()
            };
            if bad_found {
                return Ok(Some((commit.clone(), p1.clone())));
            }
        }
        Ok(None)
    }

    pub async fn detect_repair(
        &self,
        branch: &str,
        head_sha: &str,
        git_dir: &Path,
    ) -> Result<Option<RepairDetection>, Error> {
        validate_branch(self, branch).await?;
        let token = self.installation_token().await?;
        let bot = self.bot_identity(&token).await?;
        let default = self.default_branch(&token).await?;
        if branch == default {
            return Ok(None);
        }
        self.setup_git_remote(git_dir).await?;
        let branch_ref = format!("refs/heads/{}", branch);
        let default_ref = format!("refs/heads/{}", default);
        let spec_branch = format!("+{}:refs/tf/detect-branch", branch_ref);
        let spec_default = format!("+{}:refs/tf/detect-default", default_ref);
        self.git(
            &git_base_args_with(
                Some(git_dir),
                None,
                &["fetch", "--no-tags", "origin", &spec_branch, &spec_default],
            ),
            None,
            Some(&token),
            &[],
            GIT_TIMEOUT,
        )
        .await?;
        let branch_sha = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["rev-parse", "refs/tf/detect-branch"]),
                None,
                None,
                &[],
                30,
            )
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())?;
        if !head_sha.is_empty() && branch_sha != head_sha {
            return Err(Error::Refused(
                "The branch changed since you looked. Review it again".into(),
            ));
        }
        let default_sha = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["rev-parse", "refs/tf/detect-default"]),
                None,
                None,
                &[],
                30,
            )
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())?;
        let Some((bad_commit, restored_sha)) =
            self.find_bad_merge(git_dir, &branch_sha, &bot).await?
        else {
            return Ok(None);
        };
        let merge_base = self.git_merge_base(git_dir, &restored_sha, &default_sha).await?;
        let (clean, merge_tree, conflict_files) = self
            .merge_tree_probe_with_base(git_dir, &restored_sha, &default_sha, Some(&merge_base))
            .await?;
        Ok(Some(RepairDetection {
            bad_commit,
            restored_sha,
            clean,
            merge_tree,
            conflict_files,
            default_sha,
            merge_base,
        }))
    }

    pub async fn repair_lost_changes(
        &self,
        branch: &str,
        head_sha: &str,
        _repo_dir: &Path,
        git_dir: &Path,
        auto_ci: bool,
    ) -> Result<RepairOutcome, Error> {
        validate_branch(self, branch).await?;
        let token = self.installation_token().await?;
        let bot = self.bot_identity(&token).await?;
        let default = self.default_branch(&token).await?;
        if branch == default {
            return Ok(RepairOutcome::Fine);
        }
        self.setup_git_remote(git_dir).await?;
        let branch_ref = format!("refs/heads/{}", branch);
        let default_ref = format!("refs/heads/{}", default);
        let spec_branch = format!("+{}:refs/tf/repair-branch", branch_ref);
        let spec_default = format!("+{}:refs/tf/repair-default", default_ref);
        self.git(
            &git_base_args_with(
                Some(git_dir),
                None,
                &["fetch", "--no-tags", "origin", &spec_branch, &spec_default],
            ),
            None,
            Some(&token),
            &[],
            GIT_TIMEOUT,
        )
        .await?;
        let branch_sha = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["rev-parse", "refs/tf/repair-branch"]),
                None,
                None,
                &[],
                30,
            )
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())?;
        if !head_sha.is_empty() && branch_sha != head_sha {
            return Err(Error::Refused(
                "The branch changed since you looked. Review it again".into(),
            ));
        }
        let default_sha = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["rev-parse", "refs/tf/repair-default"]),
                None,
                None,
                &[],
                30,
            )
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())?;
        let Some((_bad_commit, restored_sha)) =
            self.find_bad_merge(git_dir, &branch_sha, &bot).await?
        else {
            return Ok(RepairOutcome::Fine);
        };
        let merge_base = self.git_merge_base(git_dir, &restored_sha, &default_sha).await?;
        let (clean, merge_tree, conflicts) = self
            .merge_tree_probe_with_base(git_dir, &restored_sha, &default_sha, Some(&merge_base))
            .await?;
        let current_tree = self.git_tree_of(git_dir, &branch_sha).await?;
        if clean {
            if current_tree == merge_tree {
                return Ok(RepairOutcome::Fine);
            }
            let new_sha = self
                .commit_tree_bot(
                    git_dir,
                    &merge_tree,
                    &[&branch_sha, &default_sha],
                    "Restore changes lost in an automatic update.",
                    &bot,
                    auto_ci,
                )
                .await?;
            self.push_conflict_branch(git_dir, &token, branch, &branch_sha, &new_sha)
                .await?;
            let _ = self
                .git(
                    &git_base_args_with(
                        Some(git_dir),
                        None,
                        &["update-ref", &branch_ref, &new_sha],
                    ),
                    None,
                    None,
                    &[],
                    30,
                )
                .await;
            return Ok(RepairOutcome::Restored {
                new_sha,
                conflict: false,
                conflict_files: Vec::new(),
                default_sha,
                restored_base: restored_sha.clone(),
                merge_base,
            });
        }
        // Never push an old tree for a conflict: leave the branch untouched and
        // let the agent resolve restored_sha against current main in its work folder.
        Ok(RepairOutcome::Restored {
            new_sha: branch_sha,
            conflict: true,
            conflict_files: conflicts,
            default_sha,
            restored_base: restored_sha.clone(),
            merge_base,
        })
    }

    pub async fn prepare_repair_conflict(
        &self,
        branch: &str,
        sha: &str,
        restored_sha: &str,
        default_sha: &str,
        merge_base: &str,
        repo_dir: &Path,
        git_dir: &Path,
    ) -> Result<ConflictPrep, Error> {
        validate_branch(self, branch).await?;
        let token = self.installation_token().await?;
        let _bot = self.bot_identity(&token).await?;
        self.setup_git_remote(git_dir).await?;
        let branch_ref = format!("refs/heads/{}", branch);
        let spec_branch = format!("+{}:refs/tf/repair-prep-branch", branch_ref);
        // Fetch the branch and main so the restored base and main commits are present.
        self.git(
            &git_base_args_with(
                Some(git_dir),
                None,
                &["fetch", "--no-tags", "origin", &spec_branch, default_sha],
            ),
            None,
            Some(&token),
            &[],
            GIT_TIMEOUT,
        )
        .await?;
        let fetched = self
            .git(
                &git_base_args_with(
                    Some(git_dir),
                    None,
                    &["rev-parse", "refs/tf/repair-prep-branch"],
                ),
                None,
                None,
                &[],
                30,
            )
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())?;
        if !sha.is_empty() && fetched != sha {
            return Err(Error::Refused(
                "The branch changed since you looked. Review it again".into(),
            ));
        }
        let merge_base = merge_base.to_string();
        let (clean, tree, conflict_files) = self
            .merge_tree_probe_with_base(git_dir, restored_sha, default_sha, Some(&merge_base))
            .await?;
        if clean {
            return Ok(ConflictPrep {
                clean: true,
                new_sha: String::new(),
                conflict_files: Vec::new(),
                default_changes: Vec::new(),
                default_sha: default_sha.to_string(),
                up_to_date: false,
            });
        }
        fs::create_dir_all(repo_dir)
            .map_err(|_| Error::Refused("Could not create the work tree directory".into()))?;
        clear_dir(repo_dir)?;
        remove_any(&repo_dir.join(".git"));
        self.git(
            &git_base_args_with(Some(git_dir), Some(repo_dir), &["read-tree", &tree]),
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
        let log = self
            .git(
                &git_base_args_with(
                    Some(git_dir),
                    None,
                    &["log", "--format=%h %s", &format!("{}..{}", merge_base, default_sha)],
                ),
                None,
                None,
                &[],
                30,
            )
            .await?;
        let default_changes: Vec<String> = String::from_utf8_lossy(&log)
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect();
        Ok(ConflictPrep {
            clean: false,
            new_sha: String::new(),
            conflict_files,
            default_changes,
            default_sha: default_sha.to_string(),
            up_to_date: false,
        })
    }

    async fn commit_conflict_worktree(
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
    async fn commit_conflict_worktree_guarded(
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

    async fn push_conflict_branch(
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

    pub async fn default_head(&self) -> Result<String, Error> {
        let token = self.installation_token().await?;
        let default = self.default_branch(&token).await?;
        let kind = *self.default_head_kind.lock().unwrap();
        let urls = [
            (
                1u8,
                self.api_url(&format!(
                    "repos/{}/{}/git/ref/heads/{}",
                    enc(&self.owner),
                    enc(&self.name),
                    enc(&default)
                )),
            ),
            (
                2u8,
                self.api_url(&format!(
                    "repos/{}/{}/branches/{}",
                    enc(&self.owner),
                    enc(&self.name),
                    enc(&default)
                )),
            ),
            (
                3u8,
                self.api_url(&format!(
                    "repos/{}/{}/commits/{}",
                    enc(&self.owner),
                    enc(&self.name),
                    enc(&default)
                )),
            ),
        ];
        let mut last_err = None;
        for (k, url) in urls {
            if kind != 0 && kind != k {
                continue;
            }
            match self.get_cached(&url, &token).await {
                Ok((value, _)) => {
                    let sha = if k == 1 {
                        value
                            .get("object")
                            .and_then(|o| o.get("sha"))
                            .and_then(as_str)
                            .or_else(|| value.get("sha").and_then(as_str))
                    } else if k == 2 {
                        value
                            .get("commit")
                            .and_then(|c| c.get("sha"))
                            .and_then(as_str)
                            .or_else(|| value.get("sha").and_then(as_str))
                    } else {
                        value.get("sha").and_then(as_str)
                    };
                    if let Some(sha) = sha {
                        if !sha.is_empty() {
                            *self.default_head_kind.lock().unwrap() = k;
                            return Ok(sha.to_string());
                        }
                    }
                    last_err = Some(Error::Invalid("GitHub did not return the default branch head".into()));
                }
                Err(Error::Api { status: 404, .. }) => continue,
                Err(e) => {
                    last_err = Some(e);
                    break;
                }
            }
        }
        Err(last_err.unwrap_or_else(|| Error::Invalid("GitHub did not return the default branch head".into())))
    }

    pub async fn own_login(&self) -> Result<String, Error> {
        let token = self.installation_token().await?;
        Ok(self.bot_identity(&token).await?.login)
    }

    pub async fn base_branch(&self) -> Result<String, Error> {
        let token = self.installation_token().await?;
        self.default_branch(&token).await
    }

    pub async fn head_by(&self, sha: &str) -> Result<String, Error> {
        if sha.is_empty() {
            return Ok(String::new());
        }
        let token = self.installation_token().await?;
        let bot = self.bot_identity(&token).await?;
        let url = self.api_url(&format!(
            "repos/{}/{}/commits/{}",
            enc(&self.owner),
            enc(&self.name),
            enc(sha)
        ));
        let value = match self.get_cached(&url, &token).await {
            Ok((value, _)) => value,
            Err(_) => return Ok(String::new()),
        };
        let mut fields: Vec<String> = Vec::new();
        if let Some(login) = value
            .get("author")
            .and_then(|a| a.get("login"))
            .and_then(as_str)
        {
            fields.push(login.to_string());
        }
        if let Some(commit_author) = value.get("commit").and_then(|c| c.get("author")) {
            if let Some(name) = commit_author.get("name").and_then(as_str) {
                fields.push(name.to_string());
            }
            if let Some(email) = commit_author.get("email").and_then(as_str) {
                fields.push(email.to_string());
            }
        }
        if fields.is_empty() {
            return Ok(String::new());
        }
        let login = bot.login.to_ascii_lowercase();
        let email = bot.email.to_ascii_lowercase();
        let ours = fields.iter().any(|f| {
            let low = f.to_ascii_lowercase();
            low == login
                || low == email
                || low.ends_with(&format!("+{login}@users.noreply.github.com"))
                || low == "tiny-factory[bot]"
        });
        Ok(if ours { "factory" } else { "other" }.to_string())
    }


    pub async fn prepare_conflict(
        &self,
        branch: &str,
        sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
    ) -> Result<ConflictPrep, Error> {
        Ok(self
            .prepare_conflict_inner(branch, sha, repo_dir, git_dir, true, false)
            .await?
            .0)
    }

    pub async fn prepare_conflict_with_ci(
        &self,
        branch: &str,
        sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
        auto_ci: bool,
    ) -> Result<(ConflictPrep, bool), Error> {
        self.prepare_conflict_inner(branch, sha, repo_dir, git_dir, true, auto_ci)
            .await
    }

    pub async fn prepare_update(
        &self,
        branch: &str,
        sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
    ) -> Result<ConflictPrep, Error> {
        Ok(self
            .prepare_conflict_inner(branch, sha, repo_dir, git_dir, false, false)
            .await?
            .0)
    }

    pub async fn probe_update(
        &self,
        branch: &str,
        sha: &str,
        _repo_dir: &Path,
        git_dir: &Path,
    ) -> Result<ConflictPrep, Error> {
        validate_branch(self, branch).await?;
        let token = self.installation_token().await?;
        let default = self.default_branch(&token).await?;
        if branch == default {
            return Err(Error::Refused("Refusing to update the default branch".into()));
        }
        self.setup_git_remote(git_dir).await?;
        let branch_ref = format!("refs/heads/{}", branch);
        let default_ref = format!("refs/heads/{}", default);
        let local_branch = "refs/tf/probe-branch";
        let local_default = "refs/tf/probe-default";
        let spec_branch = format!("+{}:{}", branch_ref, local_branch);
        let spec_default = format!("+{}:{}", default_ref, local_default);
        self.git(
            &git_base_args_with(
                Some(git_dir),
                None,
                &["fetch", "--no-tags", "origin", &spec_branch, &spec_default],
            ),
            None,
            Some(&token),
            &[],
            GIT_TIMEOUT,
        )
        .await?;
        let fetched = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["rev-parse", local_branch]),
                None,
                None,
                &[],
                30,
            )
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())?;
        if fetched != sha {
            return Err(Error::Refused(
                "The branch changed since you looked. Review it again".into(),
            ));
        }
        let default_sha = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["rev-parse", local_default]),
                None,
                None,
                &[],
                30,
            )
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())?;
        let ancestor = self
            .git_run(
                &git_base_args_with(
                    Some(git_dir),
                    None,
                    &["merge-base", "--is-ancestor", &default_sha, sha],
                ),
                None,
                None,
                &[],
                30,
            )
            .await?;
        if ancestor.status.success() {
            return Ok(ConflictPrep {
                clean: true,
                new_sha: sha.to_string(),
                conflict_files: Vec::new(),
                default_changes: Vec::new(),
                default_sha,
                up_to_date: true,
            });
        }
        let out = self
            .git_run(
                &git_base_args_with(
                    Some(git_dir),
                    None,
                    &[
                        "merge-tree",
                        "--write-tree",
                        "--name-only",
                        "-z",
                        sha,
                        &default_sha,
                    ],
                ),
                None,
                None,
                &[],
                60,
            )
            .await?;
        if out.status.success() {
            return Ok(ConflictPrep {
                clean: true,
                new_sha: String::new(),
                conflict_files: Vec::new(),
                default_changes: Vec::new(),
                default_sha,
                up_to_date: false,
            });
        }
        if out.status.code() != Some(1) {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let line = stderr.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("merge failed");
            return Err(Error::Refused(format!("Could not merge the default branch: {}", line)));
        }
        let raw = String::from_utf8_lossy(&out.stdout);
        let mut conflict_files = Vec::new();
        for (i, part) in raw.split('\0').enumerate() {
            if i == 0 {
                continue;
            }
            if part.is_empty() {
                break;
            }
            conflict_files.push(part.to_string());
        }
        Ok(ConflictPrep {
            clean: false,
            new_sha: String::new(),
            conflict_files,
            default_changes: Vec::new(),
            default_sha,
            up_to_date: false,
        })
    }

    async fn prepare_conflict_inner(
        &self,
        branch: &str,
        sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
        push_clean: bool,
        auto_ci: bool,
    ) -> Result<(ConflictPrep, bool), Error> {
        validate_branch(self, branch).await?;
        let token = self.installation_token().await?;
        let _bot = self.bot_identity(&token).await?;
        let default = self.default_branch(&token).await?;
        fs::create_dir_all(repo_dir)
            .map_err(|_| Error::Refused("Could not create the work tree directory".into()))?;
        fs::create_dir_all(git_dir)
            .map_err(|_| Error::Refused("Could not create the git directory".into()))?;
        if !git_dir.join("HEAD").exists() {
            let mut args = git_base_args_with(None, None, &["init", "--bare"]);
            args.push(git_dir.as_os_str().to_os_string());
            self.git(&args, None, None, &[], 30).await?;
        }
        let remote = self.remote_url();
        let _ = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["remote", "remove", "origin"]),
                None,
                None,
                &[],
                30,
            )
            .await;
        let mut add = git_base_args_with(Some(git_dir), None, &["remote", "add", "origin"]);
        add.push(remote.into());
        self.git(&add, None, None, &[], 30).await?;
        let current = self.remote_branch_sha(git_dir, &token, branch).await?;
        if current != sha {
            return Err(Error::Refused(
                "The branch changed since you looked. Review it again".into(),
            ));
        }
        let refspec = format!("refs/heads/{}", branch);
        self.git(
            &git_base_args_with(Some(git_dir), None, &["fetch", "--no-tags", "origin", &refspec]),
            None,
            Some(&token),
            &[],
            GIT_TIMEOUT,
        )
        .await?;
        let fetched = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["rev-parse", "FETCH_HEAD"]),
                None,
                None,
                &[],
                30,
            )
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())?;
        if fetched != sha {
            return Err(Error::Refused(
                "The branch changed since you looked. Review it again".into(),
            ));
        }
        let default_ref = format!("refs/heads/{}", default);
        self.git(
            &git_base_args_with(Some(git_dir), None, &["fetch", "--no-tags", "origin", &default_ref]),
            None,
            Some(&token),
            &[],
            GIT_TIMEOUT,
        )
        .await?;
        let default_sha = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["rev-parse", "FETCH_HEAD"]),
                None,
                None,
                &[],
                30,
            )
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())?;
        let ancestor = self
            .git_run(
                &git_base_args_with(
                    Some(git_dir),
                    None,
                    &["merge-base", "--is-ancestor", &default_sha, sha],
                ),
                None,
                None,
                &[],
                30,
            )
            .await?;
        if ancestor.status.success() {
            return Ok((
                ConflictPrep {
                    clean: true,
                    new_sha: sha.to_string(),
                    conflict_files: Vec::new(),
                    default_changes: Vec::new(),
                    default_sha,
                    up_to_date: true,
                },
                false,
            ));
        }
        self.git(
            &git_base_args_with(Some(git_dir), None, &["update-ref", &refspec, sha]),
            None,
            None,
            &[],
            30,
        )
        .await?;
        self.git(
            &git_base_args_with(Some(git_dir), None, &["symbolic-ref", "HEAD", &refspec]),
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
        let merge_base = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["merge-base", sha, &default_sha]),
                None,
                None,
                &[],
                30,
            )
            .await
            .map(|o| String::from_utf8_lossy(&o).trim().to_string())
            .unwrap_or_else(|_| sha.to_string());
        let log = self
            .git(
                &git_base_args_with(
                    Some(git_dir),
                    None,
                    &["log", "--format=%h %s", &format!("{merge_base}..{default_sha}")],
                ),
                None,
                None,
                &[],
                30,
            )
            .await?;
        let default_changes: Vec<String> = String::from_utf8_lossy(&log)
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect();
        let merge_out = self
            .git_run(
                &git_base_args_with(
                    Some(git_dir),
                    Some(repo_dir),
                    &[
                        "merge",
                        "--no-commit",
                        "--no-ff",
                        "-m",
                        "Merge default branch",
                        &default_sha,
                    ],
                ),
                None,
                None,
                &[
                    ("GIT_MERGE_AUTOEDIT", "no"),
                    ("GIT_AUTHOR_NAME", _bot.login.as_str()),
                    ("GIT_AUTHOR_EMAIL", _bot.email.as_str()),
                    ("GIT_COMMITTER_NAME", _bot.login.as_str()),
                    ("GIT_COMMITTER_EMAIL", _bot.email.as_str()),
                ],
                60,
            )
            .await?;
        if merge_out.status.success() {
            if !push_clean {
                return Ok((
                    ConflictPrep {
                        clean: true,
                        new_sha: String::new(),
                        conflict_files: Vec::new(),
                        default_changes,
                        default_sha,
                        up_to_date: false,
                    },
                    false,
                ));
            }
            let bot = _bot;
            let (new_sha, skipped) = self
                .commit_conflict_worktree(
                    repo_dir,
                    git_dir,
                    sha,
                    &[sha, &default_sha],
                    &format!("Merge {} into {}", default, branch),
                    &bot,
                    auto_ci,
                )
                .await?;
            self.push_conflict_branch(git_dir, &token, branch, sha, &new_sha).await?;
            let _ = self
                .git(
                    &git_base_args_with(Some(git_dir), None, &["update-ref", &refspec, &new_sha]),
                    None,
                    None,
                    &[],
                    30,
                )
                .await;
            return Ok((
                ConflictPrep {
                    clean: true,
                    new_sha,
                    conflict_files: Vec::new(),
                    default_changes,
                    default_sha,
                    up_to_date: false,
                },
                skipped,
            ));
        }
        let files_out = self
            .git(
                &git_base_args_with(
                    Some(git_dir),
                    Some(repo_dir),
                    &["diff", "--name-only", "--diff-filter=U"],
                ),
                None,
                None,
                &[],
                30,
            )
            .await
            .unwrap_or_default();
        let conflict_files: Vec<String> = String::from_utf8_lossy(&files_out)
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect();
        if conflict_files.is_empty() {
            let stderr = String::from_utf8_lossy(&merge_out.stderr);
            let line = stderr.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("merge failed");
            return Err(Error::Refused(format!("Could not merge the default branch: {}", line)));
        }
        Ok((
            ConflictPrep {
                clean: false,
                new_sha: String::new(),
                conflict_files,
                default_changes,
                default_sha,
                up_to_date: false,
            },
            false,
        ))
    }

    pub async fn finish_conflict(
        &self,
        branch: &str,
        sha: &str,
        message: &str,
        repo_dir: &Path,
        git_dir: &Path,
    ) -> Result<ConflictFinish, Error> {
        Ok(self
            .finish_conflict_with_ci(branch, sha, message, repo_dir, git_dir, false)
            .await?
            .0)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn finish_repair_conflict_ci(
        &self,
        branch: &str,
        head_sha: &str,
        restored_sha: &str,
        default_sha: &str,
        merge_base: &str,
        message: &str,
        repo_dir: &Path,
        git_dir: &Path,
        auto_ci: bool,
    ) -> Result<(ConflictFinish, bool), Error> {
        validate_branch(self, branch).await?;
        let token = self.installation_token().await?;
        let bot = self.bot_identity(&token).await?;
        let markers = find_conflict_markers(repo_dir)?;
        if !markers.is_empty() {
            return Err(Error::Refused(format!(
                "Conflict markers are still left in {}",
                markers.join(", ")
            )));
        }
        let (new_sha, skipped) = self
            .commit_conflict_worktree_guarded(
                repo_dir,
                git_dir,
                head_sha,
                restored_sha,
                default_sha,
                Some(merge_base),
                &[head_sha, default_sha],
                message,
                &bot,
                auto_ci,
            )
            .await?;
        self.push_conflict_branch(git_dir, &token, branch, head_sha, &new_sha)
            .await?;
        let refspec = format!("refs/heads/{}", branch);
        let _ = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["update-ref", &refspec, &new_sha]),
                None,
                None,
                &[],
                30,
            )
            .await;
        Ok((
            ConflictFinish {
                new_sha,
                default_sha: default_sha.to_string(),
                up_to_date: false,
            },
            skipped,
        ))
    }

    pub async fn finish_conflict_with_ci(
        &self,
        branch: &str,
        sha: &str,
        message: &str,
        repo_dir: &Path,
        git_dir: &Path,
        auto_ci: bool,
    ) -> Result<(ConflictFinish, bool), Error> {
        validate_branch(self, branch).await?;
        let token = self.installation_token().await?;
        let bot = self.bot_identity(&token).await?;
        let markers = find_conflict_markers(repo_dir)?;
        if !markers.is_empty() {
            return Err(Error::Refused(format!(
                "Conflict markers are still left in {}",
                markers.join(", ")
            )));
        }
        let merge_head = fs::read_to_string(git_dir.join("MERGE_HEAD"))
            .ok()
            .and_then(|s| s.lines().map(str::trim).find(|l| !l.is_empty()).map(String::from))
            .unwrap_or_default();
        if merge_head.is_empty() {
            self.setup_git_remote(git_dir).await?;
            let current_head = self.remote_branch_sha(git_dir, &token, branch).await?;
            if current_head.is_empty() {
                return Err(Error::Refused(
                    "The pull request branch could not be read".into(),
                ));
            }
            let (prep, skipped) = self
                .prepare_conflict_inner(branch, &current_head, repo_dir, git_dir, true, auto_ci)
                .await?;
            if prep.clean {
                return Ok((
                    ConflictFinish {
                        new_sha: prep.new_sha,
                        default_sha: prep.default_sha,
                        up_to_date: prep.up_to_date,
                    },
                    skipped,
                ));
            }
            return Err(Error::Refused(
                "The branch or default branch moved; the conflict was redone from the new heads".into(),
            ));
        }
        let (new_sha, skipped) = self
            .commit_conflict_worktree(
                repo_dir,
                git_dir,
                sha,
                &[sha, &merge_head],
                message,
                &bot,
                auto_ci,
            )
            .await?;
        self.push_conflict_branch(git_dir, &token, branch, sha, &new_sha).await?;
        let refspec = format!("refs/heads/{}", branch);
        let _ = self
            .git(
                &git_base_args_with(Some(git_dir), None, &["update-ref", &refspec, &new_sha]),
                None,
                None,
                &[],
                30,
            )
            .await;
        Ok((
            ConflictFinish {
                new_sha,
                default_sha: merge_head,
                up_to_date: false,
            },
            skipped,
        ))
    }

    async fn setup_git_remote(&self, git_dir: &Path) -> Result<(), Error> {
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

    async fn fetch_ref_head(&self, git_dir: &Path, token: &str, refspec: &str) -> Result<String, Error> {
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

    async fn checkout_tree_at(&self, repo_dir: &Path, git_dir: &Path, refspec: &str, sha: &str) -> Result<(), Error> {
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

    fn is_moved_branch_error(err: &Error) -> bool {
        let low = err.to_string().to_ascii_lowercase();
        low.contains("branch changed")
            || low.contains("non-fast-forward")
            || low.contains("fetch first")
            || low.contains("rejected")
            || low.contains("failed to push")
    }

    pub async fn merge_default_into_branch(
        &self,
        branch: &str,
        expected_sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
    ) -> Result<UpdateMerge, Error> {
        Ok(self
            .merge_default_into_branch_with_ci(branch, expected_sha, repo_dir, git_dir, false)
            .await?
            .0)
    }

    pub async fn merge_default_into_branch_with_ci(
        &self,
        branch: &str,
        _expected_sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
        auto_ci: bool,
    ) -> Result<(UpdateMerge, bool), Error> {
        validate_branch(self, branch).await?;
        let token = self.installation_token().await?;
        let bot = self.bot_identity(&token).await?;
        let default = self.default_branch(&token).await?;
        if branch == default {
            return Err(Error::Refused("Refusing to update the default branch".into()));
        }
        let refspec = format!("refs/heads/{}", branch);
        let default_ref = format!("refs/heads/{}", default);
        for _ in 0..4 {
            self.setup_git_remote(git_dir).await?;
            let default_sha = self.fetch_ref_head(git_dir, &token, &default_ref).await?;
            let branch_sha = self.fetch_ref_head(git_dir, &token, &refspec).await?;
            self.checkout_tree_at(repo_dir, git_dir, &refspec, &branch_sha).await?;
            let ancestor = self
                .git_run(
                    &git_base_args_with(
                        Some(git_dir),
                        None,
                        &["merge-base", "--is-ancestor", &default_sha, &branch_sha],
                    ),
                    None,
                    None,
                    &[],
                    30,
                )
                .await?;
            if ancestor.status.success() {
                return Ok((
                    UpdateMerge {
                        clean: true,
                        head_sha: branch_sha.clone(),
                        new_sha: branch_sha,
                        conflict_files: Vec::new(),
                        default_changes: Vec::new(),
                        default_sha,
                    },
                    false,
                ));
            }
            let merge_base = self
                .git(
                    &git_base_args_with(Some(git_dir), None, &["merge-base", &branch_sha, &default_sha]),
                    None,
                    None,
                    &[],
                    30,
                )
                .await
                .map(|o| String::from_utf8_lossy(&o).trim().to_string())
                .unwrap_or_else(|_| branch_sha.clone());
            let log = self
                .git(
                    &git_base_args_with(
                        Some(git_dir),
                        None,
                        &["log", "--format=%h %s", &format!("{merge_base}..{default_sha}")],
                    ),
                    None,
                    None,
                    &[],
                    30,
                )
                .await?;
            let default_changes: Vec<String> = String::from_utf8_lossy(&log)
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(String::from)
                .collect();
            let merge_out = self
                .git_run(
                    &git_base_args_with(
                        Some(git_dir),
                        Some(repo_dir),
                        &["merge", "--no-commit", "--no-ff", "-m", "Merge default branch", &default_sha],
                    ),
                    None,
                    None,
                    &[
                        ("GIT_MERGE_AUTOEDIT", "no"),
                        ("GIT_AUTHOR_NAME", bot.login.as_str()),
                        ("GIT_AUTHOR_EMAIL", bot.email.as_str()),
                        ("GIT_COMMITTER_NAME", bot.login.as_str()),
                        ("GIT_COMMITTER_EMAIL", bot.email.as_str()),
                    ],
                    60,
                )
                .await?;
            if merge_out.status.success() {
                let message = format!("Merge {} into {}", default, branch);
                let (new_sha, skipped) = self
                    .commit_conflict_worktree(
                        repo_dir,
                        git_dir,
                        &branch_sha,
                        &[&branch_sha, &default_sha],
                        &message,
                        &bot,
                        auto_ci,
                    )
                    .await?;
                match self.push_conflict_branch(git_dir, &token, branch, &branch_sha, &new_sha).await {
                    Ok(()) => {
                        let _ = self
                            .git(
                                &git_base_args_with(Some(git_dir), None, &["update-ref", &refspec, &new_sha]),
                                None,
                                None,
                                &[],
                                30,
                            )
                            .await;
                        return Ok((
                            UpdateMerge {
                                clean: true,
                                head_sha: branch_sha,
                                new_sha,
                                conflict_files: Vec::new(),
                                default_changes,
                                default_sha,
                            },
                            skipped,
                        ));
                    }
                    Err(e) if Self::is_moved_branch_error(&e) => continue,
                    Err(e) => return Err(e),
                }
            }
            let files_out = self
                .git(
                    &git_base_args_with(
                        Some(git_dir),
                        Some(repo_dir),
                        &["diff", "--name-only", "--diff-filter=U"],
                    ),
                    None,
                    None,
                    &[],
                    30,
                )
                .await
                .unwrap_or_default();
            let conflict_files: Vec<String> = String::from_utf8_lossy(&files_out)
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(String::from)
                .collect();
            if !conflict_files.is_empty() {
                return Ok((
                    UpdateMerge {
                        clean: false,
                        head_sha: branch_sha,
                        new_sha: String::new(),
                        conflict_files,
                        default_changes,
                        default_sha,
                    },
                    false,
                ));
            }
            let stderr = String::from_utf8_lossy(&merge_out.stderr);
            let line = stderr.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("merge failed");
            return Err(Error::Refused(format!("Could not merge the default branch: {}", line)));
        }
        Err(Error::Refused("The branch changed while it was being updated".into()))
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
        Ok(())
    }

    async fn hash_object(&self, git_dir: &Path, content: &[u8]) -> Result<String, Error> {
        let args = git_base_args_with(Some(git_dir), None, &["hash-object", "-w", "--no-filters", "--stdin"]);
        let out = self.git(&args, Some(content), None, &[], 30).await?;
        Ok(String::from_utf8_lossy(&out).trim().to_string())
    }

    async fn base_gitignored(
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

    async fn git(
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

    async fn git_run(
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

struct TempGuard(PathBuf);

impl Drop for TempGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn git_base_args_with(
    git_dir: Option<&Path>,
    work_tree: Option<&Path>,
    rest: &[&str],
) -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();
    if let Some(git_dir) = git_dir {
        args.push("--git-dir".into());
        args.push(git_dir.as_os_str().to_os_string());
    }
    if let Some(work_tree) = work_tree {
        args.push("--work-tree".into());
        args.push(work_tree.as_os_str().to_os_string());
    }
    for (key, value) in [
        ("core.hooksPath", "/dev/null"),
        ("core.fsmonitor", "false"),
        ("core.attributesFile", "/dev/null"),
        ("core.autocrlf", "false"),
    ] {
        args.push("-c".into());
        args.push(format!("{}={}", key, value).into());
    }
    for arg in rest {
        args.push((*arg).into());
    }
    args
}

async fn validate_branch(gh: &GitHub, branch: &str) -> Result<(), Error> {
    if branch.is_empty() || branch.starts_with('-') {
        return Err(Error::Refused("The branch name is not valid".into()));
    }
    let refname = format!("refs/heads/{}", branch);
    let args = git_base_args_with(None, None, &["check-ref-format", &refname]);
    gh.git(&args, None, None, &[], 30)
        .await
        .map_err(|_| Error::Refused("The branch name is not valid".into()))?;
    Ok(())
}

fn tail_chars(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        s.to_string()
    } else {
        chars[chars.len() - max..].iter().collect()
    }
}

fn redact_ci_log(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let mut line = line.to_string();
        let lower = line.to_ascii_lowercase();
        for key in ["token", "secret", "password", "api_key", "apikey", "authorization"] {
            let mut search = 0usize;
            while let Some(pos) = lower[search..].find(key) {
                let idx = search + pos;
                let after = idx + key.len();
                let rest = line[after..].trim_start();
                let sep_len = line[after..].len() - rest.len();
                if rest.starts_with('=') || rest.starts_with(':') {
                    let val_start = after + sep_len + 1;
                    let val_rest = line[val_start..].trim_start();
                    let ws = line[val_start..].len() - val_rest.len();
                    let start = val_start + ws;
                    let end = line[start..]
                        .find(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == ',')
                        .map(|i| start + i)
                        .unwrap_or(line.len());
                    if end > start {
                        line.replace_range(start..end, "[redacted]");
                    }
                }
                search = (idx + key.len()).min(line.len());
                if search >= line.len() {
                    break;
                }
            }
        }
        // redact common token shapes
        for prefix in ["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_"] {
            while let Some(pos) = line.find(prefix) {
                let end = line[pos..]
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .map(|i| pos + i)
                    .unwrap_or(line.len());
                line.replace_range(pos..end, "[redacted]");
            }
        }
        if let Some(pos) = line.find("Bearer ") {
            let start = pos + "Bearer ".len();
            let end = line[start..]
                .find(|c: char| c.is_whitespace() || c == '"' || c == '\'')
                .map(|i| start + i)
                .unwrap_or(line.len());
            if end > start {
                line.replace_range(start..end, "[redacted]");
            }
        }
        out.push_str(&line);
        out.push('\n');
    }
    out
}

fn touches_ci_config(path: &str) -> bool {
    path.starts_with(".github/")
        || path.starts_with(".circleci/")
        || path.starts_with(".buildkite/")
        || path.starts_with(".gitlab/")
        || path.starts_with(".woodpecker")
        || matches!(
            path,
            ".gitlab-ci.yml"
                | ".travis.yml"
                | "azure-pipelines.yml"
                | "appveyor.yml"
                | "Jenkinsfile"
                | "bitbucket-pipelines.yml"
                | ".drone.yml"
                | "cloudbuild.yaml"
                | "cloudbuild.yml"
        )
}

fn apply_skip_ci(message: &str, skip: bool) -> String {
    if skip {
        ensure_skip_ci(message)
    } else {
        let trimmed = message.trim_end();
        if trimmed.is_empty() {
            "Update\n".to_string()
        } else {
            format!("{trimmed}\n")
        }
    }
}

fn entries_touch_ci(
    base: &HashMap<String, (String, String)>,
    new: &HashMap<String, (String, String)>,
) -> bool {
    let mut paths: HashSet<&String> = base.keys().collect();
    paths.extend(new.keys());
    paths
        .into_iter()
        .any(|p| base.get(p) != new.get(p) && touches_ci_config(p))
}

fn ensure_skip_ci(message: &str) -> String {
    let trimmed = message.trim_end();
    let has_last = trimmed
        .lines()
        .last()
        .map(|l| l.trim() == "[skip ci]")
        .unwrap_or(false);
    if trimmed.is_empty() {
        "[skip ci]\n".to_string()
    } else if has_last {
        format!("{}\n", trimmed)
    } else {
        format!("{}\n\n[skip ci]\n", trimmed)
    }
}

fn parse_ls_tree(bytes: &[u8]) -> Result<HashMap<String, (String, String)>, Error> {
    let mut map = HashMap::new();
    for chunk in bytes.split(|b| *b == 0) {
        if chunk.is_empty() {
            continue;
        }
        let tab = chunk
            .iter()
            .position(|b| *b == b'\t')
            .ok_or_else(|| Error::Git("Could not parse the base tree".into()))?;
        let left = std::str::from_utf8(&chunk[..tab])
            .map_err(|_| Error::Git("Could not parse the base tree".into()))?;
        let path = std::str::from_utf8(&chunk[tab + 1..])
            .map_err(|_| Error::Refused("A tracked file name is not valid UTF-8".into()))?
            .to_string();
        let mut parts = left.split_whitespace();
        let mode = parts.next().unwrap_or("").to_string();
        let _kind = parts.next();
        let sha = parts.next().unwrap_or("").to_string();
        map.insert(path, (mode, sha));
    }
    Ok(map)
}

fn is_generated_path(path: &str) -> bool {
    for comp in path.split('/') {
        if matches!(
            comp,
            "__pycache__"
                | ".pytest_cache"
                | ".mypy_cache"
                | ".ruff_cache"
                | "node_modules"
                | ".venv"
        ) || comp.ends_with(".egg-info")
        {
            return true;
        }
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    name.ends_with(".pyc")
        || name.ends_with(".pyo")
        || name == ".coverage"
        || name == ".DS_Store"
}

fn remove_any(path: &Path) {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.is_dir() && !meta.file_type().is_symlink() {
            let _ = fs::remove_dir_all(path);
        } else {
            let _ = fs::remove_file(path);
        }
    }
}

/// Merges are committed with plumbing, which leaves these behind and makes the next merge refuse to start.
fn clear_merge_state(git_dir: &Path) {
    for name in ["MERGE_HEAD", "MERGE_MODE", "MERGE_MSG", "AUTO_MERGE"] {
        remove_any(&git_dir.join(name));
    }
}

fn clear_dir(dir: &Path) -> Result<(), Error> {
    let rd = fs::read_dir(dir)
        .map_err(|_| Error::Refused("Could not read the work tree directory".into()))?;
    for entry in rd.flatten() {
        remove_any(&entry.path());
    }
    Ok(())
}

fn clean_untrusted(root: &Path, dir: &Path) -> Result<(), Error> {
    let rd = fs::read_dir(dir)
        .map_err(|_| Error::Refused("Could not read the work tree directory".into()))?;
    for entry in rd {
        let entry = entry.map_err(|_| Error::Refused("Could not read the work tree directory".into()))?;
        let path = entry.path();
        let name = entry.file_name();
        let meta = fs::symlink_metadata(&path)
            .map_err(|_| Error::Refused("Could not inspect a work tree entry".into()))?;
        if name == ".git" {
            remove_any(&path);
            continue;
        }
        if meta.file_type().is_symlink() {
            check_symlink_inside(root, dir, &path)?;
            continue;
        }
        if meta.is_dir() {
            clean_untrusted(root, &path)?;
        }
    }
    Ok(())
}

fn check_symlink_inside(root: &Path, dir: &Path, path: &Path) -> Result<(), Error> {
    let target = fs::read_link(path)
        .map_err(|_| Error::Refused("Could not read a symlink in the work tree".into()))?;
    if target.is_absolute() {
        return Err(Error::Refused("A symlink points outside the repository".into()));
    }
    let rel_dir = dir.strip_prefix(root).unwrap_or(Path::new(""));
    let mut depth: i32 = rel_dir
        .components()
        .filter(|c| matches!(c, Component::Normal(_)))
        .count() as i32;
    for comp in target.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                depth -= 1;
                if depth < 0 {
                    return Err(Error::Refused("A symlink points outside the repository".into()));
                }
            }
            Component::Normal(_) => depth += 1,
            Component::RootDir | Component::Prefix(_) => {
                return Err(Error::Refused("A symlink points outside the repository".into()));
            }
        }
    }
    Ok(())
}

fn collect_files(root: &Path) -> Result<Vec<(String, String, Vec<u8>)>, Error> {
    let mut out = Vec::new();
    collect_files_inner(root, root, &mut out)?;
    Ok(out)
}

fn collect_files_inner(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(String, String, Vec<u8>)>,
) -> Result<(), Error> {
    let rd = fs::read_dir(dir)
        .map_err(|_| Error::Refused("Could not read the work tree directory".into()))?;
    for entry in rd {
        let entry = entry.map_err(|_| Error::Refused("Could not read the work tree directory".into()))?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)
            .map_err(|_| Error::Refused("Could not inspect a work tree entry".into()))?;
        let rel = path
            .strip_prefix(root)
            .map_err(|_| Error::Refused("Could not resolve a work tree path".into()))?;
        let rel_str = rel
            .to_str()
            .ok_or_else(|| Error::Refused("A file name in the work tree is not valid UTF-8".into()))?
            .replace('\\', "/");
        if meta.file_type().is_symlink() {
            check_symlink_inside(root, dir, &path)?;
            let target = fs::read_link(&path)
                .map_err(|_| Error::Refused("Could not read a symlink in the work tree".into()))?;
            #[cfg(unix)]
            let bytes = {
                use std::os::unix::ffi::OsStrExt;
                target.as_os_str().as_bytes().to_vec()
            };
            #[cfg(not(unix))]
            let bytes = target.to_string_lossy().as_bytes().to_vec();
            out.push((rel_str, "120000".to_string(), bytes));
        } else if meta.is_dir() {
            collect_files_inner(root, &path, out)?;
        } else if meta.is_file() {
            if meta.len() > MAX_FILE_SIZE {
                return Err(Error::Refused("A file in the work tree is too large".into()));
            }
            let file = open_nofollow(&path)?;
            let mut bytes = Vec::new();
            use std::io::Read;
            (&file)
                .read_to_end(&mut bytes)
                .map_err(|_| Error::Refused("Could not read a file in the work tree".into()))?;
            if bytes.len() as u64 > MAX_FILE_SIZE {
                return Err(Error::Refused("A file in the work tree is too large".into()));
            }
            #[cfg(unix)]
            let mode = {
                use std::os::unix::fs::PermissionsExt;
                if meta.permissions().mode() & 0o111 != 0 { "100755" } else { "100644" }
            };
            #[cfg(not(unix))]
            let mode = "100644";
            out.push((rel_str, mode.to_string(), bytes));
        }
    }
    Ok(())
}

fn open_nofollow(path: &Path) -> Result<fs::File, Error> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
            .map_err(|_| Error::Refused("Could not open a file in the work tree".into()))
    }
    #[cfg(not(unix))]
    {
        fs::File::open(path).map_err(|_| Error::Refused("Could not open a file in the work tree".into()))
    }
}

fn parse_comment(value: &Value) -> Comment {
    let login = value
        .get("user")
        .and_then(|u| u.get("login"))
        .and_then(as_str)
        .unwrap_or("")
        .to_string();
    let user_type = value
        .get("user")
        .and_then(|u| u.get("type"))
        .and_then(as_str)
        .unwrap_or("");
    let is_bot = user_type.eq_ignore_ascii_case("bot") || login.ends_with("[bot]");
    Comment {
        id: value.get("id").and_then(as_u64).unwrap_or(0),
        author: login,
        is_bot,
        body: value.get("body").and_then(as_str).unwrap_or("").to_string(),
        created_at: value
            .get("created_at")
            .and_then(as_str)
            .map(parse_rfc3339)
            .unwrap_or(0),
        url: value
            .get("html_url")
            .and_then(as_str)
            .or_else(|| value.get("url").and_then(as_str))
            .unwrap_or("")
            .to_string(),
    }
}

fn strip_skip_ci(s: &str) -> String {
    s.replace("[skip ci]", "")
        .replace("[skip-ci]", "")
        .replace("[skip_ci]", "")
        .trim()
        .to_string()
}

fn map_merge_error(err: Error, pr: Option<&Pr>) -> Result<MergeOutcome, Error> {
    if let Error::Api { status, message } = &err {
        let low = message.to_ascii_lowercase();
        if low.contains("already merged") {
            return Ok(MergeOutcome::AlreadyMerged);
        }
        if low.contains("conflict") {
            return Err(Error::Refused(
                "The pull request has conflicts that must be resolved".into(),
            ));
        }
        if (low.contains("required") && (low.contains("check") || low.contains("status") || low.contains("review")))
            || low.contains("protected branch")
            || low.contains("blocked")
            || low.contains("review is required")
        {
            return Err(Error::Refused(
                "A required check or review is still needed".into(),
            ));
        }
        if *status == 409
            || low.contains("head branch was modified")
            || low.contains("head sha")
            || low.contains("sha does not match")
            || low.contains("expected head")
        {
            return Err(Error::Refused(
                "The branch changed since you looked. Review it again".into(),
            ));
        }
        if *status == 403
            && (low.contains("permission")
                || low.contains("not accessible by integration")
                || low.contains("forbidden"))
        {
            return Err(Error::Refused(
                "The bot does not have permission to merge this pull request".into(),
            ));
        }
        return Err(Error::Refused(message.clone()));
    }
    if let Some(pr) = pr {
        match pr.merge_state.as_str() {
            "dirty" => {
                return Err(Error::Refused(
                    "The pull request has conflicts that must be resolved".into(),
                ))
            }
            "blocked" => {
                return Err(Error::Refused(
                    "A required check or review is still needed".into(),
                ))
            }
            "behind" => {
                return Err(Error::Refused(
                    "The branch is behind the default branch and must be updated".into(),
                ))
            }
            _ => {}
        }
    }
    match err {
        Error::Api { status, message } => Err(Error::Refused(format!(
            "GitHub refused to merge this pull request ({}): {}",
            status,
            trim_sentence(&message)
        ))),
        other => Err(other),
    }
}

fn find_conflict_markers(root: &Path) -> Result<Vec<String>, Error> {
    let mut out = Vec::new();
    let files = collect_files(root)?;
    for (path, _, content) in files {
        if content.contains(&0) {
            continue;
        }
        let text = String::from_utf8_lossy(&content);
        let has = text.lines().any(|line| {
            let t = line.trim_start();
            t.starts_with("<<<<<<< ") || t.starts_with(">>>>>>> ") || t == "======="
        });
        if has {
            out.push(path);
        }
    }
    out.sort();
    Ok(out)
}

fn parse_pr(value: &Value) -> Pr {
    let merged = value.get("merged").and_then(as_bool) == Some(true)
        || value.get("merged_at").map(|v| !v.is_null()).unwrap_or(false);
    let state = if merged {
        PrState::Merged
    } else if value.get("state").and_then(as_str) == Some("open") {
        PrState::Open
    } else {
        PrState::Closed
    };
    Pr {
        number: value.get("number").and_then(as_u64).unwrap_or(0),
        url: value
            .get("html_url")
            .and_then(as_str)
            .or_else(|| value.get("url").and_then(as_str))
            .unwrap_or("")
            .to_string(),
        state,
        head_sha: value
            .get("head")
            .and_then(|h| h.get("sha"))
            .and_then(as_str)
            .unwrap_or("")
            .to_string(),
        mergeable: value.get("mergeable").and_then(as_bool),
        merge_state: value
            .get("mergeable_state")
            .and_then(as_str)
            .unwrap_or("")
            .to_string(),
        base_ref: value
            .get("base")
            .and_then(|b| b.get("ref"))
            .and_then(as_str)
            .unwrap_or("")
            .to_string(),
        head_ref: value
            .get("head")
            .and_then(|h| h.get("ref"))
            .and_then(as_str)
            .unwrap_or("")
            .to_string(),
        additions: value.get("additions").and_then(as_u64).map(|v| v as i64),
        deletions: value.get("deletions").and_then(as_u64).map(|v| v as i64),
    }
}

fn as_str(value: &Value) -> Option<&str> {
    value.as_str()
}

fn as_u64(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str().and_then(|s| s.parse().ok()))
}

fn as_bool(value: &Value) -> Option<bool> {
    value.as_bool()
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn parse_rfc3339(s: &str) -> i64 {
    let s = s.trim();
    if s.len() < 19 {
        return 0;
    }
    let year: i64 = match s.get(0..4).and_then(|v| v.parse().ok()) {
        Some(v) => v,
        None => return 0,
    };
    let month: i64 = match s.get(5..7).and_then(|v| v.parse().ok()) {
        Some(v) => v,
        None => return 0,
    };
    let day: i64 = match s.get(8..10).and_then(|v| v.parse().ok()) {
        Some(v) => v,
        None => return 0,
    };
    let hour: i64 = match s.get(11..13).and_then(|v| v.parse().ok()) {
        Some(v) => v,
        None => return 0,
    };
    let minute: i64 = match s.get(14..16).and_then(|v| v.parse().ok()) {
        Some(v) => v,
        None => return 0,
    };
    let second: i64 = match s.get(17..19).and_then(|v| v.parse().ok()) {
        Some(v) => v,
        None => return 0,
    };
    let rest = &s[19..];
    let mut offset = 0i64;
    for (i, ch) in rest.char_indices() {
        if ch == '+' || ch == '-' {
            let sign = if ch == '+' { 1 } else { -1 };
            let tz = &rest[i + 1..];
            let oh: i64 = tz.get(0..2).and_then(|v| v.parse().ok()).unwrap_or(0);
            let om: i64 = tz.get(3..5).and_then(|v| v.parse().ok()).unwrap_or(0);
            offset = sign * (oh * 3600 + om * 60);
            break;
        }
    }
    days_from_civil(year, month, day) * 86400 + hour * 3600 + minute * 60 + second - offset
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn next_link(header: &str) -> Option<String> {
    for part in header.split(',') {
        if part.contains("rel=\"next\"") || part.contains("rel=next") {
            let start = part.find('<')?;
            let rest = &part[start + 1..];
            let end = rest.find('>')?;
            return Some(rest[..end].to_string());
        }
    }
    None
}

fn resolve_link(api: &str, link: &str) -> String {
    if link.starts_with("http://") || link.starts_with("https://") {
        return link.to_string();
    }
    if link.starts_with('/') {
        if let Some(scheme_end) = api.find("://") {
            let scheme = &api[..scheme_end];
            let host = api[scheme_end + 3..].split('/').next().unwrap_or("");
            return format!("{}://{}{}", scheme, host, link);
        }
    }
    format!("{}/{}", api.trim_end_matches('/'), link.trim_start_matches('/'))
}

fn with_page(url: &str, page: u64) -> String {
    if let Some(pos) = url.find("page=") {
        let start = pos + 5;
        let end = url[start..]
            .find('&')
            .map(|i| start + i)
            .unwrap_or(url.len());
        return format!("{}{}{}", &url[..start], page, &url[end..]);
    }
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{}{}page={}", url, sep, page)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{Path as AxPath, Query, State};
    use axum::http::{HeaderMap, HeaderValue, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::process::Command as StdCommand;

    fn test_key() -> String {
        static KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        KEY.get_or_init(|| {
            let out = StdCommand::new("openssl")
                .args(["genpkey", "-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:2048"])
                .output()
                .expect("openssl genpkey");
            assert!(out.status.success(), "openssl genpkey failed");
            String::from_utf8(out.stdout).expect("key is utf8")
        })
        .clone()
    }

    #[derive(Default)]
    struct Standin {
        issue_requests: AtomicUsize,
        not_modified: AtomicUsize,
        posts: AtomicUsize,
        prs: StdMutex<Vec<Value>>,
        merge_calls: StdMutex<Vec<Value>>,
        conflict: AtomicBool,
        deny_ci: AtomicBool,
        no_workflows: AtomicBool,
        ci_requests: AtomicUsize,
    }

    async fn spawn_standin() -> (String, Arc<Standin>) {
        spawn_standin_with_user("tf-bot[bot]").await
    }

    async fn spawn_standin_with_user(login: &str) -> (String, Arc<Standin>) {
        let state = Arc::new(Standin::default());
        let login = login.to_string();
        let user_handler = move || {
            let login = login.clone();
            async move { Json(json!({"login": login, "id": 999, "type": "Bot"})) }
        };
        let app = Router::new()
            .route("/repos/{owner}/{repo}/installation", get(installation))
            .route("/app/installations/{id}/access_tokens", post(access_token))
            .route("/user", get(user_handler))
            .route("/repos/{owner}/{repo}", get(repo))
            .route("/repos/{owner}/{repo}/issues", get(issues))
            .route("/repos/{owner}/{repo}/issues/{number}/events", get(events))
            .route(
                "/repos/{owner}/{repo}/issues/{number}/comments",
                get(comments).post(post_comment),
            )
            .route("/repos/{owner}/{repo}/pulls", get(list_pulls).post(create_pull))
            .route("/repos/{owner}/{repo}/pulls/{number}", get(get_pull))
            .route("/repos/{owner}/{repo}/pulls/{number}/merge", axum::routing::put(merge_pull))
            .route("/repos/{owner}/{repo}/contents/.github/workflows", get(workflows))
            .route("/repos/{owner}/{repo}/contents/tiny-factory.yaml", get(workflow_file))
            .route("/repos/{owner}/{repo}/actions/runs", get(workflow_runs))
            .route("/repos/{owner}/{repo}/commits/{sha}/check-runs", get(check_runs))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{}", addr), state)
    }

    async fn installation() -> Json<Value> {
        Json(json!({"id": 42}))
    }

    async fn access_token() -> Json<Value> {
        Json(json!({"token": "tok-secret", "expires_at": "2099-01-01T00:00:00Z"}))
    }

    async fn user() -> Json<Value> {
        Json(json!({"login": "tf-bot[bot]", "id": 999, "type": "Bot"}))
    }

    async fn repo() -> Json<Value> {
        Json(json!({"default_branch": "main", "allow_squash_merge": true, "allow_merge_commit": true, "allow_rebase_merge": true}))
    }

    async fn issues(
        State(state): State<Arc<Standin>>,
        Query(q): Query<HashMap<String, String>>,
        headers: HeaderMap,
    ) -> Response {
        state.issue_requests.fetch_add(1, Ordering::SeqCst);
        let page = q.get("page").cloned().unwrap_or_else(|| "1".into());
        let (etag, value, link) = if page == "2" {
            (
                "\"p2\"",
                json!([{
                    "number": 2,
                    "title": "Two",
                    "body": "second",
                    "html_url": "https://github.com/o/r/issues/2",
                    "user": {"login": "carol", "type": "User"},
                    "created_at": "2026-01-03T00:00:00Z",
                    "labels": [{"name": "tf"}]
                }]),
                None,
            )
        } else {
            (
                "\"p1\"",
                json!([
                    {
                        "number": 3,
                        "title": "PR",
                        "body": "",
                        "html_url": "https://github.com/o/r/pull/3",
                        "user": {"login": "alice", "type": "User"},
                        "created_at": "2026-01-01T00:00:00Z",
                        "labels": [{"name": "tf"}],
                        "pull_request": {}
                    },
                    {
                        "number": 1,
                        "title": "One",
                        "body": "first",
                        "html_url": "https://github.com/o/r/issues/1",
                        "user": {"login": "alice", "type": "User"},
                        "created_at": "2026-01-02T03:04:05Z",
                        "labels": [{"name": "tf"}]
                    }
                ]),
                Some("</repos/o/r/issues?state=open&labels=tf&per_page=100&page=2>; rel=\"next\""),
            )
        };
        if headers
            .get("if-none-match")
            .and_then(|v| v.to_str().ok())
            == Some(etag)
        {
            state.not_modified.fetch_add(1, Ordering::SeqCst);
            let mut resp = StatusCode::NOT_MODIFIED.into_response();
            resp.headers_mut().insert("etag", HeaderValue::from_static(etag));
            return resp;
        }
        let mut resp = Json(value).into_response();
        resp.headers_mut().insert("etag", HeaderValue::from_str(etag).unwrap());
        if let Some(link) = link {
            resp.headers_mut().insert("link", HeaderValue::from_str(link).unwrap());
        }
        resp
    }

    async fn events(AxPath((_owner, _repo, number)): AxPath<(String, String, u64)>) -> Json<Value> {
        if number == 1 {
            Json(json!([
                {"id": 10, "event": "labeled", "created_at": "2026-01-02T03:04:05Z", "actor": {"login": "alice"}, "label": {"name": "tf"}},
                {"id": 12, "event": "labeled", "created_at": "2026-01-04T00:00:00Z", "actor": {"login": "zed"}, "label": {"name": "other"}},
                {"id": 11, "event": "labeled", "created_at": "2026-01-05T00:00:00Z", "actor": {"login": "bob"}, "label": {"name": "tf"}}
            ]))
        } else {
            Json(json!([
                {"id": 20, "event": "labeled", "created_at": "2026-01-03T00:00:00Z", "actor": {"login": "carol"}, "label": {"name": "tf"}}
            ]))
        }
    }

    async fn comments(AxPath((_owner, _repo, number)): AxPath<(String, String, u64)>) -> Json<Value> {
        if number == 1 {
            Json(json!([
                {"id": 5, "body": "existing <!-- m -->", "created_at": "2026-01-02T00:00:00Z", "html_url": "https://github.com/o/r/issues/1#c5", "user": {"login": "tf-bot[bot]", "type": "Bot"}},
                {"id": 6, "body": "human <!-- m -->", "created_at": "2026-01-02T00:01:00Z", "html_url": "https://github.com/o/r/issues/1#c6", "user": {"login": "alice", "type": "User"}}
            ]))
        } else if number == 2 {
            Json(json!([
                {"id": 8, "body": "other bot <!-- x -->", "created_at": "2026-01-02T00:00:00Z", "html_url": "https://github.com/o/r/issues/2#c8", "user": {"login": "other-bot[bot]", "type": "Bot"}}
            ]))
        } else {
            Json(json!([]))
        }
    }

    async fn post_comment(
        State(state): State<Arc<Standin>>,
        AxPath((_owner, _repo, _number)): AxPath<(String, String, u64)>,
        Json(body): Json<Value>,
    ) -> Json<Value> {
        let n = state.posts.fetch_add(1, Ordering::SeqCst);
        Json(json!({
            "id": 7 + n as u64,
            "body": body.get("body").and_then(as_str).unwrap_or(""),
            "created_at": "2026-01-06T00:00:00Z",
            "html_url": "https://github.com/o/r/issues/1#c7",
            "user": {"login": "tf-bot[bot]", "type": "Bot"}
        }))
    }

    async fn list_pulls(
        State(state): State<Arc<Standin>>,
        Query(q): Query<HashMap<String, String>>,
    ) -> Json<Value> {
        let head = q.get("head").cloned().unwrap_or_default();
        let branch = head.split(':').nth(1).unwrap_or("");
        let prs = state.prs.lock().unwrap();
        let out: Vec<Value> = prs
            .iter()
            .filter(|p| p.get("head").and_then(|h| h.get("ref")).and_then(as_str) == Some(branch))
            .cloned()
            .collect();
        Json(Value::Array(out))
    }

    async fn create_pull(
        State(state): State<Arc<Standin>>,
        Json(body): Json<Value>,
    ) -> Json<Value> {
        let number = 12u64;
        let pr = json!({
            "number": number,
            "html_url": format!("https://github.com/o/r/pull/{}", number),
            "state": "open",
            "merged": false,
            "mergeable": true,
            "mergeable_state": "clean",
            "head": {"ref": body.get("head").and_then(as_str).unwrap_or(""), "sha": "head-12"},
            "base": {"ref": body.get("base").and_then(as_str).unwrap_or("main")},
            "draft": body.get("draft").and_then(as_bool).unwrap_or(false)
        });
        state.prs.lock().unwrap().push(pr.clone());
        Json(pr)
    }

    async fn get_pull(
        State(state): State<Arc<Standin>>,
        AxPath((_owner, _repo, number)): AxPath<(String, String, u64)>,
    ) -> Response {
        let prs = state.prs.lock().unwrap();
        if let Some(pr) = prs.iter().find(|p| p.get("number").and_then(as_u64) == Some(number)) {
            return Json(pr.clone()).into_response();
        }
        Json(json!({"number": number, "state": "closed", "merged": false})).into_response()
    }

    async fn merge_pull(
        State(state): State<Arc<Standin>>,
        AxPath((_owner, _repo, number)): AxPath<(String, String, u64)>,
        Json(body): Json<Value>,
    ) -> Response {
        let mut prs = state.prs.lock().unwrap();
        let Some(pr) = prs.iter_mut().find(|p| p.get("number").and_then(as_u64) == Some(number)) else {
            return (StatusCode::NOT_FOUND, Json(json!({"message": "Not Found"}))).into_response();
        };
        if pr.get("merged").and_then(as_bool) == Some(true) {
            return (
                StatusCode::METHOD_NOT_ALLOWED,
                Json(json!({"message": "Pull request is already merged"})),
            )
                .into_response();
        }
        if state.conflict.load(Ordering::SeqCst) {
            return (
                StatusCode::METHOD_NOT_ALLOWED,
                Json(json!({"message": "Pull Request is not mergeable: merge conflict"})),
            )
                .into_response();
        }
        let head = pr.pointer("/head/sha").and_then(as_str).unwrap_or("");
        if body.get("sha").and_then(as_str) != Some(head) {
            return (
                StatusCode::CONFLICT,
                Json(json!({"message": "Head branch was modified. Review and resubmit the pull request."})),
            )
                .into_response();
        }
        state.merge_calls.lock().unwrap().push(body);
        pr["state"] = json!("closed");
        pr["merged"] = json!(true);
        Json(json!({"merged": true, "message": "Pull request successfully merged"})).into_response()
    }

    async fn workflow_file() -> Json<Value> {
        Json(json!({
            "name": "tiny-factory.yaml",
            "encoding": "base64",
            "content": "Y2hlY2s6IGNhcmdvIHRlc3QK\n",
        }))
    }

    async fn workflows(State(state): State<Arc<Standin>>) -> Response {
        if state.no_workflows.load(Ordering::SeqCst) {
            return (StatusCode::NOT_FOUND, Json(json!({"message": "Not Found"}))).into_response();
        }
        Json(json!([{"name": "ci.yml", "type": "file"}])).into_response()
    }

    async fn workflow_runs(State(state): State<Arc<Standin>>) -> Response {
        state.ci_requests.fetch_add(1, Ordering::SeqCst);
        if state.deny_ci.load(Ordering::SeqCst) {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({"message": "Resource not accessible by integration"})),
            )
                .into_response();
        }
        Json(json!({"total_count": 1, "workflow_runs": [{"status": "completed", "conclusion": "success"}]}))
            .into_response()
    }

    async fn check_runs(State(state): State<Arc<Standin>>) -> Response {
        if state.deny_ci.load(Ordering::SeqCst) {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({"message": "Resource not accessible by integration"})),
            )
                .into_response();
        }
        Json(json!({"total_count": 0, "check_runs": []})).into_response()
    }

    fn git_cmd(args: &[&str], cwd: &Path) -> String {
        let out = StdCommand::new("git")
            .args(args)
            .current_dir(cwd)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("HOME", "/nonexistent")
            .env("GIT_AUTHOR_NAME", "seed")
            .env("GIT_AUTHOR_EMAIL", "seed@example.com")
            .env("GIT_COMMITTER_NAME", "seed")
            .env("GIT_COMMITTER_EMAIL", "seed@example.com")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {:?} failed: {}", args, String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn make_remote(root: &Path) -> (String, PathBuf) {
        let seed = root.join("seed");
        fs::create_dir_all(seed.join(".github/workflows")).unwrap();
        fs::create_dir_all(seed.join("pkg/__pycache__")).unwrap();
        fs::write(seed.join("hello.txt"), "hello\n").unwrap();
        fs::write(seed.join(".gitignore"), "ignored.log\n").unwrap();
        fs::write(seed.join("pkg/__pycache__/a.pyc"), "base pyc").unwrap();
        fs::write(seed.join(".github/workflows/ci.yml"), "name: ci\n").unwrap();
        let bare = root.join("remotes/o/r.git");
        fs::create_dir_all(bare.parent().unwrap()).unwrap();
        git_cmd(&["init", "--bare", bare.to_str().unwrap()], root);
        git_cmd(&["init", "-b", "main"], &seed);
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "initial"], &seed);
        let base = git_cmd(&["rev-parse", "HEAD"], &seed);
        git_cmd(&["remote", "add", "origin", bare.to_str().unwrap()], &seed);
        git_cmd(&["push", "origin", "main"], &seed);
        (base, bare)
    }

    #[tokio::test]
    async fn api_lists_comments_prs_and_etag() {
        let (url, state) = spawn_standin().await;
        let gh = GitHub::new(&url, "o", "r", "tf", 12345, test_key()).unwrap();
        let issues = gh.labelled_issues().await.unwrap();
        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].number, 1);
        assert_eq!(issues[0].body, "first");
        assert_eq!(issues[0].created_at, 1767323045);
        assert_eq!(issues[0].labeled, LabelEvent { id: 11, actor: "bob".into() });
        assert_eq!(issues[1].number, 2);
        assert_eq!(issues[1].labeled, LabelEvent { id: 20, actor: "carol".into() });
        let again = gh.labelled_issues().await.unwrap();
        assert_eq!(again.len(), 2);
        assert!(state.not_modified.load(Ordering::SeqCst) > 0);

        let comments = gh.comments(1).await.unwrap();
        assert_eq!(comments.len(), 2);
        assert!(comments[0].is_bot);
        assert!(!comments[1].is_bot);
        let existing = gh.post_comment_once(1, "<!-- m -->", "new body").await.unwrap();
        assert_eq!(existing.id, 5);
        assert_eq!(state.posts.load(Ordering::SeqCst), 0);
        let posted = gh.post_comment_once(1, "<!-- n -->", "fresh").await.unwrap();
        assert_eq!(posted.id, 7);
        assert_eq!(state.posts.load(Ordering::SeqCst), 1);
        assert!(posted.body.contains("<!-- n -->"));
        let posted2 = gh.post_comment_once(2, "<!-- x -->", "ours").await.unwrap();
        assert_eq!(posted2.id, 8);
        assert_eq!(state.posts.load(Ordering::SeqCst), 2);
        assert!(posted2.body.contains("<!-- x -->"));

        let pr = gh.open_pr_once("feature/x", "Title", "Body").await.unwrap();
        assert_eq!(pr.number, 12);
        assert_eq!(pr.state, PrState::Open);
        let found = gh.find_pr("feature/x").await.unwrap().unwrap();
        assert_eq!(found.number, 12);
        let state_open = gh.pr_state(12).await.unwrap();
        assert_eq!(state_open, PrState::Open);
        let state_closed = gh.pr_state(99).await.unwrap();
        assert_eq!(state_closed, PrState::Closed);
    }

    #[tokio::test]
    async fn checkout_publish_and_run_ci_are_safe_and_idempotent() {
        let tmp = tempfile::tempdir().unwrap();
        let (base, bare) = make_remote(tmp.path());
        let (url, _state) = spawn_standin().await;
        let git_base = format!("file://{}", tmp.path().join("remotes").to_str().unwrap());
        let gh = GitHub::new(&url, "o", "r", "tf", 12345, test_key())
            .unwrap()
            .with_git_base(git_base);
        let repo_dir = tmp.path().join("run/repo");
        let git_dir = tmp.path().join("run/git");
        let checked_out = gh.checkout(&repo_dir, &git_dir).await.unwrap();
        assert_eq!(checked_out, base);
        assert!(!repo_dir.join(".git").exists());
        assert_eq!(fs::read_to_string(repo_dir.join("hello.txt")).unwrap(), "hello\n");

        // Escaping symlink is refused.
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc/passwd", repo_dir.join("escape")).unwrap();
        let err = gh.publish(&repo_dir, &git_dir, "teeny-tiny/1-a", "msg").await.unwrap_err();
        assert!(err.to_string().contains("symlink"), "{}", err);
        #[cfg(unix)]
        fs::remove_file(repo_dir.join("escape")).unwrap();

        // Workflow changes are refused.
        fs::write(repo_dir.join(".github/workflows/ci.yml"), "name: changed\n").unwrap();
        let err = gh.publish(&repo_dir, &git_dir, "teeny-tiny/1-a", "msg").await.unwrap_err();
        assert!(err.to_string().contains(".github/workflows"), "{}", err);
        fs::write(repo_dir.join(".github/workflows/ci.yml"), "name: ci\n").unwrap();

        // Malicious nested .git and junk are dropped; real change is committed.
        fs::create_dir_all(repo_dir.join(".git")).unwrap();
        fs::write(repo_dir.join(".git/config"), "[core]\n\thooksPath = /tmp/evil\n").unwrap();
        fs::create_dir_all(repo_dir.join("__pycache__")).unwrap();
        fs::write(repo_dir.join("__pycache__/x.pyc"), "junk").unwrap();
        fs::create_dir_all(repo_dir.join("build")).unwrap();
        fs::write(repo_dir.join("build/out"), "junk").unwrap();
        fs::write(repo_dir.join("hello.txt"), "hello changed\n").unwrap();
        fs::write(repo_dir.join("new.txt"), "new\n").unwrap();
        let out = gh.publish(&repo_dir, &git_dir, "teeny-tiny/1-a", "Do the thing").await.unwrap();
        let sha = match out {
            PublishOutcome::Pushed { sha } => sha,
            PublishOutcome::NoChanges => panic!("expected pushed"),
        };
        assert!(!repo_dir.join(".git").exists());
        let log = git_cmd(&["--git-dir", git_dir.to_str().unwrap(), "log", "-1", "--format=%an%n%B", &sha], tmp.path());
        assert!(log.starts_with("tf-bot[bot]\n"), "{}", log);
        assert_eq!(log.trim_end().lines().last(), Some("[skip ci]"));
        let files = git_cmd(&["--git-dir", git_dir.to_str().unwrap(), "show", "--name-only", "--format=", &sha], tmp.path());
        let names: HashSet<&str> = files.lines().collect();
        assert!(names.contains("hello.txt"));
        assert!(names.contains("new.txt"));
        assert!(names.contains("build/out"));
        assert!(!names.iter().any(|n| n.contains("__pycache__") || n.contains(".git")));
        assert!(repo_dir.join("__pycache__/x.pyc").exists());
        assert!(repo_dir.join("build/out").exists());
        assert_eq!(git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/teeny-tiny/1-a"], tmp.path()), sha);

        // Repeated publish reuses the same commit.
        let again = gh.publish(&repo_dir, &git_dir, "teeny-tiny/1-a", "Do the thing").await.unwrap();
        assert_eq!(again, PublishOutcome::Pushed { sha: sha.clone() });

        // run_ci adds an empty commit without [skip ci].
        gh.run_ci("teeny-tiny/1-a").await.unwrap();
        let new_sha = git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/teeny-tiny/1-a"], tmp.path());
        assert_ne!(new_sha, sha);
        let ci_msg = git_cmd(&["--git-dir", bare.to_str().unwrap(), "log", "-1", "--format=%B", &new_sha], tmp.path());
        assert!(!ci_msg.contains("[skip ci]"));

        // Reverting to base yields NoChanges.
        fs::write(repo_dir.join("hello.txt"), "hello\n").unwrap();
        fs::remove_file(repo_dir.join("new.txt")).unwrap();
        fs::remove_file(repo_dir.join("build/out")).unwrap();
        let clean = gh.publish(&repo_dir, &git_dir, "teeny-tiny/2-b", "nothing").await.unwrap();
        assert_eq!(clean, PublishOutcome::NoChanges);
    }

    #[tokio::test]
    async fn publish_ignores_generated_and_gitignored_files() {
        let tmp = tempfile::tempdir().unwrap();
        let (base, bare) = make_remote(tmp.path());
        let (url, _state) = spawn_standin().await;
        let git_base = format!("file://{}", tmp.path().join("remotes").to_str().unwrap());
        let gh = GitHub::new(&url, "o", "r", "tf", 12345, test_key())
            .unwrap()
            .with_git_base(git_base);
        let repo_dir = tmp.path().join("run/repo");
        let git_dir = tmp.path().join("run/git");
        gh.checkout(&repo_dir, &git_dir).await.unwrap();

        // Tracked .pyc modified, deleted, and new generated files only.
        fs::write(repo_dir.join("pkg/__pycache__/a.pyc"), "changed pyc").unwrap();
        assert_eq!(
            gh.publish(&repo_dir, &git_dir, "teeny-tiny/1-a", "m").await.unwrap(),
            PublishOutcome::NoChanges
        );
        fs::remove_file(repo_dir.join("pkg/__pycache__/a.pyc")).unwrap();
        fs::write(repo_dir.join("pkg/__pycache__/b.pyc"), "new pyc").unwrap();
        fs::write(repo_dir.join("ignored.log"), "noise\n").unwrap();
        fs::write(repo_dir.join(".coverage"), "cov").unwrap();
        assert_eq!(
            gh.publish(&repo_dir, &git_dir, "teeny-tiny/1-b", "m").await.unwrap(),
            PublishOutcome::NoChanges
        );

        // Real source and build/ files commit; generated changes do not.
        fs::write(repo_dir.join("pkg/__pycache__/a.pyc"), "changed again").unwrap();
        fs::write(repo_dir.join("new.py"), "print(1)\n").unwrap();
        fs::create_dir_all(repo_dir.join("build")).unwrap();
        fs::write(repo_dir.join("build/out"), "artifact\n").unwrap();
        let out = gh.publish(&repo_dir, &git_dir, "teeny-tiny/1-c", "m").await.unwrap();
        let sha = match out {
            PublishOutcome::Pushed { sha } => sha,
            PublishOutcome::NoChanges => panic!("expected pushed"),
        };
        let names = git_cmd(
            &["--git-dir", git_dir.to_str().unwrap(), "show", "--name-only", "--format=", &sha],
            tmp.path(),
        );
        assert!(names.lines().any(|n| n == "new.py"));
        assert!(names.lines().any(|n| n == "build/out"));
        assert!(!names.lines().any(|n| n.contains("__pycache__") || n == "ignored.log" || n == ".coverage"));
        assert_eq!(
            git_cmd(
                &["--git-dir", git_dir.to_str().unwrap(), "show", &format!("{}:pkg/__pycache__/a.pyc", sha)],
                tmp.path()
            ),
            "base pyc"
        );

        // Crash after update-ref before push: repeating publish reuses the commit.
        git_cmd(
            &["--git-dir", bare.to_str().unwrap(), "update-ref", "-d", "refs/heads/teeny-tiny/1-c"],
            tmp.path(),
        );
        let again = gh.publish(&repo_dir, &git_dir, "teeny-tiny/1-c", "m").await.unwrap();
        assert_eq!(again, PublishOutcome::Pushed { sha: sha.clone() });
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/teeny-tiny/1-c"], tmp.path()),
            sha
        );
        assert_eq!(git_cmd(&["--git-dir", git_dir.to_str().unwrap(), "rev-parse", "HEAD"], tmp.path()), base);
    }
    #[tokio::test]
    async fn merge_and_ci_against_standin_including_unkind_answers() {
        let (api, state) = spawn_standin().await;
        let gh = GitHub::new(&api, "o", "r", "tf", 1, test_key()).unwrap();
        let pr = gh.open_pr_once("feature/x", "Title", "Body").await.unwrap();
        assert_eq!(pr.number, 12);
        let details = gh.pr_details(12).await.unwrap();
        assert_eq!(details.head_sha, "head-12");
        assert_eq!(details.mergeable, Some(true));
        assert_eq!(details.base_ref, "main");
        assert_eq!(details.head_ref, "feature/x");

        let err = gh.merge_pr(12, "old-sha", "feature/x", "T [skip ci]", "M [skip ci]").await.unwrap_err();
        assert!(err.to_string().contains("branch changed"), "{err}");
        state.conflict.store(true, Ordering::SeqCst);
        let err = gh.merge_pr(12, "head-12", "feature/x", "T", "M").await.unwrap_err();
        assert!(err.to_string().contains("conflict"), "{err}");
        state.conflict.store(false, Ordering::SeqCst);
        let err = gh.merge_pr(12, "head-12", "other-branch", "T", "M").await.unwrap_err();
        assert!(err.to_string().contains("not opened by the factory"), "{err}");
        let out = gh.merge_pr(12, "head-12", "feature/x", "T [skip ci]", "M [skip ci]").await.unwrap();
        assert_eq!(out, MergeOutcome::Merged);
        assert_eq!(gh.merge_pr(12, "head-12", "feature/x", "T", "M").await.unwrap(), MergeOutcome::AlreadyMerged);
        let calls = state.merge_calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 1, "one merge");
        assert_eq!(calls[0]["sha"], "head-12");
        assert_eq!(calls[0]["merge_method"], "squash");
        assert!(!calls[0]["commit_title"].as_str().unwrap().contains("skip ci"));
        assert!(!calls[0]["commit_message"].as_str().unwrap().contains("skip ci"));

        let info = gh.ci_info(12, "feature/x", "head-12", &pr.url).await.unwrap();
        assert!(info.has_workflows);
        assert_eq!(info.state, "passed");
        assert!(info.url.ends_with("/checks"));

        let gh2 = GitHub::new(&api, "o", "r", "tf", 1, test_key()).unwrap();
        state.deny_ci.store(true, Ordering::SeqCst);
        let info = gh2.ci_info(12, "feature/x", "head-12", &pr.url).await.unwrap();
        assert_eq!(info.state, "unknown");
        assert_eq!(info.note, "The bot isn't allowed to read CI results; look on GitHub.");
        let before = state.ci_requests.load(Ordering::SeqCst);
        let _ = gh2.ci_info(12, "feature/x", "head-12", &pr.url).await.unwrap();
        assert_eq!(state.ci_requests.load(Ordering::SeqCst), before, "403 is not retried every poll");

        let gh3 = GitHub::new(&api, "o", "r", "tf", 1, test_key()).unwrap();
        state.no_workflows.store(true, Ordering::SeqCst);
        let info = gh3.ci_info(12, "feature/x", "head-12", &pr.url).await.unwrap();
        assert!(!info.has_workflows);
        assert_eq!(info.state, "no_ci");
    }

    #[tokio::test]
    async fn conflict_prepare_finish_clean_and_moved_branch_on_real_bare_repo() {
        let root = std::env::temp_dir().join(format!(
            "tf-conflict-test-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let seed = root.join("seed");
        std::fs::create_dir_all(&seed).unwrap();
        let bare = root.join("remotes/o/r.git");
        std::fs::create_dir_all(bare.parent().unwrap()).unwrap();
        git_cmd(&["init", "--bare", bare.to_str().unwrap()], &root);
        git_cmd(&["init", "-b", "main"], &seed);
        std::fs::write(seed.join("README.md"), "base\nline\n").unwrap();
        std::fs::write(seed.join("mod.py"), "from cart import total, item_count\n").unwrap();
        std::fs::write(seed.join("ws.py"), "x = 0\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "initial"], &seed);
        git_cmd(&["remote", "add", "origin", bare.to_str().unwrap()], &seed);
        git_cmd(&["push", "origin", "main"], &seed);

        // Feature branch conflicts with main.
        git_cmd(&["checkout", "-b", "feature/x"], &seed);
        std::fs::write(seed.join("README.md"), "branch\nline\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "branch change"], &seed);
        git_cmd(&["push", "origin", "feature/x"], &seed);
        let branch_sha = git_cmd(&["rev-parse", "HEAD"], &seed);
        git_cmd(&["checkout", "main"], &seed);
        std::fs::write(seed.join("README.md"), "main\nline\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "main change"], &seed);
        git_cmd(&["push", "origin", "main"], &seed);
        let main_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

        let (api, _state) = spawn_standin().await;
        let gh = GitHub::new(&api, "o", "r", "tf", 1, test_key())
            .unwrap()
            .with_git_base(format!("file://{}", root.join("remotes").display()));
        let repo_dir = root.join("runs/1/repo");
        let git_dir = root.join("git/1");
        let prep = gh.prepare_conflict("feature/x", &branch_sha, &repo_dir, &git_dir).await.unwrap();
        assert!(!prep.clean);
        assert_eq!(prep.conflict_files, vec!["README.md"]);
        assert!(prep.default_changes.iter().any(|c| c.contains("main change")), "{:?}", prep.default_changes);
        let conflicted = std::fs::read_to_string(repo_dir.join("README.md")).unwrap();
        assert!(conflicted.contains("<<<<<<<"));
        std::fs::create_dir_all(repo_dir.join("node_modules")).unwrap();
        std::fs::write(repo_dir.join("node_modules/generated.js"), "junk\n").unwrap();
        std::fs::write(repo_dir.join("README.md"), "branch\nmain\nline\n").unwrap();
        let fin = gh
            .finish_conflict("feature/x", &branch_sha, "Resolve conflict in README", &repo_dir, &git_dir)
            .await
            .unwrap();
        let remote_head = git_cmd(&["rev-parse", "refs/heads/feature/x"], &bare);
        assert_eq!(remote_head, fin.new_sha);
        let parents = git_cmd(&["rev-list", "--parents", "-n", "1", &fin.new_sha], &bare);
        let parts: Vec<&str> = parents.split_whitespace().collect();
        assert_eq!(parts.len(), 3, "real merge commit with two parents: {parents}");
        assert_eq!(parts[1], branch_sha);
        assert_eq!(parts[2], main_sha);
        let msg = git_cmd(&["log", "-1", "--format=%B", &fin.new_sha], &bare);
        assert!(msg.contains("[skip ci]"), "{msg}");
        let tree = git_cmd(&["ls-tree", "-r", "--name-only", &fin.new_sha], &bare);
        assert!(tree.contains("README.md"));
        assert!(!tree.contains("node_modules"), "{tree}");
        assert_eq!(
            git_cmd(&["show", &format!("{}:README.md", fin.new_sha)], &bare),
            "branch\nmain\nline"
        );

        // Clean merge path pushes a merge commit without an agent.
        git_cmd(&["checkout", "-b", "feature/clean", "main~1"], &seed);
        std::fs::write(seed.join("CLEAN.md"), "clean\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "clean branch"], &seed);
        git_cmd(&["push", "origin", "feature/clean"], &seed);
        let clean_sha = git_cmd(&["rev-parse", "HEAD"], &seed);
        let clean_prep = gh
            .prepare_conflict("feature/clean", &clean_sha, &root.join("runs/2/repo"), &root.join("git/2"))
            .await
            .unwrap();
        assert!(clean_prep.clean);
        assert_eq!(git_cmd(&["rev-parse", "refs/heads/feature/clean"], &bare), clean_prep.new_sha);
        let clean_parents = git_cmd(&["rev-list", "--parents", "-n", "1", &clean_prep.new_sha], &bare);
        assert_eq!(clean_parents.split_whitespace().count(), 3);

        // A moved branch is refused.
        let moved_err = gh
            .prepare_conflict("feature/clean", &clean_sha, &root.join("runs/3/repo"), &root.join("git/3"))
            .await
            .unwrap_err();
        assert!(moved_err.to_string().contains("branch changed"), "{moved_err}");
        let _ = std::fs::remove_dir_all(&root);
    }


    #[tokio::test]
    async fn conflict_merge_restores_tracked_generated_file_to_default_version() {
        let root = std::env::temp_dir().join(format!(
            "tf-generated-merge-test-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let seed = root.join("seed");
        std::fs::create_dir_all(seed.join("pkg/__pycache__")).unwrap();
        let bare = root.join("remotes/o/r.git");
        std::fs::create_dir_all(bare.parent().unwrap()).unwrap();
        git_cmd(&["init", "--bare", bare.to_str().unwrap()], &root);
        git_cmd(&["init", "-b", "main"], &seed);
        std::fs::write(seed.join("README.md"), "base\n").unwrap();
        std::fs::write(seed.join("pkg/__pycache__/a.pyc"), "branch pyc v1").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "initial"], &seed);
        git_cmd(&["remote", "add", "origin", bare.to_str().unwrap()], &seed);
        git_cmd(&["push", "origin", "main"], &seed);

        git_cmd(&["checkout", "-b", "feature/x"], &seed);
        std::fs::write(seed.join("README.md"), "branch\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "branch change"], &seed);
        git_cmd(&["push", "origin", "feature/x"], &seed);
        let branch_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

        git_cmd(&["checkout", "main"], &seed);
        std::fs::write(seed.join("README.md"), "main\n").unwrap();
        std::fs::write(seed.join("pkg/__pycache__/a.pyc"), "main pyc v2").unwrap();
        std::fs::write(seed.join("pkg/__pycache__/only_main.pyc"), "main only pyc").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "main change"], &seed);
        git_cmd(&["push", "origin", "main"], &seed);

        let (api, _state) = spawn_standin().await;
        let gh = GitHub::new(&api, "o", "r", "tf", 1, test_key())
            .unwrap()
            .with_git_base(format!("file://{}", root.join("remotes").display()));
        let repo_dir = root.join("runs/1/repo");
        let git_dir = root.join("git/1");
        let prep = gh
            .prepare_conflict("feature/x", &branch_sha, &repo_dir, &git_dir)
            .await
            .unwrap();
        assert!(!prep.clean);
        assert_eq!(prep.conflict_files, vec!["README.md"]);
        std::fs::write(repo_dir.join("README.md"), "branch\nmain\n").unwrap();
        std::fs::write(repo_dir.join("pkg/__pycache__/a.pyc"), "agent pyc junk").unwrap();
        std::fs::write(repo_dir.join("pkg/__pycache__/agent_new.pyc"), "new agent pyc").unwrap();
        let fin = gh
            .finish_conflict("feature/x", &branch_sha, "Resolve conflict", &repo_dir, &git_dir)
            .await
            .unwrap();
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/feature/x"], &root),
            fin.new_sha
        );
        assert_eq!(
            git_cmd(
                &["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:pkg/__pycache__/a.pyc", fin.new_sha)],
                &root
            ),
            "main pyc v2",
            "tracked generated file takes the merged default-branch version"
        );
        assert_eq!(
            git_cmd(
                &["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:pkg/__pycache__/only_main.pyc", fin.new_sha)],
                &root
            ),
            "main only pyc"
        );
        let tree = git_cmd(&["--git-dir", bare.to_str().unwrap(), "ls-tree", "-r", "--name-only", &fin.new_sha], &root);
        assert!(!tree.contains("agent_new.pyc"), "{tree}");
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:README.md", fin.new_sha)], &root),
            "branch\nmain"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn update_merge_allows_default_workflow_unchanged_and_refuses_changes() {
        let root = std::env::temp_dir().join(format!(
            "tf-workflow-test-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let seed = root.join("seed");
        std::fs::create_dir_all(&seed).unwrap();
        let bare = root.join("remotes/o/r.git");
        std::fs::create_dir_all(bare.parent().unwrap()).unwrap();
        git_cmd(&["init", "--bare", bare.to_str().unwrap()], &root);
        git_cmd(&["init", "-b", "main"], &seed);
        std::fs::write(seed.join("README.md"), "base\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "initial"], &seed);
        git_cmd(&["remote", "add", "origin", bare.to_str().unwrap()], &seed);
        git_cmd(&["push", "origin", "main"], &seed);

        git_cmd(&["checkout", "-b", "feature/conflict"], &seed);
        std::fs::write(seed.join("README.md"), "branch\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "branch readme"], &seed);
        git_cmd(&["push", "origin", "feature/conflict"], &seed);
        let conflict_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

        git_cmd(&["checkout", "main"], &seed);
        git_cmd(&["checkout", "-b", "feature/clean"], &seed);
        std::fs::write(seed.join("note.txt"), "note\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "add note"], &seed);
        git_cmd(&["push", "origin", "feature/clean"], &seed);
        let clean_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

        git_cmd(&["checkout", "main"], &seed);
        git_cmd(&["checkout", "-b", "feature/evil"], &seed);
        std::fs::write(seed.join("evil.txt"), "evil\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "add evil"], &seed);
        git_cmd(&["push", "origin", "feature/evil"], &seed);
        let evil_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

        git_cmd(&["checkout", "main"], &seed);
        std::fs::write(seed.join("README.md"), "main\n").unwrap();
        std::fs::create_dir_all(seed.join(".github/workflows")).unwrap();
        std::fs::write(seed.join(".github/workflows/ci.yml"), "name: ci\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "add workflow"], &seed);
        git_cmd(&["push", "origin", "main"], &seed);
        let main_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

        let (api, _state) = spawn_standin().await;
        let gh = GitHub::new(&api, "o", "r", "tf", 1, test_key())
            .unwrap()
            .with_git_base(format!("file://{}", root.join("remotes").display()));

        // Clean update brings the default branch workflow unchanged.
        let clean_repo = root.join("runs/clean/repo");
        let clean_git = root.join("git/clean");
        let prep = gh
            .prepare_update("feature/clean", &clean_sha, &clean_repo, &clean_git)
            .await
            .unwrap();
        assert!(prep.clean);
        assert_eq!(
            std::fs::read_to_string(clean_repo.join(".github/workflows/ci.yml")).unwrap(),
            "name: ci\n"
        );
        let fin = gh
            .finish_conflict("feature/clean", &clean_sha, "Update with main", &clean_repo, &clean_git)
            .await
            .unwrap();
        assert_eq!(git_cmd(&["rev-parse", "refs/heads/feature/clean"], &bare), fin.new_sha);
        assert_eq!(
            git_cmd(&["show", &format!("{}:.github/workflows/ci.yml", fin.new_sha)], &bare),
            "name: ci"
        );
        let parents = git_cmd(&["rev-list", "--parents", "-n", "1", &fin.new_sha], &bare);
        assert_eq!(parents.split_whitespace().count(), 3);
        assert!(parents.contains(&main_sha));

        // Conflict update also carries the default workflow unchanged.
        let c_repo = root.join("runs/conflict/repo");
        let c_git = root.join("git/conflict");
        let prep = gh
            .prepare_conflict("feature/conflict", &conflict_sha, &c_repo, &c_git)
            .await
            .unwrap();
        assert!(!prep.clean);
        assert_eq!(prep.conflict_files, vec!["README.md"]);
        std::fs::write(c_repo.join("README.md"), "branch\nmain\n").unwrap();
        let fin = gh
            .finish_conflict("feature/conflict", &conflict_sha, "Resolve conflict", &c_repo, &c_git)
            .await
            .unwrap();
        assert_eq!(git_cmd(&["rev-parse", "refs/heads/feature/conflict"], &bare), fin.new_sha);
        assert_eq!(
            git_cmd(&["show", &format!("{}:.github/workflows/ci.yml", fin.new_sha)], &bare),
            "name: ci"
        );

        // Changing or adding workflow files in the merge result is refused.
        let e_repo = root.join("runs/evil/repo");
        let e_git = root.join("git/evil");
        let prep = gh
            .prepare_update("feature/evil", &evil_sha, &e_repo, &e_git)
            .await
            .unwrap();
        assert!(prep.clean);
        std::fs::write(e_repo.join(".github/workflows/ci.yml"), "name: evil\n").unwrap();
        let err = gh
            .finish_conflict("feature/evil", &evil_sha, "Update with main", &e_repo, &e_git)
            .await
            .unwrap_err();
        assert!(err.to_string().contains(".github/workflows"), "{err}");
        assert_eq!(git_cmd(&["rev-parse", "refs/heads/feature/evil"], &bare), evil_sha);
        std::fs::write(e_repo.join(".github/workflows/ci.yml"), "name: ci\n").unwrap();
        std::fs::write(e_repo.join(".github/workflows/extra.yml"), "name: extra\n").unwrap();
        let err = gh
            .finish_conflict("feature/evil", &evil_sha, "Update with main", &e_repo, &e_git)
            .await
            .unwrap_err();
        assert!(err.to_string().contains(".github/workflows"), "{err}");
        assert_eq!(git_cmd(&["rev-parse", "refs/heads/feature/evil"], &bare), evil_sha);
        // A second update in the same git folder works after the first one was pushed.
        git_cmd(&["checkout", "main"], &seed);
        std::fs::write(seed.join("LATER.md"), "later\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "later on main"], &seed);
        git_cmd(&["push", "origin", "main"], &seed);
        let head = git_cmd(&["rev-parse", "refs/heads/feature/clean"], &bare);
        let prep = gh
            .prepare_update("feature/clean", &head, &clean_repo, &clean_git)
            .await
            .unwrap();
        assert!(prep.clean);
        let fin = gh
            .finish_conflict("feature/clean", &head, "Update with main", &clean_repo, &clean_git)
            .await
            .unwrap();
        assert_eq!(git_cmd(&["show", &format!("{}:LATER.md", fin.new_sha)], &bare), "later");
        assert_eq!(git_cmd(&["show", &format!("{}:note.txt", fin.new_sha)], &bare), "note");
        // Compiled files the branch still tracks stay deleted when main deleted them.
        git_cmd(&["checkout", "main"], &seed);
        std::fs::create_dir_all(seed.join("__pycache__")).unwrap();
        std::fs::write(seed.join("__pycache__/a.cpython-312.pyc"), "one\n").unwrap();
        git_cmd(&["add", "-f", "."], &seed);
        git_cmd(&["commit", "-m", "track a compiled file"], &seed);
        git_cmd(&["push", "origin", "main"], &seed);
        git_cmd(&["checkout", "-b", "feature/compiled"], &seed);
        std::fs::write(seed.join("compiled.txt"), "mine\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "branch work"], &seed);
        git_cmd(&["push", "origin", "feature/compiled"], &seed);
        let head = git_cmd(&["rev-parse", "HEAD"], &seed);
        git_cmd(&["checkout", "main"], &seed);
        git_cmd(&["rm", "-r", "-q", "__pycache__"], &seed);
        git_cmd(&["commit", "-m", "drop compiled files"], &seed);
        git_cmd(&["push", "origin", "main"], &seed);
        let p_repo = root.join("runs/compiled/repo");
        let p_git = root.join("git/compiled");
        let prep = gh.prepare_update("feature/compiled", &head, &p_repo, &p_git).await.unwrap();
        assert!(prep.clean);
        let fin = gh
            .finish_conflict("feature/compiled", &head, "Update with main", &p_repo, &p_git)
            .await
            .unwrap();
        let tree = git_cmd(&["ls-tree", "-r", "--name-only", &fin.new_sha], &bare);
        assert!(!tree.contains("__pycache__"), "{tree}");
        assert!(tree.contains("compiled.txt"), "{tree}");
        let _ = std::fs::remove_dir_all(&root);
    }


    #[tokio::test]
    async fn update_merge_keeps_default_workflows_unchanged_and_refuses_edits() {
        let root = std::env::temp_dir().join(format!(
            "tf-wf-update-test-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let seed = root.join("seed");
        std::fs::create_dir_all(&seed).unwrap();
        let bare = root.join("remotes/o/r.git");
        std::fs::create_dir_all(bare.parent().unwrap()).unwrap();
        git_cmd(&["init", "--bare", bare.to_str().unwrap()], &root);
        git_cmd(&["init", "-b", "main"], &seed);
        std::fs::write(seed.join("README.md"), "base\nline\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "initial"], &seed);
        git_cmd(&["remote", "add", "origin", bare.to_str().unwrap()], &seed);
        git_cmd(&["push", "origin", "main"], &seed);

        git_cmd(&["checkout", "-b", "feature/conflict"], &seed);
        std::fs::write(seed.join("README.md"), "branch\nline\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "branch change"], &seed);
        git_cmd(&["push", "origin", "feature/conflict"], &seed);
        let conflict_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

        git_cmd(&["checkout", "main"], &seed);
        git_cmd(&["checkout", "-b", "feature/clean"], &seed);
        std::fs::write(seed.join("CLEAN.md"), "clean\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "clean branch"], &seed);
        git_cmd(&["push", "origin", "feature/clean"], &seed);
        let clean_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

        git_cmd(&["checkout", "main"], &seed);
        std::fs::write(seed.join("README.md"), "main\nline\n").unwrap();
        std::fs::create_dir_all(seed.join(".github/workflows")).unwrap();
        std::fs::write(seed.join(".github/workflows/ci.yml"), "name: ci\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "main workflow"], &seed);
        git_cmd(&["push", "origin", "main"], &seed);

        let (api, _state) = spawn_standin().await;
        let gh = GitHub::new(&api, "o", "r", "tf", 1, test_key())
            .unwrap()
            .with_git_base(format!("file://{}", root.join("remotes").display()));

        // A conflict fix that keeps main's new workflow unchanged is allowed.
        let repo_dir = root.join("runs/1/repo");
        let git_dir = root.join("git/1");
        let prep = gh
            .prepare_conflict("feature/conflict", &conflict_sha, &repo_dir, &git_dir)
            .await
            .unwrap();
        assert!(!prep.clean);
        assert_eq!(
            std::fs::read_to_string(repo_dir.join(".github/workflows/ci.yml")).unwrap(),
            "name: ci\n"
        );
        std::fs::write(repo_dir.join("README.md"), "branch\nmain\nline\n").unwrap();
        let fin = gh
            .finish_conflict(
                "feature/conflict",
                &conflict_sha,
                "Resolve conflict in README",
                &repo_dir,
                &git_dir,
            )
            .await
            .unwrap();
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/feature/conflict"], &root),
            fin.new_sha
        );
        assert_eq!(
            git_cmd(
                &[
                    "--git-dir",
                    bare.to_str().unwrap(),
                    "show",
                    "feature/conflict:.github/workflows/ci.yml",
                ],
                &root,
            ),
            "name: ci"
        );

        // A clean update merge carrying main's workflow unchanged is allowed.
        let repo_dir = root.join("runs/2/repo");
        let git_dir = root.join("git/2");
        let prep = gh
            .prepare_update("feature/clean", &clean_sha, &repo_dir, &git_dir)
            .await
            .unwrap();
        assert!(prep.clean);
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/feature/clean"], &root),
            clean_sha,
            "prepare_update must not push before the check passes"
        );
        assert_eq!(
            std::fs::read_to_string(repo_dir.join(".github/workflows/ci.yml")).unwrap(),
            "name: ci\n"
        );

        // Editing that workflow in the merge result is refused.
        std::fs::write(repo_dir.join(".github/workflows/ci.yml"), "name: evil\n").unwrap();
        let err = gh
            .finish_conflict("feature/clean", &clean_sha, "Update with main", &repo_dir, &git_dir)
            .await
            .unwrap_err();
        assert!(err.to_string().contains(".github/workflows"), "{err}");
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/feature/clean"], &root),
            clean_sha
        );

        // Adding a workflow file that main does not have is refused too.
        std::fs::write(repo_dir.join(".github/workflows/ci.yml"), "name: ci\n").unwrap();
        std::fs::write(repo_dir.join(".github/workflows/extra.yml"), "name: extra\n").unwrap();
        let err = gh
            .finish_conflict("feature/clean", &clean_sha, "Update with main", &repo_dir, &git_dir)
            .await
            .unwrap_err();
        assert!(err.to_string().contains(".github/workflows"), "{err}");
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/feature/clean"], &root),
            clean_sha
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn workflow_text_reads_default_branch_file() {
        let (api, _state) = spawn_standin().await;
        let gh = GitHub::new(&api, "o", "r", "tf", 1, test_key()).unwrap();
        assert_eq!(gh.workflow_text().await.unwrap(), "check: cargo test\n");
    }

    #[tokio::test]
    async fn merge_default_into_branch_clean_moved_and_already_up_to_date() {
        let root = std::env::temp_dir().join(format!(
            "tf-merge-update-test-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let seed = root.join("seed");
        std::fs::create_dir_all(&seed).unwrap();
        let bare = root.join("remotes/o/r.git");
        std::fs::create_dir_all(bare.parent().unwrap()).unwrap();
        git_cmd(&["init", "--bare", bare.to_str().unwrap()], &root);
        git_cmd(&["init", "-b", "main"], &seed);
        std::fs::write(seed.join("README.md"), "base\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "initial"], &seed);
        git_cmd(&["remote", "add", "origin", bare.to_str().unwrap()], &seed);
        git_cmd(&["push", "origin", "main"], &seed);
        git_cmd(&["checkout", "-b", "feature/x"], &seed);
        std::fs::write(seed.join("X.md"), "x\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "x"], &seed);
        git_cmd(&["push", "origin", "feature/x"], &seed);
        let branch_sha = git_cmd(&["rev-parse", "HEAD"], &seed);
        git_cmd(&["checkout", "main"], &seed);
        std::fs::write(seed.join("MAIN.md"), "main\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "main change"], &seed);
        git_cmd(&["push", "origin", "main"], &seed);
        let main_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

        let (api, _state) = spawn_standin().await;
        let gh = GitHub::new(&api, "o", "r", "tf", 1, test_key())
            .unwrap()
            .with_git_base(format!("file://{}", root.join("remotes").display()));
        let repo_dir = root.join("runs/1/repo");
        let git_dir = root.join("git/1");
        let res = gh
            .merge_default_into_branch("feature/x", &branch_sha, &repo_dir, &git_dir)
            .await
            .unwrap();
        assert!(res.clean);
        assert_eq!(res.head_sha, branch_sha);
        assert_ne!(res.new_sha, branch_sha);
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/feature/x"], &root),
            res.new_sha
        );
        let parents = git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-list", "--parents", "-n", "1", &res.new_sha], &root);
        let parts: Vec<&str> = parents.split_whitespace().collect();
        assert_eq!(parts.len(), 3, "{parents}");
        assert_eq!(parts[1], branch_sha);
        assert_eq!(parts[2], main_sha);
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "show", "feature/x:X.md"], &root),
            "x"
        );
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "show", "feature/x:MAIN.md"], &root),
            "main"
        );

        let head_after = res.new_sha.clone();
        let res2 = gh
            .merge_default_into_branch(
                "feature/x",
                &branch_sha,
                &root.join("runs/2/repo"),
                &root.join("git/2"),
            )
            .await
            .unwrap();
        assert!(res2.clean);
        assert_eq!(res2.head_sha, head_after);
        assert_eq!(res2.new_sha, head_after, "already up to date makes no commit");
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/feature/x"], &root),
            head_after
        );

        // A moved branch is refetched and redone, never force pushed.
        git_cmd(&["checkout", "-b", "feature/moved"], &seed);
        std::fs::write(seed.join("M.md"), "m\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "m"], &seed);
        git_cmd(&["push", "origin", "feature/moved"], &seed);
        let moved_old = git_cmd(&["rev-parse", "HEAD"], &seed);
        git_cmd(&["checkout", "main"], &seed);
        std::fs::write(seed.join("MAIN2.md"), "main2\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "main2"], &seed);
        git_cmd(&["push", "origin", "main"], &seed);
        let main2 = git_cmd(&["rev-parse", "HEAD"], &seed);
        git_cmd(&["checkout", "feature/moved"], &seed);
        std::fs::write(seed.join("USER.md"), "user\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "user push"], &seed);
        git_cmd(&["push", "origin", "feature/moved"], &seed);
        let moved_new = git_cmd(&["rev-parse", "HEAD"], &seed);
        let moved = gh
            .merge_default_into_branch(
                "feature/moved",
                &moved_old,
                &root.join("runs/3/repo"),
                &root.join("git/3"),
            )
            .await
            .unwrap();
        assert!(moved.clean);
        assert_eq!(moved.head_sha, moved_new, "refetched moved head");
        let parents = git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-list", "--parents", "-n", "1", &moved.new_sha], &root);
        let parts: Vec<&str> = parents.split_whitespace().collect();
        assert_eq!(parts[1], moved_new);
        assert_eq!(parts[2], main2);
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "show", "feature/moved:USER.md"], &root),
            "user"
        );

        // Already contains the base head: no commit and no error sentence.
        git_cmd(&["checkout", "main"], &seed);
        git_cmd(&["checkout", "-b", "feature/done"], &seed);
        git_cmd(&["push", "origin", "feature/done"], &seed);
        let done_sha = git_cmd(&["rev-parse", "HEAD"], &seed);
        let repo_done = root.join("runs/4/repo");
        std::fs::create_dir_all(&repo_done).unwrap();
        let prep = gh
            .prepare_conflict("feature/done", &done_sha, &repo_done, &root.join("git/4"))
            .await
            .unwrap();
        assert!(prep.clean);
        assert!(prep.up_to_date);
        assert_eq!(prep.new_sha, done_sha);
        let fin = gh
            .finish_conflict("feature/done", &done_sha, "Update with main", &repo_done, &root.join("git/5"))
            .await
            .unwrap();
        assert!(fin.up_to_date);
        assert_eq!(fin.new_sha, done_sha);
        let _ = std::fs::remove_dir_all(&root);
    }


    fn git_bot(args: &[&str], cwd: &Path) -> String {
        let out = StdCommand::new("git")
            .args(args)
            .current_dir(cwd)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("HOME", "/nonexistent")
            .env("GIT_AUTHOR_NAME", "tf-bot[bot]")
            .env("GIT_AUTHOR_EMAIL", "999+tf-bot[bot]@users.noreply.github.com")
            .env("GIT_COMMITTER_NAME", "tf-bot[bot]")
            .env("GIT_COMMITTER_EMAIL", "999+tf-bot[bot]@users.noreply.github.com")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    #[tokio::test]
    async fn real_git_guards_refuse_main_tree_and_lost_conflict_lines() {
        let root = std::env::temp_dir().join(format!(
            "tf-guard-real-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let seed = root.join("seed");
        std::fs::create_dir_all(&seed).unwrap();
        let bare = root.join("remotes/o/r.git");
        std::fs::create_dir_all(bare.parent().unwrap()).unwrap();
        git_cmd(&["init", "--bare", bare.to_str().unwrap()], &root);
        git_cmd(&["init", "-b", "main"], &seed);
        std::fs::write(seed.join("README.md"), "base\nline\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "initial"], &seed);
        let base = git_cmd(&["rev-parse", "HEAD"], &seed);
        git_cmd(&["remote", "add", "origin", bare.to_str().unwrap()], &seed);
        git_cmd(&["push", "origin", "main"], &seed);

        git_cmd(&["checkout", "-b", "feature/clean", &base], &seed);
        std::fs::write(seed.join("p.txt"), "pr work\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "pr work"], &seed);
        git_cmd(&["push", "origin", "feature/clean"], &seed);
        let clean_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

        git_cmd(&["checkout", "-b", "feature/conflict", &base], &seed);
        std::fs::write(seed.join("README.md"), "branch\nline\n").unwrap();
        std::fs::write(seed.join("p_only.txt"), "pr only\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "branch change"], &seed);
        git_cmd(&["push", "origin", "feature/conflict"], &seed);
        let conflict_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

        // Both sides change the same line; the combined line keeps all tokens.
        git_cmd(&["checkout", "-b", "feature/combined", &base], &seed);
        std::fs::write(seed.join("mod.py"), "from cart import total, item_count, average_price\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "pr import"], &seed);
        git_cmd(&["push", "origin", "feature/combined"], &seed);
        let combined_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

        git_cmd(&["checkout", "-b", "feature/space", &base], &seed);
        std::fs::write(seed.join("ws.py"), "y = 1\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "pr spacing"], &seed);
        git_cmd(&["push", "origin", "feature/space"], &seed);
        let space_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

        git_cmd(&["checkout", "main"], &seed);
        std::fs::write(seed.join("README.md"), "main\nline\n").unwrap();
        std::fs::write(seed.join("main.txt"), "main work\n").unwrap();
        std::fs::write(seed.join("mod.py"), "from cart import total, item_count, amount_saved\n").unwrap();
        std::fs::write(seed.join("ws.py"), "y =  1\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "main work"], &seed);
        git_cmd(&["push", "origin", "main"], &seed);
        let main_sha = git_cmd(&["rev-parse", "HEAD"], &seed);

        let (api, _state) = spawn_standin().await;
        let gh = GitHub::new(&api, "o", "r", "tf", 1, test_key())
            .unwrap()
            .with_git_base(format!("file://{}", root.join("remotes").display()));

        // A real clean merge keeps both sides' file content.
        let repo_dir = root.join("runs/clean/repo");
        let git_dir = root.join("git/clean");
        let prep = gh
            .prepare_update("feature/clean", &clean_sha, &repo_dir, &git_dir)
            .await
            .unwrap();
        assert!(prep.clean);
        assert_eq!(std::fs::read_to_string(repo_dir.join("p.txt")).unwrap(), "pr work\n");
        assert_eq!(std::fs::read_to_string(repo_dir.join("main.txt")).unwrap(), "main work\n");
        // Simulate the old bug: the work folder was replaced with main's tree.
        for entry in std::fs::read_dir(&repo_dir).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() { std::fs::remove_dir_all(&p).unwrap(); } else { std::fs::remove_file(&p).unwrap(); }
        }
        git_cmd(
            &[
                "--git-dir",
                git_dir.to_str().unwrap(),
                "--work-tree",
                repo_dir.to_str().unwrap(),
                "read-tree",
                &main_sha,
            ],
            &root,
        );
        git_cmd(
            &[
                "--git-dir",
                git_dir.to_str().unwrap(),
                "--work-tree",
                repo_dir.to_str().unwrap(),
                "checkout-index",
                "-a",
                "-f",
            ],
            &root,
        );
        let err = gh
            .finish_conflict("feature/clean", &clean_sha, "Update with main", &repo_dir, &git_dir)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("does not match git"), "{err}");
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/feature/clean"], &root),
            clean_sha,
            "refused push leaves branch as it was"
        );

        // A proper clean merge is accepted and keeps content on both sides.
        let repo_dir = root.join("runs/clean2/repo");
        let git_dir = root.join("git/clean2");
        let prep = gh
            .prepare_update("feature/clean", &clean_sha, &repo_dir, &git_dir)
            .await
            .unwrap();
        assert!(prep.clean);
        let fin = gh
            .finish_conflict("feature/clean", &clean_sha, "Update with main", &repo_dir, &git_dir)
            .await
            .unwrap();
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:p.txt", fin.new_sha)], &root),
            "pr work"
        );
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:main.txt", fin.new_sha)], &root),
            "main work"
        );

        // Conflict resolution that loses a non-conflict PR file is refused.
        let c_repo = root.join("runs/conflict/repo");
        let c_git = root.join("git/conflict");
        let prep = gh
            .prepare_conflict("feature/conflict", &conflict_sha, &c_repo, &c_git)
            .await
            .unwrap();
        assert!(!prep.clean);
        assert_eq!(prep.conflict_files, vec!["README.md"]);
        std::fs::write(c_repo.join("README.md"), "branch\nmain\nline\n").unwrap();
        std::fs::remove_file(c_repo.join("p_only.txt")).unwrap();
        let err = gh
            .finish_conflict("feature/conflict", &conflict_sha, "Resolve conflict", &c_repo, &c_git)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("LOST_LINES:"), "{err}");
        assert!(err.to_string().contains("p_only.txt"), "{err}");
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/feature/conflict"], &root),
            conflict_sha
        );

        // Conflict resolution that loses a line added by main is refused.
        std::fs::write(c_repo.join("p_only.txt"), "pr only\n").unwrap();
        std::fs::write(c_repo.join("README.md"), "branch\nline\n").unwrap();
        let err = gh
            .finish_conflict("feature/conflict", &conflict_sha, "Resolve conflict", &c_repo, &c_git)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("LOST_LINES:"), "{err}");
        assert!(err.to_string().contains("main"), "{err}");
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/feature/conflict"], &root),
            conflict_sha
        );

        // Keeping both sides is accepted.
        std::fs::write(c_repo.join("README.md"), "branch\nmain\nline\n").unwrap();
        let fin = gh
            .finish_conflict("feature/conflict", &conflict_sha, "Resolve conflict", &c_repo, &c_git)
            .await
            .unwrap();
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:README.md", fin.new_sha)], &root),
            "branch\nmain\nline"
        );
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:p_only.txt", fin.new_sha)], &root),
            "pr only"
        );

        // Both sides edited the same line: a combined line with all tokens is not a loss.
        let m_repo = root.join("runs/combined/repo");
        let m_git = root.join("git/combined");
        let prep = gh
            .prepare_conflict("feature/combined", &combined_sha, &m_repo, &m_git)
            .await
            .unwrap();
        assert!(!prep.clean);
        assert_eq!(prep.conflict_files, vec!["mod.py"]);
        std::fs::write(
            m_repo.join("mod.py"),
            "from cart import total, item_count, amount_saved, average_price\n",
        )
        .unwrap();
        let fin = gh
            .finish_conflict("feature/combined", &combined_sha, "Resolve import", &m_repo, &m_git)
            .await
            .unwrap();
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:mod.py", fin.new_sha)], &root),
            "from cart import total, item_count, amount_saved, average_price"
        );
        // Whitespace-only difference is not a loss.
        let s_repo = root.join("runs/space/repo");
        let s_git = root.join("git/space");
        let prep = gh
            .prepare_conflict("feature/space", &space_sha, &s_repo, &s_git)
            .await
            .unwrap();
        assert!(!prep.clean);
        std::fs::write(s_repo.join("ws.py"), "y = 1\n").unwrap();
        let fin = gh
            .finish_conflict("feature/space", &space_sha, "Resolve spacing", &s_repo, &s_git)
            .await
            .unwrap();
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:ws.py", fin.new_sha)], &root),
            "y = 1"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn real_git_repair_restores_clean_conflict_and_dropped_tests() {
        let root = std::env::temp_dir().join(format!(
            "tf-repair-real-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let seed = root.join("seed");
        std::fs::create_dir_all(&seed).unwrap();
        let bare = root.join("remotes/o/r.git");
        std::fs::create_dir_all(bare.parent().unwrap()).unwrap();
        git_cmd(&["init", "--bare", bare.to_str().unwrap()], &root);
        git_cmd(&["init", "-b", "main"], &seed);
        std::fs::write(seed.join("README.md"), "base\n").unwrap();
        std::fs::write(seed.join("docs_placeholder.txt"), "base\n").unwrap();
        std::fs::create_dir_all(seed.join("docs")).unwrap();
        std::fs::write(seed.join("docs/PRICING.md"), "base\n").unwrap();
        std::fs::write(seed.join("test_cart.py"), "def test_base():\n    pass\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "initial"], &seed);
        let base = git_cmd(&["rev-parse", "HEAD"], &seed);
        git_cmd(&["remote", "add", "origin", bare.to_str().unwrap()], &seed);
        git_cmd(&["push", "origin", "main"], &seed);

        // Clean PR branch that later got a bad bot merge with main's tree.
        git_cmd(&["checkout", "-b", "feature/clean", &base], &seed);
        std::fs::write(seed.join("clean.txt"), "clean work\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "clean work"], &seed);
        git_cmd(&["push", "origin", "feature/clean"], &seed);
        let clean_p1 = git_cmd(&["rev-parse", "HEAD"], &seed);

        // Conflict PR branch.
        git_cmd(&["checkout", "-b", "feature/conflict", &base], &seed);
        std::fs::write(seed.join("docs/PRICING.md"), "pr pricing\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "pr pricing"], &seed);
        git_cmd(&["push", "origin", "feature/conflict"], &seed);
        let conflict_p1 = git_cmd(&["rev-parse", "HEAD"], &seed);

        // PR branch whose bot merge dropped main's new tests while keeping its own change.
        git_cmd(&["checkout", "-b", "feature/tests", &base], &seed);
        std::fs::write(seed.join("cart.py"), "def apply_discount(total, percent):\n    return total * (100 - percent) / 100\n").unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "pr cart change"], &seed);
        git_cmd(&["push", "origin", "feature/tests"], &seed);
        let tests_p1 = git_cmd(&["rev-parse", "HEAD"], &seed);

        // Main moves with clean work, pricing change and new tests.
        git_cmd(&["checkout", "main"], &seed);
        std::fs::write(seed.join("main.txt"), "main work\n").unwrap();
        std::fs::write(seed.join("docs/PRICING.md"), "main pricing\n").unwrap();
        std::fs::write(
            seed.join("test_cart.py"),
            "def test_base():\n    pass\n\ndef test_discount_percent():\n    pass\n\ndef test_negative_discount_surcharge():\n    pass\n\ndef test_discount_percent_sum():\n    pass\n",
        )
        .unwrap();
        git_cmd(&["add", "."], &seed);
        git_cmd(&["commit", "-m", "main moves"], &seed);
        git_cmd(&["push", "origin", "main"], &seed);
        let main_sha = git_cmd(&["rev-parse", "HEAD"], &seed);
        let main_tree = git_cmd(&["rev-parse", "HEAD^{tree}"], &seed);
        let tests_p1_tree = git_cmd(&["rev-parse", &format!("{}^{{tree}}", tests_p1)], &seed);
        let conflict_p1_tree = git_cmd(&["rev-parse", &format!("{}^{{tree}}", conflict_p1)], &seed);

        // Bad bot merges: clean/conflict got main's tree; tests got a conflict resolution missing main's tests.
        let bad_clean = git_bot(
            &["commit-tree", &main_tree, "-p", &clean_p1, "-p", &main_sha, "-m", "Merge main into feature/clean"],
            &seed,
        );
        git_cmd(&["push", "origin", &format!("{}:refs/heads/feature/clean", bad_clean)], &seed);
        let bad_conflict = git_bot(
            &["commit-tree", &conflict_p1_tree, "-p", &conflict_p1, "-p", &main_sha, "-m", "Merge main into feature/conflict"],
            &seed,
        );
        git_cmd(&["push", "origin", &format!("{}:refs/heads/feature/conflict", bad_conflict)], &seed);
        let bad_tests = git_bot(
            &["commit-tree", &tests_p1_tree, "-p", &tests_p1, "-p", &main_sha, "-m", "Resolve conflicts with main"],
            &seed,
        );
        git_cmd(&["push", "origin", &format!("{}:refs/heads/feature/tests", bad_tests)], &seed);

        let (api, _state) = spawn_standin().await;
        let gh = GitHub::new(&api, "o", "r", "tf", 1, test_key())
            .unwrap()
            .with_git_base(format!("file://{}", root.join("remotes").display()));

        // Clean repair builds on current head with parents current head and main.
        let res = gh
            .repair_lost_changes(
                "feature/clean",
                &bad_clean,
                &root.join("runs/repair1/repo"),
                &root.join("git/repair1"),
                false,
            )
            .await
            .unwrap();
        let RepairOutcome::Restored { new_sha: clean_new, conflict: false, .. } = res else {
            panic!("expected clean restore, got {res:?}");
        };
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/feature/clean"], &root),
            clean_new
        );
        let parents = git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-list", "--parents", "-n", "1", &clean_new], &root);
        let parts: Vec<&str> = parents.split_whitespace().collect();
        assert_eq!(parts[1], bad_clean);
        assert_eq!(parts[2], main_sha);
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:clean.txt", clean_new)], &root),
            "clean work"
        );
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:main.txt", clean_new)], &root),
            "main work"
        );

        // Conflict repair restores the PR side and reports the conflict file.
        let res = gh
            .repair_lost_changes(
                "feature/conflict",
                &bad_conflict,
                &root.join("runs/repair2/repo"),
                &root.join("git/repair2"),
                false,
            )
            .await
            .unwrap();
        let RepairOutcome::Restored {
            new_sha: conflict_new,
            conflict: true,
            conflict_files,
            restored_base,
            merge_base,
            ..
        } = res else {
            panic!("expected conflict restore, got {res:?}");
        };
        assert_eq!(conflict_new, bad_conflict, "conflict repair must not push");
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/feature/conflict"], &root),
            bad_conflict,
            "branch stays untouched until the agent resolves"
        );
        assert!(conflict_files.iter().any(|f| f == "docs/PRICING.md"), "{conflict_files:?}");
        let prep = gh
            .prepare_repair_conflict(
                "feature/conflict",
                &bad_conflict,
                &restored_base,
                &main_sha,
                &merge_base,
                &root.join("runs/repair2/repo2"),
                &root.join("git/repair2b"),
            )
            .await
            .unwrap();
        assert!(!prep.clean);
        assert_eq!(prep.conflict_files, vec!["docs/PRICING.md"]);
        let conflicted = std::fs::read_to_string(root.join("runs/repair2/repo2/docs/PRICING.md")).unwrap();
        assert!(conflicted.contains("pr pricing"), "{conflicted}");
        assert!(conflicted.contains("main pricing"), "{conflicted}");
        assert!(conflicted.contains("<<<<<<<"), "{conflicted}");
        // Losing main's side is refused against the restored side.
        std::fs::write(root.join("runs/repair2/repo2/docs/PRICING.md"), "pr pricing\n").unwrap();
        let err = gh
            .finish_repair_conflict_ci(
                "feature/conflict",
                &bad_conflict,
                &restored_base,
                &main_sha,
                &merge_base,
                "Resolve conflict",
                &root.join("runs/repair2/repo2"),
                &root.join("git/repair2b"),
                false,
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("LOST_LINES:"), "{err}");
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/feature/conflict"], &root),
            bad_conflict
        );
        std::fs::write(
            root.join("runs/repair2/repo2/docs/PRICING.md"),
            "pr pricing\nmain pricing\n",
        )
        .unwrap();
        let fin = gh
            .finish_repair_conflict_ci(
                "feature/conflict",
                &bad_conflict,
                &restored_base,
                &main_sha,
                &merge_base,
                "Resolve conflict",
                &root.join("runs/repair2/repo2"),
                &root.join("git/repair2b"),
                false,
            )
            .await
            .unwrap();
        let resolved_sha = fin.0.new_sha;
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-parse", "refs/heads/feature/conflict"], &root),
            resolved_sha
        );
        let parents = git_cmd(&["--git-dir", bare.to_str().unwrap(), "rev-list", "--parents", "-n", "1", &resolved_sha], &root);
        let parts: Vec<&str> = parents.split_whitespace().collect();
        assert_eq!(parts[1], bad_conflict);
        assert_eq!(parts[2], main_sha);
        assert_eq!(
            git_cmd(&["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:docs/PRICING.md", resolved_sha)], &root),
            "pr pricing\nmain pricing"
        );

        // Dropped main tests are detected and restored on top of the PR's change.
        let res = gh
            .repair_lost_changes(
                "feature/tests",
                &bad_tests,
                &root.join("runs/repair3/repo"),
                &root.join("git/repair3"),
                false,
            )
            .await
            .unwrap();
        match res {
            RepairOutcome::Restored { new_sha, conflict: false, .. } => {
                let cart = git_cmd(
                    &["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:cart.py", new_sha)],
                    &root,
                );
                assert!(cart.contains("apply_discount"), "{cart}");
                let file = git_cmd(
                    &["--git-dir", bare.to_str().unwrap(), "show", &format!("{}:test_cart.py", new_sha)],
                    &root,
                );
                assert!(file.contains("test_discount_percent"), "{file}");
                assert!(file.contains("test_negative_discount_surcharge"), "{file}");
                assert!(file.contains("test_discount_percent_sum"), "{file}");
            }
            other => panic!("expected dropped tests to be repaired cleanly, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    #[ignore]
    async fn dry_run_repair_detection_on_local_bare() {
        let Ok(bare) = std::env::var("TF_DRY_BARE") else {
            return;
        };
        let (api, _state) = spawn_standin_with_user("tiny-factory-tcm[bot]").await;
        let base_root = std::path::Path::new(&bare).parent().unwrap().parent().unwrap();
        let gh = GitHub::new(&api, "o", "r", "tf", 1, test_key())
            .unwrap()
            .with_git_base(format!("file://{}", base_root.display()));
        let prs = [108u64, 109, 111, 126, 127, 128, 129, 131, 132, 134, 135, 138];
        let cwd = std::env::temp_dir();
        let mut flagged = Vec::new();
        let mut table = Vec::new();
        for n in prs {
            let branch = format!("dry-pr-{}", n);
            let head = git_cmd(
                &["--git-dir", &bare, "rev-parse", &format!("refs/heads/{}", branch)],
                &cwd,
            );
            let git_dir = std::env::temp_dir().join(format!(
                "tf-dry-detect-{}-{}",
                std::process::id(),
                n
            ));
            let det = gh.detect_repair(&branch, &head, &git_dir).await.unwrap();
            match det {
                Some(d) => {
                    flagged.push(n);
                    let stat = if d.clean {
                        let out = git_cmd(
                            &[
                                "--git-dir",
                                git_dir.to_str().unwrap(),
                                "diff",
                                "--numstat",
                                "refs/tf/detect-default",
                                &d.merge_tree,
                            ],
                            &cwd,
                        );
                        let mut add = 0i64;
                        let mut del = 0i64;
                        for line in out.lines() {
                            let mut parts = line.split_whitespace();
                            if let (Some(a), Some(del_n)) = (parts.next(), parts.next()) {
                                if let (Ok(a), Ok(d)) = (a.parse::<i64>(), del_n.parse::<i64>()) {
                                    add += a;
                                    del += d;
                                }
                            }
                        }
                        format!("+{add} -{del}")
                    } else {
                        format!("conflict:{}", d.conflict_files.join(","))
                    };
                    table.push(format!("PR {n}: flagged {} {stat}", &d.bad_commit[..7]));
                }
                None => table.push(format!("PR {n}: fine")),
            }
            let _ = std::fs::remove_dir_all(&git_dir);
        }
        for line in &table {
            eprintln!("{line}");
        }
        assert_eq!(flagged, vec![108, 109, 126, 127, 132, 134, 135]);
    }

}
