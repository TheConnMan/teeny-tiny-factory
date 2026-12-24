use super::*;

impl Engine {
    pub(super) async fn fail_run(&self, mut run: RunRow, reason: &str, now: i64) {
        if self.is_cancelled(run.id) {
            return;
        }
        if run.trigger.starts_with("conflict:") {
            self.fail_conflict_run(run, reason, now).await;
            return;
        }
        if run.followup || is_ci_fix_trigger(&run.trigger) {
            self.fail_pr_followup(run, reason, now).await;
            return;
        }
        let plain = plain_reason(reason);
        if is_usage_limit_text(reason) || is_usage_limit_text(&plain) {
            self.note_usage_limit(&run, reason, now);
        }
        run.failure = plain.clone();
        self.add_pending_failure_comment(run.id);
        self.save_ending(&mut run, "failed", now).await;
        let _ = self.store.add_timeline(
            run.ticket,
            run.id,
            now,
            &format!("Run failed: {plain}"),
        );
        let _ = self.store.add_message(run.ticket, run.id, now, "agent", "", &plain);
        let _ = self.store.touch_ticket(run.ticket, now);
        if self.is_cancelled(run.id) {
            return;
        }
        let res = self.cancellable(run.id, self.ensure_comment(run.ticket, run.id, "failed", &plain)).await;
        match res {
            None => {}
            Some(Ok(_)) => self.remove_pending_failure_comment(run.id),
            Some(Err(_)) => {}
        }
    }

