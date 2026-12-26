"""Tests for factory/worker.py."""

from __future__ import annotations

import base64
import io
import json
import os
import shlex
import stat
import subprocess
import sys
import tarfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest

from support import write_scripted_opencode

WORKER_PATH = Path(__file__).resolve().parent.parent / "factory" / "worker.py"
GRANT = "secret-grant-token-987654321"


def make_tar_gz(entries: list[tuple[str, bytes | str, str]], meta: dict | None = None) -> bytes:
    """Build a .tar.gz archive. Each entry is (name, content_or_linktarget, kind)."""
    buf = io.BytesIO()
    headers = {"tiny-factory-meta": json.dumps(meta or {})}
    with tarfile.open(fileobj=buf, mode="w:gz", format=tarfile.PAX_FORMAT, pax_headers=headers) as tf:
        for name, data, kind in entries:
            info = tarfile.TarInfo(name=name)
            if kind == "file":
                raw = data.encode("utf-8") if isinstance(data, str) else data
                info.size = len(raw)
                info.mode = 0o644
                tf.addfile(info, io.BytesIO(raw))
            elif kind == "dir":
                info.type = tarfile.DIRTYPE
                info.mode = 0o755
                tf.addfile(info)
            elif kind == "symlink":
                info.type = tarfile.SYMTYPE
                info.linkname = str(data)
                tf.addfile(info)
            elif kind == "hardlink":
                info.type = tarfile.LNKTYPE
                info.linkname = str(data)
                tf.addfile(info)
    return buf.getvalue()


class FakeServer:
    def __init__(self, task: dict, archive: bytes, grant: str = GRANT) -> None:
        self.task = task
        self.archive = archive
        self.grant = grant
        self.logs: list[dict] = []
        self.checkpoints: list[dict] = []
        self.results: list[dict] = []
        self.auth_errors: list[str] = []
        parent = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, _fmt, *_args):
                return

            def _check_auth(self) -> bool:
                if self.headers.get("Authorization") != f"Bearer {parent.grant}":
                    parent.auth_errors.append(f"{self.command} {self.path}")
                    self.send_response(401)
                    self.end_headers()
                    return False
                return True

            def _read_json(self) -> dict:
                n = int(self.headers.get("Content-Length", "0"))
                return json.loads(self.rfile.read(n).decode("utf-8"))

            def do_GET(self):
                if not self._check_auth():
                    return
                if self.path == "/task":
                    data = json.dumps(parent.task).encode("utf-8")
                    self.send_response(200)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(data)))
                    self.end_headers()
                    self.wfile.write(data)
                elif self.path == "/source":
                    self.send_response(200)
                    self.send_header("Content-Type", "application/gzip")
                    self.send_header("Content-Length", str(len(parent.archive)))
                    self.end_headers()
                    self.wfile.write(parent.archive)
                else:
                    self.send_response(404)
                    self.end_headers()

            def do_POST(self):
                if not self._check_auth():
                    return
                payload = self._read_json()
                if self.path == "/log":
                    parent.logs.append(payload)
                elif self.path == "/checkpoint":
                    parent.checkpoints.append(payload)
                elif self.path == "/result":
                    parent.results.append(payload)
                else:
                    self.send_response(404)
                    self.end_headers()
                    return
                resp = b'{"ok":true}'
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(resp)))
                self.end_headers()
                self.wfile.write(resp)

        self.httpd = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.httpd.server_address[1]}"
        self.thread = threading.Thread(target=self.httpd.serve_forever, daemon=True)
        self.thread.start()

    def close(self) -> None:
        self.httpd.shutdown()
        self.httpd.server_close()


def base_task(**overrides) -> dict:
    task = {
        "title": "Fix greeting",
        "body": "Update greeting in repo.",
        "request": "",
        "number": 42,
        "kind": "",
        "steps": [
            {"name": "Plan", "do": "Read repo and plan.", "read_only": True},
            {"name": "Implement", "do": "Apply the plan.", "read_only": False},
            {"name": "Check", "do": "", "read_only": False},
        ],
        "setup": "",
        "check": "",
        "default_model": "cpa/fw-deepseek-v4.1-flash-ultrafast",
        "checkpoint": None,
        "conflict_files": [],
    }
    task.update(overrides)
    return task


def event_line(payload: dict) -> str:
    text = json.dumps(payload)
    return f"printf '%s\\n' {shlex.quote(text)}"


def write_fake_opencode(path: Path, body: str) -> Path:
    path.write_text("#!/bin/sh\n" + body, encoding="utf-8")
    path.chmod(0o755)
    return path


def run_worker(server: FakeServer, tmp_path: Path, extra_env: dict[str, str] | None = None) -> subprocess.CompletedProcess:
    home = tmp_path / "home"
    home.mkdir(parents=True, exist_ok=True)
    env = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": str(home),
        "TF_INTERNAL": server.url,
        "TF_GRANT": server.grant,
        "TF_WORK_DIR": str(tmp_path / "work"),
    }
    if extra_env:
        env.update(extra_env)
    return subprocess.run([sys.executable, str(WORKER_PATH)], env=env, capture_output=True, text=True, timeout=30)


def test_safe_tar_unpack_excludes_unsafe_paths(tmp_path):
    archive = make_tar_gz([
        ("./README.md", "# Demo\n", "file"),
        (".github/ci.yml", "name: ci\n", "file"),
        ("sub/app.py", "print('hi')\n", "file"),
        ("../escape.txt", "evil", "file"),
        ("/etc/evil.txt", "evil", "file"),
        (".git/config", "[core]\n", "file"),
        ("badlink", "/etc/passwd", "symlink"),
        ("badhard", "README.md", "hardlink"),
    ])
    fake = write_scripted_opencode(tmp_path / "fake-opencode")
    srv = FakeServer(base_task(), archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()

    assert proc.returncode == 0, proc.stderr
    assert not srv.auth_errors
    repo = tmp_path / "work" / "repo"
    assert (repo / "README.md").is_file()
    assert (repo / ".github" / "ci.yml").read_text() == "name: ci\n"
    assert (repo / "sub" / "app.py").read_text() == "print('hi')\n"
    assert not (tmp_path / "work" / "escape.txt").exists()
    assert not (repo / ".git").exists()
    assert not (repo / "badlink").exists()
    assert not (repo / "badhard").exists()


def test_fake_opencode_pr_checkpoints_question_no_pr_and_conflict(tmp_path):
    fake = write_scripted_opencode(tmp_path / "fake-opencode")
    archive = make_tar_gz([("README.md", "# Demo\n", "file")])
    srv = FakeServer(base_task(), archive)
    try:
        proc = run_worker(srv, tmp_path / "pr", {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()

    assert proc.returncode == 0, proc.stderr
    assert [c["index"] for c in srv.checkpoints] == [1, 2, 3]
    assert len(srv.results) == 1
    res = srv.results[0]
    assert res["status"] == "pr"
    assert "README.md" in res["files"]
    assert "Scripted agent run: ticket #42" in base64.b64decode(res["files"]["README.md"]).decode()

    for marker, expected in [("scripted: question", "question"), ("scripted: no_pr", "no_pr")]:
        srv2 = FakeServer(base_task(body=marker), archive)
        try:
            proc2 = run_worker(srv2, tmp_path / expected, {"OPENCODE_BIN": str(fake)})
        finally:
            srv2.close()
        assert proc2.returncode == 0
        assert srv2.results[-1]["status"] == expected
        if expected == "question":
            assert srv2.results[-1]["question"]

    conflict_archive = make_tar_gz([
        ("a.txt", "top\n<<<<<<< HEAD\nleft\n=======\nright\n>>>>>>> main\nbottom\n", "file"),
    ])
    srv3 = FakeServer(base_task(kind="conflict", conflict_files=["a.txt"], check="grep -q right a.txt"), conflict_archive)
    try:
        proc3 = run_worker(srv3, tmp_path / "conflict", {"OPENCODE_BIN": str(fake)})
    finally:
        srv3.close()
    assert proc3.returncode == 0
    assert srv3.results[-1]["status"] == "pr"
    resolved = base64.b64decode(srv3.results[-1]["files"]["a.txt"]).decode()
    assert "<<<<<<<" not in resolved and "left" in resolved and "right" in resolved


def test_real_mode_opencode_exclusions_deletions_setup_and_grant_isolation(tmp_path):
    archive = make_tar_gz([
        ("README.md", "# Demo\n", "file"),
        ("old.txt", "delete me\n", "file"),
        ("cfg.txt", "orig\n", "file"),
    ])
    env_dump = tmp_path / "env_dump.txt"
    cfg_dump = tmp_path / "cfg_dump.json"
    state_file = tmp_path / "step_count.txt"
    fake_oc = write_fake_opencode(
        tmp_path / "fake-opencode",
        f"""
printf 'OC_GRANT=%s\\nOC_MODEL_TOKEN=%s\\n' "$TF_GRANT" "$MODEL_TOKEN" >> "{env_dump}"
cp "$HOME/.config/opencode/opencode.json" "{cfg_dump}"
echo "$7" >> "{tmp_path}/models"
n=0
[ -f "{state_file}" ] && n=$(cat "{state_file}")
n=$((n + 1))
echo "$n" > "{state_file}"
if [ "$n" -eq 1 ]; then
  printf '%s\\n' '{{"type":"tool_use","part":{{"type":"tool","tool":"read","state":{{"input":{{"path":"README.md"}}}}}}}}'
  printf '%s\\n' '{{"type":"text","part":{{"type":"text","text":"{{\\"decision\\":\\"build\\",\\"summary\\":\\"plan ready\\",\\"plan\\":\\"- edit files\\",\\"test_command\\":\\"test -f new.txt\\"}}"}}}}'
  printf '%s\\n' '{{"type":"step_finish","part":{{"reason":"stop"}}}}'
else
  printf 'updated\\n' > new.txt
  rm -f old.txt
  mkdir -p __pycache__ .pytest_cache node_modules .venv .git pkg.egg-info
  printf 'x' > __pycache__/a.pyc
  printf 'x' > .pytest_cache/v
  printf 'x' > node_modules/m.js
  printf 'x' > .venv/p
  printf 'x' > .git/HEAD
  printf 'x' > pkg.egg-info/PKG-INFO
  printf 'x' > stray.pyc
  printf 'x' > .coverage
  printf 'x' > .DS_Store
  ln -s /etc/passwd link_secret
  printf '%s\\n' '{{"type":"tool_use","part":{{"type":"tool","tool":"edit","state":{{"input":{{"path":"new.txt"}}}}}}}}'
  printf '%s\\n' '{{"type":"text","part":{{"type":"text","text":"{{\\"outcome\\":\\"pr\\",\\"summary\\":\\"added new.txt\\",\\"tested\\":[\\"unit\\"]}}"}}}}'
  printf '%s\\n' '{{"type":"step_finish","part":{{"reason":"stop"}}}}'
fi
""",
    )
    setup_cmd = f'printf "SETUP_GRANT=%s\\n" "$TF_GRANT" >> "{env_dump}"; printf "setup-only\\n" > setup_tmp.txt; printf "temp\\n" > cfg.txt'
    check_cmd = f'printf "CHECK_GRANT=%s\\n" "$TF_GRANT" >> "{env_dump}"; test -f new.txt'
    task = base_task(setup=setup_cmd, check=check_cmd)
    task["steps"][0]["model"] = "cpa/custom-plan"
    srv = FakeServer(task, archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake_oc)})
    finally:
        srv.close()

    assert proc.returncode == 0, proc.stderr
    assert not srv.auth_errors
    dumped_env = env_dump.read_text()
    assert GRANT not in dumped_env
    assert "SETUP_GRANT=\n" in dumped_env
    assert "CHECK_GRANT=\n" in dumped_env
    assert "OC_GRANT=\n" in dumped_env
    assert "OC_MODEL_TOKEN=\n" in dumped_env

    assert (tmp_path / "models").read_text().splitlines() == [
        "factory/cpa/custom-plan", "factory/cpa/fw-deepseek-v4.1-flash-ultrafast"
    ]
    cfg_text = cfg_dump.read_text()
    assert "thinking" not in cfg_text
    cfg = json.loads(cfg_text)
    assert set(cfg["provider"]) == {"factory"}
    assert cfg["provider"]["factory"]["options"]["baseURL"] == f"{srv.url}/v1"
    assert cfg["provider"]["factory"]["options"]["apiKey"] == GRANT
    assert set(cfg["provider"]["factory"]["models"]) == {"cpa/fw-deepseek-v4.1-flash-ultrafast"}
    assert not (tmp_path / "home" / ".config" / "opencode" / "opencode.json").exists()

    assert [c["index"] for c in srv.checkpoints] == [1, 2, 3]
    res = srv.results[-1]
    assert res["status"] == "pr"
    assert set(res["files"].keys()) == {"new.txt", "old.txt"}
    assert base64.b64decode(res["files"]["new.txt"]) == b"updated\n"
    assert res["files"]["old.txt"] is None
    assert any("ran `" in t for t in res["tested"])
    assert any(l["kind"] == "read" for l in srv.logs)
    assert any(l["kind"] == "edit" for l in srv.logs)


def test_openrouter_model_ids_are_preserved_with_factory_provider(tmp_path):
    from factory.worker import write_opencode_config

    cfg_path = write_opencode_config(
        tmp_path / "home", "http://internal/", GRANT,
        ["openai/gpt-4.1", "cpa/legacy-plan", "anthropic/claude-3.5-sonnet", "cpa/openai/gpt-4.1"],
    )
    cfg = json.loads(cfg_path.read_text())
    assert set(cfg["provider"]) == {"factory"}
    provider = cfg["provider"]["factory"]
    assert provider["name"] == "Factory"
    assert provider["options"]["baseURL"] == "http://internal/v1"
    assert set(provider["models"]) == {
        "openai/gpt-4.1", "cpa/legacy-plan", "anthropic/claude-3.5-sonnet", "cpa/openai/gpt-4.1"
    }
    assert all("thinking" not in entry.get("options", {}) for entry in provider["models"].values())


def test_read_only_step_reverts_mutations_and_symlinks(tmp_path):
    archive = make_tar_gz([("README.md", "# Original\n", "file")])
    fake_oc = write_fake_opencode(
        tmp_path / "fake-opencode",
        """
printf 'corrupted' > README.md
printf 'extra' > extra.txt
ln -s /etc/hosts bad_link
printf '%s\\n' '{"type":"text","part":{"type":"text","text":"{\\"decision\\":\\"no_pr\\",\\"reason\\":\\"already done\\"}"}}'
printf '%s\\n' '{"type":"step_finish","part":{"reason":"stop"}}'
""",
    )
    srv = FakeServer(base_task(), archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake_oc)})
    finally:
        srv.close()

    assert proc.returncode == 0, proc.stderr
    repo = tmp_path / "work" / "repo"
    assert (repo / "README.md").read_text() == "# Original\n"
    assert not (repo / "extra.txt").exists()
    assert not (repo / "bad_link").exists()
    assert srv.results[-1]["status"] == "no_pr"
    assert srv.results[-1]["summary"] == "already done"
    assert any("reverted" in l["text"].lower() for l in srv.logs)


