import base64
import hashlib
import json
import re
import secrets
from unittest.mock import Mock
from urllib.parse import parse_qs, urlsplit

import httpx
import pytest
from psycopg.rows import dict_row
from psycopg_pool import ConnectionPool

from factory.web import COOKIE, OAUTH, STATIC, create_app

ORIGIN = {"Origin": "https://factory.test"}


@pytest.fixture(scope="module")
def server(tmp_path_factory):
    pgserver = pytest.importorskip("pgserver")
    with pgserver.get_server(tmp_path_factory.mktemp("pg"), cleanup_mode="delete") as postgres:
        yield postgres.get_uri()


@pytest.fixture
def web(tmp_path, server):
    (tmp_path / "admin-login").write_text("root:pass\n")
    (tmp_path / "team-logins").write_text("read:viewer:pass\nwrite:member:pass\n")
    config = dict(TF_SECRETS_DIR=str(tmp_path), TF_ORIGINS=ORIGIN["Origin"], TF_REPO="org/project")
    engine = Mock()
    engine.state.return_value = {"tickets": [{"number": 8}]}
    engine.settings.return_value = {"repo": "org/project"}
    engine.action.return_value = {"queued": True}
    with ConnectionPool(server, kwargs={"row_factory": dict_row}) as pool:
        def node():
            return create_app(engine, pool, config).test_client()
        first = node()
        with pool.connection() as conn:
            conn.execute("TRUNCATE web_sessions,web_oauth,web_attempts,web_audit,web_tokens")
        yield first, node, engine, pool, config


def login(client, name="root"):
    response = client.post("/login", data=dict(username=name, password="pass"), headers=ORIGIN)
    assert response.status_code == 303
    cookie = response.headers["Set-Cookie"]
    assert all(flag in cookie for flag in ("HttpOnly", "Secure", "SameSite=Lax"))
    return client.get("/api/state").json["csrf"]


def test_pages_sessions_and_logout(web):
    client, node, engine, pool, _ = web
    assert client.get("/healthz").data == b"ok\n"
    assert client.get("/").location == "/login"
    assert client.get("/api/state").status_code == 401
    assert client.get("/auth/github").status_code == 404
    assert b"{{" not in client.get("/login").data
    policy = client.get("/login").headers["Content-Security-Policy"]
    assert "img-src 'self' data: https://avatars.githubusercontent.com/u/;" in policy
    assert "avatars.githubusercontent.com " not in policy
    assert client.get("/static/app.html").status_code == 404
    for path in STATIC.iterdir():
        if path.suffix != ".html":
            assert client.get("/static/" + path.name).data == path.read_bytes()
    csrf = login(client, "read")
    other = node()
    other.set_cookie(COOKIE, client.get_cookie(COOKIE).value)
    for path in ("/", "/admin", "/t/8"):
        assert other.get(path).data == (STATIC / "app.html").read_bytes()
    state = other.get("/api/state")
    assert state.json["role"] == "viewer" and state.json["comment_author"] == "local:read"
    assert state.headers["Cache-Control"] == "no-store"
    engine.state.return_value["now"] = 123
    assert other.get("/api/state", headers={"If-None-Match": state.headers["ETag"]}).status_code == 304
    assert other.post("/api/retry?t=8", data=dict(csrf=csrf), headers=ORIGIN).status_code == 403
    assert other.post("/logout", data=dict(csrf=csrf)).status_code == 403
    assert other.post("/logout", data=dict(csrf=csrf), headers=ORIGIN).status_code == 303
    assert client.get("/api/state").status_code == 401
    login(client)
    with pool.connection() as conn:
        conn.execute("UPDATE web_sessions SET expires=now()")
    assert client.get("/api/state").status_code == 401


def test_shared_throttle(web):
    first, node, *_ = web
    second = node()
    data = dict(username="root", password="wrong")
    assert first.post("/login", data=data, headers={"Origin": "null"}).status_code == 403
    for client in (first, second, first, second, first):
        assert client.post("/login", data=data).status_code == 401
    assert second.post("/login", data=dict(username="root", password="pass")).status_code == 429
    login(first, "write")


def test_actions_and_audit(web):
    client, _, engine, pool, _ = web
    fields = dict(csrf=login(client, "write"), sha="head", text="private text", id="a")
    assert client.get("/api/settings").status_code == 403
    for route in ("pause", "resume", "settings"):
        assert client.post("/api/" + route, headers=ORIGIN, data=fields).status_code == 403
    assert client.post("/api/retry?t=8", headers=ORIGIN).status_code == 403
    assert client.post("/api/retry?t=8", data=fields, headers={"Origin": "null"}).status_code == 403
    assert client.post("/api/close?t=8", headers=ORIGIN, data={"csrf": fields["csrf"]}).status_code == 400
    engine.action.assert_not_called()
    for cmd in ("stop", "merge", "merge/cancel", "close", "reopen", "answer", "fix-conflict", "retry"):
        response = client.post("/api/" + cmd + "?t=8", headers=ORIGIN, data=fields)
        assert response.json == {"ok": True, "queued": True}
        assert engine.action.call_args.args[:2] == (cmd.replace("merge/cancel", "cancel_merge").replace("-", "_"), 8)
    assert client.post("/api/message", headers=ORIGIN, data=dict(fields, number=8)).json["ok"]
    assert engine.action.call_args.args[3] == "write" and engine.action.call_args.kwargs["token"] is None
    assert client.post("/tickets/8/run-ci", headers=ORIGIN, data=fields).json["ok"]
    assert engine.action.call_args.args[:2] == ("run_ci", 8)
    for path in ("/tickets/8/dismiss", "/api/dismiss", "/api/undismiss"):
        assert client.post(path, headers=ORIGIN, data=dict(fields, t="8,8,9")).json["ok"]
        assert engine.action.call_args.args[2]["tickets"] == ([8] if path.startswith("/tickets") else [8, 9])
    assert engine.action.call_args.args[0] == "undo"
    assert client.post("/api/dismiss", headers=ORIGIN, data=dict(fields, t="-3")).status_code == 400
    engine.action.side_effect = [BlockingIOError(), ValueError("safe"), RuntimeError("private text")]
    def post():
        return client.post("/api/retry?t=8", headers=ORIGIN, data=fields)
    assert post().status_code == 409
    assert post().json["error"] == "safe"
    failure = post()
    assert failure.status_code == 500 and b"private text" not in failure.data
    with pool.connection() as conn:
        audit = conn.execute("SELECT * FROM web_audit").fetchall()
    assert {r["outcome"] for r in audit} == {"ok", "error", "conflict"}
    assert "private text" not in str(audit) and fields["csrf"] not in str(audit)


def test_unhandled_exception_logs_scrubbed_traceback(web, tmp_path, capsys):
    _, node, engine, _, _ = web
    secret = "configured-log-secret-123"
    token = "gh" + "p_" + "logtokenvalue"
    (tmp_path / "github-client-secret").write_text(secret + "\n")
    (tmp_path / "api-tokens").write_text("mounted:viewer:tf_mounted_log_token\n")
    client = node()
    login(client)
    engine.revision.return_value = "changed"
    engine.state.side_effect = RuntimeError(f"failed with {secret} and {token}")
    response = client.get("/api/state")
    assert response.status_code == 500
    assert response.json == {"ok": False, "error": "The request could not be completed.", "fields": {}}
    err = capsys.readouterr().err
    assert "RuntimeError" in err and "GET /api/state" in err
    assert "Traceback (most recent call last)" in err and "[redacted]" in err
    for leaked in (secret, token, "tf_mounted_log_token"):
        assert leaked not in err
        assert leaked not in response.get_data(as_text=True)


