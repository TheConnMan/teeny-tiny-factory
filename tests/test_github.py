import base64
import json
import time

import httpx
import jwt
import pytest
from cryptography.hazmat.primitives.asymmetric import rsa

from factory.github import GitHub
from factory.publish import Publisher

BOT = {"type": "Bot", "login": "factory[bot]"}
HEAD = {
    "sha": "a" * 40,
    "repo": {"full_name": "Owner/Project"},
    "ref": "teeny-tiny/3-17",
}
PULL = {
    "number": 4,
    "state": "open",
    "head": HEAD,
    "base": {"ref": "main"},
    "user": BOT,
    "html_url": "https://github.com/owner/project/pull/4",
}
ROOT = "/repos/owner/project"
RUN = {
    "id": 9,
    "head_sha": HEAD["sha"],
    "head_branch": HEAD["ref"],
    "head_repository": HEAD["repo"],
    "status": "completed",
    "conclusion": "success",
}


@pytest.fixture(scope="module")
def key():
    return rsa.generate_private_key(public_exponent=65537, key_size=2048)


@pytest.fixture
def github(monkeypatch, key):
    calls = []
    pending = []
    tokens = []

    def respond(request):
        path = request.url.path
        assert request.url.host == "api.github.com"
        assert request.extensions["timeout"]["read"] == 20
        auth = request.headers["Authorization"]
        if path in (
            "/app",
            ROOT + "/installation",
            "/app/installations/23/access_tokens",
        ):
            claims = jwt.decode(
                auth.removeprefix("Bearer "), key.public_key(), algorithms=["RS256"]
            )
            assert claims["iss"] == "42"
            assert claims["iat"] < time.time() < claims["exp"] <= time.time() + 600
            if path == "/app":
                return httpx.Response(200, json={"slug": "factory"})
            if path.endswith("/installation"):
                return httpx.Response(200, json={"id": 23})
            assert request.method == "POST"
            tokens.append(f"installation-{len(tokens)}")
            return httpx.Response(
                201, json={"token": tokens[-1], "expires_at": "2099-01-01T00:00:00Z"}
            )
        calls.append(request)
        if path == "/user":
            assert auth == "Bearer human"
        else:
            assert path.startswith(ROOT + "/")
            assert auth == "Bearer " + tokens[-1] or (
                auth == "Bearer human"
                and request.method == "POST"
                and path.endswith("/comments")
            )
        outcome = pending.pop(0)
        if isinstance(outcome, Exception):
            raise outcome
        if isinstance(outcome, httpx.Response):
            return outcome
        return httpx.Response(200, json=outcome)

    client = httpx.Client
    monkeypatch.setattr(
        httpx,
        "Client",
        lambda **kwargs: client(transport=httpx.MockTransport(respond), **kwargs),
    )
    monkeypatch.setattr(time, "sleep", lambda delay: None)
    gh = GitHub("owner/project", 42, key)
    yield gh, pending, calls
    gh._client.close()
    assert not pending


def more(data):
    return httpx.Response(
        200, json=data, headers={"Link": '<https://elsewhere.invalid/page>; rel="next"'}
    )


def test_issue_event_identity_and_cache(github):
    gh, pending, calls = github
    issue = {
        "number": 3,
        "labels": [{"name": "Ship it"}],
        "updated_at": "today",
        "title": "Keep",
    }
    old = {
        "id": 2,
        "event": "labeled",
        "label": {"name": "ship it"},
        "actor": {"login": "first"},
    }
    pending.extend(
        [
            more([{"pull_request": {}}, {"state": "closed"}, {"labels": []}]),
            [issue],
            more([old]),
            [
                dict(old, id=5, actor={"login": "last"}),
                dict(old, id=6, label="other"),
                dict(old, id=9, event="assigned"),
            ],
            [issue],
            [dict(issue, updated_at="tomorrow")],
            [],
        ]
    )
    assert gh.issues("Ship it") == [dict(issue, label_actor="last", label_id=5)]
    assert gh.issues("ship it")[0]["label_id"] == 5
    assert gh.issues("ship it")[0]["label_id"] == 0
    assert calls[1].url.params["labels"] == "Ship it"
    assert calls[3].url.path == ROOT + "/issues/3/events"
    assert calls[3].url.params["page"] == "2"
    assert len(calls) == 7