def test_planner_question_stops_immediately(tmp_path):
    archive = make_tar_gz([("README.md", "# Demo\n", "file")])
    calls = tmp_path / "calls.txt"
    fake_oc = write_fake_opencode(
        tmp_path / "fake-opencode",
        f"""
echo 1 >> "{calls}"
printf '%s\\n' '{{"type":"text","part":{{"type":"text","text":"{{\\"decision\\":\\"question\\",\\"summary\\":\\"need clarity\\",\\"question\\":\\"Which port should we use?\\"}}"}}}}'
printf '%s\\n' '{{"type":"step_finish","part":{{"reason":"stop"}}}}'
""",
    )
    srv = FakeServer(base_task(), archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake_oc)})
    finally:
        srv.close()

    assert proc.returncode == 0
    assert len(calls.read_text().splitlines()) == 1
    assert srv.results[-1]["status"] == "question"
    assert srv.results[-1]["question"] == "Which port should we use?"


def test_checkpoint_resume_skips_completed_steps_and_preserves_files(tmp_path):
    archive = make_tar_gz([("README.md", "# Base\n", "file"), ("drop.txt", "bye\n", "file")])
    cp = {
        "index": 2,
        "summary": "Implemented feature",
        "files": {
            "README.md": base64.b64encode(b"# Updated\n").decode("ascii"),
            "drop.txt": None,
        },
    }
    calls = tmp_path / "calls.txt"
    fake_oc = write_fake_opencode(tmp_path / "fake-opencode", f'echo 1 >> "{calls}"\nexit 1\n')
    srv = FakeServer(base_task(checkpoint=cp, check='grep -q Updated README.md && test ! -e drop.txt'), archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake_oc)})
    finally:
        srv.close()

    assert proc.returncode == 0, proc.stderr
    assert not calls.exists()
    assert [c["index"] for c in srv.checkpoints] == [3]
    res = srv.results[-1]
    assert res["status"] == "pr"
    assert base64.b64decode(res["files"]["README.md"]) == b"# Updated\n"
    assert res["files"]["drop.txt"] is None


def test_failed_run_checkpoints_partial_edits_and_resumes(tmp_path):
    archive = make_tar_gz([("app.txt", "base\n", "file")])
    check = "grep -q final app.txt"

    def run_case(mode):
        root = tmp_path / mode
        root.mkdir()
        state = root / "calls.txt"
        prompt_dump = root / "prompt.txt"
        lines = [
            "set -e",
            f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
            'if [ "$n" -eq 1 ]; then',
            event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"decision": "build", "summary": "planned", "plan": "edit app then finish", "test_command": check})}}),
            'elif [ "$n" -eq 2 ]; then',
            "printf 'partial\\n' > app.txt",
        ]
        if mode == "timeout":
            lines.append("sleep 10")
        else:
            lines.append(event_line({"type": "error", "error": {"message": "Spending limit reached."}}))
        lines += [
            "else",
            f'printf "%s\\n" "$8" > "{prompt_dump}"',
            "printf 'final\\n' > app.txt",
            event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "finished partial work"})}}),
            "fi",
            event_line({"type": "step_finish", "part": {"reason": "stop"}}),
        ]
        fake = write_fake_opencode(root / "fake-opencode", "\n".join(lines))
        env = {"OPENCODE_BIN": str(fake)}
        if mode == "timeout":
            env["TF_AGENT_OPENCODE_TIMEOUT_MS"] = "1000"
        srv = FakeServer(base_task(check=check), archive)
        try:
            proc = run_worker(srv, root / "first", env)
        finally:
            srv.close()
        assert proc.returncode == 1
        assert srv.results[-1]["status"] == "failed"
        assert [c["index"] for c in srv.checkpoints] == [1, 1]
        cp = srv.checkpoints[-1]
        assert cp.get("partial") is True
        assert cp["plan"] == "edit app then finish"
        assert cp["test_command"] == check
        assert set(cp["files"]) == {"app.txt"}
        assert base64.b64decode(cp["files"]["app.txt"]) == b"partial\n"

        srv2 = FakeServer(base_task(check="", checkpoint=cp), archive)
        try:
            proc2 = run_worker(srv2, root / "second", {"OPENCODE_BIN": str(fake)})
        finally:
            srv2.close()
        assert proc2.returncode == 0, proc2.stderr
        assert int(state.read_text().strip()) == 3
        result = srv2.results[-1]
        assert result["status"] == "pr"
        assert base64.b64decode(result["files"]["app.txt"]) == b"final\n"
        assert [c["index"] for c in srv2.checkpoints] == [2, 3]
        prompt = prompt_dump.read_text().lower()
        assert "partial edits" in prompt
        assert "restored" in prompt
        assert "continue from them" in prompt
        assert "finish cleanly" in prompt
        assert "already satisfy the plan" in prompt
        assert 'outcome: "pr"' in prompt
        assert '"continue"' in prompt and 'never "no_pr"' in prompt

    for mode in ("timeout", "spend"):
        run_case(mode)


def test_test_failure_triggers_repair_and_passes(tmp_path):
    archive = make_tar_gz([("app.txt", "broken\n", "file")])
    state_file = tmp_path / "calls.txt"
    fake_oc = write_fake_opencode(
        tmp_path / "fake-opencode",
        f"""
n=0
[ -f "{state_file}" ] && n=$(cat "{state_file}")
n=$((n + 1))
echo "$n" > "{state_file}"
if [ "$n" -eq 1 ]; then
  printf '%s\\n' '{{"type":"text","part":{{"type":"text","text":"{{\\"decision\\":\\"build\\",\\"summary\\":\\"plan\\",\\"plan\\":\\"fix\\"}}"}}}}'
elif [ "$n" -eq 2 ]; then
  printf 'still broken\\n' > app.txt
  printf '%s\\n' '{{"type":"text","part":{{"type":"text","text":"{{\\"outcome\\":\\"pr\\",\\"summary\\":\\"first try\\"}}"}}}}'
else
  printf 'fixed\\n' > app.txt
  printf '%s\\n' '{{"type":"text","part":{{"type":"text","text":"{{\\"outcome\\":\\"pr\\",\\"summary\\":\\"repaired\\"}}"}}}}'
fi
printf '%s\\n' '{{"type":"step_finish","part":{{"reason":"stop"}}}}'
""",
    )
    srv = FakeServer(base_task(check="grep -q fixed app.txt"), archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake_oc)})
    finally:
        srv.close()

    assert proc.returncode == 0, proc.stderr
    assert int(state_file.read_text().strip()) == 3
    assert srv.results[-1]["status"] == "pr"
    assert base64.b64decode(srv.results[-1]["files"]["app.txt"]) == b"fixed\n"