def test_state_renders_safe_ticket_markdown(web):
    client, _, engine, _, _ = web
    ticket = {
        "number": 8,
        "summary": "## Summary\n\nSee `code`, [docs](https://example.com/a), and [bad](javascript:alert(9)).\n\n<script>alert(1)</script>",
        "question": "Pick **one** <img src=x onerror=alert(2)>",
        "failure": "The conflict merge state is no longer available.\n\n- item\n\n```py\nprint('ok')\n```",
        "messages": [
            {"who": "ticket", "text": "## Heading\n\n- First\n- Second"},
            {"who": "agent", "text": "The conflict merge state is no longer available.\n\nUse `x` and <a href=\"https://example.com\" onclick=\"bad()\">safe</a>."},
            {"who": "person", "text": "> quote\n\n---\n\n```py\nprint('ok')\n```"},
        ],
        "tested": ["ran `pytest`: passed", "<script>alert(4)</script>"],
    }
    engine.state.return_value = {"tickets": [ticket]}
    login(client)
    state = client.get("/api/state").json["tickets"][0]

    assert state["summary"] == ticket["summary"]
    assert state["question"] == ticket["question"]
    assert state["failure"] == ticket["failure"]
    assert state["messages"][0]["text"] == ticket["messages"][0]["text"]
    assert state["tested"] == ticket["tested"]

    summary = state["summary_html"]
    assert "<h2>Summary</h2>" in summary
    assert "<code>code</code>" in summary
    link = re.search(r'<a\b[^>]*\bhref="https://example\.com/a"[^>]*>', summary)
    assert link and 'target="_blank"' in link.group(0) and 'rel="noopener noreferrer"' in link.group(0)
    assert "javascript:" not in summary and "alert(1)" not in summary and "alert(9)" not in summary

    question = state["question_html"]
    assert "<strong>one</strong>" in question
    assert "<img" not in question and "onerror" not in question

    failure = state["failure_html"]
    assert "<li>item</li>" in failure and "<pre><code" in failure and "print(" in failure
    assert "conflict merge state" not in failure

    ticket_msg = state["messages"][0]["text_html"]
    assert "<h2>Heading</h2>" in ticket_msg and "<li>First</li>" in ticket_msg
    agent_msg = state["messages"][1]["text_html"]
    assert "<code>x</code>" in agent_msg and 'href="https://example.com"' in agent_msg
    assert "conflict merge state" not in agent_msg and "onclick" not in agent_msg
    person_msg = state["messages"][2]["text_html"]
    assert "<blockquote>" in person_msg and "<hr" in person_msg and "<pre><code" in person_msg

    assert state["tested_html"][0] == "ran <code>pytest</code>: passed"
    assert "alert(4)" not in state["tested_html"][1]


def test_closed_ticket_state_exposes_retry_and_message():
    from factory.domain import view
    ticket = {"number": 8, "status": "closed", "pr_number": 9}
    closed = view(ticket)
    assert closed["can_retry"] and closed["can_message"] and closed["can_reopen"]
    assert view(ticket, can_reopen=False)["can_reopen"] is False
    merged = view(dict(ticket, status="merged"))
    assert not merged["can_retry"] and not merged["can_message"]


def test_action_response_renders_ticket_markdown(web):
    client, _, engine, _, _ = web
    engine.action.return_value = {"ticket": {
        "number": 8, "status": "question", "question": "Choose **A**?",
        "messages": [{"who": "agent", "text": "See `x`."}], "tested": ["ok `y`"],
    }}
    csrf = login(client)
    response = client.post("/api/retry?t=8", headers=ORIGIN, data={"csrf": csrf})
    assert response.status_code == 200
    data = response.json
    assert data["ok"] and data["ticket"]["question"] == "Choose **A**?"
    assert "<strong>A</strong>" in data["ticket"]["question_html"]
    assert "<code>x</code>" in data["ticket"]["messages"][0]["text_html"]
    assert data["ticket"]["tested_html"] == ["ok <code>y</code>"]


def test_settings_validates_timeout_fields(web):
    client, node, engine, *_ = web
    csrf = login(client)
    for key in ("check_timeout_s", "step_timeout_s"):
        for value in ("0", "-1", "86401", "abc", "1.5"):
            result = client.post("/api/settings", headers=ORIGIN, data={"csrf": csrf, key: value})
            assert key in result.json["fields"]


def test_settings_parses_labels(web):
    client, node, engine, *_ = web
    csrf = login(client)
    result = client.post("/api/settings", headers=ORIGIN, data={"csrf": csrf, "labels": "not-json"})
    assert result.status_code == 400 and result.json["error"] == "Invalid labels."
    result = client.post("/api/settings", headers=ORIGIN, data={"csrf": csrf, "labels": '["bug"]'})
    assert result.json["ok"] and engine.action.call_args.args[2]["labels"] == ["bug"]


def test_settings_and_stream(web):
    client, node, engine, *_ = web
    csrf = login(client)
    assert client.get("/api/settings").json == engine.settings.return_value
    for key, value in (("repo", "other"), ("max_concurrent", "0"), ("max_concurrent", "-1"), ("spend_limit_usd", "inf")):
        result = client.post("/api/settings", headers=ORIGIN, data={"csrf": csrf, key: value})
        assert key in result.json["fields"]
    for value in ("4", "10", "20"):
        result = client.post("/api/settings", headers=ORIGIN, data={"csrf": csrf, "max_concurrent": value})
        assert result.json["ok"]
    for route in ("settings", "pause", "resume"):
        assert client.post("/api/" + route, headers=ORIGIN, data=dict(csrf=csrf)).json["ok"]
        engine.action.assert_called_with(route, None, {}, "root", token=None)
    engine.output.return_value = [{"seq": 4, "text": "line"}]
    assert client.get("/api/output?ticket=8&after=3").json["next"] == 4
    other = node()
    login(other, "read")
    state = other.get("/api/state")
    assert state.json["online"] == ["read", "root"]
    assert other.get("/api/state", headers={"If-None-Match": state.headers["ETag"]}).status_code == 304
    assert client.post("/logout", headers=ORIGIN, data={"csrf": csrf}).status_code == 303
    assert other.get("/api/state").json["online"] == ["read"]


