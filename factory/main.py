"""Wire the web process, internal model gate and independent reconcilers."""
import hashlib
import hmac
import json
import os
from pathlib import Path
from threading import Thread
from time import sleep, time

from flask import request
from psycopg.rows import dict_row
from psycopg_pool import ConnectionPool
from waitress import serve

from .cluster import Cluster
from .engine import Engine
from .gate import create_gate
from .github import GitHub
from .publish import Publisher
from .store import Store
from .web import create_app


def loop(step, delay):
    while True:
        try:
            step()
        except BlockingIOError:
            pass
        except Exception as exc:
            print(f"{step.__name__} failed: {type(exc).__name__}", flush=True)
        sleep(delay)


def main():
    config = dict(os.environ)
    secrets = Path(config.get("TF_SECRETS_DIR", "/secrets"))

    def secret(name):
        path = secrets / name
        return path.read_text().strip() if path.exists() else ""

    for name in ("worker-secret", "model-key", "database-url"):
        if value := secret(name):
            config["TF_" + name.upper().replace("-", "_")] = value
    pool = ConnectionPool(config["TF_DATABASE_URL"], kwargs={"row_factory": dict_row},
                          min_size=2, max_size=16, timeout=5, check=ConnectionPool.check_connection)
    store = Store(pool)
    app_id = config.get("TF_GITHUB_APP_ID") or json.loads(secret("app.json"))["id"]
    github = GitHub(config["TF_REPO"], app_id, secret("app.pem"), config.get("TF_GITHUB_API", "https://api.github.com"))
    engine = Engine(store, github, github, Publisher(github), Cluster(config), config)
    app = create_app(engine, pool, config)
    webhook = secret("webhook-secret").encode()

    @app.post("/hooks/github")
    def receive():
        signature = "sha256=" + hmac.digest(webhook, request.get_data(), hashlib.sha256).hex()
        if not webhook or not hmac.compare_digest(request.headers.get("X-Hub-Signature-256", ""), signature):
            return "", 403
        with pool.connection() as c:
            store.put(c, "dirty", time())
        return "", 202

    @app.get("/ready")
    def ready():
        return ("ok", 200) if store.get("synced") else ("Starting", 503)

    def sync():
        last = store.get("synced", 0)
        if last >= store.get("dirty", 0) and time() - last < (300 if webhook else 90):
            return
        try:
            engine.sync()
        except BlockingIOError:
            return
        except Exception:
            with pool.connection() as c:
                store.put(c, "failures", store.get("failures", 0) + 1)
            sleep(20)
            raise

    def prune():
        with store.lock(-4) as c:
            store.prune(c, int(time()) - 7 * 86400)

    for step, delay in ((sync, 2), (engine.tick, 1), (prune, 3600)):
        Thread(target=loop, args=(step, delay), daemon=True).start()
    gate = create_gate(pool, config)
    Thread(target=serve, args=(gate,), kwargs=dict(port=8081, threads=12), daemon=True).start()
    serve(app, port=8080, threads=144, connection_limit=512, expose_tracebacks=False)


if __name__ == "__main__":
    main()
