use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use argon2::password_hash::rand_core::{OsRng, RngCore};
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use async_stream::stream;
use axum::body::Body;
use axum::extract::{Form, Path as AxumPath, Query, State};
use axum::http::header;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value as V};
use sha2::{Digest, Sha256};
use tokio::sync::{broadcast, Semaphore};

pub struct Error(pub String);

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Error").field(&self.0).finish()
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

pub type Call = Arc<
    dyn Fn(&'static str, V) -> Pin<Box<dyn Future<Output = Result<V>> + Send>> + Send + Sync,
>;

#[derive(Clone)]
pub struct Config {
    pub listen: SocketAddr,
    pub assets: PathBuf,
    pub passwords_file: PathBuf,
    pub github_client_id: Option<String>,
    pub github_client_secret_file: Option<PathBuf>,
    pub public_origin: Option<String>,
}

const SESSION_COOKIE: &str = "session";
const STATE_COOKIE: &str = "oauth_state";
const SESSION_TTL: i64 = 12 * 60 * 60;
const OAUTH_STATE_TTL: i64 = 10 * 60;
#[cfg(test)]
const OUTPUT_PAGE: usize = 256;
const MAX_STREAMS: usize = 20;

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; img-src 'self' data:; connect-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'";

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn hash_password(password: &str) -> Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|_| Error("Could not hash the password.".to_string()))
}

fn verify_password(password: &str, phc: &str) -> bool {
    match PasswordHash::new(phc) {
        Ok(parsed) => Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok(),
        Err(_) => false,
    }
}

fn random_hex(bytes: usize) -> Result<String> {
    let mut buf = vec![0u8; bytes];
    let mut rng = OsRng;
    rng.fill_bytes(&mut buf);
    let mut out = String::with_capacity(bytes * 2);
    for b in buf {
        out.push_str(&format!("{:02x}", b));
    }
    Ok(out)
}

fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            _ => out.push(c),
        }
    }
    out
}

fn json_error(status: StatusCode, msg: &str) -> Response {
    let mut resp = (status, Json(json!({"error": msg}))).into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    apply_common_headers(&mut resp);
    apply_private_headers(&mut resp);
    resp
}

fn json_response(status: StatusCode, value: &V) -> Response {
    (status, Json(value.clone())).into_response()
}

fn parse_cookies(headers: &HeaderMap) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for hv in headers.get_all(header::COOKIE).iter() {
        if let Ok(s) = hv.to_str() {
            for part in s.split(';') {
                let part = part.trim();
                if let Some((k, v)) = part.split_once('=') {
                    out.insert(k.trim().to_string(), v.trim().to_string());
                }
            }
        }
    }
    out
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    parse_cookies(headers).get(name).cloned()
}

fn is_https(_headers: &HeaderMap) -> bool {
    false
}

fn session_cookie_header(sid: &str, secure: bool) -> String {
    let mut c = format!(
        "{}={}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}",
        SESSION_COOKIE, sid, SESSION_TTL
    );
    if secure {
        c.push_str("; Secure");
    }
    c
}

fn clear_session_cookie(secure: bool) -> String {
    let mut c = format!(
        "{}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0",
        SESSION_COOKIE
    );
    if secure {
        c.push_str("; Secure");
    }
    c
}

fn state_cookie_header(value: &str, secure: bool) -> String {
    let mut c = format!(
        "{}={}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}",
        STATE_COOKIE, value, OAUTH_STATE_TTL
    );
    if secure {
        c.push_str("; Secure");
    }
    c
}

fn clear_state_cookie(secure: bool) -> String {
    let mut c = format!(
        "{}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0",
        STATE_COOKIE
    );
    if secure {
        c.push_str("; Secure");
    }
    c
}

fn apply_common_headers(resp: &mut Response) {
    let h = resp.headers_mut();
    h.insert(
        HeaderName::from_static("content-security-policy"),
        HeaderValue::from_static(CSP),
    );
    h.insert(
        HeaderName::from_static("referrer-policy"),
        HeaderValue::from_static("same-origin"),
    );
    h.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
}

fn apply_private_headers(resp: &mut Response) {
    let h = resp.headers_mut();
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    h.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
}

fn parse_authority(headers: &HeaderMap) -> Option<(String, String, Option<u16>)> {
    let host = headers.get(header::HOST)?.to_str().ok()?;
    let host = host.trim();
    if host.is_empty() {
        return None;
    }
    let (h, p) = if let Some(rest) = host.strip_prefix('[') {
        let end = rest.find(']')?;
        let h = format!("[{}]", &rest[..end]);
        let after = &rest[end + 1..];
        let p = if let Some(port) = after.strip_prefix(':') {
            Some(port.parse::<u16>().ok()?)
        } else {
            None
        };
        (h, p)
    } else if let Some((h, port)) = host.rsplit_once(':') {
        if h.is_empty() {
            return None;
        }
        let p = port.parse::<u16>().ok()?;
        (h.to_string(), Some(p))
    } else {
        (host.to_string(), None)
    };
    Some((h, host.to_string(), p))
}

fn default_port(scheme: &str) -> u16 {
    if scheme == "https" {
        443
    } else {
        80
    }
}

fn is_loopback_host(h: &str) -> bool {
    let h = h.trim_start_matches('[').trim_end_matches(']');
    if h.eq_ignore_ascii_case("localhost") {
        return true;
    }
    match h.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_loopback(),
        Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback(),
        Err(_) => false,
    }
}

fn origin_matches_request(headers: &HeaderMap, origin: &str) -> bool {
    let Some((scheme, rest)) = origin.split_once("://") else {
        return false;
    };
    if scheme.is_empty() || rest.is_empty() {
        return false;
    }
    if rest.contains('/') || rest.contains('?') || rest.contains('#') {
        return false;
    }
    let (o_host, o_port) = if let Some(bracket) = rest.strip_prefix('[') {
        let Some(end) = bracket.find(']') else {
            return false;
        };
        let host = format!("[{}]", &bracket[..end]);
        let after = &bracket[end + 1..];
        let port = if let Some(p) = after.strip_prefix(':') {
            match p.parse::<u16>() {
                Ok(v) => Some(v),
                Err(_) => return false,
            }
        } else if after.is_empty() {
            None
        } else {
            return false;
        };
        (host, port)
    } else if let Some((h, p)) = rest.rsplit_once(':') {
        if h.is_empty() || h.contains(':') {
            return false;
        }
        let port = match p.parse::<u16>() {
            Ok(v) => Some(v),
            Err(_) => return false,
        };
        (h.to_string(), port)
    } else {
        if rest.contains(':') {
            return false;
        }
        (rest.to_string(), None)
    };
    let Some((r_host, _raw, r_port)) = parse_authority(headers) else {
        return false;
    };
    if !o_host.eq_ignore_ascii_case(&r_host) {
        return false;
    }
    let req_scheme = if is_https(headers) { "https" } else { "http" };
    if req_scheme != scheme {
        return false;
    }
    let eff_origin = o_port.unwrap_or_else(|| default_port(scheme));
    let eff_request = r_port.unwrap_or_else(|| default_port(req_scheme));
    if eff_origin != eff_request {
        return false;
    }
    if scheme == "http" && !is_loopback_host(&r_host) {
        return false;
    }
    true
}

fn same_origin_referer(headers: &HeaderMap) -> bool {
    let Some(referer) = headers
        .get(header::REFERER)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let Some((scheme, rest)) = referer.split_once("://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() {
        return false;
    }
    origin_matches_request(headers, &format!("{}://{}", scheme, authority))
}

fn parse_origin_parts(value: &str) -> Option<(String, String, u16)> {
    let (scheme, rest) = value.split_once("://")?;
    if scheme.is_empty() || rest.is_empty() {
        return None;
    }
    if rest.contains('/') || rest.contains('?') || rest.contains('#') {
        return None;
    }
    let (host, port) = if let Some(bracket) = rest.strip_prefix('[') {
        let end = bracket.find(']')?;
        let host = format!("[{}]", &bracket[..end]);
        let after = &bracket[end + 1..];
        let port = if let Some(p) = after.strip_prefix(':') {
            Some(p.parse::<u16>().ok()?)
        } else if after.is_empty() {
            None
        } else {
            return None;
        };
        (host, port)
    } else if let Some((h, p)) = rest.rsplit_once(':') {
        if h.is_empty() || h.contains(':') {
            return None;
        }
        (h.to_string(), Some(p.parse::<u16>().ok()?))
    } else {
        if rest.contains(':') {
            return None;
        }
        (rest.to_string(), None)
    };
    let scheme_l = scheme.to_ascii_lowercase();
    let eff = port.unwrap_or_else(|| default_port(&scheme_l));
    Some((scheme_l, host, eff))
}

fn public_origin_matches(value: &str, public: &str) -> bool {
    let public = public.trim().trim_end_matches('/');
    let Some(a) = parse_origin_parts(value.trim()) else {
        return false;
    };
    let Some(b) = parse_origin_parts(public) else {
        return false;
    };
    a.0 == b.0 && a.1.eq_ignore_ascii_case(&b.1) && a.2 == b.2
}

fn referer_matches_public(headers: &HeaderMap, public: &str) -> bool {
    let Some(referer) = headers.get(header::REFERER).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let Some((scheme, rest)) = referer.split_once("://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() {
        return false;
    }
    public_origin_matches(&format!("{scheme}://{authority}"), public)
}

#[cfg(test)]
fn check_form_origin(headers: &HeaderMap) -> bool {
    check_form_origin_with(headers, None)
}

fn check_form_origin_with(headers: &HeaderMap, public_origin: Option<&str>) -> bool {
    if let Some(public) = public_origin.filter(|p| !p.trim().is_empty()) {
        if let Some(origin) = headers.get(header::ORIGIN) {
            let Some(o) = origin.to_str().ok() else {
                return false;
            };
            if o.eq_ignore_ascii_case("null") {
                return false;
            }
            return public_origin_matches(o, public);
        }
        if let Some(fetch_site) = headers
            .get("sec-fetch-site")
            .and_then(|v| v.to_str().ok())
        {
            if fetch_site.eq_ignore_ascii_case("cross-site") {
                return false;
            }
        }
        return referer_matches_public(headers, public);
    }
    if let Some(origin) = headers.get(header::ORIGIN) {
        let Some(o) = origin.to_str().ok() else {
            return false;
        };
        if o.eq_ignore_ascii_case("null") {
            return false;
        }
        return origin_matches_request(headers, o);
    }
    if let Some(fetch_site) = headers
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
    {
        if fetch_site.eq_ignore_ascii_case("cross-site") {
            return false;
        }
    }
    same_origin_referer(headers)
}