def test_opencode_timeout_default_override_and_deadline_cap(tmp_path, monkeypatch):
    from factory import worker

    seen = []

    def fake_run(cmd, cwd, env, timeout_s, client, name, on_line=None):
        seen.append(timeout_s)
        if on_line:
            on_line(json.dumps({"type": "text", "part": {"type": "text", "text": json.dumps({"decision": "build"})}}))
            on_line(json.dumps({"type": "step_finish", "part": {"reason": "stop"}}))
        return 0, "", ""

    monkeypatch.setattr(worker, "run_process", fake_run)
    monkeypatch.delenv("TF_AGENT_OPENCODE_TIMEOUT_MS", raising=False)
    client = type("Client", (), {"grant": "", "log": lambda self, *args: None})()
    worker.call_opencode(client, tmp_path, tmp_path, "m", "p", "planner")
    assert seen[-1] == 1800.0
    monkeypatch.setenv("TF_AGENT_OPENCODE_TIMEOUT_MS", "45000")
    worker.call_opencode(client, tmp_path, tmp_path, "m", "p", "planner")
    assert seen[-1] == 45.0
    monkeypatch.delenv("TF_AGENT_OPENCODE_TIMEOUT_MS", raising=False)
    worker.call_opencode(client, tmp_path, tmp_path, "m", "p", "planner", deadline=time.time() + 3600)
    assert seen[-1] == 1800.0
    worker.call_opencode(client, tmp_path, tmp_path, "m", "p", "planner", deadline=time.time() + 5)
    assert 0 < seen[-1] <= 5


def test_task_timeouts_override_env_and_are_enforced(tmp_path, monkeypatch):
    from factory import worker

    seen = []

    def fake_run(cmd, cwd, env, timeout_s, client, name, on_line=None):
        seen.append(timeout_s)
        if on_line:
            on_line(json.dumps({"type": "text", "part": {"type": "text", "text": json.dumps({"decision": "build"})}}))
            on_line(json.dumps({"type": "step_finish", "part": {"reason": "stop"}}))
        return 0, "", ""

    monkeypatch.setattr(worker, "run_process", fake_run)
    client = type("Client", (), {"grant": "", "log": lambda self, *args: None})()
    worker.call_opencode(client, tmp_path, tmp_path, "m", "p", "planner", timeout_s=12.5)
    assert seen[-1] == 12.5
    archive = make_tar_gz([("README.md", "# Demo\n", "file")])
    srv = FakeServer(base_task(kind="check", check="sleep 5", check_timeout=0.2), archive)
    try:
        proc = run_worker(srv, tmp_path / "check", {"TF_AGENT_TEST_TIMEOUT_MS": "10000"})
    finally:
        srv.close()
    assert proc.returncode == 1
    assert "timed out" in srv.results[-1]["summary"].lower()
    fake_oc = write_fake_opencode(tmp_path / "slow-opencode", "sleep 5\n")
    srv2 = FakeServer(base_task(step_timeout=0.2, deadline=time.time() + 30), archive)
    try:
        proc2 = run_worker(srv2, tmp_path / "step", {"OPENCODE_BIN": str(fake_oc)})
    finally:
        srv2.close()
    assert proc2.returncode == 1
    assert "timed out" in srv2.results[-1]["summary"].lower()


def test_opencode_timeout_is_capped_to_task_deadline(tmp_path):
    archive = make_tar_gz([("README.md", "# Demo\n", "file")])
    fake_oc = write_fake_opencode(tmp_path / "slow-opencode", "sleep 2\n")
    srv = FakeServer(base_task(deadline=time.time() + 0.2), archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake_oc)})
    finally:
        srv.close()
    assert proc.returncode == 1
    assert "timed out" in srv.results[-1]["summary"].lower()


def test_timeout_and_periodic_heartbeat_and_error_redaction(tmp_path):
    archive = make_tar_gz([("README.md", "# Demo\n", "file")])
    srv = FakeServer(base_task(kind="check", check="sleep 10"), archive)
    try:
        proc = run_worker(srv, tmp_path / "timeout", {
            "TF_AGENT_TEST_TIMEOUT_MS": "350",
            "TF_LOG_INTERVAL_S": "0.1",
        })
    finally:
        srv.close()

    assert proc.returncode == 1
    assert srv.results[-1]["status"] == "failed"
    assert "timed out" in srv.results[-1]["summary"].lower()
    assert any("still running" in l["text"].lower() for l in srv.logs)

    srv2 = FakeServer(base_task(kind="check", check=f'echo "leaked {GRANT}"; exit 1'), archive)
    try:
        proc2 = run_worker(srv2, tmp_path / "redact")
    finally:
        srv2.close()
    assert proc2.returncode == 1
    assert srv2.results[-1]["status"] == "failed"
    assert GRANT not in srv2.results[-1]["summary"]
    assert "[redacted]" in srv2.results[-1]["summary"]


def test_malformed_json_repairs_and_opencode_errors_report_failed(tmp_path):
    archive = make_tar_gz([("README.md", "# Demo\n", "file")])
    state_file = tmp_path / "calls.txt"
    fake_oc = write_fake_opencode(
        tmp_path / "fake-opencode",
        f"""
n=0
[ -f "{state_file}" ] && n=$(cat "{state_file}")
n=$((n + 1))
echo "$n" > "{state_file}"
if [ "$n" -eq 1 ]; then
  printf '%s\\n' '{{"type":"text","part":{{"type":"text","text":"not json at all"}}}}'
else
  printf '%s\\n' '{{"type":"text","part":{{"type":"text","text":"{{\\"decision\\":\\"no_pr\\",\\"reason\\":\\"repaired json\\"}}"}}}}'
fi
printf '%s\\n' '{{"type":"step_finish","part":{{"reason":"stop"}}}}'
""",
    )
    srv = FakeServer(base_task(), archive)
    try:
        proc = run_worker(srv, tmp_path / "repair", {"OPENCODE_BIN": str(fake_oc)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    assert srv.results[-1]["status"] == "no_pr"
    assert srv.results[-1]["summary"] == "repaired json"

    bad_oc = write_fake_opencode(
        tmp_path / "bad-opencode",
        'printf \'%s\\n\' \'{"type":"error","error":{"message":"provider auth failed"}}\'\n',
    )
    srv2 = FakeServer(base_task(), archive)
    try:
        proc2 = run_worker(srv2, tmp_path / "err", {"OPENCODE_BIN": str(bad_oc)})
    finally:
        srv2.close()
    assert proc2.returncode == 1
    assert srv2.results[-1]["status"] == "failed"
    assert "provider auth failed" in srv2.results[-1]["summary"]


def test_missing_env_exits_nonzero_and_system_python3_works(tmp_path):
    proc = subprocess.run([sys.executable, str(WORKER_PATH)], env={"PATH": "/usr/bin:/bin"}, capture_output=True, text=True)
    assert proc.returncode == 1

    archive = make_tar_gz([("README.md", "# Demo\n", "file")])
    fake = write_scripted_opencode(tmp_path / "fake-opencode")
    srv = FakeServer(base_task(), archive)
    try:
        home = tmp_path / "sys_home"
        home.mkdir(parents=True, exist_ok=True)
        proc2 = subprocess.run(
            ["/usr/bin/python3", str(WORKER_PATH)],
            env={
                "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
                "HOME": str(home),
                "TF_INTERNAL": srv.url,
                "TF_GRANT": srv.grant,
                "OPENCODE_BIN": str(fake),
            },
            capture_output=True,
            text=True,
            timeout=30,
        )
    finally:
        srv.close()
    assert proc2.returncode == 0, proc2.stderr
    assert srv.results[-1]["status"] == "pr"


def test_writable_steps_hand_off_before_publication(tmp_path):
    task = base_task(check="test -f tests.txt && test -f implementation.txt")
    task["steps"][0] = dict(name="Specify", do="Write failing tests.")
    fake = write_fake_opencode(tmp_path / "fake-opencode", r"""
set -e
if [ ! -f tests.txt ]; then
  echo "$8" | grep -q 'Later: Implement' || exit 1
  touch tests.txt
  printf '%s\n' '{"type":"text","part":{"type":"text","text":"{\"outcome\":\"continue\",\"summary\":\"Red tests ready\"}"}}'
else
  echo "$8" | grep -q 'Red tests ready' || exit 1
  printf '%s\n' "$8" > ../prompt.txt
  touch implementation.txt
  printf '%s\n' '{"type":"text","part":{"type":"text","text":"{\"outcome\":\"pr\",\"summary\":\"Green\"}"}}'
fi
printf '%s\n' '{"type":"step_finish","part":{"reason":"stop"}}'
""")
    srv = FakeServer(task, make_tar_gz([("README.md", "demo", "file")]))
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    assert set(srv.checkpoints[0]["files"]) == {"tests.txt"}
    assert set(srv.results[-1]["files"]) == {"tests.txt", "implementation.txt"}
    assert srv.results[-1]["status"] == "pr"
    prompt = (tmp_path / "work" / "prompt.txt").read_text()
    assert "already satisfy the plan" in prompt
    assert 'outcome: "pr"' in prompt and '"continue"' in prompt and 'never "no_pr"' in prompt



@pytest.mark.parametrize("early", ["no_pr", "question"])
def test_edited_repair_early_outcome_fails_with_unpublished_paths(tmp_path, early):
    archive = make_tar_gz([("app.txt", "base\n", "file")])
    state = tmp_path / "calls.txt"
    prompt_dump = tmp_path / "repair_prompt.txt"
    early_ans = {"outcome": early, "summary": "repair declined"}
    early_ans.update({"question": "which fix?"} if early == "question" else {"reason": "not needed"})
    check = "grep -q fixed app.txt || { echo CHECK_FAILED; exit 1; }"
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"decision": "build", "summary": "planned", "plan": "edit app then repair", "test_command": ""})}}),
        'elif [ "$n" -eq 2 ]; then',
        "printf 'edited\\n' > app.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "implemented edit"})}}),
        "else",
        "printf 'repair\\n' > repair.txt",
        f'printf "%s\\n" "$8" > "{prompt_dump}"',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps(early_ans)}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    srv = FakeServer(base_task(check=check), archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()

    assert proc.returncode == 1
    assert [r["status"] for r in srv.results] == ["failed"]
    summary = srv.results[0]["summary"]
    assert "unpublished" in summary.lower()
    assert "app.txt" in summary and "repair.txt" in summary
    assert "already" not in summary.lower()
    prompt = prompt_dump.read_text()
    assert "edit app then repair" in prompt
    assert "Prior summary: implemented edit" in prompt
    assert check in prompt
    assert "pending changes relative to the base" in prompt
    assert "outcome (pr|question|no_pr)" in prompt


def test_persistently_failing_check_reports_command_and_output_without_publishing(tmp_path):
    archive = make_tar_gz([("app.txt", "base\n", "file")])
    state = tmp_path / "calls.txt"
    check = "grep -q verified app.txt || { echo CHECK_OUTPUT_BROKEN; exit 1; }"
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"decision": "build", "summary": "planned", "plan": "fix app", "test_command": ""})}}),
        'elif [ "$n" -eq 2 ]; then',
        "printf 'broken\\n' > app.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "implemented broken"})}}),
        "else",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "tried again"})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    srv = FakeServer(base_task(check=check), archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()

    assert proc.returncode == 1
    assert int(state.read_text().strip()) == 4
    assert [r["status"] for r in srv.results] == ["failed"]
    summary = srv.results[0]["summary"]
    assert check in summary
    assert "CHECK_OUTPUT_BROKEN" in summary


def test_unchanged_tree_early_outcomes_are_preserved(tmp_path):
    archive = make_tar_gz([("README.md", "# Demo\n", "file")])
    for early in ("no_pr", "question"):
        state = tmp_path / f"calls-{early}.txt"
        ans = {"outcome": early, "summary": f"early {early}"}
        ans.update({"question": "Which option?"} if early == "question" else {"reason": "already done"})
        script = "\n".join([
            "set -e",
            f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
            'if [ "$n" -eq 1 ]; then',
            event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"decision": "build", "summary": "planned", "plan": "no change", "test_command": ""})}}),
            "else",
            event_line({"type": "text", "part": {"type": "text", "text": json.dumps(ans)}}),
            "fi",
            event_line({"type": "step_finish", "part": {"reason": "stop"}}),
        ])
        fake = write_fake_opencode(tmp_path / f"fake-{early}", script)
        srv = FakeServer(base_task(check="test -f must-not-run"), archive)
        try:
            proc = run_worker(srv, tmp_path / early, {"OPENCODE_BIN": str(fake)})
        finally:
            srv.close()
        assert proc.returncode == 0, proc.stderr
        assert srv.results[-1]["status"] == early
        assert srv.results[-1]["files"] == {}
        if early == "question":
            assert srv.results[-1]["question"] == "Which option?"
        else:
            assert srv.results[-1]["summary"] == "already done"


