import base64
import hashlib
import json
import time
from concurrent.futures import ThreadPoolExecutor
from contextlib import nullcontext
from threading import Event, Lock, Thread

import httpx
import pytest
from psycopg.rows import dict_row
from psycopg.types.json import Jsonb
from psycopg_pool import ConnectionPool

from factory.gate import create_gate
from factory.store import Store

GRANT = "temporary-worker-grant"
KEY = "private-provider-key"
CHAT = "/v1/chat/completions"
PROMPT = {"model": "plan", "messages": [{"role": "user", "content": GRANT}]}
REPORT = {"status": "pr", "summary": GRANT, "files": {"a": "YQ=="}, "tested": ["ok"]}
OPENROUTER = "https://openrouter.ai/api/v1"
CATALOG_URL = OPENROUTER + "/models"
CATALOG = {
    "data": [
        {
            "id": "openai/gpt-6.2-sol",
            "pricing": {
                "prompt": "0.000002",
                "completion": "0.00001",
                "input_cache_read": "0.0000001",
                "input_cache_write": "0.0000025",
                "overrides": [{
                    "min_prompt_tokens": 272000,
                    "prompt": "0.000004",
                    "completion": "0.000015",
                    "input_cache_read": "0.0000002",
                    "input_cache_write": "0.000005",
                }],
            },
        },
        {
            "id": "deepseek/deepseek-v4.1-flash-1214",
            "pricing": {
                "prompt": "0.00000002",
                "completion": "0.0000001",
                "input_cache_read": "0.000000018",
            },
        },
    ]
}


class FakeResponse:
    def __init__(self, status=200, body=b"", chunks=None, fault=None):
        self.status_code = status
        self.is_success = 200 <= status < 300
        self._chunks = list(chunks) if chunks is not None else [body]
        self._fault = fault

    def iter_bytes(self):
        yield from self._chunks
        if self._fault is not None:
            raise self._fault


def json_response(payload, status=200):
    return FakeResponse(status, json.dumps(payload).encode())


def sse_response(*payloads):
    raw = b"".join(
        b"data: " + (item if isinstance(item, bytes) else json.dumps(item).encode()) + b"\n\n"
        for item in payloads
    )
    return FakeResponse(200, raw + b"data: [DONE]\n\n")


def install_transport(monkeypatch, catalog, upstream):
    calls = []

    def stream(method, url, **kwargs):
        entry = {"method": method, "url": url, "kwargs": kwargs}
        calls.append(entry)
        if method == "GET":
            assert url == CATALOG_URL
            reply = catalog(entry) if callable(catalog) else catalog
        else:
            assert method == "POST" and url == OPENROUTER + "/chat/completions"
            reply = upstream(entry) if callable(upstream) else upstream
        return nullcontext(reply)

    monkeypatch.setattr(httpx, "stream", stream)
    return calls


def task_for(*models, cap=10.0):
    return {"default_model": models[0], "steps": [{"model": model} for model in models[1:]],
            "spend_limit_usd": cap}


def install_job(pool, task, spent=0.0, reserved=0.0):
    with pool.connection() as c:
        c.execute("TRUNCATE jobs,logs")
        c.execute(
            "INSERT INTO jobs(ticket,grant_hash,deadline,task,source,spent,reserved) VALUES(7,%s,%s,%s,%s,%s,%s)",
            (hashlib.sha256(GRANT.encode()).hexdigest(), int(time.time()) + 300, Jsonb(task), b"archive",
             spent, reserved),
        )


def make_client(app, grant=GRANT):
    client = app.test_client()
    client.environ_base["HTTP_AUTHORIZATION"] = "Bearer " + grant
    return client


def gate_app(pool, config=None, key=KEY, upstream=OPENROUTER):
    return create_gate(pool, {"TF_MODEL_KEY": key, "TF_MODEL_UPSTREAM": upstream, **(config or {})})


def openrouter_client(pool, task, *, spent=0.0, reserved=0.0, config=None):
    install_job(pool, task, spent, reserved)
    return make_client(gate_app(pool, config))


@pytest.fixture(scope="module")
def pool(tmp_path_factory):
    pgserver = pytest.importorskip("pgserver")
    with (
        pgserver.get_server(tmp_path_factory.mktemp("gate"), cleanup_mode="delete") as pg,
        ConnectionPool(pg.get_uri(), kwargs={"row_factory": dict_row}) as pool,
    ):
        Store(pool)
        yield pool


@pytest.fixture
def gate(pool):
    task = {"default_model": "cpa/plan", "steps": [{"model": "code"}], "spend_limit_usd": 0.05}
    with pool.connection() as c:
        c.execute("TRUNCATE jobs,logs")
        c.execute(
            "INSERT INTO jobs(ticket,grant_hash,deadline,task,source) VALUES(7,%s,%s,%s,%s)",
            (hashlib.sha256(GRANT.encode()).hexdigest(), int(time.time()) + 300, Jsonb(task), b"archive"),
        )
    app = create_gate(pool, {"TF_MODEL_KEY": KEY, "TF_MODEL_UPSTREAM": "https://mock.invalid/v1/"})
    client = app.test_client()
    client.environ_base["HTTP_AUTHORIZATION"] = "Bearer " + GRANT
    return client