@pytest.mark.parametrize("admin,role", [("", "member"), ("Bob", "member"), ("ALICE", "admin")])
def test_oauth(web, tmp_path, monkeypatch, admin, role):
    _, node, engine, pool, config = web
    config.update(TF_GITHUB_ADMIN=admin, TF_GITHUB_CLIENT_ID="client", TF_PUBLIC_URL=ORIGIN["Origin"], TF_ALLOWED_LOGINS="alice")
    (tmp_path / "github-client-secret").write_text("synthetic")
    client, other = node(), node()
    query = parse_qs(urlsplit(client.get("/auth/github").location).query)
    path = "/auth/github/callback?code=c&state=" + query["state"][0]
    assert other.get(path).status_code == 400
    browser = client.get_cookie(OAUTH, path="/auth/github").value
    other.set_cookie(OAUTH, browser, path="/auth/github")
    fixture_token = secrets.token_hex(16)

    def exchange(url, data, headers):
        challenge = hashlib.sha256(data["code_verifier"].encode()).digest()
        assert base64.urlsafe_b64encode(challenge).decode().rstrip("=") == query["code_challenge"][0]
        return httpx.Response(200, json={"access_token": fixture_token}, request=httpx.Request("POST", url))
    monkeypatch.setattr(httpx, "post", exchange)
    monkeypatch.setattr(httpx, "get", lambda url, headers: httpx.Response(
        200, json={"login": "Alice", "id": 4242}, request=httpx.Request("GET", url)))
    assert other.get(path).status_code == 303
    assert client.get(path).status_code == 400
    state = other.get("/api/state")
    assert state.json["comment_author"] == "Alice" and state.json["role"] == role
    assert other.get("/api/settings").status_code == (200 if role == "admin" else 403)
    assert fixture_token.encode() not in state.data
    with pool.connection() as conn:
        row = conn.execute("SELECT github,github_id FROM web_sessions").fetchone()
        assert fixture_token.encode() not in row["github"] and row["github_id"] == 4242
    assert other.post("/api/message", headers=ORIGIN, data=dict(csrf=state.json["csrf"], number=8)).json["ok"]
    assert engine.action.call_args.kwargs["token"] == fixture_token
    assert engine.action.call_args.kwargs["github_id"] == 4242


@pytest.mark.parametrize("account", [None, 0, -1, "42", True])
def test_oauth_discards_invalid_github_account_id(web, tmp_path, monkeypatch, account):
    _, node, engine, pool, config = web
    config.update(TF_GITHUB_CLIENT_ID="client", TF_PUBLIC_URL=ORIGIN["Origin"], TF_ALLOWED_LOGINS="alice")
    (tmp_path / "github-client-secret").write_text("synthetic")
    client = node()
    query = parse_qs(urlsplit(client.get("/auth/github").location).query)
    path = "/auth/github/callback?code=c&state=" + query["state"][0]
    fixture_token = secrets.token_hex(16)
    profile = {"login": "Alice"}
    if account is not None:
        profile["id"] = account

    def exchange(url, data, headers):
        return httpx.Response(200, json={"access_token": fixture_token}, request=httpx.Request("POST", url))

    monkeypatch.setattr(httpx, "post", exchange)
    monkeypatch.setattr(httpx, "get", lambda url, headers: httpx.Response(
        200, json=profile, request=httpx.Request("GET", url)))
    assert client.get(path).status_code == 303
    csrf = client.get("/api/state").json["csrf"]
    assert client.post("/api/message", headers=ORIGIN, data=dict(csrf=csrf, number=8)).json["ok"]
    assert "github_id" not in engine.action.call_args.kwargs
    with pool.connection() as conn:
        assert conn.execute("SELECT github_id FROM web_sessions").fetchone()["github_id"] is None


def test_providers_admin_only_and_encrypted(web, monkeypatch):
    from factory.main import provider_store
    from factory.linear import Linear

    _, _, engine, pool, config = web
    config["TF_WORKER_SECRET"] = "s" * 32
    providers = provider_store(pool, config, lambda _: "")
    app = create_app(engine, pool, config, providers)
    url = "/api/providers"
    assert app.test_client().get(url).status_code == 401
    for name in ("read", "write"):
        client = app.test_client()
        csrf = login(client, name)
        assert client.get(url).status_code == 403
        assert client.post(url, data=dict(csrf=csrf), headers=ORIGIN).status_code == 403
    client = app.test_client()
    csrf = login(client)
    fields = dict(version="0", provider="linear", action="connect", team="ENG",
                  users='{"uid":"alex"}', key="synthetic-key")
    assert client.post(url, data=fields, headers=ORIGIN).status_code == 403
    fields["csrf"] = csrf
    assert client.post(url, data=fields).status_code == 403
    monkeypatch.setattr(Linear, "query", Mock(side_effect=RuntimeError(fields["key"])))
    failed = client.post(url, data=fields, headers=ORIGIN)
    assert failed.status_code == 400 and fields["key"].encode() not in failed.data
    monkeypatch.setattr(Linear, "query", Mock(return_value=dict(viewer=dict(id="uid"),
        teams=dict(nodes=[dict(key="ENG", members=dict(nodes=[dict(id="uid")]))]))))
    response = client.post(url, data=fields, headers=ORIGIN)
    assert response.status_code == 200 and fields["key"].encode() not in response.data
    assert client.post(url, data=fields, headers=ORIGIN).status_code == 400
    with pool.connection() as c:
        assert fields["key"].encode() not in c.execute("SELECT payload FROM provider_settings").fetchone()["payload"]
    other = provider_store(pool, config, lambda _: "")
    assert other.read()[1]["linear"]["key"] == fields["key"]
    assert fields["key"].encode() not in client.get(url).data


