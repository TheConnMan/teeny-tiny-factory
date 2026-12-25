"""Pure ticket projection and workflow policy."""
import re
from datetime import datetime

import yaml

ACTIVE = {"queued", "running", "publishing"}
DEFAULT_STEPS = [
    {"name": "Plan", "do": "Read the ticket and repository. Plan or ask one question.", "read_only": True},
    {"name": "Implement", "do": "Implement the approved request, test and report the change."},
]
DEFAULT_REVIEW = {"name": "PR Review", "do": "Review the ticket and final diff read-only and return strict JSON.", "read_only": True, "review": True}
PROTECTED_PATHS = (".github/", "deploy/", "Dockerfile", "auth", "secret", "migration", "schema")
TEST_CI_PATH = re.compile(
    r"(?i)(^|[/_.-])(tests?|specs?|__tests__)([/_.-]|$)|Test\.[^.]+$|(^|/)(\.github|\.circleci|\.buildkite|\.gitlab|\.woodpecker)/|"
    r"(^|/)(\.gitlab-ci\.yml|\.travis\.yml|azure-pipelines\.yml|appveyor\.yml|Jenkinsfile|bitbucket-pipelines\.yml|\.drone\.yml|cloudbuild\.ya?ml)$")
IMPACT_ORDER = {"low": 0, "medium": 1, "high": 2}
REVIEW_VERDICTS = {"approve", "revise", "escalate"}


def classify_impact(diff_paths, added, deleted, executed_checks_passed, kind="", extra_protected=()):
    paths = [str(path) for path in (diff_paths or [])]
    protected = tuple(PROTECTED_PATHS) + tuple(extra_protected or ())
    hits = sorted({path for path in paths if any(t.lower() in path.lower() for t in protected)})
    files, total = len(set(paths)), int(added or 0) + int(deleted or 0)
    passed = len(executed_checks_passed) if isinstance(executed_checks_passed, (list, tuple, set)) else int(executed_checks_passed or 0)
    reasons = []
    if hits: reasons.append("Protected path changed: " + ", ".join(hits[:5]))
    tests = sorted({path for path in paths if TEST_CI_PATH.search(path)}) if kind == "ci" else []
    if tests: reasons.append("Test or CI files changed during ci repair: " + ", ".join(tests[:5]))
    if files > 5: reasons.append(f"{files} changed files exceeds 5.")
    if total > 150: reasons.append(f"{total} changed lines exceeds 150.")
    if passed < 1: reasons.append("No executed check passed.")
    if reasons: return "high", reasons
    if files <= 5 and total <= 150 and passed >= 1: return "low", [f"{files} changed files and {total} changed lines within limits; {passed} check(s) passed."]
    return "medium", ["Changes fall between low and high risk thresholds."]


def effective_impact(deterministic, reviewer):
    if deterministic not in IMPACT_ORDER or reviewer not in IMPACT_ORDER: raise ValueError("Invalid impact level.")
    return max(deterministic, reviewer, key=IMPACT_ORDER.get)


def validate_review(data):
    if (not isinstance(data, dict) or data.get("verdict") not in REVIEW_VERDICTS or data.get("impact") not in IMPACT_ORDER
            or not isinstance(data.get("findings"), list) or not all(isinstance(item, str) for item in data["findings"])):
        raise ValueError("Review needs valid verdict, impact and findings.")
    return dict(verdict=data["verdict"], impact=data["impact"], findings=[" ".join(x.split())[:300] for x in data["findings"][:20]])


def valid_model(value):
    return isinstance(value, str) and len(value) <= 160 and bool(
        re.fullmatch(r"[a-zA-Z0-9_.:-]+(?:/[a-zA-Z0-9_.:-]+)*", value))


