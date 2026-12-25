"""Shared offline browser, loopback and synthetic provider helpers."""
from __future__ import annotations

import base64
import hashlib
import hmac
import os
from contextlib import contextmanager
from pathlib import Path
from threading import Thread
from types import SimpleNamespace

from playwright.sync_api import expect
from werkzeug.serving import make_server

from factory.web import create_app
from test_publish import Fake


def b64(text: str) -> str:
    return base64.b64encode(text.encode()).decode()


def issue(**overrides):
    row = dict(
        number=7,
        title="Change",
        body="A small change.",
        html_url="https://test/7",
        label_id=1,
        label_actor="alex",
        comments=0,
        user=dict(login="alex"),
        created_at="2026-01-01T00:00:00Z",
        updated_at="2026-01-01T00:00:00Z",
    )
    row.update(overrides)
    return row


class SyntheticGitHub(Fake):
    """In-memory tracker/code host backed by real local Git operations."""

    def __init__(self, path: Path, *, issues=None, workflow="check: test -f README.md"):
        super().__init__(path)
        self.repo = "org/project"
        self._root = "/repos/org/project"
        self.login = "demo[bot]"
        self.bot = True
        self.created = False
        self.fail = False
        self.merged = 0
        self.closed = 0
        self.branch = None
        self.issue_rows = [issue()] if issues is None else issues
        self.comment_rows = []
        self.comment_calls = []
        self.merge_calls = []
        self.workflow_text = workflow
        self.pr_ci = "passed"
        self.pr_mergeable = True
        self.pr_mergeable_state = "clean"

    def labels(self):
        return ["teeny-tiny", "bug"]

    def issues(self, label):
        return [dict(row) for row in self.issue_rows]

    def workflow(self):
        return self.workflow_text

    def comments(self, number):
        return self.comment_rows.copy() if number == 7 else []

    def comment(self, number, body, marker, token=None):
        self.comment_calls.append(dict(number=number, body=body, marker=marker, token=token))
        row = dict(
            id=1000 + len(self.comment_calls),
            body=(marker + "\n" if marker else "") + body,
            user=dict(login=self.login, type="Bot"),
            created_at="2026-01-01T00:01:00Z",
        )
        self.comment_rows.append(row)
        return dict(id=row["id"])

    def pull(self, number=None, timeout=None):
        state = "closed" if self.merged or self.closed else "open"
        return dict(
            number=9,
            state=state,
            merged=bool(self.merged),
            merged_at="2026-01-01T00:02:00Z" if self.merged else None,
            merged_by=dict(login="alex") if self.merged else None,
            head=dict(ref=self.branch, sha=self.git("rev-parse", self.branch)),
            html_url="https://example.test/9",
            base=dict(ref="main"),
            ci=self.pr_ci,
            mergeable=self.pr_mergeable,
            mergeable_state=self.pr_mergeable_state,
            additions=1,
            deletions=0,
        )

    def pr(self, number):
        return self.pull()

    def pulls(self):
        return [self.pull()] if self.created else []

    def find_pull(self, branch):
        return self.pull() if self.created else None

    def create_pull(self, branch, base, title, body):
        assert not self.created
        self.branch = branch
        self.created = True
        return self.pull()

    def merge(self, number, sha, base=None):
        current = self.pull()
        assert current["state"] == "open" and current["head"]["sha"] == sha
        if base is not None:
            assert base == current["base"]["ref"]
        self.merged += 1
        self.merge_calls.append((number, sha))

    def close(self, number, sha):
        assert self.pull()["head"]["sha"] == sha
        self.closed += 1

    def reopen(self, number):
        self.closed = 0

    def rerun(self, number, sha):
        assert self.pull()["head"]["sha"] == sha
        self.pr_ci = "running"

    def alerts(self):
        return []


# Backwards-compatible names used by the eval suite.
EvalGitHub = SyntheticGitHub


class SyntheticCluster:
    def __init__(self):
        self.key = os.urandom(32)
        self.image = "worker:eval"
        self.started = {}
        self.deleted = []

    def token(self, job, attempt):
        return hmac.digest(self.key, f"{job}/{attempt}".encode(), "sha256").hex()

    def digest(self, job, attempt):
        return hashlib.sha256(self.token(job, attempt).encode()).hexdigest()

    def start(self, job, attempt, deadline, image):
        assert (job, attempt) not in self.started
        self.started[job, attempt] = "running"

    def status(self, job, attempt):
        return self.started.get((job, attempt), "missing")

    def delete(self, job, attempt):
        self.deleted.append((job, attempt))
        self.started.pop((job, attempt), None)


EvalCluster = SyntheticCluster


@contextmanager
def serve(node, pool, directory, providers=None, **config):
    server = make_server("127.0.0.1", 0, None, threaded=True)
    origin = f"http://127.0.0.1:{server.server_port}"
    settings = dict(TF_ORIGINS=origin, TF_SECRETS_DIR=str(directory),
                    TF_REPO=node.repo, TF_PUBLIC_URL=origin)
    settings.update(config)
    server.app = create_app(node, pool, settings, providers)
    thread = Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        yield origin
    finally:
        server.shutdown()
        server.server_close()
        thread.join(2)


def login(browser, origin, name, width, errors, setup=None):
    page = browser.new_page(viewport={"width": width, "height": 800}, color_scheme="dark")
    page.set_default_timeout(5000)
    page.on("pageerror", lambda error: errors.append(str(error)))
    if setup:
        setup(page)
    page.goto(origin)
    expect(page).to_have_url(origin + "/login")
    fits(page)
    page.locator('[name=username]').fill(name)
    page.locator('[name=password]').fill("sample")
    page.locator('form button').click()
    expect(page).to_have_url(origin + "/")
    expect(page.locator(".logout-form input")).not_to_have_value("")
    return page


def fits(page):
    assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")


def seed_tickets(node, tickets):
    import time

    now = int(time.time())
    with node.store.lock(0) as conn:
        for item in tickets:
            ticket = {
                "number": item["number"], "title": item["title"], "body": item.get("body", item["title"]),
                "created_at": now, "updated_at": item.get("updated_at", now),
                "status": item.get("status", "stopped"), "started_by": item.get("started_by", "alex"),
                "run": 0, "messages": [{"at": now, "who": "ticket", "text": item.get("body", item["title"])}],
                "summary": "", "steps": [],
            }
            if "started_by_id" in item:
                ticket["started_by_id"] = item["started_by_id"]
            node.store.save(conn, ticket)


def save_ticket(node, number, **changes):
    import time

    with node.store.lock(number) as conn:
        ticket = node.store.ticket(conn, number)
        ticket.update(changes)
        ticket["updated_at"] = int(time.time()) + 1
        node.store.save(conn, ticket)
