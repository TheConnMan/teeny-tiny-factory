"""Unit and integration tests for Jira Cloud, Bitbucket Cloud and hexagonal ports."""
import base64
import hashlib
import hmac
import json
import socket
import subprocess
from types import SimpleNamespace

import pytest
import requests
from requests import HTTPError, Response

from factory.bitbucket import Bitbucket
from factory.engine import Engine
from factory.hooks import hooks
from factory.jira import JiraTracker
from factory.main import provider_store, refresh_providers
from factory.providers import InvalidSetup
from factory.publish import Publisher
from factory.store import Store
from test_engine import Jobs, finish_pr, finish_result, start_worker, system  # noqa: F401
from test_publish import encode


def http_error(status):
    r = Response()
    r.status_code = status
    return HTTPError(f"HTTP {status}", response=r)


class FakeJiraClient:
    def __init__(self, me="acc-bot", project="RD"):
        self.me = me
        self.project = project
        self.labels_pages = [{"values": ["bug", "teeny-tiny"], "isLast": True}]
        self.issues_data = []
        self.changelogs = {}
        self.comments_by_id = {}
        self.created = []
        self.closed = False
        self.create_pages = None

    def myself(self):
        return {"accountId": self.me}

    def get_project(self, key):
        if key != self.project:
            raise http_error(404)
        return {"key": key}

    def enhanced_jql(self, jql, fields="*all", nextPageToken=None, limit=None, expand=None):
        if "description ~" in jql:
            if self.create_pages is not None:
                idx = 0 if nextPageToken is None else int(nextPageToken)
                return self.create_pages[idx]
            return {"issues": [i for i in self.issues_data if i["key"] in {c["key"] for c in self.created}], "isLast": True}
        return {"issues": self.issues_data, "isLast": True}

    def get(self, path, params=None):
        if path == "rest/api/3/label":
            idx = 0 if (params or {}).get("startAt", 0) == 0 else 1
            return self.labels_pages[idx]
        if path.endswith("/changelog"):
            uid = path.split("/")[-2]
            rows = self.changelogs.get(uid, [])
            start = int((params or {}).get("startAt", 0))
            chunk = rows[start:start + 1]
            return {"values": chunk, "total": len(rows), "isLast": start + len(chunk) >= len(rows)}
        if path.endswith("/comment"):
            uid = path.split("/")[-2]
            rows = self.comments_by_id.get(uid, [])
            return {"comments": rows, "total": len(rows)}
        raise AssertionError(f"Unexpected Jira GET {path}")

    def post(self, path, data=None):
        if path.endswith("/comment"):
            uid = path.split("/")[-2]
            rows = self.comments_by_id.setdefault(uid, [])
            row = {
                "id": str(len(rows) + 1),
                "author": {"accountId": self.me, "displayName": "Bot"},
                "body": data["body"],
                "created": f"2026-01-01T00:00:{len(rows) + 1:02d}+0000",
                "properties": data.get("properties") or [],
            }
            rows.append(row)
            return row
        raise AssertionError(f"Unexpected Jira POST {path}")

    def issue_create(self, fields):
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
        return {"id": str(num), "key": key}

    def close(self):
        self.closed = True


class FakeBBPR:
    def __init__(self, data, statuses=None, conflict=False, comments=None):
        self.data = data
        self._statuses = list(statuses or [])
        self._conflict = conflict
        self._comments = list(comments or [])
        self.merge_result = None

    @property
    def is_merged(self):
        return self.data["state"] == "MERGED"

    @property
    def has_conflict(self):
        return self._conflict

    def statuses(self):
        return iter(self._statuses)

    def comments(self):
        return iter(SimpleNamespace(data=c) for c in self._comments)

    def comment(self, raw):
        row = {
            "id": len(self._comments) + 1,
            "user": self.data["author"],
            "created_on": f"2026-01-01T00:01:{len(self._comments) + 1:02d}+00:00",
            "content": {"raw": raw},
            "deleted": False,
        }
        self._comments.append(row)
        return SimpleNamespace(data=row)

    def merge(self):
        if self.merge_result is not None:
            return self.merge_result
        self.data["state"] = "MERGED"
        self.data["closed_by"] = {"nickname": "alex"}
        return self.data

    def decline(self):
        self.data["state"] = "DECLINED"
        return self.data


