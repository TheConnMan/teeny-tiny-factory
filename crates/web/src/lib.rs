use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use axum::body::{Body, Bytes};
use axum::extract::{Path as AxPath, Query, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, COOKIE, ETAG, ORIGIN, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event as SseEvent, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use base64::Engine as _;
use futures_util::stream::unfold;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::broadcast;

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; img-src 'self' data:; connect-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'";
const SESSION_COOKIE: &str = "tf_session";
const SESSION_TTL: i64 = 12 * 60 * 60;
const OAUTH_COOKIE: &str = "tf_github_state";
const OAUTH_TTL: i64 = 10 * 60;

const APP_HTML: &str = include_str!("../static/app.html");
const APP_CSS: &str = include_str!("../static/app.css");
const APP_JS: &str = include_str!("../static/app.js");
const LOGIN_HTML: &str = include_str!("../static/login.html");
const FAVICON: &str = include_str!("../static/favicon.svg");
const FONTS_CSS: &str = include_str!("../static/fonts.css");
const THEMES_CSS: &str = include_str!("../static/themes.css");
const FONTS_TXT: &str = include_str!("../static/FONTS.txt");
macro_rules! fonts {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_bytes!(concat!("../static/", $name)) as &[u8])),*]
    };
}
const FONTS: &[(&str, &[u8])] = fonts![
    "font-archivo.woff2",
    "font-atkinson-hyperlegible-mono.woff2",
    "font-atkinson-hyperlegible-next.woff2",
    "font-b612.woff2",
    "font-barlow-condensed-400.woff2",
    "font-barlow-condensed-600.woff2",
    "font-cabin.woff2",
    "font-chakra-petch-400.woff2",
    "font-chakra-petch-600.woff2",
    "font-encode-sans-semi-condensed-400.woff2",
    "font-encode-sans-semi-condensed-600.woff2",
    "font-geist.woff2",
    "font-ibm-plex-sans.woff2",
    "font-jura.woff2",
    "font-literata.woff2",
    "font-michroma.woff2",
    "font-national-park.woff2",
    "font-overpass-mono.woff2",
    "font-overpass.woff2",
    "font-public-sans.woff2",
    "font-red-hat-mono.woff2",
    "font-sofia-sans-extra-condensed.woff2",
    "font-sofia-sans.woff2",
    "font-sora.woff2",
    "geist-mono.woff2",
];
const OFL: &str = include_str!("../static/OFL.txt");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserError {
    pub message: String,
    #[serde(default)]
    pub fields: HashMap<String, String>,
}

impl UserError {
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into(), fields: HashMap::new() }
    }
    pub fn field(mut self, name: impl Into<String>, message: impl Into<String>) -> Self {
        self.fields.insert(name.into(), message.into());
        self
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    TicketsChanged(Vec<Value>),
    Output { ticket: i64, line: Value },
}

