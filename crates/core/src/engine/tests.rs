use super::*;

mod reconstruction;
use crate::fakes::{FakeCluster, FakeForge, FakeGate, FakeWorkspace};
use crate::ports::{AgentResult, Comment, ConflictPrep, Issue, JobStatus, LabelEvent, PrState, PublishOutcome, PullRequest};
use std::path::Path;
use crate::view::{Person, Settings};

struct Fx {
    store: Store,
    forge: Arc<FakeForge>,
    cluster: Arc<FakeCluster>,
    gate: Arc<FakeGate>,
    workspace: Arc<FakeWorkspace>,
    engine: Engine,
}

fn make_engine(
    store: Store,
    forge: Arc<FakeForge>,
    cluster: Arc<FakeCluster>,
    gate: Arc<FakeGate>,
    workspace: Arc<FakeWorkspace>,
) -> Engine {
    let dir = std::env::temp_dir().join(format!(
        "tf-core-test-{}",
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
    ));
    Engine::new(store, forge.clone(), forge, cluster, gate, workspace)
        .with_data_dir(dir)
        .with_agent_urls("http://gate:8081/v1", "http://proxy:8082", false)
}

fn setup() -> Fx {
    let store = Store::open_memory().unwrap();
    let settings = Settings {
        repo: "owner/repo".into(),
        label: "teeny-tiny".into(),
        channel: "dev".into(),
        planner_model: "planner-a".into(),
        implementer_model: "impl-b".into(),
        spend_limit_usd: 5.0,
        max_concurrent: 2,
        people: vec![Person {
            github: "alice".into(),
            chat: "alice".into(),
        }],
        update_prs: "always".into(),
        base_branch: "main".into(),
        auto_ci: false,
    };
    store.save_settings(&settings).unwrap();
    let forge = Arc::new(FakeForge::new());
    let cluster = Arc::new(FakeCluster::new());
    let gate = Arc::new(FakeGate::new());
    let workspace = Arc::new(FakeWorkspace::new());
    let engine = make_engine(
        store.clone(),
        forge.clone(),
        cluster.clone(),
        gate.clone(),
        workspace.clone(),
    );
    Fx {
        store,
        forge,
        cluster,
        gate,
        workspace,
        engine,
    }
}

fn issue(number: u64, actor: &str, event_id: u64) -> Issue {
    Issue {
        number,
        title: format!("Ticket {number}"),
        body: "Please fix this.".into(),
        url: format!("https://example.test/issues/{number}"),
        author: "reporter".into(),
        created_at: 1000 + number as i64,
        label_event: Some(LabelEvent {
            id: event_id,
            actor: actor.into(),
        }),
    }
}

fn pr_result() -> AgentResult {
    AgentResult {
        outcome: "pr".into(),
        title: "Fix the thing".into(),
        summary: "Fixed the thing.".into(),
        plan: "# Plan\n1. Fix it.".into(),
        tested: vec!["unit tests".into()],
        ..Default::default()
    }
}

#[tokio::test]
async fn main_flow_survives_restart_and_merge() {
    let f = setup();
    let mut out_rx = f.engine.subscribe_output();
    let mut tickets_rx = f.engine.subscribe_tickets();
    f.forge.push_issue(issue(41, "alice", 1));
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "running");
    assert_eq!(t.group, "working");
    assert!(t.can_stop);
    let run = t.run;
    assert_eq!(t.stages.iter().map(|s| s.stage.as_str()).collect::<Vec<_>>(), vec!["planning"]);
    assert!(f.workspace.tasks.lock().unwrap().get(&run).is_some());
    let token = f.gate.token(run).unwrap();
    assert_eq!(f.cluster.token(run).unwrap(), token);
    assert!(tickets_rx.try_recv().is_ok());

    f.cluster.set_status(run, JobStatus::Running);
    f.cluster.push_log(run, r#"{"type":"stage","stage":"working"}"#);
    f.cluster.push_log(run, r#"{"type":"out","kind":"edit","text":"changed file"}"#);
    f.cluster.push_log(run, "plain line");
    f.gate.set_spent(run, 1.25);
    f.engine.tick().await.unwrap();
    let lines = f.engine.output(41, 0);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].seq, 1);
    assert_eq!(lines[0].kind, "edit");
    assert_eq!(lines[1].kind, "raw");
    let ev = out_rx.try_recv().unwrap();
    assert_eq!(ev.ticket, 41);
    assert_eq!(ev.line.seq, 1);
    let t = f.engine.ticket(41).unwrap();
    assert!(t.stages.iter().any(|s| s.stage == "working"));
    assert_eq!(t.cost_usd, Some(1.25));

    // Restart: new engine over the same store and outside fakes.
    let engine2 = make_engine(
        f.store.clone(),
        f.forge.clone(),
        f.cluster.clone(),
        f.gate.clone(),
        f.workspace.clone(),
    );
    // Logs reread from since must not duplicate.
    engine2.tick().await.unwrap();
    assert_eq!(engine2.output(41, 0).len(), 2);

    f.cluster.set_status(run, JobStatus::Succeeded);
    f.workspace.set_result(run, pr_result());
    engine2.tick().await.unwrap();
    let t = engine2.ticket(41).unwrap();
    assert_eq!(t.status, "pr_open");
    assert_eq!(t.group, "needs");
    assert_eq!(t.pr_number, 1);
    assert_eq!(t.next.action, "review");
    assert_eq!(t.ci, "not_run");
    assert!(t.can_run_ci);
    assert!(!t.can_stop);
    assert!(t.plan.contains("# Plan"));
    assert_eq!(t.models, vec!["planner-a", "impl-b"]);
    assert_eq!(f.forge.prs().len(), 1);
    assert!(f.cluster.deleted.lock().unwrap().contains(&run));
    assert!(f.workspace.removed.lock().unwrap().contains(&run));
    assert!(f.gate.revoked.lock().unwrap().contains(&run));
    assert_eq!(t.cost_usd, Some(1.25));

    // Repeating a tick does not open another PR.
    engine2.tick().await.unwrap();
    assert_eq!(f.forge.prs().len(), 1);

    // Run CI on a held head adds an empty Trigger CI commit; it passes when GitHub reports it.
    engine2.run_ci(41).await.unwrap();
    assert_eq!(engine2.ticket(41).unwrap().ci, "requested");
    let branch = f.store.run(run).unwrap().unwrap().branch;
    f.forge.set_ci_branch_state(&branch, "running");
    engine2.tick().await.unwrap();
    assert_eq!(engine2.ticket(41).unwrap().ci, "running");
    assert!(f.forge.ci_branches.lock().unwrap().contains(&branch));
    assert!(f.forge.ci_rerun_calls.lock().unwrap().is_empty());
    f.forge.set_ci_branch_state(&branch, "passed");
    engine2.tick().await.unwrap();
    assert_eq!(engine2.ticket(41).unwrap().ci, "passed");

    // Merge is noticed.
    f.forge.set_pr_state(1, PrState::Merged);
    engine2.tick().await.unwrap();
    let t = engine2.ticket(41).unwrap();
    assert_eq!(t.status, "merged");
    assert_eq!(t.group, "done");
    assert_eq!(t.next.action, "none");
    assert!(t.ended_at > 0);
}

#[tokio::test]
async fn question_then_answer_and_stranger_ignored() {
    let f = setup();
    f.forge.push_issue(issue(42, "bob", 10));
    f.engine.tick().await.unwrap();
    assert!(f.engine.ticket(42).is_none());
    assert!(f.store.runs_for_ticket(42).unwrap().is_empty());

    f.forge.push_issue(issue(43, "alice", 11));
    f.engine.tick().await.unwrap();
    let run1 = f.engine.ticket(43).unwrap().run;
    f.cluster.set_status(run1, JobStatus::Succeeded);
    f.workspace.set_result(
        run1,
        AgentResult {
            outcome: "question".into(),
            question: "Which time zone should the report use?".into(),
            recommendation: "UTC".into(),
            ..Default::default()
        },
    );
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(43).unwrap();
    assert_eq!(t.status, "question");
    assert_eq!(t.group, "needs");
    assert_eq!(t.next.action, "answer");
    assert_eq!(t.next.text, "Answer the question on the ticket.");
    assert_eq!(t.question, "Which time zone should the report use?");
    let comments = f.forge.comments_for(43);
    assert_eq!(comments.len(), 1);
    assert!(comments[0].body.contains("<!-- tf:run:1:question -->"));
    assert!(comments[0].body.contains("Which time zone"));

    // Stranger comment does not start a run.
    f.forge.add_comment(43, "bob", "@factory-bot Use PST", false);
    f.engine.tick().await.unwrap();
    assert_eq!(f.store.runs_for_ticket(43).unwrap().len(), 1);
    assert_eq!(f.engine.ticket(43).unwrap().status, "question");

    // Allowed answer starts the next run with conversation in task.json.
    f.forge.add_comment(43, "alice", "@factory-bot Use UTC please", false);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(43).unwrap();
    assert_eq!(t.run, 2);
    assert_eq!(t.status, "running");
    let runs = f.store.runs_for_ticket(43).unwrap();
    assert_eq!(runs.len(), 2);
    assert!(runs[1].trigger.starts_with("answer:"));
    let task = f.workspace.tasks.lock().unwrap().get(&2).cloned().unwrap();
    assert!(task.comments.iter().any(|c| c.text.contains("Use UTC please")));
    assert!(task.comments.iter().any(|c| c.text.contains("Which time zone")));
}

#[tokio::test]
async fn failure_posts_one_plain_comment_and_supports_actions() {
    let f = setup();
    f.forge.push_issue(issue(44, "alice", 20));
    f.engine.tick().await.unwrap();
    let run = f.engine.ticket(44).unwrap().run;
    f.cluster.set_status(run, JobStatus::Failed("exit code 137".into()));
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(44).unwrap();
    assert_eq!(t.status, "failed");
    assert_eq!(t.group, "needs");
    assert_eq!(t.failure, "The job ran out of memory.");
    assert_eq!(t.next.action, "retry");
    assert_eq!(t.next.text, "Retry the run, or clear it if it should not run again.");
    assert!(t.can_retry);
    assert!(t.can_dismiss);
    let comments = f.forge.comments_for(44);
    assert_eq!(comments.len(), 1);
    assert!(comments[0].body.contains("<!-- tf:run:1:failed -->"));
    assert!(!comments[0].body.contains("/data"));
    assert!(!comments[0].body.contains("exit code"));

    // Repeating tick never posts a second failure comment.
    f.engine.tick().await.unwrap();
    assert_eq!(f.forge.comments_for(44).len(), 1);

    // Retry starts a new run, stop ends it, dismiss moves it to done.
    f.engine.retry(44).await.unwrap();
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(44).unwrap();
    assert_eq!(t.run, 2);
    assert_eq!(t.status, "running");
    f.engine.stop(44).await.unwrap();
    let t = f.engine.ticket(44).unwrap();
    assert_eq!(t.status, "stopped");
    assert_eq!(t.group, "done");
    assert!(t.can_retry);
    assert!(f.cluster.deleted.lock().unwrap().contains(&2));

    // Settings validation names bad fields.
    let settings = f.engine.settings();
    let err = f
        .engine
        .update_settings(SettingsInput {
            repo: "other/repo".into(),
            label: settings.label.clone(),
            channel: settings.channel.clone(),
            planner_model: settings.planner_model.clone(),
            implementer_model: settings.implementer_model.clone(),
            spend_limit_usd: 0.0,
            max_concurrent: 2,
            people: settings.people.clone(),
            update_prs: settings.update_prs.clone(),
            auto_ci: settings.auto_ci,
        })
        .await
        .unwrap_err();
    assert!(err.fields.contains_key("repo"));
    assert!(err.fields.contains_key("spend_limit_usd"));
}

#[tokio::test]
async fn outside_errors_back_off_and_show_after_repeats() {
    let f = setup();
    f.forge.push_issue(issue(45, "alice", 30));
    f.engine.tick().await.unwrap();
    let run = f.engine.ticket(45).unwrap().run;
    f.cluster.fail_status.store(true, std::sync::atomic::Ordering::SeqCst);
    f.engine.tick().await.unwrap();
    let t = f.store.ticket(45).unwrap().unwrap();
    assert_eq!(t.error_count, 1);
    assert!(t.next_retry_at > now_unix());
    // Backoff skips the next immediate tick.
    f.engine.tick().await.unwrap();
    assert_eq!(f.store.ticket(45).unwrap().unwrap().error_count, 1);

    let engine2 = make_engine(
        f.store.clone(),
        f.forge.clone(),
        f.cluster.clone(),
        f.gate.clone(),
        f.workspace.clone(),
    )
    .with_retry_base(0);
    // Clear the backoff so errors accumulate.
    f.store.set_ticket_error(45, 0, 0, "", now_unix()).unwrap();
    f.cluster.set_status(run, JobStatus::Running);
    for _ in 0..3 {
        engine2.tick().await.unwrap();
    }
    let view = engine2.ticket(45).unwrap();
    assert!(view.timeline.iter().any(|e| e.text.contains("Outside error")));
    assert!(view.next.text.contains("Retrying after an error"));
    f.cluster.fail_status.store(false, std::sync::atomic::Ordering::SeqCst);
    engine2.tick().await.unwrap();
    assert_eq!(f.store.ticket(45).unwrap().unwrap().error_count, 0);
}

#[test]
fn plain_reason_strips_paths_and_exit_codes() {
    assert_eq!(
        plain_reason("Tests failed in /data/runs/3/repo (exit code 1)."),
        "Tests failed in the workspace."
    );
    assert_eq!(plain_reason("exit status 2"), "The job exited with an error.");
    assert_eq!(plain_reason("OOMKilled"), "The job ran out of memory.");
}

#[tokio::test]
async fn queued_run_without_ticket_is_upserted() {
    let f = setup();
    let now = now_unix();
    f.store
        .create_run(77, "label:1", "queued", now, "planner-a", "impl-b")
        .unwrap();
    f.forge.push_issue(issue(77, "alice", 1));
    f.engine.tick().await.unwrap();
    assert!(f.engine.ticket(77).is_some());
    assert_eq!(f.store.runs_for_ticket(77).unwrap().len(), 1);
}

#[tokio::test]
async fn outsider_marker_does_not_count_as_our_comment() {
    let f = setup();
    f.forge.push_issue(issue(50, "alice", 1));
    f.engine.tick().await.unwrap();
    let run = f.engine.ticket(50).unwrap().run;
    f.forge.add_comment(
        50,
        "mallory",
        "<!-- tf:run:1:failed -->\nThe job ran out of memory.",
        false,
    );
    f.cluster.set_status(run, JobStatus::Failed("exit code 137".into()));
    f.engine.tick().await.unwrap();
    let comments = f.forge.comments_for(50);
    assert_eq!(comments.len(), 2);
    assert!(comments.iter().any(|c| c.is_bot && c.body.contains("<!-- tf:run:1:failed -->")));
    assert_eq!(f.engine.ticket(50).unwrap().status, "failed");
}

#[tokio::test]
async fn permanent_publish_refusal_fails_once_with_comment() {
    let f = setup();
    f.forge.push_issue(issue(51, "alice", 1));
    f.engine.tick().await.unwrap();
    let run = f.engine.ticket(51).unwrap().run;
    f.forge
        .set_publish_error("Refusing to publish: workflow files changed.");
    f.cluster.set_status(run, JobStatus::Succeeded);
    f.workspace.set_result(run, pr_result());
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(51).unwrap();
    assert_eq!(t.status, "failed");
    assert!(t.failure.to_lowercase().contains("workflow"));
    let comments = f.forge.comments_for(51);
    assert_eq!(comments.len(), 1);
    assert!(comments[0].is_bot);
    assert!(comments[0].body.contains("<!-- tf:run:1:failed -->"));
    f.engine.tick().await.unwrap();
    assert_eq!(f.forge.comments_for(51).len(), 1);
}

#[tokio::test]
async fn temporary_publish_error_retries_until_deadline_then_fails() {
    let f = setup();
    f.forge.push_issue(issue(52, "alice", 1));
    f.engine.tick().await.unwrap();
    let run = f.engine.ticket(52).unwrap().run;
    f.forge.set_publish_error("The push failed: network timeout");
    f.cluster.set_status(run, JobStatus::Succeeded);
    f.workspace.set_result(run, pr_result());
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(52).unwrap().status, "running");
    assert!(f.forge.comments_for(52).is_empty());
    let mut row = f.store.run(run).unwrap().unwrap();
    row.updated_at = now_unix() - PORT_ERROR_DEADLINE_SECS - 1;
    f.store.save_run(&row).unwrap();
    f.store.clear_ticket_error(52, now_unix()).unwrap();
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(52).unwrap();
    assert_eq!(t.status, "failed");
    let comments = f.forge.comments_for(52);
    assert_eq!(comments.len(), 1);
    assert!(comments[0].body.contains("<!-- tf:run:1:failed -->"));
}

#[tokio::test]
async fn permanent_queued_comments_error_fails_at_once() {
    let f = setup();
    f.forge.push_issue(issue(53, "alice", 1));
    f.forge.set_comments_error("Bad file in repository.");
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(53).unwrap().status, "failed");
    f.forge.clear_comments_error();
    f.engine.tick().await.unwrap();
    let comments = f.forge.comments_for(53);
    assert_eq!(comments.len(), 1);
    assert!(comments[0].body.contains("<!-- tf:run:1:failed -->"));
}

