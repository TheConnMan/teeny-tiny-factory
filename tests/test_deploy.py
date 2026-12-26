"""Capture the deployment contract without talking to a cluster."""
import fnmatch
import os
import re
import subprocess
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[1]


def parse_instructions(text: str) -> list[str]:
    result, current = [], ""
    for raw in text.splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        current = f"{current} {line}".strip() if current else line
        if current.rstrip().endswith("\\"):
            current = current.rstrip()[:-1].rstrip()
            continue
        result.append(current)
        current = ""
    if current:
        result.append(current)
    return result


def instructions(path: Path) -> list[str]:
    return parse_instructions(path.read_text(encoding="utf-8"))


def dockerignore_patterns():
    return [
        line.strip()
        for line in (ROOT / ".dockerignore").read_text(encoding="utf-8").splitlines()
        if line.strip() and not line.strip().startswith("#")
    ]


def included(path: str) -> bool:
    allowed = False
    for pattern in dockerignore_patterns():
        if pattern.startswith("!"):
            if fnmatch.fnmatch(path, pattern[1:]):
                allowed = True
        elif fnmatch.fnmatch(path, pattern):
            allowed = False
    return allowed


def test_ship_scopes_and_isolates_replicas(tmp_path):
    stub = tmp_path / "kubectl"
    stub.write_text("""#!/bin/sh
set -eu
[ "$1 $2 $3 $4" = "--context example --namespace sample" ] || exit 2
shift 4
case "$*" in
  "get secret factory -o name") touch "$CAPTURE/checked" ;;
  "apply -f -") test -f "$CAPTURE/checked" && cat > "$CAPTURE/rendered" ;;
  "rollout status deployment/factory --timeout=180s") test -s "$CAPTURE/rendered" && touch "$CAPTURE/ready" ;;
  *) exit 3 ;;
esac
""")
    stub.chmod(0o700)
    env = dict(PATH=f"{tmp_path}:{os.environ['PATH']}", CAPTURE=str(tmp_path),
               KUBECTL_CONTEXT="example", NAMESPACE="sample", IMAGE="app:v1", AGENT_IMAGE="agent:v2",
               TF_REPO="org/repo", TF_ORIGINS="https://factory.example.org", TF_ALLOWED_LOGINS="alex",
               TF_MODEL_UPSTREAM="https://model.example.org/v1", TF_IMPORT_EXISTING="true",
               TF_SLACK_CHANNEL="#testing")
    bad = subprocess.run(["deploy/ship.sh"], env=dict(env, TF_REPO="org/repo\ninvalid"),
                         capture_output=True, timeout=10)
    assert bad.returncode and b"Invalid REPO" in bad.stderr
    missing = subprocess.run(["deploy/ship.sh"], env={k: v for k, v in env.items() if k != "TF_REPO"},
                             capture_output=True, timeout=10)
    assert missing.returncode and b"TF_REPO: parameter not set" in missing.stderr
    assert not (tmp_path / "ready").exists()
    subprocess.run(["deploy/ship.sh"], env=env, check=True, timeout=10)
    assert (tmp_path / "ready").exists()
    rendered = (tmp_path / "rendered").read_text()
    assert "__" not in rendered
    resources = {(r["kind"], r["metadata"]["name"]): r for r in yaml.safe_load_all(rendered)}
    assert resources["RoleBinding", "factory"]["subjects"][0]["namespace"] == "sample"
    assert resources["Role", "factory"]["rules"] == [
        {"apiGroups": ["batch"], "resources": ["jobs"], "verbs": ["create", "get", "delete"]}
    ]
    deployment = resources["Deployment", "factory"]["spec"]
    assert deployment["replicas"] == 2
    annotations = deployment["template"]["metadata"]["annotations"]
    config_hash = annotations["factory/config-hash"]
    assert config_hash and "__" not in config_hash
    pod = deployment["template"]["spec"]
    assert pod["topologySpreadConstraints"][0]["topologyKey"] == "kubernetes.io/hostname"
    assert pod["volumes"][0]["secret"]["secretName"] == "factory"
    expected_config = {
        "AGENT_IMAGE": env["AGENT_IMAGE"],
        "TF_PUBLIC_URL": "",
        "TF_GITHUB_CLIENT_ID": "",
        "TF_IMPORT_EXISTING": env["TF_IMPORT_EXISTING"],
        "TF_LINEAR_TEAM": "",
        "TF_JIRA_URL": "",
        "TF_JIRA_PROJECT": "",
        "TF_JIRA_EMAIL": "",
        "TF_BITBUCKET_USER": "",
        "TF_SLACK_CHANNEL": env["TF_SLACK_CHANNEL"],
        "TF_REPO": env["TF_REPO"],
        "TF_ALLOWED_LOGINS": env["TF_ALLOWED_LOGINS"],
        "TF_GITHUB_ADMIN": "",
        "TF_ORIGINS": env["TF_ORIGINS"],
        "TF_MODEL_UPSTREAM": env["TF_MODEL_UPSTREAM"],
        "TF_PRICE_INPUT_PER_M": "1",
        "TF_PRICE_CACHED_INPUT_PER_M": "0.1",
        "TF_PRICE_OUTPUT_PER_M": "2",
    }
    assert resources["ConfigMap", "factory-env"]["data"] == expected_config
    app, = pod["containers"]
    assert app["image"] == env["IMAGE"]
    assert app["readinessProbe"]["httpGet"] == {"path": "/ready", "port": 8080}
    assert app["livenessProbe"]["httpGet"] == {"path": "/healthz", "port": 8080}
    assert "env" not in app
    assert app["envFrom"] == [{"configMapRef": {"name": "factory-env"}}]
    assert app["volumeMounts"] == [{"name": "secrets", "mountPath": "/secrets", "readOnly": True}]
    subprocess.run(["deploy/ship.sh"], env=env, check=True, timeout=10)
    same_resources = {(r["kind"], r["metadata"]["name"]): r for r in yaml.safe_load_all((tmp_path / "rendered").read_text())}
    same_hash = same_resources["Deployment", "factory"]["spec"]["template"]["metadata"]["annotations"]["factory/config-hash"]
    assert same_hash == config_hash
    env.update(TF_PRICE_INPUT_PER_M="3.5", TF_PRICE_CACHED_INPUT_PER_M="0.7", TF_PRICE_OUTPUT_PER_M="12")
    subprocess.run(["deploy/ship.sh"], env=env, check=True, timeout=10)
    custom_resources = {(r["kind"], r["metadata"]["name"]): r for r in yaml.safe_load_all((tmp_path / "rendered").read_text())}
    custom_config = custom_resources["ConfigMap", "factory-env"]["data"]
    assert custom_config["TF_PRICE_INPUT_PER_M"] == "3.5"
    assert custom_config["TF_PRICE_CACHED_INPUT_PER_M"] == "0.7"
    assert custom_config["TF_PRICE_OUTPUT_PER_M"] == "12"
    custom_hash = custom_resources["Deployment", "factory"]["spec"]["template"]["metadata"]["annotations"]["factory/config-hash"]
    assert custom_hash != config_hash
    bare = subprocess.run(["deploy/ship.sh"], env={k: v for k, v in env.items() if k != "TF_MODEL_UPSTREAM"},
                          check=True, timeout=10)
    assert bare.returncode == 0
    bare_resources = {(r["kind"], r["metadata"]["name"]): r for r in yaml.safe_load_all((tmp_path / "rendered").read_text())}
    assert bare_resources["ConfigMap", "factory-env"]["data"]["TF_MODEL_UPSTREAM"] == ""
    service = resources["Service", "factory"]["spec"]
    assert service["selector"] == deployment["template"]["metadata"]["labels"]
    assert {p["name"]: p["port"] for p in service["ports"]} == {"web": 8080, "gate": 8081, "hooks": 8083}
    policy = resources["NetworkPolicy", "factory-ingress"]["spec"]
    assert policy["podSelector"]["matchLabels"] == service["selector"]
    assert policy["ingress"] == [
        {"from": [{"podSelector": {"matchLabels": labels}}], "ports": [{"port": port}]}
        for labels, port in [({"app": "agent"}, 8081), ({"factory-access": "web"}, 8080),
                             ({"factory-access": "hooks"}, 8083)]
    ]
    agent = resources["NetworkPolicy", "agent-egress"]["spec"]
    assert agent["podSelector"]["matchLabels"] == {"app": "agent"}
    assert agent["ingress"] == []
    assert agent["egress"] == [{"to": [{"podSelector": {"matchLabels": service["selector"]}}],
                                "ports": [{"port": 8081}]}]


