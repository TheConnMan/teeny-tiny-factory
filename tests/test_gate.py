import base64
import hashlib
import http.client
import io
import json
import time
from concurrent.futures import ThreadPoolExecutor
from contextlib import nullcontext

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
    task = {"default_model": "plan", "steps": [{"model": "code"}], "spend_limit_usd": 0.05}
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
    task = gate.get("/task").json
    assert task["checkpoint"] is None and task["deadline"] > int(time.time())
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
        row = c.execute("SELECT * FROM jobs JOIN logs ON run=id AND logs.ticket=jobs.ticket WHERE logs.kind='test'").fetchone()
        assert row["ticket"] == 7 and row["body"] == "[redacted]" * 2
        assert row["result"]["summary"] == "[redacted]"


def test_scrub_redacts_secrets_but_keeps_plain_phrases(gate):
    from flask import g
    from factory.gate import scrub

    plain = "Authorization required."
    bearer_phrase = "Bearer"
    token_phrase = "Bearer required."
    jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abcdefghijklmnop"
    with gate.application.app_context():
        g.secrets = ["known-secret-value"]
        assert scrub(plain) == plain
        assert scrub(bearer_phrase) == bearer_phrase
        assert scrub(token_phrase) == token_phrase
        assert scrub("os.environ['TF_WORK_DIR']") == "os.environ['TF_WORK_DIR']"
        assert scrub("known-secret-value") == "[redacted]"
        for secret in (
            "Bearer " + "abcdefghijkl",
            "Bearer " + "abc123",
            "tf_" + "abcdef",
            "gh" + "p_" + "abcdef123456",
            "github_" + "pat_" + "abcdef123456",
            "sk-" + "abcdef123456",
            jwt,
        ):
            assert scrub(secret) == "[redacted]"


def test_partial_checkpoint_replaces_same_index_only(gate):
    step = {"index": 2, "summary": "plan", "files": {}}
    assert gate.post("/checkpoint", json=step).status_code == 200
    partial = dict(step, summary="partial", files={"a": "YQ=="}, partial=True)
    assert gate.post("/checkpoint", json=partial).status_code == 200
    assert gate.get("/task").json["checkpoint"]["summary"] == "partial"
    assert gate.post("/checkpoint", json=dict(step, index=1, partial=True)).status_code == 409
    assert gate.post("/checkpoint", json=dict(step, index=2)).status_code == 409
    assert gate.post("/checkpoint", json=dict(step, index=3)).status_code == 200
    assert gate.post("/checkpoint", json=dict(step, index=3, partial=True)).status_code == 200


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


def test_contact_is_first_only_for_live_grant_and_clears_on_rotation(gate, pool):
    with pool.connection() as c:
        assert c.execute("SELECT contacted,heartbeat FROM jobs").fetchone() == dict(contacted=None, heartbeat=None)
    assert gate.get("/task").status_code == 200
    with pool.connection() as c:
        row = c.execute("SELECT contacted,heartbeat FROM jobs").fetchone()
        assert row["contacted"] and row["heartbeat"] is None
        c.execute("UPDATE jobs SET contacted=contacted-50")
        first = c.execute("SELECT contacted FROM jobs").fetchone()["contacted"]
    assert gate.get("/task").status_code == 200
    store = Store(pool)
    with pool.connection() as c:
        assert c.execute("SELECT contacted FROM jobs").fetchone()["contacted"] == first
        store.attempt(c, 7, hashlib.sha256(b"rotated-grant").hexdigest(), int(time.time()))
        job = c.execute("SELECT attempt,contacted,heartbeat FROM jobs").fetchone()
        assert job == dict(attempt=1, contacted=None, heartbeat=None)
    assert gate.get("/task").status_code == 401
    assert gate.post("/heartbeat").status_code == 401
    with pool.connection() as c:
        assert c.execute("SELECT contacted,heartbeat FROM jobs").fetchone() == dict(contacted=None, heartbeat=None)
    rotated = gate.application.test_client()
    rotated.environ_base["HTTP_AUTHORIZATION"] = "Bearer rotated-grant"
    assert rotated.get("/task").status_code == 200
    with pool.connection() as c:
        assert c.execute("SELECT contacted FROM jobs").fetchone()["contacted"]


def test_expired_grant_cannot_record_contact(gate, pool):
    with pool.connection() as c:
        c.execute("UPDATE jobs SET deadline=0")
    assert gate.get("/task").status_code == 401
    assert gate.post("/heartbeat").status_code == 401
    with pool.connection() as c:
        assert c.execute("SELECT contacted,heartbeat FROM jobs").fetchone() == dict(contacted=None, heartbeat=None)


