"""Isolated Kubernetes Job worker for tiny-factory (Python 3.11 stdlib only)."""

from __future__ import annotations

import base64
import difflib
import io
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path

EXCLUDED_DIRS = {".git", "__pycache__", ".pytest_cache", ".mypy_cache", ".ruff_cache", "node_modules", ".venv"}
EXCLUDED_NAMES = {".coverage", ".DS_Store"}
EXCLUDED_SUFFIXES = (".pyc", ".pyo")
TOOL_KINDS = {
    **dict.fromkeys(("read", "read_file", "view", "cat", "glob", "grep", "ls", "list"), "read"),
    **dict.fromkeys(("edit", "write", "apply_patch", "patch", "edit_file", "write_file"), "edit"),
    **dict.fromkeys(("bash", "shell", "run", "execute", "command"), "run"),
}
PROTECTED_PATHS = (".github/", "deploy/", "Dockerfile", "auth", "secret", "migration", "schema")
TEST_CI_PATH = re.compile(
    r"(?i)(^|[/_.-])(tests?|specs?|__tests__)([/_.-]|$)|Test\.[^.]+$|(^|/)(\.github|\.circleci|\.buildkite|\.gitlab|\.woodpecker)/|"
    r"(^|/)(\.gitlab-ci\.yml|\.travis\.yml|azure-pipelines\.yml|appveyor\.yml|Jenkinsfile|bitbucket-pipelines\.yml|\.drone\.yml|cloudbuild\.ya?ml)$")
IMPACT_ORDER = {"low": 0, "medium": 1, "high": 2}
REVIEW_VERDICTS = {"approve", "revise", "escalate"}
SOURCE_META = ".tiny-factory-meta.json"
SOURCE_META_KEY = "tiny-factory-meta"
SOURCE_META_MEMBER_KEY = "tiny-factory-meta-member"
_STOP = 0

def _classify_impact(diff_paths, added, deleted, executed_checks_passed, kind="", extra_protected=()):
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
    return "low", [f"{files} changed files and {total} changed lines within limits; {passed} check(s) passed."]

def _validate_review(data):
    if (not isinstance(data, dict) or data.get("verdict") not in REVIEW_VERDICTS or data.get("impact") not in IMPACT_ORDER
            or not isinstance(data.get("findings"), list) or not all(isinstance(item, str) for item in data["findings"])):
        raise ValueError("Review needs valid verdict, impact and findings.")
    return dict(verdict=data["verdict"], impact=data["impact"], findings=[" ".join(x.split())[:300] for x in data["findings"][:20]])

def _on_signal(signum: int, _frame: object) -> None:
    global _STOP
    _STOP = signum

def redact(text: str, grant: str) -> str:
    return text.replace(grant, "[redacted]") if grant and text else text

def cut(text: str, limit: int, grant: str = "") -> str:
    one = " ".join(redact(text, grant).split())
    return one if len(one) <= limit else one[:limit] + "..."

_PROSE_COMMAND = re.compile(
    r"^(?:please\s+)?(?:"
    r"(?:run|execute|use|invoke|try)(?:\s|:|$)|"
    r"(?:command|shell|bash|test\s+command|here|this|below|the\s+command\s+is|this\s+command\s+is)\s*[:=]|"
    r"here(?:'s|\s+is)\b|you\s+(?:should|can|may)\b|please\s+\w+|to\s+(?:run|test|check|verify)\b"
    r")",
    re.I,
)

def check_command(raw: str) -> str:
    cmd = raw.strip()
    if not cmd:
        return ""
    if cmd.startswith(("```", "~~~", "`")) or _PROSE_COMMAND.match(cmd):
        raise RuntimeError(f"Planner test_command must be executable shell only, not prose: {cut(cmd, 120)!r}")
    return cmd

def is_excluded(rel: str) -> bool:
    parts = rel.split("/")
    return any(p in EXCLUDED_DIRS or p.endswith(".egg-info") for p in parts) or parts[-1] in EXCLUDED_NAMES or parts[-1].endswith(EXCLUDED_SUFFIXES)

def safe_rel_path(repo: Path, rel: str, *, allow_excluded: bool = False) -> Path:
    parts = rel.split("/")
    if not rel or "\\" in rel or rel.startswith("/") or any(p in ("", ".", "..", ".git") for p in parts):
        raise ValueError(f"Unsafe path: {rel!r}")
    if not allow_excluded and is_excluded(rel):
        raise ValueError(f"Excluded path: {rel!r}")
    cur = repo
    for idx, part in enumerate(parts):
        cur = cur / part
        if cur.is_symlink() or (idx < len(parts) - 1 and cur.exists() and not cur.is_dir()):
            raise ValueError(f"Unsafe path component: {rel!r}")
    return cur

def unpack_source(archive_bytes: bytes, repo: Path) -> None:
    repo.mkdir(parents=True, exist_ok=True)
    root = repo.resolve()
    with tarfile.open(fileobj=io.BytesIO(archive_bytes), mode="r:gz") as tf:
        legacy_meta = (SOURCE_META_KEY not in tf.pax_headers
                       or tf.pax_headers.get(SOURCE_META_MEMBER_KEY) == "1")
        for m in tf.getmembers():
            if not (m.isfile() or m.isdir()):
                continue
            rel = m.name
            while rel.startswith("./"):
                rel = rel[2:]
            rel = rel.rstrip("/")
            if not rel or rel == "." or (legacy_meta and rel == SOURCE_META):
                continue
            try:
                dest = safe_rel_path(repo, rel, allow_excluded=True)
            except ValueError:
                continue
            if not dest.resolve(strict=False).is_relative_to(root):
                continue
            if m.isdir():
                dest.mkdir(parents=True, exist_ok=True)
            elif (src := tf.extractfile(m)) is not None:
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(src.read())
                os.chmod(dest, m.mode & 0o777)

