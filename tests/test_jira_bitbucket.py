"""Unit and integration tests for Jira Cloud, Bitbucket Cloud and hexagonal ports."""
import base64
import hashlib
import hmac
import json
import socket
import subprocess
from types import SimpleNamespace

import httpx
import pytest

from factory.adapter import (HTTPAdapter, check_revision, marker_body, marker_comment, paginate,
                             positive_int, timestamp_us)
from factory.bitbucket import Bitbucket
from factory.engine import Engine
from factory.hooks import hooks
from factory.jira import JiraTracker
from factory.main import provider_store, refresh_providers
from factory.providers import InvalidSetup
from factory.publish import Publisher
from factory.store import Store
from test_engine import Jobs, finish_pr, start_worker, system  # noqa: F401
from test_publish import encode


def reply(request, data=None, status=200, content=None):
    if content is not None:
        return httpx.Response(status, content=content, request=request)
    return httpx.Response(status, json=data, request=request)


class FakeJira:
    def __init__(self, me="acc-bot", project="RD"):
        self.me = me
        self.project = project
        self.labels_pages = [{"values": ["bug", "teeny-tiny"], "isLast": True}]
        self.issues_data = []
        self.changelogs = {}
        self.comments_by_id = {}
        self.created = []
        self.create_pages = None

    def __call__(self, request):
        path, params = request.url.path, request.url.params
        if path == "/rest/api/2/myself":
            return reply(request, {"accountId": self.me})
        if path == f"/rest/api/2/project/{self.project}":
            return reply(request, {"key": self.project})
        if path.startswith("/rest/api/2/project/"):
            return reply(request, {"errorMessages": ["not found"]}, 404)
        if path == "/rest/api/3/search/jql":
            if "description ~" in params.get("jql", ""):
                if self.create_pages is not None:
                    token = params.get("nextPageToken")
                    return reply(request, self.create_pages[0 if token is None else int(token)])
                keys = {c["key"] for c in self.created}
                return reply(request, {"issues": [i for i in self.issues_data if i["key"] in keys], "isLast": True})
            return reply(request, {"issues": self.issues_data, "isLast": True})
        if path == "/rest/api/3/label":
            return reply(request, self.labels_pages[0 if int(params.get("startAt", 0)) == 0 else 1])
        if path.startswith("/rest/api/3/issue/") and path.endswith("/changelog"):
            uid = path.split("/")[-2]
            rows = self.changelogs.get(uid, [])
            start = int(params.get("startAt", 0))
            chunk = rows[start:start + 1]
            return reply(request, {"values": chunk, "total": len(rows), "isLast": start + len(chunk) >= len(rows)})
        if path.startswith("/rest/api/2/issue/") and path.endswith("/comment"):
            uid = path.split("/")[-2]
            if request.method == "GET":
                rows = self.comments_by_id.get(uid, [])
                return reply(request, {"comments": rows, "total": len(rows)})
            data = json.loads(request.content)
            rows = self.comments_by_id.setdefault(uid, [])
            row = {
                "id": str(len(rows) + 1),
                "author": {"accountId": self.me, "displayName": "Bot"},
                "body": data["body"],
                "created": f"2026-01-01T00:00:{len(rows) + 1:02d}+0000",
                "properties": data.get("properties") or [],
            }
            rows.append(row)
            return reply(request, row)
        if path == "/rest/api/2/issue" and request.method == "POST":
            fields = json.loads(request.content)["fields"]
            num = len(self.created) + 100
            key = f"{self.project}-{num}"
            row = {
                "id": str(num),
                "key": key,
                "fields": {
                    "summary": fields["summary"],
                    "description": fields["description"],
                    "labels": fields.get("labels", []),
                    "creator": {"accountId": self.me, "displayName": "Bot"},
                    "created": "2026-01-01T00:00:00+0000",
                    "updated": "2026-01-01T00:00:00+0000",
                },
            }
            self.created.append(row)
            self.issues_data.append(row)
            return reply(request, {"id": str(num), "key": key})
        raise AssertionError(f"Unexpected Jira {request.method} {path}")


