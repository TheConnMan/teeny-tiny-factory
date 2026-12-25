"""Synthetic Slack Socket Mode, Block Kit, and PostgreSQL integration tests."""
import base64
import hashlib
import json
import socket
import struct
from threading import Event, Thread
from time import sleep

import pgserver
import pytest
from psycopg.rows import dict_row
from psycopg_pool import ConnectionPool
from slack_sdk.errors import SlackApiError
from slack_sdk.socket_mode.websocket_client import SocketModeClient

from factory.engine import Engine
from factory.gate import create_gate
from factory.publish import Publisher
from factory.slack import SlackBot
from factory.store import Store
from test_engine import Jobs, Repo, race


WS_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"


def _ws_recv_exact(conn, n):
    buf = b""
    while len(buf) < n:
        chunk = conn.recv(n - len(buf))
        if not chunk:
            return None
        buf += chunk
    return buf


def _ws_send_frame(conn, opcode, payload=b""):
    head = bytearray([0x80 | opcode])
    length = len(payload)
    if length < 126:
        head.append(length)
    elif length < 65536:
        head.append(126)
        head.extend(struct.pack("!H", length))
    else:
        head.append(127)
        head.extend(struct.pack("!Q", length))
    conn.sendall(bytes(head) + payload)


def _ws_read_frame(conn):
    head = _ws_recv_exact(conn, 2)
    if not head:
        return None, None
    b1, b2 = head
    opcode = b1 & 0x0F
    masked, length = bool(b2 & 0x80), b2 & 0x7F
    if length == 126:
        ext = _ws_recv_exact(conn, 2)
        if ext is None:
            return None, None
        length = struct.unpack("!H", ext)[0]
    elif length == 127:
        ext = _ws_recv_exact(conn, 8)
        if ext is None:
            return None, None
        length = struct.unpack("!Q", ext)[0]
    mask = _ws_recv_exact(conn, 4) if masked else b""
    if masked and mask is None:
        return None, None
    payload = _ws_recv_exact(conn, length) if length else b""
    if payload is None:
        return None, None
    if masked:
        payload = bytes(b ^ mask[i & 3] for i, b in enumerate(payload))
    return opcode, payload


def _ws_handshake(conn):
    req = b""
    while b"\r\n\r\n" not in req:
        chunk = conn.recv(4096)
        if not chunk:
            return False
        req += chunk
    headers = {
        key.lower(): value.strip()
        for line in req.decode("latin1").split("\r\n")[1:]
        if ":" in line
        for key, value in [line.split(":", 1)]
    }
    accept = base64.b64encode(
        hashlib.sha1((headers["sec-websocket-key"] + WS_GUID).encode()).digest()
    ).decode()
    conn.sendall(
        (
            "HTTP/1.1 101 Switching Protocols\r\n"
            "Upgrade: websocket\r\nConnection: Upgrade\r\n"
            f"Sec-WebSocket-Accept: {accept}\r\n\r\n"
        ).encode()
    )
    return True


def _ws_close(conn):
    _ws_send_frame(conn, 0x8, b"")
    _ws_read_frame(conn)


class FakeSocketServer:
    """Minimal local RFC 6455 server that sends queued envelopes and records ACKs."""

    def __init__(self, sessions):
        self.sessions = list(sessions)
        self.acks = []
        self.connections = 0
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.sock.bind(("127.0.0.1", 0))
        self.sock.listen(5)
        self.port = self.sock.getsockname()[1]
        self.url = f"ws://127.0.0.1:{self.port}/link"
        self._stop = Event()
        self._thread = Thread(target=self._serve, daemon=True)
        self._thread.start()

    def _serve(self):
        self.sock.settimeout(0.2)
        while not self._stop.is_set() and self.connections < len(self.sessions):
            try:
                conn, _ = self.sock.accept()
            except socket.timeout:
                continue
            batch = self.sessions[self.connections]
            self.connections += 1
            with conn:
                conn.settimeout(5)
                if not _ws_handshake(conn):
                    continue
                for envelope in batch:
                    _ws_send_frame(conn, 0x1, json.dumps(envelope).encode("utf-8"))
                    if envelope.get("envelope_id"):
                        opcode, payload = _ws_read_frame(conn)
                        if opcode == 0x1 and payload:
                            self.acks.append(json.loads(payload))
                _ws_send_frame(conn, 0x8, b"")

    def close(self):
        self._stop.set()
        self._thread.join(timeout=2)
        self.sock.close()