def test_optional_self_test_image_builds_from_trusted_worker_with_pins():
    dockerfile = ROOT / "deploy/agent/Dockerfile.self-test"
    assert dockerfile.is_file()
    steps = instructions(dockerfile)
    froms = [step for step in steps if step.startswith("FROM ")]
    assert froms == ["FROM python:3.12-slim-bookworm AS python312", "FROM ${WORKER_IMAGE}"]
    assert "ARG WORKER_IMAGE" in steps
    copies = [step for step in steps if step.startswith("COPY ")]
    assert any("--from=python312 /usr/local /usr/local" in step for step in copies)
    assert any(step.endswith("COPY requirements.txt /tmp/requirements.txt") or "requirements.txt /tmp/requirements.txt" in step for step in copies)
    assert any("tests/requirements.txt /tmp/tests-requirements.txt" in step for step in copies)
    assert not any(token in step for step in copies for token in ("factory/", "web/", "tests/test_"))
    assert not any(step.startswith("CMD") for step in steps)
    assert steps[-1] == 'ENTRYPOINT ["python3", "/app/factory/worker.py"]'
    users = [step.split()[1] for step in steps if step.startswith("USER ")]
    assert users[0] == "root" and users[-1] == "agent"
    assert any(step.startswith("ENV ") and "PLAYWRIGHT_BROWSERS_PATH=/opt/ms-playwright" in step for step in steps)
    runs = " ".join(step for step in steps if step.startswith("RUN "))
    assert "python3 -m pip install" in runs
    assert "-r /tmp/requirements.txt -r /tmp/tests-requirements.txt" in runs
    play = next(step for step in steps if "python3 -m playwright install --with-deps chromium --only-shell" in step)
    before, after = play.split("python3 -m playwright install --with-deps chromium --only-shell", 1)
    assert before.index("apt-get update") < before.index("apt-get install -y --no-install-recommends libatomic1")
    assert "rm -rf" in after and "/var/lib/apt/lists/*" in after
    assert "chmod -R a+rX /opt/ms-playwright" in runs
    standard = instructions(ROOT / "deploy/agent/Dockerfile")
    assert [step for step in standard if step.startswith("FROM ")] == ["FROM debian:bookworm-slim"]
    assert standard[-1] == 'ENTRYPOINT ["python3", "/app/factory/worker.py"]'
    assert not any("playwright" in step.lower() for step in standard)


