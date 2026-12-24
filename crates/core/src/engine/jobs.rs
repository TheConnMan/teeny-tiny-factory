use super::*;

impl Engine {
    pub(super) async fn prepare_queued_configs(&self, now: i64) {
        let Ok(active) = self.store.active_runs() else {
            return;
        };
        let mut config = None;
        for run in active {
            if run.state == "queued"
                && self.store.get_meta(&format!("workflow_ready:{}", run.id)) != "1"
            {
                if config.is_none() {
                    config = Some(self.batch_config().await);
                }
                // Re-read after the network call so a cancelled run stays cancelled.
                if let Ok(Some(current)) = self.store.run(run.id) {
                    if current.state == "queued" {
                        self.apply_config(current, now, config.as_ref().unwrap()).await;
                    }
                }
            }
        }
    }

    pub(super) fn start_queued(&self, settings: &Settings, now: i64) {
        let active = match self.store.active_runs() {
            Ok(r) => r,
            Err(_) => return,
        };
        let mut running = active
            .iter()
            .filter(|r| r.state == "running" || r.state == "publishing")
            .count();
        let mut free_for_agents = HARD_JOB_LIMIT.saturating_sub(running as u64);
        let max = settings.max_concurrent.max(1);
        let mut queued: Vec<RunRow> = active.into_iter().filter(|r| r.state == "queued").collect();
        queued.sort_by_key(|r| (Self::run_priority(r), r.id));
        for mut run in queued {
            if running >= max || free_for_agents == 0 {
                break;
            }
            let Ok(Some(t)) = self.store.ticket(run.ticket) else {
                continue;
            };
            if t.error_count > 0 && now < t.next_retry_at {
                continue;
            }
            if self.is_cancelled(run.id) {
                continue;
            }
            run.state = "running".into();
            run.started_at = Some(now);
            run.job_started_at = now;
            run.updated_at = now;
            if !(run.trigger.starts_with("conflict:") || run.followup)
                || run.branch.is_empty()
            {
                run.branch = format!("teeny-tiny/{}-{}", run.ticket, run.id);
            }
            let _ = self.store.save_run(&run);
            let _ = self.store.add_stage(run.id, "planning", now);
            let ordinal = self.store.runs_for_ticket(run.ticket).map(|r| r.len() as u64).unwrap_or(run.id);
            let _ = self.store.add_timeline(run.ticket, run.id, now, &format!("Run {} started.", ordinal));
            let _ = self.store.touch_ticket(run.ticket, now);
            let cap = settings.spend_limit_usd;
            let ticket = run.ticket;
            let run_id = run.id;
            self.spawn_keyed(format!("run:{run_id}"), move |e| async move {
                e.start_run_job(run_id, cap, now).await;
                e.announce(ticket);
            });
            running += 1;
            free_for_agents = free_for_agents.saturating_sub(1);
        }
    }