def test_prose_prefixed_planner_command_fails_visibly(tmp_path):
    archive = make_tar_gz([("README.md", "# Demo\n", "file")])
    marker = tmp_path / "should_not_run"
    command = f"Run the tests: touch {marker}"
    script = "\n".join([
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"decision": "build", "summary": "planned", "plan": "fix", "test_command": command})}}),
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    srv = FakeServer(base_task(), archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()

    assert proc.returncode == 1
    assert [r["status"] for r in srv.results] == ["failed"]
    summary = srv.results[0]["summary"]
    assert "test_command" in summary and "shell" in summary
    assert not marker.exists()


@pytest.mark.parametrize("with_metadata", [True, False])
def test_checkpoint_check_metadata_explicit_absent_vs_missing(tmp_path, with_metadata):
    archive = make_tar_gz([("app.txt", "base\n", "file")])
    cp = {
        "index": 2,
        "summary": "implemented",
        "files": {"app.txt": base64.b64encode(b"changed\n").decode("ascii")},
    }
    if with_metadata:
        cp["plan"] = "saved plan"
        cp["test_command"] = ""
    fake = write_fake_opencode(tmp_path / "fake-opencode", "exit 1\n")
    srv = FakeServer(base_task(check="", checkpoint=cp), archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()

    if with_metadata:
        assert proc.returncode == 0, proc.stderr
        assert srv.results[-1]["status"] == "pr"
        assert srv.results[-1]["summary"] == "implemented"
        assert srv.results[-1]["tested"] == []
        assert srv.results[-1]["files"]["app.txt"] == cp["files"]["app.txt"]
    else:
        assert proc.returncode == 1
        assert srv.results[-1]["status"] == "failed"
        summary = srv.results[-1]["summary"]
        assert "missing" in summary.lower() and "check" in summary.lower()


def test_worker_replacement_after_implementation_keeps_both_edits_and_restores_check(tmp_path):
    archive = make_tar_gz([("app.txt", "base\n", "file")])
    state = tmp_path / "calls.txt"
    marker = tmp_path / "check.log"
    prompt_dump = tmp_path / "repair_prompt.txt"
    check = f'echo check >> "{marker}" && grep -q fixed app.txt && test -f impl.txt && test -f repair.txt'
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"decision": "build", "summary": "planned", "plan": "keep implement edit and repair", "test_command": check})}}),
        'elif [ "$n" -eq 2 ]; then',
        "printf 'broken\\n' > app.txt",
        "printf 'implemented\\n' > impl.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "Implemented first edit"})}}),
        'elif [ "$n" -eq 3 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "no_pr", "reason": "premature decline"})}}),
        "else",
        "printf 'fixed\\n' > app.txt",
        "printf 'repaired\\n' > repair.txt",
        f'printf "%s\\n" "$8" > "{prompt_dump}"',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "Repaired after replacement"})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    srv1 = FakeServer(base_task(check=""), archive)
    try:
        proc1 = run_worker(srv1, tmp_path / "first", {"OPENCODE_BIN": str(fake)})
    finally:
        srv1.close()
    assert proc1.returncode == 1
    assert all(r["status"] != "pr" for r in srv1.results)
    cp = srv1.checkpoints[-1]
    assert cp["index"] == 2
    assert cp["plan"] == "keep implement edit and repair"
    assert cp["test_command"] == check
    assert set(cp["files"]) == {"app.txt", "impl.txt"}
    assert int(state.read_text().strip()) == 3

    srv2 = FakeServer(base_task(check="", checkpoint=cp), archive)
    try:
        proc2 = run_worker(srv2, tmp_path / "second", {"OPENCODE_BIN": str(fake)})
    finally:
        srv2.close()
    assert proc2.returncode == 0, proc2.stderr
    assert int(state.read_text().strip()) == 4
    assert [r["status"] for r in srv2.results] == ["pr"]
    result = srv2.results[0]
    assert set(result["files"]) == {"app.txt", "impl.txt", "repair.txt"}
    assert base64.b64decode(result["files"]["app.txt"]) == b"fixed\n"
    assert base64.b64decode(result["files"]["impl.txt"]) == b"implemented\n"
    assert base64.b64decode(result["files"]["repair.txt"]) == b"repaired\n"
    assert any(check in item and "passed" in item for item in result["tested"])
    assert len(marker.read_text().splitlines()) == 3
    assert any(c["index"] == 3 and c["test_command"] == check for c in srv2.checkpoints)
    prompt = prompt_dump.read_text()
    assert "keep implement edit and repair" in prompt
    assert "Prior summary: Implemented first edit" in prompt
    assert check in prompt
    assert "outcome (pr|question|no_pr)" in prompt


def test_model_reported_tests_are_marked_unverified(tmp_path):
    archive = make_tar_gz([("README.md", "# Demo\n", "file")])
    state = tmp_path / "calls.txt"
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "decision": "build", "summary": "planned", "plan": "add new.txt",
            "test_command": "test -f new.txt"})}}),
        "else",
        "printf 'new\\n' > new.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "outcome": "pr", "summary": "added new.txt",
            "tested": ["ran `test -f new.txt`: passed", "unit"]})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    srv = FakeServer(base_task(), archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()

    assert proc.returncode == 0, proc.stderr
    result = srv.results[-1]
    assert result["status"] == "pr"
    assert result["tested"].count("ran `test -f new.txt`: passed") == 1
    assert "model-reported (unverified): ran `test -f new.txt`: passed" in result["tested"]
    assert "model-reported (unverified): unit" in result["tested"]


def test_extract_json_prefers_control_object_and_requires_key():
    from factory.worker import _check_early, extract_json

    text = '{"port": 8080} then {"decision": "question", "question": "Use A or B?"}'
    assert extract_json(text, "decision") == {"decision": "question", "question": "Use A or B?"}
    assert extract_json('{"decision": "build"} {"note": 1}', "decision") == {"decision": "build"}
    assert extract_json('{"a": 1} {"b": 2}', "decision") == {"b": 2}
    assert extract_json('{"a": 1} {"b": 2}') == {"b": 2}
    with pytest.raises(RuntimeError, match="missing decision"):
        _check_early({}, "decision", "build", "planner")
    with pytest.raises(RuntimeError, match="missing outcome"):
        _check_early({"outcome": "  "}, "outcome", "pr", "implementer")


def test_worker_json_selects_control_object_and_repairs_missing_key(tmp_path):
    archive = make_tar_gz([("README.md", "# Demo\n", "file")])
    question_text = 'Quoted {"port": 8080} then final ' + json.dumps(
        {"decision": "question", "summary": "need choice", "question": "Use A or B?"}
    )
    fake = write_fake_opencode(tmp_path / "fake-opencode", "\n".join([
        event_line({"type": "text", "part": {"type": "text", "text": question_text}}),
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ]))
    srv = FakeServer(base_task(), archive)
    try:
        proc = run_worker(srv, tmp_path / "question", {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    assert srv.results[-1]["status"] == "question"
    assert srv.results[-1]["question"] == "Use A or B?"

    state = tmp_path / "repair_calls.txt"
    repair = write_fake_opencode(tmp_path / "repair-opencode", "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"summary": "missing decision"})}}),
        "else",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"decision": "no_pr", "reason": "repaired missing key"})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ]))
    srv2 = FakeServer(base_task(), archive)
    try:
        proc2 = run_worker(srv2, tmp_path / "repair", {"OPENCODE_BIN": str(repair)})
    finally:
        srv2.close()
    assert proc2.returncode == 0, proc2.stderr
    assert int(state.read_text().strip()) == 2
    assert srv2.results[-1]["status"] == "no_pr"
    assert srv2.results[-1]["summary"] == "repaired missing key"

    missing = write_fake_opencode(tmp_path / "missing-opencode", "\n".join([
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"summary": "still missing"})}}),
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ]))
    srv3 = FakeServer(base_task(), archive)
    try:
        proc3 = run_worker(srv3, tmp_path / "missing", {"OPENCODE_BIN": str(missing)})
    finally:
        srv3.close()
    assert proc3.returncode == 1
    assert srv3.results[-1]["status"] == "failed"
    assert "malformed JSON" in srv3.results[-1]["summary"]


