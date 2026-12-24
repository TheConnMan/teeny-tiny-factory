import hashlib
import hmac
import json
import time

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

    engine.linear = Linear("test", "SHOP", {"mapped": "alex"}, httpx.Client(transport=httpx.MockTransport(respond)))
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