def test_boundary(gate, pool):
    assert gate.application.test_client().get("/task").status_code == 401
    assert gate.get("/source", headers={"Authorization": "Bearer wrong"}).status_code == 401
    assert gate.get("/source").data == b"archive"
    assert gate.get("/task").json["checkpoint"] is None
    step = {"index": 2, "summary": "done", "files": {"a": None}}
    assert gate.post("/checkpoint", json=step).status_code == 200
    for index, code in [(1, 409), (2, 409), (True, 400), (-1, 400)]:
        assert gate.post("/checkpoint", json=dict(step, index=index)).status_code == code
    assert gate.get("/task").json["checkpoint"] == step
    assert gate.post("/log", json={"text": GRANT + KEY, "kind": "test"}).status_code == 200
    encoded = base64.b64encode(GRANT.encode()).decode()
    assert gate.post("/result", json=dict(REPORT, files={"a": encoded})).status_code == 400
    assert gate.post("/result", json=dict(REPORT, status="stopped")).status_code == 400
    assert gate.post("/result", json=REPORT).status_code == 200
    assert gate.post("/result", json=REPORT).status_code == 401
    assert gate.get("/task").status_code == 401
    with pool.connection() as c:
        row = c.execute("SELECT * FROM jobs JOIN logs ON run=id AND logs.ticket=jobs.ticket").fetchone()
        assert row["ticket"] == 7 and row["body"] == "[redacted]" * 2
        assert row["result"]["summary"] == "[redacted]"


def test_revoked_while_waiting(gate, pool, monkeypatch):
    import factory.gate as module

    original = module.body

    def expire():
        with pool.connection() as c:
            c.execute("UPDATE jobs SET deadline=0")
        return original()

    monkeypatch.setattr(module, "body", expire)
    assert gate.post("/log", json={"text": "late"}).status_code == 401
    assert gate.get("/source").status_code == 401
    with pool.connection() as c:
        assert not c.execute("SELECT * FROM logs").fetchall()


def test_model(gate, pool, monkeypatch):
    def respond(method, url, **kwargs):
        assert method == "POST" and url == "https://mock.invalid/v1/chat/completions"
        assert kwargs["headers"]["Authorization"] == "Bearer " + KEY
        assert GRANT.encode() not in kwargs["content"]
        payload = json.loads(kwargs["content"])
        assert payload["max_tokens"] == 16384 and "usage" not in payload
        with ThreadPoolExecutor(1) as executor:
            assert executor.submit(gate.post, CHAT, json=PROMPT).result().status_code == 402
        return httpx.Response(
            200, json={"choices": [KEY], "usage": {"prompt_tokens": 20, "completion_tokens": 2}}
        )

    monkeypatch.setattr(httpx, "stream", lambda *a, **kw: nullcontext(respond(*a, **kw)))
    assert gate.post(CHAT, json=dict(PROMPT, model="other")).status_code == 403
    assert gate.post(CHAT, json=dict(PROMPT, n=2)).status_code == 400
    assert gate.post(CHAT, json=dict(PROMPT, max_tokens=99999)).json["choices"] == ["[redacted]"]
    with pool.connection() as c:
        assert c.execute("SELECT spent FROM jobs").fetchone()["spent"] == pytest.approx(0.000024)


def test_model_preserves_openrouter_ids_and_strips_reserved_gateway_prefix(gate, pool, monkeypatch):
    task = {
        "default_model": "openai/gpt-4.1",
        "steps": [{"model": "anthropic/claude-3.5-sonnet"}, {"model": "cpa/legacy-plan"}],
        "spend_limit_usd": 10,
    }
    with pool.connection() as c:
        c.execute("UPDATE jobs SET task=%s, spent=0 WHERE ticket=7", (Jsonb(task),))
    seen = []

    def respond(method, url, **kwargs):
        seen.append(json.loads(kwargs["content"])["model"])
        return httpx.Response(200, json={"choices": [], "usage": {"prompt_tokens": 1, "completion_tokens": 1}})

    monkeypatch.setattr(httpx, "stream", lambda *a, **kw: nullcontext(respond(*a, **kw)))
    for rejected in ("gpt-4.1", "claude-3.5-sonnet", "cpa/legacy-plan", "cpa/openai/gpt-4.1"):
        assert gate.post(CHAT, json=dict(PROMPT, model=rejected)).status_code == 403
    for accepted in ("openai/gpt-4.1", "anthropic/claude-3.5-sonnet", "legacy-plan"):
        assert gate.post(CHAT, json=dict(PROMPT, model=accepted)).status_code == 200
    assert seen == ["openai/gpt-4.1", "anthropic/claude-3.5-sonnet", "legacy-plan"]


def test_upstream_failure(gate, monkeypatch):
    monkeypatch.setattr(httpx, "stream", lambda *a, **kw: nullcontext(httpx.Response(503, text=KEY)))
    reply = gate.post(CHAT, json=PROMPT)
    assert reply.status_code == 502 and KEY.encode() not in reply.data
    assert gate.post(CHAT, json=PROMPT).status_code == 402


