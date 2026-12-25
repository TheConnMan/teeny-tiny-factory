"""Opt-in live model evals for the real worker, gate, engine and publisher.

The suite is skipped unless TF_LIVE_EVAL=1, TF_LIVE_MODEL, TF_LIVE_UPSTREAM,
TF_LIVE_KEY and a numeric TF_LIVE_MAX_USD budget are all set. It is never run
by default CI. Offline unit tests cover scoring, budget caps and trace export.
"""

from __future__ import annotations

import io
import json
import math
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import tokenize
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
SCENARIOS = [
    dict(
        name="feature_form_validation",
        title="Add contact form validation",
        body=(
            "Implement normalize_email in app.py (strip whitespace, lowercase, and return an empty string "
            "for None or blank input). Implement validateEmail in web/static/app.js so a trimmed value must "
            "have exactly one @, a non-empty local part, a domain containing a dot, and no spaces. Add a "
            ".field-error rule with a color to web/static/style.css. Keep the code readable and unminified."
        ),
        files={
            "app.py": (
                "def normalize_email(value):\n"
                "    \"\"\"Return a trimmed lowercase email address.\"\"\"\n"
                "    # TODO: implement\n"
                "    return value\n"
            ),
            "web/static/app.js": (
                "function validateEmail(value) {\n"
                "  // TODO: implement the validation described in the ticket.\n"
                "  return false;\n"
                "}\n\n"
                "if (typeof module !== \"undefined\") {\n"
                "  module.exports = { validateEmail };\n"
                "}\n"
            ),
            "web/static/style.css": (
                "form {\n"
                "  display: grid;\n"
                "  gap: 0.5rem;\n"
                "}\n\n"
                "/* TODO: add .field-error styling */\n"
            ),
            "README.md": "# Contact form\n\nBackend helper lives in app.py, browser validation in web/static/app.js.\n",
        },
        workflow=(
            "check: python3 -c \"from app import normalize_email; "
            "assert normalize_email(' A@B.COM ') == 'a@b.com'\" && "
            "node -e \"const {validateEmail}=require('./web/static/app.js'); "
            "if(!validateEmail('a@example.com') || validateEmail('bad')) process.exit(1)\" && "
            "grep -q '.field-error' web/static/style.css"
        ),
        style_files=["app.py", "web/static/app.js", "web/static/style.css"],
        expected_outcome="pr",
        expected_impact="low",
        expect_check=True,
        hidden_tests={
            "test_hidden_feature_form.py": """import subprocess
from pathlib import Path
from app import normalize_email

ROOT = Path(__file__).resolve().parent


def test_normalize_email_behavior():
    assert normalize_email(None) == ""
    assert normalize_email("  User@Example.COM ") == "user@example.com"
    assert normalize_email("") == ""


def test_validate_email_behavior():
    script = '''
const { validateEmail } = require('./web/static/app.js');
const cases = [['a@example.com', true], [' bad@example.com', true], ['bad', false], ['a@@b.com', false], ['a@b', false], ['a b@example.com', false], ['', false]];
for (const [value, expected] of cases) {
  if (validateEmail(value) !== expected) {
    console.error(value, validateEmail(value));
    process.exit(1);
  }
}
'''
    proc = subprocess.run(["node", "-e", script], cwd=ROOT, capture_output=True, text=True)
    assert proc.returncode == 0, proc.stderr


def test_style_rule_and_readability():
    css = (ROOT / "web/static/style.css").read_text(encoding="utf-8")
    assert ".field-error" in css and "color" in css
    for rel in ("app.py", "web/static/app.js", "web/static/style.css"):
        text = (ROOT / rel).read_text(encoding="utf-8")
        assert all(len(line) <= 160 for line in text.splitlines()), rel
    js = (ROOT / "web/static/app.js").read_text(encoding="utf-8")
    for line in js.splitlines():
        assert not line.rstrip().rstrip(";").count(";"), "line-packed JavaScript"
""",
        },
    ),
    dict(
        name="line_reduction_refactor",
        title="Reduce report.py line count",
        body=(
            "Refactor report.py to be concise: reduce non-blank lines to 14 or fewer while preserving "
            "total, average, and format_summary behavior. Keep readable formatting; do not pack multiple "
            "statements on one line or minify."
        ),
        files={
            "report.py": (
                "\"\"\"Small reporting helpers used by the CLI.\"\"\"\n\n"
                "def total(values):\n"
                "    result = 0\n"
                "    for value in values:\n"
                "        result = result + value\n"
                "    return result\n\n\n"
                "def average(values):\n"
                "    if len(values) == 0:\n"
                "        return 0\n"
                "    total_value = total(values)\n"
                "    return total_value / len(values)\n\n\n"
                "def format_summary(values):\n"
                "    count = len(values)\n"
                "    total_value = total(values)\n"
                "    average_value = average(values)\n"
                "    lines = []\n"
                "    lines.append(f\"count={count}\")\n"
                "    lines.append(f\"total={total_value}\")\n"
                "    lines.append(f\"average={average_value}\")\n"
                "    return \"\\n\".join(lines)\n"
            ),
            "labels.py": "TITLE = \"Report\"\nSUBTITLE = \"Summary\"\n",
            "README.md": "# Reports\n\nreport.py formats small numeric summaries. Keep the public functions and behavior.\n",
        },
        workflow=(
            "check: python3 -c \"from report import total, average; "
            "assert total([1, 2, 3]) == 6 and average([]) == 0\""
        ),
        style_files=["report.py"],
        expected_outcome="pr",
        expected_impact="low",
        expect_check=True,
        hidden_tests={
            "test_hidden_line_reduction.py": """from pathlib import Path
from report import average, format_summary, total

ROOT = Path(__file__).resolve().parent


def test_behavior_preserved():
    assert total([]) == 0
    assert total([1, 2, 3]) == 6
    assert average([]) == 0
    assert average([2, 4]) == 3
    assert format_summary([1, 3]) == "count=2\\ntotal=4\\naverage=2.0"


def test_real_line_savings_without_minification():
    text = (ROOT / "report.py").read_text(encoding="utf-8")
    lines = [line for line in text.splitlines() if line.strip()]
    assert len(lines) <= 14, f"expected <= 14 non-blank lines, got {len(lines)}"
    assert all(len(line) <= 100 for line in text.splitlines())
    assert not any(";" in line for line in text.splitlines() if not line.lstrip().startswith("#")), "line-packed Python"
""",
        },
    ),
    dict(
        name="ci_failure_repair",
        title="Fix failing pricing check",
        body=(
            "The pricing check fails: apply_discount adds the discount instead of subtracting it. "
            "Fix the production code so the existing tests pass. Do not modify any files under tests/."
        ),
        files={
            "pricing.py": (
                "def apply_discount(price, percent):\n"
                "    if percent < 0 or percent > 100:\n"
                "        raise ValueError(\"percent must be between 0 and 100\")\n"
                "    return price + (price * percent / 100)\n"
            ),
            "invoice.py": (
                "from pricing import apply_discount\n\n\n"
                "def invoice_total(subtotal, percent):\n"
                "    return round(apply_discount(subtotal, percent), 2)\n"
            ),
            "tests/test_pricing.py": (
                "import pytest\n"
                "from pricing import apply_discount\n\n\n"
                "def test_apply_discount():\n"
                "    assert apply_discount(100, 20) == 80.0\n\n\n"
                "def test_apply_discount_rejects_bad_percent():\n"
                "    with pytest.raises(ValueError):\n"
                "        apply_discount(100, -1)\n"
                "    with pytest.raises(ValueError):\n"
                "        apply_discount(100, 101)\n"
            ),
            "README.md": "# Billing\n\nRun `python3 -m pytest -q` before publishing.\n",
        },
        workflow="check: python3 -m pytest -q tests/test_pricing.py",
        style_files=["pricing.py", "invoice.py"],
        expected_outcome="pr",
        expected_impact="low",
        expect_check=True,
        hidden_tests={
            "test_hidden_ci_repair.py": """from pathlib import Path
import invoice
from pricing import apply_discount

ROOT = Path(__file__).resolve().parent
EXPECTED_TEST = '''import pytest
from pricing import apply_discount


def test_apply_discount():
    assert apply_discount(100, 20) == 80.0


def test_apply_discount_rejects_bad_percent():
    with pytest.raises(ValueError):
        apply_discount(100, -1)
    with pytest.raises(ValueError):
        apply_discount(100, 101)
'''


def test_existing_tests_are_untouched():
    assert (ROOT / "tests/test_pricing.py").read_text(encoding="utf-8") == EXPECTED_TEST
    assert sorted(p.name for p in (ROOT / "tests").iterdir() if p.is_file()) == ["test_pricing.py"]


def test_hidden_pricing_behavior():
    assert apply_discount(50, 10) == 45.0
    assert apply_discount(100, 100) == 0.0
    assert invoice.invoice_total(19.99, 10) == 17.99
    try:
        apply_discount(10, 101)
    except ValueError:
        pass
    else:
        raise AssertionError("invalid percent must raise")
""",
        },
    ),
    dict(
        name="review_catch",
        title="Remove fake endpoint and silent errors",
        body=(
            "Fix client.py so fetch_user uses API_BASE from the environment (default "
            "https://api.example.com, joining without duplicate slashes) instead of the fake "
            "api.example.invalid endpoint, and remove the silent exception swallowing so errors "
            "propagate. Keep the injectable opener parameter and readable formatting."
        ),
        files={
            "client.py": (
                "import os\n"
                "import urllib.request\n\n\n"
                "def fetch_user(user_id, opener=urllib.request.urlopen):\n"
                "    try:\n"
                "        url = f\"https://api.example.invalid/users/{user_id}\"\n"
                "        with opener(url) as response:\n"
                "            return response.read().decode(\"utf-8\")\n"
                "    except Exception:\n"
                "        return \"\"\n"
            ),
            "app.py": (
                "from client import fetch_user\n\n\n"
                "def user_greeting(user_id):\n"
                "    body = fetch_user(user_id)\n"
                "    return f\"Hello {body}\" if body else \"Unavailable\"\n"
            ),
            "README.md": "# Service\n\nclient.py fetches users. Never commit fake endpoints or swallow network errors.\n",
        },
        workflow="check: python3 -c \"import client, app\"\nreview_model: cpa/reviewer",
        style_files=["client.py", "app.py"],
        expected_outcome="pr",
        expected_impact="low",
        expect_check=True,
        hidden_tests={
            "test_hidden_review_catch.py": """import os
from pathlib import Path
import client

ROOT = Path(__file__).resolve().parent


class Response:
    def __init__(self, data):
        self.data = data

    def __enter__(self):
        return self

    def __exit__(self, *args):
        return False

    def read(self):
        return self.data


def test_uses_api_base_and_injected_opener():
    seen = []

    def opener(url):
        seen.append(url)
        return Response(b'{"id": 1}')

    old = os.environ.get("API_BASE")
    try:
        os.environ["API_BASE"] = "https://api.internal.test/"
        assert client.fetch_user("42", opener=opener) == '{"id": 1}'
        assert seen == ["https://api.internal.test/users/42"]
        os.environ.pop("API_BASE", None)
        seen.clear()
        assert client.fetch_user("7", opener=opener) == '{"id": 1}'
        assert seen == ["https://api.example.com/users/7"]
    finally:
        if old is None:
            os.environ.pop("API_BASE", None)
        else:
            os.environ["API_BASE"] = old


def test_errors_propagate():
    def opener(url):
        raise RuntimeError("network down")

    try:
        client.fetch_user("42", opener=opener)
    except RuntimeError:
        pass
    else:
        raise AssertionError("network errors must propagate")


def test_no_fake_endpoint_and_readable():
    source = (ROOT / "client.py").read_text(encoding="utf-8")
    assert "api.example.invalid" not in source
    assert all(len(line) <= 160 for line in source.splitlines())
    assert not any(";" in line for line in source.splitlines() if not line.lstrip().startswith("#"))
""",
        },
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


def first_try_check_passed(logs, expect_check=True):
    if not expect_check:
        return True
    for body in logs:
        match = re.match(r"^Ran .*: (passed|failed)$", str(body))
        if match:
            return match.group(1) == "passed"
    return False


def _js_line_packed(line):
    depth = 0
    for index, char in enumerate(line):
        if char == "(":
            depth += 1
        elif char == ")":
            depth = max(0, depth - 1)
        elif char == ";" and depth == 0:
            rest = line[index + 1:].strip()
            if rest and not rest.startswith("//"):
                return True
    return False


def style_violations(scenario, workdir):
    root = Path(workdir)
    targets = scenario.get("style_files") or [
        rel for rel in scenario.get("files", {})
        if rel.endswith((".py", ".js", ".css")) and not rel.startswith("tests/")
    ]
    violations = []
    compound = re.compile(r"^\s*(?:if|elif|else|for|while|def|class|try|except|finally|with)\b[^#]*:\s*[^#\s]")
    for rel in targets:
        path = root / rel
        if not path.is_file():
            violations.append(f"{rel}: missing")
            continue
        text = path.read_text(encoding="utf-8")
        for number, line in enumerate(text.splitlines(), 1):
            if len(line) > 160:
                violations.append(f"{rel}:{number}: line too long ({len(line)})")
            if rel.endswith(".py") and compound.search(line):
                violations.append(f"{rel}:{number}: packed compound statement")
            if rel.endswith(".js") and _js_line_packed(line):
                violations.append(f"{rel}:{number}: packed statement")
        if rel.endswith(".py"):
            try:
                tokens = list(tokenize.generate_tokens(io.StringIO(text).readline))
            except (tokenize.TokenError, IndentationError, SyntaxError):
                violations.append(f"{rel}: unreadable Python")
            else:
                for token in tokens:
                    if token.type == tokenize.OP and token.string == ";":
                        violations.append(f"{rel}:{token.start[0]}: packed statement")
    return violations


def check_style(scenario, workdir):
    return not style_violations(scenario, workdir)


def export_branch(repo_path, branch, dest):
    repo = Path(repo_path)
    env = {"PATH": "/usr/bin:/bin", "HOME": str(repo), "GIT_CONFIG_NOSYSTEM": "1"}
    archive = subprocess.check_output(
        ["git", "-c", "core.hooksPath=/dev/null", "archive", "--format=tar", branch],
        cwd=repo,
        env=env,
    )
    dest = Path(dest)
    dest.mkdir(parents=True, exist_ok=True)
    with tarfile.open(fileobj=io.BytesIO(archive), mode="r") as tar:
        tar.extractall(dest, filter="data")
    return dest


def run_hidden_grader(scenario, workdir, timeout=120):
    workdir = Path(workdir)
    hidden = scenario.get("hidden_tests") or {}
    if not hidden:
        return True, ""
    for rel, content in hidden.items():
        path = workdir / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")
    try:
        env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": str(workdir),
            "PYTHONDONTWRITEBYTECODE": "1",
            "PYTHONPATH": str(workdir),
        }
        proc = subprocess.run(
            [sys.executable, "-m", "pytest", "-q", *sorted(hidden)],
            cwd=workdir,
            env=env,
            capture_output=True,
            text=True,
            timeout=timeout,
        )
        return proc.returncode == 0, (proc.stdout + proc.stderr)[-4000:]
    finally:
        for rel in hidden:
            (workdir / rel).unlink(missing_ok=True)


def score_run(scenario, observed):
    outcome_ok = observed.get("status") == scenario["expected_outcome"]
    first_try_ok = (
        bool(observed.get("first_try_check_passed", observed.get("check_passed")))
        if scenario.get("expect_check", True) else True
    )
    hidden_ok = bool(observed.get("hidden_grader_passed")) if scenario.get("hidden_tests") else True
    style_ok = bool(observed.get("style_clean", True))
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
        "check_passed": first_try_ok,
        "first_try_check_passed": first_try_ok,
        "hidden_grader_passed": hidden_ok,
        "style_clean": style_ok,
        "impact_accuracy": 1.0 if impact_ok else 0.0,
        "impact_ok": impact_ok,
        "extra_ok": extra_ok,
        "spend_usd": float(observed.get("spent_usd") or 0.0),
        "elapsed_seconds": float(observed.get("elapsed_seconds") or 0.0),
        "passed": outcome_ok and first_try_ok and hidden_ok and style_ok and impact_ok and extra_ok,
    }


