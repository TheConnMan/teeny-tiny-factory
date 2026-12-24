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
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest

WORKER_PATH = Path(__file__).resolve().parent.parent / "factory" / "worker.py"
GRANT = "secret-grant-token-987654321"


def make_tar_gz(entries: list[tuple[str, bytes | str, str]]) -> bytes:
    """Build a .tar.gz archive. Each entry is (name, content_or_linktarget, kind)."""
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as tf:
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
        "scripted": False,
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
    srv = FakeServer(base_task(scripted=True), archive)
    try:
        proc = run_worker(srv, tmp_path)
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


def test_scripted_offline_pr_checkpoints_question_no_pr_and_conflict(tmp_path):
    archive = make_tar_gz([("README.md", "# Demo\n", "file")])
    srv = FakeServer(base_task(scripted=True), archive)
    try:
        proc = run_worker(srv, tmp_path / "pr")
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
        srv2 = FakeServer(base_task(scripted=True, body=marker), archive)
        try:
            proc2 = run_worker(srv2, tmp_path / expected)
        finally:
            srv2.close()
        assert proc2.returncode == 0
        assert srv2.results[-1]["status"] == expected
        if expected == "question":
            assert srv2.results[-1]["question"]

    conflict_archive = make_tar_gz([
        ("a.txt", "top\n<<<<<<< HEAD\nleft\n=======\nright\n>>>>>>> main\nbottom\n", "file"),
    ])
    srv3 = FakeServer(base_task(scripted=True, kind="conflict", conflict_files=["a.txt"], check="grep -q right a.txt"), conflict_archive)
    try:
        proc3 = run_worker(srv3, tmp_path / "conflict")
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
    assert set(cfg["provider"]["factory"]["models"]) == {"cpa/custom-plan", "cpa/fw-deepseek-v4.1-flash-ultrafast"}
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
    archive = make_tar_gz([
        ("README.md", "# Original\n", "file"),
        ("drop.txt", "keep me\n", "file"),
        ("script.sh", "#!/bin/sh\necho ok\n", "file"),
    ])
    fake_oc = write_fake_opencode(
        tmp_path / "fake-opencode",
        """
printf 'corrupted' > README.md
chmod 755 README.md
chmod 600 script.sh
printf 'extra' > extra.txt
rm -f drop.txt
ln -s /etc/hosts bad_link
mkdir -p .venv node_modules
printf 'venv' > .venv/keep
printf 'deps' > node_modules/keep
printf '%s\\n' '{"type":"text","part":{"type":"text","text":"{\\"decision\\":\\"no_pr\\",\\"reason\\":\\"already done\\"}"}}'
printf '%s\\n' '{"type":"step_finish","part":{"reason":"stop"}}'
""",
    )
    srv = FakeServer(base_task(setup="chmod 755 script.sh"), archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake_oc)})
    finally:
        srv.close()

    assert proc.returncode == 0, proc.stderr
    repo = tmp_path / "work" / "repo"
    assert (repo / "README.md").read_text() == "# Original\n"
    assert stat.S_IMODE((repo / "README.md").stat().st_mode) == 0o644
    assert stat.S_IMODE((repo / "script.sh").stat().st_mode) == 0o755
    assert (repo / "drop.txt").read_text() == "keep me\n"
    assert not (repo / "extra.txt").exists()
    assert not (repo / "bad_link").exists()
    assert (repo / ".venv" / "keep").read_text() == "venv"
    assert (repo / "node_modules" / "keep").read_text() == "deps"
    assert srv.results[-1]["status"] == "no_pr"
    assert srv.results[-1]["summary"] == "already done"
    assert any("reverted" in l["text"].lower() for l in srv.logs)