def read_source_meta(archive_bytes: bytes) -> dict:
    try:
        with tarfile.open(fileobj=io.BytesIO(archive_bytes), mode="r:gz") as tf:
            if SOURCE_META_KEY in tf.pax_headers:
                raw = tf.pax_headers[SOURCE_META_KEY]
            else:
                matches = []
                for m in tf.getmembers():
                    rel = m.name
                    while rel.startswith("./"):
                        rel = rel[2:]
                    if rel.rstrip("/") == SOURCE_META and m.isfile():
                        matches.append(m)
                if not matches:
                    return {}
                if len(matches) != 1:
                    raise ValueError("Ambiguous source metadata.")
                src = tf.extractfile(matches[0])
                if src is None:
                    raise ValueError("Invalid source metadata.")
                raw = src.read()
    except (tarfile.TarError, OSError):
        return {}
    try:
        data = json.loads(raw.decode("utf-8") if isinstance(raw, bytes) else raw)
    except (TypeError, ValueError, UnicodeError):
        raise ValueError("Invalid source metadata.") from None
    if not isinstance(data, dict):
        raise ValueError("Invalid source metadata.")
    return data

def scan_repo(repo: Path, modes: dict[str, int] | None = None) -> dict[str, bytes]:
    files: dict[str, bytes] = {}
    for dirpath, dirnames, filenames in os.walk(repo, followlinks=False):
        dp = Path(dirpath)
        dirnames[:] = [d for d in sorted(dirnames) if not (dp / d).is_symlink() and not is_excluded((dp / d).relative_to(repo).as_posix())]
        for name in sorted(filenames):
            full = dp / name
            rel = full.relative_to(repo).as_posix()
            if not full.is_symlink() and full.is_file() and not is_excluded(rel):
                files[rel] = full.read_bytes()
                if modes is not None:
                    modes[rel] = full.stat().st_mode & 0o777
    return files

def restore_repo(repo: Path, snapshot: dict[str, bytes], modes: dict[str, int] | None = None) -> None:
    current, dirs = set(), set()
    for dirpath, dirnames, filenames in os.walk(repo, followlinks=False):
        dp = Path(dirpath)
        keep = []
        for d in sorted(dirnames):
            full, rel = dp / d, (dp / d).relative_to(repo).as_posix()
            if is_excluded(rel):
                continue
            if full.is_symlink():
                current.add(rel)
            else:
                keep.append(d)
                dirs.add(rel)
        dirnames[:] = keep
        for name in sorted(filenames):
            full = dp / name
            rel = full.relative_to(repo).as_posix()
            if not is_excluded(rel):
                current.add(rel)
    for rel in sorted(current - snapshot.keys()):
        path = repo / rel
        if path.is_dir() and not path.is_symlink():
            shutil.rmtree(path)
        else:
            path.unlink(missing_ok=True)
    for rel, data in snapshot.items():
        path = safe_rel_path(repo, rel)
        if path.is_symlink() or not path.is_file() or path.read_bytes() != data:
            if path.is_symlink() or path.is_file():
                path.unlink()
            elif path.is_dir():
                shutil.rmtree(path)
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        if modes and rel in modes:
            os.chmod(path, modes[rel])
    for rel in sorted(dirs, key=lambda r: r.count("/"), reverse=True):
        path = repo / rel
        if path.is_dir() and not any(path.iterdir()):
            path.rmdir()

def diff_files(baseline: dict[str, bytes], current: dict[str, bytes], setup_before: dict[str, bytes] | None = None, setup_after: dict[str, bytes] | None = None) -> dict[str, str | None]:
    eff = dict(current)
    if setup_before is not None and setup_after is not None:
        for rel in set(setup_before) | set(setup_after):
            if setup_before.get(rel) != setup_after.get(rel) and current.get(rel) == setup_after.get(rel):
                if rel in setup_before:
                    eff[rel] = setup_before[rel]
                else:
                    eff.pop(rel, None)
    return {rel: None if (new := eff.get(rel)) is None else base64.b64encode(new).decode("ascii") for rel in sorted(set(baseline) | set(eff)) if baseline.get(rel) != eff.get(rel)}

class Client:
    def __init__(self, base_url: str, grant: str, timeout: float = 30.0) -> None:
        self.base_url, self.grant, self.timeout = base_url.rstrip("/"), grant, timeout

    def req(self, method: str, path: str, payload: dict | None = None) -> bytes:
        headers = {"Authorization": f"Bearer {self.grant}"}
        body = json.dumps(payload).encode("utf-8") if payload is not None else None
        if body is not None:
            headers["Content-Type"] = "application/json"
        req = urllib.request.Request(f"{self.base_url}{path}", data=body, headers=headers, method=method)
        for attempt in range(5):
            try:
                with urllib.request.urlopen(req, timeout=self.timeout) as resp:
                    return resp.read()
            except urllib.error.HTTPError as exc:
                print(f"Gate {method} {path} returned HTTP {exc.code}", file=sys.stderr)
                if method != "GET" or exc.code < 500 or attempt == 4:
                    raise RuntimeError(f"{method} {path} HTTP {exc.code}") from None
            except (urllib.error.URLError, OSError) as exc:
                reason = getattr(exc, "reason", exc)
                print(f"Gate {method} {path}: {type(reason).__name__} errno={getattr(reason, 'errno', None)}", file=sys.stderr)
                if method != "GET" or attempt == 4:
                    raise RuntimeError(f"{method} {path} failed: {type(reason).__name__}") from None
            time.sleep(2 ** attempt)

    def log(self, kind: str, text: str) -> None:
        if cleaned := cut(text, 240, self.grant):
            try:
                self.req("POST", "/log", {"text": cleaned, "kind": kind})
            except Exception:
                pass

    def checkpoint(self, index: int, summary: str, files: dict[str, str | None], plan: str = "",
                   test_command: str = "", partial: bool = False, active: int | None = None,
                   cost_key: str | None = None, review_dirty: bool = False) -> None:
        self.req("POST", "/checkpoint", {
            "index": index, "summary": redact(summary, self.grant), "files": files,
            "plan": redact(plan, self.grant), "test_command": redact(test_command, self.grant),
            **({"partial": True} if partial else {}),
            **({"active": active} if active is not None else {}),
            **({"cost_key": cost_key} if cost_key is not None else {}),
            "review_dirty": bool(review_dirty),
        })

    def result(self, status: str, summary: str = "", question: str = "", files: dict | None = None, tested: list[str] | None = None, **extra) -> int:
        self.req("POST", "/result", {
            "status": status, "summary": redact(summary, self.grant), "question": redact(question, self.grant),
            "files": files or {}, "tested": [redact(item, self.grant) for item in (tested or [])],
            **{key: extra[key] for key in ("impact", "impact_reasons", "review", "checks", "repo_check_passed", "held_out_passed", "changed_files", "changed_lines") if key in extra},
        })
        return 0 if status != "failed" else 1