def test_self_test_build_context_contains_only_dependency_inputs():
    patterns = dockerignore_patterns()
    assert patterns[0] == "*"
    for required in (
        "!factory/*.py",
        "!web/static/*",
        "!requirements.txt",
        "!tests/requirements.txt",
        "!deploy/Dockerfile",
        "!deploy/agent/Dockerfile",
        "!deploy/agent/Dockerfile.self-test",
    ):
        assert required in patterns
    for path in (
        "requirements.txt",
        "tests/requirements.txt",
        "deploy/agent/Dockerfile.self-test",
        "factory/worker.py",
        "web/static/app.js",
    ):
        assert included(path), f"{path} is missing from the build context"
    for path in (
        "tests/test_self_host.py",
        "tests/test_worker.py",
        ".git/config",
        "docs/workflow.gif",
        "deploy/k8s.yaml",
    ):
        assert not included(path), f"{path} must stay out of the build context"
    for requirement_file in ("requirements.txt", "tests/requirements.txt"):
        lines = [
            line.strip()
            for line in (ROOT / requirement_file).read_text(encoding="utf-8").splitlines()
            if line.strip() and not line.strip().startswith("#")
        ]
        assert lines and all("==" in line for line in lines)
    play = (ROOT / "tests/requirements.txt").read_text(encoding="utf-8")
    assert "playwright==" in play and "pgserver==" in play and "pytest==" in play


