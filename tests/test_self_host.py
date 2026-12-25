"""Offline integration: drive a disposable candidate factory through a browser.

Run with ``python3 -m pytest -q tests/test_self_host.py`` from a clean source
snapshot (no .git required). The standard worker plus the optional self-test
image provide Python 3.12, pinned dependencies and Playwright Chromium.
"""
from __future__ import annotations

import os
import sys

if os.environ.get("TF_SELF_HOST_ACTIVE"):
    raise RuntimeError(
        "Refusing nested Tiny Factory self-host test: a child check cannot start another factory or worker."
    )

import json
import shlex
import shutil
import signal
import socket
import subprocess
import time
import uuid
from contextlib import contextmanager
from pathlib import Path
from urllib.parse import parse_qs, urlsplit, urlunsplit

import pgserver
import psycopg
import pytest
import yaml
from playwright.sync_api import expect, sync_playwright
from psycopg.rows import dict_row

from self_host_launcher import ROOT, SubreaperSupervisor
from support import issue, login

JOURNEY_TIMEOUT_S = 150
CLEANUP_BUDGET_S = 15
CHECK_TIMEOUT_MS = 30000
MAX_JOURNEY_S = JOURNEY_TIMEOUT_S + CLEANUP_BUDGET_S
FORBIDDEN_CHILD_ENV = {
    "TF_MODEL_KEY",
    "TF_MODEL_UPSTREAM",
    "TF_WORKER_SECRET",
    "TF_DATABASE_URL",
    "KUBERNETES_SERVICE_HOST",
    "KUBERNETES_SERVICE_PORT",
    "FACTORY_SERVICE_HOST",
    "FACTORY_SERVICE_PORT",
    "FACTORY_PORT",
    "FACTORY_PORT_8080_TCP",
}


def git(repo: Path, *args: str) -> str:
    home = repo.parent / "git-home"
    home.mkdir(parents=True, exist_ok=True)
    return subprocess.check_output(
        [
            "git",
            "-c", "user.name=Fixture",
            "-c", "user.email=fixture@example.test",
            "-c", "core.hooksPath=/dev/null",
            *args,
        ],
        cwd=repo,
        env={"PATH": "/usr/bin:/bin", "HOME": str(home), "GIT_CONFIG_NOSYSTEM": "1"},
        timeout=30,
    ).decode().strip()


