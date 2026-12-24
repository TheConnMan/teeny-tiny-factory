#!/bin/sh
set -eu
NAMESPACE=${NAMESPACE:?set NAMESPACE}
KUBECTL_CONTEXT=${KUBECTL_CONTEXT:?set KUBECTL_CONTEXT}
LOCAL_PORT=${LOCAL_PORT:?set LOCAL_PORT}
REMOTE_PORT=${REMOTE_PORT:-8080}
SELECTOR=${SELECTOR:-app=factory}
while true; do
  POD=$(kubectl --context "$KUBECTL_CONTEXT" -n "$NAMESPACE" get pods -l "$SELECTOR" \
    --field-selector=status.phase=Running -o jsonpath='{range .items[*]}{.metadata.name}{" "}{.status.conditions[?(@.type=="Ready")].status}{"\n"}{end}' 2>/dev/null | awk '$2 == "True" {print $1; exit}')
  if [ -z "$POD" ]; then
    sleep 3
    continue
  fi
  kubectl --context "$KUBECTL_CONTEXT" -n "$NAMESPACE" port-forward "pod/$POD" \
    --address 127.0.0.1 "$LOCAL_PORT:$REMOTE_PORT" || true
  sleep 2
done