class FocusedSocketServer:
    """Loopback RFC 6455 server that runs one scripted handler per connection."""

    def __init__(self, handler, max_connections=1):
        self.handler = handler
        self.max_connections = max_connections
        self.connections = 0
        self.errors = []
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.sock.bind(("127.0.0.1", 0))
        self.sock.listen(5)
        self.port = self.sock.getsockname()[1]
        self.url = f"ws://127.0.0.1:{self.port}/link"
        self._stop = Event()
        self._thread = Thread(target=self._serve, daemon=True)
        self._thread.start()

    def _serve(self):
        self.sock.settimeout(0.2)
        while not self._stop.is_set() and self.connections < self.max_connections:
            try:
                conn, _ = self.sock.accept()
            except socket.timeout:
                continue
            self.connections += 1
            index = self.connections
            try:
                with conn:
                    conn.settimeout(2)
                    if not _ws_handshake(conn):
                        continue
                    self.handler(conn, index)
            except Exception as exc:
                self.errors.append(exc)

    def raise_errors(self):
        assert not self.errors, self.errors

    def close(self):
        self._stop.set()
        self._thread.join(timeout=2)
        self.sock.close()


class SlackGitHub(Repo):
    def __init__(self, path):
        super().__init__(path)
        self.created_issues = []
        self.comment_log = []
        self.next_issue = 40
        self.pr_ci = "passed"
        self.pr_num = 90

    def issues(self, label):
        return list(self.created_issues) + super().issues(label)

    def create_issue(self, title, body, labels, marker):
        for issue in self.created_issues:
            if marker in issue["body"]:
                return issue
        num = self.next_issue
        self.next_issue += 1
        issue = dict(
            number=num,
            title=title,
            body=body if marker in body else f"{body}\n\n{marker}",
            html_url=f"https://github.test/org/repo/issues/{num}",
            created_at="2026-01-01T00:00:00Z",
            updated_at="2026-01-01T00:00:00Z",
            user=dict(login=self.login, type="Bot"),
            comments=0,
            label_id=num,
            label_actor="",
        )
        self.created_issues.append(issue)
        return issue

    def comment(self, number, body, marker, token=None):
        entry = dict(
            id=len(self.comment_log) + 100,
            number=number,
            body=body if marker in body else f"{body}\n\n{marker}",
            created_at="2026-01-01T00:01:00Z",
            user=dict(login=self.login, type="Bot"),
        )
        self.comment_log.append(entry)
        return entry

    def comments(self, number):
        return [c for c in self.comment_log if c["number"] == number]

    def pr(self, number):
        return dict(self.pull(), ci=self.pr_ci, ci_url=f"https://example.test/{self.pr_num}/checks", mergeable=True)


class FakeSlackResponse:
    def __init__(self, data, status_code=200, headers=None):
        self.data = data
        self.status_code = status_code
        self.headers = headers or {}

    def get(self, key, default=None):
        return self.data.get(key, default)

    def __getitem__(self, key):
        return self.data[key]


class FakeWebClient:
    def __init__(self, api):
        self.api = api
        self.token = "xoxb-test"
        self.base_url = "https://slack.com/api"

    def api_call(self, method, json=None, token=None, **kwargs):
        return self.api.respond(method, json or {}, token=token)

    def apps_connections_open(self, **kwargs):
        token = kwargs.get("token") or kwargs.get("app_token")
        return self.api.respond("apps.connections.open", {}, token=token)