def test_stream(gate, monkeypatch):
    chunk = json.dumps({"choices": [{"delta": {"content": KEY}}]})
    response = httpx.Response(200, text=f"data: {chunk}\n\ndata: [DONE]\n\n")
    monkeypatch.setattr(httpx, "stream", lambda *a, **kw: nullcontext(response))
    reply = gate.post(CHAT, json=dict(PROMPT, model="code", stream=True))
    assert reply.mimetype == "text/event-stream" and KEY.encode() not in reply.data
    assert b"[redacted]" in reply.data and reply.data.endswith(b"[DONE]\n\n")


def test_limits(gate, monkeypatch):
    monkeypatch.setattr(httpx, "stream", lambda *a, **kw: pytest.fail("unexpected upstream request"))
    media = [{"role": "user", "content": [{"type": "image_url"}]}]
    assert gate.post(CHAT, json=dict(PROMPT, messages=media)).status_code == 400
    assert gate.post(CHAT, json=dict(PROMPT, model="other/plan")).status_code == 403
    assert gate.post("/log", json={"text": "x" * 65537}).status_code == 400
    assert gate.post("/log", json={"text": "x" * (4 * 1024 * 1024)}).status_code == 413


def test_openrouter_step_prices_allow_cheap_step_under_cap(pool, monkeypatch):
    task = task_for("openai/gpt-6.2-sol", "deepseek/deepseek-v4.1-flash-1214", cap=0.05)

    def upstream(entry):
        return json_response({"choices": [], "usage": {"cost": 0.0002}})

    calls = install_transport(monkeypatch, json_response(CATALOG), upstream)
    client = openrouter_client(pool, task)
    expensive = dict(PROMPT, model="openai/gpt-6.2-sol", max_tokens=6000)
    assert client.post(CHAT, json=expensive).status_code == 402
    assert not any(call["method"] == "POST" for call in calls)
    with pool.connection() as c:
        row = c.execute("SELECT task->>'budget_blocked' AS blocked, spent, reserved FROM jobs").fetchone()
        assert row["blocked"] == "true" and row["spent"] == 0 and row["reserved"] == 0

    cheap = dict(PROMPT, model="deepseek/deepseek-v4.1-flash-1214", max_tokens=6000)
    assert client.post(CHAT, json=cheap).status_code == 200
    posts = [call for call in calls if call["method"] == "POST"]
    assert len(posts) == 1
    payload = json.loads(posts[0]["kwargs"]["content"])
    assert payload["model"] == "deepseek/deepseek-v4.1-flash-1214"
    assert payload["max_tokens"] == 6000 and payload["usage"] == {"include": True}
    assert sum(call["method"] == "GET" for call in calls) == 1
    with pool.connection() as c:
        row = c.execute("SELECT task->>'budget_blocked' AS blocked, spent, reserved FROM jobs").fetchone()
        assert row["blocked"] is None
        assert row["spent"] == pytest.approx(0.0002) and row["reserved"] == pytest.approx(0)


def test_openrouter_catalog_cache_expiry_refresh_and_failure_cooldown(pool, monkeypatch):
    clock = [100.0]
    monkeypatch.setattr(time, "monotonic", lambda: clock[0])
    state = {"fail": False, "version": 1}

    def catalog(entry):
        if state["fail"]:
            return FakeResponse(200, fault=httpx.ReadTimeout(KEY + GRANT))
        models = dict(CATALOG)
        if state["version"] == 2:
            models["data"] = [*CATALOG["data"], {
                "id": "new/model", "pricing": {"prompt": "0.000001", "completion": "0.000002"},
            }]
        return json_response(models)

    calls = install_transport(
        monkeypatch, catalog,
        lambda entry: json_response({"choices": [], "usage": {"cost": 0}}),
    )
    client = openrouter_client(pool, task_for("openai/gpt-6.2-sol", "new/model", cap=1))
    body = dict(PROMPT, model="openai/gpt-6.2-sol", max_tokens=10)
    gets = lambda: sum(call["method"] == "GET" for call in calls)
    posts = lambda: sum(call["method"] == "POST" for call in calls)

    assert client.post(CHAT, json=body).status_code == 200
    assert gets() == 1 and posts() == 1
    clock[0] += 3599
    assert client.post(CHAT, json=body).status_code == 200
    assert gets() == 1 and posts() == 2
    clock[0] += 1
    state["fail"] = True
    reply = client.post(CHAT, json=body)
    assert reply.status_code == 503 and b"pricing lookup failed" in reply.data
    assert KEY.encode() not in reply.data and GRANT.encode() not in reply.data
    assert gets() == 2 and posts() == 2
    clock[0] += 59
    assert client.post(CHAT, json=body).status_code == 503
    assert gets() == 2 and posts() == 2
    clock[0] += 1
    state.update(fail=False, version=2)
    assert client.post(CHAT, json=body).status_code == 200
    assert gets() == 3 and posts() == 3
    assert client.post(CHAT, json=dict(PROMPT, model="new/model", max_tokens=10)).status_code == 200
    assert gets() == 3 and posts() == 4