    pub(super) async fn start_run_job(&self, run_id: u64, cap_usd: f64, now: i64) {
        let Ok(Some(mut run)) = self.store.run(run_id) else {
            return;
        };
        if run.state != "running" || self.is_cancelled(run_id) {
            return;
        }
        if self.store.get_meta(&format!("workflow_ready:{}", run_id)) != "1" {
            let _ = self.prepare_run_config(run_id, now).await;
            let Ok(Some(fresh)) = self.store.run(run_id) else {
                return;
            };
            run = fresh;
            if run.state != "running" || self.is_cancelled(run_id) {
                return;
            }
        }
        let is_conflict = run.trigger.starts_with("conflict:");
        let mut conflict_files = Vec::new();
        let mut default_changes = Vec::new();
        if run.followup {
            let repo_dir = self.data_dir.join("runs").join(run.id.to_string()).join("repo");
            let git_dir = self.data_dir.join("git").join(run.id.to_string());
            let expected = run.head_sha.clone();
            let res = self
                .cancellable(
                    run_id,
                    self.forge
                        .checkout_branch(&run.branch, &expected, &repo_dir, &git_dir),
                )
                .await;
            match res {
                None => return,
                Some(Ok(actual)) => {
                    if !actual.is_empty() && run.head_sha != actual {
                        run.prev_head_sha = run.head_sha.clone();
                        run.head_sha = actual.clone();
                        run.updated_at = now;
                        let _ = self.store.save_run(&run);
                    }
                    let head = if actual.is_empty() { run.head_sha.clone() } else { actual };
                    if !run.base_sha.is_empty() && !head.is_empty() {
                        if let Ok(diff) = self
                            .forge
                            .branch_diff(&repo_dir, &git_dir, &run.base_sha, &head)
                            .await
                        {
                            let _ = self.store.set_meta(
                                &format!("pr_diff:{}", run.id),
                                &cap_chars(&diff, 60_000),
                            );
                        }
                    }
                }
                Some(Err(e)) => {
                    if is_conflict {
                        self.fail_conflict_run(run, &e, now).await;
                    } else {
                        self.fail_pr_followup(run, &e, now).await;
                    }
                    return;
                }
            }
        }
        if is_conflict {
            let repo_dir = self.data_dir.join("runs").join(run.id.to_string()).join("repo");
            let git_dir = self.data_dir.join("git").join(run.id.to_string());
            let sha = run.head_sha.clone();
            let auto_ci = self.store.get_settings().auto_ci;
            match self
                .forge
                .prepare_conflict_ci(&run.branch, &sha, &repo_dir, &git_dir, auto_ci)
                .await
            {
                Ok((prep, _)) if prep.clean && prep.up_to_date => {
                    let now2 = now_unix();
                    run.mergeable = Some(true);
                    run.merge_state.clear();
                    run.merge_note.clear();
                    run.failure.clear();
                    run.merged_default_sha = prep.default_sha.clone();
                    run.head_by = "factory".into();
                    run.ci_waiting = false;
                    run.ci_working = false;
                    run.ci_started_at = 0;
                    run.updated_at = now2;
                    let _ = self.store.save_run(&run);
                    self.save_ending(&mut run, "pr_open", now2).await;
                    let _ = self
                        .store
                        .set_meta(&format!("update_error:{}", run.ticket), "");
                    let _ = self.store.touch_ticket(run.ticket, now2);
                    return;
                }
                Ok((prep, ci_skipped)) if prep.clean => {
                    let now2 = now_unix();
                    run.prev_head_sha = run.head_sha.clone();
                    run.head_sha = prep.new_sha;
                    let head_meta = self.store.get_meta("default_head");
                    run.merged_default_sha = if !head_meta.is_empty() {
                        head_meta
                    } else {
                        prep.default_sha.clone()
                    };
                    run.head_by = "factory".into();
                    run.mergeable = Some(true);
                    run.merge_state.clear();
                    run.merge_note.clear();
                    run.failure.clear();
                    run.updated_at = now2;
                    let _ = self
                        .finish_pr_change(&mut run, ci_skipped, false, true, now2)
                        .await;
                    let base_branch = self.cached_base_branch();
                    let _ = self.store.add_timeline(
                        run.ticket,
                        run.id,
                        now2,
                        &format!("Merged {base_branch} into the pull request branch."),
                    );
                    let _ = self.store.touch_ticket(run.ticket, now2);
                    return;
                }
                Ok((prep, _)) => {
                    conflict_files = prep.conflict_files;
                    default_changes = prep.default_changes;
                }
                Err(e) => {
                    self.fail_conflict_run(run, &e, now).await;
                    return;
                }
            }
        }
        let since = run.created_at;
        if run.gate_token.is_empty() {
            let models = run_allowed_models(&run);
            let Some(token_res) = self
                .cancellable(run_id, self.gate.issue_with_models(run_id, cap_usd, &models))
                .await
            else {
                return;
            };
            match token_res {
                Ok(t) => {
                    run.gate_token = t;
                    run.updated_at = now;
                    let _ = self.store.save_run(&run);
                }
                Err(e) => {
                    self.handle_state_error(run, &e, now, since).await;
                    return;
                }
            }
        }
        if self.is_cancelled(run_id) {
            let _ = self.gate.revoke(run_id).await;
            return;
        }
        let Some(comments_res) = self.cancellable(run_id, self.tracker.comments(run.ticket)).await else {
            let _ = self.gate.revoke(run_id).await;
            return;
        };
        let comments = match comments_res {
            Ok(c) => c,
            Err(e) => {
                self.handle_state_error(run, &e, now, since).await;
                return;
            }
        };
        if self.is_cancelled(run_id) {
            let _ = self.gate.revoke(run_id).await;
            return;
        }
        let Ok(Some(t)) = self.store.ticket(run.ticket) else {
            return;
        };
        let settings = self.store.get_settings();
        let own_login = self.tracker.own_login().await.unwrap_or_default();
        let is_ours = |c: &Comment| -> bool {
            !own_login.is_empty() && c.author.eq_ignore_ascii_case(&own_login)
        };
        let all_runs = self.store.runs_for_ticket(run.ticket).unwrap_or_default();
        let earlier_plan = all_runs
            .iter()
            .rev()
            .filter(|r| r.id < run.id)
            .find_map(|r| {
                if r.plan.trim().is_empty() {
                    None
                } else {
                    Some(r.plan.clone())
                }
            })
            .unwrap_or_default();
        let prev = all_runs.into_iter().filter(|r| r.id < run.id).last();
        let no_pr_marker = prev
            .as_ref()
            .map(|p| format!("<!-- tf:run:{}:no_pr -->", p.id))
            .unwrap_or_default();
        let no_pr_floor = comments
            .iter()
            .filter(|c| is_ours(c) && !no_pr_marker.is_empty() && c.body.contains(&no_pr_marker))
            .map(|c| c.id)
            .max()
            .unwrap_or(0);
        let prev_state = prev.as_ref().map(|p| p.state.clone()).unwrap_or_default();
        let mut answer_comments = HashSet::new();
        for c in &comments {
            if c.is_bot || is_ours(c) || !is_allowed(&settings, &c.author) {
                continue;
            }
            if self.trusted_tf_marker(run.ticket, c, &settings, &own_login) {
                continue;
            }
            let qualifies = match prev_state.as_str() {
                "no_pr" => c.id > no_pr_floor,
                "question" => match prev.as_ref() {
                    Some(p) if p.question_comment_id > 0 => c.id > p.question_comment_id,
                    Some(p) => c.created_at > p.question_at,
                    None => false,
                },
                "failed" | "stopped" => match prev.as_ref() {
                    Some(p) if p.ended_at > 0 => c.created_at >= p.ended_at,
                    _ => false,
                },
                _ => false,
            };
            if qualifies {
                let at = if c.created_at > 0 { c.created_at } else { now };
                let safe = neutralize_person_text(c.body.trim());
                let _ = self.store.record_github_answer(run.ticket, c.id, &c.author, &safe, run.id, at);
                answer_comments.insert(c.id);
            }
        }
        let mut entries: Vec<(i64, u64, TaskComment)> = Vec::new();
        let mut order = 0u64;
        for c in comments {
            let trusted_marker = self.trusted_tf_marker(run.ticket, &c, &settings, &own_login);
            if (c.body.contains("<!-- tf:answer:") || c.body.contains("<!-- tf:message:"))
                && trusted_marker
            {
                continue;
            }
            let ours = is_ours(&c);
            let allowed = !c.is_bot && is_allowed(&settings, &c.author);
            if !allowed && !ours {
                continue;
            }
            let is_answer = allowed && !c.body.contains("<!-- tf:") && answer_comments.contains(&c.id);
            let author = if ours {
                "ours".to_string()
            } else {
                c.author.clone()
            };
            let text = if ours {
                c.body.clone()
            } else {
                neutralize_person_text(&c.body)
            };
            entries.push((
                if c.created_at > 0 { c.created_at } else { now },
                order,
                TaskComment { author, text, answer: is_answer, allowed },
            ));
            order += 1;
        }
        for (at, name, text) in self.store.app_answers(run.ticket).unwrap_or_default() {
            entries.push((
                at,
                1_000_000 + order,
                TaskComment { author: name, text, answer: true, allowed: true },
            ));
            order += 1;
        }
        entries.sort_by_key(|(at, order, _)| (*at, *order));
        let task_comments = entries.into_iter().map(|(_, _, c)| c).collect();
        let pr_summary = prev
            .as_ref()
            .map(|p| p.summary.clone())
            .unwrap_or_default();
        let conflict_retry = self
            .store
            .get_meta(&format!("conflict_retry:{}", run.id))
            == "1";
        if conflict_retry {
            let note = self
                .store
                .get_meta(&format!("conflict_retry_note:{}", run.id));
            if !note.trim().is_empty() {
                default_changes.push(format!(
                    "The previous conflict attempt did not resolve it: {}. Conflict markers are still in the working tree; resolve every conflict marker and return outcome pr.",
                    one_line(&note)
                ));
            }
        }
        let task_kind = if is_conflict {
            "conflict"
        } else if is_ci_fix_trigger(&run.trigger) {
            "ci"
        } else if run.followup || is_message_trigger(&run.trigger) {
            "message"
        } else {
            ""
        };
        let request = self
            .store
            .composer_messages_for_run(run.id)
            .unwrap_or_default()
            .join("\n\n");
        let ci_failures = self.store.get_meta(&format!("ci_failures:{}", run.id));
        let pr_diff = self.store.get_meta(&format!("pr_diff:{}", run.id));
        let lost_lines = self.store.get_meta(&format!("conflict_lost_lines:{}", run.id));
        let check_command = self.store.get_meta(&format!("workflow_check:{}", run.id));
        let setup_command = self.store.get_meta(&format!("workflow_setup:{}", run.id));
        let steps = if is_workflow_trigger(&run.trigger) && !run.followup {
            run.steps.clone()
        } else {
            Vec::new()
        };
        let task = Task {
            run: run.id,
            number: run.ticket,
            title: t.title.clone(),
            body: t.body.clone(),
            comments: task_comments,
            planner_model: run.planner_model.clone(),
            implementer_model: run.implementer_model.clone(),
            gate_url: self.gate_url.clone(),
            proxy_url: self.proxy_url.clone(),
            scripted: self.scripted,
            kind: task_kind.into(),
            conflict_files: conflict_files.clone(),
            conflicting_files: conflict_files,
            pr_summary: pr_summary.clone(),
            summary: pr_summary,
            default_changes: default_changes.clone(),
            default_branch_changes: default_changes,
            conflict_retry,
            earlier_plan,
            request,
            ci_failures,
            pr_diff,
            lost_lines,
            steps,
            check_command,
            setup_command,
        };
        let Some(write_res) = self.cancellable(run_id, self.workspace.write_task(run_id, &task, is_conflict || run.followup)).await else {
            let _ = self.gate.revoke(run_id).await;
            return;
        };
        if let Err(e) = write_res {
            self.handle_state_error(run, &e, now, since).await;
            return;
        }
        if self.is_cancelled(run_id) {
            let _ = self.gate.revoke(run_id).await;
            let _ = self.workspace.remove(run_id).await;
            return;
        }
        self.dispatch_job(run, now, 0).await;
    }