def test_model_provider_authorization_persistence_rotation_and_validation(web, monkeypatch):
    import socket

    from factory.main import provider_store
    from factory.store import Store

    _, node, engine, pool, config = web
    config["TF_WORKER_SECRET"] = "w" * 32
    Store(pool)
    with pool.connection() as conn:
        conn.execute("TRUNCATE provider_settings, inbox, jobs")

    def resolve(host, port, *args, **kwargs):
        ip = "127.0.0.1" if host == "private.test" else "93.184.216.34"
        return [(socket.AF_INET, socket.SOCK_STREAM, 6, "", (ip, port))]

    monkeypatch.setattr(socket, "getaddrinfo", resolve)
    first = provider_store(pool, config, lambda _: "")
    second = provider_store(pool, config, lambda _: "")
    app_a, app_b = create_app(engine, pool, config, first), create_app(engine, pool, config, second)
    url = "/api/providers"
    payload = dict(provider="model", action="connect", version="0",
                   base_url="https://provider.test/v1", key="saved-model-key")
    for name in ("read", "write"):
        client = app_a.test_client()
        csrf = login(client, name)
        assert client.post(url, headers=ORIGIN, data=dict(payload, csrf=csrf)).status_code == 403
    client = app_a.test_client()
    csrf = login(client)
    saved = client.post(url, headers=ORIGIN, data=dict(payload, csrf=csrf))
    assert saved.status_code == 200 and b"saved-model-key" not in saved.data
    model = saved.json["model"]
    assert model["configured"] and model["key_present"]
    assert model["fields"] == {"base_url": "https://provider.test/v1"}
    with pool.connection() as conn:
        assert b"saved-model-key" not in conn.execute("SELECT payload FROM provider_settings").fetchone()["payload"]
    other = app_b.test_client()
    login(other)
    visible = other.get(url)
    assert visible.status_code == 200 and b"saved-model-key" not in visible.data
    assert visible.json["model"]["fields"] == {"base_url": "https://provider.test/v1"}
    assert second.model()["key"] == "saved-model-key"

    bad_cases = [
        dict(base_url="http://provider.test/v1"),
        dict(base_url="https://user:pass@provider.test/v1"),
        dict(base_url="https://provider.test/v1?token=1"),
        dict(base_url="https://provider.test/v1#part"),
        dict(base_url="https://private.test/v1", key="fresh-key"),
    ]
    for case in bad_cases:
        bad = {**payload, "version": "1", "key": "fresh-key", "csrf": csrf, **case}
        result = client.post(url, headers=ORIGIN, data=bad)
        assert result.status_code == 400 and b"saved-model-key" not in result.data
    for bad_model in ("/foo", "foo/", "foo//bar", "bad model", "a" * 161):
        bad = {**payload, "version": "1", "key": "fresh-key", "csrf": csrf, "model": bad_model}
        result = client.post(url, headers=ORIGIN, data=bad)
        assert result.status_code == 400 and b"fresh-key" not in result.data
    fireworks = "accounts/fireworks/routers/deepseek-v4p1-flash-1214-ultrafast"
    legacy = dict(payload, csrf=csrf, version="1", key="fresh-key", model=fireworks)
    assert client.post(url, headers=ORIGIN, data=legacy).status_code == 200
    assert second.model()["key"] == "fresh-key" and second.model()["model"] == fireworks
    stale = client.post(url, headers=ORIGIN, data=dict(payload, version="0", csrf=csrf))
    assert stale.status_code == 400 and "Reload" in stale.json["error"]
    assert second.read()[0] == 2

    rotate = dict(payload, csrf=csrf, version="2", key="")
    assert client.post(url, headers=ORIGIN, data=rotate).status_code == 200
    assert second.model()["key"] == "fresh-key"
    assert second.model()["model"] == fireworks
    changed = dict(rotate, csrf=csrf, version="3", base_url="https://other.test/v1")
    assert client.post(url, headers=ORIGIN, data=changed).status_code == 400
    assert second.read()[0] == 3
    changed.update(key="rotated-model-key", version="3")
    assert client.post(url, headers=ORIGIN, data=changed).status_code == 200
    assert second.model()["key"] == "rotated-model-key"
    assert second.model()["model"] == fireworks
    assert b"rotated-model-key" not in client.get(url).data
    with pool.connection() as conn:
        conn.execute("""INSERT INTO inbox(number,data) VALUES (9,'{"number":9,"status":"queued"}'::jsonb)""")
    active_fields = dict(changed, csrf=csrf, version="4")
    active_fields["key"] = "next-key"
    active = client.post(url, headers=ORIGIN, data=active_fields)
    assert active.status_code == 200
    assert second.read()[0] == 5
    assert second.model()["key"] == "next-key" and second.model()["model"] == fireworks
    with pool.connection() as conn:
        conn.execute("DELETE FROM inbox WHERE number=9")


def test_model_provider_env_status_precedence_and_redaction(web, monkeypatch):
    import socket

    from factory.main import provider_store
    from factory.store import Store

    _, _, engine, pool, config = web
    config["TF_WORKER_SECRET"] = "w" * 32
    Store(pool)
    with pool.connection() as conn:
        conn.execute("DROP TABLE IF EXISTS provider_settings")
    empty = create_app(engine, pool, config, provider_store(pool, config, lambda _: "")).test_client()
    login(empty)
    model = empty.get("/api/providers").json["model"]
    assert not model["configured"] and not model["key_present"] and "env" not in model

    config.update(TF_MODEL_UPSTREAM="https://openrouter.ai/api/v1", TF_MODEL_KEY="")
    secret_key = "mounted-model-secret-52"
    env = provider_store(pool, config, lambda name: secret_key if name == "model-key" else "")
    assert env.model() is None and env.model_config() == (0, None)
    admin = create_app(engine, pool, config, env).test_client()
    csrf = login(admin)
    response = admin.get("/api/providers")
    model = response.json["model"]
    assert model["configured"] and model["mounted"] and model["key_present"]
    assert model["env"] == {"host": "openrouter.ai", "name": "OpenRouter"}
    assert secret_key.encode() not in response.data
    assert b"openrouter.ai/api/v1" not in response.data

    original = socket.getaddrinfo
    def resolve(host, port, *args, **kwargs):
        if host == "provider.test":
            return [(socket.AF_INET, socket.SOCK_STREAM, 6, "", ("93.184.216.34", port))]
        return original(host, port, *args, **kwargs)
    monkeypatch.setattr(socket, "getaddrinfo", resolve)
    saved = admin.post("/api/providers", headers=ORIGIN, data=dict(
        csrf=csrf, version="0", provider="model", action="connect",
        base_url="https://provider.test/v1", key="override-model-key"))
    assert saved.status_code == 200 and b"override-model-key" not in saved.data
    assert secret_key.encode() not in saved.data
    override = saved.json["model"]
    assert override["configured"] and not override["mounted"] and override["key_present"]
    assert "env" not in override and override["fields"] == {"base_url": "https://provider.test/v1"}
    assert env.model()["key"] == "override-model-key"

    with pool.connection() as conn:
        conn.execute("TRUNCATE provider_settings")
    config["TF_MODEL_KEY"] = "configured-env-key"
    direct = provider_store(pool, config, lambda _: "")
    assert direct.status()["model"]["env"] == {"host": "openrouter.ai", "name": "OpenRouter"}
    assert "configured-env-key" not in repr(direct.status())

def test_state_missing_setup_tracks_provider_saves_without_store_revision(web, monkeypatch):
    import socket

    from factory.github import GitHub
    from factory.main import provider_store

    _, _, engine, pool, config = web
    config["TF_WORKER_SECRET"] = "p" * 32
    with pool.connection() as conn:
        conn.execute("DROP TABLE IF EXISTS provider_settings")
    engine.revision.return_value = ("unchanged",)
    engine.state.return_value = {"tickets": [{"number": 8}],
                                 "missing_setup": ["tickets", "code", "model"]}
    providers = provider_store(pool, config, lambda _: "")
    client = create_app(engine, pool, config, providers).test_client()
    csrf = login(client)
    initial = client.get("/api/state")
    assert initial.json["missing_setup"] == ["tickets", "code", "model"]
    assert engine.state.call_count == 1

    monkeypatch.setattr(GitHub, "verify", lambda self: None)
    original = socket.getaddrinfo

    def resolve(host, port, *args, **kwargs):
        if host == "provider.test":
            return [(socket.AF_INET, socket.SOCK_STREAM, 6, "", ("93.184.216.34", port))]
        return original(host, port, *args, **kwargs)

    monkeypatch.setattr(socket, "getaddrinfo", resolve)
    github = client.post("/api/providers", headers=ORIGIN, data=dict(
        csrf=csrf, version="0", provider="github", action="connect", app_id="123", pem="pem"))
    assert github.status_code == 200, github.json
    partial = client.get("/api/state", headers={"If-None-Match": initial.headers["ETag"]})
    assert partial.status_code == 200 and partial.json["missing_setup"] == ["model"]
    assert partial.headers["ETag"] != initial.headers["ETag"]

    model = client.post("/api/providers", headers=ORIGIN, data=dict(
        csrf=csrf, version="1", provider="model", action="connect",
        base_url="https://provider.test/v1", key="saved-key", model="org/model"))
    assert model.status_code == 200, model.json
    ready = client.get("/api/state", headers={"If-None-Match": partial.headers["ETag"]})
    assert ready.status_code == 200 and ready.json["missing_setup"] == []
    assert ready.headers["ETag"] != partial.headers["ETag"]
    assert engine.state.call_count == 1 and engine.revision.call_count > 1


