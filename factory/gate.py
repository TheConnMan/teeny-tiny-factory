"""Internal worker boundary. Only a live grant can read or change its job."""

import base64
import hashlib
import http.client
import json
import math
import re
import socket
import ssl
import threading
import time

import httpx
from flask import Flask, Response, abort, g, request
from psycopg.types.json import Jsonb
from werkzeug.exceptions import HTTPException

NOW = "floor(extract(epoch from clock_timestamp()))::bigint"
LIVE = f"grant_hash=%s AND result IS NULL AND deadline>{NOW}"
MAX_BODY = 4 * 1024 * 1024
PRICE_TTL, PRICE_RETRY = 3600, 60
PRICE_KEYS = {"prompt", "completion", "input_cache_read", "input_cache_write", "request",
              "overrides", "discount", "min_prompt_tokens", "input_cache_write_1h", "internal_reasoning"}
OPTIONAL_PRICE_KEYS = {"web_search", "image", "image_output", "image_token", "audio", "audio_output", "input_audio_cache"}


class SpendLimit(HTTPException):
    code = 402


def _rate(value, default=None):
    if value is None and default is not None:
        return default
    if value is None or isinstance(value, bool):
        raise ValueError
    try:
        number = float(value)
    except (TypeError, ValueError):
        raise ValueError from None
    if not math.isfinite(number) or number < 0:
        raise ValueError
    return number


def _tier(raw, base=None):
    if not isinstance(raw, dict) or any(k not in PRICE_KEYS and _rate(v, 0.0) and k not in OPTIONAL_PRICE_KEYS
                                        for k, v in raw.items()):
        raise ValueError
    prompt = _rate(raw.get("prompt"), base[0] if base else None)
    completion = max(_rate(raw.get("completion"), base[1] if base else None), _rate(raw.get("internal_reasoning"), 0.0))
    read = _rate(raw.get("input_cache_read"), prompt)
    write = max(_rate(raw.get("input_cache_write"), prompt), _rate(raw.get("input_cache_write_1h"), 0.0))
    fee = _rate(raw.get("request"), base[4] if base else 0.0)
    return (prompt, completion, read, write, fee)


def parse_price(raw):
    try:
        base = _tier(raw)
        overrides = raw.get("overrides", [])
        if not isinstance(overrides, list):
            return None
        tiers = [(_rate(item["min_prompt_tokens"]), _tier(item, base))
                 for item in overrides if isinstance(item, dict) and "min_prompt_tokens" in item]
        if len(tiers) != len(overrides):
            return None
        return (base, tiers)
    except ValueError:
        return None


def reserve_for(price, inputs, outputs):
    tiers = [price[0]] + [tier for minimum, tier in price[1] if minimum <= inputs]
    return (inputs * max(max(tier[0], tier[2], tier[3]) for tier in tiers)
            + outputs * max(tier[1] for tier in tiers) + max(tier[4] for tier in tiers))


def usage_cost(price, usage):
    if not isinstance(usage, dict):
        return None
    byok = bool(usage.get("is_byok"))
    try:
        cost = _rate(usage.get("cost"))
    except ValueError:
        cost = None
    if cost is not None and not byok:
        return cost
    if byok:
        details = usage.get("cost_details")
        try:
            return (cost + _rate(details.get("upstream_inference_cost"))
                    if cost is not None and isinstance(details, dict) else None)
        except ValueError:
            return None
    prompt, completion = usage.get("prompt_tokens"), usage.get("completion_tokens")
    details = usage.get("prompt_tokens_details") or {}
    if not isinstance(details, dict):
        return None
    hits = details.get("cached_tokens", 0)
    writes = details.get("cache_write_tokens", details.get("cache_creation_input_tokens", 0))
    if not all(type(n) is int and n >= 0 for n in (prompt, completion, hits, writes)) or hits + writes > prompt:
        return None
    tier = max([(-1, price[0])] + [(m, t) for m, t in price[1] if m <= prompt], key=lambda x: x[0])[1]
    return ((prompt - hits - writes) * tier[0] + hits * tier[2] + writes * tier[3]
            + completion * tier[1] + tier[4])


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
    return raw.strip()


class PinnedHTTPSConnection(http.client.HTTPSConnection):
    def __init__(self, host, port, ip, timeout):
        super().__init__(host, port, timeout=timeout, context=ssl.create_default_context())
        self._ip = ip

    def connect(self):
        raw = socket.create_connection((self._ip, self.port), self.timeout)
        self.sock = self._context.wrap_socket(raw, server_hostname=self.host)


def _upstream_setup(key, auth, deadline):
    headers = {"Accept-Encoding": "identity"}
    if auth:
        headers.update({"Authorization": f"Bearer {key}", "Content-Type": "application/json"})
    end = min(time.time() + 120, deadline)
    remaining = end - time.time()
    if remaining <= 0:
        abort(401)
    return headers, end, remaining