class FakeBBCloud:
    url = "https://api.bitbucket.org/2.0"

    def __init__(self, full_name="org/project", user=None, mainbranch="main", workflow_yaml="check: true\n"):
        self.full_name = full_name
        self._user = user if user is not None else {"uuid": "{bot-uuid}", "nickname": "factory[bot]"}
        self.prs = {}
        self.commits = {}
        self.triggered = []
        self.workflow_yaml = workflow_yaml
        self.closed = False
        self.get_calls = []
        self.puts = []
        self.commit_gets = 0
        self.repo_obj = SimpleNamespace(
            data={"full_name": full_name, "mainbranch": {"name": mainbranch}},
            pullrequests=SimpleNamespace(get=self._get_pr, create=self._create_pr),
            commits=SimpleNamespace(get=self._get_commit),
            pipelines=SimpleNamespace(trigger=lambda branch, commit=None: self.triggered.append((branch, commit))),
            get_source_file=self._source_file,
        )
        self.workspaces = SimpleNamespace(
            get=lambda ws: SimpleNamespace(repositories=SimpleNamespace(get=lambda slug: self.repo_obj))
        )

    def _get_commit(self, sha):
        self.commit_gets += 1
        return SimpleNamespace(hash=self.commits.get(sha, sha))

    def get(self, path, params=None, absolute=False):
        self.get_calls.append((path, params, absolute))
        if path == "user":
            if self._user is False:
                raise http_error(403)
            return self._user
        if path == f"repositories/{self.full_name}/pullrequests":
            states = set((params or {}).get("state") or [])
            if isinstance((params or {}).get("state"), str):
                states = {params["state"]}
            rows = [p.data for p in self.prs.values() if not states or p.data["state"] in states]
            return {"values": rows}
        raise AssertionError(f"Unexpected BB GET {path}")

    def _source_file(self, ref, path):
        if self.workflow_yaml is None:
            raise http_error(404)
        return self.workflow_yaml.encode()

    def _get_pr(self, pr_id):
        if pr_id not in self.prs:
            raise http_error(404)
        return self.prs[pr_id]

    def put(self, path, data=None, **kwargs):
        self.puts.append((path, data))
        prefix = f"repositories/{self.full_name}/pullrequests/"
        if path.startswith(prefix):
            pr = self.prs[int(path.rsplit("/", 1)[1])]
            pr.data.update(data or {})
            return pr.data
        raise AssertionError(f"Unexpected BB PUT {path}")

    def _create_pr(self, title, source_branch, destination_branch=None, description=None):
        pr_id = max(self.prs, default=0) + 1
        sha = self.commits.get(source_branch, "a" * 40)
        data = {
            "id": pr_id,
            "state": "OPEN",
            "title": title,
            "description": description,
            "updated_on": "2026-01-01T00:02:00+00:00",
            "author": self._user,
            "links": {"html": {"href": f"https://bitbucket.org/{self.full_name}/pull-requests/{pr_id}"}},
            "source": {"branch": {"name": source_branch}, "commit": {"hash": sha}, "repository": {"full_name": self.full_name}},
            "destination": {"branch": {"name": destination_branch or "main"}},
        }
        pr = FakeBBPR(data)
        self.prs[pr_id] = pr
        return pr

    def close(self):
        self.closed = True


