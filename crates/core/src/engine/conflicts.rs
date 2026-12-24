use super::*;

impl Engine {
    pub(super) fn conflict_nothing_to_do(reason: &str) -> bool {
        let low = reason.to_ascii_lowercase();
        low.contains("already present")
            || low.contains("already implemented")
            || low.contains("already done")
            || low.contains("already fixed")
            || low.contains("already exists")
            || low.contains("nothing to do")
            || low.contains("no changes")
            || low.contains("no work")
            || low.contains("work described")
            || low.contains("already there")
    }

    pub(super) fn conflict_markers_left_error(err: &str) -> bool {
        err.to_ascii_lowercase().contains("conflict markers are still left")
    }

    pub(super) fn conflict_lost_lines(err: &str) -> Option<Vec<String>> {
        let marker = "LOST_LINES:[";
        let start = err.find(marker)?;
        let rest = &err[start + "LOST_LINES:".len()..];
        let end = rest.rfind(']')?;
        serde_json::from_str::<Vec<String>>(&rest[..=end]).ok()
    }

    pub(super) async fn retry_conflict_loss(&self, run: RunRow, lost: &[String], now: i64) -> bool {
        let key = format!("conflict_loss_retry:{}", run.id);
        if self.store.get_meta(&key) == "1" {
            return false;
        }
        let _ = self.store.set_meta(&key, "1");
        let _ = self.store.set_meta(
            &format!("conflict_lost_lines:{}", run.id),
            &lost.join("\n"),
        );
        self.redo_conflict_run(run, now).await;
        true
    }

    pub(super) async fn handle_conflict_finish_lost(
        &self,
        run: RunRow,
        err: &str,
        now: i64,
    ) -> bool {
        let Some(lost) = Self::conflict_lost_lines(err) else {
            return false;
        };
        if !self.retry_conflict_loss(run.clone(), &lost, now).await {
            let plain = format!(
                "Resolving the conflict would lose lines: {}. Keep both sides unless one truly replaces the other.",
                lost.join("; ")
            );
            self.fail_conflict_run(run, &plain, now).await;
        }
        true
    }

    pub(super) fn conflict_state_gone_error(err: &str) -> bool {
        let low = err.to_ascii_lowercase();
        low.contains("merge state is no longer available")
            || low.contains("redone from the new heads")
            || low.contains("branch or default branch moved")
            || low.contains("branch changed since you looked")
    }

    pub(super) async fn retry_conflict_once(&self, mut run: RunRow, note: &str, now: i64) -> bool {
        if self.store.get_meta(&format!("conflict_retry:{}", run.id)) == "1" {
            return false;
        }
        let _ = self
            .store
            .set_meta(&format!("conflict_retry:{}", run.id), "1");
        let _ = self
            .store
            .set_meta(&format!("conflict_retry_note:{}", run.id), note);
        let _ = self.cluster.delete_job(run.id).await;
        run.state = "running".into();
        run.failure.clear();
        run.updated_at = now;
        let _ = self.store.save_run(&run);
        let _ = self.store.touch_ticket(run.ticket, now);
        let cap = self.store.get_settings().spend_limit_usd;
        Box::pin(self.start_run_job(run.id, cap, now)).await;
        true
    }

