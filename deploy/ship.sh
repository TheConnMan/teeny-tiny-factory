#!/bin/sh
set -eu
: "${KUBECTL_CONTEXT:?}" "${NAMESPACE:?}" "${IMAGE:?}"
cd "$(dirname "$0")"
cluster() {
  kubectl --context "$KUBECTL_CONTEXT" --namespace "$NAMESPACE" "$@"
}
cluster get secret factory -o name
python3 - <<'PY' | cluster apply -f -
import hashlib, os, yaml
from pathlib import Path
env_spec = {
    "AGENT_IMAGE": None, "TF_REPO": None, "TF_ALLOWED_LOGINS": None, "TF_ORIGINS": None, "TF_MODEL_UPSTREAM": "",
    "TF_PUBLIC_URL": "", "TF_GITHUB_CLIENT_ID": "", "TF_GITHUB_ADMIN": "", "TF_IMPORT_EXISTING": "false",
    "TF_LINEAR_TEAM": "", "TF_JIRA_URL": "", "TF_JIRA_PROJECT": "", "TF_JIRA_EMAIL": "", "TF_BITBUCKET_USER": "",
    "TF_SLACK_CHANNEL": "", "TF_PRICE_INPUT_PER_M": "1", "TF_PRICE_CACHED_INPUT_PER_M": "0.1", "TF_PRICE_OUTPUT_PER_M": "2"}
values = {key: os.environ.get(key, default) for key, default in env_spec.items()}
values.update({key: os.environ[key] for key in ("NAMESPACE", "IMAGE")})
for key, value in values.items():
    if value is None:
        raise SystemExit(f"{key}: parameter not set")
    if any(c in value for c in '"\\\n\r'):
        raise SystemExit(f"Invalid {key.removeprefix('TF_')}")
configmap = {"apiVersion": "v1", "kind": "ConfigMap", "metadata": {"name": "factory-env"},
             "data": {key: values[key] for key in env_spec}}
config_hash = hashlib.sha256(yaml.safe_dump(configmap["data"], sort_keys=True).encode()).hexdigest()
manifest = Path("k8s.yaml").read_text().replace("__NAMESPACE__", values["NAMESPACE"]).replace("__IMAGE__", values["IMAGE"]).replace("__CONFIG_HASH__", config_hash)
print(yaml.safe_dump(configmap, sort_keys=False) + "---\n" + manifest, end="")
PY
cluster rollout status deployment/factory --timeout=180s