class FakeBBPR:
    def __init__(self, data, statuses=None, conflict=False, comments=None):
        self.data = data
        self._statuses = list(statuses or [])
        self._conflict = conflict
        self._comments = list(comments or [])
        self.merge_result = None
        self.statuses_error = False

    @property
    def is_merged(self):
        return self.data["state"] == "MERGED"


class FakeBitbucket:
    def __init__(self, full_name="org/project", user=None, mainbranch="main", workflow_yaml="check: true\n"):
        self.full_name = full_name
        self._user = user if user is not None else {"uuid": "{bot-uuid}", "nickname": "factory[bot]"}
        self.mainbranch = mainbranch
        self.prs = {}
        self.commits = {}
        self.triggered = []
        self.workflow_yaml = workflow_yaml
        self.commit_gets = 0
        self.get_calls = []

    def get_pr(self, pr_id):
        if pr_id not in self.prs:
            raise LookupError(pr_id)
        return self.prs[pr_id]

    def create_pr(self, payload):
        pr_id = max(self.prs, default=0) + 1
        source = payload["source"]["branch"]["name"]
        destination = ((payload.get("destination") or {}).get("branch") or {}).get("name") or self.mainbranch
        sha = self.commits.get(source, "a" * 40)
        data = {
            "id": pr_id,
            "state": "OPEN",
            "title": payload.get("title"),
            "description": payload.get("description"),
            "updated_on": "2026-01-01T00:02:00+00:00",
            "author": self._user,
            "links": {"html": {"href": f"https://bitbucket.org/{self.full_name}/pull-requests/{pr_id}"}},
            "source": {"branch": {"name": source}, "commit": {"hash": sha}, "repository": {"full_name": self.full_name}},
            "destination": {"branch": {"name": destination}},
        }
        pr = FakeBBPR(data)
        self.prs[pr_id] = pr
        return pr

    def __call__(self, request):
        path, params = request.url.path, request.url.params
        prefix = f"/2.0/repositories/{self.full_name}"
        self.get_calls.append((path, dict(params)))
        if path == "/2.0/user":
            if self._user is False:
                return reply(request, {"error": {"message": "denied"}}, 403)
            return reply(request, self._user)
        if path == prefix and request.method == "GET":
            return reply(request, {"full_name": self.full_name, "mainbranch": {"name": self.mainbranch}})
        if path == prefix + "/pullrequests" and request.method == "GET":
            states = set(params.get_list("state"))
            rows = [p.data for p in self.prs.values() if not states or p.data["state"] in states]
            return reply(request, {"values": rows})
        if path == prefix + "/pullrequests" and request.method == "POST":
            return reply(request, self.create_pr(json.loads(request.content)).data)
        if path.startswith(prefix + "/pullrequests/"):
            rest = path[len(prefix + "/pullrequests/"):].split("/")
            try:
                pr = self.get_pr(int(rest[0]))
            except LookupError:
                return reply(request, {"error": {"message": "missing"}}, 404)
            tail = rest[1] if len(rest) > 1 else ""
            if not tail and request.method == "GET":
                return reply(request, pr.data)
            if tail == "statuses":
                if pr.statuses_error:
                    return reply(request, {"error": {"message": "unavailable"}}, 503)
                return reply(request, {"values": list(pr._statuses)})
            if tail == "conflicts":
                return reply(request, {"values": [{"path": "README.md"}] if pr._conflict else []})
            if tail == "comments" and request.method == "GET":
                return reply(request, {"values": list(pr._comments)})
            if tail == "comments" and request.method == "POST":
                raw = json.loads(request.content)["content"]["raw"]
                row = {
                    "id": len(pr._comments) + 1,
                    "user": pr.data["author"],
                    "created_on": f"2026-01-01T00:01:{len(pr._comments) + 1:02d}+00:00",
                    "content": {"raw": raw},
                    "deleted": False,
                }
                pr._comments.append(row)
                return reply(request, row)
            if tail == "merge" and request.method == "POST":
                if pr.merge_result is not None:
                    return reply(request, pr.merge_result)
                pr.data["state"] = "MERGED"
                pr.data["closed_by"] = {"nickname": "alex"}
                return reply(request, pr.data)
            if tail == "decline" and request.method == "POST":
                pr.data["state"] = "DECLINED"
                return reply(request, pr.data)
        if path.startswith(prefix + "/commit/"):
            sha = path.rsplit("/", 1)[-1]
            self.commit_gets += 1
            return reply(request, {"hash": self.commits.get(sha, sha)})
        if path == prefix + "/pipelines/" and request.method == "POST":
            target = json.loads(request.content)["target"]
            self.triggered.append((target["ref_name"], (target.get("commit") or {}).get("hash")))
            return reply(request, {"uuid": "{pipeline}"})
        if path.startswith(prefix + "/src/"):
            if self.workflow_yaml is None:
                return reply(request, {"error": {"message": "missing"}}, 404)
            return reply(request, content=self.workflow_yaml.encode())
        raise AssertionError(f"Unexpected Bitbucket {request.method} {path}")


