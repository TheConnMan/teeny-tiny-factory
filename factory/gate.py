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

NOW = "floor(extract(epoch from clock_timestamp()))::bigint"
LIVE = f"grant_hash=%s AND result IS NULL AND deadline>{NOW}"
MAX_BODY = 4 * 1024 * 1024
OPENROUTER = "https://openrouter.ai/api/v1"
CATALOG_URL = OPENROUTER + "/models"
CACHE_TTL = 3600
RETRY_AFTER = 60
_ORIGINAL_GET = httpx.get
_ORIGINAL_STREAM = httpx.stream


class SpendLimit(HTTPException):
    code = 402


class GateError(HTTPException):
    def __init__(self, message, code):
        super().__init__(description=message)
        self.code = code


def money(value):
    if isinstance(value, bool) or not isinstance(value, (int, float, str)):
        raise ValueError
    number = float(value)
    if not math.isfinite(number) or number < 0:
        raise ValueError
    return number


def parse_pricing(pricing):
    if not isinstance(pricing, dict):
        raise ValueError
    def field(obj, name):
        return None if obj.get(name) is None else money(obj[name])
    prompt, completion = field(pricing, "prompt"), field(pricing, "completion")
    if prompt is None or completion is None:
        raise ValueError
    read, write = field(pricing, "input_cache_read"), field(pricing, "input_cache_write")
    request = field(pricing, "request") or 0.0
    base = (prompt, completion, read if read is not None else prompt,
            write if write is not None else prompt, request)
    tiers = []
    overrides = pricing.get("overrides")
    if overrides is not None:
        if not isinstance(overrides, list):
            raise ValueError
        for item in overrides:
            if not isinstance(item, dict):
                raise ValueError
            minimum = field(item, "min_prompt_tokens")
            if minimum is None:
                raise ValueError
            p = field(item, "prompt")
            c = field(item, "completion")
            r = field(item, "input_cache_read")
            w = field(item, "input_cache_write")
            q = field(item, "request")
            p = prompt if p is None else p
            c = completion if c is None else c
            r = (read if read is not None else p) if r is None else r
            w = (write if write is not None else p) if w is None else w
            q = request if q is None else q
            tiers.append((minimum, (p, c, r, w, q)))
    return {"base": base, "tiers": tiers}


def parse_catalog(raw):
    data = json.loads(raw)
    entries = data.get("data") if isinstance(data, dict) else None
    if not isinstance(entries, list) or not entries:
        raise ValueError
    models = {}
    for entry in entries:
        if not isinstance(entry, dict):
            continue
        ident = entry.get("id")
        if not isinstance(ident, str) or not ident:
            continue
        try:
            models[ident] = parse_pricing(entry.get("pricing"))
        except (ValueError, OverflowError, TypeError):
            continue
    if not models:
        raise ValueError
    return models


def quote(price, input_tokens, output_tokens):
    applicable = [tier for tier in price["tiers"] if tier[0] <= input_tokens]
    rates = max(applicable, key=lambda tier: (tier[0], tier[1]))[1] if applicable else price["base"]
    prompt, completion, read, write, request = rates
    total = input_tokens * max(prompt, read, write) + output_tokens * completion + request
    if not math.isfinite(total) or total < 0:
        raise ValueError
    return total, dict(prompt=prompt, completion=completion, read=read, write=write, request=request)


def openrouter_cost(usage, chunks, rates):
    def reported(value):
        try:
            return money(value)
        except (ValueError, TypeError, OverflowError):
            return None
    byok = usage.get("is_byok") is True or any(c.get("is_byok") is True for c in chunks)
    cost = reported(usage.get("cost"))
    if byok:
        details = usage.get("cost_details")
        upstream = reported(details.get("upstream_inference_cost")) if isinstance(details, dict) else None
        if cost is None or upstream is None:
            return None
        total = cost + upstream
    elif cost is not None:
        total = cost
    else:
        prompt, completion = usage.get("prompt_tokens"), usage.get("completion_tokens")
        if not all(type(n) is int and n >= 0 for n in (prompt, completion)):
            return None
        details = usage.get("prompt_tokens_details")
        if details is None:
            details = {}
        if not isinstance(details, dict):
            return None
        hits, writes = details.get("cached_tokens", 0), details.get("cache_write_tokens", 0)
        if not all(type(n) is int and n >= 0 for n in (hits, writes)) or hits + writes > prompt:
            return None
        total = ((prompt - hits - writes) * rates["prompt"] + hits * rates["read"]
                 + writes * rates["write"] + completion * rates["completion"] + rates["request"])
    if not math.isfinite(total) or total < 0:
        return None
    return total


def catalog_bytes(timeout):
    headers = {"Accept": "application/json", "Accept-Encoding": "identity"}
    if httpx.get is not _ORIGINAL_GET:
        try:
            response = httpx.get(CATALOG_URL, headers=headers, timeout=timeout, trust_env=False)
        except TypeError:
            try:
                response = httpx.get(CATALOG_URL, headers=headers)
            except TypeError:
                response = httpx.get(CATALOG_URL)
        if not response.is_success:
            raise ValueError
        raw = response.content
        if len(raw) > MAX_BODY:
            raise ValueError
        return raw
    with httpx.stream("GET", CATALOG_URL, headers=headers, timeout=timeout, trust_env=False) as response:
        if not response.is_success:
            raise ValueError
        raw = bytearray()
        for chunk in response.iter_bytes():
            if len(raw) + len(chunk) > MAX_BODY:
                raise ValueError
            raw.extend(chunk)
        return bytes(raw)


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


