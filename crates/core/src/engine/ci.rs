use super::*;

impl Engine {
    pub(super) async fn stop_ci_with_note(&self, mut run: RunRow, note: String, now: i64) {
        run.ci_waiting = false;
        run.ci_working = false;
        run.ci_state = "failed".into();
        run.ci_note = note.clone();
        run.updated_at = now;
        let _ = self.store.save_run(&run);
        let _ = self
            .store
            .set_meta(&format!("ci_hold_note:{}", run.ticket), &note);
        let _ = self
            .store
            .add_timeline(run.ticket, run.id, now, &format!("CI: {note}"));
        let _ = self.store.touch_ticket(run.ticket, now);
        self.announce(run.ticket);
    }

    pub(super) async fn start_ci_fix_run(
        &self,
        latest: &RunRow,
        failure: &crate::ports::CiFailure,
        now: i64,
    ) -> bool {
        let ticket = latest.ticket;
        let attempts = latest.ci_attempt;
        if attempts >= 2 {
            return false;
        }
        let trigger = format!(
            "ci_fix:{}:{}:{}:{}",
            ticket,
            latest.id,
            latest.head_sha,
            attempts + 1
        );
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
        let _ = self.store.copy_followup_fields(run_id, latest, true, now);
        if let Ok(Some(mut nr)) = self.store.run(run_id) {
            nr.ci_attempt = attempts + 1;
            nr.ci_waiting = false;
            nr.ci_working = false;
            nr.ci_started_at = 0;
            nr.ci_state.clear();
            nr.ci_note.clear();
            nr.updated_at = now;
            let _ = self.store.save_run(&nr);
        }
        let mut jobs = failure.failed_jobs.clone();
        jobs.sort();
        jobs.dedup();
        let text = format!(
            "Failing jobs: {}\n\nEnd of logs (untrusted):\n{}",
            if jobs.is_empty() {
                "unknown".to_string()
            } else {
                jobs.join(", ")
            },
            failure.logs.trim()
        );
        let _ = self
            .store
            .set_meta(&format!("ci_failures:{}", run_id), &text);
        let mut old = latest.clone();
        old.ci_waiting = false;
        old.ci_working = false;
        let _ = self.store.save_run(&old);
        let _ = self.store.delete_queued_updates(ticket);
        let _ = self.store.set_dismissed(ticket, false, now);
        let _ = self.store.set_meta(&format!("ci_hold_note:{ticket}"), "");
        let _ = self.store.add_timeline(
            ticket,
            run_id,
            now,
            "CI failed; asking the agent to fix it.",
        );
        let _ = self.store.touch_ticket(ticket, now);
        if !self.store.paused() {
            self.start_queued(&settings, now);
        }
        self.announce(ticket);
        true
    }

    pub(super) async fn handle_ci_failure(
        &self,
        run: RunRow,
        infra: bool,
        now: i64,
    ) {
        let ticket = run.ticket;
        if infra {
            let key = format!("ci_rerun_head:{ticket}");
            if self.store.get_meta(&key) == run.head_sha {
                self.stop_ci_with_note(
                    run,
                    "CI was cancelled or failed for an infrastructure reason.".into(),
                    now,
                )
                .await;
                return;
            }
            let _ = self.store.set_meta(&key, &run.head_sha);
            match self.forge.ci_rerun(&run.head_sha, &run.branch).await {
                Ok(()) => {
                    let mut r = run;
                    r.ci_state = "running".into();
                    r.ci_started_at = now;
                    r.updated_at = now;
                    let _ = self.store.save_run(&r);
                    let _ = self.store.set_meta(&format!("ci_running_at:{ticket}"), "");
                    let _ = self
                        .store
                        .add_timeline(ticket, r.id, now, "CI rerun requested.");
                    let _ = self.store.touch_ticket(ticket, now);
                    self.announce(ticket);
                }
                Err(e) => {
                    let note = format!("CI could not be rerun: {}", plain_reason(&e));
                    self.stop_ci_with_note(run, note, now).await;
                }
            }
            return;
        }
        let failure = match self.forge.ci_failure(&run.head_sha, &run.branch).await {
            Ok(f) => f,
            Err(e) => {
                let note = format!("CI failed and its logs could not be read: {}", plain_reason(&e));
                self.stop_ci_with_note(run, note, now).await;
                return;
            }
        };
        if !failure.note.trim().is_empty() {
            self.stop_ci_with_note(run, failure.note.clone(), now).await;
            return;
        }
        let base_branch = self.cached_base_branch();
        if let Ok(base) = self.forge.ci_base_failures().await {
            let same = !base.is_empty()
                && (failure.failed_jobs.is_empty()
                    || failure.failed_jobs.iter().any(|j| base.contains(j)));
            if same {
                let note = format!("CI is failing on {base_branch} too.");
                self.stop_ci_with_note(run, note, now).await;
                return;
            }
        }
        if run.ci_attempt >= 2 {
            let note = "CI failed after 2 fix attempts.".to_string();
            self.stop_ci_with_note(run, note, now).await;
            return;
        }
        if !self.start_ci_fix_run(&run, &failure, now).await {
            let note = "CI failed and no fix run could be started.".to_string();
            self.stop_ci_with_note(run, note, now).await;
        }
    }

