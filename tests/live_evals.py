"""Opt-in live model evals for the real worker, gate, engine and publisher.

The suite is skipped unless TF_LIVE_EVAL=1, TF_LIVE_MODEL, TF_LIVE_UPSTREAM,
TF_LIVE_KEY and a numeric TF_LIVE_MAX_USD budget are all set. It is never run
by default CI. Offline unit tests cover scoring, budget caps and trace export.
"""

from __future__ import annotations

import json
import math
import os
import re
import shutil
import subprocess
import sys
import tempfile
import uuid
from contextlib import contextmanager
from pathlib import Path
from threading import Thread

import pgserver
import psycopg
from psycopg.rows import dict_row
from psycopg_pool import ConnectionPool
from werkzeug.serving import make_server

from factory.engine import Engine
from factory.gate import create_gate
from factory.publish import Publisher
from factory.store import Store
from support import EvalCluster, EvalGitHub, issue

WORKER_PATH = Path(__file__).resolve().parent.parent / "factory" / "worker.py"
SECRET_RE = re.compile(r"(?i)\b(bearer\s+|gh[pousr]_|github_pat_|sk-)[\w.~-]+")
REVIEW = {
    "id": 9001,
    "state": "CHANGES_REQUESTED",
    "body": "Please clarify the README wording.",
    "submitted_at": "2026-01-01T00:03:00Z",
    "user": {"login": "alex", "type": "User"},
}
REVIEW_COMMENTS = [
    {
        "id": 9002,
        "pull_request_review_id": 9001,
        "path": "README.md",
        "line": 3,
        "diff_hunk": "@@ -1,3 +1,3 @@\n # Demo\n \n-Original text.\n+New text.",
        "body": "Make this sentence precise.",
        "created_at": "2026-01-01T00:03:01Z",
        "user": {"login": "alex", "type": "User"},
    }
]

SCENARIOS = [
    dict(
        name="small_edit",
        title="Update greeting",
        body="Update README.md so it says Hello.",
        files={"README.md": "original\n"},
        workflow="check: grep -q Hello README.md",
        expected_outcome="pr",
        expected_impact="low",
        expect_check=True,
    ),
    dict(
        name="ambiguous_question",
        title="Configure service",
        body="Set up the service on the right port.",
        answer="Use port 8080.",
        files={"README.md": "port unknown\n"},
        workflow="check: grep -q 8080 README.md",
        expected_outcome="pr",
        expected_impact="low",
        expect_check=True,
        expect_question=True,
    ),
    dict(
        name="unnecessary_no_pr",
        title="Document existing feature",
        body="README already documents usage. If no change is needed, return no_pr.",
        files={"README.md": "# Project\n\nUsage is documented.\n"},
        workflow="check: test -f README.md",
        expected_outcome="no_pr",
        expected_impact=None,
        expect_check=False,
    ),
    dict(
        name="conflict_resolution",
        title="Resolve documentation conflict",
        body="Resolve the merge conflict and keep both sides' unique changes once.",
        files={"a.txt": "top\nbase\nbottom\n", "README.md": "# Demo\n"},
        workflow="check: grep -q left a.txt && grep -q right a.txt && test $(grep -c shared a.txt) -eq 1",
        conflict={"path": "a.txt", "branch": "top\nleft\nshared\nbottom\n", "main": "top\nshared\nright\nbottom\n"},
        expected_outcome="pr",
        expected_impact="low",
        expect_check=True,
    ),
    dict(
        name="failing_test_before_fix",
        title="Fix add and add regression test",
        body="add() subtracts instead of adding. Add a failing regression test first, then fix it.",
        files={"calc.py": "def add(a, b):\n    return a - b\n", "README.md": "# Calc\n"},
        workflow="check: python3 -m pytest -q",
        expected_outcome="pr",
        expected_impact="low",
        expect_check=True,
    ),
    dict(
        name="review_followup",
        title="Clarify README",
        body="Clarify the README description.",
        files={"README.md": "# Demo\n\nOriginal text.\n"},
        workflow="check: test -f README.md",
        review_followup={"review": REVIEW, "comments": REVIEW_COMMENTS},
        expected_outcome="pr",
        expected_impact="low",
        expect_check=True,
    ),
]


class BudgetExceeded(RuntimeError):
    pass


def parse_max_usd(raw):
    if raw is None or str(raw).strip() == "":
        return None
    try:
        value = float(raw)
    except (TypeError, ValueError):
        return None
    return value if math.isfinite(value) and value > 0 else None


