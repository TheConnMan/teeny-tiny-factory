"""Application service. Outside calls go through injected adapters."""
import hashlib
import logging
import re
import time
from .domain import (ACTIVE, epoch, normalize_review, normalize_review_comment, review_comment_text, project_pr, restore, thread, valid_model, view, workflow)

def now():
    return int(time.time())

def safe(text):
    return text.replace("<!--", "<!\u200b--").replace("@", "@\u200b")

def _check(condition, message):
    if not condition: raise ValueError(message)

def set_starter(t, value):
    t.pop("started_by_id", None)
    if type(value) is int and 0 < value < 2**53: t["started_by_id"] = value

def missing_setup(status):
    def ok(name):
        return bool((status.get(name) or {}).get("configured"))
    tickets = status.get("tickets", "github")
    if tickets == "both":
        tickets = ok("github") and (ok("linear") or ok("jira"))
    else:
        tickets = ok(tickets)
    return [k for k, r in (("tickets", tickets), ("code", ok(status.get("code", "github"))), ("model", ok("model"))) if not r]

class Engine:
    def __init__(self, store, tracker, host, publisher, cluster, config, external=None, notifications=False, slack=False):
        self.ticket_source = "both"
        self.external, self.notifications, self.slack = external, notifications, bool(slack)
        self.slack_coalesce = max(0, int(config.get("TF_SLACK_COALESCE_SECONDS", "2")))
        self.store, self.tracker, self.host = store, tracker, host
        self.publisher, self.cluster = publisher, cluster
        self.repo = config["TF_REPO"]
        self.allowed = {s.strip().lower() for s in config.get("TF_ALLOWED_LOGINS", "").split(",") if s.strip()}
        model = config.get("TF_MODEL", "deepseek/deepseek-v4.1-flash")
        self.defaults = dict(
            repo=self.repo, labels=[config.get("TF_LABEL", "teeny-tiny")],
            repair_ci=False, repair_conflicts=False, max_concurrent=3, spend_limit_usd=5,
            auto_ci=True, auto_merge_level="off", check_timeout_s=600,
            step_timeout_s=900, default_model=model,
            people=[dict(github=name, chat="") for name in sorted(self.allowed)],
        )
        self.import_existing = config.get("TF_IMPORT_EXISTING") == "true"
        self.output = store.output
        self.revision = store.revision
    def save(self, c, t):
        if t.get("kind") == "eval":
            self.store.save(c, t)
            return
        old = self.store.ticket(c, t["number"]) if (self.notifications or self.slack) else None
        if self.notifications:
            messages = {"pr_open": "has a pull request ready for review", "question": "needs an answer",
                        "failed": "failed", "merged": "merged", "no_pr": "finished without a PR"}
            message = messages.get(t["status"])
            if t.get("ci") == "failed" and t["status"] == "pr_open":
                message = "failed CI"
            if old and message and (old["status"], old.get("ci") == "failed") != (t["status"], t.get("ci") == "failed"):
                self.store.notify(c, t["number"], t.get("identifier", f"#{t['number']}"), message)
        self.store.save(c, t)
        if self.slack:
            self._sync_slack(c, t, old)
    def _sync_slack(self, c, t, old=None):
        n = t["number"]
        channel, thread_ts = self.store.slack_thread(c, n)
        if not thread_ts and old and old["status"] == t["status"] and t["status"] not in ACTIVE and old.get("ci") == t.get("ci"):
            return
        if t.get("run", 0) == 0 and t.get("status") != "queued" and not thread_ts:
            return
        run = t.get("run", 0) + 1 if t.get("status") == "queued" else max(t.get("run", 0), 1)
        waiting = t["status"] == "running" and not self.store.contacts(c).get(n, True)
        steps = [dict(name=s["name"], state="pending" if waiting and s["state"] == "live" else s["state"]) for s in t.get("steps", [])]
        activity = ""
        if t["status"] == "queued" or waiting:
            activity = "Waiting for worker contact." if waiting else "Paused" if self.store.get("paused", c=c) else "Waiting for worker slot"
        elif t["status"] in ("running", "publishing"):
            activity = self.store.activity(c, n)
            if not activity:
                live = next((s["name"] for s in steps if s["state"] == "live"), "")
                activity = f"Working on {live}" if live else "Starting worker"
        payload = dict(
            ticket=n, reference=t.get("identifier", f"#{n}"), title=t.get("title", ""),
            status="queued" if waiting else t["status"], run=run, steps=steps, activity=activity,
            summary=t.get("summary", ""), question=t.get("question", ""), failure=t.get("failure", ""),
            ticket_url=t.get("ticket_url", ""), pr_number=t.get("pr_number"), pr_url=t.get("pr_url", ""),
            ci=t.get("ci", "none"), ci_url=t.get("ci_url", ""), cost_usd=round(float(t.get("cost_usd") or 0), 4),
        )
        digest = hashlib.sha256(repr(sorted(payload.items())).encode()).hexdigest()
        urgent = (not old or old.get("status") != t["status"] or old.get("ci") != t.get("ci") or t["status"] not in ACTIVE)
        self.store.upsert_slack_run(c, n, run, channel, thread_ts, payload, digest, urgent, self.slack_coalesce)
    def _external_match(self, t):
        return bool(self.external and getattr(self.external, "source", None) == t.get("external_source"))
    def _require_external(self, t, external=None):
        ext = external or self.external
        if not ext or getattr(ext, "source", None) != t.get("external_source"):
            raise ValueError("External ticket tracker is disconnected.")
        return ext

    def _post_comment(self, t, target, body, marker, token=None):
        if t.get("external_id"):
            return self._require_external(t).comment(t["external_id"], body, marker)
        if not self.tracker:
            raise ValueError("Ticket tracker is disconnected.")
        return self.tracker.comment(target, body, marker, token)

    def _issue_ticket(self, issue):
        ticket = dict(number=issue["number"], title=issue["title"], body=issue.get("body") or "",
                      created_at=epoch(issue["created_at"]), ticket_url=issue["html_url"])
        if issue.get("external_id"):
            ticket.update(external_id=issue["external_id"], external_source=issue.get("external_source"), identifier=issue["identifier"])
        return ticket

    def _cancel_job(self, c, t):
        job = self.store.job(c, t["number"])
        if job:
            self.cluster.delete(job["id"], job["attempt"])
        self.store.cancel(c, t["number"])

    def _comment_reply(self, t, number, login, text, identity, token=None):
        marker = f"<!-- tf:{'answer' if token else 'local'}:{identity} -->"
        body = text if token else f"local:{safe(login)}\n{safe(text)}"
        if t.get("external_id"):
            marker = f"<!-- tf:local:{identity} -->"
            body = f"{safe(login)}\n{safe(text)}"
        target = (t.get("pr_number") or number) if self.tracker is self.host else number
        reply = self._post_comment(t, target, body, marker, token)
        t.setdefault("messages", []).append(dict(at=now(), who="person", name=login, text=text))
        t["sent"] = (t.get("sent", []) + [identity])[-100:]
        t["last_comment"] = max(t.get("last_comment", 0), reply["id"])

    def handle_slack(self, msg):
        settings = self.settings()
        allowed = self.allowed & {p["github"].lower() for p in settings["people"]}
        login = (msg.get("login") or "").strip()
        if not login or login.lower() not in allowed:
            return None
        channel, ts = msg.get("channel", ""), msg.get("ts", "")
        thread_ts, text = msg.get("thread_ts") or "", (msg.get("text") or "").strip()
        if not channel or not ts or not text:
            return None
        event_key = f"slack:{channel}:{ts}"
        ticket_num = self.store.slack_ticket(channel, thread_ts) if thread_ts else None
        if ticket_num:
            with self.store.lock(ticket_num) as c:
                if not self.store.delivered(c, event_key):
                    return None
                t = self.store.ticket(c, ticket_num)
                if not t or (t.get("external_id") and not self._external_match(t)):
                    return None
                v = view(t)
                if t["status"] == "failed" and text.casefold() == "retry":
                    self.change(c, t, "retry", {}, login, None, "slack", event_key)
                elif v["can_answer"] or v["can_message"]:
                    cmd = "answer" if v["can_answer"] else "message"
                    self.change(c, t, cmd, {"id": event_key, "text": text}, login, None, "slack", event_key)
                elif t["status"] not in ("merged", "closed", "merging"):
                    identity = hashlib.sha256(f"{login}:{ticket_num}:{event_key}".encode()).hexdigest()
                    self._comment_reply(t, ticket_num, login, text, identity)
                t["updated_at"] = now()
                self.save(c, t)
                return ticket_num
        if not msg.get("mentioned"):
            return None
        lock_key = -((int(hashlib.sha256(event_key.encode()).hexdigest()[:15], 16) % (2**62 - 100)) + 100)
        with self.store.lock(lock_key) as c:
            if self.store.was_delivered(c, event_key):
                return None
            lines = [line.strip() for line in text.splitlines() if line.strip()]
            title = (lines[0] if lines else "Slack request")[:120]
            marker = f"<!-- tf:local:slack:{channel}:{ts} -->"
            body = f"{safe(login)}\n{safe(text)}"
            creator = self.external if self.ticket_source in ("linear", "jira") else self.tracker
            if not creator or not hasattr(creator, "create_issue"):
                raise ValueError("The configured ticket source cannot create tickets from Slack.")
            issue = creator.create_issue(title, body, settings["labels"][:1], marker)
        n = issue["number"]
        with self.store.lock(n) as c:
            if not self.store.delivered(c, event_key):
                return None
            t = self.store.ticket(c, n)
            if not t:
                t = dict(self._issue_ticket(issue), started_by=login, run=0, updated_at=now(), status="no_pr",
                         summary="", messages=thread(issue, [], creator.login))
            self.store.bind_slack_thread(c, channel, thread_ts or ts, n)
            self.queue(c, t, login, text)
            self.save(c, t)
            return n

    def label_options(self, c=None, saved=None):
        source = self.ticket_source if self.ticket_source in ("linear", "jira") else "github"
        tracker = self.external if source in ("linear", "jira") else self.tracker
        if not tracker:
            raise ValueError("Connect the ticket source first.")
        return dict(source=source, labels=tracker.labels(), selected=self.settings(c, saved)["labels"])

    def settings(self, c=None, saved=None):
        if saved is None:
            saved = self.store.get("settings", {}, c=c)
        settings = {k: saved.get(k, v) for k, v in self.defaults.items()}
        settings["labels"] = saved.get("start_labels", {}).get(self.ticket_source, self.defaults["labels"])
        settings["workflow"] = self.store.get("workflow", "", c=c)
        provider = getattr(self, "providers", None)
        version, model = provider.model_config(c) if provider else (None, None)
        settings["model_provider"] = bool(model)
        if model and model.get("model"):
            settings["default_model"] = model["model"]
        settings["workflow_revision"] = hashlib.sha256(repr((settings["workflow"], settings["default_model"], version if model else None)).encode()).hexdigest()
        try:
            plan = workflow(settings["workflow"])
            settings["workflow_steps"] = plan["steps"][:-1]
        except ValueError as e:
            settings["workflow_error"] = str(e)
        return settings

    def _north_star(self, tickets):
        eval_ids = {t["number"] for t in self.store.tickets() if t.get("kind") == "eval"}
        events = [e for e in self.store.decisions() if e.get("ticket") not in eval_ids]
        decisions = sum(e["kind"] in ("answer", "retry", "review", "merge", "close") for e in events)
        merged = {t["number"] for t in tickets if t.get("status") == "merged"} | {e["ticket"] for e in events if e["kind"] in ("merge", "auto_merge")}
        stopped = {t["number"] for t in tickets if t.get("status") in ("stopped", "no_pr")} | {e["ticket"] for e in events if e["kind"] in ("stopped", "no_pr")}
        shadows = {e["ticket"] or (e.get("data") or {}).get("pr_number"): e["id"] for e in events if e["kind"] == "shadow" and (e.get("data") or {}).get("would_auto_merge")}
        outcomes = {e["ticket"] or (e.get("data") or {}).get("pr_number"): e["kind"] for e in events if e["kind"] in ("merge", "close")}
        streak = 0
        for key in sorted(shadows, key=shadows.get, reverse=True):
            if key not in outcomes: continue
            if outcomes[key] != "merge": break
            streak += 1
        ci = [e for e in events if e["kind"] == "ci_result"]
        def passed(e):
            data = e.get("data") or {}
            return bool(data["passed"] if "passed" in data else data.get("status") == "passed")
        def pr_of(e):
            return (e.get("data") or {}).get("pr_number")
        reviewed = {pr_of(e) for e in events if e["kind"] in ("review", "review_revision")} - {None}
        revised = {pr_of(e) for e in events if e["kind"] == "review_revision"} - {None}
        by_number = {t["number"]: t for t in tickets}
        costs = []
        for number in merged:
            spends = [float((e.get("data") or {}).get("spend")) for e in events if e.get("ticket") == number and isinstance((e.get("data") or {}).get("spend"), (int, float))]
            costs.append(sum(spends) if spends else float((by_number.get(number) or {}).get("cost_usd") or 0))
        return dict(decisions=decisions, merged_prs=len(merged), decisions_per_merged_pr=decisions / len(merged) if merged else 0.0,
                    stopped_declined=len(stopped), shadow_agreement_streak=streak,
                    circuit_breaker="tripped" if self.store.get("circuit_breaker") else "clear",
                    first_try_ci_pass_rate=sum(bool((e.get("data") or {}).get("first_try")) and passed(e) for e in ci) / len(ci) if ci else 0.0,
                    auto_repair_count=sum(e["kind"] == "auto_repair" for e in events),
                    review_revision_rate=len(revised & reviewed) / len(reviewed) if reviewed else 0.0,
                    cost_per_merged_pr=sum(costs) / len(merged) if merged else 0.0)

    def state(self):
        contacts, can_reopen = self.store.contacts(), getattr(self.host, "can_reopen", True)
        ext_src = getattr(self.external, "source", "")
        tickets = [t for t in self.store.tickets() if t.get("kind") != "eval"]
        p = getattr(self, "providers", None)
        try: missing = missing_setup(p.status()) if p else []
        except (AttributeError, KeyError): missing = ["tickets", "code", "model"]
        return dict(repo=self.repo, now=now(), base_branch=self.store.get("base", "main"),
                    paused=self.store.get("paused", False),
                    sync_delayed=(self.store.get("failures", 0) >= 3
                                  or bool(self.external and self.store.get(f"external_delayed:{ext_src}"))),
                    auto_merge_level=self.settings()["auto_merge_level"],
                    missing_setup=missing, north_star=self._north_star(tickets),
                    tickets=[view(t, t.get("status") == "running" and not contacts.get(t["number"], True), can_reopen)
                             for t in tickets])

    def _log(self, c, kind, key, n, interface="engine", actor="factory", data=None):
        return self.store.record_decision(c, kind, key, n, interface, actor, data, now())

    def _complete_steps(self, t, all_steps=False):
        for step in t.get("steps", []):
            if all_steps or step["state"] == "live": step["state"] = "done"

    def _reset_closed_pr(self, t):
        for key in ("pr_number", "pr_url", "branch", "head_sha", "conflict", "ci", "ci_url", "behind",
                    "mergeable", "resume", "auto_repairs", "approval", "prior_impact", "first_published_sha"):
            t.pop(key, None)

    def action(self, cmd, number, fields, login, token=None, github_id=None):
        with self.store.lock(number or 0) as c:
            if cmd in ("pause", "resume"):
                self.store.put(c, "paused", cmd == "pause")
            elif cmd == "settings":
                self.store.model_lock(c)
                saved = self.store.get("settings", {}, c=c)
                s = self.settings(c, saved)
                maximum = int(fields.get("max_concurrent", s["max_concurrent"]))
                if maximum < 1:
                    raise ValueError("Enter a whole number of at least one.")
                if "default_model" in fields and fields.get("workflow_revision") != s["workflow_revision"]:
                    raise ValueError("Workflow changed. Reload Admin before saving.")
                old_default = s["default_model"]
                for key in ("default_model", "channel"):
                    if key in fields:
                        s[key] = fields[key].strip()
                if not valid_model(s["default_model"]):
                    raise ValueError("Enter a default model name.")
                if s["model_provider"] and s["default_model"] != old_default:
                    provider = getattr(self, "providers", None)
                    if provider:
                        provider.set_model(c, s["default_model"])
                s["start_labels"] = saved.get("start_labels", {})
                if "labels" in fields:
                    options, labels = self.label_options(c, saved), fields["labels"]
                    if (fields.get("label_source") != options["source"] or not isinstance(labels, list) or not labels or not all(isinstance(v, str) and v in options["labels"] for v in labels)):
                        raise ValueError("Choose labels from the current ticket source.")
                    s["start_labels"][self.ticket_source] = list(dict.fromkeys(labels))
                s.pop("labels")
                for flag in ("repair_ci", "repair_conflicts"):
                    if flag in fields:
                        s[flag] = fields[flag] == "true"
                if "people" in fields:
                    s["people"] = [dict(github=row.partition(",")[0].strip(), chat=row.partition(",")[2].strip())
                                   for row in fields["people"].splitlines() if row.strip()]
                for key in ("check_timeout_s", "step_timeout_s"):
                    if key in fields:
                        raw = str(fields[key]).strip() if not isinstance(fields[key], bool) else ""
                        if not raw.isascii() or not raw.isdecimal() or not 1 <= int(raw) <= 86400:
                            raise ValueError("Enter a whole number from 1 to 86400 seconds.")
                        s[key] = int(raw)
                s.update(max_concurrent=maximum, spend_limit_usd=float(fields.get("spend_limit_usd", s["spend_limit_usd"])),
                         auto_ci=fields.get("auto_ci", str(s["auto_ci"])).lower() == "true")
                if "auto_merge_level" in fields: s["auto_merge_level"] = fields["auto_merge_level"].strip()
                if s.get("auto_merge_level", "off") not in ("off", "shadow", "low", "low_medium"):
                    raise ValueError("Choose off, shadow, low or low_medium for auto-merge.")
                self.store.put(c, "dirty", time.time())
                self.store.put(c, "settings", {k: v for k, v in s.items() if not k.startswith("workflow")})
            elif cmd in ("dismiss", "undo"):
                self.store.dismiss(c, fields["tickets"], cmd == "dismiss")
            else:
                t = self.store.ticket(c, number)
                if not t:
                    raise ValueError("Ticket not found.")
                self.change(c, t, cmd, fields, login, token, github_id=github_id)
                t["updated_at"] = now()
                self.save(c, t)
                return {"ticket": view(t, can_reopen=getattr(self.host, "can_reopen", True))}
        return {}

    def change(self, c, t, cmd, fields, login, token, interface="web", source_key="", github_id=None):
        n = t["number"]
        pr = t.get("pr_number")
        sha = fields.get("sha", "")
        if cmd in ("message", "answer"):
            body = fields.get("text", "").strip()
            key = str(fields.get("id", ""))
            if not body or len(body) > 50000 or not key:
                raise ValueError("Enter a message and try again.")
            identity = hashlib.sha256(f"{login}:{n}:{key}".encode()).hexdigest()
            if identity in t.get("sent", []):
                return
            if not view(t)["can_" + cmd]:
                raise ValueError("Refresh the ticket before replying.")
            closed = t["status"] == "closed"
            if closed: self._reset_closed_pr(t)
            self._comment_reply(t, n, login, body, identity, token)
            if cmd == "answer": self._log(c, "answer", f"decision:answer:{interface}:{n}:{identity}", n, interface, login, {"text": body[:500]})
            self.queue(c, t, login, body, "message" if cmd == "message" and not closed else "work", github_id=github_id)
        elif cmd == "stop" and t["status"] in ACTIVE:
            self._cancel_job(c, t)
            t.pop("resume", None)
            t.update(status="stopped", ended_at=now())
        elif cmd == "retry" and view(t)["can_retry"]:
            closed = t["status"] == "closed"
            if closed: self._reset_closed_pr(t)
            self.queue(c, t, login, t.get("request", ""), "work" if closed else t.get("kind", "work"), github_id=github_id)
            self._log(c, "retry", f"decision:retry:{interface}:{n}:{source_key or now()}", n, interface, login)
        elif cmd == "cancel_merge" and t["status"] == "merging" and sha == t["head_sha"]:
            t.pop("approval")
            t.update(status="waiting_ci")
        elif pr and cmd == "reopen" and view(t, can_reopen=getattr(self.host, "can_reopen", True))["can_reopen"]:
            self.host.reopen(pr)
            project_pr(t, self.host.pr(pr))
        elif pr and view(t)["can_close"]:
            if cmd == "run_ci":
                self.host.rerun(pr, t["head_sha"])
                t.update(ci="running", status="waiting_ci")
                return
            current = self.host.pr(pr)
            if current["head"]["sha"] != sha or current["state"] != "open" or not sha:
                raise ValueError("The branch changed. Review it again.")
            project_pr(t, current)
            if cmd == "close":
                self.host.close(pr, sha)
                t.pop("resume", None)
                t["status"] = "closed"
                self._log(c, "close", f"decision:close:{interface}:{n}:{pr}:{sha}", n, interface, login, dict(pr_number=pr, head_sha=sha, base=current["base"]["ref"]))
            elif cmd == "merge" and view(t)["can_merge"]:
                if current["ci"] == "running":
                    t.update(status="merging", approval=dict(sha=sha, actor=login, pr=pr, base=current["base"]["ref"], at=now()))
                    self._log(c, "merge", f"decision:merge:{interface}:{t['number']}:{pr}:{sha}", t["number"],
                              interface, login, dict(pr_number=pr, head_sha=sha, base=current["base"]["ref"]))
                    return
                self.host.merge(pr, sha, base=current["base"]["ref"])
                t.update(status="merged", merged_by=login)
                self._log(c, "merge", f"decision:merge:{interface}:{t['number']}:{pr}:{sha}", t["number"],
                          interface, login, dict(pr_number=pr, head_sha=sha, base=current["base"]["ref"]))
            elif cmd == "fix_conflict" and view(t)["can_fix_conflict"]:
                self.queue(c, t, login, "Resolve the conflict and keep both sides' changes.", "conflict", github_id=github_id)
            else:
                raise ValueError("Check the current pull request before continuing.")
        else:
            raise ValueError("This action is no longer available.")

    def queue(self, c, t, actor, request="", kind="work", github_id=None):
        self.store.model_lock(c)
        t.pop("unconfirmed", None)
        set_starter(t, github_id)
        values = {"prior_question": str(t.get("question") or "").strip(),
                  "prior_summary": str(t.get("summary") or t.get("plan") or "").strip()}
        ctx = {key: value for key, value in values.items() if value}
        if messages := [dict(m, text=str(m.get("text") or "")[:1000]) for m in (t.get("messages") or [])[-10:]]:
            ctx["recent_messages"] = messages
        if not (ctx.get("prior_question") or ctx.get("prior_summary") or t.get("run", 0) > 0 or kind == "message"):
            ctx = {}
        for key in ("prior_question", "prior_summary", "recent_messages"):
            t.pop(key, None)
        prior = [x for x in (t.get("impact"), t.get("prior_impact")) if x in ("low", "medium", "high")]
        if t.get("pr_number") and prior: t["prior_impact"] = max(prior, key=("low", "medium", "high").index)
        else: t.pop("prior_impact", None)
        for key in ("impact", "impact_reasons", "review"):
            t.pop(key, None)
        t.update(ctx, status="queued", started_by=actor, request=request, kind=kind, dismissed=False,
                 summary="", question="", failure="", started_at=None, ended_at=0, updated_at=now())

    def _eval_enabled(self, value):
        return value.strip().lower() in ("true", "1", "yes", "on") if isinstance(value, str) else bool(value)

    def _eval_number(self, value, message):
        try:
            return int(value)
        except (TypeError, ValueError):
            raise ValueError(message) from None

    def _eval_held_out(self, value):
        _check(isinstance(value, dict), "held_out_files must be an object.")
        excluded = {"__pycache__", ".pytest_cache", ".mypy_cache", ".ruff_cache", "node_modules", ".venv"}
        for path, content in value.items():
            parts = path.split("/") if isinstance(path, str) else []
            _check(isinstance(path, str) and path and "\\" not in path and not path.startswith("/")
                   and not re.search(r"[\x00-\x1f\x7f]", path)
                   and all(p not in ("", ".", "..", ".git") for p in parts)
                   and not any(p in excluded or p.endswith(".egg-info") for p in parts)
                   and parts[-1] not in (".coverage", ".DS_Store") and not parts[-1].endswith((".pyc", ".pyo")),
                   f"Unsafe held-out path: {path!r}")
            _check(isinstance(content, str) and re.fullmatch(
                r"(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?", content) is not None,
                f"Invalid base64 content for held-out path: {path}")
        return dict(value)

    def _eval_fields(self, t, result, status, cost):
        expected = (t.get("eval") or {}).get("expected_outcome") or "pr"
        ended = now()
        t.update(status=status, outcome_ok=status == expected, ended_at=ended, updated_at=ended,
                 repo_check_passed=bool(result.get("repo_check_passed")),
                 held_out_passed=bool(result.get("held_out_passed")),
                 changed_files=int(result.get("changed_files") or 0), changed_lines=int(result.get("changed_lines") or 0),
                 impact=result.get("impact"), review=result.get("review"), cost_usd=cost,
                 duration_s=max(0, ended - int(t.get("started_at") or ended)))

    def eval_case(self, fields, login=""):
        with self.store.lock(-6) as c:
            raw_number = fields.get("ticket") or fields.get("number") or fields.get("ticket_number")
            num = self._eval_number(raw_number, "A ticket number is required.")
            t = self.store.ticket(c, num)
            _check(t and t.get("kind") != "eval", "Ticket not found.")
            pull = self.host.pr(t["pr_number"]) if t.get("pr_number") else {}
            branch = t.get("branch") or f"teeny-tiny/{num}-{time.time_ns() // 1000}"
            requested_base = str(fields.get("base_sha") or "")
            _check(not requested_base or re.fullmatch("[a-f0-9]{40}", requested_base), "Invalid base commit.")
            base_sha, held = self.publisher.pin_base(num, branch, pull, base_sha=requested_base or None)
            status = t.get("status", "")
            prompt = fields.get("prompt") or f"{t.get('title', '')}\n\n{t.get('body', '')}".strip()
            expected = fields.get("expected_outcome") or (
                "pr" if status in ("merged", "pr_open", "waiting_ci", "merging") else status or "pr"
            )
            held_in = self._eval_held_out(fields.get("held_out_files", held))
            cases = self.store.get("eval_cases", [], c=c)
            case = {"id": max([x.get("id", 0) for x in cases] + [0]) + 1, "ticket": num,
                    "base_sha": base_sha, "prompt": str(prompt), "expected_outcome": str(expected),
                    "check_override": str(fields.get("check_override") or ""),
                    "held_out_files": held_in, "enabled": self._eval_enabled(fields.get("enabled", True)),
                    "created_at": now(), "updated_at": now()}
            self.store.put(c, "eval_cases", cases + [case])
            return case

    def update_eval_case(self, case_id, fields, login=""):
        with self.store.lock(-6) as c:
            cases = self.store.get("eval_cases", [], c=c)
            case = next((x for x in cases if x.get("id") == case_id), None)
            _check(case, "Eval case not found.")
            case.update({key: str(fields[key] or "") for key in ("prompt", "expected_outcome", "check_override") if key in fields})
            if "held_out_files" in fields:
                case["held_out_files"] = self._eval_held_out(fields["held_out_files"])
            case["enabled"] = self._eval_enabled(fields["enabled"]) if "enabled" in fields else case.get("enabled", True)
            case["updated_at"] = now()
            self.store.put(c, "eval_cases", cases)
            return case

    def eval_suites(self):
        with self.store.lock(-6) as c:
            return self.store.get("eval_suites", [], c=c)

    def eval_suite(self, fields, login=""):
        with self.store.lock(-6) as c:
            cases = self.store.get("eval_cases", [], c=c)
            suites = self.store.get("eval_suites", [], c=c)
            by_id = {x["id"]: x for x in cases}
            raw_ids = fields.get("cases", fields.get("case_ids"))
            raw_ids = [x.strip() for x in raw_ids.split(",") if x.strip()] if isinstance(raw_ids, str) else raw_ids
            _check(isinstance(raw_ids, list) and raw_ids, "Choose at least one enabled eval case.")
            ids = list(dict.fromkeys(self._eval_number(raw, "Invalid eval case.") for raw in raw_ids))
            _check(all(cid in by_id and by_id[cid].get("enabled") for cid in ids), "Choose enabled eval cases.")
            raw_variants = fields.get("variants")
            _check(isinstance(raw_variants, list) and raw_variants, "Add at least one model and workflow variant.")
            s = self.settings(c)
            defaults = dict(check_timeout=s["check_timeout_s"], step_timeout=s["step_timeout_s"])
            variants = []
            for item in raw_variants:
                model = str(item.get("model") or "").strip() if isinstance(item, dict) else ""
                wf = item.get("workflow", item.get("workflow_yaml", s.get("workflow", ""))) if isinstance(item, dict) else None
                _check(valid_model(model) and isinstance(wf, str), "Each variant needs a valid model and workflow YAML.")
                workflow(wf, defaults)
                variants.append({"model": model, "workflow": wf})
            try:
                spend = float(fields.get("spend_limit_usd", fields.get("spend_limit")))
            except (TypeError, ValueError):
                raise ValueError("Enter a positive spend limit.") from None
            _check(0 < spend < float("inf"), "Enter a positive spend limit.")
            suite_id = max([x.get("id", 0) for x in suites] + [0]) + 1
            runs = []
            next_num = max([1_000_000_000_000] + [t["number"] for t in self.store.tickets(c=c) if t["number"] >= 1_000_000_000_000]) + 1
            share = spend / (len(ids) * len(variants))
            for cid in ids:
                case = by_id[cid]
                for vi, variant in enumerate(variants):
                    n = next_num
                    next_num += 1
                    runs.append(n)
                    ev = {"suite_id": suite_id, "case_id": cid, "variant": vi, "model": variant["model"],
                          "workflow": variant["workflow"], "spend_limit_usd": share,
                          "base_sha": case["base_sha"], "prompt": case["prompt"],
                          "expected_outcome": case.get("expected_outcome", ""),
                          "check_override": case.get("check_override", ""),
                          "held_out_files": case.get("held_out_files", {})}
                    ticket = {"number": n, "title": f"Eval case {cid}", "body": case["prompt"],
                              "request": "", "kind": "eval", "status": "queued", "run": 0,
                              "started_by": login or "factory", "updated_at": now(),
                              "started_at": None, "eval": ev}
                    self.store.save(c, ticket)
            suite = {"id": suite_id, "cases": ids, "variants": variants,
                     "spend_limit_usd": spend, "runs": runs, "created_at": now()}
            self.store.put(c, "eval_suites", suites + [suite])
            return suite

    def eval_suite_results(self, suite_id):
        with self.store.lock(-6) as c:
            suites = self.store.get("eval_suites", [], c=c)
            suite = next((x for x in suites if x.get("id") == suite_id), None)
            _check(suite, "Eval suite not found.")
            tickets = {t.get("number"): t for t in self.store.tickets(c=c)}
            cases = {x.get("id"): x for x in self.store.get("eval_cases", [], c=c)}
            rows = []
            for n in suite.get("runs", []):
                t = tickets.get(n, {})
                ev = t.get("eval") or {}
                review = t.get("review") if isinstance(t.get("review"), dict) else None
                rows.append(dict(ev, number=n, ticket=n, status=t.get("status"),
                                 outcome_ok=bool(t.get("outcome_ok")),
                                 repo_check_passed=bool(t.get("repo_check_passed")),
                                 held_out_passed=bool(t.get("held_out_passed")),
                                 impact=t.get("impact"), review=review, changed_files=t.get("changed_files", 0),
                                 changed_lines=t.get("changed_lines", 0), cost_usd=float(t.get("cost_usd") or 0),
                                 duration_s=float(t.get("duration_s") or 0)))
            variants = []
            for vi, variant in enumerate(suite.get("variants", [])):
                mine = [x for x in rows if x["variant"] == vi]
                count = len(mine)
                passes = sum(x["outcome_ok"] for x in mine)
                validated = sum(x["outcome_ok"] and x["repo_check_passed"] and (x["held_out_passed"] or not (
                    x.get("held_out_files") or (cases.get(x.get("case_id")) or {}).get("held_out_files"))) for x in mine)
                cost = sum(x["cost_usd"] for x in mine)
                durations = sorted(x["duration_s"] for x in mine)
                mid = len(durations) // 2
                median = 0.0 if not durations else (
                    durations[mid] if len(durations) % 2 else (durations[mid - 1] + durations[mid]) / 2)
                rate = lambda value: value / count if count else 0.0
                metrics = {"outcome_pass_rate": rate(passes),
                           "repo_check_pass_rate": rate(sum(x["repo_check_passed"] for x in mine)),
                           "held_out_pass_rate": rate(sum(x["held_out_passed"] for x in mine)),
                           "review_approve_rate": rate(sum(
                               bool(x["review"] and x["review"].get("verdict") == "approve") for x in mine)),
                           "total_cost_usd": cost, "cost_per_pass_usd": cost / validated if validated else None,
                           "median_duration_s": median}
                variants.append({**variant, "metrics": metrics, **metrics})
            return {"suite": suite, "cases": rows, "runs": rows, "variants": variants}

    def _sync_error(self, n, exc):
        logging.getLogger(__name__).warning("Sync failed for ticket %s: %s", n, type(exc).__name__)
        try:
            with self.store.lock(n) as c:
                if t := self.store.ticket(c, n):
                    self.store.save(c, dict(t, sync_error_count=int(t.get("sync_error_count") or 0) + 1))
        except BlockingIOError: pass

    def sync(self):
        started = time.time()
        with self.store.lock(-1) as sync:
            settings = self.settings()
            importing = self.import_existing and not self.store.get("synced")
            def matching(tracker):
                rows = {}
                for label in settings["labels"]:
                    for row in tracker.issues(label):
                        prior = rows.get(row["number"], {}).get("label_id")
                        if not prior or (row.get("label_id") and row["label_id"] > prior):
                            rows[row["number"]] = row
                return rows.values()
            issues = [] if self.ticket_source in ("linear", "jira") or not self.tracker else matching(self.tracker)
            visible = {issue["number"] for issue in issues}
            pulls = {}
            for p in self.host.pulls():
                match = re.fullmatch(r"teeny-tiny/(\d+)-\d+", p["head"]["ref"])
                if match:
                    n = int(match[1])
                    if n not in pulls or p["number"] > pulls[n]["number"]:
                        pulls[n] = p
            self.store.put(sync, "workflow", self.host.workflow())
            if pulls:
                self.store.put(sync, "base", next(iter(pulls.values()))["base"]["ref"])
            refreshed = set()
            for issue in issues:
                n = issue["number"]
                pull = pulls.get(n)
                try:
                    self.refresh(issue, pull, settings, importing)
                except Exception as exc:
                    self._sync_error(n, exc)
                    continue
                if pull:
                    refreshed.add(n)
            # Reconcile tracked pull requests that no longer match an active issue label.
            for row in self.store.pending_reviews(sync):
                n = row["number"]
                if n in refreshed:
                    continue
                try:
                    with self.store.lock(n) as c:
                        ticket = self.store.ticket(c, n)
                        number = ticket.get("pr_number") if ticket else None
                        if not number or ticket["status"] not in ("pr_open", "waiting_ci", "merging"):
                            continue
                        project_pr(ticket, self.host.pr(number))
                        if ticket["status"] in ("merged", "closed"):
                            ticket.pop("approval", None)
                        self.save(c, ticket)
                except Exception as exc:
                    self._sync_error(n, exc)
                    continue
            external = self.external
            external_visible = set()
            if external and self.ticket_source != "github":
                src = getattr(external, "source", "external")
                initial = not self.store.get(f"external_synced:{src}")
                try:
                    external_issues = list(matching(external))
                    external_visible = {issue["number"] for issue in external_issues}
                    for issue in external_issues:
                        try:
                            self.refresh(issue, pulls.get(issue["number"]), settings, initial, external=external)
                        except Exception as exc:
                            self._sync_error(issue["number"], exc)
                            continue
                except RuntimeError:
                    self.store.put(sync, f"external_delayed:{src}", True)
                else:
                    self.store.put(sync, f"external_delayed:{src}", False)
                    self.store.put(sync, f"external_synced:{src}", started)
            for ticket in (t for t in self.store.tickets() if t.get("kind") != "eval"):
                n = ticket["number"]
                if ticket.get("status") not in ("queued", "running") or ticket.get("pr_number"):
                    continue
                if ticket.get("external_id"):
                    tracker, active = (self.external if self._external_match(ticket) else None), external_visible
                else:
                    tracker, active = self.tracker, visible
                if not tracker or n in active:
                    continue
                if not settings["labels"]:
                    continue
                try:
                    if any(row["number"] == n for label in settings["labels"] for row in tracker.issues(label)):
                        continue
                except Exception as exc:
                    self._sync_error(n, exc)
                    continue
                try:
                    with self.store.lock(n) as c:
                        current = self.store.ticket(c, n)
                        if current.get("status") not in ("queued", "running") or current.get("pr_number"):
                            continue
                        self._cancel_job(c, current)
                        self._complete_steps(current)
                        current.update(status="stopped", summary="Start label removed.", dismissed=True,
                                       ended_at=now(), updated_at=now())
                        self.save(c, current)
                except Exception as exc:
                    self._sync_error(n, exc)
                    continue
            self._sync_reverts(sync)
            self.store.put(sync, "failures", 0)
            self.store.put(sync, "synced", started)

    def _sync_reverts(self, c):
        merges = {t["pr_number"]: t for t in self.store.tickets() if t.get("merged_by") == "factory-auto" and t.get("pr_number") and t.get("head_sha")}
        reader = getattr(self.host, "commits", None)
        if not merges or not callable(reader):
            return
        try:
            rows = reader()
        except Exception:
            return
        rows = [
            dict(sha=r.get("sha") or r.get("hash") or "",
                 message=r.get("message") or ((r.get("commit") or {}).get("message")) or r.get("title") or "")
            for r in (rows or []) if isinstance(r, dict)
        ]
        hw = self.store.get("commit_high_water")
        if rows and rows[0]["sha"]:
            self.store.put(c, "commit_high_water", rows[0]["sha"])
        for row in rows:
            if hw and row["sha"] == hw:
                break
            sha, msg = row["sha"], row["message"]
            hit = None
            if sha and "revert" in msg.casefold():
                hit = next((t for pr, t in merges.items()
                            if re.search(rf"(?:#|pull/|!|\bpr\s*){pr}\b", msg, re.I)
                            or t["head_sha"][:7].casefold() in msg.casefold()), None)
            if not hit:
                continue
            prev = self.settings(c)["auto_merge_level"]
            demote = prev in ("low", "low_medium")
            detail = dict(revert_sha=sha, pr_number=hit.get("pr_number"), head_sha=hit["head_sha"],
                          previous=prev, level="shadow" if demote else prev, demoted=demote)
            if not self._log(c, "circuit_breaker", f"revert:{sha}", hit.get("number"), data=detail):
                continue
            if demote:
                self.store.put(c, "settings", dict(self.store.get("settings", {}, c=c), auto_merge_level="shadow"))
                self.store.put(c, "circuit_breaker", detail)
                self.store.notify(
                    c, hit.get("number"), hit.get("identifier") or f"#{hit['number']}",
                    f"Auto-merge circuit breaker tripped by revert {sha[:7]}; level changed from {prev} to shadow.")

    def _owns_head(self, t, pr, allowed):
        if t.get("pr_number") != pr["number"]:
            return False
        if t.get("published_sha") == pr["head"]["sha"]:
            return True
        if (str(t.get("started_by") or "").lower() not in allowed or t.get("run", 0) <= 0 or not re.fullmatch(rf"teeny-tiny/{t['number']}-\d+", pr["head"]["ref"])):
            return False
        published, base_sha = t.get("published_sha") or "", (pr.get("base") or {}).get("sha") or ""
        reader = getattr(self.host, "commits", None)
        if not published or not base_sha or not callable(reader):
            return False
        try:
            rows = reader(pr["head"]["ref"])
        except Exception:
            return False
        head = next((row for row in rows or [] if isinstance(row, dict) and row.get("sha") == pr["head"]["sha"]), None)
        if not head:
            return False
        parents = [p.get("sha") if isinstance(p, dict) else p for p in head.get("parents") or []]
        if len(parents) != 2 or set(parents) != {published, base_sha}:
            return False
        bot = str(getattr(self.tracker, "login", "") or "").casefold()
        bot_mail = str(getattr(self.host, "author_email", "") or "").casefold()
        def trusted(role):
            user = head.get(role) if isinstance(head.get(role), dict) else {}
            commit = head.get("commit") if isinstance(head.get("commit"), dict) else {}
            meta = commit.get(role) if isinstance(commit.get(role), dict) else {}
            login = str(user.get("login") or "").casefold()
            if login:
                return login in allowed or login == bot or user.get("type") == "Bot" or login == "web-flow"
            name, mail = str(meta.get("name") or "").casefold(), str(meta.get("email") or "").casefold()
            return bool(name or mail) and (name in allowed or name == bot or name == "github" or (bot_mail and mail == bot_mail) or mail == "noreply@github.com")
        return trusted("author") and trusted("committer")

    def refresh(self, issue, pull, settings, importing, external=None):
        n = issue["number"]
        with self.store.lock(n) as c:
            t = self.store.ticket(c, n)
            first = not t
            external_id, external_source = issue.get("external_id"), issue.get("external_source")
            if t and (t.get("external_id") != external_id or t.get("external_source") != external_source):
                raise ValueError("Ticket identity mismatch.")
            if pull and pull.get("state") != "open" and (not t or t.get("pr_number") != pull["number"]):
                pull = None
            t.update(self._issue_ticket(issue))
            actor = issue.get("label_actor", "")
            allowed = self.allowed & {p["github"].lower() for p in settings["people"]}
            if first:
                t.update(started_by=actor, run=0, updated_at=epoch(issue["updated_at"]),
                         status="no_pr", summary="Waiting for an authorized label.")
                set_starter(t, issue.get("label_actor_id"))
            if t["status"] in ACTIVE:
                return
            prior_status, prior_merged_by = t.get("status"), t.get("merged_by", "")
            ext = self._require_external(t, external) if external_id else None
            comments = ext.comments(external_id) if external_id else (self.tracker.comments(n) if issue.get("comments") else [])
            reviews, inline = [], []
            if pull:
                pr = self.host.pr(pull["number"]) if pull["state"] == "open" else pull
                # pulls() only returns this app's branches in the configured repository.
                imported = not t.get("run") and issue.get("label_id") and actor.lower() in allowed
                exact_head = t.get("pr_number") == pr["number"] and t.get("published_sha") == pr["head"]["sha"]
                own_head = self._owns_head(t, pr, allowed)
                owned = not t.get("dismissed") and (imported or (own_head and t["started_by"].lower() in allowed))
                recovered = (t.get("status") == "failed" and t.get("unconfirmed") and owned and exact_head and pr["state"] == "open")
                if recovered:
                    t.pop("unconfirmed", None)
                    t.pop("errors", None)
                    t.update(failure="", ended_at=t.get("ended_at") or now())
                    self._complete_steps(t, True)
                    project_pr(t, pr)
                if not recovered and not (t.get("status") in ("question", "failed", "stopped") and pr["state"] == "open" and (t.get("head_sha") == pr["head"]["sha"] or t.get("unconfirmed"))):
                    project_pr(t, pr)
                if owned and t.get("ci") in ("passed", "failed") and t.get("head_sha"):
                    first_sha = t.get("first_published_sha") or t.get("published_sha") or t["head_sha"]
                    repaired = t.get("run", 0) > 1 or t["head_sha"] != first_sha or any(
                        e["kind"] == "auto_repair" and e["ticket"] == n
                        and (e.get("data") or {}).get("pr_number") == t.get("pr_number") for e in self.store.decisions())
                    self._log(c, "ci_result", f"ci_result:{n}:{t.get('run', 0)}:{t['head_sha']}", n,
                              data=dict(run=t.get("run", 0), pr_number=t.get("pr_number"), head_sha=t["head_sha"],
                                        status=t["ci"], passed=t["ci"] == "passed", first_try=not repaired))
                if external_id or self.tracker is self.host:
                    replies = self.host.comments(pull["number"])
                    if external_id:
                        replies = [dict(r, id=epoch(r["created_at"]) * 1000000) for r in replies]
                    comments += replies
                if owned and pr.get("state") == "open":
                    reviews = [normalize_review(r) for r in getattr(self.host, "reviews", lambda n: [])(pull["number"])]
                    inline = [normalize_review_comment(r) for r in getattr(self.host, "review_comments", lambda n: [])(pull["number"])]
            if approval := t.pop("approval", None):
                if not pull:
                    t.update(status="failed", failure="The approved pull request is missing.")
                elif (t["head_sha"] == approval["sha"] and t["pr_number"] == approval["pr"] and approval.get("base") and t.get("base_branch") == approval.get("base") and now() - approval["at"] < 86400 and not t["conflict"]):
                    if t["ci"] == "passed" and view(t)["can_merge"]:
                        try:
                            self.host.merge(t["pr_number"], t["head_sha"], base=approval["base"])
                        except (ValueError, RuntimeError) as exc:
                            self.fail(c, t, f"Merge refused: {exc}")
                        else:
                            t.update(status="merged", merged_by=approval["actor"])
                    elif t["status"] == "waiting_ci":
                        t.update(status="merging", approval=approval)
            comments.sort(key=lambda x: x["id"])
            bot = ext.login if external_id else self.tracker.login
            if prior_merged_by == "factory-auto" and t.get("status") == "merged": t["merged_by"] = "factory-auto"
            for r in reviews:
                u, login = r.get("user") or {}, (r.get("user") or {}).get("login", "")
                if login and u.get("type") != "Bot" and login.casefold() != str(bot).casefold():
                    self._log(c, "review", f"decision:review:github:{pr['number']}:{r.get('id') or login + r.get('created_at', '')}", n, "github", login, dict(state=r.get("state", ""), pr_number=pr["number"], head_sha=pr["head"]["sha"]))
                    if r.get("state") == "CHANGES_REQUESTED":
                        self._log(c, "review_revision", f"review_revision:{n}:{pr['number']}:{r.get('id') or login + r.get('created_at', '')}", n, "github", login,
                                  dict(pr_number=pr["number"], review_id=r.get("id") or 0, head_sha=pr["head"]["sha"]))
            if pull and prior_status in ("pr_open", "waiting_ci") and pr.get("state") != "open" and t.get("merged_by") != "factory-auto":
                kind = "merge" if t.get("status") == "merged" else "close"
                actor = ((pr.get("merged_by") if kind == "merge" else pr.get("closed_by")) or {}).get("login", "")
                self._log(c, kind, f"decision:{kind}:github:{n}:{pr['number']}:{pr['head']['sha']}", n, "github", actor, dict(pr_number=pr["number"], head_sha=pr["head"]["sha"], base=(pr.get("base") or {}).get("ref", "")))
            t["messages"] = thread(issue, comments, bot, reviews, inline)
            previous = restore(comments, bot)
            if first and not pull:
                if previous:
                    t.update(previous)
                elif importing:
                    t.update(status="stopped", summary="Imported existing ticket. Retry to start work.")
                elif actor.lower() in allowed and issue.get("label_id"):
                    self.queue(c, t, actor, github_id=issue.get("label_actor_id"))
            for comment in reversed(comments):
                user = comment["user"]["login"]
                text = comment.get("body") or ""
                if comment["id"] <= t.get("last_comment", 0):
                    break
                if user == bot:
                    continue
                if (user.lower() in allowed and comment["user"].get("type") == "User"
                        and re.match(r"^@" + re.escape(bot.removesuffix("[bot]")) + r"\b", text.strip(), re.I)
                        and view(t)["can_message"] and not first):
                    if t.get("status") == "question": self._log(c, "answer", f"decision:answer:github:{n}:{comment['id']}", n, "github", user, {"text": text[:500]})
                    self.queue(c, t, user, text, github_id=comment["user"].get("id"))
                    break
            if (t.get("status") == "stopped" and t.get("dismissed") and t.get("summary") == "Start label removed." and actor.lower() in allowed):
                self.queue(c, t, actor)
            if pull and owned and pr.get("state") == "open" and not first and view(t)["can_message"]:
                self._queue_review(c, t, reviews, inline, allowed, bot)
            if pull and owned and t["status"] == "pr_open" and not self.store.get("paused", c=c):
                kind = "conflict" if t["conflict"] else "ci" if t["ci"] == "failed" else ""
                enabled = settings["repair_conflicts"] if kind == "conflict" else settings["repair_ci"]
                if kind and enabled:
                    base_sha = (pr.get("base") or {}).get("sha", "")
                    state = ([t["pr_number"], t["head_sha"], base_sha] if kind == "conflict" else [t["pr_number"], t["head_sha"]])
                    repairs = t.get("auto_repairs") or []
                    spent = t.get("total_cost_usd") if t.get("total_cost_usd") is not None else t.get("cost_usd")
                    if (state not in repairs and len(repairs) < 5 and float(spent or 0) < settings["spend_limit_usd"]):
                        t["auto_repairs"] = repairs + [state]
                        request = ("Resolve the conflict and keep both sides' changes." if kind == "conflict" else
                                   "Reproduce the failing checks locally and fix the cause. Do not weaken checks. " + t["ci_url"]
                                   + " Failed checks: " + ", ".join(pr.get("failed_checks", []))[:400])
                        self.queue(c, t, actor if imported else t["started_by"], request, kind, github_id=issue.get("label_actor_id") if imported else t.get("started_by_id"))
                        self._log(c, "auto_repair",
                                  f"auto_repair:{n}:{t.get('run', 0) + 1}:{kind}:{t.get('pr_number')}:{t.get('head_sha')}:{base_sha}",
                                  n, data=dict(run=t.get("run", 0) + 1, kind=kind, pr_number=t.get("pr_number"),
                                               head_sha=t.get("head_sha"), base=base_sha,
                                               base_ref=(pr.get("base") or {}).get("ref", "")))
            if pull and owned and pr.get("state") == "open" and not self.store.get("paused", c=c): self._auto_merge(c, t, pr, settings, reviews)
            t["last_comment"] = max([t.get("last_comment", 0)] + [r["id"] for r in comments + reviews + inline])
            self.save(c, t)

    def _eligible(self, t, level, reviews):
        if level == "off": return False
        allowed, review = (("low", "medium") if level == "low_medium" else ("low",)), t.get("review")
        if t.get("impact") not in allowed or t.get("ci") != "passed" or not view(t)["can_merge"]: return False
        if not any(isinstance(x, str) and "passed" in x.casefold() and not x.startswith("model-reported") for x in t.get("tested") or []): return False
        if (review or any(isinstance(s, dict) and s.get("review") for s in t.get("steps") or [])) and (not isinstance(review, dict) or review.get("verdict") != "approve"): return False
        bot, latest = str(getattr(self.tracker, "login", "")).casefold(), {}
        for r in sorted(reviews or [], key=lambda x: x.get("id") or 0):
            u, state = r.get("user") or {}, r.get("state", "")
            login = str(u.get("login") or "").casefold()
            if login and login != bot and u.get("type") != "Bot" and state in ("CHANGES_REQUESTED", "APPROVED", "DISMISSED"): latest[login] = state
        return "CHANGES_REQUESTED" not in latest.values()

    def _auto_merge(self, c, t, pr, settings, reviews):
        level = settings.get("auto_merge_level", "off")
        if level == "off": return
        behind = bool(t.get("behind"))
        eligible = dict(t, mergeable=True) if behind and not t.get("mergeable") else t
        if not self._eligible(eligible, level, reviews): return
        n, number, sha = t["number"], pr["number"], pr["head"]["sha"]
        base = (pr.get("base") or {}).get("ref") or t.get("base_branch") or ""
        base_sha = (pr.get("base") or {}).get("sha") or ""
        data = dict(pr_number=number, head_sha=sha, base=base, impact=t.get("impact"))
        if level == "shadow":
            self._log(c, "shadow", f"shadow:{number}:{sha}", n, data=dict(data, would_auto_merge=True))
            return
        if behind:
            key = [number, sha, base_sha]
            updates = t.get("branch_updates") or []
            if key in updates: return
            t["branch_updates"] = updates + [key]
            try: self.host.update_branch(number, sha)
            except (ValueError, RuntimeError): return
            return
        try: self.host.merge(number, sha, base=base)
        except (ValueError, RuntimeError): return
        t.update(status="merged", merged_by="factory-auto", ended_at=now(), updated_at=now())
        self._log(c, "auto_merge", f"auto_merge:{number}:{sha}", n, actor="factory-auto", data=dict(data, merged_by="factory-auto"))

    def _queue_review(self, c, t, reviews, inline, allowed, bot):
        checkpoint = t.get("last_comment", 0)
        def fresh(row):
            login = (row.get("user") or {}).get("login", "").casefold()
            return (row["id"] > checkpoint and login in allowed and login != bot.casefold() and (row.get("user") or {}).get("type") == "User")
        mention = re.compile(r"^@" + re.escape(bot.removesuffix("[bot]")) + r"\b", re.I)
        review = next((r for r in reviews if fresh(r) and r["state"] == "CHANGES_REQUESTED"), None)
        hit = next((r for r in inline if fresh(r) and mention.match((r.get("body") or "").strip())), None)
        if not review and not hit:
            return
        actor = ((review or hit).get("user") or {}).get("login") or ""
        review = review or next((r for r in reviews if r["id"] == hit.get("review_id")), None)
        group = [r for r in inline if review and r.get("review_id") == review.get("id") and (r.get("user") or {}).get("type") != "Bot"]
        if hit and hit not in group:
            group.append(hit)
        lines = [f"Review ({review.get('state')}):\n{review.get('body') or ''}".strip()] if review else []
        lines += [review_comment_text(r) for r in group]
        self.queue(c, t, actor, "\n\n".join(filter(None, lines)) or "Review requested changes.", "message")

    def tick(self):
        for n in self.store.active():
            try:
                with self.store.lock(n) as c:
                    t = self.store.ticket(c, n)
                    if t.get("status") not in ACTIVE:
                        continue
                    try:
                        self.advance(c, t)
                        t.pop("errors", None)
                    except Exception as exc:
                        t["errors"] = t.get("errors", 0) + 1
                        if isinstance(exc, RuntimeError) and t["errors"] < 5:
                            pass
                        elif isinstance(exc, RuntimeError):
                            self.fail(c, t, "Agent service unavailable.")
                        else:
                            self.fail(c, t, str(exc) or "Agent service failed.")
                    self.save(c, t)
            except Exception:
                continue

    def keep_resume(self, t, job):
        checkpoint, meta = (job or {}).get("checkpoint"), (job or {}).get("meta")
        if isinstance(checkpoint, dict) and isinstance(meta, dict) and (checkpoint.get("index") or 0) > 0:
            t["resume"] = dict(branch=meta.get("branch"), head=meta.get("head"),
                               default_sha=meta.get("default_sha"), checkpoint=checkpoint)

    def fail(self, c, t, reason):
        if t.get("kind") == "eval":
            job = self.store.job(c, t["number"])
            self.store.cancel(c, t["number"])
            self._complete_steps(t)
            self._eval_fields(t, {}, "failed", job["spent"] if job else t.get("cost_usd"))
            t["failure"] = reason
            return
        self.keep_resume(t, self.store.job(c, t["number"]))
        self.store.cancel(c, t["number"])
        self._complete_steps(t)
        t.update(status="failed", failure=reason, ended_at=now(), updated_at=now())

    def advance(self, c, t):
        n = t["number"]
        if t.get("external_id"):
            self._require_external(t)
        if t["status"] == "queued":
            if self.store.get("paused", c=c):
                return
            self.store.model_lock(c)
            s = self.settings(c)
            ev = t.get("eval") if t.get("kind") == "eval" else None
            if not ev and "workflow_error" in s:
                raise ValueError(s["workflow_error"])
            eval_workflow = ev.get("workflow", s.get("workflow", "")) if ev else s.get("workflow", "")
            plan = workflow(eval_workflow, dict(check_timeout=s["check_timeout_s"], step_timeout=s["step_timeout_s"]))
            if ev:
                plan["check"] = ev.get("check_override") or plan["check"]
            else:
                plan["steps"][:-1] = s["workflow_steps"]
            default_model, spend = (ev["model"], ev["spend_limit_usd"]) if ev else (s["default_model"], s["spend_limit_usd"])
            models = [step.get("model") or default_model for step in plan["steps"][:-1]]
            job_id = self.store.claim(c, n, s["max_concurrent"], now())
            if not job_id:
                return
            t.update(status="running", cost_usd=None, started_at=now(), run=t.get("run", 0)+1, updated_at=now(),
                     steps=plan["steps"], models=list(dict.fromkeys(models)))
            t.setdefault("branch", f"teeny-tiny/{n}-{time.time_ns() // 1000}")
            task = {**plan, "worker_image": self.cluster.image, "default_model": default_model, "spend_limit_usd": spend,
                    "auto_ci": s["auto_ci"], **{k: t[k] for k in ("number", "title", "body", "kind", "request")}}
            if ev:
                task.update(held_out_files=ev.get("held_out_files") or {}, eval=True)
            for key in ("prior_question", "prior_summary", "recent_messages", "prior_impact"):
                if t.get(key):
                    task[key] = t[key]
            t["task"] = task
            return
        job = self.store.job(c, n)
        if not job:
            return self.fail(c, t, "The job record is missing.")
        deadline = job["deadline"]
        if deadline is None:
            task = job["task"] or t.get("task") or {}
            starts = [v for v in (t.get("started_at"), job["touched"]) if v is not None]
            deadline = (min(starts) if starts else now()) + (task.get("timeout") or 0)
        job["deadline"] = deadline
        if now() >= deadline:
            self.cluster.delete(job["id"], job["attempt"])
            return self.fail(c, t, "The agent reached its time or idle limit.")
        totals = {"0": 0, **(job["task"] or {}).get("step_totals", {})}
        for i, step in enumerate(t["steps"]):
            step["cost_usd"] = max(0, totals[str(i + 1)] - totals[str(i)]) if str(i) in totals and str(i + 1) in totals else 0
        extra = sorted((int(k.split(":")[0]), int(k.split(":")[1]), v)
                       for k, v in totals.items() if isinstance(k, str) and re.fullmatch(r"\d+:\d+", k))
        prev = totals.get(str(len(t["steps"])), 0)
        for _, step_i, spent in extra:
            if 0 <= step_i < len(t["steps"]):
                step = t["steps"][step_i]
                step["cost_usd"] = max(0, (step.get("cost_usd") or 0) + spent - prev)
            prev = spent
        if job["result"]:
            self.finish(c, t, job)
            return
        if not job["prepared"]:
            ev = t.get("eval") if t.get("kind") == "eval" else None
            if ev:
                source, meta = self.publisher.prepare(n, t["branch"], "", False, deadline=deadline, pinned_base=ev["base_sha"], exclude=(ev.get("held_out_files") or {}).keys())
            else:
                source, meta = self.publisher.prepare(n, t["branch"], t.get("head_sha", ""), t["kind"] == "conflict", deadline=deadline)
            meta["repair_ci"] = t["kind"] == "ci"
            task = t.pop("task")
            resume = t.pop("resume", None)
            if (isinstance(resume, dict) and isinstance(resume.get("checkpoint"), dict)
                    and (resume.get("branch"), resume.get("head"), resume.get("default_sha"))
                    == (meta.get("branch"), meta.get("head"), meta.get("default_sha"))):
                task["checkpoint"] = resume["checkpoint"]
            task["conflict_files"] = meta["conflict_files"]
            self.store.prepare(c, n, source, meta, task, deadline)
            return
        t["cost_usd"] = job["spent"]
        contacted = job["contacted"]
        if contacted and now() - max(job["touched"], contacted) > 1800:
            self.cluster.delete(job["id"], job["attempt"])
            return self.fail(c, t, "The agent reached its time or idle limit.")
        checkpoint = job["checkpoint"] if isinstance(job["checkpoint"], dict) else {}
        active = checkpoint.get("active")
        index = active if type(active) is int and 0 <= active <= len(t["steps"]) else job["progress"] or 0
        for i, step in enumerate(t["steps"]):
            step["state"] = "done" if i < index else "live" if i == index and contacted else "pending"
        attempt = job["attempt"]
        status = self.cluster.status(job["id"], attempt) if attempt else "missing"
        if status == "running":
            if not contacted or now() - (job["heartbeat"] or contacted) <= 180:
                return
            self.cluster.delete(job["id"], attempt)
        if status == "missing" and attempt:
            self.cluster.start(job["id"], attempt, job["deadline"], job["task"]["worker_image"])
            return
        if attempt >= 4:
            return self.fail(c, t, "Agent stopped after three replacements.")
        digest = self.cluster.digest(job["id"], attempt + 1)
        self.store.attempt(c, n, digest, now())

    def proof(self, result):
        impact = result.get("impact")
        review = result.get("review") if isinstance(result.get("review"), dict) else None
        if not impact and not review: return ""
        one = lambda value, limit: " ".join(safe(str(value)).split())[:limit]
        checks = result.get("checks")
        if not isinstance(checks, list) or not checks:
            tested = result.get("tested")
            checks = [x for x in tested if str(x).startswith("ran `")] if isinstance(tested, list) else []
        lines = ["## Proof of work", f"- Impact: **{one(impact or 'unknown', 20)}**", "- Executed checks: " + ("; ".join(one(x, 200) for x in checks[:8]) if checks else "none")]
        if review:
            findings = review.get("findings")
            findings = [one(x, 300) for x in findings[:8]] if isinstance(findings, list) else []
            lines.append(f"- Reviewer: **{one(review.get('verdict', ''), 40)}**" + (f" ({one(review['model'], 160)})" if review.get("model") else "") + (" — " + "; ".join(findings) if findings else ""))
        return "\n".join(lines)

    def finish(self, c, t, job):
        result = job["result"]
        n = t["number"]
        status = result["status"]
        summary = safe(result.get("summary", ""))[:30000]
        total_cost = float(t.get("total_cost_usd") or 0) + float(job["spent"] or 0)
        t.update(summary=summary, cost_usd=job["spent"], total_cost_usd=total_cost, tested=result.get("tested", []),
                 ended_at=now(), updated_at=now(), **{key: result[key] for key in ("impact", "impact_reasons", "review") if key in result})
        if status == "pr" and t.get("prior_impact"):
            t["impact"] = max(t.get("impact") or "low", t["prior_impact"], key=("low", "medium", "high").index)
        if t.get("kind") == "eval":
            self._eval_fields(t, result, status, job["spent"])
            if status == "failed":
                t["failure"] = safe(result.get("question") or summary)[:30000]
            elif status == "question":
                t["question"] = safe(result.get("question") or summary)[:30000]
            self._complete_steps(t, True)
        elif status == "pr":
            followup = bool(t.get("pr_number"))
            closing = f"Fixes {t['identifier']}\n{t['ticket_url']}" if t.get("external_id") else f"Closes #{n}"
            body = f"{summary}\n\n{closing}"
            if proof := self.proof(result):
                body += f"\n\n{proof}"
            try:
                pr = self.publisher.publish(n, t["branch"], job["meta"], result["files"], safe(job["task"]["title"])[:180], body, job["task"]["auto_ci"], job["deadline"])
            except ValueError as exc:
                if getattr(exc, "sha", None):
                    t.update(head_sha=exc.sha, published_sha=exc.sha, pr_number=exc.number, unconfirmed=True)
                raise
            project_pr(t, pr)
            t["published_sha"] = t["head_sha"]
            if not t.get("first_published_sha"): t["first_published_sha"] = t["head_sha"]
            if followup and callable(getattr(self.host, "comment", None)):
                self.host.comment(pr["number"], f"Updated in {t['head_sha']}.\n\n{summary}".strip(), f"<!-- tf:update:{t['head_sha']} -->")
            self._complete_steps(t, True)
        else:
            text = safe(result.get("question") or summary)[:30000]
            if status == "failed" and job["task"].get("budget_blocked"):
                text = "Spending limit reached. The next model request exceeds the remaining budget."
            marker = f"<!-- tf:run:{job['id']}:{status} -->"
            self._post_comment(t, n, marker + "\n" + text, marker)
            t.update(status=status, question=text if status == "question" else "", failure=text if status == "failed" else "")
        if status == "failed":
            self.keep_resume(t, job)
        else:
            t.pop("resume", None)
        review = t.get("review") if isinstance(t.get("review"), dict) else None
        if status == "pr" and t.get("kind") != "eval" and review and review.get("verdict") == "revise":
            self._log(c, "review_revision", f"review_revision:internal:{n}:{job['id']}", n,
                      data=dict(pr_number=t.get("pr_number"), review_id=job["id"], head_sha=t.get("head_sha")))
        t["run_history"] = [*(t.get("run_history") or []), dict(
            run=t.get("run", 0), status=status, cost_usd=job["spent"], impact=t.get("impact"),
            verdict=review.get("verdict") if review else None, started_at=t.get("started_at"), ended_at=t.get("ended_at"))]
        self._log(c, status, f"run:{job['id']}:{status}", n, actor=t.get("started_by", ""), data=dict(status=status, outcome=status, impact=t.get("impact"), verdict=review.get("verdict") if review else None, spend=job["spent"], would_auto_merge=None))
        self.store.cancel(c, n)
