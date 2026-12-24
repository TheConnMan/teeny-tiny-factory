use super::*;

impl Engine {
    pub(super) async fn ensure_marker_comment(
        &self,
        ticket: u64,
        marker: &str,
        body: &str,
    ) -> Result<Comment, String> {
        if let Some(c) = self.tracker.find_comment(ticket, marker).await? {
            let own = self.tracker.own_login().await.unwrap_or_default();
            if c.is_bot && !own.is_empty() && c.author.eq_ignore_ascii_case(&own) {
                return Ok(c);
            }
        }
        let full = cap_chars(&format!("{marker}\n{body}"), PR_BODY_MAX);
        self.tracker.post_comment(ticket, &full).await
    }

    pub(super) async fn ensure_comment(
        &self,
        ticket: u64,
        run: u64,
        kind: &str,
        body: &str,
    ) -> Result<Comment, String> {
        let marker = format!("<!-- tf:run:{run}:{kind} -->");
        self.ensure_marker_comment(ticket, &marker, body).await
    }

    pub(super) fn pending_failure_comments(&self) -> Vec<u64> {
        serde_json::from_str(&self.store.get_meta(PENDING_FAILURE_COMMENTS)).unwrap_or_default()
    }

    pub(super) fn add_pending_failure_comment(&self, run: u64) {
        let mut ids = self.pending_failure_comments();
        if !ids.contains(&run) {
            ids.push(run);
            let _ = self.store.set_meta(PENDING_FAILURE_COMMENTS, &serde_json::to_string(&ids).unwrap_or_default());
        }
    }

    pub(super) fn remove_pending_failure_comment(&self, run: u64) {
        let mut ids = self.pending_failure_comments();
        if ids.contains(&run) {
            ids.retain(|id| *id != run);
            let _ = self.store.set_meta(PENDING_FAILURE_COMMENTS, &serde_json::to_string(&ids).unwrap_or_default());
        }
    }

    pub(super) fn retry_pending_failure_comments(&self) {
        for id in self.pending_failure_comments() {
            let Ok(Some(run)) = self.store.run(id) else {
                self.remove_pending_failure_comment(id);
                continue;
            };
            if run.state != "failed" {
                self.remove_pending_failure_comment(id);
                continue;
            }
            if self.inflight.lock().unwrap().contains(&format!("run:{id}")) {
                continue;
            }
            let body = if run.failure.trim().is_empty() {
                "The run failed.".to_string()
            } else {
                run.failure.clone()
            };
            let ticket = run.ticket;
            self.spawn_keyed(format!("comment:{id}"), move |e| async move {
                if e.ensure_comment(ticket, id, "failed", &body).await.is_ok() {
                    e.remove_pending_failure_comment(id);
                    e.announce(ticket);
                }
            });
        }
    }

    pub(super) fn retry_pending_answer_comments(&self) {
        let pending = self.store.pending_answer_comments().unwrap_or_default();
        for (id, ticket, name, text, _comment_id, _marker) in pending {
            if self.inflight.lock().unwrap().contains(&format!("answer-comment:{id}")) {
                continue;
            }
            self.spawn_keyed(format!("answer-comment:{id}"), move |e| async move {
                if e.post_answer_comment(ticket, &id, &name, &text).await {
                    e.announce(ticket);
                }
            });
        }
    }

    pub(super) async fn find_marker_comment_for_person(
        &self,
        ticket: u64,
        marker: &str,
        name: &str,
    ) -> Option<Comment> {
        let stored_id = self.store.comment_id_for_marker(marker).unwrap_or(0);
        let own = self.tracker.own_login().await.unwrap_or_default();
        let settings = self.store.get_settings();
        let comments = self.tracker.comments(ticket).await.ok()?;
        comments.into_iter().find(|c| {
            if !c.body.contains(marker) {
                return false;
            }
            let author_ok = (!own.is_empty() && c.author.eq_ignore_ascii_case(&own))
                || (c.author.eq_ignore_ascii_case(name) && is_allowed(&settings, &c.author));
            if !author_ok {
                return false;
            }
            stored_id == 0 || c.id == stored_id
        })
    }

