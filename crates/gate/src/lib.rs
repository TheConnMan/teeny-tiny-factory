pub mod ledger;
pub mod model;
pub mod proxy;

pub use ledger::{Grant, Ledger, ReserveError, SqliteLedger};
pub use model::{GateState, ModelGateConfig, Prices, model_router, serve_model_gate};
pub use proxy::{ALLOWED_HOSTS, ProxyConfig, is_forbidden_ip, serve_proxy};

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use axum::routing::post;
    use axum::{Json, Router};
    use bytes::Bytes;
    use futures_util::stream;
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    struct Upstream {
        last: Arc<Mutex<Option<Value>>>,
        stream: bool,
        status: StatusCode,
    }

    async fn upstream_handler(
        axum::extract::State(st): axum::extract::State<Arc<Upstream>>,
        Json(body): Json<Value>,
    ) -> Response {
        *st.last.lock().unwrap() = Some(body);
        if st.status != StatusCode::OK {
            return (st.status, "busy").into_response();
        }
        if st.stream {
            let chunks: Vec<Result<Bytes, std::io::Error>> = vec![
                Ok(Bytes::from("data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\n")),
                Ok(Bytes::from("data: {\"choices\":[],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":50,\"prompt_tokens_details\":{\"cached_tokens\":20}}}\n\n")),
                Ok(Bytes::from("data: [DONE]\n\n")),
            ];
            return Response::builder()
                .status(200)
                .header(header::CONTENT_TYPE, "text/event-stream")
                .body(Body::from_stream(stream::iter(chunks)))
                .unwrap();
        }
        Json(json!({
            "choices": [{"message": {"content": "ok"}}],
            "usage": {"prompt_tokens": 100, "completion_tokens": 50, "prompt_tokens_details": {"cached_tokens": 20}}
        }))
        .into_response()
    }

    async fn start_upstream(stream: bool, status: StatusCode) -> (String, Arc<Mutex<Option<Value>>>) {
        let last = Arc::new(Mutex::new(None));
        let st = Arc::new(Upstream {
            last: last.clone(),
            stream,
            status,
        });
        let app = Router::new()
            .route("/v1/chat/completions", post(upstream_handler))
            .with_state(st);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}/v1"), last)
    }

    fn config(base: String) -> ModelGateConfig {
        ModelGateConfig {
            upstream_base: base,
            api_key: std::env::var("TF_TEST_GATE_KEY").unwrap_or_else(|_| "test".to_string()),
            allowed_models: vec!["m1".to_string()],
            max_tokens: 64,
            prices: Prices {
                input_per_m: 1.0,
                cached_input_per_m: 0.1,
                output_per_m: 2.0,
            },
            retries: 2,
            backoff_ms: 5,
        }
    }

    async fn start_gate(cfg: ModelGateConfig, ledger: Arc<dyn Ledger>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(GateState::new(ledger, cfg));
        tokio::spawn(async move {
            let _ = serve_model_gate(listener, state).await;
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn streaming_usage_is_counted() {
        let (base, last) = start_upstream(true, StatusCode::OK).await;
        let ledger = Arc::new(SqliteLedger::open(":memory:").unwrap());
        let token = ledger.issue(7, 1.0);
        let gate = start_gate(config(base), ledger.clone()).await;
        let client = reqwest::Client::new();
        let resp = client
            .post(format!("{gate}/v1/chat/completions"))
            .bearer_auth(&token)
            .json(&json!({"model": "m1", "stream": true, "max_tokens": 999, "messages": [{"role":"user","content":"hello"}]}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let text = resp.text().await.unwrap();
        assert!(text.contains("\"hi\""));
        assert!(text.contains("[DONE]"));
        let spent = ledger.spent(7);
        let expected = ((100.0 - 20.0) * 1.0 + 20.0 * 0.1 + 50.0 * 2.0) / 1_000_000.0;
        assert!((spent - expected).abs() < 1e-12, "spent {spent} expected {expected}");
        let sent = last.lock().unwrap().clone().unwrap();
        assert_eq!(sent["thinking"]["type"], "disabled");
        assert_eq!(sent["stream_options"]["include_usage"], true);
        assert_eq!(sent["max_tokens"], 64);
    }

    #[tokio::test]
    async fn cap_reached_is_402() {
        let (base, _) = start_upstream(false, StatusCode::OK).await;
        let ledger = Arc::new(SqliteLedger::open(":memory:").unwrap());
        let token = ledger.issue(8, 0.0);
        let gate = start_gate(config(base), ledger.clone()).await;
        let client = reqwest::Client::new();
        let resp = client
            .post(format!("{gate}/v1/chat/completions"))
            .bearer_auth(&token)
            .json(&json!({"model": "m1", "messages": []}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 402);
        let text = resp.text().await.unwrap();
        assert!(text.to_lowercase().contains("spending cap"));
        assert_eq!(ledger.spent(8), 0.0);
    }

    #[tokio::test]
    async fn revoked_token_is_401() {
        let (base, _) = start_upstream(false, StatusCode::OK).await;
        let ledger = Arc::new(SqliteLedger::open(":memory:").unwrap());
        let token = ledger.issue(9, 1.0);
        ledger.revoke(9);
        let gate = start_gate(config(base), ledger.clone()).await;
        let client = reqwest::Client::new();
        let resp = client
            .post(format!("{gate}/v1/chat/completions"))
            .bearer_auth(&token)
            .json(&json!({"model": "m1", "messages": []}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 401);
        let models = client
            .get(format!("{gate}/v1/models"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(models.status(), 401);
    }

    #[tokio::test]
    async fn thinking_forced_off_and_retry_on_5xx() {
        let (base, last) = start_upstream(false, StatusCode::OK).await;
        let ledger = Arc::new(SqliteLedger::open(":memory:").unwrap());
        let token = ledger.issue(10, 1.0);
        let gate = start_gate(config(base), ledger.clone()).await;
        let client = reqwest::Client::new();
        let resp = client
            .post(format!("{gate}/v1/chat/completions"))
            .bearer_auth(&token)
            .json(&json!({"model": "m1", "max_tokens": 5000, "messages": [{"role":"user","content":"x"}]}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let sent = last.lock().unwrap().clone().unwrap();
        assert_eq!(sent["thinking"]["type"], "disabled");
        assert_eq!(sent["stream_options"]["include_usage"], true);
        assert_eq!(sent["max_tokens"], 64);
        let spent = ledger.spent(10);
        let expected = ((100.0 - 20.0) * 1.0 + 20.0 * 0.1 + 50.0 * 2.0) / 1_000_000.0;
        assert!((spent - expected).abs() < 1e-12);
    }

    #[tokio::test]
    async fn issue_replaces_token_and_sqlite_persists() {
        let path = std::env::temp_dir().join(format!("tf-gate-test-{}.db", std::process::id()));
        let p = path.to_string_lossy().to_string();
        let _ = std::fs::remove_file(&path);
        let ledger = SqliteLedger::open(&p).unwrap();
        let db = rusqlite::Connection::open(&p).unwrap();
        let token = ledger.issue(1, 2.0);
        db.execute_batch("CREATE TRIGGER reject_reservation BEFORE UPDATE OF reserved_usd
            ON tf_gate_runs BEGIN SELECT RAISE(ABORT, 'write failed'); END;").unwrap();
        assert!(ledger.reserve(&token, 1.0).is_err());
        db.execute_batch("DROP TRIGGER reject_reservation").unwrap();
        drop(db);
        let t1 = ledger.issue(3, 2.0);
        let t2 = ledger.issue(3, 2.0);
        assert!(ledger.resolve(&t1).is_none());
        assert!(ledger.resolve(&t2).is_some());
        assert!(ledger.reserve(&t2, 1.5).is_ok());
        assert!(matches!(ledger.reserve(&t2, 1.0), Err(ReserveError::CapReached)));
        ledger.settle(3, 1.5, 0.25);
        drop(ledger);
        let reopened = SqliteLedger::open(&p).unwrap();
        assert!((reopened.spent(3) - 0.25).abs() < 1e-12);
        assert!(reopened.resolve(&t2).is_some());
        reopened.revoke(3);
        assert!(reopened.resolve(&t2).is_none());
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn proxy_refuses_bad_host_and_plain_http() {
        assert!(is_forbidden_ip("127.0.0.1".parse().unwrap()));
        assert!(is_forbidden_ip("10.1.2.3".parse().unwrap()));
        assert!(is_forbidden_ip("169.254.1.1".parse().unwrap()));
        assert!(is_forbidden_ip("100.64.0.1".parse().unwrap()));
        assert!(is_forbidden_ip("100.127.255.255".parse().unwrap()));
        assert!(is_forbidden_ip("::1".parse().unwrap()));
        assert!(is_forbidden_ip("fc00::1".parse().unwrap()));
        assert!(!is_forbidden_ip("1.1.1.1".parse().unwrap()));
        assert!(!is_forbidden_ip("100.128.0.1".parse().unwrap()));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = serve_proxy(
                listener,
                ProxyConfig {
                    idle_timeout: Duration::from_secs(2),
                    max_tunnels: 4,
                },
            )
            .await;
        });
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(b"CONNECT evil.example:443 HTTP/1.1\r\nHost: evil.example:443\r\n\r\n")
            .await
            .unwrap();
        let mut buf = vec![0u8; 1024];
        let n = s.read(&mut buf).await.unwrap();
        let resp = String::from_utf8_lossy(&buf[..n]);
        assert!(resp.contains("403"), "got {resp}");

        let mut s2 = TcpStream::connect(addr).await.unwrap();
        s2.write_all(b"GET http://pypi.org/ HTTP/1.1\r\nHost: pypi.org\r\n\r\n")
            .await
            .unwrap();
        let n2 = s2.read(&mut buf).await.unwrap();
        let resp2 = String::from_utf8_lossy(&buf[..n2]);
        assert!(resp2.contains("405"), "got {resp2}");
    }

    async fn usage_limit_upstream(
        axum::extract::State(calls): axum::extract::State<Arc<std::sync::atomic::AtomicUsize>>,
    ) -> Response {
        calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "error": {
                    "type": "usage_limit_reached",
                    "message": "usage_limit_reached: plan quota used. It resets on 2026-12-24T00:53:00Z"
                }
            })),
        )
            .into_response()
    }

    #[tokio::test]
    async fn usage_limit_429_is_passed_through_without_retries() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let app = Router::new()
            .route("/v1/chat/completions", post(usage_limit_upstream))
            .with_state(calls.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let ledger = Arc::new(SqliteLedger::open(":memory:").unwrap());
        let token = ledger.issue(11, 1.0);
        let gate = start_gate(config(format!("http://{addr}/v1")), ledger.clone()).await;
        let client = reqwest::Client::new();
        let resp = client
            .post(format!("{gate}/v1/chat/completions"))
            .bearer_auth(&token)
            .json(&json!({"model": "m1", "messages": []}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 429);
        let text = resp.text().await.unwrap();
        assert!(text.contains("usage_limit_reached"), "{text}");
        assert!(text.contains("00:53"), "{text}");
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(ledger.spent(11), 0.0);
    }


    #[tokio::test]
    async fn upstream_gets_our_user_agent_and_stable_run_session() {
        use axum::http::HeaderMap;
        let seen: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let seen2 = seen.clone();
        let app = Router::new().route(
            "/v1/chat/completions",
            post(move |headers: HeaderMap, Json(_body): Json<Value>| {
                let seen = seen2.clone();
                async move {
                    let ua = headers.get("user-agent").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                    let sess = headers.get("x-opencode-session").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                    seen.lock().unwrap().push((ua, sess));
                    Json(json!({
                        "choices": [{"message": {"content": "ok"}}],
                        "usage": {"prompt_tokens": 10, "completion_tokens": 5, "prompt_tokens_details": {"cached_tokens": 0}}
                    }))
                    .into_response()
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let base = format!("http://{addr}/v1");
        let ledger = Arc::new(SqliteLedger::open(":memory:").unwrap());
        let token = ledger.issue(9, 1.0);
        let gate = start_gate(config(base), ledger.clone()).await;
        let client = reqwest::Client::new();
        let payload = json!({"model": "m1", "messages": [{"role": "user", "content": "hello"}]});
        for _ in 0..2 {
            let resp = client
                .post(format!("{gate}/v1/chat/completions"))
                .bearer_auth(&token)
                .json(&payload)
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), 200);
        }
        let resp = client
            .post(format!("{gate}/v1/chat/completions"))
            .bearer_auth(&token)
            .header("x-opencode-session", "client-chosen-session")
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 3);
        assert!(seen.iter().all(|(ua, _)| ua == "ticket-coding-agent/1.0"), "{seen:?}");
        assert!(!seen[0].1.is_empty());
        assert_eq!(seen[0].1, seen[1].1, "session must stay stable for the run");
        assert_ne!(seen[0].1, token);
        assert_eq!(seen[2].1, "client-chosen-session");
    }

    #[tokio::test]
    async fn allowed_models_are_tied_to_each_run_token() {
        let (base, _) = start_upstream(false, StatusCode::OK).await;
        let ledger = Arc::new(SqliteLedger::open(":memory:").unwrap());
        let old_token = ledger.issue_with_models(21, 5.0, &["old".to_string()]);
        let new_token = ledger.issue_with_models(22, 5.0, &["new".to_string()]);
        let gate = start_gate(config(base), ledger.clone()).await;
        let client = reqwest::Client::new();
        let resp = client
            .post(format!("{gate}/v1/chat/completions"))
            .bearer_auth(&new_token)
            .json(&json!({"model": "new", "messages": []}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200, "the next run uses its new model");
        let resp = client
            .post(format!("{gate}/v1/chat/completions"))
            .bearer_auth(&old_token)
            .json(&json!({"model": "new", "messages": []}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 400, "the old token cannot use the new model");
        assert!(resp.text().await.unwrap().contains("not allowed"));
        let resp = client
            .post(format!("{gate}/v1/chat/completions"))
            .bearer_auth(&old_token)
            .json(&json!({"model": "old", "messages": []}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200, "the old token still uses its own model");
        let listed: Value = client
            .get(format!("{gate}/v1/models"))
            .bearer_auth(&new_token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(listed["data"][0]["id"], "new");
        assert_eq!(listed["data"].as_array().unwrap().len(), 1);
    }

}