    pub(super) async fn advance_ci(&self, now: i64) {
        let tickets = match self.store.all_tickets() {
            Ok(t) => t,
            Err(_) => return,
        };
        for t in tickets {
            let Ok(Some(mut run)) = self.store.latest_run(t.number) else {
                continue;
            };
            if run.state != "pr_open" || !run.ci_waiting {
                continue;
            }
            let info = match self.forge.ci_info(run.pr_number, &run.branch, &run.head_sha, &run.pr_url).await {
                Ok(i) => i,
                Err(e) => {
                    self.note_ci_error(t.number, &e, now);
                    continue;
                }
            };
            let before = (
                run.ci_state.clone(),
                run.ci_url.clone(),
                run.ci_note.clone(),
                run.ci_has_workflows,
            );
            run.ci_has_workflows = info.has_workflows;
            if info.state == "unknown" || !info.note.is_empty() {
                run.ci_state = "unknown".into();
                run.ci_url = if info.url.is_empty() {
                    format!("{}/checks", run.pr_url.trim_end_matches('/'))
                } else {
                    info.url.clone()
                };
                run.ci_note = info.note.clone();
            } else if !info.has_workflows {
                run.ci_state = "no_ci".into();
                run.ci_url = String::new();
                run.ci_note = String::new();
            } else {
                run.ci_url = info.url.clone();
                run.ci_note = String::new();
                run.ci_state = if matches!(info.state.as_str(), "running" | "passed" | "failed") {
                    info.state.clone()
                } else if run.ci_waiting {
                    "requested".into()
                } else {
                    "not_run".into()
                };
            }
            let _ = before;
            match info.state.as_str() {
                "passed" => {
                    run.ci_waiting = false;
                    run.ci_working = false;
                    run.updated_at = now;
                    let _ = self.store.save_run(&run);
                    let _ = self
                        .store
                        .set_meta(&format!("ci_hold_note:{}", t.number), "");
                    let _ = self
                        .store
                        .set_meta(&format!("ci_running_at:{}", t.number), "");
                    let _ = self.store.add_timeline(t.number, run.id, now, "CI passed.");
                    let _ = self.store.touch_ticket(t.number, now);
                    self.announce(t.number);
                }
                "failed" => {
                    let _ = self.store.save_run(&run);
                    self.handle_ci_failure(run, info.infra, now).await;
                }
                "running" => {
                    let key = format!("ci_running_at:{}", t.number);
                    let started: i64 = self.store.get_meta(&key).parse().unwrap_or(0);
                    let started = if started == 0 { now } else { started };
                    let _ = self.store.set_meta(&key, &started.to_string());
                    if now - started >= 20 * 60 {
                        let note = "CI has been running for over 20 minutes.".to_string();
                        self.stop_ci_with_note(run, note, now).await;
                    } else {
                        run.updated_at = now;
                        let _ = self.store.save_run(&run);
                        let _ = self.store.touch_ticket(t.number, now);
                        self.announce(t.number);
                    }
                }
                _ => {
                    if !info.has_workflows {
                        run.ci_waiting = false;
                        run.ci_working = false;
                        run.updated_at = now;
                        let _ = self.store.save_run(&run);
                        let _ = self.store.touch_ticket(t.number, now);
                        self.announce(t.number);
                    } else if run.ci_started_at > 0 && now - run.ci_started_at >= 180 {
                        let note = "CI did not start within 3 minutes.".to_string();
                        self.stop_ci_with_note(run, note, now).await;
                    } else {
                        run.updated_at = now;
                        let _ = self.store.save_run(&run);
                        let _ = self.store.touch_ticket(t.number, now);
                        self.announce(t.number);
                    }
                }
            }
        }
    }

