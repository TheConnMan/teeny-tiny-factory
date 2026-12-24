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
    f.store.clear_ticket_error(41, now_unix()).unwrap();
    f.forge.push_issue(issue(42, "alice", 42));
    f.forge
        .add_comment(42, "factory-bot", "<!-- tf:run:7:question -->\nWhy?", true);
    f.store.set_meta("poll_next_retry", "0").unwrap();
    f.engine.tick().await.unwrap();
    assert_eq!(f.store.run(7).unwrap().unwrap().ticket, 41);
    assert!(f.store.latest_run(42).unwrap().is_none());
    assert!(!f.store.ticket(42).unwrap().unwrap().last_error.is_empty());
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

#[tokio::test]
async fn recovered_followup_resumes_the_same_pr_from_either_channel() {
    for github in [false, true] {
        let f = setup();
        let (original, _) = open_pr_ticket(&f, 41).await;
        let pr = f.store.run(original).unwrap().unwrap();
        f.engine
            .message(41, "Simplify", "simplify", "alice")
            .await
            .unwrap();
        f.engine.tick().await.unwrap();
        let msg = f.store.latest_run(41).unwrap().unwrap();
        f.workspace.set_result(
            msg.id,
            AgentResult {
                outcome: "question".into(),
                question: "Which helper?".into(),
                ..Default::default()
            },
        );
        f.cluster.set_status(msg.id, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();

        let store = Store::open_memory().unwrap();
        store.save_settings(&f.engine.settings()).unwrap();
        let engine = make_engine(
            store,
            f.forge.clone(),
            f.cluster.clone(),
            f.gate.clone(),
            f.workspace.clone(),
        );
        engine.tick().await.unwrap();
        let restored = engine.store.latest_run(41).unwrap().unwrap();
        assert_eq!(restored.state, "question");
        assert_eq!(restored.pr_number, pr.pr_number);
        assert_eq!(restored.branch, pr.branch);
        assert_eq!(restored.pr_url, pr.pr_url);
        assert!(restored.followup);
        assert!(engine.factory_branch_ok(41, &pr.branch));
        f.forge.checkout_branch_calls.lock().unwrap().clear();
        if github {
            f.forge
                .add_comment(41, "alice", "@Factory-Bot: smaller", false);
        } else {
            engine
                .answer(41, "smaller", "which", "alice")
                .await
                .unwrap();
        }
        engine.tick().await.unwrap();
        let run = engine.store.latest_run(41).unwrap().unwrap();
        assert_eq!(run.state, "running");
        assert!(run.followup);
        assert_eq!(run.pr_number, pr.pr_number);
        assert_eq!(run.branch, pr.branch);
        assert_eq!(
            f.forge.checkout_branch_calls.lock().unwrap()[0].0,
            pr.branch
        );
        f.workspace.set_result(run.id, pr_result());
        f.cluster.set_status(run.id, JobStatus::Succeeded);
        engine.tick().await.unwrap();
        assert_eq!(engine.ticket(41).unwrap().status, "pr_open");
        assert_eq!(f.forge.prs().len(), 1);
        let clean = Store::open_memory().unwrap();
        clean.save_settings(&engine.settings()).unwrap();
        let again = make_engine(
            clean,
            f.forge.clone(),
            f.cluster.clone(),
            f.gate.clone(),
            f.workspace.clone(),
        );
        for _ in 0..2 {
            again.tick().await.unwrap();
        }
        assert_eq!(again.ticket(41).unwrap().status, "pr_open");
        assert_eq!(again.store.latest_run(41).unwrap().unwrap().id, msg.id);
        assert!(again.factory_branch_ok(41, &pr.branch));
        assert_eq!(*f.cluster.start_calls.lock().unwrap(), 3);
    }
}

#[tokio::test]
async fn discussion_syncs_once_without_triggering_work() {
    let f = setup();
    make_question_ticket(&f, 41).await;
    for text in [
        "Discuss this",
        "Ask @factory-bot later",
        "@factory-bot-other go",
    ] {
        f.forge.add_comment(41, "alice", text, false);
    }
    for _ in 0..2 {
        f.engine.tick().await.unwrap();
    }
    assert_eq!(*f.cluster.start_calls.lock().unwrap(), 1);
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(
        t.messages
            .iter()
            .filter(|m| m.text == "Discuss this")
            .count(),
        1
    );
    f.forge
        .add_comment(41, "alice", "@factory-bot Use UTC", false);
    f.engine.tick().await.unwrap();
    assert_eq!(*f.cluster.start_calls.lock().unwrap(), 2);
}

#[tokio::test]
async fn recovery_failure_is_local_to_one_ticket() {
    for unreadable in [true, false] {
        let f = setup();
        if !unreadable {
            f.forge.push_issue(issue(40, "alice", 40));
            f.forge
                .open_pr("teeny-tiny/40-7", "Fix", "Closes #40")
                .await
                .unwrap();
        }
        f.forge.push_issue(issue(41, "alice", 41));
        f.forge
            .add_comment(41, "factory-bot", "<!-- tf:run:7:failed -->\nFailed.", true);
        f.forge.fail_comments.store(unreadable, Ordering::SeqCst);
        f.forge.push_issue(issue(42, "alice", 42));
        f.engine.tick().await.unwrap();
        assert!(f.store.latest_run(41).unwrap().is_none());
        assert_eq!(f.engine.ticket(42).unwrap().status, "running");
        assert!(!f.store.ticket(41).unwrap().unwrap().last_error.is_empty());
    }
}

#[tokio::test]
async fn failed_followup_keeps_pr_and_discussion_after_wipe() {
    let f = setup();
    let (run, _) = open_pr_ticket(&f, 41).await;
    let pr = f.store.run(run).unwrap().unwrap().pr_number;
    f.forge.add_comment(41, "factory-bot", &format!("<!-- tf:run:{}:failed -->\nFailed.", run + 1), true);
    f.forge.add_comment(41, "alice", "Issue discussion", false);
    f.forge.add_comment(pr, "alice", "PR discussion", false);
    let store = Store::open_memory().unwrap();
    store.save_settings(&f.engine.settings()).unwrap();
    let engine = make_engine(store, f.forge.clone(), f.cluster.clone(), f.gate.clone(), f.workspace.clone());
    for _ in 0..3 { engine.tick().await.unwrap(); }
    let t = engine.ticket(41).unwrap();
    assert_eq!(t.status, "pr_open");
    assert_eq!(t.pr_number, pr);
    for text in ["Issue discussion", "PR discussion"] {
        assert_eq!(t.messages.iter().filter(|m| m.text == text).count(), 1);
    }
    assert_eq!(f.forge.prs().len(), 1);
    assert_eq!(*f.cluster.start_calls.lock().unwrap(), 1);
}