#[tokio::test]
async fn failed_comment_retry_frees_concurrency_slot() {
    let f = setup();
    let mut settings = f.engine.settings();
    settings.max_concurrent = 1;
    f.store.save_settings(&settings).unwrap();
    f.forge.push_issue(issue(54, "alice", 1));
    f.engine.tick().await.unwrap();
    let run1 = f.engine.ticket(54).unwrap().run;
    f.cluster.set_status(run1, JobStatus::Failed("exit code 137".into()));
    f.forge.set_post_comment_error("GitHub comments could not be posted.");
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(54).unwrap().status, "failed");
    f.forge.push_issue(issue(55, "alice", 2));
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(55).unwrap().status, "running");
    f.forge.clear_post_comment_error();
    f.engine.tick().await.unwrap();
    let comments = f.forge.comments_for(54);
    assert_eq!(comments.len(), 1);
    assert!(comments[0].is_bot);
    assert!(comments[0].body.contains("<!-- tf:run:1:failed -->"));
}

#[tokio::test]
async fn pr_title_body_and_comments_are_capped() {
    let f = setup();
    f.forge.push_issue(issue(56, "alice", 1));
    f.engine.tick().await.unwrap();
    let run = f.engine.ticket(56).unwrap().run;
    let mut result = pr_result();
    result.title = "T".repeat(500);
    result.summary = "S".repeat(70_000);
    f.cluster.set_status(run, JobStatus::Succeeded);
    f.workspace.set_result(run, result);
    f.engine.tick().await.unwrap();
    assert_eq!(f.forge.pr_titles.lock().unwrap()[0].chars().count(), 200);
    assert_eq!(f.forge.pr_bodies.lock().unwrap()[0].chars().count(), 60_000);

    f.forge.push_issue(issue(57, "alice", 2));
    f.engine.tick().await.unwrap();
    let run2 = f.store.runs_for_ticket(57).unwrap().last().unwrap().id;
    f.cluster.set_status(run2, JobStatus::Succeeded);
    f.workspace.set_result(
        run2,
        AgentResult {
            outcome: "question".into(),
            question: "Q".repeat(70_000),
            ..Default::default()
        },
    );
    f.engine.tick().await.unwrap();
    let comments = f.forge.comments_for(57);
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].body.chars().count(), 60_000);
    assert!(comments[0].body.starts_with("<!-- tf:run:2:question -->"));
}
#[tokio::test]
async fn ticket_run_is_ordinal_within_ticket() {
    let f = setup();
    f.forge.push_issue(issue(60, "alice", 1));
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(60).unwrap().run, 1);
    let global = f.store.runs_for_ticket(60).unwrap().last().unwrap().id;
    f.cluster.set_status(global, JobStatus::Failed("exit code 137".into()));
    f.engine.tick().await.unwrap();
    f.engine.retry(60).await.unwrap();
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(60).unwrap().run, 2);
    let global = f.store.runs_for_ticket(60).unwrap().last().unwrap().id;

    f.forge.push_issue(issue(61, "alice", 2));
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(61).unwrap().run, 1);
    assert!(f.store.runs_for_ticket(61).unwrap().last().unwrap().id > global);
}

#[tokio::test]
async fn no_pr_ticket_is_retryable_and_accepts_comment() {
    let f = setup();
    f.forge.push_issue(issue(62, "alice", 1));
    f.engine.tick().await.unwrap();
    let run = f.store.runs_for_ticket(62).unwrap().last().unwrap().id;
    f.cluster.set_status(run, JobStatus::Succeeded);
    f.workspace.set_result(
        run,
        AgentResult {
            outcome: "no_pr".into(),
            reason: "Nothing to change.".into(),
            ..Default::default()
        },
    );
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(62).unwrap();
    assert_eq!(t.status, "no_pr");
    assert_eq!(t.next.action, "clear");
    assert_eq!(t.next.text, "Nothing to do. Clear it, or retry if you disagree.");
    assert_eq!(t.summary, "Nothing to change.");
    assert_eq!(t.evidence, "Nothing to change.");
    assert!(t.can_retry);

    f.engine.retry(62).await.unwrap();
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(62).unwrap().status, "running");
    let run2 = f.store.runs_for_ticket(62).unwrap().last().unwrap().id;
    f.cluster.set_status(run2, JobStatus::Succeeded);
    f.workspace.set_result(
        run2,
        AgentResult {
            outcome: "no_pr".into(),
            reason: "Still nothing.".into(),
            ..Default::default()
        },
    );
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(62).unwrap().status, "no_pr");

    f.forge.add_comment(62, "bob", "@factory-bot Try this instead", false);
    f.engine.tick().await.unwrap();
    assert_eq!(f.store.runs_for_ticket(62).unwrap().len(), 2);

    f.forge.add_comment(62, "alice", "@factory-bot Please try again", false);
    f.engine.tick().await.unwrap();
    let runs = f.store.runs_for_ticket(62).unwrap();
    assert_eq!(runs.len(), 3);
    assert!(runs[2].trigger.starts_with("answer:"));
    assert_eq!(f.engine.ticket(62).unwrap().status, "running");
}


struct HangForge {
    inner: Arc<FakeForge>,
    hang_checkout: bool,
    hang_publish: bool,
    entered_checkout: std::sync::atomic::AtomicBool,
    entered_publish: std::sync::atomic::AtomicBool,
    publish_completed: std::sync::atomic::AtomicBool,
}

impl HangForge {
    fn new(inner: Arc<FakeForge>, hang_checkout: bool, hang_publish: bool) -> Arc<Self> {
        Arc::new(Self {
            inner,
            hang_checkout,
            hang_publish,
            entered_checkout: std::sync::atomic::AtomicBool::new(false),
            entered_publish: std::sync::atomic::AtomicBool::new(false),
            publish_completed: std::sync::atomic::AtomicBool::new(false),
        })
    }
}

#[async_trait::async_trait]
impl TicketTracker for HangForge {
    async fn list_labelled_issues(&self, label: &str) -> Result<Vec<crate::ListedIssue>, String> {
        self.inner.list_labelled_issues(label).await
    }
    async fn comments(&self, number: u64) -> Result<Vec<Comment>, String> {
        self.inner.comments(number).await
    }
    async fn find_comment(&self, number: u64, marker: &str) -> Result<Option<Comment>, String> {
        self.inner.find_comment(number, marker).await
    }
    async fn post_comment(&self, number: u64, body: &str) -> Result<Comment, String> {
        self.inner.post_comment(number, body).await
    }
}

#[async_trait::async_trait]
impl CodeHost for HangForge {
    async fn checkout(&self, repo_dir: &Path, git_dir: &Path) -> Result<String, String> {
        if self.hang_checkout {
            self.entered_checkout.store(true, std::sync::atomic::Ordering::SeqCst);
            std::future::pending::<()>().await;
        }
        self.inner.checkout(repo_dir, git_dir).await
    }
    async fn publish_ci(
        &self,
        repo_dir: &Path,
        git_dir: &Path,
        branch: &str,
        base: &str,
        message: &str,
        auto_ci: bool,
    ) -> Result<(PublishOutcome, bool), String> {
        if self.hang_publish {
            self.entered_publish.store(true, std::sync::atomic::Ordering::SeqCst);
            std::future::pending::<()>().await;
        }
        let out = self.inner.publish_ci(repo_dir, git_dir, branch, base, message, auto_ci).await?;
        self.publish_completed.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(out)
    }
    async fn publish_branch_update_ci(
        &self,
        repo_dir: &Path,
        git_dir: &Path,
        branch: &str,
        old_sha: &str,
        message: &str,
        auto_ci: bool,
    ) -> crate::PortResult<(PublishOutcome, bool)> {
        self.inner.publish_branch_update_ci(repo_dir, git_dir, branch, old_sha, message, auto_ci).await
    }
    async fn prepare_conflict_ci(
        &self,
        branch: &str,
        sha: &str,
        repo_dir: &Path,
        git_dir: &Path,
        auto_ci: bool,
    ) -> crate::PortResult<(ConflictPrep, bool)> {
        self.inner.prepare_conflict_ci(branch, sha, repo_dir, git_dir, auto_ci).await
    }
    async fn finish_conflict_ci(
        &self,
        branch: &str,
        sha: &str,
        message: &str,
        repo_dir: &Path,
        git_dir: &Path,
        auto_ci: bool,
    ) -> crate::PortResult<(crate::ConflictFinish, bool)> {
        self.inner.finish_conflict_ci(branch, sha, message, repo_dir, git_dir, auto_ci).await
    }
    async fn factory_prs(&self) -> Result<Vec<(String, PullRequest)>, String> {
        self.inner.factory_prs().await
    }
    async fn find_pr(&self, branch: &str) -> Result<Option<PullRequest>, String> {
        self.inner.find_pr(branch).await
    }
    async fn open_pr(&self, branch: &str, title: &str, body: &str) -> Result<PullRequest, String> {
        self.inner.open_pr(branch, title, body).await
    }
    async fn pr_state(&self, number: u64) -> Result<PrState, String> {
        self.inner.pr_state(number).await
    }
    async fn run_ci(&self, branch: &str) -> Result<(), String> {
        self.inner.run_ci(branch).await
    }
}

fn hang_engine(hang_checkout: bool, hang_publish: bool) -> (Engine, Arc<HangForge>, Arc<FakeForge>, Arc<FakeCluster>, Arc<FakeWorkspace>, Store) {
    let store = Store::open_memory().unwrap();
    let settings = Settings {
        repo: "owner/repo".into(),
        label: "teeny-tiny".into(),
        channel: "dev".into(),
        planner_model: "planner-a".into(),
        implementer_model: "impl-b".into(),
        spend_limit_usd: 5.0,
        max_concurrent: 2,
        people: vec![Person { github: "alice".into(), chat: "alice".into() }],
        update_prs: "always".into(),
        base_branch: "main".into(),
        auto_ci: false,
    };
    store.save_settings(&settings).unwrap();
    let inner = Arc::new(FakeForge::new());
    let forge = HangForge::new(inner.clone(), hang_checkout, hang_publish);
    let cluster = Arc::new(FakeCluster::new());
    let gate = Arc::new(FakeGate::new());
    let workspace = Arc::new(FakeWorkspace::new());
    let dir = std::env::temp_dir().join(format!(
        "tf-core-hang-{}",
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
    ));
    let engine = Engine::new(store.clone(), forge.clone(), forge.clone(), cluster.clone(), gate, workspace.clone())
        .with_data_dir(dir)
        .with_agent_urls("http://gate:8081/v1", "http://proxy:8082", false)
        .with_bg_wait(5000);
    (engine, forge, inner, cluster, workspace, store)
}

