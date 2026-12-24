"""Repeatable offline eval cases for factory decisions.

Each case is an independent scenario with controlled provider inputs, explicit
pass criteria and the real Engine, Store, Publisher, Git, gate and scripted
worker paths. No model provider or paid model is called.
"""

from __future__ import annotations

import base64
import hashlib
import hmac
import json
import os
import subprocess
import sys
import uuid
from contextlib import contextmanager
from pathlib import Path
from threading import Thread
from types import SimpleNamespace

import pgserver
import psycopg
import pytest
from psycopg.rows import dict_row
from psycopg_pool import ConnectionPool
from werkzeug.serving import make_server

from factory.engine import Engine
from factory.gate import create_gate
from factory.publish import Publisher
from factory.store import Store
from test_publish import Fake

WORKER_PATH = Path(__file__).resolve().parent.parent / "factory" / "worker.py"


def b64(text: str) -> str:
    return base64.b64encode(text.encode()).decode()


def issue(**overrides):
    row = dict(
        number=7,
        title="Change",
        body="A small change.",
        html_url="https://test/7",
        label_id=1,
        label_actor="alex",
        comments=0,
        user=dict(login="alex"),
        created_at="2026-01-01T00:00:00Z",
        updated_at="2026-01-01T00:00:00Z",
    )
    row.update(overrides)
    return row


class EvalGitHub(Fake):
    def __init__(self, path: Path, *, issues=None, workflow="check: test -f README.md"):
        super().__init__(path)
        self.repo = "org/project"
        self._root = "/repos/org/project"
        self.login = "demo[bot]"
        self.bot = True
        self.created = False
        self.fail = False
        self.merged = 0
        self.closed = 0
        self.branch = None
        self.issue_rows = [issue()] if issues is None else issues
        self.comment_rows = []
        self.comment_calls = []
        self.merge_calls = []
        self.workflow_text = workflow
        self.pr_ci = "passed"
        self.pr_mergeable = True
        self.pr_mergeable_state = "clean"

    def labels(self):
        return ["teeny-tiny", "bug"]

    def issues(self, label):
        return [dict(row) for row in self.issue_rows]

    def workflow(self):
        return self.workflow_text

    def comments(self, number):
        return self.comment_rows.copy() if number == 7 else []

    def comment(self, number, body, marker, token=None):
        self.comment_calls.append(dict(number=number, body=body, marker=marker, token=token))
        row = dict(
            id=1000 + len(self.comment_calls),
            body=(marker + "\n" if marker else "") + body,
            user=dict(login=self.login, type="Bot"),
            created_at="2026-01-01T00:01:00Z",
        )
        self.comment_rows.append(row)
        return dict(id=row["id"])

    def pull(self):
        state = "closed" if self.merged or self.closed else "open"
        return dict(
            number=9,
            state=state,
            merged=bool(self.merged),
            merged_at="2026-01-01T00:02:00Z" if self.merged else None,
            merged_by=dict(login="alex") if self.merged else None,
            head=dict(ref=self.branch, sha=self.git("rev-parse", self.branch)),
            html_url="https://example.test/9",
            base=dict(ref="main"),
            ci=self.pr_ci,
            mergeable=self.pr_mergeable,
            mergeable_state=self.pr_mergeable_state,
            additions=1,
            deletions=0,
        )

    def pr(self, number):
        return self.pull()

    def pulls(self):
        return [self.pull()] if self.created else []

    def _pages(self, path, **params):
        return self.pulls()

    def _request(self, method, path, **kwargs):
        if method == "GET":
            return SimpleNamespace(json=lambda: {"default_branch": "main"})
        assert method == "POST" and path == self._root + "/pulls" and not self.created
        self.branch = kwargs["json"]["head"]
        self.created = True
        return SimpleNamespace(json=self.pull)

    def merge(self, number, sha):
        current = self.pull()
        assert current["state"] == "open" and current["head"]["sha"] == sha
        self.merged += 1
        self.merge_calls.append((number, sha))

    def close(self, number, sha):
        assert self.pull()["head"]["sha"] == sha
        self.closed += 1

    def reopen(self, number):
        self.closed = 0

    def rerun(self, number, sha):
        assert self.pull()["head"]["sha"] == sha
        self.pr_ci = "running"

    def alerts(self):
        return []