    pub(super) async fn finish_run(&self, mut run: RunRow, now: i64) {
        if self.is_cancelled(run.id) {
            return;
        }
        let Some(result) = self.cancellable(run.id, self.workspace.read_result(run.id)).await else {
            return;
        };
        let result = match result {
            Ok(r) => r,
            Err(e) => {
                self.note_ticket_error(run.ticket, &e, now);
                return;
            }
        };
        if self.is_cancelled(run.id) {
            return;
        }
        let Some(res) = result else {
            self.fail_run(run, "The agent finished without a usable result.", now).await;
            return;
        };
        if self.is_cancelled(run.id) {
            return;
        }
        self.store.apply_result(&mut run, &res);
        if !res.steps.is_empty() {
            let _ = self
                .store
                .set_meta(&format!("steps_from_result:{}", run.id), "1");
        }
        run.updated_at = now;
        let _ = self.store.save_run(&run);
        if run.followup {
            if is_usage_limit_text(&res.reason) {
                self.fail_pr_followup(run, &res.reason, now).await;
                return;
            }
            match res.outcome.as_str() {
                "pr" => {
                    let check_passed = if let Some(c) = &res.check {
                        c.passed
                    } else if !run.check_command.is_empty() {
                        run.check_passed
                    } else {
                        true
                    };
                    if !check_passed {
                        self.fail_pr_followup(run, "The check failed.", now).await;
                        return;
                    }
                    run.state = "publishing".into();
                    run.updated_at = now;
                    let _ = self.store.save_run(&run);
                    let _ = self.store.add_timeline(
                        run.ticket,
                        run.id,
                        now,
                        "Agent finished with a change for the pull request.",
                    );
                    self.advance_publishing_run(run, now).await;
                    return;
                }
                "question" => {}
                "no_pr" => {
                    let reason = if !res.reason.trim().is_empty() {
                        res.reason.clone()
                    } else {
                        "The follow-up declined without a reason.".to_string()
                    };
                    if is_message_followup(&run) {
                        self.answer_followup_no_change(run, &reason, now).await;
                    } else {
                        self.fail_pr_followup(run, &reason, now).await;
                    }
                    return;
                }
                _ => {
                    let reason = if !res.reason.trim().is_empty() {
                        res.reason.clone()
                    } else {
                        format!("The follow-up failed: {}", res.outcome)
                    };
                    self.fail_pr_followup(run, &reason, now).await;
                    return;
                }
            }
        }
        if run.trigger.starts_with("conflict:") {
            match res.outcome.as_str() {
                "pr" => {
                    if res.check.as_ref().is_some_and(|c| !c.passed) {
                        self.fail_conflict_run(run, "The check failed.", now).await;
                        return;
                    }
                    let repo_dir = self.data_dir.join("runs").join(run.id.to_string()).join("repo");
                    let git_dir = self.data_dir.join("git").join(run.id.to_string());
                    let message = format!("Resolve conflicts with the default branch in {}.", run.branch);
                    let auto_ci = self.store.get_settings().auto_ci;
                    match self
                        .forge
                        .finish_conflict_ci(
                            &run.branch,
                            &run.head_sha,
                            &message,
                            &repo_dir,
                            &git_dir,
                            auto_ci,
                        )
                        .await
                    {
                        Ok((fin, ci_skipped)) => {
                            run.prev_head_sha = run.head_sha.clone();
                            run.head_sha = fin.new_sha.clone();
                            self.remember_factory_head(&run, &fin.new_sha);
                            let head_meta = self.store.get_meta("default_head");
                            run.merged_default_sha = if !head_meta.is_empty() {
                                head_meta
                            } else {
                                fin.default_sha.clone()
                            };
                            run.head_by = "factory".into();
                            run.mergeable = Some(true);
                            run.merge_state.clear();
                            run.merge_note.clear();
                            run.failure.clear();
                            run.updated_at = now;
                            let _ = self
                                .finish_pr_change(&mut run, ci_skipped, true, true, now)
                                .await;
                            let base_branch = self.cached_base_branch();
                            let _ = self.store.add_timeline(
                                run.ticket,
                                run.id,
                                now,
                                &format!("Merged {base_branch} into the pull request branch."),
                            );
                            let _ = self.store.touch_ticket(run.ticket, now);
                        }
                        Err(e) => {
                            if self.handle_conflict_finish_lost(run.clone(), &e, now).await {
                                return;
                            }
                            if Self::conflict_markers_left_error(&e) {
                                let note = "Conflict markers were still left in the working tree. Resolve every conflict marker and return outcome pr.";
                                if !self.retry_conflict_once(run.clone(), note, now).await {
                                    self.fail_conflict_run(run, &e, now).await;
                                }
                            } else if Self::conflict_state_gone_error(&e) {
                                self.redo_conflict_run(run, now).await;
                            } else {
                                self.fail_conflict_run(run, &e, now).await;
                            }
                        }
                    }
                    return;
                }
                "no_pr" => {
                    let reason = if !res.reason.trim().is_empty() {
                        res.reason.clone()
                    } else {
                        "The conflict fix declined without a reason.".to_string()
                    };
                    if Self::conflict_nothing_to_do(&reason) {
                        let note = "The previous answer said the ticket work already appears present, but the conflict markers are still in the working tree. Resolve every conflict marker and return outcome pr; do not choose no_pr because the work already appears done.";
                        if !self.retry_conflict_once(run.clone(), note, now).await {
                            self.fail_conflict_run(
                                run,
                                "The conflict could not be resolved.",
                                now,
                            )
                            .await;
                        }
                    } else {
                        self.fail_conflict_run(run, &reason, now).await;
                    }
                    return;
                }
                _ => {}
            }
        }
        match res.outcome.as_str() {
            "pr" => {
                run.state = "publishing".into();
                run.updated_at = now;
                let _ = self.store.save_run(&run);
                let _ = self.store.add_timeline(run.ticket, run.id, now, "Agent finished with a pull request.");
                self.advance_publishing_run(run, now).await;
            }
            "question" => {
                let question = res.question.trim().to_string();
                if question.is_empty() {
                    self.fail_run(run, "The agent asked a question without a question.", now).await;
                    return;
                }
                let mut body = question.clone();
                if !res.recommendation.trim().is_empty() {
                    body.push_str("\n\nRecommendation: ");
                    body.push_str(res.recommendation.trim());
                }
                if !res.evidence.trim().is_empty() {
                    body.push_str("\n\nEvidence: ");
                    body.push_str(res.evidence.trim());
                }
                if self.is_cancelled(run.id) {
                    return;
                }
                let Some(comment_res) = self.cancellable(run.id, self.ensure_comment(run.ticket, run.id, "question", &body)).await else {
                    return;
                };
                let comment = match comment_res {
                    Ok(c) => c,
                    Err(e) => {
                        self.note_ticket_error(run.ticket, &e, now);
                        return;
                    }
                };
                if self.is_cancelled(run.id) {
                    return;
                }
                run.question = question;
                run.question_comment_id = comment.id;
                run.question_at = if comment.created_at > 0 { comment.created_at } else { now };
                if run.followup || run.trigger.starts_with("conflict:") {
                    let q = run.question.clone();
                    let rec = run.recommendation.clone();
                    let ev = run.evidence.clone();
                    let sum = run.summary.clone();
                    if self.restore_prior_pr_fields(&mut run) {
                        run.question = q;
                        run.recommendation = rec;
                        run.evidence = ev;
                        run.summary = sum;
                    }
                }
                self.save_ending(&mut run, "question", now).await;
                let _ = self.store.add_timeline(run.ticket, run.id, now, "Question asked on the ticket.");
                let _ = self.store.add_message(run.ticket, run.id, now, "agent", "", &run.question);
                let _ = self.store.touch_ticket(run.ticket, now);
            }
            "no_pr" => {
                let raw = res.reason.trim();
                if raw.is_empty() {
                    self.fail_run(run, "The agent declined without a reason.", now).await;
                    return;
                }
                let full_reason = if raw.ends_with('.') || raw.ends_with('!') || raw.ends_with('?') {
                    raw.to_string()
                } else {
                    format!("{raw}.")
                };
                let reason = one_line(&full_reason);
                let mut body = reason.clone();
                if !res.evidence.trim().is_empty() {
                    body.push_str("\n\nEvidence: ");
                    body.push_str(res.evidence.trim());
                }
                if self.is_cancelled(run.id) {
                    return;
                }
                let Some(comment_res) = self.cancellable(run.id, self.ensure_comment(run.ticket, run.id, "no_pr", &body)).await else {
                    return;
                };
                if let Err(e) = comment_res {
                    self.note_ticket_error(run.ticket, &e, now);
                    return;
                }
                if self.is_cancelled(run.id) {
                    return;
                }
                run.result_reason = full_reason.clone();
                self.save_ending(&mut run, "no_pr", now).await;
                let _ = self.store.add_timeline(run.ticket, run.id, now, &format!("No pull request: {reason}"));
                let _ = self.store.add_message(run.ticket, run.id, now, "agent", "", &full_reason);
                let _ = self.store.touch_ticket(run.ticket, now);
            }
            "failed" => {
                let raw = if !res.reason.trim().is_empty() {
                    res.reason.clone()
                } else if !res.summary.trim().is_empty() {
                    res.summary.clone()
                } else {
                    "The agent could not complete the task.".to_string()
                };
                self.fail_run(run, &raw, now).await;
            }
            other => {
                let raw = if !res.reason.trim().is_empty() {
                    res.reason.clone()
                } else {
                    format!("The agent returned an unknown outcome: {other}")
                };
                self.fail_run(run, &raw, now).await;
            }
        }
    }

