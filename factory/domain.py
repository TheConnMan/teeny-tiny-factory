"""Pure ticket projection and workflow policy."""
import re
from datetime import datetime

import yaml

ACTIVE = {"queued", "running", "publishing"}
DEFAULT_STEPS = [
    {"name": "Plan", "do": "Read the ticket and repository. Plan or ask one question.", "read_only": True},
    {"name": "Implement", "do": "Implement the approved request, test and report the change."},
]


def valid_model(value):
    return isinstance(value, str) and len(value) <= 160 and bool(
        re.fullmatch(r"[a-zA-Z0-9_.:-]+(?:/[a-zA-Z0-9_.:-]+)*", value))


def workflow(text, custom=None):
    try:
        data = yaml.safe_load(text) or {}
        if not isinstance(data, dict) or set(data) - {"check", "setup", "timeout", "workflow", "image"}:
            raise ValueError
        timeout = re.fullmatch(r"(\d+)\s*([smh])", str(data.get("timeout", "30m")).strip().lower())
        seconds = int(timeout[1]) * {"s": 1, "m": 60, "h": 3600}[timeout[2]]
        items = data.get("workflow", DEFAULT_STEPS) if custom is None else custom
        if not 0 < seconds <= 86400 or not isinstance(items, list) or not 1 <= len(items) <= 8:
            raise ValueError
        steps = []
        for i, item in enumerate(items):
            if isinstance(item, str):
                item = {"do": item}
            if not isinstance(item, dict) or set(item) - {"do", "name", "read_only", "model"}:
                raise ValueError
            name = item.get("name") or item["do"][:40]
            if not isinstance(item.get("read_only", False), bool) or not item["do"].strip():
                raise ValueError
            if not name.strip() or (item.get("model", "") != "" and not valid_model(item["model"])):
                raise ValueError
            steps.append({**item, "name": name.strip(), "key": f"s{i}", "state": "pending"})
        steps.append(dict(key="check", name="Check", state="pending", do="", read_only=False))
        return dict(steps=steps, timeout=seconds, setup=data.get("setup", "").strip(),
                    check=data.get("check", "").strip())
    except (yaml.YAMLError, ValueError, TypeError, KeyError, AttributeError, RecursionError):
        raise ValueError("Check tiny-factory.yaml models, step names, commands and timeout (1s to 24h).") from None


def epoch(text):
    return int(datetime.fromisoformat(text).timestamp()) if text else 0


def thread(issue, comments, bot):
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
    return [dict(message(issue), who="ticket")] + [message(c) for c in comments]


def restore(comments, bot):
    for comment in reversed(comments):
        if comment["user"].get("type") != "Bot" or comment["user"]["login"] != bot:
            continue
        marker, _, text = (comment.get("body") or "").partition("\n")
        match = re.fullmatch(r"<!-- tf:run:(\d+):(question|no_pr|failed|stopped) -->", marker)
        if match:
            return dict(status=match[2], summary=text, question=text if match[2] == "question" else "")
    return {}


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
