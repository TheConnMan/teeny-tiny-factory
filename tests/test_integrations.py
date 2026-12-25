import hashlib
import hmac
import json
import time
from uuid import NAMESPACE_URL, uuid5

import httpx
import pytest

from factory.hooks import hooks
from factory.linear import Linear
from factory.notifications import Slack
from test_engine import system


def test_only_signed_deliveries_can_schedule_a_read(system):
    (engine, _), _, _, _ = system
    store = engine.store
    client = hooks(store, "org/repo", b"one", b"two").test_client()
    assert client.get("/").status_code == client.get("/login").status_code == 404
    assert client.get("/api/state").status_code == 404
    assert client.post("/hooks/github").status_code == 403

    def post(provider, payload, key):
        raw = json.dumps(payload).encode()
        digest = hmac.digest(key, raw, hashlib.sha256).hex()
        headers = {"Linear-Signature": digest} if provider == "linear" else {"X-Hub-Signature-256": "sha256=" + digest}
        return client.post("/hooks/" + provider, data=raw, headers=headers, content_type="application/json").status_code

    event = {"repository": {"full_name": "Org/Repo"}}
    assert post("github", event, b"bad") == 403
    assert post("github", {"repository": {"full_name": "other/repo"}}, b"one") == 403
    assert not store.get("dirty")
    assert post("github", event, b"one") == 202
    before = store.get("dirty")
    assert post("github", event, b"one") == 202 and before == store.get("dirty")
    assert post("linear", {"webhookTimestamp": 0}, b"two") == 403
    assert post("linear", {"webhookTimestamp": int(time.time()*1000)}, b"two") == 202
    assert store.get("dirty") > before


def test_slack_outbox_avoids_repeated_and_rolled_back_notifications(system):
    (a, b), _, _, pool = system
    a.notifications = b.notifications = True
    a.sync()
    with pytest.raises(RuntimeError), a.store.lock(7) as c:
        a.save(c, dict(number=7, status="merged"))
        raise RuntimeError
    for node in (a, b):
        with node.store.lock(7) as c:
            node.save(c, dict(number=7, status="question", body="exclude this"))
    requests = []

    def respond(request):
        requests.append(json.loads(request.content))
        return httpx.Response(429 if len(requests) == 1 else 200, text="ok")

    slack = Slack("https://hooks.slack.com/services/A/B/C", "https://factory.test",
                  httpx.Client(transport=httpx.MockTransport(respond)))
    a.store.deliver(slack)
    b.store.deliver(slack)
    assert len(requests) == 1
    with pool.connection() as c:
        assert c.execute("UPDATE notices SET due=now() WHERE attempts=1").rowcount == 1
    b.store.deliver(slack)
    assert requests[0] == requests[1]
    assert requests[0]["text"] == "#7 needs an answer\nhttps://factory.test/t/7"
    with pool.connection() as c:
        assert not c.execute("SELECT * FROM notices").fetchall()


def test_linear_with_github_pr_and_separate_authorities(system):
    (engine, _), gh, _, pool = system
    comments = []
    now = "2026-01-01T00:00:00Z"
    actor = ["unknown"]
    issue_id = "immutable-id"

    def respond(request):
        data = json.loads(request.content)
        variables = data["variables"]
        doc = data["query"]
        if "viewer" in doc:
            result = {"viewer": {"id": "bot"}}
        elif "commentCreate" in doc:
            payload = variables["input"]
            assert payload["issueId"] == issue_id
            comments.append(dict(user={"id": "bot"}, body=payload["body"], createdAt=now))
            result = {"commentCreate": {"success": True, "comment": comments[-1]}}
        else:
            kind = next(k for k in ("issues", "history", "comments", "labels") if k + "(" in doc)
            assert variables.get("id", issue_id) == issue_id
            if kind == "issues":
                assert variables["filter"]["team"]["key"]["eq"] == "SHOP"
            more = kind == "issues" and variables["after"] is None
            nodes = dict(issues=[dict(id=issue_id, identifier="SHOP-7", title="Shop", description="task",
                                      url="https://linear.app/example/issue/SHOP-7", creator=None,
                                      createdAt=now, updatedAt=now)],
                         labels=[dict(id="label", name="teeny-tiny")],
                         history=[dict(actorId=actor[0], createdAt=now, addedLabelIds=["label"], removedLabelIds=[])],
                         comments=comments)[kind]
            page = dict(nodes=[] if more else nodes, pageInfo=dict(hasNextPage=more, endCursor="next"))
            result = {kind: page} if kind == "issues" else {"issue": {kind: page}}
        return httpx.Response(200, json={"data": result})

    engine.external = Linear("test", "SHOP", {"mapped": "alex"}, httpx.Client(transport=httpx.MockTransport(respond)))
    engine.sync()
    linear, github = engine.state()["tickets"]
    n = linear["number"]
    assert linear["identifier"] == "SHOP-7" and 2**52 <= n < 2**53 and github["number"] == 7
    assert linear["status"] == "stopped"
    actor[0] = "mapped"
    with pool.connection() as c:
        c.execute("DELETE FROM inbox WHERE number=%s", (n,))
    engine.sync()
    assert engine.state()["tickets"][0]["status"] == "queued"
    engine.action("stop", n, {}, "alex")
    engine.action("message", n, {"id": "msg", "text": "Keep it"}, "alex", token="github-only")
    assert len(comments) == 1 and "github-only" not in comments[0]["body"]
    engine.action("stop", n, {}, "alex")
    gh.branch = f"teeny-tiny/{n}-1"
    gh.git("branch", gh.branch)
    gh.created = True
    engine.sync()
    assert engine.state()["tickets"][0]["pr_number"] == 9
    assert "pr_number" not in engine.state()["tickets"][1]