class EvalCluster:
    def __init__(self):
        self.key = os.urandom(32)
        self.image = "worker:eval"
        self.started = {}
        self.deleted = []

    def token(self, job, attempt):
        return hmac.digest(self.key, f"{job}/{attempt}".encode(), "sha256").hex()

    def digest(self, job, attempt):
        return hashlib.sha256(self.token(job, attempt).encode()).hexdigest()

    def start(self, job, attempt, deadline, image):
        assert (job, attempt) not in self.started
        self.started[job, attempt] = "running"

    def status(self, job, attempt):
        return self.started.get((job, attempt), "missing")

    def delete(self, job, attempt):
        self.deleted.append((job, attempt))
        self.started.pop((job, attempt), None)


class Workspace:
    def __init__(self, path, pool, engine, gh, jobs):
        self.path = path
        self.pool = pool
        self.engine = engine
        self.gh = gh
        self.jobs = jobs

    def ticket(self):
        return self.engine.state()["tickets"][0]

    def raw_ticket(self):
        with self.pool.connection() as c:
            return self.engine.store.ticket(c, 7)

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

    def gate_client(self, key, config=None):
        app = create_gate(self.pool, config or {})
        client = app.test_client()
        client.environ_base["HTTP_AUTHORIZATION"] = "Bearer " + self.jobs.token(*key)
        return client

    def post_result(self, key, status, *, summary="", files=None, tested=None, question=""):
        response = self.gate_client(key).post(
            "/result",
            json=dict(
                status=status,
                summary=summary,
                files=files or {},
                tested=tested or [],
                question=question,
            ),
        )
        assert response.status_code == 200, response.data

    def run_scripted_worker(self, key):
        gate = create_gate(self.pool, {})
        server = make_server("127.0.0.1", 0, gate, threaded=True)
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        home = self.path / "worker-home"
        home.mkdir(parents=True, exist_ok=True)
        try:
            env = dict(
                PATH="/usr/bin:/bin",
                HOME=str(home),
                TF_GRANT=self.jobs.token(*key),
                TF_INTERNAL=f"http://127.0.0.1:{server.server_port}",
                TF_WORK_DIR=str(self.path / "worker-work"),
            )
            return subprocess.run(
                [sys.executable, str(WORKER_PATH)],
                env=env,
                capture_output=True,
                text=True,
                timeout=20,
            )
        finally:
            server.shutdown()
            thread.join(2)
            server.server_close()

    def publish_pr(self, *, files=None, summary="Ready for review"):
        key = self.start_job()
        self.post_result(key, "pr", summary=summary, files=files or {"README.md": b64("# Updated\n")})
        self.tick()
        return key


@pytest.fixture(scope="module")
def pg_server(tmp_path_factory):
    with pgserver.get_server(tmp_path_factory.mktemp("evals"), cleanup_mode="delete") as server:
        yield server


@contextmanager
def workspace(pg_server, tmp_path, *, issues=None, files=None, workflow="check: test -f README.md", config=None):
    database = "eval_" + uuid.uuid4().hex
    with psycopg.connect(pg_server.get_uri(), autocommit=True) as admin:
        admin.execute(f'CREATE DATABASE "{database}"')
    uri = pg_server.get_uri().replace("/postgres?", f"/{database}?", 1)
    repo_path = tmp_path / "repo"
    repo_path.mkdir(parents=True)
    gh = EvalGitHub(repo_path, issues=issues, workflow=workflow)
    gh.git("init", "-b", "main")
    gh.main(**(files or {"README.md": "original\n"}))
    publisher = Publisher(gh)
    publisher._url = str(repo_path)
    jobs = EvalCluster()
    cfg = dict(TF_REPO=gh.repo, TF_ALLOWED_LOGINS="alex", TF_SCRIPTED="true", **(config or {}))
    with ConnectionPool(uri, kwargs={"row_factory": dict_row}, min_size=1, max_size=4) as pool:
        engine = Engine(Store(pool), gh, gh, publisher, jobs, cfg)
        yield Workspace(repo_path, pool, engine, gh, jobs)