def clean_env(extra: dict[str, str] | None = None) -> dict[str, str]:
    env = {k: v for k, v in os.environ.items() if k not in ("TF_GRANT", "MODEL_TOKEN")}
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    return {**env, **(extra or {})}

def run_process(cmd: list[str], cwd: Path, env: dict[str, str], timeout_s: float, client: Client, name: str, on_line=None) -> tuple[int, str, str]:
    proc = subprocess.Popen(cmd, cwd=str(cwd), env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True, text=True, errors="replace")
    out_buf, err_buf, last_log = [], [], [time.monotonic()]
    interval = float(os.environ.get("TF_LOG_INTERVAL_S") or 60.0)

    def drain(stream, buf, cb=None):
        total = 0
        for line in stream:
            if cb:
                cb(line)
                last_log[0] = time.monotonic()
            if total < 262_144:
                buf.append(line[: 262_144 - total])
                total += len(buf[-1])

    threads = [threading.Thread(target=drain, args=a, daemon=True) for a in ((proc.stdout, out_buf, on_line), (proc.stderr, err_buf))]
    for t in threads:
        t.start()
    start, timed_out = time.monotonic(), False
    try:
        while proc.poll() is None:
            if _STOP:
                raise InterruptedError(f"terminated by signal {_STOP}")
            now = time.monotonic()
            if now - start >= timeout_s:
                timed_out = True
                break
            if now - last_log[0] >= interval:
                client.log("run", f"{name} is still running...")
                last_log[0] = now
            time.sleep(0.05)
    finally:
        if timed_out or proc.poll() is None:
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            proc.wait()
        for t in threads:
            t.join(timeout=5)
    if timed_out:
        raise TimeoutError(f"{name} timed out after {int(timeout_s)}s")
    return proc.returncode, "".join(out_buf), "".join(err_buf)

def write_opencode_config(home: Path, internal_url: str, grant: str, models: list[str]) -> Path:
    cfg_dir = home / ".config" / "opencode"
    cfg_dir.mkdir(parents=True, exist_ok=True)
    entries = {
        mid: {
            "name": mid,
            "tool_call": True, "reasoning": False, "attachment": False,
            "limit": {"context": 1000000, "output": 16384},
        }
        for raw in models if (mid := raw.strip())
    }
    cfg = {
        "$schema": "https://opencode.ai/config.json", "share": "disabled", "autoupdate": False, "snapshot": False, "lsp": False, "formatter": False,
        "permission": {"*": "allow", "webfetch": "deny", "websearch": "deny", "external_directory": "deny", "doom_loop": "deny"},
        "provider": {"factory": {"npm": "@ai-sdk/openai-compatible", "name": "Factory", "options": {"baseURL": f"{internal_url.rstrip('/')}/v1", "apiKey": grant}, "models": entries}},
    }
    path = cfg_dir / "opencode.json"
    with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), "w", encoding="utf-8") as fh:
        json.dump(cfg, fh, indent=2)
    return path

def extract_json(text: str, key: str | None = None) -> dict | None:
    dec, idx, last, preferred = json.JSONDecoder(), 0, None, None
    while (pos := text.find("{", idx)) != -1:
        try:
            val, end = dec.raw_decode(text, pos)
            if isinstance(val, dict):
                last = val
                if key is None or key in val:
                    preferred = val
            idx = end
        except json.JSONDecodeError:
            idx = pos + 1
    return preferred or last

def _clean_repo_path(text: object) -> str:
    s = re.sub(r"^cd\s+(?:/tmp/tf-worker-[^/\s]+/repo|/work/repo)\s*&&\s*", "", str(text or ""))
    return re.sub(r"(?:/tmp/tf-worker-[^/\s]+/repo|/work/repo)/?", "", s)

def _step_prose(text: str) -> str:
    data = next((d for k in ("decision", "outcome", "verdict")
                 if isinstance(d := extract_json(text, k), dict) and k in d), {})
    return next((v.strip() for f in ("question", "reason", "summary", "verdict", "outcome", "decision")
                 if isinstance(v := data.get(f), str) and v.strip()), "")