#[async_trait]
pub trait Backend: Send + Sync {
    async fn state(&self) -> Value;
    async fn settings(&self) -> Value;
    async fn save_settings(&self, fields: HashMap<String, String>) -> Result<(), UserError>;
    async fn command(&self, command: &str, ticket: Option<i64>) -> Result<(), UserError>;
    async fn merge(&self, _ticket: u64, _sha: String, _login: String) -> Result<Value, UserError> {
        Err(UserError::new("Merging is not available."))
    }
    async fn cancel_merge(&self, _ticket: u64) -> Result<(), UserError> {
        Err(UserError::new("Cancelling a merge is not available."))
    }
    async fn close_pr(&self, _ticket: u64, _sha: String, _login: String) -> Result<(), UserError> {
        Err(UserError::new("Closing pull requests is not available."))
    }
    async fn reopen_pr(&self, _ticket: u64, _login: String) -> Result<(), UserError> {
        Err(UserError::new("Reopening pull requests is not available."))
    }
    async fn answer(
        &self,
        _ticket: u64,
        _text: String,
        _id: String,
        _login: String,
    ) -> Result<(), UserError> {
        Err(UserError::new("Answering is not available."))
    }
    async fn fix_conflict(&self, _ticket: u64, _sha: String) -> Result<(), UserError> {
        Err(UserError::new("Fixing conflicts is not available."))
    }
    async fn message(
        &self,
        _ticket: u64,
        _text: String,
        _id: String,
        _login: String,
    ) -> Result<(), UserError> {
        Err(UserError::new("Messaging is not available."))
    }
    async fn dismiss(&self, tickets: Vec<u64>, undo: bool) -> Result<(), UserError> {
        if undo {
            return Err(UserError::new("Undo is not available."));
        }
        for ticket in tickets {
            self.command("dismiss", Some(ticket as i64)).await?;
        }
        Ok(())
    }
    async fn output(&self, ticket: i64, after: i64) -> Vec<Value>;
    fn subscribe(&self) -> broadcast::Receiver<Event>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginResult {
    Ok,
    Invalid,
    Throttled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GithubLoginError {
    Denied,
    NotAllowed,
    Refused(String),
}

#[async_trait]
pub trait Login: Send + Sync {
    async fn authenticate(&self, username: &str, password: &str) -> LoginResult;
    fn github_enabled(&self) -> bool {
        false
    }
    async fn github_authorize_url(
        &self,
        _state: &str,
        _code_challenge: &str,
    ) -> Result<String, String> {
        Err("GitHub login is not configured.".into())
    }
    async fn github_exchange(
        &self,
        _code: &str,
        _code_verifier: &str,
    ) -> Result<String, GithubLoginError> {
        Err(GithubLoginError::Refused(
            "GitHub login is not configured.".into(),
        ))
    }
    async fn github_sign_out(&self, _login: &str) {}
}

pub struct PasswordLogin {
    users: HashMap<String, String>,
    attempts: Mutex<HashMap<String, Attempts>>,
    max_failures: u32,
    window_secs: i64,
    lock_secs: i64,
}

struct Attempts {
    failures: u32,
    first_at: i64,
    locked_until: i64,
}

impl PasswordLogin {
    pub fn new(users: impl IntoIterator<Item = (impl Into<String>, impl Into<String>)>) -> Self {
        Self {
            users: users.into_iter().map(|(u, p)| (u.into(), p.into())).collect(),
            attempts: Mutex::new(HashMap::new()),
            max_failures: 5,
            window_secs: 600,
            lock_secs: 60,
        }
    }
    pub fn is_empty(&self) -> bool {
        self.users.is_empty()
    }
    pub fn limits(mut self, max_failures: u32, window_secs: i64, lock_secs: i64) -> Self {
        self.max_failures = max_failures;
        self.window_secs = window_secs;
        self.lock_secs = lock_secs;
        self
    }
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    let n = a.len().max(b.len());
    let mut diff = (a.len() ^ b.len()) as u8;
    for i in 0..n {
        let x = *a.get(i).unwrap_or(&0);
        let y = *b.get(i).unwrap_or(&0);
        diff |= x ^ y;
    }
    diff == 0
}

#[async_trait]
impl Login for PasswordLogin {
    async fn authenticate(&self, username: &str, password: &str) -> LoginResult {
        let now = now();
        {
            let mut map = self.attempts.lock().unwrap();
            let entry = map.entry(username.to_string()).or_insert(Attempts {
                failures: 0,
                first_at: now,
                locked_until: 0,
            });
            if entry.locked_until > now {
                return LoginResult::Throttled;
            }
            if now - entry.first_at > self.window_secs {
                entry.failures = 0;
                entry.first_at = now;
            }
        }
        let expected = self.users.get(username).map(String::as_str).unwrap_or("");
        let user_ok = self.users.contains_key(username);
        let pass_ok = ct_eq(expected.as_bytes(), password.as_bytes());
        let ok = user_ok && pass_ok && !expected.is_empty();
        let mut map = self.attempts.lock().unwrap();
        if ok {
            map.remove(username);
            return LoginResult::Ok;
        }
        let entry = map.entry(username.to_string()).or_insert(Attempts {
            failures: 0,
            first_at: now,
            locked_until: 0,
        });
        entry.failures += 1;
        if entry.failures >= self.max_failures {
            entry.locked_until = now + self.lock_secs;
            entry.failures = 0;
            entry.first_at = now;
        }
        LoginResult::Invalid
    }
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    let mut out = String::with_capacity(bytes * 2);
    for b in buf {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

#[derive(Clone, Serialize, Deserialize)]
struct Session {
    token: String,
    username: String,
    csrf: String,
    expires_at: i64,
}

#[derive(Default)]
struct SessionStore {
    sessions: HashMap<String, Session>,
    file: Option<PathBuf>,
}

impl SessionStore {
    fn load(file: Option<PathBuf>) -> Self {
        let mut store = Self { sessions: HashMap::new(), file };
        if let Some(path) = &store.file {
            if let Ok(text) = std::fs::read_to_string(path) {
                if let Ok(list) = serde_json::from_str::<Vec<Session>>(&text) {
                    let t = now();
                    for s in list {
                        if s.expires_at > t {
                            store.sessions.insert(s.token.clone(), s);
                        }
                    }
                }
            }
        }
        store
    }
    fn persist(&self) {
        if let Some(path) = &self.file {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let list: Vec<&Session> = self.sessions.values().collect();
            if let Ok(text) = serde_json::to_string(&list) {
                let tmp = path.with_extension("tmp");
                if std::fs::write(&tmp, text).is_ok() {
                    let _ = std::fs::rename(&tmp, path);
                }
            }
        }
    }
    fn prune(&mut self) {
        let t = now();
        let before = self.sessions.len();
        self.sessions.retain(|_, s| s.expires_at > t);
        if self.sessions.len() != before {
            self.persist();
        }
    }
    fn create(&mut self, username: &str) -> Session {
        self.prune();
        let s = Session {
            token: random_hex(32),
            username: username.to_string(),
            csrf: random_hex(16),
            expires_at: now() + SESSION_TTL,
        };
        self.sessions.insert(s.token.clone(), s.clone());
        self.persist();
        s
    }
    fn get(&mut self, token: &str) -> Option<Session> {
        self.prune();
        self.sessions.get(token).cloned()
    }
    fn remove(&mut self, token: &str) {
        if self.sessions.remove(token).is_some() {
            self.persist();
        }
    }
}

pub struct Web {
    backend: Arc<dyn Backend>,
    login: Arc<dyn Login>,
    origins: Vec<String>,
    session_file: Option<PathBuf>,
    max_streams: usize,
    keepalive_secs: u64,
    github_rate_max: usize,
    github_rate_window: i64,
    github_state_ttl: i64,
}

impl Web {
    pub fn new(backend: Arc<dyn Backend>, login: Arc<dyn Login>) -> Self {
        Self {
            backend,
            login,
            origins: Vec::new(),
            session_file: None,
            max_streams: 20,
            keepalive_secs: 15,
            github_rate_max: 20,
            github_rate_window: 60,
            github_state_ttl: OAUTH_TTL,
        }
    }
    pub fn origins(mut self, origins: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.origins = origins.into_iter().map(|o| normalize_origin(&o.into())).collect();
        self
    }
    pub fn session_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.session_file = Some(path.into());
        self
    }
    pub fn max_streams(mut self, n: usize) -> Self {
        self.max_streams = n;
        self
    }
    pub fn keepalive_secs(mut self, n: u64) -> Self {
        self.keepalive_secs = n;
        self
    }
    pub fn github_limits(mut self, max: usize, window_secs: i64) -> Self {
        self.github_rate_max = max.max(1);
        self.github_rate_window = window_secs.max(1);
        self
    }
    pub fn github_state_ttl(mut self, secs: i64) -> Self {
        self.github_state_ttl = secs.max(0);
        self
    }
    pub fn into_router(self) -> Router {
        let store = SessionStore::load(self.session_file);
        let state = AppState {
            backend: self.backend,
            login: self.login,
            sessions: Arc::new(Mutex::new(store)),
            origins: Arc::new(self.origins),
            streams: Arc::new(AtomicUsize::new(0)),
            max_streams: self.max_streams,
            keepalive_secs: self.keepalive_secs,
            oauth_states: Arc::new(Mutex::new(HashMap::new())),
            github_start_limit: Arc::new(Mutex::new(RateWindow::new(
                self.github_rate_max,
                self.github_rate_window,
            ))),
            github_callback_limit: Arc::new(Mutex::new(RateWindow::new(
                self.github_rate_max,
                self.github_rate_window,
            ))),
            github_state_ttl: self.github_state_ttl,
        };
        Router::new()
            .route("/healthz", get(healthz))
            .route("/", get(page))
            .route("/t/{n}", get(page))
            .route("/admin", get(page))
            .route("/login", get(login_get).post(login_post))
            .route("/logout", post(logout))
            .route("/auth/github", get(github_start))
            .route("/auth/github/callback", get(github_callback))
            .route("/favicon.ico", get(favicon))
            .route("/static/{file}", get(static_file))
            .route("/api/state", get(api_state))
            .route("/api/settings", get(api_settings_get).post(api_settings_post))
            .route("/api/stop", post(cmd_stop))
            .route("/api/merge", post(cmd_merge))
            .route("/api/merge/cancel", post(cmd_merge_cancel))
            .route("/api/close", post(cmd_close))
            .route("/api/reopen", post(cmd_reopen))
            .route("/api/answer", post(cmd_answer))
            .route("/api/message", post(cmd_message))
            .route("/api/fix-conflict", post(cmd_fix_conflict))
            .route("/api/retry", post(cmd_retry))
            .route("/api/pause", post(cmd_pause))
            .route("/api/resume", post(cmd_resume))
            .route("/tickets/{n}/dismiss", post(cmd_dismiss))
            .route("/api/dismiss", post(api_dismiss))
            .route("/api/undismiss", post(api_undismiss))
            .route("/tickets/{n}/run-ci", post(cmd_run_ci))
            .route("/api/output", get(api_output))
            .route("/api/stream", get(api_stream))
            .with_state(state)
            .layer(middleware::from_fn(security_headers))
    }
}

fn normalize_origin(o: &str) -> String {
    o.trim().trim_end_matches('/').to_ascii_lowercase()
}

#[derive(Clone)]
struct AppState {
    backend: Arc<dyn Backend>,
    login: Arc<dyn Login>,
    sessions: Arc<Mutex<SessionStore>>,
    origins: Arc<Vec<String>>,
    streams: Arc<AtomicUsize>,
    max_streams: usize,
    keepalive_secs: u64,
    oauth_states: Arc<Mutex<HashMap<String, OAuthState>>>,
    github_start_limit: Arc<Mutex<RateWindow>>,
    github_callback_limit: Arc<Mutex<RateWindow>>,
    github_state_ttl: i64,
}

struct OAuthState {
    cookie: String,
    verifier: String,
    expires_at: i64,
}

struct RateWindow {
    hits: VecDeque<i64>,
    max: usize,
    window_secs: i64,
}

impl RateWindow {
    fn new(max: usize, window_secs: i64) -> Self {
        Self {
            hits: VecDeque::new(),
            max,
            window_secs,
        }
    }
    fn allow(&mut self, now: i64) -> bool {
        while self
            .hits
            .front()
            .is_some_and(|t| now - *t >= self.window_secs)
        {
            self.hits.pop_front();
        }
        if self.hits.len() >= self.max {
            return false;
        }
        self.hits.push_back(now);
        true
    }
}

async fn security_headers(req: axum::extract::Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert("content-security-policy", HeaderValue::from_static(CSP));
    h.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    h.insert("referrer-policy", HeaderValue::from_static("same-origin"));
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

fn json_resp(status: StatusCode, v: Value) -> Response {
    let body = serde_json::to_vec(&v).unwrap_or_else(|_| b"{}".to_vec());
    let mut res = Response::new(Body::from(body));
    *res.status_mut() = status;
    res.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("application/json; charset=utf-8"));
    res.headers_mut().insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

fn json_error(status: StatusCode, message: &str) -> Response {
    json_resp(status, json!({"ok": false, "error": message}))
}

fn html_resp(status: StatusCode, body: String) -> Response {
    let mut res = Response::new(Body::from(body));
    *res.status_mut() = status;
    res.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
    res
}

fn cookie_value(headers: &HeaderMap, wanted: &str) -> Option<String> {
    for value in headers.get_all(COOKIE) {
        let text = value.to_str().ok()?;
        for part in text.split(';') {
            let part = part.trim();
            if let Some((name, val)) = part.split_once('=') {
                if name.trim() == wanted {
                    return Some(val.trim().to_string());
                }
            }
        }
    }
    None
}

fn cookie_token(headers: &HeaderMap) -> Option<String> {
    cookie_value(headers, SESSION_COOKIE)
}

fn session_cookie(headers: &HeaderMap, token: &str) -> String {
    let mut cookie = format!(
        "{}={}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}",
        SESSION_COOKIE, token, SESSION_TTL
    );
    if is_https(headers) {
        cookie.push_str("; Secure");
    }
    cookie
}

fn pkce_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest)
}

fn auth(st: &AppState, headers: &HeaderMap) -> Option<Session> {
    let token = cookie_token(headers)?;
    st.sessions.lock().unwrap().get(&token)
}

fn session_valid(sessions: &Arc<Mutex<SessionStore>>, token: &str) -> bool {
    sessions.lock().unwrap().get(token).is_some()
}

fn origin_ok(st: &AppState, headers: &HeaderMap) -> bool {
    match headers.get(ORIGIN).and_then(|v| v.to_str().ok()) {
        Some(o) => st.origins.iter().any(|allowed| allowed == &normalize_origin(o)),
        None => false,
    }
}

fn origin_allowed_if_present(st: &AppState, headers: &HeaderMap) -> bool {
    match headers.get(ORIGIN).and_then(|v| v.to_str().ok()) {
        Some(o) => st.origins.iter().any(|allowed| allowed == &normalize_origin(o)),
        None => true,
    }
}

fn is_https(headers: &HeaderMap) -> bool {
    if let Some(proto) = headers.get("x-forwarded-proto").and_then(|v| v.to_str().ok()) {
        if proto.split(',').next().unwrap_or("").trim().eq_ignore_ascii_case("https") {
            return true;
        }
    }
    if let Some(o) = headers.get(ORIGIN).and_then(|v| v.to_str().ok()) {
        if o.to_ascii_lowercase().starts_with("https://") {
            return true;
        }
    }
    false
}

fn parse_form(bytes: &Bytes) -> HashMap<String, String> {
    form_urlencoded::parse(bytes).into_owned().collect()
}

fn check_post(st: &AppState, headers: &HeaderMap, fields: &HashMap<String, String>) -> Result<Session, Response> {
    let sess = auth(st, headers).ok_or_else(|| json_error(StatusCode::UNAUTHORIZED, "Sign in required."))?;
    if !origin_ok(st, headers) {
        return Err(json_error(StatusCode::FORBIDDEN, "Cross-site request refused."));
    }
    let csrf = fields.get("csrf").map(String::as_str).unwrap_or("");
    if !ct_eq(csrf.as_bytes(), sess.csrf.as_bytes()) {
        return Err(json_error(StatusCode::FORBIDDEN, "Invalid form token."));
    }
    Ok(sess)
}

fn hash_hex(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}", h)
}

fn etag_matches(headers: &HeaderMap, etag: &str) -> bool {
    let Some(raw) = headers.get("if-none-match").and_then(|v| v.to_str().ok()) else { return false };
    raw.split(',').any(|part| {
        let p = part.trim().trim_start_matches("W/").trim();
        p == etag || p == "*"
    })
}

async fn healthz() -> Response {
    let mut res = Response::new(Body::from("ok\n"));
    res.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"));
    res
}

async fn page(State(st): State<AppState>, headers: HeaderMap) -> Response {
    if auth(&st, &headers).is_none() {
        return redirect("/login");
    }
    html_resp(StatusCode::OK, APP_HTML.to_string())
}

fn redirect(location: &str) -> Response {
    let mut res = Response::new(Body::empty());
    *res.status_mut() = StatusCode::SEE_OTHER;
    if let Ok(v) = HeaderValue::from_str(location) {
        res.headers_mut().insert("location", v);
    }
    res
}

async fn favicon() -> Response {
    let mut res = Response::new(Body::from(FAVICON.to_string()));
    res.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("image/svg+xml"));
    res
}

