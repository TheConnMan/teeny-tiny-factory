"""Internal worker boundary. Only a live grant can read or change its job."""

import base64
import hashlib
import http.client
import ipaddress
import json
import math
import re
import socket
import ssl
import time
from urllib.parse import urlsplit

import httpx
from cryptography.fernet import Fernet
from flask import Flask, Response, abort, g, request
from psycopg.types.json import Jsonb
from werkzeug.exceptions import HTTPException

NOW = "floor(extract(epoch from clock_timestamp()))::bigint"
LIVE = f"grant_hash=%s AND result IS NULL AND deadline>{NOW}"
MAX_BODY = 4 * 1024 * 1024


class SpendLimit(HTTPException):
    code = 402


def scrub(value):
    if isinstance(value, str):
        if "\x00" in value:
            abort(400)
        value.encode()
        for secret in g.secrets:
            value = value.replace(secret, "[redacted]")
        return re.sub(r"(?i)\b(bearer\s+|gh[pousr]_|github_pat_|sk-)[\w.~-]+", "[redacted]", value)
    if isinstance(value, list):
        return [scrub(v) for v in value]
    if isinstance(value, dict):
        return {scrub(k): scrub(v) for k, v in value.items()}
    return value


def body():
    try:
        data = request.get_json(silent=True)
        if not isinstance(data, dict):
            abort(400)
        json.dumps(data, allow_nan=False)
        return scrub(data)
    except (ValueError, RecursionError):
        abort(400)


def strings(value):
    return isinstance(value, list) and all(isinstance(v, str) for v in value)


def model_id(raw):
    value = raw.strip()
    return value[4:] if value.startswith("cpa/") else value


def public_ip(value):
    try:
        ip = ipaddress.ip_address(value)
        if isinstance(ip, ipaddress.IPv6Address) and ip.ipv4_mapped:
            ip = ip.ipv4_mapped
        return ip.is_global and not (ip.is_private or ip.is_loopback or ip.is_link_local
                                     or ip.is_reserved or ip.is_multicast or ip.is_unspecified)
    except ValueError:
        return False


def public_url(raw):
    if not isinstance(raw, str) or not raw or len(raw) > 2048 or any(c.isspace() for c in raw) or "\\" in raw:
        abort(502)
    if "@" in raw or "?" in raw or "#" in raw:
        abort(502)
    try:
        parsed = urlsplit(raw)
        port = parsed.port or 443
    except ValueError:
        abort(502)
    if (parsed.scheme != "https" or not parsed.hostname or parsed.username is not None
            or parsed.password is not None or parsed.query or parsed.fragment or not 1 <= port <= 65535):
        abort(502)
    return parsed.hostname.lower(), port, (parsed.path.rstrip("/") + "/chat/completions")


def public_ips(host, port):
    try:
        infos = socket.getaddrinfo(host, port, type=socket.SOCK_STREAM)
    except OSError:
        abort(502)
    ips = []
    for info in infos:
        ip = info[4][0]
        if not public_ip(ip):
            abort(502)
        if ip not in ips:
            ips.append(ip)
    if not ips:
        abort(502)
    return ips


class PinnedHTTPSConnection(http.client.HTTPSConnection):
    def __init__(self, host, port, ip, timeout):
        super().__init__(host, port, timeout=timeout, context=ssl.create_default_context())
        self._ip = ip

    def connect(self):
        raw = socket.create_connection((self._ip, self.port), self.timeout)
        self.sock = self._context.wrap_socket(raw, server_hostname=self.host)


