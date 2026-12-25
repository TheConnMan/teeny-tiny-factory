"""Offline replay tests for realistic multi-chunk opencode JSONL traces."""

from __future__ import annotations

import io
import json
import re
import subprocess
import sys
import uuid
from contextlib import contextmanager
from pathlib import Path
from threading import Thread

import pgserver
import psycopg
import pytest
from psycopg.rows import dict_row
from psycopg_pool import ConnectionPool
from werkzeug.serving import make_server

import live_evals
from factory.engine import Engine
from factory.gate import create_gate
from factory.publish import Publisher
from factory.store import Store
from support import EvalCluster, EvalGitHub

FIXTURES = Path(__file__).resolve().parent / "fixtures" / "replays"
WORKER_PATH = Path(__file__).resolve().parent.parent / "factory" / "worker.py"

FAKE_OPENCODE = '''#!__PYTHON__
import json, os, sys
from pathlib import Path
state = Path(os.environ["FAKE_OPENCODE_STATE"])
index = int(state.read_text()) if state.exists() else 0
state.write_text(str(index + 1))
fixtures = json.loads(os.environ["FAKE_OPENCODE_FIXTURES"])
if index >= len(fixtures):
    print(f"unexpected opencode invocation {index + 1}", file=sys.stderr)
    raise SystemExit(2)
writes = json.loads(os.environ.get("FAKE_OPENCODE_WRITES", "{}")).get(str(index), {})
for rel, content in writes.items():
    path = Path.cwd() / rel
    if content is None:
        path.unlink(missing_ok=True)
    else:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")
sys.stdout.write(Path(fixtures[index]).read_text(encoding="utf-8"))
sys.stdout.flush()
'''


def fixture(name):
    return FIXTURES / name


@pytest.fixture(scope="module")
def pg_server(tmp_path_factory):
    with pgserver.get_server(tmp_path_factory.mktemp("replays"), cleanup_mode="delete") as server:
        yield server


class Workspace:
    def __init__(self, path, pool, engine, gh, jobs):
        self.path = path
        self.pool = pool
        self.engine = engine
        self.gh = gh
        self.jobs = jobs

    def ticket(self):
        return self.engine.state()["tickets"][0]

    def sync(self):
        self.engine.sync()

    def tick(self, count=1):
        for _ in range(count):
            self.engine.tick()


@contextmanager
def workspace(pg_server, tmp_path, *, issues=None, files=None, workflow="check: test -f README.md", config=None):
    database = "replay_" + uuid.uuid4().hex
    with psycopg.connect(pg_server.get_uri(), autocommit=True) as admin:
        admin.execute(f'CREATE DATABASE "{database}"')
    uri = pg_server.get_uri().replace("/postgres?", f"/{database}?", 1)
    repo_path = tmp_path / "repo"
    repo_path.mkdir(parents=True)
    gh = EvalGitHub(repo_path, issues=issues, workflow=workflow)
    gh.git("init", "-b", "main")
    gh.main(**(files or {"README.md": "original\n"}))
    publisher = Publisher(gh)
    jobs = EvalCluster()
    cfg = {**dict(TF_REPO=gh.repo, TF_ALLOWED_LOGINS="alex"), **(config or {})}
    with ConnectionPool(uri, kwargs={"row_factory": dict_row}, min_size=1, max_size=4) as pool:
        engine = Engine(Store(pool), gh, gh, publisher, jobs, cfg)
        yield Workspace(repo_path, pool, engine, gh, jobs)


def start_job(ws, seen=()):
    ws.engine.sync()
    ws.tick(4)
    keys = [key for key, state in ws.jobs.started.items() if state == "running" and key not in seen]
    assert len(keys) == 1, f"expected one new running job, got {keys}"
    return keys[0]