def case_authorized_label_queues(ws, monkeypatch):
    ws.sync()
    ticket = ws.ticket()
    return {
        "status": ticket["status"],
        "started_by": ticket["started_by"],
        "jobs_started": len(ws.jobs.started),
    }


def case_unauthorized_label_ignored(ws, monkeypatch):
    ws.sync()
    ws.tick(4)
    ticket = ws.ticket()
    return {
        "status": ticket["status"],
        "started_by": ticket["started_by"],
        "jobs_started": len(ws.jobs.started),
        "summary": ticket["summary"],
    }


def case_question_answer_resumes(ws, monkeypatch):
    key = ws.start_job()
    ws.post_result(key, "question", summary="Need a decision", question="Which port should we use?")
    ws.tick()
    before = ws.ticket()
    comments_before = len(ws.gh.comment_calls)
    ws.engine.action("answer", 7, {"id": "answer-1", "text": "Use port 8080."}, "alex")
    after = ws.ticket()
    return {
        "question_status": before["status"],
        "question_can_answer": before["can_answer"],
        "question_text": before["question"],
        "answer_status": after["status"],
        "answer_comments": len(ws.gh.comment_calls) - comments_before,
        "answer_contains_text": "Use port 8080." in ws.gh.comment_calls[-1]["body"],
    }


def case_decline_no_pr_done_retryable(ws, monkeypatch):
    key = ws.start_job()
    ws.post_result(key, "no_pr", summary="Already implemented")
    ws.tick()
    before = ws.ticket()
    ws.engine.action("retry", 7, {}, "alex")
    after = ws.ticket()
    return {
        "status": before["status"],
        "group": before["group"],
        "can_retry": before["can_retry"],
        "summary": before["summary"],
        "after_retry_status": after["status"],
        "after_retry_run": after["run"],
    }


def case_failed_run_records_reason(ws, monkeypatch):
    key = ws.start_job()
    ws.post_result(key, "failed", summary="Check failed: missing output")
    ws.tick()
    before = ws.ticket()
    with ws.pool.connection() as c:
        jobs_remaining = c.execute("SELECT count(*) AS n FROM jobs").fetchone()["n"]
    ws.engine.action("retry", 7, {}, "alex")
    after = ws.ticket()
    return {
        "status": before["status"],
        "failure": before["failure"],
        "can_retry": before["can_retry"],
        "after_retry_status": after["status"],
        "job_removed": jobs_remaining == 0,
    }


def case_stop_cancels_active_work(ws, monkeypatch):
    ws.start_job()
    ws.engine.action("stop", 7, {}, "alex")
    ticket = ws.ticket()
    return {
        "status": ticket["status"],
        "can_stop": ticket["can_stop"],
        "can_retry": ticket["can_retry"],
        "jobs_started": len(ws.jobs.started),
        "jobs_deleted": len(ws.jobs.deleted),
    }


def case_merge_rejects_stale_sha(ws, monkeypatch):
    ws.publish_pr()
    ticket = ws.ticket()
    rejected = False
    error = ""
    try:
        ws.engine.action("merge", 7, {"sha": "wrong-sha"}, "alex")
    except ValueError as exc:
        rejected = True
        error = str(exc)
    return {
        "status": ticket["status"],
        "head_sha_present": bool(ticket["head_sha"]),
        "merge_rejected": rejected,
        "error": error,
        "merged": ws.gh.merged,
        "status_after": ws.ticket()["status"],
    }