def test_engine_image_declares_version_build_arg_and_env():
    steps = instructions(ROOT / "deploy/Dockerfile")
    assert steps[0] == "FROM python:3.12-slim"
    assert "ARG TF_VERSION=dev" in steps
    assert "ENV TF_VERSION=${TF_VERSION}" in steps
    assert steps.index("ARG TF_VERSION=dev") < steps.index("ENV TF_VERSION=${TF_VERSION}")


def test_docs_layout_and_local_markdown_links_resolve():
    guides = ("ARCHITECTURE.md", "DEPLOYMENT.md", "NORTH_STAR.md", "TESTING.md", "WORKERS.md")
    assert sorted(path.name for path in ROOT.glob("*.md")) == ["README.md"]
    for name in guides:
        assert (ROOT / "docs" / name).is_file()
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    for name in guides:
        assert f"docs/{name}" in readme
    for path in (ROOT / "README.md", *(ROOT / "docs" / name for name in guides)):
        for target in re.findall(r"\]\(([^)]+)\)", path.read_text(encoding="utf-8")):
            if "://" in target or target.startswith("#"):
                continue
            assert (path.parent / target.split("#", 1)[0]).exists(), (
                f"{path.relative_to(ROOT)} links to missing {target}"
            )


def test_deployment_cold_start_orders_release_install_and_keeps_proxy_private():
    text = (ROOT / "docs/DEPLOYMENT.md").read_text(encoding="utf-8")
    release_start = text.index("### Install from a published release")
    release_end = text.index("#### In-cluster PostgreSQL 16")
    release = text[release_start:release_end]
    ordered = [
        'git clone --branch "$RELEASE_TAG"',
        'ghcr.io/curie-eng/tiny-factory-engine:$RELEASE_TAG',
        'ghcr.io/curie-eng/tiny-factory-worker:$RELEASE_TAG',
        'docker pull "$IMAGE"',
        'docker pull "$AGENT_IMAGE"',
        'create namespace "$NAMESPACE"',
        'create secret generic factory',
        '\ndeploy/ship.sh\n',
    ]
    positions = [release.index(command) for command in ordered]
    assert positions == sorted(positions)
    assert release.count("create secret generic factory") == 1
    assert "create secret generic factory" not in text[text.index("## Try one ticket"):release_start]

    proxy = text[text.index("#### HTTPS proxy"):text.index("### Build from source")]
    assert "factory-access: web" in proxy
    assert "proxy_set_header Origin $http_origin;" in proxy
    assert "proxy_buffering off;" in proxy
    assert "factory:8080" in proxy
    assert "type: ClusterIP" in proxy
    assert "type: LoadBalancer" not in proxy
    assert "internal" in proxy.lower()

    source = text[text.index("### Build from source"):text.index("### Optional preconfigured connections")]
    assert "git clone https://github.com/curie-eng/tiny-factory.git" in source
    assert "git checkout" in source
    assert "docker build -f deploy/Dockerfile" in source
    assert "docker build -f deploy/agent/Dockerfile" in source


def test_deployment_cold_start_allows_admin_model_and_code_setup():
    text = (ROOT / "docs/DEPLOYMENT.md").read_text(encoding="utf-8")
    release = text[text.index("### Install from a published release"):text.index("#### In-cluster PostgreSQL 16")]
    try_one = text[text.index("## Try one ticket"):text.index("### Install from a published release")]
    prompt_block = try_one.split("```bash", 1)[1].split("```", 1)[0]
    assert "for key in database-url admin-login; do" in prompt_block
    assert "model-key" not in prompt_block
    assert "export TF_MODEL_UPSTREAM=" not in release
    assert "missing_setup=[tickets, code, model]" in text
    assert "Model and Code in Admin" in release
    assert "model-key" in release and "TF_MODEL_UPSTREAM" in release
    assert "Optional `model-key`" in text[text.index("## Run it"):]