def _read_upstream(status, end, read, before=None):
    if not 200 <= status < 300:
        abort(429 if status == 429 else 502)
    raw = bytearray()
    while True:
        if before:
            before()
        chunk = read()
        if not chunk:
            return bytes(raw)
        if time.time() >= end or len(raw) + len(chunk) > MAX_BODY:
            abort(502)
        raw.extend(chunk)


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
        return {"error": "Request rejected"}, exc.code if isinstance(exc, HTTPException) else 500

    def model_provider():
        return providers.model() if providers else None

    catalog = {"data": None, "at": 0.0, "next": 0.0, "busy": False}
    catalog_cond = threading.Condition()

    def lookup_price(model, provider, base, deadline):
        while True:
            with catalog_cond:
                now = time.monotonic()
                data = catalog["data"]
                fresh = data is not None and 0 <= now - catalog["at"] < PRICE_TTL
                price = parse_price(data.get(model)) if fresh else None
                if price is not None:
                    return price
                if catalog["busy"]:
                    catalog_cond.wait()
                    continue
                if now < catalog["next"]:
                    return None
                catalog["busy"] = True
            try:
                end = min(deadline, time.time() + 10)
                raw = (upstream_public(providers, base, None, None, end, "GET", "/api/v1/models", False)
                       if provider else upstream(base, None, None, end, "GET", "/models", False))
                result = json.loads(raw)
                if not isinstance(result, dict) or not isinstance(result.get("data"), list):
                    raise ValueError
                fetched = {item["id"]: item["pricing"] for item in result["data"]
                           if isinstance(item, dict) and isinstance(item.get("id"), str)
                           and isinstance(item.get("pricing"), dict)}
            except Exception:
                fetched = None
            found = parse_price(fetched.get(model) if fetched is not None else None)
            with catalog_cond:
                now = time.monotonic()
                catalog["busy"] = False
                if fetched is not None:
                    catalog["data"] = fetched
                    catalog["at"] = now
                catalog["next"] = 0.0 if found is not None else now + PRICE_RETRY
                catalog_cond.notify_all()
                return found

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
        if "screenshots" in data:
            shots = data["screenshots"]
            if (not isinstance(shots, dict) or set(shots) - {"before", "after"}
                    or not all(isinstance(value, str) for value in shots.values())):
                abort(400)
            for encoded in shots.values():
                try:
                    decoded = base64.b64decode(encoded, validate=True)
                except (TypeError, ValueError):
                    abort(400)
                if not 0 < len(decoded) <= 512 * 1024 or any(secret.encode() in decoded for secret in g.secrets):
                    abort(400)
        if request.path == "/checkpoint":
            index = data.get("index")
            if type(index) is not int or not 0 <= index <= 2**31 - 1:
                abort(400)
            partial = data.get("partial") is True
            return write(
                ", checkpoint=%s, task=jsonb_set(task,'{step_totals}',"
                "coalesce(task->'step_totals','{}'::jsonb) || jsonb_build_object(%s::text,spent))",
                (Jsonb(data), index),
                "AND (coalesce((checkpoint->>'index')::int,-1)<%s OR "
                "(coalesce((checkpoint->>'index')::int,-1)=%s AND %s::boolean))",
                (index, index, partial)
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
        openrouter = up_base == "https://openrouter.ai/api/v1"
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
        price = lookup_price(model, provider, up_base, g.job["deadline"]) if openrouter else None
        if openrouter and price is None:
            return {"error": "Live OpenRouter pricing is unavailable for this model. Check the model ID or try again later."}, 422
        if price is not None:
            reserve = reserve_for(price, len(encoded) + 16, tokens)
        else:
            inp, cached, out = prices
            reserve = ((len(encoded) + 16) * max(inp, cached) + tokens * out) / 1e6
        write(", task=task-'budget_blocked', reserved=reserved+%s", (reserve,),
              "AND spent+reserved+%s<=%s", (reserve, cap), 402)
        try:
            raw = upstream_public(providers, up_base, up_key, encoded, g.job["deadline"]) if provider else upstream(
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
            usage = next((c.get("usage") for c in reversed(chunks) if c.get("usage")), {})
            if price is not None:
                actual = usage_cost(price, usage)
            else:
                prompt, completion = usage.get("prompt_tokens"), usage.get("completion_tokens")
                hits = (usage.get("prompt_tokens_details") or {}).get("cached_tokens", 0)
                actual = reserve
                if all(type(n) is int and n >= 0 for n in (prompt, completion, hits)) and hits <= prompt:
                    actual = ((prompt - hits) * inp + hits * cached + completion * out) / 1e6
        except (httpx.HTTPError, ValueError, RecursionError, AttributeError, OverflowError):
            abort(502)
        if actual is not None:
            write(", reserved=greatest(0,reserved-%s), spent=spent+%s", (reserve, actual))
        return reply

    return app


def upstream(base, key, encoded, deadline, method="POST", path="/chat/completions", auth=True):
    headers, end, remaining = _upstream_setup(key, auth, deadline)
    with httpx.stream(
        method,
        base + path,
        content=encoded,
        headers=headers,
        timeout=remaining,
        trust_env=False,
    ) as response:
        chunks = iter(response.iter_bytes())
        return _read_upstream(response.status_code, end, lambda: next(chunks, b""))


def upstream_public(provider, base, key, encoded, deadline, method="POST", path=None, auth=True):
    try:
        host, port, target = provider.model_target(base)
        ips = provider.model_addresses(host, port)
    except provider.invalid:
        abort(502)
    headers, end, remaining = _upstream_setup(key, auth, deadline)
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
        conn.request(method, path or target, body=encoded, headers=headers)
        response = conn.getresponse()
        def before():
            if time.time() >= end:
                abort(502)
            if conn.sock:
                conn.sock.settimeout(max(0.001, end - time.time()))
        return _read_upstream(response.status, end, lambda: response.read1(65536), before)
    except (OSError, ssl.SSLError, http.client.HTTPException, ValueError):
        abort(502)
    finally:
        if conn is not None:
            conn.close()