def test_github_signin_admin_saves_rotation_across_replicas(web):
    from factory.main import provider_store

    _, _, engine, pool, config = web
    config.update(TF_WORKER_SECRET="g" * 32, TF_PUBLIC_URL=ORIGIN["Origin"],
                  TF_GITHUB_CLIENT_ID="mounted-id")
    def secret(name):
        return "mounted-secret" if name == "github-client-secret" else ""

    with pool.connection() as conn:
        conn.execute("DROP TABLE IF EXISTS provider_settings")
        conn.execute("TRUNCATE web_sessions,web_oauth,web_attempts,web_audit,web_tokens")
    first = provider_store(pool, config, secret)
    second = provider_store(pool, config, secret)
    app_a, app_b = create_app(engine, pool, config, first), create_app(engine, pool, config, second)
    admin = app_a.test_client()
    csrf = login(admin)
    initial = admin.get("/api/providers")
    signin = initial.json["signin"]
    assert signin["version"] == 0 and signin["mounted"] and signin["configured"]
    assert signin["state"] == "Mounted" and signin["fields"] == {"client_id": "mounted-id"}
    assert signin["callback"] == ORIGIN["Origin"] + "/auth/github/callback"
    assert b"mounted-secret" not in initial.data
    before = initial.json["github"]
    for name in ("read", "write"):
        denied = app_a.test_client()
        denied_csrf = login(denied, name)
        assert denied.get("/api/providers").status_code == 403
        assert denied.post("/api/providers", headers=ORIGIN, data=dict(
            csrf=denied_csrf, provider="signin", action="save", version="0",
            client_id="other", client_secret="other-secret")).status_code == 403
    admin_b = app_b.test_client()
    login(admin_b)
    incomplete = admin.post("/api/providers", headers=ORIGIN, data=dict(
        csrf=csrf, provider="signin", action="save", version="0", client_id="client-one"))
    assert incomplete.status_code == 400
    assert admin_b.get("/api/providers").json["signin"]["version"] == 0
    saved = admin.post("/api/providers", headers=ORIGIN, data=dict(
        csrf=csrf, provider="signin", action="save", version="0",
        client_id="client-one", client_secret="secret-one"))
    assert saved.status_code == 200 and b"secret-one" not in saved.data, saved.json
    assert saved.json["signin"]["version"] == 1 and saved.json["signin"]["state"] == "Saved"
    assert saved.json["signin"]["configured"] and not saved.json["signin"]["mounted"]
    assert saved.json["signin"]["fields"] == {"client_id": "client-one"}
    assert saved.json["github"] == before
    seen = admin_b.get("/api/providers").json["signin"]
    assert seen["version"] == 1 and seen["fields"]["client_id"] == "client-one"
    assert second.signin()["secret"] == "secret-one"
    stale = admin.post("/api/providers", headers=ORIGIN, data=dict(
        csrf=csrf, provider="signin", action="save", version="0",
        client_id="stale", client_secret="stale-secret"))
    assert stale.status_code == 400 and "Reload" in stale.json["error"]
    assert second.signin()["version"] == 1 and second.signin()["secret"] == "secret-one"
    blank = admin.post("/api/providers", headers=ORIGIN, data=dict(
        csrf=csrf, provider="signin", action="save", version="1",
        client_id="client-two", client_secret=""))
    assert blank.status_code == 400 and second.signin()["secret"] == "secret-one"
    rotated = admin.post("/api/providers", headers=ORIGIN, data=dict(
        csrf=csrf, provider="signin", action="save", version="1",
        client_id="client-two", client_secret="secret-two"))
    assert rotated.status_code == 200 and rotated.json["signin"]["version"] == 2
    assert admin_b.get("/api/providers").json["signin"]["fields"]["client_id"] == "client-two"
    assert second.signin()["secret"] == "secret-two"
    with pool.connection() as conn:
        row = conn.execute("SELECT payload FROM provider_settings").fetchone()
        stored = bytes(row["payload"] or b"")
        assert b"secret-one" not in stored and b"secret-two" not in stored


def test_github_signin_stale_callback_and_disable(web, monkeypatch):
    from factory.main import provider_store

    _, _, engine, pool, config = web
    config.update(TF_WORKER_SECRET="g" * 32, TF_PUBLIC_URL=ORIGIN["Origin"],
                  TF_ALLOWED_LOGINS="alice", TF_GITHUB_ADMIN="ALICE")
    with pool.connection() as conn:
        conn.execute("DROP TABLE IF EXISTS provider_settings")
        conn.execute("TRUNCATE web_sessions,web_oauth,web_attempts,web_audit,web_tokens")
    providers = provider_store(pool, config, lambda _: "")
    app = create_app(engine, pool, config, providers)
    admin = app.test_client()
    csrf = login(admin)
    saved = admin.post("/api/providers", headers=ORIGIN, data=dict(
        csrf=csrf, provider="signin", action="save", version="0",
        client_id="client-one", client_secret="secret-one"))
    assert saved.status_code == 200
    browser = app.test_client()
    start = browser.get("/auth/github")
    query = parse_qs(urlsplit(start.location).query)
    assert query["client_id"] == ["client-one"]
    assert query["redirect_uri"] == [ORIGIN["Origin"] + "/auth/github/callback"]
    callback = "/auth/github/callback?code=c&state=" + query["state"][0]
    token = secrets.token_hex(16)
    rotated = []

    def exchange(url, data, headers):
        challenge = hashlib.sha256(data["code_verifier"].encode()).digest()
        assert base64.urlsafe_b64encode(challenge).decode().rstrip("=") == query["code_challenge"][0]
        if not rotated:
            assert data["client_id"] == "client-one" and data["client_secret"] == "secret-one"
            changed = admin.post("/api/providers", headers=ORIGIN, data=dict(
                csrf=csrf, provider="signin", action="save", version="1",
                client_id="client-two", client_secret="secret-two"))
            assert changed.status_code == 200
            rotated.append(changed.json["signin"]["version"])
        else:
            assert data["client_id"] == "client-two" and data["client_secret"] == "secret-two"
        return httpx.Response(200, json={"access_token": token}, request=httpx.Request("POST", url))

    monkeypatch.setattr(httpx, "post", exchange)
    monkeypatch.setattr(httpx, "get", lambda url, headers: httpx.Response(
        200, json={"login": "Alice"}, request=httpx.Request("GET", url)))
    refused = browser.get(callback)
    assert refused.status_code == 400 and rotated == [2]
    assert browser.get("/api/state").status_code == 401
    start = browser.get("/auth/github")
    query = parse_qs(urlsplit(start.location).query)
    assert query["client_id"] == ["client-two"]
    signed = browser.get("/auth/github/callback?code=c&state=" + query["state"][0])
    assert signed.status_code == 303
    state = browser.get("/api/state")
    assert state.json["role"] == "admin" and state.json["comment_author"] == "Alice"
    before = admin.get("/api/providers").json
    disabled = admin.post("/api/providers", headers=ORIGIN, data=dict(
        csrf=csrf, provider="signin", action="disable", version=str(before["signin"]["version"])))
    assert disabled.status_code == 200
    assert disabled.json["signin"]["state"] == "Disabled" and not disabled.json["signin"]["configured"]
    assert browser.get("/api/state").status_code == 401
    assert admin.get("/api/state").status_code == 200
    assert browser.get("/auth/github").status_code == 404
    with pool.connection() as conn:
        rows = conn.execute("SELECT login,github FROM web_sessions").fetchall()
    assert len(rows) == 1 and rows[0]["login"] == "root" and rows[0]["github"] is None