async fn static_file(AxPath(file): AxPath<String>) -> Response {
    match file.as_str() {
        "app.css" => text_file(APP_CSS, "text/css; charset=utf-8"),
        "fonts.css" => text_file(FONTS_CSS, "text/css; charset=utf-8"),
        "themes.css" => text_file(THEMES_CSS, "text/css; charset=utf-8"),
        "FONTS.txt" => text_file(FONTS_TXT, "text/plain; charset=utf-8"),
        "app.js" => text_file(APP_JS, "text/javascript; charset=utf-8"),
        "favicon.svg" => text_file(FAVICON, "image/svg+xml"),
        "OFL.txt" => text_file(OFL, "text/plain; charset=utf-8"),
        name => match FONTS.iter().find(|(n, _)| *n == name) {
            Some((_, bytes)) => {
                let mut res = Response::new(Body::from(*bytes));
                res.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("font/woff2"));
                res
            }
            None => html_resp(StatusCode::NOT_FOUND, "Not found".to_string()),
        },
    }
}

fn text_file(text: &str, content_type: &'static str) -> Response {
    let mut res = Response::new(Body::from(text.to_string()));
    res.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_str(content_type).unwrap());
    res
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

fn login_page(st: &AppState, error: Option<&str>) -> String {
    let error_html = error.map(escape_html).unwrap_or_default();
    let github = if st.login.github_enabled() {
        r#"<a class="btn" href="/auth/github">Continue with GitHub</a>"#
    } else {
        ""
    };
    LOGIN_HTML
        .replace("{{error}}", &error_html)
        .replace("{{hidden}}", "")
        .replace("{{github}}", github)
}

async fn login_get(State(st): State<AppState>) -> Response {
    html_resp(StatusCode::OK, login_page(&st, None))
}

async fn login_post(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    if !origin_allowed_if_present(&st, &headers) {
        return html_resp(StatusCode::FORBIDDEN, login_page(&st, Some("Cross-site sign-in refused.")));
    }
    let fields = parse_form(&body);
    let username = fields.get("username").map(String::as_str).unwrap_or("").trim();
    let password = fields.get("password").map(String::as_str).unwrap_or("");
    match st.login.authenticate(username, password).await {
        LoginResult::Ok => {
            let sess = st.sessions.lock().unwrap().create(username);
            let cookie = session_cookie(&headers, &sess.token);
            let mut res = redirect("/");
            res.headers_mut().append(SET_COOKIE, HeaderValue::from_str(&cookie).unwrap());
            res
        }
        LoginResult::Invalid => html_resp(StatusCode::UNAUTHORIZED, login_page(&st, Some("Wrong username or password."))),
        LoginResult::Throttled => html_resp(StatusCode::TOO_MANY_REQUESTS, login_page(&st, Some("Too many attempts. Try again later."))),
    }
}