def make_jira(fake, users=None, project="RD"):
    client = httpx.Client(transport=httpx.MockTransport(fake))
    return JiraTracker("https://org.atlassian.net", "bot@org.com", "secret-tok", project,
                       users or {}, client=client), client


def make_bitbucket(fake, token="bb-token", username="bot@org.com", users=None):
    client = httpx.Client(transport=httpx.MockTransport(fake))
    return Bitbucket("org/project", token, username=username, users=users, client=client), client


def test_jira_issues_adf_changelog_creation_label_pagination_and_create():
    fake = FakeJira(me="user-acc", project="RD")
    fake.issues_data.extend([
        {
            "id": "30129",
            "key": "RD-2152",
            "fields": {
                "summary": "Show field api name",
                "description": {
                    "type": "doc",
                    "content": [
                        {"type": "paragraph", "content": [{"type": "text", "text": "Line one"}]},
                        {"type": "paragraph", "content": [{"type": "text", "text": "Line two"}]},
                    ],
                },
                "labels": ["teeny-tiny"],
                "creator": {"accountId": "user-acc", "displayName": "Alex"},
                "created": "2026-01-01T00:00:00.000+0000",
                "updated": "2026-01-01T00:00:00.000+0000",
            },
            # Truncated changelog forces pagination via /rest/api/3/issue/30129/changelog
            "changelog": {"total": 2, "histories": []},
        },
        {
            "id": "30130",
            "key": "RD-2153",
            "fields": {
                "summary": "Created with start label",
                "description": "No changelog needed",
                "labels": ["teeny-tiny"],
                "creator": {"accountId": "user-acc", "displayName": "Alex"},
                "created": "2026-01-01T00:00:00.000+0000",
                "updated": "2026-01-01T00:00:00.000+0000",
            },
            # Missing changelog key must fetch /changelog rather than assuming creation-time attribution.
            "changelog": None,
        },
    ])
    fake.issues_data[0]["changelog"] = {"total": 2, "histories": []}
    fake.changelogs["30130"] = []
    fake.changelogs["30129"] = [
        {"id": "10", "created": "2026-01-01T00:01:00+0000", "author": {"accountId": "stranger"},
         "items": [{"field": "labels", "fromString": "", "toString": "teeny-tiny"}]},
        {"id": "12", "created": "2026-01-01T00:03:00+0000", "author": {"accountId": "user-acc"},
         "items": [{"field": "labels", "fromString": "", "toString": "teeny-tiny"}]},
    ]
    with pytest.raises(ValueError, match="atlassian.net"):
        JiraTracker("https://evil.example.com", "bot@org.com", "tok", "RD", {"user-acc": "alex"},
                    client=httpx.Client(transport=httpx.MockTransport(fake)))

    verifying, verify_http = make_jira(fake, {"user-acc": "alex"})
    verifying.verify()
    assert verify_http.is_closed
    jira, _ = make_jira(fake, {"user-acc": "alex"})
    assert jira.labels() == ["bug", "teeny-tiny"]
    rows = {r["identifier"]: r for r in jira.issues("teeny-tiny")}
    r1, r2 = rows["RD-2152"], rows["RD-2153"]
    assert r1["external_id"] == "30129" and r1["external_source"] == "jira"
    assert 2**52 <= r1["number"] < 2**53
    assert r1["body"] == "Line one\nLine two"
    assert r1["label_actor"] == "alex" and r1["label_id"] == "12"
    assert r2["label_actor"] == "alex" and r2["label_id"] == "created:30130"

    # Human quoting marker in personal-account mode is NOT treated as Bot.
    marker = "<!-- tf:run:1:question -->"
    fake.comments_by_id["30129"] = [{
        "id": "1",
        "author": {"accountId": "user-acc", "displayName": "Alex"},
        "body": f"Quoting {marker}",
        "created": "2026-01-01T00:04:00+0000",
        "properties": [],
    }]
    assert jira.comments("30129")[0]["user"] == {"login": "alex", "type": "User"}

    # Bot comment sets property and deduplicates retries.
    first = jira.comment("30129", "Which layout?", marker)
    second = jira.comment("30129", "Which layout?", marker)
    assert first == second and first["user"] == {"login": "factory[bot]", "type": "Bot"}
    assert len(fake.comments_by_id["30129"]) == 2

    # Idempotent issue creation exhausts pagination before creating.
    sm = "<!-- tf:local:slack:C1:1.1 -->"
    fake.create_pages = [
        {"issues": [], "nextPageToken": "1", "isLast": False},
        {"issues": [{
            "id": "999", "key": "RD-999",
            "fields": {"summary": "Existing", "description": f"Hi\n\n{sm}",
                       "creator": {"accountId": "user-acc"},
                       "created": "2026-01-01T00:00:00+0000", "updated": "2026-01-01T00:00:00+0000"},
        }], "isLast": True},
    ]
    found = jira.create_issue("Fix bug", "Details", ["teeny-tiny"], sm)
    assert found["identifier"] == "RD-999" and found["external_id"] == "999" and not fake.created