def test_restore_repo_preserves_modes_excluded_dirs_and_reverts_paths(tmp_path):
    archive = make_tar_gz([
        ("README.md", "# Original\n", "file"),
        ("old.txt", "keep me\n", "file"),
        ("script.sh", "#!/bin/sh\necho ok\n", "file"),
    ])
    setup = (
        'mkdir -p .venv node_modules; '
        'printf "venv" > .venv/marker; printf "mods" > node_modules/marker; '
        'chmod 755 script.sh'
    )
    fake = write_fake_opencode(tmp_path / "fake-opencode", "\n".join([
        "set -e",
        "rm -f script.sh",
        "printf 'bad\\n' > script.sh",
        "printf 'changed\\n' > README.md",
        "rm -f old.txt",
        "printf 'new\\n' > added.txt",
        "mkdir -p added_dir",
        "printf 'new\\n' > added_dir/file.txt",
        "ln -s /etc/hosts bad_link",
        "printf 'venv2' > .venv/extra",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "decision": "no_pr", "reason": "already done"})}}),
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ]))
    srv = FakeServer(base_task(setup=setup), archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    assert srv.results[-1]["status"] == "no_pr"
    repo = tmp_path / "work" / "repo"
    assert (repo / "README.md").read_text() == "# Original\n"
    assert (repo / "old.txt").read_text() == "keep me\n"
    assert not (repo / "added.txt").exists()
    assert not (repo / "added_dir").exists()
    assert not (repo / "bad_link").exists()
    assert (repo / "script.sh").read_text() == "#!/bin/sh\necho ok\n"
    assert stat.S_IMODE((repo / "script.sh").stat().st_mode) == 0o755
    assert (repo / ".venv" / "marker").read_text() == "venv"
    assert (repo / ".venv" / "extra").read_text() == "venv2"
    assert (repo / "node_modules" / "marker").read_text() == "mods"


def test_opencode_config_absent_during_check_and_cleaned_after_failure(tmp_path):
    archive = make_tar_gz([("app.txt", "base\n", "file")])
    state = tmp_path / "oc_calls.txt"
    check = 'test ! -e "$HOME/.config/opencode/opencode.json" && test -f app.txt'
    fake = write_fake_opencode(tmp_path / "fake-opencode", "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "decision": "build", "summary": "planned", "plan": "edit app", "test_command": check})}}),
        "else",
        "printf 'ok\\n' > app.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "outcome": "pr", "summary": "done"})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ]))
    srv = FakeServer(base_task(check=check), archive)
    try:
        proc = run_worker(srv, tmp_path / "ok", {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    assert srv.results[-1]["status"] == "pr"
    assert not (tmp_path / "ok" / "home" / ".config" / "opencode" / "opencode.json").exists()

    failed = write_fake_opencode(tmp_path / "failed-opencode", "exit 1\n")
    srv2 = FakeServer(base_task(), archive)
    try:
        proc2 = run_worker(srv2, tmp_path / "fail", {"OPENCODE_BIN": str(failed)})
    finally:
        srv2.close()
    assert proc2.returncode == 1
    assert srv2.results[-1]["status"] == "failed"
    assert not (tmp_path / "fail" / "home" / ".config" / "opencode" / "opencode.json").exists()


def test_worker_prompt_renders_prior_context(tmp_path):
    archive = make_tar_gz([("README.md", "# Demo\n", "file")])
    prompt_dump = tmp_path / "prompt.txt"
    fake = write_fake_opencode(tmp_path / "fake-opencode", "\n".join([
        "set -e",
        f'printf "%s\\n" "$8" > "{prompt_dump}"',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "decision": "no_pr", "reason": "already done"})}}),
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ]))
    task = base_task(
        request="B",
        prior_question="Use A or B?",
        prior_summary="Prior plan: pick a letter",
        recent_messages=[
            {"who": "person", "name": "alex", "text": "B"},
            {"who": "agent", "name": "factory[bot]", "text": "Use A or B?"},
        ],
    )
    srv = FakeServer(task, archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    prompt = prompt_dump.read_text()
    assert "Prior question:\nUse A or B?" in prompt
    assert "Request:\nB" in prompt
    assert "Prior summary:\nPrior plan: pick a letter" in prompt
    assert "Recent conversation:\nalex: B" in prompt


def test_live_conflict_single_shot_and_check(tmp_path):
    conflict = "top\n<<<<<<< HEAD\nleft\n=======\nright\n>>>>>>> main\nbottom\n"
    archive = make_tar_gz([("a.txt", conflict, "file")])
    for label, conflict_files in [("explicit", ["a.txt"]), ("scan", [])]:
        root = tmp_path / label
        root.mkdir()
        calls = root / "calls.txt"
        prompt_dump = root / "prompt.txt"
        marker = root / "check-ran"
        fake = write_fake_opencode(root / "fake-opencode", "\n".join([
            f'echo 1 >> "{calls}"',
            f'printf "%s\\n" "$8" > "{prompt_dump}"',
            "printf 'top\\nleft\\nright\\nbottom\\n' > a.txt",
            event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "resolved conflict", "tested": ["manual"]})}}),
            event_line({"type": "step_finish", "part": {"reason": "stop"}}),
        ]))
        check = f'touch "{marker}" && grep -q left a.txt && grep -q right a.txt && ! grep -q "<<<<<<<" a.txt'
        srv = FakeServer(base_task(kind="conflict", conflict_files=conflict_files, check=check), archive)
        try:
            proc = run_worker(srv, root / "run", {"OPENCODE_BIN": str(fake)})
        finally:
            srv.close()
        assert proc.returncode == 0, proc.stderr
        assert len(calls.read_text().splitlines()) == 1
        prompt = prompt_dump.read_text()
        assert "Resolve only the merge conflicts in: a.txt" in prompt
        assert "Verify only with fast syntax/boundary checks or conflict-marker absence" in prompt
        assert "do not run full test suites" in prompt
        assert "Step: Plan" not in prompt and "Step: Implement" not in prompt
        assert marker.exists()
        assert len(srv.results) == 1
        res = srv.results[0]
        assert res["status"] == "pr"
        resolved = base64.b64decode(res["files"]["a.txt"]).decode()
        assert "<<<<<<<" not in resolved and "left" in resolved and "right" in resolved
        assert any("model-reported (unverified): manual" in t for t in res["tested"])
        assert res["impact"] == "low"
        assert res["impact_reasons"]
        assert res["checks"] == [check]