def test_model(gate, pool, monkeypatch):
    def respond(method, url, **kwargs):
        assert method == "POST" and url == "https://mock.invalid/v1/chat/completions"
        assert kwargs["headers"]["Authorization"] == "Bearer " + KEY
        assert GRANT.encode() not in kwargs["content"]
        payload = json.loads(kwargs["content"])
        assert payload["model"] == "plan" and payload["max_tokens"] == 16384
        assert "thinking" not in payload
        with ThreadPoolExecutor(1) as executor:
            assert executor.submit(gate.post, CHAT, json=PROMPT).result().status_code == 402
        return httpx.Response(
            200, json={"choices": [KEY], "usage": {"prompt_tokens": 20, "completion_tokens": 2}}
        )

    monkeypatch.setattr(httpx.Client, "stream", lambda self, *a, **kw: nullcontext(respond(*a, **kw)))
    assert gate.post(CHAT, json=dict(PROMPT, model="other")).status_code == 403
    assert gate.post(CHAT, json=dict(PROMPT, n=2)).status_code == 400
    assert gate.post(CHAT, json=dict(PROMPT, max_tokens=99999)).json["choices"] == ["[redacted]"]
    with pool.connection() as c:
        assert c.execute("SELECT spent FROM jobs").fetchone()["spent"] == pytest.approx(0.000024)


def test_model_preserves_ids_verbatim(gate, pool, monkeypatch):
    task = {
        "default_model": "openai/gpt-4.1",
        "steps": [{"model": "anthropic/claude-3.5-sonnet"}, {"model": "cpa/legacy-plan"}],
        "spend_limit_usd": 10,
    }
    with pool.connection() as c:
        c.execute("UPDATE jobs SET task=%s, spent=0 WHERE ticket=7", (Jsonb(task),))
    seen = []

    def respond(method, url, **kwargs):
        payload = json.loads(kwargs["content"])
        assert "thinking" not in payload
        seen.append(payload["model"])
        return httpx.Response(200, json={"choices": [], "usage": {"prompt_tokens": 1, "completion_tokens": 1}})

    monkeypatch.setattr(httpx.Client, "stream", lambda self, *a, **kw: nullcontext(respond(*a, **kw)))
    for rejected in ("gpt-4.1", "claude-3.5-sonnet", "legacy-plan", "cpa/openai/gpt-4.1"):
        assert gate.post(CHAT, json=dict(PROMPT, model=rejected)).status_code == 403
    for accepted in ("openai/gpt-4.1", "anthropic/claude-3.5-sonnet", "cpa/legacy-plan"):
        assert gate.post(CHAT, json=dict(PROMPT, model=accepted)).status_code == 200
    assert seen == ["openai/gpt-4.1", "anthropic/claude-3.5-sonnet", "cpa/legacy-plan"]


def test_upstream_failure(gate, monkeypatch):
    monkeypatch.setattr(httpx.Client, "stream", lambda self, *a, **kw: nullcontext(httpx.Response(503, text=KEY)))
    reply = gate.post(CHAT, json=PROMPT)
    assert reply.status_code == 502 and KEY.encode() not in reply.data
    assert gate.post(CHAT, json=PROMPT).status_code == 402


def test_stream(gate, monkeypatch):
    chunk = json.dumps({"choices": [{"delta": {"content": KEY}}]})
    response = httpx.Response(200, text=f"data: {chunk}\n\ndata: [DONE]\n\n")
    monkeypatch.setattr(httpx.Client, "stream", lambda self, *a, **kw: nullcontext(response))
    reply = gate.post(CHAT, json=dict(PROMPT, model="code", stream=True))
    assert reply.mimetype == "text/event-stream" and KEY.encode() not in reply.data
    assert b"[redacted]" in reply.data and reply.data.endswith(b"[DONE]\n\n")


def test_limits(gate, monkeypatch):
    monkeypatch.setattr(httpx.Client, "stream", lambda self, *a, **kw: pytest.fail("unexpected upstream request"))
    media = [{"role": "user", "content": [{"type": "image_url"}]}]
    assert gate.post(CHAT, json=dict(PROMPT, messages=media)).status_code == 400
    assert gate.post(CHAT, json=dict(PROMPT, model="other/plan")).status_code == 403
    assert gate.post("/log", json={"text": "x" * 65537}).status_code == 400
    assert gate.post("/log", json={"text": "x" * (4 * 1024 * 1024)}).status_code == 413


def test_httpx_upstream_status_and_body_limit(gate, pool, monkeypatch):
    import factory.gate as module

    for status, expected in ((429, 429), (503, 502)):
        monkeypatch.setattr(httpx.Client, "stream", lambda self, *a, **kw: nullcontext(httpx.Response(status)))
        assert gate.post(CHAT, json=PROMPT).status_code == expected
        with pool.connection() as c:
            c.execute("UPDATE jobs SET reserved=0, spent=0")
    body = b"x" * (module.MAX_BODY + 1)
    monkeypatch.setattr(httpx.Client, "stream", lambda self, *a, **kw: nullcontext(httpx.Response(200, content=body)))
    assert gate.post(CHAT, json=PROMPT).status_code == 502