def test_openrouter_missing_model_refreshes_and_caches_miss(pool, monkeypatch):
    clock = [0.0]
    monkeypatch.setattr(time, "monotonic", lambda: clock[0])
    added = {"id": "new/model", "pricing": {"prompt": "0.000001", "completion": "0.000002"}}
    catalogs = [CATALOG, {"data": [*CATALOG["data"], added]},
                {"data": [*CATALOG["data"], added, {"id": "noprice/model"}]}]
    index = [0]

    calls = install_transport(
        monkeypatch, lambda entry: json_response(catalogs[index[0]]),
        lambda entry: json_response({"choices": [], "usage": {"cost": 0}}),
    )
    task = task_for("openai/gpt-6.2-sol", "new/model", "noprice/model", "missing/model", cap=1)
    client = openrouter_client(pool, task)
    body = lambda model: dict(PROMPT, model=model, max_tokens=10)
    gets = lambda: sum(call["method"] == "GET" for call in calls)
    posts = lambda: sum(call["method"] == "POST" for call in calls)

    assert client.post(CHAT, json=body("openai/gpt-6.2-sol")).status_code == 200
    assert gets() == 1 and posts() == 1
    index[0] = 1
    assert client.post(CHAT, json=body("new/model")).status_code == 200
    assert gets() == 2 and posts() == 2
    index[0] = 2
    reply = client.post(CHAT, json=body("noprice/model"))
    assert reply.status_code == 400 and b"missing from the pricing catalog" in reply.data
    assert gets() == 3 and posts() == 2
    assert client.post(CHAT, json=body("noprice/model")).status_code == 400
    assert gets() == 3 and posts() == 2
    assert client.post(CHAT, json=body("missing/model")).status_code == 400
    assert gets() == 3 and posts() == 2
    clock[0] += 60
    assert client.post(CHAT, json=body("missing/model")).status_code == 400
    assert gets() == 4 and posts() == 2
    assert client.post(CHAT, json=body("missing/model")).status_code == 400
    assert gets() == 4 and posts() == 2


VALID_MODEL = {"id": "deepseek/deepseek-v4.1-flash-1214",
               "pricing": {"prompt": "0.00000002", "completion": "0.0000001"}}
@pytest.mark.parametrize("catalog,status", [
    (FakeResponse(200, b"{bad " + KEY.encode() + GRANT.encode()), 503),
    (FakeResponse(500, KEY.encode() + GRANT.encode()), 503),
    (json_response({"data": []}), 503),
    (json_response({"data": [{"id": "openai/gpt-6.2-sol", "pricing": {"prompt": "0.1"}}]}), 503),
    (json_response({"data": [VALID_MODEL, {"id": "openai/gpt-6.2-sol",
                                           "pricing": {"prompt": "0.1"}}]}), 400),
    (json_response({"data": [VALID_MODEL, {"id": "openai/gpt-6.2-sol",
                                           "pricing": {"prompt": "-1", "completion": "1"}}]}), 400),
    (json_response({"data": [VALID_MODEL, {"id": "openai/gpt-6.2-sol",
                                           "pricing": {"prompt": "nan", "completion": "1"}}]}), 400),
    (FakeResponse(200, fault=httpx.ReadTimeout(KEY + GRANT)), 503),
])
def test_openrouter_refuses_missing_or_invalid_prices(pool, monkeypatch, catalog, status):
    calls = install_transport(
        monkeypatch, catalog,
        lambda entry: json_response({"choices": [], "usage": {"cost": 0}}),
    )
    client = openrouter_client(pool, task_for("openai/gpt-6.2-sol"))
    reply = client.post(CHAT, json=dict(PROMPT, model="openai/gpt-6.2-sol", max_tokens=10))
    assert reply.status_code == status and b"OpenRouter" in reply.data
    assert KEY.encode() not in reply.data and GRANT.encode() not in reply.data
    assert [call["method"] for call in calls] == ["GET"]
    with pool.connection() as c:
        row = c.execute("SELECT spent, reserved FROM jobs").fetchone()
        assert row["spent"] == 0 and row["reserved"] == 0


