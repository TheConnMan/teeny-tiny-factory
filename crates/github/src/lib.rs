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

fn word_tokens(s: &str) -> HashSet<&str> {
    s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|word| !word.is_empty()).collect()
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
    out.trim().chars().take(200).collect()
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
    pub merged_by: String,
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
            .user_agent("tiny-factory")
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

    fn repo(&self, path: &str) -> String {
        let root = format!("{}/repos/{}/{}", self.api, enc(&self.owner), enc(&self.name));
        if path.is_empty() { root } else { format!("{root}/{path}") }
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
                let url = self.repo("installation");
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
        let req = self.request(self.client.post(url), &jwt);
        let value = response_json(self.send_checked(req, &[&jwt]).await?).await?;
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
        let header = |key: &str| headers.get(key).and_then(|v| v.to_str().ok()).map(str::trim);
        let retry_after = header("retry-after").and_then(|s| s.parse::<u64>().ok());
        let reset = header("x-ratelimit-reset").and_then(|s| s.parse::<i64>().ok());
        let remaining_zero = header("x-ratelimit-remaining") == Some("0");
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

    fn request(&self, req: RequestBuilder, token: &str) -> RequestBuilder {
        req.bearer_auth(token).header("Accept", "application/vnd.github+json")
    }

    async fn get_with_bearer(&self, url: &str, token: &str) -> Result<Value, Error> {
        let req = self.request(self.client.get(url), token);
        response_json(self.send_checked(req, &[token]).await?).await
    }

    async fn get_cached(&self, url: &str, token: &str) -> Result<(Value, Option<String>), Error> {
        let cached = self.etags.lock().unwrap().get(url).cloned();
        let mut req = self.request(self.client.get(url), token);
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
        let header = |key: &str| resp.headers().get(key).and_then(|v| v.to_str().ok()).map(String::from);
        let etag = header("etag");
        let link = header("link");
        let value = response_json(resp).await?;
        if let Some(etag) = etag {
            self.etags
                .lock()
                .unwrap()
                .insert(url.to_string(), (etag, value.clone(), link.clone()));
        }
        Ok((value, link))
    }

    async fn request_json(
        &self,
        method: reqwest::Method,
        url: &str,
        token: &str,
        body: &Value,
    ) -> Result<Value, Error> {
        let req = self.request(self.client.request(method, url), token).json(body);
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
        self.get_paged_object(first_url, token, "").await
    }

    async fn get_paged_object(&self, first_url: &str, token: &str, key: &str) -> Result<Vec<Value>, Error> {
        let mut items = Vec::new();
        let mut seen = HashSet::new();
        let api = reqwest::Url::parse(&self.api).map_err(|_| Error::Invalid("Invalid API URL".into()))?;
        let mut url = first_url.to_owned();
        loop {
            if !seen.insert(url.clone()) {
                return Err(Error::Invalid("GitHub returned a pagination loop".into()));
            }
            let (value, link) = self.get_cached(&url, token).await?;
            let arr = value.as_array().or_else(|| value.get(key).and_then(Value::as_array))
                .ok_or_else(|| Error::Invalid("GitHub did not return a list".into()))?;
            items.extend(arr.iter().cloned());
            let Some(next) = link.as_deref().and_then(next_link) else { break };
            let page = api.join(&next).map_err(|_| Error::Invalid("Invalid page URL".into()))?;
            if page.origin() != api.origin() {
                return Err(Error::Invalid("GitHub page changed origin".into()));
            }
            url = page.into();
        }
        Ok(items)
    }

    async fn workflows_at(&self, token: &str, ref_name: &str, version: &str) -> Result<(Option<bool>, String), Error> {
        let cache_key = format!("workflows:{ref_name}:{version}");
        if let Some((_, has, note)) = self.workflows_cache.lock().unwrap().get(&cache_key)
            .filter(|(at, _, _)| unix_now() - at < 300) {
            return Ok((note.is_empty().then_some(*has), note.clone()));
        }
        let url = self.repo(&format!("contents/.github/workflows?ref={}", enc(ref_name)));
        let yaml = |item: &Value| {
            let name = string(&item["name"]);
            name.ends_with(".yml") || name.ends_with(".yaml")
        };
        let has = match self.get_with_bearer(&url, token).await {
            Ok(value) => Some(match value.as_array() {
                Some(items) => items.iter().any(|i| i["type"].as_str().unwrap_or("file") == "file" && yaml(i)),
                None => yaml(&value),
            }),
            Err(Error::Invalid(_) | Error::Api { status: 404, .. }) => Some(false),
            Err(Error::Api { status: 403, .. }) => None,
            Err(e) => return Err(e),
        };
        let note = if has.is_none() {
            "The bot isn't allowed to read workflow files; look on GitHub."
        } else { "" };
        self.workflows_cache.lock().unwrap().insert(cache_key, (unix_now(), has.unwrap_or(true), note.into()));
        Ok((has, note.into()))
    }

    async fn default_branch(&self, token: &str) -> Result<String, Error> {
        if let Some(branch) = self.default_branch.lock().await.clone() {
            return Ok(branch);
        }
        let value = self.get_with_bearer(&self.repo(""), token).await?;
        let branch = value["default_branch"].as_str().unwrap_or("main").to_owned();
        *self.default_branch.lock().await = Some(branch.clone());
        Ok(branch)
    }

    async fn bot_identity(&self, token: &str) -> Result<BotIdentity, Error> {
        if let Some(bot) = self.bot.lock().await.clone() {
            return Ok(bot);
        }
        let user = self.get_with_bearer(&self.api_url("user"), token).await.unwrap_or_default();
        let (id, login) = if let Some(login) = user["login"].as_str().filter(|s| !s.is_empty()) {
            (as_u64(&user["id"]).unwrap_or(self.app_id), login.to_owned())
        } else {
            let app = self.get_with_bearer(&self.api_url("app"), &self.app_jwt()?).await?;
            let slug = app["slug"].as_str().filter(|s| !s.is_empty())
                .ok_or_else(|| Error::Invalid("GitHub did not return the App identity.".into()))?;
            (self.app_id, format!("{slug}[bot]"))
        };
        let bot = BotIdentity {
            email: format!("{id}+{login}@users.noreply.github.com"),
            login,
        };
        *self.bot.lock().await = Some(bot.clone());
        Ok(bot)
    }

    pub async fn labelled_issues(&self) -> Result<Vec<Issue>, Error> {
        let token = self.installation_token().await?;
        let url = self.repo(&format!("issues?state=open&labels={}&per_page=100&page=1", enc(&self.label)));
        let values = self.get_paged(&url, &token).await?;
        let mut issues = Vec::new();
        let mut current = HashSet::new();
        for value in values {
            if value.get("pull_request").is_some() || value["state"] == "closed" {
                continue;
            }
            if value["labels"].as_array().is_some_and(|labels| {
                !labels.iter().any(|l| l["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(&self.label)))
            }) {
                continue;
            }
            let Some(number) = as_u64(&value["number"]) else { continue };
            let updated = string(&value["updated_at"]);
            let cached = self.label_events.lock().unwrap().get(&number)
                .filter(|(stamp, _)| !updated.is_empty() && stamp == updated)
                .map(|(_, event)| event.clone());
            let labeled = match cached {
                Some(event) => event,
                None => self.latest_label(number, &token).await?,
            };
            if !updated.is_empty() && labeled.id != 0 {
                current.insert(number);
                self.label_events.lock().unwrap().insert(number, (updated.to_owned(), labeled.clone()));
            }
            issues.push(Issue {
                number,
                title: string(&value["title"]).into(),
                body: string(&value["body"]).into(),
                url: web_url(&value),
                author: string(&value["user"]["login"]).into(),
                created_at: created(&value),
                labeled,
                has_comments: value.get("comments").and_then(as_u64) != Some(0),
            });
        }
        self.label_events.lock().unwrap().retain(|id, _| current.contains(id));
        Ok(issues)
    }

    async fn latest_label(&self, number: u64, token: &str) -> Result<LabelEvent, Error> {
        let events_url = self.repo(&format!("issues/{}/events?per_page=100&page=1", number));
        let events = self.get_paged(&events_url, token).await?;
        let latest = events.iter().filter(|event| {
            let label = &event["label"];
            event["event"] == "labeled" && label["name"].as_str().or_else(|| label.as_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(&self.label))
        }).max_by_key(|event| (created(event), id(event)));
        Ok(LabelEvent {
            id: latest.map(id).unwrap_or_default(),
            actor: latest.map(|e| string(&e["actor"]["login"])).unwrap_or_default().into(),
        })
    }

    pub async fn comments(&self, number: u64) -> Result<Vec<Comment>, Error> {
        let token = self.installation_token().await?;
        let url = self.repo(&format!("issues/{}/comments?per_page=100&page=1", number));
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
        self.post_comment_as_token(number, &token, &full_body).await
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
        let req = self.client.post(url).header("Accept", "application/json").form(params);
        let value = response_json(self.send_checked(req, secrets).await?).await?;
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
        let expiry = |key: &str, previous: fn(&UserTokens) -> i64| {
            as_u64(&value[key]).map(|secs| now + secs as i64)
                .or_else(|| old_refresh.map(previous)).unwrap_or_default()
        };
        Ok(UserTokens {
            access_token,
            refresh_token,
            expires_at: expiry("expires_in", |o| o.expires_at),
            refresh_expires_at: expiry("refresh_token_expires_in", |o| o.refresh_expires_at),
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
        let url = self.repo(&format!("issues/{}/comments", number));
        let value = self
            .request_json(reqwest::Method::POST, &url, token, &json!({ "body": body }))
            .await?;
        Ok(parse_comment(&value))
    }

    pub async fn factory_prs(&self, login: &str) -> Result<Vec<Pr>, Error> {
        if login.is_empty() {
            return Err(Error::Invalid("Missing GitHub App login.".into()));
        }
        let token = self.installation_token().await?;
        let url = self.repo("pulls?state=all&per_page=100&page=1");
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
        let url = self.repo(&format!("pulls?state=all&head={}:{}&per_page=100&page=1", enc(&self.owner),
            enc(branch)));
        let values = self.get_paged(&url, &token).await?;
        Ok(values.iter().map(parse_pr).filter(|pr| pr.head_ref == branch).max_by_key(|pr| pr.number))
    }

    pub async fn open_pr_once(&self, branch: &str, title: &str, body: &str) -> Result<Pr, Error> {
        if let Some(pr) = self.find_pr(branch).await? {
            return Ok(pr);
        }
        let token = self.installation_token().await?;
        let base = self.default_branch(&token).await?;
        let url = self.repo("pulls");
        let payload = json!({
            "title": title,
            "body": body,
            "head": branch,
            "base": base,
            "draft": false,
        });
        match self.request_json(reqwest::Method::POST, &url, &token, &payload).await {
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
        let url = self.repo(&format!("pulls/{}", number));
        let (value, _) = self.get_cached(&url, &token).await?;
        Ok(parse_pr(&value))
    }

    pub async fn close_pr(&self, number: u64, sha: &str, branch: &str) -> Result<(), Error> {
        self.change_pr(number, branch, Some(sha)).await
    }

    pub async fn reopen_pr(&self, number: u64, branch: &str) -> Result<(), Error> {
        self.change_pr(number, branch, None).await
    }

    async fn change_pr(&self, number: u64, branch: &str, closing: Option<&str>) -> Result<(), Error> {
        let token = self.installation_token().await?;
        let default = self.default_branch(&token).await?;
        let pr = self.pr_details(number).await?;
        let state = match closing {
            Some(_) if pr.state != PrState::Open => return Err(Error::Refused("This pull request is not open".into())),
            Some(sha) if pr.head_sha != sha => return Err(moved()),
            Some(_) => "closed",
            None if pr.state == PrState::Merged => return Err(Error::Refused("This pull request is already merged".into())),
            None => "open",
        };
        if pr.head_ref != branch || pr.base_ref != default {
            return Err(Error::Refused("This pull request was not opened by the factory for this ticket".into()));
        }
        let url = self.repo(&format!("pulls/{number}"));
        match self.request_json(reqwest::Method::PATCH, &url, &token, &json!({"state": state})).await {
            Err(Error::Api { status: 422, message }) if closing.is_none() =>
                Err(Error::Refused(format!("GitHub could not reopen the pull request: {message}"))),
            other => other.map(|_| ()),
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
        let pr_url = self.repo(&format!("pulls/{}", number));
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
        let repo_url = self.repo("");
        let repo = self.get_with_bearer(&repo_url, &token).await.unwrap_or_else(|_| json!({}));
        let merge_url = format!("{pr_url}/merge");
        let mut last_err = Error::Refused("The repository does not allow any merge method for this pull request".into());
        for (method, setting) in [
            ("squash", "allow_squash_merge"),
            ("merge", "allow_merge_commit"),
            ("rebase", "allow_rebase_merge"),
        ] {
            if repo.get(setting).and_then(as_bool) == Some(false) {
                continue;
            }
            let payload = json!({
                "commit_title": strip_skip_ci(title),
                "commit_message": strip_skip_ci(message),
                "sha": sha,
                "merge_method": method,
            });
            let err = match self.request_json(reqwest::Method::PUT, &merge_url, &token, &payload).await {
                Ok(_) => return Ok(MergeOutcome::Merged),
                Err(e) => e,
            };
            if let Error::Api { status: 405 | 422, message } = &err {
                let low = message.to_ascii_lowercase();
                if !low.contains("not mergeable") && ["merge method", "not allowed", "not enabled"]
                    .iter().any(|s| low.contains(s)) {
                    last_err = err;
                    continue;
                }
            }
            let fresh = self.get_with_bearer(&pr_url, &token).await.ok().map(|v| parse_pr(&v));
            return map_merge_error(err, fresh.as_ref());
        }
        Err(last_err)
    }

    pub async fn update_branch(&self, number: u64, expected_head_sha: &str) -> Result<(), Error> {
        let token = self.installation_token().await?;
        let url = self.repo(&format!("pulls/{}/update-branch", number));
        self.request_json(reqwest::Method::PUT,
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
    let start = s.char_indices().rev().nth(max - 1).map_or(0, |(i, _)| i);
    s[start..].into()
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
    let trimmed = message.trim_end();
    match (trimmed, skip) {
        ("", true) => "[skip ci]\n".into(),
        ("", false) => "Update\n".into(),
        (_, true) if trimmed.lines().last().map(str::trim) != Some("[skip ci]") =>
            format!("{trimmed}\n\n[skip ci]\n"),
        _ => format!("{trimmed}\n"),
    }
}

type Tree = std::collections::BTreeMap<String, (String, String)>;

fn differs(base: &Tree, new: &Tree, select: impl Fn(&str) -> bool) -> bool {
    base.keys().chain(new.keys()).any(|p| select(p) && base.get(p) != new.get(p))
}

fn moved() -> Error {
    Error::Refused("The branch changed since you looked. Review it again".into())
}

fn parse_ls_tree(bytes: &[u8]) -> Result<Tree, Error> {
    let raw = std::str::from_utf8(bytes)
        .map_err(|_| Error::Refused("A tracked file name is not valid UTF-8".into()))?;
    let mut tree = Tree::new();
    for record in raw.split_terminator('\0') {
        let invalid = || Error::Git("Could not parse the base tree".into());
        let (info, path) = record.split_once('\t').ok_or_else(invalid)?;
        let mut fields = info.split_whitespace();
        let mode = fields.next().ok_or_else(invalid)?;
        let sha = fields.nth(1).ok_or_else(invalid)?;
        tree.insert(path.into(), (mode.into(), sha.into()));
    }
    Ok(tree)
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

fn symlink_target(root: &Path, dir: &Path, path: &Path) -> Result<PathBuf, Error> {
    let target = fs::read_link(path)
        .map_err(|_| Error::Refused("Could not read a symlink in the work tree".into()))?;
    let mut depth = dir.strip_prefix(root).unwrap_or(Path::new("")).components().count();
    for part in target.components() {
        match part {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir if depth > 0 => depth -= 1,
            _ => return Err(Error::Refused("A symlink points outside the repository".into())),
        }
    }
    Ok(target)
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
        if entry.file_name() == ".git" {
            remove_any(&path);
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .map_err(|_| Error::Refused("Could not resolve a work tree path".into()))?;
        let rel_str = rel
            .to_str()
            .ok_or_else(|| Error::Refused("A file name in the work tree is not valid UTF-8".into()))?
            .replace('\\', "/");
        if meta.file_type().is_symlink() {
            let target = symlink_target(root, dir, &path)?;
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

async fn response_json(resp: Response) -> Result<Value, Error> {
    let text = resp.text().await.map_err(|_| Error::Http("Could not read the response body".into()))?;
    serde_json::from_str(&text).map_err(|_| Error::Invalid("GitHub returned a response that was not valid JSON".into()))
}

fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn web_url(v: &Value) -> String {
    v["html_url"].as_str().unwrap_or_else(|| string(&v["url"])).into()
}

fn created(v: &Value) -> i64 {
    parse_rfc3339(string(&v["created_at"]))
}

fn id(v: &Value) -> u64 {
    as_u64(&v["id"]).unwrap_or_default()
}

fn parse_comment(v: &Value) -> Comment {
    let login = string(&v["user"]["login"]);
    Comment {
        id: id(v),
        author: login.into(),
        is_bot: string(&v["user"]["type"]).eq_ignore_ascii_case("bot") || login.ends_with("[bot]"),
        body: string(&v["body"]).into(),
        created_at: created(v),
        url: web_url(v),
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
    let conflict = "The pull request has conflicts that must be resolved";
    let blocked = "A required check or review is still needed";
    if pr.is_some_and(|p| p.state == PrState::Merged) {
        return Ok(MergeOutcome::AlreadyMerged);
    }
    let reason = if let Error::Api { status, message } = &err {
        let low = message.to_ascii_lowercase();
        let contains = |terms: &[&str]| terms.iter().any(|s| low.contains(s));
        if low.contains("already merged") {
            return Ok(MergeOutcome::AlreadyMerged);
        } else if low.contains("conflict") {
            conflict
        } else if (low.contains("required") && contains(&["check", "status", "review"]))
            || contains(&["protected branch", "blocked"]) {
            blocked
        } else if *status == 409 || contains(&["head branch was modified", "head sha", "sha does not match", "expected head"]) {
            return Err(moved());
        } else if *status == 403 && contains(&["permission", "not accessible by integration", "forbidden"]) {
            "The bot does not have permission to merge this pull request"
        } else {
            message
        }
    } else {
        match pr.map(|p| p.merge_state.as_str()) {
            Some("dirty") => conflict,
            Some("blocked") => blocked,
            Some("behind") => "The branch is behind the default branch and must be updated",
            _ => return Err(err),
        }
    };
    Err(Error::Refused(reason.into()))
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

fn parse_pr(v: &Value) -> Pr {
    let state = if v["merged"] == true || !v["merged_at"].is_null() {
        PrState::Merged
    } else if v["state"] == "open" {
        PrState::Open
    } else {
        PrState::Closed
    };
    Pr {
        merged_by: string(&v["merged_by"]["login"]).into(),
        number: as_u64(&v["number"]).unwrap_or_default(),
        url: web_url(v),
        state,
        head_sha: string(&v["head"]["sha"]).into(),
        mergeable: v["mergeable"].as_bool(),
        merge_state: string(&v["mergeable_state"]).into(),
        base_ref: string(&v["base"]["ref"]).into(),
        head_ref: string(&v["head"]["ref"]).into(),
        additions: as_u64(&v["additions"]).map(|n| n as i64),
        deletions: as_u64(&v["deletions"]).map(|n| n as i64),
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
    use time::{OffsetDateTime, format_description::well_known::Rfc3339};
    OffsetDateTime::parse(s.trim(), &Rfc3339).map_or(0, |t| t.unix_timestamp())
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

#[cfg(test)]
mod tests;

#[cfg(test)]
mod reconstruction;