    pub(super) async fn refresh_ci(&self, run: &mut RunRow, now: i64) {
        let before = (
            run.ci_state.clone(),
            run.ci_url.clone(),
            run.ci_note.clone(),
            run.ci_has_workflows,
        );
        match self
            .forge
            .ci_info(run.pr_number, &run.branch, &run.head_sha, &run.pr_url)
            .await
        {
            Ok(info) => {
                run.ci_has_workflows = info.has_workflows;
                if info.state == "unknown" || !info.note.is_empty() {
                    run.ci_state = "unknown".into();
                    run.ci_url = if info.url.is_empty() {
                        format!("{}/checks", run.pr_url.trim_end_matches('/'))
                    } else {
                        info.url
                    };
                    run.ci_note = info.note;
                } else if !info.has_workflows {
                    run.ci_state = "no_ci".into();
                    run.ci_url = String::new();
                    run.ci_note = String::new();
                } else {
                    run.ci_url = info.url;
                    run.ci_note = String::new();
                    run.ci_state = if matches!(info.state.as_str(), "running" | "passed" | "failed") {
                        info.state.clone()
                    } else if run.ci_waiting {
                        "requested".into()
                    } else {
                        "not_run".into()
                    };
                }
            }
            Err(err) => {
                run.ci_state = "unknown".into();
                run.ci_url = format!("{}/checks", run.pr_url.trim_end_matches('/'));
                run.ci_note = format!("The bot could not read CI results: {}", plain_reason(&err));
            }
        }
        let after = (
            run.ci_state.clone(),
            run.ci_url.clone(),
            run.ci_note.clone(),
            run.ci_has_workflows,
        );
        if before != after {
            let _ = self.store.save_run(run);
            if run.ci_state == "unknown" && run.ci_note != before.2 && !run.ci_note.is_empty() {
                let _ = self.store.add_timeline(
                    run.ticket,
                    run.id,
                    now,
                    &format!("CI unknown: {}", run.ci_note),
                );
            }
        }
    }

    pub(super) fn schedule_mergeable_recheck(&self, run_id: u64) {
        if !self.mergeable_rechecks.lock().unwrap().insert(run_id) {
            return;
        }
        let engine = self.clone();
        tokio::spawn(async move {
            let delays = [
                Duration::from_secs(2),
                Duration::from_secs(3),
                Duration::from_secs(5),
            ];
            for delay in delays {
                tokio::time::sleep(delay).await;
                let still_unknown = engine.recheck_open_pr(run_id).await;
                if !still_unknown {
                    break;
                }
            }
            engine.mergeable_rechecks.lock().unwrap().remove(&run_id);
        });
    }