def test_linear_personal_account_distinguishes_owner_and_factory(system):
    (engine, _), _, _, pool = system
    issue_id = "personal-issue-id"
    owner_id = "brian-linear-id"
    comments = []
    tick = [0]

    def stamp():
        tick[0] += 1
        return f"2026-01-01T00:00:{tick[0]:02d}Z"

    def respond(request):
        data = json.loads(request.content)
        variables = data["variables"]
        doc = data["query"]
        if "viewer" in doc:
            result = {"viewer": {"id": owner_id}}
        elif "commentCreate" in doc:
            payload = variables["input"]
            comments.append(dict(id=payload["id"], user={"id": owner_id, "displayName": "Brian"},
                                 body=payload["body"], createdAt=stamp()))
            result = {"commentCreate": {"success": True, "comment": comments[-1]}}
        else:
            kind = next(k for k in ("issues", "history", "comments", "labels") if k + "(" in doc)
            nodes = dict(
                issues=[dict(id=issue_id, identifier="SHOP-9", title="Personal", description="task",
                             url="https://linear.app/example/issue/SHOP-9",
                             creator={"id": owner_id, "displayName": "Brian"},
                             createdAt="2026-01-01T00:00:00Z", updatedAt="2026-01-01T00:00:00Z")],
                labels=[dict(id="label", name="teeny-tiny")],
                history=[dict(actorId=owner_id, createdAt="2026-01-01T00:00:00Z",
                              addedLabelIds=["label"], removedLabelIds=[])],
                comments=comments,
            )[kind]
            page = dict(nodes=nodes, pageInfo=dict(hasNextPage=False, endCursor=None))
            result = {kind: page} if kind == "issues" else {"issue": {kind: page}}
        return httpx.Response(200, json={"data": result})

    engine.external = Linear("personal-key", "SHOP", {owner_id: "alex"},
                             httpx.Client(transport=httpx.MockTransport(respond)))
    engine.sync()
    ticket = engine.state()["tickets"][0]
    n = ticket["number"]
    assert ticket["status"] == "stopped"
    assert ticket["messages"][0]["name"] == "alex"

    # Factory run comment (question) posted via owner's key restores state and never loops.
    run_marker = "<!-- tf:run:1:question -->"
    engine.external.comment(issue_id, run_marker + "\nWhich port?", run_marker)
    with pool.connection() as c:
        c.execute("DELETE FROM inbox WHERE number=%s", (n,))
    engine.sync()
    ticket = engine.state()["tickets"][0]
    assert ticket["status"] == "question" and ticket["question"] == "Which port?"
    assert ticket["messages"][-1]["who"] == "agent" and ticket["messages"][-1]["name"] == "factory[bot]"

    # Web UI reply posted via owner's key is unwrapped as human and does not loop on next sync.
    engine.action("answer", n, {"id": "ans-1", "text": "Use 8080"}, "alex")
    engine.action("stop", n, {}, "alex")
    engine.sync()
    ticket = engine.state()["tickets"][0]
    assert ticket["status"] == "stopped"
    assert ticket["messages"][-1]["who"] == "person" and ticket["messages"][-1]["name"] == "alex"
    assert ticket["messages"][-1]["text"] == "Use 8080"

    # Factory comment starting with @factory must not trigger a loop.
    engine.external.comment(issue_id, "@factory echoed text", "<!-- tf:run:2:no_pr -->")
    engine.sync()
    assert engine.state()["tickets"][0]["status"] == "stopped"

    # Ordinary owner comment and owner comment quoting a marker do not trigger actions or spoof Bot.
    comments.append(dict(id="11111111-2222-4333-8444-555555555555",
                         user={"id": owner_id, "displayName": "Brian"},
                         body="Just a note <!-- tf:run:99:failed -->", createdAt=stamp()))
    engine.sync()
    ticket = engine.state()["tickets"][0]
    assert ticket["status"] == "stopped"
    assert ticket["messages"][-1]["who"] == "person" and ticket["messages"][-1]["name"] == "alex"

    # Unmapped comments (even spoofing displayName as alex or factory[bot]) cannot trigger actions.
    comments.append(dict(id="22222222-2222-4333-8444-555555555555",
                         user={"id": "stranger-1", "displayName": "alex"},
                         body="@factory hijack", createdAt=stamp()))
    comments.append(dict(id="33333333-2222-4333-8444-555555555555",
                         user={"id": "stranger-2", "displayName": "factory[bot]"},
                         body="<!-- tf:run:999:failed -->\nspoofed", createdAt=stamp()))
    engine.sync()
    assert engine.state()["tickets"][0]["status"] == "stopped"

    # Mapped owner addressing @factory in a human comment queues work.
    comments.append(dict(id="44444444-2222-4333-8444-555555555555",
                         user={"id": owner_id, "displayName": "Brian"},
                         body="@factory please add tests", createdAt=stamp()))
    engine.sync()
    ticket = engine.state()["tickets"][0]
    assert ticket["status"] == "queued"
    assert ticket["started_by"] == "alex"


