use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wipe_factory_db_reconstructs_from_github_http_without_side_effects() {
    let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let h = Harness::new("inbox-recovery").await;
    h.gh.add_issue(41, 101);
    h.gh.add_issue(42, 102);
    h.cluster.behavior(42, Behavior::FailJob);
    {
        let engine = h.engine(2, 600);
        drive(&engine, |e| {
            ticket_status(e, 41) == "pr_open"
                && ticket_status(e, 42) == "failed"
                && h.gh.comments_for(42).len() == 1
        })
        .await;
    }
    let attempts = h.cluster.post_attempts.lock().unwrap().clone();
    assert_eq!(attempts.values().sum::<usize>(), 2);
    let pr = h.gh.prs()[0].clone();
    std::fs::remove_file(h.data_dir.join("factory.db")).unwrap();
    h.gh.issues.lock().unwrap().reverse();
    let engine = h.engine(2, 600);
    drive(&engine, |e| {
        ticket_status(e, 41) == "pr_open" && ticket_status(e, 42) == "failed"
    })
    .await;
    for _ in 0..2 {
        engine.tick().await.unwrap();
    }
    let restored = engine.store().latest_run(41).unwrap().unwrap();
    assert_eq!(restored.branch, pr.branch);
    assert_eq!(restored.pr_number, pr.number);
    assert_eq!(*h.cluster.post_attempts.lock().unwrap(), attempts);
    assert_eq!(h.gh.create_calls.load(Ordering::SeqCst), 1);
    assert_eq!(h.gh.post_comment_calls.load(Ordering::SeqCst), 1);
    drop(engine);
    std::fs::remove_dir_all(h.root).unwrap();
}