async fn logout(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let fields = parse_form(&body);
    let Some(sess) = auth(&st, &headers) else {
        return redirect("/login");
    };
    if !origin_ok(&st, &headers) {
        return json_error(StatusCode::FORBIDDEN, "Cross-site request refused.");
    }
    let csrf = fields.get("csrf").map(String::as_str).unwrap_or("");
    if !ct_eq(csrf.as_bytes(), sess.csrf.as_bytes()) {
        return json_error(StatusCode::FORBIDDEN, "Invalid form token.");
    }
    st.login.github_sign_out(&sess.username).await;
    st.sessions.lock().unwrap().remove(&sess.token);
    let mut res = redirect("/login");
    let cookie = format!("{}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0", SESSION_COOKIE);
    res.headers_mut().append(SET_COOKIE, HeaderValue::from_str(&cookie).unwrap());
    res
}

fn github_callback_error(st: &AppState, status: StatusCode, message: &str) -> Response {
    let mut res = html_resp(status, login_page(st, Some(message)));
    res.headers_mut().append(
        SET_COOKIE,
        HeaderValue::from_static(
            "tf_github_state=; Path=/auth/github; HttpOnly; Secure; SameSite=Lax; Max-Age=0",
        ),
    );
    res
}

async fn github_start(State(st): State<AppState>) -> Response {
    if !st.login.github_enabled() {
        return html_resp(StatusCode::NOT_FOUND, "GitHub login is not enabled.".to_string());
    }
    let now = now();
    if !st.github_start_limit.lock().unwrap().allow(now) {
        return html_resp(
            StatusCode::TOO_MANY_REQUESTS,
            login_page(&st, Some("Too many GitHub sign-in attempts. Try again later.")),
        );
    }
    let state = random_hex(32);
    let cookie = random_hex(32);
    let verifier = random_hex(32);
    let challenge = pkce_challenge(&verifier);
    {
        let mut map = st.oauth_states.lock().unwrap();
        map.retain(|_, v| v.expires_at > now);
        if map.len() >= 1000 {
            return html_resp(
                StatusCode::TOO_MANY_REQUESTS,
                login_page(&st, Some("Too many GitHub sign-in attempts. Try again later.")),
            );
        }
        map.insert(
            state.clone(),
            OAuthState {
                cookie: cookie.clone(),
                verifier,
                expires_at: now + st.github_state_ttl,
            },
        );
    }
    let url = match st.login.github_authorize_url(&state, &challenge).await {
        Ok(u) => u,
        Err(e) => {
            st.oauth_states.lock().unwrap().remove(&state);
            return github_callback_error(&st, StatusCode::BAD_REQUEST, &e);
        }
    };
    let mut res = redirect(&url);
    let state_cookie = format!(
        "{}={}; Path=/auth/github; HttpOnly; Secure; SameSite=Lax; Max-Age={}",
        OAUTH_COOKIE, cookie, OAUTH_TTL
    );
    res.headers_mut()
        .append(SET_COOKIE, HeaderValue::from_str(&state_cookie).unwrap());
    res
}

async fn github_callback(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if !st.login.github_enabled() {
        return html_resp(StatusCode::NOT_FOUND, "GitHub login is not enabled.".to_string());
    }
    let now = now();
    if !st.github_callback_limit.lock().unwrap().allow(now) {
        return github_callback_error(
            &st,
            StatusCode::TOO_MANY_REQUESTS,
            "Too many GitHub sign-in attempts. Try again later.",
        );
    }
    let state = q.get("state").map(String::as_str).unwrap_or("");
    if state.is_empty() {
        return github_callback_error(
            &st,
            StatusCode::BAD_REQUEST,
            "GitHub sign-in expired or was already used. Try again.",
        );
    }
    let found = {
        let map = st.oauth_states.lock().unwrap();
        map.get(state)
            .map(|e| (e.cookie.clone(), e.verifier.clone(), e.expires_at))
    };
    let Some((expected_cookie, verifier, expires_at)) = found else {
        return github_callback_error(
            &st,
            StatusCode::BAD_REQUEST,
            "GitHub sign-in expired or was already used. Try again.",
        );
    };
    if expires_at <= now {
        st.oauth_states.lock().unwrap().remove(state);
        return github_callback_error(
            &st,
            StatusCode::BAD_REQUEST,
            "GitHub sign-in expired or was already used. Try again.",
        );
    }
    let cookie = cookie_value(&headers, OAUTH_COOKIE).unwrap_or_default();
    if cookie.is_empty() || !ct_eq(cookie.as_bytes(), expected_cookie.as_bytes()) {
        return github_callback_error(
            &st,
            StatusCode::BAD_REQUEST,
            "GitHub sign-in did not match this browser. Try again.",
        );
    }
    st.oauth_states.lock().unwrap().remove(state);
    if let Some(err) = q.get("error").filter(|e| !e.is_empty()) {
        let msg = if err == "access_denied" {
            "GitHub sign-in was cancelled."
        } else {
            "GitHub sign-in was refused."
        };
        return github_callback_error(&st, StatusCode::BAD_REQUEST, msg);
    }
    let code = q.get("code").cloned().unwrap_or_default();
    if code.is_empty() {
        return github_callback_error(
            &st,
            StatusCode::BAD_REQUEST,
            "GitHub sign-in was refused.",
        );
    }
    match st.login.github_exchange(&code, &verifier).await {
        Ok(login) => {
            let sess = st.sessions.lock().unwrap().create(&login);
            let mut res = redirect("/");
            let cookie = session_cookie(&headers, &sess.token);
            res.headers_mut()
                .append(SET_COOKIE, HeaderValue::from_str(&cookie).unwrap());
            res.headers_mut().append(
                SET_COOKIE,
                HeaderValue::from_static(
                    "tf_github_state=; Path=/auth/github; HttpOnly; Secure; SameSite=Lax; Max-Age=0",
                ),
            );
            res
        }
        Err(GithubLoginError::NotAllowed) => github_callback_error(
            &st,
            StatusCode::FORBIDDEN,
            "This GitHub account isn't allowed here.",
        ),
        Err(GithubLoginError::Denied) => {
            github_callback_error(&st, StatusCode::BAD_REQUEST, "GitHub sign-in was cancelled.")
        }
        Err(GithubLoginError::Refused(msg)) => {
            github_callback_error(&st, StatusCode::BAD_REQUEST, &msg)
        }
    }
}

async fn api_state(State(st): State<AppState>, headers: HeaderMap) -> Response {
    let Some(sess) = auth(&st, &headers) else {
        return json_error(StatusCode::UNAUTHORIZED, "Sign in required.");
    };
    let mut v = st.backend.state().await;
    if !v.is_object() {
        v = json!({});
    }
    if let Some(obj) = v.as_object_mut() {
        obj.insert("me".into(), json!(sess.username));
        obj.insert("csrf".into(), json!(sess.csrf));
        if !obj.contains_key("now") || obj.get("now").and_then(Value::as_i64).unwrap_or(0) == 0 {
            obj.insert("now".into(), json!(now()));
        }
    }
    let body = serde_json::to_vec(&v).unwrap_or_else(|_| b"{}".to_vec());
    let mut hashed = v.clone();
    if let Some(obj) = hashed.as_object_mut() {
        obj.remove("now");
    }
    let stable = serde_json::to_vec(&hashed).unwrap_or_else(|_| b"{}".to_vec());
    let etag = format!("\"{}\"", hash_hex(&stable));
    if etag_matches(&headers, &etag) {
        let mut res = Response::new(Body::empty());
        *res.status_mut() = StatusCode::NOT_MODIFIED;
        res.headers_mut().insert(ETAG, HeaderValue::from_str(&etag).unwrap());
        return res;
    }
    let mut res = Response::new(Body::from(body));
    res.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("application/json; charset=utf-8"));
    res.headers_mut().insert(ETAG, HeaderValue::from_str(&etag).unwrap());
    res
}