class FakeSlackAPI:
    def __init__(self, ws_url="ws://127.0.0.1:1/unused"):
        self.ws_url = ws_url
        self.posts = []
        self.updates = []
        self.fail_next = []
        self._seq = 0
        self.web_client = FakeWebClient(self)
        self.socket_client = SocketModeClient

    def respond(self, method, body, token=None):
        body = dict(body or {})
        if method == "auth.test":
            return FakeSlackResponse(dict(ok=True, user_id="U_BOT", bot_id="B_BOT"))
        if method == "conversations.list":
            return FakeSlackResponse(dict(
                ok=True,
                channels=[
                    dict(id="C0999999999", name="general"),
                    dict(id="C0123456789", name="testing"),
                ],
                response_metadata=dict(next_cursor=""),
            ))
        if method == "apps.connections.open":
            assert token == "xapp-test"
            return FakeSlackResponse(dict(ok=True, url=self.ws_url))
        if self.fail_next:
            raise SlackApiError("Slack API error", response=self.fail_next.pop(0))
        if method == "chat.postMessage":
            self._seq += 1
            ts = f"1700000.{self._seq:03d}"
            record = dict(body, ts=ts)
            self.posts.append(record)
            return FakeSlackResponse(dict(ok=True, ts=ts, channel=body["channel"]))
        if method == "chat.update":
            self.updates.append(dict(body))
            return FakeSlackResponse(dict(ok=True, ts=body["ts"], channel=body["channel"]))
        raise AssertionError(f"Unexpected Slack API method: {method}")

def _blocks_text(blocks):
    parts = []
    for b in blocks:
        if "text" in b:
            parts.append(b["text"]["text"])
        for el in b.get("elements", []):
            parts.append(el.get("text", ""))
    return "\n".join(parts)


@pytest.fixture
def slack_env(tmp_path):
    gh = SlackGitHub(tmp_path)
    gh.git("init", "-b", "main")
    gh.main(**{"README.md": "original\n"})
    publisher = Publisher(gh)
    jobs = Jobs()
    cfg = dict(
        TF_REPO=gh.repo,
        TF_ALLOWED_LOGINS="alex",
        TF_PUBLIC_URL="https://factory.test",
        TF_SLACK_COALESCE_SECONDS="0",
    )
    with pgserver.get_server(tmp_path / "db", cleanup_mode="delete") as pg:
        with ConnectionPool(pg.get_uri(), kwargs={"row_factory": dict_row}) as pool:
            yield pool, gh, publisher, jobs, cfg