def test_upload_attachment_and_update_pull_body(github):
    gh, pending, calls = github
    upload_url = "https://github.com/user-attachments/assets/1"
    pending.extend([{"url": upload_url}, PULL])
    png = b"\x89PNG\r\n\x1a\nbefore"
    assert gh.upload_attachment(4, "before.png", png) == upload_url
    assert gh.update_pull(4, "Updated body") == PULL
    upload, patch = calls
    assert upload.method == "POST"
    assert upload.url.path == ROOT + "/issues/4/attachments"
    assert upload.headers["Content-Type"].startswith("multipart/form-data")
    assert b'name="file"' in upload.content and b"before.png" in upload.content and png in upload.content
    assert patch.method == "PATCH"
    assert patch.url.path == ROOT + "/pulls/4"
    assert json.loads(patch.content) == {"body": "Updated body"}


def test_pr_body_screenshot_table(github):
    gh, pending, calls = github
    before_url = "https://github.com/user-attachments/assets/before"
    after_url = "https://github.com/user-attachments/assets/after"
    pending.extend([{"url": before_url}, {"url": after_url}, PULL])
    shots = {
        "before": base64.b64encode(b"\x89PNG\r\n\x1a\nbefore").decode(),
        "after": base64.b64encode(b"\x89PNG\r\n\x1a\nafter").decode(),
    }
    Publisher(gh)._attach_screenshots(gh, 4, "Base body", shots)
    before_req, after_req, patch = calls
    assert before_req.url.path == after_req.url.path == ROOT + "/issues/4/attachments"
    assert patch.method == "PATCH" and patch.url.path == ROOT + "/pulls/4"
    body = json.loads(patch.content)["body"]
    assert body.startswith("Base body")
    assert "| Before | After |" in body
    assert f"![before]({before_url})" in body and f"![after]({after_url})" in body


def test_open_factory_pulls(github):
    gh, pending, calls = github
    opened = dict(PULL, state="open")
    closed = dict(PULL, state="closed")
    pending.extend(
        [
            more(
                [
                    dict(PULL, user=dict(BOT, type="User")),
                    dict(PULL, user=dict(BOT, login="other[bot]")),
                    dict(PULL, head=dict(HEAD, repo={"full_name": "fork/project"})),
                    dict(PULL, head=dict(HEAD, repo=None)),
                    dict(PULL, head=dict(HEAD, ref="other")),
                    opened,
                ]
            ),
            [closed],
        ]
    )
    assert gh.pulls() == [opened]
    assert all(r.url.params["state"] == "open" for r in calls)
    assert gh.login == BOT["login"]


@pytest.mark.parametrize("token", [None, "human"])
def test_marker_requires_authentic_author(github, token):
    gh, pending, calls = github
    author = {"login": "person", "type": "User"} if token else BOT
    marker = "<!-- factory:42 -->"
    saved = {"user": author, "body": "done\n\n" + marker, "id": 25}
    spoof = dict(saved, user={"login": "someone"})
    for _ in range(2):
        if token:
            pending.append(author)
        pending.extend([more([spoof]), [] if not calls else [saved]])
        if not calls:
            pending.append(saved)
        assert gh.comment(3, "done", marker, token) == saved
    (post,) = [r for r in calls if r.method == "POST"]
    assert json.loads(post.content) == {"body": saved["body"]}
    assert post.url.path == ROOT + "/issues/3/comments"
    assert post.headers["Authorization"] == (
        "Bearer human" if token else "Bearer installation-0"
    )


