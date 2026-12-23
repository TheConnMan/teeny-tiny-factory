#!/usr/bin/env bash
set +x
set -euo pipefail
umask 077
ROOT=$(dirname "$(dirname "$(realpath "$0")")")
config=$(realpath -e "${TTF_DEPLOY_ENV:-./deploy.env}")
[[ $config != "$ROOT/"* ]] || { echo "Keep deploy.env outside the checkout" >&2; exit 1; }
# shellcheck source=/dev/null
source "$config" >/dev/null 2>&1
cd "$ROOT/deploy"
ENABLE_SLACK=${ENABLE_SLACK:-0}
APPLY_NETWORK_POLICY=${APPLY_NETWORK_POLICY:-1}
MAX_CONCURRENT=${MAX_CONCURRENT:-3}
for key in SOURCE_DIR STATE_DIR KUBE_CONTEXT KUBE_SERVER NAMESPACE DOCKER_CONTEXT_NAME IMPORT_HOST \
    WORKER_REPOSITORY WORKER_HOME AGENT_IMAGE WEB_PORT DB_PORT REPO LABEL PEOPLE GITHUB_API_URL \
    GITHUB_GIT_URL GITHUB_BOT MODEL_IP MODEL_PORT MODEL_URL PLANNER_MODEL IMPLEMENTER_MODEL \
    REGISTRY_CIDRS ENABLE_SLACK APPLY_NETWORK_POLICY MAX_CONCURRENT; do
  [[ -n ${!key:-} ]] || { echo "Missing $key" >&2; exit 1; }
  export "${key?}"
done
[[ $ENABLE_SLACK =~ ^[01]$ && $APPLY_NETWORK_POLICY =~ ^[01]$ ]]
KUBECTL=$(command -v kubectl)
REGISTRY_TARGETS=$(python3 -c '
import ipaddress,json,sys
print(json.dumps([{"ipBlock":{"cidr":str(ipaddress.ip_network(c))}} for c in sys.argv[1].split()]))
' "$REGISTRY_CIDRS")
export ROOT KUBECTL REGISTRY_TARGETS
bin=$ROOT/target/release/ttf
src=$SOURCE_DIR
state=$STATE_DIR
units=$HOME/.config/systemd/user
ns=$NAMESPACE
k() { kubectl --context "$KUBE_CONTEXT" -n "$ns" "$@"; }
engine() { docker --context "$DOCKER_CONTEXT_NAME" "$@"; }
remote() { ssh -o BatchMode=yes -- "$IMPORT_HOST" "$@"; }
import_image() { engine save "$1" | remote 'sudo -n k3s ctr images import -'; }
secret() {
  if ! (k create secret generic "$@" --dry-run=client -o json |
      k apply --server-side -f -) >/dev/null 2>&1; then
    echo "Failed to install secret $1" >&2
    exit 1
  fi
}
[[ -x "$bin" ]] || { echo "Rebuild release ttf first" >&2; exit 1; }
install -d -m700 "$state"
exec 9>"$state/lock"
flock -n 9
build=$(mktemp -d)
trap 'rm -rf "$build"' EXIT
install -m755 "$bin" "$(command -v kubectl)" start-worker "$build/"
install -m644 Dockerfile "$build/"
envsubst < kubeconfig.template > "$build/kubeconfig"
id=$(cd "$build" && sha256sum ./* | sha256sum | cut -c1-20)
export WORKER_IMAGE="$WORKER_REPOSITORY:$id"
# shellcheck disable=SC2016
if ! (k create secret generic ttf-login --from-file=login="$src/admin-login" --dry-run=client -o json |
    python3 -c '
import base64,json,re,subprocess,sys
raw=base64.b64decode(json.load(sys.stdin)["data"]["login"]).decode().rstrip("\r\n")
if raw.startswith("{"):
    obj=json.loads(raw)
    user,pw=obj["username"],obj["password"]
else:
    user,pw=re.split(r"[:\s]+",raw,maxsplit=1)
if not re.fullmatch(r"[A-Za-z0-9_.@-]+",user) or not pw or "\n" in pw:
    sys.exit(1)
hashed=subprocess.run([sys.argv[1],"hash-password"],input=pw,text=True,capture_output=True,check=True).stdout.strip()
if not hashed.startswith("$argon2id$") or "\n" in hashed:
    sys.exit(1)
with open(sys.argv[2],"w") as f:
    f.write(user+":"+hashed+"\n")
' "$bin" "$state/passwords.new") 2>/dev/null; then
  echo "Check admin-login format and release hash-password support" >&2
  exit 1
fi
chmod 600 "$state/passwords.new"
mv "$state/passwords.new" "$state/passwords"
engine build -t "$WORKER_IMAGE" "$build"
import_image "$WORKER_IMAGE"
images=$(remote 'sudo -n k3s ctr -n k8s.io images ls -q')
if ! grep -Fxq -- "$AGENT_IMAGE" <<< "$images"; then
  import_image "$AGENT_IMAGE"
fi
k create namespace "$ns" --dry-run=client -o yaml | k apply -f -
if [[ ! -s "$state/password" ]]; then
  [[ -z $(k get pvc ttf-postgres --ignore-not-found -o name) ]] ||
    { echo "Restore the existing database password before applying" >&2; exit 1; }
  openssl rand -hex 32 > "$state/password"
fi
printf 'DATABASE_URL=postgres://postgres:%s@127.0.0.1:%s/ttf\n' "$(< "$state/password")" "$DB_PORT" > "$state/web.env"
secret ttf-postgres --from-file=password="$state/password"
secret ttf-github --from-file="$src/app.json" --from-file="$src/app.pem" --from-file="$src/token.sh"
if [[ $ENABLE_SLACK == 1 ]]; then
  secret ttf-slack --from-file="$src/slack-token" --from-file="$src/slack-channel"
fi
secret ttf-model-key --from-file=model-key="$src/model-key"
secret ttf-passwords --from-file=passwords="$state/passwords"
envsubst < base.yaml.template | k apply -f -
k rollout status deployment/ttf-postgres --timeout=180s
render_worker() {
  if [[ $ENABLE_SLACK == 1 ]]; then
    envsubst < worker.yaml.template
  else
    sed '/name: slack, mountPath/d; /- name: slack$/{N;d;}' worker.yaml.template | envsubst
  fi
}
render_worker | k apply -f -
k rollout status deployment/ttf-work --timeout=180s
mkdir -p "$units"
for unit in ttf-web.service port-forward.service; do
  envsubst < "$unit.template" > "$units/$unit"
done
systemctl --user daemon-reload
systemctl --user enable port-forward.service ttf-web.service
systemctl --user restart port-forward.service ttf-web.service
curl --silent --show-error --fail --retry 10 --retry-connrefused --retry-delay 1 --max-time 5 -o /dev/null "http://127.0.0.1:$WEB_PORT/login"
