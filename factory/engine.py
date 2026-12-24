"""Application service. Outside calls go through injected adapters."""
import hashlib
import re
import time
from .domain import ACTIVE, epoch, project_pr, restore, thread, view, workflow


def now():
    return int(time.time())


def safe(text):
    return text.replace("<!--", "<!\u200b--").replace("@", "@\u200b")


class Engine:
    def __init__(self, store, tracker, host, publisher, cluster, config, linear=None, notifications=False):
        self.ticket_source = "both"
        self.linear, self.notifications = linear, notifications
        self.store, self.tracker, self.host = store, tracker, host
        self.publisher, self.cluster = publisher, cluster
        self.repo = config["TF_REPO"]
        self.allowed = {s.strip().lower() for s in config.get("TF_ALLOWED_LOGINS", "").split(",") if s.strip()}
        model = config.get("TF_MODEL", "cpa/fw-deepseek-v4.1-flash-ultrafast")
        self.defaults = dict(repo=self.repo, label=config.get("TF_LABEL", "teeny-tiny"),
                             max_concurrent=3, spend_limit_usd=5, auto_ci=True,
                             planner_model=model, implementer_model=model, update_prs="when_needed",
                             people=[dict(github=name, chat="") for name in sorted(self.allowed)])
        self.import_existing = config.get("TF_IMPORT_EXISTING") == "true"
        self.scripted = config.get("TF_SCRIPTED") == "true"
        self.output = store.output
        self.revision = store.revision

    def save(self, c, t):
        if self.notifications:
            old = self.store.ticket(c, t["number"])
            messages = {"pr_open": "has a pull request ready for review", "question": "needs an answer",
                        "failed": "failed", "merged": "merged", "no_pr": "finished without a PR"}
            message = messages.get(t["status"])
            if t.get("ci") == "failed" and t["status"] == "pr_open":
                message = "failed CI"
            if old and message and (old["status"], old.get("ci") == "failed") != (t["status"], t.get("ci") == "failed"):
                self.store.notify(c, t["number"], t.get("identifier", f"#{t['number']}"), message)
        self.store.save(c, t)

    def settings(self):
        settings = self.store.get("settings", self.defaults).copy()
        settings["workflow"] = self.store.get("workflow", "")
        try:
            settings["workflow_steps"] = workflow(settings["workflow"])["steps"][:-1]
        except ValueError as e:
            settings["workflow_error"] = str(e)
        return settings

    def state(self):
        return dict(repo=self.repo, now=now(), base_branch=self.store.get("base", "main"),
                    paused=self.store.get("paused", False), sync_delayed=self.store.get("failures", 0) >= 3 or bool(self.linear and self.store.get("linear_delayed")),
                    tickets=[view(t) for t in self.store.tickets()])

    def action(self, cmd, number, fields, login, token=None):
        with self.store.lock(number or 0) as c:
            if cmd in ("pause", "resume"):
                self.store.put(c, "paused", cmd == "pause")
            elif cmd == "settings":
                s = self.settings()
                maximum = int(fields.get("max_concurrent", s["max_concurrent"]))
                if not 1 <= maximum <= 3:
                    raise ValueError("Choose one to three concurrent agents.")
                for key in ("label", "planner_model", "implementer_model", "update_prs", "channel"):
                    if key in fields:
                        s[key] = fields[key].strip()
                if not s["label"] or "," in s["label"] or s["update_prs"] not in ("when_needed", "always"):
                    raise ValueError("Check the label and update policy.")
                if "people" in fields:
                    s["people"] = [dict(github=row.partition(",")[0].strip(), chat=row.partition(",")[2].strip())
                                   for row in fields["people"].splitlines() if row.strip()]
                s.update(max_concurrent=maximum, spend_limit_usd=float(fields.get("spend_limit_usd", s["spend_limit_usd"])),
                         auto_ci=fields.get("auto_ci", str(s["auto_ci"])).lower() == "true")
                self.store.put(c, "settings", {k: v for k, v in s.items() if not k.startswith("workflow")})
            elif cmd in ("dismiss", "undo"):
                self.store.dismiss(c, fields["tickets"], cmd == "dismiss")
            else:
                t = self.store.ticket(c, number)
                if not t:
                    raise ValueError("Ticket not found.")
                self.change(c, t, cmd, fields, login, token)
                t["updated_at"] = now()
                self.save(c, t)
                return {"ticket": view(t)}
        return {}

    def change(self, c, t, cmd, fields, login, token):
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
            marker = f"<!-- tf:{'answer' if token else 'local'}:{identity} -->"
            text = body if token else f"local:{safe(login)}\n{safe(body)}"
            if t.get("linear_id"):
                if not self.linear:
                    raise ValueError("Linear is disconnected.")
                marker = f"<!-- tf:local:{identity} -->"
                reply = self.linear.comment(t["linear_id"], f"{safe(login)}\n{safe(body)}", marker)
            else:
                reply = self.tracker.comment(pr or n, text, marker, token)
            t.setdefault("messages", []).append(dict(at=now(), who="person", name=login, text=body))
            t["sent"] = (t.get("sent", []) + [identity])[-100:]
            t["last_comment"] = max(t.get("last_comment", 0), reply["id"])
            self.queue(t, login, body, "message" if cmd == "message" else "work")
        elif cmd == "stop" and t["status"] in ACTIVE:
            job = self.store.job(c, n)
            if job:
                self.cluster.delete(job["id"], job["attempt"])
            self.store.cancel(c, n)
            t.update(status="stopped", ended_at=now())
        elif cmd == "retry" and view(t)["can_retry"]:
            self.queue(t, login, t.get("request", ""), t.get("kind", "work"))
        elif cmd == "cancel_merge" and t["status"] == "merging" and sha == t["head_sha"]:
            t.pop("approval")
            t.update(status="waiting_ci")
        elif pr and cmd == "reopen" and view(t)["can_reopen"]:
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
                t["status"] = "closed"
            elif cmd == "merge" and view(t)["can_merge"]:
                if current["ci"] == "running":
                    t.update(status="merging", approval=dict(sha=sha, actor=login, pr=pr, at=now()))
                    return
                self.host.merge(pr, sha)
                t.update(status="merged", merged_by=login)
            elif cmd == "fix_conflict" and view(t)["can_fix_conflict"]:
                self.queue(t, login, "Resolve the conflict and keep both sides' changes.", "conflict")
            else:
                raise ValueError("Check the current pull request before continuing.")
        else:
            raise ValueError("This action is no longer available.")

    @staticmethod
    def queue(t, actor, request="", kind="work"):
        t.update(status="queued", started_by=actor, request=request, kind=kind, dismissed=False,
                 summary="", question="", failure="", started_at=None, ended_at=0, updated_at=now())

    def sync(self):
        started = time.time()
        with self.store.lock(-1) as sync:
            settings = self.settings()
            importing = self.import_existing and not self.store.get("synced")
            issues = [] if self.ticket_source == "linear" else self.tracker.issues(settings["label"])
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
            for issue in issues:
                n = issue["number"]
                try:
                    self.refresh(issue, pulls.get(n), settings, importing)
                except BlockingIOError:
                    continue
            if self.linear and self.ticket_source != "github":
                initial = not self.store.get("linear_synced")
                try:
                    for issue in self.linear.issues(settings["label"]):
                        try:
                            self.refresh(issue, pulls.get(issue["number"]), settings, initial)
                        except BlockingIOError:
                            continue
                except RuntimeError:
                    self.store.put(sync, "linear_delayed", True)
                else:
                    self.store.put(sync, "linear_delayed", False)
                    self.store.put(sync, "linear_synced", started)
            self.store.put(sync, "failures", 0)
            self.store.put(sync, "synced", started)

    def refresh(self, issue, pull, settings, importing):
        n = issue["number"]
        with self.store.lock(n) as c:
            t = self.store.ticket(c, n)
            first = not t
            linear_id = issue.get("linear_id")
            if t and t.get("linear_id") != linear_id:
                raise ValueError("Ticket identity mismatch.")
            if linear_id:
                t.update(linear_id=linear_id, identifier=issue["identifier"])
            actor = issue.get("label_actor", "")
            allowed = self.allowed & {p["github"].lower() for p in settings["people"]}
            t.update(number=n, title=issue["title"], body=issue.get("body") or "",
                     created_at=epoch(issue["created_at"]), ticket_url=issue["html_url"])
            if first:
                t.update(started_by=actor, run=0, updated_at=epoch(issue["updated_at"]),
                         status="no_pr", summary="Waiting for an authorized label.")
            if t["status"] in ACTIVE:
                return
            comments = self.linear.comments(linear_id) if linear_id else (
                self.tracker.comments(n) if issue.get("comments") else [])
            if pull:
                pr = self.host.pr(pull["number"]) if pull["state"] == "open" else pull
                project_pr(t, pr)
                replies = self.host.comments(pull["number"])
                if linear_id:
                    replies = [dict(r, id=epoch(r["created_at"]) * 1000000) for r in replies]
                comments += replies
            if approval := t.pop("approval", None):
                if not pull:
                    t.update(status="failed", failure="The approved pull request is missing.")
                elif (t["head_sha"] == approval["sha"] and t["pr_number"] == approval["pr"]
                      and now() - approval["at"] < 86400 and not t["conflict"]):
                    if t["ci"] == "passed" and view(t)["can_merge"]:
                        self.host.merge(t["pr_number"], t["head_sha"])
                        t.update(status="merged", merged_by=approval["actor"])
                    elif t["status"] == "waiting_ci":
                        t.update(status="merging", approval=approval)
            comments.sort(key=lambda x: x["id"])
            bot = self.linear.login if linear_id else self.tracker.login
            t["messages"] = thread(issue, comments, bot)
            previous = restore(comments, bot)
            if first and not pull:
                if previous:
                    t.update(previous)
                elif importing:
                    t.update(status="stopped", summary="Imported existing ticket. Retry to start work.")
                elif actor.lower() in allowed and issue.get("label_id"):
                    self.queue(t, actor)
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
                    self.queue(t, user, text)
                    break
            t["last_comment"] = max([t.get("last_comment", 0)] + [r["id"] for r in comments])
            self.save(c, t)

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
                    except (RuntimeError, ValueError) as exc:
                        t["errors"] = t.get("errors", 0) + 1
                        if isinstance(exc, ValueError) or t["errors"] >= 5:
                            self.fail(c, t, str(exc) if isinstance(exc, ValueError) else "Agent service unavailable.")
                    self.save(c, t)
            except BlockingIOError:
                continue

    def fail(self, c, t, reason):
        self.store.cancel(c, t["number"])
        t.update(status="failed", failure=reason, ended_at=now(), updated_at=now())

    def advance(self, c, t):
        n = t["number"]
        if t.get("linear_id") and not self.linear:
            raise ValueError("Linear is disconnected.")
        if t["status"] == "queued":
            if self.store.get("paused"):
                return
            s = self.settings()
            plan = workflow(s["workflow"])
            job_id = self.store.claim(c, n, s["max_concurrent"], now())
            if not job_id:
                return
            t.update(status="running", started_at=now(), run=t.get("run", 0)+1, updated_at=now(),
                     steps=plan["steps"], models=[s["planner_model"], s["implementer_model"]])
            t.setdefault("branch", f"teeny-tiny/{n}-{time.time_ns() // 1000}")
            t["task"] = {**plan, **{k: s[k] for k in ("planner_model", "implementer_model", "spend_limit_usd", "auto_ci")},
                         **{k: t[k] for k in ("number", "title", "body", "kind", "request")}, "scripted": self.scripted}
            return
        job = self.store.job(c, n)
        if not job:
            return self.fail(c, t, "The job record is missing.")
        if job["result"]:
            self.finish(c, t, job)
            return
        if not job["prepared"]:
            source, meta = self.publisher.prepare(n, t["branch"], t.get("head_sha", ""), t["kind"] == "conflict")
            task = t.pop("task")
            task["conflict_files"] = meta["conflict_files"]
            self.store.prepare(c, n, source, meta, task, t["started_at"] + task["timeout"])
            return
        if now() >= job["deadline"] or now() - job["touched"] > 1800:
            self.cluster.delete(job["id"], job["attempt"])
            return self.fail(c, t, "The agent reached its time or idle limit.")
        t["cost_usd"] = job["spent"]
        index = job["progress"] or 0
        for i, step in enumerate(t["steps"]):
            step["state"] = "done" if i < index else "live" if i == index else "pending"
        attempt = job["attempt"]
        status = self.cluster.status(job["id"], attempt) if attempt else "missing"
        if status == "running":
            if now() - (job["heartbeat"] or job["touched"]) <= 180:
                return
            self.cluster.delete(job["id"], attempt)
        if status == "missing" and attempt:
            self.cluster.start(job["id"], attempt, job["deadline"])
            return
        if attempt >= 4:
            return self.fail(c, t, "Agent stopped after three replacements.")
        digest = self.cluster.digest(job["id"], attempt + 1)
        self.store.attempt(c, n, digest, now())

    def finish(self, c, t, job):
        result = job["result"]
        n = t["number"]
        status = result["status"]
        summary = safe(result.get("summary", ""))[:30000]
        t.update(summary=summary, cost_usd=job["spent"], tested=result.get("tested", []),
                 ended_at=now(), updated_at=now())
        if status == "pr":
            closing = f"Fixes {t['identifier']}\n{t['ticket_url']}" if t.get("linear_id") else f"Closes #{n}"
            pr = self.publisher.publish(n, t["branch"], job["meta"], result["files"],
                                        safe(job["task"]["title"])[:180], f"{summary}\n\n{closing}",
                                        job["task"]["auto_ci"])
            project_pr(t, pr)
            for step in t["steps"]:
                step["state"] = "done"
        else:
            text = safe(result.get("question") or summary)[:30000]
            marker = f"<!-- tf:run:{job['id']}:{status} -->"
            if t.get("linear_id"):
                if not self.linear:
                    raise ValueError("Linear is disconnected.")
                self.linear.comment(t["linear_id"], marker + "\n" + text, marker)
            else:
                self.tracker.comment(n, marker + "\n" + text, marker)
            t.update(status=status, question=text if status == "question" else "",
                     failure=text if status == "failed" else "")
        self.store.cancel(c, n)