    pub(super) fn ask_github_signin_again(&self, ticket: u64) {
        let text = "Sign in with GitHub again on the page to post your comments as yourself.";
        let timeline = self.store.timeline_for_ticket(ticket).unwrap_or_default();
        if timeline.iter().any(|e| e.text == text) {
            return;
        }
        let now = now_unix();
        let run = self
            .store
            .latest_run(ticket)
            .ok()
            .flatten()
            .map(|r| r.id)
            .unwrap_or(0);
        let _ = self.store.add_timeline(ticket, run, now, text);
        let _ = self.store.touch_ticket(ticket, now);
    }

    pub(super) async fn post_answer_comment(&self, ticket: u64, id: &str, name: &str, text: &str) -> bool {
        let marker = format!("<!-- tf:answer:{} -->", id);
        let _ = self.store.prepare_answer_comment(id, &marker);
        if let Some(c) = self
            .find_marker_comment_for_person(ticket, &marker, name)
            .await
        {
            let _ = self.store.record_answer_comment(id, c.id, &marker);
            return true;
        }
        let plain = format!("{}\n\n{}", text.trim_end(), marker);
        let mut fallback_notice = false;
        match self.tracker.post_comment_as(ticket, &plain, name).await {
            Ok(Some(c)) => {
                let _ = self.store.record_answer_comment(id, c.id, &marker);
                return true;
            }
            Ok(None) => {}
            Err(_) => {
                if let Some(c) = self
                    .find_marker_comment_for_person(ticket, &marker, name)
                    .await
                {
                    let _ = self.store.record_answer_comment(id, c.id, &marker);
                    return true;
                }
                fallback_notice = true;
            }
        }
        let quote = text
            .lines()
            .map(|line| format!("> {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let body = format!("**{}** answered in the factory:\n\n{}", name, quote);
        match self.ensure_marker_comment(ticket, &marker, &body).await {
            Ok(c) => {
                let _ = self.store.record_answer_comment(id, c.id, &marker);
                if fallback_notice {
                    self.ask_github_signin_again(ticket);
                }
                true
            }
            Err(_) => false,
        }
    }

    pub(super) fn spawn_answer_comment(&self, ticket: u64, id: String, name: String, text: String) {
        let key = format!("answer-comment:{id}");
        self.spawn_keyed(key, move |e| async move {
            if e.post_answer_comment(ticket, &id, &name, &text).await {
                e.announce(ticket);
            }
        });
    }

    pub(super) fn retry_pending_message_comments(&self) {
        let pending = self.store.pending_message_comments().unwrap_or_default();
        for (id, ticket, name, text, _comment_id, _marker) in pending {
            let key = format!("message-comment:{}", safe_message_id(&id));
            if self.inflight.lock().unwrap().contains(&key) {
                continue;
            }
            self.spawn_keyed(key, move |e| async move {
                if e.post_message_comment(ticket, &id, &name, &text).await {
                    e.announce(ticket);
                }
            });
        }
    }

    pub(super) async fn post_message_comment(&self, ticket: u64, id: &str, name: &str, text: &str) -> bool {
        let marker = format!("<!-- tf:message:{} -->", safe_message_id(id));
        let _ = self.store.prepare_message_comment(id, &marker);
        if let Some(c) = self
            .find_marker_comment_for_person(ticket, &marker, name)
            .await
        {
            let _ = self.store.record_message_comment(id, c.id, &marker);
            return true;
        }
        let plain = format!("{}\n\n{}", text.trim_end(), marker);
        let mut fallback_notice = false;
        match self.tracker.post_comment_as(ticket, &plain, name).await {
            Ok(Some(c)) => {
                let _ = self.store.record_message_comment(id, c.id, &marker);
                return true;
            }
            Ok(None) => {}
            Err(_) => {
                if let Some(c) = self
                    .find_marker_comment_for_person(ticket, &marker, name)
                    .await
                {
                    let _ = self.store.record_message_comment(id, c.id, &marker);
                    return true;
                }
                fallback_notice = true;
            }
        }
        let quote = text
            .lines()
            .map(|line| format!("> {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let body = format!("**{}** sent a message in the factory:\n\n{}", name, quote);
        match self.ensure_marker_comment(ticket, &marker, &body).await {
            Ok(c) => {
                let _ = self.store.record_message_comment(id, c.id, &marker);
                if fallback_notice {
                    self.ask_github_signin_again(ticket);
                }
                true
            }
            Err(_) => false,
        }
    }

    pub(super) fn spawn_message_comment(&self, ticket: u64, id: String, name: String, text: String) {
        let key = format!("message-comment:{}", safe_message_id(&id));
        self.spawn_keyed(key, move |e| async move {
            if e.post_message_comment(ticket, &id, &name, &text).await {
                e.announce(ticket);
            }
        });
    }

    pub(super) async fn maybe_start_waiting_message_runs(&self, now: i64) {
        let tickets = self.store.tickets_with_waiting_messages().unwrap_or_default();
        for ticket in tickets {
            if self
                .store
                .get_meta(&format!("messages_held:{ticket}"))
                == "1"
            {
                continue;
            }
            let Ok(Some(latest)) = self.store.latest_run(ticket) else {
                continue;
            };
            if !matches!(
                latest.state.as_str(),
                "pr_open" | "question" | "no_pr" | "failed"
            ) {
                continue;
            }
            let active = self
                .store
                .active_runs()
                .unwrap_or_default()
                .iter()
                .any(|r| r.ticket == ticket);
            if active {
                continue;
            }
            self.start_waiting_message_run(&latest, now).await;
        }
    }

    pub(super) async fn start_waiting_message_run(&self, latest: &RunRow, now: i64) -> bool {
        let ticket = latest.ticket;
        if latest.ci_waiting {
            return false;
        }
        if !self
            .store
            .tickets_with_waiting_messages()
            .unwrap_or_default()
            .contains(&ticket)
        {
            return false;
        }
        if self
            .store
            .get_meta(&format!("messages_held:{ticket}"))
            == "1"
        {
            return false;
        }
        let mut followup = latest.state == "pr_open";
        if latest.pr_number != 0 && latest.state != "pr_open" {
            match self.forge.pr_state(latest.pr_number).await {
                Ok(PrState::Open) => {
                    if !latest.branch.is_empty() {
                        followup = true;
                    }
                }
                Ok(PrState::Merged) | Ok(PrState::Closed) => return false,
                Err(_) => {
                    if !latest.branch.is_empty() && latest.state != "no_pr" {
                        followup = true;
                    }
                }
            }
        }
        let _ = self.store.delete_queued_updates(ticket);
        let settings = self.store.get_settings();
        let created = self.store.create_message_run(
            ticket,
            now,
            &settings.planner_model,
            &settings.implementer_model,
            if followup { Some(latest) } else { None },
            followup,
        );
        let created = match created {
            Ok(Some(id)) => id,
            _ => return false,
        };
        let _ = self.store.set_meta(&format!("messages_held:{ticket}"), "");
        let _ = self.store.set_dismissed(ticket, false, now);
        if !self.store.paused() {
            self.start_queued(&settings, now);
        }
        let _ = created;
        self.announce(ticket);
        true
    }

    pub(super) async fn handle_state_error(&self, run: RunRow, err: &str, now: i64, since: i64) {
        if is_permanent_port_error(err) || now.saturating_sub(since) >= PORT_ERROR_DEADLINE_SECS {
            self.fail_run(run, err, now).await;
        } else {
            self.note_ticket_error(run.ticket, err, now);
        }
    }

    pub(super) fn advance_running(&self, now: i64) {
        let runs = match self.store.runs_in_state("running") {
            Ok(r) => r,
            Err(_) => return,
        };
        for run in runs {
            if self.is_cancelled(run.id) {
                continue;
            }
            let ticket = run.ticket;
            let run_id = run.id;
            self.spawn_keyed(format!("run:{run_id}"), move |e| async move {
                e.advance_running_run(run, now).await;
                e.announce(ticket);
            });
        }
    }

    pub(super) async fn advance_running_run(&self, mut run: RunRow, now: i64) {
        if self.is_cancelled(run.id) {
            return;
        }
        if self.remaining_time(&run, now) == 0 {
            let limit = format_timeout(self.workflow_timeout(run.id));
            self.fail_run(run, &format!("The run hit the {limit} time limit."), now).await;
            return;
        }
        if let Ok(Some(t)) = self.store.ticket(run.ticket) {
            if now < t.next_retry_at {
                return;
            }
        }
        let progress_key = format!("job_progress:{}", run.id);
        let offset = self.store.get_meta(&format!("job_log_offset:{}", run.id)).parse().ok();
        let mut idx = self.store.max_log_index(run.id).unwrap_or(0);
        let since = idx.saturating_sub(offset.unwrap_or(0));
        let Some(logs_res) = self.cancellable(run.id, self.cluster.logs(run.id, since)).await else {
            return;
        };
        match logs_res {
            Ok(lines) => {
                if lines.iter().any(|line| !line.trim().is_empty()) {
                    let _ = self.store.set_meta(&progress_key, &now.to_string());
                }
                for line in lines {
                    idx += 1;
                    self.process_log_line(&run, &line, idx, now);
                }
                if let Ok(Some(fresh)) = self.store.run(run.id) {
                    run.steps = fresh.steps;
                }
            }
            Err(e) => {
                self.note_ticket_error(run.ticket, &e, now);
                return;
            }
        }
        if self.is_cancelled(run.id) {
            return;
        }
        let Some(status_res) = self.cancellable(run.id, self.cluster.job_status(run.id)).await else {
            return;
        };
        let status = match status_res {
            Ok(s) => s,
            Err(e) => {
                self.note_ticket_error(run.ticket, &e, now);
                return;
            }
        };
        if self.is_cancelled(run.id) {
            return;
        }
        // The job may have been collected after atomically writing its final result.
        if matches!(status, JobStatus::Failed(_))
            || (status == JobStatus::Missing && is_workflow_trigger(&run.trigger) && !run.followup)
        {
            match self.cancellable(run.id, self.workspace.read_result(run.id)).await {
                Some(Ok(Some(_))) => return self.finish_run(run, now).await,
                Some(Err(e)) => return self.note_ticket_error(run.ticket, &e, now),
                None => return,
                Some(Ok(None)) => {}
            }
        }
        let last_progress = self.store.get_meta(&progress_key).parse()
            .unwrap_or_else(|_| run.started_at.unwrap_or(now));
        if matches!(status, JobStatus::Pending | JobStatus::Running | JobStatus::Missing)
            && now.saturating_sub(last_progress) >= self.time_limit_secs
        {
            self.fail_run(run, "The agent stopped making progress.", now).await;
            return;
        }
        match status {
            JobStatus::Pending | JobStatus::Running => {
                self.refresh_cost(&mut run, now).await;
                if self.is_cancelled(run.id) {
                    return;
                }
                self.clear_ticket_error(run.ticket, now);
            }
            JobStatus::Missing => {
                if offset.is_none() || run.gate_token.is_empty() {
                    let cap = self.store.get_settings().spend_limit_usd;
                    self.start_run_job(run.id, cap, now).await;
                    return;
                }
                let key = format!("job_losses:{}", run.id);
                let losses = self.store.get_meta(&key).parse::<u32>().unwrap_or(0);
                if losses >= 3 {
                    self.fail_run(run, "The agent was lost repeatedly.", now).await;
                    return;
                }
                if self.store.set_meta(&key, &(losses + 1).to_string()).is_err() {
                    self.note_ticket_error(run.ticket, "Could not record the agent restart.", now);
                    return;
                }
                self.dispatch_job(run, now).await;
            }
            JobStatus::Failed(reason) if matches!(reason.as_str(), "evicted" | "crashed") => {
                // Wait for deletion to finish before reusing the job name.
                if let Err(e) = self.cluster.delete_job(run.id).await {
                    self.note_ticket_error(run.ticket, &e, now);
                }
            }
            JobStatus::Failed(reason) => {
                let note = if reason.to_ascii_lowercase().contains("timed out") {
                    let limit = format_timeout(self.workflow_timeout(run.id));
                    format!("The run hit the {limit} time limit.")
                } else {
                    reason
                };
                self.fail_run(run, &note, now).await;
            }
            JobStatus::Succeeded => self.finish_run(run, now).await,
        }
    }
}
