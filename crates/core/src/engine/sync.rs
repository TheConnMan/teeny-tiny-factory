use super::*;

fn factory_branch(branch: &str) -> Option<(u64, u64)> {
    let (ticket, id) = branch.strip_prefix("teeny-tiny/")?.split_once('-')?;
    let ticket = ticket.parse::<u64>().ok()?;
    let id = id.parse::<u64>().ok()?;
    (ticket > 0 && id > 0 && branch == format!("teeny-tiny/{ticket}-{id}")).then_some((ticket, id))
}

fn addressed(body: &str, login: &str) -> bool {
    let Some(text) = body.trim_start().strip_prefix('@') else { return false };
    let Some((name, rest)) = text.split_once([' ', '\n', '\t', '\r', ':', ',']) else { return false };
    !name.is_empty() && !rest.trim().is_empty()
        && (name.eq_ignore_ascii_case(login)
            || name.eq_ignore_ascii_case(login.strip_suffix("[bot]").unwrap_or(login)))
}

fn factory_reply(c: &Comment, login: &str) -> Option<RunRow> {
    if !c.is_bot || !c.author.eq_ignore_ascii_case(login) {
        return None;
    }
    let (marker, body) = c.body.split_once('\n')?;
    let (id, kind) = marker.strip_prefix("<!-- tf:run:")?.strip_suffix(" -->")?.split_once(':')?;
    let id = id.parse::<u64>().ok().filter(|&id| id > 0)?;
    let mut row = RunRow { id, state: kind.into(), ended_at: c.created_at, ..Default::default() };
    let (body, evidence) = body.split_once("\n\nEvidence: ").unwrap_or((body, ""));
    row.evidence = evidence.into();
    match kind {
        "question" => {
            let (question, recommendation) = body.split_once("\n\nRecommendation: ").unwrap_or((body, ""));
            row.question = question.into();
            row.recommendation = recommendation.into();
            row.question_comment_id = c.id;
            row.question_at = c.created_at;
        }
        "no_pr" => row.result_reason = body.into(),
        "failed" => row.failure = body.into(),
        _ => return None,
    }
    Some(row)
}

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
        // Running, publishing and message tasks announce their own ticket changes.
        let now = now_unix();
        self.advance_running(now);
        self.advance_publishing(now);
        self.maybe_start_waiting_message_runs(now).await;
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
                && (format!("teeny-tiny/{}-{}", ticket, r.id) == branch
                    || (r.trigger.starts_with("label:") && r.followup && r.pr_number != 0
                        && r.branch == branch && factory_branch(branch).is_some_and(|(n, _)| n == ticket)))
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
            let issues = match e.tracker.list_labelled_issues(&settings.label).await {
                Ok(issues) => issues,
                Err(err) => return e.note_global_error(&err, now),
            };
            let present: HashSet<u64> = issues.iter().map(|i| i.issue.number).collect();
            if let Ok(active) = e.store.active_runs() {
                for run in active {
                    if !present.contains(&run.ticket) {
                        let _ = e.stop_ticket(run.ticket, "Label removed or ticket closed.").await;
                    }
                }
            }
            match e.accept_issues(&settings, issues, now, accept_new).await {
                Ok(()) => e.clear_global_error(),
                Err(err) => e.note_global_error(&err, now),
            }
        });
    }

    async fn factory_outcomes(&self) -> Result<HashMap<u64, RunRow>, String> {
        let mut index = HashMap::new();
        for (branch, pr) in self.forge.factory_prs().await? {
            let Some((ticket, id)) = factory_branch(&branch) else { continue };
            let row = index.entry(ticket).or_insert_with(RunRow::default);
            if (id, pr.number) > (row.id, row.pr_number) {
                row.id = id;
                row.branch = branch;
                row.pr_number = pr.number;
                row.pr_url = pr.url;
                row.state = match pr.state {
                    PrState::Open => "pr_open",
                    PrState::Closed => "closed",
                    PrState::Merged => "merged",
                }.into();
            }
        }
        Ok(index)
    }

    async fn accept_issues(
        &self,
        settings: &Settings,
        issues: Vec<crate::ListedIssue>,
        now: i64,
        accept_new: bool,
    ) -> Result<(), String> {
        let mut prs = None;
        let mut fresh = Vec::new();
        for listed in issues {
            let issue: Issue = listed.issue;
            let number = issue.number;
            let event = issue.label_event.as_ref()
                .filter(|ev| accept_new && ev.id != 0 && is_allowed(settings, &ev.actor));
            let known = self.store.ticket(number).map_err(|e| e.to_string())?;
            let changed = match &known {
                Some(t) => t.title != issue.title || t.body != issue.body || t.url != issue.url
                    || t.author != issue.author,
                None => event.is_some(),
            };
            if changed {
                self.store.upsert_issue(&issue, now).map_err(|e| e.to_string())?;
            }
            let Some(ev) = event else { continue };
            let trigger = format!("label:{}", ev.id);
            if let Some(run) = self.store.run_by_trigger(&trigger).map_err(|e| e.to_string())? {
                if run.ticket != number {
                    return Err(format!("Label event already belongs to ticket #{}.", run.ticket));
                }
                continue;
            }
            self.store.set_started_by(number, &ev.actor).map_err(|e| e.to_string())?;
            if self.store.latest_run(number).map_err(|e| e.to_string())?.is_none() {
                if known.as_ref().is_some_and(|t| now < t.next_retry_at) {
                    continue;
                }
                // Read PR history once per batch of previously unseen tickets.
                let index = match &mut prs {
                    Some(index) => index,
                    None => prs.insert(self.factory_outcomes().await?),
                };
                match self.recover_issue(number, &trigger, index.remove(&number), listed.has_comments, settings, now).await {
                    Ok(restored) => {
                        self.clear_ticket_error(number, now);
                        if restored {
                            continue;
                        }
                    }
                    Err(err) => {
                        self.note_ticket_error(number, &err, now);
                        continue;
                    }
                }
            }
            fresh.push((number, trigger, ev.actor.clone()));
        }
        // Reserve historical IDs before SQLite assigns any new branch or marker IDs.
        for (number, trigger, actor) in fresh {
            self.accept_issue(settings, number, &trigger, &actor, now)?;
        }
        Ok(())
    }

    async fn recover_issue(
        &self, number: u64, trigger: &str, mut outcome: Option<RunRow>,
        has_comments: bool, settings: &Settings, now: i64,
    ) -> Result<bool, String> {
        if has_comments {
            let comments = self.tracker.comments(number).await?;
            let login = self.tracker.own_login().await?;
            if login.is_empty() {
                return Err("Cannot verify the factory bot.".into());
            }
            let latest = comments.iter().filter_map(|c| factory_reply(c, &login)).max_by_key(|r| r.id);
            if let Some(mut reply) = latest.filter(|r| outcome.as_ref().is_none_or(|pr| pr.id < r.id)) {
                if let Some(pr) = outcome.as_ref().filter(|_| matches!(reply.state.as_str(), "failed" | "no_pr")) {
                    // A failed or declined followup does not close or replace the existing PR.
                    reply = RunRow { id: reply.id, followup: true, ..pr.clone() };
                } else if let Some(pr) = outcome.as_ref().filter(|_| reply.state == "question") {
                    // Followup pushes reuse the original branch. Its run ID never
                    // advances, so don't replay an answer already in the history.
                    let answered = comments.iter().any(|c| {
                        if c.id <= reply.question_comment_id {
                            return false;
                        }
                        if c.is_bot {
                            return c.author.eq_ignore_ascii_case(&login) && c.body.starts_with("<!-- tf:answer:");
                        }
                        is_allowed(settings, &c.author) && (addressed(&c.body, &login)
                            || (c.body.contains("\n\n<!-- tf:answer:") && c.body.ends_with(" -->")))
                    });
                    if pr.state != "pr_open" || answered {
                        // Reserve the newer question ID even when showing the PR.
                        reply = RunRow { id: reply.id, followup: true, ..pr.clone() };
                    } else {
                        reply.branch = pr.branch.clone();
                        reply.pr_number = pr.pr_number;
                        reply.pr_url = pr.pr_url.clone();
                        reply.followup = true;
                    }
                }
                outcome = Some(reply);
            }
        }
        let Some(mut row) = outcome else { return Ok(false) };
        row.ticket = number;
        row.trigger = trigger.into();
        if row.ended_at == 0 {
            row.ended_at = now;
        }
        row.created_at = row.ended_at;
        row.updated_at = now;
        self.store.restore_run(&row).map_err(|e| format!("Cannot restore ticket #{number}: {e}"))?;
        Ok(true)
    }

    pub(super) async fn answer_follows_pr(&self, latest: &RunRow) -> Result<bool, String> {
        if latest.pr_number == 0 || latest.branch.is_empty() {
            return Ok(false);
        }
        Ok(self.forge.pr_state(latest.pr_number).await? == PrState::Open)
    }

    fn accept_issue(&self, settings: &Settings, number: u64, trigger: &str, actor: &str, now: i64) -> Result<(), String> {
        if let Some(run_id) = self.store.create_run(
            number,
            trigger,
            "queued",
            now,
            &settings.planner_model,
            &settings.implementer_model,
        ).map_err(|e| e.to_string())? {
            let _ = self.store.delete_queued_updates(number);
            let _ = self.store.add_timeline(
                number, run_id, now, &format!("Label from @{actor} accepted."),
            );
            let _ = self.store.touch_ticket(number, now);
        }
        Ok(())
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
            if latest.state == "pr_open" && latest.pr_number != 0 {
                let ticket = t.number;
                let settings = settings.clone();
                self.spawn_keyed(format!("discussion:{ticket}"), move |e| async move {
                    let Ok(login) = e.tracker.own_login().await else { return };
                    let mut changed = false;
                    for number in [ticket, latest.pr_number] {
                        let Ok(comments) = e.tracker.comments(number).await else { continue };
                        for c in comments {
                            if c.is_bot || !is_allowed(&settings, &c.author)
                                || e.trusted_tf_marker(ticket, &c, &settings, &login) {
                                continue;
                            }
                            let text = neutralize_person_text(c.body.trim());
                            changed |= e.store.record_github_answer(ticket, c.id, &c.author,
                                &text, latest.id, c.created_at).unwrap_or(false);
                        }
                    }
                    if changed { e.announce(ticket); }
                });
                continue;
            }
            let no_pr = latest.state == "no_pr";
            if latest.state != "question" && !no_pr {
                continue;
            }
            let settings = settings.clone();
            let ticket = t.number;
            self.spawn_keyed(format!("answer:{ticket}"), move |e| async move {
                let outcome = match e.tracker.comments(ticket).await {
                    Ok(comments) => {
                        let own_login = match e.tracker.own_login().await {
                            Ok(login) if !login.is_empty() => login,
                            Ok(_) => return e.note_ticket_error(ticket, "Cannot verify the factory bot.", now),
                            Err(err) => return e.note_ticket_error(ticket, &err, now),
                        };
                        let no_pr_marker = format!("<!-- tf:run:{}:no_pr -->", latest.id);
                        let no_pr_floor = comments
                            .iter()
                            .filter(|c| !own_login.is_empty() && c.author.eq_ignore_ascii_case(&own_login) && c.body.contains(&no_pr_marker))
                            .map(|c| c.id)
                            .max()
                            .unwrap_or(0);
                        let eligible = comments.iter().filter(|&c| {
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
                                no_pr_floor > 0 && c.id > no_pr_floor
                            } else if latest.question_comment_id > 0 {
                                c.id > latest.question_comment_id
                            } else {
                                c.created_at > latest.question_at
                            }
                        });
                        let mut chosen = None;
                        for c in eligible {
                            if addressed(&c.body, &own_login) {
                                chosen.get_or_insert(c);
                            } else {
                                let safe = neutralize_person_text(c.body.trim());
                                let _ = e.store.record_github_answer(ticket, c.id, &c.author, &safe, latest.id, c.created_at);
                            }
                        }
                        if let Some(c) = chosen {
                            let followup = match e.answer_follows_pr(&latest).await {
                                Ok(open) => open,
                                Err(err) => return e.note_ticket_error(ticket, &err, now),
                            };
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
                                    if followup {
                                        let _ = e.store.copy_followup_fields(saved.run, &latest, true, now);
                                    }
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
        let config = self.batch_config().await;
        self.apply_config(run, now, &config).await
    }

    pub(super) async fn batch_config(&self) -> Result<(crate::workflow::ParsedWorkflow, bool), String> {
        let sha = match self.forge.default_head().await {
            Ok(h) if !h.is_empty() => h,
            _ => self.store.get_meta("default_head"),
        };
        let text = self.forge.workflow_text_at(&sha).await.map_err(|e| {
            format!("tiny-factory.yaml could not be read: {}.", plain_reason(&e).trim_end_matches('.'))
        })?;
        let parsed = crate::workflow::parse_tiny_factory(&text)?;
        Ok((parsed, self.forge.repo_has_ci().await.unwrap_or(false)))
    }

    pub(super) async fn apply_config(
        &self, run: RunRow, now: i64,
        config: &Result<(crate::workflow::ParsedWorkflow, bool), String>,
    ) -> bool {
        let (parsed, has) = match config {
            Ok(pair) => pair,
            Err(reason) => return self.fail_run_config(run, reason.clone(), now).await,
        };
        let mut run = run;
        if is_workflow_trigger(&run.trigger) && !run.followup {
            run.steps = parsed.steps.clone();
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
            let _ = self.store.set_meta(&ci_key, if *has { "1" } else { "0" });
        }
        false
    }
}
