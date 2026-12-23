#!/bin/sh
set -eu
NAMESPACE=${NAMESPACE:?set NAMESPACE}
KUBECTL_CONTEXT=${KUBECTL_CONTEXT:?set KUBECTL_CONTEXT}
LOCAL_PORT=${LOCAL_PORT:?set LOCAL_PORT}
REMOTE_PORT=${REMOTE_PORT:-8080}
SELECTOR=${SELECTOR:-app=factory}
while true; do
  POD=$(kubectl --context "$KUBECTL_CONTEXT" -n "$NAMESPACE" get pods -l "$SELECTOR" \
    --field-selector=status.phase=Running -o jsonpath='{.items[0].metadata.name}' 2>/dev/null || true)
  if [ -z "$POD" ]; then
    sleep 3
    continue
  fi
  kubectl --context "$KUBECTL_CONTEXT" -n "$NAMESPACE" port-forward "pod/$POD" \
    --address 127.0.0.1 "$LOCAL_PORT:$REMOTE_PORT" || true
  sleep 2
done