def test_shared_adapter_transport_guards():
    adapter = HTTPAdapter("Guard")
    assert adapter.client.timeout.read == 20
    assert adapter.client.follow_redirects is False
    adapter.close()

    def respond(request):
        code = int(request.url.path.strip("/"))
        if code == 0:
            raise httpx.ConnectError("down", request=request)
        headers = {"Location": "http://169.254.169.254/latest/meta-data/"} if 300 <= code < 400 else {}
        return httpx.Response(code, headers=headers, request=request)

    client = httpx.Client(transport=httpx.MockTransport(respond))
    adapter = HTTPAdapter("Guard", client=client)
    for code in (301, 302, 307, 429, 500, 503):
        with pytest.raises(RuntimeError, match="Guard request failed"):
            adapter.json("GET", f"https://example.test/{code}")
    for code in (400, 403, 404):
        with pytest.raises(ValueError, match=f"Guard refused the request \\(HTTP {code}\\)"):
            adapter.json("GET", f"https://example.test/{code}")
    with pytest.raises(RuntimeError, match="Guard request failed"):
        adapter.json("GET", "https://example.test/0")

    pages = iter([{"nextPageToken": "same"}, {"nextPageToken": "same"}])
    with pytest.raises(RuntimeError, match="pagination"):
        list(paginate(lambda token: next(pages)))
    marker = "<!-- tf:run:1 -->"
    assert marker_body("body", marker) == "body\n\n" + marker
    assert marker_body("body\n\n" + marker, marker) == "body\n\n" + marker
    assert marker_body("", marker) == marker
    assert marker_comment("body", marker) == "body\n\n" + marker
    assert marker_comment(marker, marker) == marker
    check_revision({"head": {"sha": "abc"}, "base": {"ref": "main"}}, "abc", "main")
    with pytest.raises(ValueError, match="changed"):
        check_revision({"head": {"sha": "other"}, "base": {"ref": "main"}}, "abc")
    with pytest.raises(ValueError, match="base"):
        check_revision({"head": {"sha": "abc"}, "base": {"ref": "dev"}}, "abc", "main")
    assert positive_int(1) == 1 and timestamp_us("1970-01-01T00:00:01+00:00") == 1000000
    with pytest.raises(ValueError):
        positive_int(0)

    def hostile(request):
        if request.url.path.endswith("/pullrequests"):
            return reply(request, {"values": [], "next": "http://169.254.169.254/latest"})
        return reply(request, {"full_name": "org/project", "mainbranch": {"name": "main"}})

    bb = Bitbucket("org/project", "tok", username="bot",
                   client=httpx.Client(transport=httpx.MockTransport(hostile)))
    with pytest.raises(RuntimeError, match="unexpected pagination"):
        bb.pulls()


