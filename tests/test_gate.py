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
        assert json.loads(kwargs["content"])["max_tokens"] == 16384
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

    class RawSocket:
        def __init__(self, raw):
            self.raw = raw

        def makefile(self, *args, **kwargs):
            return io.BufferedReader(io.BytesIO(self.raw))

    class Connection:
        status = 200
        body = json.dumps({"choices": [{"message": {"content": "saved-provider-key"}}],
                           "usage": {"prompt_tokens": 2, "completion_tokens": 1}}).encode()

        def __init__(self, host, port, ip, timeout):
            self.host, self.port, self.ip, self.sock = host, port, ip, None

        def connect(self):
            seen.append(("connect", self.host, self.port, self.ip))

        def request(self, method, path, body=None, headers=None):
            seen.append((method, path, body, headers))

        def getresponse(self):
            # Parse real HTTP bytes with the same parser used by production responses.
            raw = (f"HTTP/1.1 {self.status} Status\r\nContent-Length: {len(self.body)}\r\n\r\n".encode()
                   + self.body)
            response = http.client.HTTPResponse(RawSocket(raw))
            response.begin()
            return response

        def close(self):
            pass

    monkeypatch.setattr(module, "PinnedHTTPSConnection", Connection)
    config = dict(TF_PROVIDER_KEY="provider-secret-" * 3, TF_MODEL_KEY=KEY,
                  TF_MODEL_UPSTREAM="https://legacy.invalid/v1")
    gate = create_gate(pool, config, providers).test_client()
    gate.environ_base["HTTP_AUTHORIZATION"] = "Bearer " + GRANT
    reply = gate.post(CHAT, json=dict(PROMPT, model="openai/gpt-4.1"))
    assert reply.status_code == 200 and b"saved-provider-key" not in reply.data
    assert "[redacted]" in reply.get_data(as_text=True)
    assert seen[0] == ("connect", "provider.test", 443, "93.184.216.34")
    method, path, body, headers = seen[1]
    payload = json.loads(body)
    assert method == "POST" and path == "/v1/chat/completions"
    assert headers["Authorization"] == "Bearer saved-provider-key"
    assert payload["model"] == "openai/gpt-4.1" and payload["max_tokens"] == 16384
    assert "thinking" not in payload
    assert gate.post(CHAT, json=dict(PROMPT, model="anthropic/claude-3.5-sonnet")).status_code == 200
    assert json.loads(seen[3][2])["model"] == "anthropic/claude-3.5-sonnet"
    assert gate.post(CHAT, json=dict(PROMPT, model="other/model")).status_code == 403

    assert gate.post("/log", json={"text": "saved-provider-key", "kind": "test"}).status_code == 200
    encoded = base64.b64encode(b"saved-provider-key").decode()
    assert gate.post("/checkpoint", json={"index": 0, "summary": "saved-provider-key",
                                          "files": {"a": encoded}}).status_code == 400
    with pool.connection() as c:
        assert c.execute("SELECT body FROM logs ORDER BY seq DESC LIMIT 1").fetchone()["body"] == "[redacted]"

    Connection.status = 302
    assert gate.post(CHAT, json=dict(PROMPT, model="openai/gpt-4.1")).status_code == 502
    Connection.status = 429
    assert gate.post(CHAT, json=dict(PROMPT, model="openai/gpt-4.1")).status_code == 429
    Connection.status = 503
    assert gate.post(CHAT, json=dict(PROMPT, model="openai/gpt-4.1")).status_code == 502
    Connection.status = 200
    seen.clear()
    monkeypatch.setattr(socket, "getaddrinfo", lambda h, p, *a, **k: [
        (socket.AF_INET, socket.SOCK_STREAM, 6, "", ("127.0.0.1", p))])
    assert gate.post(CHAT, json=dict(PROMPT, model="openai/gpt-4.1")).status_code == 502
    assert not seen
    # The legacy path remains on the deployment endpoint without validation.
    with pool.connection() as c:
        c.execute("UPDATE provider_settings SET version=0,payload=NULL")
    monkeypatch.setattr(httpx, "stream", lambda *a, **kw: nullcontext(httpx.Response(
        200, json={"choices": [], "usage": {"prompt_tokens": 1, "completion_tokens": 1}})))
    assert gate.post(CHAT, json=dict(PROMPT, model="openai/gpt-4.1")).status_code == 200