def test_worker_guide_documents_base_contract_and_offline_recipes():
    guide = (ROOT / "docs/WORKERS.md").read_text(encoding="utf-8")
    for keyword in ("ghcr.io/curie-eng/tiny-factory-worker", "USER agent", "--network=none",
                    "Go", "Rust", "Node", "Python"):
        assert keyword in guide
    assert "docs/WORKERS.md" in (ROOT / "README.md").read_text(encoding="utf-8")
    deployment = (ROOT / "docs/DEPLOYMENT.md").read_text(encoding="utf-8")
    assert "WORKERS.md" in deployment
    assert "ghcr.io/curie-eng/tiny-factory-engine" in deployment
    assert "ghcr.io/curie-eng/tiny-factory-worker" in deployment
    blocks = [part.split("```", 1)[0] for part in guide.split("```dockerfile\n")[1:]]
    recipes = [block for block in blocks if block.startswith("FROM ghcr.io/curie-eng/tiny-factory-worker:<tag>\n")]
    assert len(recipes) == 4
    allowed_copies = {
        "COPY go.mod go.sum /tmp/go-deps/",
        "COPY Cargo.toml Cargo.lock /tmp/cargo-deps/",
        "COPY package.json package-lock.json /tmp/node-deps/",
        "COPY requirements.txt /tmp/requirements.txt",
    }
    for recipe in recipes:
        steps = parse_instructions(recipe)
        assert steps[-1] == 'ENTRYPOINT ["python3", "/app/factory/worker.py"]'
        users = [step.split()[1] for step in steps if step.startswith("USER ")]
        assert users[0] == "root" and users[-1] == "agent"
        copies = [step for step in steps if step.startswith("COPY ")]
        assert copies and all(step in allowed_copies for step in copies)
    layered = [block for block in blocks if block.startswith("FROM ghcr.io/curie-eng/tiny-factory-worker:<tag> AS ")]
    assert len(layered) == 1
    layered_steps = parse_instructions(layered[0])
    assert layered_steps[-1] == 'ENTRYPOINT ["python3", "/app/factory/worker.py"]'
    assert any("--from=tf-worker /usr/local/bin/opencode" in s for s in layered_steps)
    assert any("--from=tf-worker /app/factory/worker.py" in s for s in layered_steps)
    assert 'docker run --rm --network=none --entrypoint ""' in guide
    assert "paths:" in guide and "worker/Dockerfile" in guide
    assert "go.sum" in guide and "Cargo.lock" in guide
    assert "package-lock.json" in guide and "requirements.txt" in guide
    assert "AGENT_IMAGE" in guide


def test_tiny_factory_yaml():
    from factory.domain import workflow

    text = (ROOT / "tiny-factory.yaml").read_text(encoding="utf-8")
    config = workflow(text)
    steps = {step["name"]: step for step in config["steps"]}
    assert "Check" in steps
    assert steps["PR Review"]["review"] is True
    assert steps["PR Review"]["read_only"] is True
    assert steps["Plan"]["read_only"] is True
    for command in ("python3 deploy/check-size.py", "python3 deploy/check-boundaries.py",
                    'for f in web/static/*.js; do node --input-type=module --check < "$f" || exit 1; done',
                    "python3 -m pytest -q"):
        assert command in config["check"]
    assert "model" not in text and "review_model" not in text
    assert not re.search(r"https?://|@|curie-eng|github\.com", text)


def test_tiny_factory_yaml_conditional_browser_checks(tmp_path):
    from factory.domain import workflow

    check = workflow((ROOT / "tiny-factory.yaml").read_text(encoding="utf-8"))["check"]
    stub = tmp_path / "bin"
    stub.mkdir()
    log = tmp_path / "calls"
    for name in ("python3", "node"):
        path = stub / name
        path.write_text('#!/bin/sh\nprintf "%s\\n" "$*" >> "$CALLS"\nexit 0\n', encoding="utf-8")
        path.chmod(0o755)
    work = tmp_path / "work"
    (work / "web/static").mkdir(parents=True)
    (work / "web/static/app.js").write_text("export {};\n", encoding="utf-8")

    def calls(changed=None):
        if log.exists():
            log.unlink()
        env = {"PATH": f"{stub}:{os.environ['PATH']}", "CALLS": str(log)}
        if changed is not None:
            env["TF_CHANGED_FILES"] = changed
        subprocess.run(["bash", "-c", check], cwd=work, env=env, check=True,
                       capture_output=True, text=True, timeout=10)
        return log.read_text(encoding="utf-8").splitlines()

    def browser(calls_list):
        return [call for call in calls_list
                if "tests/test_browser.py" in call and "--ignore" not in call]

    assert browser(calls()) == []
    assert browser(calls("factory/domain.py")) == []
    assert any(call.endswith("-k admin") for call in browser(calls("web/static/admin.js")))
    assert any("detail or ticket or message or answer or review" in call
               for call in browser(calls("web/static/detail.js")))
    inbox_filter = "inbox or sidebar or theme or mobile or missing_setup or token"
    for changed in ("web/static/inbox.js", "web/static/state.js", "web/static/app.css"):
        assert any(call.endswith(f"-k {inbox_filter}") for call in browser(calls(changed)))
    for changed in ("web/static/app.js", "web/static/themes.css"):
        selected = browser(calls(changed))
        assert selected and "-k " in selected[0]