#[cfg(test)]
fn check_stream_origin(headers: &HeaderMap) -> bool {
    check_stream_origin_with(headers, None)
}

fn check_stream_origin_with(headers: &HeaderMap, public_origin: Option<&str>) -> bool {
    if let Some(public) = public_origin.filter(|p| !p.trim().is_empty()) {
        if let Some(origin) = headers.get(header::ORIGIN) {
            let Some(o) = origin.to_str().ok() else {
                return false;
            };
            if o.eq_ignore_ascii_case("null") {
                return false;
            }
            if !public_origin_matches(o, public) {
                return false;
            }
        }
        if let Some(fs) = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
            if fs.eq_ignore_ascii_case("cross-site") {
                return false;
            }
        }
        return true;
    }
    if let Some(origin) = headers.get(header::ORIGIN) {
        let Some(o) = origin.to_str().ok() else {
            return false;
        };
        if o.eq_ignore_ascii_case("null") {
            return false;
        }
        if !origin_matches_request(headers, o) {
            return false;
        }
    }
    if let Some(fs) = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
        if fs.eq_ignore_ascii_case("cross-site") {
            return false;
        }
    }
    true
}

fn normalize_login(s: &str) -> String {
    s.trim().to_ascii_lowercase()
}

#[derive(Clone)]
struct AppState {
    config: Config,
    call: Call,
    wakes: broadcast::Sender<()>,
    permits: Arc<Semaphore>,
    passwords: Arc<HashMap<String, String>>,
    github_secret: Arc<Option<String>>,
}

impl AppState {
    fn cookie_secure(&self) -> bool {
        self.config
            .public_origin
            .as_deref()
            .is_some_and(|o| o.starts_with("https://"))
    }

    fn form_origin_ok(&self, headers: &HeaderMap) -> bool {
        check_form_origin_with(headers, self.config.public_origin.as_deref())
    }

    fn stream_origin_ok(&self, headers: &HeaderMap) -> bool {
        check_stream_origin_with(headers, self.config.public_origin.as_deref())
    }

    fn github_enabled(&self) -> bool {
        self.config.github_client_id.is_some() && self.github_secret.is_some()
    }

    async fn call(&self, op: &'static str, args: V) -> Result<V> {
        (self.call)(op, args).await
    }

    async fn session(&self, sid: &str) -> Result<Option<SessionInfo>> {
        let v = self
            .call("session", json!({"sid": sid}))
            .await
            .map_err(|_| Error("The session could not be checked.".to_string()))?;
        if v.is_null() {
            return Ok(None);
        }
        let login = v
            .get("login")
            .and_then(|x| x.as_str())
            .ok_or_else(|| Error("The session could not be read.".to_string()))?;
        let csrf = v
            .get("csrf")
            .and_then(|x| x.as_str())
            .ok_or_else(|| Error("The session could not be read.".to_string()))?;
        Ok(Some(SessionInfo {
            login: login.to_string(),
            csrf: csrf.to_string(),
        }))
    }

    async fn require_session(&self, headers: &HeaderMap) -> std::result::Result<SessionInfo, Response> {
        let Some(sid) = cookie_value(headers, SESSION_COOKIE) else {
            return Err(json_error(StatusCode::UNAUTHORIZED, "Login is required."));
        };
        match self.session(&sid).await {
            Ok(Some(s)) => Ok(s),
            Ok(None) => Err(json_error(StatusCode::UNAUTHORIZED, "Login is required.")),
            Err(_) => Err(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The request could not be completed.",
            )),
        }
    }

    async fn allowed_login(&self, login: &str) -> Result<bool> {
        let v = self.call("oauth_allowed", json!({"login": login})).await?;
        Ok(v.as_bool().unwrap_or(false))
    }
}

#[derive(Clone)]
struct SessionInfo {
    login: String,
    csrf: String,
}

fn load_passwords(path: &PathBuf) -> Result<HashMap<String, String>> {
    let content = std::fs::read_to_string(path)
        .map_err(|_| Error("The passwords file could not be read.".to_string()))?;
    let mut map = HashMap::new();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((login, hash)) = line.split_once(':') {
            let login = login.trim();
            let hash = hash.trim();
            if !login.is_empty() && !hash.is_empty() {
                map.insert(normalize_login(login), hash.to_string());
            }
        }
    }
    Ok(map)
}

fn load_github_secret(path: &Option<PathBuf>) -> Option<String> {
    let p = path.as_ref()?;
    std::fs::read_to_string(p)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

async fn serve_file(state: &AppState, name: &str, content_type: &str) -> Response {
    let path = state.config.assets.join(name);
    let data = match tokio::fs::read(&path).await {
        Ok(d) => d,
        Err(_) => return json_error(StatusCode::NOT_FOUND, "Not found."),
    };
    let mut resp = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(data))
        .unwrap_or_else(|_| {
            json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The request could not be completed.",
            )
        });
    apply_common_headers(&mut resp);
    resp
}

fn app_html_response(body: String) -> Response {
    let mut resp = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .body(Body::from(body))
        .unwrap_or_else(|_| {
            json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The request could not be completed.",
            )
        });
    apply_common_headers(&mut resp);
    apply_private_headers(&mut resp);
    resp
}

fn redirect(location: &str, headers_extra: Vec<(HeaderName, String)>) -> Response {
    let mut resp = Response::builder()
        .status(StatusCode::SEE_OTHER)
        .header(header::LOCATION, location)
        .body(Body::empty())
        .unwrap_or_else(|_| {
            json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The request could not be completed.",
            )
        });
    for (k, v) in headers_extra {
        if let Ok(hv) = HeaderValue::from_str(&v) {
            resp.headers_mut().append(k, hv);
        }
    }
    apply_common_headers(&mut resp);
    apply_private_headers(&mut resp);
    resp
}

async fn page_handler(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let Some(sid) = cookie_value(&headers, SESSION_COOKIE) else {
        return redirect("/login", vec![]);
    };
    match state.session(&sid).await {
        Ok(Some(_)) => {
            let path = state.config.assets.join("app.html");
            match tokio::fs::read_to_string(&path).await {
                Ok(body) => app_html_response(body),
                Err(_) => json_error(StatusCode::NOT_FOUND, "Not found."),
            }
        }
        Ok(None) => redirect("/login", vec![]),
        Err(_) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The request could not be completed.",
        ),
    }
}

async fn static_css(State(state): State<Arc<AppState>>) -> Response {
    serve_file(&state, "app.css", "text/css; charset=utf-8").await
}

async fn static_js(State(state): State<Arc<AppState>>) -> Response {
    serve_file(&state, "app.js", "text/javascript; charset=utf-8").await
}

async fn static_font(State(state): State<Arc<AppState>>) -> Response {
    serve_file(&state, "geist-mono.woff2", "font/woff2").await
}

async fn static_favicon(State(state): State<Arc<AppState>>) -> Response {
    serve_file(&state, "favicon.svg", "image/svg+xml").await
}

async fn login_get(State(state): State<Arc<AppState>>) -> Response {
    let template = match tokio::fs::read_to_string(state.config.assets.join("login.html")).await {
        Ok(t) => t,
        Err(_) => return json_error(StatusCode::NOT_FOUND, "Not found."),
    };
    let github = if state.github_enabled() {
        "<a class=\"btn\" href=\"/auth/github\">Continue with GitHub</a>"
    } else {
        ""
    };
    let html = template
        .replace("{{error}}", "")
        .replace("{{hidden}}", "")
        .replace("{{github}}", github);
    app_html_response(html)
}

async fn login_post(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    if !state.form_origin_ok(&headers) {
        return json_error(StatusCode::FORBIDDEN, "The request was rejected.");
    }
    let username = form.get("username").cloned().unwrap_or_default();
    let password = form.get("password").cloned().unwrap_or_default();
    let key = normalize_login(&username);
    let hash = state.passwords.get(&key).cloned();
    let pw = password.clone();
    let valid = match hash {
        Some(h) => tokio::task::spawn_blocking(move || verify_password(&pw, &h))
            .await
            .unwrap_or(false),
        None => {
            let _ = tokio::task::spawn_blocking(move || {
                let dummy = hash_password("dummy-password-for-timing");
                if let Ok(d) = dummy {
                    verify_password(&pw, &d)
                } else {
                    false
                }
            })
            .await;
            false
        }
    };
    if !valid {
        let template = tokio::fs::read_to_string(state.config.assets.join("login.html"))
            .await
            .unwrap_or_default();
        let github = if state.github_enabled() {
            "<a class=\"btn\" href=\"/auth/github\">Continue with GitHub</a>"
        } else {
            ""
        };
        let html = template
            .replace(
                "{{error}}",
                &html_escape("The username or password is incorrect."),
            )
            .replace("{{hidden}}", "")
            .replace("{{github}}", github);
        let mut resp = Response::builder()
            .status(StatusCode::UNAUTHORIZED)
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .body(Body::from(html))
            .unwrap_or_else(|_| {
                json_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "The request could not be completed.",
                )
            });
        apply_common_headers(&mut resp);
        apply_private_headers(&mut resp);
        return resp;
    }
    let sid = match random_hex(32) {
        Ok(s) => s,
        Err(_) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The request could not be completed.",
            )
        }
    };
    let csrf = match random_hex(32) {
        Ok(s) => s,
        Err(_) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The request could not be completed.",
            )
        }
    };
    let expires = now_unix() + SESSION_TTL;
    if state
        .call(
            "login",
            json!({"sid": sid, "login": username.trim(), "csrf": csrf, "expires": expires}),
        )
        .await
        .is_err()
    {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The request could not be completed.",
        );
    }
    let cookie = session_cookie_header(&sid, state.cookie_secure());
    redirect("/", vec![(header::SET_COOKIE, cookie)])
}

