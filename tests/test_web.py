import base64
import hashlib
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
            conn.execute("TRUNCATE web_sessions,web_streams,web_oauth,web_attempts,web_audit")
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
    assert client.get("/api/stream", headers={"Origin": "null"}).status_code == 403
    other = node()
    login(other, "read")
    with client.get("/api/stream?ticket=8", headers={"Last-Event-ID": "3"}) as response:
        assert b"event: output\nid: 4" in next(response.response)
        engine.output.assert_called_with(8, 3)
        assert b"event: tickets" in next(response.response)
        assert b"event: online" in next(response.response)
        assert other.get("/api/state").json["online"] == ["root"]
    assert other.get("/api/state").json["online"] == []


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
        200, json={"login": "Alice"}, request=httpx.Request("GET", url)))
    assert other.get(path).status_code == 303
    assert client.get(path).status_code == 400
    state = other.get("/api/state")
    assert state.json["comment_author"] == "Alice" and state.json["role"] == role
    assert other.get("/api/settings").status_code == (200 if role == "admin" else 403)
    assert fixture_token.encode() not in state.data
    with pool.connection() as conn:
        assert fixture_token.encode() not in conn.execute("SELECT github FROM web_sessions").fetchone()["github"]
    assert other.post("/api/message", headers=ORIGIN, data=dict(csrf=state.json["csrf"], number=8)).json["ok"]
    assert engine.action.call_args.kwargs["token"] == fixture_token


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

def test_github_signin_admin_saves_rotation_across_replicas(web):
    from factory.main import provider_store

    _, _, engine, pool, config = web
    config.update(TF_WORKER_SECRET="g" * 32, TF_PUBLIC_URL=ORIGIN["Origin"],
                  TF_GITHUB_CLIENT_ID="mounted-id")
    def secret(name):
        return "mounted-secret" if name == "github-client-secret" else ""

    with pool.connection() as conn:
        conn.execute("DROP TABLE IF EXISTS provider_settings")
        conn.execute("TRUNCATE web_sessions,web_streams,web_oauth,web_attempts,web_audit")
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
        row = conn.execute("SELECT payload,signin_payload FROM provider_settings").fetchone()
        stored = bytes(row["payload"] or b"") + bytes(row["signin_payload"] or b"")
        assert b"secret-one" not in stored and b"secret-two" not in stored


def test_github_signin_stale_callback_and_disable(web, monkeypatch):
    from factory.main import provider_store

    _, _, engine, pool, config = web
    config.update(TF_WORKER_SECRET="g" * 32, TF_PUBLIC_URL=ORIGIN["Origin"],
                  TF_ALLOWED_LOGINS="alice", TF_GITHUB_ADMIN="ALICE")
    with pool.connection() as conn:
        conn.execute("DROP TABLE IF EXISTS provider_settings")
        conn.execute("TRUNCATE web_sessions,web_streams,web_oauth,web_attempts,web_audit")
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
    providers.update_signin(dict(provider="signin", action="save", version="0",
                                 client_id="client", client_secret="secret"))
    with pytest.raises(InvalidSetup, match="local administrator"):
        providers.update_signin(dict(provider="signin", action="disable", version="1"))
    assert providers.signin()["version"] == 1 and providers.signin()["configured"]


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