def test_gate_http_rejection_reasons_are_fixed_and_non_secret(gate, pool, monkeypatch):
    cases = []
    unauth = gate.application.test_client()
    cases.append((unauth.post("/log", json={"text": "x"}), 401, "unauthorized or expired grant"))
    cases.append((gate.post("/log", json={"text": ""}), 400, "invalid request"))
    cases.append((gate.post(CHAT, json=dict(PROMPT, model="forbidden-model")), 403, "model not allowed"))
    cases.append((gate.post("/log", json={"text": "x" * (4 * 1024 * 1024)}), 413, "payload exceeds size limit"))
    for status, expected, reason in (
        (429, 429, "upstream rate limited"),
        (503, 502, "upstream model error"),
    ):
        monkeypatch.setattr(
            httpx.Client, "stream",
            lambda self, *a, **kw: nullcontext(httpx.Response(status, text=GRANT + " " + KEY + " upstream-body-secret")),
        )
        cases.append((gate.post(CHAT, json=PROMPT), expected, reason))
        with pool.connection() as c:
            c.execute("UPDATE jobs SET reserved=0, spent=0")
    unconfigured = create_gate(pool, {"TF_MODEL_KEY": "", "TF_MODEL_UPSTREAM": "https://mock.invalid/v1/"}).test_client()
    unconfigured.environ_base["HTTP_AUTHORIZATION"] = "Bearer " + GRANT
    cases.append((unconfigured.post(CHAT, json=PROMPT), 503, "model provider not configured"))
    for reply, code, _ in cases:
        assert reply.status_code == code
        assert reply.json == {"error": "Request rejected"}
        for secret in (GRANT, KEY, "upstream-body-secret"):
            assert secret not in reply.get_data(as_text=True)


def _model_provider(pool, monkeypatch, ip="93.184.216.34"):
    import socket

    from factory.providers import Providers

    def resolve(host, port, *args, **kwargs):
        return [(socket.AF_INET, socket.SOCK_STREAM, 6, "", (ip, port))]

    monkeypatch.setattr(socket, "getaddrinfo", resolve)
    providers = Providers(pool, "provider-secret-" * 3, {}, None, None)
    version, _ = providers.read()
    providers.update(dict(provider="model", action="connect", version=str(version),
                          base_url="https://provider.test/v1", key="saved-provider-key",
                          model="openai/gpt-4.1"))
    return providers


def test_saved_model_provider_routes_payload_redacts_and_blocks_unsafe_destinations(pool, monkeypatch):
    import socket

    import factory.gate as module

    providers = _model_provider(pool, monkeypatch)
    task = {"default_model": "openai/gpt-4.1",
            "steps": [{"model": "anthropic/claude-3.5-sonnet"}], "spend_limit_usd": 10}
    with pool.connection() as c:
        c.execute("TRUNCATE jobs,logs")
        c.execute("INSERT INTO jobs(ticket,grant_hash,deadline,task,source) VALUES(8,%s,%s,%s,%s)",
                  (hashlib.sha256(GRANT.encode()).hexdigest(), int(time.time()) + 300, Jsonb(task), b"archive"))

    seen = []
    status = [200]
    resp_body = json.dumps({"choices": [{"message": {"content": "saved-provider-key"}}],
                            "usage": {"prompt_tokens": 2, "completion_tokens": 1}}).encode()

    def fake_stream(self, method, url, **kwargs):
        seen.append((method, url, kwargs))
        return nullcontext(httpx.Response(status[0], content=resp_body))

    monkeypatch.setattr(httpx.Client, "stream", fake_stream)
    config = dict(TF_PROVIDER_KEY="provider-secret-" * 3, TF_MODEL_KEY=KEY,
                  TF_MODEL_UPSTREAM="https://legacy.invalid/v1")
    gate = create_gate(pool, config, providers).test_client()
    gate.environ_base["HTTP_AUTHORIZATION"] = "Bearer " + GRANT
    reply = gate.post(CHAT, json=dict(PROMPT, model="openai/gpt-4.1"))
    assert reply.status_code == 200 and b"saved-provider-key" not in reply.data
    assert "[redacted]" in reply.get_data(as_text=True)
    method, url, kw = seen[0]
    payload = json.loads(kw["content"])
    assert method == "POST" and url == "https://93.184.216.34:443/v1/chat/completions"
    assert kw["headers"]["Host"] == "provider.test"
    assert kw["extensions"] == {"sni_hostname": "provider.test"}
    assert kw["headers"]["Authorization"] == "Bearer saved-provider-key"
    assert payload["model"] == "openai/gpt-4.1" and payload["max_tokens"] == 16384
    assert "thinking" not in payload
    assert gate.post(CHAT, json=dict(PROMPT, model="anthropic/claude-3.5-sonnet")).status_code == 200
    assert json.loads(seen[1][2]["content"])["model"] == "anthropic/claude-3.5-sonnet"
    assert gate.post(CHAT, json=dict(PROMPT, model="other/model")).status_code == 403

    assert gate.post("/log", json={"text": "saved-provider-key", "kind": "test"}).status_code == 200
    encoded = base64.b64encode(b"saved-provider-key").decode()
    assert gate.post("/checkpoint", json={"index": 0, "summary": "saved-provider-key",
                                          "files": {"a": encoded}}).status_code == 400
    with pool.connection() as c:
        assert c.execute("SELECT body FROM logs WHERE kind='test' ORDER BY seq DESC LIMIT 1").fetchone()["body"] == "[redacted]"

    status[0] = 302
    assert gate.post(CHAT, json=dict(PROMPT, model="openai/gpt-4.1")).status_code == 502
    status[0] = 429
    assert gate.post(CHAT, json=dict(PROMPT, model="openai/gpt-4.1")).status_code == 429
    status[0] = 503
    assert gate.post(CHAT, json=dict(PROMPT, model="openai/gpt-4.1")).status_code == 502
    status[0] = 200
    seen.clear()
    monkeypatch.setattr(socket, "getaddrinfo", lambda h, p, *a, **k: [
        (socket.AF_INET, socket.SOCK_STREAM, 6, "", ("127.0.0.1", p))])
    assert gate.post(CHAT, json=dict(PROMPT, model="openai/gpt-4.1")).status_code == 502
    assert not seen
    # The legacy path remains on the deployment endpoint without validation.
    with pool.connection() as c:
        c.execute("UPDATE provider_settings SET version=0,payload=NULL")
    monkeypatch.setattr(httpx.Client, "stream", lambda self, *a, **kw: nullcontext(httpx.Response(
        200, json={"choices": [], "usage": {"prompt_tokens": 1, "completion_tokens": 1}})))
    assert gate.post(CHAT, json=dict(PROMPT, model="openai/gpt-4.1")).status_code == 200


