"""HTTP boundary for the factory. All nodes use the same PostgreSQL database."""
import base64
import hashlib
import json
import math
import re
import secrets
import time
from dataclasses import dataclass
from pathlib import Path
from threading import BoundedSemaphore, Lock
from typing import Annotated

import httpx
import mistune
import nh3
from authlib.integrations.base_client import OAuthError
from authlib.integrations.httpx_client import OAuth2Client
from cryptography.fernet import Fernet
from flask import Flask, Response, abort, g, jsonify, redirect, request, send_from_directory
from pydantic import BaseModel, ConfigDict, Field, ValidationError, field_validator
from werkzeug.exceptions import HTTPException

STATIC = Path(__file__).resolve().parents[1] / "web/static"
COOKIE = "tf_session"
OAUTH = "tf_github_state"
FLAGS = dict(secure=True, httponly=True, samesite="Lax")
CSP = ("default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; "
       "img-src 'self' data: https://avatars.githubusercontent.com/u/; connect-src 'self'; form-action 'self'; "
       "frame-ancestors 'none'; base-uri 'none'")
SCHEMA = """
CREATE TABLE IF NOT EXISTS web_sessions (
    sid text PRIMARY KEY, login text NOT NULL, csrf text NOT NULL, github bytea,
    github_id bigint, expires timestamptz NOT NULL);
CREATE TABLE IF NOT EXISTS web_streams (
    id text PRIMARY KEY, sid text REFERENCES web_sessions ON DELETE CASCADE, expires timestamptz);
CREATE TABLE IF NOT EXISTS web_attempts (
    bucket text PRIMARY KEY, attempts int, expires timestamptz, locked timestamptz);
CREATE TABLE IF NOT EXISTS web_oauth (
    state text PRIMARY KEY, browser text, verifier text, signin_version bigint NOT NULL DEFAULT 0,
    expires timestamptz);
CREATE TABLE IF NOT EXISTS web_audit (
    at timestamptz DEFAULT now(), actor text, github boolean, action text, tickets bigint[], outcome text);
"""

@dataclass(frozen=True)
class Snapshot:
    revision: tuple
    shared: dict
    rows: list
    tickets: str
    checksum: str
    base: tuple | None
    delta: str | None



MD_TAGS = {"h1", "h2", "h3", "h4", "h5", "h6", "p", "ul", "ol", "li", "a", "code", "pre", "em", "strong", "blockquote", "hr", "br"}
STALE_CONFLICT = re.compile(r"The conflict merge state is no longer available\.?", re.I)
markdown = mistune.create_markdown(escape=False)


def render_md(text):
    return nh3.clean(markdown(text or ""), tags=MD_TAGS, attributes={"a": {"href"}}, url_schemes={"http", "https"},
                     clean_content_tags={"script", "style"}, link_rel="noopener noreferrer",
                     set_tag_attribute_values={"a": {"target": "_blank"}})


def clean_text(value):
    out = re.sub(r"[^\S\n]+", " ", STALE_CONFLICT.sub("", value if isinstance(value, str) else "")).strip()
    return "" if re.fullmatch(r"(Update failed|Conflict fix failed|Conflict failed):?", out, re.I) else out


def render_inline(text):
    html = render_md(text).strip()
    return html[3:-4] if html.startswith("<p>") and html.endswith("</p>") and "<p>" not in html[3:-4] else html


def render_ticket(ticket):
    t = dict(ticket)
    t["summary_html"] = render_md(clean_text(t.get("summary")))
    t["question_html"] = render_md(t.get("question") or "")
    t["failure_html"] = render_md(clean_text(t.get("failure")))
    t["messages"] = [dict(m, text_html=render_md(clean_text(m.get("text")) if m.get("who") == "agent"
                                                else (m.get("text") or ""))) for m in t.get("messages") or []]
    t["tested_html"] = [render_inline(str(item)) for item in (t.get("tested") if isinstance(t.get("tested"), list) else [])]
    return t

def digest(value):
    return hashlib.sha256(value.encode()).hexdigest()