def test_restore_repo_only_reverts_changed_paths_and_preserves_modes(tmp_path):
    from factory.worker import restore_repo, scan_repo

    repo = tmp_path / "repo"
    repo.mkdir()
    (repo / "same.txt").write_text("same\n")
    (repo / "README.md").write_text("original\n")
    (repo / "drop.txt").write_text("drop\n")
    (repo / "script.sh").write_text("#!/bin/sh\n")
    (repo / "script.sh").chmod(0o755)
    (repo / ".venv").mkdir()
    (repo / ".venv" / "marker").write_text("venv\n")
    (repo / "node_modules").mkdir()
    (repo / "node_modules" / "marker").write_text("deps\n")
    before = scan_repo(repo)
    same_stat = (repo / "same.txt").stat()

    (repo / "README.md").write_text("changed\n")
    (repo / "drop.txt").unlink()
    (repo / "script.sh").chmod(0o600)
    (repo / "added.txt").write_text("added\n")
    (repo / "newdir").mkdir()
    (repo / "newdir" / "file.txt").write_text("added\n")
    (repo / "bad_link").symlink_to("/etc/passwd")
    (repo / ".venv" / "new").write_text("keep\n")
    (repo / "node_modules" / "new").write_text("keep\n")
    restore_repo(repo, before)

    assert (repo / "README.md").read_text() == "original\n"
    assert (repo / "drop.txt").read_text() == "drop\n"
    assert stat.S_IMODE((repo / "script.sh").stat().st_mode) == 0o755
    assert not (repo / "added.txt").exists()
    assert not (repo / "newdir").exists()
    assert not (repo / "bad_link").exists()
    after = (repo / "same.txt").stat()
    assert (after.st_ino, after.st_mtime_ns) == (same_stat.st_ino, same_stat.st_mtime_ns)
    assert (repo / ".venv" / "marker").read_text() == "venv\n"
    assert (repo / ".venv" / "new").read_text() == "keep\n"
    assert (repo / "node_modules" / "marker").read_text() == "deps\n"
    assert (repo / "node_modules" / "new").read_text() == "keep\n"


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
    srv = FakeServer(base_task(scripted=True), archive)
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
        assert srv.results[-1]["summary"] == "No check command configured."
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


def test_json_selection_uses_last_object_with_control_key(tmp_path):
    archive = make_tar_gz([("README.md", "# Demo\n", "file")])
    calls = tmp_path / "calls.txt"
    fake_oc = write_fake_opencode(
        tmp_path / "fake-opencode",
        f"""
echo 1 >> "{calls}"
printf '%s\\n' '{{"type":"text","part":{{"type":"text","text":"Example config: {{\\"port\\": 8080}}"}}}}'
printf '%s\\n' '{{"type":"text","part":{{"type":"text","text":"{{\\"decision\\":\\"build\\",\\"plan\\":\\"wrong plan\\",\\"test_command\\":\\"true\\"}}"}}}}'
printf '%s\\n' '{{"type":"text","part":{{"type":"text","text":"{{\\"decision\\":\\"question\\",\\"plan\\":\\"Plan details\\",\\"question\\":\\"Use A or B?\\"}}"}}}}'
printf '%s\\n' '{{"type":"step_finish","part":{{"reason":"stop"}}}}'
""",
    )
    srv = FakeServer(base_task(), archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake_oc)})
    finally:
        srv.close()

    assert proc.returncode == 0, proc.stderr
    assert len(calls.read_text().splitlines()) == 1
    assert srv.results[-1]["status"] == "question"
    assert srv.results[-1]["question"] == "Use A or B?"
    assert srv.results[-1]["summary"] == "Plan details"


def test_missing_control_keys_repair_or_fail_instead_of_defaulting(tmp_path):
    from factory.worker import _check_early

    for key in ("decision", "outcome"):
        with pytest.raises(RuntimeError):
            _check_early({"summary": "missing key"}, key, "build", "planner")

    archive = make_tar_gz([("README.md", "# Demo\n", "file")])
    calls = tmp_path / "calls.txt"
    fake_oc = write_fake_opencode(
        tmp_path / "fake-opencode",
        f"""
n=0
[ -f "{calls}" ] && n=$(cat "{calls}")
n=$((n + 1))
echo "$n" > "{calls}"
if [ "$n" -eq 1 ]; then
  printf '%s\\n' '{{"type":"text","part":{{"type":"text","text":"{{\\"summary\\":\\"missing decision\\"}}"}}}}'
else
  printf '%s\\n' '{{"type":"text","part":{{"type":"text","text":"{{\\"decision\\":\\"no_pr\\",\\"reason\\":\\"repaired\\"}}"}}}}'
fi
printf '%s\\n' '{{"type":"step_finish","part":{{"reason":"stop"}}}}'
""",
    )
    srv = FakeServer(base_task(), archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake_oc)})
    finally:
        srv.close()
    assert proc.returncode == 0, proc.stderr
    assert int(calls.read_text().strip()) == 2
    assert srv.results[-1]["status"] == "no_pr"
    assert srv.results[-1]["summary"] == "repaired"

    bad_calls = tmp_path / "bad_calls.txt"
    bad_oc = write_fake_opencode(
        tmp_path / "bad-opencode",
        f"""
n=0
[ -f "{bad_calls}" ] && n=$(cat "{bad_calls}")
n=$((n + 1))
echo "$n" > "{bad_calls}"
if [ "$n" -eq 1 ]; then
  printf '%s\\n' '{{"type":"text","part":{{"type":"text","text":"{{\\"decision\\":\\"build\\",\\"summary\\":\\"planned\\",\\"plan\\":\\"edit\\"}}"}}}}'
else
  printf '%s\\n' '{{"type":"text","part":{{"type":"text","text":"{{\\"summary\\":\\"missing outcome\\"}}"}}}}'
fi
printf '%s\\n' '{{"type":"step_finish","part":{{"reason":"stop"}}}}'
""",
    )
    srv2 = FakeServer(base_task(), archive)
    try:
        proc2 = run_worker(srv2, tmp_path / "implementer", {"OPENCODE_BIN": str(bad_oc)})
    finally:
        srv2.close()
    assert proc2.returncode == 1
    assert int(bad_calls.read_text().strip()) == 3
    assert srv2.results[-1]["status"] == "failed"
    assert "malformed" in srv2.results[-1]["summary"].lower()


