#!/bin/sh
set -eu
NAMESPACE=${NAMESPACE:?set NAMESPACE}
KUBECTL_CONTEXT=${KUBECTL_CONTEXT:?set KUBECTL_CONTEXT}
if [ -n "${UNIT_NAME:-}" ]; then
  systemctl --user disable --now "$UNIT_NAME" 2>/dev/null || true
  rm -f "$HOME/.config/systemd/user/$UNIT_NAME"
  systemctl --user daemon-reload || true
fi
kubectl --context "$KUBECTL_CONTEXT" delete namespace "$NAMESPACE" --ignore-not-found