@pytest.mark.parametrize("pricing,rates", [
    (
        {"prompt": "0.000001", "completion": "0.00001", "input_cache_read": "0.0000001",
         "input_cache_write": "0.000002", "request": "0.0001",
         "overrides": [{"min_prompt_tokens": 10, "prompt": "0.000004", "completion": "0.000015",
                        "input_cache_read": "0.0000002", "input_cache_write": "0.000005",
                        "request": "0.0003"}]},
        (0.000005, 0.000015, 0.0003),
    ),
    (
        {"prompt": "0.00001", "completion": "0.00002", "input_cache_read": "0.000003",
         "input_cache_write": "0.000004", "request": "0.0005",
         "overrides": [{"min_prompt_tokens": 10, "prompt": "0.000001", "completion": "0.000005",
                        "input_cache_read": "0.0000001", "input_cache_write": "0.000002",
                        "request": "0.0001"}]},
        (0.00001, 0.00002, 0.0005),
    ),
    (
        {"prompt": "0.000002", "completion": "0.00001", "input_cache_read": "0.0000001",
         "input_cache_write": "0.0000025", "request": "0.0002",
         "overrides": [{"min_prompt_tokens": 272000, "prompt": "0.000004", "completion": "0.000015",
                        "input_cache_read": "0.0000002", "input_cache_write": "0.000005",
                        "request": "0.0004"}]},
        (0.0000025, 0.00001, 0.0002),
    ),
    (
        {"prompt": "0.000002", "completion": "0.00001", "request": "0.0001",
         "overrides": [{"min_prompt_tokens": 10, "prompt": "0.000004",
                        "completion": "0.000015", "request": "0.0002"}]},
        (0.000004, 0.000015, 0.0002),
    ),
])
def test_openrouter_reservation_uses_worst_reachable_rates(pool, monkeypatch, pricing, rates):
    catalog = {"data": [{"id": "test/model", "pricing": pricing}]}
    calls = install_transport(
        monkeypatch, json_response(catalog),
        lambda entry: FakeResponse(503, (KEY + GRANT).encode()),
    )
    client = openrouter_client(pool, task_for("test/model", cap=10),
                               config={"TF_MODEL_MAX_TOKENS": "500"})
    reply = client.post(CHAT, json=dict(PROMPT, model="test/model", max_tokens=99999))
    assert reply.status_code == 502
    assert KEY.encode() not in reply.data and GRANT.encode() not in reply.data
    post = next(call for call in calls if call["method"] == "POST")
    payload = json.loads(post["kwargs"]["content"])
    assert payload["max_tokens"] == 500 and payload["usage"] == {"include": True}
    assert GRANT.encode() not in post["kwargs"]["content"]
    bound = len(post["kwargs"]["content"]) + 16
    expected = bound * rates[0] + 500 * rates[1] + rates[2]
    with pool.connection() as c:
        row = c.execute("SELECT spent, reserved FROM jobs").fetchone()
    assert row["spent"] == 0 and row["reserved"] == pytest.approx(expected)


@pytest.mark.parametrize("pricing,usage,expected", [
    (
        {"prompt": "0.000002", "completion": "0.00001", "input_cache_read": "0.0000001",
         "input_cache_write": "0.0000025", "request": "0.001",
         "overrides": [{"min_prompt_tokens": 1000, "prompt": "0.000004", "completion": "0.000015",
                        "input_cache_read": "0.0000002", "input_cache_write": "0.000005",
                        "request": "0.002"}]},
        {"prompt_tokens": 2000, "completion_tokens": 300,
         "prompt_tokens_details": {"cached_tokens": 500, "cache_write_tokens": 100}},
        (2000 - 500 - 100) * 0.000004 + 500 * 0.0000002 + 100 * 0.000005
        + 300 * 0.000015 + 0.002,
    ),
    (
        {"prompt": "0.00001", "completion": "0.00002", "input_cache_read": "0.000003",
         "input_cache_write": "0.000004", "request": "0.001",
         "overrides": [{"min_prompt_tokens": 10, "prompt": "0.000001", "completion": "0.000005",
                        "input_cache_read": "0.0000001", "input_cache_write": "0.000002",
                        "request": "0.0001"}]},
        {"prompt_tokens": 200, "completion_tokens": 30,
         "prompt_tokens_details": {"cached_tokens": 20, "cache_write_tokens": 10}},
        (200 - 20 - 10) * 0.000001 + 20 * 0.0000001 + 10 * 0.000002
        + 30 * 0.000005 + 0.0001,
    ),
    (
        {"prompt": "0.000002", "completion": "0.00001",
         "overrides": [{"min_prompt_tokens": 10, "prompt": "0.000004",
                        "completion": "0.000015"}]},
        {"prompt_tokens": 100, "completion_tokens": 20,
         "prompt_tokens_details": {"cached_tokens": 30, "cache_write_tokens": 10}},
        100 * 0.000004 + 20 * 0.000015,
    ),
])
def test_openrouter_missing_cost_uses_actual_usage_tier_and_cache_rates(
        pool, monkeypatch, pricing, usage, expected):
    catalog = {"data": [{"id": "test/model", "pricing": pricing}]}
    install_transport(
        monkeypatch, json_response(catalog),
        lambda entry: json_response({"choices": [], "usage": usage}),
    )
    client = openrouter_client(pool, task_for("test/model"))
    reply = client.post(CHAT, json=dict(PROMPT, model="test/model", max_tokens=10))
    assert reply.status_code == 200
    with pool.connection() as c:
        row = c.execute("SELECT spent, reserved FROM jobs").fetchone()
        assert row["spent"] == pytest.approx(expected)
        assert row["reserved"] == pytest.approx(0)