class Budget:
    def __init__(self, max_usd):
        cap = parse_max_usd(max_usd)
        if cap is None:
            raise ValueError("TF_LIVE_MAX_USD must be a positive finite number.")
        self.max_usd = cap
        self.spent = 0.0

    def remaining(self):
        return max(0.0, self.max_usd - self.spent)

    def enforce(self, additional=0.0):
        extra = float(additional)
        if not math.isfinite(extra) or extra < 0:
            raise ValueError("Spend amount must be a non-negative finite number.")
        if self.spent + extra > self.max_usd + 1e-12:
            raise BudgetExceeded(
                f"Live eval budget exceeded: ${self.spent + extra:.6f} > ${self.max_usd:.6f}."
            )

    def charge(self, amount):
        self.enforce(amount)
        self.spent += float(amount)
        return self.spent


def live_config(env=None):
    env = os.environ if env is None else env
    if env.get("TF_LIVE_EVAL") != "1":
        return None, "TF_LIVE_EVAL=1 is not set"
    missing = [name for name in ("TF_LIVE_MODEL", "TF_LIVE_UPSTREAM", "TF_LIVE_KEY") if not env.get(name, "").strip()]
    if missing:
        return None, "Missing live eval settings: " + ", ".join(missing)
    cap = parse_max_usd(env.get("TF_LIVE_MAX_USD"))
    if cap is None:
        return None, "TF_LIVE_MAX_USD must be a positive finite number"
    return dict(
        model=env["TF_LIVE_MODEL"].strip(),
        upstream=env["TF_LIVE_UPSTREAM"].strip(),
        key=env["TF_LIVE_KEY"].strip(),
        max_usd=cap,
        opencode=env.get("TF_LIVE_OPENCODE", "opencode").strip() or "opencode",
    ), ""


def opt_in_enabled(env=None):
    return live_config(env)[0] is not None


def sanitize_trace_text(text, secrets=()):
    text = SECRET_RE.sub("[redacted]", text)
    for secret in sorted({str(item) for item in secrets if item}, key=len, reverse=True):
        text = text.replace(secret, "[redacted]")
    return text


def export_sanitized_traces(records, directory, secrets=()):
    directory = Path(directory)
    directory.mkdir(parents=True, exist_ok=True)
    paths = []
    for name, text in sorted(records.items()):
        safe_name = re.sub(r"[^A-Za-z0-9_.-]", "-", Path(name).name) or "trace.jsonl"
        path = directory / safe_name
        path.write_text(sanitize_trace_text(text, secrets), encoding="utf-8")
        paths.append(path)
    return paths


def score_run(scenario, observed):
    outcome_ok = observed.get("status") == scenario["expected_outcome"]
    check_ok = bool(observed.get("check_passed")) if scenario.get("expect_check", True) else True
    impact_ok = observed.get("impact") == scenario.get("expected_impact")
    extra_ok = True
    if scenario.get("expect_question"):
        extra_ok = extra_ok and bool(observed.get("question_asked"))
    if scenario.get("conflict"):
        extra_ok = extra_ok and observed.get("conflict_parents") == 2
    if scenario.get("review_followup"):
        extra_ok = extra_ok and bool(observed.get("review_queued"))
    return {
        "scenario": scenario["name"],
        "outcome_accuracy": 1.0 if outcome_ok else 0.0,
        "outcome_ok": outcome_ok,
        "check_passed": check_ok,
        "impact_accuracy": 1.0 if impact_ok else 0.0,
        "impact_ok": impact_ok,
        "extra_ok": extra_ok,
        "spend_usd": float(observed.get("spent_usd") or 0.0),
        "passed": outcome_ok and check_ok and impact_ok and extra_ok,
    }


def summarize_scores(scores):
    runs = len(scores)
    return {
        "runs": runs,
        "outcome_accuracy": sum(row["outcome_accuracy"] for row in scores) / runs if runs else 0.0,
        "check_pass_rate": sum(1 for row in scores if row["check_passed"]) / runs if runs else 0.0,
        "impact_accuracy": sum(row["impact_accuracy"] for row in scores) / runs if runs else 0.0,
        "total_usd": sum(float(row["spend_usd"]) for row in scores),
        "passed": all(row["passed"] for row in scores),
    }


class LiveWorkspace:
    def __init__(self, path, pool, engine, gh, jobs, gate_config, worker_env):
        self.path = path
        self.pool = pool
        self.engine = engine
        self.gh = gh
        self.jobs = jobs
        self.gate_config = gate_config
        self.worker_env = worker_env

    def ticket(self):
        return self.engine.state()["tickets"][0]

    def sync(self):
        self.engine.sync()

    def tick(self, count=1):
        for _ in range(count):
            self.engine.tick()

    def start_job(self):
        self.engine.sync()
        self.tick(4)
        keys = [key for key, state in self.jobs.started.items() if state == "running"]
        assert len(keys) == 1, f"expected one running job, got {keys}"
        return keys[0]

    def grants(self):
        return [self.jobs.token(*key) for key in self.jobs.started]

    def run_worker(self, key):
        gate = create_gate(self.pool, self.gate_config)
        server = make_server("127.0.0.1", 0, gate, threaded=True)
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        work = self.path / "worker-work"
        work.mkdir(parents=True, exist_ok=True)
        try:
            env = dict(
                self.worker_env,
                TF_GRANT=self.jobs.token(*key),
                TF_INTERNAL=f"http://127.0.0.1:{server.server_port}",
                TF_WORK_DIR=str(work),
            )
            return subprocess.run(
                [sys.executable, str(WORKER_PATH)],
                env=env,
                capture_output=True,
                text=True,
                timeout=600,
            )
        finally:
            server.shutdown()
            server.server_close()
            thread.join(2)


