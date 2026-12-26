"""Shared, versioned provider configuration. Secrets never enter the public projection."""
import base64
import hashlib
import ipaddress
import json
import re
import socket
from contextlib import nullcontext
from urllib.parse import urlsplit

import httpx
from cryptography.fernet import Fernet

from .domain import valid_model


class InvalidSetup(Exception):
    pass


def _require(ok, message):
    if not ok:
        raise InvalidSetup(message)


def public_ip(value):
    try:
        ip = ipaddress.ip_address(value)
        if isinstance(ip, ipaddress.IPv6Address) and ip.ipv4_mapped:
            ip = ip.ipv4_mapped
        return ip.is_global and not (ip.is_private or ip.is_loopback or ip.is_link_local
                                      or ip.is_reserved or ip.is_multicast or ip.is_unspecified)
    except ValueError:
        return False


def model_url(raw):
    _require(isinstance(raw, str) and raw and len(raw) <= 2048 and not any(c.isspace() for c in raw)
             and "\\" not in raw, "Enter an HTTPS base URL.")
    _require("@" not in raw and "?" not in raw and "#" not in raw,
             "Use a base URL without credentials, a query string or a fragment.")
    try:
        parsed = urlsplit(raw)
        port = parsed.port
    except ValueError:
        raise InvalidSetup("Enter a valid HTTPS base URL.") from None
    _require(parsed.scheme == "https" and parsed.hostname, "Use an HTTPS base URL.")
    _require(parsed.username is None and parsed.password is None, "Remove credentials from the base URL.")
    _require(not parsed.query and not parsed.fragment, "Remove the query string or fragment from the base URL.")
    _require(port is None or 1 <= port <= 65535, "Enter a valid port in the base URL.")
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
        _require(public_ip(ip), "The base URL must resolve only to public addresses.")
        if ip not in ips:
            ips.append(ip)
    _require(ips, "The base URL host could not be resolved.")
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
        with pool.connection() as c, c.transaction():
            c.execute("SELECT pg_advisory_xact_lock(74129004)")
            c.execute("SELECT pg_advisory_xact_lock(74129005)")
            c.execute("""CREATE TABLE IF NOT EXISTS provider_settings (
                singleton boolean PRIMARY KEY CHECK(singleton), version bigint, payload bytea)""")
            c.execute("INSERT INTO provider_settings VALUES(true,0,NULL) ON CONFLICT DO NOTHING")
            has_legacy = c.execute("SELECT 1 FROM information_schema.columns WHERE table_name='provider_settings' AND column_name='signin_payload'").fetchone()
            if has_legacy and self.box:
                row = c.execute("SELECT version, payload, signin_version, signin_payload FROM provider_settings FOR UPDATE").fetchone()
                if row and row["signin_version"] and row["signin_payload"] is not None:
                    data = json.loads(self.box.decrypt(row["payload"])) if row["payload"] else {}
                    if "signin" not in data:
                        sig = json.loads(self.box.decrypt(row["signin_payload"]))
                        data["signin"] = dict(sig, version=row["signin_version"])
                        c.execute("UPDATE provider_settings SET version=version+1, payload=%s, signin_payload=NULL WHERE version=%s",
                                  (self.box.encrypt(json.dumps(data).encode()), row["version"]))

    def read(self, c=None):
        with (self.pool.connection() if c is None else nullcontext(c)) as conn:
            row = conn.execute("SELECT version, payload FROM provider_settings").fetchone()
        if not row:
            return 0, {}
        return row["version"], json.loads(self.box.decrypt(row["payload"])) if row["payload"] else {}

    def _write(self, c, version, value):
        return c.execute("UPDATE provider_settings SET version=version+1, payload=%s WHERE version=%s",
                         (self.box.encrypt(json.dumps(value).encode()), version)).rowcount

    def signin(self, c=None):
        _, changes = self.read(c)
        saved = changes.get("signin") if isinstance(changes.get("signin"), dict) else None
        version = int(saved.get("version", 0)) if saved else 0
        mounted = self.defaults.get("signin") or {}
        public = (mounted.get("public") or "").rstrip("/")
        value = mounted if version == 0 else saved
        active = version == 0 or bool(value.get("enabled"))
        enabled = bool(value.get("client_id") and value.get("secret") and public and active)
        source = ("mounted" if enabled else "off") if version == 0 else ("saved" if value.get("enabled") else "disabled")
        client_id, secret = (value.get("client_id", ""), value.get("secret", "")) if active else ("", "")
        state = dict(mounted="Mounted", saved="Saved", disabled="Disabled", off="Not set up")[source]
        return dict(version=version, configured=enabled, mounted=source == "mounted",
                    disabled=source == "disabled", state=state, client_id=client_id,
                    secret=secret, public=public, callback=public + "/auth/github/callback" if public else "")

    def status(self):
        version, changes = self.read()
        data = self.defaults | changes
        sig = self.signin()
        result = dict(version=version, tickets=data["tickets"], code=data.get("code", "github"), writable=bool(self.box),
                      signin=dict({k: sig[k] for k in ("version", "configured", "mounted", "disabled", "state", "callback")},
                                  fields=dict(client_id=sig["client_id"])))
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

    def set_model(self, c, model):
        if not self.box:
            return
        version, changes = self.read(c)
        old = (self.defaults | changes).get("model")
        if not isinstance(old, dict) or old.get("model") == model:
            return
        changes["model"] = dict(old, model=model)
        if not self._write(c, version, changes):
            raise ValueError("Settings changed. Reload Admin before saving.")

    def model(self, c=None):
        return self.model_config(c)[1]

    def model_target(self, raw):
        base, host, port = model_url(raw)
        return host, port, urlsplit(base).path.rstrip("/") + "/chat/completions"

    def model_addresses(self, host, port):
        return model_addresses(host, port)

    def update(self, form):
        name, action = form.get("provider"), form.get("action")
        _require(self.box, "Set a shared provider encryption key before setup.")
        if name in ("signin", "model"):
            with self.pool.connection() as c, c.transaction():
                c.execute("SELECT pg_advisory_xact_lock(%s)", (74129005 if name == "signin" else -5,))
                version, changes = self.read(c)
                data = self.defaults | changes
                if name == "signin":
                    enabled = action in ("connect", "save", "enable", "rotate")
                    _require(enabled or action in ("disable", "disconnect"), "Unknown provider action.")
                    sig_ver = int((changes.get("signin") or {}).get("version", 0))
                    _require(str(sig_ver) == str(form.get("version")), "Settings changed. Reload Admin before saving.")
                    if enabled:
                        public = ((self.defaults.get("signin") or {}).get("public") or "").rstrip("/")
                        _require(public.startswith(("https://", "http://")), "Set TF_PUBLIC_URL before enabling GitHub sign-in.")
                        client_id = form.get("client_id", "").strip()
                        secret = (form.get("client_secret") or form.get("secret") or "").strip()
                        _require(client_id and secret, "Enter the GitHub OAuth Client ID and client secret.")
                        changes["signin"] = dict(version=sig_ver + 1, enabled=True, client_id=client_id, secret=secret)
                    else:
                        _require(self.local_admin and self.local_admin(),
                                 "Keep a local administrator account before disabling GitHub sign-in.")
                        changes["signin"] = dict(version=sig_ver + 1, enabled=False)
                    _require(self._write(c, version, changes), "Settings changed. Reload Admin before saving.")
                    if c.execute("SELECT to_regclass('web_oauth') AS t").fetchone()["t"]:
                        c.execute("DELETE FROM web_oauth")
                    if not enabled and c.execute("SELECT to_regclass('web_sessions') AS t").fetchone()["t"]:
                        c.execute("DELETE FROM web_sessions WHERE github IS NOT NULL")
                    return
                _require(str(version) == str(form.get("version")), "Settings changed. Reload Admin before saving.")
                _require(action in ("connect", "save", "test"), "Unknown provider action.")
                old = data.get("model") or {}
                base, host, port = model_url(form.get("base_url", "").strip())
                model = form.get("model", "").strip() or old.get("model", "")
                key = form.get("key", "").strip()
                _require(not model or valid_model(model), "Enter a valid default model name.")
                if not key:
                    _require(old.get("key"), "Enter an API key for the first setup.")
                    _require(base == old.get("base_url"), "Enter a new API key when changing the base URL.")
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
                _require(self._write(c, version, changes), "Settings changed. Reload Admin before saving.")
            return
        version, changes = self.read()
        data = self.defaults | changes
        _require(str(version) == str(form.get("version")), "Settings changed. Reload Admin before saving.")
        if action == "select" and name in ("tickets", "code"):
            choices = ("github", "linear", "jira") if name == "tickets" else ("github", "bitbucket")
            choice = form.get("choice")
            label = "ticket" if name == "tickets" else "code"
            _require(choice in choices and data.get(choice), f"Configure the selected {label} provider first.")
            self.check(choice, data[choice])
            changes[name] = choice
        elif name in self.public and action == "disconnect":
            changes[name] = None
            if name in ("linear", "jira") and data["tickets"] in ("both", name):
                changes["tickets"] = "github"
            if name == "bitbucket" and data.get("code") == "bitbucket":
                changes["code"] = "github"
        elif name in self.public and action in ("test", "connect"):
            old = data.get(name) or {}
            values = {k: form.get(k, old.get(k, "")).strip() for k in self.public[name]}
            _require(name != "jira" or values["base_url"].rstrip("/") == (old.get("base_url") or "").rstrip("/")
                     or form.get("token", "").strip(), "Enter a new API token when changing the Jira site URL.")
            values |= {k: form.get(k, "").strip() or old.get(k, "") for k in self.private[name]}
            self.check(name, values)
            if action == "test":
                return
            changes[name] = values
        else:
            raise InvalidSetup("Unknown provider action.")
        with self.pool.connection() as c:
            _require(self._write(c, version, changes), "Settings changed. Reload Admin before saving.")

    def check(self, name, v):
        if name == "model":
            _require(all(v.get(k) for k in ("base_url",) + self.private[name]),
                     "Enter an HTTPS base URL and API key.")
            _, host, port = model_url(v["base_url"])
            _require(not v.get("model") or valid_model(v["model"]), "Enter a valid default model name.")
            model_addresses(host, port)
            return
        _require(all(v.values()), "Fill in all required fields.")
        try:
            _require(name != "github" or re.fullmatch("[0-9]+", v["app_id"]), "Enter the numeric GitHub App ID.")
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
                _require(re.fullmatch(r"https://[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.atlassian\.net", base.lower()),
                         "Use a Jira Cloud site URL (https://your-site.atlassian.net).")
                model_addresses(host, port)
                _require(re.fullmatch(r"[A-Z][A-Z0-9_]*", v["project"]),
                         "Enter an uppercase Jira project key (for example ENG).")
            if name in ("github", "bitbucket", "linear", "jira"):
                factory = getattr(self, name)
                _require(factory, f"{name.title()} setup unavailable.")
                try:
                    factory(v).verify()
                except ValueError as exc:
                    raise InvalidSetup(str(exc)) from None
            elif name == "slack":
                _require(all(re.fullmatch("[UW][A-Z0-9]{8,}", uid) for uid in users),
                         "Copy each Slack member ID from their profile.")
                _require(v["bot_token"].startswith("xoxb-") and v["app_token"].startswith("xapp-")
                         and re.fullmatch("[CG][A-Z0-9]+", v["channel"]),
                         "Use xoxb and xapp tokens and a channel ID starting with C or G.")
                with httpx.Client(base_url="https://slack.com/api/", timeout=8) as client:
                    def call(method, token, **params):
                        response = client.post(method, headers={"Authorization": "Bearer " + v[token]}, data=params)
                        result = response.raise_for_status().json()
                        _require(result.get("ok"), "Check Slack tokens, app scopes and channel access.")
                        return result
                    bot = call("auth.test", "bot_token")
                    try:
                        channel = call("conversations.info", "bot_token", channel=v["channel"])["channel"]
                    except InvalidSetup:
                        call("conversations.history", "bot_token", channel=v["channel"], limit=1)
                        channel = {"is_member": True}
                    _require(bot.get("bot_id") and channel.get("is_member") and not channel.get("is_archived"),
                             "Invite the bot to an active channel.")
                    _require(call("apps.connections.open", "app_token").get("url", "").startswith("wss://"),
                             "Enable Socket Mode and grant connections:write.")
        except InvalidSetup:
            raise
        except Exception:
            raise InvalidSetup(dict(github="Check the App ID, private key and repository installation.",
                                    bitbucket="Check the Bitbucket token, username and repository access.",
                                    linear="Check the API key, team key and team access.",
                                    jira="Check the Jira URL, email, API token and project key.",
                                    slack="Check Slack credentials and try again.")[name]) from None