    pub(super) async fn dispatch_job(&self, run: RunRow, now: i64, losses: u32) {
        let run_id = run.id;
        let timeout_secs = self.remaining_time(&run, now);
        if timeout_secs == 0 {
            self.fail_run(run, "The run took too long and was stopped.", now).await;
            return;
        }
        // A new pod starts its logs at zero. Keep the original run's output and grant.
        let offset = self.store.max_log_index(run_id).unwrap_or(0);
        let start_res = self
            .cancellable(run_id, self.cluster.start_job(run.id, &run.gate_token, timeout_secs))
            .await;
        match start_res {
            None => {
                let _ = self.cluster.delete_job(run.id).await;
                let _ = self.gate.revoke(run_id).await;
            }
            Some(Err(e)) => self.note_ticket_error(run.ticket, &e, now),
            Some(Ok(())) => {
                if self.is_cancelled(run_id) {
                    let _ = self.cluster.delete_job(run.id).await;
                    let _ = self.gate.revoke(run_id).await;
                    return;
                }
                if self.store.set_meta(&format!("job_log_offset:{run_id}"), &offset.to_string())
                    .and_then(|_| self.store.set_meta(&format!("job_progress:{run_id}"), &now.to_string()))
                    .and_then(|_| self.store.set_meta(&format!("job_losses:{run_id}"), &losses.to_string())).is_err()
                {
                    self.note_ticket_error(run.ticket, "Could not save the job position.", now);
                    return;
                }
                self.clear_ticket_error(run.ticket, now);
            }
        }
    }