async fn api_settings_get(State(st): State<AppState>, headers: HeaderMap) -> Response {
    if auth(&st, &headers).is_none() {
        return json_error(StatusCode::UNAUTHORIZED, "Sign in required.");
    }
    json_resp(StatusCode::OK, st.backend.settings().await)
}

async fn api_settings_post(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let mut fields = parse_form(&body);
    if let Err(res) = check_post(&st, &headers, &fields) {
        return res;
    }
    fields.remove("csrf");
    let current = st.backend.settings().await;
    let current_repo = current.get("repo").and_then(Value::as_str).unwrap_or("").to_string();
    if let Some(repo) = fields.get("repo") {
        if repo.trim() != current_repo {
            let err = UserError::new("The repository cannot be changed here.")
                .field("repo", "The repository is set at install and cannot be changed here.");
            return settings_error(err);
        }
    }
    if let Some(limit) = fields.get("spend_limit_usd") {
        let parsed = limit.trim().parse::<f64>();
        if !matches!(parsed, Ok(v) if v > 0.0 && v.is_finite()) {
            let err = UserError::new("The spending limit must be above zero.")
                .field("spend_limit_usd", "Enter an amount above zero.");
            return settings_error(err);
        }
    }
    if let Some(max) = fields.get("max_concurrent") {
        let parsed = max.trim().parse::<usize>();
        if !matches!(parsed, Ok(v) if v > 0) {
            let err = UserError::new("At least one run must be allowed at once.")
                .field("max_concurrent", "Enter a whole number of at least one.");
            return settings_error(err);
        }
    }
    match st.backend.save_settings(fields).await {
        Ok(()) => json_resp(StatusCode::OK, json!({"ok": true})),
        Err(err) => settings_error(err),
    }
}

fn settings_error(err: UserError) -> Response {
    json_resp(StatusCode::OK, json!({"ok": false, "error": err.message, "fields": err.fields}))
}

fn user_result(res: Result<(), UserError>) -> Response {
    match res {
        Ok(()) => json_resp(StatusCode::OK, json!({"ok": true})),
        Err(err) => json_resp(StatusCode::OK, json!({"ok": false, "error": err.message, "fields": err.fields})),
    }
}

fn parse_ticket(s: &str) -> Option<i64> {
    let n = s.trim().parse::<i64>().ok()?;
    if n > 0 { Some(n) } else { None }
}

async fn run_command(st: &AppState, headers: &HeaderMap, body: &Bytes, cmd: &str, ticket: Option<i64>) -> Response {
    let fields = parse_form(body);
    if let Err(res) = check_post(st, headers, &fields) {
        return res;
    }
    user_result(st.backend.command(cmd, ticket).await)
}

async fn cmd_stop(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(t) = q.get("t").and_then(|s| parse_ticket(s)) else {
        return json_error(StatusCode::BAD_REQUEST, "A ticket number is required.");
    };
    run_command(&st, &headers, &body, "stop", Some(t)).await
}

async fn cmd_retry(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(t) = q.get("t").and_then(|s| parse_ticket(s)) else {
        return json_error(StatusCode::BAD_REQUEST, "A ticket number is required.");
    };
    run_command(&st, &headers, &body, "retry", Some(t)).await
}

async fn cmd_merge(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(t) = q.get("t").and_then(|s| parse_ticket(s)) else {
        return json_error(StatusCode::BAD_REQUEST, "A ticket number is required.");
    };
    let fields = parse_form(&body);
    let sess = match check_post(&st, &headers, &fields) {
        Ok(s) => s,
        Err(res) => return res,
    };
    let sha = fields.get("sha").map(|s| s.trim().to_string()).unwrap_or_default();
    if sha.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "A commit id is required.");
    }
    match st.backend.merge(t as u64, sha, sess.username).await {
        Ok(v) => {
            let mut obj = match v {
                Value::Object(o) => o,
                _ => serde_json::Map::new(),
            };
            obj.insert("ok".into(), Value::Bool(true));
            json_resp(StatusCode::OK, Value::Object(obj))
        }
        Err(err) => user_result(Err(err)),
    }
}

async fn cmd_close(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(t) = q.get("t").and_then(|s| parse_ticket(s)) else {
        return json_error(StatusCode::BAD_REQUEST, "A ticket number is required.");
    };
    let fields = parse_form(&body);
    let sess = match check_post(&st, &headers, &fields) {
        Ok(s) => s,
        Err(res) => return res,
    };
    let sha = fields.get("sha").map(|s| s.trim().to_string()).unwrap_or_default();
    if sha.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "A commit id is required.");
    }
    user_result(st.backend.close_pr(t as u64, sha, sess.username).await)
}

async fn cmd_reopen(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(t) = q.get("t").and_then(|s| parse_ticket(s)) else {
        return json_error(StatusCode::BAD_REQUEST, "A ticket number is required.");
    };
    let fields = parse_form(&body);
    let sess = match check_post(&st, &headers, &fields) {
        Ok(s) => s,
        Err(res) => return res,
    };
    user_result(st.backend.reopen_pr(t as u64, sess.username).await)
}

async fn cmd_merge_cancel(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(t) = q.get("t").and_then(|s| parse_ticket(s)) else {
        return json_error(StatusCode::BAD_REQUEST, "A ticket number is required.");
    };
    let fields = parse_form(&body);
    if let Err(res) = check_post(&st, &headers, &fields) {
        return res;
    }
    user_result(st.backend.cancel_merge(t as u64).await)
}

async fn cmd_answer(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(t) = q.get("t").and_then(|s| parse_ticket(s)) else {
        return json_error(StatusCode::BAD_REQUEST, "A ticket number is required.");
    };
    let fields = parse_form(&body);
    let sess = match check_post(&st, &headers, &fields) {
        Ok(s) => s,
        Err(res) => return res,
    };
    let text = fields.get("text").cloned().unwrap_or_default();
    let id = fields.get("id").cloned().unwrap_or_default();
    user_result(st.backend.answer(t as u64, text, id, sess.username).await)
}

async fn cmd_message(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let fields = parse_form(&body);
    let sess = match check_post(&st, &headers, &fields) {
        Ok(s) => s,
        Err(res) => return res,
    };
    let raw_number = fields
        .get("number")
        .or_else(|| q.get("t"))
        .map(String::as_str)
        .unwrap_or("");
    let Some(t) = parse_ticket(raw_number) else {
        return json_error(StatusCode::BAD_REQUEST, "A ticket number is required.");
    };
    let text = fields.get("text").cloned().unwrap_or_default();
    let id = fields.get("id").cloned().unwrap_or_default();
    user_result(st.backend.message(t as u64, text, id, sess.username).await)
}

async fn cmd_fix_conflict(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(t) = q.get("t").and_then(|s| parse_ticket(s)) else {
        return json_error(StatusCode::BAD_REQUEST, "A ticket number is required.");
    };
    let fields = parse_form(&body);
    if let Err(res) = check_post(&st, &headers, &fields) {
        return res;
    }
    let sha = fields.get("sha").map(|s| s.trim().to_string()).unwrap_or_default();
    if sha.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "A commit id is required.");
    }
    user_result(st.backend.fix_conflict(t as u64, sha).await)
}

async fn cmd_pause(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    run_command(&st, &headers, &body, "pause", None).await
}

async fn cmd_resume(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    run_command(&st, &headers, &body, "resume", None).await
}