def accounts(config, directory):
    users = {}
    admin = config.get("TF_ADMIN_USER")
    password = config.get("TF_ADMIN_PASSWORD")
    if not (admin and password) and (directory / "admin-login").exists():
        admin, _, password = (directory / "admin-login").read_text().partition("\n")[0].partition(":")
    if admin and password and admin.strip() and password.strip():
        users[admin.strip()] = ("admin", password.strip())
    team = directory / "team-logins"
    for line in team.read_text().splitlines() if team.exists() else ():
        if not line.strip(): continue
        name, _, rest = line.partition(":")
        role, _, password = rest.partition(":")
        name = name.strip()
        if (role not in {"admin", "member", "viewer"} or not name or not password.strip()
                or name.lower() in {u.lower() for u in users}):
            raise ValueError("Invalid or duplicate team account.")
        users[name] = (role, password)
    return users

def error(status, message, fields=None):
    return jsonify(ok=False, error=message, fields=fields or {}), status

def number(raw, default=None):
    value = (raw or "").strip()
    if value.isascii() and value.isdecimal() and len(value) <= 19 and 0 < int(value) < 2**63: return int(value)
    return default

class SettingsForm(BaseModel):
    model_config = ConfigDict(extra="allow")
    repo: str | None = None
    max_concurrent: Annotated[int, Field(gt=0, le=2**63 - 1)] | None = None
    spend_limit_usd: Annotated[float, Field(gt=0, allow_inf_nan=False)] | None = None

    @field_validator("repo")
    @classmethod
    def _repo(cls, value, info):
        if value is not None and value.strip() != info.context["repo"]:
            raise ValueError("The repository cannot be changed here.")
        return value

def validate_settings(fields, repo):
    try:
        SettingsForm.model_validate(fields, context={"repo": repo})
    except ValidationError as exc:
        field = exc.errors()[0]["loc"][0]
        message = {"repo": "The repository cannot be changed here.",
                   "max_concurrent": "Enter a whole number of at least one.",
                   "spend_limit_usd": "Enter an amount above zero."}[field]
        return field, message
    return None

