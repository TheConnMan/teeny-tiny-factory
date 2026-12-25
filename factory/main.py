"""Wire the web process, internal model gate and independent reconcilers."""
import json
import os
from pathlib import Path
from threading import Event, Thread
from time import sleep, time

from psycopg.rows import dict_row
from psycopg_pool import ConnectionPool
from pydantic_settings import BaseSettings, SettingsConfigDict
from waitress import serve

from .bitbucket import Bitbucket
from .cluster import Cluster
from .engine import Engine
from .gate import create_gate
from .github import GitHub
from .hooks import hooks
from .jira import JiraTracker
from .linear import Linear
from .notifications import Slack
from .publish import Publisher
from .providers import Providers, model_url
from .slack import SlackBot
from .store import Store
from .web import accounts, create_app

def loop(step, delay):
    while True:
        try:
            step()
        except BlockingIOError:
            pass
        except Exception as exc:
            print(f"{step.__name__} failed: {type(exc).__name__}", flush=True)
        sleep(delay)

def provider_store(pool, config, secret):
    app_id = config.get("TF_GITHUB_APP_ID") or json.loads(secret("app.json") or "{}").get("id")
    pem, lkey, jtok, bbtok = secret("app.pem"), secret("linear-key"), secret("jira-token"), secret("bitbucket-token")
    has_gh, has_bb = bool(app_id and pem), bool(bbtok and config.get("TF_BITBUCKET_USER"))
    defaults = dict(
        code="bitbucket" if has_bb and not has_gh else "github",
        tickets=("both" if (lkey or jtok) else "github") if has_gh else ("jira" if jtok else "linear" if lkey else "github"),
        signin=dict(client_id=config.get("TF_GITHUB_CLIENT_ID", ""),
                    secret=secret("github-client-secret"),
                    public=config.get("TF_PUBLIC_URL", "").rstrip("/")),
    )
    if has_gh:
        defaults["github"] = dict(app_id=str(app_id), pem=pem)
    if has_bb:
        defaults["bitbucket"] = dict(username=config["TF_BITBUCKET_USER"], token=bbtok)
    if lkey:
        defaults["linear"] = dict(key=lkey, team=config["TF_LINEAR_TEAM"], users=secret("linear-users.json"))
    if jtok and config.get("TF_JIRA_URL") and config.get("TF_JIRA_PROJECT"):
        defaults["jira"] = dict(base_url=config["TF_JIRA_URL"], project=config["TF_JIRA_PROJECT"],
                                email=config.get("TF_JIRA_EMAIL", ""), token=jtok, users=secret("jira-users.json") or "{}")
    if secret("slack-bot-token") and secret("slack-app-token") and config.get("TF_SLACK_CHANNEL"):
        defaults["slack"] = dict(bot_token=secret("slack-bot-token"), app_token=secret("slack-app-token"),
                                 channel=config["TF_SLACK_CHANNEL"], users=secret("slack-users.json") or "{}")

    def github(v):
        return GitHub(config["TF_REPO"], v["app_id"], v["pem"], config.get("TF_GITHUB_API", "https://api.github.com"))

    def bitbucket(v):
        return Bitbucket(config["TF_REPO"], v["token"], v.get("username", ""), config.get("TF_BITBUCKET_API", "https://api.bitbucket.org/"),
                         json.loads(secret("bitbucket-users.json") or "{}"))

    def linear(v):
        return Linear(v["key"], v["team"], json.loads(v["users"]))

    def jira(v):
        return JiraTracker(v["base_url"], v["email"], v["token"], v["project"], json.loads(v["users"]))

    env_model = None
    if config.get("TF_MODEL_UPSTREAM") and (config.get("TF_MODEL_KEY") or secret("model-key")):
        try:
            _, host, _ = model_url(config["TF_MODEL_UPSTREAM"])
        except Providers.invalid:
            pass
        else:
            env_model = dict(host=host, name="OpenRouter" if host == "openrouter.ai" else host)
    key = config.get("TF_PROVIDER_KEY") or secret("provider-key") or config["TF_WORKER_SECRET"]
    config["TF_PROVIDER_KEY"] = key
    directory = Path(config.get("TF_SECRETS_DIR", "/secrets"))

    def local_admin():
        try:
            return any(role == "admin" for role, _ in accounts(config, directory).values())
        except (OSError, ValueError):
            return False

    return Providers(pool, key, defaults, github, linear, local_admin, jira, bitbucket, env_model=env_model)

class Disconnected:
    def __getattr__(self, name):
        raise ValueError("Connect a code host in Admin first.")