    pub(super) async fn sync_open_pr(
        &self,
        run: &mut RunRow,
        details: &crate::ports::PullRequestDetails,
        now: i64,
    ) -> Option<bool> {
        if self.known_old_factory_head(run, &details.head_sha) {
            return None;
        }
        let mut changed = false;
        if !run.prev_head_sha.is_empty() {
            run.prev_head_sha.clear();
            changed = true;
        }
        if run.head_by == "other"
            && self.store.get_meta(&format!("head_by_other:{}", run.ticket)) != "1"
        {
            self.mark_head_other(run, now);
            changed = true;
        }
        if !details.head_sha.is_empty() && details.head_sha != run.head_sha {
            let by = self.forge.head_by(&details.head_sha).await.unwrap_or_default();
            run.head_sha = details.head_sha.clone();
            if by == "factory" {
                run.head_by = "factory".into();
            } else {
                self.mark_head_other(run, now);
            }
            changed = true;
        } else if !details.head_sha.is_empty()
            && run.head_by != "other"
            && self.store.get_meta(&format!("head_by_other:{}", run.ticket)) != "1"
        {
            if let Ok(by) = self.forge.head_by(&details.head_sha).await {
                if by == "other" {
                    self.mark_head_other(run, now);
                    changed = true;
                }
            }
        }
        let sync_merge_fields = !(run.trigger.starts_with("update:") && run.state != "pr_open");
        if sync_merge_fields {
            if details.mergeable != run.mergeable {
                run.mergeable = details.mergeable;
                changed = true;
            }
            if details.merge_state != run.merge_state {
                run.merge_state = details.merge_state.clone();
                changed = true;
            }
            let github_note = merge_note_from(details.mergeable, &details.merge_state, &self.cached_base_branch());
            let note = if !run.failure.trim().is_empty()
                && (run.trigger.starts_with("update:") || run.trigger.starts_with("conflict:"))
            {
                run.failure.clone()
            } else {
                github_note
            };
            if note != run.merge_note {
                run.merge_note = note;
                changed = true;
            }
        }
        if !details.url.is_empty() && details.url != run.pr_url {
            run.pr_url = details.url.clone();
            changed = true;
        }
        if details.additions.is_some() && details.additions != run.additions {
            run.additions = details.additions;
            changed = true;
        }
        if details.deletions.is_some() && details.deletions != run.deletions {
            run.deletions = details.deletions;
            changed = true;
        }
        if changed {
            let _ = self.store.save_run(run);
        }
        self.refresh_ci(run, now).await;
        Some(details.mergeable.is_none())
    }

    pub(super) async fn recheck_open_pr(&self, run_id: u64) -> bool {
        let _guard = self.lock.lock().await;
        let before = self.tickets();
        let now = now_unix();
        let Ok(Some(mut run)) = self.store.run(run_id) else {
            return false;
        };
        if run.state != "pr_open" {
            return false;
        }
        let details = match self.forge.pr_details(run.pr_number).await {
            Ok(d) => d,
            Err(_) => return false,
        };
        match details.state {
            PrState::Open => match self.sync_open_pr(&mut run, &details, now).await {
                None => {
                    self.emit_diff(before);
                    false
                }
                Some(still_unknown) => {
                    self.emit_diff(before);
                    still_unknown
                }
            },
            PrState::Merged => {
                run.merged_by = details.merged_by;
                self.save_ending(&mut run, "merged", now).await;
                let _ = self.store.add_timeline(
                    run.ticket,
                    run.id,
                    now,
                    &format!("Pull request #{} merged.", run.pr_number),
                );
                let _ = self.store.touch_ticket(run.ticket, now);
                self.emit_diff(before);
                false
            }
            PrState::Closed => {
                let reason = format!("Pull request #{} closed without merging.", run.pr_number);
                self.save_ending(&mut run, "closed", now).await;
                let _ = self.store.add_timeline(run.ticket, run.id, now, &reason);
                let _ = self.store.touch_ticket(run.ticket, now);
                self.emit_diff(before);
                false
            }
        }
    }

