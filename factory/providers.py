import base64
import hashlib
import ipaddress
import json
import re
import socket
from urllib.parse import urlsplit

import httpx
from cryptography.fernet import Fernet
def _fail(cond, message, error=ValueError):
    if cond:
        raise error(message)


class InvalidSetup(Exception):
    pass


def valid_model(value):
    return isinstance(value, str) and len(value) <= 160 and bool(
        re.fullmatch(r"[a-zA-Z0-9_.:-]+(?:/[a-zA-Z0-9_.:-]+)*", value))


def public_ip(value):
    try:
        ip = ipaddress.ip_address(value)
        if isinstance(ip, ipaddress.IPv6Address) and ip.ipv4_mapped:
            ip = ip.ipv4_mapped
        return ip.is_global and not (
            ip.is_private or ip.is_loopback or ip.is_link_local or ip.is_reserved
            or ip.is_multicast or ip.is_unspecified)
    except ValueError:
        return False


def model_url(raw):
    _fail(not isinstance(raw, str) or not raw or len(raw) > 2048 or any(c.isspace() for c in raw) or "\\" in raw, "Enter an HTTPS base URL.", InvalidSetup)
    _fail("@" in raw or "?" in raw or "#" in raw, "Use a base URL without credentials, a query string or a fragment.", InvalidSetup)
    try:
        parsed = urlsplit(raw)
        port = parsed.port
    except ValueError:
        raise InvalidSetup("Enter a valid HTTPS base URL.") from None
    _fail(parsed.scheme != "https" or not parsed.hostname, "Use an HTTPS base URL.", InvalidSetup)
    _fail(parsed.username is not None or parsed.password is not None, "Remove credentials from the base URL.", InvalidSetup)
    _fail(parsed.query or parsed.fragment, "Remove the query string or fragment from the base URL.", InvalidSetup)
    _fail(port is not None and not 1 <= port <= 65535, "Enter a valid port in the base URL.", InvalidSetup)
    host = parsed.hostname.lower()
    netloc = f"[{host}]" if ":" in host else host
    if port is not None and port != 443:
        netloc += f":{port}"
    return f"https://{netloc}{parsed.path.rstrip('/')}", host, port or 443


def model_addresses(host, port):
    try:
        infos = socket.getaddrinfo(host, port, type=socket.SOCK_STREAM)
    except OSError:
        raise InvalidSetup("The base URL host could not be resolved.") from None
    ips = []
    for info in infos:
        ip = info[4][0]
        _fail(not public_ip(ip), "The base URL must resolve only to public addresses.", InvalidSetup)
        if ip not in ips:
            ips.append(ip)
    _fail(not ips, "The base URL host could not be resolved.", InvalidSetup)
    return ips