def _map_event(ev: dict, texts: list[str], state: dict) -> tuple[str, str] | None:
    typ, part = str(ev.get("type") or ""), ev.get("part") if isinstance(ev.get("part"), dict) else ev
    if typ == "step_finish" and part.get("reason") == "stop":
        state["saw_stop"] = True
        return None
    if typ == "error":
        err = ev.get("error") if isinstance(ev.get("error"), dict) else {}
        msg = str(err.get("message") or (err.get("data") or {}).get("message") or ev.get("message") or "opencode error")
        state.setdefault("error", msg)
        return ("raw", msg)
    text = part.get("text") or ev.get("text") or ""
    if (typ in ("text", "assistant") or part.get("type") == "text") and isinstance(text, str) and text.strip():
        texts.append(text[:262_144])
        del texts[:-32]
        return ("say", _step_prose(text) or text)
    if typ in ("tool_use", "tool", "tool_call") or part.get("type") == "tool":
        tool = str(part.get("tool") or part.get("name") or ev.get("tool") or "tool").lower()
        st = part.get("state") if isinstance(part.get("state"), dict) else {}
        inp = st.get("input") or part.get("input") or ev.get("input") or {}
        inp = inp if isinstance(inp, dict) else {}
        target = inp.get("filePath") or inp.get("file_path") or inp.get("path") or inp.get("file") or inp.get("pattern") or ""
        cmd = inp.get("command") or inp.get("cmd") or ""
        target, cmd = _clean_repo_path(target), _clean_repo_path(cmd)
        kind = TOOL_KINDS.get(tool, "raw")
        return ("run", f"Ran {cut(str(cmd or 'command'), 90)}") if kind == "run" else (kind, f"{'Read' if kind == 'read' else 'Edited' if kind == 'edit' else tool} {target or cmd or 'files'}".strip())
    return ("say", text) if typ in ("reasoning", "thinking") and isinstance(text, str) and text.strip() else None

def call_opencode(client: Client, repo: Path, home: Path, model: str, prompt: str, role: str, deadline: float | None = None, timeout_s: float | None = None) -> dict:
    opencode_bin = os.environ.get("OPENCODE_BIN", "opencode")
    if timeout_s is None or timeout_s <= 0:
        timeout_s = float(os.environ.get("TF_AGENT_OPENCODE_TIMEOUT_MS") or 1_800_000.0) / 1000.0
    else:
        timeout_s = float(timeout_s)
    mid = model.strip()
    env = clean_env({"HOME": str(home), "OPENCODE_DISABLE_AUTOUPDATE": "1", "OPENCODE_DISABLE_MODELS_FETCH": "1", "OPENCODE_DISABLE_FREE_MODELS": "1", "OPENCODE_RIPGREP_PATH": "/usr/bin/rg", "TMPDIR": "/tmp"})
    cur_prompt = (
        "You are working on an isolated source snapshot. The factory handles Git, credentials, "
        "branches, commits, pushing and PR creation outside this container. Never run git or gh. "
        "Leave edited files on disk. Follow the current step and its requested outcome. "
        "A missing .git directory is expected. Only choose no_pr when the requested "
        "code change is unnecessary. If blocked, put the key fact, a recommendation and one "
        "alternative in the question field. Ask for one decision in under 80 words.\n\n" + prompt
    )
    key = "decision" if role == "planner" else "verdict" if role == "reviewer" else "outcome"
    allowed = {
        "decision": ("build", "question", "no_pr"),
        "outcome": ("pr", "question", "no_pr", "continue"),
        "verdict": ("approve", "revise", "escalate"),
    }[key]
    cfg_path = None
    try:
        cfg_path = write_opencode_config(home, getattr(client, "base_url", ""), client.grant, [model])
        for attempt in range(2):
            cmd = [opencode_bin, "run", "--standalone", "--format", "json", "--auto"] + (["-m", f"factory/{mid}"] if mid else []) + [cur_prompt]
            texts, state = [], {"saw_stop": False}

            def on_line(line: str) -> None:
                if not (s := line.strip()):
                    return
                try:
                    ev = json.loads(s)
                except json.JSONDecodeError:
                    client.log("raw", s)
                    return
                if isinstance(ev, dict) and (mapped := _map_event(ev, texts, state)):
                    client.log(*mapped)

            attempt_timeout = timeout_s if deadline is None else min(timeout_s, max(0.001, float(deadline) - time.time()))
            code, _out, err = run_process(cmd, repo, env, attempt_timeout, client, "opencode", on_line=on_line)
            if state.get("error"):
                raise RuntimeError(f"opencode error: {cut(state['error'], 300, client.grant)}")
            if code != 0:
                raise RuntimeError(f"opencode exited with {code}: {cut(err, 300, client.grant)}")
            if not state["saw_stop"]:
                raise RuntimeError("opencode ended without a final stop step")
            parsed = extract_json("\n".join(texts), key)
            val = str(parsed.get(key) or "").strip().lower().replace("-", "_") if isinstance(parsed, dict) else ""
            if isinstance(parsed, dict) and key in parsed and val in allowed:
                parsed[key] = val
                return parsed
            issue = "malformed JSON" if not isinstance(parsed, dict) or key not in parsed else f"invalid {key} {parsed.get(key)!r}"
            if attempt == 0:
                client.log("say", f"{role} returned {issue}, asking for repair.")
                cur_prompt = ( f"Return ONLY the JSON object for this {role} response with {key} set to one of " f"{'|'.join(allowed)}:\n" + "\n".join(texts)[-12000:] )
            else:
                raise RuntimeError(f"model returned {issue} from {role}")
    finally:
        if cfg_path:
            cfg_path.unlink(missing_ok=True)

def _check_early(ans: dict, key: str, ok_val: str, role: str) -> tuple[str, str, str] | None:
    val = str(ans.get(key) or "").strip().lower().replace("-", "_")
    if not val:
        raise RuntimeError(f"{role} returned missing {key}.")
    if val == "question":
        q = str(ans.get("question") or "").strip()
        if not q:
            raise RuntimeError(f"{role} asked a question without a question.")
        return ("question", str(ans.get("summary") or ""), q)
    if val == "no_pr":
        reason = str(ans.get("reason") or ans.get("summary") or "").strip()
        if not reason:
            raise RuntimeError(f"{role} declined without a reason.")
        return ("no_pr", reason, "")
    if val != ok_val:
        raise RuntimeError(f"{role} returned unknown {key} {val!r}")
    return None