def test_ci_runs_size_boundaries_and_full_suite():
    workflow = (ROOT / ".github/workflows/check.yml").read_text(encoding="utf-8")
    for command in ("python3 deploy/check-size.py", "python3 deploy/check-boundaries.py",
                    "python3 -m pytest -q"):
        assert command in workflow


def test_size_budget_exempts_self_test_dockerfile_only(tmp_path, monkeypatch):
    import importlib.util

    spec = importlib.util.spec_from_file_location("check_size", ROOT / "deploy/check-size.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    counted = [
        "deploy/agent/Dockerfile.self-test",
        "deploy/k8s.yaml",
        "deploy/Dockerfile",
        "deploy/agent/Dockerfile",
        "deploy/ship.sh",
        "deploy/teardown.sh",
    ]
    expected = 0
    for rel in counted:
        path = tmp_path / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        lines = 5 if rel.endswith("self-test") else 2
        path.write_text("".join(f"# {rel} {i}\n" for i in range(lines)))
        if rel != "deploy/agent/Dockerfile.self-test":
            expected += lines
    monkeypatch.setattr(module.subprocess, "check_output",
                        lambda *args, **kwargs: "\0".join(counted + [""]).encode())
    totals = module.count(tmp_path)
    assert totals["deploy"] == expected


