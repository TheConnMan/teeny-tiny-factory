use super::*;

#[tokio::test]
async fn wipe_sqlite_restores_outcomes_before_starting_new_work() {
    let f = setup();
    let path =
        std::env::temp_dir().join(format!("tf-wipe-{}-{}.db", std::process::id(), now_unix()));
    let open = || {
        let store = Store::open(&path).unwrap();
        store.save_settings(&f.engine.settings()).unwrap();
        make_engine(
            store,
            f.forge.clone(),
            f.cluster.clone(),
            f.gate.clone(),
            f.workspace.clone(),
        )
    };
    {
        let engine = open();
        for (n, outcome) in [(41, "pr"), (42, "question"), (43, "no_pr"), (44, "failed")] {
            f.forge.push_issue(issue(n, "alice", n));
            f.forge.add_comment(n, "alice", "Earlier discussion", false);
            engine.tick().await.unwrap();
            let run = engine.store.latest_run(n).unwrap().unwrap().id;
            f.workspace.set_result(
                run,
                AgentResult {
                    outcome: outcome.into(),
                    question: "Which zone?".into(),
                    recommendation: "UTC".into(),
                    reason: "No changes.".into(),
                    ..pr_result()
                },
            );
            f.cluster.set_status(run, JobStatus::Succeeded);
            engine.tick().await.unwrap();
        }
        assert_eq!(engine.ticket(41).unwrap().status, "pr_open");
        assert_eq!(*f.cluster.start_calls.lock().unwrap(), 4);
    }
    std::fs::remove_file(&path).unwrap();
    let engine = open();
    f.forge.issues.lock().unwrap().reverse();
    f.forge.factory_pr_calls.store(0, Ordering::SeqCst);
    for _ in 0..3 {
        engine.tick().await.unwrap();
    }
    assert_eq!(engine.tickets().len(), 4);
    for (n, status) in [
        (41, "pr_open"),
        (42, "question"),
        (43, "no_pr"),
        (44, "failed"),
    ] {
        assert_eq!(engine.ticket(n).unwrap().status, status);
    }
    assert_eq!(engine.ticket(41).unwrap().pr_number, 1);
    assert_eq!(engine.ticket(42).unwrap().question, "Which zone?");
    assert_eq!(engine.ticket(42).unwrap().messages.last().unwrap().text, "Which zone?");
    assert_eq!(*f.cluster.start_calls.lock().unwrap(), 4);
    assert_eq!(f.forge.prs().len(), 1);
    assert_eq!(f.forge.published.lock().unwrap().len(), 1);
    assert_eq!(f.forge.factory_pr_calls.load(Ordering::SeqCst), 1);
    f.forge
        .issues
        .lock()
        .unwrap()
        .iter_mut()
        .find(|i| i.number == 44)
        .unwrap()
        .label_event = Some(LabelEvent {
        id: 500,
        actor: "alice".into(),
    });
    engine.tick().await.unwrap();
    assert_eq!(engine.ticket(44).unwrap().status, "running");
    assert_eq!(*f.cluster.start_calls.lock().unwrap(), 5);
    drop(engine);
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn recovery_errors_and_id_conflicts_never_queue_a_replacement() {
    let f = setup();
    f.forge.push_issue(issue(41, "alice", 41));
    f.forge.fail_factory_prs.store(true, Ordering::SeqCst);
    f.engine.tick().await.unwrap();
    assert_eq!(*f.cluster.start_calls.lock().unwrap(), 0);
    f.forge.fail_factory_prs.store(false, Ordering::SeqCst);
    f.forge
        .add_comment(41, "factory-bot", "<!-- tf:run:7:failed -->\nFailed.", true);
    f.forge.fail_comments.store(true, Ordering::SeqCst);
    f.store.set_meta("poll_next_retry", "0").unwrap();
    f.engine.tick().await.unwrap();
    assert_eq!(*f.cluster.start_calls.lock().unwrap(), 0);
    f.forge.fail_comments.store(false, Ordering::SeqCst);
    f.forge.push_issue(issue(42, "alice", 42));
    f.forge
        .add_comment(42, "factory-bot", "<!-- tf:run:7:question -->\nWhy?", true);
    f.store.set_meta("poll_next_retry", "0").unwrap();
    f.engine.tick().await.unwrap();
    assert_eq!(f.store.run(7).unwrap().unwrap().ticket, 41);
    assert!(f.store.latest_run(42).unwrap().is_none());
    assert!(!f.store.get_meta("poll_last_error").is_empty());
    assert_eq!(*f.cluster.start_calls.lock().unwrap(), 0);
}

#[tokio::test]
async fn copied_markers_do_not_block_new_work_or_take_historical_ids() {
    let f = setup();
    f.forge.push_issue(issue(41, "alice", 41));
    f.forge
        .add_comment(41, "other-bot", "<!-- tf:run:99:failed -->\nFailed.", true);
    f.forge.push_issue(issue(42, "alice", 42));
    let pr = f
        .forge
        .open_pr("teeny-tiny/42-1", "Fix", "Closes #42")
        .await
        .unwrap();
    f.forge.set_pr_state(pr.number, PrState::Closed);
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(42).unwrap().status, "closed");
    assert_eq!(f.store.latest_run(41).unwrap().unwrap().id, 2);
    assert_eq!(*f.cluster.start_calls.lock().unwrap(), 1);
}