def create_gate(db, config):
    app = Flask(__name__, static_folder=None)
    app.config["MAX_CONTENT_LENGTH"] = MAX_BODY
    key = config.get("TF_MODEL_KEY", "")
    base = config.get("TF_MODEL_UPSTREAM", "").rstrip("/")
    provider_key = config.get("TF_PROVIDER_KEY") or config.get("TF_WORKER_SECRET", "")
    box = Fernet(base64.urlsafe_b64encode(hashlib.sha256(
        b"factory/providers/v1\0" + provider_key.encode()).digest())) if len(provider_key) >= 32 else None
    ceiling = int(config.get("TF_MODEL_MAX_TOKENS", 16384))
    prices = [
        float(config.get(f"TF_PRICE_{name}_PER_M", default))
        for name, default in (("INPUT", 1), ("CACHED_INPUT", 0.1), ("OUTPUT", 2))
    ]
    if not all(math.isfinite(p) and p >= 0 for p in prices) or ceiling <= 0:
        raise ValueError("Invalid model pricing or token ceiling")

    @app.errorhandler(SpendLimit)
    def budget_blocked(exc):
        write(""", task=jsonb_set(task,'{budget_blocked}','true')""")
        return {"error": "Spending limit reached."}, 402

    @app.errorhandler(Exception)
    def error(exc):
        return {"error": "Request rejected"}, exc.code if isinstance(exc, HTTPException) else 500

    def model_provider():
        if not box:
            return None
        with db.connection() as conn:
            if not conn.execute("SELECT to_regclass('provider_settings') AS t").fetchone()["t"]:
                return None
            row = conn.execute("SELECT payload FROM provider_settings").fetchone()
        if not row or not row["payload"]:
            return None
        values = json.loads(box.decrypt(row["payload"])).get("model")
        return values if isinstance(values, dict) and all(values.get(k) for k in ("base_url", "key", "model")) else None

    @app.before_request
    def authorize():
        scheme, _, token = request.headers.get("Authorization", "").partition(" ")
        if scheme.lower() != "bearer" or not token or len(token) > 512:
            abort(401)
        g.digest = hashlib.sha256(token.encode()).hexdigest()
        g.provider = model_provider()
        g.secrets = sorted(filter(None, (key, token, g.provider["key"] if g.provider else "")), key=len, reverse=True)
        fields = "source" if request.endpoint == "source" else "task, checkpoint, deadline"
        with db.connection() as conn:
            g.job = conn.execute(f"SELECT {fields} FROM jobs WHERE {LIVE}", (g.digest,)).fetchone()
        if not g.job:
            abort(401)

    def write(change, params=(), condition="", extra=(), conflict=409, log=None):
        with db.connection() as conn, conn.transaction():
            # Check wall time after acquiring the lock, even if the holder made no changes.
            conn.execute("SELECT id FROM jobs WHERE grant_hash=%s FOR UPDATE", (g.digest,))
            row = conn.execute(
                f"UPDATE jobs SET touched={NOW}{change} WHERE {LIVE} {condition} RETURNING ticket,id,touched",
                (*params, g.digest, *extra),
            ).fetchone()
            if not row:
                if not conn.execute(f"SELECT id FROM jobs WHERE {LIVE}", (g.digest,)).fetchone():
                    abort(401)
                if conflict == 402:
                    raise SpendLimit
                abort(conflict)
            if log:
                conn.execute(
                    "INSERT INTO logs(ticket,run,at,kind,body) VALUES (%s,%s,%s,%s,%s)",
                    (row["ticket"], row["id"], row["touched"], *log),
                )
        return {"ok": True}

    @app.get("/task")
    def task():
        return scrub(dict(g.job["task"], checkpoint=g.job["checkpoint"]))

    @app.get("/source")
    def source():
        return Response(g.job["source"], mimetype="application/gzip")

    @app.post("/heartbeat")
    def heartbeat():
        with db.connection() as conn:
            if not conn.execute(f"UPDATE jobs SET heartbeat={NOW} WHERE {LIVE}", (g.digest,)).rowcount:
                abort(401)
        return {"ok": True}

    @app.post("/log")
    def log():
        data = body()
        kind, text = data.get("kind", "agent"), data.get("text")
        if not isinstance(kind, str) or not re.fullmatch(r"[\w.-]{1,40}", kind):
            abort(400)
        if not isinstance(text, str) or not 0 < len(text) <= 65536:
            abort(400)
        return write("", log=(kind, text))

    @app.post("/checkpoint")
    @app.post("/result")
    def report():
        data = body()
        if not isinstance(data.get("summary"), str) or not isinstance(data.get("files", {}), dict):
            abort(400)
        for content in data.get("files", {}).values():
            if content is None:
                continue
            try:
                decoded = base64.b64decode(content, validate=True)
            except (TypeError, ValueError):
                abort(400)
            if any(secret.encode() in decoded for secret in g.secrets):
                abort(400)
        if request.path == "/checkpoint":
            index = data.get("index")
            if type(index) is not int or not 0 <= index <= 2**31 - 1:
                abort(400)
            return write(
                ", checkpoint=%s, task=jsonb_set(task,'{step_totals}',"
                "coalesce(task->'step_totals','{}'::jsonb) || jsonb_build_object(%s::text,spent))",
                (Jsonb(data), index), "AND coalesce((checkpoint->>'index')::int,-1)<%s", (index,)
            )
        if data.get("status") not in ("pr", "failed", "question", "no_pr"):
            abort(400)
        if not isinstance(data.get("question", ""), str) or not strings(data.get("tested", [])):
            abort(400)
        if data["status"] == "question" and not data.get("question", "").strip():
            abort(400)
        return write(", result=%s", (Jsonb(data),))

    @app.post("/v1/chat/completions")
    def chat():
        data, task = body(), g.job["task"]
        model = data.get("model")
        allowed = {model_id(step.get("model") or task["default_model"])
                   for step in [*task["steps"], {}]}
        if not isinstance(model, str) or model not in allowed:
            abort(403)
        provider = getattr(g, "provider", None)
        up_key = provider["key"] if provider else key
        up_base = provider["base_url"].rstrip("/") if provider else base
        if not up_key or not up_base:
            abort(503)
        messages = data.get("messages")
        if not isinstance(messages, list) or not messages or not all(isinstance(m, dict) for m in messages):
            abort(400)
        # The worker uses text and function calls. Remote media cannot be priced by request size.
        for message in messages:
            content = message.get("content")
            if isinstance(content, list):
                if not all(isinstance(part, dict) and part.get("type") == "text" for part in content):
                    abort(400)
            elif content is not None and not isinstance(content, str):
                abort(400)
            if "audio" in message or "attachments" in message:
                abort(400)
        tokens = data.get("max_completion_tokens", data.get("max_tokens", ceiling))
        if type(tokens) is not int or tokens <= 0 or data.get("n", 1) != 1:
            abort(400)
        tokens = min(tokens, ceiling)
        payload = {
            k: data[k]
            for k in (
                "model",
                "messages",
                "temperature",
                "tools",
                "tool_choice",
                "response_format",
                "stop",
                "top_p",
            )
            if k in data
        }
        payload.update(max_tokens=tokens)
        if not provider:
            payload["thinking"] = {"type": "disabled"}
        stream = data.get("stream") is True
        if stream:
            payload.update(stream=True, stream_options={"include_usage": True})
        encoded = json.dumps(payload, ensure_ascii=False).encode()
        if len(encoded) > MAX_BODY:
            abort(413)
        cap = float(task.get("spend_limit_usd", 0))
        if not math.isfinite(cap) or cap <= 0:
            raise SpendLimit
        # Reserve conservatively. Ambiguous failures retain the reservation.
        inp, cached, out = prices
        reserve = ((len(encoded) + 16) * max(inp, cached) + tokens * out) / 1e6
        write(", task=task-'budget_blocked', spent=spent+%s", (reserve,), "AND spent+%s<=%s", (reserve, cap), 402)
        try:
            raw = upstream_public(up_base, up_key, encoded, g.job["deadline"]) if provider else upstream(
                up_base, up_key, encoded, g.job["deadline"])
            if stream:
                chunks = [
                    json.loads(s[5:])
                    for s in raw.splitlines()
                    if s.startswith(b"data:") and s[5:].strip() != b"[DONE]"
                ]
                reply = Response(
                    "".join(f"data: {json.dumps(scrub(c))}\n\n" for c in chunks) + "data: [DONE]\n\n",
                    mimetype="text/event-stream",
                )
            else:
                chunks = [json.loads(raw)]
                reply = scrub(chunks[0])
            if not chunks or not all(isinstance(c, dict) and "error" not in c for c in chunks):
                abort(502)
            usage = chunks[-1].get("usage") or {}
            prompt, completion = usage.get("prompt_tokens"), usage.get("completion_tokens")
            hits = (usage.get("prompt_tokens_details") or {}).get("cached_tokens", 0)
            actual = reserve
            if all(type(n) is int and n >= 0 for n in (prompt, completion, hits)) and hits <= prompt:
                actual = ((prompt - hits) * inp + hits * cached + completion * out) / 1e6
        except (httpx.HTTPError, ValueError, RecursionError, AttributeError, OverflowError):
            abort(502)
        write(", spent=greatest(0,spent+%s)", (actual - reserve,))
        return reply

    return app