async fn logout_post(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    if !state.form_origin_ok(&headers) {
        return json_error(StatusCode::FORBIDDEN, "The request was rejected.");
    }
    let Some(sid) = cookie_value(&headers, SESSION_COOKIE) else {
        return redirect(
            "/login",
            vec![(header::SET_COOKIE, clear_session_cookie(state.cookie_secure()))],
        );
    };
    let session = match state.session(&sid).await {
        Ok(Some(s)) => s,
        Ok(None) => {
            return redirect(
                "/login",
                vec![(header::SET_COOKIE, clear_session_cookie(state.cookie_secure()))],
            )
        }
        Err(_) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The request could not be completed.",
            )
        }
    };
    let csrf = form.get("csrf").cloned().unwrap_or_default();
    if !constant_eq(&csrf, &session.csrf) {
        return json_error(StatusCode::FORBIDDEN, "The request was rejected.");
    }
    let _ = state.call("logout", json!({"sid": sid})).await;
    redirect(
        "/login",
        vec![(header::SET_COOKIE, clear_session_cookie(state.cookie_secure()))],
    )
}

fn constant_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.bytes().zip(b.bytes()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

async fn auth_github_start_real(State(state): State<Arc<AppState>>, _headers: HeaderMap) -> Response {
    if !state.github_enabled() {
        return json_error(StatusCode::NOT_FOUND, "Not found.");
    }
    let client_id = match &state.config.github_client_id {
        Some(c) => c.clone(),
        None => return json_error(StatusCode::NOT_FOUND, "Not found."),
    };
    let state_token = match random_hex(32) {
        Ok(s) => s,
        Err(_) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The request could not be completed.",
            )
        }
    };
    let expires = now_unix() + OAUTH_STATE_TTL;
    if state
        .call(
            "oauth_put",
            json!({"state": state_token, "expires": expires}),
        )
        .await
        .is_err()
    {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The request could not be completed.",
        );
    }
    let cookie = state_cookie_header(&state_token, state.cookie_secure());
    let url = format!(
        "https://github.com/login/oauth/authorize?client_id={}&scope=read:user&state={}",
        url_encode(&client_id),
        url_encode(&state_token)
    );
    redirect(&url, vec![(header::SET_COOKIE, cookie)])
}

#[derive(Deserialize)]
struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
}

async fn auth_github_callback(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<CallbackQuery>,
) -> Response {
    if !state.github_enabled() {
        return json_error(StatusCode::NOT_FOUND, "Not found.");
    }
    let clear_cookie = clear_state_cookie(state.cookie_secure());
    let Some(code) = q.code else {
        return redirect("/login", vec![(header::SET_COOKIE, clear_cookie)]);
    };
    let Some(state_param) = q.state else {
        return redirect("/login", vec![(header::SET_COOKIE, clear_cookie)]);
    };
    let Some(cookie_state) = cookie_value(&headers, STATE_COOKIE) else {
        return redirect("/login", vec![(header::SET_COOKIE, clear_cookie)]);
    };
    if !constant_eq(&cookie_state, &state_param) {
        return redirect("/login", vec![(header::SET_COOKIE, clear_cookie)]);
    }
    let consumed = match state
        .call("oauth_take", json!({"state": state_param}))
        .await
    {
        Ok(v) => v.as_bool().unwrap_or(false),
        Err(_) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The request could not be completed.",
            )
        }
    };
    if !consumed {
        return redirect("/login", vec![(header::SET_COOKIE, clear_cookie)]);
    }
    let secret = match state.github_secret.as_ref() {
        Some(s) => s.clone(),
        None => return redirect("/login", vec![(header::SET_COOKIE, clear_cookie)]),
    };
    let client_id = match &state.config.github_client_id {
        Some(c) => c.clone(),
        None => return redirect("/login", vec![(header::SET_COOKIE, clear_cookie)]),
    };
    let client = match reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
    {
        Ok(c) => c,
        Err(_) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The request could not be completed.",
            )
        }
    };
    let token_body = match client
        .post("https://github.com/login/oauth/access_token")
        .header("Accept", "application/json")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(format!(
            "client_id={}&client_secret={}&code={}",
            url_encode(&client_id),
            url_encode(&secret),
            url_encode(&code)
        ))
        .send()
        .await
    {
        Ok(r) => match r.text().await {
            Ok(t) => serde_json::from_str::<V>(&t).unwrap_or(V::Null),
            Err(_) => return redirect("/login", vec![(header::SET_COOKIE, clear_cookie)]),
        },
        Err(_) => return redirect("/login", vec![(header::SET_COOKIE, clear_cookie)]),
    };
    let Some(token) = token_body.get("access_token").and_then(|v| v.as_str()) else {
        return redirect("/login", vec![(header::SET_COOKIE, clear_cookie)]);
    };
    let user_body = match client
        .get("https://api.github.com/user")
        .header("Accept", "application/json")
        .header("Authorization", format!("Bearer {}", token))
        .header("User-Agent", "web-app")
        .send()
        .await
    {
        Ok(r) => match r.text().await {
            Ok(t) => serde_json::from_str::<V>(&t).unwrap_or(V::Null),
            Err(_) => return redirect("/login", vec![(header::SET_COOKIE, clear_cookie)]),
        },
        Err(_) => return redirect("/login", vec![(header::SET_COOKIE, clear_cookie)]),
    };
    let Some(login) = user_body.get("login").and_then(|v| v.as_str()) else {
        return redirect("/login", vec![(header::SET_COOKIE, clear_cookie)]);
    };
    let allowed = match state.allowed_login(login).await {
        Ok(b) => b,
        Err(_) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The request could not be completed.",
            )
        }
    };
    if !allowed {
        return redirect("/login", vec![(header::SET_COOKIE, clear_cookie)]);
    }
    let sid = match random_hex(32) {
        Ok(s) => s,
        Err(_) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The request could not be completed.",
            )
        }
    };
    let csrf = match random_hex(32) {
        Ok(s) => s,
        Err(_) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The request could not be completed.",
            )
        }
    };
    let expires = now_unix() + SESSION_TTL;
    if state
        .call(
            "login",
            json!({"sid": sid, "login": login, "csrf": csrf, "expires": expires}),
        )
        .await
        .is_err()
    {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The request could not be completed.",
        );
    }
    let session_cookie = session_cookie_header(&sid, state.cookie_secure());
    redirect(
        "/",
        vec![
            (header::SET_COOKIE, session_cookie),
            (header::SET_COOKIE, clear_cookie),
        ],
    )
}

fn state_etag(state: &V, login: &str, csrf: &str) -> String {
    let mut clone = state.clone();
    if let Some(obj) = clone.as_object_mut() {
        obj.remove("now");
    }
    let serialized = serde_json::to_string(&clone).unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(login.as_bytes());
    hasher.update(b"|");
    hasher.update(csrf.as_bytes());
    hasher.update(b"|");
    hasher.update(serialized.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        hex.push_str(&format!("{:02x}", b));
    }
    format!("\"{}\"", hex)
}

fn if_none_match_matches(headers: &HeaderMap, etag: &str) -> bool {
    let Some(v) = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    for part in v.split(',') {
        let p = part.trim();
        if p == "*" {
            return true;
        }
        let p = p.strip_prefix("W/").unwrap_or(p);
        if p == etag {
            return true;
        }
    }
    false
}

async fn api_state(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let session = match state.require_session(&headers).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    let sid = cookie_value(&headers, SESSION_COOKIE).unwrap_or_default();
    let mut web_state = match state.call("state", json!({"sid": sid})).await {
        Ok(v) => v,
        Err(_) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The request could not be completed.",
            )
        }
    };
    if let Some(obj) = web_state.as_object_mut() {
        obj.insert("me".to_string(), json!(session.login));
        obj.insert("csrf".to_string(), json!(session.csrf));
        obj.insert("now".to_string(), json!(now_unix()));
    }
    let etag = state_etag(&web_state, &session.login, &session.csrf);
    if if_none_match_matches(&headers, &etag) {
        let mut resp = Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .body(Body::empty())
            .unwrap_or_else(|_| {
                json_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "The request could not be completed.",
                )
            });
        if let Ok(hv) = HeaderValue::from_str(&etag) {
            resp.headers_mut().insert(header::ETAG, hv);
        }
        apply_common_headers(&mut resp);
        apply_private_headers(&mut resp);
        return resp;
    }
    let mut resp = json_response(StatusCode::OK, &web_state);
    if let Ok(hv) = HeaderValue::from_str(&etag) {
        resp.headers_mut().insert(header::ETAG, hv);
    }
    apply_common_headers(&mut resp);
    apply_private_headers(&mut resp);
    resp
}

async fn api_settings_get(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let _session = match state.require_session(&headers).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    let sid = cookie_value(&headers, SESSION_COOKIE).unwrap_or_default();
    let settings = match state.call("settings", json!({"sid": sid})).await {
        Ok(v) => v,
        Err(_) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The request could not be completed.",
            )
        }
    };
    let mut resp = json_response(StatusCode::OK, &settings);
    apply_common_headers(&mut resp);
    apply_private_headers(&mut resp);
    resp
}

fn require_csrf(session: &SessionInfo, form: &HashMap<String, String>) -> bool {
    let Some(csrf) = form.get("csrf") else {
        return false;
    };
    constant_eq(csrf, &session.csrf)
}

fn parse_ticket_query(raw: Option<&str>) -> std::result::Result<i64, Response> {
    let Some(raw) = raw else {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            "A ticket number is required.",
        ));
    };
    match raw.trim().parse::<i64>() {
        Ok(n) if n > 0 => Ok(n),
        _ => Err(json_error(
            StatusCode::BAD_REQUEST,
            "The ticket number is not valid.",
        )),
    }
}

async fn ticket_mutation(
    state: &Arc<AppState>,
    headers: &HeaderMap,
    form: &HashMap<String, String>,
    op: &'static str,
    ticket: i64,
) -> Response {
    let session = match state.require_session(headers).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    if !state.form_origin_ok(headers) {
        return json_error(StatusCode::FORBIDDEN, "The request was rejected.");
    }
    if !require_csrf(&session, form) {
        return json_error(StatusCode::FORBIDDEN, "The request was rejected.");
    }
    let sid = cookie_value(headers, SESSION_COOKIE).unwrap_or_default();
    match state
        .call(op, json!({"sid": sid, "csrf": session.csrf, "ticket": ticket}))
        .await
    {
        Ok(v) => {
            let mut resp = json_response(StatusCode::OK, &v);
            apply_common_headers(&mut resp);
            apply_private_headers(&mut resp);
            resp
        }
        Err(_) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The request could not be completed.",
        ),
    }
}

