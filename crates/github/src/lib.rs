mod checks;
mod merge_guard;
mod refs;
mod conflicts;
mod checkout;
mod workflows;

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
    pub has_comments: bool,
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
    label_events: StdMutex<HashMap<u64, (String, LabelEvent)>>,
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
            label_events: StdMutex::new(HashMap::new()),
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
            .await?
            .get("slug")
            .and_then(as_str)
            .filter(|slug| !slug.is_empty())
            .ok_or_else(|| Error::Invalid("GitHub did not return the App identity.".into()))?
            .to_owned();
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
        let mut current = HashMap::new();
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
            let updated = value.get("updated_at").and_then(as_str).unwrap_or("");
            let cached = self.label_events.lock().unwrap().get(&number)
                .filter(|(stamp, _)| !updated.is_empty() && stamp == updated)
                .map(|(_, event)| event.clone());
            let labeled = match cached {
                Some(event) => event,
                None => self.latest_label(number, &token).await?,
            };
            if !updated.is_empty() && labeled.id != 0 {
                current.insert(number, (updated.to_owned(), labeled.clone()));
            }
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
                has_comments: value.get("comments").and_then(as_u64) != Some(0),
            });
        }
        *self.label_events.lock().unwrap() = current;
        Ok(issues)
    }

    async fn latest_label(&self, number: u64, token: &str) -> Result<LabelEvent, Error> {
        let events_url = self.api_url(&format!(
            "repos/{}/{}/issues/{}/events?per_page=100&page=1",
            enc(&self.owner),
            enc(&self.name),
            number
        ));
        let events = self.get_paged(&events_url, token).await?;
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
        Ok(match newest {
            Some((_, id, actor)) => LabelEvent { id, actor },
            None => LabelEvent { id: 0, actor: String::new() },
        })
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

    pub async fn factory_prs(&self, login: &str) -> Result<Vec<Pr>, Error> {
        if login.is_empty() {
            return Err(Error::Invalid("Missing GitHub App login.".into()));
        }
        let token = self.installation_token().await?;
        let url = self.api_url(&format!(
            "repos/{}/{}/pulls?state=all&per_page=100&page=1",
            enc(&self.owner), enc(&self.name)
        ));
        let repo = format!("{}/{}", self.owner, self.name);
        let values = self.get_paged(&url, &token).await?;
        Ok(values.iter().filter(|v| {
            v.pointer("/user/type").and_then(as_str) == Some("Bot")
                && v.pointer("/user/login").and_then(as_str).is_some_and(|u| u.eq_ignore_ascii_case(login))
                && v.pointer("/head/repo/full_name").and_then(as_str).is_some_and(|r| r.eq_ignore_ascii_case(&repo))
                && v.pointer("/head/ref").and_then(as_str).is_some_and(|b| b.starts_with("teeny-tiny/"))
        }).map(parse_pr).collect())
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

    pub async fn update_branch(&self, number: u64, expected_head_sha: &str) -> Result<(), Error> {
        let token = self.installation_token().await?;
        let url = self.api_url(&format!(
            "repos/{}/{}/pulls/{}/update-branch",
            enc(&self.owner),
            enc(&self.name),
            number
        ));
        self.put_json(
            &url,
            &token,
            &json!({ "expected_head_sha": expected_head_sha }),
        )
        .await?;
        Ok(())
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
mod tests;

#[cfg(test)]
mod reconstruction;