    pub(super) fn advance_publishing(&self, now: i64) {
        let runs = match self.store.runs_in_state("publishing") {
            Ok(r) => r,
            Err(_) => return,
        };
        for run in runs {
            if let Ok(Some(t)) = self.store.ticket(run.ticket) {
                if now < t.next_retry_at {
                    continue;
                }
            }
            let ticket = run.ticket;
            let run_id = run.id;
            self.spawn_keyed(format!("run:{run_id}"), move |e| async move {
                e.advance_publishing_run(run, now).await;
                e.announce(ticket);
            });
        }
    }

    pub(super) async fn redo_followup_run(&self, mut run: RunRow, now: i64) {
        let key = format!("followup_redo:{}", run.id);
        let count: i64 = self.store.get_meta(&key).parse().unwrap_or(0);
        if count >= 2 {
            let reason = "The branch kept moving while the change was being made.";
            self.fail_pr_followup(run, reason, now).await;
            return;
        }
        let _ = self.store.set_meta(&key, &(count + 1).to_string());
        if run.pr_number != 0 {
            if let Ok(d) = self.forge.pr_details(run.pr_number).await {
                if !d.head_sha.is_empty() && d.head_sha != run.head_sha {
                    run.prev_head_sha = run.head_sha.clone();
                    run.head_sha = d.head_sha;
                }
            }
        } else if !run.branch.is_empty() {
            if let Ok(Some(pr)) = self.forge.find_pr(&run.branch).await {
                if let Ok(d) = self.forge.pr_details(pr.number).await {
                    if !d.head_sha.is_empty() && d.head_sha != run.head_sha {
                        run.prev_head_sha = run.head_sha.clone();
                        run.head_sha = d.head_sha;
                    }
                }
            }
        }
        let _ = self.cluster.delete_job(run.id).await;
        run.state = "running".into();
        run.failure.clear();
        run.updated_at = now;
        let _ = self.store.save_run(&run);
        let _ = self.store.touch_ticket(run.ticket, now);
        let cap = self.store.get_settings().spend_limit_usd;
        Box::pin(self.start_run_job(run.id, cap, now)).await;
    }