class Providers:
    invalid = InvalidSetup
    public = dict(github=("app_id",), bitbucket=("username",), linear=("team", "users"),
                  jira=("base_url", "project", "email", "users"), slack=("channel", "users"),
                  model=("base_url", "model"))
    private = dict(github=("pem",), bitbucket=("token",), linear=("key",),
                   jira=("token",), slack=("bot_token", "app_token"), model=("key",))

    def __init__(self, pool, key, defaults, github, linear, local_admin=None, jira=None, bitbucket=None, env_model=None):
        self.pool, self.defaults, self.env_model = pool, defaults, env_model
        self.github, self.linear, self.local_admin = github, linear, local_admin
        self.jira, self.bitbucket = jira, bitbucket
        self.box = Fernet(base64.urlsafe_b64encode(hashlib.sha256(
            b"factory/providers/v1\0" + key.encode()).digest())) if len(key) >= 32 else None
        with pool.connection() as c:
            c.execute("SELECT pg_advisory_xact_lock(74129004)")
            c.execute("""CREATE TABLE IF NOT EXISTS provider_settings (
                singleton boolean PRIMARY KEY CHECK(singleton), version bigint, payload bytea)""")
            c.execute("INSERT INTO provider_settings VALUES(true,0,NULL) ON CONFLICT DO NOTHING")
            c.execute("ALTER TABLE provider_settings ADD COLUMN IF NOT EXISTS signin_version bigint NOT NULL DEFAULT 0")
            c.execute("ALTER TABLE provider_settings ADD COLUMN IF NOT EXISTS signin_payload bytea")

    def _read(self, c, columns):
        if c is None:
            with self.pool.connection() as c:
                row = c.execute(f"SELECT {columns} FROM provider_settings").fetchone()
        else:
            row = c.execute(f"SELECT {columns} FROM provider_settings").fetchone()
        if not row:
            return 0, {}
        version, payload = columns.split(",")
        return row[version], json.loads(self.box.decrypt(row[payload])) if row[payload] else {}

    def read(self, c=None):
        return self._read(c, "version,payload")

    def read_signin(self, c=None):
        return self._read(c, "signin_version,signin_payload")

    def signin(self, c=None):
        version, saved = self.read_signin(c)
        mounted = self.defaults.get("signin") or {}
        public = (mounted.get("public") or "").rstrip("/")
        if version == 0:
            value, source = mounted, "mounted"
            enabled = bool(value.get("client_id") and value.get("secret") and public)
        else:
            value = saved or {}
            source = "saved" if value.get("enabled") else "disabled"
            enabled = bool(value.get("enabled") and value.get("client_id") and value.get("secret") and public)
        if version == 0 and not enabled:
            source = "off"
        active = version == 0 or bool(value.get("enabled"))
        client_id = value.get("client_id", "") if active else ""
        secret = value.get("secret", "") if active else ""
        state = dict(mounted="Mounted", saved="Saved", disabled="Disabled", off="Not set up")[source]
        return dict(version=version, configured=enabled, mounted=source == "mounted",
                    disabled=source == "disabled", state=state, client_id=client_id,
                    secret=secret, public=public, callback=public + "/auth/github/callback" if public else "")

    def signin_public(self):
        value = self.signin()
        return dict(version=value["version"], configured=value["configured"], mounted=value["mounted"],
                    disabled=value["disabled"], state=value["state"], callback=value["callback"],
                    fields=dict(client_id=value["client_id"]))

    def status(self):
        version, changes = self.read()
        data = self.defaults | changes
        result = dict(version=version, tickets=data["tickets"], code=data.get("code", "github"), writable=bool(self.box))
        result["signin"] = self.signin_public()
        result["signin_version"] = result["signin"]["version"]
        for name, fields in self.public.items():
            values = data.get(name) or {}
            result[name] = dict(configured=bool(values), mounted=name not in changes and bool(values),
                                fields={k: values.get(k, "") for k in fields})
            if name == "model":
                result[name]["key_present"] = bool(values.get("key"))
                if not values.get("model"):
                    result[name]["fields"].pop("model", None)
                if not changes.get("model") and self.env_model:
                    result[name].update(configured=True, mounted=True, key_present=True,
                                        env=dict(self.env_model))
        return result

    def model_config(self, c=None):
        version, changes = self.read(c)
        values = (self.defaults | changes).get("model")
        model = dict(values) if isinstance(values, dict) and all(values.get(k) for k in ("base_url", "key")) else None
        return version, model

    def route(self, token):
        return json.loads(self.box.decrypt(token)) if self.box and token else None

    def _save(self, c, changes, version, error=InvalidSetup):
        result = c.execute("""UPDATE provider_settings SET version=version+1,payload=%s
                              WHERE version=%s""", (self.box.encrypt(json.dumps(changes).encode()), version))
        if not result.rowcount:
            raise error("Settings changed. Reload Admin before saving.")

    def set_model(self, c, model):
        if not self.box:
            return
        version, changes = self.read(c)
        old = (self.defaults | changes).get("model")
        if not isinstance(old, dict) or old.get("model") == model:
            return
        changes["model"] = dict(old, model=model)
        self._save(c, changes, version, ValueError)

    def model(self, c=None):
        return self.model_config(c)[1]

    def model_target(self, raw):
        base, host, port = model_url(raw)
        return host, port, urlsplit(base).path.rstrip("/") + "/chat/completions"

    def model_addresses(self, host, port):
        return model_addresses(host, port)

    def update(self, form):
        name, action = form.get("provider"), form.get("action")
        if name == "model":
            return self.update_model(form)
        if name == "signin":
            return self.update_signin(form)
        version, changes = self.read()
        data = self.defaults | changes
        _fail(not self.box, "Set a shared provider encryption key before setup.", InvalidSetup)
        _fail(str(version) != form.get("version"), "Settings changed. Reload Admin before saving.", InvalidSetup)
        if name == "tickets" and action == "select":
            choice = form.get("choice")
            _fail(choice not in ("github", "linear", "jira") or not data.get(choice), "Configure the selected ticket provider first.", InvalidSetup)
            self.check(choice, data[choice])
            changes["tickets"] = choice
        elif name == "code" and action == "select":
            choice = form.get("choice")
            _fail(choice not in ("github", "bitbucket") or not data.get(choice), "Configure the selected code provider first.", InvalidSetup)
            self.check(choice, data[choice])
            changes["code"] = choice
        elif name in self.public and action == "disconnect":
            changes[name] = None
            if name in ("linear", "jira") and data["tickets"] in ("both", name):
                changes["tickets"] = "github"
            if name == "bitbucket" and data.get("code") == "bitbucket":
                changes["code"] = "github"
        elif name in self.public and action in ("test", "connect"):
            old = data.get(name) or {}
            values = {k: form.get(k, old.get(k, "")).strip() for k in self.public[name]}
            _fail(name == "jira" and values["base_url"].rstrip("/") != (old.get("base_url") or "").rstrip("/") and not form.get("token", "").strip(), "Enter a new API token when changing the Jira site URL.", InvalidSetup)
            for k in self.private[name]:
                values[k] = form.get(k, "").strip() or old.get(k, "")
            self.check(name, values)
            if action == "test":
                return
            changes[name] = values
        else:
            raise InvalidSetup("Unknown provider action.")
        with self.pool.connection() as c:
            self._save(c, changes, version)

    def update_signin(self, form):
        action = form.get("action")
        _fail(not self.box, "Set a shared provider encryption key before setup.", InvalidSetup)
        if action in ("connect", "save", "enable", "rotate"):
            enabled = True
        elif action in ("disable", "disconnect"):
            enabled = False
        else:
            raise InvalidSetup("Unknown provider action.")
        public = ((self.defaults.get("signin") or {}).get("public") or "").rstrip("/")
        with self.pool.connection() as c, c.transaction():
            c.execute("SELECT pg_advisory_xact_lock(74129005)")
            version, _ = self.read_signin(c)
            _fail(str(version) != str(form.get("version")), "Settings changed. Reload Admin before saving.", InvalidSetup)
            if enabled:
                _fail(not public.startswith(("https://", "http://")), "Set TF_PUBLIC_URL before enabling GitHub sign-in.", InvalidSetup)
                client_id = form.get("client_id", "").strip()
                secret = (form.get("client_secret") or form.get("secret") or "").strip()
                _fail(not client_id or not secret, "Enter the GitHub OAuth Client ID and client secret.", InvalidSetup)
                value = dict(enabled=True, client_id=client_id, secret=secret)
            else:
                _fail(not (self.local_admin and self.local_admin()), "Keep a local administrator account before disabling GitHub sign-in.", InvalidSetup)
                value = dict(enabled=False)
            result = c.execute("""UPDATE provider_settings SET signin_version=signin_version+1, signin_payload=%s
                                  WHERE signin_version=%s""",
                               (self.box.encrypt(json.dumps(value).encode()), version))
            _fail(not result.rowcount, "Settings changed. Reload Admin before saving.", InvalidSetup)
            if c.execute("SELECT to_regclass('web_oauth') AS t").fetchone()["t"]:
                c.execute("DELETE FROM web_oauth")
            if not enabled and c.execute("SELECT to_regclass('web_sessions') AS t").fetchone()["t"]:
                c.execute("DELETE FROM web_sessions WHERE github IS NOT NULL")

    def update_model(self, form):
        action = form.get("action")
        _fail(action not in ("connect", "save", "test"), "Unknown provider action.", InvalidSetup)
        _fail(not self.box, "Set a shared provider encryption key before setup.", InvalidSetup)
        with self.pool.connection() as c, c.transaction():
            c.execute("SELECT pg_advisory_xact_lock(-5)")
            version, changes = self.read(c)
            _fail(str(version) != str(form.get("version")), "Settings changed. Reload Admin before saving.", InvalidSetup)
            old = (self.defaults | changes).get("model") or {}
            submitted = form.get("base_url", "").strip()
            base, host, port = model_url(submitted)
            model = form.get("model", "").strip() or old.get("model", "")
            key = form.get("key", "").strip()
            _fail(model and not valid_model(model), "Enter a valid default model name.", InvalidSetup)
            if not key:
                _fail(not old.get("key"), "Enter an API key for the first setup.", InvalidSetup)
                _fail(base != old.get("base_url"), "Enter a new API key when changing the base URL.", InvalidSetup)
                key = old["key"]
            model_addresses(host, port)
            if action == "test":
                return
            if base != old.get("base_url") or key != old.get("key"):
                route = dict(base_url=old["base_url"], key=old["key"]) if old.get("base_url") and old.get("key") else {}
                token = self.box.encrypt(json.dumps(route).encode())
                if c.execute("SELECT to_regclass('jobs') AS t").fetchone()["t"]:
                    c.execute("UPDATE jobs SET model_route=%s WHERE model_route IS NULL", (token,))
            changes["model"] = dict(base_url=base, key=key, **({"model": model} if model else {}))
            self._save(c, changes, version)

    def check(self, name, v):
        if name == "model":
            _fail(not all(v.get(k) for k in ("base_url",) + self.private[name]), "Enter an HTTPS base URL and API key.", InvalidSetup)
            _, host, port = model_url(v["base_url"])
            _fail(v.get("model") and not valid_model(v["model"]), "Enter a valid default model name.", InvalidSetup)
            model_addresses(host, port)
            return
        _fail(not all(v.values()), "Fill in all required fields.", InvalidSetup)
        try:
            _fail(name == "github" and not re.fullmatch("[0-9]+", v["app_id"]), "Enter the numeric GitHub App ID.", InvalidSetup)
            if name not in ("github", "bitbucket"):
                try:
                    users = json.loads(v["users"])
                    if not isinstance(users, dict) or not users or not all(
                            uid and isinstance(login, str) and re.fullmatch(r"[\w-]+", login)
                            for uid, login in users.items()):
                        raise ValueError
                except ValueError:
                    raise InvalidSetup("Pair each member ID with a GitHub login.")
            if name == "jira":
                base, host, port = model_url(v["base_url"])
                _fail(not re.fullmatch(r"https://[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.atlassian\.net", base.lower()), "Use a Jira Cloud site URL (https://your-site.atlassian.net).", InvalidSetup)
                model_addresses(host, port)
                _fail(not re.fullmatch(r"[A-Z][A-Z0-9_]*", v["project"]), "Enter an uppercase Jira project key (for example ENG).", InvalidSetup)
            if name in ("github", "bitbucket", "linear", "jira"):
                factory = getattr(self, name)
                _fail(not factory, f"{name.title()} setup unavailable.", InvalidSetup)
                try:
                    factory(v).verify()
                except ValueError as exc:
                    raise InvalidSetup(str(exc)) from None
            elif name == "slack":
                _fail(not all(re.fullmatch("[UW][A-Z0-9]{8,}", uid) for uid in users), "Copy each Slack member ID from their profile.", InvalidSetup)
                if not (v["bot_token"].startswith("xoxb-") and v["app_token"].startswith("xapp-")
                        and re.fullmatch("[CG][A-Z0-9]+", v["channel"])):
                    raise InvalidSetup("Use xoxb and xapp tokens and a channel ID starting with C or G.")
                with httpx.Client(base_url="https://slack.com/api/", timeout=8) as client:
                    def call(method, token, **params):
                        response = client.post(method, headers={"Authorization": "Bearer " + v[token]}, data=params)
                        result = response.raise_for_status().json()
                        _fail(not result.get("ok"), "Check Slack tokens, app scopes and channel access.", InvalidSetup)
                        return result
                    bot = call("auth.test", "bot_token")
                    try:
                        channel = call("conversations.info", "bot_token", channel=v["channel"])["channel"]
                    except InvalidSetup:
                        call("conversations.history", "bot_token", channel=v["channel"], limit=1)
                        channel = {"is_member": True}
                    _fail(not bot.get("bot_id") or not channel.get("is_member") or channel.get("is_archived"), "Invite the bot to an active channel.", InvalidSetup)
                    _fail(not call("apps.connections.open", "app_token").get("url", "").startswith("wss://"), "Enable Socket Mode and grant connections:write.", InvalidSetup)
        except InvalidSetup:
            raise
        except Exception:
            raise InvalidSetup(dict(github="Check the App ID, private key and repository installation.",
                                    bitbucket="Check the Bitbucket token, username and repository access.",
                                    linear="Check the API key, team key and team access.",
                                    jira="Check the Jira URL, email, API token and project key.",
                                    slack="Check Slack credentials and try again.")[name]) from None