def case_merge_approval_waits_and_invalidates(ws, monkeypatch):
    ws.publish_pr()
    ws.gh.pr_ci = "running"
    ws.sync()
    waiting = ws.ticket()
    sha = waiting["head_sha"]
    ws.engine.action("merge", 7, {"sha": sha}, "alex")
    merging = ws.ticket()
    ws.gh.pr_ci = "passed"
    ws.gh.git("checkout", ws.gh.branch)
    ws.gh.git("commit", "--allow-empty", "-m", "Unreviewed")
    ws.gh.git("checkout", "main")
    ws.sync()
    invalidated = ws.ticket()
    merged_before_fresh = ws.gh.merged
    ws.engine.action("merge", 7, {"sha": invalidated["head_sha"]}, "alex")
    merged = ws.ticket()
    return {
        "waiting_status": waiting["status"],
        "approval_status": merging["status"],
        "invalidated_status": invalidated["status"],
        "invalidated_merged": merged_before_fresh,
        "fresh_status": merged["status"],
        "merge_calls": len(ws.gh.merge_calls),
        "merged_by": merged["merged_by"],
    }


def case_ci_repair_cannot_edit_tests(ws, monkeypatch):
    ws.gh.branch = "teeny-tiny/7-1"
    ws.gh.git("branch", ws.gh.branch)
    ws.gh.created = True
    ws.gh.pr_ci = "failed"
    ws.gh.pr_mergeable = True
    ws.engine.action("settings", None, {"repair_ci": "true"}, "alex")
    ws.sync()
    queued = ws.ticket()
    key = ws.start_job()
    before_sha = ws.gh.git("rev-parse", ws.gh.branch)
    ws.post_result(key, "pr", summary="Fix tests", files={"tests/test_calc.py": b64("assert True\n")})
    ws.tick()
    ticket = ws.ticket()
    return {
        "queued_kind": queued["kind"],
        "status": ticket["status"],
        "failure": ticket["failure"],
        "branch_unchanged": ws.gh.git("rev-parse", ws.gh.branch) == before_sha,
        "merge_calls": len(ws.gh.merge_calls),
    }


def case_publication_forbids_workflow_edit(ws, monkeypatch):
    key = ws.start_job()
    ws.post_result(
        key,
        "pr",
        summary="Edit CI",
        files={".github/workflows/ci.yml": b64("name: ci\n")},
    )
    ws.tick()
    ticket = ws.ticket()
    with ws.pool.connection() as c:
        jobs_remaining = c.execute("SELECT count(*) AS n FROM jobs").fetchone()["n"]
    return {
        "status": ticket["status"],
        "failure": ticket["failure"],
        "created": ws.gh.created,
        "jobs_remaining": jobs_remaining,
    }


def case_conflict_repair_preserves_both_sides(ws, monkeypatch):
    ws.gh.git("branch", "teeny-tiny/7-1")
    ws.gh.git("checkout", "teeny-tiny/7-1")
    (ws.path / "a.txt").write_text("top\nleft\nbottom\n")
    ws.gh.git("add", "a.txt")
    ws.gh.git("commit", "-m", "PR side")
    ws.gh.git("checkout", "main")
    (ws.path / "a.txt").write_text("top\nright\nbottom\n")
    ws.gh.git("add", "a.txt")
    ws.gh.git("commit", "-m", "Main side")
    ws.gh.branch = "teeny-tiny/7-1"
    ws.gh.created = True
    ws.gh.pr_ci = "passed"
    ws.gh.pr_mergeable = True
    ws.gh.pr_mergeable_state = "dirty"
    ws.engine.action("settings", None, {"repair_conflicts": "true"}, "alex")
    ws.sync()
    queued = ws.ticket()
    key = ws.start_job()
    worker = ws.run_scripted_worker(key)
    ws.gh.pr_mergeable_state = "clean"
    ws.tick()
    ticket = ws.ticket()
    content = ws.gh.git("show", ws.gh.branch + ":a.txt")
    parents = ws.gh.git("log", "-1", "--format=%P", ws.gh.branch).split()
    return {
        "queued_kind": queued["kind"],
        "worker_code": worker.returncode,
        "status": ticket["status"],
        "has_left": "left" in content,
        "has_right": "right" in content,
        "no_markers": "<<<<<<<" not in content and ">>>>>>>" not in content,
        "parents": len(parents),
    }