def refresh_providers(engine, providers, public_url=""):
    engine.providers = providers
    version, changes = providers.read()
    if version == getattr(engine, "provider_version", None): return
    values = providers.defaults | changes
    code, tickets = values.get("code", "github"), values["tickets"]
    github = providers.github(values["github"]) if values.get("github") else None
    bitbucket = providers.bitbucket(values["bitbucket"]) if values.get("bitbucket") else None
    host = (bitbucket if code == "bitbucket" else github) or Disconnected()
    tracker = github
    external = (providers.jira(values["jira"]) if tickets == "jira" and values.get("jira")
                else providers.linear(values["linear"]) if tickets == "linear" and values.get("linear")
                else providers.linear(values["linear"]) if tickets == "both" and values.get("linear")
                else providers.jira(values["jira"]) if tickets == "both" and values.get("jira") else None)
    engine.host, engine.tracker, engine.external, engine.ticket_source = host, tracker, external, tickets
    engine.publisher = Publisher(host) if not isinstance(host, Disconnected) else host
    if getattr(engine, "slack_bot", None):
        engine.slack_bot.stop.set()
    bot = None
    if v := values.get("slack"):
        bot = SlackBot(v["bot_token"], v["app_token"], v["channel"], json.loads(v["users"]), public_url)
        bot.stop = Event()
    engine.slack_bot, engine.slack = bot, bool(bot)
    engine.provider_version = version
    with providers.pool.connection() as c:
        engine.store.put(c, "dirty", time())

class Settings(BaseSettings):
    model_config = SettingsConfigDict(extra="allow")
    TF_DATABASE_URL: str
    TF_WORKER_SECRET: str
    TF_REPO: str
    AGENT_IMAGE: str
    TF_PUBLIC_URL: str = ""
    FACTORY_SERVICE_HOST: str | None = None
    TF_GATE_HOST: str | None = None

def main():
    config = dict(os.environ)
    secrets = Path(config.get("TF_SECRETS_DIR", "/secrets"))

    def secret(name):
        path = secrets / name
        return path.read_text().strip() if path.exists() else ""

    for name in ("worker-secret", "model-key", "database-url"):
        if value := secret(name):
            config["TF_" + name.upper().replace("-", "_")] = value
    config = Settings(**config).model_dump()
    pool = ConnectionPool(config["TF_DATABASE_URL"], kwargs={"row_factory": dict_row},
                          min_size=2, max_size=16, timeout=5, check=ConnectionPool.check_connection)
    store = Store(pool)
    providers = provider_store(pool, config, secret)
    slack_url = secret("slack-webhook")
    slack = Slack(slack_url, config["TF_PUBLIC_URL"]) if slack_url else None
    engine = Engine(store, None, None, None, Cluster(config), config, notifications=bool(slack))
    refresh_providers(engine, providers, config.get("TF_PUBLIC_URL", ""))
    app = create_app(engine, pool, config, providers)
    webhook = secret("webhook-secret").encode()
    linear_hook = secret("linear-webhook-secret").encode()
    jira_hook = secret("jira-webhook-secret").encode()
    bb_hook = secret("bitbucket-webhook-secret").encode()
    if webhook or linear_hook or jira_hook or bb_hook:
        signed = hooks(store, engine.repo, webhook, linear_hook, jira_hook, bb_hook)
        Thread(target=serve, args=(signed,), kwargs=dict(port=8083, threads=4), daemon=True).start()
    if slack:
        Thread(target=loop, args=(lambda: store.deliver(slack), 1), daemon=True).start()

    def listen():
        if bot := engine.slack_bot:
            bot.listen(engine.handle_slack, stop=bot.stop, timeout=2)

    def deliver():
        if bot := engine.slack_bot:
            store.deliver_slack(bot)

    @app.get("/ready")
    def ready():
        return ("ok", 200) if isinstance(engine.host, Disconnected) or (not engine.tracker and not engine.external) or store.get("synced") else ("Starting", 503)

    def sync():
        if isinstance(engine.host, Disconnected): return
        last = store.get("synced", 0)
        interval = 300 if (webhook or bb_hook) and (not engine.external or linear_hook or jira_hook) else 90
        if last >= store.get("dirty", 0) and time() - last < interval: return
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

    def tick():
        refresh_providers(engine, providers, config.get("TF_PUBLIC_URL", ""))
        if not isinstance(engine.host, Disconnected):
            engine.tick()

    for step, delay in ((sync, 2), (tick, 1), (prune, 3600), (listen, 2), (deliver, 1)):
        Thread(target=loop, args=(step, delay), daemon=True).start()
    gate = create_gate(pool, config, providers)
    Thread(target=serve, args=(gate,), kwargs=dict(port=8081, threads=12), daemon=True).start()
    serve(app, port=8080, threads=144, connection_limit=512, expose_tracebacks=False)

if __name__ == "__main__":
    main()
