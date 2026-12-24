use super::*;

impl Engine {
    pub async fn stop(&self, ticket: u64) -> Result<(), EngineError> {
        self.stop_ticket(ticket, "Run stopped by a person.").await
    }

    pub(super) async fn stop_ticket(&self, ticket: u64, reason: &str) -> Result<(), EngineError> {
        let before = self.tickets();
        let now = now_unix();
        let Some(mut run) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no run to stop."));
        };
        if run.state == "pr_open" && run.ci_waiting {
            run.ci_waiting = false;
            run.ci_working = false;
            run.ci_note = "Stopped waiting for CI.".into();
            run.updated_at = now;
            let _ = self.store.save_run(&run);
            let _ = self
                .store
                .set_meta(&format!("ci_hold_note:{ticket}"), "Stopped waiting for CI.");
            let _ = self
                .store
                .add_timeline(ticket, run.id, now, "Stopped waiting for CI.");
            let _ = self.store.touch_ticket(ticket, now);
            self.emit_diff(before);
            return Ok(());
        }
        if matches!(run.state.as_str(), "pr_open" | "merged") {
            return Err(EngineError::plain("A pull request already exists for this ticket."));
        }
        if !matches!(run.state.as_str(), "queued" | "running" | "publishing") {
            return Err(EngineError::plain("This ticket is not running."));
        }
        if run.trigger.starts_with("update:") {
            self.cancel_run(run.id);
            let _ = self.gate.revoke(run.id).await;
            let _ = self.cluster.delete_job(run.id).await;
            let _ = tokio::time::timeout(WORKSPACE_REMOVE_TIMEOUT, self.workspace.remove(run.id)).await;
            if run.state == "queued" {
                let _ = self.store.delete_run(run.id);
            } else {
                run.state = "pr_open".into();
                run.ended_at = now;
                run.updated_at = now;
                run.failure = "The update was stopped.".into();
                run.merge_note = "The update was stopped.".into();
                let _ = self.store.save_run(&run);
            }
            let _ = self
                .store
                .set_meta(&format!("messages_held:{ticket}"), "1");
            let _ = self.store.add_timeline(ticket, run.id, now, "Automatic update cancelled.");
            let _ = self.store.touch_ticket(ticket, now);
            self.emit_diff(before);
            return Ok(());
        }
        self.cancel_run(run.id);
        let mut pending_pr_lookup = false;
        if run.state == "publishing" {
            pending_pr_lookup = true;
            if run.branch.is_empty() {
                run.branch = format!("teeny-tiny/{}-{}", ticket, run.id);
            }
            let branch = run.branch.clone();
            let found = tokio::time::timeout(Duration::from_millis(500), self.forge.find_pr(&branch)).await;
            if let Ok(Ok(Some(pr))) = found {
                if matches!(pr.state, PrState::Open | PrState::Merged) {
                    run.pr_number = pr.number;
                    run.pr_url = pr.url.clone();
                    run.state = if pr.state == PrState::Merged { "merged".into() } else { "pr_open".into() };
                    run.ended_at = now;
                    run.updated_at = now;
                    let _ = self.store.save_run(&run);
                    self.remove_pending_pr_lookup(run.id);
                    let _ = self.store.add_timeline(
                        ticket,
                        run.id,
                        now,
                        &format!("Stop came too late: pull request #{} already exists.", pr.number),
                    );
                    let _ = self.store.touch_ticket(ticket, now);
                    let _ = self.gate.revoke(run.id).await;
                    let _ = tokio::time::timeout(WORKSPACE_REMOVE_TIMEOUT, self.workspace.remove(run.id)).await;
                    self.delete_job(run.id, Some(JOB_DELETE_TIMEOUT)).await;
                    self.emit_diff(before);
                    return Err(EngineError::plain("A pull request already exists for this ticket."));
                }
            }
        }
        if let Ok(Some(cur)) = self.store.run(run.id) {
            if matches!(cur.state.as_str(), "pr_open" | "merged") {
                self.remove_pending_pr_lookup(run.id);
                self.emit_diff(before);
                return Err(EngineError::plain("A pull request already exists for this ticket."));
            }
        }
        if let Ok(s) = self.gate.spent(run.id).await {
            run.cost_usd = Some(s);
        }
        run.state = "stopped".into();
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
        let _ = self.store.save_run(&run);
        if pending_pr_lookup {
            self.add_pending_pr_lookup(run.id, now);
        }
        let _ = self.store.clear_ticket_error(ticket, now);
        let text = if reason == "Run stopped by a person." {
            reason.to_string()
        } else {
            format!("Run stopped: {reason}")
        };
        let _ = self
            .store
            .set_meta(&format!("messages_held:{ticket}"), "1");
        let _ = self.store.add_timeline(ticket, run.id, now, &text);
        let _ = self.store.touch_ticket(ticket, now);
        let _ = self.gate.revoke(run.id).await;
        self.emit_diff(before);
        self.delete_job(run.id, Some(JOB_DELETE_TIMEOUT)).await;
        Ok(())
    }

    pub async fn retry(&self, ticket: u64) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let Some(latest) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no run to retry."));
        };
        if self.store.ticket(ticket).ok().flatten().is_some_and(|t| t.dismissed) {
            return Err(EngineError::plain("This ticket was dismissed."));
        }
        if matches!(latest.state.as_str(), "queued" | "running" | "publishing") {
            if latest.trigger.starts_with("retry:") {
                return Ok(());
            }
            return Err(EngineError::plain("This ticket is still running."));
        }
        if !matches!(latest.state.as_str(), "failed" | "stopped" | "no_pr") {
            return Err(EngineError::plain("This ticket cannot be retried."));
        }
        let settings = self.store.get_settings();
        let trigger = format!("retry:{ticket}:{}", latest.id);
        match self.store.create_run(
            ticket,
            &trigger,
            "queued",
            now,
            &settings.planner_model,
            &settings.implementer_model,
        ) {
            Ok(Some(run_id)) => {
                let _ = self
                    .store
                    .set_meta(&format!("messages_held:{ticket}"), "");
                let _ = self.store.set_dismissed(ticket, false, now);
                let _ = self.store.set_ci(ticket, false, false, now);
                let _ = self.store.clear_ticket_error(ticket, now);
                let _ = self.store.add_timeline(ticket, run_id, now, "Retry requested.");
                let _ = self.store.touch_ticket(ticket, now);
                let _ = self.prepare_run_config(run_id, now).await;
                self.emit_diff(before);
                Ok(())
            }
            Ok(None) => Ok(()),
            Err(e) => Err(EngineError::plain(format!("Could not save the retry: {e}"))),
        }
    }

    pub async fn answer(
        &self,
        ticket: u64,
        text: &str,
        id: &str,
        login: &str,
    ) -> Result<(), EngineError> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(EngineError::plain("An answer is required."));
        }
        if trimmed.chars().count() > 8000 {
            return Err(EngineError::plain("The answer is too long."));
        }
        let id = id.trim();
        if id.is_empty() {
            return Err(EngineError::plain("An answer id is required."));
        }
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        if let Ok(Some((existing_ticket, _))) = self.store.answer_by_id(id) {
            if existing_ticket == ticket {
                self.spawn_answer_comment(
                    ticket,
                    id.to_string(),
                    login.to_string(),
                    neutralize_person_text(trimmed),
                );
                return Ok(());
            }
            return Err(EngineError::plain("That answer id was already used."));
        }
        let _ = self.store.delete_queued_updates(ticket);
        let Some(trow) = self.store.ticket(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no run to answer."));
        };
        let Some(latest) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no run to answer."));
        };
        if !matches!(latest.state.as_str(), "question" | "no_pr" | "failed" | "stopped") {
            return Err(EngineError::plain("This ticket cannot be answered right now."));
        }
        let safe = neutralize_person_text(trimmed);
        let trigger = format!("answer:app:{}", id);
        let settings = self.store.get_settings();
        let saved = match self.store.save_answer_run(
            ticket,
            id,
            &trigger,
            login,
            &safe,
            "app",
            true,
            now,
            &settings.planner_model,
            &settings.implementer_model,
        ) {
            Ok(s) => s,
            Err(e) => return Err(EngineError::plain(format!("Could not save the answer: {e}"))),
        };
        if saved.wrong_ticket {
            return Err(EngineError::plain("That answer id was already used."));
        }
        if !saved.created {
            self.spawn_answer_comment(ticket, id.to_string(), login.to_string(), safe);
            return Ok(());
        }
        if latest.pr_number != 0 && !latest.branch.is_empty() {
            if matches!(self.forge.pr_state(latest.pr_number).await, Ok(PrState::Open)) {
                let _ = self
                    .store
                    .copy_followup_fields(saved.run, &latest, true, now);
            }
        }
        let _ = self
            .store
            .set_meta(&format!("messages_held:{ticket}"), "");
        let _ = self.store.set_dismissed(ticket, false, now);
        let _ = self.prepare_run_config(saved.run, now).await;
        if !self.store.paused() {
            self.start_queued(&settings, now);
        }
        self.emit_diff(before);
        let _ = trow;
        self.spawn_answer_comment(ticket, id.to_string(), login.to_string(), safe);
        Ok(())
    }

    pub async fn message(
        &self,
        ticket: u64,
        text: &str,
        id: &str,
        login: &str,
    ) -> Result<(), EngineError> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(EngineError::plain("A message is required."));
        }
        if trimmed.chars().count() > 8000 {
            return Err(EngineError::plain("The message is too long."));
        }
        let id = id.trim();
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let client_id = if id.is_empty() {
            format!(
                "msg-{}-{}",
                now,
                MESSAGE_ID_SEQ.fetch_add(1, Ordering::SeqCst) + 1
            )
        } else {
            id.to_string()
        };
        if let Ok(Some((existing_ticket, pending))) =
            self.store.message_by_client_id(&client_id)
        {
            if existing_ticket == ticket {
                if pending {
                    self.spawn_message_comment(
                        ticket,
                        client_id,
                        login.to_string(),
                        neutralize_person_text(trimmed),
                    );
                }
                return Ok(());
            }
            return Err(EngineError::plain("That message id was already used."));
        }
        let Some(_trow) = self.store.ticket(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no run to message."));
        };
        let Some(latest) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no run to message."));
        };
        let closed = self
            .store
            .timeline_for_ticket(ticket)
            .unwrap_or_default()
            .iter()
            .any(|e| e.text.contains("closed without merging"));
        if latest.state == "merged" || latest.state == "closed" || closed {
            return Err(EngineError::plain("This ticket is closed."));
        }
        if latest.state == "question" {
            return Err(EngineError::plain("This ticket has a question to answer."));
        }
        let safe = neutralize_person_text(trimmed);
        let active = matches!(
            latest.state.as_str(),
            "queued" | "running" | "publishing"
        );
        if active {
            let saved = match self.store.save_composer_message(
                ticket,
                &client_id,
                login,
                &safe,
                true,
                0,
                now,
            ) {
                Ok(s) => s,
                Err(e) => {
                    return Err(EngineError::plain(format!(
                        "Could not save the message: {e}"
                    )))
                }
            };
            if saved.wrong_ticket {
                return Err(EngineError::plain("That message id was already used."));
            }
            if !saved.created {
                if saved.pending_comment {
                    self.spawn_message_comment(
                        ticket,
                        client_id,
                        login.to_string(),
                        safe,
                    );
                }
                return Ok(());
            }
            self.emit_diff(before);
            self.spawn_message_comment(ticket, client_id, login.to_string(), safe);
            return Ok(());
        }
        if !matches!(
            latest.state.as_str(),
            "pr_open" | "failed" | "stopped" | "no_pr"
        ) {
            return Err(EngineError::plain(
                "This ticket cannot be messaged right now.",
            ));
        }
        let mut followup = latest.state == "pr_open";
        if latest.pr_number != 0 && latest.state != "pr_open" {
            match self.forge.pr_state(latest.pr_number).await {
                Ok(PrState::Open) => {
                    if !latest.branch.is_empty() {
                        followup = true;
                    }
                }
                Ok(PrState::Merged) | Ok(PrState::Closed) => {
                    return Err(EngineError::plain("This ticket's pull request is closed."));
                }
                Err(_) => {
                    if !latest.branch.is_empty() && latest.state != "no_pr" {
                        followup = true;
                    }
                }
            }
        }
        let _ = self.store.delete_queued_updates(ticket);
        let saved = match self.store.save_composer_message(
            ticket,
            &client_id,
            login,
            &safe,
            true,
            0,
            now,
        ) {
            Ok(s) => s,
            Err(e) => {
                return Err(EngineError::plain(format!(
                    "Could not save the message: {e}"
                )))
            }
        };
        if saved.wrong_ticket {
            return Err(EngineError::plain("That message id was already used."));
        }
        if !saved.created {
            if saved.pending_comment {
                self.spawn_message_comment(
                    ticket,
                    client_id,
                    login.to_string(),
                    safe,
                );
            }
            return Ok(());
        }
        let _ = self
            .store
            .set_meta(&format!("messages_held:{ticket}"), "");
        let settings = self.store.get_settings();
        let created = self.store.create_message_run(
            ticket,
            now,
            &settings.planner_model,
            &settings.implementer_model,
            if followup { Some(&latest) } else { None },
            followup,
        );
        let _ = self.store.set_dismissed(ticket, false, now);
        if created.ok().flatten().is_some() && !self.store.paused() {
            self.start_queued(&settings, now);
        }
        self.emit_diff(before);
        self.spawn_message_comment(ticket, client_id, login.to_string(), safe);
        Ok(())
    }

    pub(super) async fn start_conflict_fix(&self, latest: &RunRow, sha: &str, now: i64) -> bool {
        let ticket = latest.ticket;
        let trigger = format!("conflict:{}:{}", latest.id, sha);
        let settings = self.store.get_settings();
        let Some(run_id) = self
            .store
            .create_run(
                ticket,
                &trigger,
                "queued",
                now,
                &settings.planner_model,
                &settings.implementer_model,
            )
            .ok()
            .flatten()
        else {
            return false;
        };
        if let Ok(Some(mut newrun)) = self.store.run(run_id) {
            newrun.pr_number = latest.pr_number;
            newrun.pr_url = latest.pr_url.clone();
            newrun.branch = latest.branch.clone();
            newrun.head_sha = latest.head_sha.clone();
            newrun.mergeable = latest.mergeable;
            newrun.merge_state = latest.merge_state.clone();
            newrun.merge_note = latest.merge_note.clone();
            newrun.ci_state = latest.ci_state.clone();
            newrun.ci_url = latest.ci_url.clone();
            newrun.ci_note = latest.ci_note.clone();
            newrun.ci_has_workflows = latest.ci_has_workflows;
            newrun.summary = latest.summary.clone();
            newrun.result_title = latest.result_title.clone();
            newrun.result_reason = latest.result_reason.clone();
            newrun.merged_default_sha = latest.merged_default_sha.clone();
            newrun.head_by = latest.head_by.clone();
            let _ = self.store.save_run(&newrun);
        }
        let _ = self
            .store
            .add_timeline(ticket, run_id, now, "Conflict fix requested.");
        let _ = self.store.touch_ticket(ticket, now);
        if !self.store.paused() {
            self.start_queued(&settings, now);
        }
        true
    }

    pub async fn fix_conflict(&self, ticket: u64, sha: &str) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let Some(_trow) = self.store.ticket(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no pull request to fix."));
        };
        let Some(latest) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no pull request to fix."));
        };
        if latest.state != "pr_open" || latest.pr_number == 0 {
            return Err(EngineError::plain("This ticket has no open pull request to fix."));
        }
        if !self.factory_branch_ok(ticket, &latest.branch) {
            return Err(EngineError::plain(
                "This pull request was not opened by the factory for this ticket.",
            ));
        }
        if !is_conflict_state(latest.mergeable, &latest.merge_state) {
            return Err(EngineError::plain("This pull request has no merge conflict."));
        }
        if latest.head_sha != sha {
            return Err(EngineError::plain(
                "The branch changed since you looked. Review it again.",
            ));
        }
        let _ = self.start_conflict_fix(&latest, sha, now).await;
        self.emit_diff(before);
        Ok(())
    }

    pub async fn dismiss(&self, ticket: u64) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let Some(view) = self.ticket(ticket) else {
            return Err(EngineError::plain("This ticket has no run to dismiss."));
        };
        if view.group == "working" {
            return Err(EngineError::plain("A running ticket cannot be dismissed."));
        }
        if view.group == "done" {
            return Err(EngineError::plain("This ticket is already done."));
        }
        let _ = self.store.dismiss_many(&[ticket], now);
        self.emit_diff(before);
        Ok(())
    }

    pub(super) async fn drop_queue_entry(&self, q: &MergeQueueRow, reason: &str, now: i64) {
        let ticket = q.ticket;
        let _ = self.store.remove_merge_queue(ticket);
        let run_id = self
            .store
            .latest_run(ticket)
            .ok()
            .flatten()
            .map(|r| r.id)
            .unwrap_or(0);
        let _ = self
            .store
            .set_meta(&format!("queue_last_error:{ticket}"), reason);
        let _ = self
            .store
            .add_timeline(ticket, run_id, now, &format!("Merge queue: {reason}"));
        let _ = self.store.touch_ticket(ticket, now);
        self.announce(ticket);
    }

    pub(super) async fn finalize_queue_merged(&self, q: &MergeQueueRow, now: i64) {
        let ticket = q.ticket;
        if let Ok(Some(mut run)) = self.store.latest_run(ticket) {
            run.state = "merged".into();
            run.merged_by = q.login.clone();
            run.merge_note.clear();
            run.failure.clear();
            run.ci_waiting = false;
            run.ci_working = false;
            run.ci_started_at = 0;
            run.ended_at = if run.ended_at > 0 { run.ended_at } else { now };
            run.updated_at = now;
            let _ = self.store.save_run(&run);
            let _ = self.store.set_dismissed(ticket, false, now);
            let _ = self.store.add_timeline(
                ticket,
                run.id,
                now,
                &format!("Merged by {}.", q.login),
            );
            let _ = self.store.set_meta(&format!("ci_hold_note:{ticket}"), "");
            let _ = self.store.touch_ticket(ticket, now);
        }
        let _ = self.store.remove_merge_queue(ticket);
        let _ = self
            .store
            .set_meta(&format!("queue_last_error:{ticket}"), "");
        self.announce(ticket);
        let _ = self.poll_default_branch(now).await;
        let settings = self.store.get_settings();
        self.start_queued(&settings, now);
    }

    pub(super) fn maybe_fill_pr_stats(&self) {
        let tickets = match self.store.all_tickets() {
            Ok(t) => t,
            Err(_) => return,
        };
        let mut candidates = Vec::new();
        for t in tickets {
            let Ok(Some(run)) = self.store.latest_run(t.number) else {
                continue;
            };
            if run.pr_number == 0 || (run.additions.is_some() && run.deletions.is_some()) {
                continue;
            }
            let key = format!("pr_stats_done:{}:{}", t.number, run.pr_number);
            if self.store.get_meta(&key) == "1" {
                continue;
            }
            candidates.push((t.number, run.pr_number));
        }
        if candidates.is_empty() {
            return;
        }
        self.spawn_keyed("prstats".into(), move |e| async move {
            for (ticket, pr_number) in candidates {
                if let Ok(details) = e.forge.pr_details(pr_number).await {
                    if details.additions.is_some() || details.deletions.is_some() {
                        if let Ok(Some(mut run)) = e.store.latest_run(ticket) {
                            if run.pr_number == pr_number {
                                if details.additions.is_some() {
                                    run.additions = details.additions;
                                }
                                if details.deletions.is_some() {
                                    run.deletions = details.deletions;
                                }
                                let _ = e.store.save_run(&run);
                                let _ = e.store.touch_ticket(ticket, now_unix());
                                e.announce(ticket);
                            }
                        }
                    }
                }
                let _ = e
                    .store
                    .set_meta(&format!("pr_stats_done:{}:{}", ticket, pr_number), "1");
            }
        });
    }
}