@pytest.mark.parametrize(
    ("checks", "runs", "state"),
    [
        ([], [], "none"),
        ([{"status": "completed", "conclusion": "neutral"}], [RUN], "passed"),
        ([{"status": "in_progress"}], [RUN], "running"),
        ([], [dict(RUN, conclusion="failure")], "failed"),
        ([{"status": "completed", "conclusion": "cancelled"}], [RUN], "failed"),
    ],
)
def test_pr(github, checks, runs, state):
    gh, pending, calls = github
    pending.extend(
        [
            PULL,
            more({"check_runs": []}),
            {"check_runs": checks},
            {"workflow_runs": runs},
            {"state": "pending", "statuses": []},
        ]
    )
    assert gh.pr(4) == dict(PULL, ci=state, ci_url=PULL["html_url"] + "/checks")
    assert calls[1].url.path == ROOT + "/commits/" + HEAD["sha"] + "/check-runs"
    assert calls[3].url.params["head_sha"] == HEAD["sha"]
    assert calls[4].url.path == ROOT + "/commits/" + HEAD["sha"] + "/status"


@pytest.mark.parametrize(
    ("combined", "statuses", "state"),
    [
        ("failure", [{"context": "ci", "state": "failure"}], "failed"),
        ("error", [{"context": "ci", "state": "error"}], "failed"),
        ("pending", [{"context": "ci", "state": "pending"}], "running"),
        ("success", [{"context": "ci", "state": "success"}], "passed"),
        ("failure", [], "none"),
    ],
)
def test_combined_commit_status(github, combined, statuses, state):
    gh, pending, calls = github
    pending.extend(
        [
            PULL,
            more({"check_runs": []}),
            {"check_runs": []},
            {"workflow_runs": []},
            {"state": combined, "statuses": statuses},
        ]
    )
    assert gh.pr(4)["ci"] == state


def test_commit_status_failure_blocks_merge(github):
    from factory.domain import project_pr, view

    gh, pending, calls = github
    pending.extend(
        [
            PULL,
            more({"check_runs": []}),
            {"check_runs": []},
            {"workflow_runs": []},
            {"state": "failure", "statuses": [{"context": "buildkite", "state": "failure"}]},
        ]
    )
    pr = gh.pr(4)
    assert pr["ci"] == "failed" and pr["failed_checks"] == ["Commit status"]
    ticket = {}
    project_pr(ticket, pr)
    assert ticket["base_branch"] == "main"
    assert view(ticket)["can_merge"] is False


def test_merge_rejects_unexpected_base(github):
    gh, pending, calls = github
    pending.append(PULL)
    with pytest.raises(ValueError, match="base"):
        gh.merge(4, HEAD["sha"], base="release")
    assert [r.method for r in calls] == ["GET"]


@pytest.mark.parametrize("action", ["merge", "close", "rerun"])
def test_stale_head_never_written(github, action):
    gh, pending, calls = github
    pending.append(PULL)
    with pytest.raises(ValueError, match="changed"):
        getattr(gh, action)(4, "b" * 40)
    assert [r.method for r in calls] == ["GET"]


def test_refuse_unowned_pull(github):
    gh, pending, calls = github
    pending.append(dict(PULL, user=None))
    with pytest.raises(ValueError, match="belong"):
        gh.reopen(4)
    assert len(calls) == 1


def test_merge_close_reopen(github):
    gh, pending, calls = github
    pending.extend(
        [PULL, {"merged": True}, PULL, {}, PULL, {}, PULL, {"merged": False}]
    )
    gh.merge(4, HEAD["sha"])
    gh.close(4, HEAD["sha"])
    gh.reopen(4)
    with pytest.raises(ValueError, match="did not merge"):
        gh.merge(4, HEAD["sha"])
    assert calls[1].url.path == ROOT + "/pulls/4/merge"
    assert calls[1].method == "PUT"
    assert json.loads(calls[1].content) == {"sha": HEAD["sha"]}
    for request, state in [(calls[3], "closed"), (calls[5], "open")]:
        assert request.method == "PATCH"
        assert request.url.path == ROOT + "/pulls/4"
        assert json.loads(request.content) == {"state": state}


