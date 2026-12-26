"""Pure ticket projection and workflow policy."""
import math
import re
from datetime import datetime

import yaml

ACTIVE = {"queued", "running", "publishing"}
SECRET_RE = re.compile(r"\b(?:eyJ[\w-]*\.[\w-]+\.[\w-]+|(?:gh[pousr]_|github_pat_|sk-|tf_)[\w.~:/+=-]+|(?i:bearer)\s+([\w.~:/+=-]+))")
GENERATED_DIRS = {".venv", "node_modules", "__pycache__", ".pytest_cache", ".mypy_cache", ".ruff_cache"}
DEFAULT_STEPS = [
    {"name": "Plan", "do": "Read the ticket and repository. Plan or ask one question.", "read_only": True},
    {"name": "Implement", "do": "Implement the approved request, test and report the change."},
]
DEFAULT_REVIEW = {"name": "PR Review", "do": "Review the ticket and final diff read-only and return strict JSON.", "read_only": True, "review": True}


def valid_model(value):
    return isinstance(value, str) and len(value) <= 160 and bool(
        re.fullmatch(r"[a-zA-Z0-9_.:-]+(?:/[a-zA-Z0-9_.:-]+)*", value))


def parse_pos_int(raw, default=None):
    if isinstance(raw, int) and not isinstance(raw, bool) and 0 < raw < 2**63:
        return raw
    value = (raw or "").strip() if isinstance(raw, str) else ""
    if value.isascii() and value.isdecimal() and len(value) <= 19 and 0 < int(value) < 2**63:
        return int(value)
    return default


def missing_setup(status):
    ok = lambda name: bool((status.get(name) or {}).get("configured"))
    tickets = status.get("tickets", "github")
    tickets = ok("github") and (ok("linear") or ok("jira")) if tickets == "both" else ok(tickets)
    return [k for k, r in (("tickets", tickets), ("code", ok(status.get("code", "github"))), ("model", ok("model"))) if not r]


def safe_path(path):
    if (not isinstance(path, str) or path.startswith(":") or re.search(r"[\x00-\x1f\\\x7f]", path)
            or any(p.lower() in ("", ".", "..", ".git") for p in path.split("/"))):
        raise ValueError("Unsafe repository path.")
    return path


def generated_path(path):
    parts = path.split("/")
    return (any(p in GENERATED_DIRS or p.endswith(".egg-info") for p in parts)
            or path.endswith((".pyc", ".pyo")) or parts[-1] in (".coverage", ".DS_Store"))


def _redact(match):
    token = (match.group(1) or "").rstrip(".")
    return "[redacted]" if not token or len(token) >= 12 or re.search(r"\d|[_.\-:/+=]", token) else match.group(0)


def scrub_secrets(value, secrets, *, reject_null=False):
    if isinstance(value, str):
        if reject_null:
            if "\x00" in value:
                raise ValueError("Null byte in string.")
            value.encode()
        for secret in secrets:
            value = value.replace(secret, "[redacted]")
        return SECRET_RE.sub(_redact, value)
    if isinstance(value, list):
        return [scrub_secrets(v, secrets, reject_null=reject_null) for v in value]
    if isinstance(value, dict):
        return {scrub_secrets(k, secrets, reject_null=reject_null): scrub_secrets(v, secrets, reject_null=reject_null)
                for k, v in value.items()}
    return value


def validate_settings(fields, repo=None):
    if repo is not None and str(fields.get("repo", repo)).strip() != repo:
        return "repo", "The repository cannot be changed here."
    if "max_concurrent" in fields and not parse_pos_int(fields["max_concurrent"]):
        return "max_concurrent", "Enter a whole number of at least one."
    for key in ("check_timeout_s", "step_timeout_s"):
        if key in fields:
            val = parse_pos_int(fields[key])
            if not val or val > 86400:
                return key, "Enter a whole number from 1 to 86400 seconds."
    if "spend_limit_usd" in fields:
        try:
            limit = float(fields["spend_limit_usd"])
            if not (math.isfinite(limit) and limit > 0):
                raise ValueError
        except (TypeError, ValueError):
            return "spend_limit_usd", "Enter an amount above zero."
    return None