def test_github_membership_grant_revoke_rename_replicas_and_restart(server, tmp_path, monkeypatch):
    from factory.engine import Engine
    from factory.store import Store

    (tmp_path / "admin-login").write_text("root:pass\n")
    (tmp_path / "team-logins").write_text("read:viewer:pass\nwrite:member:pass\n")
    (tmp_path / "github-client-secret").write_text("synthetic")
    config = dict(TF_SECRETS_DIR=str(tmp_path), TF_ORIGINS=ORIGIN["Origin"], TF_REPO="org/project",
                  TF_ALLOWED_LOGINS="alex,bob", TF_GITHUB_ADMIN="alex",
                  TF_GITHUB_CLIENT_ID="client", TF_PUBLIC_URL=ORIGIN["Origin"])
    with ConnectionPool(server, kwargs={"row_factory": dict_row}) as pool:
        with pool.connection() as conn:
            conn.execute("DROP TABLE IF EXISTS web_streams, web_sessions, web_oauth, web_attempts, web_audit")
            conn.execute("DROP TABLE IF EXISTS github_members, meta, inbox, jobs")
        engine = Engine(Store(pool), None, None, None, None, config)
        app_a, app_b = create_app(engine, pool, config), create_app(engine, pool, config)
        admin, admin_b = app_a.test_client(), app_b.test_client()
        csrf = login(admin, "root")
        login(admin_b, "root")
        initial = admin.get("/api/settings").json
        assert initial["signin"]["configured"] and initial["membership_revision"] >= 1
        assert {m["login"]: m["source"] for m in initial["members"]} == {"alex": "admin", "bob": "deployment"}
        assert admin.post("/api/settings", headers=ORIGIN, data=dict(csrf=csrf, people="carol, ")).json["ok"]
        for name in ("read", "write"):
            denied = app_a.test_client()
            denied_csrf = login(denied, name)
            for route in ("/api/members/grant", "/api/members/revoke"):
                assert denied.post(route, headers=ORIGIN, data=dict(
                    csrf=denied_csrf, login="bob", confirm="true", membership_revision="1")).status_code == 403

        current = {"login": "carol", "id": 303}

        def exchange(url, data, headers):
            return httpx.Response(200, json={"access_token": "fixture-token"}, request=httpx.Request("POST", url))

        def get_user(url, headers):
            return httpx.Response(200, json=current, request=httpx.Request("GET", url))

        monkeypatch.setattr(httpx, "post", exchange)
        monkeypatch.setattr(httpx, "get", get_user)

        def oauth(client, login, github_id):
            current.update(login=login, id=github_id)
            start = client.get("/auth/github")
            query = parse_qs(urlsplit(start.location).query)
            return client.get("/auth/github/callback?code=c&state=" + query["state"][0])

        rev = admin.get("/api/settings").json["membership_revision"]
        refused = admin.post("/api/members/grant", headers=ORIGIN, data=dict(
            csrf=csrf, login="carol", confirm="true", membership_revision=rev)).json
        assert not refused["ok"] and "sign in once" in refused["error"]
        browser_a, browser_b = app_a.test_client(), app_b.test_client()
        assert oauth(browser_a, "carol", 303).status_code == 403
        state = admin.get("/api/settings").json
        carol = next(m for m in state["members"] if m["login"] == "carol")
        assert carol["state"] == "pending" and carol["github_id"] == 303
        rev = state["membership_revision"]
        stale = admin.post("/api/members/grant", headers=ORIGIN, data=dict(
            csrf=csrf, login="carol", confirm="true", membership_revision=rev - 1)).json
        assert not stale["ok"] and "Reload" in stale["error"]
        granted = admin.post("/api/members/grant", headers=ORIGIN, data=dict(
            csrf=csrf, login="carol", confirm="true", membership_revision=rev))
        assert granted.json["ok"] and granted.json["membership_revision"] == rev + 1
        assert oauth(browser_b, "carol", 303).status_code == 303
        assert browser_b.get("/api/state").json["comment_author"] == "carol"
        assert oauth(browser_a, "carol-new", 303).status_code == 303
        renamed = next(m for m in admin.get("/api/settings").json["members"] if m["github_id"] == 303)
        assert renamed["login"] == "carol-new" and "carol" in renamed["aliases"]
        assert browser_b.get("/api/state").status_code == 200
        attacker = app_b.test_client()
        assert oauth(attacker, "carol", 999).status_code == 403
        assert oauth(attacker, "carol-new", 999).status_code == 403

        import time
        now = int(time.time())
        with engine.store.lock(8) as conn:
            engine.store.save(conn, dict(number=8, title="Merge", body="", created_at=now, updated_at=now,
                                         status="merging", started_by="bob", run=1, head_sha="a" * 40,
                                         approval=dict(sha="a" * 40, actor="carol", pr=8, at=now), messages=[]))
        rev = admin.get("/api/settings").json["membership_revision"]
        revoked = admin_b.post("/api/members/revoke", headers=ORIGIN, data=dict(
            csrf=login(admin_b, "root"), login="carol-new", confirm="true", membership_revision=rev))
        assert revoked.json["ok"]
        assert browser_a.get("/api/state").status_code == 401
        assert browser_b.get("/api/state").status_code == 401
        assert oauth(browser_b, "carol-new", 303).status_code == 403
        with engine.store.lock(8) as conn:
            ticket = engine.store.ticket(conn, 8)
            assert "approval" not in ticket and ticket["status"] == "waiting_ci"
        with pool.connection() as conn:
            assert next(m for m in engine.store.members(conn) if m["github_id"] == 303)["state"] == "revoked"
        state = admin.get("/api/settings").json
        assert next(m for m in state["members"] if m["login"] == "alex")["state"] == "member"
        assert next(m for m in state["members"] if m["login"] == "bob")["state"] == "member"
        admin_revoke = admin.post("/api/members/revoke", headers=ORIGIN, data=dict(
            csrf=csrf, login="alex", confirm="true", membership_revision=state["membership_revision"])).json
        assert not admin_revoke["ok"] and "administrator" in admin_revoke["error"]
        stale = admin.post("/api/members/revoke", headers=ORIGIN, data=dict(
            csrf=csrf, login="bob", confirm="true", membership_revision=state["membership_revision"] - 1)).json
        assert not stale["ok"] and "Reload" in stale["error"]
        assert admin.post("/api/members/revoke", headers=ORIGIN, data=dict(
            csrf=csrf, login="bob", confirm="true", membership_revision=state["membership_revision"])).json["ok"]
        restarted = Engine(Store(pool), None, None, None, None, config)
        with pool.connection() as conn:
            rows = {r["login"]: r["state"] for r in restarted.store.members(conn)}
        assert rows["bob"] == "revoked" and rows["alex"] == "member"