def execute_task(client: Client, work_dir: Path) -> int:
    task = json.loads(client.req("GET", "/task").decode("utf-8"))
    deadline = task.get("deadline")
    kind, check_cmd, steps = (task.get("kind") or "").strip(), (task.get("check") or "").strip(), task.get("steps") or []
    is_check = lambda s: s.get("key") == "check" or (s.get("name", "").strip().lower() == "check" and not s.get("do", "").strip())
    is_review = lambda s: s.get("review") is True or s.get("name", "").strip().lower() == "pr review"
    repo, home, tested = work_dir / "repo", Path(os.environ.get("HOME") or str(work_dir / "home")), []
    executed, eval_repo = [], [None]
    source = client.req("GET", "/source")
    unpack_source(source, repo)
    source_meta = read_source_meta(source)
    held_out = task.get("held_out_files") if kind == "eval" and isinstance(task.get("held_out_files"), dict) else {}
    for rel in held_out:
        path = safe_rel_path(repo, rel)
        if path.is_symlink() or path.is_file():
            path.unlink()
    baseline = scan_repo(repo)
    cp = task.get("checkpoint") if isinstance(task.get("checkpoint"), dict) else None
    start_index, summary = (int(cp.get("index") or 0), str(cp.get("summary") or "")) if cp else (0, "")
    completed = start_index
    review_dirty = bool((cp or {}).get("review_dirty") or task.get("review_dirty"))
    live_active = cp.get("active") if cp and type(cp.get("active")) is int else None
    check_key = next((k for k in ("test_command", "check_command", "check") if cp and k in cp), None)
    cp_has_check = check_key is not None
    plan = str(cp.get("plan") or summary or "") if cp else ""
    planner_cmd = str(cp.get(check_key) or "") if check_key else ""
    if cp and start_index > 0 and not check_cmd and not cp_has_check:
        raise RuntimeError("Checkpoint is missing the selected check command; cannot safely resume.")
    if cp and isinstance(cp.get("files"), dict):
        for rel, encoded in cp["files"].items():
            path = safe_rel_path(repo, rel)
            if encoded is None:
                if not path.is_symlink():
                    path.unlink(missing_ok=True)
            else:
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(base64.b64decode(encoded))
        client.log("say", f"Resumed from checkpoint at step {start_index}.")

    def task_timeout(key, env_name, default_ms):
        value = task.get(key)
        if isinstance(value, (int, float)) and not isinstance(value, bool) and value > 0:
            return float(value)
        return float(os.environ.get(env_name) or default_ms) / 1000.0

    check_timeout_s = task_timeout("check_timeout", "TF_AGENT_TEST_TIMEOUT_MS", 600_000.0)
    step_timeout_s = task_timeout("step_timeout", "TF_AGENT_OPENCODE_TIMEOUT_MS", 1_800_000.0)

    def run_sh(c, lbl, env_extra=None):
        timeout = check_timeout_s if deadline is None else min(check_timeout_s, max(0.001, float(deadline) - time.time()))
        rc, o, e = run_process(["sh", "-c", c], repo, clean_env(env_extra), timeout, client, lbl)
        return rc == 0, o + (("\n" if o and not o.endswith("\n") else "") + e if e.strip() else "")
    setup_cmd = (task.get("setup") or "").strip()
    setup_before, setup_after = (scan_repo(repo), None) if setup_cmd else (None, None)
    if setup_cmd:
        client.log("run", "Running setup.")
        ok, out = run_sh(setup_cmd, "setup")
        if not ok:
            raise RuntimeError(f"Setup failed: {cut(out[-500:], 300, client.grant)}")
        setup_after = scan_repo(repo)

    current_diff = lambda: diff_files(baseline, scan_repo(repo), setup_before, setup_after)
    source_baseline = None
    if isinstance(source_meta.get("baseline"), dict):
        try:
            source_baseline = {
                rel: base64.b64decode(data, validate=True)
                for rel, data in source_meta["baseline"].items() if isinstance(data, str)
            }
        except ValueError:
            source_baseline = None
    impact_floor = max(
        (value for value in (source_meta.get("prior_impact"), task.get("prior_impact")) if value in IMPACT_ORDER),
        key=IMPACT_ORDER.get, default="low",
    )

    def cumulative_for(files: dict) -> tuple[dict, dict]:
        if source_baseline is None:
            return files, baseline
        final = dict(baseline)
        for rel, encoded in files.items():
            if encoded is None:
                final.pop(rel, None)
            else:
                final[rel] = base64.b64decode(encoded)
        return diff_files(source_baseline, final), source_baseline

    def check_env() -> dict[str, str]:
        return {"TF_CHANGED_FILES": "\n".join(sorted(current_diff()))}

    def checkpoint_partial() -> None:
        if completed > 0:
            try:
                client.checkpoint(completed, summary, current_diff(), plan, planner_cmd, partial=True,
                                  active=live_active, cost_key="progress", review_dirty=review_dirty)
            except Exception:
                pass

    def finish_early(early: tuple[str, str, str]) -> int:
        pending = current_diff()
        if pending:
            paths = ", ".join(sorted(pending))
            return client.result("failed", summary=f"Unpublished edits in {paths}; {early[0]} cannot accept them. The change was not published.", tested=tested)
        return client.result(early[0], summary=early[1], question=early[2], tested=tested)

    def implementer_answer(ans, ok_val):
        nonlocal summary
        if isinstance(ans.get("tested"), list):
            tested.extend(f"model-reported (unverified): {x}" for x in ans["tested"])
        early = _check_early(ans, "outcome", ok_val, "implementer")
        if not early:
            summary = str(ans.get("summary") or summary)
        return early

    def run_check(cmd: str, ticket: str = "", repair: bool = False, label: str = "Check") -> tuple[str, str, str] | None:
        nonlocal review_dirty
        if not cmd:
            review_dirty = False
            return None
        for attempt in range(3 if repair else 1):
            ok, output = run_sh(cmd, "check", check_env())
            client.log("run", f"Ran {cut(cmd, 80)}: {'passed' if ok else 'failed'}")
            if ok:
                tested.append(f"ran `{cmd}`: passed")
                if cmd not in executed:
                    executed.append(cmd)
                review_dirty = False
            if kind == "eval":
                eval_repo[0] = ok
                return None
            if ok:
                return None
            if not repair or attempt == 2:
                raise RuntimeError(f"{label} failed: `{cut(cmd, 300)}`: {cut(output, 600, client.grant)}")
            client.log("say", f"Tests failed, asking implementer to repair ({attempt + 1}/2).")
            prompt = (
                f"The test command `{cmd}` failed. Fix the cause and reply with JSON: outcome (pr|question|no_pr), summary, question, reason, tested. "
                f"Current-run edits are pending changes relative to the base; keep them.\n"
                f"Prior summary: {summary or '(none)'}\nPlan:\n{plan or '(none)'}\n\n"
                f"Output:\n{output[-4000:]}\n\nTicket:\n{ticket}"
            )
            before = current_diff()
            ans = call_opencode(client, repo, home, task["default_model"], prompt, "implementer", deadline=deadline, timeout_s=step_timeout_s)
            if current_diff() != before:
                review_dirty = True
            if early := _check_early(ans, "outcome", "pr", "implementer"):
                return early
        return None

    def diff_counts(files: dict, base: dict | None = None) -> tuple[int, int]:
        old_base = baseline if base is None else base
        added = deleted = 0
        for rel, encoded in files.items():
            old = old_base.get(rel, b"").decode("utf-8", "replace").splitlines()
            new = (base64.b64decode(encoded) if encoded is not None else b"").decode("utf-8", "replace").splitlines()
            for tag, i1, i2, j1, j2 in difflib.SequenceMatcher(None, old, new).get_opcodes():
                deleted += i2 - i1 if tag in ("replace", "delete") else 0
                added += j2 - j1 if tag in ("replace", "insert") else 0
        return added, deleted

    def impact_for(files: dict) -> tuple[str, list[str]]:
        cumulative, cbase = cumulative_for(files)
        added, deleted = diff_counts(cumulative, cbase)
        impact, reasons = _classify_impact(
            sorted(cumulative), added, deleted, len(executed), kind, task.get("extra_protected") or ())
        if IMPACT_ORDER[impact_floor] > IMPACT_ORDER[impact]:
            reasons = list(reasons) + [f"Prior impact floor is {impact_floor}."]
            impact = impact_floor
        return impact, reasons

    if kind == "check":
        run_check(check_cmd)
        return client.result("pr", summary="Check passed." if check_cmd else "No check command configured.", tested=tested)

    try:
        ticket = f"#{task.get('number', 0)}: {task.get('title', '')}\n\n{task.get('body') or ''}"
        if task.get("request"):
            ticket += f"\n\nRequest:\n{task['request']}"
        if kind == "conflict" and task.get("conflict_files"):
            ticket += f"\n\nConflicting files: {', '.join(task['conflict_files'])}"
        for label, field in (("Prior question", "prior_question"), ("Prior summary", "prior_summary")):
            if task.get(field):
                ticket += f"\n\n{label}:\n{task[field]}"
        if recent := task.get("recent_messages"):
            lines = [f"{m.get('name') or m.get('who', '')}: {m.get('text', '')}" for m in recent]
            ticket += "\n\nRecent conversation:\n" + "\n".join(lines)
        review_index = next((i for i, s in enumerate(steps) if is_review(s)), None)
        review_step = steps[review_index] if review_index is not None else None
        impl_index = next((i for i, s in enumerate(steps) if not is_check(s) and not is_review(s) and not s.get("read_only")), 0)
        check_index = next((i for i, s in enumerate(steps) if is_check(s)), len(steps) - 1)
        totals = task.get("step_totals") if isinstance(task.get("step_totals"), dict) else {}
        seqs = [int(key.split(":")[0]) for key in totals
                if isinstance(key, str) and re.fullmatch(r"\d+:\d+", key)]
        cost_seq = max(seqs, default=len(steps))

        def progress(active: int, cost_key: str = "progress") -> None:
            nonlocal live_active
            live_active = active
            client.checkpoint(completed, summary, current_diff(), plan, planner_cmd, partial=True,
                              active=active, cost_key=cost_key, review_dirty=review_dirty)

        def close_cost(step_i: int, active: int) -> None:
            nonlocal cost_seq
            cost_seq += 1
            progress(active, f"{cost_seq}:{step_i}")

        def call_readonly(step, prompt, role, model):
            before_modes = {}
            before = scan_repo(repo, before_modes)
            ans = call_opencode(client, repo, home, model, prompt, role, deadline=deadline, timeout_s=step_timeout_s)
            after_modes = {}
            if (scan_repo(repo, after_modes) != before or after_modes != before_modes or any(p.is_symlink() for p in repo.rglob("*"))):
                restore_repo(repo, before, before_modes)
                client.log("say", f"Read-only step {step.get('name', '')} modified files; reverted.")
            return ans

        def run_review(files: dict) -> dict:
            review_files, review_base = cumulative_for(files)
            paths = sorted(review_files)
            det_impact, reasons = impact_for(files)
            model = review_step.get("model") or task.get("review_model") or task["default_model"]
            chunks = []
            for rel, enc in sorted(review_files.items()):
                old = review_base.get(rel, b"").decode("utf-8", "replace").splitlines(True)
                new = (base64.b64decode(enc) if enc is not None else b"").decode("utf-8", "replace").splitlines(True)
                chunks.append((rel, "".join(difflib.unified_diff(old, new, fromfile=f"a/{rel}", tofile=f"b/{rel}"))))
            full_diff = "".join(chunk for _, chunk in chunks)
            if len(full_diff) > 16000:
                omitted_paths, used = [], 0
                for rel, chunk in chunks:
                    if used + len(chunk) > 16000:
                        omitted_paths.append(rel)
                    used += len(chunk)
                omitted_bytes = len(full_diff[16000:].encode("utf-8"))
                preview = full_diff[:16000]
                preview += (f"\n\n[Diff truncated: {omitted_bytes} bytes omitted for: "
                            f"{', '.join(omitted_paths)}]")
            else:
                preview = full_diff
            prompt = (
                f"PR reviewer in {repo} (read-only).\nStep: {review_step.get('name', 'PR Review')}\nDo: {review_step.get('do', '')}\n"
                f"Deterministic impact: {det_impact} ({'; '.join(reasons)}).\nChanged paths: {', '.join(paths)}\n"
                f"Diff:\n{preview}\n\nTicket:\n{ticket}\n\n"
                "Flag unverified external API endpoints, silent exception swallowing, code minification or line-packing, "
                "and tests that assert source substrings instead of behavior.\n\nReply with ONLY strict JSON: "
                "{\"verdict\":\"approve|revise|escalate\",\"impact\":\"low|medium|high\",\"findings\":[\"short finding\"]}."
            )
            ans = call_readonly(review_step, prompt, "reviewer", model)
            try:
                return {**_validate_review(ans), "model": model}
            except ValueError as exc:
                raise RuntimeError(f"Reviewer returned invalid JSON: {exc}") from None

        def finalize(initial_review=None) -> int:
            nonlocal summary, review_dirty, impact_floor
            final_files = current_diff()
            if not final_files:
                if kind == "message":
                    return client.result("no_pr", summary=summary or "No files changed.", tested=tested)
                raise RuntimeError("Implementer reported a PR but changed no files.")
            impact, reasons = impact_for(final_files)
            if initial_review:
                impact_floor = max(impact_floor, initial_review["impact"], key=IMPACT_ORDER.get)
            review = initial_review
            reviewed = initial_review is not None and reviewed_files == final_files or review_step is None
            for revision in range(2):
                if not reviewed:
                    if review_step:
                        progress(review_index)
                        review = run_review(final_files)
                        impact_floor = max(impact_floor, review["impact"], key=IMPACT_ORDER.get)
                        close_cost(review_index, review_index if review["verdict"] != "revise" or revision else impl_index)
                    else:
                        review = None
                reviewed = False
                if not review or review["verdict"] != "revise" or revision:
                    break
                client.log("say", "Reviewer requested revision; asking implementer to repair once.")
                findings = "\n".join(f"- {item}" for item in review["findings"]) or "(none)"
                prompt = (
                    "The PR reviewer requested changes. Fix the findings and reply with JSON: "
                    "outcome (pr|question|no_pr), summary, question, reason, tested. Current-run edits are pending changes relative to the base; keep them.\n"
                    f"Findings:\n{findings}\nPrior summary: {summary or '(none)'}\nPlan:\n{plan or '(none)'}\n\nTicket:\n{ticket}"
                )
                progress(impl_index)
                before_repair = current_diff()
                ans = call_opencode(client, repo, home, task["default_model"], prompt, "implementer", deadline=deadline, timeout_s=step_timeout_s)
                if current_diff() != before_repair:
                    review_dirty = True
                close_cost(impl_index, check_index)
                if early := implementer_answer(ans, "pr"):
                    return finish_early(early)
                if early := run_check(check_cmd or planner_cmd, ticket, repair=False, label="Review check"):
                    return finish_early(early)
                review_dirty = False
                final_files = current_diff()
                if not final_files:
                    raise RuntimeError("Implementer reported a PR but changed no files.")
                impact, reasons = impact_for(final_files)
                close_cost(check_index, review_index)
            if review:
                if IMPACT_ORDER[review["impact"]] > IMPACT_ORDER[impact]:
                    reasons = list(reasons) + [f"Reviewer raised impact to {review['impact']}."]
                impact = max(impact, review["impact"], impact_floor, key=IMPACT_ORDER.get)
            if review and review["verdict"] == "revise":
                findings = "\n".join(f"- {item}" for item in review["findings"]) or "(none)"
                question = ("The PR reviewer still requested changes after one repair; decide whether to continue.\n"
                            + findings)
                return client.result("question", summary=summary, question=question, tested=tested,
                                     impact=impact, impact_reasons=reasons, review=review)
            extra = {"impact": impact, "impact_reasons": reasons, "checks": executed, **({"review": review} if review else {})}
            if kind == "eval":
                cmd = check_cmd or planner_cmd
                if eval_repo[0] is None:
                    eval_repo[0] = run_sh(cmd, "check")[0] if cmd else False
                added, deleted = diff_counts(final_files)
                for rel, encoded in held_out.items():
                    path = safe_rel_path(repo, rel)
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_bytes(base64.b64decode(encoded, validate=True))
                held_passed = run_sh(cmd, "held-out")[0] if cmd else not held_out
                extra.update(repo_check_passed=bool(eval_repo[0]), held_out_passed=held_passed,
                             changed_files=len(final_files), changed_lines=added + deleted)
            return client.result("pr", summary=summary, files=final_files, tested=tested, **extra)

        review = reviewed_files = None
        if kind == "conflict":
            targets = list(task.get("conflict_files") or []) or [r for r, d in scan_repo(repo).items() if b"<<<<<<< " in d and b">>>>>>> " in d]
            progress(impl_index)
            if targets:
                prompt = (
                    f"Implementer in {repo}.\nResolve only the merge conflicts in: {', '.join(targets)}. "
                    "Preserve both sides' intent cleanly and leave no conflict markers. Do not make unrelated changes. "
                    "Verify only with fast syntax/boundary checks or conflict-marker absence; do not run full test suites because Check and CI handle test verification.\n\n"
                    f"Ticket:\n{ticket}\n\nReply with JSON: outcome (pr|question|no_pr), summary, question, reason, tested."
                )
                ans = call_opencode(client, repo, home, task["default_model"], prompt, "implementer", deadline=deadline, timeout_s=step_timeout_s)
                if early := implementer_answer(ans, "pr"):
                    return finish_early(early)
            if early := run_check(check_cmd, ticket, repair=True, label="Conflict check"):
                return finish_early(early)
            if not summary.strip():
                summary = f"Resolved conflicts in {', '.join(targets)}."
            close_cost(impl_index, review_index if review_index is not None else impl_index)
            return finalize()
        saw_check = any(is_check(s) for s in steps[:start_index])
        for i in range(start_index, len(steps)):
            step = steps[i]
            if is_review(step):
                reviewed_files = current_diff()
                review = run_review(reviewed_files)
            elif is_check(step):
                saw_check = True
                cmd = check_cmd or planner_cmd
                if early := run_check(cmd, ticket, repair=True):
                    return finish_early(early)
                if not summary.strip():
                    summary = "Tests passed." if cmd else "No check command configured."
            elif step.get("read_only"):
                prompt = f"Planner in {repo} (read-only).\nStep: {step.get('name', 'Plan')}\nDo: {step.get('do', '')}\nPrior:\n{plan or '(none)'}\n\nTicket:\n{ticket}\n\nReply with JSON: decision (build|question|no_pr), summary, plan, test_command, question, reason.\ntest_command must contain only executable shell, with no prose or markdown wrapper. test_command must run the repository's full relevant test and lint suite; never narrow it to a single -k test filter or omit tests."
                ans = call_readonly(step, prompt, "planner", step.get("model") or task["default_model"])
                if early := _check_early(ans, "decision", "build", "planner"):
                    return finish_early(early)
                plan, summary, planner_cmd = str(ans.get("plan") or plan), str(ans.get("summary") or summary), check_command(str(ans.get("test_command") or planner_cmd))
            else:
                later = [s["name"] for s in steps[i+1:] if not is_check(s) and not is_review(s) and not s.get("read_only")]
                outcome = "continue" if later else "pr"
                scope = ("Later: " + ", ".join(later) + ". Do only this step. If asked to write failing tests, " "leave production unchanged and report the observed failure.") if later else "Finish the change for publication."
                prior = f"Prior work in this run: {summary}. Edits already made here count toward this PR, not the base."
                if cp and start_index > 0:
                    prior += " Partial edits from the previous failed run were restored; continue from them and finish cleanly."
                prior += ' If prior-step edits on disk already satisfy the plan, return outcome: "pr" (or "continue" if later edit steps remain), never "no_pr".'
                prompt = f"Implementer in {repo}.\n{scope}\n{prior}\nStep: {step.get('name', 'Implement')}\nDo: {step.get('do', '')}\nPlan:\n{plan or '(none)'}\n\nTicket:\n{ticket}\n\nReply with JSON: outcome ({outcome}|question|no_pr), summary, question, reason, tested."
                ans = call_opencode(client, repo, home, step.get("model") or task["default_model"], prompt, "implementer", deadline=deadline, timeout_s=step_timeout_s)
                if early := implementer_answer(ans, outcome):
                    return finish_early(early)
            completed = i + 1
            active = i + 1
            if completed == len(steps):
                active = impl_index if review and review["verdict"] == "revise" else i
            live_active = active
            client.checkpoint(completed, summary, current_diff(), plan, planner_cmd, active=active,
                              review_dirty=review_dirty)
        force_check = bool(cp) and (review_dirty or start_index >= len(steps))
        if (force_check or not saw_check) and (early := run_check(check_cmd or planner_cmd, ticket, repair=True)):
            return finish_early(early)
        return finalize(review)
    except Exception:
        checkpoint_partial()
        raise