def test_socket_mode_mention_single_updated_card_restart_and_reply(slack_env):
    pool, gh, publisher, jobs, cfg = slack_env
    envelopes = [
        [
            {"type": "hello"},
            # Bot's own message and wrong-channel message must be ignored
            {
                "envelope_id": "env-bot",
                "type": "events_api",
                "payload": {"event": {"type": "message", "channel": "C0123456789",
                                      "user": "U_BOT", "bot_id": "B_BOT", "ts": "1700.001", "text": "<@U_BOT> loop"}},
            },
            {
                "envelope_id": "env-wrong-ch",
                "type": "events_api",
                "payload": {"event": {"type": "app_mention", "channel": "C0999999999",
                                      "user": "U_ALEX", "ts": "1700.002", "text": "<@U_BOT> wrong channel"}},
            },
            # Unmapped user and mapped-but-disallowed user must be rejected
            {
                "envelope_id": "env-unmapped",
                "type": "events_api",
                "payload": {"event": {"type": "app_mention", "channel": "C0123456789",
                                      "user": "U_STRANGER", "ts": "1700.003", "text": "<@U_BOT> stranger"}},
            },
            {
                "envelope_id": "env-disallowed",
                "type": "events_api",
                "payload": {"event": {"type": "app_mention", "channel": "C0123456789",
                                      "user": "U_BOB", "ts": "1700.004", "text": "<@U_BOT> not allowed"}},
            },
            # Valid mention + duplicate message event with the SAME ts (Slack sends both!)
            {
                "envelope_id": "env-mention",
                "type": "events_api",
                "payload": {"event": {"type": "app_mention", "channel": "C0123456789",
                                      "user": "U_ALEX", "ts": "1700.010",
                                      "text": "<@U_BOT> Fix login timeout\nInclude a regression test."}},
            },
            {
                "envelope_id": "env-dup-msg",
                "type": "events_api",
                "payload": {"event": {"type": "message", "channel": "C0123456789",
                                      "user": "U_ALEX", "ts": "1700.010",
                                      "text": "<@U_BOT> Fix login timeout\nInclude a regression test."}},
            },
            {"envelope_id": "env-disc", "type": "disconnect"},
        ],
        # Reconnect session replays the exact same mention -> must be deduplicated
        [
            {
                "envelope_id": "env-replay",
                "type": "events_api",
                "payload": {"event": {"type": "app_mention", "channel": "C0123456789",
                                      "user": "U_ALEX", "ts": "1700.010",
                                      "text": "<@U_BOT> Fix login timeout\nInclude a regression test."}},
            },
        ],
    ]
    ws_server = FakeSocketServer(envelopes)
    try:
        api = FakeSlackAPI(ws_server.url)
        bot = SlackBot(
            "xoxb-test", "xapp-test", "#testing",
            {"U_ALEX": "alex", "U_BOB": "bob"},
            "https://factory.test",
            web_client=api.web_client, socket_client=api.socket_client,
        )
        store_a = Store(pool)
        node_a = Engine(store_a, gh, gh, publisher, jobs, cfg, slack=True)
        # First connection processes batch + disconnect; second connection verifies reconnect + dedupe
        bot.listen(node_a.handle_slack, timeout=2)
        bot.listen(node_a.handle_slack, timeout=2)
        assert ws_server.connections == 2
        assert len(ws_server.acks) == 8

        # Only ONE GitHub issue created despite bot/wrong-channel/unmapped/disallowed/duplicate/replay
        assert len(gh.created_issues) == 1
        issue = gh.created_issues[0]
        n = issue["number"]
        assert issue["title"] == "Fix login timeout"

        # Deliver initial queued post: posted IN the original mention thread (1700.010)
        assert store_a.deliver_slack(bot) is True
        assert len(api.posts) == 1
        assert api.posts[0]["channel"] == "C0123456789"
        assert api.posts[0]["thread_ts"] == "1700.010"
        run1_ts = api.posts[0]["ts"]
        assert "Queued" in _blocks_text(api.posts[0]["blocks"])

        # Advance job: claim -> prepare -> launch stays Queued until worker contact.
        for _ in range(4):
            node_a.tick()
        assert store_a.deliver_slack(bot) is True
        assert len(api.posts) == 1  # No extra routine post!
        assert api.updates[-1]["ts"] == run1_ts
        waiting_text = _blocks_text(api.updates[-1]["blocks"])
        assert "Queued" in waiting_text and "Waiting for worker contact." in waiting_text
        assert "`[>]` *Plan*" not in waiting_text

        key = next(iter(jobs.started))
        gate = create_gate(pool, {})
        worker = gate.test_client()
        worker.environ_base["HTTP_AUTHORIZATION"] = "Bearer " + jobs.token(*key)
        assert worker.get("/task").status_code == 200
        node_a.tick()
        assert store_a.deliver_slack(bot) is True
        assert "`[>]` *Plan*" in _blocks_text(api.updates[-1]["blocks"])
        assert worker.post("/checkpoint", json=dict(index=1, summary="Plan complete", files={})).status_code == 200
        assert worker.post("/log", json=dict(kind="agent", text="Editing auth.py timeout")).status_code == 200
        node_a.tick()
        assert store_a.deliver_slack(bot) is True
        assert len(api.posts) == 1
        assert api.updates[-1]["ts"] == run1_ts
        text_mid = _blocks_text(api.updates[-1]["blocks"])
        assert "`[x]` Plan" in text_mid
        assert "`[>]` *Implement*" in text_mid
        assert "Editing auth.py timeout" in text_mid

        # Simulate full process restart: brand-new Store, Engine, SlackBot against same PostgreSQL
        store_b = Store(pool)
        node_b = Engine(store_b, gh, gh, publisher, jobs, cfg, slack=True)
        bot_b = SlackBot(
            "xoxb-test", "xapp-test", "#testing",
            {"U_ALEX": "alex", "U_BOB": "bob"},
            "https://factory.test",
            web_client=api.web_client, socket_client=api.socket_client,
        )
        assert worker.post("/result", json=dict(
            status="question", summary="Need timeout value", question="Should timeout be 30s or 60s?", files={}
        )).status_code == 200
        node_b.tick()
        assert store_b.deliver_slack(bot_b) is True
        # STILL the exact same durable timestamp after restart!
        assert len(api.posts) == 1
        assert api.updates[-1]["ts"] == run1_ts
        q_text = _blocks_text(api.updates[-1]["blocks"])
        assert "Needs answer" in q_text
        assert "Should timeout be 30s or 60s?" in q_text
        assert "Reply in this thread to answer." in q_text

        # Thread reply (without needing @mention) feeds the SAME inbox conversation and starts Run 2
        reply_event = bot_b.parse_event({
            "type": "events_api",
            "payload": {"event": {"type": "message", "channel": "C0123456789",
                                  "user": "U_ALEX", "ts": "1700.050", "thread_ts": "1700.010",
                                  "text": "Use 30s."}},
        })
        assert node_b.handle_slack(reply_event) == n
        ticket = next(t for t in node_b.state()["tickets"] if t["number"] == n)
        assert ticket["status"] == "queued"
        assert any(m["text"] == "Use 30s." and m["name"] == "alex" for m in ticket["messages"])

        # Run 2 posts ONE new progress card in the same thread 1700.010
        assert store_b.deliver_slack(bot_b) is True
        assert len(api.posts) == 2
        assert api.posts[1]["thread_ts"] == "1700.010"
        run2_ts = api.posts[1]["ts"]
        assert run2_ts != run1_ts

        # Run 2 produces a PR -> updates run2_ts with PR and Checks links
        for _ in range(4):
            node_b.tick()
        key2 = [k for k in jobs.started if k != key][0]
        worker2 = gate.test_client()
        worker2.environ_base["HTTP_AUTHORIZATION"] = "Bearer " + jobs.token(*key2)
        content = base64.b64encode(b"updated\n").decode()
        assert worker2.post("/result", json=dict(
            status="pr", summary="Set timeout to 30s", files={"README.md": content}, tested=["pytest"]
        )).status_code == 200
        node_b.tick()
        assert store_b.deliver_slack(bot_b) is True
        assert len(api.posts) == 2
        assert api.updates[-1]["ts"] == run2_ts
        pr_text = _blocks_text(api.updates[-1]["blocks"])
        assert "PR ready" in pr_text
        assert f"PR #{gh.pr_num}" in pr_text
        assert f"https://factory.test/t/{n}" in pr_text

        # Syncing PR checks updates the SAME run2_ts with check status
        node_b.sync()
        assert store_b.deliver_slack(bot_b) is True
        assert len(api.posts) == 2
        assert api.updates[-1]["ts"] == run2_ts
        assert "Checks: passed" in _blocks_text(api.updates[-1]["blocks"])
    finally:
        ws_server.close()