async fn api_stop(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let raw = query
        .get("t")
        .map(|s| s.as_str())
        .or_else(|| form.get("t").map(|s| s.as_str()));
    let ticket = match parse_ticket_query(raw) {
        Ok(t) => t,
        Err(r) => return r,
    };
    ticket_mutation(&state, &headers, &form, "stop", ticket).await
}

async fn api_retry(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let raw = query
        .get("t")
        .map(|s| s.as_str())
        .or_else(|| form.get("t").map(|s| s.as_str()));
    let ticket = match parse_ticket_query(raw) {
        Ok(t) => t,
        Err(r) => return r,
    };
    ticket_mutation(&state, &headers, &form, "retry", ticket).await
}

async fn ticket_dismiss(
    State(state): State<Arc<AppState>>,
    AxumPath(t): AxumPath<i64>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    if t <= 0 {
        return json_error(StatusCode::BAD_REQUEST, "The ticket number is not valid.");
    }
    ticket_mutation(&state, &headers, &form, "dismiss", t).await
}

async fn ticket_run_ci(
    State(state): State<Arc<AppState>>,
    AxumPath(t): AxumPath<i64>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    if t <= 0 {
        return json_error(StatusCode::BAD_REQUEST, "The ticket number is not valid.");
    }
    ticket_mutation(&state, &headers, &form, "run_ci", t).await
}

async fn simple_mutation(
    state: &Arc<AppState>,
    headers: &HeaderMap,
    form: &HashMap<String, String>,
    op: &'static str,
) -> Response {
    let session = match state.require_session(headers).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    if !state.form_origin_ok(headers) {
        return json_error(StatusCode::FORBIDDEN, "The request was rejected.");
    }
    if !require_csrf(&session, form) {
        return json_error(StatusCode::FORBIDDEN, "The request was rejected.");
    }
    let sid = cookie_value(headers, SESSION_COOKIE).unwrap_or_default();
    match state
        .call(op, json!({"sid": sid, "csrf": session.csrf}))
        .await
    {
        Ok(v) => {
            let mut resp = json_response(StatusCode::OK, &v);
            apply_common_headers(&mut resp);
            apply_private_headers(&mut resp);
            resp
        }
        Err(_) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The request could not be completed.",
        ),
    }
}

async fn api_pause(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    simple_mutation(&state, &headers, &form, "pause").await
}

async fn api_resume(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    simple_mutation(&state, &headers, &form, "resume").await
}

fn validation_error(error: &str, fields: V) -> Response {
    let mut resp = json_response(
        StatusCode::OK,
        &json!({"ok": false, "error": error, "fields": fields}),
    );
    apply_common_headers(&mut resp);
    apply_private_headers(&mut resp);
    resp
}

fn parse_people(raw: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for piece in raw.split([',', '\n', '\r']) {
        let piece = piece.trim();
        if piece.is_empty() {
            continue;
        }
        if let Some((g, c)) = piece.split_once(':') {
            let g = g.trim();
            let c = c.trim();
            if !g.is_empty() && !c.is_empty() {
                out.push((g.to_string(), c.to_string()));
            }
        }
    }
    out
}

async fn api_settings_post(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let session = match state.require_session(&headers).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    if !state.form_origin_ok(&headers) {
        return json_error(StatusCode::FORBIDDEN, "The request was rejected.");
    }
    if !require_csrf(&session, &form) {
        return json_error(StatusCode::FORBIDDEN, "The request was rejected.");
    }
    let sid = cookie_value(&headers, SESSION_COOKIE).unwrap_or_default();
    let current = match state.call("settings", json!({"sid": sid})).await {
        Ok(v) => v,
        Err(_) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The request could not be completed.",
            )
        }
    };
    let current_repo = current
        .get("repo")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let mut fields = serde_json::Map::new();
    let mut updated = current.clone();
    if let Some(obj) = updated.as_object_mut() {
        if let Some(repo) = form.get("repo") {
            if repo.trim() != current_repo {
                fields.insert(
                    "repo".to_string(),
                    json!("The repository cannot be changed here."),
                );
            }
        }
        if let Some(label) = form.get("label") {
            if !label.trim().is_empty() {
                obj.insert("label".to_string(), json!(label.trim()));
            }
        }
        if let Some(channel) = form.get("channel") {
            if !channel.trim().is_empty() {
                obj.insert("channel".to_string(), json!(channel.trim()));
            }
        }
        if let Some(model) = form.get("planner_model") {
            if !model.trim().is_empty() {
                obj.insert("planner_model".to_string(), json!(model.trim()));
            }
        }
        if let Some(model) = form.get("implementer_model") {
            if !model.trim().is_empty() {
                obj.insert("implementer_model".to_string(), json!(model.trim()));
            }
        }
        if let Some(limit) = form.get("spend_limit_usd") {
            let trimmed = limit.trim();
            if !trimmed.is_empty() {
                match trimmed.parse::<f64>() {
                    Ok(n) if n.is_finite() && n > 0.0 => {
                        obj.insert("spend_limit_usd".to_string(), json!(n));
                    }
                    Ok(0.0) => {
                        fields.insert(
                            "spend_limit_usd".to_string(),
                            json!("The spending limit must be greater than zero."),
                        );
                    }
                    _ => {
                        fields.insert(
                            "spend_limit_usd".to_string(),
                            json!("The spending limit must be a positive number."),
                        );
                    }
                }
            }
        }
        if let Some(mc) = form.get("max_concurrent") {
            let trimmed = mc.trim();
            if !trimmed.is_empty() {
                match trimmed.parse::<i64>() {
                    Ok(n) if n > 0 => {
                        obj.insert("max_concurrent".to_string(), json!(n));
                    }
                    _ => {
                        fields.insert(
                            "max_concurrent".to_string(),
                            json!("The concurrency limit must be a positive integer."),
                        );
                    }
                }
            }
        }
        if let Some(people_raw) = form.get("people") {
            let people = parse_people(people_raw);
            let arr: Vec<V> = people
                .iter()
                .map(|(g, c)| json!({"github": g, "chat": c}))
                .collect();
            obj.insert("people".to_string(), json!(arr));
        }
    }
    if !fields.is_empty() {
        return validation_error("The settings are not valid.", V::Object(fields));
    }
    match state
        .call(
            "save_settings",
            json!({"sid": sid, "csrf": session.csrf, "settings": updated}),
        )
        .await
    {
        Ok(v) => {
            let mut resp = json_response(StatusCode::OK, &v);
            apply_common_headers(&mut resp);
            apply_private_headers(&mut resp);
            resp
        }
        Err(_) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The request could not be completed.",
        ),
    }
}

#[derive(Deserialize)]
struct OutputQuery {
    ticket: Option<String>,
    after: Option<String>,
}

async fn api_output(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<OutputQuery>,
) -> Response {
    if let Err(r) = state.require_session(&headers).await {
        return r;
    }
    let Some(ticket_raw) = q.ticket else {
        return json_error(StatusCode::BAD_REQUEST, "A ticket number is required.");
    };
    let ticket = match ticket_raw.trim().parse::<i64>() {
        Ok(n) if n > 0 => n,
        _ => {
            return json_error(
                StatusCode::BAD_REQUEST,
                "The ticket number is not valid.",
            )
        }
    };
    let after = match q.after {
        Some(raw) => match raw.trim().parse::<i64>() {
            Ok(n) if n >= 0 => n,
            _ => {
                return json_error(
                    StatusCode::BAD_REQUEST,
                    "The output cursor is not valid.",
                )
            }
        },
        None => 0,
    };
    let sid = cookie_value(&headers, SESSION_COOKIE).unwrap_or_default();
    let v = match state
        .call(
            "output",
            json!({"sid": sid, "ticket": ticket, "after": after}),
        )
        .await
    {
        Ok(v) => v,
        Err(_) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The request could not be completed.",
            )
        }
    };
    let lines = v.get("lines").cloned().unwrap_or(json!([]));
    let next = v.get("next").cloned().unwrap_or(json!(after));
    let body = json!({"lines": lines, "next": next});
    let mut resp = json_response(StatusCode::OK, &body);
    apply_common_headers(&mut resp);
    apply_private_headers(&mut resp);
    resp
}

fn ticket_number(v: &V) -> Option<i64> {
    v.get("number").and_then(|n| n.as_i64())
}

fn tickets_snapshot(v: &V) -> Vec<V> {
    v.get("tickets")
        .and_then(|t| t.as_array())
        .cloned()
        .unwrap_or_default()
}

fn diff_tickets(previous: &HashMap<i64, V>, current: &[V]) -> Vec<V> {
    let mut changed = Vec::new();
    for t in current {
        if let Some(num) = ticket_number(t) {
            match previous.get(&num) {
                Some(prev) if prev == t => {}
                _ => changed.push(t.clone()),
            }
        }
    }
    changed
}

fn sse_event(event: &str, data: &str, id: Option<&str>) -> String {
    let mut out = String::new();
    if let Some(id) = id {
        out.push_str("id: ");
        out.push_str(id);
        out.push('\n');
    }
    out.push_str("event: ");
    out.push_str(event);
    out.push('\n');
    for line in data.split('\n') {
        out.push_str("data: ");
        out.push_str(line);
        out.push('\n');
    }
    out.push('\n');
    out
}

