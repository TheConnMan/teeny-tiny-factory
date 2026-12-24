"""Signed delivery only. Events request a fresh read from the source."""
import hashlib
import hmac
import time

from flask import Flask, request


def hooks(store, repo, github=b"", linear=b"", jira=b"", bitbucket=b""):
    app = Flask(__name__, static_folder=None)
    app.config["MAX_CONTENT_LENGTH"] = 4 * 1024 * 1024
    specs = {
        "github": (github, "X-Hub-Signature-256", "sha256="),
        "linear": (linear, "Linear-Signature", ""),
        "jira": (jira, "X-Hub-Signature", "sha256="),
        "bitbucket": (bitbucket, "X-Hub-Signature", "sha256="),
    }

    @app.post("/hooks/<provider>")
    def receive(provider):
        if provider not in specs:
            return "", 404
        key, header, prefix = specs[provider]
        if not key:
            return "", 404
        expected = prefix + hmac.digest(key, request.get_data(), hashlib.sha256).hex()
        if not hmac.compare_digest(request.headers.get(header, "").encode(), expected.encode()):
            return "", 403
        body = request.get_json(silent=True)
        if not isinstance(body, dict):
            return "", 400
        if provider in ("github", "bitbucket"):
            source = body.get("repository") or {}
            if not isinstance(source, dict) or str(source.get("full_name")).lower() != repo.lower():
                return "", 403
        elif provider == "linear":
            ts = body.get("webhookTimestamp")
            if type(ts) is not int or abs(time.time() * 1000 - ts) > 60000:
                return "", 403
        delivery = hashlib.sha256(request.data).hexdigest()
        with store.pool.connection() as c:
            if store.delivered(c, delivery):
                store.put(c, "dirty", time.time())
        return "", 202

    return app
