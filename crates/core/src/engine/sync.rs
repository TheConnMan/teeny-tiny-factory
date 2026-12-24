use super::*;

impl Engine {
    pub async fn tick(&self) -> Result<(), String> {
        let now = {
            let _guard = self.lock.lock().await;
            let now = now_unix();
            let settings = self.store.get_settings();
            let paused = self.store.paused();
            let before = self.tickets();

            self.backfill_ended_run_steps();
            self.poll_issues(&settings, now, !paused);
            if !paused {
                self.poll_answers(&settings, now);
            }
            self.wait_background().await;
            self.prepare_queued_configs(now).await;
            let _ = self.refresh_base_branch().await;
            self.poll_prs(now);
            self.wait_background().await;
            let _ = self.poll_default_branch(now).await;
            self.advance_ci(now).await;
            self.advance_merge_queue(now).await;
            if !paused {
                self.start_queued(&settings, now);
            }
            self.advance_running(now);
            self.advance_publishing(now);
            self.maybe_start_waiting_message_runs(now).await;
            if !paused {
                self.start_queued(&settings, now);
            }
            if !paused {
                self.maybe_ci(now);
            }
            self.maybe_fill_pr_stats();
            self.retry_pending_failure_comments();
            self.retry_pending_answer_comments();
            self.retry_pending_message_comments();
            self.retry_pending_pr_lookups(now);
            self.wait_background().await;
            self.emit_diff(before);
            now
        };
        self.retry_pending_job_deletes().await;
        self.cleanup_ended(now).await;
        Ok(())
    }