def test_rerun_exact_revision(github):
    gh, pending, calls = github
    others = [
        dict(RUN, id=10, head_sha="other"),
        dict(RUN, id=11, head_branch="other"),
        dict(RUN, id=12, head_repository={"full_name": "fork/project"}),
    ]
    pending.extend(
        [
            PULL,
            more({"workflow_runs": others}),
            {"workflow_runs": [RUN]},
            httpx.Response(201),
            PULL,
            {"workflow_runs": others},
        ]
    )
    gh.rerun(4, HEAD["sha"])
    assert calls[3].method == "POST"
    assert calls[3].url.path == ROOT + "/actions/runs/9/rerun"
    with pytest.raises(ValueError, match="No workflow"):
        gh.rerun(4, HEAD["sha"])


def test_raw_workflow_and_token_refresh(github):
    gh, pending, calls = github
    pending.extend(
        [
            httpx.Response(401),
            httpx.Response(200, text="key: value\n"),
            httpx.Response(404),
        ]
    )
    assert gh.workflow() == "key: value\n"
    assert gh.workflow() == ""
    assert calls[0].headers["Authorization"] != calls[1].headers["Authorization"]
    assert calls[2].headers["Authorization"] == calls[1].headers["Authorization"]
    assert calls[0].url.path == ROOT + "/contents/tiny-factory.yaml"
    assert calls[0].headers["Accept"] == "application/vnd.github.raw+json"


def test_retry_reads_only(github):
    gh, pending, calls = github
    pending.extend(
        [
            httpx.ReadTimeout("private"),
            httpx.Response(502),
            [],
            PULL,
            httpx.ReadTimeout("private"),
        ]
    )
    assert gh.comments(3) == []
    with pytest.raises(RuntimeError) as error:
        gh.close(4, HEAD["sha"])
    assert "private" not in str(error.value)
    assert len(calls) == 5


@pytest.mark.parametrize(
    ("code", "kind"),
    [(422, ValueError), (403, ValueError), (429, RuntimeError), (503, RuntimeError)],
)
def test_safe_write_failure(github, code, kind):
    gh, pending, calls = github
    pending.extend([PULL, httpx.Response(code, text="private")])
    with pytest.raises(kind) as error:
        gh.merge(4, HEAD["sha"])
    assert "private" not in str(error.value)
    assert len(calls) == 2


def test_create_issue_is_idempotent(github):
    gh, pending, calls = github
    marker = "<!-- tf:local:slack:C1:1700.1 -->"
    existing = dict(
        number=12,
        title="Fix bug",
        body="alex\nFix bug\n\n" + marker,
        user=dict(login="factory[bot]", type="Bot"),
    )
    pending.extend([[], existing, [existing]])
    first = gh.create_issue("Fix bug", "alex\nFix bug", ["teeny-tiny"], marker)
    second = gh.create_issue("Fix bug", "alex\nFix bug", ["teeny-tiny"], marker)
    assert first["number"] == second["number"] == 12
    assert [c.method for c in calls] == ["GET", "POST", "GET"]
    assert calls[1].url.path == ROOT + "/issues"
    assert json.loads(calls[1].content)["labels"] == ["teeny-tiny"]


def test_invalid_pem():
    gh = GitHub("owner/project", 42, "private")
    with pytest.raises(ValueError) as error:
        _ = gh.login
    assert "private" not in str(error.value)
    gh._client.close()


def test_repo_labels(github):
    gh, pending, calls = github
    pending.extend([more([{"name": "bug"}]), [{"name": "run"}]])
    assert gh.labels() == ["bug", "run"]
    assert not hasattr(gh, "alerts")
    assert calls[-1].url.path == ROOT + "/labels"