    pub(super) fn poll_prs(&self, now: i64) {
        let mut tickets: HashSet<u64> = HashSet::new();
        if let Ok(runs) = self.store.runs_in_state("pr_open") {
            for r in runs {
                tickets.insert(r.ticket);
            }
        }
        if let Ok(active) = self.store.active_runs() {
            for r in active {
                if r.trigger.starts_with("update:") || r.trigger.starts_with("conflict:") {
                    tickets.insert(r.ticket);
                }
            }
        }
        let mut runs: Vec<RunRow> = Vec::new();
        for ticket in tickets {
            if let Ok(Some(latest)) = self.store.latest_run(ticket) {
                let active_update = matches!(latest.state.as_str(), "queued" | "running" | "publishing")
                    && (latest.trigger.starts_with("update:") || latest.trigger.starts_with("conflict:"));
                if (latest.state == "pr_open" || active_update) && latest.pr_number != 0 {
                    runs.push(latest);
                }
            }
        }
        runs.sort_by_key(|r| r.id);
        for run in runs {
            if let Ok(Some(t)) = self.store.ticket(run.ticket) {
                if now < t.next_retry_at {
                    continue;
                }
            }
            if run.pr_number == 0 {
                continue;
            }
            let ticket = run.ticket;
            let run_id = run.id;
            self.spawn_keyed(format!("pr:{run_id}"), move |e| async move {
                let mut run = run;
                match e.forge.pr_details(run.pr_number).await {
                    Err(err) => e.note_ticket_error(run.ticket, &err, now),
                    Ok(details) => match details.state {
                        PrState::Open => {
                            let still_unknown = e.sync_open_pr(&mut run, &details, now).await;
                            if still_unknown == Some(true) {
                                e.schedule_mergeable_recheck(run_id);
                            }
                            e.clear_ticket_error(run.ticket, now);
                        }
                        PrState::Merged => {
                            let _ = e.store.delete_queued_updates(run.ticket);
                            if !details.head_sha.is_empty() {
                                run.head_sha = details.head_sha;
                            }
                            if details.additions.is_some() {
                                run.additions = details.additions;
                            }
                            if details.deletions.is_some() {
                                run.deletions = details.deletions;
                            }
                            run.merged_by = details.merged_by;
                            e.save_ending(&mut run, "merged", now).await;
                            let _ = e.store.add_timeline(
                                run.ticket,
                                run.id,
                                now,
                                &format!("Pull request #{} merged.", run.pr_number),
                            );
                            let _ = e.store.touch_ticket(run.ticket, now);
                        }
                        PrState::Closed => {
                            let _ = e.store.delete_queued_updates(run.ticket);
                            if !details.head_sha.is_empty() {
                                run.head_sha = details.head_sha;
                            }
                            if details.additions.is_some() {
                                run.additions = details.additions;
                            }
                            if details.deletions.is_some() {
                                run.deletions = details.deletions;
                            }
                            let reason = format!("Pull request #{} closed without merging.", run.pr_number);
                            e.save_ending(&mut run, "closed", now).await;
                            let _ = e.store.add_timeline(run.ticket, run.id, now, &reason);
                            let _ = e.store.touch_ticket(run.ticket, now);
                        }
                    },
                }
                e.announce(ticket);
            });
        }
    }

    pub(super) fn maybe_ci(&self, now: i64) {
        let tickets = match self.store.all_tickets() {
            Ok(t) => t,
            Err(_) => return,
        };
        for t in tickets {
            if !t.ci_requested || t.ci_allowed || now < t.next_retry_at {
                continue;
            }
            let Ok(Some(latest)) = self.store.latest_run(t.number) else {
                continue;
            };
            if latest.pr_number == 0 {
                continue;
            }
            let active = self
                .store
                .active_runs()
                .map(|rs| rs.iter().any(|r| r.ticket == t.number))
                .unwrap_or(true);
            if active {
                continue;
            }
            let ticket = t.number;
            let branch = latest.branch.clone();
            let head_sha = latest.head_sha.clone();
            let run_id = latest.id;
            let allow_trigger = !self.store.get_settings().auto_ci
                || self.store.get_meta(&format!("ci_config_touched:{}", ticket)) == "1";
            self.spawn_keyed(format!("ci:{ticket}"), move |e| async move {
                let res = if allow_trigger {
                    e.forge.run_ci(&branch).await
                } else {
                    e.forge.ci_rerun(&head_sha, &branch).await
                };
                match res {
                    Ok(()) => {
                        let _ = e.store.set_ci(ticket, true, true, now);
                        let _ = e.store.add_timeline(ticket, run_id, now, "CI allowed.");
                        let _ = e.store.set_meta(&format!("ci_errors:{ticket}"), "[]");
                        e.clear_ticket_error(ticket, now);
                        if let Ok(Some(mut run)) = e.store.run(run_id) {
                            if let Ok(details) = e.forge.pr_details(run.pr_number).await {
                                if !details.head_sha.is_empty() {
                                    run.head_sha = details.head_sha.clone();
                                    e.remember_factory_head(&run, &details.head_sha);
                                }
                                run.mergeable = details.mergeable;
                                run.merge_state = details.merge_state.clone();
                                run.merge_note = merge_note_from(details.mergeable, &details.merge_state, &e.cached_base_branch());
                                let _ = e.store.save_run(&run);
                            }
                            e.refresh_ci(&mut run, now).await;
                        }
                    }
                    Err(err) => e.note_ci_error(ticket, &err, now),
                }
                e.announce(ticket);
            });
        }
    }
}