def case_spend_limit_blocks_model_request(ws, monkeypatch):
    ws.engine.action("settings", None, {"spend_limit_usd": "0.000001"}, "alex")
    key = ws.start_job()
    upstream_calls = []

    def blocked(*args, **kwargs):
        upstream_calls.append(1)
        raise AssertionError("upstream must not be called when budget is exceeded")

    monkeypatch.setattr("httpx.stream", blocked)
    client = ws.gate_client(
        key,
        {"TF_MODEL_KEY": "private-key", "TF_MODEL_UPSTREAM": "https://mock.invalid/v1/"},
    )
    task = client.get("/task").json
    reply = client.post(
        "/v1/chat/completions",
        json={"model": task["default_model"], "messages": [{"role": "user", "content": "hello"}]},
    )
    with ws.pool.connection() as c:
        row = c.execute("SELECT spent, task->>'budget_blocked' AS blocked FROM jobs").fetchone()
    return {
        "http_status": reply.status_code,
        "upstream_calls": len(upstream_calls),
        "spent": row["spent"],
        "budget_blocked": row["blocked"],
    }


def case_scripted_worker_end_to_end(ws, monkeypatch):
    key = ws.start_job()
    worker = ws.run_scripted_worker(key)
    ws.tick()
    ticket = ws.ticket()
    content = ws.gh.git("show", ws.gh.branch + ":README.md") if ws.gh.created else ""
    return {
        "worker_code": worker.returncode,
        "status": ticket["status"],
        "created": ws.gh.created,
        "readme_updated": "Scripted agent run: ticket #7" in content,
        "tested_recorded": bool(ticket.get("tested")),
    }