async fn cmd_dismiss(State(st): State<AppState>, AxPath(n): AxPath<String>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(t) = parse_ticket(&n) else {
        return json_error(StatusCode::BAD_REQUEST, "A ticket number is required.");
    };
    run_command(&st, &headers, &body, "dismiss", Some(t)).await
}

async fn batch_dismiss(st: &AppState, headers: &HeaderMap, body: &Bytes, undo: bool) -> Response {
    let fields = parse_form(body);
    if let Err(res) = check_post(st, headers, &fields) {
        return res;
    }
    let raw = fields.get("t").map(String::as_str).unwrap_or("");
    let mut tickets = Vec::new();
    for part in raw.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some(n) = parse_ticket(part) else {
            return json_error(StatusCode::BAD_REQUEST, "Ticket numbers must be positive whole numbers.");
        };
        let n = n as u64;
        if !tickets.contains(&n) {
            tickets.push(n);
        }
    }
    if tickets.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "A ticket number is required.");
    }
    if tickets.len() > 500 {
        return json_error(StatusCode::BAD_REQUEST, "At most 500 tickets can be dismissed at once.");
    }
    user_result(st.backend.dismiss(tickets, undo).await)
}

async fn api_dismiss(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    batch_dismiss(&st, &headers, &body, false).await
}

async fn api_undismiss(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    batch_dismiss(&st, &headers, &body, true).await
}

async fn cmd_run_ci(State(st): State<AppState>, AxPath(n): AxPath<String>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(t) = parse_ticket(&n) else {
        return json_error(StatusCode::BAD_REQUEST, "A ticket number is required.");
    };
    run_command(&st, &headers, &body, "run_ci", Some(t)).await
}

async fn api_output(State(st): State<AppState>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if auth(&st, &headers).is_none() {
        return json_error(StatusCode::UNAUTHORIZED, "Sign in required.");
    }
    let Some(ticket) = q.get("ticket").and_then(|s| parse_ticket(s)) else {
        return json_error(StatusCode::BAD_REQUEST, "A ticket number is required.");
    };
    let after = q.get("after").and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(0).max(0);
    let lines = st.backend.output(ticket, after).await;
    let next = lines
        .iter()
        .filter_map(|l| l.get("seq").and_then(Value::as_i64))
        .max()
        .unwrap_or(after);
    json_resp(StatusCode::OK, json!({"lines": lines, "next": next}))
}

struct StreamGuard(Arc<AtomicUsize>);
impl Drop for StreamGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn try_acquire(counter: &AtomicUsize, max: usize) -> bool {
    let mut cur = counter.load(Ordering::SeqCst);
    loop {
        if cur >= max {
            return false;
        }
        match counter.compare_exchange_weak(cur, cur + 1, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return true,
            Err(c) => cur = c,
        }
    }
}

struct StreamState {
    backend: Arc<dyn Backend>,
    rx: broadcast::Receiver<Event>,
    ticket: Option<i64>,
    last_seq: i64,
    pending: VecDeque<SseEvent>,
    sessions: Arc<Mutex<SessionStore>>,
    token: String,
    keepalive: Duration,
    last_comment: Instant,
    last_auth: Instant,
    _guard: StreamGuard,
}

fn output_event(line: &Value) -> SseEvent {
    let seq = line.get("seq").and_then(Value::as_i64).unwrap_or(0);
    let data = serde_json::to_string(line).unwrap_or_else(|_| "{}".to_string());
    SseEvent::default().event("output").id(seq.to_string()).data(data)
}

fn tickets_event(tickets: Value) -> SseEvent {
    let data = serde_json::to_string(&tickets).unwrap_or_else(|_| "[]".to_string());
    SseEvent::default().event("tickets").data(data)
}