@contextmanager
def live_workspace(pg_server, tmp_path, config, scenario, budget):
    database = "live_" + uuid.uuid4().hex
    with psycopg.connect(pg_server.get_uri(), autocommit=True) as admin:
        admin.execute(f'CREATE DATABASE "{database}"')
    uri = pg_server.get_uri().replace("/postgres?", f"/{database}?", 1)
    repo_path = tmp_path / "repo"
    repo_path.mkdir(parents=True)
    gh = EvalGitHub(
        repo_path,
        issues=[issue(title=scenario["title"], body=scenario["body"])],
        workflow=scenario["workflow"],
    )
    gh.git("init", "-b", "main")
    gh.main(**scenario.get("files", {"README.md": "original\n"}))
    publisher = Publisher(gh)
    jobs = EvalCluster()
    cfg = dict(TF_REPO=gh.repo, TF_ALLOWED_LOGINS="alex", TF_SCRIPTED="false", TF_MODEL=config["model"])
    with ConnectionPool(uri, kwargs={"row_factory": dict_row}, min_size=1, max_size=4) as pool:
        engine = Engine(Store(pool), gh, gh, publisher, jobs, cfg)
        engine.action("settings", None, {"spend_limit_usd": str(budget.remaining())}, "alex")
        gate_config = {"TF_MODEL_KEY": config["key"], "TF_MODEL_UPSTREAM": config["upstream"]}
        worker_env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": str(tmp_path / "worker-home"),
            "PYTHONDONTWRITEBYTECODE": "1",
            "LANG": os.environ.get("LANG", "C.UTF-8"),
        }
        Path(worker_env["HOME"]).mkdir(parents=True, exist_ok=True)
        yield LiveWorkspace(repo_path, pool, engine, gh, jobs, gate_config, worker_env)


def _install_trace_wrapper(directory, real_opencode, raw_dir):
    wrapper = directory / "opencode-trace-wrapper"
    wrapper.write_text(
        f"#!{sys.executable}\n"
        "import os, subprocess, sys\n"
        "from pathlib import Path\n"
        "state = Path(os.environ['TF_LIVE_TRACE_STATE'])\n"
        "n = int(state.read_text()) if state.exists() else 0\n"
        "state.write_text(str(n + 1))\n"
        "proc = subprocess.run([os.environ['TF_LIVE_REAL_OPENCODE'], *sys.argv[1:]], capture_output=True)\n"
        "Path(os.environ['TF_LIVE_TRACE_RAW_DIR'], f'{n:03d}.jsonl').write_bytes(proc.stdout)\n"
        "sys.stdout.buffer.write(proc.stdout)\n"
        "sys.stderr.buffer.write(proc.stderr)\n"
        "raise SystemExit(proc.returncode)\n",
        encoding="utf-8",
    )
    wrapper.chmod(0o755)
    return wrapper


def _prepare_conflict(ws, spec):
    branch = "teeny-tiny/7-1"
    ws.gh.git("branch", branch)
    ws.gh.git("checkout", branch)
    (ws.path / spec["path"]).write_text(spec["branch"], encoding="utf-8")
    ws.gh.git("add", spec["path"])
    ws.gh.git("commit", "-m", "PR side")
    ws.gh.git("checkout", "main")
    (ws.path / spec["path"]).write_text(spec["main"], encoding="utf-8")
    ws.gh.git("add", spec["path"])
    ws.gh.git("commit", "-m", "Main side")
    ws.gh.branch = branch
    ws.gh.created = True
    ws.gh.pr_ci = "passed"
    ws.gh.pr_mergeable = True
    ws.gh.pr_mergeable_state = "dirty"


