use super::*;

impl Engine {
    pub(super) async fn advance_merge_queue(&self, now: i64) {
        if self.store.paused() {
            return;
        }
        let entries = self.store.merge_queue_all().unwrap_or_default();
        for mut q in entries {
            let Ok(Some(mut run)) = self.store.latest_run(q.ticket) else {
                let _ = self.store.remove_merge_queue(q.ticket);
                continue;
            };
            if run.state == "merged" {
                let _ = self.store.remove_merge_queue(q.ticket);
                continue;
            }
            if run.state != "pr_open"
                || run.pr_number == 0
                || !self.factory_branch_ok(q.ticket, &run.branch)
            {
                self.drop_queue_entry(&q, "This pull request is not open.", now)
                    .await;
                continue;
            }
            if run.head_sha != q.approved_sha || q.current_sha != q.approved_sha {
                self.drop_queue_entry(
                    &q,
                    "The branch changed since you looked. Review it again.",
                    now,
                )
                .await;
                continue;
            }
            let details = match self.forge.pr_details(run.pr_number).await {
                Ok(d) => d,
                Err(_) => continue,
            };
            match details.state {
                PrState::Merged => {
                    self.finalize_queue_merged(&q, now).await;
                    continue;
                }
                PrState::Closed => {
                    self.drop_queue_entry(&q, "The pull request is closed.", now)
                        .await;
                    continue;
                }
                PrState::Open => {
                    if !details.head_sha.is_empty() && details.head_sha != q.approved_sha {
                        self.drop_queue_entry(
                            &q,
                            "The branch changed since you looked. Review it again.",
                            now,
                        )
                        .await;
                        continue;
                    }
                }
            }
            let info = match self
                .forge
                .ci_info(run.pr_number, &run.branch, &run.head_sha, &run.pr_url)
                .await
            {
                Ok(i) => i,
                Err(_) => continue,
            };
            if info.has_workflows {
                match info.state.as_str() {
                    "passed" => {
                        if q.step != "merging" {
                            q.step = "merging".into();
                            let _ = self.store.save_merge_queue(&q);
                        }
                    }
                    "running" => {
                        if q.step != "waiting_ci" {
                            q.step = "waiting_ci".into();
                            q.ci_started_at = now;
                            let _ = self.store.save_merge_queue(&q);
                        }
                        if q.ci_started_at == 0 {
                            q.ci_started_at = now;
                            let _ = self.store.save_merge_queue(&q);
                        }
                        let key = format!("queue_ci_running_at:{}", q.ticket);
                        let started: i64 = self.store.get_meta(&key).parse().unwrap_or(0);
                        let started = if started == 0 {
                            let _ = self.store.set_meta(&key, &now.to_string());
                            now
                        } else {
                            started
                        };
                        if now - started >= 20 * 60 {
                            let note = "CI has been running for over 20 minutes.";
                            let _ = self
                                .store
                                .set_meta(&format!("ci_hold_note:{}", q.ticket), note);
                            run.ci_note = note.into();
                            let _ = self.store.save_run(&run);
                            self.drop_queue_entry(&q, note, now).await;
                        }
                        continue;
                    }
                    "failed" => {
                        let _ = self.store.remove_merge_queue(q.ticket);
                        let _ = self.store.set_meta(
                            &format!("queue_last_error:{}", q.ticket),
                            "CI failed.",
                        );
                        let ticket = q.ticket;
                        run.ci_state = "failed".into();
                        run.ci_note = info.note.clone();
                        run.ci_waiting = false;
                        run.ci_working = false;
                        run.updated_at = now;
                        let _ = self.store.save_run(&run);
                        let _ = self.store.add_timeline(
                            ticket,
                            run.id,
                            now,
                            "Merge queue: CI failed; removed from queue.",
                        );
                        let _ = self.store.touch_ticket(ticket, now);
                        self.handle_ci_failure(run, info.infra, now).await;
                        continue;
                    }
                    "unknown" => {
                        if q.step != "merging" {
                            q.step = "merging".into();
                            let _ = self.store.save_merge_queue(&q);
                        }
                    }
                    _ => {
                        let touches = self
                            .forge
                            .head_touches_ci_config(run.pr_number, &run.branch, &run.head_sha)
                            .await
                            .unwrap_or(false);
                        let _ = self.store.set_meta(
                            &format!("ci_config_touched:{}", q.ticket),
                            if touches { "1" } else { "0" },
                        );
                        let auto_ci = self.store.get_settings().auto_ci;
                        let ticket_row = self.store.ticket(q.ticket).ok().flatten();
                        let allowed_by_click = ticket_row
                            .as_ref()
                            .is_some_and(|t| t.ci_allowed || t.ci_requested);
                        if touches && !allowed_by_click {
                            let note = "This patch touches CI configuration; run CI first.";
                            let _ = self
                                .store
                                .set_meta(&format!("ci_hold_note:{}", q.ticket), note);
                            self.drop_queue_entry(&q, note, now).await;
                            continue;
                        }
                        if !auto_ci && !allowed_by_click {
                            let note = "Run CI first.";
                            let _ = self
                                .store
                                .set_meta(&format!("ci_hold_note:{}", q.ticket), note);
                            self.drop_queue_entry(&q, note, now).await;
                            continue;
                        }
                        if q.step != "waiting_ci" {
                            q.step = "waiting_ci".into();
                            q.ci_started_at = now;
                            let _ = self.store.save_merge_queue(&q);
                        }
                        if q.ci_started_at == 0 {
                            q.ci_started_at = now;
                            let _ = self.store.save_merge_queue(&q);
                        }
                        if now - q.ci_started_at >= 180 {
                            let note = "CI did not start within 3 minutes.";
                            let _ = self
                                .store
                                .set_meta(&format!("ci_hold_note:{}", q.ticket), note);
                            run.ci_note = note.into();
                            let _ = self.store.save_run(&run);
                            self.drop_queue_entry(&q, note, now).await;
                        }
                        continue;
                    }
                }
            } else if q.step != "merging" {
                q.step = "merging".into();
                let _ = self.store.save_merge_queue(&q);
            }
            if !q.merge_sent {
                q.merge_sent = true;
                let _ = self.store.save_merge_queue(&q);
            }
            let trow = self.store.ticket(q.ticket).ok().flatten();
            let title = if !run.result_title.trim().is_empty() {
                run.result_title.clone()
            } else if let Some(tr) = &trow {
                if !tr.title.trim().is_empty() {
                    tr.title.clone()
                } else {
                    format!("Fix #{}", q.ticket)
                }
            } else {
                format!("Fix #{}", q.ticket)
            };
            let title = cap_chars(
                &title.replace("[skip ci]", "").replace("[skip-ci]", ""),
                PR_TITLE_MAX,
            );
            let body_summary = if !run.summary.trim().is_empty() {
                run.summary.trim().to_string()
            } else {
                format!("Fixes #{}.", q.ticket)
            };
            let message = format!("Closes #{}\n\n{}", q.ticket, body_summary)
                .replace("[skip ci]", "")
                .replace("[skip-ci]", "");
            match self
                .forge
                .merge_pr(
                    run.pr_number,
                    &q.approved_sha,
                    &run.branch,
                    &title,
                    &message,
                )
                .await
            {
                Ok(_) => {
                    self.finalize_queue_merged(&q, now).await;
                    continue;
                }
                Err(e) => {
                    let fresh = self.forge.pr_details(run.pr_number).await.ok();
                    if let Some(d) = &fresh {
                        match d.state {
                            PrState::Merged => {
                                self.finalize_queue_merged(&q, now).await;
                                continue;
                            }
                            PrState::Closed => {
                                self.drop_queue_entry(&q, "The pull request is closed.", now)
                                    .await;
                                continue;
                            }
                            PrState::Open => {
                                if !d.head_sha.is_empty() && d.head_sha != q.approved_sha {
                                    self.drop_queue_entry(
                                        &q,
                                        "The branch changed since you looked. Review it again.",
                                        now,
                                    )
                                    .await;
                                    continue;
                                }
                            }
                        }
                    }
                    let low = e.to_ascii_lowercase();
                    if low.contains("conflict") || low.contains("not mergeable") {
                        let _ = self.store.remove_merge_queue(q.ticket);
                        let _ = self.store.set_meta(
                            &format!("queue_last_error:{}", q.ticket),
                            &plain_reason(&e),
                        );
                        if let Some(d) = &fresh {
                            if is_conflict_state(d.mergeable, &d.merge_state) {
                                run.mergeable = d.mergeable;
                                run.merge_state = d.merge_state.clone();
                                run.merge_note = merge_note_from(
                                    d.mergeable,
                                    &d.merge_state,
                                    &self.cached_base_branch(),
                                );
                            } else {
                                run.mergeable = Some(false);
                                run.merge_state = "dirty".into();
                                run.merge_note = format!("Conflicts with {}.", self.cached_base_branch());
                            }
                        } else {
                            run.mergeable = Some(false);
                            run.merge_state = "dirty".into();
                            run.merge_note = format!("Conflicts with {}.", self.cached_base_branch());
                        }
                        run.updated_at = now;
                        let _ = self.store.save_run(&run);
                        let _ = self.store.add_timeline(
                            q.ticket,
                            run.id,
                            now,
                            "Merge queue: conflict; asking the agent to fix it.",
                        );
                        let _ = self.store.touch_ticket(q.ticket, now);
                        self.start_conflict_fix(&run, &q.approved_sha, now).await;
                        continue;
                    }
                    if low.contains("not allowed")
                        || low.contains("forbidden")
                        || low.contains("refused")
                        || low.contains("no permission")
                    {
                        self.drop_queue_entry(&q, &plain_reason(&e), now).await;
                        continue;
                    }
                }
            }
        }
    }