    pub(super) async fn publish_followup_branch(&self, mut run: RunRow, now: i64) {
        let repo_dir = self.data_dir.join("runs").join(run.id.to_string()).join("repo");
        let git_dir = self.data_dir.join("git").join(run.id.to_string());
        let old_sha = run.head_sha.clone();
        let message = format!("Apply the requested change for #{}", run.ticket);
        if self.is_cancelled(run.id) {
            return;
        }
        let auto_ci = self.store.get_settings().auto_ci;
        let Some(pub_res) = self
            .cancellable(
                run.id,
                self.forge.publish_branch_update_ci(
                    &repo_dir,
                    &git_dir,
                    &run.branch,
                    &old_sha,
                    &message,
                    auto_ci,
                ),
            )
            .await
        else {
            return;
        };
        match pub_res {
            Err(e) => {
                let low = e.to_ascii_lowercase();
                if low.contains("branch changed") {
                    self.redo_followup_run(run, now).await;
                } else if low.contains("refused")
                    || low.contains("workflow")
                    || low.contains("not allowed")
                {
                    self.fail_pr_followup(run, &e, now).await;
                } else {
                    let since = if run.updated_at > 0 { run.updated_at } else { run.created_at };
                    self.handle_state_error(run, &e, now, since).await;
                }
            }
            Ok((PublishOutcome::NoChanges, _)) => {
                let reason = "The agent made no changes to the repository.".to_string();
                if is_message_followup(&run) {
                    self.answer_followup_no_change(run, &reason, now).await;
                } else {
                    self.fail_pr_followup(run, &reason, now).await;
                }
            }
            Ok((PublishOutcome::Pushed, ci_skipped)) => {
                if let Ok(details) = self.forge.pr_details(run.pr_number).await {
                    if !details.head_sha.is_empty() && details.head_sha != run.head_sha {
                        run.prev_head_sha = run.head_sha.clone();
                        run.head_sha = details.head_sha.clone();
                        self.remember_factory_head(&run, &details.head_sha);
                    }
                    run.mergeable = details.mergeable;
                    run.merge_state = details.merge_state.clone();
                    run.merge_note =
                        merge_note_from(details.mergeable, &details.merge_state, &self.cached_base_branch());
                    if !details.url.is_empty() {
                        run.pr_url = details.url;
                    }
                }
                run.failure.clear();
                run.updated_at = now;
                let reset_attempts = !is_ci_fix_trigger(&run.trigger);
                let _ = self
                    .finish_pr_change(&mut run, ci_skipped, true, reset_attempts, now)
                    .await;
                if is_ci_fix_trigger(&run.trigger) {
                    let _ = self.store.add_timeline(
                        run.ticket,
                        run.id,
                        now,
                        "Pushed a fix for CI.",
                    );
                } else {
                    let _ = self.store.add_timeline(
                        run.ticket,
                        run.id,
                        now,
                        "Pushed a new commit to the pull request branch.",
                    );
                }
                let _ = self.store.set_meta(&format!("update_error:{}", run.ticket), "");
                let _ = self.store.touch_ticket(run.ticket, now);
            }
        }
    }