def test_live_conflict_repair_and_early_outcomes(tmp_path):
    conflict = "top\n<<<<<<< HEAD\nleft\n=======\nright\n>>>>>>> main\nbottom\n"
    archive = make_tar_gz([("a.txt", conflict, "file")])
    state = tmp_path / "repair-calls.txt"
    check = "grep -q fixed a.txt"
    repair_script = "\n".join([
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        "printf 'still broken\\n' > a.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "first conflict resolution"})}}),
        "else",
        "printf 'fixed\\n' > a.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "repaired conflict"})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "repair-opencode", repair_script)
    srv = FakeServer(base_task(kind="conflict", conflict_files=["a.txt"], check=check), archive)
    try:
        proc = run_worker(srv, tmp_path / "repair", {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    assert int(state.read_text().strip()) == 2
    res = srv.results[-1]
    assert res["status"] == "pr"
    assert base64.b64decode(res["files"]["a.txt"]) == b"fixed\n"
    assert any("ran `grep -q fixed a.txt`: passed" in t for t in res["tested"])

    for early in ("question", "no_pr"):
        root = tmp_path / early
        root.mkdir()
        calls = root / "calls.txt"
        marker = root / "check-ran"
        ans = {"outcome": early, "summary": f"conflict {early}"}
        ans.update({"question": "Which side wins?"} if early == "question" else {"reason": "already resolved"})
        fake2 = write_fake_opencode(root / "fake-opencode", "\n".join([
            f'echo 1 >> "{calls}"',
            event_line({"type": "text", "part": {"type": "text", "text": json.dumps(ans)}}),
            event_line({"type": "step_finish", "part": {"reason": "stop"}}),
        ]))
        srv2 = FakeServer(base_task(kind="conflict", conflict_files=["a.txt"], check=f'touch "{marker}"'), archive)
        try:
            proc2 = run_worker(srv2, root / "run", {"OPENCODE_BIN": str(fake2)})
        finally:
            srv2.close()
        assert proc2.returncode == 0, proc2.stderr
        assert len(calls.read_text().splitlines()) == 1
        assert not marker.exists()
        assert len(srv2.results) == 1
        assert srv2.results[0]["status"] == early
        assert srv2.results[0]["files"] == {}
        if early == "question":
            assert srv2.results[0]["question"] == "Which side wins?"
        else:
            assert srv2.results[0]["summary"] == "already resolved"


def test_planner_and_review_prompts_require_full_verification(tmp_path):
    archive = make_tar_gz([("app.txt", "base\n", "file")])
    state = tmp_path / "calls.txt"
    planner_prompt = tmp_path / "planner-prompt.txt"
    reviewer_prompt = tmp_path / "reviewer-prompt.txt"
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        f'printf "%s\\n" "$8" > "{planner_prompt}"',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "decision": "build", "summary": "planned", "plan": "edit app", "test_command": ""})}}),
        'elif [ "$n" -eq 2 ]; then',
        "printf 'done\\n' > app.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "outcome": "pr", "summary": "implemented"})}}),
        "else",
        f'printf "%s\\n" "$8" > "{reviewer_prompt}"',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "verdict": "approve", "impact": "low", "findings": []})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    task = base_task(check="test -f app.txt")
    task["steps"] = [
        dict(name="Plan", do="Read repo and plan.", read_only=True),
        dict(name="Implement", do="Apply the plan.", read_only=False),
        dict(name="PR Review", do="Review read-only.", read_only=True, review=True),
        dict(name="Check", do="", read_only=False),
    ]
    srv = FakeServer(task, archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    planner = planner_prompt.read_text()
    assert "full relevant test and lint suite" in planner
    assert "never narrow it to a single -k test filter or omit tests" in planner
    reviewer = reviewer_prompt.read_text()
    for phrase in (
        "unverified external API endpoints",
        "silent exception swallowing",
        "code minification or line-packing",
        "tests that assert source substrings instead of behavior",
    ):
        assert phrase in reviewer


def test_review_step_approves_read_only_reverts_and_uses_model_override(tmp_path):
    archive = make_tar_gz([("README.md", "# Original\n", "file")])
    state = tmp_path / "calls.txt"
    models = tmp_path / "models.txt"
    script = "\n".join([
        "set -e",
        f'echo "$7" >> "{models}"',
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"decision": "build", "summary": "planned", "plan": "add new.txt", "test_command": ""})}}),
        'elif [ "$n" -eq 2 ]; then',
        "printf 'updated\n' > new.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "implemented"})}}),
        "else",
        "printf 'corrupted\n' > README.md",
        "printf 'extra\n' > extra.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"verdict": "approve", "impact": "high", "findings": ["Touches runtime path"]})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    task = base_task(check="test -f new.txt", review_model="cpa/reviewer")
    task["steps"] = [
        dict(name="Plan", do="Read repo and plan.", read_only=True),
        dict(name="Implement", do="Apply the plan.", read_only=False),
        dict(name="PR Review", do="Review read-only.", read_only=True, review=True),
        dict(name="Check", do="", read_only=False),
    ]
    srv = FakeServer(task, archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    repo = tmp_path / "work" / "repo"
    assert (repo / "README.md").read_text() == "# Original\n"
    assert not (repo / "extra.txt").exists()
    assert any("reverted" in log["text"].lower() for log in srv.logs)
    assert models.read_text().splitlines() == [
        "factory/cpa/fw-deepseek-v4.1-flash-ultrafast",
        "factory/cpa/fw-deepseek-v4.1-flash-ultrafast",
        "factory/cpa/reviewer",
    ]
    result = srv.results[-1]
    assert result["status"] == "pr"
    assert result["impact"] == "high"
    assert result["review"] == {"verdict": "approve", "impact": "high", "findings": ["Touches runtime path"], "model": "cpa/reviewer"}
    assert result["checks"] == ["test -f new.txt"]
    assert "Reviewer raised impact to high." in result["impact_reasons"]
    assert [(c["index"], c.get("active")) for c in srv.checkpoints] == [(1, 1), (2, 2), (3, 3), (4, 3)]


def test_reviewer_second_revise_returns_question_without_publishing(tmp_path):
    archive = make_tar_gz([("app.txt", "base\n", "file")])
    state = tmp_path / "calls.txt"
    marker = tmp_path / "checks.txt"
    prompt_dump = tmp_path / "review_prompt.txt"
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"decision": "build", "summary": "planned", "plan": "edit app", "test_command": ""})}}),
        'elif [ "$n" -eq 2 ]; then',
        "printf 'first\n' > app.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "implemented"})}}),
        'elif [ "$n" -eq 3 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"verdict": "revise", "impact": "low", "findings": ["Fix behavior"]})}}),
        'elif [ "$n" -eq 4 ]; then',
        "printf 'fixed\n' > app.txt",
        "printf 'repaired\n' > repair.txt",
        f'printf "%s\\n" "$8" > "{prompt_dump}"',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "repaired after review"})}}),
        "else",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"verdict": "revise", "impact": "low", "findings": ["Still uncertain"]})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    task = base_task(check=f'echo check >> "{marker}"; test -f app.txt')
    task["steps"] = [
        dict(name="Plan", do="Read repo and plan.", read_only=True),
        dict(name="Implement", do="Apply the plan.", read_only=False),
        dict(name="PR Review", do="Review read-only.", read_only=True, review=True, model="cpa/reviewer"),
        dict(name="Check", do="", read_only=False),
    ]
    srv = FakeServer(task, archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    assert int(state.read_text().strip()) == 5
    assert len(marker.read_text().splitlines()) == 2
    result = srv.results[-1]
    assert result["status"] == "question"
    assert result["review"] == {"verdict": "revise", "impact": "low", "findings": ["Still uncertain"], "model": "cpa/reviewer"}
    assert "Still uncertain" in result["question"]
    assert result["files"] == {}
    assert "outcome (pr|question|no_pr)" in prompt_dump.read_text()
    active = [c.get("active") for c in srv.checkpoints]
    assert active[:4] == [1, 2, 3, 1]
    assert [i for i, a in enumerate(active) if i >= 4 and a == 1]
    assert [i for i, a in enumerate(active) if i >= 4 and a == 3]
    assert [i for i, a in enumerate(active) if i >= 4 and a == 2]
    assert [c["index"] for c in srv.checkpoints] == sorted(c["index"] for c in srv.checkpoints)
    assert [c.get("cost_key") for c in srv.checkpoints if ":" in str(c.get("cost_key"))] == ["5:1", "6:3", "7:2"]


@pytest.mark.parametrize("fail_at,expected_index,expected_active", [(3, 2, 2), (4, 4, 1), (5, 4, 3)])
def test_failed_review_or_revision_partial_checkpoint_keeps_live_step_and_cost_boundary(
        tmp_path, fail_at, expected_index, expected_active):
    archive = make_tar_gz([("app.txt", "base\n", "file")])
    state = tmp_path / "calls.txt"
    checks = tmp_path / "checks.txt"
    check = (
        f'n=$(cat "{checks}" 2>/dev/null || echo 0); n=$((n+1)); echo "$n" > "{checks}"; '
        "test $n -eq 1"
    )
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"decision": "build", "summary": "planned", "plan": "edit app", "test_command": ""})}}),
        'elif [ "$n" -eq 2 ]; then',
        "printf 'first\n' > app.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "implemented"})}}),
        'elif [ "$n" -eq 3 ]; then',
        event_line({"type": "error", "error": {"message": "review failed"}}) if fail_at == 3 else
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"verdict": "revise", "impact": "low", "findings": ["Fix"]})}}),
        'elif [ "$n" -eq 4 ]; then',
        event_line({"type": "error", "error": {"message": "revision failed"}}) if fail_at == 4 else
        ("printf 'fixed\n' > fixed.txt\n" + event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "revised"})}})),
        "else",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"verdict": "approve", "impact": "low", "findings": []})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    task = base_task(check=check)
    task["steps"] = [
        dict(name="Plan", do="Read repo and plan.", read_only=True),
        dict(name="Implement", do="Apply the plan.", read_only=False),
        dict(name="PR Review", do="Review read-only.", read_only=True, review=True, model="cpa/reviewer"),
        dict(name="Check", do="", read_only=False),
    ]
    srv = FakeServer(task, archive)
    try:
        proc = run_worker(srv, tmp_path / "run", {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 1
    cp = srv.checkpoints[-1]
    assert cp.get("partial") is True
    assert cp["index"] == expected_index
    assert cp.get("active") == expected_active
    assert cp.get("cost_key") == "progress"
    if fail_at == 5:
        assert any(c.get("cost_key") == "5:1" and c.get("active") == 3 for c in srv.checkpoints)


def test_check_repair_after_initial_review_triggers_rereview(tmp_path):
    archive = make_tar_gz([("app.txt", "base\n", "file")])
    state = tmp_path / "calls.txt"
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"decision": "build", "summary": "planned", "plan": "edit app", "test_command": ""})}}),
        'elif [ "$n" -eq 2 ]; then',
        "printf 'first\n' > app.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "implemented"})}}),
        'elif [ "$n" -eq 3 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"verdict": "approve", "impact": "low", "findings": ["first review"]})}}),
        'elif [ "$n" -eq 4 ]; then',
        "printf 'repaired\n' > app.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "repaired after check"})}}),
        "else",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"verdict": "approve", "impact": "low", "findings": ["second review"]})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    task = base_task(check="grep -q repaired app.txt")
    task["steps"] = [
        dict(name="Plan", do="Read repo and plan.", read_only=True),
        dict(name="Implement", do="Apply the plan.", read_only=False),
        dict(name="PR Review", do="Review read-only.", read_only=True, review=True, model="cpa/reviewer"),
        dict(name="Check", do="", read_only=False),
    ]
    srv = FakeServer(task, archive)
    try:
        proc = run_worker(srv, tmp_path / "run", {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    assert int(state.read_text().strip()) == 5
    result = srv.results[-1]
    assert result["review"]["findings"] == ["second review"]
    assert base64.b64decode(result["files"]["app.txt"]) == b"repaired\n"
    assert any(c.get("active") == 2 and c.get("cost_key") == "progress" for c in srv.checkpoints)
    assert srv.checkpoints[-1].get("cost_key") == "5:2"


def test_conflict_checkpoints_bound_implement_spend_before_review(tmp_path):
    conflict = "top\n<<<<<<< HEAD\nleft\n=======\nright\n>>>>>>> main\nbottom\n"
    archive = make_tar_gz([("a.txt", conflict, "file")])
    state = tmp_path / "calls.txt"
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        "printf 'resolved\n' > a.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "resolved conflict"})}}),
        "else",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"verdict": "approve", "impact": "low", "findings": []})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    task = base_task(kind="conflict", conflict_files=["a.txt"], check="grep -q resolved a.txt")
    task["steps"] = [
        dict(name="Plan", do="Read repo and plan.", read_only=True),
        dict(name="Implement", do="Apply the plan.", read_only=False),
        dict(name="PR Review", do="Review read-only.", read_only=True, review=True, model="cpa/reviewer"),
        dict(name="Check", do="", read_only=False),
    ]
    srv = FakeServer(task, archive)
    try:
        proc = run_worker(srv, tmp_path / "run", {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    assert [c.get("active") for c in srv.checkpoints] == [1, 2, 2, 2]
    assert [c.get("cost_key") for c in srv.checkpoints] == ["progress", "5:1", "progress", "6:2"]


def test_no_review_step_skips_reviewer_and_classifies_pr(tmp_path):
    archive = make_tar_gz([("app.txt", "base\n", "file")])
    state = tmp_path / "calls.txt"
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"decision": "build", "summary": "planned", "plan": "edit app", "test_command": ""})}}),
        "else",
        "printf 'done\n' > app.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "implemented"})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    srv = FakeServer(base_task(check="test -f app.txt"), archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    assert int(state.read_text().strip()) == 2
    result = srv.results[-1]
    assert result["status"] == "pr"
    assert result["impact"] == "low"
    assert "review" not in result
    assert result["checks"] == ["test -f app.txt"]