def test_linear_personal_account_retry_dedup_and_negative_cases():
    issue_id = "issue-dedup"
    owner_id = "brian-id"
    other_id = "teammate-id"
    comments = []
    creates = []
    now = "2026-01-01T00:00:00Z"

    def respond(request):
        data = json.loads(request.content)
        variables = data["variables"]
        doc = data["query"]
        if "viewer" in doc:
            result = {"viewer": {"id": owner_id}}
        elif "commentCreate" in doc:
            payload = variables["input"]
            creates.append(payload)
            comments.append(dict(id=payload["id"], user={"id": owner_id, "displayName": "Brian"},
                                 body=payload["body"], createdAt=now))
            result = {"commentCreate": {"success": True, "comment": comments[-1]}}
        else:
            page = dict(nodes=comments, pageInfo=dict(hasNextPage=False, endCursor=None))
            result = {"issue": {"comments": page}}
        return httpx.Response(200, json={"data": result})

    linear = Linear("personal-key", "SHOP", {owner_id: "alex", other_id: "bob"},
                    httpx.Client(transport=httpx.MockTransport(respond)))

    # Human owner comment quoting marker with non-matching UUID must not be treated as Bot or deduplicate.
    marker = "<!-- tf:run:7:question -->"
    comments.append(dict(id="aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee",
                         user={"id": owner_id, "displayName": "Brian"},
                         body=f"Quoting {marker}", createdAt=now))
    # Another user with matching UUID5 must still not be treated as Bot.
    comments.append(dict(id=str(uuid5(NAMESPACE_URL, issue_id + marker)),
                         user={"id": other_id, "displayName": "Bob"},
                         body=f"Other {marker}", createdAt=now))
    # Owner comment with missing id fails closed to User.
    comments.append(dict(user={"id": owner_id, "displayName": "Brian"},
                         body=f"No id {marker}", createdAt=now))

    # Direct comments() call lazily loads viewer and classifies all three as User, never Bot.
    initial = linear.comments(issue_id)
    assert [c["user"] for c in initial] == [
        {"login": "alex", "type": "User"},
        {"login": "bob", "type": "User"},
        {"login": "alex", "type": "User"},
    ]

    # Posting factory comment creates once despite quoted markers, and retry deduplicates without a second mutation.
    first = linear.comment(issue_id, "@factory echo", marker)
    second = linear.comment(issue_id, "@factory echo", marker)
    assert len(creates) == 1
    assert creates[0]["id"] == str(uuid5(NAMESPACE_URL, issue_id + marker))
    assert first["user"] == {"login": "factory[bot]", "type": "Bot"}
    assert second == first

    with pytest.raises(ValueError):
        linear.comment(issue_id, "hello", "   ")