def main() -> int:
    global _STOP
    _STOP = 0
    signal.signal(signal.SIGTERM, _on_signal)
    signal.signal(signal.SIGINT, _on_signal)
    internal, grant = os.environ.get("TF_INTERNAL", "").strip(), os.environ.pop("TF_GRANT", "").strip()
    if not internal or not grant:
        print("TF_INTERNAL and TF_GRANT must be set", file=sys.stderr)
        return 1
    client = Client(internal, grant)
    def heartbeat():
        while not finished.wait(30):
            try:
                client.req("POST", "/heartbeat", {})
            except (RuntimeError, OSError):
                continue

    finished = threading.Event()
    threading.Thread(target=heartbeat, daemon=True).start()
    explicit_work = os.environ.get("TF_WORK_DIR", "").strip()
    try:
        if explicit_work:
            Path(explicit_work).mkdir(parents=True, exist_ok=True)
            return execute_task(client, Path(explicit_work))
        with tempfile.TemporaryDirectory(prefix="tf-worker-") as tmp:
            return execute_task(client, Path(tmp))
    except InterruptedError as exc:
        client.log("say", str(exc))
        return 128 + (_STOP or signal.SIGTERM)
    except Exception as exc:
        msg = redact(str(exc), grant)
        client.log("say", msg)
        try:
            client.result("failed", summary=msg)
        except Exception:
            pass
        return 1
    finally:
        finished.set()

if __name__ == "__main__":
    raise SystemExit(main())