@pytest.mark.parametrize(("role", "key", "bad", "good"), [
    ("planner", "decision", "fix", "build"),
    ("implementer", "outcome", "fixed", "pr"),
    ("reviewer", "verdict", "approved", "approve"),
])
def test_call_opencode_retries_invalid_enum_once_then_fails(tmp_path, monkeypatch, role, key, bad, good):
    from factory import worker

    allowed = {
        "decision": ("build", "question", "no_pr"),
        "outcome": ("pr", "question", "no_pr", "continue"),
        "verdict": ("approve", "revise", "escalate"),
    }[key]
    prompts, replies = [], []

    def fake_run(cmd, cwd, env, timeout_s, client, name, on_line=None):
        prompts.append(cmd[-1])
        value = replies.pop(0)
        if on_line:
            on_line(json.dumps({"type": "text", "part": {"type": "text", "text": json.dumps({key: value})}}))
            on_line(json.dumps({"type": "step_finish", "part": {"reason": "stop"}}))
        return 0, "", ""

    monkeypatch.setattr(worker, "run_process", fake_run)
    client = type("Client", (), {"grant": "", "base_url": "", "log": lambda self, *args: None})()
    replies[:] = [bad, good]
    assert worker.call_opencode(client, tmp_path, tmp_path, "m", "p", role)[key] == good
    assert len(prompts) == 2
    assert key in prompts[1] and "|".join(allowed) in prompts[1]
    replies[:] = [bad, bad]
    with pytest.raises(RuntimeError, match=f"invalid {key}"):
        worker.call_opencode(client, tmp_path, tmp_path, "m", "p", role)
    assert len(prompts) == 4


def test_check_preserves_nonblank_summary_and_falls_back_when_blank(tmp_path):
    archive = make_tar_gz([("app.txt", "old\n", "file")])
    check = "grep -q updated app.txt"
    for label, impl_summary, expected in [
        ("preserve", "Updated greeting in app.txt.", "Updated greeting in app.txt."),
        ("blank", "", "Tests passed."),
    ]:
        root = tmp_path / label
        root.mkdir()
        state = root / "calls.txt"
        impl = {"outcome": "pr"}
        if impl_summary:
            impl["summary"] = impl_summary
        script = "\n".join([
            "set -e",
            f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
            'if [ "$n" -eq 1 ]; then',
            event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"decision": "build", "plan": "update app"})}}),
            "else",
            "printf 'updated\\n' > app.txt",
            event_line({"type": "text", "part": {"type": "text", "text": json.dumps(impl)}}),
            "fi",
            event_line({"type": "step_finish", "part": {"reason": "stop"}}),
        ])
        fake = write_fake_opencode(root / "fake-opencode", script)
        srv = FakeServer(base_task(check=check), archive)
        try:
            proc = run_worker(srv, root / "run", {"OPENCODE_BIN": str(fake)})
        finally:
            srv.close()
        assert proc.returncode == 0, proc.stderr
        res = srv.results[-1]
        assert res["status"] == "pr"
        assert res["summary"] == expected


def test_live_conflict_single_shot_runs_review_and_emits_impact(tmp_path):
    conflict = "top\n<<<<<<< HEAD\nleft\n=======\nright\n>>>>>>> main\nbottom\n"
    archive = make_tar_gz([("a.txt", conflict, "file")])
    state = tmp_path / "calls.txt"
    check = "grep -q resolved a.txt"
    prompt_dump = tmp_path / "review_repair_prompt.txt"
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        "printf 'resolved\\n' > a.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "resolved conflict"})}}),
        'elif [ "$n" -eq 2 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"verdict": "revise", "impact": "low", "findings": ["Clarify resolution"]})}}),
        'elif [ "$n" -eq 3 ]; then',
        "printf 'resolved carefully\\n' > a.txt",
        f'printf "%s\\n" "$8" > "{prompt_dump}"',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "revised conflict resolution"})}}),
        "else",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"verdict": "approve", "impact": "low", "findings": []})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    task = base_task(kind="conflict", conflict_files=["a.txt"], check=check)
    task["steps"] = [
        dict(name="Plan", do="Read repo and plan.", read_only=True),
        dict(name="Implement", do="Apply the plan.", read_only=False),
        dict(name="PR Review", do="Review read-only.", read_only=True, review=True, model="cpa/reviewer"),
        dict(name="Check", do="", read_only=False),
    ]
    srv = FakeServer(task, archive)
    try:
        proc = run_worker(srv, tmp_path / "run", {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    assert int(state.read_text().strip()) == 4
    result = srv.results[-1]
    assert result["status"] == "pr"
    assert result["impact"] == "low"
    assert result["impact_reasons"]
    assert result["checks"] == [check]
    assert result["review"] == {"verdict": "approve", "impact": "low", "findings": [], "model": "cpa/reviewer"}
    assert result["summary"] == "revised conflict resolution"
    assert base64.b64decode(result["files"]["a.txt"]) == b"resolved carefully\n"
    assert "outcome (pr|question|no_pr)" in prompt_dump.read_text()


def test_eval_check_once_overlays_held_out_files(tmp_path):
    fake = write_scripted_opencode(tmp_path / "fake-opencode")
    archive = make_tar_gz([("README.md", "# Demo\n", "file"), ("tests/held.py", "should not start\n", "file")])
    held = {"tests/held.py": base64.b64encode(b"held secret\n").decode()}
    task = base_task(kind="eval", check="test -f tests/held.py", held_out_files=held)
    srv = FakeServer(task, archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    result = srv.results[-1]
    assert result["status"] == "pr"
    assert result["repo_check_passed"] is False and result["held_out_passed"] is True
    assert result["changed_files"] == 1 and result["changed_lines"] >= 1
    assert "tests/held.py" not in result["files"]
    assert (tmp_path / "work" / "repo" / "tests" / "held.py").read_text() == "held secret\n"


def test_eval_check_once_empty_command_fails_repo_and_held_out_grading(tmp_path):
    fake = write_scripted_opencode(tmp_path / "fake-opencode")
    archive = make_tar_gz([("README.md", "# Demo\n", "file")])
    held = {"tests/held.py": base64.b64encode(b"held secret\n").decode()}
    task = base_task(kind="eval", check="", held_out_files=held)
    srv = FakeServer(task, archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    result = srv.results[-1]
    assert result["status"] == "pr"
    assert result["repo_check_passed"] is False
    assert result["held_out_passed"] is False


def test_cumulative_merge_base_impact_and_review_diff(tmp_path):
    old_lines = "".join(f"old-{i}\n" for i in range(180))
    new_lines = "".join(f"new-{i}\n" for i in range(180))
    meta = {
        "merge_base": "a" * 40,
        "prior_paths": ["app.txt"],
        "prior_added": 180,
        "prior_deleted": 180,
        "baseline": {
            "app.txt": base64.b64encode(old_lines.encode()).decode(),
            "other.txt": base64.b64encode(b"keep\n").decode(),
        },
    }
    archive = make_tar_gz([("app.txt", new_lines, "file"), ("other.txt", "keep\n", "file")], meta=meta)
    state = tmp_path / "calls.txt"
    reviewer_prompt = tmp_path / "review.txt"
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "decision": "build", "summary": "planned", "plan": "edit other", "test_command": ""})}}),
        'elif [ "$n" -eq 2 ]; then',
        "printf 'changed\\n' > other.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "outcome": "pr", "summary": "followup"})}}),
        "else",
        f'printf "%s\\n" "$8" > "{reviewer_prompt}"',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "verdict": "approve", "impact": "low", "findings": []})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    task = base_task(check="test -f other.txt")
    task["steps"] = [
        dict(name="Plan", do="Read repo and plan.", read_only=True),
        dict(name="Implement", do="Apply the plan.", read_only=False),
        dict(name="PR Review", do="Review read-only.", read_only=True, review=True),
        dict(name="Check", do="", read_only=False),
    ]
    srv = FakeServer(task, archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    result = srv.results[-1]
    assert result["status"] == "pr"
    assert result["impact"] == "high"
    prompt = reviewer_prompt.read_text()
    assert "old-0" in prompt and "new-0" in prompt
    assert "other.txt" in prompt


def test_prior_impact_floor_prevents_downgrade(tmp_path):
    archive = make_tar_gz([("app.txt", "base\n", "file")], meta={"prior_impact": "high"})
    state = tmp_path / "calls.txt"
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "decision": "build", "summary": "planned", "plan": "edit app", "test_command": ""})}}),
        'elif [ "$n" -eq 2 ]; then',
        "printf 'changed\\n' > app.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "outcome": "pr", "summary": "small followup"})}}),
        "else",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "verdict": "approve", "impact": "low", "findings": []})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    task = base_task(check="test -f app.txt", prior_impact="low")
    task["steps"] = [
        dict(name="Plan", do="Read repo and plan.", read_only=True),
        dict(name="Implement", do="Apply the plan.", read_only=False),
        dict(name="PR Review", do="Review read-only.", read_only=True, review=True),
        dict(name="Check", do="", read_only=False),
    ]
    srv = FakeServer(task, archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    result = srv.results[-1]
    assert result["status"] == "pr" and result["impact"] == "high"
    assert "Prior impact floor is high." in result["impact_reasons"]


def test_review_dirty_checkpoint_forces_check_and_resumes_cost_seq(tmp_path):
    archive = make_tar_gz([("app.txt", "base\n", "file")])
    state = tmp_path / "calls.txt"
    counter = tmp_path / "checks.txt"
    check = (f'n=$(cat "{counter}" 2>/dev/null || echo 0); n=$((n + 1)); echo "$n" > "{counter}"; '
             'test "$n" -eq 1 || { test "$n" -eq 3 && grep -q fixed app.txt; }')
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "decision": "build", "summary": "planned", "plan": "edit app", "test_command": check})}}),
        'elif [ "$n" -eq 2 ]; then',
        "printf 'first\\n' > app.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "outcome": "pr", "summary": "implemented"})}}),
        'elif [ "$n" -eq 3 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "verdict": "revise", "impact": "low", "findings": ["Fix behavior"]})}}),
        'elif [ "$n" -eq 4 ]; then',
        "printf 'fixed\\n' > app.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "outcome": "pr", "summary": "repaired"})}}),
        "else",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "verdict": "approve", "impact": "low", "findings": []})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    task = base_task(check=check)
    task["steps"] = [
        dict(name="Plan", do="Read repo and plan.", read_only=True),
        dict(name="Implement", do="Apply the plan.", read_only=False),
        dict(name="PR Review", do="Review read-only.", read_only=True, review=True),
    ]
    srv1 = FakeServer(task, archive)
    try:
        proc1 = run_worker(srv1, tmp_path / "first", {"OPENCODE_BIN": str(fake)})
    finally:
        srv1.close()
    assert proc1.returncode == 1
    cp = srv1.checkpoints[-1]
    assert cp.get("partial") is True and cp["index"] == 3 and cp["review_dirty"] is True
    assert base64.b64decode(cp["files"]["app.txt"]) == b"fixed\n"
    assert any(c.get("cost_key") == "4:1" for c in srv1.checkpoints)
    resume = base_task(check="", checkpoint=cp, step_totals={"5:1": 1, "6:2": 2})
    resume["steps"] = task["steps"]
    srv2 = FakeServer(resume, archive)
    try:
        proc2 = run_worker(srv2, tmp_path / "second", {"OPENCODE_BIN": str(fake)})
    finally:
        srv2.close()
    assert proc2.returncode == 0, proc2.stderr
    result = srv2.results[-1]
    assert result["status"] == "pr" and result["checks"] == [check]
    assert counter.read_text().strip() == "3"
    assert any(c.get("cost_key") == "7:2" for c in srv2.checkpoints)