    pub(super) fn workflow_timeout(&self, id: u64) -> u64 {
        self.store
            .get_meta(&format!("workflow_timeout:{id}"))
            .parse()
            .unwrap_or_else(|_| crate::workflow::default_timeout_secs())
    }

    pub(super) fn remaining_time(&self, run: &RunRow, now: i64) -> u64 {
        let elapsed = now.saturating_sub(run.started_at.unwrap_or(now)).max(0) as u64;
        self.workflow_timeout(run.id).saturating_sub(elapsed)
    }

    pub(super) fn process_log_line(&self, run: &RunRow, line: &str, idx: u64, now: i64) {
        let parsed: Option<serde_json::Value> = serde_json::from_str(line.trim()).ok();
        let at = parsed
            .as_ref()
            .and_then(|v| {
                v.get("_ts").and_then(|x| {
                    x.as_i64()
                        .or_else(|| x.as_f64().map(|f| f as i64))
                        .or_else(|| x.as_str().and_then(|s| s.parse().ok()))
                })
            })
            .filter(|ts| *ts > 0)
            .unwrap_or(now);
        let mut stage: Option<&str> = None;
        let mut output: Option<(&str, &str)> = None;
        let mut step_update: Option<(String, String, String)> = None;
        let raw_storage;
        if let Some(v) = parsed.as_ref() {
            match v.get("type").and_then(|t| t.as_str()) {
                Some("step") => {
                    let key = v.get("key").and_then(|x| x.as_str()).unwrap_or("");
                    let state = v.get("state").and_then(|x| x.as_str()).unwrap_or("");
                    let summary = v.get("summary").and_then(|x| x.as_str()).unwrap_or("");
                    if !key.is_empty() && matches!(state, "live" | "done" | "failed") {
                        step_update = Some((key.to_string(), state.to_string(), summary.to_string()));
                    }
                }
                Some("stage") => {
                    let st = v.get("stage").and_then(|x| x.as_str()).unwrap_or("");
                    if matches!(st, "planning" | "working" | "checking") {
                        stage = Some(st);
                    }
                }
                Some("out") => {
                    let k = v.get("kind").and_then(|x| x.as_str()).unwrap_or("raw");
                    let kind = if matches!(k, "read" | "plan" | "edit" | "run" | "say" | "raw") { k } else { "raw" };
                    output = Some((kind, v.get("text").and_then(|x| x.as_str()).unwrap_or("")));
                }
                _ => {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        raw_storage = trimmed.to_string();
                        output = Some(("raw", raw_storage.as_str()));
                    }
                }
            }
        } else {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                raw_storage = trimmed.to_string();
                output = Some(("raw", raw_storage.as_str()));
            }
        }
        if let Some((key, state, summary)) = step_update {
            let _ = self
                .store
                .update_run_step(run.id, &key, &state, &summary, at);
        }
        if let Ok(Some(out)) = self.store.record_log_line(run.ticket, run.id, idx, line, at, stage, output) {
            let _ = self.output_tx.send(OutputEvent { ticket: run.ticket, line: out });
        }
    }

    pub(super) async fn refresh_cost(&self, run: &mut RunRow, now: i64) {
        if let Ok(s) = self.gate.spent(run.id).await {
            let changed = match run.cost_usd {
                Some(c) => (c - s).abs() > 0.00001,
                None => s > 0.0,
            };
            if changed {
                run.cost_usd = Some(s);
                run.updated_at = now;
                let _ = self.store.save_run(run);
                let _ = self.store.touch_ticket(run.ticket, now);
            }
        }
    }

    pub(super) async fn save_ending(&self, run: &mut RunRow, state: &str, now: i64) {
        run.state = state.to_string();
        run.ended_at = now;
        run.updated_at = now;
        for step in &mut run.steps {
            if matches!(step.state.as_str(), "pending" | "live") {
                if step.state == "live" && step.started_at > 0 && step.ended_at == 0 {
                    step.ended_at = now;
                }
                step.state = "not_reported".into();
            }
        }
        if let Ok(s) = self.gate.spent(run.id).await {
            run.cost_usd = Some(s);
        }
        let _ = self.store.save_run(run);
        if !run.trigger.starts_with("update:")
            && !run.ci_waiting
            && matches!(state, "question" | "no_pr" | "failed" | "pr_open" | "merged")
        {
            let _ = self.store.set_dismissed(run.ticket, false, now);
        }
        self.delete_job(run.id, Some(JOB_DELETE_TIMEOUT)).await;
        let _ = self.gate.revoke(run.id).await;
        let _ = self.store.clear_ticket_error(run.ticket, now);
        if matches!(state, "pr_open" | "question" | "no_pr" | "failed") {
            let ended = run.clone();
            self.start_waiting_message_run(&ended, now).await;
        }
    }

    pub(super) async fn cleanup_ended(&self, now: i64) {
        let cutoff = now - self.cleanup_delay_secs.max(0);
        let ids = match self.store.ended_runs_before(cutoff) {
            Ok(ids) => ids,
            Err(_) => return,
        };
        if ids.is_empty() {
            return;
        }
        let mut cleaned: Vec<u64> =
            serde_json::from_str(&self.store.get_meta("cleaned_runs")).unwrap_or_default();
        for id in ids {
            if cleaned.contains(&id) {
                continue;
            }
            match tokio::time::timeout(WORKSPACE_REMOVE_TIMEOUT, self.workspace.remove(id)).await {
                Ok(Ok(())) => {
                    cleaned.push(id);
                    let _ = self.store.set_meta(
                        "cleaned_runs",
                        &serde_json::to_string(&cleaned).unwrap_or_default(),
                    );
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod durability {
    use super::*;
    use crate::{FakeCluster, FakeForge, FakeGate, FakeWorkspace, LabelEvent, Person};

    #[tokio::test]
    async fn long_workflow_resumes_with_one_grant_and_expires_on_silence_or_deadline() {
        let store = Store::open_memory().unwrap();
        store.save_settings(&Settings {
            repo: "owner/repo".into(),
            people: vec![Person { github: "alice".into(), chat: "alice".into() }],
            ..Settings::default()
        }).unwrap();
        let forge = Arc::new(FakeForge::new());
        forge.set_workflow_text("timeout: 5h");
        for number in 1..=3 {
            forge.push_issue(Issue {
                number,
                title: "Long work".into(),
                body: String::new(),
                url: String::new(),
                author: "alice".into(),
                created_at: 1,
                label_event: Some(LabelEvent { id: number, actor: "alice".into() }),
            });
        }
        let cluster = Arc::new(FakeCluster::new());
        let gate = Arc::new(FakeGate::new());
        let workspace = Arc::new(FakeWorkspace::new());
        let engine = || Engine::new(store.clone(), forge.clone(), forge.clone(), cluster.clone(),
            gate.clone(), workspace.clone());
        let first = engine();
        first.tick().await.unwrap();
        let row = |n| store.latest_run(n).unwrap().unwrap();
        let run = row(1);
        let id = run.id;
        let start = run.started_at.unwrap();
        assert_eq!(cluster.timeout_for(id), Some(18000));
        let grant = gate.token(id).unwrap();
        gate.set_spent(id, 3.5);
        cluster.push_log(id, "first");
        first.advance_running_run(run, start + 1700).await;
        drop(first);

        let resumed = engine();
        cluster.fail_logs.store(true, Ordering::SeqCst);
        cluster.set_status(id, JobStatus::Failed("evicted".into()));
        resumed.advance_running_run(row(1), start + 1900).await;
        assert_eq!(cluster.status(id), None);
        cluster.fail_start.store(true, Ordering::SeqCst);
        resumed.advance_running_run(row(1), start + 1901).await;
        assert_eq!(store.get_meta(&format!("job_losses:{id}")), "0");
        cluster.fail_start.store(false, Ordering::SeqCst);
        resumed.advance_running_run(row(1), start + 1980).await;
        assert_eq!(cluster.timeout_for(id), Some(16020));
        assert!(cluster.token(id).is_some_and(|t| t == grant));
        assert_eq!(row(1).cost_usd, Some(3.5));
        cluster.fail_logs.store(false, Ordering::SeqCst);
        cluster.push_log(id, "second");
        resumed.advance_running_run(row(1), start + 2000).await;
        assert_eq!(store.logs_for_run(id).unwrap(), ["first", "second"]);
        assert_eq!(row(1).state, "running");
        resumed.advance_running_run(row(1), start + 3800).await;
        assert!(row(1).failure.contains("progress"));
        assert!(gate.revoked.lock().unwrap().contains(&id));

        let timed = row(2);
        cluster.push_log(timed.id, "still active");
        resumed.advance_running_run(timed, start + 18000).await;
        assert!(row(2).failure.contains("5h"));
        for attempt in 1..=4 {
            cluster.delete_job(row(3).id).await.unwrap();
            resumed.advance_running_run(row(3), start + attempt).await;
        }
        assert!(row(3).failure.contains("repeatedly"));
        assert_eq!(store.runs_for_ticket(3).unwrap().len(), 1);
    }
}