def test_coalescing_rate_limit_retries_and_github_parent_post(slack_env):
    pool, gh, publisher, jobs, cfg = slack_env
    cfg = dict(cfg, TF_SLACK_COALESCE_SECONDS="60")
    api = FakeSlackAPI()
    bot = SlackBot(
        "xoxb-test", "xapp-test", "C0123456789",
        {"U_ALEX": "alex"},
        "https://factory.test",
        web_client=api.web_client, socket_client=api.socket_client,
    )
    store_a, store_b = Store(pool), Store(pool)
    node_a = Engine(store_a, gh, gh, publisher, jobs, cfg, slack=True)
    node_b = Engine(store_b, gh, gh, publisher, jobs, cfg, slack=True)

    # GitHub-originated issue #7 -> parent post in channel (no thread_ts)
    node_a.sync()
    assert store_a.deliver_slack(bot) is True
    assert len(api.posts) == 1
    assert "thread_ts" not in api.posts[0]
    parent_ts = api.posts[0]["ts"]
    assert store_b.slack_ticket("C0123456789", parent_ts) == 7

    # Claim and launch job
    for _ in range(4):
        node_a.tick()
    # Status transition queued -> running is urgent, delivers immediately on same parent_ts
    assert store_a.deliver_slack(bot) is True
    assert api.updates[-1]["ts"] == parent_ts
    updates_before = len(api.updates)

    # Multiple rapid activity logs within 60s coalesce window must NOT emit immediate updates
    key = next(iter(jobs.started))
    gate = create_gate(pool, {})
    worker = gate.test_client()
    worker.environ_base["HTTP_AUTHORIZATION"] = "Bearer " + jobs.token(*key)
    for step_msg in ("Reading file 1", "Reading file 2", "Reading file 3"):
        assert worker.post("/log", json=dict(kind="agent", text=step_msg)).status_code == 200
        node_a.tick()
    assert store_a.deliver_slack(bot) is False
    assert len(api.updates) == updates_before

    # When coalesce window expires, only ONE coalesced update is sent with the LATEST activity
    with pool.connection() as c:
        c.execute("UPDATE slack_runs SET due=now() WHERE ticket=7")
    # Simulate 429 rate limit on first attempt, then success on retry from replica B
    api.fail_next.append(FakeSlackResponse(
        dict(ok=False, error="ratelimited"), status_code=429, headers={"Retry-After": "1"}
    ))
    assert store_a.deliver_slack(bot) is False
    with pool.connection() as c:
        row = c.execute("SELECT attempts FROM slack_runs WHERE ticket=7 AND run=1").fetchone()
        assert row["attempts"] == 1
        c.execute("UPDATE slack_runs SET due=now() WHERE ticket=7")
    assert store_b.deliver_slack(bot) is True
    assert len(api.updates) == updates_before + 1
    assert api.updates[-1]["ts"] == parent_ts
    assert "Reading file 3" in _blocks_text(api.updates[-1]["blocks"])
    assert "Reading file 1" not in _blocks_text(api.updates[-1]["blocks"])

    # Reply in the GitHub-originated parent thread feeds the same ticket #7
    assert worker.post("/result", json=dict(status="no_pr", summary="Done check", files={})).status_code == 200
    node_b.tick()
    assert store_b.deliver_slack(bot) is True
    reply = dict(channel="C0123456789", ts="1700.999", thread_ts=parent_ts,
                 user_id="U_ALEX", login="alex", text="Please also update docs", mentioned=False)
    # Concurrent delivery on both replicas -> only one succeeds; replay is deduplicated
    def try_handle(engine):
        try:
            return engine.handle_slack(reply)
        except BlockingIOError:
            return "busy"

    results = race([node_a, node_b], try_handle)
    assert results.count(7) == 1
    assert node_b.handle_slack(reply) is None
    assert len(gh.comments(7)) == 2  # run result + single deduplicated reply