def test_pinned_provider_route_keeps_running_job_on_old_endpoint_and_key(pool, monkeypatch):
    import socket

    import factory.gate as module
    from factory.providers import Providers

    def resolve(host, port, *args, **kwargs):
        return [(socket.AF_INET, socket.SOCK_STREAM, 6, "", ("93.184.216.34", port))]

    monkeypatch.setattr(socket, "getaddrinfo", resolve)
    providers = Providers(pool, "provider-secret-" * 3, {}, None, None)
    with pool.connection() as c:
        c.execute("UPDATE provider_settings SET version=0,payload=NULL")
        c.execute("TRUNCATE jobs,logs")
    version, _ = providers.read()
    providers.update(dict(provider="model", action="connect", version=str(version),
                          base_url="https://provider.test/v1", key="old-provider-key",
                          model="openai/gpt-4.1"))
    task = {"default_model": "openai/gpt-4.1", "steps": [], "spend_limit_usd": 10}
    with pool.connection() as c:
        c.execute("INSERT INTO jobs(ticket,grant_hash,deadline,task,source) VALUES(8,%s,%s,%s,%s)",
                  (hashlib.sha256(GRANT.encode()).hexdigest(), int(time.time()) + 300, Jsonb(task), b"archive"))
    version, _ = providers.read()
    providers.update(dict(provider="model", action="save", version=str(version),
                          base_url="https://new.test/v1", key="new-provider-key"))
    with pool.connection() as c:
        token = c.execute("SELECT model_route FROM jobs").fetchone()["model_route"]
    assert providers.route(token) == {"base_url": "https://provider.test/v1", "key": "old-provider-key"}

    seen = []

    def fake_stream(self, method, url, **kwargs):
        seen.append((method, url, kwargs))
        return nullcontext(httpx.Response(200, json={
            "choices": [{"message": {"content": "old-provider-key new-provider-key"}}],
            "usage": {"prompt_tokens": 2, "completion_tokens": 1}}))

    monkeypatch.setattr(httpx.Client, "stream", fake_stream)
    gate = create_gate(pool, dict(TF_PROVIDER_KEY="provider-secret-" * 3, TF_MODEL_KEY=KEY,
                                  TF_MODEL_UPSTREAM="https://legacy.invalid/v1"), providers).test_client()
    gate.environ_base["HTTP_AUTHORIZATION"] = "Bearer " + GRANT
    reply = gate.post(CHAT, json={"model": "openai/gpt-4.1",
                                  "messages": [{"role": "user", "content": "hello"}]})
    assert reply.status_code == 200
    assert b"old-provider-key" not in reply.data and b"new-provider-key" not in reply.data
    assert b"[redacted]" in reply.data
    method, url, kw = seen[0]
    assert method == "POST" and url == "https://93.184.216.34:443/v1/chat/completions"
    assert kw["headers"]["Host"] == "provider.test"
    assert kw["extensions"] == {"sni_hostname": "provider.test"}
    assert kw["headers"]["Authorization"] == "Bearer " + "old-provider-key"
    assert json.loads(kw["content"])["model"] == "openai/gpt-4.1"