    pub(super) async fn advance_publishing_run(&self, mut run: RunRow, now: i64) {
        if self.is_cancelled(run.id) {
            return;
        }
        if run.branch.is_empty() {
            if !(run.trigger.starts_with("conflict:") || run.followup)
                || run.branch.is_empty()
            {
                run.branch = format!("teeny-tiny/{}-{}", run.ticket, run.id);
            }
        }
        if run.followup {
            self.publish_followup_branch(run, now).await;
            return;
        }
        let since = if run.updated_at > 0 { run.updated_at } else { run.created_at };
        let Some(pr_res) = self.cancellable(run.id, self.forge.find_pr(&run.branch)).await else {
            return;
        };
        match pr_res {
            Err(e) => {
                self.handle_state_error(run, &e, now, since).await;
                return;
            }
            Ok(Some(pr)) => {
                if self.is_cancelled(run.id) {
                    return;
                }
                run.pr_number = pr.number;
                run.pr_url = pr.url.clone();
                match pr.state {
                    PrState::Open => {
                        self.save_ending(&mut run, "pr_open", now).await;
                        let _ = self.store.add_timeline(
                            run.ticket,
                            run.id,
                            now,
                            &format!("Pull request #{} is open.", pr.number),
                        );
                        if let Ok(details) = self.forge.pr_details(pr.number).await {
                            if !details.head_sha.is_empty() {
                                run.head_sha = details.head_sha.clone();
                                self.remember_factory_head(&run, &details.head_sha);
                            }
                            run.mergeable = details.mergeable;
                            run.merge_state = details.merge_state.clone();
                            run.merge_note = merge_note_from(details.mergeable, &details.merge_state, &self.cached_base_branch());
                            if !details.url.is_empty() {
                                run.pr_url = details.url.clone();
                            }
                            let _ = self.store.save_run(&run);
                        }
                        self.refresh_ci(&mut run, now).await;
                    }
                    PrState::Merged => {
                        self.save_ending(&mut run, "merged", now).await;
                        let _ = self.store.add_timeline(
                            run.ticket,
                            run.id,
                            now,
                            &format!("Pull request #{} merged.", pr.number),
                        );
                    }
                    PrState::Closed => {
                        let text = format!("Pull request #{} closed without merging.", pr.number);
                        self.save_ending(&mut run, "closed", now).await;
                        let _ = self.store.add_timeline(run.ticket, run.id, now, &text);
                        let _ = self.store.touch_ticket(run.ticket, now);
                        return;
                    }
                }
                let _ = self.store.touch_ticket(run.ticket, now);
                return;
            }
            Ok(None) => {}
        }
        if self.is_cancelled(run.id) {
            return;
        }
        let repo_dir = self.data_dir.join("runs").join(run.id.to_string()).join("repo");
        let git_dir = self.data_dir.join("git").join(run.id.to_string());
        if run.base_sha.is_empty() {
            let Some(checkout_res) = self.cancellable(run.id, self.forge.checkout(&repo_dir, &git_dir)).await else {
                return;
            };
            match checkout_res {
                Ok(sha) => {
                    run.base_sha = sha;
                    let _ = self.store.save_run(&run);
                }
                Err(e) => {
                    self.handle_state_error(run, &e, now, since).await;
                    return;
                }
            }
        }
        let title = if !run.result_title.trim().is_empty() {
            run.result_title.clone()
        } else {
            self.store
                .ticket(run.ticket)
                .ok()
                .flatten()
                .map(|t| t.title)
                .unwrap_or_else(|| format!("Fix #{}", run.ticket))
        };
        let title = cap_chars(&title, PR_TITLE_MAX);
        if self.is_cancelled(run.id) {
            return;
        }
        let auto_ci = self.store.get_settings().auto_ci;
        let Some(pub_res) = self
            .cancellable(
                run.id,
                self.forge
                    .publish_ci(&repo_dir, &git_dir, &run.branch, &run.base_sha, &title, auto_ci),
            )
            .await
        else {
            return;
        };
        match pub_res {
            Err(e) => {
                self.handle_state_error(run, &e, now, since).await;
                return;
            }
            Ok((PublishOutcome::NoChanges, _)) => {
                let reason = "The agent made no changes to the repository.";
                if self.is_cancelled(run.id) {
                    return;
                }
                let Some(comment_res) = self.cancellable(run.id, self.ensure_comment(run.ticket, run.id, "no_pr", reason)).await else {
                    return;
                };
                if let Err(e) = comment_res {
                    self.note_ticket_error(run.ticket, &e, now);
                    return;
                }
                if self.is_cancelled(run.id) {
                    return;
                }
                run.result_reason = reason.into();
                self.save_ending(&mut run, "no_pr", now).await;
                let _ = self.store.add_timeline(run.ticket, run.id, now, &format!("No pull request: {reason}"));
                let _ = self.store.add_message(run.ticket, run.id, now, "agent", "", reason);
                let _ = self.store.touch_ticket(run.ticket, now);
            }
            Ok((PublishOutcome::Pushed, ci_skipped)) => {
                if self.is_cancelled(run.id) {
                    return;
                }
                let mut body = if run.summary.trim().is_empty() {
                    format!("Closes #{}", run.ticket)
                } else {
                    format!("Closes #{}\n\n{}", run.ticket, run.summary.trim())
                };
                if !run.tested.is_empty() {
                    body.push_str("\n\nTested:\n");
                    for t in &run.tested {
                        body.push_str(&format!("- {t}\n"));
                    }
                }
                if !run.untested.is_empty() {
                    body.push_str("\nNot tested:\n");
                    for t in &run.untested {
                        body.push_str(&format!("- {t}\n"));
                    }
                }
                let body = body.trim_end();
                let body = cap_chars(&body, PR_BODY_MAX);
                match self.forge.open_pr(&run.branch, &title, &body).await {
                    Err(e) => {
                        if self.is_cancelled(run.id) {
                            return;
                        }
                        self.handle_state_error(run, &e, now, since).await;
                        return;
                    }
                    Ok(pr) => {
                        let late = self.is_cancelled(run.id);
                        run.pr_number = pr.number;
                        run.pr_url = pr.url.clone();
                        self.remove_pending_pr_lookup(run.id);
                        let text = if late {
                            format!("Stop came too late: pull request #{} opened.", pr.number)
                        } else {
                            format!("Pull request #{} opened.", pr.number)
                        };
                        let _ = self.store.add_timeline(run.ticket, run.id, now, &text);
                        if let Ok(details) = self.forge.pr_details(pr.number).await {
                            if !details.head_sha.is_empty() {
                                run.head_sha = details.head_sha.clone();
                                self.remember_factory_head(&run, &details.head_sha);
                            }
                            run.mergeable = details.mergeable;
                            run.merge_state = details.merge_state.clone();
                            run.merge_note = merge_note_from(details.mergeable, &details.merge_state, &self.cached_base_branch());
                            if !details.url.is_empty() {
                                run.pr_url = details.url;
                            }
                        }
                        run.updated_at = now;
                        let _ = self
                            .finish_pr_change(&mut run, ci_skipped, true, true, now)
                            .await;
                        let _ = self.store.touch_ticket(run.ticket, now);
                    }
                }
            }
        }
    }