def create_app(engine, db, config, providers=None):
    app = Flask(__name__, static_folder=None)
    app.config["MAX_CONTENT_LENGTH"] = 1024 * 1024
    if providers is not None:
        engine.providers = providers
    directory = Path(config.get("TF_SECRETS_DIR", "/secrets"))
    users = accounts(config, directory)
    origins = {s.strip().rstrip("/").lower() for s in config.get("TF_ORIGINS", "").split(",")
               if s.strip().lower().startswith(("https://", "http://"))}
    origins.update(f"http://{host}:{port}" for host in ("localhost", "127.0.0.1") for port in (8080, 18590))
    allowed = {s.strip().lower() for s in config.get("TF_ALLOWED_LOGINS", "").split(",") if s.strip()}
    github_admin = config.get("TF_GITHUB_ADMIN", "").strip().lower()
    mounted_id = config.get("TF_GITHUB_CLIENT_ID", "")
    public = config.get("TF_PUBLIC_URL", "").rstrip("/")
    version = (config.get("TF_VERSION") or "").strip() or "dev"
    secret_path = directory / "github-client-secret"
    mounted_secret = secret_path.read_text().strip() if secret_path.exists() else ""

    def signin(c=None):
        if providers is not None and hasattr(providers, "signin"): return providers.signin(c)
        configured = bool(mounted_id and mounted_secret and public)
        return dict(version=0, configured=configured, mounted=configured, disabled=False,
                    state="Mounted" if configured else "Not set up", client_id=mounted_id,
                    secret=mounted_secret, public=public,
                    callback=public + "/auth/github/callback" if public else "")

    def oauth(sig):
        return OAuth2Client(sig["client_id"], sig["secret"], redirect_uri=sig["callback"],
                            token_endpoint_auth_method="client_secret_post")

    if providers is not None and hasattr(providers, "local_admin"):
        providers.local_admin = lambda: any(role == "admin" for role, _ in users.values())
    if providers is not None and hasattr(providers, "defaults"):
        mounted = providers.defaults.setdefault("signin", {})
        for key, value in (("client_id", mounted_id), ("secret", mounted_secret), ("public", public)):
            if not mounted.get(key) and value:
                mounted[key] = value
    with db.connection() as conn, conn.transaction():
        conn.execute("SELECT pg_advisory_xact_lock(74129001)")
        conn.execute(SCHEMA)
        conn.execute("ALTER TABLE web_sessions ADD COLUMN IF NOT EXISTS github_id bigint")
        conn.execute("ALTER TABLE web_oauth ADD COLUMN IF NOT EXISTS signin_version bigint NOT NULL DEFAULT 0")

    @app.after_request
    def headers(response):
        response.headers.update({"Content-Security-Policy": CSP, "Cache-Control": "no-store",
                                 "X-Content-Type-Options": "nosniff", "Referrer-Policy": "same-origin"})
        if request.endpoint == "github_callback":
            response.delete_cookie(OAUTH, path="/auth/github", **FLAGS)
            response.headers["Referrer-Policy"] = "no-referrer"
        return response

    @app.errorhandler(Exception)
    def unexpected(exc):
        if isinstance(exc, HTTPException): return exc
        return error(500, "The request could not be completed.")

    def session(sid):
        with db.connection() as conn:
            row = conn.execute("SELECT * FROM web_sessions WHERE sid=%s AND expires>now()", (sid,)).fetchone()
        if row:
            name = row["login"]
            if row["github"] is not None:
                if not signin()["configured"] or name.lower() not in allowed: return None
                return dict(row, role="admin" if name.lower() == github_admin else "member", author=name)
            if name in users:
                return dict(row, role=users[name][0], author="local:" + name)

    @app.before_request
    def authorize():
        if request.endpoint in (None, "health", "ready", "asset", "login", "github_start", "github_callback"): return
        g.sid = digest(request.cookies.get(COOKIE, ""))
        g.user = session(g.sid)
        if not g.user:
            if request.endpoint in ("page", "logout"): return redirect("/login", 303)
            return error(401, "Sign in required.")
        if request.method == "POST" or (request.endpoint == "stream" and "Origin" in request.headers):
            if request.headers.get("Origin", "").lower().rstrip("/") not in origins:
                return error(403, "Cross-site request refused.")
        if request.method == "POST":
            if not secrets.compare_digest(request.form.get("csrf", "").encode(), g.user["csrf"].encode()):
                return error(403, "Invalid form token.")
            if request.endpoint != "logout" and g.user["role"] == "viewer":
                return error(403, "Your account has read-only access.")
        cmd = request.view_args.get("cmd", request.endpoint)
        if cmd in ("provider_settings", "labels", "settings", "pause", "resume") and g.user["role"] != "admin":
            return error(403, "Administrator access is required.")

    @app.get("/healthz")
    def health():
        return Response("ok\n", mimetype="text/plain")

    @app.get("/favicon.ico")
    @app.get("/static/<file>")
    def asset(file="favicon.svg"):
        if not file.endswith((".css", ".js", ".woff2", ".svg", ".txt")):
            abort(404)
        return send_from_directory(STATIC, file)

    @app.get("/")
    @app.get("/admin")
    @app.get("/t/<n>")
    def page(n=None):
        return Response((STATIC / "app.html").read_bytes(), mimetype="text/html")

    def login_page(message="", status=200):
        link = '<a class="btn" href="/auth/github">Continue with GitHub</a>' if signin()["configured"] else ""
        return ((STATIC / "login.html").read_text().replace("{{github}}", link)
                .replace("{{hidden}}", "").replace("{{error}}", message)), status

    def signed_in(name, token=None, ttl=43200, github=False, version=None, github_id=None):
        # Only the browser holds the random key needed to decrypt this session's GitHub token.
        key = secrets.token_hex(32)
        encrypted = Fernet(base64.urlsafe_b64encode(bytes.fromhex(key))).encrypt(token.encode()) if token else None
        account = github_id if type(github_id) is int and 0 < github_id < 2**53 else None
        with db.connection() as conn, conn.transaction():
            if github:
                conn.execute("SELECT pg_advisory_xact_lock(74129005)")
                current = signin(conn)
                if current["version"] != version or not current["configured"]:
                    return login_page("GitHub sign-in expired or was cancelled. Try again.", 400)
            conn.execute("DELETE FROM web_sessions WHERE expires<=now() OR sid=%s",
                         (digest(request.cookies.get(COOKIE, "")),))
            conn.execute("""INSERT INTO web_sessions(sid,login,csrf,github,github_id,expires)
                            VALUES (%s,%s,%s,%s,%s,now()+%s*interval '1 second')""",
                         (digest(key), name, secrets.token_hex(32), encrypted, account, ttl))
        response = redirect("/", 303)
        response.set_cookie(COOKIE, key, max_age=ttl, **FLAGS)
        return response

    def permit(bucket, success=False, github=False):
        with db.connection() as conn, conn.transaction():
            conn.execute("SELECT pg_advisory_xact_lock(74129002)")
            conn.execute("DELETE FROM web_attempts WHERE greatest(expires,locked)<=now()")
            row = conn.execute("SELECT *,locked>now() AS blocked FROM web_attempts WHERE bucket=%s",
                               (bucket,)).fetchone()
            if row and (row["blocked"] or (github and row["attempts"] >= 20)): return False
            if success:
                conn.execute("DELETE FROM web_attempts WHERE bucket=%s", (bucket,))
            else:
                conn.execute("""INSERT INTO web_attempts VALUES (%s,1,now()+%s*interval '1 second',NULL)
                    ON CONFLICT(bucket) DO UPDATE SET attempts=web_attempts.attempts+1,
                    locked=CASE WHEN web_attempts.attempts>=4 AND NOT %s THEN now()+interval '1 minute' END""",
                             (bucket, 60 if github else 600, github))
            return True

    @app.route("/login", methods=["GET", "POST"])
    def login():
        if request.method != "POST": return login_page()
        if "Origin" in request.headers and request.headers["Origin"].lower().rstrip("/") not in origins:
            return login_page("Cross-site sign-in refused.", 403)
        name = request.form.get("username", "").strip()
        password = users.get(name, (None, ""))[1]
        valid = secrets.compare_digest(password.encode(), request.form.get("password", "").encode()) and bool(password)
        if not permit("user:" + (name if password else ""), valid):
            return login_page("Too many attempts. Try again later.", 429)
        return signed_in(name) if valid else login_page("Wrong username or password.", 401)

    @app.post("/logout")
    def logout():
        with db.connection() as conn:
            conn.execute("DELETE FROM web_sessions WHERE sid=%s", (g.sid,))
        response = redirect("/login", 303)
        response.delete_cookie(COOKIE, **FLAGS)
        return response

    @app.get("/auth/github")
    def github_start():
        sig = signin()
        if not sig["configured"]:
            abort(404)
        if not permit("start", github=True): return login_page("Too many GitHub sign-in attempts.", 429)
        state, browser, verifier = (secrets.token_hex(32) for _ in range(3))
        with db.connection() as conn:
            conn.execute("DELETE FROM web_oauth WHERE expires<=now()")
            conn.execute("""INSERT INTO web_oauth(state,browser,verifier,signin_version,expires)
                            VALUES (%s,%s,%s,%s,now()+interval '10 minutes')""",
                         (digest(state), digest(browser), verifier, sig["version"]))
        url, _ = oauth(sig).create_authorization_url("https://github.com/login/oauth/authorize",
                                                     state=state, code_verifier=verifier)
        response = redirect(url, 303)
        response.set_cookie(OAUTH, browser, path="/auth/github", max_age=600, **FLAGS)
        return response

    @app.get("/auth/github/callback")
    def github_callback():
        sig = signin()
        if not sig["configured"]:
            abort(404)
        if not permit("callback", github=True): return login_page("Too many GitHub sign-in attempts.", 429)
        with db.connection() as conn:
            row = conn.execute("""DELETE FROM web_oauth WHERE state=%s AND browser=%s AND expires>now()
                                RETURNING verifier,signin_version""",
                               (digest(request.args.get("state", "")),
                                digest(request.cookies.get(OAUTH, "")))).fetchone()
        code = request.args.get("code")
        if not row or not code or request.args.get("error") or row["signin_version"] != sig["version"]:
            return login_page("GitHub sign-in expired or was cancelled. Try again.", 400)
        try:
            result = oauth(sig).fetch_token("https://github.com/login/oauth/access_token", code=code,
                                            code_verifier=row["verifier"], redirect_uri=sig["callback"],
                                            headers={"Accept": "application/json"})
            token = result["access_token"]
            ttl = min(43200, int(result.get("expires_in", 43200)))
            if not isinstance(token, str) or not token or ttl <= 0: raise ValueError
            url = config.get("TF_GITHUB_API", "https://api.github.com").rstrip("/") + "/user"
            profile = httpx.get(url, headers={"Authorization": f"Bearer {token}"}).raise_for_status().json()
            name = profile["login"]
            account = profile.get("id")
        except (httpx.HTTPError, OAuthError, KeyError, TypeError, ValueError):
            return login_page("GitHub sign-in was refused.", 400)
        if not isinstance(name, str) or name.lower() not in allowed:
            return login_page("This GitHub account is not allowed here.", 403)
        return signed_in(name, token, ttl, github=True, version=row["signin_version"], github_id=account)

    def online():
        with db.connection() as conn:
            return [r["login"] for r in conn.execute("""SELECT DISTINCT login FROM web_streams s
                JOIN web_sessions u USING(sid) WHERE s.expires>now() AND u.expires>now() ORDER BY login""")]

    # Only the shared projection is cached. Session, presence and CSRF stay per request.
    snapshot_lock = Lock()
    cached = None

    def snapshot():
        nonlocal cached
        with snapshot_lock:
            revision = engine.revision()
            if cached is None or revision != cached.revision:
                data = dict(engine.state())
                data.pop("now", None)
                tickets = [render_ticket(t) for t in data.pop("tickets")]
                encoded = app.json.dumps(tickets, separators=(",", ":"))
                old = {t["number"]: t for t in cached.rows} if cached else {}
                changed = [t for t in tickets if old.get(t["number"]) != t]
                delta = app.json.dumps(changed, separators=(",", ":")) if changed else None
                cached = Snapshot(revision, data, tickets, encoded, digest(encoded),
                                  cached.revision if cached else None, delta)
            return cached

    @app.get("/api/state")
    def state():
        user = g.user
        current = snapshot()
        data = dict(current.shared, me=user["login"], role=user["role"], csrf=user["csrf"],
                    comment_author=user["author"], online=online(), version=version,
                    code=providers.status().get("code", "github") if providers is not None else "github")
        tag = digest(current.checksum + app.json.dumps(data, sort_keys=True))
        if request.if_none_match.contains_weak(tag):
            response = Response(status=304)
        else:
            header = app.json.dumps(dict(data, now=int(time.time())))
            response = Response(header[:-1] + ',"tickets":' + current.tickets + '}', mimetype="application/json")
        response.set_etag(tag)
        return response

    @app.route("/api/providers", methods=["GET", "POST"])
    def provider_settings():
        if providers is None: return error(503, "Provider setup unavailable.")
        try:
            if request.method == "POST":
                providers.update(request.form)
            return jsonify(providers.status())
        except providers.invalid as exc:
            return error(400, str(exc))

    @app.get("/api/labels")
    def labels():
        try:
            return jsonify(engine.label_options())
        except (ValueError, RuntimeError):
            return error(503, "Ticket labels unavailable.")

    @app.get("/api/settings")
    def settings():
        return jsonify(engine.settings())

    @app.get("/api/output")
    def output():
        ticket = number(request.args.get("ticket"))
        if not ticket: return error(400, "A ticket number is required.")
        after = number(request.args.get("after"), 0)
        lines = engine.output(ticket, after)
        return jsonify(lines=lines, next=max((line["seq"] for line in lines), default=after))

    def action(cmd, n=None):
        fields = request.form.to_dict()
        fields.pop("csrf", None)
        ticket = None
        if cmd != "settings":
            fields = {k: v for k, v in fields.items() if k in {"number", "sha", "text", "id", "t"}}
        if cmd == "settings":
            if "labels" in fields:
                try:
                    fields["labels"] = json.loads(fields["labels"])
                except (ValueError, RecursionError):
                    return error(400, "Invalid labels.")
            if "workflow_edit" in fields and fields["workflow_edit"] != "reset":
                try:
                    fields["workflow_edit"] = json.loads(fields["workflow_edit"])
                    if not isinstance(fields["workflow_edit"], list): raise ValueError
                except (ValueError, RecursionError):
                    return error(400, "Invalid workflow steps.")
            problem = validate_settings(fields, config["TF_REPO"])
            if problem:
                key, message = problem
                return error(200, message, {key: message})
        elif cmd in ("dismiss", "undo"):
            raw = n if n is not None else fields.get("t", "")
            tickets = list(dict.fromkeys(number(s) for s in raw.split(",") if s.strip()))
            if not tickets or None in tickets or len(tickets) > 500 or (n is not None and not number(n)):
                return error(400, "Provide between 1 and 500 positive ticket numbers.")
            fields = {"tickets": tickets}
        elif cmd not in ("pause", "resume"):
            raw = n or request.args.get("t")
            ticket = number(fields.get("number", raw) if cmd == "message" else raw)
            if not ticket: return error(400, "A ticket number is required.")
            if cmd in ("merge", "close", "fix_conflict") and not fields.get("sha", "").strip():
                return error(400, "A commit id is required.")
        user = g.user
        github = user["github"] is not None
        outcome = "error"
        try:
            token = None
            if github:
                key = base64.urlsafe_b64encode(bytes.fromhex(request.cookies[COOKIE]))
                token = Fernet(key).decrypt(user["github"]).decode()
            try:
                extra = {"github_id": gid} if github and type(gid := user.get("github_id")) is int and 0 < gid < 2**53 else {}
                result = engine.action(cmd, ticket, fields, user["login"], token=token, **extra)
            except ValueError as exc:
                return error(200, str(exc))
            except BlockingIOError:
                outcome = "conflict"
                return error(409, "Someone is already acting on this. Refresh before trying again.")
            outcome = "ok"
            if isinstance(result.get("ticket"), dict):
                result = dict(result, ticket=render_ticket(result["ticket"]))
            return jsonify(dict(result, ok=True))
        finally:
            ids = fields["tickets"] if cmd in ("dismiss", "undo") else [ticket or 0]
            with db.connection() as conn:
                conn.execute("INSERT INTO web_audit(actor,github,action,tickets,outcome) VALUES (%s,%s,%s,%s,%s)",
                             (user["login"], github, cmd, ids, outcome))

    for route in ("settings", "stop", "merge", "merge/cancel", "close", "reopen", "answer", "message",
                  "fix-conflict", "retry", "pause", "resume", "dismiss", "undismiss"):
        cmd = {"merge/cancel": "cancel_merge", "undismiss": "undo"}.get(route, route.replace("-", "_"))
        app.add_url_rule("/api/" + route, view_func=action, defaults={"cmd": cmd}, methods=["POST"])
    for cmd in ("dismiss", "run_ci"):
        app.add_url_rule("/tickets/<n>/" + cmd.replace("_", "-"), view_func=action,
                         defaults={"cmd": cmd}, methods=["POST"])

    # Leave request threads available for actions and readiness during reconnect storms.
    stream_slots = BoundedSemaphore(112)

    @app.get("/api/stream")
    def stream():
        ticket = number(request.args.get("ticket"))
        if "ticket" in request.args and not ticket: return error(400, "A valid ticket number is required.")
        sid, stream_id = g.sid, secrets.token_hex(16)
        cursor = number(request.headers.get("Last-Event-ID"), 0)
        with db.connection() as conn, conn.transaction():
            conn.execute("SELECT pg_advisory_xact_lock(74129003)")
            conn.execute("DELETE FROM web_streams WHERE expires<=now()")
            if conn.execute("SELECT count(*) AS n FROM web_streams").fetchone()["n"] >= 256:
                return error(503, "Too many open streams. Try again shortly.")
            conn.execute("INSERT INTO web_streams VALUES (%s,%s,now()+interval '30 seconds')", (stream_id, sid))

        if not stream_slots.acquire(blocking=False):
            with db.connection() as conn:
                conn.execute("DELETE FROM web_streams WHERE id=%s", (stream_id,))
            return error(503, "This node is busy. Reconnect shortly.")

        def events(after):
            previous = presence = shared = None
            heartbeat = time.monotonic()
            while session(sid):
                if ticket:
                    for line in engine.output(ticket, after):
                        if line["seq"] > after:
                            after = line["seq"]
                            yield f"event: output\nid: {after}\ndata: {app.json.dumps(line)}\n\n"
                current = snapshot()
                if current.revision != previous:
                    payload = current.delta if previous is not None and previous == current.base else current.tickets
                    if payload:
                        yield f"event: tickets\ndata: {payload}\n\n"
                    if current.shared != shared and current.shared:
                        yield f"event: factory\ndata: {app.json.dumps(current.shared)}\n\n"
                    previous, shared = current.revision, current.shared
                    del payload
                del current
                names = online()
                if names != presence:
                    yield f"event: online\ndata: {app.json.dumps(names)}\n\n"
                    presence = names
                if time.monotonic() - heartbeat >= 15:
                    with db.connection() as conn:
                        if not conn.execute("""UPDATE web_streams SET expires=now()+interval '30 seconds'
                                               WHERE id=%s""", (stream_id,)).rowcount:
                            return
                    heartbeat = time.monotonic()
                    yield ": keepalive\n\n"
                time.sleep(1)

        def stream_body():
            try:
                yield from events(cursor)
            except Exception:
                # Close the stream so EventSource reconnects without logging provider details.
                return

        response = Response(stream_body(), mimetype="text/event-stream", headers={"X-Accel-Buffering": "no"})

        @response.call_on_close
        def cleanup():
            stream_slots.release()
            with db.connection() as conn:
                conn.execute("DELETE FROM web_streams WHERE id=%s", (stream_id,))

        return response

    return app