async fn api_stream(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<OutputQuery>,
) -> Response {
    if let Err(r) = state.require_session(&headers).await {
        return r;
    }
    if !state.stream_origin_ok(&headers) {
        return json_error(StatusCode::FORBIDDEN, "The request was rejected.");
    }
    let ticket = match q.ticket {
        Some(raw) => match raw.trim().parse::<i64>() {
            Ok(n) if n > 0 => Some(n),
            _ => {
                return json_error(
                    StatusCode::BAD_REQUEST,
                    "The ticket number is not valid.",
                )
            }
        },
        None => None,
    };
    let permit = match state.permits.clone().try_acquire_owned() {
        Ok(p) => p,
        Err(_) => {
            return json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "The stream limit was reached.",
            )
        }
    };
    let sid = cookie_value(&headers, SESSION_COOKIE).unwrap_or_default();
    let mut last_id = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<i64>().ok())
        .filter(|n| *n >= 0)
        .unwrap_or(0);
    if let Some(after) = &q.after {
        match after.trim().parse::<i64>() {
            Ok(a) if a >= 0 => last_id = last_id.max(a),
            _ => {
                drop(permit);
                return json_error(
                    StatusCode::BAD_REQUEST,
                    "The output cursor is not valid.",
                );
            }
        }
    }
    let mut wake_rx = state.wakes.subscribe();
    let initial_state = match state.call("state", json!({"sid": sid})).await {
        Ok(v) => v,
        Err(_) => {
            drop(permit);
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The request could not be completed.",
            );
        }
    };
    let initial_tickets = tickets_snapshot(&initial_state);
    let mut known: HashMap<i64, V> = HashMap::new();
    for t in &initial_tickets {
        if let Some(n) = ticket_number(t) {
            known.insert(n, t.clone());
        }
    }
    let state_for_stream = state.clone();
    let keepalive_duration = if cfg!(test) {
        Duration::from_millis(200)
    } else {
        Duration::from_secs(15)
    };
    let stream_body = stream! {
        let _permit = permit;
        let initial_json = serde_json::to_string(&initial_tickets).unwrap_or_else(|_| "[]".to_string());
        yield Ok::<Vec<u8>, std::io::Error>(sse_event("tickets", &initial_json, None).into_bytes());
        let mut cursor = last_id;
        if let Some(t) = ticket {
            loop {
                let page = state_for_stream.call("output", json!({"sid": sid, "ticket": t, "after": cursor})).await;
                match page {
                    Ok(v) => {
                        let lines = v.get("lines").and_then(|l| l.as_array()).cloned().unwrap_or_default();
                        if lines.is_empty() {
                            break;
                        }
                        let mut last_seq = cursor;
                        for line in lines {
                            let seq = line.get("seq").and_then(|s| s.as_i64()).unwrap_or(cursor);
                            let at = line.get("at").cloned().unwrap_or(json!(0));
                            let kind = line.get("kind").cloned().unwrap_or(json!("raw"));
                            let text = line.get("text").cloned().unwrap_or(json!(""));
                            let payload = json!({"seq": seq, "at": at, "kind": kind, "text": text});
                            let data = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
                            let id = seq.to_string();
                            yield Ok::<Vec<u8>, std::io::Error>(sse_event("output", &data, Some(&id)).into_bytes());
                            last_seq = last_seq.max(seq);
                            cursor = last_seq;
                        }
                        let next = v.get("next").and_then(|n| n.as_i64()).unwrap_or(cursor);
                        if next > cursor {
                            cursor = next;
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        let mut keepalive = tokio::time::interval(keepalive_duration);
        keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        keepalive.tick().await;
        let mut last_reconcile = tokio::time::Instant::now();
        loop {
            let mut do_keepalive = false;
            let mut do_close = false;
            let mut lagged = false;
            tokio::select! {
                _ = keepalive.tick() => { do_keepalive = true; }
                recv = wake_rx.recv() => {
                    match recv {
                        Ok(()) => {}
                        Err(broadcast::error::RecvError::Lagged(_)) => { lagged = true; }
                        Err(broadcast::error::RecvError::Closed) => { do_close = true; }
                    }
                }
                _ = tokio::time::sleep_until(last_reconcile + Duration::from_secs(1)) => {}
            }
            if do_close {
                yield Ok::<Vec<u8>, std::io::Error>(b": closed\n\n".to_vec());
                break;
            }
            if do_keepalive {
                yield Ok::<Vec<u8>, std::io::Error>(b": keepalive\n\n".to_vec());
            }
            if tokio::time::Instant::now() >= last_reconcile + Duration::from_secs(1) || lagged {
                last_reconcile = tokio::time::Instant::now();
            }
            match state_for_stream.session(&sid).await {
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => break,
            }
            match state_for_stream.call("state", json!({"sid": sid})).await {
                Ok(v) => {
                    let current = tickets_snapshot(&v);
                    if lagged {
                        let all = serde_json::to_string(&current).unwrap_or_else(|_| "[]".to_string());
                        yield Ok::<Vec<u8>, std::io::Error>(sse_event("tickets", &all, None).into_bytes());
                        known.clear();
                        for t in &current {
                            if let Some(n) = ticket_number(t) {
                                known.insert(n, t.clone());
                            }
                        }
                    } else {
                        let changed = diff_tickets(&known, &current);
                        if !changed.is_empty() {
                            let data = serde_json::to_string(&changed).unwrap_or_else(|_| "[]".to_string());
                            yield Ok::<Vec<u8>, std::io::Error>(sse_event("tickets", &data, None).into_bytes());
                            for t in &current {
                                if let Some(n) = ticket_number(t) {
                                    known.insert(n, t.clone());
                                }
                            }
                        }
                    }
                }
                Err(_) => break,
            }
            if let Some(t) = ticket {
                loop {
                    let page = state_for_stream.call("output", json!({"sid": sid, "ticket": t, "after": cursor})).await;
                    match page {
                        Ok(v) => {
                            let lines = v.get("lines").and_then(|l| l.as_array()).cloned().unwrap_or_default();
                            if lines.is_empty() {
                                break;
                            }
                            let mut last_seq = cursor;
                            for line in lines {
                                let seq = line.get("seq").and_then(|s| s.as_i64()).unwrap_or(cursor);
                                let at = line.get("at").cloned().unwrap_or(json!(0));
                                let kind = line.get("kind").cloned().unwrap_or(json!("raw"));
                                let text = line.get("text").cloned().unwrap_or(json!(""));
                                let payload = json!({"seq": seq, "at": at, "kind": kind, "text": text});
                                let data = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
                                let id = seq.to_string();
                                yield Ok::<Vec<u8>, std::io::Error>(sse_event("output", &data, Some(&id)).into_bytes());
                                last_seq = last_seq.max(seq);
                                cursor = last_seq;
                            }
                            let next = v.get("next").and_then(|n| n.as_i64()).unwrap_or(cursor);
                            if next > cursor {
                                cursor = next;
                            }
                        }
                        Err(_) => break,
                    }
                }
            }
        }
    };
    let body = Body::from_stream(stream_body);
    let mut resp = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-cache")
        .header("x-accel-buffering", "no")
        .body(body)
        .unwrap_or_else(|_| {
            json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The request could not be completed.",
            )
        });
    apply_common_headers(&mut resp);
    apply_private_headers(&mut resp);
    resp
}

async fn not_found() -> Response {
    json_error(StatusCode::NOT_FOUND, "Not found.")
}

pub fn router(config: Config, call: Call, wakes: broadcast::Sender<()>) -> Router {
    let passwords = load_passwords(&config.passwords_file).unwrap_or_default();
    let github_secret = load_github_secret(&config.github_client_secret_file);
    let state = Arc::new(AppState {
        config,
        call,
        wakes,
        permits: Arc::new(Semaphore::new(MAX_STREAMS)),
        passwords: Arc::new(passwords),
        github_secret: Arc::new(github_secret),
    });
    Router::new()
        .route("/", get(page_handler))
        .route("/t/{id}", get(page_handler))
        .route("/admin", get(page_handler))
        .route("/static/app.css", get(static_css))
        .route("/static/app.js", get(static_js))
        .route("/static/geist-mono.woff2", get(static_font))
        .route("/static/favicon.svg", get(static_favicon))
        .route("/favicon.ico", get(static_favicon))
        .route("/login", get(login_get).post(login_post))
        .route("/logout", post(logout_post))
        .route("/auth/github", get(auth_github_start_real))
        .route("/auth/github/callback", get(auth_github_callback))
        .route("/api/state", get(api_state))
        .route("/api/settings", get(api_settings_get).post(api_settings_post))
        .route("/api/stream", get(api_stream))
        .route("/api/output", get(api_output))
        .route("/api/stop", post(api_stop))
        .route("/api/retry", post(api_retry))
        .route("/api/pause", post(api_pause))
        .route("/api/resume", post(api_resume))
        .route("/tickets/{id}/dismiss", post(ticket_dismiss))
        .route("/tickets/{id}/run-ci", post(ticket_run_ci))
        .fallback(not_found)
        .with_state(state)
}

pub async fn serve(
    config: Config,
    call: Call,
    wakes: broadcast::Sender<()>,
) -> Result<()> {
    let addr = config.listen;
    let app = router(config, call, wakes);
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|_| Error("The server could not bind to the address.".to_string()))?;
    axum::serve(listener, app)
        .await
        .map_err(|_| Error("The server stopped unexpectedly.".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Mutex, OnceLock};
    use tokio::sync::broadcast;

    static DIR_COUNTER: AtomicUsize = AtomicUsize::new(0);
    static TEST_HASH: OnceLock<String> = OnceLock::new();

    fn test_hash() -> String {
        TEST_HASH
            .get_or_init(|| hash_password("correct-horse").unwrap())
            .clone()
    }

    fn temp_dir(name: &str) -> PathBuf {
        let n = DIR_COUNTER.fetch_add(1, Ordering::SeqCst);
        let base = std::env::temp_dir().join(format!(
            "web-test-{}-{}-{}",
            name,
            std::process::id(),
            n
        ));
        std::fs::create_dir_all(&base).unwrap();
        base
    }

    struct FakeBackend {
        sessions: Mutex<HashMap<String, V>>,
        settings: Mutex<V>,
        state: Mutex<V>,
        output: Mutex<HashMap<i64, Vec<V>>>,
        oauth_states: Mutex<HashSet<String>>,
        allowed: Mutex<HashSet<String>>,
        calls: Mutex<Vec<String>>,
        fail: Mutex<bool>,
    }

    impl FakeBackend {
        fn new() -> Arc<Self> {
            let mut sessions = HashMap::new();
            sessions.insert(
                "sid1".to_string(),
                json!({"login": "alice", "csrf": "csrf1"}),
            );
            let settings = json!({
                "repo": "owner/name",
                "label": "bug",
                "channel": "general",
                "planner_model": "m1",
                "implementer_model": "m2",
                "spend_limit_usd": 1.0,
                "max_concurrent": 2,
                "people": [{"github": "alice", "chat": "alice"}]
            });
            let state = json!({
                "me": "alice",
                "csrf": "csrf1",
                "repo": "owner/name",
                "paused": false,
                "now": 100,
                "tickets": []
            });
            let mut allowed = HashSet::new();
            allowed.insert("alice".to_string());
            Arc::new(Self {
                sessions: Mutex::new(sessions),
                settings: Mutex::new(settings),
                state: Mutex::new(state),
                output: Mutex::new(HashMap::new()),
                oauth_states: Mutex::new(HashSet::new()),
                allowed: Mutex::new(allowed),
                calls: Mutex::new(Vec::new()),
                fail: Mutex::new(false),
            })
        }

        fn call_fn(self: &Arc<Self>) -> Call {
            let backend = self.clone();
            Arc::new(move |op, args| {
                let backend = backend.clone();
                Box::pin(async move { backend.handle(op, args).await })
            })
        }

        async fn handle(&self, op: &'static str, args: V) -> Result<V> {
            self.calls.lock().unwrap().push(op.to_string());
            if *self.fail.lock().unwrap() {
                return Err(Error("backend failure".to_string()));
            }
            match op {
                "session" => {
                    let sid = args.get("sid").and_then(|v| v.as_str()).unwrap_or("");
                    let sessions = self.sessions.lock().unwrap();
                    Ok(sessions.get(sid).cloned().unwrap_or(V::Null))
                }
                "login" => {
                    let sid = args.get("sid").and_then(|v| v.as_str()).unwrap_or("");
                    let mut sessions = self.sessions.lock().unwrap();
                    sessions.insert(
                        sid.to_string(),
                        json!({
                            "login": args.get("login").cloned().unwrap_or(V::Null),
                            "csrf": args.get("csrf").cloned().unwrap_or(V::Null)
                        }),
                    );
                    Ok(json!({"ok": true}))
                }
                "logout" => {
                    let sid = args.get("sid").and_then(|v| v.as_str()).unwrap_or("");
                    self.sessions.lock().unwrap().remove(sid);
                    Ok(json!({"ok": true}))
                }
                "oauth_put" => {
                    let s = args.get("state").and_then(|v| v.as_str()).unwrap_or("");
                    self.oauth_states.lock().unwrap().insert(s.to_string());
                    Ok(json!({"ok": true}))
                }
                "oauth_take" => {
                    let s = args.get("state").and_then(|v| v.as_str()).unwrap_or("");
                    let removed = self.oauth_states.lock().unwrap().remove(s);
                    Ok(json!(removed))
                }
                "oauth_allowed" => {
                    let login = args.get("login").and_then(|v| v.as_str()).unwrap_or("");
                    let allowed = self.allowed.lock().unwrap();
                    Ok(json!(allowed.contains(&normalize_login(login))))
                }
                "settings" => Ok(self.settings.lock().unwrap().clone()),
                "state" => Ok(self.state.lock().unwrap().clone()),
                "output" => {
                    let ticket = args.get("ticket").and_then(|v| v.as_i64()).unwrap_or(0);
                    let after = args.get("after").and_then(|v| v.as_i64()).unwrap_or(0);
                    let output = self.output.lock().unwrap();
                    let all = output.get(&ticket).cloned().unwrap_or_default();
                    let mut lines: Vec<V> = all
                        .into_iter()
                        .filter(|l| l.get("seq").and_then(|s| s.as_i64()).unwrap_or(0) > after)
                        .collect();
                    lines.sort_by_key(|l| l.get("seq").and_then(|s| s.as_i64()).unwrap_or(0));
                    lines.truncate(OUTPUT_PAGE);
                    let next = lines
                        .last()
                        .and_then(|l| l.get("seq").and_then(|s| s.as_i64()))
                        .unwrap_or(after);
                    Ok(json!({"lines": lines, "next": next}))
                }
                "save_settings" => {
                    let settings = args.get("settings").cloned().unwrap_or(V::Null);
                    *self.settings.lock().unwrap() = settings;
                    Ok(json!({"ok": true}))
                }
                _ => Ok(json!({"ok": true})),
            }
        }
    }

    fn test_config(dir: &std::path::Path) -> Config {
        let passwords = dir.join("passwords");
        let content = format!("alice:{}\n", test_hash());
        std::fs::write(&passwords, content).unwrap();
        std::fs::write(
            dir.join("login.html"),
            "<html>{{error}}{{hidden}}{{github}}</html>",
        )
        .unwrap();
        std::fs::write(dir.join("app.html"), "<html>app</html>").unwrap();
        std::fs::write(dir.join("app.css"), "body{}").unwrap();
        std::fs::write(dir.join("app.js"), "console.log(1)").unwrap();
        std::fs::write(dir.join("geist-mono.woff2"), b"fontdata").unwrap();
        std::fs::write(dir.join("favicon.svg"), "<svg></svg>").unwrap();
        Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            assets: dir.to_path_buf(),
            passwords_file: passwords,
            github_client_id: None,
            github_client_secret_file: None,
            public_origin: None,
        }
    }

    struct TestServer {
        base: String,
        handle: tokio::task::JoinHandle<()>,
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.handle.abort();
        }
    }

    async fn start_server(
        config: Config,
        backend: &Arc<FakeBackend>,
    ) -> (TestServer, broadcast::Sender<()>) {
        let (tx, _rx) = broadcast::channel(16);
        let app = router(config, backend.call_fn(), tx.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (
            TestServer {
                base: format!("http://{}", addr),
                handle,
            },
            tx,
        )
    }

    fn test_client() -> reqwest::Client {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap()
    }

    fn url(server: &TestServer, path: &str) -> String {
        format!("{}{}", server.base, path)
    }

    async fn get_with_cookie(
        client: &reqwest::Client,
        server: &TestServer,
        path: &str,
        cookie: Option<&str>,
    ) -> reqwest::Response {
        let mut req = client.get(url(server, path));
        if let Some(c) = cookie {
            req = req.header("Cookie", c);
        }
        req.send().await.unwrap()
    }

    async fn post_form(
        client: &reqwest::Client,
        server: &TestServer,
        path: &str,
        cookie: Option<&str>,
        form: &str,
    ) -> reqwest::Response {
        post_form_with_origin(client, server, path, cookie, &server.base, form).await
    }

    async fn post_form_with_origin(
        client: &reqwest::Client,
        server: &TestServer,
        path: &str,
        cookie: Option<&str>,
        origin: &str,
        form: &str,
    ) -> reqwest::Response {
        let mut req = client
            .post(url(server, path))
            .header("Origin", origin)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(form.to_string());
        if let Some(c) = cookie {
            req = req.header("Cookie", c);
        }
        req.send().await.unwrap()
    }

    async fn read_until(
        resp: &mut reqwest::Response,
        needle: &str,
        timeout: Duration,
    ) -> String {
        let deadline = tokio::time::Instant::now() + timeout;
        let mut buf = String::new();
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(remaining, resp.chunk()).await {
                Ok(Ok(Some(bytes))) => {
                    buf.push_str(&String::from_utf8_lossy(&bytes));
                    if buf.contains(needle) {
                        break;
                    }
                }
                _ => break,
            }
        }
        buf
    }

    #[tokio::test]
    async fn csp_and_headers_present() {
        let dir = temp_dir("csp");
        let backend = FakeBackend::new();
        let (server, _tx) = start_server(test_config(&dir), &backend).await;
        let client = test_client();
        let resp = get_with_cookie(&client, &server, "/login", None).await;
        assert_eq!(resp.status().as_u16(), 200);
        let h = resp.headers();
        assert_eq!(
            h.get("content-security-policy").unwrap().to_str().unwrap(),
            CSP
        );
        assert_eq!(
            h.get("referrer-policy").unwrap().to_str().unwrap(),
            "same-origin"
        );
        assert_eq!(
            h.get("x-content-type-options").unwrap().to_str().unwrap(),
            "nosniff"
        );
    }

    #[tokio::test]
    async fn static_assets_mime() {
        let dir = temp_dir("static");
        let backend = FakeBackend::new();
        let (server, _tx) = start_server(test_config(&dir), &backend).await;
        let client = test_client();
        let resp = get_with_cookie(&client, &server, "/static/app.css", None).await;
        assert_eq!(resp.status().as_u16(), 200);
        assert!(resp
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("text/css"));
        let resp = get_with_cookie(&client, &server, "/static/app.js", None).await;
        assert_eq!(resp.status().as_u16(), 200);
        assert!(resp
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("text/javascript"));
        let resp = get_with_cookie(&client, &server, "/static/geist-mono.woff2", None).await;
        assert_eq!(resp.status().as_u16(), 200);
        assert_eq!(
            resp.headers().get("content-type").unwrap().to_str().unwrap(),
            "font/woff2"
        );
        let resp = get_with_cookie(&client, &server, "/static/nope.css", None).await;
        assert_eq!(resp.status().as_u16(), 404);
    }

    #[tokio::test]
    async fn favicon_served() {
        let dir = temp_dir("favicon");
        let backend = FakeBackend::new();
        let (server, _tx) = start_server(test_config(&dir), &backend).await;
        let client = test_client();
        let resp = get_with_cookie(&client, &server, "/static/favicon.svg", None).await;
        assert_eq!(resp.status().as_u16(), 200);
        assert_eq!(
            resp.headers().get("content-type").unwrap().to_str().unwrap(),
            "image/svg+xml"
        );
        let resp = get_with_cookie(&client, &server, "/favicon.ico", None).await;
        assert_eq!(resp.status().as_u16(), 200);
        assert_eq!(
            resp.headers().get("content-type").unwrap().to_str().unwrap(),
            "image/svg+xml"
        );
    }

    #[tokio::test]
    async fn page_requires_login() {
        let dir = temp_dir("page");
        let backend = FakeBackend::new();
        let (server, _tx) = start_server(test_config(&dir), &backend).await;
        let client = test_client();
        let resp = get_with_cookie(&client, &server, "/", None).await;
        assert_eq!(resp.status().as_u16(), 303);
        assert_eq!(resp.headers().get("location").unwrap(), "/login");
        let resp = get_with_cookie(&client, &server, "/", Some("session=sid1")).await;
        assert_eq!(resp.status().as_u16(), 200);
        let body = resp.text().await.unwrap();
        assert!(body.contains("app"));
    }

    #[tokio::test]
    async fn api_state_requires_login_json_401() {
        let dir = temp_dir("state401");
        let backend = FakeBackend::new();
        let (server, _tx) = start_server(test_config(&dir), &backend).await;
        let client = test_client();
        let resp = get_with_cookie(&client, &server, "/api/state", None).await;
        assert_eq!(resp.status().as_u16(), 401);
        assert_eq!(
            resp.headers().get("content-type").unwrap().to_str().unwrap(),
            "application/json"
        );
    }

    #[tokio::test]
    async fn password_login_success_and_failure() {
        let dir = temp_dir("login");
        let backend = FakeBackend::new();
        let (server, _tx) = start_server(test_config(&dir), &backend).await;
        let client = test_client();
        let resp = post_form(
            &client,
            &server,
            "/login",
            None,
            "username=alice&password=wrong",
        )
        .await;
        assert_eq!(resp.status().as_u16(), 401);
        let body = resp.text().await.unwrap();
        assert!(body.contains("incorrect"));
        let resp = post_form(
            &client,
            &server,
            "/login",
            None,
            "username=alice&password=correct-horse",
        )
        .await;
        assert_eq!(resp.status().as_u16(), 303);
        assert_eq!(resp.headers().get("location").unwrap(), "/");
        let cookie = resp
            .headers()
            .get("set-cookie")
            .unwrap()
            .to_str()
            .unwrap();
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("SameSite=Lax"));
    }

    #[tokio::test]
    async fn login_template_escapes_error_and_github() {
        let dir = temp_dir("tmpl");
        let mut config = test_config(&dir);
        config.github_client_id = Some("cid".to_string());
        let secret = dir.join("secret");
        std::fs::write(&secret, "shh").unwrap();
        config.github_client_secret_file = Some(secret);
        let backend = FakeBackend::new();
        let (server, _tx) = start_server(config, &backend).await;
        let client = test_client();
        let resp = get_with_cookie(&client, &server, "/login", None).await;
        let body = resp.text().await.unwrap();
        assert!(body.contains("/auth/github"));

        let dir2 = temp_dir("tmpl2");
        let backend2 = FakeBackend::new();
        let (server2, _tx2) = start_server(test_config(&dir2), &backend2).await;
        let resp = get_with_cookie(&client, &server2, "/login", None).await;
        let body = resp.text().await.unwrap();
        assert!(!body.contains("/auth/github"));
    }

    #[tokio::test]
    async fn wrong_origin_and_csrf_rejected() {
        let dir = temp_dir("csrf");
        let backend = FakeBackend::new();
        let (server, _tx) = start_server(test_config(&dir), &backend).await;
        let client = test_client();
        let resp = post_form_with_origin(
            &client,
            &server,
            "/api/pause",
            Some("session=sid1"),
            "https://evil.example",
            "csrf=csrf1",
        )
        .await;
        assert_eq!(resp.status().as_u16(), 403);
        let resp = post_form(
            &client,
            &server,
            "/api/pause",
            Some("session=sid1"),
            "csrf=wrong",
        )
        .await;
        assert_eq!(resp.status().as_u16(), 403);
        let resp = post_form(
            &client,
            &server,
            "/api/pause",
            Some("session=sid1"),
            "csrf=csrf1",
        )
        .await;
        assert_eq!(resp.status().as_u16(), 200);
    }

    #[tokio::test]
    async fn mutations_valid_forms() {
        let dir = temp_dir("mut");
        let backend = FakeBackend::new();
        let (server, _tx) = start_server(test_config(&dir), &backend).await;
        let client = test_client();
        let cases = vec![
            ("/api/stop", "csrf=csrf1&t=41"),
            ("/api/retry", "csrf=csrf1&t=41"),
            ("/tickets/41/dismiss", "csrf=csrf1"),
            ("/tickets/41/run-ci", "csrf=csrf1"),
            ("/api/pause", "csrf=csrf1"),
            ("/api/resume", "csrf=csrf1"),
        ];
        for (path, body) in cases {
            let resp = post_form(
                &client,
                &server,
                path,
                Some("session=sid1"),
                body,
            )
            .await;
            assert_eq!(resp.status().as_u16(), 200, "path {}", path);
        }
        let resp = post_form(
            &client,
            &server,
            "/logout",
            Some("session=sid1"),
            "csrf=csrf1",
        )
        .await;
        assert_eq!(resp.status().as_u16(), 303);
        assert_eq!(resp.headers().get("location").unwrap(), "/login");
    }

    #[tokio::test]
    async fn mutations_ticket_in_query_string() {
        let dir = temp_dir("mutq");
        let backend = FakeBackend::new();
        let (server, _tx) = start_server(test_config(&dir), &backend).await;
        let client = test_client();
        for path in ["/api/stop?t=41", "/api/retry?t=41"] {
            let resp = post_form(
                &client,
                &server,
                path,
                Some("session=sid1"),
                "csrf=csrf1",
            )
            .await;
            assert_eq!(resp.status().as_u16(), 200, "path {}", path);
        }
    }

    #[tokio::test]
    async fn settings_validation() {
        let dir = temp_dir("settings");
        let backend = FakeBackend::new();
        let (server, _tx) = start_server(test_config(&dir), &backend).await;
        let client = test_client();
        let resp = post_form(
            &client,
            &server,
            "/api/settings",
            Some("session=sid1"),
            "csrf=csrf1&repo=other/repo",
        )
        .await;
        assert_eq!(resp.status().as_u16(), 200);
        let v: V = serde_json::from_str(&resp.text().await.unwrap()).unwrap();
        assert_eq!(v.get("ok").and_then(|b| b.as_bool()), Some(false));
        assert!(v.get("fields").unwrap().get("repo").is_some());

        let resp = post_form(
            &client,
            &server,
            "/api/settings",
            Some("session=sid1"),
            "csrf=csrf1&spend_limit_usd=0",
        )
        .await;
        let v: V = serde_json::from_str(&resp.text().await.unwrap()).unwrap();
        assert!(v.get("fields").unwrap().get("spend_limit_usd").is_some());

        let resp = post_form(
            &client,
            &server,
            "/api/settings",
            Some("session=sid1"),
            "csrf=csrf1&label=new&spend_limit_usd=2.5&max_concurrent=3&people=bob:bob,carol:carol",
        )
        .await;
        let v: V = serde_json::from_str(&resp.text().await.unwrap()).unwrap();
        assert_eq!(v.get("ok").and_then(|b| b.as_bool()), Some(true));
    }

    #[tokio::test]
    async fn etag_stable_and_invalidated() {
        let dir = temp_dir("etag");
        let backend = FakeBackend::new();
        let (server, _tx) = start_server(test_config(&dir), &backend).await;
        let client = test_client();
        let resp = get_with_cookie(&client, &server, "/api/state", Some("session=sid1")).await;
        let etag1 = resp
            .headers()
            .get("etag")
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        *backend.state.lock().unwrap().get_mut("now").unwrap() = json!(999999);
        let resp = get_with_cookie(&client, &server, "/api/state", Some("session=sid1")).await;
        let etag2 = resp
            .headers()
            .get("etag")
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert_eq!(etag1, etag2);
        let resp = client
            .get(url(&server, "/api/state"))
            .header("Cookie", "session=sid1")
            .header("If-None-Match", &etag1)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status().as_u16(), 304);
        *backend.state.lock().unwrap().get_mut("paused").unwrap() = json!(true);
        let resp = get_with_cookie(&client, &server, "/api/state", Some("session=sid1")).await;
        let etag3 = resp
            .headers()
            .get("etag")
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert_ne!(etag1, etag3);
    }

    #[tokio::test]
    async fn output_cursor_and_validation() {
        let dir = temp_dir("output");
        let backend = FakeBackend::new();
        {
            let mut out = backend.output.lock().unwrap();
            out.insert(
                41,
                vec![
                    json!({"seq": 1, "at": 10, "kind": "say", "text": "a"}),
                    json!({"seq": 2, "at": 11, "kind": "say", "text": "b"}),
                    json!({"seq": 3, "at": 12, "kind": "say", "text": "c"}),
                ],
            );
        }
        let (server, _tx) = start_server(test_config(&dir), &backend).await;
        let client = test_client();
        let resp = get_with_cookie(
            &client,
            &server,
            "/api/output?ticket=41&after=0",
            Some("session=sid1"),
        )
        .await;
        assert_eq!(resp.status().as_u16(), 200);
        let v: V = serde_json::from_str(&resp.text().await.unwrap()).unwrap();
        assert_eq!(v.get("next").and_then(|n| n.as_i64()), Some(3));
        let resp = get_with_cookie(
            &client,
            &server,
            "/api/output?ticket=41&after=1",
            Some("session=sid1"),
        )
        .await;
        let v: V = serde_json::from_str(&resp.text().await.unwrap()).unwrap();
        let lines = v.get("lines").unwrap().as_array().unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].get("seq").and_then(|s| s.as_i64()), Some(2));
        let resp = get_with_cookie(
            &client,
            &server,
            "/api/output?ticket=0&after=0",
            Some("session=sid1"),
        )
        .await;
        assert_eq!(resp.status().as_u16(), 400);
        let resp = get_with_cookie(
            &client,
            &server,
            "/api/output?ticket=41&after=-1",
            Some("session=sid1"),
        )
        .await;
        assert_eq!(resp.status().as_u16(), 400);
    }

    #[tokio::test]
    async fn stream_reconnect_and_no_output_global() {
        let dir = temp_dir("stream");
        let backend = FakeBackend::new();
        {
            let mut out = backend.output.lock().unwrap();
            out.insert(
                41,
                vec![
                    json!({"seq": 1, "at": 10, "kind": "say", "text": "a"}),
                    json!({"seq": 2, "at": 11, "kind": "say", "text": "b"}),
                ],
            );
        }
        let (server, _tx) = start_server(test_config(&dir), &backend).await;
        let client = test_client();
        let mut resp = client
            .get(url(&server, "/api/stream?ticket=41"))
            .header("Cookie", "session=sid1")
            .header("Last-Event-ID", "1")
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status().as_u16(), 200);
        assert_eq!(
            resp.headers().get("content-type").unwrap().to_str().unwrap(),
            "text/event-stream"
        );
        let buf = read_until(&mut resp, "id: 2", Duration::from_secs(1)).await;
        assert!(buf.contains("event: output"));
        assert!(buf.contains("id: 2"));
        assert!(!buf.contains("id: 1"));

        let mut resp = get_with_cookie(
            &client,
            &server,
            "/api/stream",
            Some("session=sid1"),
        )
        .await;
        let mut buf = String::new();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(300);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(remaining, resp.chunk()).await {
                Ok(Ok(Some(bytes))) => {
                    buf.push_str(&String::from_utf8_lossy(&bytes));
                }
                _ => break,
            }
        }
        assert!(buf.contains("event: tickets"));
        assert!(!buf.contains("event: output"));
    }

    #[tokio::test]
    async fn stream_permit_limit() {
        let dir = temp_dir("limit");
        let backend = FakeBackend::new();
        let (server, _tx) = start_server(test_config(&dir), &backend).await;
        let client = test_client();
        let mut held = Vec::new();
        for _ in 0..20 {
            let resp = get_with_cookie(
                &client,
                &server,
                "/api/stream",
                Some("session=sid1"),
            )
            .await;
            assert_eq!(resp.status().as_u16(), 200);
            held.push(resp);
        }
        let resp = get_with_cookie(&client, &server, "/api/stream", Some("session=sid1")).await;
        assert_eq!(resp.status().as_u16(), 503);
        held.pop();
        let mut ok = false;
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let resp =
                get_with_cookie(&client, &server, "/api/stream", Some("session=sid1")).await;
            if resp.status().as_u16() == 200 {
                ok = true;
                break;
            }
        }
        assert!(ok);
    }

    #[tokio::test]
    async fn stream_revocation_ends() {
        let dir = temp_dir("revoke");
        let backend = FakeBackend::new();
        let (server, tx) = start_server(test_config(&dir), &backend).await;
        let client = test_client();
        let mut resp = get_with_cookie(
            &client,
            &server,
            "/api/stream",
            Some("session=sid1"),
        )
        .await;
        assert_eq!(resp.status().as_u16(), 200);
        backend.sessions.lock().unwrap().remove("sid1");
        let _ = tx.send(());
        let mut ended = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(remaining, resp.chunk()).await {
                Ok(Ok(None)) => {
                    ended = true;
                    break;
                }
                Ok(Ok(Some(_))) => continue,
                _ => break,
            }
        }
        assert!(ended);
    }

    #[tokio::test]
    async fn stream_keepalive_sent() {
        let dir = temp_dir("keepalive");
        let backend = FakeBackend::new();
        let (server, _tx) = start_server(test_config(&dir), &backend).await;
        let client = test_client();
        let mut resp = get_with_cookie(
            &client,
            &server,
            "/api/stream",
            Some("session=sid1"),
        )
        .await;
        assert_eq!(resp.status().as_u16(), 200);
        let buf = read_until(&mut resp, ": keepalive", Duration::from_secs(1)).await;
        assert!(buf.contains(": keepalive"));
    }

    #[tokio::test]
    async fn stream_lag_recovery() {
        let dir = temp_dir("lag");
        let backend = FakeBackend::new();
        let (server, tx) = start_server(test_config(&dir), &backend).await;
        let client = test_client();
        let mut resp = get_with_cookie(
            &client,
            &server,
            "/api/stream",
            Some("session=sid1"),
        )
        .await;
        assert_eq!(resp.status().as_u16(), 200);
        *backend.state.lock().unwrap().get_mut("tickets").unwrap() = json!([
            {"number": 41, "title": "t", "group": "needs", "status": "queued", "run": 1,
             "updated_at": 1, "started_at": null, "created_at": 1, "ended_at": 0,
             "cost_usd": null, "ticket_url": "", "pr_url": "", "thread_url": "", "pr_number": 0,
             "unfinished": false, "summary": "", "question": "", "recommendation": "",
             "evidence": "", "failure": "", "plan": "", "tested": [], "untested": [],
             "decisions": [], "models": [], "timeline": [], "stages": [],
             "can_stop": false, "can_retry": false, "can_dismiss": true,
             "ci": "none", "can_run_ci": false,
             "next": {"text": "Review", "action": "review", "url": ""}}
        ]);
        for _ in 0..100 {
            let _ = tx.send(());
        }
        let buf = read_until(&mut resp, "\"number\":41", Duration::from_secs(1)).await;
        assert!(buf.contains("\"number\":41"));
    }

    #[tokio::test]
    async fn stream_origin_checks() {
        let dir = temp_dir("origin");
        let backend = FakeBackend::new();
        let (server, _tx) = start_server(test_config(&dir), &backend).await;
        let client = test_client();
        let resp = client
            .get(url(&server, "/api/stream"))
            .header("Cookie", "session=sid1")
            .header("Origin", "https://evil.example")
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status().as_u16(), 403);
    }

    #[tokio::test]
    async fn auth_github_disabled_404() {
        let dir = temp_dir("gh");
        let backend = FakeBackend::new();
        let (server, _tx) = start_server(test_config(&dir), &backend).await;
        let client = test_client();
        let resp = get_with_cookie(&client, &server, "/auth/github", None).await;
        assert_eq!(resp.status().as_u16(), 404);
    }

    #[tokio::test]
    async fn backend_failure_maps_to_500() {
        let dir = temp_dir("fail");
        let backend = FakeBackend::new();
        *backend.fail.lock().unwrap() = true;
        let (server, _tx) = start_server(test_config(&dir), &backend).await;
        let client = test_client();
        let resp = get_with_cookie(
            &client,
            &server,
            "/api/state",
            Some("session=sid1"),
        )
        .await;
        assert_eq!(resp.status().as_u16(), 500);
    }

    #[test]
    fn sse_event_formats() {
        let ev = sse_event("tickets", "[]", None);
        assert_eq!(ev, "event: tickets\ndata: []\n\n");
        let ev = sse_event("output", "{\"seq\":1}", Some("1"));
        assert_eq!(ev, "id: 1\nevent: output\ndata: {\"seq\":1}\n\n");
    }

    #[test]
    fn diff_tickets_detects_changes() {
        let mut known = HashMap::new();
        known.insert(1, json!({"number": 1, "title": "a"}));
        let current = vec![
            json!({"number": 1, "title": "a"}),
            json!({"number": 2, "title": "b"}),
        ];
        let changed = diff_tickets(&known, &current);
        assert_eq!(changed.len(), 1);
        assert_eq!(ticket_number(&changed[0]), Some(2));
        let current2 = vec![json!({"number": 1, "title": "changed"})];
        let changed = diff_tickets(&known, &current2);
        assert_eq!(changed.len(), 1);
        assert_eq!(ticket_number(&changed[0]), Some(1));
    }

    #[test]
    fn origin_matching_rules() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:8080"));
        assert!(origin_matches_request(&headers, "http://127.0.0.1:8080"));
        assert!(!origin_matches_request(&headers, "https://127.0.0.1:8080"));
        assert!(!origin_matches_request(&headers, "http://evil.example:8080"));
        assert!(!origin_matches_request(&headers, "null"));
    }

    #[test]
    fn people_parsing() {
        let people = parse_people("alice:alice, bob:bob\ncarol:carol");
        assert_eq!(people.len(), 3);
        assert_eq!(people[0], ("alice".to_string(), "alice".to_string()));
    }

    #[test]
    fn constant_eq_works() {
        assert!(constant_eq("abc", "abc"));
        assert!(!constant_eq("abc", "abd"));
        assert!(!constant_eq("abc", "ab"));
    }

    #[test]
    fn etag_ignores_now_and_scopes_user() {
        let state = json!({"now": 1, "tickets": []});
        let e1 = state_etag(&state, "alice", "csrf1");
        let state2 = json!({"now": 2, "tickets": []});
        let e2 = state_etag(&state2, "alice", "csrf1");
        assert_eq!(e1, e2);
        let e3 = state_etag(&state, "bob", "csrf1");
        assert_ne!(e1, e3);
        let e4 = state_etag(&state, "alice", "csrf2");
        assert_ne!(e1, e4);
    }

    #[test]
    fn if_none_match_list() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::IF_NONE_MATCH,
            HeaderValue::from_static("\"abc\", \"def\""),
        );
        assert!(if_none_match_matches(&headers, "\"def\""));
        assert!(!if_none_match_matches(&headers, "\"ghi\""));
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("*"));
        assert!(if_none_match_matches(&headers, "\"anything\""));
    }

    #[test]
    fn form_origin_rules() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:8080"));
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("http://127.0.0.1:8080"),
        );
        assert!(check_form_origin(&headers));
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://evil.example"),
        );
        assert!(!check_form_origin(&headers));
        headers.insert(header::ORIGIN, HeaderValue::from_static("null"));
        assert!(!check_form_origin(&headers));
    }

    #[test]
    fn stream_origin_rules() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:8080"));
        assert!(check_stream_origin(&headers));
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://evil.example"),
        );
        assert!(!check_stream_origin(&headers));
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("http://127.0.0.1:8080"),
        );
        assert!(check_stream_origin(&headers));
    }

    #[test]
    fn public_origin_rules() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("internal:8080"));
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://app.example.com"),
        );
        assert!(check_form_origin_with(
            &headers,
            Some("https://app.example.com")
        ));
        assert!(!check_form_origin_with(
            &headers,
            Some("https://other.example.com")
        ));
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://evil.example"),
        );
        assert!(!check_form_origin_with(
            &headers,
            Some("https://app.example.com")
        ));
        assert!(public_origin_matches(
            "https://app.example.com:443",
            "https://app.example.com/"
        ));
    }

    #[test]
    fn html_escape_works() {
        assert_eq!(html_escape("<a>&\"'"), "&lt;a&gt;&amp;&quot;&#x27;");
    }

    #[test]
    fn hash_and_verify_password() {
        let h = hash_password("secret").unwrap();
        assert!(verify_password("secret", &h));
        assert!(!verify_password("wrong", &h));
    }
}
