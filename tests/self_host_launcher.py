"""Test-only launcher and Linux subreaper supervisor for self-host journeys."""
from __future__ import annotations

import ctypes
import hashlib
import hmac
import json
import os
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from support import SyntheticGitHub  # noqa: E402

PR_SET_CHILD_SUBREAPER = 36


class LocalGitHub(SyntheticGitHub):
    """Synthetic tracker/code host that persists observable state for the test."""

    def __init__(self, path: Path, state_path: Path, issues):
        workflow_path = Path(path) / "tiny-factory.yaml"
        workflow = workflow_path.read_text(encoding="utf-8") if workflow_path.exists() else ""
        super().__init__(Path(path), issues=issues, workflow=workflow)
        self.state_path = Path(state_path)
        self._state_lock = threading.Lock()
        self._dump()

    def _dump(self):
        if not hasattr(self, "state_path"):
            return
        pull = None
        if self.branch:
            try:
                pull = self.pull()
            except Exception:
                pull = None
        data = dict(
            created=self.created,
            merged=self.merged,
            closed=self.closed,
            branch=self.branch,
            comment_calls=list(self.comment_calls),
            comment_rows=list(self.comment_rows),
            merge_calls=list(self.merge_calls),
            pull=pull,
            pulls=self.pulls() if self.created else [],
        )
        with self._state_lock:
            tmp = self.state_path.with_suffix(".tmp")
            tmp.write_text(json.dumps(data, sort_keys=True), encoding="utf-8")
            os.replace(tmp, self.state_path)

    def comment(self, number, body, marker, token=None):
        result = super().comment(number, body, marker, token)
        self._dump()
        return result

    def _request(self, method, path, **kwargs):
        result = super()._request(method, path, **kwargs)
        self._dump()
        return result

    def merge(self, number, sha):
        result = super().merge(number, sha)
        self._dump()
        return result

    def close(self, number, sha):
        result = super().close(number, sha)
        self._dump()
        return result

    def reopen(self, number):
        result = super().reopen(number)
        self._dump()
        return result

    def rerun(self, number, sha):
        result = super().rerun(number, sha)
        self._dump()
        return result