def test_review_diff_truncation_notice_names_omitted_bytes_and_paths(tmp_path):
    archive = make_tar_gz([("big.txt", "old\n", "file"), ("z.txt", "old\n", "file")])
    state = tmp_path / "calls.txt"
    prompt_dump = tmp_path / "review.txt"
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "decision": "build", "summary": "planned", "plan": "edit big", "test_command": ""})}}),
        'elif [ "$n" -eq 2 ]; then',
        "i=0; : > big.txt; while [ $i -lt 900 ]; do echo 'abcdefghijklmnopqrst' >> big.txt; i=$((i + 1)); done",
        "printf 'new\\n' > z.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "outcome": "pr", "summary": "large edit"})}}),
        "else",
        f'printf "%s\\n" "$8" > "{prompt_dump}"',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "verdict": "approve", "impact": "low", "findings": []})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    task = base_task(check="")
    task["steps"] = [
        dict(name="Plan", do="Read repo and plan.", read_only=True),
        dict(name="Implement", do="Apply the plan.", read_only=False),
        dict(name="PR Review", do="Review read-only.", read_only=True, review=True),
    ]
    srv = FakeServer(task, archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    assert srv.results[-1]["status"] == "pr"
    prompt = prompt_dump.read_text()
    assert "[Diff truncated:" in prompt
    notice = prompt.split("[Diff truncated:", 1)[1]
    assert "bytes omitted" in notice
    assert "big.txt" in notice and "z.txt" in notice


def test_check_receives_sorted_changed_files_env(tmp_path):
    archive = make_tar_gz([("app.txt", "base\n", "file")])
    state = tmp_path / "calls.txt"
    dump = tmp_path / "changed.txt"
    check = f'printf "%s" "$TF_CHANGED_FILES" > "{dump}" && test -f b.txt'
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "decision": "build", "summary": "planned", "plan": "add files", "test_command": ""})}}),
        "else",
        "printf 'a\\n' > a.txt",
        "printf 'b\\n' > b.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "outcome": "pr", "summary": "added files"})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    srv = FakeServer(base_task(check=check), archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    assert srv.results[-1]["status"] == "pr"
    assert dump.read_text() == "a.txt\nb.txt"


def test_map_event_formats_decision_json_and_strips_worker_paths():
    from factory import worker

    for data, expected in [
        ({"decision": "build", "summary": "plan ready", "plan": "edit"}, "plan ready"),
        ({"decision": "question", "summary": "need clarity", "question": "Which port?"}, "Which port?"),
        ({"decision": "no_pr", "reason": "already done"}, "already done"),
        ({"outcome": "pr", "summary": "added new.txt"}, "added new.txt"),
        ({"verdict": "revise", "summary": "Fix tests", "findings": []}, "Fix tests"),
    ]:
        texts = []
        event = {"type": "text", "part": {"type": "text", "text": json.dumps(data)}}
        assert worker._map_event(event, texts, {}) == ("say", expected)
        assert json.loads(texts[0]) == data

    for part, expected in [
        ({"tool": "edit", "state": {"input": {"filePath": "/tmp/tf-worker-pt8xkuds/repo/factory/engine.py"}}},
         ("edit", "Edited factory/engine.py")),
        ({"tool": "read", "state": {"input": {"filePath": "/work/repo/web/static/detail.js"}}},
         ("read", "Read web/static/detail.js")),
        ({"tool": "bash", "state": {"input": {"command": "cd /tmp/tf-worker-pt8xkuds/repo && pytest -q"}}},
         ("run", "Ran pytest -q")),
    ]:
        assert worker._map_event({"type": "tool_use", "part": part}, [], {}) == expected


def test_read_source_meta_rejects_malformed_and_duplicate_metadata():
    from factory import worker

    def raw_archive(members, pax=None):
        buf = io.BytesIO()
        kw = {"format": tarfile.PAX_FORMAT, "pax_headers": pax} if pax is not None else {}
        with tarfile.open(fileobj=buf, mode="w:gz", **kw) as tf:
            for name, data in members:
                info = tarfile.TarInfo(name)
                info.size = len(data)
                tf.addfile(info, io.BytesIO(data))
        return buf.getvalue()

    with pytest.raises(ValueError, match="Invalid source metadata"):
        worker.read_source_meta(raw_archive([(".tiny-factory-meta.json", b"{bad")]))
    with pytest.raises(ValueError, match="Ambiguous source metadata"):
        worker.read_source_meta(raw_archive([
            (".tiny-factory-meta.json", b'{"prior_impact":"low"}'),
            (".tiny-factory-meta.json", b'{"prior_impact":"high"}'),
        ]))
    with pytest.raises(ValueError, match="Invalid source metadata"):
        worker.read_source_meta(raw_archive([("app.txt", b"x")], pax={"tiny-factory-meta": "not-json"}))
    with pytest.raises(ValueError, match="Invalid source metadata"):
        worker.read_source_meta(raw_archive([("app.txt", b"x")], pax={"tiny-factory-meta": "[]"}))


def test_conflict_cumulative_diff_excludes_target_branch_changes(tmp_path):
    archive = make_tar_gz(
        [("pr.txt", "pr\n", "file"), ("main_only.txt", "target\n", "file")],
        meta={"baseline": {
            "pr.txt": base64.b64encode(b"base\n").decode(),
            "main_only.txt": base64.b64encode(b"target\n").decode(),
        }},
    )
    state = tmp_path / "calls.txt"
    prompt_dump = tmp_path / "review.txt"
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "decision": "build", "summary": "planned", "plan": "edit pr", "test_command": ""})}}),
        'elif [ "$n" -eq 2 ]; then',
        "printf 'pr2\\n' > pr.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "outcome": "pr", "summary": "resolved"})}}),
        "else",
        f'printf "%s\\n" "$8" > "{prompt_dump}"',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "verdict": "approve", "impact": "low", "findings": []})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    task = base_task(check="test -f pr.txt")
    task["steps"] = [
        dict(name="Plan", do="Read repo and plan.", read_only=True),
        dict(name="Implement", do="Apply the plan.", read_only=False),
        dict(name="PR Review", do="Review read-only.", read_only=True, review=True),
        dict(name="Check", do="", read_only=False),
    ]
    srv = FakeServer(task, archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    prompt = prompt_dump.read_text()
    assert "pr.txt" in prompt and "base" in prompt and "pr2" in prompt
    assert "main_only.txt" not in prompt


def test_reviewer_raised_impact_floor_does_not_downgrade_after_repair(tmp_path):
    archive = make_tar_gz([("app.txt", "base\n", "file")])
    state = tmp_path / "calls.txt"
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "decision": "build", "summary": "planned", "plan": "edit app", "test_command": ""})}}),
        'elif [ "$n" -eq 2 ]; then',
        "printf 'first\\n' > app.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "outcome": "pr", "summary": "implemented"})}}),
        'elif [ "$n" -eq 3 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "verdict": "revise", "impact": "high", "findings": ["Tighten behavior"]})}}),
        'elif [ "$n" -eq 4 ]; then',
        "printf 'fixed\\n' > app.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "outcome": "pr", "summary": "repaired"})}}),
        "else",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "verdict": "approve", "impact": "low", "findings": []})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    task = base_task(check="test -f app.txt")
    task["steps"] = [
        dict(name="Plan", do="Read repo and plan.", read_only=True),
        dict(name="Implement", do="Apply the plan.", read_only=False),
        dict(name="PR Review", do="Review read-only.", read_only=True, review=True),
        dict(name="Check", do="", read_only=False),
    ]
    srv = FakeServer(task, archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    result = srv.results[-1]
    assert result["status"] == "pr" and result["impact"] == "high"


def test_review_diff_truncation_reports_omitted_utf8_bytes(tmp_path):
    import difflib

    line = "é" * 20 + "\n"
    archive = make_tar_gz([("big.txt", "old\n", "file")])
    state = tmp_path / "calls.txt"
    prompt_dump = tmp_path / "review.txt"
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "decision": "build", "summary": "planned", "plan": "edit big", "test_command": ""})}}),
        'elif [ "$n" -eq 2 ]; then',
        "i=0; : > big.txt; while [ $i -lt 900 ]; do printf '" + line.replace("\n", "\\n") + "' >> big.txt; i=$((i + 1)); done",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "outcome": "pr", "summary": "unicode edit"})}}),
        "else",
        f'printf "%s\\n" "$8" > "{prompt_dump}"',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({
            "verdict": "approve", "impact": "low", "findings": []})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    task = base_task(check="")
    task["steps"] = [
        dict(name="Plan", do="Read repo and plan.", read_only=True),
        dict(name="Implement", do="Apply the plan.", read_only=False),
        dict(name="PR Review", do="Review read-only.", read_only=True, review=True),
    ]
    srv = FakeServer(task, archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    prompt = prompt_dump.read_text()
    full_diff = "".join(difflib.unified_diff(["old\n"], [line] * 900, fromfile="a/big.txt", tofile="b/big.txt"))
    expected = len(full_diff[16000:].encode("utf-8"))
    assert expected > len(full_diff) - 16000
    notice = prompt.split("[Diff truncated: ", 1)[1]
    assert notice.startswith(f"{expected} bytes omitted")
    assert "big.txt" in notice
