"""Internal worker boundary. Only a live grant can read or change its job."""

import base64
import hashlib
import json
import math
import re
import time

import httpx
from flask import Flask, Response, abort, g, request
from psycopg.types.json import Jsonb
from werkzeug.exceptions import HTTPException

from .domain import scrub_secrets

NOW = "floor(extract(epoch from clock_timestamp()))::bigint"
LIVE = f"grant_hash=%s AND result IS NULL AND deadline>{NOW}"
MAX_BODY = 4 * 1024 * 1024
CHAT_FIELDS = ("model", "messages", "temperature", "tools", "tool_choice", "response_format",
               "stop", "top_p")
class SpendLimit(HTTPException):
    code = 402


def _rate(value):
    if value is None or isinstance(value, bool):
        return None
    try:
        number = float(value)
    except (TypeError, ValueError):
        return None
    return number if math.isfinite(number) and number >= 0 else None


def usage_cost(usage, prices, reserve):
    if not isinstance(usage, dict):
        return reserve
    cost = _rate(usage.get("cost"))
    if usage.get("is_byok"):
        details = usage.get("cost_details")
        up = _rate(details.get("upstream_inference_cost")) if isinstance(details, dict) else None
        return cost + up if cost is not None and up is not None else None
    if cost is not None:
        return cost
    prompt, completion = usage.get("prompt_tokens"), usage.get("completion_tokens")
    details = usage.get("prompt_tokens_details") or {}
    hits = details.get("cached_tokens", 0) if isinstance(details, dict) else -1
    if all(type(n) is int and n >= 0 for n in (prompt, completion, hits)) and hits <= prompt:
        inp, cached, out = prices
        return ((prompt - hits) * inp + hits * cached + completion * out) / 1e6
    return reserve


def scrub(value):
    try:
        return scrub_secrets(value, g.secrets, reject_null=True)
    except (ValueError, UnicodeEncodeError):
        abort(400)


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