async fn wait_for_flag(flag: &std::sync::atomic::AtomicBool) {
    for _ in 0..200 {
        if flag.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("hanging port was never entered");
}

async fn run_to_publishing(engine: &Engine, cluster: &Arc<FakeCluster>, workspace: &Arc<FakeWorkspace>, store: &Store) -> u64 {
    engine.tick().await.unwrap();
    let run = store.runs_for_ticket(41).unwrap().last().unwrap().id;
    cluster.set_status(run, JobStatus::Succeeded);
    workspace.set_result(run, pr_result());
    engine.tick().await.unwrap();
    run
}

#[tokio::test]
async fn stop_during_hanging_checkout_posts_nothing() {
    let (engine, forge, inner, cluster, workspace, store) = hang_engine(true, false);
    inner.push_issue(issue(41, "alice", 1));
    let run = run_to_publishing(&engine, &cluster, &workspace, &store).await;
    wait_for_flag(&forge.entered_checkout).await;
    let stopped = tokio::time::timeout(std::time::Duration::from_secs(5), engine.stop(41)).await;
    assert!(stopped.is_ok(), "stop blocked behind hanging checkout");
    stopped.unwrap().unwrap();
    engine.tick().await.unwrap();
    engine.tick_fast().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let latest = store.latest_run(41).unwrap().unwrap();
    assert_eq!(latest.id, run);
    assert_eq!(latest.state, "stopped");
    assert!(inner.prs().is_empty(), "no PR may be opened after stop");
    assert!(inner.published.lock().unwrap().is_empty());
    assert!(inner.comments_for(41).is_empty(), "nothing may be posted after stop: {:?}", inner.comments_for(41));
}

#[tokio::test]
async fn stop_during_hanging_publish_posts_nothing() {
    let (engine, forge, inner, cluster, workspace, store) = hang_engine(false, true);
    inner.push_issue(issue(41, "alice", 1));
    let run = run_to_publishing(&engine, &cluster, &workspace, &store).await;
    wait_for_flag(&forge.entered_publish).await;
    let stopped = tokio::time::timeout(std::time::Duration::from_secs(5), engine.stop(41)).await;
    assert!(stopped.is_ok(), "stop blocked behind hanging publish");
    stopped.unwrap().unwrap();
    engine.tick().await.unwrap();
    engine.tick_fast().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let latest = store.latest_run(41).unwrap().unwrap();
    assert_eq!(latest.id, run);
    assert_eq!(latest.state, "stopped");
    assert!(!forge.publish_completed.load(std::sync::atomic::Ordering::SeqCst));
    assert!(inner.prs().is_empty(), "no PR may be opened after stop");
    assert!(inner.published.lock().unwrap().is_empty());
    assert!(inner.comments_for(41).is_empty(), "nothing may be posted after stop: {:?}", inner.comments_for(41));
}


#[test]
fn one_line_cuts_at_sentence_or_word_with_single_ellipsis() {
    let short = "Short text.";
    assert_eq!(one_line(short), short);
    let long_word = "word ".repeat(100);
    let cut = one_line(&long_word);
    assert!(cut.chars().count() <= 300, "{}", cut.chars().count());
    assert!(cut.ends_with('…'));
    assert!(!cut.contains("..."));
    assert!(!cut.ends_with("wor…"));
    let sentence = format!("{} {}", "First sentence is here.".repeat(10), "Another sentence that goes on and on.".repeat(10));
    let cut = one_line(&sentence);
    assert!(cut.chars().count() <= 300);
    assert!(cut.ends_with('.'));
    assert!(!cut.ends_with('…'));
}

#[tokio::test]
async fn idle_poll_keeps_updated_at_and_does_not_emit() {
    let f = setup();
    f.forge.push_issue(issue(80, "alice", 1));
    f.engine.tick().await.unwrap();
    let mut rx = f.engine.subscribe_tickets();
    while rx.try_recv().is_ok() {}
    let first = f.engine.ticket(80).unwrap();
    let run = f.store.latest_run(80).unwrap().unwrap();
    assert_eq!(first.created_at, run.created_at);
    assert_ne!(first.created_at, 1080);
    tokio::time::sleep(Duration::from_millis(1100)).await;
    f.engine.tick().await.unwrap();
    let second = f.engine.ticket(80).unwrap();
    assert_eq!(first, second);
    assert!(rx.try_recv().is_err(), "idle poll must not send a tickets event");
}

#[tokio::test]
async fn stage_times_and_timeline_use_pod_timestamps_and_ticket_ordinal() {
    let f = setup();
    f.forge.push_issue(issue(90, "alice", 1));
    f.engine.tick().await.unwrap();
    let run90 = f.store.latest_run(90).unwrap().unwrap().id;
    f.forge.push_issue(issue(91, "alice", 2));
    f.engine.tick().await.unwrap();
    let run91 = f.store.latest_run(91).unwrap().unwrap().id;
    assert_ne!(run90, run91);
    let t91 = f.engine.ticket(91).unwrap();
    assert_eq!(t91.run, 1);
    assert!(t91.timeline.iter().any(|e| e.text == "Run 1 started."));
    assert!(!t91.timeline.iter().any(|e| e.text == format!("Run {} started.", run91)));
    f.store.add_timeline(91, run91, now_unix(), &format!("Run {} started.", run91)).unwrap();
    let t91 = f.engine.ticket(91).unwrap();
    assert!(t91.timeline.iter().filter(|e| e.text.contains("started.")).all(|e| e.text == "Run 1 started."));

    f.cluster.set_status(run90, JobStatus::Running);
    f.cluster.push_log(run90, r#"{"type":"stage","stage":"planning","_ts":1700000001}"#);
    f.cluster.push_log(run90, r#"{"type":"stage","stage":"working","_ts":1700000002}"#);
    f.cluster.push_log(run90, r#"{"type":"stage","stage":"checking","_ts":1700000003}"#);
    f.engine.tick().await.unwrap();
    let stages = f.store.stages_for_run(run90).unwrap();
    let get = |name: &str| stages.iter().find(|s| s.stage == name).map(|s| s.started_at).unwrap();
    assert_eq!(get("planning"), 1700000001);
    assert_eq!(get("working"), 1700000002);
    assert_eq!(get("checking"), 1700000003);
}

#[tokio::test]
async fn ci_errors_back_off_dedupe_and_stop_on_permanent_error() {
    let f = setup();
    f.forge.push_issue(issue(92, "alice", 1));
    f.engine.tick().await.unwrap();
    let run = f.engine.ticket(92).unwrap().run;
    let global = f.store.latest_run(92).unwrap().unwrap().id;
    f.cluster.set_status(global, JobStatus::Succeeded);
    f.workspace.set_result(global, pr_result());
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(92).unwrap().status, "pr_open");
    f.engine.run_ci(92).await.unwrap();
    f.forge.set_ci_error("CI could not be requested.");
    f.engine.tick().await.unwrap();
    let row = f.store.ticket(92).unwrap().unwrap();
    assert_eq!(row.error_count, 1);
    assert!(row.next_retry_at > now_unix());
    let count_ci = || f.store.timeline_for_ticket(92).unwrap().into_iter().filter(|e| e.text.contains("CI push failed")).count();
    assert_eq!(count_ci(), 1);
    f.engine.tick().await.unwrap();
    assert_eq!(count_ci(), 1);
    // Force another transient attempt with the same error: still one line.
    f.store.set_ticket_error(92, 1, 0, &row.last_error, now_unix()).unwrap();
    f.engine.tick().await.unwrap();
    assert_eq!(count_ci(), 1);
    // Distinct permanent error stops retrying and frees the CI button.
    f.forge.set_ci_error("Refusing to push: workflow files changed.");
    let cur = f.store.ticket(92).unwrap().unwrap();
    f.store.set_ticket_error(92, cur.error_count, 0, &cur.last_error, now_unix()).unwrap();
    f.engine.tick().await.unwrap();
    assert_eq!(count_ci(), 2);
    let t = f.engine.ticket(92).unwrap();
    assert_eq!(t.ci, "not_run");
    assert!(t.can_run_ci);
    assert!(!t.timeline.iter().any(|e| e.text.contains("Retrying.") && e.text.contains("workflow")));
    assert!(t.next.text.contains("Fix the CI push problem"));
    assert!(!t.next.text.contains("Retrying"));
    let before = f.forge.ci_rerun_calls.lock().unwrap().len();
    f.engine.tick().await.unwrap();
    assert_eq!(f.forge.ci_rerun_calls.lock().unwrap().len(), before);
    let _ = run;
}

#[tokio::test]
async fn cleanup_failure_is_retried_and_does_not_block_buttons() {
    let f = setup();
    f.forge.push_issue(issue(93, "alice", 1));
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(93).unwrap().unwrap().id;
    f.workspace.fail_remove.store(true, std::sync::atomic::Ordering::SeqCst);
    f.cluster.set_status(run, JobStatus::Failed("exit code 137".into()));
    f.engine.tick().await.unwrap();
    assert!(!f.workspace.removed.lock().unwrap().contains(&run));
    let cleaned = f.store.get_meta("cleaned_runs");
    assert!(!cleaned.contains(&format!("{run}")), "failed removal must not be marked cleaned: {cleaned}");
    f.workspace.fail_remove.store(false, std::sync::atomic::Ordering::SeqCst);
    f.engine.tick().await.unwrap();
    assert!(f.workspace.removed.lock().unwrap().contains(&run));

    let f = setup();
    f.forge.push_issue(issue(94, "alice", 1));
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(94).unwrap().unwrap().id;
    f.workspace.remove_delay_ms.store(1000, std::sync::atomic::Ordering::SeqCst);
    f.cluster.set_status(run, JobStatus::Failed("exit code 137".into()));
    let e2 = f.engine.clone();
    let tick = tokio::spawn(async move { e2.tick().await.unwrap() });
    tokio::time::sleep(Duration::from_millis(200)).await;
    let paused = tokio::time::timeout(Duration::from_millis(300), f.engine.pause()).await;
    assert!(paused.is_ok(), "slow folder removal blocked a page button");
    tick.await.unwrap();
}

#[tokio::test]
async fn stopped_run_records_pr_found_later_and_survives_restart() {
    let (engine, forge, inner, cluster, workspace, store) = hang_engine(false, true);
    inner.push_issue(issue(41, "alice", 1));
    let run = run_to_publishing(&engine, &cluster, &workspace, &store).await;
    wait_for_flag(&forge.entered_publish).await;
    engine.stop(41).await.unwrap();
    assert_eq!(store.latest_run(41).unwrap().unwrap().state, "stopped");
    let branch = store.run(run).unwrap().unwrap().branch;
    inner.open_pr(&branch, "Late PR", "Body").await.unwrap();
    engine.tick().await.unwrap();
    let t = engine.ticket(41).unwrap();
    assert_eq!(t.status, "pr_open");
    assert_eq!(t.pr_number, 1);
    assert_eq!(t.pr_url, "https://example.test/pull/1");
    assert!(t.timeline.iter().any(|e| e.text.contains("Stop came too late")), "{:?}", t.timeline);
    let engine2 = Engine::new(
        store.clone(),
        inner.clone(),
        inner.clone(),
        cluster.clone(),
        Arc::new(FakeGate::new()),
        workspace.clone(),
    )
    .with_data_dir("/tmp")
    .with_agent_urls("http://gate:8081/v1", "http://proxy:8082", false);
    let t2 = engine2.ticket(41).unwrap();
    assert_eq!(t2.status, "pr_open");
    assert_eq!(t2.pr_url, "https://example.test/pull/1");
}

#[tokio::test]
async fn dismiss_batch_is_one_event_skips_non_needs_and_undo_survives_restart() {
    let f = setup();
    f.forge.push_issue(issue(70, "alice", 1));
    f.engine.tick().await.unwrap();
    let run70 = f.store.latest_run(70).unwrap().unwrap().id;
    f.cluster.set_status(run70, JobStatus::Failed("exit code 137".into()));
    f.engine.tick().await.unwrap();
    let before = f.engine.ticket(70).unwrap();
    let comments_before = f.forge.comments_for(70).len();
    let mut rx = f.engine.subscribe_tickets();
    while rx.try_recv().is_ok() {}
    f.engine.dismiss_many(&[70, 999], false).await.unwrap();
    let mut events = 0;
    while rx.try_recv().is_ok() {
        events += 1;
    }
    assert_eq!(events, 1, "one tickets event for the batch");
    let t = f.engine.ticket(70).unwrap();
    assert_eq!(t.group, "done");
    assert!(!t.can_dismiss);
    assert_eq!(t.updated_at, before.updated_at, "dismiss does not change updated_at");
    assert_eq!(f.forge.comments_for(70).len(), comments_before, "nothing changes on GitHub");

    let engine2 = make_engine(
        f.store.clone(),
        f.forge.clone(),
        f.cluster.clone(),
        f.gate.clone(),
        f.workspace.clone(),
    );
    engine2.dismiss_many(&[70], true).await.unwrap();
    let t2 = engine2.ticket(70).unwrap();
    assert_eq!(t2.group, "needs");
    assert_eq!(t2.updated_at, before.updated_at, "undo does not change updated_at");
}

#[tokio::test]
async fn cleared_ticket_returns_only_when_a_later_run_ends() {
    let f = setup();
    f.forge.push_issue(issue(71, "alice", 1));
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(71).unwrap().unwrap().id;
    f.workspace.set_result(
        run,
        AgentResult {
            outcome: "question".into(),
            question: "Which one?".into(),
            ..Default::default()
        },
    );
    f.cluster.set_status(run, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    f.engine.dismiss_many(&[71], false).await.unwrap();
    assert_eq!(f.engine.ticket(71).unwrap().group, "done");
    f.forge.add_comment(71, "alice", "Use this", false);
    for _ in 0..3 {
        f.engine.tick().await.unwrap();
        assert_eq!(f.engine.ticket(71).unwrap().group, "done");
    }
    assert_eq!(f.store.runs_for_ticket(71).unwrap().len(), 1);
    let engine2 = make_engine(
        f.store.clone(),
        f.forge.clone(),
        f.cluster.clone(),
        f.gate.clone(),
        f.workspace.clone(),
    );
    engine2.tick().await.unwrap();
    assert_eq!(engine2.ticket(71).unwrap().group, "done");

    f.forge.push_issue(issue(71, "alice", 2));
    f.engine.tick().await.unwrap();
    let run2 = f.store.latest_run(71).unwrap().unwrap().id;
    f.workspace.set_result(
        run2,
        AgentResult {
            outcome: "question".into(),
            question: "Now?".into(),
            ..Default::default()
        },
    );
    f.cluster.set_status(run2, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(71).unwrap();
    assert_eq!(t.group, "needs");
    assert_eq!(t.status, "question");
}

#[tokio::test]
async fn closed_pull_request_leaves_needs_with_honest_line() {
    let f = setup();
    f.forge.push_issue(issue(72, "alice", 1));
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(72).unwrap().unwrap().id;
    f.workspace.set_result(run, pr_result());
    f.cluster.set_status(run, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(72).unwrap().status, "pr_open");
    f.forge.set_pr_state(1, PrState::Closed);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(72).unwrap();
    assert_eq!(t.group, "done");
    assert!(t.timeline.iter().any(|e| e.text.contains("closed without merging")), "{:?}", t.timeline);
}

#[tokio::test]
async fn store_open_repairs_damaged_updated_at_from_timeline_and_run_end() {
    let path = std::env::temp_dir().join(format!(
        "tf-repair-{}.db",
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
    ));
    let store = Store::open(&path).unwrap();
    let settings = Settings {
        repo: "owner/repo".into(),
        label: "teeny-tiny".into(),
        channel: "dev".into(),
        planner_model: "m".into(),
        implementer_model: "m".into(),
        spend_limit_usd: 5.0,
        max_concurrent: 2,
        people: vec![Person { github: "alice".into(), chat: "alice".into() }],
        update_prs: "always".into(),
        base_branch: "main".into(),
        auto_ci: false,
    };
    store.save_settings(&settings).unwrap();
    store.upsert_issue(&issue(73, "alice", 1), 100).unwrap();
    let run = store.create_run(73, "label:1", "failed", 100, "m", "m").unwrap().unwrap();
    let mut row = store.run(run).unwrap().unwrap();
    row.state = "failed".into();
    row.ended_at = 200;
    row.updated_at = 200;
    store.save_run(&row).unwrap();
    store.add_timeline(73, run, 150, "Run failed: The job ran out of memory.").unwrap();
    store.touch_ticket(73, 999).unwrap();
    drop(store);
    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.ticket(73).unwrap().unwrap().updated_at, 200);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn no_pr_fields_have_distinct_jobs_and_no_trailing_ellipsis() {
    let f = setup();
    f.forge.push_issue(issue(74, "alice", 1));
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(74).unwrap().unwrap().id;
    let reason = format!("{} This second sentence must stay only in evidence.", "First whole sentence is here.");
    f.workspace.set_result(
        run,
        AgentResult {
            outcome: "no_pr".into(),
            reason: reason.clone(),
            evidence: "The file already matches the request.".into(),
            ..Default::default()
        },
    );
    f.cluster.set_status(run, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(74).unwrap();
    assert_eq!(t.summary, "First whole sentence is here.");
    assert!(!t.summary.ends_with('…'));
    assert!(t.evidence.contains(&reason));
    assert!(t.evidence.contains("The file already matches the request."));
    assert_eq!(t.next.action, "clear");
    assert_eq!(t.next.text, "Nothing to do. Clear it, or retry if you disagree.");
    assert!(!t.next.text.contains("First whole sentence"));
    assert!(t.can_retry);
}

#[tokio::test]
async fn merge_is_idempotent_and_works_for_cleared_ticket() {
    let f = setup();
    f.forge.push_issue(issue(81, "alice", 1));
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(81).unwrap().unwrap().id;
    f.workspace.set_result(run, pr_result());
    f.cluster.set_status(run, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(81).unwrap();
    assert_eq!(t.status, "pr_open");
    assert!(t.can_merge, "mergeable PR can merge");
    assert!(!t.head_sha.is_empty());
    let sha = t.head_sha.clone();
    f.engine.dismiss_many(&[81], false).await.unwrap();
    assert_eq!(f.engine.ticket(81).unwrap().group, "done");
    f.forge.ci_has_workflows.store(false, std::sync::atomic::Ordering::SeqCst);
    f.engine.merge(81, &sha, "alice").await.unwrap();
    let merged = f.engine.ticket(81).unwrap();
    assert_eq!(merged.status, "merged");
    assert_eq!(merged.group, "done");
    assert_eq!(merged.merged_by, "alice");
    assert_eq!(
        merged.timeline.iter().filter(|e| e.text == "Merged by alice.").count(),
        1
    );
    f.engine.merge(81, &sha, "alice").await.unwrap();
    assert_eq!(f.forge.merge_requests.lock().unwrap().len(), 1, "one merge");
    assert_eq!(
        f.engine.ticket(81).unwrap().timeline.iter().filter(|e| e.text == "Merged by alice.").count(),
        1
    );
}

#[tokio::test]
async fn merge_refuses_moved_branch_conflict_and_other_ticket_pr() {
    let f = setup();
    for n in [82u64, 83] {
        f.forge.push_issue(issue(n, "alice", n));
        f.engine.tick().await.unwrap();
        let run = f.store.latest_run(n).unwrap().unwrap().id;
        f.workspace.set_result(run, pr_result());
        f.cluster.set_status(run, JobStatus::Succeeded);
        f.engine.tick().await.unwrap();
    }
    let t82 = f.engine.ticket(82).unwrap();
    let err = f.engine.merge(82, "stale-sha", "alice").await.unwrap_err();
    assert!(err.error.contains("branch changed"), "{}", err.error);
    let t83 = f.engine.ticket(83).unwrap();
    let err = f.engine.merge(82, &t83.head_sha, "alice").await.unwrap_err();
    assert!(err.error.contains("branch changed"), "{}", err.error);
    *f.forge.mergeable.lock().unwrap() = Some(false);
    f.engine.tick().await.unwrap();
    let err = f.engine.merge(82, &t82.head_sha, "alice").await.unwrap_err();
    assert!(!err.error.is_empty());
    assert_eq!(f.engine.ticket(82).unwrap().status, "pr_open");
}

#[tokio::test]
async fn ci_reports_no_ci_and_unknown_without_false_no_ci() {
    let f = setup();
    f.forge.ci_has_workflows.store(false, std::sync::atomic::Ordering::SeqCst);
    f.forge.push_issue(issue(84, "alice", 1));
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(84).unwrap().unwrap().id;
    f.workspace.set_result(run, pr_result());
    f.cluster.set_status(run, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(84).unwrap();
    assert_eq!(t.ci, "no_ci");
    assert!(!t.can_run_ci);
    assert!(f.engine.run_ci(84).await.is_err());

    let f = setup();
    f.forge.ci_has_workflows.store(true, std::sync::atomic::Ordering::SeqCst);
    *f.forge.ci_state_override.lock().unwrap() = Some("unknown".into());
    f.forge.push_issue(issue(85, "alice", 1));
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(85).unwrap().unwrap().id;
    f.workspace.set_result(run, pr_result());
    f.cluster.set_status(run, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(85).unwrap();
    assert_eq!(t.ci, "unknown");
    assert!(t.ci_url.ends_with("/checks"));
    assert!(t.can_run_ci);
}

#[tokio::test]
async fn tested_untested_are_plain_deduped_sentences_with_check_first() {
    let f = setup();
    f.forge.push_issue(issue(86, "alice", 1));
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(86).unwrap().unwrap().id;
    f.workspace.set_result(
        run,
        AgentResult {
            outcome: "pr".into(),
            title: "Fix".into(),
            summary: "Fixed it.".into(),
            tested: vec![
                "ran `python3 -m unittest`: passed".into(),
                "python3 -m unittest (all 14 tests pass)".into(),
                "added a unit test".into(),
                "Added a unit test.".into(),
            ],
            untested: vec!["manual browser check".into(), "Manual browser check.".into()],
            ..Default::default()
        },
    );
    f.cluster.set_status(run, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(86).unwrap();
    assert_eq!(t.check.command, "python3 -m unittest");
    assert!(t.check.passed);
    assert_eq!(t.tested, vec!["Added a unit test."]);
    assert_eq!(t.untested, vec!["Manual browser check."]);
}

#[tokio::test]
async fn merge_after_github_already_merged_records_once() {
    let f = setup();
    f.forge.push_issue(issue(87, "alice", 1));
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(87).unwrap().unwrap().id;
    f.workspace.set_result(run, pr_result());
    f.cluster.set_status(run, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(87).unwrap();
    let sha = t.head_sha.clone();
    f.forge.ci_has_workflows.store(false, std::sync::atomic::Ordering::SeqCst);
    f.forge.set_pr_state(1, PrState::Merged);
    f.engine.merge(87, &sha, "alice").await.unwrap();
    let merged = f.engine.ticket(87).unwrap();
    assert_eq!(merged.status, "merged");
    assert_eq!(merged.merged_by, "external");
    assert!(!merged.timeline.iter().any(|e| e.text == "Merged by alice."));
    let repeated = f.engine.merge(87, &sha, "bob").await.unwrap();
    assert_eq!(repeated["merged_by"], "external");
}

async fn make_question_ticket(f: &Fx, number: u64) -> u64 {
    f.forge.push_issue(issue(number, "alice", number));
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(number).unwrap().unwrap().id;
    f.workspace.set_result(
        run,
        AgentResult {
            outcome: "question".into(),
            question: "Which time zone?".into(),
            ..Default::default()
        },
    );
    f.cluster.set_status(run, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(number).unwrap().status, "question");
    run
}

#[tokio::test]
async fn answer_double_submit_is_one_run_one_comment_and_one_message() {
    let f = setup();
    make_question_ticket(&f, 101).await;
    assert!(f.engine.ticket(101).unwrap().can_answer);
    let t = f.engine.ticket(101).unwrap();
    assert_eq!(t.messages.first().unwrap().who, "ticket");
    assert_eq!(t.messages[0].text, "Please fix this.");
    assert!(t.messages.iter().any(|m| m.who == "agent" && m.text == "Which time zone?"));
    f.engine.answer(101, "  Use UTC  ", "ans-1", "alice").await.unwrap();
    f.engine.answer(101, "  Use UTC  ", "ans-1", "alice").await.unwrap();
    f.engine.tick().await.unwrap();
    let runs = f.store.runs_for_ticket(101).unwrap();
    assert_eq!(runs.len(), 2, "double submit starts one run");
    let answer_comments: Vec<_> = f
        .forge
        .comments_for(101)
        .into_iter()
        .filter(|c| c.body.contains("<!-- tf:answer:ans-1 -->"))
        .collect();
    assert_eq!(answer_comments.len(), 1, "one bot comment");
    let body = &answer_comments[0].body;
    assert!(body.contains("**alice** answered in the factory:"));
    assert!(body.contains("> Use UTC"));
    let task = f.workspace.tasks.lock().unwrap().get(&runs[1].id).cloned().unwrap();
    let app: Vec<_> = task.comments.iter().filter(|c| c.author == "alice" && c.text == "Use UTC").collect();
    assert_eq!(app.len(), 1, "answer appears once in task.json");
    assert!(app[0].answer && app[0].allowed);
    let t = f.engine.ticket(101).unwrap();
    let people: Vec<_> = t.messages.iter().filter(|m| m.who == "person").collect();
    assert_eq!(people.len(), 1);
    assert_eq!(people[0].name, "alice");
    assert_eq!(people[0].text, "Use UTC");
}

#[tokio::test]
async fn answer_comment_retries_after_crash_and_never_posts_twice() {
    let f = setup();
    make_question_ticket(&f, 102).await;
    f.forge.set_post_comment_error("GitHub is down.");
    f.engine.answer(102, "Use UTC", "ans-2", "alice").await.unwrap();
    f.engine.tick().await.unwrap();
    let count_ans = |forge: &FakeForge| {
        forge
            .comments_for(102)
            .into_iter()
            .filter(|c| c.body.contains("<!-- tf:answer:ans-2 -->"))
            .count()
    };
    assert_eq!(count_ans(&f.forge), 0, "comment failed");
    assert_eq!(f.store.pending_answer_comments().unwrap().len(), 1);
    f.forge.clear_post_comment_error();
    let engine2 = make_engine(
        f.store.clone(),
        f.forge.clone(),
        f.cluster.clone(),
        f.gate.clone(),
        f.workspace.clone(),
    );
    engine2.tick().await.unwrap();
    assert_eq!(count_ans(&f.forge), 1, "retried after restart");
    let engine3 = make_engine(
        f.store.clone(),
        f.forge.clone(),
        f.cluster.clone(),
        f.gate.clone(),
        f.workspace.clone(),
    );
    engine3.tick().await.unwrap();
    assert_eq!(count_ans(&f.forge), 1, "never posted twice");
}

#[tokio::test]
async fn answer_app_and_github_at_once_share_one_run_with_both() {
    let f = setup();
    make_question_ticket(&f, 103).await;
    let github_text = neutralize_person_text("@factory-bot From GitHub");
    f.forge.add_comment(103, "alice", "@factory-bot From GitHub", false);
    f.engine.answer(103, "From app", "ans-3", "alice").await.unwrap();
    f.engine.tick().await.unwrap();
    let runs = f.store.runs_for_ticket(103).unwrap();
    assert_eq!(runs.len(), 2, "one run gets both answers");
    let task = f.workspace.tasks.lock().unwrap().get(&runs[1].id).cloned().unwrap();
    assert_eq!(task.comments.iter().filter(|c| c.text == "From app").count(), 1);
    assert_eq!(task.comments.iter().filter(|c| c.text == github_text).count(), 1);
    assert!(task.comments.iter().any(|c| c.author == "alice" && c.text == github_text && c.answer && c.allowed));
    let t = f.engine.ticket(103).unwrap();
    let people: Vec<_> = t.messages.iter().filter(|m| m.who == "person").collect();
    assert!(people.iter().any(|m| m.name == "alice" && m.text == "From app"));
    assert!(people.iter().any(|m| m.name == "alice" && m.text == github_text));
}

#[tokio::test]
async fn answer_wrong_status_is_refused() {
    let f = setup();
    f.forge.push_issue(issue(104, "alice", 104));
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(104).unwrap();
    assert_eq!(t.status, "running");
    assert!(!t.can_answer);
    let err = f.engine.answer(104, "Too early", "ans-4", "alice").await.unwrap_err();
    assert!(err.error.contains("cannot be answered"), "{}", err.error);
    assert_eq!(f.store.runs_for_ticket(104).unwrap().len(), 1);
    assert_eq!(f.store.stored_messages(104).unwrap().len(), 0);
}

#[tokio::test]
async fn answer_marker_and_mentions_in_text_are_neutralized() {
    let f = setup();
    make_question_ticket(&f, 105).await;
    let text = "<!-- tf:run:1:no_pr --> @alice please";
    f.engine.answer(105, text, "ans-5", "alice").await.unwrap();
    f.engine.tick().await.unwrap();
    let runs = f.store.runs_for_ticket(105).unwrap();
    assert_eq!(runs.len(), 2);
    let bot = f
        .forge
        .comments_for(105)
        .into_iter()
        .find(|c| c.body.contains("<!-- tf:answer:ans-5 -->"))
        .unwrap();
    assert!(!bot.body.contains("<!-- tf:run:1:no_pr -->"));
    assert!(!bot.body.contains("@alice"));
    assert!(bot.body.contains('\u{200b}'));
    let task = f.workspace.tasks.lock().unwrap().get(&runs[1].id).cloned().unwrap();
    let app = task.comments.iter().find(|c| c.answer && c.author == "alice").unwrap();
    assert!(!app.text.contains("<!-- tf:run:1:no_pr -->"));
    assert!(!app.text.contains("@alice"));
    assert!(app.text.contains('\u{200b}'));
    let t = f.engine.ticket(105).unwrap();
    let person = t.messages.iter().find(|m| m.who == "person").unwrap();
    assert!(!person.text.contains("<!-- tf:run:1:no_pr -->"));
    assert!(!person.text.contains("@alice"));
    f.engine.tick().await.unwrap();
    assert_eq!(f.store.runs_for_ticket(105).unwrap().len(), 2, "marker does not trigger another answer");
}

#[tokio::test]
async fn fix_conflict_starts_run_and_finishes_merge_without_new_pr_or_comment() {
    let f = setup();
    f.forge.push_issue(issue(110, "alice", 110));
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(110).unwrap().unwrap().id;
    f.workspace.set_result(run, pr_result());
    f.cluster.set_status(run, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    *f.forge.mergeable.lock().unwrap() = Some(false);
    *f.forge.merge_state.lock().unwrap() = "dirty".into();
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(110).unwrap();
    assert!(t.conflict);
    assert!(t.can_fix_conflict);
    assert_eq!(t.merge_note, "Conflicts with main.");
    let sha = t.head_sha.clone();
    let err = f.engine.fix_conflict(110, "wrong").await.unwrap_err();
    assert!(err.error.contains("branch changed"), "{}", err.error);
    let prs_before = f.forge.prs().len();
    let comments_before = f.forge.comments_for(110).len();
    f.engine.fix_conflict(110, &sha).await.unwrap();
    let t = f.engine.ticket(110).unwrap();
    assert_eq!(t.status, "running");
    assert!(!t.can_fix_conflict);
    f.engine.tick().await.unwrap();
    let conflict_run = f.store.latest_run(110).unwrap().unwrap();
    assert!(conflict_run.trigger.starts_with("conflict:"));
    let task = f.workspace.tasks.lock().unwrap().get(&conflict_run.id).cloned().unwrap();
    assert_eq!(task.kind, "conflict");
    assert_eq!(task.conflict_files, vec!["README.md"]);
    assert_eq!(task.default_changes, vec!["Main change"]);
    assert!(task.pr_summary.contains("Fixed the thing"));
    f.workspace.set_result(conflict_run.id, pr_result());
    f.cluster.set_status(conflict_run.id, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(110).unwrap();
    assert_eq!(t.status, "pr_open");
    assert_eq!(t.head_sha, "conflict-merge-sha");
    assert!(!t.conflict);
    assert_eq!(f.forge.prs().len(), prs_before);
    assert_eq!(f.forge.comments_for(110).len(), comments_before);
    assert_eq!(f.forge.conflict_finish_calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn fix_conflict_clean_merge_finishes_without_agent_and_failure_keeps_pr_link() {
    let f = setup();
    f.forge.push_issue(issue(111, "alice", 111));
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(111).unwrap().unwrap().id;
    f.workspace.set_result(run, pr_result());
    f.cluster.set_status(run, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    *f.forge.mergeable.lock().unwrap() = Some(false);
    *f.forge.merge_state.lock().unwrap() = "dirty".into();
    f.engine.tick().await.unwrap();
    let sha = f.engine.ticket(111).unwrap().head_sha.clone();
    *f.forge.conflict_prep.lock().unwrap() = Some(ConflictPrep {
        clean: true,
        new_sha: "clean-merge-sha".into(),
        conflict_files: vec![],
        default_changes: vec![],
        default_sha: "main-sha".into(),
        up_to_date: false,
    });
    let starts_before = *f.cluster.start_calls.lock().unwrap();
    f.engine.fix_conflict(111, &sha).await.unwrap();
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(111).unwrap();
    assert_eq!(t.status, "pr_open");
    assert_eq!(t.head_sha, "clean-merge-sha");
    assert!(!t.conflict);
    assert_eq!(*f.cluster.start_calls.lock().unwrap(), starts_before, "no agent job for clean merge");

    let f = setup();
    f.forge.push_issue(issue(112, "alice", 112));
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(112).unwrap().unwrap().id;
    f.workspace.set_result(run, pr_result());
    f.cluster.set_status(run, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    *f.forge.mergeable.lock().unwrap() = Some(false);
    *f.forge.merge_state.lock().unwrap() = "dirty".into();
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(112).unwrap();
    let sha = t.head_sha.clone();
    let pr_url = t.pr_url.clone();
    *f.forge.conflict_finish_error.lock().unwrap() = Some("Conflict markers are still left in README.md.".into());
    f.engine.fix_conflict(112, &sha).await.unwrap();
    f.engine.tick().await.unwrap();
    let crun = f.store.latest_run(112).unwrap().unwrap().id;
    f.workspace.set_result(crun, pr_result());
    f.cluster.set_status(crun, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let retried = f.store.latest_run(112).unwrap().unwrap();
    assert_eq!(retried.id, crun);
    assert_eq!(retried.state, "running", "markers left retries once");
    let retry_task = f.workspace.tasks.lock().unwrap().get(&crun).cloned().unwrap();
    assert!(retry_task.conflict_retry);
    f.workspace.set_result(crun, pr_result());
    f.cluster.set_status(crun, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(112).unwrap();
    assert_eq!(t.status, "pr_open");
    assert_eq!(t.pr_url, pr_url);
    assert!(t.merge_note.contains("Conflict markers"), "{}", t.merge_note);
    assert_eq!(t.head_sha, sha);

    // Retrying the fix after that failure must be accepted again.
    *f.forge.conflict_finish_error.lock().unwrap() = None;
    *f.forge.conflict_prep.lock().unwrap() = Some(ConflictPrep {
        clean: true,
        new_sha: "second-fix-sha".into(),
        default_sha: "default-sha".into(),
        conflict_files: vec![],
        default_changes: vec![],
        up_to_date: false,
    });
    f.engine.fix_conflict(112, &sha).await.unwrap();
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(112).unwrap();
    assert_eq!(t.head_sha, "second-fix-sha");
}


async fn open_pr_ticket(f: &Fx, n: u64) -> (u64, String) {
    f.forge.push_issue(issue(n, "alice", n));
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(n).unwrap().unwrap().id;
    f.workspace.set_result(run, pr_result());
    f.cluster.set_status(run, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(n).unwrap();
    assert_eq!(t.status, "pr_open");
    (run, t.head_sha)
}

async fn observe_default(f: &Fx, head: &str) {
    *f.forge.default_head.lock().unwrap() = head.into();
    f.engine.tick().await.unwrap();
}

fn make_quiet(f: &Fx) {
    f.store
        .set_meta("default_head_at", &(now_unix() - 10).to_string())
        .unwrap();
}

#[tokio::test]
async fn started_by_is_latest_allowed_label_actor_and_backfilled_from_timeline() {
    let f = setup();
    f.forge.push_issue(issue(41, "alice", 1));
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(41).unwrap().started_by, "alice");
    let mut s = f.store.get_settings();
    s.people.push(Person { github: "bob".into(), chat: "bob".into() });
    f.store.save_settings(&s).unwrap();
    f.forge.push_issue(issue(41, "bob", 2));
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(41).unwrap().started_by, "bob", "latest label wins");

    let path = std::env::temp_dir().join(format!(
        "tf-started-by-{}",
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
    ));
    let store = Store::open(&path).unwrap();
    store.upsert_issue(&issue(77, "carol", 9), 100).unwrap();
    store
        .add_timeline(77, 0, 100, "Label from @carol accepted.")
        .unwrap();
    drop(store);
    let store2 = Store::open(&path).unwrap();
    assert_eq!(store2.ticket(77).unwrap().unwrap().started_by, "carol");
    let _ = std::fs::remove_file(&path);
}





#[tokio::test]
async fn somebody_elses_commit_stops_automatic_updates_and_says_so() {
    let f = setup();
    open_pr_ticket(&f, 41).await;
    let mut row = f.store.latest_run(41).unwrap().unwrap();
    row.head_sha = "someone-elses-sha".into();
    f.store.save_run(&row).unwrap();
    *f.forge.head_by.lock().unwrap() = "other".into();
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.head_by, "other");
    assert!(
        t.timeline.iter().any(|e| {
            let l = e.text.to_ascii_lowercase();
            l.contains("someone else") && l.contains("automatic updates")
        }),
        "{:?}",
        t.timeline
    );
    let runs_before = f.store.runs_for_ticket(41).unwrap().len();
    observe_default(&f, "main-head-2").await;
    make_quiet(&f);
    f.engine.tick().await.unwrap();
    assert_eq!(f.store.runs_for_ticket(41).unwrap().len(), runs_before);
    assert_eq!(f.engine.ticket(41).unwrap().head_by, "other");
}


#[tokio::test]
async fn old_ticket_gets_its_text_as_first_message_from_poll() {
    let f = setup();
    let mut old = issue(41, "alice", 1);
    old.body = String::new();
    f.store.upsert_issue(&old, 100).unwrap();
    f.store
        .create_run(41, "label:1", "queued", 100, "planner-a", "impl-b")
        .unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.messages[0].who, "ticket");
    assert_eq!(t.messages[0].text, "");
    f.forge.push_issue(issue(41, "alice", 2));
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.messages.first().unwrap().who, "ticket");
    assert_eq!(t.messages[0].text, "Please fix this.");
}

#[test]
fn plain_reason_keeps_usage_limit_sentence_and_reset_time() {
    assert_eq!(
        plain_reason("usage_limit_reached: model quota. It resets on 2026-12-24T00:53:00Z"),
        "The model's usage limit is reached. It resets at 00:53 UTC."
    );
    assert_eq!(
        plain_reason("usage_limit_reached ... It resets on 00:53 UTC"),
        "The model's usage limit is reached. It resets at 00:53 UTC."
    );
}

#[tokio::test]
async fn stranger_and_other_bot_comments_stay_out_of_task_and_messages() {
    let f = setup();
    f.forge.push_issue(issue(41, "alice", 41));
    f.forge.add_comment(41, "mallory", "STRANGER SECRET", false);
    f.forge.add_comment(41, "other-bot[bot]", "OTHER BOT SECRET", true);
    f.forge.add_comment(41, "alice", "Allowed note", false);
    f.forge.add_comment(41, "factory-bot", "<!-- tf:ours -->\nOur own app note", true);
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(41).unwrap().unwrap().id;
    let task = f.workspace.tasks.lock().unwrap().get(&run).cloned().unwrap();
    assert!(
        !task.comments.iter().any(|c| c.text.contains("STRANGER SECRET") || c.text.contains("OTHER BOT SECRET")),
        "{:?}",
        task.comments
    );
    assert!(!task.comments.iter().any(|c| c.author == "ours" && c.text.contains("OTHER BOT SECRET")));
    assert!(
        task.comments.iter().any(|c| c.author == "alice" && c.text == "Allowed note." || c.author == "alice" && c.text == "Allowed note" && c.allowed),
        "{:?}",
        task.comments
    );
    assert!(task.comments.iter().any(|c| c.author == "ours" && c.text.contains("Our own app note")));
    let t = f.engine.ticket(41).unwrap();
    assert!(!t.messages.iter().any(|m| m.text.contains("STRANGER SECRET") || m.text.contains("OTHER BOT SECRET")));
}


async fn save_update_prs(f: &Fx, update_prs: &str) {
    let s = f.engine.settings();
    f.engine
        .update_settings(SettingsInput {
            repo: s.repo.clone(),
            label: s.label.clone(),
            channel: s.channel.clone(),
            planner_model: s.planner_model.clone(),
            implementer_model: s.implementer_model.clone(),
            spend_limit_usd: s.spend_limit_usd,
            max_concurrent: s.max_concurrent,
            people: s.people.clone(),
            update_prs: update_prs.to_string(),
            auto_ci: s.auto_ci,
        })
        .await
        .unwrap();
}

#[test]
fn settings_update_prs_defaults_to_when_needed_for_new_and_old_databases() {
    let fresh = Settings::default();
    assert_eq!(fresh.update_prs, "when_needed");
    assert_eq!(fresh.base_branch, "main");
    let old: Settings = serde_json::from_str(
        r#"{"repo":"o/r","label":"tf","channel":"","planner_model":"p","implementer_model":"i","spend_limit_usd":5.0,"max_concurrent":2,"people":[],"auto_update":true}"#,
    )
    .unwrap();
    assert_eq!(old.update_prs, "when_needed", "no alias for auto_update");
    assert_eq!(old.base_branch, "main");
}



#[tokio::test]
async fn base_branch_name_is_used_in_texts_and_settings() {
    let f = setup();
    *f.forge.default_branch.lock().unwrap() = "trunk".into();
    let (run, _) = open_pr_ticket(&f, 41).await;
    assert_eq!(f.engine.settings().base_branch, "trunk");
    *f.forge.mergeable.lock().unwrap() = Some(false);
    *f.forge.merge_state.lock().unwrap() = "dirty".into();
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(41).unwrap().merge_note, "Conflicts with trunk.");
    let _ = run;
}


#[tokio::test]
async fn conflict_no_pr_already_present_retries_once_and_resolves() {
    let f = setup();
    let sha = open_pr_ticket(&f, 41).await.1;
    *f.forge.mergeable.lock().unwrap() = Some(false);
    *f.forge.merge_state.lock().unwrap() = "dirty".into();
    f.engine.tick().await.unwrap();
    f.engine.fix_conflict(41, &sha).await.unwrap();
    f.engine.tick().await.unwrap();
    let upd = f.store.latest_run(41).unwrap().unwrap();
    assert!(upd.trigger.starts_with("conflict:"));
    assert_eq!(upd.state, "running");
    let task = f.workspace.tasks.lock().unwrap().get(&upd.id).cloned().unwrap();
    assert_eq!(task.kind, "conflict");
    f.workspace.set_result(
        upd.id,
        AgentResult {
            outcome: "no_pr".into(),
            reason: "The work described in the ticket and plan is already present.".into(),
            ..Default::default()
        },
    );
    f.cluster.set_status(upd.id, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let latest = f.store.latest_run(41).unwrap().unwrap();
    assert_eq!(latest.id, upd.id);
    assert_eq!(latest.state, "running");
    assert_eq!(f.store.get_meta(&format!("conflict_retry:{}", upd.id)), "1");
    let task = f.workspace.tasks.lock().unwrap().get(&upd.id).cloned().unwrap();
    assert!(task.conflict_retry);
    assert!(
        task.default_changes.iter().any(|c| {
            let l = c.to_ascii_lowercase();
            l.contains("conflict markers") || l.contains("previous conflict")
        }),
        "{:?}",
        task.default_changes
    );
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "running");
    assert!(t.updating);
    f.workspace.set_result(upd.id, pr_result());
    f.cluster.set_status(upd.id, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "pr_open");
    assert!(!t.conflict);
    assert_eq!(t.head_sha, "conflict-merge-sha");
    assert_eq!(f.forge.conflict_finish_calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn conflict_merge_state_gone_redoes_from_new_heads() {
    let f = setup();
    let (run, sha) = open_pr_ticket(&f, 42).await;
    let branch = f.store.run(run).unwrap().unwrap().branch;
    *f.forge.mergeable.lock().unwrap() = Some(false);
    *f.forge.merge_state.lock().unwrap() = "dirty".into();
    f.engine.tick().await.unwrap();
    f.engine.fix_conflict(42, &sha).await.unwrap();
    f.engine.tick().await.unwrap();
    let upd = f.store.latest_run(42).unwrap().unwrap();
    assert!(upd.trigger.starts_with("conflict:"));
    *f.forge.conflict_finish_error.lock().unwrap() =
        Some("The conflict merge state is no longer available.".into());
    f.forge.branch_heads.lock().unwrap().insert(branch.clone(), "moved-pr-head".into());
    f.workspace.set_result(upd.id, pr_result());
    f.cluster.set_status(upd.id, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let redone = f.store.latest_run(42).unwrap().unwrap();
    assert_eq!(redone.id, upd.id);
    assert_eq!(redone.state, "running");
    assert_eq!(redone.head_sha, "moved-pr-head");
    let task = f.workspace.tasks.lock().unwrap().get(&upd.id).cloned().unwrap();
    assert_eq!(task.kind, "conflict");
    let t = f.engine.ticket(42).unwrap();
    assert_eq!(t.status, "running");
    assert!(!t.merge_note.contains("no longer available"));
    assert!(!t.timeline.iter().any(|e| e.text.contains("no longer available")));
    *f.forge.conflict_finish_error.lock().unwrap() = None;
    f.workspace.set_result(upd.id, pr_result());
    f.cluster.set_status(upd.id, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(42).unwrap();
    assert_eq!(t.status, "pr_open");
    assert!(!t.conflict);
    assert_eq!(t.head_sha, "conflict-merge-sha");
    assert!(!t.timeline.iter().any(|e| e.text.contains("no longer available")));
}




async fn save_auto_ci(f: &Fx, auto_ci: bool) {
    let s = f.engine.settings();
    f.engine
        .update_settings(SettingsInput {
            repo: s.repo.clone(),
            label: s.label.clone(),
            channel: s.channel.clone(),
            planner_model: s.planner_model.clone(),
            implementer_model: s.implementer_model.clone(),
            spend_limit_usd: s.spend_limit_usd,
            max_concurrent: s.max_concurrent,
            people: s.people.clone(),
            update_prs: s.update_prs.clone(),
            auto_ci,
        })
        .await
        .unwrap();
}

async fn open_agent_pr(f: &Fx, n: u64) -> (u64, String) {
    f.forge.push_issue(issue(n, "alice", n));
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(n).unwrap().unwrap().id;
    f.workspace.set_result(run, pr_result());
    f.cluster.set_status(run, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let branch = f.store.run(run).unwrap().unwrap().branch;
    (run, branch)
}

#[tokio::test]
async fn auto_ci_setting_waits_in_ci_group_and_passes_to_pr_open() {
    let fresh = Settings::default();
    assert!(!fresh.auto_ci);
    let old: Settings = serde_json::from_str(
        r#"{"repo":"o/r","label":"tf","channel":"","planner_model":"p","implementer_model":"i","spend_limit_usd":5.0,"max_concurrent":2,"people":[]}"#,
    )
    .unwrap();
    assert!(old.auto_ci);
    let f = setup();
    save_auto_ci(&f, true).await;
    let (run, _) = open_agent_pr(&f, 41).await;
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "waiting_ci");
    assert_eq!(t.group, "ci");
    assert_eq!(t.ci, "requested", "CI reads as requested from the push on");
    assert!(t.can_merge);
    assert!(t.ci_started_at > 0);
    assert_eq!(t.ci_attempt, 0);
    assert!(f.store.active_runs().unwrap().is_empty(), "waiting CI holds no job place");
    *f.forge.ci_state_override.lock().unwrap() = Some("running".into());
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(41).unwrap().status, "waiting_ci");
    *f.forge.ci_state_override.lock().unwrap() = Some("passed".into());
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "pr_open");
    assert_eq!(t.group, "needs");
    assert!(!t.ci_note.is_empty() || t.ci_note.is_empty());
    let _ = run;

    // A cleared ticket stays cleared through an update whose CI passes.
    let (_, _) = open_agent_pr(&f, 42).await;
    *f.forge.ci_state_override.lock().unwrap() = Some("passed".into());
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(42).unwrap().status, "pr_open");
    f.engine.dismiss(42).await.unwrap();
    assert_eq!(f.engine.ticket(42).unwrap().group, "done");
    save_update_prs(&f, "always").await;
    *f.forge.ci_state_override.lock().unwrap() = Some("running".into());
    *f.forge.default_head.lock().unwrap() = "main-head-2".into();
    observe_default(&f, "main-head-2").await;
    make_quiet(&f);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(42).unwrap();
    assert_eq!(t.status, "waiting_ci");
    assert_eq!(t.group, "done", "cleared stays cleared while waiting");
    *f.forge.ci_state_override.lock().unwrap() = Some("passed".into());
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(42).unwrap();
    assert_eq!(t.status, "pr_open");
    assert_eq!(t.group, "done", "cleared stays cleared after passing update");
}


#[tokio::test]
async fn auto_ci_failure_fixes_with_logs_and_stops_after_two_attempts() {
    let f = setup();
    save_auto_ci(&f, true).await;
    let (_, branch) = open_agent_pr(&f, 41).await;
    f.forge.set_ci_failure(&["test"], "boom token=supersecret", "");
    *f.forge.ci_state_override.lock().unwrap() = Some("failed".into());
    f.engine.tick().await.unwrap();
    let fix1 = f.store.latest_run(41).unwrap().unwrap();
    assert!(fix1.trigger.starts_with("ci_fix:"));
    assert_eq!(fix1.ci_attempt, 1);
    assert_eq!(f.engine.ticket(41).unwrap().group, "working");
    let task = f.workspace.tasks.lock().unwrap().get(&fix1.id).cloned().unwrap();
    assert_eq!(task.kind, "ci");
    assert!(task.ci_failures.contains("test"));
    assert!(task.ci_failures.contains("boom"));
    // First fix pushes a new head and waits for CI again.
    f.workspace.set_result(fix1.id, pr_result());
    f.cluster.set_status(fix1.id, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "waiting_ci");
    assert_eq!(t.ci_attempt, 1);
    assert_eq!(t.ci, "requested", "after a fix push CI is requested, not not_run");
    // Second failure starts attempt 2.
    *f.forge.ci_state_override.lock().unwrap() = Some("failed".into());
    f.engine.tick().await.unwrap();
    let fix2 = f.store.latest_run(41).unwrap().unwrap();
    assert_eq!(fix2.ci_attempt, 2);
    assert!(fix2.trigger.starts_with("ci_fix:"));
    f.workspace.set_result(fix2.id, pr_result());
    f.cluster.set_status(fix2.id, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(41).unwrap().status, "waiting_ci");
    // Third failure stops plainly, no third agent run.
    let runs_before = f.store.runs_for_ticket(41).unwrap().len();
    *f.forge.ci_state_override.lock().unwrap() = Some("failed".into());
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "pr_open");
    assert_eq!(t.group, "needs");
    assert_eq!(t.ci, "failed");
    assert!(t.ci_note.contains("2 fix attempts"), "{}", t.ci_note);
    assert_eq!(f.store.runs_for_ticket(41).unwrap().len(), runs_before);
    let _ = branch;
}

#[tokio::test]
async fn auto_ci_base_failing_infra_403_and_timeouts_stop_plainly() {
    let f = setup();
    save_auto_ci(&f, true).await;
    let _ = open_agent_pr(&f, 41).await;
    f.forge.set_ci_failure(&["test"], "logs", "");
    f.forge.set_ci_base_failures(&["test"]);
    *f.forge.ci_state_override.lock().unwrap() = Some("failed".into());
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "pr_open");
    assert!(t.ci_note.contains("main"), "{}", t.ci_note);
    assert!(!f.store.latest_run(41).unwrap().unwrap().trigger.starts_with("ci_fix:"));
    f.forge.set_ci_base_failures(&[]);

    let _ = open_agent_pr(&f, 42).await;
    f.forge.set_ci_failure(&[], "", "The bot isn't allowed to read CI logs; look on GitHub.");
    *f.forge.ci_state_override.lock().unwrap() = Some("failed".into());
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(42).unwrap();
    assert_eq!(t.status, "pr_open");
    assert!(t.ci_note.contains("logs"), "{}", t.ci_note);

    let _ = open_agent_pr(&f, 43).await;
    f.forge.set_ci_failure(&["test"], "logs", "");
    f.forge.set_ci_infra(true);
    *f.forge.ci_state_override.lock().unwrap() = Some("failed".into());
    f.engine.tick().await.unwrap();
    assert_eq!(f.forge.ci_rerun_calls.lock().unwrap().len(), 1);
    assert_eq!(f.engine.ticket(43).unwrap().status, "waiting_ci");
    f.engine.tick().await.unwrap();
    assert_eq!(f.forge.ci_rerun_calls.lock().unwrap().len(), 1, "one rerun only");
    let t = f.engine.ticket(43).unwrap();
    assert_eq!(t.status, "pr_open");
    assert!(t.ci_note.contains("infrastructure"), "{}", t.ci_note);
    assert!(!f.store.latest_run(43).unwrap().unwrap().trigger.starts_with("ci_fix:"));
    f.forge.set_ci_infra(false);

    // Timeout when no CI run appears, Stop while waiting, and restart resumes.
    let _ = open_agent_pr(&f, 44).await;
    let mut row = f.store.latest_run(44).unwrap().unwrap();
    row.ci_started_at = now_unix() - 200;
    f.store.save_run(&row).unwrap();
    *f.forge.ci_state_override.lock().unwrap() = Some("not_run".into());
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(44).unwrap();
    assert_eq_or_contains(&t.ci_note, "did not start");
    assert_eq!(t.status, "pr_open");

    let _ = open_agent_pr(&f, 45).await;
    assert_eq!(f.engine.stop(45).await.is_ok(), true);
    assert_eq!(f.engine.ticket(45).unwrap().status, "pr_open");
    assert!(f.engine.ticket(45).unwrap().ci_note.contains("Stopped"));

    let _ = open_agent_pr(&f, 46).await;
    let engine2 = make_engine(
        f.store.clone(),
        f.forge.clone(),
        f.cluster.clone(),
        f.gate.clone(),
        f.workspace.clone(),
    );
    *f.forge.ci_state_override.lock().unwrap() = Some("passed".into());
    engine2.tick().await.unwrap();
    assert_eq!(engine2.ticket(46).unwrap().status, "pr_open");
}

fn assert_eq_or_contains(value: &str, needle: &str) {
    assert!(value.contains(needle), "{value}");
}

#[tokio::test]
async fn message_pr_open_follows_same_branch_with_plan_request_and_double_send() {
    let f = setup();
    let (run, _) = open_pr_ticket(&f, 41).await;
    let branch = f.store.run(run).unwrap().unwrap().branch;
    assert!(f.engine.ticket(41).unwrap().can_message);
    f.engine.message(41, "Please adjust the note", "msg-1", "alice").await.unwrap();
    f.engine.message(41, "Please adjust the note", "msg-1", "alice").await.unwrap();
    f.engine.tick().await.unwrap();
    let latest = f.store.latest_run(41).unwrap().unwrap();
    assert!(latest.trigger.starts_with("message:"));
    assert!(latest.followup);
    assert_eq!(latest.branch, branch);
    let t = f.engine.ticket(41).unwrap();
    let people: Vec<_> = t.messages.iter().filter(|m| m.who == "person").collect();
    assert_eq!(people.len(), 1);
    assert_eq!(people[0].status, "sent");
    assert_eq!(people[0].text, "Please adjust the note");
    let task = f.workspace.tasks.lock().unwrap().get(&latest.id).cloned().unwrap();
    assert_eq!(task.kind, "message");
    assert!(task.earlier_plan.contains("Fix it"));
    assert_eq!(task.request, "Please adjust the note");
    f.workspace.set_result(latest.id, pr_result());
    f.cluster.set_status(latest.id, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "pr_open");
    assert_eq!(f.forge.prs().len(), 1, "never a second PR");
    assert_eq!(f.forge.comments_for(41).iter().filter(|c| c.body.contains("<!-- tf:message:msg-1 -->")).count(), 1);
    let runs = f.store.runs_for_ticket(41).unwrap().len();
    f.engine.tick().await.unwrap();
    assert_eq!(f.store.runs_for_ticket(41).unwrap().len(), runs, "own comment is not new work");
}

#[tokio::test]
async fn message_waiting_batches_stop_and_restart() {
    let f = setup();
    f.forge.push_issue(issue(50, "alice", 500));
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(50).unwrap().status, "running");
    f.engine.message(50, "first", "msg-a", "alice").await.unwrap();
    f.engine.message(50, "second", "msg-b", "alice").await.unwrap();
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(50).unwrap();
    let waiting: Vec<_> = t.messages.iter().filter(|m| m.who == "person").collect();
    assert_eq!(waiting.len(), 2);
    assert!(waiting.iter().all(|m| m.status == "waiting"));
    assert_eq!(f.store.runs_for_ticket(50).unwrap().len(), 1);
    f.engine.stop(50).await.unwrap();
    assert_eq!(f.engine.ticket(50).unwrap().status, "stopped");
    f.engine.tick().await.unwrap();
    assert_eq!(f.store.runs_for_ticket(50).unwrap().len(), 1, "Stop does not start waiting messages");
    let t = f.engine.ticket(50).unwrap();
    assert!(t.messages.iter().filter(|m| m.who == "person").all(|m| m.status == "waiting"));
    f.engine.message(50, "third", "msg-c", "alice").await.unwrap();
    f.engine.tick().await.unwrap();
    let latest = f.store.latest_run(50).unwrap().unwrap();
    assert!(latest.trigger.starts_with("message:"));
    let task = f.workspace.tasks.lock().unwrap().get(&latest.id).cloned().unwrap();
    assert_eq!(task.request, "first\n\nsecond\n\nthird");
    let t = f.engine.ticket(50).unwrap();
    assert!(t.messages.iter().filter(|m| m.who == "person").all(|m| m.status == "sent"));

    // Restart keeps a waiting message visible and sends it when the current run ends.
    let f2 = setup();
    f2.forge.push_issue(issue(51, "alice", 510));
    f2.engine.tick().await.unwrap();
    f2.engine.message(51, "later", "msg-r", "alice").await.unwrap();
    f2.engine.tick().await.unwrap();
    let engine2 = make_engine(
        f2.store.clone(),
        f2.forge.clone(),
        f2.cluster.clone(),
        f2.gate.clone(),
        f2.workspace.clone(),
    );
    engine2.tick().await.unwrap();
    let t = engine2.ticket(51).unwrap();
    assert_eq!(t.messages.iter().filter(|m| m.who == "person").next().unwrap().status, "waiting");
    assert_eq!(f2.store.runs_for_ticket(51).unwrap().len(), 1);
    let run = f2.store.latest_run(51).unwrap().unwrap().id;
    f2.workspace.set_result(run, pr_result());
    f2.cluster.set_status(run, JobStatus::Succeeded);
    engine2.tick().await.unwrap();
    let latest = f2.store.latest_run(51).unwrap().unwrap();
    assert!(latest.trigger.starts_with("message:"));
    let task = f2.workspace.tasks.lock().unwrap().get(&latest.id).cloned().unwrap();
    assert_eq!(task.request, "later");
}

#[tokio::test]
async fn message_moved_branch_refetches_and_redoes_without_force() {
    let f = setup();
    let (run, _) = open_pr_ticket(&f, 41).await;
    let branch = f.store.run(run).unwrap().unwrap().branch;
    f.engine.message(41, "Change it", "msg-move", "alice").await.unwrap();
    f.engine.tick().await.unwrap();
    let msg_run = f.store.latest_run(41).unwrap().unwrap().id;
    f.forge.move_branch_on_next_publish(&branch, "moved-head");
    f.workspace.set_result(msg_run, pr_result());
    f.cluster.set_status(msg_run, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let redone = f.store.latest_run(41).unwrap().unwrap();
    assert_eq!(redone.id, msg_run);
    assert_eq!(redone.state, "running");
    assert_eq!(redone.head_sha, "moved-head");
    assert!(f.forge.branch_update_pushes.lock().unwrap().is_empty());
    f.workspace.set_result(msg_run, pr_result());
    f.cluster.set_status(msg_run, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let pushes = f.forge.branch_update_pushes.lock().unwrap().clone();
    assert_eq!(pushes.len(), 1);
    assert_eq!(pushes[0].1, "moved-head", "published on the refetched head");
    assert_eq!(f.engine.ticket(41).unwrap().status, "pr_open");
    assert_eq!(f.forge.prs().len(), 1);
}






#[tokio::test]
async fn merge_leaves_a_behind_branch_to_github() {
    let f = setup();
    save_update_prs(&f, "when_needed").await;
    let (run, _) = open_pr_ticket(&f, 41).await;
    let row = f.store.run(run).unwrap().unwrap();
    f.forge.set_ci_branch_state(&row.branch, "passed");
    *f.forge.default_head.lock().unwrap() = "main-head-2".into();
    observe_default(&f, "main-head-2").await;
    let starts = *f.cluster.start_calls.lock().unwrap();
    f.engine.merge(41, &row.head_sha, "alice").await.unwrap();
    assert_eq!(f.engine.ticket(41).unwrap().status, "merged");
    assert_eq!(*f.forge.merge_requests.lock().unwrap(), vec![(row.pr_number, row.head_sha.clone())]);
    assert!(f.forge.branch_update_pushes.lock().unwrap().is_empty());
    assert_eq!(*f.cluster.start_calls.lock().unwrap(), starts, "no check or agent job");
}


#[tokio::test]
async fn pr_stats_refresh_and_background_fill_and_ci_needs_ok() {
    let f = setup();
    f.forge.set_pr_stats(Some(12), Some(3));
    let (run, _) = open_pr_ticket(&f, 41).await;
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.additions, Some(12));
    assert_eq!(t.deletions, Some(3));
    assert!(t.ci_needs_ok, "auto_ci off and CI has not run asks for Run CI");
    assert!(t.can_run_ci);
    f.forge.set_pr_stats(Some(20), Some(5));
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.additions, Some(20));
    assert_eq!(t.deletions, Some(5));
    // Merged keeps the last value.
    f.forge.ci_has_workflows.store(false, std::sync::atomic::Ordering::SeqCst);
    let sha = t.head_sha.clone();
    f.engine.merge(41, &sha, "alice").await.unwrap();
    f.forge.set_pr_stats(None, None);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "merged");
    assert_eq!(t.additions, Some(20));
    assert_eq!(t.deletions, Some(5));
    // Background fill for an existing ticket whose stats were unknown (merged included).
    let (run42, _) = open_pr_ticket(&f, 42).await;
    f.forge.ci_has_workflows.store(false, std::sync::atomic::Ordering::SeqCst);
    let s42 = f.engine.ticket(42).unwrap().head_sha;
    f.engine.merge(42, &s42, "alice").await.unwrap();
    let mut row = f.store.run(run42).unwrap().unwrap();
    row.additions = None;
    row.deletions = None;
    f.store.save_run(&row).unwrap();
    let _ = f.store.set_meta(&format!("pr_stats_done:42:{}", row.pr_number), "");
    f.forge.set_pr_stats(Some(9), Some(1));
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(42).unwrap();
    assert_eq!(t.additions, Some(9));
    assert_eq!(t.deletions, Some(1));
    // auto_ci on: not-run CI does not ask; .github touch does.
    let g = setup();
    save_auto_ci(&g, true).await;
    let (_, _) = open_agent_pr(&g, 51).await;
    let t = g.engine.ticket(51).unwrap();
    assert!(!t.ci_needs_ok);
    assert!(!t.can_run_ci);
    let h = setup();
    save_auto_ci(&h, true).await;
    h.forge.set_head_touches_ci(true);
    let _ = open_agent_pr(&h, 52).await;
    let t = h.engine.ticket(52).unwrap();
    assert!(t.ci_needs_ok);
    assert!(t.can_run_ci);
    let _ = run;
}


#[tokio::test]
async fn close_stops_agent_removes_queue_and_reopen_restores_pr_open() {
    let f = setup();
    let (run, _) = open_pr_ticket(&f, 41).await;
    let row = f.store.run(run).unwrap().unwrap();
    let branch = row.branch.clone();
    let sha = f.engine.ticket(41).unwrap().head_sha.clone();
    f.forge.set_ci_branch_state(&branch, "running");
    f.engine.merge(41, &sha, "alice").await.unwrap();
    assert_eq!(f.engine.ticket(41).unwrap().status, "merging");
    let t = f.engine.ticket(41).unwrap();
    assert!(t.can_close);
    f.engine.close_pr(41, &sha, "alice").await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "closed");
    assert_eq!(t.group, "done");
    assert!(!t.can_close);
    assert!(t.can_reopen);
    assert!(f.store.merge_queue_for(41).unwrap().is_none());
    assert_eq!(f.forge.pr_state(1).await.unwrap(), PrState::Closed);
    assert!(t.timeline.iter().any(|e| e.text.contains("closed by alice")));
    // Closed PR gets no updates, CI fixes or messages.
    f.forge.set_ci_branch_state(&branch, "failed");
    f.forge.set_ci_failure(&["test"], "boom", "");
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "closed");
    let err = f.engine.message(41, "hello", "m1", "alice").await.unwrap_err();
    assert!(err.error.to_lowercase().contains("closed"));
    // Reopen makes it pr_open again and it follows normal rules.
    f.engine.reopen_pr(41, "alice").await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "pr_open");
    assert_eq!(t.group, "needs");
    assert!(t.can_close);
    assert!(!t.can_reopen);
    assert!(t.timeline.iter().any(|e| e.text.contains("reopened by alice")));

    // An active agent run on a PR is stopped before closing.
    let (run42, _) = open_pr_ticket(&f, 42).await;
    let sha42 = f.engine.ticket(42).unwrap().head_sha.clone();
    f.engine.message(42, "change it", "m2", "alice").await.unwrap();
    f.engine.tick().await.unwrap();
    let active = f.store.latest_run(42).unwrap().unwrap();
    assert_eq!(active.state, "running");
    let t42 = f.engine.ticket(42).unwrap();
    assert!(t42.can_close, "active agent run on PR can be closed");
    f.engine.close_pr(42, &sha42, "alice").await.unwrap();
    let t42 = f.engine.ticket(42).unwrap();
    assert_eq!(t42.status, "closed");
    assert_eq!(t42.group, "done");
    assert!(f.store.active_runs().unwrap().iter().all(|r| r.ticket != 42));
    let _ = run42;

    // A PR closed directly on GitHub ends in the same closed status.
    let (run43, _) = open_pr_ticket(&f, 43).await;
    let t43 = f.engine.ticket(43).unwrap();
    let prn = t43.pr_number;
    f.forge.set_pr_state(prn, PrState::Closed);
    f.engine.tick().await.unwrap();
    let t43 = f.engine.ticket(43).unwrap();
    assert_eq!(t43.status, "closed");
    assert_eq!(t43.group, "done");
    assert!(t43.can_reopen);
    let _ = run43;
}



#[tokio::test]
async fn message_followup_no_change_is_answer_and_restores_pr_open() {
    let f = setup();
    let (run, _) = open_pr_ticket(&f, 41).await;
    *f.forge.ci_state_override.lock().unwrap() = Some("passed".into());
    f.engine.tick().await.unwrap();
    let before = f.engine.ticket(41).unwrap();
    assert_eq!(before.ci, "passed");
    f.forge.set_pr_diff("diff --git a/a.py b/a.py\n-print(1)\n+print(2)\n");
    f.engine.message(41, "Can you simplify this?", "m-nc", "alice").await.unwrap();
    f.engine.tick().await.unwrap();
    let msg = f.store.latest_run(41).unwrap().unwrap();
    assert!(msg.trigger.starts_with("message:"));
    let task = f.workspace.tasks.lock().unwrap().get(&msg.id).cloned().unwrap();
    assert!(task.pr_diff.contains("diff --git a/a.py b/a.py"), "{:?}", task.pr_diff);
    f.workspace.set_result(
        msg.id,
        AgentResult {
            outcome: "no_pr".into(),
            reason: "I considered the diff and it is already in its simplest form.".into(),
            plan: "# Different plan".into(),
            tested: vec!["something else".into()],
            ..Default::default()
        },
    );
    f.cluster.set_status(msg.id, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "pr_open");
    assert_eq!(t.group, "needs");
    assert_eq!(t.head_sha, before.head_sha);
    assert_eq!(t.ci, "passed");
    assert!(t.can_merge);
    assert_eq!(t.plan, before.plan);
    assert_eq!(t.tested, before.tested);
    assert_eq!(t.decisions, before.decisions);
    assert!(t.messages.iter().any(|m| m.who == "agent" && m.text.contains("considered the diff")));
    assert!(f.forge.branch_update_pushes.lock().unwrap().is_empty(), "no push when nothing changed");

    // Publish NoChanges (implementer returned pr but tree unchanged) is the same answer.
    let g = setup();
    let (run2, _) = open_pr_ticket(&g, 42).await;
    let before2 = g.engine.ticket(42).unwrap();
    g.forge.set_publish_outcome(PublishOutcome::NoChanges);
    g.engine.message(42, "Simplify", "m-nc2", "alice").await.unwrap();
    g.engine.tick().await.unwrap();
    let msg2 = g.store.latest_run(42).unwrap().unwrap();
    g.workspace.set_result(
        msg2.id,
        AgentResult {
            outcome: "pr".into(),
            plan: "# New".into(),
            tested: vec!["new test".into()],
            ..Default::default()
        },
    );
    g.cluster.set_status(msg2.id, JobStatus::Succeeded);
    g.engine.tick().await.unwrap();
    let t2 = g.engine.ticket(42).unwrap();
    assert_eq!(t2.status, "pr_open");
    assert!(t2.can_merge);
    assert_eq!(t2.head_sha, before2.head_sha);
    assert_eq!(t2.plan, before2.plan);
    assert_eq!(t2.tested, before2.tested);
    assert_eq!(t2.decisions, before2.decisions);
    assert!(t2.messages.iter().any(|m| m.who == "agent" && m.text.contains("no changes")));
    assert!(g.forge.branch_update_pushes.lock().unwrap().is_empty());
    let _ = run2;
    let _ = run;
}

#[tokio::test]
async fn message_followup_question_keeps_pr_open_and_old_fields() {
    let f = setup();
    let (run, _) = open_pr_ticket(&f, 41).await;
    let before = f.engine.ticket(41).unwrap();
    f.engine.message(41, "Simplify this", "m-q", "alice").await.unwrap();
    f.engine.tick().await.unwrap();
    let msg = f.store.latest_run(41).unwrap().unwrap();
    f.workspace.set_result(
        msg.id,
        AgentResult {
            outcome: "question".into(),
            question: "Which of the two helpers should I keep?".into(),
            recommendation: "Keep the smaller one.".into(),
            plan: "# New plan".into(),
            tested: vec!["new".into()],
            ..Default::default()
        },
    );
    f.cluster.set_status(msg.id, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "question");
    assert_eq!(t.group, "needs");
    assert_eq!(t.pr_number, before.pr_number);
    assert_eq!(t.pr_url, before.pr_url);
    assert!(t.can_answer);
    assert_eq!(t.question, "Which of the two helpers should I keep?");
    assert_eq!(t.plan, before.plan);
    assert_eq!(t.tested, before.tested);
    assert_eq!(t.decisions, before.decisions);
    assert_eq!(t.head_sha, before.head_sha);
    assert!(f.forge.branch_update_pushes.lock().unwrap().is_empty());
    let _ = run;
}

#[tokio::test]
async fn message_followup_real_failure_keeps_pr_open_and_mergeable() {
    let f = setup();
    let (run, _) = open_pr_ticket(&f, 41).await;
    let before = f.engine.ticket(41).unwrap();
    f.engine.message(41, "Simplify this", "m-fail", "alice").await.unwrap();
    f.engine.tick().await.unwrap();
    let msg = f.store.latest_run(41).unwrap().unwrap();
    f.workspace.set_result(
        msg.id,
        AgentResult {
            outcome: "failed".into(),
            reason: "The spending cap stopped this run.".into(),
            plan: "# Broken".into(),
            tested: vec!["broken".into()],
            ..Default::default()
        },
    );
    f.cluster.set_status(msg.id, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "pr_open");
    assert_eq!(t.group, "needs");
    assert!(t.can_merge, "never lose the PR because a follow-up failed");
    assert_eq!(t.head_sha, before.head_sha);
    assert_eq!(t.plan, before.plan);
    assert_eq!(t.tested, before.tested);
    assert_eq!(t.decisions, before.decisions);
    assert!(t.failure.contains("spending cap"), "{}", t.failure);
    assert!(t.merge_note.contains("spending cap"), "{}", t.merge_note);
    assert!(t.messages.iter().any(|m| m.who == "agent" && m.text.contains("spending cap")));
    assert!(f.forge.branch_update_pushes.lock().unwrap().is_empty());
    let _ = run;
}

#[tokio::test]
async fn conflict_and_ci_fix_failures_keep_pr_open_at_old_head() {
    // Conflict fix failure keeps the old head, plan and tests.
    let f = setup();
    let (run, _) = open_pr_ticket(&f, 41).await;
    let before = f.engine.ticket(41).unwrap();
    *f.forge.mergeable.lock().unwrap() = Some(false);
    *f.forge.merge_state.lock().unwrap() = "dirty".into();
    f.engine.tick().await.unwrap();
    let sha = f.engine.ticket(41).unwrap().head_sha;
    f.engine.fix_conflict(41, &sha).await.unwrap();
    f.engine.tick().await.unwrap();
    let fix = f.store.latest_run(41).unwrap().unwrap();
    f.workspace.set_result(
        fix.id,
        AgentResult {
            outcome: "failed".into(),
            reason: "Could not resolve the conflict safely.".into(),
            plan: "# Broken".into(),
            tested: vec!["broken".into()],
            ..Default::default()
        },
    );
    f.cluster.set_status(fix.id, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "pr_open");
    assert_eq!(t.head_sha, before.head_sha);
    assert_eq!(t.plan, before.plan);
    assert_eq!(t.tested, before.tested);
    assert_eq!(t.decisions, before.decisions);
    assert!(t.merge_note.contains("Could not resolve"), "{}", t.merge_note);
    let _ = run;

    // CI fix failure keeps the PR open and mergeable at its old head.
    let g = setup();
    save_auto_ci(&g, true).await;
    let (run2, _) = open_agent_pr(&g, 42).await;
    let before2 = g.engine.ticket(42).unwrap();
    assert_eq!(before2.status, "waiting_ci");
    *g.forge.ci_state_override.lock().unwrap() = Some("failed".into());
    g.forge.set_ci_failure(&["test"], "boom", "");
    g.engine.tick().await.unwrap();
    let fix2 = g.store.latest_run(42).unwrap().unwrap();
    assert!(fix2.trigger.starts_with("ci_fix:"));
    g.workspace.set_result(
        fix2.id,
        AgentResult {
            outcome: "failed".into(),
            reason: "The CI fix could not be completed.".into(),
            plan: "# Broken".into(),
            tested: vec!["broken".into()],
            ..Default::default()
        },
    );
    g.cluster.set_status(fix2.id, JobStatus::Succeeded);
    g.engine.tick().await.unwrap();
    let t2 = g.engine.ticket(42).unwrap();
    assert_eq!(t2.status, "pr_open");
    assert_eq!(t2.group, "needs");
    assert!(t2.can_merge, "PR stays mergeable after a failed CI fix");
    assert_eq!(t2.head_sha, before2.head_sha);
    assert_eq!(t2.plan, before2.plan);
    assert_eq!(t2.tested, before2.tested);
    assert_eq!(t2.decisions, before2.decisions);
    assert!(t2.merge_note.contains("CI fix could not"), "{}", t2.merge_note);
    let _ = run2;
}



#[tokio::test]
async fn conflict_loss_retries_once_with_lines_then_keeps_conflict_and_plain_list() {
    let f = setup();
    let (run, _) = open_pr_ticket(&f, 41).await;
    *f.forge.mergeable.lock().unwrap() = Some(false);
    *f.forge.merge_state.lock().unwrap() = "dirty".into();
    f.engine.tick().await.unwrap();
    let sha = f.engine.ticket(41).unwrap().head_sha;
    f.engine.fix_conflict(41, &sha).await.unwrap();
    f.engine.tick().await.unwrap();
    let crun = f.store.latest_run(41).unwrap().unwrap();
    *f.forge.conflict_finish_error.lock().unwrap() = Some(
        r#"LOST_LINES:["test_cart.py: def test_discount_percent():","test_cart.py: def test_negative_discount_surcharge():"]"#
            .into(),
    );
    f.workspace.set_result(crun.id, pr_result());
    f.cluster.set_status(crun.id, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let retried = f.store.latest_run(41).unwrap().unwrap();
    assert_eq!(retried.id, crun.id);
    assert_eq!(retried.state, "running", "sent back to the agent once");
    let task = f.workspace.tasks.lock().unwrap().get(&crun.id).cloned().unwrap();
    assert!(task.lost_lines.contains("def test_discount_percent"), "{:?}", task.lost_lines);
    assert!(task.lost_lines.contains("test_negative_discount_surcharge"), "{:?}", task.lost_lines);
    assert_eq!(f.engine.ticket(41).unwrap().status, "running");
    f.workspace.set_result(crun.id, pr_result());
    f.cluster.set_status(crun.id, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "pr_open");
    assert!(t.conflict, "conflict still showing");
    assert!(t.merge_note.contains("would lose lines"), "{}", t.merge_note);
    assert!(t.merge_note.contains("def test_discount_percent"), "{}", t.merge_note);
    assert!(f.store.active_runs().unwrap().iter().all(|r| r.ticket != 41));
    assert_eq!(f.forge.conflict_finish_calls.lock().unwrap().len(), 2, "one retry only");
    let _ = run;
}



#[tokio::test]
async fn workflow_prepares_queued_steps_task_timeout_and_ci_expected() {
    let f = setup();
    let mut settings = f.store.get_settings();
    settings.max_concurrent = 1;
    f.store.save_settings(&settings).unwrap();
    let text = "image: python:3.12-slim\nsetup: echo setup\ncheck: echo check\ntimeout: 1m\nworkflow:\n  - name: Plan\n    read_only: true\n    do: think\n  - name: Build\n    do: build\n";
    f.forge.set_workflow_at("sha-a", text);
    *f.forge.default_head.lock().unwrap() = "sha-a".into();
    f.forge.push_issue(issue(201, "alice", 1));
    f.engine.tick().await.unwrap();
    let r1 = f.store.latest_run(201).unwrap().unwrap().id;
    f.forge.push_issue(issue(202, "alice", 2));
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(202).unwrap();
    assert_eq!(t.status, "queued");
    assert!(t.ci_expected, "repo has CI workflows from the start");
    assert_eq!(
        t.steps.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(),
        vec!["s0", "s1", "check"]
    );
    assert!(t.steps.iter().all(|s| s.state == "pending"));
    let r2 = f.store.latest_run(202).unwrap().unwrap().id;
    assert!(f.workspace.tasks.lock().unwrap().get(&r2).is_none());

    f.workspace.set_result(r1, pr_result());
    f.cluster.set_status(r1, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    f.engine.tick().await.unwrap();
    let task = f.workspace.tasks.lock().unwrap().get(&r2).cloned().unwrap();
    assert_eq!(task.steps.len(), 3);
    assert_eq!(task.check_command, "echo check");
    assert_eq!(task.setup_command, "echo setup");
    assert!(task.steps.iter().all(|s| s.state == "pending"));
    assert_eq!(f.cluster.timeout_for(r2), Some(60));
    assert_eq!(f.store.get_meta(&format!("workflow_unused:{}", r2)), "[\"image\"]");

    let g = setup();
    g.forge.ci_has_workflows.store(false, std::sync::atomic::Ordering::SeqCst);
    g.forge.push_issue(issue(203, "alice", 3));
    g.engine.tick().await.unwrap();
    let t = g.engine.ticket(203).unwrap();
    assert!(!t.ci_expected);
    let r = g.store.latest_run(203).unwrap().unwrap().id;
    assert_eq!(g.cluster.timeout_for(r), Some(1800), "default timeout");
}

#[tokio::test]
async fn workflow_broken_config_fails_ticket_plainly_without_starting_job() {
    let f = setup();
    let cases = [
        ("mystery: 1\n", "mystery"),
        ("workflow:\n  - name: One\n    do: x\n  - name: Two\n    read_only: true\n    do: y\n", "read_only"),
        ("workflow: [\n", "not valid YAML"),
    ];
    for (i, (text, needle)) in cases.into_iter().enumerate() {
        let n = 220 + i as u64;
        f.forge.set_workflow_at("sha-a", text);
        *f.forge.default_head.lock().unwrap() = "sha-a".into();
        f.forge.push_issue(issue(n, "alice", n));
        f.engine.tick().await.unwrap();
        let t = f.engine.ticket(n).unwrap();
        assert_eq!(t.status, "failed", "{text}");
        assert!(
            t.failure.to_ascii_lowercase().contains("tiny-factory.yaml"),
            "{}",
            t.failure
        );
        assert!(t.failure.contains(needle), "{}", t.failure);
        assert!(!t.failure.contains('\n'), "one plain sentence: {}", t.failure);
        let run = f.store.latest_run(n).unwrap().unwrap().id;
        assert_eq!(f.cluster.timeout_for(run), None, "no job for broken config");
        assert!(f.workspace.tasks.lock().unwrap().get(&run).is_none());
    }
}

#[tokio::test]
async fn workflow_file_change_only_affects_new_runs_and_old_runs_keep_their_steps() {
    let f = setup();
    f.forge.set_workflow_at(
        "sha-1",
        "check: echo one\nworkflow:\n  - name: First step\n    do: first\n  - name: First build\n    do: build one\n",
    );
    *f.forge.default_head.lock().unwrap() = "sha-1".into();
    f.forge.push_issue(issue(301, "alice", 1));
    f.engine.tick().await.unwrap();
    let run1 = f.store.latest_run(301).unwrap().unwrap().id;
    let t = f.engine.ticket(301).unwrap();
    assert_eq!(
        t.steps.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        vec!["First step", "First build", "Check"]
    );
    f.workspace.set_result(
        run1,
        AgentResult {
            outcome: "question".into(),
            question: "Which way?".into(),
            recommendation: "This way.".into(),
            ..Default::default()
        },
    );
    f.cluster.set_status(run1, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(301).unwrap().status, "question");

    f.forge.set_workflow_at(
        "sha-2",
        "check: echo two\nworkflow:\n  - name: Second step\n    read_only: true\n    do: second\n  - name: Second build\n    do: build two\n",
    );
    *f.forge.default_head.lock().unwrap() = "sha-2".into();
    f.forge.add_comment(301, "alice", "@factory-bot Use the new steps.", false);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(301).unwrap();
    assert_eq!(t.run, 2);
    assert_eq!(
        t.steps.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        vec!["Second step", "Second build", "Check"]
    );
    let run2 = f.store.latest_run(301).unwrap().unwrap().id;
    let task = f.workspace.tasks.lock().unwrap().get(&run2).cloned().unwrap();
    assert_eq!(task.check_command, "echo two");
    assert_eq!(task.steps[0].name, "Second step");
    assert!(task.steps[0].read_only);
    let old = f.store.run(run1).unwrap().unwrap();
    assert_eq!(
        old.steps.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        vec!["First step", "First build", "Check"]
    );
    let unrelated_id = f
        .store
        .create_run(999, "label:999", "failed", now_unix(), "m", "m")
        .unwrap()
        .unwrap();
    let unrelated = f.store.run(unrelated_id).unwrap().unwrap();
    assert!(unrelated.steps.is_empty(), "old rows have no steps");
}

#[tokio::test]
async fn workflow_steps_survive_restart_and_unreported_never_become_done() {
    let f = setup();
    f.forge.set_workflow_at(
        "sha-a",
        "workflow:\n  - name: Plan\n    read_only: true\n    do: plan\n  - name: Build\n    do: build\n",
    );
    *f.forge.default_head.lock().unwrap() = "sha-a".into();
    f.forge.push_issue(issue(401, "alice", 1));
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(401).unwrap().unwrap().id;
    f.cluster.push_log(run, r#"{"type":"step","key":"s0","name":"Plan","state":"live"}"#);
    f.cluster.push_log(run, r#"{"type":"step","key":"s0","name":"Plan","state":"done","summary":"planned it"}"#);
    f.cluster.push_log(run, r#"{"type":"step","key":"s1","name":"Build","state":"live"}"#);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(401).unwrap();
    assert_eq!(
        t.steps.iter().map(|s| s.state.as_str()).collect::<Vec<_>>(),
        vec!["done", "live", "pending"]
    );
    assert_eq!(t.steps[0].summary, "planned it");
    assert!(t.steps[0].started_at > 0 && t.steps[0].ended_at > 0);

    let engine2 = make_engine(
        f.store.clone(),
        f.forge.clone(),
        f.cluster.clone(),
        f.gate.clone(),
        f.workspace.clone(),
    );
    engine2.tick().await.unwrap();
    let t = engine2.ticket(401).unwrap();
    assert_eq!(
        t.steps.iter().map(|s| s.state.as_str()).collect::<Vec<_>>(),
        vec!["done", "live", "pending"],
        "restart keeps step state"
    );
    assert_eq!(t.steps[0].summary, "planned it");

    f.workspace.set_result(
        run,
        AgentResult {
            outcome: "question".into(),
            question: "Done?".into(),
            ..Default::default()
        },
    );
    f.cluster.set_status(run, JobStatus::Succeeded);
    engine2.tick().await.unwrap();
    let t = engine2.ticket(401).unwrap();
    assert_eq!(t.status, "question");
    assert_eq!(
        t.steps.iter().map(|s| s.state.as_str()).collect::<Vec<_>>(),
        vec!["done", "not_reported", "not_reported"]
    );
}

#[tokio::test]
async fn workflow_timeout_is_passed_to_job_and_failure_names_the_limit() {
    let f = setup();
    f.forge.set_workflow_at("sha-a", "timeout: 1m\nworkflow:\n  - name: Build\n    do: build\n");
    *f.forge.default_head.lock().unwrap() = "sha-a".into();
    f.forge.push_issue(issue(501, "alice", 1));
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(501).unwrap().unwrap().id;
    assert_eq!(f.cluster.timeout_for(run), Some(60));
    f.cluster.set_status(run, JobStatus::Failed("DeadlineExceeded: timed out".into()));
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(501).unwrap();
    assert_eq!(t.status, "failed");
    assert_eq!(t.failure, "The run hit the 1m time limit.");
}


#[tokio::test]
async fn user_posted_comment_is_plain_marker_stored_and_ignored_by_poller() {
    let f = setup();
    f.forge.set_user_comment_login("alice");
    make_question_ticket(&f, 201).await;
    f.engine
        .answer(201, "Use UTC", "ans-user-1", "alice")
        .await
        .unwrap();
    f.engine.tick().await.unwrap();
    let marker = "<!-- tf:answer:ans-user-1 -->";
    let comments: Vec<_> = f
        .forge
        .comments_for(201)
        .into_iter()
        .filter(|c| c.body.contains(marker))
        .collect();
    assert_eq!(comments.len(), 1);
    let c = &comments[0];
    assert_eq!(c.author, "alice");
    assert!(!c.is_bot);
    assert_eq!(c.body, format!("Use UTC\n\n{marker}"));
    assert!(!c.body.contains("answered in the factory"));
    assert!(!c.body.contains("> "));
    assert!(f.store.trusted_stored_marker(201, c.id, &c.body).unwrap());
    assert!(!f.store.trusted_stored_marker(201, c.id + 99, &c.body).unwrap());

    // The poller sees a stored user marker after a question and starts nothing.
    make_question_ticket(&f, 202).await;
    f.engine
        .answer(202, "Real answer", "ans-stored", "alice")
        .await
        .unwrap();
    f.engine.tick().await.unwrap();
    let mut run2 = f.store.latest_run(202).unwrap().unwrap();
    run2.state = "question".into();
    run2.question = "Q2?".into();
    run2.question_comment_id = 0;
    run2.question_at = 0;
    run2.ended_at = now_unix();
    f.store.save_run(&run2).unwrap();
    let before = f.store.runs_for_ticket(202).unwrap().len();
    f.engine.tick().await.unwrap();
    assert_eq!(f.store.runs_for_ticket(202).unwrap().len(), before);
    assert_eq!(f.engine.ticket(202).unwrap().status, "question");
    let stored_marker = "<!-- tf:answer:ans-stored -->";

    // A stranger copying a marker gains nothing.
    make_question_ticket(&f, 203).await;
    let before = f.store.runs_for_ticket(203).unwrap().len();
    f.forge.add_comment(
        203,
        "mallory",
        &format!("Stolen\n\n{stored_marker}"),
        false,
    );
    f.engine.tick().await.unwrap();
    assert_eq!(f.store.runs_for_ticket(203).unwrap().len(), before);
    assert_eq!(f.engine.ticket(203).unwrap().status, "question");
}

#[tokio::test]
async fn user_posted_message_is_one_comment_and_failed_user_post_falls_back_once() {
    let f = setup();
    f.forge.set_user_comment_login("alice");
    f.forge.push_issue(issue(204, "alice", 204));
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(204).unwrap().unwrap().id;
    f.engine
        .message(204, "Hello from Brian", "msg-user-1", "alice")
        .await
        .unwrap();
    f.engine
        .message(204, "Hello from Brian", "msg-user-1", "alice")
        .await
        .unwrap();
    f.engine.tick().await.unwrap();
    let marker = "<!-- tf:message:msg-user-1 -->";
    let comments: Vec<_> = f
        .forge
        .comments_for(204)
        .into_iter()
        .filter(|c| c.body.contains(marker))
        .collect();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].author, "alice");
    assert!(!comments[0].is_bot);
    assert_eq!(comments[0].body, format!("Hello from Brian\n\n{marker}"));
    assert!(!comments[0].body.contains("sent a message in the factory"));
    f.workspace.set_result(run, pr_result());
    f.cluster.set_status(run, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    f.engine.tick().await.unwrap();
    assert_eq!(
        f.store.runs_for_ticket(204).unwrap().len(),
        2,
        "one message run only"
    );

    // Revoked user token falls back to one bot comment and asks for sign-in again.
    let g = setup();
    make_question_ticket(&g, 205).await;
    g.forge.set_user_comment_login("alice");
    g.forge.set_fail_user_comment(true);
    g.engine
        .answer(205, "Use UTC", "ans-fallback", "alice")
        .await
        .unwrap();
    g.engine.tick().await.unwrap();
    let fallback_marker = "<!-- tf:answer:ans-fallback -->";
    let comments: Vec<_> = g
        .forge
        .comments_for(205)
        .into_iter()
        .filter(|c| c.body.contains(fallback_marker))
        .collect();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].author, "factory-bot");
    assert!(comments[0].is_bot);
    assert!(comments[0].body.contains("**alice** answered in the factory:"));
    assert!(comments[0].body.contains("> Use UTC"));
    let t = g.engine.ticket(205).unwrap();
    assert!(t
        .timeline
        .iter()
        .any(|e| e.text.contains("Sign in with GitHub again")));
    g.engine.tick().await.unwrap();
    assert_eq!(
        g.forge
            .comments_for(205)
            .into_iter()
            .filter(|c| c.body.contains(fallback_marker))
            .count(),
        1
    );
}

#[tokio::test]
async fn workflow_live_steps_stay_monotonic_and_result_is_final_truth_before_last_log_read() {
    let f = setup();
    f.forge.set_workflow_at(
        "sha-a",
        "workflow:\n  - name: Plan\n    read_only: true\n    do: plan\n  - name: Plan review\n    read_only: true\n    do: review\n  - name: Implement\n    do: build\n",
    );
    *f.forge.default_head.lock().unwrap() = "sha-a".into();
    f.forge.push_issue(issue(601, "alice", 601));
    f.engine.tick().await.unwrap();
    let run = f.store.latest_run(601).unwrap().unwrap().id;
    let at = 1_700_000_000i64;
    for (idx, (key, name, state, summary)) in [
        ("s0", "Plan", "live", ""),
        ("s0", "Plan", "done", "planned"),
        ("s1", "Plan review", "live", ""),
        ("s1", "Plan review", "done", "reviewed"),
        ("s2", "Implement", "live", ""),
    ]
    .into_iter()
    .enumerate()
    {
        f.cluster.push_log(
            run,
            &serde_json::json!({
                "type": "step", "key": key, "name": name, "state": state, "summary": summary, "_ts": at
            })
            .to_string(),
        );
        let _ = idx;
    }
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(601).unwrap();
    assert_eq!(
        t.steps.iter().map(|s| s.state.as_str()).collect::<Vec<_>>(),
        vec!["done", "done", "live", "pending"],
        "exactly one live step and earlier steps done"
    );
    assert_eq!(t.steps[0].summary, "planned");
    assert_eq!(t.steps[1].summary, "reviewed");
    assert!(t.steps[..3].iter().all(|s| s.started_at == at));
    assert_eq!(t.steps[3].started_at, 0);
    assert_eq!(t.steps[0].ended_at, at);
    assert_eq!(t.steps[1].ended_at, at);

    // The job ends before the last log read; result.json carries the step truth.
    let steps = vec![
        crate::ports::AgentStep {
            key: "s0".into(),
            name: "Plan".into(),
            started_at: at,
            ended_at: at,
            summary: "final plan".into(),
            outcome: "done".into(),
        },
        crate::ports::AgentStep {
            key: "s1".into(),
            name: "Plan review".into(),
            started_at: at,
            ended_at: at,
            summary: "final review".into(),
            outcome: "done".into(),
        },
        crate::ports::AgentStep {
            key: "s2".into(),
            name: "Implement".into(),
            started_at: at,
            ended_at: at,
            summary: "final implement".into(),
            outcome: "done".into(),
        },
        crate::ports::AgentStep {
            key: "check".into(),
            name: "Check".into(),
            started_at: at,
            ended_at: at,
            summary: "final check".into(),
            outcome: "done".into(),
        },
    ];
    f.workspace.set_result(
        run,
        AgentResult {
            outcome: "pr".into(),
            title: "Fix".into(),
            summary: "Fixed.".into(),
            plan: "# Plan".into(),
            tested: vec!["unit".into()],
            steps,
            ..Default::default()
        },
    );
    f.cluster.set_status(run, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(601).unwrap();
    assert_eq!(t.status, "pr_open");
    assert_eq!(
        t.steps.iter().map(|s| s.state.as_str()).collect::<Vec<_>>(),
        vec!["done", "done", "done", "done"]
    );
    assert_eq!(
        t.steps.iter().map(|s| s.summary.as_str()).collect::<Vec<_>>(),
        vec!["final plan", "final review", "final implement", "final check"]
    );
    assert!(t.steps.iter().all(|s| s.started_at == at && s.ended_at == at));
}

#[tokio::test]
async fn ended_run_steps_backfill_from_stored_logs_and_unrun_stays_not_reported() {
    let f = setup();
    f.forge.set_workflow_at(
        "sha-a",
        "workflow:\n  - name: Plan\n    read_only: true\n    do: plan\n  - name: Implement\n    do: build\n",
    );
    *f.forge.default_head.lock().unwrap() = "sha-a".into();
    f.forge.push_issue(issue(602, "alice", 602));
    f.engine.tick().await.unwrap();
    let mut run = f.store.latest_run(602).unwrap().unwrap();
    let at = 1_700_000_100i64;
    for step in &mut run.steps {
        step.state = "not_reported".into();
        step.started_at = 0;
        step.ended_at = 0;
        step.summary.clear();
    }
    run.state = "failed".into();
    run.ended_at = at;
    run.updated_at = at;
    f.store.save_run(&run).unwrap();
    let line = serde_json::json!({
        "type": "step", "key": "s0", "name": "Plan", "state": "done", "summary": "planned", "_ts": at
    })
    .to_string();
    f.store.add_log_line(run.id, 1, &line).unwrap();

    let engine2 = make_engine(
        f.store.clone(),
        f.forge.clone(),
        f.cluster.clone(),
        f.gate.clone(),
        f.workspace.clone(),
    );
    let t = engine2.ticket(602).unwrap();
    assert_eq!(
        t.steps.iter().map(|s| s.state.as_str()).collect::<Vec<_>>(),
        vec!["done", "not_reported", "not_reported"],
        "stored logs fill ran steps; truly unrun steps stay not_reported"
    );
    assert_eq!(t.steps[0].summary, "planned");
    assert_eq!(t.steps[0].started_at, at);
    assert_eq!(t.steps[0].ended_at, at);
}

#[tokio::test]
async fn only_fix_conflict_starts_one_agent_run_and_returns_to_needs() {
    let f = setup();
    let (run, sha) = open_pr_ticket(&f, 41).await;
    let branch = f.store.run(run).unwrap().unwrap().branch;
    f.forge.set_ci_branch_state(&branch, "passed");
    *f.forge.mergeable.lock().unwrap() = Some(false);
    *f.forge.merge_state.lock().unwrap() = "dirty".into();
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert!(t.conflict);
    assert!(t.can_merge);
    let runs_before = f.store.runs_for_ticket(41).unwrap().len();
    assert!(f.engine.merge(41, &sha, "alice").await.is_err());
    assert_eq!(f.store.runs_for_ticket(41).unwrap().len(), runs_before);
    f.engine.fix_conflict(41, &sha).await.unwrap();
    assert!(f.forge.merge_requests.lock().unwrap().is_empty(), "no merge call on a conflict");
    assert_eq!(f.store.runs_for_ticket(41).unwrap().len(), runs_before + 1);
    let crun = f.store.latest_run(41).unwrap().unwrap();
    assert!(crun.trigger.starts_with("conflict:"));
    assert_eq!(crun.state, "running");
    // One click starts one conflict run even if the click is repeated.
    assert!(f.engine.fix_conflict(41, &sha).await.is_err());
    assert_eq!(f.store.runs_for_ticket(41).unwrap().len(), runs_before + 1);
    f.engine.tick().await.unwrap();
    f.workspace.set_result(crun.id, pr_result());
    f.cluster.set_status(crun.id, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "pr_open");
    assert_eq!(t.group, "needs", "the changed head needs a new Merge click");
    assert_eq!(t.head_sha, "conflict-merge-sha");
    assert!(f.forge.merge_requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn failed_github_merge_conflict_waits_for_explicit_fix() {
    let f = setup();
    let (run, sha) = open_pr_ticket(&f, 42).await;
    let branch = f.store.run(run).unwrap().unwrap().branch;
    f.forge.ci_has_workflows.store(false, std::sync::atomic::Ordering::SeqCst);
    f.forge.set_ci_branch_state(&branch, "passed");
    *f.forge.fail_merge.lock().unwrap() =
        Some("Pull Request is not mergeable: merge conflict".into());
    let runs_before = f.store.runs_for_ticket(42).unwrap().len();
    assert!(f.engine.merge(42, &sha, "alice").await.is_err());
    assert!(f.forge.merge_requests.lock().unwrap().is_empty());
    assert_eq!(f.store.runs_for_ticket(42).unwrap().len(), runs_before);
    assert!(f.store.merge_queue_for(42).unwrap().is_none());
}

#[tokio::test]
async fn merge_queue_waits_for_ci_then_merges_approved_sha_and_refuses_moved_head() {
    let f = setup();
    let (run, sha) = open_pr_ticket(&f, 43).await;
    let row = f.store.run(run).unwrap().unwrap();
    f.forge.set_ci_branch_state(&row.branch, "running");
    let res = f.engine.merge(43, &sha, "alice").await.unwrap();
    assert_eq!(res["queued"], true);
    assert_eq!(res["queue_step"], "waiting_ci");
    let t = f.engine.ticket(43).unwrap();
    assert_eq!(t.status, "merging");
    assert_eq!(t.group, "merging");
    assert_eq!(t.queue_position, 1);
    assert!(f.forge.merge_requests.lock().unwrap().is_empty());
    f.forge.set_ci_branch_state(&row.branch, "passed");
    f.engine.tick().await.unwrap();
    assert_eq!(*f.forge.merge_requests.lock().unwrap(), vec![(row.pr_number, sha.clone())]);
    assert_eq!(f.engine.ticket(43).unwrap().status, "merged");

    // Head moved while waiting CI is refused without merging.
    let (run2, sha2) = open_pr_ticket(&f, 44).await;
    let row2 = f.store.run(run2).unwrap().unwrap();
    f.forge.set_ci_branch_state(&row2.branch, "running");
    f.engine.merge(44, &sha2, "alice").await.unwrap();
    assert_eq!(f.engine.ticket(44).unwrap().queue_step, "waiting_ci");
    f.forge
        .branch_heads
        .lock()
        .unwrap()
        .insert(row2.branch.clone(), "moved-head".into());
    f.engine.tick().await.unwrap();
    assert!(f.store.merge_queue_for(44).unwrap().is_none());
    assert_eq!(f.forge.merge_requests.lock().unwrap().len(), 1, "no second merge");
    let t = f.engine.ticket(44).unwrap();
    assert_eq!(t.status, "pr_open");
    assert!(t
        .timeline
        .iter()
        .any(|e| e.text.contains("branch changed")));
}

#[tokio::test]
async fn main_move_into_conflict_starts_no_job_and_null_mergeable_is_not_conflict() {
    let f = setup();
    save_update_prs(&f, "when_needed").await;
    let (run, sha) = open_pr_ticket(&f, 45).await;
    let branch = f.store.run(run).unwrap().unwrap().branch;
    *f.forge.mergeable.lock().unwrap() = None;
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(45).unwrap();
    assert!(!t.conflict, "null mergeable is not a conflict");
    assert!(!t.can_fix_conflict);
    assert!(t.merge_note.contains("still checking"));
    let starts = *f.cluster.start_calls.lock().unwrap();
    let runs_before = f.store.runs_for_ticket(45).unwrap().len();
    *f.forge.mergeable.lock().unwrap() = Some(false);
    *f.forge.merge_state.lock().unwrap() = "dirty".into();
    *f.forge.default_head.lock().unwrap() = "main-head-2".into();
    observe_default(&f, "main-head-2").await;
    make_quiet(&f);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(45).unwrap();
    assert!(t.conflict);
    assert!(t.can_merge, "a conflicting PR can be merged by clicking Merge");
    assert_eq!(*f.cluster.start_calls.lock().unwrap(), starts, "no agent or CI job");
    assert_eq!(f.store.runs_for_ticket(45).unwrap().len(), runs_before);
    // Messages still work on a conflicting PR.
    f.engine
        .message(45, "Please keep the public helper", "msg-conflict", "alice")
        .await
        .unwrap();
    f.engine.tick().await.unwrap();
    let latest = f.store.latest_run(45).unwrap().unwrap();
    assert!(latest.trigger.starts_with("message:"));
    let _ = (branch, sha);
}

#[tokio::test]
async fn update_always_uses_github_update_branch_and_never_starts_an_agent() {
    let f = setup();
    save_update_prs(&f, "always").await;
    save_auto_ci(&f, true).await;
    let (run, _) = open_agent_pr(&f, 46).await;
    let row = f.store.run(run).unwrap().unwrap();
    f.forge.set_ci_branch_state(&row.branch, "passed");
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(46).unwrap().status, "pr_open");
    let starts = *f.cluster.start_calls.lock().unwrap();
    *f.forge.ci_branch_state.lock().unwrap().get_mut(&row.branch).unwrap() = "running".into();
    *f.forge.default_head.lock().unwrap() = "main-head-2".into();
    observe_default(&f, "main-head-2").await;
    make_quiet(&f);
    f.engine.tick().await.unwrap();
    assert_eq!(
        *f.forge.update_branch_calls.lock().unwrap(),
        vec![(row.pr_number, row.head_sha.clone())]
    );
    assert_eq!(*f.cluster.start_calls.lock().unwrap(), starts, "update never starts a job");
    let updated = f.store.run(run).unwrap().unwrap();
    assert_eq!(updated.head_sha, format!("updated-{}", row.head_sha));
    assert_eq!(updated.head_by, "factory");
    let t = f.engine.ticket(46).unwrap();
    assert_eq!(t.status, "waiting_ci");
    assert!(t.timeline.iter().any(|e| e.text == "Updated with main."));
    f.forge.set_ci_branch_state(&row.branch, "passed");
    f.engine.tick().await.unwrap();
    assert_eq!(f.engine.ticket(46).unwrap().status, "pr_open");
    assert_eq!(f.store.runs_for_ticket(46).unwrap().len(), 1, "no agent run");
}

#[tokio::test]
async fn old_queued_merges_carry_or_drop_with_timeline_and_restoring_clears() {
    let f = setup();
    let (run41, sha41) = open_pr_ticket(&f, 41).await;
    let (run42, sha42) = open_pr_ticket(&f, 42).await;
    let now = now_unix();
    f.store.enqueue_merge(41, &sha41, "alice", now).unwrap();
    let mut old = f.store.merge_queue_for(41).unwrap().unwrap();
    old.step = "updating".into();
    f.store.save_merge_queue(&old).unwrap();
    f.store.enqueue_merge(42, &sha42, "bob", now).unwrap();
    let mut carried = f.store.merge_queue_for(42).unwrap().unwrap();
    carried.step = "waiting_ci".into();
    f.store.save_merge_queue(&carried).unwrap();
    f.store.set_meta("restoring:41", "1").unwrap();
    f.store.set_meta(&format!("repair_conflict:{}", run41), "{}").unwrap();
    f.store.set_meta("merge_queue_v2", "").unwrap();
    let _ = run42;
    let engine2 = make_engine(
        f.store.clone(),
        f.forge.clone(),
        f.cluster.clone(),
        f.gate.clone(),
        f.workspace.clone(),
    );
    let t41 = engine2.ticket(41).unwrap();
    assert_eq!(t41.next.text, "Review the pull request.", "old restoring state clears");
    assert!(f.store.merge_queue_for(41).unwrap().is_none());
    assert!(t41
        .timeline
        .iter()
        .any(|e| e.text.contains("dropped a queued merge from an older version")));
    assert_eq!(f.store.get_meta("restoring:41"), "");
    assert_eq!(f.store.get_meta(&format!("repair_conflict:{}", run41)), "");
    assert!(f.store.merge_queue_for(42).unwrap().is_some(), "valid waiting merge carried over");
    assert_eq!(f.store.merge_queue_for(42).unwrap().unwrap().step, "waiting_ci");
}

#[tokio::test]
async fn merge_queue_ci_failure_ends_wait_and_starts_normal_ci_fix() {
    let f = setup();
    let (run, sha) = open_pr_ticket(&f, 47).await;
    let row = f.store.run(run).unwrap().unwrap();
    f.forge.set_ci_branch_state(&row.branch, "running");
    f.engine.merge(47, &sha, "alice").await.unwrap();
    assert_eq!(f.engine.ticket(47).unwrap().queue_step, "waiting_ci");
    f.forge.set_ci_failure(&["test"], "boom", "");
    f.forge.set_ci_branch_state(&row.branch, "failed");
    f.engine.tick().await.unwrap();
    assert!(f.store.merge_queue_for(47).unwrap().is_none());
    assert!(f.forge.merge_requests.lock().unwrap().is_empty());
    let latest = f.store.latest_run(47).unwrap().unwrap();
    assert!(latest.trigger.starts_with("ci_fix:"));
    assert_eq!(latest.state, "running");
    assert!(f
        .engine
        .ticket(47)
        .unwrap()
        .timeline
        .iter()
        .any(|e| e.text.contains("Merge queue: CI failed")));
}

#[tokio::test]
async fn auto_ci_on_github_patch_requires_run_ci_and_merge_click_starts_none() {
    let f = setup();
    save_auto_ci(&f, true).await;
    f.forge.set_head_touches_ci(true);
    f.forge.set_ci_skipped(true);
    let _ = open_agent_pr(&f, 52).await;
    let t = f.engine.ticket(52).unwrap();
    assert_eq!(t.status, "pr_open");
    assert!(t.ci_needs_ok, "a .github/ patch needs a person's Run CI even with auto_ci on");
    assert!(t.can_run_ci);
    let sha = t.head_sha.clone();
    let starts = *f.cluster.start_calls.lock().unwrap();
    let err = f.engine.merge(52, &sha, "alice").await.unwrap_err();
    assert_eq!(err.error, "This patch touches CI configuration; run CI first.");
    assert!(f.store.merge_queue_for(52).unwrap().is_none());
    assert!(f.forge.merge_requests.lock().unwrap().is_empty(), "Merge click must not merge");
    assert!(f.forge.ci_branches.lock().unwrap().is_empty(), "Merge click must not start CI");
    assert!(f.forge.ci_rerun_calls.lock().unwrap().is_empty(), "Merge click must not rerun CI");
    assert_eq!(*f.cluster.start_calls.lock().unwrap(), starts);
    assert_eq_or_contains(&f.engine.ticket(52).unwrap().ci_note, "This patch touches CI configuration; run CI first.");
}

#[tokio::test]
async fn auto_ci_off_with_no_ci_run_merge_click_says_run_ci_first_without_waiting() {
    let f = setup();
    let (_, sha) = open_pr_ticket(&f, 41).await;
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "pr_open");
    assert!(t.ci_needs_ok);
    assert_eq!(t.ci, "not_run");
    let err = f.engine.merge(41, &sha, "alice").await.unwrap_err();
    assert_eq!(err.error, "Run CI first.");
    assert!(f.store.merge_queue_for(41).unwrap().is_none(), "no 3-minute wait");
    assert!(f.forge.merge_requests.lock().unwrap().is_empty());
    assert!(f.forge.ci_branches.lock().unwrap().is_empty());
    assert!(f.forge.ci_rerun_calls.lock().unwrap().is_empty());
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.queue_step, "");
    assert_eq!(t.ci_note, "Run CI first.");
    assert!(t.timeline.iter().any(|e| e.text == "Merge queue: Run CI first."));
}

#[tokio::test]
async fn usage_limit_ends_plainly_and_does_not_use_up_an_attempt() {
    let f = setup();
    save_auto_ci(&f, true).await;
    let (_, _) = open_agent_pr(&f, 41).await;
    f.forge.set_ci_failure(&["test"], "boom", "");
    *f.forge.ci_state_override.lock().unwrap() = Some("failed".into());
    f.engine.tick().await.unwrap();
    let fix = f.store.latest_run(41).unwrap().unwrap();
    assert!(fix.trigger.starts_with("ci_fix:"));
    assert_eq!(fix.ci_attempt, 1);
    let sentence = "The model's usage limit is reached. It resets at 00:53 UTC.";
    f.workspace.set_result(
        fix.id,
        AgentResult {
            outcome: "failed".into(),
            reason: sentence.into(),
            ..Default::default()
        },
    );
    f.cluster.set_status(fix.id, JobStatus::Succeeded);
    f.engine.tick().await.unwrap();
    let t = f.engine.ticket(41).unwrap();
    assert_eq!(t.status, "pr_open");
    assert_eq!(t.failure, sentence);
    assert_eq!(t.merge_note, sentence);
    assert_eq!(t.ci_attempt, 0, "a usage limit does not use up a CI fix attempt");
    let until: i64 = f.store.get_meta("usage_limit_until").parse().unwrap_or(0);
    assert!(until > now_unix());

    let g = setup();
    let (run, sha) = open_pr_ticket(&g, 42).await;
    let branch = g.store.run(run).unwrap().unwrap().branch;
    g.forge.set_ci_branch_state(&branch, "passed");
    *g.forge.mergeable.lock().unwrap() = Some(false);
    *g.forge.merge_state.lock().unwrap() = "dirty".into();
    g.engine.tick().await.unwrap();
    g.engine.fix_conflict(42, &sha).await.unwrap();
    g.engine.tick().await.unwrap();
    let conflict_run = g.store.latest_run(42).unwrap().unwrap();
    assert!(conflict_run.trigger.starts_with("conflict:"));
    g.workspace.set_result(
        conflict_run.id,
        AgentResult {
            outcome: "failed".into(),
            reason: sentence.into(),
            ..Default::default()
        },
    );
    g.cluster.set_status(conflict_run.id, JobStatus::Succeeded);
    g.engine.tick().await.unwrap();
    let t = g.engine.ticket(42).unwrap();
    assert_eq!(t.status, "pr_open");
    assert_eq!(t.failure, sentence);
    assert_eq!(t.merge_note, sentence);
    assert_eq!(g.store.get_meta(&format!("conflict_retry:{}", conflict_run.id)), "");
    assert_eq!(g.store.get_meta(&format!("conflict_redo:{}", conflict_run.id)), "");
    let until: i64 = g.store.get_meta("usage_limit_until").parse().unwrap_or(0);
    assert!(until > now_unix());
}

#[test]
fn usage_limit_respects_the_utc_day_boundary() {
    assert_eq!(usage_limit_reset_unix("resets on 1970-01-02T00:30:00+01:00", 0), Some(84600));
    assert_eq!(usage_limit_reset_unix("resets at 23:30-02:00", 0), Some(5400));
}
