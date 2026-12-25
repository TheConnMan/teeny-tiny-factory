"""Test-only launcher and Linux subreaper supervisor for self-host journeys."""
from __future__ import annotations

import os
import sys

if os.environ.get("TF_SELF_HOST_ACTIVE"):
    os.write(
        2,
        b"Refusing nested Tiny Factory self-host test: a child check cannot start another factory or worker.\n",
    )
    os._exit(86)

import ctypes
import hashlib
import hmac
import json
import select
import signal
import subprocess
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))


PR_SET_CHILD_SUBREAPER = 36


def local_github(path: Path, state_path: Path, issues):
    from support import SyntheticGitHub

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

        def create_pull(self, branch, base, title, body):
            result = super().create_pull(branch, base, title, body)
            self._dump()
            return result

        def merge(self, number, sha, base=None):
            result = super().merge(number, sha, base=base)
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

    return LocalGitHub(path, state_path, issues)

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

    from support import write_scripted_opencode

    opencode_bin = write_scripted_opencode(Path(config["worker_root"]) / "fake-opencode")
    cluster = LocalCluster(
        gate_url=gate_url,
        worker_script=config["worker_script"],
        work_root=config["worker_root"],
        state_path=config["cluster_state_path"],
        timeout_ms=config["worker_test_timeout_ms"],
        guard_env={**(config.get("worker_guard_env") or {}), "OPENCODE_BIN": str(opencode_bin)},
        marker=config["run_marker"],
    )
    github = local_github(config["repo_path"], config["github_state_path"], config["issues"])
    publisher = Publisher(github)
    engine_config = dict(
        TF_REPO=github.repo,
        TF_ALLOWED_LOGINS=config["allowed_logins"],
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


def _descendants(root_pid: int) -> set[int]:
    children = {}
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        pid = int(entry.name)
        stat = _proc_stat(pid)
        if stat:
            children.setdefault(stat[1], []).append(pid)
    found, stack = set(), [root_pid]
    while stack:
        parent = stack.pop()
        for child in children.get(parent, ()):
            if child not in found:
                found.add(child)
                stack.append(child)
    return found


def _set_subreaper():
    if not sys.platform.startswith("linux"):
        raise RuntimeError("The self-host supervisor requires Linux.")
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.prctl(PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) != 0:
        error = ctypes.get_errno()
        raise OSError(error, os.strerror(error))


def _supervisor_cleanup(factory, deadline_s: float, cleanup_budget_s: float, self_pid: int):
    start = time.monotonic()
    reaped = set()

    def reap():
        if factory is not None and factory.poll() is not None:
            reaped.add(factory.pid)
        for pid in _descendants(self_pid):
            stat = _proc_stat(pid)
            if not stat or stat[1] != self_pid:
                continue
            if factory is not None and pid == factory.pid:
                continue
            if stat[0] == "Z":
                try:
                    got, _status = os.waitpid(pid, os.WNOHANG)
                except (ChildProcessError, OSError):
                    got = 0
                if got:
                    reaped.add(got)

    if factory is not None and factory.poll() is None:
        try:
            os.kill(factory.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
    graceful_until = start + min(4.0, cleanup_budget_s / 2)
    while time.monotonic() < graceful_until:
        reap()
        if factory is None or factory.poll() is not None:
            break
        time.sleep(0.05)
    budget_end = start + cleanup_budget_s
    while time.monotonic() < budget_end:
        for pid in list(_descendants(self_pid)):
            stat = _proc_stat(pid)
            if stat and stat[0] != "Z":
                try:
                    os.kill(pid, signal.SIGKILL)
                except (ProcessLookupError, PermissionError):
                    pass
        reap()
        tree = _descendants(self_pid)
        if not tree and (factory is None or factory.poll() is not None):
            break
        time.sleep(0.05)
    for pid in list(_descendants(self_pid)):
        stat = _proc_stat(pid)
        if stat and stat[0] != "Z":
            try:
                os.kill(pid, signal.SIGKILL)
            except (ProcessLookupError, PermissionError):
                pass
    reap()
    if factory is not None:
        if factory.poll() is None:
            try:
                factory.kill()
            except OSError:
                pass
            try:
                factory.wait(timeout=1)
            except Exception:
                pass
        if factory.poll() is not None:
            reaped.add(factory.pid)
    reap()
    remaining = sorted(pid for pid in _descendants(self_pid) if _proc_stat(pid) is not None)
    return dict(
        reaped=sorted(reaped),
        remaining=remaining,
        all_gone=not remaining and (factory is None or factory.poll() is not None),
        cleanup_seconds=round(time.monotonic() - start, 3),
        cleanup_budget_s=cleanup_budget_s,
        deadline_s=deadline_s,
    )


def run_supervisor(report_path: str, deadline_s: float, cleanup_budget_s: float) -> int:
    _set_subreaper()
    self_pid = os.getpid()
    deadline = time.monotonic() + deadline_s
    report_path = Path(report_path)
    factory = None

    def reply(data: dict):
        sys.stdout.write(json.dumps(data) + "\n")
        sys.stdout.flush()

    def finish():
        data = _supervisor_cleanup(factory, deadline_s, cleanup_budget_s, self_pid)
        _write_json_atomic(report_path, data)
        return data

    try:
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                finish()
                return 0
            ready, _w, _x = select.select([sys.stdin], [], [], remaining)
            if not ready:
                finish()
                return 0
            line = sys.stdin.readline()
            if not line:
                finish()
                return 0
            message = json.loads(line)
            command = message.get("cmd")
            if command == "launch":
                if factory is not None:
                    reply(dict(ok=False, error="factory already launched"))
                    continue
                log_path = message.get("log")
                log = open(log_path, "ab") if log_path else subprocess.DEVNULL
                try:
                    factory = subprocess.Popen(
                        message["argv"],
                        cwd=message.get("cwd"),
                        env=message.get("env"),
                        stdin=subprocess.DEVNULL,
                        stdout=log,
                        stderr=subprocess.STDOUT,
                        start_new_session=True,
                    )
                finally:
                    if log_path:
                        log.close()
                reply(dict(ok=True, pid=factory.pid))
            elif command == "poll":
                reply(dict(ok=True, returncode=factory.poll() if factory else None))
            elif command == "cleanup":
                data = finish()
                reply(dict(ok=True, report=data))
                return 0
            else:
                reply(dict(ok=False, error="unknown supervisor command"))
    except Exception as exc:
        try:
            finish()
        except Exception:
            pass
        print(f"self-host supervisor failed: {type(exc).__name__}: {exc}", file=sys.stderr, flush=True)
        return 1


class SupervisedProcess:
    """Poll a factory launched by the dedicated supervisor process."""

    def __init__(self, supervisor, pid: int):
        self._supervisor = supervisor
        self.pid = pid
        self._returncode = None

    def poll(self):
        if self._returncode is None:
            reply = self._supervisor._request(dict(cmd="poll"), timeout=5)
            returncode = reply.get("returncode")
            if returncode is not None:
                self._returncode = int(returncode)
        return self._returncode


class SubreaperSupervisor:
    """Client for a dedicated Linux subreaper owning the disposable tree."""

    def __init__(self, *, marker: str, deadline_s: float, cleanup_budget_s: float,
                 report_path: Path | None = None):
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
        self._cleaned = False
        self._report = None
        if report_path is None:
            fd, path = tempfile.mkstemp(prefix="tf-self-host-supervisor-", suffix=".json")
            os.close(fd)
            self._owns_report = True
            report_path = Path(path)
        else:
            self._owns_report = False
        self.report_path = Path(report_path)
        env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "LANG": "C.UTF-8",
            "PYTHONDONTWRITEBYTECODE": "1",
        }
        self._process = subprocess.Popen(
            [
                sys.executable,
                "-B",
                str(Path(__file__).resolve()),
                "supervise",
                str(self.report_path),
                str(self.deadline_s),
                str(self.cleanup_budget_s),
            ],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env=env,
            text=True,
            bufsize=1,
        )

    def remaining(self) -> float:
        return max(0.0, self.deadline - time.monotonic())

    def timeout_ms(self, cap: int = 15000) -> int:
        return max(1000, min(cap, int(self.remaining() * 1000)))

    def check_deadline(self):
        if time.monotonic() >= self.deadline:
            raise TimeoutError(f"self-host journey exceeded {self.deadline_s:.0f}s")

    def _stderr_tail(self) -> str:
        try:
            if self._process.stderr:
                return self._process.stderr.read()[-2000:]
        except Exception:
            pass
        return ""

    def _request(self, message: dict, timeout: float = 10.0):
        if self._process.poll() is not None:
            raise RuntimeError(self._stderr_tail() or "self-host supervisor exited")
        try:
            self._process.stdin.write(json.dumps(message) + "\n")
            self._process.stdin.flush()
        except (BrokenPipeError, OSError) as exc:
            raise RuntimeError(f"self-host supervisor pipe closed: {exc}") from None
        ready, _w, _x = select.select([self._process.stdout], [], [], timeout)
        if not ready:
            raise TimeoutError("self-host supervisor did not respond")
        line = self._process.stdout.readline()
        if not line:
            raise RuntimeError(self._stderr_tail() or "self-host supervisor closed stdout")
        return json.loads(line)

    def launch(self, cmd, *, env, cwd, stdout, stderr=subprocess.STDOUT):
        self.check_deadline()
        log_path = getattr(stdout, "name", None)
        if not isinstance(log_path, (str, Path)):
            raise ValueError("self-host supervisor launch requires a log file")
        reply = self._request(dict(
            cmd="launch", argv=list(cmd), env=dict(env), cwd=str(cwd), log=str(log_path)
        ))
        if not reply.get("ok"):
            raise RuntimeError(reply.get("error", "self-host supervisor launch failed"))
        proc = SupervisedProcess(self, int(reply["pid"]))
        self.procs.append(proc)
        self.roots.append(proc.pid)
        return proc

    def cleanup(self):
        if self._cleaned:
            return self._report
        self._cleaned = True
        report = None
        errors = []
        if self._process.poll() is None:
            try:
                reply = self._request(dict(cmd="cleanup"), timeout=self.cleanup_budget_s + 5)
                report = reply.get("report")
            except Exception as exc:
                errors.append(repr(exc))
        try:
            self._process.wait(timeout=max(1.0, self.cleanup_budget_s + 2))
        except subprocess.TimeoutExpired:
            self._process.kill()
            try:
                self._process.wait(timeout=2)
            except Exception:
                pass
            errors.append("supervisor did not exit")
        if report is None and self.report_path.exists():
            try:
                report = json.loads(self.report_path.read_text(encoding="utf-8"))
            except Exception as exc:
                errors.append(repr(exc))
        if report is None:
            report = dict(
                reaped=[], remaining=[], all_gone=False, cleanup_seconds=0.0,
                cleanup_budget_s=self.cleanup_budget_s, deadline_s=self.deadline_s,
            )
        if errors:
            report["supervisor_error"] = errors
        if report.get("reaped"):
            self.reaped.update(report["reaped"])
        for stream in (self._process.stdin, self._process.stdout, self._process.stderr):
            try:
                if stream:
                    stream.close()
            except Exception:
                pass
        if self._owns_report:
            try:
                self.report_path.unlink()
            except OSError:
                pass
        self._report = report
        return report


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    if len(argv) == 3 and argv[0] == "factory":
        return run_factory(argv[1], argv[2])
    if len(argv) == 4 and argv[0] == "supervise":
        return run_supervisor(argv[1], float(argv[2]), float(argv[3]))
    print("usage: self_host_launcher.py factory CONFIG READY | supervise REPORT DEADLINE CLEANUP",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