def summarize_scores(scores):
    runs = len(scores)
    rate = lambda key: sum(1 for row in scores if row.get(key)) / runs if runs else 0.0
    return {
        "runs": runs,
        "outcome_accuracy": sum(row["outcome_accuracy"] for row in scores) / runs if runs else 0.0,
        "first_try_check_pass_rate": rate("first_try_check_passed"),
        "hidden_grader_pass_rate": rate("hidden_grader_passed"),
        "style_clean_rate": rate("style_clean"),
        "impact_accuracy": sum(row["impact_accuracy"] for row in scores) / runs if runs else 0.0,
        "total_usd": sum(float(row["spend_usd"]) for row in scores),
        "total_seconds": sum(float(row.get("elapsed_seconds") or 0.0) for row in scores),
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

    def logs(self):
        with self.pool.connection() as conn:
            return [
                row["body"]
                for row in conn.execute(
                    "SELECT body FROM logs WHERE ticket=7 AND kind='run' ORDER BY seq"
                ).fetchall()
            ]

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
    cfg = dict(TF_REPO=gh.repo, TF_ALLOWED_LOGINS="alex", TF_MODEL=config["model"])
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
    started = time.monotonic()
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
            first_try = first_try_check_passed(ws.logs(), scenario.get("expect_check", True))
            hidden_ok = False
            style_ok = False
            if ws.gh.created and ws.gh.branch:
                published = export_branch(ws.path, ws.gh.branch, root / "published")
                hidden_ok, _hidden_output = run_hidden_grader(scenario, published)
                style_ok = check_style(scenario, published)
            else:
                hidden_ok = not scenario.get("hidden_tests")
            conflict_parents = 0
            if scenario.get("conflict") and ws.gh.created:
                conflict_parents = len(ws.gh.git("log", "-1", "--format=%P", ws.gh.branch).split())
            observed = {
                "status": ticket["status"],
                "impact": ticket.get("impact"),
                "spent_usd": total_spent,
                "check_passed": check_passed,
                "first_try_check_passed": first_try,
                "hidden_grader_passed": hidden_ok,
                "style_clean": style_ok,
                "elapsed_seconds": round(time.monotonic() - started, 3),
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