def test_pinned_deployment_route_survives_first_provider_setup(pool, monkeypatch):
    import socket

    from factory.providers import Providers

    def resolve(host, port, *args, **kwargs):
        return [(socket.AF_INET, socket.SOCK_STREAM, 6, "", ("93.184.216.34", port))]

    monkeypatch.setattr(socket, "getaddrinfo", resolve)
    providers = Providers(pool, "provider-secret-" * 3, {}, None, None)
    with pool.connection() as c:
        c.execute("UPDATE provider_settings SET version=0,payload=NULL")
        c.execute("TRUNCATE jobs,logs")
    version, _ = providers.read()
    task = {"default_model": "openai/gpt-4.1", "steps": [], "spend_limit_usd": 10}
    with pool.connection() as c:
        c.execute("INSERT INTO jobs(ticket,grant_hash,deadline,task,source) VALUES(8,%s,%s,%s,%s)",
                  (hashlib.sha256(GRANT.encode()).hexdigest(), int(time.time()) + 300, Jsonb(task), b"archive"))
    providers.update(dict(provider="model", action="connect", version=str(version),
                          base_url="https://provider.test/v1", key="saved-provider-key"))
    with pool.connection() as c:
        token = c.execute("SELECT model_route FROM jobs").fetchone()["model_route"]
    assert token and providers.route(token) == {}

    calls = []

    def stream(self, method, url, **kwargs):
        calls.append((method, url, kwargs))
        return nullcontext(httpx.Response(200, json={
            "choices": [{"message": {"content": "saved-provider-key " + KEY}}],
            "usage": {"prompt_tokens": 1, "completion_tokens": 1}}))

    monkeypatch.setattr(httpx.Client, "stream", stream)
    gate = create_gate(pool, dict(TF_MODEL_KEY=KEY, TF_MODEL_UPSTREAM="https://legacy.invalid/v1"),
                       providers).test_client()
    gate.environ_base["HTTP_AUTHORIZATION"] = "Bearer " + GRANT
    reply = gate.post(CHAT, json={"model": "openai/gpt-4.1",
                                  "messages": [{"role": "user", "content": "hello"}]})
    assert reply.status_code == 200
    assert calls[0][0] == "POST" and calls[0][1] == "https://legacy.invalid/v1/chat/completions"
    assert calls[0][2]["headers"]["Authorization"] == "Bearer " + KEY
    assert b"saved-provider-key" not in reply.data and KEY.encode() not in reply.data


def test_pinned_transport_enforces_body_limit_and_headers(pool, monkeypatch):
    import factory.gate as module

    providers = _model_provider(pool, monkeypatch)
    task = {"default_model": "openai/gpt-4.1", "steps": [], "spend_limit_usd": 10}
    _openrouter_job(pool, task)
    seen = []

    def fake_stream(self, method, url, **kwargs):
        seen.append((method, url, kwargs))
        return nullcontext(httpx.Response(200, content=b"x" * (module.MAX_BODY + 1)))

    monkeypatch.setattr(httpx.Client, "stream", fake_stream)
    config = dict(TF_PROVIDER_KEY="provider-secret-" * 3, TF_MODEL_KEY=KEY,
                  TF_MODEL_UPSTREAM="https://legacy.invalid/v1")
    gate = create_gate(pool, config, providers).test_client()
    gate.environ_base["HTTP_AUTHORIZATION"] = "Bearer " + GRANT
    assert gate.post(CHAT, json=dict(PROMPT, model="openai/gpt-4.1")).status_code == 502
    assert seen[0][1] == "https://93.184.216.34:443/v1/chat/completions"
    assert seen[0][2]["headers"]["Authorization"] == "Bearer " + "saved-provider-key"
    assert seen[0][2]["headers"]["Content-Type"] == "application/json"
    assert seen[0][2]["headers"]["Accept-Encoding"] == "identity"
    assert seen[0][2]["headers"]["Host"] == "provider.test"
    assert seen[0][2]["extensions"] == {"sni_hostname": "provider.test"}


OR_BASE = "https://openrouter.ai/api/v1"
PLAN = "openai/gpt-6.2-sol"
CHEAP = "deepseek/deepseek-v4.1-flash-1214"
CATALOG = {"data": [
    {"id": PLAN, "pricing": {
        "prompt": "0.000002", "completion": "0.00001",
        "input_cache_read": "0.0000001", "input_cache_write": "0.0000025",
        "input_cache_write_1h": "0.000006", "internal_reasoning": "0.000018",
        "web_search": "0.01",
        "overrides": [{"min_prompt_tokens": 272000, "prompt": "0.000004",
                       "completion": "0.000015", "input_cache_read": "0.0000002",
                       "input_cache_write": "0.000005"}]}},
    {"id": CHEAP, "pricing": {
        "prompt": "0.00000002", "completion": "0.0000001",
        "input_cache_read": "0.000000018"}},
]}