@pytest.mark.parametrize("stream", [False, True])
def test_openrouter_settlement_zero_cost_and_usage_options(pool, monkeypatch, stream):
    def upstream(entry):
        if stream:
            return sse_response({"choices": [{"delta": {"content": KEY + " " + GRANT}}]},
                                {"choices": [], "usage": {"cost": 0}})
        return json_response({"choices": [{"message": {"content": KEY + " " + GRANT}}],
                              "usage": {"cost": 0}})

    calls = install_transport(monkeypatch, json_response(CATALOG), upstream)
    client = openrouter_client(pool, task_for("deepseek/deepseek-v4.1-flash-1214", cap=1))
    body = dict(PROMPT, model="deepseek/deepseek-v4.1-flash-1214", max_tokens=10)
    if stream:
        body["stream"] = True
    reply = client.post(CHAT, json=body)
    assert reply.status_code == 200
    assert KEY.encode() not in reply.data and GRANT.encode() not in reply.data
    if stream:
        assert reply.mimetype == "text/event-stream" and reply.data.endswith(b"[DONE]\n\n")
    else:
        assert reply.json["choices"][0]["message"]["content"] == "[redacted] [redacted]"
    get, post = calls
    assert get["method"] == "GET" and get["url"] == CATALOG_URL
    assert set(get["kwargs"]["headers"]) == {"Accept", "Accept-Encoding"}
    assert KEY.encode() not in json.dumps(get["kwargs"]).encode()
    assert GRANT.encode() not in json.dumps(get["kwargs"]).encode()
    assert post["method"] == "POST"
    assert post["kwargs"]["headers"]["Authorization"] == "Bearer " + KEY
    assert GRANT.encode() not in post["kwargs"]["content"]
    payload = json.loads(post["kwargs"]["content"])
    assert payload["usage"] == {"include": True}
    if stream:
        assert payload["stream"] is True and payload["stream_options"] == {"include_usage": True}
    else:
        assert "stream" not in payload and "stream_options" not in payload
    with pool.connection() as c:
        row = c.execute("SELECT spent, reserved FROM jobs").fetchone()
        assert row["spent"] == 0 and row["reserved"] == pytest.approx(0)


def test_openrouter_reported_cost_and_missing_cost_fallback(pool, monkeypatch):
    responses = iter([
        json_response({"choices": [], "usage": {"cost": 0.00042}}),
        sse_response({"choices": [{"delta": {"content": "ok"}}]}, {
            "choices": [], "usage": {
                "prompt_tokens": 1000, "completion_tokens": 100,
                "prompt_tokens_details": {"cached_tokens": 200, "cache_write_tokens": 100},
            },
        }),
        json_response({"choices": [], "usage": {"prompt_tokens": -1, "completion_tokens": 1}}),
    ])
    calls = install_transport(monkeypatch, json_response(CATALOG), lambda entry: next(responses))
    client = openrouter_client(pool, task_for("deepseek/deepseek-v4.1-flash-1214", cap=1))
    body = dict(PROMPT, model="deepseek/deepseek-v4.1-flash-1214", max_tokens=10)
    assert client.post(CHAT, json=body).status_code == 200
    expected = (1000 - 200 - 100) * 0.00000002 + 200 * 0.000000018 + 100 * 0.00000002 + 100 * 0.0000001
    with pool.connection() as c:
        row = c.execute("SELECT spent, reserved FROM jobs").fetchone()
        assert row["spent"] == pytest.approx(0.00042) and row["reserved"] == pytest.approx(0)
    assert client.post(CHAT, json=dict(body, stream=True)).status_code == 200
    with pool.connection() as c:
        row = c.execute("SELECT spent, reserved FROM jobs").fetchone()
        assert row["spent"] == pytest.approx(0.00042 + expected)
        assert row["reserved"] == pytest.approx(0)
    assert client.post(CHAT, json=body).status_code == 200
    with pool.connection() as c:
        row = c.execute("SELECT spent, reserved FROM jobs").fetchone()
        assert row["spent"] == pytest.approx(0.00042 + expected)
        assert row["reserved"] > 0
    assert sum(call["method"] == "GET" for call in calls) == 1


def test_openrouter_byok_adds_upstream_cost_and_retains_without_it(pool, monkeypatch):
    responses = iter([
        json_response({"choices": [], "usage": {
            "is_byok": True, "cost": 0.001, "prompt_tokens": 50, "completion_tokens": 5,
        }}),
        sse_response(
            {"choices": [{"delta": {"content": "ok"}}], "is_byok": True},
            {"choices": [], "usage": {
                "cost": 0.001, "cost_details": {"upstream_inference_cost": 0.0005},
            }},
        ),
    ])
    install_transport(monkeypatch, json_response(CATALOG), lambda entry: next(responses))
    client = openrouter_client(pool, task_for("deepseek/deepseek-v4.1-flash-1214", cap=1))
    body = dict(PROMPT, model="deepseek/deepseek-v4.1-flash-1214", max_tokens=10)
    assert client.post(CHAT, json=body).status_code == 200
    with pool.connection() as c:
        row = c.execute("SELECT spent, reserved FROM jobs").fetchone()
        assert row["spent"] == 0 and row["reserved"] > 0
        held = row["reserved"]
    assert client.post(CHAT, json=dict(body, stream=True)).status_code == 200
    with pool.connection() as c:
        row = c.execute("SELECT spent, reserved FROM jobs").fetchone()
        assert row["spent"] == pytest.approx(0.0015)
        assert row["reserved"] == pytest.approx(held)