class LocalCluster:
    """Local scheduler adapter: launches exactly one candidate worker process."""

    def __init__(self, *, gate_url, worker_script, work_root, state_path,
                 timeout_ms, guard_env, marker):
        self.key = os.urandom(32)
        self.image = "trusted:self-test"
        self.gate_url = gate_url
        self.worker_script = Path(worker_script)
        self.work_root = Path(work_root)
        self.state_path = Path(state_path)
        self.timeout_ms = int(timeout_ms)
        self.guard_env = dict(guard_env or {})
        self.marker = marker
        self.started = {}
        self.launches = []
        self._lock = threading.RLock()
        self._dump()

    def token(self, job, attempt):
        return hmac.digest(self.key, f"{job}/{attempt}".encode(), "sha256").hex()

    def digest(self, job, attempt):
        return hashlib.sha256(self.token(job, attempt).encode()).hexdigest()

    def _dump(self):
        data = dict(launches=list(self.launches))
        with self._lock:
            tmp = self.state_path.with_suffix(".tmp")
            tmp.write_text(json.dumps(data, sort_keys=True), encoding="utf-8")
            os.replace(tmp, self.state_path)

    def start(self, job, attempt, deadline, image):
        key = (job, attempt)
        with self._lock:
            assert key not in self.started, f"duplicate local worker launch {key}"
            home = self.work_root / f"home-{job}-{attempt}"
            work = self.work_root / f"work-{job}-{attempt}"
            tmp = self.work_root / f"tmp-{job}-{attempt}"
            for path in (home, work, tmp):
                path.mkdir(parents=True, exist_ok=True)
            python_bin = str(Path(sys.executable).parent)
            env = {
                "PATH": os.pathsep.join(dict.fromkeys([python_bin, "/usr/local/bin", "/usr/bin", "/bin"])),
                "HOME": str(home),
                "TMPDIR": str(tmp),
                "LANG": "C.UTF-8",
                "PYTHONDONTWRITEBYTECODE": "1",
                "TF_INTERNAL": self.gate_url,
                "TF_GRANT": self.token(job, attempt),
                "TF_WORK_DIR": str(work),
                "TF_AGENT_TEST_TIMEOUT_MS": str(self.timeout_ms),
                "TF_LOG_INTERVAL_S": "0.1",
                "TF_SELF_HOST_RUN": self.marker,
                **self.guard_env,
            }
            cmd = [sys.executable, "-B", str(self.worker_script)]
            log_path = self.work_root / f"worker-{job}-{attempt}.log"
            with open(log_path, "ab") as log:
                proc = subprocess.Popen(
                    cmd,
                    cwd=str(work),
                    env=env,
                    stdin=subprocess.DEVNULL,
                    stdout=log,
                    stderr=subprocess.STDOUT,
                    start_new_session=True,
                )
            self.started[key] = proc
            self.launches.append(dict(
                job=job,
                attempt=attempt,
                command=cmd,
                cwd=str(work),
                home=str(home),
                work_dir=str(work),
                env_keys=sorted(env),
                pid=proc.pid,
                log=str(log_path),
            ))
            self._dump()

    def status(self, job, attempt):
        proc = self.started.get((job, attempt))
        if not proc:
            return "missing"
        return "running" if proc.poll() is None else "ended"

    def delete(self, job, attempt):
        with self._lock:
            proc = self.started.pop((job, attempt), None)
        if proc and proc.poll() is None:
            try:
                os.killpg(proc.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            try:
                proc.wait(timeout=2)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(proc.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                proc.wait(timeout=2)

    def cleanup(self):
        with self._lock:
            procs = list(self.started.values())
            self.started.clear()
        for proc in procs:
            if proc.poll() is None:
                try:
                    os.killpg(proc.pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
        for proc in procs:
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(proc.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                try:
                    proc.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    pass


def _write_json_atomic(path: Path, data: dict):
    tmp = path.with_suffix(path.suffix + ".tmp")
    tmp.write_text(json.dumps(data, sort_keys=True), encoding="utf-8")
    os.replace(tmp, path)


def run_factory(config_path: str, ready_path: str) -> int:
    config = json.loads(Path(config_path).read_text(encoding="utf-8"))
    from psycopg.rows import dict_row
    from psycopg_pool import ConnectionPool
    from threading import Event, Thread
    from werkzeug.serving import make_server

    from factory.engine import Engine
    from factory.gate import create_gate
    from factory.publish import Publisher
    from factory.store import Store
    from factory.web import create_app

    pool = ConnectionPool(config["database_url"], kwargs={"row_factory": dict_row},
                          min_size=1, max_size=4, timeout=5)
    store = Store(pool)
    gate_server = make_server("127.0.0.1", 0, create_gate(pool, {}), threaded=True)
    gate_thread = Thread(target=gate_server.serve_forever, daemon=True)
    gate_thread.start()
    gate_url = f"http://127.0.0.1:{gate_server.server_port}"

    cluster = LocalCluster(
        gate_url=gate_url,
        worker_script=config["worker_script"],
        work_root=config["worker_root"],
        state_path=config["cluster_state_path"],
        timeout_ms=config["worker_test_timeout_ms"],
        guard_env=config.get("worker_guard_env"),
        marker=config["run_marker"],
    )
    github = LocalGitHub(config["repo_path"], config["github_state_path"], config["issues"])
    publisher = Publisher(github)
    publisher._url = str(Path(config["repo_path"]))
    engine_config = dict(
        TF_REPO=github.repo,
        TF_ALLOWED_LOGINS=config["allowed_logins"],
        TF_SCRIPTED="true",
        TF_MODEL="synthetic/scripted",
    )
    engine = Engine(Store(pool), github, github, publisher, cluster, engine_config)

    web_server = make_server("127.0.0.1", 0, None, threaded=True)
    origin = f"http://127.0.0.1:{web_server.server_port}"
    web_server.app = create_app(engine, pool, dict(
        TF_ORIGINS=origin,
        TF_SECRETS_DIR=config["secrets_dir"],
        TF_REPO=github.repo,
    ))
    web_thread = Thread(target=web_server.serve_forever, daemon=True)
    web_thread.start()

    stop = Event()

    def loop(step, delay):
        while not stop.is_set():
            try:
                step()
            except BlockingIOError:
                pass
            except Exception as exc:
                print(f"factory {step.__name__} failed: {type(exc).__name__}: {exc}",
                      file=sys.stderr, flush=True)
            stop.wait(delay)

    def sync():
        engine.sync()

    def tick():
        engine.tick()

    threads = [
        Thread(target=loop, args=(sync, 0.15), daemon=True),
        Thread(target=loop, args=(tick, 0.05), daemon=True),
    ]
    for thread in threads:
        thread.start()

    def handle_signal(_signum, _frame):
        stop.set()

    signal.signal(signal.SIGTERM, handle_signal)
    signal.signal(signal.SIGINT, handle_signal)

    _write_json_atomic(Path(ready_path), dict(
        web_port=web_server.server_port,
        gate_port=gate_server.server_port,
        origin=origin,
        gate_url=gate_url,
        pid=os.getpid(),
    ))
    try:
        while not stop.wait(0.2):
            pass
    finally:
        stop.set()
        cluster.cleanup()
        for thread in threads:
            thread.join(1)
        for server in (web_server, gate_server):
            try:
                server.shutdown()
                server.server_close()
            except Exception:
                pass
        for thread in (web_thread, gate_thread):
            thread.join(2)
        pool.close()
    return 0


def _proc_stat(pid: int):
    try:
        raw = Path(f"/proc/{pid}/stat").read_text()
    except OSError:
        return None
    end = raw.rfind(")")
    if end < 0:
        return None
    fields = raw[end + 2:].split()
    if len(fields) < 2:
        return None
    return fields[0], int(fields[1])


class SubreaperSupervisor:
    """Reap the whole disposable process tree on success, failure and timeout."""

    def __init__(self, *, marker: str, deadline_s: float, cleanup_budget_s: float):
        if not sys.platform.startswith("linux"):
            raise RuntimeError("The self-host supervisor requires Linux.")
        self.marker = marker
        self.deadline_s = float(deadline_s)
        self.cleanup_budget_s = float(cleanup_budget_s)
        self.deadline = time.monotonic() + self.deadline_s
        self.pid = os.getpid()
        self.procs = []
        self.roots = []
        self.reaped = set()
        libc = ctypes.CDLL(None, use_errno=True)
        if libc.prctl(PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) != 0:
            error = ctypes.get_errno()
            raise OSError(error, os.strerror(error))

    def remaining(self) -> float:
        return max(0.0, self.deadline - time.monotonic())

    def timeout_ms(self, cap: int = 15000) -> int:
        return max(1000, min(cap, int(self.remaining() * 1000)))

    def check_deadline(self):
        if time.monotonic() >= self.deadline:
            raise TimeoutError(f"self-host journey exceeded {self.deadline_s:.0f}s")

    def launch(self, cmd, *, env, cwd, stdout, stderr=subprocess.STDOUT):
        self.check_deadline()
        proc = subprocess.Popen(
            cmd,
            env=env,
            cwd=str(cwd),
            stdin=subprocess.DEVNULL,
            stdout=stdout,
            stderr=stderr,
            start_new_session=True,
        )
        self.procs.append(proc)
        self.roots.append(proc.pid)
        return proc

    def _marker_pids(self):
        needle = f"TF_SELF_HOST_RUN={self.marker}".encode()
        pids = []
        for entry in Path("/proc").iterdir():
            if not entry.name.isdigit():
                continue
            pid = int(entry.name)
            if pid == self.pid:
                continue
            try:
                env = (entry / "environ").read_bytes().split(b"\0")
            except OSError:
                continue
            if needle in env:
                pids.append(pid)
        return pids

    def _descendants(self, roots):
        children = {}
        for entry in Path("/proc").iterdir():
            if not entry.name.isdigit():
                continue
            stat = _proc_stat(int(entry.name))
            if stat:
                children.setdefault(stat[1], []).append(int(entry.name))
        found, stack = set(), list(roots)
        while stack:
            parent = stack.pop()
            for child in children.get(parent, ()):
                if child not in found:
                    found.add(child)
                    stack.append(child)
        return found

    def _reap(self, pids):
        for proc in self.procs:
            if proc.poll() is not None:
                self.reaped.add(proc.pid)
        for pid in list(pids):
            try:
                reaped, _status = os.waitpid(pid, os.WNOHANG)
            except ChildProcessError:
                continue
            if reaped:
                self.reaped.add(pid)

    def cleanup(self):
        start = time.monotonic()
        targets = set()
        for proc in self.procs:
            if proc.poll() is None:
                try:
                    os.kill(proc.pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
        graceful_until = min(self.deadline, start + min(4.0, self.cleanup_budget_s / 2))
        while time.monotonic() < graceful_until:
            self._reap(targets)
            if all(proc.poll() is not None for proc in self.procs):
                break
            time.sleep(0.05)
        budget_end = start + self.cleanup_budget_s
        while time.monotonic() < budget_end:
            targets.update(self.roots)
            targets.update(self._descendants(self.roots))
            targets.update(self._marker_pids())
            for pid in list(targets):
                stat = _proc_stat(pid)
                if stat and stat[0] != "Z":
                    try:
                        os.kill(pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
            self._reap(targets)
            cards = [pid for pid in targets if _proc_stat(pid) and pid not in self.reaped]
            if not cards and all(proc.poll() is not None for proc in self.procs):
                break
            time.sleep(0.05)
        self._reap(targets)
        remaining = [pid for pid in targets if _proc_stat(pid) and pid not in self.reaped]
        for proc in self.procs:
            if proc.poll() is None:
                try:
                    proc.kill()
                except OSError:
                    pass
                try:
                    proc.wait(timeout=1)
                except Exception:
                    pass
                if proc.poll() is not None:
                    self.reaped.add(proc.pid)
        return dict(
            reaped=sorted(self.reaped),
            remaining=remaining,
            all_gone=not remaining and not any(_proc_stat(proc.pid) for proc in self.procs),
            cleanup_seconds=round(time.monotonic() - start, 3),
            cleanup_budget_s=self.cleanup_budget_s,
            deadline_s=self.deadline_s,
        )


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    if len(argv) == 3 and argv[0] == "factory":
        return run_factory(argv[1], argv[2])
    print("usage: self_host_launcher.py factory CONFIG READY", file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