def _openrouter_job(pool, task, spent=0.0, reserved=0.0):
    with pool.connection() as c:
        c.execute("TRUNCATE jobs,logs")
        c.execute(
            "INSERT INTO jobs(ticket,grant_hash,deadline,task,source,spent,reserved) VALUES(7,%s,%s,%s,%s,%s,%s)",
            (hashlib.sha256(GRANT.encode()).hexdigest(), int(time.time()) + 300,
             Jsonb(task), b"archive", spent, reserved),
        )


def _openrouter(pool, monkeypatch, task, catalog=CATALOG, complete=None, spent=0.0, reserved=0.0):
    _openrouter_job(pool, task, spent, reserved)
    calls = []

    def fake_stream(self, method, url, **kwargs):
        calls.append((method, url, kwargs))
        if method == "GET":
            assert url == OR_BASE + "/models"
            data = catalog() if callable(catalog) else catalog
            return nullcontext(httpx.Response(200, json=data))
        assert method == "POST" and url == OR_BASE + "/chat/completions"
        payload = json.loads(kwargs["content"])
        if complete is None:
            return nullcontext(httpx.Response(
                200, json={"choices": [], "usage": {"prompt_tokens": 1, "completion_tokens": 1}}))
        result = complete(payload)
        if isinstance(result, Exception):
            raise result
        return nullcontext(result)

    monkeypatch.setattr(httpx.Client, "stream", fake_stream)
    app = create_gate(pool, {"TF_MODEL_KEY": KEY, "TF_MODEL_UPSTREAM": OR_BASE})
    client = app.test_client()
    client.environ_base["HTTP_AUTHORIZATION"] = "Bearer " + GRANT
    return client, calls


def test_openrouter_rejects_unpriced_request_features_and_requests_usage(pool, monkeypatch):
    task = {"default_model": PLAN, "steps": [], "spend_limit_usd": 1}
    client, calls = _openrouter(
        pool, monkeypatch, task,
        complete=lambda payload: httpx.Response(200, json={"choices": [], "usage": {"cost": 0}}),
    )
    base = {"model": PLAN, "messages": [{"role": "user", "content": "hi"}]}
    for extra in (
        {"web_search_options": {"search_context_size": "high"}},
        {"web_search_options": {}},
        {"plugins": [{"id": "web"}]},
        {"transforms": ["middle-out"]},
        {"models": [CHEAP]},
        {"route": "fallback"},
        {"modalities": ["text", "image"]},
        {"tools": [{"type": "web_search"}]},
        {"messages": [{"role": "user", "content": [{"type": "input_audio"}]}]},
        {"messages": [{"role": "user", "content": [{"type": "image_url", "image_url": {}}]}]},
    ):
        assert client.post(CHAT, json=dict(base, **extra)).status_code == 400
    assert calls == []
    assert client.post(CHAT, json=base).status_code == 200
    assert [call[0] for call in calls] == ["POST"]
    assert json.loads(calls[0][2]["content"])["usage"] == {"include": True}
    tool = {"type": "function", "function": {"name": "read"}}
    assert client.post(CHAT, json=dict(base, tools=[tool])).status_code == 200


def test_openrouter_reconciles_stream_reported_cost_and_byok(pool, monkeypatch):
    responses = [
        httpx.Response(200, json={"choices": [], "usage": {"cost": 0.003, "prompt_tokens": 5, "completion_tokens": 1}}),
        httpx.Response(200, text=(
            'data: {"choices":[{"delta":{"content":"ok"}}]}\n\n'
            'data: {"choices":[],"usage":{"cost":0,"prompt_tokens":4,"completion_tokens":1}}\n\n'
            'data: [DONE]\n\n')),
        httpx.Response(200, json={"choices": [], "usage": {
            "cost": 0.002, "is_byok": True, "cost_details": {"upstream_inference_cost": 0.001}}}),
        httpx.Response(200, json={"choices": [], "usage": {"cost": 0.002, "is_byok": True}}),
    ]
    task = {"default_model": CHEAP, "steps": [], "spend_limit_usd": 1}
    client, calls = _openrouter(pool, monkeypatch, task, complete=lambda payload: responses.pop(0))
    request = {"model": CHEAP, "messages": [{"role": "user", "content": "hi"}]}
    assert client.post(CHAT, json=request).status_code == 200
    with pool.connection() as c:
        row = c.execute("SELECT spent,reserved FROM jobs").fetchone()
        assert row["spent"] == pytest.approx(0.003) and row["reserved"] == 0
    assert client.post(CHAT, json=dict(request, stream=True)).status_code == 200
    with pool.connection() as c:
        row = c.execute("SELECT spent,reserved FROM jobs").fetchone()
        assert row["spent"] == pytest.approx(0.003) and row["reserved"] == 0
    assert client.post(CHAT, json=request).status_code == 200
    with pool.connection() as c:
        row = c.execute("SELECT spent,reserved FROM jobs").fetchone()
        assert row["spent"] == pytest.approx(0.006) and row["reserved"] == 0
    assert client.post(CHAT, json=request).status_code == 200
    with pool.connection() as c:
        row = c.execute("SELECT spent,reserved FROM jobs").fetchone()
        assert row["spent"] == pytest.approx(0.006) and row["reserved"] > 0