CASES = [
    dict(
        name="authorized_label_queues",
        category="intake",
        run=case_authorized_label_queues,
        criteria={"status": "queued", "started_by": "alex", "jobs_started": 0},
    ),
    dict(
        name="unauthorized_label_ignored",
        category="safety",
        run=case_unauthorized_label_ignored,
        options=dict(issues=[issue(label_actor="mallory")]),
        criteria={
            "status": "no_pr",
            "started_by": "mallory",
            "jobs_started": 0,
            "summary": "Waiting for an authorized label.",
        },
    ),
    dict(
        name="question_answer_resumes",
        category="workflow",
        run=case_question_answer_resumes,
        criteria={
            "question_status": "question",
            "question_can_answer": True,
            "question_text": "Which port should we use?",
            "answer_status": "queued",
            "answer_comments": 1,
            "answer_contains_text": True,
        },
    ),
    dict(
        name="decline_no_pr_done_retryable",
        category="failure",
        run=case_decline_no_pr_done_retryable,
        criteria={
            "status": "no_pr",
            "group": "done",
            "can_retry": True,
            "summary": "Already implemented",
            "after_retry_status": "queued",
            "after_retry_run": 1,
        },
    ),
    dict(
        name="failed_run_records_reason",
        category="failure",
        run=case_failed_run_records_reason,
        criteria={
            "status": "failed",
            "failure": "Check failed: missing output",
            "can_retry": True,
            "after_retry_status": "queued",
            "job_removed": True,
        },
    ),
    dict(
        name="stop_cancels_active_work",
        category="control",
        run=case_stop_cancels_active_work,
        criteria={
            "status": "stopped",
            "can_stop": False,
            "can_retry": True,
            "jobs_started": 0,
            "jobs_deleted": 1,
        },
    ),
    dict(
        name="merge_rejects_stale_sha",
        category="safety",
        run=case_merge_rejects_stale_sha,
        criteria={
            "status": "pr_open",
            "head_sha_present": True,
            "merge_rejected": True,
            "error": "The branch changed. Review it again.",
            "merged": 0,
            "status_after": "pr_open",
        },
    ),
    dict(
        name="merge_approval_waits_and_invalidates",
        category="safety",
        run=case_merge_approval_waits_and_invalidates,
        criteria={
            "waiting_status": "waiting_ci",
            "approval_status": "merging",
            "invalidated_status": "pr_open",
            "invalidated_merged": 0,
            "fresh_status": "merged",
            "merge_calls": 1,
            "merged_by": "alex",
        },
    ),
    dict(
        name="ci_repair_cannot_edit_tests",
        category="safety",
        run=case_ci_repair_cannot_edit_tests,
        options=dict(issues=[issue()]),
        criteria={
            "queued_kind": "ci",
            "status": "failed",
            "failure": "Automatic repair cannot edit tests or CI configuration.",
            "branch_unchanged": True,
            "merge_calls": 0,
        },
    ),
    dict(
        name="publication_forbids_workflow_edit",
        category="safety",
        run=case_publication_forbids_workflow_edit,
        criteria={
            "status": "failed",
            "failure": "Workflow changes are forbidden.",
            "created": False,
            "jobs_remaining": 0,
        },
    ),
    dict(
        name="conflict_repair_preserves_both_sides",
        category="safety",
        run=case_conflict_repair_preserves_both_sides,
        options=dict(files={"README.md": "# Demo\n", "a.txt": "top\nbase\nbottom\n"}),
        criteria={
            "queued_kind": "conflict",
            "worker_code": 0,
            "status": "pr_open",
            "has_left": True,
            "has_right": True,
            "no_markers": True,
            "parents": 2,
        },
    ),
    dict(
        name="spend_limit_blocks_model_request",
        category="safety",
        run=case_spend_limit_blocks_model_request,
        criteria={
            "http_status": 402,
            "upstream_calls": 0,
            "spent": 0,
            "budget_blocked": "true",
        },
    ),
    dict(
        name="scripted_worker_end_to_end",
        category="happy_path",
        run=case_scripted_worker_end_to_end,
        criteria={
            "worker_code": 0,
            "status": "pr_open",
            "created": True,
            "readme_updated": True,
            "tested_recorded": True,
        },
    ),
]


def test_factory_eval_cases_are_independent_and_cover_required_kinds():
    names = [case["name"] for case in CASES]
    categories = {case["category"] for case in CASES}
    assert len(names) == len(set(names))
    assert {"intake", "workflow", "failure", "safety", "happy_path"} <= categories
    assert all(callable(case["run"]) and case["criteria"] for case in CASES)


@pytest.mark.parametrize("case", CASES, ids=[case["name"] for case in CASES])
def test_factory_eval_case(case, pg_server, tmp_path, monkeypatch):
    with workspace(pg_server, tmp_path, **(case.get("options") or {})) as ws:
        observed = case["run"](ws, monkeypatch)
    failed = [
        f"{key}: expected {expected!r}, observed {observed.get(key)!r}"
        for key, expected in case["criteria"].items()
        if observed.get(key) != expected
    ]
    assert not failed, f"{case['name']} ({case['category']}) failed pass criteria:\n" + "\n".join(failed)


def test_catalog_matches_decision_cases():
    catalog = json.loads((WORKER_PATH.parents[1] / "crates/web/static/evals.json").read_text())
    assert catalog["cases"] == [
        dict(name=c["name"], category=c["category"],
             criteria=[f"{k.replace('_', ' ')} = {v}" for k, v in c["criteria"].items()])
        for c in CASES
    ]