def test_check_size_without_git_matches_git(tmp_path):
    import importlib.util
    import shutil
    import sys

    copied = tmp_path / "repo"
    shutil.copytree(ROOT, copied, ignore=shutil.ignore_patterns(
        ".git", "__pycache__", ".pytest_cache", ".mypy_cache", ".ruff_cache",
        "node_modules", ".venv", "*.egg-info"))
    original = subprocess.run([sys.executable, str(ROOT / "deploy/check-size.py")],
                              cwd=ROOT, capture_output=True, text=True, timeout=10)
    isolated = subprocess.run([sys.executable, str(copied / "deploy/check-size.py")],
                              cwd=copied, capture_output=True, text=True, timeout=10)
    assert original.returncode == 0, original.stdout + original.stderr
    assert isolated.returncode == 0, isolated.stdout + isolated.stderr
    assert isolated.stdout == original.stdout

    spec = importlib.util.spec_from_file_location("check_size", ROOT / "deploy/check-size.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    mini = tmp_path / "mini"
    (mini / "factory").mkdir(parents=True)
    (mini / ".gitignore").write_text("*.py\n!keep.py\nignored_dir/\ntarget/\n", encoding="utf-8")
    (mini / "keep.py").write_text("a = 1\nb = 2\n", encoding="utf-8")
    for rel in ("ignored.py", "ignored_dir/hidden.py", "node_modules/dep.py",
                "__pycache__/cache.py", "target/out.py", "factory/mod.pyc",
                ".DS_Store", ".coverage"):
        path = mini / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("x = 1\n", encoding="utf-8")
    totals = module.count(mini)
    assert totals["backend"] == 2
    assert totals.total() == 2


def test_line_packing_detects_minified_sources(tmp_path):
    import importlib.util
    import sys

    spec = importlib.util.spec_from_file_location("check_size", ROOT / "deploy/check-size.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    assert module.line_packing_violations(ROOT) == []

    (tmp_path / "factory").mkdir()
    (tmp_path / "web/static").mkdir(parents=True)
    (tmp_path / "factory/bad.py").write_text(
        "value = 1\n"
        "x = '" + "a" * 160 + "'; y = 2\n"
        "a = 1; b = 2; c = 3\n", encoding="utf-8")
    (tmp_path / "web/static/bad.js").write_text(
        "const ok = 1;\n"
        "const a = '" + "x" * 230 + "'; const b = 2;\n", encoding="utf-8")
    (tmp_path / "web/static/bad.css").write_text(
        ".a{color:red}\n"
        ".a{color:red}.b{color:blue}.c{color:green}.d{color:black}\n"
        ".a{color:red} .b{content:'" + "x" * 360 + "'}\n", encoding="utf-8")
    (tmp_path / "web/static/allowed.js").write_text(
        "for (let i = 0; i < 10; i++) { doThing('" + "x" * 220 + "') }\n"
        "const path = '" + ("M1 1;L2 2;" * 30) + "';\n"
        "const tpl = `" + ("a;b;" * 80) + "`;\n", encoding="utf-8")
    (tmp_path / "web/static/allowed.css").write_text(
        "@keyframes spin{0%{opacity:0}25%{opacity:.25}50%{opacity:.5}100%{opacity:1}}\n"
        ".icon{background:url(data:image/svg+xml;utf8,<svg>{}{}{}</svg>)}\n"
        ".icon{content:\"}.a{}.b{}.c{}\"}\n", encoding="utf-8")

    assert module.line_packing_violations(tmp_path) == [
        "factory/bad.py:2",
        "factory/bad.py:3",
        "web/static/bad.css:2",
        "web/static/bad.css:3",
        "web/static/bad.js:2",
    ]
    script = tmp_path / "deploy/check-size.py"
    script.parent.mkdir()
    script.write_text((ROOT / "deploy/check-size.py").read_text(encoding="utf-8"), encoding="utf-8")
    run = subprocess.run([sys.executable, str(script)], cwd=tmp_path,
                         capture_output=True, text=True, timeout=10)
    assert run.returncode != 0
    for violation in ("factory/bad.py:2", "web/static/bad.js:2", "web/static/bad.css:2"):
        assert violation in run.stdout


def test_long_line_ratchet_threshold_and_boundary(tmp_path):
    import importlib.util

    spec = importlib.util.spec_from_file_location("check_size", ROOT / "deploy/check-size.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    (tmp_path / "factory").mkdir()
    (tmp_path / "factory/lines.py").write_text(
        "# " + "x" * 138 + "\n"   # 140 characters, allowed
        "# " + "x" * 139 + "\n"   # 141 characters, counted
        "value = 1\n", encoding="utf-8")
    assert module.LONG_LINE_LIMIT == 140
    assert module.LONG_LINE_BASELINE == 344
    assert module.long_line_violations(tmp_path) == ["factory/lines.py:2"]


def test_long_line_ratchet_passes_at_cap_and_fails_above(tmp_path):
    import shutil
    import subprocess
    import sys

    script = tmp_path / "deploy/check-size.py"
    script.parent.mkdir()
    script.write_text((ROOT / "deploy/check-size.py").read_text(encoding="utf-8"), encoding="utf-8")
    (tmp_path / "factory").mkdir()
    long_file = tmp_path / "factory/long.py"
    line = "# " + "x" * 139 + "\n"
    long_file.write_text(line * 344, encoding="utf-8")
    at_cap = subprocess.run([sys.executable, str(script)], cwd=tmp_path,
                            capture_output=True, text=True, timeout=10)
    assert at_cap.returncode == 0, at_cap.stdout + at_cap.stderr
    assert "factory/long.py:" not in at_cap.stdout
    long_file.write_text(line * 345, encoding="utf-8")
    above_cap = subprocess.run([sys.executable, str(script)], cwd=tmp_path,
                               capture_output=True, text=True, timeout=10)
    assert above_cap.returncode != 0
    assert "factory/long.py:1" in above_cap.stdout
    assert "factory/long.py:345" in above_cap.stdout