def test_member_grant_revoke_stale(server, tmp_path):
    from factory.engine import Engine
    from factory.store import Store

    (tmp_path / "admin-login").write_text("root:pass\n")
    (tmp_path / "github-client-secret").write_text("synthetic")
    config = dict(TF_SECRETS_DIR=str(tmp_path), TF_ORIGINS=ORIGIN["Origin"], TF_REPO="org/project",
                  TF_ALLOWED_LOGINS="alex,bob", TF_GITHUB_ADMIN="alex",
                  TF_GITHUB_CLIENT_ID="client", TF_PUBLIC_URL=ORIGIN["Origin"])
    with ConnectionPool(server, kwargs={"row_factory": dict_row}) as pool:
        with pool.connection() as conn:
            conn.execute("DROP TABLE IF EXISTS web_streams, web_sessions, web_oauth, web_attempts, web_audit")
            conn.execute("DROP TABLE IF EXISTS meta, inbox, jobs")
        engine = Engine(Store(pool), None, None, None, None, config)
        app = create_app(engine, pool, config)
        admin = app.test_client()
        csrf = login(admin, "root")
        with pool.connection() as conn, conn.transaction():
            engine.store.resolve_member(conn, "carol", 303, "alex")
        state = admin.get("/api/settings").json
        rev = state["membership_revision"]
        assert next(m for m in state["members"] if m["login"] == "carol")["state"] == "pending"
        unconfirmed = admin.post("/api/members/grant", headers=ORIGIN, data=dict(
            csrf=csrf, login="carol", membership_revision=rev)).json
        assert not unconfirmed["ok"] and "Confirm" in unconfirmed["error"]
        stale = admin.post("/api/members/grant", headers=ORIGIN, data=dict(
            csrf=csrf, login="carol", confirm="true", membership_revision=rev - 1)).json
        assert not stale["ok"] and "Reload" in stale["error"]
        granted = admin.post("/api/members/grant", headers=ORIGIN, data=dict(
            csrf=csrf, login="carol", confirm="true", membership_revision=rev)).json
        assert granted["ok"] and granted["membership_revision"] == rev + 1
        stale = admin.post("/api/members/revoke", headers=ORIGIN, data=dict(
            csrf=csrf, login="carol", confirm="true", membership_revision=rev)).json
        assert not stale["ok"] and "Reload" in stale["error"]
        revoked = admin.post("/api/members/revoke", headers=ORIGIN, data=dict(
            csrf=csrf, login="carol", confirm="true", membership_revision=rev + 1)).json
        assert revoked["ok"] and revoked["membership_revision"] == rev + 2
        assert next(m for m in revoked["members"] if m["login"] == "carol")["state"] == "revoked"
        admin_revoke = admin.post("/api/members/revoke", headers=ORIGIN, data=dict(
            csrf=csrf, login="alex", confirm="true", membership_revision=rev + 2)).json
        assert not admin_revoke["ok"] and "administrator" in admin_revoke["error"]