def test_bitbucket_adapter_identity_unmapped_rate_limit_and_sha_guards():
    # Fail closed if /user refuses access (never accept arbitrary authors).
    denied = FakeBitbucket("org/project", user=False)
    bb_denied, _ = make_bitbucket(denied)
    with pytest.raises(ValueError, match="403"):
        bb_denied.verify()

    fake = FakeBitbucket("org/project", user={"uuid": "{bot}", "nickname": "bot"}, workflow_yaml="check: pytest\n")
    verifying, verify_http = make_bitbucket(fake, token="bb-secret-token", users={"{alex}": "alex"})
    verifying.verify()
    assert verify_http.is_closed and verifying.can_reopen is False
    bb, _ = make_bitbucket(fake, token="bb-secret-token", users={"{alex}": "alex"})

    # Git always uses x-token-auth even when Atlassian email is used for REST API.
    remote, auth, default = bb.git_remote()
    assert remote == "https://bitbucket.org/org/project.git" and default == "main"
    assert base64.b64decode(auth.removeprefix("Basic ")).decode() == "x-token-auth:bb-secret-token"
    assert bb.workflow() == "check: pytest\n" and not hasattr(bb, "alerts")

    full_sha = "b" * 40
    fake.commits["teeny-tiny/7-1"] = full_sha[:12]
    fake.commits[full_sha[:12]] = full_sha
    created = bb.create_pull("teeny-tiny/7-1", "main", "Fix", "Body")
    assert created["number"] == 1 and created["head"]["sha"] == full_sha and bb.owned_pull(created)

    # pulls() lists rows directly with ZERO commit GETs (rate-limit safe).
    fake.commit_gets = 0
    assert len(bb.pulls()) == 1 and fake.commit_gets == 0
    assert bb.find_pull("teeny-tiny/7-1")["head"]["sha"] == full_sha

    # Spoofed nickname without mapped UUID becomes Unmapped; mapped UUID becomes User.
    fake.prs[1]._comments.extend([
        {"id": 10, "user": {"uuid": "{impostor}", "nickname": "alex"}, "created_on": "2026-01-01T00:00:02+00:00",
         "content": {"raw": "@bot run"}, "deleted": False},
        {"id": 11, "user": {"uuid": "{alex}", "nickname": "renamed"}, "created_on": "2026-01-01T00:00:03+00:00",
         "content": {"raw": "hello"}, "deleted": False},
        {"id": 99, "user": {"uuid": "{ghost}", "nickname": "ghost"}, "created_on": "2026-01-01T00:00:04+00:00",
         "content": {"raw": "gone"}, "deleted": True},
    ])
    comments = bb.comments(1)
    assert [c["user"]["type"] for c in comments] == ["Unmapped", "User"]
    assert comments[1]["user"]["login"] == "alex"

    # Pagination error during statuses() is wrapped as RuntimeError.
    fake.prs[1].statuses_error = True
    with pytest.raises(RuntimeError, match="Bitbucket request failed"):
        bb.pr(1)

    # Status and conflict projection.
    fake.prs[1].statuses_error = False
    fake.prs[1]._statuses = [{"name": "build", "state": "FAILED"}]
    fake.prs[1]._conflict = True
    pr = bb.pr(1)
    assert pr["ci"] == "failed" and pr["failed_checks"] == ["build"] and not pr["mergeable"] and pr["mergeable_state"] == "dirty"

    # SHA-bound rerun, merge confirmation, decline, and reopen refusal.
    with pytest.raises(ValueError, match="changed"):
        bb.merge(1, "c" * 40)
    bb.rerun(1, full_sha)
    assert fake.triggered == [("teeny-tiny/7-1", full_sha)]
    fake.prs[1].merge_result = {"task_status": "PENDING"}
    with pytest.raises(RuntimeError, match="did not complete"):
        bb.merge(1, full_sha)
    fake.prs[1].merge_result = None
    bb.close(1, full_sha)
    assert fake.prs[1].data["state"] == "DECLINED"
    with pytest.raises(ValueError, match="cannot reopen"):
        bb.reopen(1)
    fake.prs[1].data["state"] = "OPEN"
    bb.merge(1, full_sha)
    assert fake.prs[1].is_merged