    pub(super) async fn record_head_ci_config(&self, run: &RunRow) {
        let touches = self
            .forge
            .head_touches_ci_config(run.pr_number, &run.branch, &run.head_sha)
            .await
            .unwrap_or(false);
        let _ = self
            .store
            .set_meta(&format!("ci_config_touched:{}", run.ticket), if touches { "1" } else { "0" });
    }

    pub(super) async fn finish_pr_change(
        &self,
        run: &mut RunRow,
        ci_skipped: bool,
        working: bool,
        reset_attempts: bool,
        now: i64,
    ) -> bool {
        self.refresh_ci(run, now).await;
        self.record_head_ci_config(run).await;
        let auto_ci = self.store.get_settings().auto_ci;
        let will_run = auto_ci && !ci_skipped && run.ci_has_workflows;
        if will_run {
            run.ci_waiting = true;
            run.ci_working = working;
            run.ci_started_at = now;
            run.ci_state = "requested".into();
            if reset_attempts {
                run.ci_attempt = 0;
            }
            run.ci_note.clear();
            let _ = self.store.set_meta(&format!("ci_hold_note:{}", run.ticket), "");
            let _ = self.store.set_meta(&format!("ci_running_at:{}", run.ticket), "");
            let _ = self.store.set_meta(&format!("ci_rerun_head:{}", run.ticket), "");
            self.save_ending(run, "pr_open", now).await;
            let _ = self.store.touch_ticket(run.ticket, now);
            true
        } else {
            run.ci_waiting = false;
            run.ci_working = false;
            run.ci_started_at = 0;
            self.save_ending(run, "pr_open", now).await;
            let _ = self.store.touch_ticket(run.ticket, now);
            false
        }
    }
}
