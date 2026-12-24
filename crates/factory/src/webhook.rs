use axum::{
    Router,
    body::Bytes,
    http::{HeaderMap, StatusCode},
    routing::post,
};
use ring::hmac;
use std::sync::Arc;
use tokio::sync::Notify;

fn verify(key: &hmac::Key, headers: &HeaderMap, body: &[u8]) -> bool {
    let Some(digest) = headers
        .get("x-hub-signature-256")
        .and_then(|h| h.to_str().ok())
        .and_then(|v| v.strip_prefix("sha256="))
        .filter(|s| s.len() == 64 && s.is_ascii())
    else {
        return false;
    };
    let mut tag = [0; 32];
    for (i, byte) in tag.iter_mut().enumerate() {
        let Ok(value) = u8::from_str_radix(&digest[i * 2..i * 2 + 2], 16) else {
            return false;
        };
        *byte = value;
    }
    hmac::verify(key, body, &tag).is_ok()
}

// Payloads only invalidate the cache. All decisions use authoritative API reads.
pub(super) fn route(secret: String, repo: String, wake: Arc<Notify>) -> Router {
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    Router::new().route(
        "/hooks/github",
        post(move |headers: HeaderMap, body: Bytes| async move {
            if !verify(&key, &headers, &body) {
                return StatusCode::UNAUTHORIZED;
            }
            let Ok(payload) = serde_json::from_slice::<serde_json::Value>(&body) else {
                return StatusCode::BAD_REQUEST;
            };
            if payload
                .pointer("/repository/full_name")
                .and_then(|v| v.as_str())
                .is_some_and(|name| name.eq_ignore_ascii_case(&repo))
            {
                wake.notify_one();
            }
            StatusCode::ACCEPTED
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_signed_events_for_this_repository_wake_the_engine() {
        let wake = Arc::new(Notify::new());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/hooks/github", listener.local_addr().unwrap());
        let router = route("fixture".into(), "o/r".into(), wake.clone());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let key = hmac::Key::new(hmac::HMAC_SHA256, b"fixture");
        for (repo, valid) in [("o/r", false), ("o/other", true), ("O/R", true)] {
            let body = serde_json::json!({"repository":{"full_name":repo}}).to_string();
            let sig = hmac::sign(&key, body.as_bytes());
            let hex: String = sig.as_ref().iter().map(|b| format!("{b:02x}")).collect();
            let response = reqwest::Client::new()
                .post(&url)
                .header("x-hub-signature-256", format!("sha256={hex}"))
                .body(if valid { body } else { body + " " })
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), if valid { 202 } else { 401 });
            assert_eq!(
                tokio::time::timeout(std::time::Duration::from_millis(20), wake.notified())
                    .await
                    .is_ok(),
                valid && repo.eq_ignore_ascii_case("o/r")
            );
        }
    }
}
