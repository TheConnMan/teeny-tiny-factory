"""Wire the web process, internal model gate and independent reconcilers."""
import json
import os
from pathlib import Path
from threading import Thread
from time import sleep, time

from psycopg.rows import dict_row
from psycopg_pool import ConnectionPool
from waitress import serve

from .cluster import Cluster
from .engine import Engine
from .gate import create_gate
from .github import GitHub
from .hooks import hooks
from .linear import Linear
from .notifications import Slack
from .publish import Publisher
from .slack import SlackBot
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
    linear_key = secret("linear-key")
    linear = Linear(linear_key, config["TF_LINEAR_TEAM"], json.loads(secret("linear-users.json"))) if linear_key else None
    slack_url = secret("slack-webhook")
    slack = Slack(slack_url, config["TF_PUBLIC_URL"]) if slack_url else None
    slack_bot_token = secret("slack-bot-token")
    slack_app_token = secret("slack-app-token")
    slack_channel = config.get("TF_SLACK_CHANNEL", "").strip()
    slack_users = json.loads(secret("slack-users.json") or "{}") if (slack_bot_token and slack_app_token) else {}
    slack_bot = (
        SlackBot(slack_bot_token, slack_app_token, slack_channel, slack_users, config.get("TF_PUBLIC_URL", ""))
        if slack_bot_token and slack_app_token and slack_channel else None
    )
    engine = Engine(store, github, github, Publisher(github), Cluster(config), config, linear,
                    bool(slack), bool(slack_bot))
    app = create_app(engine, pool, config)
    webhook = secret("webhook-secret").encode()
    linear_hook = secret("linear-webhook-secret").encode() if linear else b""
    if webhook or linear_hook:
        signed = hooks(store, engine.repo, webhook, linear_hook)
        Thread(target=serve, args=(signed,), kwargs=dict(port=8083, threads=4), daemon=True).start()
    if slack:
        Thread(target=loop, args=(lambda: store.deliver(slack), 1), daemon=True).start()
    if slack_bot:
        Thread(target=loop, args=(lambda: store.deliver_slack(slack_bot), 1), daemon=True).start()
        Thread(target=loop, args=(lambda: slack_bot.listen(engine.handle_slack), 2), daemon=True).start()

    @app.get("/ready")
    def ready():
        return ("ok", 200) if store.get("synced") else ("Starting", 503)

    def sync():
        last = store.get("synced", 0)
        interval = 300 if webhook and (not linear or linear_hook) else 90
        if last >= store.get("dirty", 0) and time() - last < interval:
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