def workflow(text, defaults=None):
    try:
        data = yaml.safe_load(text) or {}
        if not isinstance(data, dict) or set(data) - {"check", "setup", "timeout", "check_timeout", "step_timeout", "workflow", "image", "review_model"}:
            raise ValueError
        units = {"s": 1, "m": 60, "h": 3600}
        def duration(value):
            match = re.fullmatch(r"(\d+)\s*([smh])", str(value).strip().lower())
            if not match: raise ValueError
            return int(match[1]) * units[match[2]]
        seconds = duration(data.get("timeout", "30m"))
        defaults = defaults or {}
        check_seconds = duration(data["check_timeout"]) if "check_timeout" in data else int(defaults.get("check_timeout", 600))
        step_seconds = duration(data["step_timeout"]) if "step_timeout" in data else int(defaults.get("step_timeout", 900))
        items = data.get("workflow", DEFAULT_STEPS)
        review_model = data.get("review_model", "")
        if not isinstance(review_model, str) or (review_model.strip() and not valid_model(review_model.strip())): raise ValueError
        review_model = review_model.strip()
        if (not 0 < seconds <= 86400 or not 0 < check_seconds <= 86400 or not 0 < step_seconds <= 86400
                or not isinstance(items, list) or not 1 <= len(items) <= 8): raise ValueError
        check_seconds, step_seconds = min(check_seconds, seconds), min(step_seconds, seconds)
        is_review = lambda item: item.get("review") is True or str(item.get("name") or item.get("do", "")[:40]).strip().lower() == "pr review"
        if review_model and not any(isinstance(item, dict) and is_review(item) for item in items):
            items = [*items, dict(DEFAULT_REVIEW)]
        if len(items) > 8: raise ValueError
        steps = []
        for i, item in enumerate(items):
            if isinstance(item, str):
                item = {"do": item}
            if not isinstance(item, dict) or set(item) - {"do", "name", "read_only", "model", "review"}: raise ValueError
            name = item.get("name") or item["do"][:40]
            review = is_review(item)
            if (not isinstance(item.get("review", False), bool) or not item["do"].strip()
                    or (not review and not isinstance(item.get("read_only", False), bool))
                    or not name.strip() or (item.get("model", "") != "" and not valid_model(item["model"]))): raise ValueError
            step = {**item, "name": name.strip(), "key": f"s{i}", "state": "pending"}
            if review:
                step.update(read_only=True, review=True, **({"model": review_model} if review_model else {}))
            steps.append(step)
        steps.append(dict(key="check", name="Check", state="pending", do="", read_only=False))
        return dict(steps=steps, timeout=seconds, check_timeout=check_seconds, step_timeout=step_seconds,
                    setup=data.get("setup", "").strip(), check=data.get("check", "").strip(), review_model=review_model)
    except (yaml.YAMLError, ValueError, TypeError, KeyError, AttributeError, RecursionError):
        raise ValueError("Check tiny-factory.yaml models, step names, commands and timeout (1s to 24h).") from None


def epoch(text):
    return int(datetime.fromisoformat(text).timestamp()) if text else 0


def _clip(text, limit):
    return text if isinstance(text, str) and len(text) <= limit else str(text or "")[:limit - 3] + "..."


def normalize_review(row):
    return dict(id=row.get("id") or 0, user=row.get("user") or {}, state=str(row.get("state") or "").upper(),
                body=_clip(row.get("body"), 4000), created_at=row.get("submitted_at") or row.get("created_at") or "")


def normalize_review_comment(row):
    line = row.get("line") or row.get("original_line") or 0
    return dict(id=row.get("id") or 0, user=row.get("user") or {}, created_at=row.get("created_at") or "",
                review_id=row.get("pull_request_review_id") or 0, path=_clip(row.get("path"), 500), line=line,
                original_line=row.get("original_line") or line, diff_hunk=_clip(row.get("diff_hunk"), 1200), body=_clip(row.get("body"), 4000))


def review_comment_text(row):
    row = normalize_review_comment(row)
    line = row["line"] or row["original_line"]
    return "\n".join([f"{row['path']}:{line}" if line else row["path"]] + [part for part in (row["diff_hunk"], row["body"]) if part])