    pub(super) async fn redo_conflict_run(&self, mut run: RunRow, now: i64) {
        let key = format!("conflict_redo:{}", run.id);
        let count: i64 = self.store.get_meta(&key).parse().unwrap_or(0);
        if count >= 2 {
            let reason = "The branch or default branch kept moving while the conflict was being fixed.";
            self.fail_conflict_run(run, reason, now).await;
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
        if let Ok(h) = self.forge.default_head().await {
            if !h.is_empty() {
                let _ = self.store.set_meta("default_head", &h);
            }
        }
        let _ = self.cluster.delete_job(run.id).await;
        let _ = self.store.set_meta(&format!("conflict_retry:{}", run.id), "0");
        let _ = self
            .store
            .set_meta(&format!("conflict_retry_note:{}", run.id), "");
        run.state = "running".into();
        run.failure.clear();
        run.updated_at = now;
        let _ = self.store.save_run(&run);
        let _ = self.store.touch_ticket(run.ticket, now);
        let cap = self.store.get_settings().spend_limit_usd;
        Box::pin(self.start_run_job(run.id, cap, now)).await;
    }

    pub(super) fn prior_pr_run(&self, run: &RunRow) -> Option<RunRow> {
        let runs = self.store.runs_for_ticket(run.ticket).ok()?;
        let mut fallback = None;
        for r in runs.into_iter().filter(|r| r.id < run.id) {
            if r.pr_number == run.pr_number && !r.branch.is_empty() && r.state == "pr_open" {
                fallback = Some(r);
            } else if fallback.is_none()
                && r.pr_number == run.pr_number
                && !r.branch.is_empty()
                && r.state != "failed"
            {
                fallback = Some(r);
            }
        }
        fallback
    }

    pub(super) fn restore_prior_pr_fields(&self, run: &mut RunRow) -> bool {
        let Some(src) = self.prior_pr_run(run) else {
            return false;
        };
        run.branch = src.branch;
        run.base_sha = src.base_sha;
        run.pr_number = src.pr_number;
        run.pr_url = src.pr_url;
        run.summary = src.summary;
        run.recommendation = src.recommendation;
        run.evidence = src.evidence;
        run.failure = src.failure;
        run.plan = src.plan;
        run.tested = src.tested;
        run.untested = src.untested;
        run.decisions = src.decisions;
        run.result_title = src.result_title;
        run.result_reason = src.result_reason;
        run.unfinished = src.unfinished;
        run.head_sha = src.head_sha;
        run.prev_head_sha = src.prev_head_sha;
        run.mergeable = src.mergeable;
        run.merge_state = src.merge_state;
        run.merge_note = src.merge_note;
        run.merged_by = src.merged_by;
        run.ci_state = src.ci_state;
        run.ci_url = src.ci_url;
        run.ci_note = src.ci_note;
        run.ci_has_workflows = src.ci_has_workflows;
        run.check_command = src.check_command;
        run.check_passed = src.check_passed;
        run.update_agent = false;
        run.head_by = src.head_by;
        run.merged_default_sha = src.merged_default_sha;
        run.additions = src.additions;
        run.deletions = src.deletions;
        run.ci_waiting = false;
        run.ci_working = false;
        run.ci_started_at = 0;
        true
    }

    pub(super) fn migrate_merge_queue_legacy(&self) {
        let _ = self.store.clear_legacy_meta();
        if self.store.get_meta("merge_queue_v2") == "1" {
            return;
        }
        let now = now_unix();
        for q in self.store.merge_queue_all().unwrap_or_default() {
            let run = self.store.latest_run(q.ticket).ok().flatten();
            let keep = matches!(q.step.as_str(), "waiting_ci" | "merging")
                && q.approved_sha == q.current_sha
                && !q.merge_sent
                && run.as_ref().is_some_and(|r| {
                    r.state == "pr_open"
                        && r.pr_number != 0
                        && r.head_sha == q.approved_sha
                        && self.factory_branch_ok(q.ticket, &r.branch)
                });
            if keep {
                let mut q = q;
                q.step = "waiting_ci".into();
                q.ci_started_at = 0;
                let _ = self.store.save_merge_queue(&q);
            } else {
                let _ = self.store.remove_merge_queue(q.ticket);
                let run_id = run.as_ref().map(|r| r.id).unwrap_or(0);
                let _ = self.store.add_timeline(
                    q.ticket,
                    run_id,
                    now,
                    "Merge queue: dropped a queued merge from an older version. Click Merge again.",
                );
                let _ = self.store.touch_ticket(q.ticket, now);
            }
        }
        let _ = self.store.set_meta("merge_queue_v2", "1");
    }

    pub(super) fn backfill_ended_run_steps(&self) {
        let Ok(runs) = self.store.ended_runs_with_steps() else {
            return;
        };
        for mut run in runs {
            let done_key = format!("steps_backfilled:{}", run.id);
            if self.store.get_meta(&done_key) == "1" {
                continue;
            }
            if self.store.get_meta(&format!("steps_from_result:{}", run.id)) == "1" {
                let _ = self.store.set_meta(&done_key, "1");
                continue;
            }
            let logs = self.store.logs_for_run(run.id).unwrap_or_default();
            for line in logs {
                let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
                    continue;
                };
                if v.get("type").and_then(|x| x.as_str()) != Some("step") {
                    continue;
                }
                let key = v.get("key").and_then(|x| x.as_str()).unwrap_or("");
                let state = v.get("state").and_then(|x| x.as_str()).unwrap_or("");
                let summary = v.get("summary").and_then(|x| x.as_str()).unwrap_or("");
                if key.is_empty() || !matches!(state, "live" | "done" | "failed") {
                    continue;
                }
                let at = v
                    .get("_ts")
                    .and_then(|x| {
                        x.as_i64()
                            .or_else(|| x.as_f64().map(|f| f as i64))
                            .or_else(|| x.as_str().and_then(|s| s.parse().ok()))
                    })
                    .filter(|ts| *ts > 0)
                    .unwrap_or_else(|| if run.ended_at > 0 { run.ended_at } else { now_unix() });
                crate::store::apply_step_event(&mut run.steps, key, state, summary, at);
            }
            for step in &mut run.steps {
                if matches!(step.state.as_str(), "pending" | "live") {
                    if step.state == "live" && step.started_at > 0 && step.ended_at == 0 {
                        step.ended_at = if run.ended_at > 0 { run.ended_at } else { now_unix() };
                    }
                    step.state = "not_reported".into();
                }
            }
            let _ = self.store.save_run(&run);
            let _ = self.store.set_meta(&done_key, "1");
        }
    }