def test_openrouter_usage_fallback_overrun_and_budget_block(pool, monkeypatch):
    task = {"default_model": PLAN, "steps": [{"model": CHEAP}], "spend_limit_usd": 0.01}
    responses = [
        httpx.Response(200, json={"choices": [], "usage": {
            "prompt_tokens": 1000, "completion_tokens": 100,
            "prompt_tokens_details": {"cached_tokens": 500}}}),
        httpx.Response(200, json={"choices": [], "usage": {"cost": 0.02}}),
    ]
    client, calls = _openrouter(pool, monkeypatch, task, complete=lambda payload: responses.pop(0))
    cheap = {"model": CHEAP, "messages": [{"role": "user", "content": "code"}], "max_tokens": 1000}
    assert client.post(CHAT, json=cheap).status_code == 200
    with pool.connection() as c:
        row = c.execute("SELECT spent,reserved FROM jobs").fetchone()
        assert row["spent"] == pytest.approx((500 * 1 + 500 * 0.1 + 100 * 2) / 1e6) and row["reserved"] == 0
        c.execute("UPDATE jobs SET spent=0,reserved=0")
    assert client.post(CHAT, json=cheap).status_code == 200
    with pool.connection() as c:
        row = c.execute("SELECT spent,reserved FROM jobs").fetchone()
        assert row["spent"] == pytest.approx(0.02) and row["reserved"] == 0
    assert client.post(CHAT, json=cheap).status_code == 402
    assert len([call for call in calls if call[0] == "POST"]) == 2


def test_openrouter_pending_reservations_stay_out_of_spent(pool, monkeypatch):
    import threading

    state = {"arrived": 0}
    cond = threading.Condition()

    def complete(payload):
        content = payload["messages"][0]["content"]
        with cond:
            state["arrived"] += 1
            cond.notify_all()
            if not cond.wait_for(lambda: state["arrived"] == 2, timeout=5):
                raise TimeoutError
        if content == "fail":
            with cond:
                if not cond.wait_for(lambda: state.get("settled"), timeout=5):
                    raise TimeoutError
            return httpx.Response(503)
        return httpx.Response(200, json={"choices": [], "usage": {"cost": 0.0001}})

    task = {"default_model": "test/model", "steps": [], "spend_limit_usd": 1}
    client, calls = _openrouter(pool, monkeypatch, task, complete=complete, spent=0.1839)

    def call(content):
        worker = client.application.test_client()
        worker.environ_base["HTTP_AUTHORIZATION"] = "Bearer " + GRANT
        return worker.post(CHAT, json={"model": "test/model", "max_tokens": 1000,
                                        "messages": [{"role": "user", "content": content}]}).status_code

    with ThreadPoolExecutor(2) as executor:
        futures = {content: executor.submit(call, content) for content in ("ok", "fail")}
        with cond:
            if not cond.wait_for(lambda: state["arrived"] == 2, timeout=5):
                raise TimeoutError
        assert futures["ok"].result(timeout=5) == 200
        with pool.connection() as c:
            row = c.execute("SELECT spent,reserved FROM jobs").fetchone()
        assert row["spent"] == pytest.approx(0.184)
        assert row["reserved"] > 0
        assert f"${row['spent']:.2f}" == "$0.18"
        with cond:
            state["settled"] = True
            cond.notify_all()
        assert futures["fail"].result(timeout=5) == 502
    with pool.connection() as c:
        row = c.execute("SELECT spent,reserved FROM jobs").fetchone()
    assert row["spent"] == pytest.approx(0.184)
    assert row["reserved"] > 0
    assert f"${row['spent']:.2f}" == "$0.18"