def run_replay_worker(ws, key, fixtures, writes=None, results=None):
    fake = ws.path / "fake-opencode"
    fake.write_text(FAKE_OPENCODE.replace("__PYTHON__", sys.executable), encoding="utf-8")
    fake.chmod(0o755)
    state = ws.path / "fake-opencode-state"
    gate = create_gate(ws.pool, {})
    if results is not None:
        inner = gate.wsgi_app

        def capture(environ, start_response):
            if environ.get("PATH_INFO") == "/result" and environ.get("REQUEST_METHOD") == "POST":
                length = int(environ.get("CONTENT_LENGTH") or 0)
                body = environ["wsgi.input"].read(length)
                environ["wsgi.input"] = io.BytesIO(body)
                try:
                    results.append(json.loads(body))
                except json.JSONDecodeError:
                    pass
            return inner(environ, start_response)

        gate.wsgi_app = capture
    server = make_server("127.0.0.1", 0, gate, threaded=True)
    thread = Thread(target=server.serve_forever, daemon=True)
    thread.start()
    home = ws.path / "worker-home"
    home.mkdir(parents=True, exist_ok=True)
    work = ws.path / ("worker-work-" + uuid.uuid4().hex)
    try:
        env = dict(
            PATH="/usr/bin:/bin",
            HOME=str(home),
            TF_GRANT=ws.jobs.token(*key),
            TF_INTERNAL=f"http://127.0.0.1:{server.server_port}",
            TF_WORK_DIR=str(work),
            OPENCODE_BIN=str(fake),
            FAKE_OPENCODE_STATE=str(state),
            FAKE_OPENCODE_FIXTURES=json.dumps([str(path) for path in fixtures]),
            FAKE_OPENCODE_WRITES=json.dumps(writes or {}),
        )
        return subprocess.run(
            [sys.executable, str(WORKER_PATH)],
            env=env,
            capture_output=True,
            text=True,
            timeout=30,
        )
    finally:
        server.shutdown()
        server.server_close()
        thread.join(2)


def logs_for(ws):
    with ws.pool.connection() as conn:
        return [
            (row["kind"], row["body"])
            for row in conn.execute("SELECT kind, body FROM logs WHERE ticket=7 ORDER BY seq").fetchall()
        ]