def create_gate(db, config):
    app = Flask(__name__, static_folder=None)
    app.config["MAX_CONTENT_LENGTH"] = MAX_BODY
    key = config.get("TF_MODEL_KEY", "")
    base = config.get("TF_MODEL_UPSTREAM", "").rstrip("/")
    openrouter = base == OPENROUTER
    ceiling = int(config.get("TF_MODEL_MAX_TOKENS", 16384))
    if openrouter:
        prices = (0.0, 0.0, 0.0)
    else:
        prices = tuple(
            float(config.get(f"TF_PRICE_{name}_PER_M", default))
            for name, default in (("INPUT", 1), ("CACHED_INPUT", 0.1), ("OUTPUT", 2))
        )
        if not all(math.isfinite(p) and p >= 0 for p in prices):
            raise ValueError("Invalid model pricing or token ceiling")
    if ceiling <= 0:
        raise ValueError("Invalid model pricing or token ceiling")
    catalog = {"models": None, "at": None, "retry": 0.0}

    def price_for(model):
        now = time.time()
        stale = (catalog["models"] is None or now < catalog["at"]
                 or now - catalog["at"] >= CACHE_TTL)
        missing = not stale and model not in catalog["models"]
        if stale or missing:
            if now < catalog["retry"]:
                raise GateError("OpenRouter pricing is unavailable; retry later.", 503)
            try:
                models = parse_catalog(catalog_bytes(10))
            except Exception:
                catalog["retry"] = now + RETRY_AFTER
                raise GateError("OpenRouter pricing lookup failed; check the model ID or retry.", 503)
            catalog.update(models=models, at=now, retry=0.0)
            if model not in models:
                catalog["retry"] = now + RETRY_AFTER
                raise GateError("OpenRouter model is missing from the pricing catalog; check the model ID or retry.", 400)
        return catalog["models"][model]

    @app.errorhandler(SpendLimit)
    def budget_blocked(exc):
        write(""", task=jsonb_set(task,'{budget_blocked}','true')""")
        return {"error": "Spending limit reached."}, 402

    @app.errorhandler(GateError)
    def gate_error(exc):
        text = str(exc.description)
        for secret in getattr(g, "secrets", ()):
            text = text.replace(secret, "[redacted]")
        return {"error": text}, exc.code

    @app.errorhandler(Exception)
    def error(exc):
        return {"error": "Request rejected"}, exc.code if isinstance(exc, HTTPException) else 500

    @app.before_request
    def authorize():
        scheme, _, token = request.headers.get("Authorization", "").partition(" ")
        if scheme.lower() != "bearer" or not token or len(token) > 512:
            abort(401)
        g.digest = hashlib.sha256(token.encode()).hexdigest()
        g.secrets = sorted(filter(None, (key, token)), key=len, reverse=True)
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
        if not key or not base:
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
        payload.update(max_tokens=tokens, thinking={"type": "disabled"})
        if openrouter:
            if data.get("modalities") not in (None, ["text"]):
                raise GateError("Requested modalities cannot be priced conservatively.", 400)
            if any(data.get(name) for name in ("plugins", "transforms", "web_search_options", "models", "route")):
                raise GateError("Requested feature cannot be priced conservatively.", 400)
            tools = data.get("tools")
            if tools is not None and (not isinstance(tools, list) or not all(
                    isinstance(tool, dict) and tool.get("type") == "function" for tool in tools)):
                raise GateError("Requested tool feature cannot be priced conservatively.", 400)
            response_format = data.get("response_format")
            if response_format is not None and (
                    not isinstance(response_format, dict)
                    or response_format.get("type") not in (None, "text", "json_object", "json_schema")):
                raise GateError("Requested response feature cannot be priced conservatively.", 400)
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
        if openrouter:
            try:
                reserve, rates = quote(price_for(model), len(encoded) + 16, tokens)
            except (ValueError, OverflowError, TypeError):
                raise GateError("OpenRouter pricing is invalid for the requested model.", 503)
        else:
            inp, cached, out = prices
            reserve = ((len(encoded) + 16) * max(inp, cached) + tokens * out) / 1e6
            rates = None
        write(", task=task-'budget_blocked', reserved=coalesce(reserved,0)+%s", (reserve,),
              "AND coalesce(spent,0)+coalesce(reserved,0)+%s<=%s", (reserve, cap), 402)
        settled = None
        try:
            raw = upstream(base, key, encoded, g.job["deadline"])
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
            usage = next((c["usage"] for c in reversed(chunks) if isinstance(c.get("usage"), dict)), {})
            if openrouter:
                settled = openrouter_cost(usage, chunks, rates)
            else:
                prompt, completion = usage.get("prompt_tokens"), usage.get("completion_tokens")
                hits = (usage.get("prompt_tokens_details") or {}).get("cached_tokens", 0)
                if all(type(n) is int and n >= 0 for n in (prompt, completion, hits)) and hits <= prompt:
                    settled = ((prompt - hits) * inp + hits * cached + completion * out) / 1e6
        except (httpx.HTTPError, ValueError, RecursionError, AttributeError, OverflowError):
            abort(502)
        if settled is not None:
            write(", reserved=greatest(0,coalesce(reserved,0)-%s), spent=coalesce(spent,0)+%s",
                  (reserve, settled))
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
