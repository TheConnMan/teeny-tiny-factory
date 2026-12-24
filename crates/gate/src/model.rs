use crate::ledger::{Ledger, ReserveError};
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use bytes::Bytes;
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct Prices {
    pub input_per_m: f64,
    pub cached_input_per_m: f64,
    pub output_per_m: f64,
}

impl Default for Prices {
    fn default() -> Self {
        Self {
            input_per_m: 0.0,
            cached_input_per_m: 0.0,
            output_per_m: 0.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ModelGateConfig {
    pub upstream_base: String,
    pub api_key: String,
    pub allowed_models: Vec<String>,
    pub max_tokens: u32,
    pub prices: Prices,
    pub retries: u32,
    pub backoff_ms: u64,
}

pub struct GateState {
    pub ledger: Arc<dyn Ledger>,
    pub config: ModelGateConfig,
    pub client: reqwest::Client,
    sessions: std::sync::Mutex<std::collections::HashMap<i64, String>>,
}

impl GateState {
    pub fn new(ledger: Arc<dyn Ledger>, config: ModelGateConfig) -> Self {
        Self {
            ledger,
            config,
            client: reqwest::Client::new(),
            sessions: std::sync::Mutex::new(std::collections::HashMap::new()),
        }
    }

    fn session_for_run(&self, run: i64) -> String {
        let mut map = self.sessions.lock().unwrap();
        map.entry(run).or_insert_with(|| {
            use rand::RngCore;
            let mut b = [0u8; 12];
            rand::rngs::OsRng.fill_bytes(&mut b);
            format!("sess-{run}-{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>())
        }).clone()
    }
}

pub fn model_router(state: Arc<GateState>) -> Router {
    Router::new()
        .route("/v1/chat/completions", post(chat))
        .route("/v1/models", get(models))
        .with_state(state)
}

pub async fn serve_model_gate(
    listener: tokio::net::TcpListener,
    state: Arc<GateState>,
) -> std::io::Result<()> {
    axum::serve(listener, model_router(state)).await
}

fn plain(status: StatusCode, msg: &str) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        msg.to_string(),
    )
        .into_response()
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    let v = headers.get(header::AUTHORIZATION)?.to_str().ok()?.trim();
    let rest = v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer "))?;
    let t = rest.trim();
    (!t.is_empty()).then(|| t.to_string())
}

async fn models(State(state): State<Arc<GateState>>, headers: HeaderMap) -> Response {
    let Some(token) = bearer(&headers) else {
        return plain(StatusCode::UNAUTHORIZED, "Missing or invalid run token.");
    };
    let Some(grant) = state.ledger.resolve(&token) else {
        return plain(StatusCode::UNAUTHORIZED, "Run token is invalid or revoked.");
    };
    let allowed = if grant.allowed_models.is_empty() {
        &state.config.allowed_models
    } else {
        &grant.allowed_models
    };
    let data: Vec<Value> = allowed
        .iter()
        .map(|m| json!({"id": m, "object": "model", "owned_by": "gate"}))
        .collect();
    Json(json!({"object": "list", "data": data})).into_response()
}

#[derive(Clone, Copy, Debug, Default)]
struct Usage {
    prompt: f64,
    cached: f64,
    completion: f64,
}

fn parse_usage(v: &Value) -> Option<Usage> {
    let u = v.get("usage")?;
    let prompt = u
        .get("prompt_tokens")
        .or_else(|| u.get("input_tokens"))
        .and_then(|x| x.as_f64())?;
    let completion = u
        .get("completion_tokens")
        .or_else(|| u.get("output_tokens"))
        .and_then(|x| x.as_f64())
        .unwrap_or(0.0);
    let cached = u
        .get("prompt_tokens_details")
        .and_then(|d| d.get("cached_tokens"))
        .or_else(|| u.get("cached_tokens"))
        .and_then(|x| x.as_f64())
        .unwrap_or(0.0)
        .min(prompt);
    Some(Usage {
        prompt,
        cached,
        completion,
    })
}

fn cost(usage: Usage, p: &Prices) -> f64 {
    let uncached = (usage.prompt - usage.cached).max(0.0);
    (uncached * p.input_per_m
        + usage.cached * p.cached_input_per_m
        + usage.completion * p.output_per_m)
        / 1_000_000.0
}

struct SettleGuard {
    ledger: Arc<dyn Ledger>,
    run: i64,
    reserved: f64,
    estimate: f64,
    prices: Prices,
    usage: Option<Usage>,
    settled: bool,
}

impl SettleGuard {
    fn feed(&mut self, chunk: &[u8], buf: &mut Vec<u8>) {
        buf.extend_from_slice(chunk);
        while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim();
            if let Some(data) = line.strip_prefix("data:") {
                let data = data.trim();
                if data == "[DONE]" {
                    continue;
                }
                if let Ok(v) = serde_json::from_str::<Value>(data) {
                    if let Some(u) = parse_usage(&v) {
                        self.usage = Some(u);
                    }
                }
            }
        }
    }

    fn finish(&mut self) {
        if self.settled {
            return;
        }
        self.settled = true;
        let actual = self
            .usage
            .map(|u| cost(u, &self.prices))
            .unwrap_or(self.estimate);
        self.ledger.settle(self.run, self.reserved, actual);
    }
}

impl Drop for SettleGuard {
    fn drop(&mut self) {
        self.finish();
    }
}

struct StreamState {
    inner: Pin<Box<dyn futures_util::Stream<Item = reqwest::Result<Bytes>> + Send>>,
    buf: Vec<u8>,
    guard: SettleGuard,
}

fn is_usage_limit(body: &[u8]) -> bool {
    let text = String::from_utf8_lossy(body).to_ascii_lowercase();
    text.contains("usage_limit_reached")
        || text.contains("usage limit reached")
        || (text.contains("usage limit") && (text.contains("reset") || text.contains("reached")))
}

async fn chat(
    State(state): State<Arc<GateState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(token) = bearer(&headers) else {
        return plain(StatusCode::UNAUTHORIZED, "Missing or invalid run token.");
    };
    let Some(token_grant) = state.ledger.resolve(&token) else {
        return plain(StatusCode::UNAUTHORIZED, "Run token is invalid or revoked.");
    };
    let Some(mut req_body) = serde_json::from_slice::<Value>(&body).ok() else {
        return plain(StatusCode::BAD_REQUEST, "Request body must be JSON.");
    };
    let Some(obj) = req_body.as_object_mut() else {
        return plain(StatusCode::BAD_REQUEST, "Request body must be a JSON object.");
    };
    let model = obj.get("model").and_then(|m| m.as_str()).unwrap_or("").to_string();
    let allowed = if token_grant.allowed_models.is_empty() {
        &state.config.allowed_models
    } else {
        &token_grant.allowed_models
    };
    if !allowed.iter().any(|m| m == &model) {
        return plain(StatusCode::BAD_REQUEST, "Model is not allowed for this run.");
    }
    let ceiling = state.config.max_tokens as u64;
    let existing_max = obj
        .get("max_tokens")
        .and_then(|v| v.as_u64())
        .or_else(|| obj.get("max_completion_tokens").and_then(|v| v.as_u64()));
    let max_tokens = existing_max.unwrap_or(ceiling).min(ceiling);
    obj.insert("max_tokens".to_string(), json!(max_tokens));
    if obj.contains_key("max_completion_tokens") {
        obj.insert("max_completion_tokens".to_string(), json!(max_tokens));
    }
    obj.insert("thinking".to_string(), json!({"type": "disabled"}));
    let so = obj
        .entry("stream_options".to_string())
        .or_insert_with(|| json!({}));
    if let Some(so) = so.as_object_mut() {
        so.insert("include_usage".to_string(), json!(true));
    } else {
        obj.insert("stream_options".to_string(), json!({"include_usage": true}));
    }
    let is_stream = obj.get("stream").and_then(|v| v.as_bool()).unwrap_or(false);

    let body_text = serde_json::to_string(&req_body).unwrap_or_default();
    let input_est = (body_text.len() as f64 / 3.0).ceil().max(1.0) + 16.0;
    let estimate = cost(
        Usage {
            prompt: input_est,
            cached: 0.0,
            completion: max_tokens as f64,
        },
        &state.config.prices,
    );
    let grant = match state.ledger.reserve(&token, estimate) {
        Ok(g) => g,
        Err(ReserveError::InvalidToken) => {
            return plain(StatusCode::UNAUTHORIZED, "Run token is invalid or revoked.");
        }
        Err(ReserveError::Unavailable) => return plain(StatusCode::SERVICE_UNAVAILABLE, "Spending ledger unavailable."),
        Err(ReserveError::CapReached) => {
            return plain(StatusCode::PAYMENT_REQUIRED, "This run has reached its spending cap.");
        }
    };

    let session_header = headers
        .get("x-opencode-session")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| state.session_for_run(grant.run));
    let url = format!(
        "{}/chat/completions",
        state.config.upstream_base.trim_end_matches('/')
    );
    let mut last_err = false;
    let mut upstream_resp = None;
    let mut last_limited: Option<(reqwest::header::HeaderMap, Bytes)> = None;
    for attempt in 0..=state.config.retries {
        let result = state
            .client
            .post(&url)
            .header(header::AUTHORIZATION, format!("Bearer {}", state.config.api_key))
            .header(header::USER_AGENT, "ticket-coding-agent/1.0")
            .header("x-opencode-session", session_header.clone())
            .header(header::CONTENT_TYPE, "application/json")
            .body(body_text.clone())
            .send()
            .await;
        match result {
            Ok(resp) => {
                let status = resp.status();
                if status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
                    let headers = resp.headers().clone();
                    let bytes = resp.bytes().await.unwrap_or_default();
                    if status == reqwest::StatusCode::TOO_MANY_REQUESTS && is_usage_limit(&bytes) {
                        state.ledger.settle(grant.run, estimate, 0.0);
                        let content_type = headers
                            .get(reqwest::header::CONTENT_TYPE)
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("application/json")
                            .to_string();
                        return Response::builder()
                            .status(StatusCode::TOO_MANY_REQUESTS)
                            .header(header::CONTENT_TYPE, content_type)
                            .body(Body::from(bytes))
                            .unwrap();
                    }
                    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                        last_limited = Some((headers, bytes));
                    }
                    if attempt < state.config.retries {
                        let wait = state.config.backoff_ms.saturating_mul(1u64 << attempt.min(10));
                        tokio::time::sleep(Duration::from_millis(wait)).await;
                        continue;
                    }
                    last_err = true;
                    break;
                }
                upstream_resp = Some(resp);
                break;
            }
            Err(_) => {
                if attempt < state.config.retries {
                    let wait = state.config.backoff_ms.saturating_mul(1u64 << attempt.min(10));
                    tokio::time::sleep(Duration::from_millis(wait)).await;
                    continue;
                }
                last_err = true;
                break;
            }
        }
    }

    let Some(resp) = upstream_resp else {
        state.ledger.settle(grant.run, estimate, 0.0);
        if let Some((headers, bytes)) = last_limited {
            let content_type = headers
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("application/json")
                .to_string();
            return Response::builder()
                .status(StatusCode::TOO_MANY_REQUESTS)
                .header(header::CONTENT_TYPE, content_type)
                .body(Body::from(bytes))
                .unwrap();
        }
        if last_err {
            return plain(StatusCode::BAD_GATEWAY, "Upstream model service is unavailable.");
        }
        return plain(StatusCode::BAD_GATEWAY, "Upstream model service failed.");
    };

    let status = resp.status();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or(if is_stream { "text/event-stream" } else { "application/json" })
        .to_string();

    if !status.is_success() {
        let bytes = resp.bytes().await.unwrap_or_default();
        state.ledger.settle(grant.run, estimate, 0.0);
        return Response::builder()
            .status(StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY))
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(bytes))
            .unwrap();
    }

    if is_stream {
        let guard = SettleGuard {
            ledger: state.ledger.clone(),
            run: grant.run,
            reserved: estimate,
            estimate,
            prices: state.config.prices.clone(),
            usage: None,
            settled: false,
        };
        let st = StreamState {
            inner: Box::pin(resp.bytes_stream()),
            buf: Vec::new(),
            guard,
        };
        let out = futures_util::stream::unfold(st, |mut st| async move {
            match st.inner.next().await {
                Some(Ok(chunk)) => {
                    st.guard.feed(&chunk, &mut st.buf);
                    Some((Ok::<Bytes, std::io::Error>(chunk), st))
                }
                Some(Err(e)) => {
                    st.guard.finish();
                    Some((
                        Err(std::io::Error::new(std::io::ErrorKind::Other, e.to_string())),
                        st,
                    ))
                }
                None => {
                    st.guard.finish();
                    None
                }
            }
        });
        return Response::builder()
            .status(StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::OK))
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from_stream(out))
            .unwrap();
    }

    match resp.bytes().await {
        Ok(bytes) => {
            let usage = serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|v| parse_usage(&v));
            let actual = usage.map(|u| cost(u, &state.config.prices)).unwrap_or(estimate);
            state.ledger.settle(grant.run, estimate, actual);
            Response::builder()
                .status(StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::OK))
                .header(header::CONTENT_TYPE, content_type)
                .body(Body::from(bytes))
                .unwrap()
        }
        Err(_) => {
            state.ledger.settle(grant.run, estimate, estimate);
            plain(StatusCode::BAD_GATEWAY, "Upstream model service failed.")
        }
    }
}