def test_replay_fixtures_are_sanitized_jsonl():
    files = sorted(FIXTURES.glob("*.jsonl"))
    assert len(files) >= 6
    names = {path.name for path in files}
    for required in (
        "quoted_plan.jsonl",
        "tool_logs_plan.jsonl",
        "malformed_plan_bad.jsonl",
        "question_plan.jsonl",
        "no_pr_plan.jsonl",
        "conflict_plan.jsonl",
        "review_revise.jsonl",
        "invalid_outcome_fixed_implement.jsonl",
        "invalid_outcome_completed_implement.jsonl",
        "repaired_outcome_implement.jsonl",
        "check_repair_plan.jsonl",
        "check_repair_implement.jsonl",
        "check_repair_fix.jsonl",
        "conflict_review_approve.jsonl",
        "dirty_no_pr_plan.jsonl",
        "dirty_no_pr_implement.jsonl",
        "quality_review_plan.jsonl",
        "quality_review_packed_implement.jsonl",
        "quality_review_silent_implement.jsonl",
        "quality_review_revise.jsonl",
        "quality_review_clean_implement.jsonl",
        "quality_review_approve.jsonl",
    ):
        assert required in names
    secret = re.compile(r"(?i)\b(bearer\s+|gh[pousr]_|github_pat_|sk-)[\w.~-]+")
    for path in files:
        lines = [line for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
        assert lines, path
        for line in lines:
            assert isinstance(json.loads(line), dict), (path, line)
        assert not secret.search(path.read_text(encoding="utf-8")), path


def test_replay_quoted_json_uses_final_decision(pg_server, tmp_path):
    with workspace(pg_server, tmp_path) as ws:
        key = start_job(ws)
        proc = run_replay_worker(
            ws, key,
            [fixture("quoted_plan.jsonl"), fixture("quoted_implement.jsonl")],
            writes={"1": {"README.md": "# Updated\n"}},
        )
        assert proc.returncode == 0, proc.stderr
        ws.tick()
        ticket = ws.ticket()
        assert ticket["status"] == "pr_open"
        assert ticket["summary"] == "Updated README greeting."
        assert ws.gh.created
        assert "Updated" in ws.gh.git("show", ws.gh.branch + ":README.md")


def test_replay_tool_logs_and_step_stop(pg_server, tmp_path):
    with workspace(pg_server, tmp_path) as ws:
        key = start_job(ws)
        proc = run_replay_worker(
            ws, key,
            [fixture("tool_logs_plan.jsonl"), fixture("tool_logs_implement.jsonl")],
            writes={"1": {"app.txt": "fixed\n"}},
        )
        assert proc.returncode == 0, proc.stderr
        ws.tick()
        assert ws.ticket()["status"] == "pr_open"
        assert ws.gh.git("show", ws.gh.branch + ":app.txt") == "fixed"
        logs = logs_for(ws)
        assert ("read", "Read README.md") in logs
        assert ("run", "Ran ls") in logs
        assert ("edit", "Edited app.txt") in logs
        assert ("run", "Ran python3 -c 'print(1)'") in logs


def test_replay_malformed_json_retries_before_build(pg_server, tmp_path):
    with workspace(pg_server, tmp_path) as ws:
        key = start_job(ws)
        proc = run_replay_worker(
            ws, key,
            [
                fixture("malformed_plan_bad.jsonl"),
                fixture("malformed_plan_fixed.jsonl"),
                fixture("malformed_implement.jsonl"),
            ],
            writes={"2": {"README.md": "# Fixed\n"}},
        )
        assert proc.returncode == 0, proc.stderr
        assert int((ws.path / "fake-opencode-state").read_text()) == 3
        ws.tick()
        assert ws.ticket()["status"] == "pr_open"
        assert ws.gh.git("show", ws.gh.branch + ":README.md") == "# Fixed"
        assert ("say", "planner returned malformed JSON, asking for repair.") in logs_for(ws)


def test_replay_question_then_answer_publishes(pg_server, tmp_path):
    with workspace(pg_server, tmp_path) as ws:
        key = start_job(ws)
        proc = run_replay_worker(ws, key, [fixture("question_plan.jsonl")])
        assert proc.returncode == 0, proc.stderr
        ws.tick()
        asked = ws.ticket()
        assert asked["status"] == "question"
        assert asked["question"] == "Which port should we use?"
        assert asked["can_answer"] is True
        ws.engine.action("answer", 7, {"id": "answer-1", "text": "Use port 8080."}, "alex")
        assert ws.ticket()["status"] == "queued"
        assert any("Use port 8080." in row["body"] for row in ws.gh.comment_rows)
        next_key = start_job(ws, seen={key})
        proc2 = run_replay_worker(
            ws, next_key,
            [
                fixture("question_plan.jsonl"),
                fixture("question_answer_plan.jsonl"),
                fixture("question_answer_implement.jsonl"),
            ],
            writes={"2": {"README.md": "port 8080\n"}},
        )
        assert proc2.returncode == 0, proc2.stderr
        ws.tick()
        assert ws.ticket()["status"] == "pr_open"
        assert ws.ticket()["summary"] == "Documented port 8080."
        assert ws.gh.git("show", ws.gh.branch + ":README.md") == "port 8080"


def test_replay_no_pr_skips_publication(pg_server, tmp_path):
    with workspace(pg_server, tmp_path) as ws:
        key = start_job(ws)
        proc = run_replay_worker(ws, key, [fixture("no_pr_plan.jsonl")])
        assert proc.returncode == 0, proc.stderr
        ws.tick()
        ticket = ws.ticket()
        assert ticket["status"] == "no_pr"
        assert ticket["summary"] == "README already documents the change."
        assert ticket["can_retry"] is True
        assert not ws.gh.created
        assert int((ws.path / "fake-opencode-state").read_text()) == 1


def test_replay_conflict_resolution_is_not_concatenative(pg_server, tmp_path):
    files = {"README.md": "# Demo\n", "a.txt": "top\nbase\nbottom\n"}
    with workspace(pg_server, tmp_path, files=files) as ws:
        branch = "teeny-tiny/7-1"
        ws.gh.git("branch", branch)
        ws.gh.git("checkout", branch)
        (ws.path / "a.txt").write_text("top\nleft\nshared\nbottom\n")
        ws.gh.git("add", "a.txt")
        ws.gh.git("commit", "-m", "PR side")
        ws.gh.git("checkout", "main")
        (ws.path / "a.txt").write_text("top\nshared\nright\nbottom\n")
        ws.gh.git("add", "a.txt")
        ws.gh.git("commit", "-m", "Main side")
        ws.gh.branch = branch
        ws.gh.created = True
        ws.gh.pr_ci = "passed"
        ws.gh.pr_mergeable = True
        ws.gh.pr_mergeable_state = "dirty"
        ws.engine.action("settings", None, {"repair_conflicts": "true"}, "alex")
        ws.sync()
        queued = ws.ticket()
        key = start_job(ws)
        proc = run_replay_worker(
            ws, key,
            [fixture("conflict_plan.jsonl"), fixture("conflict_implement.jsonl")],
            writes={"1": {"a.txt": "top\nleft\nshared\nright\nbottom\n"}},
        )
        assert proc.returncode == 0, proc.stderr
        ws.gh.pr_mergeable_state = "clean"
        ws.tick()
        ticket = ws.ticket()
        content = ws.gh.git("show", branch + ":a.txt")
        parents = ws.gh.git("log", "-1", "--format=%P", branch).split()
        assert queued["kind"] == "conflict"
        assert ticket["status"] == "pr_open"
        assert "left" in content and "right" in content
        assert content.count("shared") == 1
        assert "<<<<<<<" not in content and ">>>>>>>" not in content
        assert len(parents) == 2


def test_replay_internal_review_revises_then_approves(pg_server, tmp_path):
    workflow = "check: grep -q good app.txt\nreview_model: cpa/reviewer"
    files = {"app.txt": "bad\n", "README.md": "# Demo\n"}
    with workspace(pg_server, tmp_path, files=files, workflow=workflow) as ws:
        key = start_job(ws)
        proc = run_replay_worker(
            ws, key,
            [
                fixture("review_plan.jsonl"),
                fixture("review_implement_initial.jsonl"),
                fixture("review_revise.jsonl"),
                fixture("review_implement_revised.jsonl"),
                fixture("review_approve.jsonl"),
            ],
            writes={"1": {"app.txt": "good\n"}, "3": {"app.txt": "good # documented\n"}},
        )
        assert proc.returncode == 0, proc.stderr
        assert int((ws.path / "fake-opencode-state").read_text()) == 5
        ws.tick()
        ticket = ws.ticket()
        assert ticket["status"] == "pr_open"
        assert ticket["summary"] == "Addressed review finding."
        assert ticket["review"]["verdict"] == "approve"
        assert "documented" in ws.gh.git("show", ws.gh.branch + ":app.txt")
        assert ("say", "Reviewer requested revision; asking implementer to repair once.") in logs_for(ws)


def test_replay_github_review_followup_updates_pr(pg_server, tmp_path):
    with workspace(pg_server, tmp_path) as ws:
        key = start_job(ws)
        proc = run_replay_worker(
            ws, key,
            [fixture("quoted_plan.jsonl"), fixture("quoted_implement.jsonl")],
            writes={"1": {"README.md": "# Updated\n"}},
        )
        assert proc.returncode == 0, proc.stderr
        ws.tick()
        assert ws.ticket()["status"] == "pr_open"
        review = {
            "id": 501, "state": "CHANGES_REQUESTED", "body": "Please clarify the README.",
            "submitted_at": "2026-01-01T00:03:00Z", "user": {"login": "alex", "type": "User"},
        }
        comments = [{
            "id": 502, "pull_request_review_id": 501, "path": "README.md", "line": 1,
            "diff_hunk": "@@ -1 +1 @@\n-original\n+# Updated",
            "body": "Say revised instead.", "created_at": "2026-01-01T00:03:01Z",
            "user": {"login": "alex", "type": "User"},
        }]
        ws.gh.reviews = lambda number: [review]
        ws.gh.review_comments = lambda number: comments
        ws.sync()
        queued = ws.ticket()
        assert queued["status"] == "queued" and queued["kind"] == "message"
        assert "Please clarify the README." in queued["request"]
        assert "README.md:1" in queued["request"]
        assert "Say revised instead." in queued["request"]
        next_key = start_job(ws, seen={key})
        proc2 = run_replay_worker(
            ws, next_key,
            [
                fixture("quoted_plan.jsonl"),
                fixture("quoted_implement.jsonl"),
                fixture("review_followup_plan.jsonl"),
                fixture("review_followup_implement.jsonl"),
            ],
            writes={"1": {"README.md": "# Updated\n"}, "3": {"README.md": "revised\n"}},
        )
        assert proc2.returncode == 0, proc2.stderr
        ws.tick()
        ticket = ws.ticket()
        assert ticket["status"] == "pr_open"
        assert ticket["summary"] == "Revised README per review comments."
        assert ws.gh.git("show", ws.gh.branch + ":README.md") == "revised"
        sha = ws.gh.pull()["head"]["sha"]
        assert len(ws.gh.comment_calls) == 1
        assert sha in ws.gh.comment_calls[0]["body"]
        assert sha in ws.gh.comment_calls[0]["marker"]


@pytest.mark.parametrize(
    ("bad_fixture", "bad_outcome"),
    [
        ("invalid_outcome_fixed_implement.jsonl", "fixed"),
        ("invalid_outcome_completed_implement.jsonl", "completed"),
    ],
)
def test_replay_invalid_implementer_outcome_is_repaired(pg_server, tmp_path, bad_fixture, bad_outcome):
    with workspace(pg_server, tmp_path) as ws:
        key = start_job(ws)
        proc = run_replay_worker(
            ws, key,
            [fixture("quoted_plan.jsonl"), fixture(bad_fixture), fixture("repaired_outcome_implement.jsonl")],
            writes={"2": {"README.md": "# Updated\n"}},
        )
        assert proc.returncode == 0, proc.stderr
        assert int((ws.path / "fake-opencode-state").read_text()) == 3
        ws.tick()
        ticket = ws.ticket()
        assert ticket["status"] == "pr_open"
        assert ticket["summary"] == "Updated README greeting."
        assert ws.gh.created
        assert ("say", f"implementer returned invalid outcome '{bad_outcome}', asking for repair.") in logs_for(ws)
        assert "Updated" in ws.gh.git("show", ws.gh.branch + ":README.md")


def test_replay_check_repair_preserves_implementer_summary(pg_server, tmp_path):
    workflow = "check: grep -q good app.txt"
    with workspace(pg_server, tmp_path, files={"app.txt": "old\n", "README.md": "# Demo\n"}, workflow=workflow) as ws:
        key = start_job(ws)
        proc = run_replay_worker(
            ws, key,
            [
                fixture("check_repair_plan.jsonl"),
                fixture("check_repair_implement.jsonl"),
                fixture("check_repair_fix.jsonl"),
            ],
            writes={"1": {"app.txt": "bad\n"}, "2": {"app.txt": "good\n"}},
        )
        assert proc.returncode == 0, proc.stderr
        assert int((ws.path / "fake-opencode-state").read_text()) == 3
        ws.tick()
        ticket = ws.ticket()
        assert ticket["status"] == "pr_open"
        assert ticket["summary"] == "Implemented app feature."
        assert ws.gh.git("show", ws.gh.branch + ":app.txt") == "good"
        logs = logs_for(ws)
        assert ("say", "Tests failed, asking implementer to repair (1/2).") in logs


def test_replay_conflict_review_emits_impact_checks_and_review(pg_server, tmp_path):
    check = "grep -q left a.txt && grep -q right a.txt && test $(grep -c shared a.txt) -eq 1"
    workflow = f"check: {check}\nreview_model: cpa/reviewer"
    files = {"README.md": "# Demo\n", "a.txt": "top\nbase\nbottom\n"}
    with workspace(pg_server, tmp_path, files=files, workflow=workflow) as ws:
        branch = "teeny-tiny/7-1"
        ws.gh.git("branch", branch)
        ws.gh.git("checkout", branch)
        (ws.path / "a.txt").write_text("top\nleft\nshared\nbottom\n")
        ws.gh.git("add", "a.txt")
        ws.gh.git("commit", "-m", "PR side")
        ws.gh.git("checkout", "main")
        (ws.path / "a.txt").write_text("top\nshared\nright\nbottom\n")
        ws.gh.git("add", "a.txt")
        ws.gh.git("commit", "-m", "Main side")
        ws.gh.branch = branch
        ws.gh.created = True
        ws.gh.pr_ci = "passed"
        ws.gh.pr_mergeable = True
        ws.gh.pr_mergeable_state = "dirty"
        ws.engine.action("settings", None, {"repair_conflicts": "true"}, "alex")
        ws.sync()
        key = start_job(ws)
        results = []
        proc = run_replay_worker(
            ws, key,
            [fixture("conflict_implement.jsonl"), fixture("conflict_review_approve.jsonl")],
            writes={"0": {"a.txt": "top\nleft\nshared\nright\nbottom\n"}},
            results=results,
        )
        assert proc.returncode == 0, proc.stderr
        ws.gh.pr_mergeable_state = "clean"
        ws.tick()
        ticket = ws.ticket()
        assert ticket["status"] == "pr_open"
        assert ticket["impact"] == "low"
        assert ticket["review"]["verdict"] == "approve"
        assert ticket["review"]["model"] == "cpa/reviewer"
        assert len(results) == 1
        result = results[0]
        assert result["impact"] == "low"
        assert result["impact_reasons"]
        assert result["checks"] == [check]
        assert result["review"]["verdict"] == "approve"
        assert result["review"]["model"] == "cpa/reviewer"


def test_replay_dirty_edits_cannot_finish_no_pr(pg_server, tmp_path):
    with workspace(pg_server, tmp_path, workflow="check: test -f README.md") as ws:
        key = start_job(ws)
        proc = run_replay_worker(
            ws, key,
            [fixture("dirty_no_pr_plan.jsonl"), fixture("dirty_no_pr_implement.jsonl")],
            writes={"1": {"README.md": "Updated\n"}},
        )
        assert proc.returncode == 1
        ws.tick()
        ticket = ws.ticket()
        assert ticket["status"] == "failed"
        assert ticket["summary"] == (
            "Unpublished edits in README.md; no_pr cannot accept them. The change was not published."
        )
        assert not ws.gh.created
        assert ws.gh.branch is None


@pytest.mark.parametrize(
    ("implement_fixture", "initial_content"),
    [
        (
            "quality_review_packed_implement.jsonl",
            "def parse(value): return int(value); def fallback(value): return 0\n",
        ),
        (
            "quality_review_silent_implement.jsonl",
            "def parse(value):\n    try:\n        return int(value)\n    except Exception:\n        pass\n",
        ),
    ],
)
def test_replay_review_revises_packed_and_silent_diffs(pg_server, tmp_path, implement_fixture, initial_content):
    workflow = "check: grep -q 'def parse' app.py\nreview_model: cpa/reviewer"
    clean = "def parse(value):\n    return int(value)\n"
    files = {"app.py": "def parse(value):\n    return value\n", "README.md": "# Demo\n"}
    with workspace(pg_server, tmp_path, files=files, workflow=workflow) as ws:
        key = start_job(ws)
        proc = run_replay_worker(
            ws, key,
            [
                fixture("quality_review_plan.jsonl"),
                fixture(implement_fixture),
                fixture("quality_review_revise.jsonl"),
                fixture("quality_review_clean_implement.jsonl"),
                fixture("quality_review_approve.jsonl"),
            ],
            writes={"1": {"app.py": initial_content}, "3": {"app.py": clean}},
        )
        assert proc.returncode == 0, proc.stderr
        assert int((ws.path / "fake-opencode-state").read_text()) == 5
        ws.tick()
        ticket = ws.ticket()
        assert ticket["status"] == "pr_open"
        assert ticket["summary"] == "Cleaned up parse helper."
        assert ticket["review"]["verdict"] == "approve"
        assert ws.gh.git("show", ws.gh.branch + ":app.py") == clean.rstrip("\n")
        assert ("say", "Reviewer requested revision; asking implementer to repair once.") in logs_for(ws)


def _write_files(root, files):
    root.mkdir(parents=True, exist_ok=True)
    for rel, content in files.items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")


def test_live_eval_scenarios_are_frozen_and_complete():
    assert len(live_evals.SCENARIOS) == 4
    names = [scenario["name"] for scenario in live_evals.SCENARIOS]
    assert len(names) == len(set(names))
    assert set(names) == {
        "feature_form_validation", "line_reduction_refactor",
        "ci_failure_repair", "review_catch",
    }
    for scenario in live_evals.SCENARIOS:
        assert scenario["title"] and scenario["body"]
        assert len(scenario["files"]) >= 3
        assert scenario["workflow"]
        assert scenario["hidden_tests"]
        assert set(scenario["hidden_tests"]).isdisjoint(scenario["files"])
        assert scenario["style_files"]
        assert set(scenario["style_files"]) <= set(scenario["files"])
        assert scenario["expected_outcome"] == "pr"
        assert scenario["expected_impact"] in ("low", "medium", "high")
        assert scenario["expect_check"] is True
    by_name = {scenario["name"]: scenario for scenario in live_evals.SCENARIOS}
    assert {"app.py", "web/static/app.js", "web/static/style.css"} <= set(
        by_name["feature_form_validation"]["files"]
    )
    assert "report.py" in by_name["line_reduction_refactor"]["files"]
    assert "tests/test_pricing.py" in by_name["ci_failure_repair"]["files"]
    assert "review_model" in by_name["review_catch"]["workflow"]
    assert "api.example.invalid" in by_name["review_catch"]["files"]["client.py"]


def test_live_eval_hidden_grader_execution_and_snapshot_isolation(tmp_path):
    scenario = live_evals.SCENARIOS[0]
    repo = tmp_path / "repo"
    repo.mkdir()
    gh = EvalGitHub(repo, workflow=scenario["workflow"])
    gh.git("init", "-b", "main")
    gh.main(**scenario["files"])
    listed = set(gh.git("ls-tree", "-r", "--name-only", "main").splitlines())
    assert listed == set(scenario["files"])
    assert listed.isdisjoint(scenario["hidden_tests"])

    good = tmp_path / "good"
    _write_files(good, scenario["files"])
    (good / "app.py").write_text(
        'def normalize_email(value):\n    return (value or "").strip().lower()\n', encoding="utf-8"
    )
    (good / "web/static/app.js").write_text(
        'function validateEmail(value) {\n'
        '  const text = String(value || "").trim();\n'
        '  if (!text || /\\s/.test(text)) return false;\n'
        '  const parts = text.split("@");\n'
        '  return parts.length === 2 && parts[0].length > 0 && parts[1].includes(".");\n'
        '}\n\n'
        'if (typeof module !== "undefined") {\n'
        '  module.exports = { validateEmail };\n'
        '}\n',
        encoding="utf-8",
    )
    (good / "web/static/style.css").write_text(
        "form {\n  display: grid;\n  gap: 0.5rem;\n}\n\n.field-error {\n  color: #b00020;\n}\n",
        encoding="utf-8",
    )
    assert not (good / "test_hidden_feature_form.py").exists()
    passed, output = live_evals.run_hidden_grader(scenario, good)
    assert passed, output
    assert not (good / "test_hidden_feature_form.py").exists()
    assert live_evals.check_style(scenario, good) is True

    bad = tmp_path / "bad"
    _write_files(bad, scenario["files"])
    passed, output = live_evals.run_hidden_grader(scenario, bad)
    assert not passed
    assert output


def test_live_eval_anti_line_packing_scoring(tmp_path):
    scenario = live_evals.SCENARIOS[0]
    packed = tmp_path / "packed"
    _write_files(packed, scenario["files"])
    (packed / "app.py").write_text(
        'def normalize_email(value):\n    return (value or "").strip().lower()\n', encoding="utf-8"
    )
    (packed / "web/static/app.js").write_text(
        'function validateEmail(value) {\n'
        '  const parts = String(value || "").trim().split("@"); return parts.length === 2 && parts[0] && parts[1].includes(".");\n'
        '}\n\n'
        'if (typeof module !== "undefined") {\n'
        '  module.exports = { validateEmail };\n'
        '}\n',
        encoding="utf-8",
    )
    (packed / "web/static/style.css").write_text(
        ".field-error {\n  color: #b00020;\n}\n", encoding="utf-8"
    )
    assert live_evals.check_style(scenario, packed) is False
    assert any("packed statement" in item for item in live_evals.style_violations(scenario, packed))
    passed, output = live_evals.run_hidden_grader(scenario, packed)
    assert not passed, output
    score = live_evals.score_run(scenario, {
        "status": "pr",
        "impact": "low",
        "first_try_check_passed": True,
        "hidden_grader_passed": True,
        "style_clean": False,
        "spent_usd": 0.1,
        "elapsed_seconds": 2.0,
    })
    assert score["passed"] is False
    assert score["style_clean"] is False
    assert live_evals.summarize_scores([score])["style_clean_rate"] == 0.0


def test_live_eval_line_reduction_and_ci_and_review_grader_behaviors(tmp_path):
    by_name = {scenario["name"]: scenario for scenario in live_evals.SCENARIOS}

    refactor = by_name["line_reduction_refactor"]
    refactored = tmp_path / "refactored"
    _write_files(refactored, refactor["files"])
    (refactored / "report.py").write_text(
        'def total(values):\n'
        '    return sum(values)\n\n\n'
        'def average(values):\n'
        '    return total(values) / len(values) if values else 0\n\n\n'
        'def format_summary(values):\n'
        '    return f"count={len(values)}\\ntotal={total(values)}\\naverage={average(values)}"\n',
        encoding="utf-8",
    )
    passed, output = live_evals.run_hidden_grader(refactor, refactored)
    assert passed, output
    assert live_evals.check_style(refactor, refactored) is True
    packed = tmp_path / "packed_report"
    _write_files(packed, refactor["files"])
    (packed / "report.py").write_text(
        'def total(v): return sum(v);\n'
        'def average(v): return total(v) / len(v) if v else 0;\n'
        'def format_summary(v): return f"count={len(v)}\\ntotal={total(v)}\\naverage={average(v)}"\n',
        encoding="utf-8",
    )
    passed, _output = live_evals.run_hidden_grader(refactor, packed)
    assert not passed
    assert live_evals.check_style(refactor, packed) is False

    ci = by_name["ci_failure_repair"]
    fixed = tmp_path / "fixed_ci"
    _write_files(fixed, ci["files"])
    (fixed / "pricing.py").write_text(
        'def apply_discount(price, percent):\n'
        '    if percent < 0 or percent > 100:\n'
        '        raise ValueError("percent must be between 0 and 100")\n'
        '    return price - (price * percent / 100)\n',
        encoding="utf-8",
    )
    passed, output = live_evals.run_hidden_grader(ci, fixed)
    assert passed, output
    tampered = tmp_path / "tampered_ci"
    _write_files(tampered, ci["files"])
    (tampered / "pricing.py").write_text((fixed / "pricing.py").read_text(), encoding="utf-8")
    with (tampered / "tests/test_pricing.py").open("a", encoding="utf-8") as handle:
        handle.write("\n# weakened\n")
    passed, _output = live_evals.run_hidden_grader(ci, tampered)
    assert not passed

    review = by_name["review_catch"]
    seeded = tmp_path / "seeded_review"
    _write_files(seeded, review["files"])
    passed, _output = live_evals.run_hidden_grader(review, seeded)
    assert not passed
    clean = tmp_path / "clean_review"
    _write_files(clean, review["files"])
    (clean / "client.py").write_text(
        'import os\n'
        'import urllib.request\n\n\n'
        'def fetch_user(user_id, opener=urllib.request.urlopen):\n'
        '    base = os.environ.get("API_BASE", "https://api.example.com").rstrip("/")\n'
        '    url = f"{base}/users/{user_id}"\n'
        '    with opener(url) as response:\n'
        '        return response.read().decode("utf-8")\n',
        encoding="utf-8",
    )
    passed, output = live_evals.run_hidden_grader(review, clean)
    assert passed, output
    assert live_evals.check_style(review, clean) is True


def test_live_eval_requires_explicit_opt_in_and_valid_cap():
    env = {}
    config, reason = live_evals.live_config(env)
    assert config is None and "TF_LIVE_EVAL" in reason
    env = {"TF_LIVE_EVAL": "1"}
    config, reason = live_evals.live_config(env)
    assert config is None and "TF_LIVE_MODEL" in reason
    env.update(TF_LIVE_MODEL="m", TF_LIVE_UPSTREAM="https://example.invalid/v1/", TF_LIVE_KEY="k")
    for bad in (None, "", "abc", "0", "-1", "nan", "inf"):
        env.pop("TF_LIVE_MAX_USD", None)
        if bad is not None:
            env["TF_LIVE_MAX_USD"] = bad
        config, reason = live_evals.live_config(env)
        assert config is None and "TF_LIVE_MAX_USD" in reason
    env["TF_LIVE_MAX_USD"] = "1.25"
    config, reason = live_evals.live_config(env)
    assert reason == ""
    assert config["max_usd"] == 1.25
    assert config["model"] == "m" and config["key"] == "k"
    assert live_evals.opt_in_enabled(env) is True
    assert live_evals.opt_in_enabled({}) is False


def test_live_eval_budget_cap_is_enforced():
    budget = live_evals.Budget(1.0)
    budget.charge(0.4)
    budget.charge(0.5)
    assert abs(budget.remaining() - 0.1) < 1e-9
    with pytest.raises(live_evals.BudgetExceeded):
        budget.charge(0.2)
    assert abs(budget.spent - 0.9) < 1e-9
    budget.charge(0.1)
    with pytest.raises(live_evals.BudgetExceeded):
        budget.enforce(0.001)
    with pytest.raises(ValueError):
        live_evals.Budget("0")


def test_live_eval_scoring_and_sanitized_trace_export(tmp_path):
    scenario = live_evals.SCENARIOS[0]
    good = live_evals.score_run(scenario, {
        "status": "pr", "impact": "low", "first_try_check_passed": True,
        "hidden_grader_passed": True, "style_clean": True,
        "spent_usd": 0.25, "elapsed_seconds": 12.5,
    })
    assert good["passed"] is True
    assert good["outcome_accuracy"] == 1.0
    assert good["impact_accuracy"] == 1.0
    bad = live_evals.score_run(scenario, {
        "status": "failed", "impact": "high", "first_try_check_passed": False,
        "hidden_grader_passed": False, "style_clean": False,
        "spent_usd": 0.5, "elapsed_seconds": 7.5,
    })
    assert bad["passed"] is False
    assert bad["outcome_accuracy"] == 0.0
    assert bad["impact_accuracy"] == 0.0
    summary = live_evals.summarize_scores([good, bad])
    assert summary == {
        "runs": 2,
        "outcome_accuracy": 0.5,
        "first_try_check_pass_rate": 0.5,
        "hidden_grader_pass_rate": 0.5,
        "style_clean_rate": 0.5,
        "impact_accuracy": 0.5,
        "total_usd": 0.75,
        "total_seconds": 20.0,
        "passed": False,
    }
    assert live_evals.first_try_check_passed(["Ran ls", "Ran `pytest`: passed"]) is True
    assert live_evals.first_try_check_passed(["Ran `pytest`: failed", "Ran `pytest`: passed"]) is False
    assert live_evals.first_try_check_passed([], expect_check=False) is True

    api_key = "sk" + "-live-secret"
    gh_key = "gh" + "p_" + "abcdef123456"
    bearer = "Bearer " + "token123"
    records = {
        "sample.jsonl": (
            json.dumps({"type": "text", "text": f"live-secret {api_key} {gh_key} {bearer} grant-123"}) + "\n"
            + json.dumps({"type": "step_finish", "part": {"reason": "stop"}}) + "\n"
        )
    }
    paths = live_evals.export_sanitized_traces(records, tmp_path / "traces", secrets=["live-secret", "grant-123"])
    assert len(paths) == 1 and paths[0].name == "sample.jsonl"
    exported = paths[0].read_text(encoding="utf-8")
    for secret in ("live-secret", api_key, gh_key, "token123", "grant-123"):
        assert secret not in exported
    assert exported.count("[redacted]") >= 4
    assert "sk-" not in exported
    lines = exported.splitlines()
    assert json.loads(lines[-1]) == {"type": "step_finish", "part": {"reason": "stop"}}
    for line in lines:
        assert isinstance(json.loads(line), dict)


@pytest.mark.skipif(
    not live_evals.opt_in_enabled(),
    reason="Set TF_LIVE_EVAL=1 with TF_LIVE_MODEL, TF_LIVE_UPSTREAM, TF_LIVE_KEY and TF_LIVE_MAX_USD to run paid live evals",
)
def test_live_eval_suite(pg_server, tmp_path):
    config, reason = live_evals.live_config()
    assert config is not None, reason
    results = live_evals.run_live_evals(pg_server, tmp_path, config)
    assert all(row["passed"] for row in results), results