def test_jira_issues_adf_changelog_creation_label_pagination_and_create():
    client = FakeJiraClient(me="user-acc", project="RD")
    client.issues_data.extend([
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
    client.changelogs["30130"] = []
    client.changelogs["30129"] = [
        {"id": "10", "created": "2026-01-01T00:01:00+0000", "author": {"accountId": "stranger"},
         "items": [{"field": "labels", "fromString": "", "toString": "teeny-tiny"}]},
        {"id": "12", "created": "2026-01-01T00:03:00+0000", "author": {"accountId": "user-acc"},
         "items": [{"field": "labels", "fromString": "", "toString": "teeny-tiny"}]},
    ]
    with pytest.raises(ValueError, match="atlassian.net"):
        JiraTracker("https://evil.example.com", "bot@org.com", "tok", "RD", {"user-acc": "alex"}, client=client)

    jira = JiraTracker("https://org.atlassian.net", "bot@org.com", "secret-tok", "RD",
                       {"user-acc": "alex"}, client=client)
    jira.verify()
    assert client.closed and jira.labels() == ["bug", "teeny-tiny"]
    rows = {r["identifier"]: r for r in jira.issues("teeny-tiny")}
    r1, r2 = rows["RD-2152"], rows["RD-2153"]
    assert r1["external_id"] == "30129" and r1["external_source"] == "jira"
    assert 2**52 <= r1["number"] < 2**53
    assert r1["body"] == "Line one\nLine two"
    assert r1["label_actor"] == "alex" and r1["label_id"] == "12"
    assert r2["label_actor"] == "alex" and r2["label_id"] == "created:30130"

    # Human quoting marker in personal-account mode is NOT treated as Bot.
    marker = "<!-- tf:run:1:question -->"
    client.comments_by_id["30129"] = [{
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
    assert len(client.comments_by_id["30129"]) == 2

    # Idempotent issue creation exhausts pagination before creating.
    sm = "<!-- tf:local:slack:C1:1.1 -->"
    client.create_pages = [
        {"issues": [], "nextPageToken": "1", "isLast": False},
        {"issues": [{
            "id": "999", "key": "RD-999",
            "fields": {"summary": "Existing", "description": f"Hi\n\n{sm}",
                       "creator": {"accountId": "user-acc"},
                       "created": "2026-01-01T00:00:00+0000", "updated": "2026-01-01T00:00:00+0000"},
        }], "isLast": True},
    ]
    found = jira.create_issue("Fix bug", "Details", ["teeny-tiny"], sm)
    assert found["identifier"] == "RD-999" and found["external_id"] == "999" and not client.created


def test_real_atlassian_clients_url_retry_and_redirect_guards(monkeypatch):
    # Verify real atlassian-python-api clients fail fast on 429 (even on nested Bitbucket clients), block redirects, and use /2.0/user.
    jira = JiraTracker("https://org.atlassian.net", "bot@org.com", "jtok", "RD", {"acc": "alex"})
    assert jira.client.retry_with_header is False

    bb = Bitbucket("org/project", "bb-tok", username="bot@org.com")
    assert bb._cloud.retry_with_header is False

    seen = []

    def fake_send(request, **kwargs):
        seen.append((request.url, kwargs.get("allow_redirects"), kwargs.get("timeout")))
        resp = requests.Response()
        resp.url = request.url
        if request.url == "https://api.bitbucket.org/2.0/user":
            resp.status_code = 200
            resp._content = json.dumps({"uuid": "{bot-1}", "nickname": "bot"}).encode()
            resp.headers["Content-Type"] = "application/json"
            return resp
        if request.url == "https://api.bitbucket.org/2.0/workspaces/org":
            resp.status_code = 429
            resp.headers["Retry-After"] = "1800"
            resp._content = b"rate limited"
            return resp
        if request.url.startswith("https://api.bitbucket.org/2.0/repositories/org/project/pullrequests"):
            resp.status_code = 302
            resp.headers["Location"] = "http://169.254.169.254/latest/meta-data/"
            return resp
        raise AssertionError(f"Unexpected URL {request.url}")

    monkeypatch.setattr(bb._cloud._session, "send", fake_send)
    assert bb.login == "bot"
    assert seen[0] == ("https://api.bitbucket.org/2.0/user", False, 20)
    # Nested workspaces.get() hitting HTTP 429 with Retry-After: 1800 must fail immediately without sleeping.
    with pytest.raises(RuntimeError, match="Bitbucket request failed"):
        bb.git_remote()
    # 302 redirect to metadata IP must be blocked immediately.
    with pytest.raises(RuntimeError, match="Bitbucket request failed"):
        bb.pulls()


def test_bitbucket_adapter_identity_unmapped_rate_limit_and_sha_guards():
    # Fail closed if /user refuses access (never accept arbitrary authors).
    denied = FakeBBCloud("org/project", user=False)
    bb_denied = Bitbucket("org/project", "bb-tok", username="bot@org.com", client=denied)
    with pytest.raises(ValueError, match="403"):
        bb_denied.verify()

    cloud = FakeBBCloud("org/project", user={"uuid": "{bot}", "nickname": "bot"}, workflow_yaml="check: pytest\n")
    bb = Bitbucket("org/project", "bb-secret-token", username="bot@org.com", users={"{alex}": "alex"}, client=cloud)
    bb.verify()
    assert cloud.closed and bb.can_reopen is False

    # Git always uses x-token-auth even when Atlassian email is used for REST API.
    remote, auth, default = bb.git_remote()
    assert remote == "https://bitbucket.org/org/project.git" and default == "main"
    assert base64.b64decode(auth.removeprefix("Basic ")).decode() == "x-token-auth:bb-secret-token"
    assert bb.workflow() == "check: pytest\n" and not hasattr(bb, "alerts")

    full_sha = "b" * 40
    cloud.commits["teeny-tiny/7-1"] = full_sha[:12]
    cloud.commits[full_sha[:12]] = full_sha
    created = bb.create_pull("teeny-tiny/7-1", "main", "Fix", "Body")
    assert created["number"] == 1 and created["head"]["sha"] == full_sha and bb.owned_pull(created)
    bb.update_pull(1, "Updated body")
    assert cloud.prs[1].data["description"] == "Updated body"
    assert cloud.puts[-1] == ("repositories/org/project/pullrequests/1", {"description": "Updated body"})

    # pulls() lists rows directly with ZERO commit GETs (rate-limit safe).
    cloud.commit_gets = 0
    assert len(bb.pulls()) == 1 and cloud.commit_gets == 0
    assert bb.find_pull("teeny-tiny/7-1")["head"]["sha"] == full_sha

    # Spoofed nickname without mapped UUID becomes Unmapped; mapped UUID becomes User.
    cloud.prs[1]._comments.extend([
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
    def broken_statuses():
        yield {"name": "a", "state": "SUCCESSFUL"}
        raise http_error(503)

    cloud.prs[1].statuses = broken_statuses
    with pytest.raises(RuntimeError, match="Bitbucket request failed"):
        bb.pr(1)

    # Status and conflict projection.
    cloud.prs[1].statuses = lambda: iter([{"name": "build", "state": "FAILED"}])
    cloud.prs[1]._conflict = True
    pr = bb.pr(1)
    assert pr["ci"] == "failed" and pr["failed_checks"] == ["build"] and not pr["mergeable"] and pr["mergeable_state"] == "dirty"

    # SHA-bound rerun, merge confirmation, decline, and reopen refusal.
    with pytest.raises(ValueError, match="changed"):
        bb.merge(1, "c" * 40)
    bb.rerun(1, full_sha)
    assert cloud.triggered == [("teeny-tiny/7-1", full_sha)]
    cloud.prs[1].merge_result = {"task_status": "PENDING"}
    with pytest.raises(RuntimeError, match="did not complete"):
        bb.merge(1, full_sha)
    cloud.prs[1].merge_result = None
    bb.close(1, full_sha)
    assert cloud.prs[1].data["state"] == "DECLINED"
    with pytest.raises(ValueError, match="cannot reopen"):
        bb.reopen(1)
    cloud.prs[1].data["state"] = "OPEN"
    bb.merge(1, full_sha)
    assert cloud.prs[1].is_merged


def test_jira_and_bitbucket_end_to_end_with_real_git_and_engine(tmp_path, pg_uri):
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

    cloud = FakeBBCloud("org/project", user={"uuid": "{bot}", "nickname": "factory[bot]"})
    cloud.workflow_yaml = "check: test -f README.md\n"
    orig_create = cloud._create_pr

    def create_with_real_sha(title, source_branch, destination_branch=None, description=None):
        cloud.commits[source_branch] = git("rev-parse", source_branch)
        pr = orig_create(title, source_branch, destination_branch, description)
        pr._statuses = [{"name": "ci", "state": "SUCCESSFUL"}]
        return pr

    orig_get_pr = cloud._get_pr

    def get_with_real_sha(pr_id):
        pr = orig_get_pr(pr_id)
        branch = pr.data["source"]["branch"]["name"]
        pr.data["source"]["commit"]["hash"] = git("rev-parse", branch)
        return pr

    cloud.repo_obj.pullrequests.create = create_with_real_sha
    cloud.repo_obj.pullrequests.get = get_with_real_sha
    bb = Bitbucket("org/project", "bb-token", username="bot@org.com", client=cloud)
    bb.git_remote = lambda: (str(tmp_path), "", "main")

    jclient = FakeJiraClient(me="bot-acc", project="RD")
    jira = JiraTracker("https://org.atlassian.net", "bot@org.com", "jira-tok", "RD", {"dev-acc": "alex"}, client=jclient)

    from psycopg.rows import dict_row
    from psycopg_pool import ConnectionPool

    with ConnectionPool(pg_uri, kwargs={"row_factory": dict_row}) as pool:
        cfg = dict(TF_REPO="org/project", TF_ALLOWED_LOGINS="alex")
        jobs = Jobs()
        engine = Engine(Store(pool), None, bb, Publisher(bb), jobs, cfg, external=jira)
        engine.ticket_source = "jira"
        engine.sync()
        jclient.issues_data.append({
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
        finish_result(engine, jobs, pool, {"README.md": encode("hello\nworld\n")}, impact="low")
        ticket = engine.state()["tickets"][0]
        assert "[skip ci]" in git("log", "-1", "--pretty=%B", ticket["branch"])
        assert ticket["status"] == "pr_open" and ticket["pr_number"] == 1
        assert any(path.endswith("/pullrequests/1") for path, _ in cloud.puts)
        assert "## Proof of work" in cloud.prs[1].data["description"]
        assert "Impact: **low**" in cloud.prs[1].data["description"]
        engine.action("close", n, {"sha": ticket["head_sha"]}, "alex")
        assert engine.state()["tickets"][0]["can_reopen"] is False
        cloud.prs[1].data["state"] = "OPEN"
        engine.sync()
        ticket = engine.state()["tickets"][0]
        engine.action("merge", n, {"sha": ticket["head_sha"]}, "alex")
        assert engine.state()["tickets"][0]["status"] == "merged" and cloud.prs[1].is_merged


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
    jira = JiraTracker("https://org.atlassian.net", "bot@org.com", "jtok", "RD", {"u": "alex"}, client=FakeJiraClient())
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
    bb = Bitbucket("org/project", "bb-tok", username="bot@org.com", client=FakeBBCloud("org/project"))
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
