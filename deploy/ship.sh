#!/bin/sh
set -eu
NAMESPACE=${NAMESPACE:?set NAMESPACE}
KUBECTL_CONTEXT=${KUBECTL_CONTEXT:?set KUBECTL_CONTEXT}
IMPORT_HOST=${IMPORT_HOST:?set IMPORT_HOST}
IMPORT_CMD=${IMPORT_CMD:-sudo k3s ctr -n k8s.io images import -}
IMAGE_REPO=${IMAGE_REPO:-teeny-tiny-factory}
SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=${REPO_ROOT:-$(dirname -- "$SCRIPT_DIR")}
TARGET_DIR=${TARGET_DIR:-$REPO_ROOT/target}
LOCK_FILE=${LOCK_FILE:-$TARGET_DIR/image.lock}
DEPLOY_NAME=${DEPLOY_NAME:-factory}
mkdir -p "$TARGET_DIR"
exec 9>"$LOCK_FILE"
flock 9
if [ "${PLACEHOLDER:-0}" = "1" ]; then
  BIN=$TARGET_DIR/placeholder-factory
  rustc -O -o "$BIN" "$SCRIPT_DIR/placeholder/main.rs"
else
  CARGO_TARGET_DIR=$TARGET_DIR CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-4} \
    cargo build --release --manifest-path "$REPO_ROOT/Cargo.toml" -p factory
  BIN=$TARGET_DIR/release/factory
fi
HASH=$(sha256sum "$BIN" | cut -c1-12)
SHORT=$(git -C "$REPO_ROOT" rev-parse --short HEAD 2>/dev/null || echo nogit)
IMAGE=$IMAGE_REPO:$SHORT-$HASH
CTX="kubectl --context $KUBECTL_CONTEXT"
$CTX create namespace "$NAMESPACE" --dry-run=client -o yaml | $CTX apply -f -
if [ -n "${SECRET_DIR:-}" ]; then
  TEAM_ARG=
  if [ -f "$SECRET_DIR/team-logins" ]; then
    TEAM_ARG="--from-file=team-logins=$SECRET_DIR/team-logins"
  fi
  OAUTH_ARG=
  if [ -f "$SECRET_DIR/github-client-secret" ]; then
    OAUTH_ARG="--from-file=github-client-secret=$SECRET_DIR/github-client-secret"
  fi
  $CTX -n "$NAMESPACE" create secret generic factory --dry-run=client -o yaml \
    --from-file=app.json="$SECRET_DIR/app.json" \
    --from-file=app.pem="$SECRET_DIR/app.pem" \
    --from-file=model-key="$SECRET_DIR/model-key" \
    --from-file=admin-login="$SECRET_DIR/admin-login" $OAUTH_ARG $TEAM_ARG \
  | $CTX apply -f -
fi
BUILD_DIR=$(mktemp -d)
trap 'rm -rf "$BUILD_DIR"' EXIT INT TERM
cp "$BIN" "$BUILD_DIR/factory"
cp "$SCRIPT_DIR/Dockerfile" "$BUILD_DIR/Dockerfile"
docker build --quiet -t "$IMAGE" "$BUILD_DIR"
docker save "$IMAGE" | ssh "$IMPORT_HOST" "$IMPORT_CMD"
MANIFEST_SRC=${K8S_MANIFEST:-$SCRIPT_DIR/k8s.yaml}
sed -e "s|__NAMESPACE__|$NAMESPACE|g" -e "s|__IMAGE__|$IMAGE|g" \
  -e "s|__REPO_OWNER__|${TF_REPO_OWNER:-__REPO_OWNER__}|g" \
  -e "s|__REPO_NAME__|${TF_REPO_NAME:-__REPO_NAME__}|g" \
  -e "s|__ALLOWED_LOGINS__|${TF_ALLOWED_LOGINS:-__ALLOWED_LOGINS__}|g" \
  -e "s|__ORIGINS__|${TF_ORIGINS:-__ORIGINS__}|g" \
  -e "s|__MODEL_UPSTREAM__|${TF_MODEL_UPSTREAM:-__MODEL_UPSTREAM__}|g" \
  "$MANIFEST_SRC" > "$BUILD_DIR/k8s.yaml"
$CTX apply -f "$BUILD_DIR/k8s.yaml"
$CTX -n "$NAMESPACE" rollout status "deploy/$DEPLOY_NAME" --timeout=180s
RUNNING=$($CTX -n "$NAMESPACE" get pods -l app=factory -o jsonpath='{.items[0].spec.containers[0].image}')
if [ "$RUNNING" != "$IMAGE" ]; then
  echo "pod image $RUNNING != $IMAGE" >&2
  exit 1
fi
echo "shipped $IMAGE"