def test_jira_and_bitbucket_end_to_end_with_real_git_and_engine(tmp_path):
    def git(*args):
        return subprocess.check_output(
            ["git", "-c", "user.name=Test", "-c", "user.email=test@example.org", "-c", "core.hooksPath=/dev/null", *args],
            cwd=tmp_path,
            env={"PATH": "/usr/bin:/bin", "HOME": str(tmp_path), "GIT_CONFIG_NOSYSTEM": "1"},
        ).decode().strip()

    git("init", "-b", "main")
    (tmp_path / "README.md").write_text("hello\n")
    (tmp_path / "tiny-factory.yaml").write_text("check: test -f README.md\n")
    git("add", ".")
    git("commit", "-m", "Initial")

    fake = FakeBitbucket("org/project", user={"uuid": "{bot}", "nickname": "factory[bot]"})
    fake.workflow_yaml = "check: test -f README.md\n"
    orig_create = fake.create_pr

    def create_with_real_sha(payload):
        branch = payload["source"]["branch"]["name"]
        fake.commits[branch] = git("rev-parse", branch)
        pr = orig_create(payload)
        pr._statuses = [{"name": "ci", "state": "SUCCESSFUL"}]
        return pr

    orig_get_pr = fake.get_pr

    def get_with_real_sha(pr_id):
        pr = orig_get_pr(pr_id)
        branch = pr.data["source"]["branch"]["name"]
        pr.data["source"]["commit"]["hash"] = git("rev-parse", branch)
        return pr

    fake.create_pr = create_with_real_sha
    fake.get_pr = get_with_real_sha
    bb, _ = make_bitbucket(fake, token="bb-token")
    bb.git_remote = lambda: (str(tmp_path), "", "main")

    jfake = FakeJira(me="bot-acc", project="RD")
    jira, _ = make_jira(jfake, {"dev-acc": "alex"})

    import pgserver
    from psycopg.rows import dict_row
    from psycopg_pool import ConnectionPool

    with pgserver.get_server(tmp_path / "db", cleanup_mode="delete") as pg:
        with ConnectionPool(pg.get_uri(), kwargs={"row_factory": dict_row}) as pool:
            cfg = dict(TF_REPO="org/project", TF_ALLOWED_LOGINS="alex", TF_SCRIPTED="true")
            jobs = Jobs()
            engine = Engine(Store(pool), None, bb, Publisher(bb), jobs, cfg, external=jira)
            engine.ticket_source = "jira"
            engine.sync()
            jfake.issues_data.append({
                "id": "501",
                "key": "RD-501",
                "fields": {
                    "summary": "Update readme",
                    "description": "Add a line.",
                    "labels": ["teeny-tiny"],
                    "creator": {"accountId": "dev-acc", "displayName": "Alex"},
                    "created": "2026-01-01T00:00:00+0000",
                    "updated": "2026-01-01T00:00:00+0000",
                },
                "changelog": {"histories": []},
            })
            engine.sync()
            ticket = engine.state()["tickets"][0]
            n = ticket["number"]
            assert ticket["identifier"] == "RD-501" and ticket["status"] == "queued"
            start_worker(engine, jobs)
            # First commit edits bitbucket-pipelines.yml -> must hold CI with [skip ci].
            finish_pr(engine, jobs, pool, {"bitbucket-pipelines.yml": encode("pipelines: {}\n")})
            ticket = engine.state()["tickets"][0]
            assert "[skip ci]" in git("log", "-1", "--pretty=%B", ticket["branch"])
            # Second commit edits README.md -> cumulative diff still touches bitbucket-pipelines.yml -> keeps [skip ci]!
            engine.action("message", n, {"id": "m1", "text": "Also update readme"}, "alex")
            start_worker(engine, jobs)
            finish_pr(engine, jobs, pool, {"README.md": encode("hello\nworld\n")})
            ticket = engine.state()["tickets"][0]
            assert "[skip ci]" in git("log", "-1", "--pretty=%B", ticket["branch"])
            assert ticket["status"] == "pr_open" and ticket["pr_number"] == 1
            engine.action("close", n, {"sha": ticket["head_sha"]}, "alex")
            assert engine.state()["tickets"][0]["can_reopen"] is False
            fake.prs[1].data["state"] = "OPEN"
            engine.sync()
            ticket = engine.state()["tickets"][0]
            engine.action("merge", n, {"sha": ticket["head_sha"]}, "alex")
            assert engine.state()["tickets"][0]["status"] == "merged" and fake.prs[1].is_merged