    pub async fn cancel_merge(&self, ticket: u64) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let Some(q) = self.store.merge_queue_for(ticket).ok().flatten() else {
            return Err(EngineError::plain(
                "This ticket is not in the merge queue.",
            ));
        };
        if q.merge_sent {
            return Err(EngineError::plain(
                "The merge call was already sent and cannot be cancelled.",
            ));
        }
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
            .add_timeline(ticket, run_id, now, "Merge cancelled.");
        let _ = self.store.touch_ticket(ticket, now);
        self.emit_diff(before);
        Ok(())
    }

    pub async fn close_pr(
        &self,
        ticket: u64,
        sha: &str,
        login: &str,
    ) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let Some(run) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no pull request to close."));
        };
        if run.pr_number == 0 || matches!(run.state.as_str(), "merged" | "closed") {
            return Err(EngineError::plain("This ticket has no open pull request to close."));
        }
        if !self.factory_branch_ok(ticket, &run.branch) {
            return Err(EngineError::plain(
                "This pull request was not opened by the factory for this ticket.",
            ));
        }
        if run.head_sha != sha {
            return Err(EngineError::plain(
                "The branch changed since you looked. Review it again.",
            ));
        }
        if let Some(q) = self.store.merge_queue_for(ticket).ok().flatten() {
            if q.merge_sent {
                return Err(EngineError::plain(
                    "The merge call was already sent and cannot be cancelled.",
                ));
            }
            let _ = self.store.remove_merge_queue(ticket);
            let _ = self.store.add_timeline(ticket, run.id, now, "Merge queue: cancelled by closing the pull request.");
        }
        let active = matches!(run.state.as_str(), "queued" | "running" | "publishing");
        if active {
            let _ = self
                .stop_ticket(ticket, "Pull request closed by a person.")
                .await;
        }
        let Some(cur) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no open pull request to close."));
        };
        if cur.pr_number == 0 {
            return Err(EngineError::plain("This ticket has no open pull request to close."));
        }
        if let Err(e) = self
            .forge
            .close_pr(cur.pr_number, sha, &cur.branch)
            .await
        {
            return Err(EngineError::plain(e));
        }
        let mut latest = self.store.latest_run(ticket).ok().flatten().unwrap_or(cur);
        latest.state = "closed".into();
        latest.ci_waiting = false;
        latest.ci_working = false;
        latest.ci_started_at = 0;
        latest.ended_at = now;
        latest.updated_at = now;
        latest.merge_note.clear();
        let _ = self.store.save_run(&latest);
        let _ = self.store.delete_queued_updates(ticket);
        let _ = self
            .store
            .set_meta(&format!("messages_held:{ticket}"), "1");
        let _ = self.store.set_meta(&format!("ci_hold_note:{ticket}"), "");
        let _ = self.store.add_timeline(
            ticket,
            latest.id,
            now,
            &format!("Pull request #{} closed by {}.", latest.pr_number, login),
        );
        let _ = self.store.touch_ticket(ticket, now);
        self.emit_diff(before);
        Ok(())
    }

    pub async fn reopen_pr(&self, ticket: u64, login: &str) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let Some(mut run) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no closed pull request to reopen."));
        };
        if run.state != "closed" || run.pr_number == 0 {
            return Err(EngineError::plain("This ticket has no closed pull request to reopen."));
        }
        if !self.factory_branch_ok(ticket, &run.branch) {
            return Err(EngineError::plain(
                "This pull request was not opened by the factory for this ticket.",
            ));
        }
        if let Err(e) = self.forge.reopen_pr(run.pr_number, &run.branch).await {
            return Err(EngineError::plain(e));
        }
        if let Ok(d) = self.forge.pr_details(run.pr_number).await {
            if !d.head_sha.is_empty() {
                run.head_sha = d.head_sha.clone();
                self.remember_factory_head(&run, &d.head_sha);
            }
            run.mergeable = d.mergeable;
            run.merge_state = d.merge_state.clone();
            run.merge_note = merge_note_from(d.mergeable, &d.merge_state, &self.cached_base_branch());
            if d.additions.is_some() {
                run.additions = d.additions;
            }
            if d.deletions.is_some() {
                run.deletions = d.deletions;
            }
        }
        run.state = "pr_open".into();
        run.ended_at = 0;
        run.updated_at = now;
        run.failure.clear();
        run.ci_waiting = false;
        run.ci_working = false;
        run.ci_started_at = 0;
        let _ = self.store.save_run(&run);
        let _ = self.store.set_meta(&format!("messages_held:{ticket}"), "");
        let _ = self.store.set_meta(&format!("ci_hold_note:{ticket}"), "");
        let _ = self.store.add_timeline(
            ticket,
            run.id,
            now,
            &format!("Pull request #{} reopened by {}.", run.pr_number, login),
        );
        let _ = self.store.touch_ticket(ticket, now);
        self.emit_diff(before);
        Ok(())
    }

    pub async fn merge(
        &self,
        ticket: u64,
        sha: &str,
        login: &str,
    ) -> Result<serde_json::Value, EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let Some(_trow) = self.store.ticket(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no pull request to merge."));
        };
        let Some(mut run) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no pull request to merge."));
        };
        if run.state == "merged" {
            if run.merged_by.is_empty() {
                run.merged_by = login.to_string();
                let _ = self.store.save_run(&run);
                let timeline = self.store.timeline_for_ticket(ticket).unwrap_or_default();
                let line = format!("Merged by {}.", login);
                if !timeline.iter().any(|e| e.text.starts_with("Merged by ")) {
                    if let Some(old) = timeline
                        .iter()
                        .find(|e| e.text.to_ascii_lowercase().contains("merged"))
                        .map(|e| e.text.clone())
                    {
                        let _ = self.store.replace_timeline_text(ticket, &old, &line);
                    } else {
                        let _ = self.store.add_timeline(ticket, run.id, now, &line);
                    }
                }
                self.emit_diff(before);
            }
            return Ok(serde_json::json!({"merged_by": login, "queued": false}));
        }
        if run.state != "pr_open" || run.pr_number == 0 {
            return Err(EngineError::plain("This ticket has no open pull request to merge."));
        }
        if !self.factory_branch_ok(ticket, &run.branch) {
            return Err(EngineError::plain(
                "This pull request was not opened by the factory for this ticket.",
            ));
        }
        if run.head_sha != sha {
            return Err(EngineError::plain(
                "The branch changed since you looked. Review it again.",
            ));
        }
        if is_conflict_state(run.mergeable, &run.merge_state) {
            let _ = self.store.remove_merge_queue(ticket);
            let _ = self.start_conflict_fix(&run, sha, now).await;
            self.emit_diff(before);
            return Ok(serde_json::json!({"queued": false, "conflict": true}));
        }
        if run.mergeable == Some(false) {
            let note = if run.merge_note.is_empty() {
                "GitHub reports that this pull request cannot be merged yet.".to_string()
            } else {
                run.merge_note.clone()
            };
            return Err(EngineError::plain(note));
        }
        let qid = self
            .store
            .enqueue_merge(ticket, sha, login, now)
            .map_err(|e| EngineError::plain(format!("Could not queue the merge: {e}")))?;
        let _ = qid;
        let _ = self
            .store
            .set_meta(&format!("queue_last_error:{ticket}"), "");
        let _ = self.store.add_timeline(ticket, run.id, now, "Merge queued.");
        let _ = self.store.touch_ticket(ticket, now);
        self.advance_merge_queue(now).await;
        self.emit_diff(before.clone());
        if let Some(q) = self.store.merge_queue_for(ticket).ok().flatten() {
            let pos = self.store.merge_queue_position(ticket).unwrap_or(1);
            return Ok(serde_json::json!({
                "queued": true,
                "queue_position": pos,
                "queue_step": q.step,
                "queued_at": q.queued_at,
            }));
        }
        let latest = self.store.latest_run(ticket).ok().flatten();
        let latest_state = latest.as_ref().map(|r| r.state.clone()).unwrap_or_default();
        if latest_state != "merged" {
            if latest
                .as_ref()
                .is_some_and(|r| r.trigger.starts_with("conflict:"))
            {
                self.emit_diff(before);
                return Ok(serde_json::json!({"queued": false, "conflict": true}));
            }
            let note = self.store.get_meta(&format!("queue_last_error:{ticket}"));
            let msg = if note.trim().is_empty() {
                "The merge could not be completed.".to_string()
            } else {
                note
            };
            self.emit_diff(before);
            return Err(EngineError::plain(msg));
        }
        let merged_by = self
            .store
            .latest_run(ticket)
            .ok()
            .flatten()
            .map(|r| r.merged_by)
            .unwrap_or_else(|| login.to_string());
        Ok(serde_json::json!({"merged_by": merged_by, "queued": false}))
    }

    pub async fn dismiss_many(&self, tickets: &[u64], undo: bool) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let changed = if undo {
            self.store.undismiss_many(tickets, now)
        } else {
            self.store.dismiss_many(tickets, now)
        };
        match changed {
            Ok(list) => {
                if !list.is_empty() {
                    self.emit_diff(before);
                }
                Ok(())
            }
            Err(e) => Err(EngineError::plain(format!("Could not save the change: {e}"))),
        }
    }

    pub async fn run_ci(&self, ticket: u64) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let Some(t) = self.store.ticket(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no pull request."));
        };
        let Some(latest) = self.store.latest_run(ticket).ok().flatten() else {
            return Err(EngineError::plain("This ticket has no pull request."));
        };
        if latest.pr_number == 0 {
            return Err(EngineError::plain("This ticket has no pull request."));
        }
        if t.ci_requested || t.ci_allowed {
            return Err(EngineError::plain("CI has already been requested for this ticket."));
        }
        if !latest.ci_has_workflows && latest.ci_state != "unknown" {
            return Err(EngineError::plain("This repository has no CI workflows."));
        }
        let _ = self.store.clear_ticket_error(ticket, now);
        let _ = self.store.set_ci(ticket, true, false, now);
        let _ = self.store.add_timeline(ticket, latest.id, now, "CI requested by a person.");
        self.emit_diff(before);
        Ok(())
    }

    pub async fn pause(&self) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let _ = self.store.set_paused(true);
        self.emit_diff(before);
        Ok(())
    }

    pub async fn resume(&self) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let _ = self.store.set_paused(false);
        self.emit_diff(before);
        Ok(())
    }

    pub async fn update_settings(&self, input: SettingsInput) -> Result<(), EngineError> {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let current = self.store.get_settings();
        let mut fields = BTreeMap::new();
        if input.repo.trim() != current.repo.trim() {
            fields.insert("repo".to_string(), "The repository cannot be changed here.".to_string());
        }
        if input.spend_limit_usd <= 0.0 || !input.spend_limit_usd.is_finite() {
            fields.insert(
                "spend_limit_usd".to_string(),
                "The spending limit must be greater than zero.".to_string(),
            );
        }
        if input.max_concurrent == 0 {
            fields.insert(
                "max_concurrent".to_string(),
                "At least one run must be allowed at once.".to_string(),
            );
        }
        if input.label.trim().is_empty() {
            fields.insert("label".to_string(), "The label cannot be empty.".to_string());
        }
        if !matches!(input.update_prs.trim(), "when_needed" | "always") {
            fields.insert(
                "update_prs".to_string(),
                "Enter when_needed or always.".to_string(),
            );
        }
        if !fields.is_empty() {
            let first = fields.values().next().cloned().unwrap_or_else(|| "Check the settings.".into());
            return Err(EngineError {
                error: first,
                fields,
            });
        }
        let next = Settings {
            repo: current.repo.clone(),
            label: input.label.trim().to_string(),
            channel: input.channel.trim().to_string(),
            planner_model: input.planner_model.trim().to_string(),
            implementer_model: input.implementer_model.trim().to_string(),
            spend_limit_usd: input.spend_limit_usd,
            max_concurrent: input.max_concurrent,
            people: input
                .people
                .into_iter()
                .filter(|p| !p.github.trim().is_empty())
                .map(|p| crate::view::Person {
                    github: p.github.trim().to_string(),
                    chat: p.chat.trim().to_string(),
                })
                .collect(),
            update_prs: input.update_prs.trim().to_string(),
            base_branch: self.cached_base_branch(),
            auto_ci: input.auto_ci,
        };
        self.store
            .save_settings(&next)
            .map_err(|e| EngineError::plain(format!("Could not save the settings: {e}")))?;
        if current.auto_ci && !next.auto_ci {
            for mut run in self.store.runs_in_state("pr_open").unwrap_or_default() {
                if run.ci_waiting || run.ci_working {
                    run.ci_waiting = false;
                    run.ci_working = false;
                    run.updated_at = now;
                    let _ = self.store.save_run(&run);
                }
            }
        }
        if current.update_prs == "when_needed" && next.update_prs == "always" {
            let _ = self
                .store
                .set_meta("default_head_at", &(now - 5).to_string());
            if !self.store.paused() {
                let _ = self.poll_default_branch(now).await;
                self.start_queued(&next, now);
            }
        }
        self.emit_diff(before);
        Ok(())
    }
}