def test_openrouter_records_actual_overrun_and_blocks_next_call(pool, monkeypatch):
    calls = install_transport(
        monkeypatch, json_response(CATALOG),
        lambda entry: json_response({"choices": [], "usage": {"cost": 0.5}}),
    )
    client = openrouter_client(pool, task_for("deepseek/deepseek-v4.1-flash-1214", cap=0.001))
    body = dict(PROMPT, model="deepseek/deepseek-v4.1-flash-1214", max_tokens=10)
    assert client.post(CHAT, json=body).status_code == 200
    with pool.connection() as c:
        row = c.execute("SELECT spent, reserved FROM jobs").fetchone()
        assert row["spent"] == pytest.approx(0.5) and row["reserved"] == pytest.approx(0)
    assert client.post(CHAT, json=body).status_code == 402
    assert sum(call["method"] == "POST" for call in calls) == 1


@pytest.mark.parametrize("upstream,status", [
    (lambda entry: FakeResponse(429, (KEY + GRANT).encode()), 429),
    (lambda entry: FakeResponse(503, (KEY + GRANT).encode()), 502),
    (lambda entry: json_response({"error": KEY + GRANT}), 502),
    (lambda entry: FakeResponse(200, fault=httpx.ReadTimeout(KEY + GRANT)), 502),
    (lambda entry: FakeResponse(200, b"data: not-json\n\n"), 502),
])
def test_openrouter_ambiguous_failures_retain_reservation(pool, monkeypatch, upstream, status):
    install_transport(monkeypatch, json_response(CATALOG), upstream)
    client = openrouter_client(pool, task_for("deepseek/deepseek-v4.1-flash-1214", cap=1))
    reply = client.post(CHAT, json=dict(PROMPT, model="deepseek/deepseek-v4.1-flash-1214", max_tokens=10))
    assert reply.status_code == status
    assert KEY.encode() not in reply.data and GRANT.encode() not in reply.data
    with pool.connection() as c:
        row = c.execute("SELECT spent, reserved FROM jobs").fetchone()
        assert row["spent"] == 0 and row["reserved"] > 0


@pytest.mark.parametrize("fields", [
    {"modalities": ["image"]},
    {"plugins": [{"id": "x"}]},
    {"transforms": ["middle-out"]},
    {"web_search_options": {"search_context_size": "high"}},
    {"models": ["other/model"]},
    {"route": "fallback"},
    {"tools": [{"type": "web_search"}]},
    {"response_format": {"type": "image"}},
])
def test_openrouter_refuses_unpriceable_features_before_lookup(pool, monkeypatch, fields):
    calls = install_transport(
        monkeypatch, json_response(CATALOG),
        lambda entry: json_response({"choices": [], "usage": {"cost": 0}}),
    )
    client = openrouter_client(pool, task_for("deepseek/deepseek-v4.1-flash-1214", cap=1))
    body = dict(PROMPT, model="deepseek/deepseek-v4.1-flash-1214", max_tokens=10, **fields)
    reply = client.post(CHAT, json=body)
    assert reply.status_code == 400 and b"priced conservatively" in reply.data
    assert calls == []
    assert KEY.encode() not in reply.data and GRANT.encode() not in reply.data
    with pool.connection() as c:
        row = c.execute("SELECT spent, reserved FROM jobs").fetchone()
        assert row["spent"] == 0 and row["reserved"] == 0


def test_outstanding_reservation_counts_against_cap_after_settlement_and_failure(pool, monkeypatch):
    pricing = {"prompt": "0", "completion": "0", "request": "0.003"}
    catalog = {"data": [{"id": "fee/call", "pricing": pricing}]}
    entered, release = [Event(), Event()], [Event(), Event()]
    order, lock = [], Lock()

    def upstream(entry):
        with lock:
            number = len(order)
            order.append(number)
        entered[number].set()
        assert release[number].wait(5)
        if number == 0:
            return json_response({"choices": [], "usage": {"cost": 0.0001}})
        return FakeResponse(200, fault=httpx.ReadTimeout(KEY + GRANT))

    calls = install_transport(monkeypatch, json_response(catalog), upstream)
    task = task_for("fee/call", cap=0.19005)
    install_job(pool, task, spent=0.184, reserved=0)
    app = gate_app(pool)
    results = [None, None]
    body = {"model": "fee/call", "messages": [{"role": "user", "content": "paid"}], "max_tokens": 10}

    def call(index):
        results[index] = make_client(app).post(CHAT, json=body)

    first = Thread(target=call, args=(0,))
    first.start()
    assert entered[0].wait(5)
    with pool.connection() as c:
        row = c.execute("SELECT spent, reserved FROM jobs").fetchone()
        assert row["spent"] == pytest.approx(0.184) and row["reserved"] == pytest.approx(0.003)
    second = Thread(target=call, args=(1,))
    second.start()
    assert entered[1].wait(5)
    with pool.connection() as c:
        row = c.execute("SELECT spent, reserved FROM jobs").fetchone()
        assert row["spent"] == pytest.approx(0.184) and row["reserved"] == pytest.approx(0.006)
    release[0].set()
    first.join(5)
    assert not first.is_alive() and results[0].status_code == 200
    with pool.connection() as c:
        row = c.execute("SELECT spent, reserved FROM jobs").fetchone()
        assert row["spent"] == pytest.approx(0.1841) and row["reserved"] == pytest.approx(0.003)
    release[1].set()
    second.join(5)
    assert not second.is_alive() and results[1].status_code == 502
    assert KEY.encode() not in results[1].data and GRANT.encode() not in results[1].data
    with pool.connection() as c:
        row = c.execute("SELECT spent, reserved FROM jobs").fetchone()
        assert row["spent"] == pytest.approx(0.1841) and row["reserved"] == pytest.approx(0.003)
    blocked = make_client(app).post(CHAT, json=body)
    assert blocked.status_code == 402 and len(order) == 2
    assert sum(call["method"] == "POST" for call in calls) == 2
    with pool.connection() as c:
        row = c.execute("SELECT spent, reserved, task->>'budget_blocked' AS blocked FROM jobs").fetchone()
        assert row["spent"] == pytest.approx(0.1841) and row["reserved"] == pytest.approx(0.003)
        assert row["blocked"] == "true"