def test_migration_provenance_mixed_host_slack_and_provider_switching(system, monkeypatch):
    (first, second), repo, _, pool = system
    store = first.store

    # 1. Legacy Linear DB rows and meta keys migrate cleanly on Store init.
    with pool.connection() as c:
        c.execute("INSERT INTO inbox VALUES(9001, %s)", (json.dumps({
            "number": 9001, "linear_id": "lin-old", "identifier": "ENG-9", "title": "Old Linear",
            "status": "question", "question": "Hi?", "started_by": "alex", "created_at": 1, "updated_at": 1,
        }),))
        c.execute("INSERT INTO meta VALUES('linear_synced', '123'), ('linear_delayed', 'true') ON CONFLICT(key) DO UPDATE SET value=excluded.value")
    Store(pool)
    with store.lock(9001) as c:
        migrated = store.ticket(c, 9001)
    assert migrated["external_id"] == "lin-old" and migrated["external_source"] == "linear" and "linear_id" not in migrated
    assert store.get("external_synced:linear") == 123 and store.get("external_delayed:linear") is True
    assert store.get("linear_synced") is None

    # 2. Switching to Jira refuses replying or Slack-retrying an existing Linear ticket and keeps Jira import protection.
    jira, _ = make_jira(FakeJira(), {"u": "alex"})
    first.external, first.ticket_source = jira, "jira"
    with pytest.raises(ValueError, match="disconnected"):
        first.action("answer", 9001, {"id": "a1", "text": "Nope"}, "alex")
    with store.lock(9001) as c:
        t = store.ticket(c, 9001)
        t["status"] = "failed"
        store.save(c, t)
        store.bind_slack_thread(c, "C9", "900.1", 9001)
    assert first.handle_slack(dict(login="alex", channel="C9", ts="900.2", thread_ts="900.1", text="retry")) is None

    # 3. Linear-selected Slack mention does NOT silently fall back to GitHub Issues.
    first.external = SimpleNamespace(source="linear", login="factory[bot]")
    first.ticket_source = "linear"
    with pytest.raises(ValueError, match="cannot create tickets"):
        first.handle_slack(dict(login="alex", channel="C1", ts="9.1", text="Do thing", mentioned=True))

    # 4. Mixed-host (GitHub Issues + Bitbucket Code) replies go to GitHub issue number, NOT Bitbucket PR number.
    bb, _ = make_bitbucket(FakeBitbucket("org/project"))
    posted = []
    repo.comment = lambda num, body, marker, token=None: posted.append(num) or {"id": 88}
    first.tracker, first.host, first.external, first.ticket_source = repo, bb, None, "github"
    with store.lock(7) as c:
        store.save(c, dict(number=7, title="T", body="B", status="pr_open", pr_number=42, head_sha="a" * 40,
                           started_by="alex", created_at=1, updated_at=1))
    first.action("message", 7, {"id": "m2", "text": "Hello"}, "alex")
    assert posted == [7]

    # 5. Webhooks & provider switching + Jira URL change requires new token + Bitbucket+Linear defaults to linear (not both).
    client = hooks(store, "org/project", jira=b"jsec", bitbucket=b"bsec").test_client()

    def post(provider, payload, secret):
        raw = json.dumps(payload).encode()
        sig = "sha256=" + hmac.digest(secret, raw, hashlib.sha256).hex()
        return client.post("/hooks/" + provider, data=raw, headers={"X-Hub-Signature": sig},
                           content_type="application/json").status_code

    assert post("jira", {"issue": {"key": "RD-1"}}, b"bad") == 403
    assert post("jira", {"issue": {"key": "RD-1"}}, b"jsec") == 202
    assert post("bitbucket", {"repository": {"full_name": "other/repo"}}, b"bsec") == 403
    assert post("bitbucket", {"repository": {"full_name": "Org/Project"}}, b"bsec") == 202

    def resolve(host, port, *args, **kwargs):
        ip = "127.0.0.1" if host == "private.atlassian.net" else "93.184.216.34"
        return [(socket.AF_INET, socket.SOCK_STREAM, 6, "", (ip, port))]

    monkeypatch.setattr(socket, "getaddrinfo", resolve)
    monkeypatch.setattr(JiraTracker, "verify", lambda self: None)
    monkeypatch.setattr(Bitbucket, "verify", lambda self: None)

    # Bitbucket + Linear without GitHub selects tickets='linear' (never 'both') and tracker=None.
    mounted = provider_store(
        pool,
        dict(TF_REPO="org/project", TF_WORKER_SECRET="s" * 32, TF_BITBUCKET_USER="bot@org.com", TF_LINEAR_TEAM="ENG"),
        lambda n: {"bitbucket-token": "btok", "linear-key": "lkey", "linear-users.json": '{"u":"alex"}'}.get(n, ""),
    )
    assert mounted.defaults["code"] == "bitbucket" and mounted.defaults["tickets"] == "linear"
    refresh_providers(second, mounted)
    assert second.tracker is None and isinstance(second.host, Bitbucket)

    cfg = dict(TF_REPO="org/project", TF_WORKER_SECRET="s" * 32)
    p1, p2 = provider_store(pool, cfg, lambda _: ""), provider_store(pool, cfg, lambda _: "")
    with pytest.raises(InvalidSetup, match="atlassian.net"):
        p1.update(dict(provider="jira", version="0", action="connect", base_url="https://evil.test",
                       project="RD", email="bot@org.com", token="jtok", users='{"acc":"alex"}'))
    with pytest.raises(InvalidSetup, match="public addresses"):
        p1.update(dict(provider="jira", version="0", action="connect", base_url="https://private.atlassian.net",
                       project="RD", email="bot@org.com", token="jtok", users='{"acc":"alex"}'))
    p1.update(dict(provider="jira", version="0", action="connect", base_url="https://org.atlassian.net",
                   project="RD", email="bot@org.com", token="jtok", users='{"acc":"alex"}'))
    # Changing Jira base_url without a fresh token must fail before verify().
    with pytest.raises(InvalidSetup, match="new API token"):
        p1.update(dict(provider="jira", version="1", action="test", base_url="https://other.atlassian.net",
                       project="RD", email="bot@org.com", token="", users='{"acc":"alex"}'))
    p1.update(dict(provider="bitbucket", version="1", action="connect", username="bot@org.com", token="btok"))
    p1.update(dict(provider="tickets", version="2", action="select", choice="jira"))
    p1.update(dict(provider="code", version="3", action="select", choice="bitbucket"))
    refresh_providers(second, p2)
    assert isinstance(second.host, Bitbucket) and isinstance(second.publisher.host, Bitbucket)
    assert isinstance(second.external, JiraTracker) and second.ticket_source == "jira"
    assert p2.status()["code"] == "bitbucket" and p2.status()["tickets"] == "jira"