    pub(super) async fn answer_followup_no_change(&self, mut run: RunRow, reason: &str, now: i64) {
        let reply = if reason.trim().is_empty() {
            "No change was made.".to_string()
        } else {
            reason.trim().to_string()
        };
        let _ = self.restore_prior_pr_fields(&mut run);
        run.state = "pr_open".into();
        run.ended_at = now;
        run.updated_at = now;
        if let Ok(s) = self.gate.spent(run.id).await {
            run.cost_usd = Some(s);
        }
        let _ = self.store.save_run(&run);
        let _ = self.store.add_message(run.ticket, run.id, now, "agent", "", &reply);
        let _ = self
            .store
            .add_timeline(run.ticket, run.id, now, &format!("Agent replied: {}", one_line(&reply)));
        let _ = self.store.touch_ticket(run.ticket, now);
        self.delete_job(run.id, Some(JOB_DELETE_TIMEOUT)).await;
        let _ = self.gate.revoke(run.id).await;
        let _ = self.store.clear_ticket_error(run.ticket, now);
        let ended = run.clone();
        self.start_waiting_message_run(&ended, now).await;
        self.announce(run.ticket);
    }

    pub(super) async fn fail_pr_followup(&self, mut run: RunRow, reason: &str, now: i64) {
        if self.is_cancelled(run.id) {
            return;
        }
        let plain = plain_reason(reason);
        let usage_limit = is_usage_limit_text(reason) || is_usage_limit_text(&plain);
        if usage_limit {
            self.note_usage_limit(&run, reason, now);
        }
        let prior_ci_attempt = if usage_limit && is_ci_fix_trigger(&run.trigger) {
            self.prior_pr_run(&run).map(|r| r.ci_attempt)
        } else {
            None
        };
        let _ = self.restore_prior_pr_fields(&mut run);
        if let Some(attempt) = prior_ci_attempt {
            run.ci_attempt = attempt;
        }
        run.failure = plain.clone();
        run.merge_note = plain.clone();
        run.state = "pr_open".into();
        run.ended_at = now;
        run.updated_at = now;
        if let Ok(s) = self.gate.spent(run.id).await {
            run.cost_usd = Some(s);
        }
        let _ = self.store.save_run(&run);
        let _ = self.store.add_timeline(
            run.ticket,
            run.id,
            now,
            &format!("Follow-up failed: {plain}"),
        );
        let _ = self.store.add_message(run.ticket, run.id, now, "agent", "", &plain);
        let _ = self.store.touch_ticket(run.ticket, now);
        self.delete_job(run.id, Some(JOB_DELETE_TIMEOUT)).await;
        let _ = self.gate.revoke(run.id).await;
        let _ = self.store.clear_ticket_error(run.ticket, now);
        let ended = run.clone();
        self.start_waiting_message_run(&ended, now).await;
        if self.is_cancelled(run.id) {
            return;
        }
        let _ = self
            .cancellable(run.id, self.ensure_comment(run.ticket, run.id, "failed", &plain))
            .await;
        self.announce(run.ticket);
    }

    pub(super) async fn fail_conflict_run(&self, mut run: RunRow, reason: &str, now: i64) {
        if self.is_cancelled(run.id) {
            return;
        }
        let plain = plain_reason(reason);
        if is_usage_limit_text(reason) || is_usage_limit_text(&plain) {
            self.note_usage_limit(&run, reason, now);
        }
        let _ = self.restore_prior_pr_fields(&mut run);
        run.failure = plain.clone();
        run.merge_note = plain.clone();
        self.save_ending(&mut run, "pr_open", now).await;
        let _ = self.store.add_timeline(
            run.ticket,
            run.id,
            now,
            &format!("Conflict fix failed: {plain}"),
        );
        let _ = self.store.add_message(run.ticket, run.id, now, "agent", "", &plain);
        let _ = self.store.touch_ticket(run.ticket, now);
        if self.is_cancelled(run.id) {
            return;
        }
        let _ = self.cancellable(run.id, self.ensure_comment(run.ticket, run.id, "failed", &plain)).await;
    }
}