def init_fixture_repo(path: Path, *, check_command: str, files: dict[str, str],
                      check_timeout_ms: int = CHECK_TIMEOUT_MS) -> str:
    path.mkdir(parents=True)
    (path / "README.md").write_text("# Fixture\n", encoding="utf-8")
    for rel, content in files.items():
        dest = path / rel
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(content, encoding="utf-8")
    timeout_s = max(1, (check_timeout_ms + 999) // 1000)
    (path / "tiny-factory.yaml").write_text(
        yaml.safe_dump({"check": check_command, "check_timeout": f"{timeout_s}s"}, sort_keys=True),
        encoding="utf-8",
    )
    git(path, "init", "-b", "main")
    git(path, "add", "--all")
    git(path, "commit", "-m", "Fixture base")
    return git(path, "rev-parse", "main")


def port_open(port: int) -> bool:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.settimeout(0.2)
        return sock.connect_ex(("127.0.0.1", port)) == 0


def proc_stat(pid: int):
    try:
        raw = Path(f"/proc/{pid}/stat").read_text()
    except OSError:
        return None
    end = raw.rfind(")")
    if end < 0:
        return None
    fields = raw[end + 2:].split()
    if len(fields) < 4:
        return None
    return dict(state=fields[0], ppid=int(fields[1]), pgrp=int(fields[2]), session=int(fields[3]))


class SelfHostSession:
    def __init__(self, tmp_path: Path, *, case: str, check_command: str, files: dict[str, str],
                 timeout_ms: int = CHECK_TIMEOUT_MS):
        self.workspace = tmp_path / f"self-host-{case}"
        self.case = case
        self.check_command = check_command
        self.files = files
        self.timeout_ms = timeout_ms
        self.marker = uuid.uuid4().hex
        self.started_at = time.monotonic()
        self.report = {}
        self._pg = None
        self.pg = None
        self.db = None
        self.pg_port = None

    @property
    def repo(self) -> Path:
        return self.workspace / "repo"

    @property
    def origin(self) -> str:
        return f"http://127.0.0.1:{self.web_port}"

    def __enter__(self):
        self.workspace.mkdir(parents=True)
        self.secrets = self.workspace / "secrets"
        self.secrets.mkdir()
        (self.secrets / "admin-login").write_text("alex:sample\n", encoding="utf-8")
        self.main_sha = init_fixture_repo(self.repo, check_command=self.check_command, files=self.files,
                                          check_timeout_ms=self.timeout_ms)
        self.issue_row = issue(
            title="Self-host fixture",
            body="Add the scripted note to the README.",
            html_url="https://fixture.test/issues/7",
        )
        try:
            self._start()
        except Exception:
            self._cleanup()
            raise
        return self

    def _start(self):
        for name in ("factory-home", "factory-tmp", "worker-root", "logs", "browser-home", "browser-tmp"):
            (self.workspace / name).mkdir(parents=True, exist_ok=True)
        self.pg_dir = self.workspace / "postgres"
        self._pg = pgserver.get_server(self.pg_dir, cleanup_mode="delete")
        self.pg = self._pg.__enter__()
        self.pg_uri = self.pg.get_uri()
        parsed = urlsplit(self.pg_uri)
        self.pg_port = parsed.port
        if self.pg_port is None:
            query_port = parse_qs(parsed.query).get("port", [])
            self.pg_port = int(query_port[0]) if query_port else None
        database = "self_host_" + uuid.uuid4().hex[:12]
        with psycopg.connect(self.pg_uri, autocommit=True) as admin:
            admin.execute(f'CREATE DATABASE "{database}"')
        parts = urlsplit(self.pg_uri)
        self.database_url = urlunsplit(parts._replace(path="/" + database))
        self.db = psycopg.connect(self.database_url, row_factory=dict_row, autocommit=True)

        config_path = self.workspace / "factory-config.json"
        ready_path = self.workspace / "factory-ready.json"
        config = dict(
            database_url=self.database_url,
            repo_path=str(self.repo),
            github_state_path=str(self.workspace / "github-state.json"),
            cluster_state_path=str(self.workspace / "cluster-state.json"),
            issues=[self.issue_row],
            allowed_logins="alex",
            secrets_dir=str(self.secrets),
            worker_script=str(ROOT / "factory" / "worker.py"),
            worker_root=str(self.workspace / "worker-root"),
            worker_test_timeout_ms=self.timeout_ms,
            worker_guard_env={"TF_SELF_HOST_ACTIVE": "1"},
            run_marker=self.marker,
        )
        config_path.write_text(json.dumps(config, sort_keys=True), encoding="utf-8")

        self.supervisor = SubreaperSupervisor(
            marker=self.marker,
            deadline_s=JOURNEY_TIMEOUT_S,
            cleanup_budget_s=CLEANUP_BUDGET_S,
            report_path=self.workspace / "supervisor-report.json",
        )
        self._old_alarm = signal.getsignal(signal.SIGALRM)
        self._alarm_active = True

        def journey_timeout(_signum, _frame):
            raise TimeoutError(f"self-host journey exceeded {JOURNEY_TIMEOUT_S}s")

        signal.signal(signal.SIGALRM, journey_timeout)
        signal.setitimer(signal.ITIMER_REAL, JOURNEY_TIMEOUT_S)
        python_bin = str(Path(sys.executable).parent)
        factory_env = {
            "PATH": os.pathsep.join(dict.fromkeys([python_bin, "/usr/local/bin", "/usr/bin", "/bin"])),
            "HOME": str(self.workspace / "factory-home"),
            "TMPDIR": str(self.workspace / "factory-tmp"),
            "LANG": "C.UTF-8",
            "PYTHONDONTWRITEBYTECODE": "1",
            "TF_SELF_HOST_RUN": self.marker,
        }
        self.factory_env_keys = sorted(factory_env)
        self.factory_log = self.workspace / "logs" / "factory.log"
        with open(self.factory_log, "ab") as log:
            self.factory = self.supervisor.launch(
                [
                    sys.executable,
                    "-B",
                    str(Path(__file__).with_name("self_host_launcher.py")),
                    "factory",
                    str(config_path),
                    str(ready_path),
                ],
                env=factory_env,
                cwd=ROOT,
                stdout=log,
            )
        deadline = min(time.monotonic() + 30, self.supervisor.deadline)
        while time.monotonic() < deadline:
            if ready_path.exists():
                break
            if self.factory.poll() is not None:
                raise RuntimeError(
                    "factory exited before ready:\n" + self.factory_log.read_text(encoding="utf-8")[-4000:]
                )
            time.sleep(0.05)
        else:
            raise TimeoutError("disposable factory did not become ready")
        ready = json.loads(ready_path.read_text(encoding="utf-8"))
        self.web_port = int(ready["web_port"])
        self.gate_port = int(ready["gate_port"])
        self.origin_value = ready["origin"]

    def ticket(self) -> dict:
        row = self.db.execute("SELECT data FROM inbox WHERE number=7").fetchone()
        return row["data"] if row else {}

    def wait_ticket(self, predicate, timeout_s: float = 20):
        deadline = min(time.monotonic() + timeout_s, self.supervisor.deadline)
        last = {}
        while time.monotonic() < deadline:
            self.supervisor.check_deadline()
            last = self.ticket()
            if last and predicate(last):
                return last
            if self.factory.poll() is not None:
                raise RuntimeError(
                    "factory exited while waiting:\n" + self.factory_log.read_text(encoding="utf-8")[-4000:]
                )
            time.sleep(0.05)
        raise AssertionError(f"ticket did not reach expected state: {last}")

    def cluster_state(self) -> dict:
        path = self.workspace / "cluster-state.json"
        return json.loads(path.read_text(encoding="utf-8")) if path.exists() else {"launches": []}

    def github_state(self) -> dict:
        path = self.workspace / "github-state.json"
        return json.loads(path.read_text(encoding="utf-8")) if path.exists() else {}

    def launch(self) -> dict:
        launches = self.cluster_state()["launches"]
        assert len(launches) == 1, f"expected exactly one worker launch, got {launches}"
        return launches[0]

    def work_dir(self) -> Path:
        return Path(self.launch()["work_dir"])

    def wait_check_started(self, timeout_s: float = 20):
        deadline = min(time.monotonic() + timeout_s, self.supervisor.deadline)
        while time.monotonic() < deadline:
            self.supervisor.check_deadline()
            launches = self.cluster_state()["launches"]
            if launches:
                marker = Path(launches[0]["work_dir"]) / "check.started"
                if marker.exists():
                    return
            if self.factory.poll() is not None:
                raise RuntimeError("factory exited before the child check started")
            time.sleep(0.05)
        raise AssertionError("child check never started")

    def release_check(self):
        (self.work_dir() / "check.release").write_text("release\n", encoding="utf-8")

    def browser_env(self) -> dict:
        home = self.workspace / "browser-home"
        tmp = self.workspace / "browser-tmp"
        env = {
            "PATH": os.pathsep.join(["/usr/local/bin", "/usr/bin", "/bin"]),
            "HOME": str(home),
            "TMPDIR": str(tmp),
            "XDG_CONFIG_HOME": str(home / ".config"),
            "XDG_CACHE_HOME": str(home / ".cache"),
            "XDG_RUNTIME_DIR": str(tmp / "runtime"),
            "LANG": "C.UTF-8",
        }
        (home / ".config").mkdir(parents=True, exist_ok=True)
        (home / ".cache").mkdir(parents=True, exist_ok=True)
        (tmp / "runtime").mkdir(parents=True, exist_ok=True, mode=0o700)
        for key in ("PLAYWRIGHT_BROWSERS_PATH", "FONTCONFIG_PATH"):
            if os.environ.get(key):
                env[key] = os.environ[key]
        return env

    def _cleanup(self):
        started = time.monotonic()
        if getattr(self, "_alarm_active", False):
            signal.setitimer(signal.ITIMER_REAL, 0)
            signal.signal(signal.SIGALRM, self._old_alarm)
            self._alarm_active = False
        report = {}
        try:
            if getattr(self, "supervisor", None):
                report["process"] = self.supervisor.cleanup()
        except Exception as exc:
            report["process_error"] = repr(exc)
        if hasattr(self, "web_port"):
            report["web_port_closed"] = not port_open(self.web_port)
        if hasattr(self, "gate_port"):
            report["gate_port_closed"] = not port_open(self.gate_port)
        if self.db is not None:
            try:
                self.db.close()
            except Exception:
                pass
            self.db = None
        if self._pg is not None:
            try:
                self._pg.__exit__(None, None, None)
            except Exception as exc:
                report["database_error"] = repr(exc)
            self._pg = None
        if self.pg_port is not None:
            report["database_stopped"] = not port_open(self.pg_port)
        else:
            try:
                psycopg.connect(self.database_url, connect_timeout=1).close()
                report["database_stopped"] = False
            except Exception:
                report["database_stopped"] = True
        try:
            if self.workspace.exists():
                shutil.rmtree(self.workspace)
        except Exception as exc:
            report["cleanup_error"] = repr(exc)
        report["workspace_removed"] = not self.workspace.exists()
        report["postgres_dir_removed"] = not getattr(self, "pg_dir", self.workspace).exists()
        report["cleanup_seconds"] = round(time.monotonic() - started, 3)
        report["total_seconds"] = round(time.monotonic() - self.started_at, 3)
        self.report = report

    def __exit__(self, exc_type, exc, tb):
        self._cleanup()
        if exc_type is None and "cleanup_error" in self.report:
            raise RuntimeError(self.report["cleanup_error"])
        return False


@contextmanager
def browser_page(session: SelfHostSession):
    errors = []
    session.supervisor.check_deadline()
    with sync_playwright() as pw:
        browser = pw.chromium.launch(env=session.browser_env(), timeout=session.supervisor.timeout_ms())
        try:
            page = login(browser, session.origin, "alex", 1280, errors)
            page.set_default_timeout(session.supervisor.timeout_ms())
            yield page, errors
        finally:
            browser.close()


def assert_clean_environment(session: SelfHostSession, launch: dict):
    assert Path(launch["command"][-1]).resolve() == (ROOT / "factory" / "worker.py").resolve()
    assert launch["attempt"] == 1
    assert launch["cwd"] == launch["work_dir"]
    assert launch["home"].startswith(str(session.workspace))
    assert Path(launch["home"]).name != "factory-home"
    env_keys = set(launch["env_keys"])
    assert not (env_keys & FORBIDDEN_CHILD_ENV)
    assert {"PATH", "HOME", "TMPDIR", "TF_INTERNAL", "TF_GRANT", "TF_WORK_DIR", "TF_SELF_HOST_RUN"} <= env_keys
    assert env_keys <= {
        "PATH", "HOME", "TMPDIR", "LANG", "PYTHONDONTWRITEBYTECODE", "TF_INTERNAL", "TF_GRANT",
        "TF_WORK_DIR", "TF_AGENT_TEST_TIMEOUT_MS", "TF_LOG_INTERVAL_S", "TF_SELF_HOST_RUN",
        "TF_SELF_HOST_ACTIVE", "OPENCODE_BIN",
    }
    assert not (set(session.factory_env_keys) & FORBIDDEN_CHILD_ENV)
    assert session.factory_env_keys == ["HOME", "LANG", "PATH", "PYTHONDONTWRITEBYTECODE", "TF_SELF_HOST_RUN", "TMPDIR"]


def assert_cleanup(session: SelfHostSession, listened=True):
    report = session.report
    assert "cleanup_error" not in report, report
    process = report["process"]
    assert process["all_gone"] is True, process
    assert not process["remaining"], process
    assert process["deadline_s"] + process["cleanup_budget_s"] == MAX_JOURNEY_S < 600
    assert process["cleanup_seconds"] <= CLEANUP_BUDGET_S + 2, process
    assert report["total_seconds"] < 600, report
    if listened:
        assert report["web_port_closed"], report
        assert report["gate_port_closed"], report
    assert report["database_stopped"], report
    assert report["postgres_dir_removed"], report
    assert report["workspace_removed"], report


def test_self_host_success_from_browser_login_to_local_pr(tmp_path):
    check_command = "python3 -m pytest -q tests/test_fixture_check.py"
    check_test = '''import os
import time
from pathlib import Path


def test_readme_updated():
    work = Path(os.environ["TF_WORK_DIR"])
    (work / "check.started").write_text("started", encoding="utf-8")
    deadline = time.monotonic() + 20
    while not (work / "check.release").exists():
        assert time.monotonic() < deadline, "fixture child check was not released"
        time.sleep(0.05)
    assert "Scripted agent run: ticket #7" in Path("README.md").read_text(encoding="utf-8")
'''
    with SelfHostSession(
        tmp_path,
        case="success",
        check_command=check_command,
        files={"tests/test_fixture_check.py": check_test},
    ) as session:
        with browser_page(session) as (page, errors):
            session.wait_ticket(lambda t: t.get("status") in {"queued", "running", "pr_open"})
            page.goto(session.origin + "/t/7")
            expect(page.locator("#view")).to_contain_text("Self-host fixture")
            session.wait_check_started()

            tracker = page.locator("[data-tracker]")
            expect(tracker).to_be_visible()
            expect(tracker).to_contain_text("Check")
            expect(page.locator(".composer-status-text")).to_contain_text("Working")
            expect(tracker.locator('.tracker-step[data-step="wf_check"]')).to_have_attribute("data-state", "live")

            session.release_check()
            ticket = session.wait_ticket(lambda t: t.get("status") == "pr_open")
            assert ticket["status"] == "pr_open"
            assert f"ran `{check_command}`: passed" in ticket["tested"]
            review = page.request.get(session.origin + "/api/state")
            assert review.ok, review.status
            review_ticket = next(
                row for row in review.json()["tickets"] if row["number"] == 7
            )
            assert review_ticket["status"] == "pr_open"
            assert review_ticket["group"] == "needs"

            page.goto(session.origin + "/t/7")
            expect(page.locator(".composer-status-text")).to_contain_text("CI passed")
            expect(page.locator(".det-meta")).to_contain_text("#9")
            page.get_by_role("tab", name="Tests").click()
            tested = page.locator(".check-list.tested")
            expect(tested).to_be_visible()
            expect(tested).to_contain_text(check_command)
            expect(tested).to_contain_text("passed")
            expect(tested.locator("code")).to_have_text(check_command)
            assert not errors

        launch = session.launch()
        assert_clean_environment(session, launch)
        state = session.github_state()
        assert state["created"] is True
        assert state["merged"] == 0 and state["closed"] == 0
        assert state["merge_calls"] == []
        assert len(state["pulls"]) == 1
        assert state["pulls"][0]["state"] == "open"
        assert state["pulls"][0]["base"]["ref"] == "main"
        branch = state["branch"]
        assert branch.startswith("teeny-tiny/7-")
        assert git(session.repo, "rev-parse", "main") == session.main_sha
        assert git(session.repo, "rev-parse", branch) != session.main_sha
        readme = git(session.repo, "show", f"{branch}:README.md")
        assert readme.count("Scripted agent run: ticket #7") == 1
        assert git(session.repo, "diff", "--name-only", "main", branch).splitlines() == ["README.md"]

    assert_cleanup(session)


def test_self_host_failure_shows_error_and_publishes_no_pr(tmp_path):
    check_command = "echo synthetic child check failure marker >&2; exit 7"
    with SelfHostSession(
        tmp_path,
        case="failure",
        check_command=check_command,
        files={},
    ) as session:
        session.wait_ticket(lambda t: t.get("status") == "failed")
        with browser_page(session) as (page, errors):
            page.goto(session.origin + "/t/7")
            failure = page.locator(".outcome.failure")
            expect(failure).to_be_visible()
            expect(failure).to_contain_text("synthetic child check failure marker")
            expect(page.locator(".merge-btn")).to_have_count(0)
            assert not errors
        ticket = session.ticket()
        assert ticket["status"] == "failed"
        assert "synthetic child check failure marker" in ticket["failure"]
        assert check_command in ticket["failure"]
        launch = session.launch()
        assert_clean_environment(session, launch)
        state = session.github_state()
        assert state.get("created") is False
        assert state.get("pulls", []) == []
        assert git(session.repo, "rev-parse", "main") == session.main_sha
        assert git(session.repo, "for-each-ref", "--format=%(refname:short)", "refs/heads").splitlines() == ["main"]

    assert_cleanup(session)


def test_self_host_timeout_reaps_separate_session_descendant(tmp_path):
    code = (
        "import os, pathlib, subprocess, time; "
        "env = {k: v for k, v in os.environ.items() if k != 'TF_SELF_HOST_RUN'}; "
        "p = subprocess.Popen(['sleep', '60'], start_new_session=True, env=env, "
        "stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); "
        "pathlib.Path(os.environ['TF_WORK_DIR'], 'descendant.pid').write_text(str(p.pid)); "
        "time.sleep(60)"
    )
    check_command = "python3 -c " + shlex.quote(code)
    unrelated = subprocess.Popen(
        [sys.executable, "-c", "import time; time.sleep(120)"],
        env={k: v for k, v in os.environ.items() if k != "TF_SELF_HOST_RUN"},
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    try:
        with SelfHostSession(
            tmp_path,
            case="timeout",
            check_command=check_command,
            files={},
            timeout_ms=3000,
        ) as session:
            ticket = session.wait_ticket(lambda t: t.get("status") == "failed", timeout_s=25)
            assert "timed out" in ticket["failure"].lower()
            descendant_pid_file = session.work_dir() / "descendant.pid"
            deadline = time.monotonic() + 5
            while not descendant_pid_file.exists() and time.monotonic() < deadline:
                time.sleep(0.05)
            descendant_pid = int(descendant_pid_file.read_text(encoding="utf-8").strip())
            stat = proc_stat(descendant_pid)
            assert stat is not None, "separate-session check descendant exited too early"
            assert stat["session"] == descendant_pid and stat["pgrp"] == descendant_pid
            descendant_env = Path(f"/proc/{descendant_pid}/environ").read_bytes().split(b"\0")
            assert f"TF_SELF_HOST_RUN={session.marker}".encode() not in descendant_env
            with browser_page(session) as (page, errors):
                page.goto(session.origin + "/t/7")
                failure = page.locator(".outcome.failure")
                expect(failure).to_be_visible()
                expect(failure).to_contain_text("timed out")
                assert not errors
            launch = session.launch()
            assert_clean_environment(session, launch)
            state = session.github_state()
            assert state.get("created") is False
            assert state.get("pulls", []) == []
            assert git(session.repo, "rev-parse", "main") == session.main_sha
            assert git(session.repo, "for-each-ref", "--format=%(refname:short)", "refs/heads").splitlines() == ["main"]
            self_pid = descendant_pid

        assert_cleanup(session)
        assert self_pid in session.report["process"]["reaped"]
        assert proc_stat(self_pid) is None
        assert proc_stat(unrelated.pid) is not None
    finally:
        if unrelated.poll() is None:
            unrelated.terminate()
            try:
                unrelated.wait(timeout=3)
            except subprocess.TimeoutExpired:
                unrelated.kill()
                unrelated.wait(timeout=3)


def assert_nesting_refusal(tmp_path, *, case: str, check_command: str, files: dict[str, str]):
    with SelfHostSession(
        tmp_path,
        case=case,
        check_command=check_command,
        files=files,
    ) as session:
        ticket = session.wait_ticket(lambda t: t.get("status") == "failed", timeout_s=25)
        assert "Refusing nested Tiny Factory self-host test" in ticket["failure"]
        assert check_command in ticket["failure"]
        with browser_page(session) as (page, errors):
            page.goto(session.origin + "/t/7")
            failure = page.locator(".outcome.failure")
            expect(failure).to_be_visible()
            expect(failure).to_contain_text("Refusing nested Tiny Factory self-host test")
            assert not errors
        launch = session.launch()
        assert_clean_environment(session, launch)
        assert "TF_SELF_HOST_ACTIVE" in launch["env_keys"]
        assert len(session.cluster_state()["launches"]) == 1
        state = session.github_state()
        assert state.get("created") is False
        assert state.get("pulls", []) == []
        assert git(session.repo, "rev-parse", "main") == session.main_sha
        assert git(session.repo, "for-each-ref", "--format=%(refname:short)", "refs/heads").splitlines() == ["main"]

    assert_cleanup(session)


def test_self_host_nesting_refuses_second_factory_or_worker(tmp_path):
    check_command = "python3 -m pytest -q tests/test_self_host.py"
    assert_nesting_refusal(
        tmp_path,
        case="nesting",
        check_command=check_command,
        files={"tests/test_self_host.py": Path(__file__).read_text(encoding="utf-8")},
    )


def test_self_host_direct_launcher_refuses_nesting(tmp_path):
    check_command = "python3 tests/self_host_launcher.py factory c r"
    assert_nesting_refusal(
        tmp_path,
        case="nesting-direct",
        check_command=check_command,
        files={
            "tests/self_host_launcher.py": Path(__file__).with_name("self_host_launcher.py").read_text(
                encoding="utf-8"
            )
        },
    )


def test_self_host_journey_budget_is_below_ten_minutes():
    assert MAX_JOURNEY_S < 600
    assert JOURNEY_TIMEOUT_S > 0 and CLEANUP_BUDGET_S > 0