def test_openrouter_coalesces_simultaneous_catalog_refreshes(pool, monkeypatch):
    clock = [50.0]
    monkeypatch.setattr(time, "monotonic", lambda: clock[0])
    started, release, second_started, extra_fetch = Event(), Event(), Event(), Event()
    fetch_count = [0]

    def catalog(entry):
        fetch_count[0] += 1
        if fetch_count[0] == 1:
            started.set()
            assert release.wait(5)
        else:
            extra_fetch.set()
        return json_response(CATALOG)

    install_transport(
        monkeypatch, catalog,
        lambda entry: json_response({"choices": [], "usage": {"cost": 0}}),
    )
    client = openrouter_client(pool, task_for("deepseek/deepseek-v4.1-flash-1214", cap=1))
    body = dict(PROMPT, model="deepseek/deepseek-v4.1-flash-1214", max_tokens=10)
    results = []
    first = Thread(target=lambda: results.append(client.post(CHAT, json=body)))
    first.start()
    assert started.wait(5)
    second_client = make_client(client.application)

    def second_call():
        second_started.set()
        results.append(second_client.post(CHAT, json=body))

    second = Thread(target=second_call)
    second.start()
    assert second_started.wait(5)
    extra_fetch.wait(0.3)
    release.set()
    first.join(5)
    second.join(5)
    assert not first.is_alive() and not second.is_alive()
    assert sorted(reply.status_code for reply in results) == [200, 200]
    assert fetch_count[0] == 1


def test_openrouter_concurrent_reservations_do_not_exceed_cap(pool, monkeypatch):
    pricing = {"prompt": "0", "completion": "0", "request": "0.003"}
    catalog = {"data": [{"id": "fee/call", "pricing": pricing}]}
    entered, release = Event(), Event()

    def upstream(entry):
        entered.set()
        assert release.wait(5)
        return json_response({"choices": [], "usage": {"cost": 0}})

    calls = install_transport(monkeypatch, json_response(catalog), upstream)
    install_job(pool, task_for("fee/call", cap=0.005))
    app = gate_app(pool)
    body = {"model": "fee/call", "messages": [{"role": "user", "content": "paid"}], "max_tokens": 10}
    first_result = []
    first = Thread(target=lambda: first_result.append(make_client(app).post(CHAT, json=body)))
    first.start()
    assert entered.wait(5)
    with pool.connection() as c:
        assert c.execute("SELECT reserved FROM jobs").fetchone()["reserved"] == pytest.approx(0.003)
    second = make_client(app).post(CHAT, json=body)
    assert second.status_code == 402
    assert sum(call["method"] == "POST" for call in calls) == 1
    with pool.connection() as c:
        assert c.execute("SELECT reserved FROM jobs").fetchone()["reserved"] == pytest.approx(0.003)
    release.set()
    first.join(5)
    assert not first.is_alive() and first_result[0].status_code == 200
    with pool.connection() as c:
        row = c.execute("SELECT spent, reserved FROM jobs").fetchone()
        assert row["spent"] == 0 and row["reserved"] == pytest.approx(0)


def test_generic_endpoint_accounting_ignores_reported_cost(pool, monkeypatch):
    install_job(pool, task_for("cpa/plan", "code", cap=1))
    app = gate_app(pool, {"TF_PRICE_INPUT_PER_M": "2", "TF_PRICE_CACHED_INPUT_PER_M": "0.5",
                          "TF_PRICE_OUTPUT_PER_M": "4"}, upstream="https://mock.invalid/v1/")
    seen = []

    def stream(method, url, **kwargs):
        assert method == "POST" and url == "https://mock.invalid/v1/chat/completions"
        seen.append(kwargs)
        return nullcontext(httpx.Response(200, json={
            "choices": [],
            "usage": {"cost": 99, "prompt_tokens": 100, "completion_tokens": 10,
                      "prompt_tokens_details": {"cached_tokens": 20}},
        }))

    monkeypatch.setattr(httpx, "stream", stream)
    reply = make_client(app).post(CHAT, json=PROMPT)
    assert reply.status_code == 200
    payload = json.loads(seen[0]["content"])
    assert "usage" not in payload and "stream_options" not in payload
    with pool.connection() as c:
        row = c.execute("SELECT spent, reserved FROM jobs").fetchone()
        assert row["spent"] == pytest.approx(((100 - 20) * 2 + 20 * 0.5 + 10 * 4) / 1e6)
        assert row["reserved"] == pytest.approx(0)