def upstream(base, key, encoded, deadline):
    headers = {
        "Authorization": f"Bearer {key}",
        "Content-Type": "application/json",
        "Accept-Encoding": "identity",
    }
    end = min(time.time() + 120, deadline)
    remaining = end - time.time()
    if remaining <= 0:
        abort(401)
    with httpx.stream(
        "POST",
        base + "/chat/completions",
        content=encoded,
        headers=headers,
        timeout=remaining,
        trust_env=False,
    ) as response:
        if not response.is_success:
            abort(429 if response.status_code == 429 else 502)
        raw = bytearray()
        for chunk in response.iter_bytes():
            if time.time() >= end or len(raw) + len(chunk) > MAX_BODY:
                abort(502)
            raw.extend(chunk)
        return bytes(raw)


def upstream_public(base, key, encoded, deadline):
    host, port, path = public_url(base)
    ips = public_ips(host, port)
    end = min(time.time() + 120, deadline)
    remaining = end - time.time()
    if remaining <= 0:
        abort(401)
    headers = {
        "Authorization": f"Bearer {key}",
        "Content-Type": "application/json",
        "Accept-Encoding": "identity",
    }
    conn = None
    try:
        for ip in ips:
            candidate = PinnedHTTPSConnection(host, port, ip, remaining)
            try:
                candidate.connect()
                conn = candidate
                break
            except (OSError, ssl.SSLError):
                candidate.close()
        if conn is None:
            abort(502)
        conn.request("POST", path, body=encoded, headers=headers)
        response = conn.getresponse()
        if not response.is_success:
            abort(429 if response.status == 429 else 502)
        raw = bytearray()
        while True:
            if time.time() >= end or len(raw) > MAX_BODY:
                abort(502)
            if conn.sock:
                conn.sock.settimeout(max(0.001, end - time.time()))
            chunk = response.read1(65536)
            if not chunk:
                break
            if len(raw) + len(chunk) > MAX_BODY:
                abort(502)
            raw.extend(chunk)
        return bytes(raw)
    except (OSError, ssl.SSLError, http.client.HTTPException, ValueError):
        abort(502)
    finally:
        if conn is not None:
            conn.close()