def test_limit_card_asks_before_retry():
    bot = SlackBot("test", "test", "testing", {"one": "alex"})
    for reason in ["Spending limit reached.", "The agent reached its time or idle limit."]:
        _, blocks = bot.render_run(dict(status="failed", failure=reason, ticket=7))
        text = _blocks_text(blocks)
        assert "retry" in text and "limits" in text and reason in text


def test_web_client_uses_supported_kwargs(monkeypatch):
    import factory.slack as slack_module

    seen = {}

    class FakeWebClient:
        def __init__(self, **kwargs):
            seen.update(kwargs)

    monkeypatch.setattr(slack_module, "WebClient", FakeWebClient)
    bot = SlackBot("xoxb-test", "xapp-test", "C0123456789", {"U_ALEX": "alex"})
    assert seen == dict(token="xoxb-test", base_url="https://slack.com/api", timeout=15, retry_handlers=[])
    assert isinstance(bot.web_client, FakeWebClient)


def test_listen_builds_socket_client_from_injected_factory():
    api = FakeSlackAPI()
    seen, clients = {}, []

    class FakeSocketClient:
        def __init__(self, **kwargs):
            seen.update(kwargs)
            self.socket_mode_request_listeners = []
            self.closed = False
            clients.append(self)

        def connect(self):
            pass

        def is_connected(self):
            return False

        def close(self):
            self.closed = True

    bot = SlackBot(
        "xoxb-test", "xapp-test", "C0123456789",
        {"U_ALEX": "alex"},
        web_client=api.web_client, socket_client=FakeSocketClient,
    )
    bot.listen(lambda event: None, timeout=7)
    assert seen == dict(app_token="xapp-test", web_client=api.web_client,
                        auto_reconnect_enabled=False, request_timeout=7)
    assert clients[0].closed