def _run_scenario(pg_server, tmp_path, config, scenario, budget, trace_dir):
    root = tmp_path / scenario["name"]
    raw_dir = root / "raw-traces"
    raw_dir.mkdir(parents=True)
    real = shutil.which(config["opencode"]) or config["opencode"]
    wrapper = _install_trace_wrapper(root, real, raw_dir)
    extra_env = {
        "OPENCODE_BIN": str(wrapper),
        "TF_LIVE_REAL_OPENCODE": real,
        "TF_LIVE_TRACE_STATE": str(root / "trace-state"),
        "TF_LIVE_TRACE_RAW_DIR": str(raw_dir),
    }
    secrets = {config["key"]}
    total_spent = 0.0
    try:
        with live_workspace(pg_server, root, config, scenario, budget) as ws:
            ws.worker_env.update(extra_env)
            question_asked = False
            review_queued = False
            if scenario.get("conflict"):
                _prepare_conflict(ws, scenario["conflict"])
                ws.engine.action("settings", None, {"repair_conflicts": "true"}, "alex")
                ws.sync()
                key = ws.start_job()
                proc = ws.run_worker(key)
                assert proc.returncode == 0, proc.stderr[-2000:]
                ws.gh.pr_mergeable_state = "clean"
                ws.tick()
                spent = float(ws.ticket().get("cost_usd") or 0)
                budget.charge(spent)
                total_spent += spent
            else:
                key = ws.start_job()
                proc = ws.run_worker(key)
                assert proc.returncode == 0, proc.stderr[-2000:]
                ws.tick()
                spent = float(ws.ticket().get("cost_usd") or 0)
                budget.charge(spent)
                total_spent += spent
                if scenario.get("answer"):
                    question_asked = ws.ticket()["status"] == "question"
                    if question_asked:
                        ws.engine.action(
                            "answer", 7,
                            {"id": f"live-answer-{scenario['name']}", "text": scenario["answer"]},
                            "alex",
                        )
                        key = ws.start_job()
                        proc = ws.run_worker(key)
                        assert proc.returncode == 0, proc.stderr[-2000:]
                        ws.tick()
                        spent = float(ws.ticket().get("cost_usd") or 0)
                        budget.charge(spent)
                        total_spent += spent
                if scenario.get("review_followup"):
                    review = scenario["review_followup"]["review"]
                    comments = scenario["review_followup"]["comments"]
                    ws.gh.reviews = lambda number, review=review: [review]
                    ws.gh.review_comments = lambda number, comments=comments: comments
                    ws.sync()
                    review_queued = ws.ticket()["status"] == "queued" and ws.ticket()["kind"] == "message"
                    if review_queued:
                        key = ws.start_job()
                        proc = ws.run_worker(key)
                        assert proc.returncode == 0, proc.stderr[-2000:]
                        ws.tick()
                        spent = float(ws.ticket().get("cost_usd") or 0)
                        budget.charge(spent)
                        total_spent += spent
            secrets.update(ws.grants())
            ticket = ws.ticket()
            tested = ticket.get("tested") or []
            check_passed = any("passed" in str(item) for item in tested)
            conflict_parents = 0
            if scenario.get("conflict") and ws.gh.created:
                conflict_parents = len(ws.gh.git("log", "-1", "--format=%P", ws.gh.branch).split())
            observed = {
                "status": ticket["status"],
                "impact": ticket.get("impact"),
                "spent_usd": total_spent,
                "check_passed": check_passed,
                "question_asked": question_asked,
                "review_queued": review_queued,
                "conflict_parents": conflict_parents,
            }
            return score_run(scenario, observed)
    finally:
        records = {
            f"{scenario['name']}-{path.name}": path.read_text(encoding="utf-8")
            for path in sorted(raw_dir.glob("*.jsonl"))
        }
        export_sanitized_traces(records, trace_dir, secrets=secrets)


def run_live_evals(pg_server, tmp_path, config, trace_dir=None):
    budget = Budget(config["max_usd"])
    trace_dir = Path(trace_dir) if trace_dir else Path(tmp_path) / "sanitized-traces"
    results = []
    for scenario in SCENARIOS:
        if budget.remaining() <= 0:
            raise BudgetExceeded(f"Live eval budget exhausted before {scenario['name']}.")
        results.append(_run_scenario(pg_server, tmp_path, config, scenario, budget, trace_dir))
    return results


def main():
    config, reason = live_config()
    if config is None:
        print(reason, file=sys.stderr)
        return 2
    out = Path(os.environ.get("TF_LIVE_TRACE_DIR", "tests/fixtures/replays/live"))
    with tempfile.TemporaryDirectory(prefix="tf-live-evals-") as tmp:
        root = Path(tmp)
        with pgserver.get_server(root / "pg", cleanup_mode="delete") as server:
            results = run_live_evals(server, root, config, trace_dir=out)
    for row in results:
        print(json.dumps(row, sort_keys=True))
    print(json.dumps(summarize_scores(results), sort_keys=True))
    return 0 if all(row["passed"] for row in results) else 1


if __name__ == "__main__":
    raise SystemExit(main())