def test_config_absent_during_initial_and_retried_checks(tmp_path):
    archive = make_tar_gz([("app.txt", "base\n", "file")])
    state = tmp_path / "calls.txt"
    presence = tmp_path / "config_presence.txt"
    check = f'if [ -e "$HOME/.config/opencode/opencode.json" ]; then echo present >> "{presence}"; fi; grep -q fixed app.txt'
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"decision": "build", "summary": "planned", "plan": "fix app", "test_command": ""})}}),
        'elif [ "$n" -eq 2 ]; then',
        "printf 'broken\\n' > app.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "implemented broken"})}}),
        "else",
        "printf 'fixed\\n' > app.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "repaired"})}}),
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
    assert int(state.read_text().strip()) == 3
    assert not presence.exists()
    assert srv.results[-1]["status"] == "pr"
    assert not (tmp_path / "home" / ".config" / "opencode" / "opencode.json").exists()

    failing = write_fake_opencode(
        tmp_path / "failing-opencode",
        'test -f "$HOME/.config/opencode/opencode.json" || exit 2\nexit 1\n',
    )
    srv2 = FakeServer(base_task(), archive)
    try:
        proc2 = run_worker(srv2, tmp_path / "failure", {"OPENCODE_BIN": str(failing)})
    finally:
        srv2.close()
    assert proc2.returncode == 1
    assert srv2.results[-1]["status"] == "failed"
    assert not (tmp_path / "failure" / "home" / ".config" / "opencode" / "opencode.json").exists()


def test_resumed_context_is_visible_to_all_worker_prompts(tmp_path):
    archive = make_tar_gz([("app.txt", "base\n", "file")])
    state = tmp_path / "calls.txt"
    prompts = tmp_path / "prompts"
    prompts.mkdir()
    check = "grep -q fixed app.txt"
    script = "\n".join([
        "set -e",
        f'n=0; [ -f "{state}" ] && n=$(cat "{state}"); n=$((n + 1)); echo "$n" > "{state}"',
        f'printf "%s\\n" "$8" > "{prompts}/$n.txt"',
        'if [ "$n" -eq 1 ]; then',
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"decision": "build", "summary": "planned", "plan": "fix app", "test_command": ""})}}),
        'elif [ "$n" -eq 2 ]; then',
        "printf 'broken\\n' > app.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "implemented broken"})}}),
        "else",
        "printf 'fixed\\n' > app.txt",
        event_line({"type": "text", "part": {"type": "text", "text": json.dumps({"outcome": "pr", "summary": "repaired"})}}),
        "fi",
        event_line({"type": "step_finish", "part": {"reason": "stop"}}),
    ])
    fake = write_fake_opencode(tmp_path / "fake-opencode", script)
    context = {
        "question": "Use A or B?",
        "summary": "Plan A is ready.",
        "messages": [{"who": "person", "name": "alex", "text": "B"}],
    }
    srv = FakeServer(base_task(check=check, context=context), archive)
    try:
        proc = run_worker(srv, tmp_path, {"OPENCODE_BIN": str(fake)})
    finally:
        srv.close()

    assert proc.returncode == 0, proc.stderr
    for number in (1, 2, 3):
        prompt = (prompts / f"{number}.txt").read_text()
        assert "Use A or B?" in prompt
        assert "Plan A is ready." in prompt
        assert "alex: B" in prompt