def workflow(text, custom=None):
    try:
        data = yaml.safe_load(text) or {}
        if not isinstance(data, dict) or set(data) - {"check", "setup", "timeout", "workflow", "image", "review_model"}:
            raise ValueError
        timeout = re.fullmatch(r"(\d+)\s*([smh])", str(data.get("timeout", "30m")).strip().lower())
        seconds = int(timeout[1]) * {"s": 1, "m": 60, "h": 3600}[timeout[2]]
        items = data.get("workflow", DEFAULT_STEPS) if custom is None else custom
        review_model = data.get("review_model", "")
        if not isinstance(review_model, str) or (review_model.strip() and not valid_model(review_model.strip())): raise ValueError
        review_model = review_model.strip()
        if not 0 < seconds <= 86400 or not isinstance(items, list) or not 1 <= len(items) <= 8: raise ValueError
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
        return dict(steps=steps, timeout=seconds, setup=data.get("setup", "").strip(),
                    check=data.get("check", "").strip(), review_model=review_model)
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
    sha = pr["head"]["sha"]
    ledger = t.get("ledger") if isinstance(t.get("ledger"), dict) else {}
    published = t.get("published_sha")
    if (published and sha != published and t.get("head_sha") != sha
            and any(isinstance(e, dict) and e.get("revision") == sha for e in ledger.values())):
        return
    state = "merged" if pr.get("merged_at") or pr.get("merged") else pr["state"]
    ci = pr.get("ci", "none")
    dirty = pr.get("mergeable_state") in ("dirty", "conflict")
    status = ("waiting_ci" if ci == "running" else "pr_open") if state == "open" else state
    for entry in ledger.values():
        if isinstance(entry, dict) and entry.get("revision") == sha:
            entry.update(ci=ci, ci_url=pr.get("ci_url", ""))
    t.update(pr_number=pr["number"], pr_url=pr["html_url"], branch=pr["head"]["ref"],
             base_branch=pr["base"]["ref"], head_sha=sha, conflict=dirty, ci=ci,
             ci_url=pr.get("ci_url", ""), merged_by=(pr.get("merged_by") or {}).get("login", ""),
             additions=pr.get("additions"), deletions=pr.get("deletions"), behind=pr.get("mergeable_state") == "behind",
             mergeable=pr.get("mergeable") is True and pr.get("mergeable_state") != "blocked", status=status)


def ticket_costs(t):
    def amount(value):
        return value if isinstance(value, (int, float)) and not isinstance(value, bool) and value == value else None
    ledger = t.get("ledger") if isinstance(t.get("ledger"), dict) else {}
    entries = [e for e in ledger.values() if isinstance(e, dict)]
    total = sum(max(0.0, amount(e.get("cost_usd")) or 0.0) for e in entries)
    pending = sum(max(0.0, amount(e.get("pending_usd")) or 0.0) for e in entries)
    current, legacy = amount(t.get("cost_usd")), amount(t.get("legacy_cost_usd"))
    run, incomplete = str(t.get("run") or ""), bool(t.get("cost_incomplete"))
    if ledger:
        total += max(0.0, current) if current is not None and run not in ledger else 0.0
        total += max(0.0, legacy) if legacy is not None else 0.0
    elif current is not None or legacy is not None:
        total += max(0.0, current if current is not None else legacy)
        if current is None or t.get("status") not in ACTIVE:
            incomplete = True
    active = amount(t.get("pending_usd"))
    pending = max(pending, active) if active and active > 0 else pending
    return round(total, 6), round(pending, 6), incomplete


def view(t, waiting=False, can_reopen=True):
    status = "queued" if waiting else t["status"]
    active = t["status"] in ACTIVE
    opened = status in ("pr_open", "waiting_ci")
    done = status in ("merged", "closed", "stopped", "no_pr") or t.get("dismissed")
    group = "queued" if status == "queued" else "working" if active else "done" if done else "ci" if status == "waiting_ci" else "needs"
    dirty = bool(t.get("conflict"))
    public = {k: v for k, v in t.items() if k not in ("task", "resume", "approval", "sent", "last_comment", "external_id", "external_source")}
    if waiting:
        public["steps"] = [dict(s, state="pending") if s.get("state") == "live" else s for s in t.get("steps", [])]
    total, pending, incomplete = ticket_costs(t)
    return dict(public, total_cost_usd=total, pending_cost_usd=pending, cost_incomplete=incomplete,
                group=group, status="running" if status == "publishing" else status,
                can_answer=status == "question", can_stop=active, can_close=opened,
                can_reopen=can_reopen and status == "closed", can_dismiss=group == "needs",
                can_message=not active and status not in ("merged", "closed", "merging"),
                can_retry=status in ("failed", "stopped", "no_pr"),
                can_run_ci=opened and t.get("ci") in ("failed", "none"),
                can_merge=opened and not dirty and bool(t.get("mergeable")) and t.get("ci") in ("passed", "none", "running"),
                can_fix_conflict=opened and dirty, ci_expected=t.get("ci", "none") != "none")