def test_github_signin_disable_requires_local_admin(web, tmp_path):
    from factory.main import provider_store
    from factory.providers import InvalidSetup

    _, _, _, pool, config = web
    empty = tmp_path / "empty"
    empty.mkdir()
    config.update(TF_WORKER_SECRET="g" * 32, TF_PUBLIC_URL=ORIGIN["Origin"],
                  TF_SECRETS_DIR=str(empty), TF_ADMIN_USER="", TF_ADMIN_PASSWORD="")
    with pool.connection() as conn:
        conn.execute("DROP TABLE IF EXISTS provider_settings")
    providers = provider_store(pool, config, lambda _: "")
    providers.update(dict(provider="signin", action="save", version="0",
                          client_id="client", client_secret="secret"))
    with pytest.raises(InvalidSetup, match="local administrator"):
        providers.update(dict(provider="signin", action="disable", version="1"))
    assert providers.signin()["version"] == 1 and providers.signin()["configured"]


def test_legacy_signin_migration_bumps_version_and_nulls_old_column(web):
    from cryptography.fernet import Fernet
    from factory.main import provider_store

    _, _, _, pool, config = web
    key = "m" * 32
    config.update(TF_WORKER_SECRET=key, TF_PUBLIC_URL=ORIGIN["Origin"])
    box = Fernet(base64.urlsafe_b64encode(hashlib.sha256(b"factory/providers/v1\0" + key.encode()).digest()))
    with pool.connection() as conn:
        conn.execute("DROP TABLE IF EXISTS provider_settings")
        conn.execute("""CREATE TABLE provider_settings (
            singleton boolean PRIMARY KEY CHECK(singleton), version bigint, payload bytea,
            signin_version bigint NOT NULL DEFAULT 0, signin_payload bytea)""")
        conn.execute("INSERT INTO provider_settings VALUES (true, 2, %s, 3, %s)", (
            box.encrypt(json.dumps({"tickets": "github"}).encode()),
            box.encrypt(json.dumps({"enabled": True, "client_id": "old-id", "secret": "old-sec"}).encode()),
        ))
    providers = provider_store(pool, config, lambda _: "")
    ver, changes = providers.read()
    assert ver == 3 and changes["signin"] == {"version": 3, "enabled": True, "client_id": "old-id", "secret": "old-sec"}
    assert providers.signin()["configured"] and providers.signin()["client_id"] == "old-id"
    with pool.connection() as conn:
        row = conn.execute("SELECT version, signin_payload FROM provider_settings").fetchone()
    assert row["version"] == 3 and row["signin_payload"] is None


@pytest.mark.parametrize(
    ("configured", "expected"),
    [(" v0.3.1 ", "v0.3.1"), (None, "dev"), ("", "dev"), ("   ", "dev")],
)
def test_state_version_from_config(web, configured, expected):
    _, node, _, _, config = web
    if configured is None:
        config.pop("TF_VERSION", None)
    else:
        config["TF_VERSION"] = configured
    client = node()
    login(client)
    state = client.get("/api/state")
    assert state.json["version"] == expected


def test_api_tokens_and_mounted_auth(web, tmp_path):
    client, node, engine, pool, config = web
    csrf = login(client)
    (tmp_path / "api-tokens").write_text("mounted:viewer:tf_mounted_secret\n")
    created = {}
    for name, role in (("ci", "member"), ("view", "viewer"), ("ops", "admin")):
        response = client.post("/api/tokens", headers=ORIGIN, data=dict(csrf=csrf, name=name, role=role))
        assert response.status_code == 200
        created[name] = response.json["token"]
        assert created[name].startswith("tf_")
        assert response.json["role"] == role
        assert response.json["id"] == hashlib.sha256(created[name].encode()).hexdigest()
    listed = client.get("/api/tokens")
    assert listed.status_code == 200 and {t["name"] for t in listed.json["tokens"]} == {"ci", "view", "ops"}
    assert all(token not in listed.get_data(as_text=True) for token in created.values())
    with pool.connection() as conn:
        stored = conn.execute("SELECT token_hash,name,role FROM web_tokens").fetchall()
    assert {r["name"] for r in stored} == {"ci", "view", "ops"}
    assert all(token not in str(stored) for token in created.values())
    assert {r["token_hash"] for r in stored} == {hashlib.sha256(t.encode()).hexdigest() for t in created.values()}

    def bearer(token, path="/api/state"):
        return client.get(path, headers={"Authorization": "Bearer " + token})
    for token, role in ((created["view"], "viewer"), (created["ci"], "member"), (created["ops"], "admin")):
        response = bearer(token)
        assert response.status_code == 200 and response.json["role"] == role
        assert bearer(token, "/api/settings").status_code == (200 if role == "admin" else 403)
    assert client.post("/api/retry?t=8", headers={"Authorization": "Bearer " + created["view"]}).status_code == 403
    assert client.post("/api/retry?t=8", headers={"Authorization": "Bearer " + created["ci"]}).status_code == 200
    assert engine.action.call_args.args[:2] == ("retry", 8) and engine.action.call_args.args[3] == "ci"
    assert client.post("/api/pause", headers={"Authorization": "Bearer " + created["ci"]}).status_code == 403
    assert client.post("/api/pause", headers={"Authorization": "Bearer " + created["ops"]}).status_code == 200
    denied = client.get("/api/state?token=" + created["ops"])
    assert denied.status_code == 401 and denied.json["error"] == "Bearer token required."
    assert client.get("/api/state?access_token=" + created["ops"]).status_code == 401
    assert client.get("/api/state", headers={"Authorization": "Bearer tf_nope"}).status_code == 401
    basic = client.get("/api/state", headers={"Authorization": "Basic " + created["ops"]})
    assert basic.status_code == 401 and basic.json["error"] == "Bearer token required."
    revoked = client.post("/api/tokens/revoke", headers=ORIGIN, data=dict(csrf=csrf, id=created["view"]))
    assert revoked.status_code == 200
    assert bearer(created["view"]).status_code == 401
    mounted_client = node()
    mounted_response = mounted_client.get("/api/state", headers={"Authorization": "Bearer " + "tf_mounted_secret"})
    assert mounted_response.status_code == 200 and mounted_response.json["role"] == "viewer"
    assert mounted_client.get("/api/settings", headers={"Authorization": "Bearer tf_mounted_secret"}).status_code == 403
    with pool.connection() as conn:
        audit = conn.execute("SELECT actor,action,outcome FROM web_audit").fetchall()
    rows = {(r["actor"], r["action"], r["outcome"]) for r in audit}
    assert ("ci", "retry", "ok") in rows
    assert ("root", "create_token", "ok") in rows and ("root", "revoke_token", "ok") in rows


