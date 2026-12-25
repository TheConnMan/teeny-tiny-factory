#!/bin/sh
set -eu
: "${KUBECTL_CONTEXT:?}" "${NAMESPACE:?}" "${IMAGE:?}" "${AGENT_IMAGE:?}"
: "${TF_REPO:?}" "${TF_ALLOWED_LOGINS:?}" "${TF_ORIGINS:?}" "${TF_MODEL_UPSTREAM:?}"
export TF_PUBLIC_URL="${TF_PUBLIC_URL:-}" TF_GITHUB_CLIENT_ID="${TF_GITHUB_CLIENT_ID:-}"
export TF_GITHUB_ADMIN="${TF_GITHUB_ADMIN:-}"
export TF_LINEAR_TEAM="${TF_LINEAR_TEAM:-}" TF_SLACK_CHANNEL="${TF_SLACK_CHANNEL:-}"
export TF_JIRA_URL="${TF_JIRA_URL:-}" TF_JIRA_PROJECT="${TF_JIRA_PROJECT:-}" TF_JIRA_EMAIL="${TF_JIRA_EMAIL:-}" TF_BITBUCKET_USER="${TF_BITBUCKET_USER:-}"
export TF_IMPORT_EXISTING="${TF_IMPORT_EXISTING:-false}"
export TF_PRICE_INPUT_PER_M="${TF_PRICE_INPUT_PER_M:-1}" TF_PRICE_CACHED_INPUT_PER_M="${TF_PRICE_CACHED_INPUT_PER_M:-0.1}" TF_PRICE_OUTPUT_PER_M="${TF_PRICE_OUTPUT_PER_M:-2}"
cd "$(dirname "$0")"
cluster() {
  kubectl --context "$KUBECTL_CONTEXT" --namespace "$NAMESPACE" "$@"
}
cluster get secret factory -o name
python3 - <<'PY' | cluster apply -f -
import os, yaml
from pathlib import Path
env_keys = ("AGENT_IMAGE", "TF_REPO", "TF_ALLOWED_LOGINS", "TF_ORIGINS", "TF_MODEL_UPSTREAM",
            "TF_PUBLIC_URL", "TF_GITHUB_CLIENT_ID", "TF_GITHUB_ADMIN", "TF_IMPORT_EXISTING",
            "TF_LINEAR_TEAM", "TF_JIRA_URL", "TF_JIRA_PROJECT", "TF_JIRA_EMAIL", "TF_BITBUCKET_USER",
            "TF_SLACK_CHANNEL", "TF_PRICE_INPUT_PER_M", "TF_PRICE_CACHED_INPUT_PER_M", "TF_PRICE_OUTPUT_PER_M")
values = {key: os.environ[key] for key in env_keys + ("NAMESPACE", "IMAGE")}
for key, value in values.items():
    if any(c in value for c in '"\\\n\r'):
        raise SystemExit(f"Invalid {key.removeprefix('TF_')}")
manifest = Path("k8s.yaml").read_text().replace("__NAMESPACE__", values["NAMESPACE"]).replace("__IMAGE__", values["IMAGE"])
configmap = {"apiVersion": "v1", "kind": "ConfigMap", "metadata": {"name": "factory-env"},
             "data": {key: values[key] for key in env_keys}}
print(yaml.safe_dump(configmap, sort_keys=False) + "---\n" + manifest, end="")
PY
cluster rollout status deployment/factory --timeout=180s