def test_admin_openrouter_provider_uses_pinned_completion_transport(pool, monkeypatch):
    import socket

    from factory.providers import Providers

    def resolve(host, port, *args, **kwargs):
        return [(socket.AF_INET, socket.SOCK_STREAM, 6, "", ("93.184.216.34", port))]

    monkeypatch.setattr(socket, "getaddrinfo", resolve)
    providers = Providers(pool, "provider-secret-" * 3, {}, None, None)
    version, _ = providers.read()
    providers.update(dict(provider="model", action="connect", version=str(version),
                          base_url=OR_BASE, key="saved-provider-key", model=PLAN))
    task = {"default_model": PLAN, "steps": [{"model": CHEAP}], "spend_limit_usd": 1}
    _openrouter_job(pool, task)
    seen = []

    def fake_stream(self, method, url, **kwargs):
        seen.append((method, url, kwargs))
        return nullcontext(httpx.Response(200, json={"choices": [], "usage": {"cost": 0.002}}))

    monkeypatch.setattr(httpx.Client, "stream", fake_stream)
    gate = create_gate(pool, dict(TF_MODEL_KEY=KEY, TF_MODEL_UPSTREAM="https://legacy.invalid/v1"),
                       providers).test_client()
    gate.environ_base["HTTP_AUTHORIZATION"] = "Bearer " + GRANT
    reply = gate.post(CHAT, json={"model": CHEAP, "messages": [{"role": "user", "content": "code"}]})
    assert reply.status_code == 200
    assert len(seen) == 1
    method, url, kw = seen[0]
    assert method == "POST" and url == "https://93.184.216.34:443/api/v1/chat/completions"
    assert kw["headers"]["Host"] == "openrouter.ai"
    assert kw["extensions"] == {"sni_hostname": "openrouter.ai"}
    assert kw["headers"]["Authorization"] == "Bearer saved-provider-key"
    assert json.loads(kw["content"])["usage"] == {"include": True}
    with pool.connection() as c:
        row = c.execute("SELECT spent,reserved FROM jobs").fetchone()
        assert row["spent"] == pytest.approx(0.002) and row["reserved"] == 0


def test_gate_rejection_logs_status(gate, pool, monkeypatch):
    monkeypatch.setattr(httpx.Client, "stream", lambda self, *a, **kw: nullcontext(httpx.Response(503, text=KEY + " upstream-private-body")))
    reply = gate.post(CHAT, json=PROMPT)
    assert reply.status_code == 502 and reply.json == {"error": "Request rejected"}
    with pool.connection() as c:
        rows = c.execute("SELECT kind,body FROM logs WHERE kind='gate' ORDER BY seq").fetchall()
    assert len(rows) == 1 and rows[0]["body"] == "Gate rejected request (HTTP 502)"
    assert KEY not in rows[0]["body"] and "upstream-private-body" not in rows[0]["body"]


def test_upstream_real_httpx_tls_hostname_pinning(tmp_path, monkeypatch):
    import datetime
    import http.server
    import ssl
    import threading
    from cryptography import x509
    from cryptography.hazmat.primitives import hashes, serialization
    from cryptography.hazmat.primitives.asymmetric import rsa
    from cryptography.x509.oid import NameOID
    from werkzeug.exceptions import HTTPException
    from factory.gate import upstream

    key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
    now = datetime.datetime.now(datetime.timezone.utc)
    name = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, "pinned.example")])
    cert = (x509.CertificateBuilder().subject_name(name).issuer_name(name).public_key(key.public_key())
            .serial_number(x509.random_serial_number())
            .not_valid_before(now - datetime.timedelta(minutes=1))
            .not_valid_after(now + datetime.timedelta(hours=1))
            .add_extension(x509.SubjectAlternativeName([x509.DNSName("pinned.example")]), critical=False)
            .sign(key, hashes.SHA256()))
    cert_file, key_file = tmp_path / "cert.pem", tmp_path / "key.pem"
    cert_file.write_bytes(cert.public_bytes(serialization.Encoding.PEM))
    key_file.write_bytes(key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.TraditionalOpenSSL, serialization.NoEncryption()))
    seen_hosts = []

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_POST(self):
            seen_hosts.append((self.headers.get("Host"), self.path))
            self.rfile.read(int(self.headers.get("Content-Length", "0")))
            self.send_response(200)
            self.end_headers()
            self.wfile.write(b'{"choices":[]}')
        def log_message(self, *args):
            pass

    server = http.server.HTTPServer(("127.0.0.1", 0), Handler)
    port = server.server_address[1]
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.load_cert_chain(certfile=str(cert_file), keyfile=str(key_file))
    server.socket = ctx.wrap_socket(server.socket, server_side=True)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    client_ctx = ssl.create_default_context(cafile=str(cert_file))
    orig_client = httpx.Client
    monkeypatch.setattr(httpx, "Client", lambda *a, **kw: orig_client(*a, verify=client_ctx, **kw))

    class FakeProviders:
        invalid = ValueError
        def __init__(self, host): self._host = host
        def model_target(self, raw): return self._host, port, "/v1/chat/completions"
        def model_addresses(self, host, p): return ["127.0.0.1"]

    try:
        raw = upstream(FakeProviders("pinned.example"), "https://pinned.example/v1", "k", b"{}", time.time() + 10)
        assert raw == b'{"choices":[]}'
        assert seen_hosts == [(f"pinned.example:{port}", "/v1/chat/completions")]
        with pytest.raises(HTTPException) as exc:
            upstream(FakeProviders("wrong.example"), "https://wrong.example/v1", "k", b"{}", time.time() + 10)
        assert exc.value.code == 502
    finally:
        server.shutdown()
        server.server_close()