def thread(issue, comments, bot, reviews=(), review_comments=()):
    def message(row):
        text = row.get("body") or ""
        author = row["user"]["login"]
        own = author == bot and row["user"].get("type") == "Bot"
        who = "agent" if own else "person"
        if own and re.search(r"<!-- tf:local:", text):
            who = "person"
            author, _, text = text.partition("\n")
        return dict(at=epoch(row["created_at"]), name=author, who=who,
                    text=re.sub(r"<!-- tf:[^>]*-->", "", text).strip())
    entries = [dict(message(issue), who="ticket")] + [message(c) for c in comments]
    extra = []
    for kind, rows in (("review", reviews), ("comment", review_comments)):
        for row in rows:
            row = normalize_review(row) if kind == "review" else normalize_review_comment(row)
            user = row["user"]
            if user.get("login", "").casefold() == str(bot or "").casefold():
                continue
            text = (f"Review ({row['state']}):\n" if row["state"] else "Review:\n") + row["body"] if kind == "review" else review_comment_text(row)
            extra.append(dict(at=epoch(row["created_at"]), name=user.get("login", ""),
                              who="agent" if user.get("type") == "Bot" else "person", text=text.strip()))
    return [entries[0]] + sorted(entries[1:] + extra, key=lambda item: item["at"]) if extra else entries


def restore(comments, bot):
    for comment in reversed(comments):
        if comment["user"].get("type") != "Bot" or comment["user"]["login"] != bot:
            continue
        marker, _, text = (comment.get("body") or "").partition("\n")
        match = re.fullmatch(r"<!-- tf:run:(\d+):(question|no_pr|failed|stopped) -->", marker)
        if match:
            return dict(status=match[2], summary=text, question=text if match[2] == "question" else "")
    return {}


def member_user(users, member_id, fallback, bot=False, bot_login="", extra=None):
    if member_id in users:
        return dict(login=users[member_id], type="User", **(extra or {}))
    login, kind = (bot_login, "Bot") if bot else (fallback, "Unmapped")
    return dict(login=login, type=kind, **(extra or {}))


def dedupe_comment(comments, body, marker, author, bot_only=False):
    if not marker or not marker.strip():
        raise ValueError("Missing comment marker.")
    author = author() if callable(author) else author
    comments = comments() if callable(comments) else comments
    for comment in comments:
        user = comment.get("user") or {}
        if (user.get("login", "").casefold() == author.casefold()
                and (not bot_only or user.get("type") == "Bot")
                and marker in (comment.get("body") or "")):
            return comment, body
    return None, body if marker in body else body + "\n\n" + marker


def project_pr(t, pr):
    state = "merged" if pr.get("merged_at") or pr.get("merged") else pr["state"]
    ci = pr.get("ci", "none")
    dirty = pr.get("mergeable_state") in ("dirty", "conflict")
    status = ("waiting_ci" if ci == "running" else "pr_open") if state == "open" else state
    t.update(pr_number=pr["number"], pr_url=pr["html_url"], branch=pr["head"]["ref"],
             base_branch=pr["base"]["ref"], head_sha=pr["head"]["sha"], conflict=dirty, ci=ci,
             ci_url=pr.get("ci_url", ""), merged_by=(pr.get("merged_by") or {}).get("login", ""),
             additions=pr.get("additions"), deletions=pr.get("deletions"), behind=pr.get("mergeable_state") == "behind",
             mergeable=pr.get("mergeable") is True and pr.get("mergeable_state") != "blocked", status=status)


def view(t, waiting=False, can_reopen=True):
    status = "queued" if waiting else t["status"]
    active = t["status"] in ACTIVE
    opened = status in ("pr_open", "waiting_ci")
    done = status in ("merged", "closed", "stopped", "no_pr") or t.get("dismissed")
    group = "queued" if status == "queued" else "working" if active else "done" if done else "ci" if status == "waiting_ci" else "needs"
    dirty = bool(t.get("conflict"))
    public = {k: v for k, v in t.items() if k not in ("task", "resume", "approval", "sent", "last_comment", "external_id", "external_source", "cleared_by_user")}
    if waiting:
        public["steps"] = [dict(s, state="pending") if s.get("state") == "live" else s for s in t.get("steps", [])]
    if t.get("dismissed") and t.get("cleared_by_user"):
        public["summary"] = "Cleared by you."
    return dict(public, group=group, status="running" if status == "publishing" else status,
                can_answer=status == "question", can_stop=active, can_close=opened,
                can_reopen=can_reopen and status == "closed", can_dismiss=group == "needs",
                can_message=not active and status not in ("merged", "merging"),
                can_retry=status in ("failed", "stopped", "no_pr", "closed"),
                can_run_ci=opened and t.get("ci") in ("failed", "none"),
                can_merge=opened and not dirty and bool(t.get("mergeable")) and t.get("ci") in ("passed", "none", "running"),
                can_fix_conflict=opened and dirty, ci_expected=t.get("ci", "none") != "none")
