"""HTTP boundary for the factory. All nodes use the same PostgreSQL database."""
import base64
import hashlib
import json
import math
import re
import secrets
import sys
import time
import traceback
from dataclasses import dataclass
from pathlib import Path
from threading import BoundedSemaphore, Lock
from urllib.parse import urlencode

import httpx
import mistune
import nh3
from cryptography.fernet import Fernet
from flask import Flask, Response, abort, g, jsonify, redirect, request, send_from_directory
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
CREATE TABLE IF NOT EXISTS web_tokens (
    token_hash text PRIMARY KEY, name text NOT NULL, role text NOT NULL, created timestamptz DEFAULT now());
"""

@dataclass(frozen=True)
class Snapshot:
    revision: tuple
    shared: dict
    tickets: str
    checksum: str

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

def missing_setup(status):
    def ok(name):
        return bool((status.get(name) or {}).get("configured"))
    tickets = status.get("tickets", "github")
    tickets = ok("github") and (ok("linear") or ok("jira")) if tickets == "both" else ok(tickets)
    return [k for k, r in (("tickets", tickets), ("code", ok(status.get("code", "github"))), ("model", ok("model"))) if not r]

def render_inline(text):
    html = render_md(text).strip()
    return html[3:-4] if html.startswith("<p>") and html.endswith("</p>") and "<p>" not in html[3:-4] else html

def render_ticket(ticket):
    t = dict(ticket)
    t["summary_html"] = render_md(clean_text(t.get("summary")))
    t["question_html"] = render_md(t.get("question") or "")
    t["failure_html"] = render_md(clean_text(t.get("failure")))
    t["messages"] = [dict(m, text_html=render_md(clean_text(m.get("text")) if m.get("who") == "agent" else (m.get("text") or ""))) for m in t.get("messages") or []]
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
        if not line.strip():
            continue
        name, _, rest = line.partition(":")
        role, _, password = rest.partition(":")
        name = name.strip()
        if (role not in {"admin", "member", "viewer"} or not name or not password.strip() or name.lower() in {u.lower() for u in users}):
            raise ValueError("Invalid or duplicate team account.")
        users[name] = (role, password)
    return users

def mounted_tokens(directory, raw=None):
    tokens, path = {}, directory / "api-tokens"
    for line in path.read_text().splitlines() if path.exists() else ():
        name, _, rest = line.partition(":")
        role, _, token = rest.partition(":")
        if line.strip() and (role not in {"admin", "member", "viewer"} or not name.strip() or not token.strip() or digest(token.strip()) in tokens):
            raise ValueError("Invalid or duplicate API token.")
        if line.strip():
            tokens[digest(token.strip())] = (name.strip(), role)
            if raw is not None:
                raw.append(token.strip())
    return tokens
def redact(value):
    if isinstance(value, dict): return {k: redact(v) for k, v in value.items() if k not in ("key", "pem") and not any(x in k.lower() for x in ("secret", "token", "password", "private"))}
    return [redact(v) for v in value] if isinstance(value, list) else value
TRACE_SECRET_RE = re.compile(r"(?i)\b(bearer\s+|gh[pousr]_|github_pat_|sk-)[\w.~-]+")
def scrub_trace(value, secrets):
    if isinstance(value, dict):
        return {scrub_trace(k, secrets): scrub_trace(v, secrets) for k, v in value.items()}
    if isinstance(value, list):
        return [scrub_trace(v, secrets) for v in value]
    if not isinstance(value, str):
        return value
    for secret in secrets:
        value = value.replace(secret, "[redacted]")
    return TRACE_SECRET_RE.sub("[redacted]", value)
MCP_TOOLS = {name: {} for name in "get_state get_ticket get_output get_settings ticket_action factory_control update_settings eval_action".split()}
TICKET_ACTIONS = set("retry stop merge cancel_merge close reopen answer message fix_conflict run_ci dismiss undo".split())
def error(status, message, fields=None):
    return jsonify(ok=False, error=message, fields=fields or {}), status

def number(raw, default=None):
    if isinstance(raw, int) and not isinstance(raw, bool) and 0 < raw < 2**63:
        return raw
    value = (raw or "").strip()
    if value.isascii() and value.isdecimal() and len(value) <= 19 and 0 < int(value) < 2**63:
        return int(value)
    return default

def validate_settings(fields, repo):
    if fields.get("repo", repo).strip() != repo:
        return "repo", "The repository cannot be changed here."
    maximum = number(fields.get("max_concurrent", "1"))
    if not maximum:
        return "max_concurrent", "Enter a whole number of at least one."
    for key in ("check_timeout_s", "step_timeout_s"):
        if key in fields:
            raw = str(fields[key]).strip() if not isinstance(fields[key], bool) else ""
            if not raw.isascii() or not raw.isdecimal() or not 1 <= int(raw) <= 86400:
                return key, "Enter a whole number from 1 to 86400 seconds."
    try:
        limit = float(fields.get("spend_limit_usd", "1"))
        if math.isfinite(limit) and limit > 0:
            return None
    except ValueError:
        pass
    return "spend_limit_usd", "Enter an amount above zero."

def create_app(engine, db, config, providers=None):
    app = Flask(__name__, static_folder=None)
    app.config["MAX_CONTENT_LENGTH"] = 1024 * 1024
    if providers is not None:
        engine.providers = providers
    directory = Path(config.get("TF_SECRETS_DIR", "/secrets"))
    users = accounts(config, directory)
    raw_tokens = []
    api_tokens = mounted_tokens(directory, raw_tokens)
    origins = {s.strip().rstrip("/").lower() for s in config.get("TF_ORIGINS", "").split(",") if s.strip().lower().startswith(("https://", "http://"))}
    origins.update(f"http://{host}:{port}" for host in ("localhost", "127.0.0.1") for port in (8080, 18590))
    allowed = {s.strip().lower() for s in config.get("TF_ALLOWED_LOGINS", "").split(",") if s.strip()}
    github_admin = config.get("TF_GITHUB_ADMIN", "").strip().lower()
    mounted_id = config.get("TF_GITHUB_CLIENT_ID", "")
    public = config.get("TF_PUBLIC_URL", "").rstrip("/")
    version = (config.get("TF_VERSION") or "").strip() or "dev"
    secret_path = directory / "github-client-secret"
    mounted_secret = secret_path.read_text().strip() if secret_path.exists() else ""
    trace_secrets = sorted({mounted_secret, *(pw for _, pw in users.values()), *raw_tokens} - {""}, key=len, reverse=True)

    def signin(c=None):
        if providers is not None and hasattr(providers, "signin"):
            return providers.signin(c)
        configured = bool(mounted_id and mounted_secret and public)
        return dict(version=0, configured=configured, mounted=configured, disabled=False,
                    state="Mounted" if configured else "Not set up", client_id=mounted_id,
                    secret=mounted_secret, public=public,
                    callback=public + "/auth/github/callback" if public else "")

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
        if isinstance(exc, HTTPException):
            return exc
        trace = "".join(traceback.format_exception(type(exc), exc, exc.__traceback__))
        message = f"Unhandled {type(exc).__name__} during {request.method} {request.path}\n{trace}"
        print(scrub_trace(message, trace_secrets), file=sys.stderr, flush=True)
        return error(500, "The request could not be completed.")

    def session(sid):
        with db.connection() as conn:
            row = conn.execute("SELECT * FROM web_sessions WHERE sid=%s AND expires>now()", (sid,)).fetchone()
        if row:
            name = row["login"]
            if row["github"] is not None:
                if not signin()["configured"] or name.lower() not in allowed:
                    return None
                return dict(row, role="admin" if name.lower() == github_admin else "member", author=name)
            if name in users:
                return dict(row, role=users[name][0], author="local:" + name)

    @app.before_request
    def authorize():
        if request.endpoint in (None, "health", "ready", "asset", "login", "github_start", "github_callback"):
            return
        api = request.path == "/mcp" or request.path.startswith("/api/")
        auth = request.headers.get("Authorization", "")
        if api and any(k.lower() in ("token", "access_token", "access-token", "api_token", "api-token", "api_key") or v.startswith("tf_") for k, v in request.args.items()):
            return error(401, "Bearer token required.")
        g.token_auth = bool(api and (auth or request.path == "/mcp"))
        if g.token_auth:
            token = auth[7:] if auth.lower().startswith("bearer ") else ""
            if not token: return error(401, "Bearer token required.")
            token_hash = digest(token)
            with db.connection() as conn:
                row = conn.execute("SELECT name,role FROM web_tokens WHERE token_hash=%s", (token_hash,)).fetchone()
            name, role = (row["name"], row["role"]) if row else api_tokens.get(token_hash, (None, None))
            if not role: return error(401, "Invalid API token.")
            g.user = dict(sid="", login=name, csrf="", github=None, role=role, author=name, token_hash=token_hash)
        else:
            g.sid = digest(request.cookies.get(COOKIE, ""))
            g.user = session(g.sid)
            if not g.user: return redirect("/login", 303) if request.endpoint in ("page", "logout") else error(401, "Sign in required.")

        if not g.token_auth and (request.method in ("POST", "PATCH") or (request.endpoint == "stream" and "Origin" in request.headers)) and request.headers.get("Origin", "").lower().rstrip("/") not in origins:
            return error(403, "Cross-site request refused.")
        if request.method in ("POST", "PATCH") and not g.token_auth and not secrets.compare_digest((request.form.get("csrf") or (request.get_json(silent=True) or {}).get("csrf", "")).encode(), g.user["csrf"].encode()):
            return error(403, "Invalid form token.")
        if request.method in ("POST", "PATCH") and request.endpoint != "logout" and g.user["role"] == "viewer" and (not g.token_auth or request.path.startswith("/api/")):
            return error(403, "Your account has read-only access.")
        cmd = request.view_args.get("cmd", request.endpoint)
        if cmd in ("provider_settings", "labels", "settings", "pause", "resume", "tokens", "token_revoke") and g.user["role"] != "admin":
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
        return ((STATIC / "login.html").read_text().replace("{{github}}", link).replace("{{hidden}}", "").replace("{{error}}", message)), status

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
            conn.execute("DELETE FROM web_sessions WHERE expires<=now() OR sid=%s", (digest(request.cookies.get(COOKIE, "")),))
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
            row = conn.execute("SELECT *,locked>now() AS blocked FROM web_attempts WHERE bucket=%s", (bucket,)).fetchone()
            if row and (row["blocked"] or (github and row["attempts"] >= 20)):
                return False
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
        if request.method != "POST":
            return login_page()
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
        if not permit("start", github=True):
            return login_page("Too many GitHub sign-in attempts.", 429)
        state, browser, verifier = (secrets.token_hex(32) for _ in range(3))
        challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).decode().rstrip("=")
        with db.connection() as conn:
            conn.execute("DELETE FROM web_oauth WHERE expires<=now()")
            conn.execute("""INSERT INTO web_oauth(state,browser,verifier,signin_version,expires)
                            VALUES (%s,%s,%s,%s,now()+interval '10 minutes')""",
                         (digest(state), digest(browser), verifier, sig["version"]))
        query = urlencode(dict(client_id=sig["client_id"], redirect_uri=sig["callback"], state=state, code_challenge=challenge, code_challenge_method="S256"))
        response = redirect("https://github.com/login/oauth/authorize?" + query, 303)
        response.set_cookie(OAUTH, browser, path="/auth/github", max_age=600, **FLAGS)
        return response

    @app.get("/auth/github/callback")
    def github_callback():
        sig = signin()
        if not sig["configured"]:
            abort(404)
        if not permit("callback", github=True):
            return login_page("Too many GitHub sign-in attempts.", 429)
        with db.connection() as conn:
            row = conn.execute("""DELETE FROM web_oauth WHERE state=%s AND browser=%s AND expires>now() RETURNING verifier,signin_version""", (digest(request.args.get("state", "")), digest(request.cookies.get(OAUTH, "")))).fetchone()
        code = request.args.get("code")
        if not row or not code or request.args.get("error") or row["signin_version"] != sig["version"]:
            return login_page("GitHub sign-in expired or was cancelled. Try again.", 400)
        try:
            data = dict(client_id=sig["client_id"], client_secret=sig["secret"], redirect_uri=sig["callback"],
                        code=code, code_verifier=row["verifier"])
            result = httpx.post("https://github.com/login/oauth/access_token", data=data, headers={"Accept": "application/json"}).raise_for_status().json()
            token = result["access_token"]
            ttl = min(43200, int(result.get("expires_in", 43200)))
            if not isinstance(token, str) or not token or ttl <= 0:
                raise ValueError
            url = config.get("TF_GITHUB_API", "https://api.github.com").rstrip("/") + "/user"
            profile = httpx.get(url, headers={"Authorization": f"Bearer {token}"}).raise_for_status().json()
            name = profile["login"]
            account = profile.get("id")
        except (httpx.HTTPError, KeyError, TypeError, ValueError):
            return login_page("GitHub sign-in was refused.", 400)
        if not isinstance(name, str) or name.lower() not in allowed:
            return login_page("This GitHub account is not allowed here.", 403)
        return signed_in(name, token, ttl, github=True, version=row["signin_version"], github_id=account)

    def online():
        with db.connection() as conn:
            return [r["login"] for r in conn.execute("""SELECT DISTINCT login FROM web_streams s JOIN web_sessions u USING(sid) WHERE s.expires>now() AND u.expires>now() ORDER BY login""")]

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
                cached = Snapshot(revision, data, encoded, digest(encoded))
            return cached

    @app.get("/api/state")
    def state():
        user = g.user
        current = snapshot()
        try:
            status = providers.status() if providers is not None else None
            missing = missing_setup(status) if status is not None else None
        except (AttributeError, KeyError):
            status, missing = None, ["tickets", "code", "model"]
        data = dict(current.shared, me=user["login"], role=user["role"], csrf=user["csrf"],
                    comment_author=user["author"], online=online(), version=version,
                    code=status.get("code", "github") if status is not None else "github")
        if missing is not None:
            data["missing_setup"] = missing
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
        if providers is None:
            return error(503, "Provider setup unavailable.")
        try:
            if request.method in ("POST", "PATCH"):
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

    def output_page(ticket, after):
        lines = engine.output(ticket, after)
        return dict(lines=lines, next=max((line["seq"] for line in lines), default=after))

    @app.get("/api/output")
    def output():
        ticket = number(request.args.get("ticket"))
        if not ticket:
            return error(400, "A ticket number is required.")
        return jsonify(output_page(ticket, number(request.args.get("after"), 0)))

    @app.get("/api/runs/<int:ticket>/<int:run>/trace")
    def run_trace(ticket, run):
        if g.user["role"] == "viewer":
            return error(403, "Your account has read-only access.")
        with db.connection() as conn:
            row = conn.execute("""
                WITH runs AS (
                  SELECT run FROM logs WHERE ticket=%(ticket)s GROUP BY run
                  UNION SELECT id FROM jobs WHERE ticket=%(ticket)s
                ), ordinals AS (
                  SELECT run, (data->>'run')::bigint + 1 - row_number() OVER (ORDER BY run DESC) AS ordinal
                  FROM runs JOIN inbox ON number=%(ticket)s
                )
                SELECT o.ordinal, o.run AS run_id, inbox.data->'number' AS number,
                       inbox.data->>'title' AS title, inbox.data->>'body' AS body,
                       inbox.data->>'ticket_url' AS ticket_url, inbox.data->>'identifier' AS identifier,
                       inbox.data->>'started_by' AS started_by, inbox.data->'created_at' AS created_at,
                       inbox.data->'updated_at' AS updated_at, inbox.data->'run' AS run,
                       inbox.data->>'status' AS status, inbox.data->'cost_usd' AS cost_usd,
                       inbox.data->'tested' AS tested, inbox.data->'impact' AS impact, inbox.data->'run_history' AS run_history,
                       inbox.data->'impact_reasons' AS impact_reasons, inbox.data->'review' AS review,
                       j.spent, j.result->'checks' AS job_checks, j.result->'tested' AS job_tested,
                       j.result->'impact' AS job_impact, j.result->'impact_reasons' AS job_impact_reasons,
                       j.result->'review' AS job_review, j.result->>'status' AS job_status
                FROM ordinals o JOIN inbox ON number=%(ticket)s
                LEFT JOIN jobs j ON j.id=o.run
                WHERE o.ordinal=%(run)s
            """, dict(ticket=ticket, run=run)).fetchone()
            if not row:
                return error(404, "Run trace not found.")
            logs = conn.execute("SELECT seq, at, kind, body AS text FROM logs WHERE ticket=%s AND run=%s ORDER BY seq", (ticket, row["run_id"])).fetchall()
        pick = lambda key: row[key] if row[key] is not None else row[key.removeprefix("job_")]
        history = next((x for x in row["run_history"] or [] if x.get("run") == row["ordinal"]), {})
        hist_review = {"verdict": history["verdict"]} if history.get("verdict") else None
        tested = pick("job_tested") or []
        checks = row["job_checks"] if row["job_checks"] is not None else [item for item in tested if isinstance(item, str) and item.startswith("ran `")]
        ticket_data = {key: row[key] for key in row if not key.startswith("job_") and key not in ("ordinal", "run_id", "spent") and row[key] is not None}
        if history: ticket_data.update({k: history.get(k) for k in ("status", "cost_usd", "impact")}, review=hist_review)
        trace = {"ticket": ticket_data, "run": row["ordinal"], "logs": [dict(line) for line in logs],
                 "checks": checks, "tested": tested, "impact": history.get("impact") if history else pick("job_impact"),
                 "impact_reasons": pick("job_impact_reasons"), "review": hist_review if history else pick("job_review"),
                 "cost_usd": history.get("cost_usd") if history else (row["cost_usd"] if row["cost_usd"] is not None else row["spent"]),
                 "spend": row["spent"], "status": history.get("status") if history else (row["job_status"] or row["status"])}
        return jsonify(scrub_trace(redact(trace), trace_secrets))

    def audit(action, ids, outcome):
        user = g.user
        with db.connection() as conn:
            conn.execute("INSERT INTO web_audit(actor,github,action,tickets,outcome) VALUES (%s,%s,%s,%s,%s)", (user["login"], user["github"] is not None, action, ids, outcome))

    def eval_body():
        data = request.get_json(silent=True) if request.is_json else request.form.to_dict()
        data = dict(data) if isinstance(data, dict) else {}
        for key in ("cases", "variants", "held_out_files"):
            if isinstance(data.get(key), str):
                try:
                    data[key] = json.loads(data[key])
                except (ValueError, RecursionError):
                    pass
        return data

    def eval_ok(fn, status=400):
        try:
            result = fn()
        except ValueError as exc:
            return error(status, str(exc))
        except BlockingIOError:
            return error(409, "Someone is already acting on this. Refresh before trying again.")
        return jsonify(ok=True, **result)

    @app.post("/api/evals/cases")
    def eval_cases():
        return eval_ok(lambda: {"case": engine.eval_case(eval_body(), g.user["login"])})

    @app.patch("/api/evals/cases/<int:case_id>")
    def eval_case_update(case_id):
        return eval_ok(lambda: {"case": engine.update_eval_case(case_id, eval_body(), g.user["login"])})

    @app.route("/api/evals/suites", methods=["POST", "GET"])
    def eval_suites():
        if request.method == "GET":
            return jsonify(ok=True, suites=engine.eval_suites())
        if g.user["role"] != "admin":
            return error(403, "Administrator access is required.")
        return eval_ok(lambda: {"suite": engine.eval_suite(eval_body(), g.user["login"])})

    @app.get("/api/evals/suites/<int:suite_id>")
    def eval_suite_get(suite_id):
        return eval_ok(lambda: engine.eval_suite_results(suite_id), status=404)

    @app.route("/api/tokens", methods=["GET", "POST"])
    def tokens():
        if request.method in ("POST", "PATCH"):
            data = request.get_json(silent=True) or request.form.to_dict()
            name, role = str(data.get("name", "")).strip(), str(data.get("role", "")).strip()
            if not name or len(name) > 100 or role not in {"viewer", "member", "admin"}: return error(400, "Enter a token name and choose a valid role.")
            token = "tf_" + secrets.token_urlsafe(24)
            with db.connection() as conn:
                conn.execute("INSERT INTO web_tokens(token_hash,name,role) VALUES (%s,%s,%s)", (digest(token), name, role))
            audit("create_token", [0], "ok")
            return jsonify(ok=True, id=digest(token), token=token, name=name, role=role)
        with db.connection() as conn:
            rows = conn.execute("SELECT token_hash,token_hash AS id,name,role,created FROM web_tokens ORDER BY created,name").fetchall()
        items = [dict(r, mounted=False) for r in rows] + [dict(id=h, token_hash=h, name=n, role=r, created=None, mounted=True) for h, (n, r) in api_tokens.items()]
        return jsonify(ok=True, tokens=items)
    @app.post("/api/tokens/revoke")
    def token_revoke():
        data = request.get_json(silent=True) or request.form.to_dict()
        key = str(data.get("id") or data.get("token_hash") or data.get("token") or data.get("name") or "").strip()
        key = digest(key) if key.startswith("tf_") else key
        with db.connection() as conn:
            deleted = conn.execute("DELETE FROM web_tokens WHERE token_hash=%s OR name=%s", (key, key)).rowcount
        if not deleted: return error(404, "Token not found.")
        audit("revoke_token", [0], "ok")
        return jsonify(ok=True)
    fail = lambda status, message, key=None: (status, {"ok": False, "error": message, "fields": {key: message} if key else {}})
    def perform(cmd, fields, n=None, token=None, raw=None):
        ticket = None
        if cmd != "settings":
            fields = {k: v for k, v in fields.items() if k in {"number", "sha", "text", "id", "t", "tickets"}}
        else:
            fields = {k: v for k, v in fields.items() if k != "csrf"}
        if cmd == "settings":
            if "labels" in fields and isinstance(fields["labels"], str):
                try:
                    fields["labels"] = json.loads(fields["labels"])
                except (ValueError, RecursionError):
                    return fail(400, "Invalid labels.")
            problem = validate_settings(fields, config["TF_REPO"])
            if problem: return fail(200, problem[1], problem[0])
        elif cmd in ("dismiss", "undo"):
            raw = raw if raw is not None else (n if n is not None else fields.get("t", fields.get("tickets", fields.get("number", ""))))
            raw = ",".join(str(x) for x in raw) if isinstance(raw, list) else str(raw)
            tickets = list(dict.fromkeys(number(s) for s in raw.split(",") if s.strip()))
            if not tickets or None in tickets or len(tickets) > 500 or (n is not None and not number(n)): return fail(400, "Provide between 1 and 500 positive ticket numbers.")
            fields = {"tickets": tickets}
        elif cmd not in ("pause", "resume"):
            raw = raw if raw is not None else (n if n is not None else fields.get("t", fields.get("number", "")))
            ticket = number(fields.get("number", raw) if cmd == "message" else raw)
            if not ticket: return fail(400, "A ticket number is required.")
            if cmd in ("merge", "close", "fix_conflict") and not str(fields.get("sha", "")).strip(): return fail(400, "A commit id is required.")
        user = g.user
        github = user["github"] is not None
        outcome = "error"
        try:
            if github:
                key = base64.urlsafe_b64encode(bytes.fromhex(request.cookies[COOKIE]))
                token = Fernet(key).decrypt(user["github"]).decode()
            try:
                extra = {"github_id": gid} if github and type(gid := user.get("github_id")) is int and 0 < gid < 2**53 else {}
                result = engine.action(cmd, ticket, fields, user["login"], token=token, **extra)
            except ValueError as exc:
                return fail(200, str(exc))
            except BlockingIOError:
                outcome = "conflict"
                return fail(409, "Someone is already acting on this. Refresh before trying again.")
            outcome = "ok"
            if isinstance(result.get("ticket"), dict):
                result = dict(result, ticket=render_ticket(result["ticket"]))
            return 200, dict(result, ok=True)
        finally:
            ids = fields["tickets"] if cmd in ("dismiss", "undo") else [ticket or 0]
            audit(cmd, ids, outcome)
    def action(cmd, n=None):
        fields = request.get_json(silent=True) if request.is_json else request.form.to_dict()
        status, data = perform(cmd, fields if isinstance(fields, dict) else {}, n=n, raw=n or request.args.get("t"))
        return jsonify(data), status

    for route in ("settings", "stop", "merge", "merge/cancel", "close", "reopen", "answer", "message", "fix-conflict", "retry", "pause", "resume", "dismiss", "undismiss"):
        cmd = {"merge/cancel": "cancel_merge", "undismiss": "undo"}.get(route, route.replace("-", "_"))
        app.add_url_rule("/api/" + route, view_func=action, defaults={"cmd": cmd}, methods=["POST"])
    for cmd in ("dismiss", "run_ci"):
        app.add_url_rule("/tickets/<n>/" + cmd.replace("_", "-"), view_func=action, defaults={"cmd": cmd}, methods=["POST"])

    def rpc(rid, result=None, error=None):
        return jsonify(jsonrpc="2.0", id=rid, **({"error": error} if error else {"result": result}))
    def tool(name, args):
        if name == "get_state":
            state = {k: v for k, v in engine.state().items() if k != "now"}
            return dict(state, tickets=[t for t in state.get("tickets", []) if not args.get("status") or t.get("status") == args["status"]])
        if name == "get_ticket":
            n = number(args.get("number", args.get("ticket")))
            ticket = next((t for t in engine.state().get("tickets", []) if t.get("number") == n), None) if n else None
            if not ticket: raise ValueError("A valid ticket number is required.")
            return ticket
        if name == "get_output":
            n, after = number(args.get("ticket", args.get("number"))), number(args.get("after"), 0) if args.get("after") is not None else 0
            if not n: raise ValueError("A ticket number is required.")
            return output_page(n, after)
        if name == "get_settings":
            settings, status = dict(engine.settings()), redact(providers.status()) if providers is not None else {}
            return dict(settings, settings=settings, providers=status, provider_status=status)
        if name == "ticket_action":
            cmd = str(args.get("action") or args.get("command") or args.get("operation") or "").replace("-", "_")
            if cmd not in TICKET_ACTIONS: raise ValueError("Invalid ticket action.")
            fields = {k: v for k, v in args.items() if k in ("number", "sha", "text", "id", "t", "tickets")}
            status, result = perform(cmd, fields, raw=args.get("ticket", args.get("number", args.get("t"))))
        elif name == "eval_action":
            cmd = str(args.get("action") or args.get("command") or args.get("operation") or "").replace("-", "_")
            if cmd in ("create_case", "promote_case", "case_create", "create", "promote"):
                result = {"case": engine.eval_case(args, g.user["login"])}
            elif cmd in ("update_case", "patch_case", "edit_case", "update"):
                result = {"case": engine.update_eval_case(number(args.get("id", args.get("case_id"))), args, g.user["login"])}
            elif cmd in ("create_suite", "suite_create", "run_suite"):
                result = {"suite": engine.eval_suite(args, g.user["login"])}
            elif cmd in ("get_suite", "suite_results", "read_suite", "get", "results", "get_results"):
                result = engine.eval_suite_results(number(args.get("id", args.get("suite_id"))))
            else:
                raise ValueError("Invalid eval action.")
            return dict(ok=True, **result)
        elif name == "factory_control":
            cmd = str(args.get("action") or args.get("command") or args.get("operation") or "")
            if cmd not in ("pause", "resume"): raise ValueError("Invalid factory action.")
            status, result = perform(cmd, {})
        else:
            status, result = perform("settings", dict(args["settings"] if isinstance(args.get("settings"), dict) else args))
        if status >= 400 or not result.get("ok"): raise ValueError(result.get("error", "Invalid request."))
        return result
    @app.post("/mcp")
    def mcp():
        data = request.get_json(silent=True)
        if not isinstance(data, dict) or data.get("jsonrpc") != "2.0" or not isinstance(data.get("method"), str):
            return rpc(data.get("id") if isinstance(data, dict) else None, error={"code": -32602, "message": "Invalid request."})
        rid, method, params = data.get("id"), data["method"], data.get("params") or {}
        if method.startswith("notifications/"): return Response(status=202)
        if method == "initialize":
            return rpc(rid, {"protocolVersion": params.get("protocolVersion", "2025-03-26") if isinstance(params, dict) else "2025-03-26", "capabilities": {"tools": {}}, "serverInfo": {"name": "tiny-factory", "version": version}})
        if method == "tools/list":
            return rpc(rid, {"tools": [{"name": k, "description": k.replace("_", " ").capitalize(), "inputSchema": {"type": "object", "properties": p}} for k, p in MCP_TOOLS.items()]})
        if method != "tools/call": return rpc(rid, error={"code": -32601, "message": "Method not found."})
        if not isinstance(params, dict) or not isinstance(params.get("name"), str) or not isinstance(params.get("arguments") or {}, dict):
            return rpc(rid, error={"code": -32602, "message": "Invalid parameters."})
        name, args = params["name"], params.get("arguments") or {}
        if name not in MCP_TOOLS: return rpc(rid, error={"code": -32601, "message": "Unknown tool."})
        role = g.user["role"]
        action = str(args.get("action") or args.get("command") or args.get("operation") or "").replace("-", "_")
        if name == "eval_action" and ((role == "viewer" and action not in ("get_suite", "suite_results", "read_suite", "get", "results", "get_results"))
                                      or (role != "admin" and action in ("create_suite", "suite_create", "run_suite"))):
            return rpc(rid, error={"code": -32601, "message": "Your account has read-only access." if role == "viewer" else "Administrator access is required."})
        if (role != "admin" and name in {"get_settings", "factory_control", "update_settings"}) or (role == "viewer" and name == "ticket_action"):
            return rpc(rid, error={"code": -32601, "message": "Your account has read-only access." if role == "viewer" else "Administrator access is required."})
        try: return rpc(rid, {"content": [{"type": "text", "text": json.dumps(tool(name, args))}], "isError": False})
        except ValueError as exc: return rpc(rid, error={"code": -32602, "message": str(exc)})
        except Exception: return rpc(rid, error={"code": -32603, "message": "Internal error."})

    # Leave request threads available for actions and readiness during reconnect storms.
    stream_slots = BoundedSemaphore(112)

    @app.get("/api/stream")
    def stream():
        ticket = number(request.args.get("ticket"))
        if "ticket" in request.args and not ticket:
            return error(400, "A valid ticket number is required.")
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
                    yield "event: tickets\ndata: {}\n\n"
                    if current.shared != shared and current.shared:
                        yield f"event: factory\ndata: {app.json.dumps(current.shared)}\n\n"
                    previous, shared = current.revision, current.shared
                del current
                names = online()
                if names != presence:
                    yield f"event: online\ndata: {app.json.dumps(names)}\n\n"
                    presence = names
                if time.monotonic() - heartbeat >= 15:
                    with db.connection() as conn:
                        if not conn.execute("""UPDATE web_streams SET expires=now()+interval '30 seconds' WHERE id=%s""", (stream_id,)).rowcount:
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