def _bot_for_socket(url):
    api = FakeSlackAPI(url)
    return SlackBot(
        "xoxb-test", "xapp-test", "C0123456789",
        {"U_ALEX": "alex"},
        web_client=api.web_client, socket_client=api.socket_client,
    )


def test_socket_mode_ping_pong_and_ack_continue():
    pongs = []
    acks = []

    def handler(conn, index):
        _ws_send_frame(conn, 0x9, b"keepalive")
        opcode, payload = _ws_read_frame(conn)
        pongs.append((opcode, payload))
        _ws_send_frame(conn, 0x1, json.dumps({"envelope_id": "env-ping", "type": "hello"}).encode())
        opcode, payload = _ws_read_frame(conn)
        acks.append((opcode, json.loads(payload)))
        _ws_close(conn)

    server = FocusedSocketServer(handler)
    try:
        bot = _bot_for_socket(server.url)
        bot.listen(lambda event: None, timeout=2)
        server.raise_errors()
        assert pongs == [(0xA, b"keepalive")]
        assert acks == [(0x1, {"envelope_id": "env-ping"})]
        assert server.connections == 1
    finally:
        server.close()


def test_socket_mode_retries_blocking_io_and_acks():
    calls = []

    def handle(event):
        calls.append(event["text"])
        if len(calls) < 3:
            raise BlockingIOError

    envelope = {
        "envelope_id": "env-retry",
        "type": "events_api",
        "payload": {"event": {"type": "app_mention", "channel": "C0123456789",
                              "user": "U_ALEX", "ts": "1700.010", "text": "<@U_BOT> retry me"}},
    }
    server = FakeSocketServer([[envelope]])
    try:
        bot = _bot_for_socket(server.url)
        bot.listen(handle, timeout=2)
        assert calls == ["retry me", "retry me", "retry me"]
        assert server.acks == [{"envelope_id": "env-retry"}]
    finally:
        server.close()


def test_socket_mode_idle_timeout_then_valid_envelope_and_ack():
    acks = []

    def handler(conn, index):
        sleep(0.35)
        _ws_send_frame(conn, 0x1, json.dumps({"envelope_id": "env-idle", "type": "hello"}).encode())
        opcode, payload = _ws_read_frame(conn)
        acks.append((opcode, json.loads(payload)))
        _ws_close(conn)

    server = FocusedSocketServer(handler)
    try:
        bot = _bot_for_socket(server.url)
        bot.listen(lambda event: None, timeout=0.1)
        server.raise_errors()
        assert acks == [(0x1, {"envelope_id": "env-idle"})]
        assert server.connections == 1
    finally:
        server.close()


@pytest.mark.parametrize("ending", ["close", "eof"])
def test_socket_mode_exits_cleanly_and_reconnects_after(ending):
    acks = []

    def handler(conn, index):
        if index == 1:
            if ending == "close":
                _ws_close(conn)
            return
        _ws_send_frame(conn, 0x1, json.dumps({"envelope_id": "env-reconnect", "type": "hello"}).encode())
        opcode, payload = _ws_read_frame(conn)
        acks.append((opcode, json.loads(payload)))
        _ws_close(conn)

    server = FocusedSocketServer(handler, max_connections=2)
    try:
        bot = _bot_for_socket(server.url)
        bot.listen(lambda event: None, timeout=1)
        bot.listen(lambda event: None, timeout=1)
        server.raise_errors()
        assert server.connections == 2
        assert acks == [(0x1, {"envelope_id": "env-reconnect"})]
    finally:
        server.close()