def test_domain_member_user_and_comment_dedupe():
    from factory.domain import dedupe_comment, member_user

    users = {"u1": "alex"}
    assert member_user(users, "u1", "Name", True, "factory[bot]") == {"login": "alex", "type": "User"}
    assert member_user(users, "bot", "Name", True, "factory[bot]") == {"login": "factory[bot]", "type": "Bot"}
    assert member_user(users, "x", "Name", False, "factory[bot]") == {"login": "Name", "type": "Unmapped"}
    assert member_user(users, "u1", "Name", extra={"uuid": "{u1}"}) == {
        "login": "alex", "type": "User", "uuid": "{u1}"}
    marker = "<!-- tf:test -->"
    bot = {"user": {"login": "factory[bot]", "type": "Bot"}, "body": "hi\n\n" + marker}
    assert dedupe_comment([bot], "hi", marker, "factory[bot]", True) == (bot, "hi")
    assert dedupe_comment([], "hi", marker, "factory[bot]", True) == (None, "hi\n\n" + marker)
    assert dedupe_comment([], "hi\n\n" + marker, marker, "factory[bot]", True) == (None, "hi\n\n" + marker)
    human = {"user": {"login": "factory[bot]", "type": "User"}, "body": marker}
    assert dedupe_comment([human], "hi", marker, "factory[bot]", True) == (None, "hi\n\n" + marker)
    assert dedupe_comment([human], "hi", marker, "factory[bot]", False) == (human, "hi")
    called = []
    with pytest.raises(ValueError, match="marker"):
        dedupe_comment(lambda: called.append(True), "hi", "   ", "factory[bot]")
    assert not called


def test_reviews_and_review_comments_paginate(github):
    gh, pending, calls = github
    review = {"id": 11, "state": "CHANGES_REQUESTED", "body": "Fix it"}
    comment = {"id": 12, "path": "a.py", "line": 3, "body": "Rename"}
    pending.extend([more([review]), [dict(review, id=13)], more([comment]), [dict(comment, id=14)]])
    assert gh.reviews(4) == [review, dict(review, id=13)]
    assert gh.review_comments(4) == [comment, dict(comment, id=14)]
    assert calls[0].url.path == ROOT + "/pulls/4/reviews"
    assert calls[1].url.params["page"] == "2"
    assert calls[2].url.path == ROOT + "/pulls/4/comments"
    assert calls[3].url.params["page"] == "2"


def test_review_normalization_truncates_and_skips_bot_duplicates():
    from factory.domain import normalize_review, normalize_review_comment, review_comment_text, thread

    review = normalize_review({
        "id": 8, "state": "changes_requested", "body": "x" * 5000,
        "user": {"login": "alex", "type": "User"}, "submitted_at": "2026-01-01T00:00:00Z",
    })
    assert review["state"] == "CHANGES_REQUESTED"
    assert len(review["body"]) == 4000 and review["body"].endswith("...")
    comment = normalize_review_comment({
        "id": 9, "path": "a.py", "original_line": 4, "diff_hunk": "y" * 2000,
        "body": "fix", "user": {"login": "alex", "type": "User"},
        "created_at": "2026-01-01T00:00:00Z", "pull_request_review_id": 8,
    })
    assert comment["line"] == 4 and len(comment["diff_hunk"]) == 1200
    assert "a.py:4" in review_comment_text(comment)
    issue = {
        "number": 7, "body": "Ticket", "created_at": "2026-01-01T00:00:00Z",
        "user": {"login": "alex", "type": "User"},
    }
    bot_review = dict(review, id=10, user={"login": "factory[bot]", "type": "Bot"})
    messages = thread(issue, [], "factory[bot]", [bot_review], [])
    assert all(message["text"] != review["body"] for message in messages)