def test_mcp_tools_roles_and_audit(web, tmp_path):
    _, node, engine, pool, config = web
    (tmp_path / "api-tokens").write_text("adm:admin:tf_admin\nmem:member:tf_member\nview:viewer:tf_viewer\n")
    client = node()

    def rpc(token, method, params=None, rid=1):
        payload = {"jsonrpc": "2.0", "id": rid, "method": method}
        if params is not None:
            payload["params"] = params
        return client.post("/mcp", json=payload, headers={"Authorization": "Bearer " + token})

    def call(token, name, arguments=None):
        return rpc(token, "tools/call", {"name": name, "arguments": arguments or {}})

    def text(response):
        return json.loads(response.json["result"]["content"][0]["text"])

    init = rpc("tf_admin", "initialize", {"protocolVersion": "2024-11-05"})
    assert init.status_code == 200 and init.json["result"]["protocolVersion"] == "2024-11-05"
    assert "tools" in init.json["result"]["capabilities"] and init.json["result"]["serverInfo"]["name"] == "tiny-factory"
    note = client.post("/mcp", json={"jsonrpc": "2.0", "method": "notifications/initialized"},
                       headers={"Authorization": "Bearer " + "tf_admin"})
    assert note.status_code == 202
    tools = rpc("tf_viewer", "tools/list").json["result"]["tools"]
    assert {t["name"] for t in tools} == {"get_state", "get_ticket", "get_output", "get_settings",
                                          "ticket_action", "factory_control", "update_settings", "eval_action"}
    assert all(t["inputSchema"]["type"] == "object" for t in tools)
    engine.state.return_value = {"tickets": [{"number": 8, "status": "pr_open"}, {"number": 9, "status": "failed"}], "now": 123}
    state = text(call("tf_viewer", "get_state", {"status": "failed"}))
    assert [t["number"] for t in state["tickets"]] == [9] and "now" not in state
    assert text(call("tf_viewer", "get_ticket", {"number": 8}))["status"] == "pr_open"
    engine.output.return_value = [{"seq": 2, "text": "line"}]
    assert text(call("tf_viewer", "get_output", {"ticket": 8, "after": 1})) == {
        "lines": [{"seq": 2, "text": "line"}], "next": 2}
    assert call("tf_viewer", "ticket_action", {"action": "retry", "number": 8}).json["error"]["message"] == "Your account has read-only access."
    assert call("tf_member", "factory_control", {"action": "pause"}).json["error"]["message"] == "Administrator access is required."
    assert call("tf_member", "update_settings", {"max_concurrent": 2}).json["error"]["message"] == "Administrator access is required."
    assert text(call("tf_member", "ticket_action", {"action": "retry", "number": 8}))["ok"] is True
    assert engine.action.call_args.args[:2] == ("retry", 8) and engine.action.call_args.args[3] == "mem"
    assert text(call("tf_admin", "factory_control", {"action": "pause"}))["ok"] is True
    assert engine.action.call_args.args[:2] == ("pause", None)
    assert text(call("tf_admin", "update_settings", {"max_concurrent": 2, "spend_limit_usd": 3}))["ok"] is True
    assert engine.action.call_args.args[0] == "settings" and engine.action.call_args.args[2]["max_concurrent"] == 2
    assert rpc("tf_admin", "nope").json["error"]["code"] == -32601
    assert call("tf_admin", "nope").json["error"]["code"] == -32601
    assert client.post("/mcp", json={"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {}},
                       headers={"Authorization": "Bearer " + "tf_admin"}).json["error"]["code"] == -32602
    assert call("tf_admin", "ticket_action", {"action": "bogus", "number": 8}).json["error"]["code"] == -32602
    assert call("tf_admin", "get_ticket", {}).json["error"]["code"] == -32602
    engine.state.side_effect = RuntimeError("boom")
    assert call("tf_admin", "get_state").json["error"]["code"] == -32603
    engine.state.side_effect = None
    engine.state.return_value = {"tickets": [{"number": 8, "status": "pr_open"}], "now": 123}

    providers = Mock()
    providers.status.return_value = {"model": {"key": "secret-key", "token": "secret-token",
                                               "key_present": True, "fields": {"base_url": "https://example.test"}}}
    sanitized = create_app(engine, pool, config, providers).test_client()
    response = sanitized.post("/mcp", json={"jsonrpc": "2.0", "id": 3, "method": "tools/call",
                                            "params": {"name": "get_settings", "arguments": {}}},
                              headers={"Authorization": "Bearer " + "tf_admin"})
    data = json.loads(response.json["result"]["content"][0]["text"])
    assert data["repo"] == "org/project" and data["settings"]["repo"] == "org/project"
    assert data["providers"]["model"]["key_present"] is True
    assert b"secret-key" not in response.data and b"secret-token" not in response.data
    with pool.connection() as conn:
        audit = conn.execute("SELECT actor,action,outcome FROM web_audit").fetchall()
    rows = {(r["actor"], r["action"], r["outcome"]) for r in audit}
    assert ("mem", "retry", "ok") in rows and ("adm", "pause", "ok") in rows and ("adm", "settings", "ok") in rows


def test_run_trace_redacts_and_requires_member(web, tmp_path):
    from factory.store import Store

    _, node, engine, pool, _ = web
    engine.run_trace = Store(pool).run_trace
    (tmp_path / "api-tokens").write_text("mounted:member:tf_mounted_secret\n")
    (tmp_path / "github-client-secret").write_text("mounted-client-secret\n")
    client = node()
    login(client, "write")
    admin = node()
    login(admin)
    viewer = node()
    login(viewer, "read")
    anonymous = node()
    with pool.connection() as conn:
        conn.execute("DELETE FROM inbox WHERE number=88")
        conn.execute("DELETE FROM logs WHERE ticket=88")
        conn.execute("DELETE FROM jobs WHERE ticket=88")
        conn.execute("INSERT INTO inbox(number,data) VALUES (88,%s::jsonb)", (json.dumps({
            "number": 88, "title": "Trace ticket", "body": "Fix trace", "status": "pr_open",
            "run": 1, "ticket_url": "https://example.test/88", "started_by": "alex",
            "created_at": 100, "updated_at": 200, "cost_usd": 1.5,
            "tested": ["ran `pytest`: ok"], "impact": "low", "review": {"verdict": "approve", "findings": []},
            "secret": "raw-ticket-secret", "task": {"prompt": "raw-task-secret"},
        }),))
        job_id = conn.execute(
            "INSERT INTO jobs(ticket,spent,result,source,grant_hash,task,meta) VALUES (88,1.25,%s::jsonb,%s,%s,%s::jsonb,%s::jsonb) RETURNING id",
            (json.dumps({"status": "pr", "summary": "raw-summary-secret", "files": {"README.md": "raw-file-secret"},
                         "checks": ["pytest"], "tested": ["ran `pytest`: ok"], "impact": "low",
                         "impact_reasons": ["small"], "review": {"verdict": "approve", "findings": ["clean"]}}),
             b"raw-source-secret", "raw-grant-secret", json.dumps({"prompt": "raw-task-secret"}),
             json.dumps({"secret": "raw-meta-secret"}))
        ).fetchone()["id"]
        token_a = "gh" + "p_" + "tokenvalue"
        token_b = "gh" + "o_" + "secretvalue"
        token_c = "github_" + "pat_" + "secretvalue"
        token_d = "sk-" + "secretvalue"
        bodies = [
            ("run", token_a),
            ("agent", f"{token_b}123 and {token_c}"),
            ("agent", f"{token_d} and mounted-client-secret and tf_mounted_secret"),
            ("gate", f"login pass and {token_a}"),
        ]
        for offset, (kind, body) in enumerate(bodies):
            conn.execute("INSERT INTO logs(ticket,run,at,kind,body) VALUES (88,%s,%s,%s,%s)",
                         (job_id, 1000 + offset, kind, body))
    try:
        response = client.get("/api/runs/88/1/trace")
        assert response.status_code == 200
        data = response.json
        assert data["run"] == 1
        assert data["ticket"]["number"] == 88 and data["ticket"]["title"] == "Trace ticket"
        assert data["checks"] == ["pytest"] and data["tested"] == ["ran `pytest`: ok"]
        assert data["impact"] == "low" and data["review"] == {"verdict": "approve", "findings": ["clean"]}
        assert data["cost_usd"] == 1.5 and data["spend"] == 1.25 and data["status"] == "pr"
        assert [line["kind"] for line in data["logs"]] == ["run", "agent", "agent", "gate"]
        assert [line["seq"] for line in data["logs"]] == sorted(line["seq"] for line in data["logs"])
        text = response.get_data(as_text=True)
        for secret in (token_a, token_b, token_c, token_d, "mounted-client-secret",
                       "tf_mounted_secret", "raw-source-secret", "raw-grant-secret",
                       "raw-task-secret", "raw-meta-secret", "raw-ticket-secret", "raw-summary-secret",
                       "raw-file-secret", "login pass"):
            assert secret not in text
        assert "[redacted]" in data["logs"][0]["text"] and "[redacted]" in data["logs"][3]["text"]
        assert admin.get("/api/runs/88/1/trace").status_code == 200
        assert viewer.get("/api/runs/88/1/trace").status_code == 403
        assert anonymous.get("/api/runs/88/1/trace").status_code == 401
        assert client.get("/api/runs/999/1/trace").status_code == 404
        assert client.get("/api/runs/88/2/trace").status_code == 404
    finally:
        with pool.connection() as conn:
            conn.execute("DELETE FROM inbox WHERE number=88")
            conn.execute("DELETE FROM logs WHERE ticket=88")
            conn.execute("DELETE FROM jobs WHERE ticket=88")


def test_run_trace_prefers_run_history_metadata(web):
    from factory.store import Store

    _, node, _, pool, _ = web
    Store(pool)
    client = node()
    login(client)
    with pool.connection() as conn:
        conn.execute("DELETE FROM inbox WHERE number=89")
        conn.execute("DELETE FROM logs WHERE ticket=89")
        conn.execute("DELETE FROM jobs WHERE ticket=89")
        conn.execute("INSERT INTO inbox(number,data) VALUES (89,%s::jsonb)", (json.dumps({
            "number": 89, "title": "History", "body": "Fix", "status": "pr_open",
            "run": 1, "ticket_url": "https://example.test/89", "started_by": "alex",
            "created_at": 100, "updated_at": 300, "cost_usd": 9.0,
            "impact": "high", "review": {"verdict": "approve", "findings": []},
            "run_history": [{"run": 1, "status": "failed", "cost_usd": 1.25,
                             "impact": "medium", "verdict": "revise",
                             "started_at": 100, "ended_at": 200}],
        }),))
        job_id = conn.execute(
            "INSERT INTO jobs(ticket,spent,result,source,grant_hash,task,meta) VALUES (89,0.5,%s::jsonb,%s,%s,%s::jsonb,%s::jsonb) RETURNING id",
            (json.dumps({"status": "pr", "summary": "s", "files": {}, "impact": "high",
                         "review": {"verdict": "approve", "findings": []}}),
             b"s", "g", json.dumps({}), json.dumps({}))).fetchone()["id"]
        conn.execute("INSERT INTO logs(ticket,run,at,kind,body) VALUES (89,%s,100,'run','go')", (job_id,))
    try:
        data = client.get("/api/runs/89/1/trace").json
        assert data["status"] == "failed" and data["cost_usd"] == 1.25
        assert data["impact"] == "medium" and data["review"] == {"verdict": "revise"}
        assert data["ticket"]["status"] == "failed" and data["ticket"]["cost_usd"] == 1.25
        assert data["ticket"]["impact"] == "medium" and data["ticket"]["review"] == {"verdict": "revise"}
    finally:
        with pool.connection() as conn:
            conn.execute("DELETE FROM inbox WHERE number=89")
            conn.execute("DELETE FROM logs WHERE ticket=89")
            conn.execute("DELETE FROM jobs WHERE ticket=89")


def test_eval_case_and_suite_roles_and_mcp(web, tmp_path):
    _, node, engine, pool, config = web
    (tmp_path / "api-tokens").write_text("adm:admin:tf_admin\nmem:member:tf_member\nview:viewer:tf_viewer\n")
    engine.eval_case.return_value = {"id": 1, "ticket": 8}
    engine.update_eval_case.return_value = {"id": 1, "prompt": "edited"}
    engine.eval_suite.return_value = {"id": 1, "runs": [9]}
    engine.eval_suite_results.return_value = {"suite": {"id": 1}, "cases": [], "runs": [], "variants": []}
    admin, member, viewer = node(), node(), node()
    ac, mc, vc = login(admin), login(member, "write"), login(viewer, "read")
    fields = {"ticket": 8, "prompt": "P"}
    assert viewer.post("/api/evals/cases", headers=ORIGIN, data=dict(fields, csrf=vc)).status_code == 403
    response = member.post("/api/evals/cases", headers=ORIGIN, data=dict(fields, csrf=mc))
    assert response.status_code == 200 and response.json["case"]["id"] == 1
    assert viewer.patch("/api/evals/cases/1", headers=ORIGIN, data={"csrf": vc, "prompt": "V"}).status_code == 403
    response = member.patch("/api/evals/cases/1", headers=ORIGIN, data={"csrf": mc, "prompt": "M"})
    assert response.status_code == 200 and response.json["case"]["prompt"] == "edited"
    suite_fields = {"cases": "[1]", "spend_limit_usd": "2", "variants": '[{"model": "cpa/m", "workflow": "check: test -f README.md"}]'}
    assert member.post("/api/evals/suites", headers=ORIGIN, data=dict(suite_fields, csrf=mc)).status_code == 403
    response = admin.post("/api/evals/suites", headers=ORIGIN, data=dict(suite_fields, csrf=ac))
    assert response.status_code == 200 and response.json["suite"]["id"] == 1
    assert viewer.get("/api/evals/suites/1").json["suite"]["id"] == 1

    client = node()
    def call(token, arguments):
        payload = {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                   "params": {"name": "eval_action", "arguments": arguments}}
        return client.post("/mcp", json=payload, headers={"Authorization": "Bearer " + token})
    assert call("tf_viewer", {"action": "create_case", "ticket": 8}).json["error"]["code"] == -32601
    assert call("tf_member", {"action": "create_suite", "cases": [1], "spend_limit_usd": 2}).json["error"]["code"] == -32601
    ok = call("tf_member", {"action": "create_case", "ticket": 8})
    assert json.loads(ok.json["result"]["content"][0]["text"])["case"]["id"] == 1
    ok = call("tf_admin", {"action": "create_suite", "cases": [1], "spend_limit_usd": 2})
    assert json.loads(ok.json["result"]["content"][0]["text"])["suite"]["id"] == 1
    ok = call("tf_viewer", {"action": "get_suite", "id": 1})
    assert json.loads(ok.json["result"]["content"][0]["text"])["suite"]["id"] == 1
