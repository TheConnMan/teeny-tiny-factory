"""Capture the deployment contract without talking to a cluster."""
import os
import subprocess
import time

import yaml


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
    pod = deployment["template"]["spec"]
    assert pod["topologySpreadConstraints"][0]["topologyKey"] == "kubernetes.io/hostname"
    assert pod["volumes"][0]["secret"]["secretName"] == "factory"
    app, = pod["containers"]
    assert app["image"] == env["IMAGE"]
    assert app["readinessProbe"]["httpGet"] == {"path": "/ready", "port": 8080}
    assert app["livenessProbe"]["httpGet"] == {"path": "/healthz", "port": 8080}
    values = {item["name"]: item["value"] for item in app["env"]}
    for name in ("AGENT_IMAGE", "TF_REPO", "TF_ORIGINS", "TF_IMPORT_EXISTING", "TF_MODEL_UPSTREAM", "TF_SLACK_CHANNEL"):
        assert values[name] == env[name]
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

def test_worker_job_resources_fit_two_cpu_node():
    from factory.cluster import Cluster

    cluster = object.__new__(Cluster)
    cluster.key = b"k" * 32
    cluster.image = "agent:v1"
    cluster.internal = "http://factory:8081"
    calls = []
    cluster.call = lambda method, path="", data=None: calls.append((method, path, data))
    cluster.start(7, 1, int(time.time()) + 60, "agent:v1")
    method, path, payload = calls[0]
    assert method == "POST" and path == ""
    assert payload["metadata"]["name"] == "tf-7-1"
    pod = payload["spec"]["template"]["spec"]
    assert pod["automountServiceAccountToken"] is False
    container = pod["containers"][0]
    assert container["resources"] == {
        "requests": {"cpu": "500m", "memory": "768Mi"},
        "limits": {"cpu": "1", "memory": "1Gi", "ephemeral-storage": "2Gi"},
    }

    def millicpu(value):
        return int(value[:-1]) if value.endswith("m") else int(value) * 1000

    available = 2 * 1000 - 200
    assert 3 * millicpu(container["resources"]["requests"]["cpu"]) <= available