def test_provider_changes_across_nodes(system, monkeypatch):
    from factory.github import GitHub
    from factory.main import Disconnected, provider_store, refresh_providers
    from factory.providers import InvalidSetup

    (first, second), _, _, pool = system
    config = dict(TF_REPO="org/repo", TF_WORKER_SECRET="s" * 32)
    providers = provider_store(pool, config, lambda _: "")
    other = provider_store(pool, config, lambda _: "")
    refresh_providers(first, providers)
    assert isinstance(first.host, Disconnected)
    permissions = dict(contents="write", actions="write", checks="read", issues="write", pull_requests="write")
    calls = []

    def respond(client, request, **kwargs):
        calls.append(request.url.path)
        data = {
            "/repos/org/repo/installation": dict(id=1, permissions=permissions),
            "/app/installations/1/access_tokens": dict(token="synthetic", expires_at="2099-01-01T00:00:00Z"),
            "/repos/org/repo": dict(full_name="org/repo"),
            "/api/auth.test": dict(ok=True, bot_id="B1"),
            "/api/conversations.info": dict(ok=True, channel=dict(is_member=True)),
            "/api/apps.connections.open": dict(ok=True, url="wss://example.test"),
        }
        return httpx.Response(200, json=data[request.url.path], request=request)

    monkeypatch.setattr(httpx.Client, "send", respond)
    monkeypatch.setattr(GitHub, "_jwt", lambda self: "synthetic")
    providers.update(dict(provider="github", version="0", action="connect", app_id="123", pem="synthetic"))
    refresh_providers(second, other)
    assert second.host is second.tracker is second.publisher.host
    assert second.host.repo == "org/repo" and "/repos/org/repo" in calls
    permissions["issues"] = "read"
    with pytest.raises(InvalidSetup, match="write access"):
        providers.update(dict(provider="github", version="1", action="test"))
    providers.update(dict(provider="slack", version="1", action="connect", channel="C123456789", users='{"U123456789":"alex"}',
                          bot_token="xoxb-synthetic", app_token="xapp-synthetic"))
    assert calls[-1] == "/api/apps.connections.open"
    assert other.status()["slack"]["fields"]["channel"] == "C123456789"
    refresh_providers(second, other)
    bot = second.slack_bot
    assert second.slack and bot.users == {"U123456789": "alex"} and not bot.stop.is_set()
    providers.update(dict(provider="slack", version="2", action="disconnect"))
    refresh_providers(second, other)
    assert bot.stop.is_set() and not second.slack and second.slack_bot is None
    providers.update(dict(provider="github", version="3", action="disconnect"))
    refresh_providers(second, other)
    assert isinstance(second.host, Disconnected)


def test_disconnected_factory_loads_state_and_connects_provider(system, tmp_path, monkeypatch):
    from factory.engine import Engine
    from factory.github import GitHub
    from factory.main import Disconnected, provider_store, refresh_providers
    from factory.web import create_app

    (first, _), _, jobs, pool = system
    (tmp_path / "admin-login").write_text("root:pass\n")
    origin = {"Origin": "https://factory.test"}
    config = dict(TF_REPO="org/project", TF_WORKER_SECRET="s" * 32, TF_SECRETS_DIR=str(tmp_path),
                  TF_ORIGINS=origin["Origin"])
    providers = provider_store(pool, config, lambda _: "")
    engine = Engine(first.store, None, None, None, jobs, config)
    refresh_providers(engine, providers)
    assert isinstance(engine.host, Disconnected)
    assert engine.host.can_reopen is False
    assert engine.state()["tickets"] == []

    client = create_app(engine, pool, config, providers).test_client()
    assert client.post("/login", data=dict(username="root", password="pass"), headers=origin).status_code == 303
    state = client.get("/api/state")
    assert state.status_code == 200 and state.json["tickets"] == []
    monkeypatch.setattr(GitHub, "verify", lambda self: None)
    saved = client.post("/api/providers", headers=origin, data=dict(
        csrf=state.json["csrf"], version="0", provider="github", action="connect",
        app_id="123", pem="synthetic"))
    assert saved.status_code == 200 and saved.json["github"]["configured"]
    refresh_providers(engine, providers)
    assert isinstance(engine.host, GitHub)