def test_member_identity_rename(server, tmp_path, monkeypatch):
    from factory.engine import Engine
    from factory.store import Store

    (tmp_path / "admin-login").write_text("root:pass\n")
    (tmp_path / "github-client-secret").write_text("synthetic")
    config = dict(TF_SECRETS_DIR=str(tmp_path), TF_ORIGINS=ORIGIN["Origin"], TF_REPO="org/project",
                  TF_ALLOWED_LOGINS="alex", TF_GITHUB_ADMIN="alex",
                  TF_GITHUB_CLIENT_ID="client", TF_PUBLIC_URL=ORIGIN["Origin"])
    with ConnectionPool(server, kwargs={"row_factory": dict_row}) as pool:
        with pool.connection() as conn:
            conn.execute("DROP TABLE IF EXISTS web_streams, web_sessions, web_oauth, web_attempts, web_audit")
            conn.execute("DROP TABLE IF EXISTS meta, inbox, jobs")
        engine = Engine(Store(pool), None, None, None, None, config)
        app_a, app_b = create_app(engine, pool, config), create_app(engine, pool, config)
        admin = app_a.test_client()
        csrf = login(admin, "root")
        current = {"login": "carol", "id": 303}

        def exchange(url, data, headers):
            return httpx.Response(200, json={"access_token": "fixture-token"}, request=httpx.Request("POST", url))

        def get_user(url, headers):
            return httpx.Response(200, json=current, request=httpx.Request("GET", url))

        monkeypatch.setattr(httpx, "post", exchange)
        monkeypatch.setattr(httpx, "get", get_user)

        def oauth(client, login, github_id):
            current.update(login=login, id=github_id)
            start = client.get("/auth/github")
            query = parse_qs(urlsplit(start.location).query)
            return client.get("/auth/github/callback?code=c&state=" + query["state"][0])

        browser = app_b.test_client()
        assert oauth(browser, "carol", 303).status_code == 403
        state = admin.get("/api/settings").json
        rev = state["membership_revision"]
        assert next(m for m in state["members"] if m["login"] == "carol")["github_id"] == 303
        assert admin.post("/api/members/grant", headers=ORIGIN, data=dict(
            csrf=csrf, login="carol", confirm="true", membership_revision=rev)).json["ok"]
        assert oauth(browser, "carol", 303).status_code == 303
        assert oauth(app_a.test_client(), "carol-new", 303).status_code == 303
        renamed = next(m for m in admin.get("/api/settings").json["members"] if m["github_id"] == 303)
        assert renamed["login"] == "carol-new" and "carol" in renamed["aliases"]
        assert browser.get("/api/state").status_code == 200
        attacker = app_b.test_client()
        assert oauth(attacker, "carol", 999).status_code == 403
        assert oauth(attacker, "carol-new", 999).status_code == 403