    /// Fast path for the factory's separate loop: pull new pod log lines and
    /// job status about once a second, without the GitHub polls in tick().
    pub async fn tick_fast(&self) -> Result<(), String> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        self.advance_running(now);
        self.advance_publishing(now);
        self.maybe_start_waiting_message_runs(now).await;
        self.emit_diff(before);
        Ok(())
    }

    pub(super) fn note_global_error(&self, err: &str, now: i64) {
        let count: i64 = self.store.get_meta("poll_error_count").parse().unwrap_or(0) + 1;
        let next = now + backoff_secs(count, self.retry_base_secs);
        let plain = plain_reason(err);
        let _ = self.store.set_meta("poll_error_count", &count.to_string());
        let _ = self.store.set_meta("poll_next_retry", &next.to_string());
        let _ = self.store.set_meta("poll_last_error", &plain);
        if count == 3 {
            if let Ok(tickets) = self.store.all_tickets() {
                for t in tickets {
                    let run = self.store.latest_run(t.number).ok().flatten().map(|r| r.id).unwrap_or(0);
                    let _ = self.store.add_timeline(t.number, run, now, &format!("Outside error: {plain}"));
                    let _ = self.store.touch_ticket(t.number, now);
                }
            }
        }
    }

    pub(super) fn clear_global_error(&self) {
        if self.store.get_meta("poll_error_count") != "0" && !self.store.get_meta("poll_error_count").is_empty() {
            let _ = self.store.set_meta("poll_error_count", "0");
            let _ = self.store.set_meta("poll_next_retry", "0");
            let _ = self.store.set_meta("poll_last_error", "");
        }
    }

    pub(super) fn note_ticket_error(&self, ticket: u64, err: &str, now: i64) {
        let Ok(Some(t)) = self.store.ticket(ticket) else {
            return;
        };
        let count = t.error_count + 1;
        let next = now + backoff_secs(count, self.retry_base_secs);
        let plain = plain_reason(err);
        let _ = self.store.set_ticket_error(ticket, count, next, &plain, now);
        if count == 3 {
            let run = self.store.latest_run(ticket).ok().flatten().map(|r| r.id).unwrap_or(0);
            let _ = self.store.add_timeline(ticket, run, now, &format!("Outside error: {plain}"));
        }
    }

    pub(super) fn note_ci_error(&self, ticket: u64, err: &str, now: i64) {
        let Ok(Some(t)) = self.store.ticket(ticket) else {
            return;
        };
        let plain = plain_reason(err);
        let run = self.store.latest_run(ticket).ok().flatten().map(|r| r.id).unwrap_or(0);
        let key = format!("ci_errors:{ticket}");
        let mut seen: Vec<String> = serde_json::from_str(&self.store.get_meta(&key)).unwrap_or_default();
        let fresh = !seen.contains(&plain);
        if fresh {
            seen.push(plain.clone());
            let _ = self.store.set_meta(&key, &serde_json::to_string(&seen).unwrap_or_default());
        }
        if is_permanent_port_error(err) {
            if fresh {
                let _ = self.store.add_timeline(ticket, run, now, &format!("CI push failed: {plain}"));
            }
            let _ = self.store.set_ticket_error(ticket, 0, 0, &plain, now);
            let _ = self.store.set_ci(ticket, false, false, now);
            return;
        }
        let count = t.error_count + 1;
        let next = now + backoff_secs(count, self.retry_base_secs);
        let _ = self.store.set_ticket_error(ticket, count, next, &plain, now);
        if fresh {
            let _ = self.store.add_timeline(ticket, run, now, &format!("CI push failed: {plain}. Retrying."));
        }
    }

    pub(super) fn clear_ticket_error(&self, ticket: u64, now: i64) {
        if let Ok(Some(t)) = self.store.ticket(ticket) {
            if t.error_count != 0 || !t.last_error.is_empty() {
                let _ = self.store.clear_ticket_error(ticket, now);
            }
        }
    }

    pub(super) fn factory_branch_ok(&self, ticket: u64, branch: &str) -> bool {
        if branch.is_empty() {
            return false;
        }
        let Ok(runs) = self.store.runs_for_ticket(ticket) else {
            return false;
        };
        runs.iter().any(|r| {
            !r.trigger.starts_with("conflict:")
                && !r.trigger.starts_with("update:")
                && format!("teeny-tiny/{}-{}", ticket, r.id) == branch
        })
    }

    pub(super) fn note_usage_limit(&self, _run: &RunRow, raw: &str, now: i64) {
        let until = usage_limit_reset_unix(raw, now).unwrap_or(now + 3600).max(now + 1);
        let prev: i64 = self.store.get_meta("usage_limit_until").parse().unwrap_or(0);
        let _ = self
            .store
            .set_meta("usage_limit_until", &until.max(prev).to_string());
    }

    pub(super) fn record_factory_head(&self, ticket: u64, sha: &str) {
        if sha.is_empty() {
            return;
        }
        let key = format!("factory_heads:{ticket}");
        let mut heads: Vec<String> =
            serde_json::from_str(&self.store.get_meta(&key)).unwrap_or_default();
        if !heads.iter().any(|h| h == sha) {
            heads.push(sha.to_string());
            if heads.len() > 20 {
                let start = heads.len() - 20;
                heads.drain(..start);
            }
            let _ = self.store.set_meta(&key, &serde_json::to_string(&heads).unwrap_or_default());
        }
    }

    pub(super) fn known_old_factory_head(&self, run: &RunRow, sha: &str) -> bool {
        if sha.is_empty() || sha == run.head_sha {
            return false;
        }
        if !run.prev_head_sha.is_empty()
            && sha == run.prev_head_sha
            && run.head_sha != run.prev_head_sha
        {
            return true;
        }
        let key = format!("factory_heads:{}", run.ticket);
        let heads: Vec<String> = serde_json::from_str(&self.store.get_meta(&key)).unwrap_or_default();
        heads.iter().any(|h| h == sha) && heads.iter().any(|h| h == &run.head_sha)
    }

    pub(super) fn remember_factory_head(&self, run: &RunRow, sha: &str) {
        let ticket = run.ticket;
        let old = run.head_sha.clone();
        let prev = run.prev_head_sha.clone();
        self.record_factory_head(ticket, &old);
        self.record_factory_head(ticket, &prev);
        self.record_factory_head(ticket, sha);
    }

    pub(super) fn mark_head_other(&self, run: &mut RunRow, now: i64) {
        let key = format!("head_by_other:{}", run.ticket);
        let already = self.store.get_meta(&key) == "1";
        run.head_by = "other".into();
        let _ = self.store.set_meta(&key, "1");
        if !already {
            let _ = self.store.delete_queued_updates(run.ticket);
            let _ = self.store.add_timeline(
                run.ticket,
                run.id,
                now,
                "A commit by someone else stopped automatic updates for this pull request.",
            );
        }
    }

    pub(super) async fn poll_default_branch(&self, now: i64) -> bool {
        let _ = self.refresh_base_branch().await;
        let head = match self.forge.default_head().await {
            Ok(h) if !h.is_empty() => h,
            _ => return false,
        };
        let prev = self.store.get_meta("default_head");
        let mut changed_at: i64 = self.store.get_meta("default_head_at").parse().unwrap_or(0);
        if prev.is_empty() {
            let _ = self.store.set_meta("default_head", &head);
            let _ = self.store.set_meta("default_head_at", &(now - 5).to_string());
            changed_at = now - 5;
        } else if prev != head {
            let _ = self.store.set_meta("default_head", &head);
            let _ = self.store.set_meta("default_head_at", &now.to_string());
            changed_at = now;
        } else if changed_at == 0 {
            let _ = self.store.set_meta("default_head_at", &(now - 5).to_string());
            changed_at = now - 5;
        }
        if now - changed_at < 5 {
            return false;
        }
        if self.store.paused() {
            return false;
        }
        let usage_until: i64 = self.store.get_meta("usage_limit_until").parse().unwrap_or(0);
        if usage_until > 0 && now < usage_until {
            return false;
        }
        self.auto_update_sweep(now).await
    }

    pub(super) async fn auto_update_sweep(&self, now: i64) -> bool {
        if self.store.paused() || self.store.get_settings().update_prs != "always" {
            return false;
        }
        let default_head = self.store.get_meta("default_head");
        if default_head.is_empty() {
            return false;
        }
        let active_tickets: HashSet<u64> = self
            .store
            .active_runs()
            .unwrap_or_default()
            .iter()
            .map(|r| r.ticket)
            .collect();
        let mut open_runs = self.store.runs_in_state("pr_open").unwrap_or_default();
        open_runs.sort_by_key(|r| r.ticket);
        let mut changed = false;
        for latest in open_runs {
            let ticket = latest.ticket;
            if latest.state != "pr_open"
                || latest.pr_number == 0
                || latest.head_sha.is_empty()
                || latest.branch.is_empty()
            {
                continue;
            }
            if !self.factory_branch_ok(ticket, &latest.branch) {
                continue;
            }
            if latest.head_by == "other"
                || self.store.get_meta(&format!("head_by_other:{}", ticket)) == "1"
                || active_tickets.contains(&ticket)
                || self.store.merge_queue_for(ticket).ok().flatten().is_some()
            {
                continue;
            }
            if latest.merged_default_sha == default_head || latest.base_sha == default_head {
                continue;
            }
            if is_conflict_state(latest.mergeable, &latest.merge_state) {
                continue;
            }
            let fail_key = format!(
                "update_failed:{}:{}:{}",
                ticket, default_head, latest.head_sha
            );
            if self.store.get_meta(&fail_key) == "1" {
                continue;
            }
            match self
                .forge
                .update_branch(latest.pr_number, &latest.head_sha)
                .await
            {
                Ok(()) => {
                    let mut run = latest.clone();
                    let mut new_head = String::new();
                    if let Ok(details) = self.forge.pr_details(run.pr_number).await {
                        if !details.head_sha.is_empty() && details.head_sha != run.head_sha {
                            new_head = details.head_sha.clone();
                        }
                        run.mergeable = details.mergeable;
                        run.merge_state = details.merge_state.clone();
                        run.merge_note = merge_note_from(
                            details.mergeable,
                            &details.merge_state,
                            &self.cached_base_branch(),
                        );
                        if details.additions.is_some() {
                            run.additions = details.additions;
                        }
                        if details.deletions.is_some() {
                            run.deletions = details.deletions;
                        }
                    }
                    if !new_head.is_empty() {
                        run.prev_head_sha = run.head_sha.clone();
                        run.head_sha = new_head;
                        self.remember_factory_head(&run, &run.head_sha);
                    }
                    run.merged_default_sha = default_head.clone();
                    run.head_by = "factory".into();
                    run.failure.clear();
                    run.updated_at = now;
                    let _ = self.store.save_run(&run);
                    let _ = self
                        .store
                        .set_meta(&format!("update_error:{}", ticket), "");
                    let base_branch = self.cached_base_branch();
                    let _ = self.store.add_timeline(
                        ticket,
                        run.id,
                        now,
                        &format!("Updated with {base_branch}."),
                    );
                    let _ = self
                        .finish_pr_change(&mut run, false, false, true, now)
                        .await;
                    let _ = self.store.touch_ticket(ticket, now);
                    changed = true;
                }
                Err(e) => {
                    if let Ok(details) = self.forge.pr_details(latest.pr_number).await {
                        if let Ok(Some(mut run)) = self.store.latest_run(ticket) {
                            if run.id == latest.id {
                                run.mergeable = details.mergeable;
                                run.merge_state = details.merge_state.clone();
                                run.merge_note = merge_note_from(
                                    details.mergeable,
                                    &details.merge_state,
                                    &self.cached_base_branch(),
                                );
                                run.updated_at = now;
                                let _ = self.store.save_run(&run);
                            }
                        }
                    }
                    let base_branch = self.cached_base_branch();
                    let note = format!(
                        "Could not update with {base_branch}: {}",
                        plain_reason(&e).trim_end_matches('.')
                    );
                    let _ = self
                        .store
                        .set_meta(&format!("update_error:{}", ticket), &note);
                    let _ = self.store.add_timeline(
                        ticket,
                        latest.id,
                        now,
                        &format!("Update failed: {note}."),
                    );
                    let _ = self.store.set_meta(&fail_key, "1");
                    let _ = self.store.touch_ticket(ticket, now);
                }
            }
        }
        changed
    }

    pub(super) fn poll_issues(&self, settings: &Settings, now: i64, accept_new: bool) {
        let next_retry: i64 = self.store.get_meta("poll_next_retry").parse().unwrap_or(0);
        if now < next_retry {
            return;
        }
        let settings = settings.clone();
        self.spawn_keyed("poll".into(), move |e| async move {
            match e.forge.list_labelled_issues(&settings.label).await {
                Ok(issues) => {
                    e.clear_global_error();
                    let present: HashSet<u64> = issues.iter().map(|i| i.number).collect();
                    for issue in issues {
                        if e.store.ticket(issue.number).ok().flatten().is_some() {
                            let _ = e.store.upsert_issue(&issue, now);
                        }
                        if accept_new {
                            e.accept_issue(&settings, issue, now).await;
                        }
                    }
                    if let Ok(active) = e.store.active_runs() {
                        for run in active {
                            if !present.contains(&run.ticket) {
                                let _ = e.stop_ticket(run.ticket, "Label removed or ticket closed.").await;
                            }
                        }
                    }
                }
                Err(err) => e.note_global_error(&err, now),
            }
        });
    }

    pub(super) async fn accept_issue(&self, settings: &Settings, issue: Issue, now: i64) {
        let Some(ev) = issue.label_event.as_ref() else {
            return;
        };
        if !is_allowed(settings, &ev.actor) {
            return;
        }
        let trigger = format!("label:{}", ev.id);
        let _ = self.store.upsert_issue(&issue, now);
        let _ = self.store.set_started_by(issue.number, &ev.actor);
        match self.store.create_run(
            issue.number,
            &trigger,
            "queued",
            now,
            &settings.planner_model,
            &settings.implementer_model,
        ) {
            Ok(Some(run_id)) => {
                let _ = self.store.delete_queued_updates(issue.number);
                let _ = self.store.add_timeline(
                    issue.number,
                    run_id,
                    now,
                    &format!("Label from @{} accepted.", ev.actor),
                );
                let _ = self.store.touch_ticket(issue.number, now);
            }
            Ok(None) => {}
            Err(_) => {}
        }
    }

    pub(super) fn trusted_tf_marker(
        &self,
        ticket: u64,
        c: &Comment,
        settings: &Settings,
        own_login: &str,
    ) -> bool {
        if !c.body.contains("<!-- tf:") {
            return false;
        }
        if !own_login.is_empty() && c.author.eq_ignore_ascii_case(own_login) {
            return true;
        }
        if c.is_bot || !is_allowed(settings, &c.author) {
            return false;
        }
        self.store
            .trusted_stored_marker(ticket, c.id, &c.body)
            .unwrap_or(false)
    }

    pub(super) fn poll_answers(&self, settings: &Settings, now: i64) {
        let tickets = match self.store.all_tickets() {
            Ok(t) => t,
            Err(_) => return,
        };
        for t in tickets {
            if t.dismissed || now < t.next_retry_at {
                continue;
            }
            let Ok(Some(latest)) = self.store.latest_run(t.number) else {
                continue;
            };
            let no_pr = latest.state == "no_pr";
            if latest.state != "question" && !no_pr {
                continue;
            }
            let settings = settings.clone();
            let ticket = t.number;
            self.spawn_keyed(format!("answer:{ticket}"), move |e| async move {
                let outcome = match e.forge.comments(ticket).await {
                    Ok(comments) => {
                        let own_login = e.forge.own_login().await.unwrap_or_default();
                        let no_pr_marker = format!("<!-- tf:run:{}:no_pr -->", latest.id);
                        let no_pr_floor = comments
                            .iter()
                            .filter(|c| !own_login.is_empty() && c.author.eq_ignore_ascii_case(&own_login) && c.body.contains(&no_pr_marker))
                            .map(|c| c.id)
                            .max()
                            .unwrap_or(0);
                        let chosen = comments.into_iter().find(|c| {
                            if c.is_bot {
                                return false;
                            }
                            if e.trusted_tf_marker(ticket, c, &settings, &own_login) {
                                return false;
                            }
                            if !is_allowed(&settings, &c.author) {
                                return false;
                            }
                            if no_pr {
                                c.id > no_pr_floor
                            } else if latest.question_comment_id > 0 {
                                c.id > latest.question_comment_id
                            } else {
                                c.created_at > latest.question_at
                            }
                        });
                        if let Some(c) = chosen {
                            let trigger = format!("answer:{}", c.id);
                            let id = format!("gh:{}", c.id);
                            let safe = neutralize_person_text(c.body.trim());
                            if let Ok(saved) = e.store.save_answer_run(
                                ticket,
                                &id,
                                &trigger,
                                &c.author,
                                &safe,
                                "github",
                                false,
                                now,
                                &settings.planner_model,
                                &settings.implementer_model,
                            ) {
                                if saved.created {
                                    let _ = e.prepare_run_config(saved.run, now).await;
                                }
                            }
                        }
                        e.clear_ticket_error(ticket, now);
                        true
                    }
                    Err(err) => {
                        e.note_ticket_error(ticket, &err, now);
                        false
                    }
                };
                if outcome {
                    e.announce(ticket);
                }
            });
        }
    }

    pub(super) fn run_priority(run: &RunRow) -> u8 {
        if run.trigger.starts_with("conflict:") { 1 } else { 0 }
    }

    pub(super) async fn fail_run_config(&self, mut run: RunRow, sentence: String, now: i64) -> bool {
        run.state = "failed".into();
        run.failure = sentence.clone();
        run.ended_at = now;
        run.updated_at = now;
        if let Ok(s) = self.gate.spent(run.id).await {
            run.cost_usd = Some(s);
        }
        let _ = self.store.save_run(&run);
        let _ = self
            .store
            .set_meta(&format!("workflow_ready:{}", run.id), "1");
        let _ = self.store.add_timeline(
            run.ticket,
            run.id,
            now,
            &format!("Run failed: {sentence}"),
        );
        let _ = self
            .store
            .add_message(run.ticket, run.id, now, "agent", "", &sentence);
        let _ = self.store.touch_ticket(run.ticket, now);
        self.delete_job(run.id, Some(JOB_DELETE_TIMEOUT)).await;
        let _ = self.gate.revoke(run.id).await;
        let _ = self.store.clear_ticket_error(run.ticket, now);
        self.announce(run.ticket);
        true
    }

    pub(super) async fn prepare_run_config(&self, run_id: u64, now: i64) -> bool {
        let Ok(Some(run)) = self.store.run(run_id) else {
            return false;
        };
        if self.store.get_meta(&format!("workflow_ready:{}", run_id)) == "1" {
            return false;
        }
        let default_sha = match self.forge.default_head().await {
            Ok(h) if !h.is_empty() => h,
            _ => self.store.get_meta("default_head"),
        };
        let text = match self.forge.workflow_text_at(&default_sha).await {
            Ok(t) => t,
            Err(e) => {
                let sentence = format!(
                    "tiny-factory.yaml could not be read: {}.",
                    plain_reason(&e).trim_end_matches('.')
                );
                return self.fail_run_config(run, sentence, now).await;
            }
        };
        let parsed = match crate::workflow::parse_tiny_factory(&text) {
            Ok(p) => p,
            Err(sentence) => {
                return self.fail_run_config(run, sentence, now).await;
            }
        };
        let mut run = run;
        if is_workflow_trigger(&run.trigger) && !run.followup {
            run.steps = parsed.steps;
        } else {
            run.steps = Vec::new();
        }
        let _ = self.store.save_run(&run);
        let _ = self
            .store
            .set_meta(&format!("workflow_check:{}", run.id), &parsed.check_command);
        let _ = self
            .store
            .set_meta(&format!("workflow_setup:{}", run.id), &parsed.setup_command);
        let _ = self
            .store
            .set_meta(&format!("workflow_timeout:{}", run.id), &parsed.timeout_secs.to_string());
        let _ = self.store.set_meta(
            &format!("workflow_unused:{}", run.id),
            &serde_json::to_string(&parsed.unused).unwrap_or_else(|_| "[]".into()),
        );
        let _ = self
            .store
            .set_meta(&format!("workflow_ready:{}", run.id), "1");
        let ci_key = format!("ci_expected:{}", run.ticket);
        if self.store.get_meta(&ci_key).is_empty() {
            let has = self.forge.repo_has_ci().await.unwrap_or(false);
            let _ = self.store.set_meta(&ci_key, if has { "1" } else { "0" });
        }
        false
    }
}