async fn api_stream(State(st): State<AppState>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    let Some(sess) = auth(&st, &headers) else {
        return json_error(StatusCode::UNAUTHORIZED, "Sign in required.");
    };
    if !origin_allowed_if_present(&st, &headers) {
        return json_error(StatusCode::FORBIDDEN, "Cross-site request refused.");
    }
    let ticket = match q.get("ticket") {
        Some(s) => match parse_ticket(s) {
            Some(t) => Some(t),
            None => return json_error(StatusCode::BAD_REQUEST, "A valid ticket number is required."),
        },
        None => None,
    };
    if !try_acquire(&st.streams, st.max_streams) {
        return json_error(StatusCode::SERVICE_UNAVAILABLE, "Too many open streams. Try again shortly.");
    }
    let guard = StreamGuard(st.streams.clone());
    let rx = st.backend.subscribe();
    let mut pending = VecDeque::new();
    let mut last_seq = 0i64;
    if let Some(t) = ticket {
        let after = headers
            .get("last-event-id")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<i64>().ok())
            .unwrap_or(0)
            .max(0);
        let lines = st.backend.output(t, after).await;
        last_seq = after;
        for line in lines {
            let seq = line.get("seq").and_then(Value::as_i64).unwrap_or(0);
            if seq > last_seq {
                last_seq = seq;
                pending.push_back(output_event(&line));
            }
        }
    } else {
        let state = st.backend.state().await;
        let tickets = state.get("tickets").cloned().unwrap_or_else(|| json!([]));
        pending.push_back(tickets_event(tickets));
    }
    let keepalive = Duration::from_secs(st.keepalive_secs.max(1));
    let initial = StreamState {
        backend: st.backend.clone(),
        rx,
        ticket,
        last_seq,
        pending,
        sessions: st.sessions.clone(),
        token: sess.token,
        keepalive,
        last_comment: Instant::now(),
        last_auth: Instant::now(),
        _guard: guard,
    };
    let stream = unfold(initial, |mut s| async move {
        loop {
            if let Some(ev) = s.pending.pop_front() {
                return Some((Ok::<SseEvent, Infallible>(ev), s));
            }
            if s.last_auth.elapsed() >= Duration::from_secs(1) {
                s.last_auth = Instant::now();
                if !session_valid(&s.sessions, &s.token) {
                    return None;
                }
            }
            if s.last_comment.elapsed() >= s.keepalive {
                s.last_comment = Instant::now();
                return Some((Ok(SseEvent::default().comment("keepalive")), s));
            }
            let until_auth = Duration::from_secs(1).saturating_sub(s.last_auth.elapsed());
            let until_comment = s.keepalive.saturating_sub(s.last_comment.elapsed());
            let wait = until_auth.min(until_comment).max(Duration::from_millis(1));
            match tokio::time::timeout(wait, s.rx.recv()).await {
                Ok(Ok(Event::TicketsChanged(list))) => {
                    s.pending.push_back(tickets_event(Value::Array(list)));
                }
                Ok(Ok(Event::Output { ticket, line })) => {
                    if Some(ticket) == s.ticket {
                        let seq = line.get("seq").and_then(Value::as_i64).unwrap_or(0);
                        if seq > s.last_seq {
                            if seq == s.last_seq + 1 {
                                s.last_seq = seq;
                                s.pending.push_back(output_event(&line));
                            } else {
                                let lines = s.backend.output(ticket, s.last_seq).await;
                                let mut reached = s.last_seq;
                                for l in lines {
                                    let lseq = l.get("seq").and_then(Value::as_i64).unwrap_or(0);
                                    if lseq > reached {
                                        reached = lseq;
                                        s.pending.push_back(output_event(&l));
                                    }
                                }
                                if seq > reached {
                                    s.last_seq = seq;
                                    s.pending.push_back(output_event(&line));
                                } else {
                                    s.last_seq = reached;
                                }
                            }
                        }
                    }
                }
                Ok(Err(broadcast::error::RecvError::Lagged(_))) => {
                    if let Some(t) = s.ticket {
                        let lines = s.backend.output(t, s.last_seq).await;
                        for l in lines {
                            let lseq = l.get("seq").and_then(Value::as_i64).unwrap_or(0);
                            if lseq > s.last_seq {
                                s.last_seq = lseq;
                                s.pending.push_back(output_event(&l));
                            }
                        }
                    } else {
                        let state = s.backend.state().await;
                        let tickets = state.get("tickets").cloned().unwrap_or_else(|| json!([]));
                        s.pending.push_back(tickets_event(tickets));
                    }
                }
                Ok(Err(broadcast::error::RecvError::Closed)) => return None,
                Err(_) => {}
            }
        }
    });
    Sse::new(stream).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

    struct FakeBackend {
        now: AtomicI64,
        changed: AtomicBool,
    }

    #[async_trait]
    impl Backend for FakeBackend {
        async fn state(&self) -> Value {
            let n = self.now.fetch_add(1, Ordering::SeqCst) + 1;
            let title = if self.changed.load(Ordering::SeqCst) { "New title" } else { "Same title" };
            json!({
                "tickets": [{"number": 41, "title": title}],
                "paused": false,
                "repo": "owner/repo",
                "now": n,
            })
        }
        async fn settings(&self) -> Value { json!({}) }
        async fn save_settings(&self, _fields: HashMap<String, String>) -> Result<(), UserError> {
            Ok(())
        }
        async fn command(&self, _command: &str, _ticket: Option<i64>) -> Result<(), UserError> {
            Ok(())
        }
        async fn output(&self, _ticket: i64, _after: i64) -> Vec<Value> { Vec::new() }
        fn subscribe(&self) -> broadcast::Receiver<Event> {
            let (tx, rx) = broadcast::channel(1);
            drop(tx);
            rx
        }
    }

    #[tokio::test]
    async fn api_state_same_etag_and_304_when_only_now_changes() {
        let backend = Arc::new(FakeBackend {
            now: AtomicI64::new(0),
            changed: AtomicBool::new(false),
        });
        let login = Arc::new(PasswordLogin::new([("alice", "pw")]));
        let router = Web::new(backend.clone(), login).into_router();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let res = client
            .post(format!("{base}/login"))
            .form(&[("username", "alice"), ("password", "pw")])
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let cookie = res
            .headers()
            .get("set-cookie")
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();
        let first = client
            .get(format!("{base}/api/state"))
            .header("cookie", &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(first.status(), StatusCode::OK);
        let etag = first.headers().get("etag").unwrap().to_str().unwrap().to_string();
        let body: Value = first.json().await.unwrap();
        assert_eq!(body["now"], 1);
        let second = client
            .get(format!("{base}/api/state"))
            .header("cookie", &cookie)
            .header("if-none-match", &etag)
            .send()
            .await
            .unwrap();
        assert_eq!(second.status(), StatusCode::NOT_MODIFIED, "only now changed");
        let second_etag = second.headers().get("etag").unwrap().to_str().unwrap().to_string();
        assert!(second.bytes().await.unwrap().is_empty());
        assert_eq!(second_etag, etag);
        backend.changed.store(true, Ordering::SeqCst);
        let third = client
            .get(format!("{base}/api/state"))
            .header("cookie", &cookie)
            .header("if-none-match", &etag)
            .send()
            .await
            .unwrap();
        assert_eq!(third.status(), StatusCode::OK);
        let new_etag = third.headers().get("etag").unwrap().to_str().unwrap().to_string();
        assert_ne!(new_etag, etag);
    }
    struct FakeGitHubLogin {
        enabled: AtomicBool,
        challenge: Mutex<String>,
        expected_code: Mutex<String>,
        login: Mutex<String>,
        not_allowed: AtomicBool,
        denied: AtomicBool,
        signed_out: Mutex<Vec<String>>,
    }

    impl FakeGitHubLogin {
        fn new(enabled: bool) -> Self {
            Self {
                enabled: AtomicBool::new(enabled),
                challenge: Mutex::new(String::new()),
                expected_code: Mutex::new("good-code".into()),
                login: Mutex::new("Alice".into()),
                not_allowed: AtomicBool::new(false),
                denied: AtomicBool::new(false),
                signed_out: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl Login for FakeGitHubLogin {
        async fn authenticate(&self, username: &str, password: &str) -> LoginResult {
            if username == "alice" && password == "pw" {
                LoginResult::Ok
            } else {
                LoginResult::Invalid
            }
        }
        fn github_enabled(&self) -> bool {
            self.enabled.load(Ordering::SeqCst)
        }
        async fn github_authorize_url(
            &self,
            state: &str,
            code_challenge: &str,
        ) -> Result<String, String> {
            *self.challenge.lock().unwrap() = code_challenge.to_string();
            Ok(format!(
                "https://github.test/login/oauth/authorize?state={}&redirect_uri=https%3A%2F%2Ffactory.test%2Fauth%2Fgithub%2Fcallback&code_challenge={}&code_challenge_method=S256",
                state, code_challenge
            ))
        }
        async fn github_exchange(
            &self,
            code: &str,
            code_verifier: &str,
        ) -> Result<String, GithubLoginError> {
            if self.not_allowed.load(Ordering::SeqCst) {
                return Err(GithubLoginError::NotAllowed);
            }
            if self.denied.load(Ordering::SeqCst) {
                return Err(GithubLoginError::Denied);
            }
            if code != self.expected_code.lock().unwrap().as_str() {
                return Err(GithubLoginError::Refused(
                    "GitHub sign-in expired or was already used. Try again.".into(),
                ));
            }
            if pkce_challenge(code_verifier) != *self.challenge.lock().unwrap() {
                return Err(GithubLoginError::Refused(
                    "GitHub sign-in did not match this browser. Try again.".into(),
                ));
            }
            Ok(self.login.lock().unwrap().clone())
        }
        async fn github_sign_out(&self, login: &str) {
            self.signed_out.lock().unwrap().push(login.to_string());
        }
    }

    fn query_param(url: &str, name: &str) -> String {
        let q = url.split_once('?').map(|(_, q)| q).unwrap_or("");
        for part in q.split('&') {
            let (k, v) = part.split_once('=').unwrap_or((part, ""));
            if k == name {
                return v.to_string();
            }
        }
        String::new()
    }

    fn set_cookie_value(res: &reqwest::Response, name: &str) -> (String, String) {
        for v in res.headers().get_all(SET_COOKIE) {
            let raw = v.to_str().unwrap();
            if raw.starts_with(&format!("{name}=")) {
                let first = raw.split(';').next().unwrap().to_string();
                return (first, raw.to_string());
            }
        }
        panic!("missing cookie {name}");
    }

    async fn spawn_fake_web(
        login: Arc<FakeGitHubLogin>,
        configure: impl FnOnce(Web) -> Web,
    ) -> (String, Arc<FakeBackend>) {
        let backend = Arc::new(FakeBackend {
            now: AtomicI64::new(0),
            changed: AtomicBool::new(false),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let web = configure(Web::new(backend.clone(), login)).origins([base.clone()]);
        let router = web.into_router();
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        (base, backend)
    }

    #[tokio::test]
    async fn github_oauth_full_flow_state_pkce_cookie_session_and_errors() {
        let login = Arc::new(FakeGitHubLogin::new(true));
        let (base, _) = spawn_fake_web(login.clone(), |w| w).await;
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();

        let start = client
            .get(format!("{base}/auth/github"))
            .send()
            .await
            .unwrap();
        assert_eq!(start.status(), StatusCode::SEE_OTHER);
        let location = start.headers().get("location").unwrap().to_str().unwrap().to_string();
        assert!(location.contains("code_challenge_method=S256"), "{location}");
        assert!(location.contains("redirect_uri=https%3A%2F%2Ffactory.test%2Fauth%2Fgithub%2Fcallback"), "{location}");
        let state = query_param(&location, "state");
        assert!(!state.is_empty());
        let (state_cookie, raw_state_cookie) = set_cookie_value(&start, OAUTH_COOKIE);
        assert!(raw_state_cookie.contains("HttpOnly"), "{raw_state_cookie}");
        assert!(raw_state_cookie.contains("Secure"), "{raw_state_cookie}");
        assert!(raw_state_cookie.contains("SameSite=Lax"), "{raw_state_cookie}");
        assert!(raw_state_cookie.contains("Max-Age=600"), "{raw_state_cookie}");

        // Wrong state, missing state and wrong browser cookie are refused on the login page.
        let bad = client
            .get(format!("{base}/auth/github/callback?code=good-code&state=wrong"))
            .header("cookie", &state_cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
        let body = bad.text().await.unwrap();
        assert!(body.contains("expired or was already used"), "{body}");
        let missing = client
            .get(format!("{base}/auth/github/callback?code=good-code"))
            .header("cookie", &state_cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::BAD_REQUEST);
        let wrong_cookie = client
            .get(format!("{base}/auth/github/callback?code=good-code&state={state}"))
            .header("cookie", format!("{}={}", OAUTH_COOKIE, "not-the-cookie"))
            .send()
            .await
            .unwrap();
        assert_eq!(wrong_cookie.status(), StatusCode::BAD_REQUEST);
        assert!(wrong_cookie.text().await.unwrap().contains("did not match this browser"));

        // Success creates a session cookie that works on the redirect back.
        let ok = client
            .get(format!("{base}/auth/github/callback?code=good-code&state={state}"))
            .header("cookie", &state_cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::SEE_OTHER);
        assert_eq!(ok.headers().get("location").unwrap().to_str().unwrap(), "/");
        let (session_cookie, raw_session) = set_cookie_value(&ok, SESSION_COOKIE);
        assert!(raw_session.contains("SameSite=Lax"), "{raw_session}");
        let state_cleared = ok
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .any(|v| {
                let s = v.to_str().unwrap();
                s.starts_with(&format!("{OAUTH_COOKIE}=;")) && s.contains("Max-Age=0")
            });
        assert!(state_cleared, "state cookie must be cleared");
        let state_body: Value = client
            .get(format!("{base}/api/state"))
            .header("cookie", &session_cookie)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(state_body["me"], "Alice");

        // Reusing the same state fails even with the same cookie.
        let reused = client
            .get(format!("{base}/auth/github/callback?code=good-code&state={state}"))
            .header("cookie", &state_cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(reused.status(), StatusCode::BAD_REQUEST);
        assert!(reused.text().await.unwrap().contains("expired or was already used"));

        // Logout asks the Login port to drop the user's tokens.
        let csrf = state_body["csrf"].as_str().unwrap().to_string();
        let logout = client
            .post(format!("{base}/logout"))
            .header("cookie", &session_cookie)
            .header("origin", &base)
            .form(&[("csrf", csrf)])
            .send()
            .await
            .unwrap();
        assert_eq!(logout.status(), StatusCode::SEE_OTHER);
        assert_eq!(*login.signed_out.lock().unwrap(), vec!["Alice".to_string()]);

        // Denied and not-allowed callbacks return one plain sentence on the login page.
        let start2 = client.get(format!("{base}/auth/github")).send().await.unwrap();
        let loc2 = start2.headers().get("location").unwrap().to_str().unwrap().to_string();
        let state2 = query_param(&loc2, "state");
        let (cookie2, _) = set_cookie_value(&start2, OAUTH_COOKIE);
        let denied = client
            .get(format!("{base}/auth/github/callback?error=access_denied&state={state2}"))
            .header("cookie", &cookie2)
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::BAD_REQUEST);
        let denied_body = denied.text().await.unwrap();
        assert!(denied_body.contains("GitHub sign-in was cancelled."), "{denied_body}");

        login.not_allowed.store(true, Ordering::SeqCst);
        let start3 = client.get(format!("{base}/auth/github")).send().await.unwrap();
        let loc3 = start3.headers().get("location").unwrap().to_str().unwrap().to_string();
        let state3 = query_param(&loc3, "state");
        let (cookie3, _) = set_cookie_value(&start3, OAUTH_COOKIE);
        let not_allowed = client
            .get(format!("{base}/auth/github/callback?code=good-code&state={state3}"))
            .header("cookie", &cookie3)
            .send()
            .await
            .unwrap();
        assert_eq!(not_allowed.status(), StatusCode::FORBIDDEN);
        let na_body = not_allowed.text().await.unwrap();
        assert!(na_body.contains("This GitHub account isn&#39;t allowed here.") || na_body.contains("This GitHub account isn't allowed here."), "{na_body}");
    }

    #[tokio::test]
    async fn github_oauth_expired_state_rate_limits_and_disabled() {
        let login = Arc::new(FakeGitHubLogin::new(true));
        let (base, _) = spawn_fake_web(login.clone(), |w| w.github_state_ttl(0)).await;
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let start = client.get(format!("{base}/auth/github")).send().await.unwrap();
        let loc = start.headers().get("location").unwrap().to_str().unwrap().to_string();
        let state = query_param(&loc, "state");
        let (cookie, _) = set_cookie_value(&start, OAUTH_COOKIE);
        let expired = client
            .get(format!("{base}/auth/github/callback?code=good-code&state={state}"))
            .header("cookie", &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(expired.status(), StatusCode::BAD_REQUEST);
        assert!(expired.text().await.unwrap().contains("expired or was already used"));

        // Start rate limit.
        let login2 = Arc::new(FakeGitHubLogin::new(true));
        let (base2, _) = spawn_fake_web(login2, |w| w.github_limits(2, 60)).await;
        assert_eq!(client.get(format!("{base2}/auth/github")).send().await.unwrap().status(), StatusCode::SEE_OTHER);
        assert_eq!(client.get(format!("{base2}/auth/github")).send().await.unwrap().status(), StatusCode::SEE_OTHER);
        let limited = client.get(format!("{base2}/auth/github")).send().await.unwrap();
        assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(limited.text().await.unwrap().contains("Too many GitHub sign-in attempts"));

        // Callback rate limit.
        let login3 = Arc::new(FakeGitHubLogin::new(true));
        let (base3, _) = spawn_fake_web(login3, |w| w.github_limits(2, 60)).await;
        for _ in 0..2 {
            let r = client
                .get(format!("{base3}/auth/github/callback?code=good-code"))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::BAD_REQUEST);
        }
        let limited = client
            .get(format!("{base3}/auth/github/callback?code=good-code"))
            .send()
            .await
            .unwrap();
        assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);

        // Disabled keeps the page and route unchanged.
        let login4 = Arc::new(FakeGitHubLogin::new(false));
        let (base4, _) = spawn_fake_web(login4, |w| w).await;
        let page = client.get(format!("{base4}/login")).send().await.unwrap().text().await.unwrap();
        assert!(!page.contains("Continue with GitHub"));
        let route = client.get(format!("{base4}/auth/github")).send().await.unwrap();
        assert_eq!(route.status(), StatusCode::NOT_FOUND);
    }


    #[tokio::test]
    async fn every_file_the_page_names_is_served() {
        for text in [APP_HTML, LOGIN_HTML, APP_CSS, FONTS_CSS, THEMES_CSS] {
            for part in text.split("/static/").skip(1) {
                let name: String = part
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c))
                    .collect();
                let res = static_file(AxPath(name.clone())).await;
                assert_eq!(res.status(), StatusCode::OK, "{name}");
            }
        }
        assert_eq!(escape_html("a'b"), "a&#39;b");
    }
}
