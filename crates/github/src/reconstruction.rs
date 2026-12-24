use super::*;
use axum::{Json, Router, extract::Query, routing::get};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[tokio::test]
async fn discovery_checks_identity_repo_and_pagination_and_reuses_unchanged_labels() {
    let events = Arc::new(AtomicUsize::new(0));
    let count = events.clone();
    let app = Router::new()
        .route("/repos/o/r/issues", get(|| async {
            Json(json!([{"number": 3, "labels": [{"name":"tf"}], "comments": 0,
                "updated_at": "2026-01-02T00:00:00Z"}]))
        }))
        .route("/repos/o/r/issues/3/events", get(move || {
            count.fetch_add(1, Ordering::SeqCst);
            async { Json(json!([{"event":"labeled", "id":32, "actor":{"login":"alice"}, "label":{"name":"tf"}}])) }
        }))
        .route("/repos/o/r/pulls", get(|Query(q): Query<HashMap<String, String>>| async move {
            assert_eq!(q["state"], "all");
            let pr = |number, login: &str, repo: &str| json!({
                "number": number, "state": "closed", "merged_at": "2026-01-03T00:00:00Z",
                "user": {"login": login, "type":"Bot"},
                "head": {"ref":"teeny-tiny/3-17", "repo":{"full_name":repo}}
            });
            if q["page"] == "1" {
                ([("link", "</repos/o/r/pulls?state=all&page=2>; rel=\"next\"")],
                    Json(json!([pr(5,"other[bot]","o/r"), pr(6,"tf[bot]","fork/r")])))
            } else {
                ([("link","")], Json(json!([pr(7,"tf[bot]","O/R")])))
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let gh = GitHub::new(url, "o", "r", "tf", 1, "").unwrap();
    *gh.token.lock().await = Some(CachedToken {
        token: "fixture".into(),
        expires_at: unix_now() + 3600,
    });
    for _ in 0..2 {
        let issues = gh.labelled_issues().await.unwrap();
        assert_eq!(issues[0].labeled.id, 32);
        assert!(!issues[0].has_comments);
    }
    assert_eq!(events.load(Ordering::SeqCst), 1);
    let prs = gh.factory_prs("tf[bot]").await.unwrap();
    assert_eq!(prs.len(), 1);
    assert_eq!((prs[0].number, &prs[0].state), (7, &PrState::Merged));
}

#[tokio::test]
async fn full_final_page_needs_no_probe_and_failed_event_sweep_resumes() {
    use axum::extract::Path as Route;
    let calls = Arc::new(AtomicUsize::new(0));
    let pages = calls.clone();
    let events = Arc::new(AtomicUsize::new(0));
    let seen = events.clone();
    let app = Router::new()
        .route("/repos/o/r/issues", get(move |Query(q): Query<HashMap<String, String>>| {
            pages.fetch_add(1, Ordering::SeqCst);
            async move {
                if q["per_page"] != "100" || q["page"] != "1" { return Json(vec![]); }
                Json((1..=100).map(|n| json!({"number":n,"updated_at":"2026-01-01T00:00:00Z"})).collect())
            }
        }))
        .route("/repos/o/r/issues/{n}/events", get(move |Route(n): Route<u64>| {
            let count = seen.fetch_add(1, Ordering::SeqCst);
            async move {
                if count == 49 { return (StatusCode::SERVICE_UNAVAILABLE, Json(json!([]))); }
                (StatusCode::OK, Json(json!([{"event":"labeled","id":n,"actor":{"login":"alice"},"label":{"name":"tf"}}])))
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let gh = GitHub::new(url, "o", "r", "tf", 1, "").unwrap();
    *gh.token.lock().await = Some(CachedToken { token: "fixture".into(), expires_at: unix_now()+3600 });
    assert!(gh.labelled_issues().await.is_err());
    assert_eq!(gh.labelled_issues().await.unwrap().len(), 100);
    assert_eq!(events.load(Ordering::SeqCst), 101);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}