def create_gate(db, config, providers=None):
    app = Flask(__name__, static_folder=None)
    app.config["MAX_CONTENT_LENGTH"] = MAX_BODY
    key = config.get("TF_MODEL_KEY", "")
    base = config.get("TF_MODEL_UPSTREAM", "").rstrip("/")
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
        code = exc.code if isinstance(exc, HTTPException) else 500
        if getattr(g, "job", None):
            try:
                with db.connection() as conn:
                    conn.execute("INSERT INTO logs(ticket,run,at,kind,body) SELECT ticket,id," + NOW + ",'gate',%s FROM jobs WHERE " + LIVE,
                                 (f"Gate rejected request (HTTP {code})", g.digest))
            except Exception:
                pass
        return {"error": "Request rejected"}, code

    def model_provider():
        return providers.model() if providers else None

    @app.before_request
    def authorize():
        scheme, _, token = request.headers.get("Authorization", "").partition(" ")
        if scheme.lower() != "bearer" or not token or len(token) > 512:
            abort(401)
        g.digest = hashlib.sha256(token.encode()).hexdigest()
        fields = "source, model_route" if request.endpoint == "source" else "task, checkpoint, deadline, model_route"
        with db.connection() as conn:
            g.job = conn.execute(f"UPDATE jobs SET contacted=coalesce(contacted,{NOW}) WHERE {LIVE} RETURNING {fields}", (g.digest,)).fetchone()
        if not g.job:
            abort(401)
        current = model_provider()
        if g.job.get("model_route"):
            pinned = providers.route(g.job["model_route"]) if providers else {}
            g.provider = pinned or None
        else:
            g.provider = current
        g.secrets = sorted(filter(None, {key, token, current["key"] if current else "",
                                         g.provider["key"] if g.provider else ""}), key=len, reverse=True)

    def write(change, params=(), condition="", extra=(), conflict=409, log=None):
        with db.connection() as conn, conn.transaction():
            # Check wall time after acquiring the lock, even if the holder made no changes.
            conn.execute("SELECT id FROM jobs WHERE grant_hash=%s FOR UPDATE", (g.digest,))
            row = conn.execute(
                f"UPDATE jobs SET touched={NOW}{change} WHERE {LIVE} {condition} RETURNING ticket,id,touched",
                (*params, g.digest, *extra)).fetchone()
            if not row:
                if not conn.execute(f"SELECT id FROM jobs WHERE {LIVE}", (g.digest,)).fetchone():
                    abort(401)
                if conflict == 402:
                    raise SpendLimit
                abort(conflict)
            if log:
                conn.execute("INSERT INTO logs(ticket,run,at,kind,body) VALUES (%s,%s,%s,%s,%s)",
                             (row["ticket"], row["id"], row["touched"], *log))
        return {"ok": True}

    @app.get("/task")
    def task():
        return scrub(dict(g.job["task"], checkpoint=g.job["checkpoint"], deadline=g.job["deadline"]))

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
            partial = data.get("partial") is True
            cost_key = data.get("cost_key", index)
            if type(cost_key) not in (int, str) or isinstance(cost_key, bool):
                abort(400)
            return write(
                ", checkpoint=%s, task=jsonb_set(task,'{step_totals}',"
                "coalesce(task->'step_totals','{}'::jsonb) || jsonb_build_object(%s::text,spent))",
                (Jsonb(data), cost_key),
                "AND (coalesce((checkpoint->>'index')::int,-1)<%s OR "
                "(coalesce((checkpoint->>'index')::int,-1)=%s AND %s::boolean))",
                (index, index, partial))
        if data.get("status") not in ("pr", "failed", "question", "no_pr"):
            abort(400)
        if (not isinstance(data.get("question", ""), str) or not strings(data.get("tested", []))
                or data["status"] == "question" and not data.get("question", "").strip()):
            abort(400)
        return write(", result=%s", (Jsonb(data),))

    @app.post("/v1/chat/completions")
    def chat():
        data, task = body(), g.job["task"]
        model = data.get("model")
        allowed = {(step.get("model") or task["default_model"]).strip() for step in [*task["steps"], {}]}
        if not isinstance(model, str) or model not in allowed:
            abort(403)
        provider = getattr(g, "provider", None)
        up_key = provider["key"] if provider else key
        up_base = provider["base_url"].rstrip("/") if provider else base
        if not up_key or not up_base:
            abort(503)
        openrouter = up_base == "https://openrouter.ai/api/v1"
        messages = data.get("messages")
        if not isinstance(messages, list) or not messages or not all(isinstance(m, dict) for m in messages):
            abort(400)
        # The worker uses text and function calls. Remote media cannot be priced by request size.
        for message in messages:
            content = message.get("content")
            parts = content if isinstance(content, list) else []
            if ((content is not None and not isinstance(content, (str, list)))
                    or not all(isinstance(p, dict) and p.get("type") == "text" for p in parts)
                    or "audio" in message or "attachments" in message):
                abort(400)
        if openrouter and (
                any(k in data and data[k] not in (None, False, []) for k in ("plugins", "web_search_options", "transforms", "models", "route"))
                or "modalities" in data and data["modalities"] != ["text"]
                or data.get("tools") is not None and (not isinstance(data["tools"], list)
                    or any(not isinstance(t, dict) or t.get("type") != "function" for t in data["tools"]))):
            abort(400)
        tokens = data.get("max_completion_tokens", data.get("max_tokens", ceiling))
        if type(tokens) is not int or tokens <= 0 or data.get("n", 1) != 1:
            abort(400)
        tokens = min(tokens, ceiling)
        payload = {k: data[k] for k in CHAT_FIELDS if k in data}
        payload.update(max_tokens=tokens)
        if openrouter:
            payload["usage"] = {"include": True}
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
        write(", task=task-'budget_blocked', reserved=reserved+%s", (reserve,),
              "AND spent+reserved+%s<=%s", (reserve, cap), 402)
        try:
            raw = upstream(providers if provider else None, up_base, up_key, encoded, g.job["deadline"])
            if stream:
                chunks = [json.loads(s[5:]) for s in raw.splitlines()
                          if s.startswith(b"data:") and s[5:].strip() != b"[DONE]"]
                reply = Response("".join(f"data: {json.dumps(scrub(c))}\n\n" for c in chunks)
                                 + "data: [DONE]\n\n", mimetype="text/event-stream")
            else:
                chunks = [json.loads(raw)]
                reply = scrub(chunks[0])
            if not chunks or not all(isinstance(c, dict) and "error" not in c for c in chunks):
                abort(502)
            usage = next((c.get("usage") for c in reversed(chunks) if c.get("usage")), {})
            actual = usage_cost(usage, prices, reserve)
        except (httpx.HTTPError, ValueError, RecursionError, AttributeError, OverflowError):
            abort(502)
        if actual is not None:
            write(", reserved=greatest(0,reserved-%s), spent=spent+%s", (reserve, actual))
        return reply

    return app


def upstream(providers, base, key, encoded, deadline):
    end = min(time.time() + 120, deadline)
    remaining = end - time.time()
    if remaining <= 0:
        abort(401)
    headers = {"Accept-Encoding": "identity", "Authorization": f"Bearer {key}", "Content-Type": "application/json"}
    if providers is not None:
        try:
            host, port, target = providers.model_target(base)
            ips = providers.model_addresses(host, port)
        except providers.invalid:
            abort(502)
        host_hdr = host if port == 443 else f"{host}:{port}"
        targets = [(f"https://{f'[{ip}]' if ':' in ip else ip}:{port}{target}",
                    {**headers, "Host": host_hdr}, {"sni_hostname": host}) for ip in ips]
    else:
        targets = [(base + "/chat/completions", headers, {})]
    for i, (url, hdrs, ext) in enumerate(targets):
        remaining = end - time.time()
        if remaining <= 0:
            abort(401)
        try:
            with (httpx.Client(trust_env=False, timeout=remaining) as client,
                  client.stream("POST", url, content=encoded, headers=hdrs, extensions=ext) as response):
                if not 200 <= response.status_code < 300:
                    abort(429 if response.status_code == 429 else 502)
                raw = bytearray()
                for chunk in response.iter_bytes():
                    if time.time() >= end or len(raw) + len(chunk) > MAX_BODY:
                        abort(502)
                    raw.extend(chunk)
                return bytes(raw)
        except httpx.ConnectError:
            if i + 1 == len(targets):
                abort(502)
