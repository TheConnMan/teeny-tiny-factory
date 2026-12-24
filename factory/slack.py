"""Two-way Slack Socket Mode and Block Kit adapter for one configured channel."""
import base64
import hashlib
import json
import os
import re
import socket
import ssl
import struct
from time import sleep
from urllib.parse import urlparse

import httpx

WS_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
STATUS_LABELS = {
    "queued": "Queued",
    "running": "Running",
    "publishing": "Publishing",
    "waiting_ci": "Waiting on checks",
    "merging": "Merging after checks",
    "pr_open": "PR ready",
    "question": "Needs answer",
    "merged": "Merged",
    "failed": "Failed",
    "stopped": "Stopped",
    "no_pr": "Done (no PR)",
    "closed": "Closed",
}


class SlackRateLimit(RuntimeError):
    def __init__(self, retry_after):
        super().__init__("Slack rate limit reached.")
        self.retry_after = max(1, int(retry_after))


class Socket:
    """Minimal RFC 6455 client for Slack Socket Mode (ws:// and wss://)."""

    def __init__(self, url, timeout=15):
        parsed = urlparse(url)
        if parsed.scheme not in ("ws", "wss") or not parsed.hostname:
            raise ValueError("Expected a WebSocket URL.")
        port = parsed.port or (443 if parsed.scheme == "wss" else 80)
        raw = socket.create_connection((parsed.hostname, port), timeout=timeout)
        if parsed.scheme == "wss":
            raw = ssl.create_default_context().wrap_socket(raw, server_hostname=parsed.hostname)
        self.sock = raw
        key = base64.b64encode(os.urandom(16)).decode()
        path = (parsed.path or "/") + (f"?{parsed.query}" if parsed.query else "")
        host = parsed.hostname if parsed.port is None else f"{parsed.hostname}:{port}"
        req = (
            f"GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\n"
            f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        )
        self.sock.sendall(req.encode())
        buf = b""
        while b"\r\n\r\n" not in buf:
            chunk = self.sock.recv(4096)
            if not chunk:
                self.close()
                raise RuntimeError("WebSocket handshake closed.")
            buf += chunk
            if len(buf) > 16384:
                self.close()
                raise RuntimeError("WebSocket handshake too large.")
        head, self._buf = buf.split(b"\r\n\r\n", 1)
        lines = head.decode("latin1").split("\r\n")
        if not lines or " 101 " not in lines[0]:
            self.close()
            raise RuntimeError("WebSocket upgrade rejected.")
        headers = {k.lower(): v.strip() for line in lines[1:] if ":" in line for k, v in [line.split(":", 1)]}
        accept = base64.b64encode(hashlib.sha1((key + WS_GUID).encode()).digest()).decode()
        if headers.get("sec-websocket-accept") != accept:
            self.close()
            raise RuntimeError("WebSocket accept mismatch.")

    def _read_exact(self, n):
        while len(self._buf) < n:
            chunk = self.sock.recv(max(4096, n - len(self._buf)))
            if not chunk:
                return None
            self._buf += chunk
        out, self._buf = self._buf[:n], self._buf[n:]
        return out

    def _send_frame(self, opcode, data):
        mask = os.urandom(4)
        length = len(data)
        header = bytearray([0x80 | opcode])
        if length < 126:
            header.append(0x80 | length)
        elif length < 65536:
            header.append(0x80 | 126)
            header.extend(struct.pack("!H", length))
        else:
            header.append(0x80 | 127)
            header.extend(struct.pack("!Q", length))
        header.extend(mask)
        masked = bytes(b ^ mask[i & 3] for i, b in enumerate(data))
        self.sock.sendall(bytes(header) + masked)

    def send(self, text):
        self._send_frame(0x1, text.encode("utf-8"))

    def recv(self, timeout=30):
        self.sock.settimeout(timeout)
        fragments = []
        while True:
            head = self._read_exact(2)
            if head is None:
                return None
            b1, b2 = head
            fin, opcode = bool(b1 & 0x80), b1 & 0x0F
            masked, length = bool(b2 & 0x80), b2 & 0x7F
            if length == 126:
                ext = self._read_exact(2)
                if ext is None:
                    return None
                length = struct.unpack("!H", ext)[0]
            elif length == 127:
                ext = self._read_exact(8)
                if ext is None:
                    return None
                length = struct.unpack("!Q", ext)[0]
            mask = self._read_exact(4) if masked else b""
            payload = self._read_exact(length) if length else b""
            if payload is None or (masked and mask is None):
                return None
            if masked:
                payload = bytes(b ^ mask[i & 3] for i, b in enumerate(payload))
            if opcode == 0x8:
                return None
            if opcode == 0x9:
                self._send_frame(0xA, payload)
                continue
            if opcode == 0xA:
                continue
            if opcode in (0x0, 0x1):
                fragments.append(payload)
                if fin:
                    return b"".join(fragments).decode("utf-8")

    def close(self):
        try:
            self._send_frame(0x8, b"")
        except OSError:
            pass
        try:
            self.sock.close()
        except OSError:
            pass


def _esc(text):
    return str(text or "").replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def _trim(text, limit):
    text = str(text or "").strip()
    return text if len(text) <= limit else text[: limit - 3].rstrip() + "..."


class SlackBot:
    def __init__(self, bot_token, app_token, channel, users, public_url="",
                 api="https://slack.com/api", client=None, socket_factory=None):
        if not bot_token or not app_token or not channel:
            raise ValueError("Configure Slack bot token, app token and channel.")
        if not isinstance(users, dict) or not all(
            isinstance(k, str) and k and isinstance(v, str) and v for k, v in users.items()
        ):
            raise ValueError("Configure a Slack user ID to GitHub login mapping.")
        if public_url and not public_url.startswith(("https://", "http://")):
            raise ValueError("Invalid TF_PUBLIC_URL for Slack links.")
        self.bot_token = bot_token
        self.app_token = app_token
        self.channel = channel.strip()
        self.users = dict(users)
        self.public = public_url.rstrip("/")
        self.api = api.rstrip("/")
        self.client = client or httpx.Client(timeout=15)
        self.socket_factory = socket_factory or Socket
        self._bot_user_id = ""
        self._bot_id = ""
        self._channel_id = self.channel if re.fullmatch(r"[CG][A-Z0-9]{8,}", self.channel) else ""

    def _call(self, method, payload=None, *, token=None):
        headers = {"Authorization": f"Bearer {token or self.bot_token}"}
        try:
            r = self.client.post(f"{self.api}/{method}", json=payload or {}, headers=headers)
        except httpx.HTTPError:
            raise RuntimeError(f"Slack {method} connection failed.") from None
        if r.status_code == 429:
            retry = r.headers.get("Retry-After", "5")
            raise SlackRateLimit(int(retry) if retry.isdigit() else 5)
        if r.status_code >= 500:
            raise RuntimeError(f"Slack {method} unavailable (HTTP {r.status_code}).")
        try:
            data = r.json()
        except ValueError:
            raise RuntimeError(f"Slack {method} returned invalid JSON.") from None
        if not isinstance(data, dict) or not data.get("ok"):
            raise RuntimeError(f"Slack {method} failed: {(data or {}).get('error', 'unknown')}")
        return data

    def auth(self):
        if not self._bot_user_id:
            data = self._call("auth.test")
            self._bot_user_id = data.get("user_id") or ""
            self._bot_id = data.get("bot_id") or ""
            if not self._bot_user_id:
                raise RuntimeError("Slack auth.test did not return user_id.")
        return self._bot_user_id

    def resolve_channel(self):
        if self._channel_id:
            return self._channel_id
        target = self.channel.lstrip("#").casefold()
        cursor = ""
        while True:
            payload = dict(types="public_channel,private_channel", exclude_archived=True, limit=200)
            if cursor:
                payload["cursor"] = cursor
            data = self._call("conversations.list", payload)
            for item in data.get("channels") or []:
                if (item.get("name") or "").casefold() == target and item.get("id"):
                    self._channel_id = item["id"]
                    return self._channel_id
            cursor = ((data.get("response_metadata") or {}).get("next_cursor") or "").strip()
            if not cursor:
                raise RuntimeError(f"Slack channel {self.channel} not found.")

    def parse_event(self, envelope):
        if not isinstance(envelope, dict) or envelope.get("type") != "events_api":
            return None
        event = (envelope.get("payload") or {}).get("event") or {}
        if event.get("type") not in ("app_mention", "message"):
            return None
        channel_id = self.resolve_channel()
        bot_user_id = self.auth()
        if event.get("channel") != channel_id:
            return None
        if event.get("bot_id") or event.get("bot_profile") or event.get("subtype"):
            return None
        user_id = str(event.get("user") or "")
        if not user_id or user_id == bot_user_id:
            return None
        login = self.users.get(user_id)
        if not login:
            return None
        ts = str(event.get("ts") or "")
        if not ts:
            return None
        thread_ts = str(event.get("thread_ts") or "")
        if thread_ts == ts:
            thread_ts = ""
        raw = (event.get("text") or "").strip()
        pattern = re.compile(rf"<@{re.escape(bot_user_id)}(?:\|[^>]*)?>")
        mentioned = event.get("type") == "app_mention" or bool(pattern.search(raw))
        cleaned = pattern.sub("", raw).strip()
        return dict(channel=channel_id, ts=ts, thread_ts=thread_ts, user_id=user_id,
                    login=login, text=cleaned, mentioned=mentioned)

    def render_run(self, payload):
        ref = payload.get("reference") or f"#{payload.get('ticket', '')}"
        title = _trim(payload.get("title", ""), 140)
        status = payload.get("status", "queued")
        ci = payload.get("ci", "none")
        label = "Checks failed" if status == "pr_open" and ci == "failed" else STATUS_LABELS.get(status, status)
        header = f"*{_esc(ref)}* | {_esc(title)}\n*Status:* {_esc(label)}"
        blocks = [{"type": "section", "text": {"type": "mrkdwn", "text": header}}]
        steps = payload.get("steps") or []
        if steps:
            lines = []
            for step in steps:
                state = step.get("state", "pending")
                name = _esc(_trim(step.get("name", ""), 60))
                if state == "done":
                    lines.append(f"`[x]` {name}")
                elif state == "live":
                    mark = "[!]" if status == "failed" else "[>]"
                    lines.append(f"`{mark}` *{name}*")
                else:
                    lines.append(f"`[ ]` {name}")
            blocks.append({"type": "section", "text": {"type": "mrkdwn", "text": "\n".join(lines)}})
        detail = ""
        if status == "question" and payload.get("question"):
            detail = f"*Question:*\n{_esc(_trim(payload['question'], 2200))}\n_Reply in this thread to answer._"
        elif status == "failed" and payload.get("failure"):
            detail = f"*Error:* {_esc(_trim(payload['failure'], 1200))}"
            if "limit" in payload["failure"].lower() or "timed out" in payload["failure"].lower():
                detail += ("\n*Recommendation:* Reply with a smaller scope, or ask an admin to adjust limits first. "
                           "Reply `retry` to authorize a new run under current limits. Otherwise work stays stopped.")
            else:
                detail += "\nCheck the failed step in the inbox. Reply with a correction or `retry` after fixing it."
        elif status in ("queued", "running", "publishing") and payload.get("activity"):
            detail = f"*Activity:* {_esc(_trim(payload['activity'], 260))}"
        elif payload.get("summary"):
            detail = _esc(_trim(payload["summary"], 1800))
        if detail:
            blocks.append({"type": "section", "text": {"type": "mrkdwn", "text": detail}})
        links = []
        if payload.get("ticket_url"):
            links.append(f"<{payload['ticket_url']}|{_esc(ref)}>")
        if self.public and payload.get("ticket"):
            links.append(f"<{self.public}/t/{payload['ticket']}|Inbox>")
        if payload.get("pr_url") and payload.get("pr_number"):
            links.append(f"<{payload['pr_url']}|PR #{payload['pr_number']}>")
        if payload.get("ci_url") and ci and ci != "none":
            links.append(f"<{payload['ci_url']}|Checks: {_esc(ci)}>")
        meta = [f"Run {payload['run']}"] if payload.get("run") else []
        if payload.get("cost_usd"):
            meta.append(f"${float(payload['cost_usd']):.2f}")
        footer = " | ".join(links + meta)
        if footer:
            blocks.append({"type": "context", "elements": [{"type": "mrkdwn", "text": footer}]})
        fallback = _trim(f"{ref} {title} - {label}", 240)
        return fallback, blocks

    def send_run(self, row):
        channel_id = self.resolve_channel()
        if row.get("channel") and row["channel"] != channel_id:
            raise ValueError("This run belongs to a different Slack channel.")
        text, blocks = self.render_run(row["payload"])
        if row.get("message_ts"):
            data = self._call("chat.update", dict(
                channel=channel_id, ts=row["message_ts"], text=text, blocks=blocks
            ))
            return channel_id, data.get("ts") or row["message_ts"]
        body = dict(channel=channel_id, text=text, blocks=blocks, unfurl_links=False, unfurl_media=False)
        if row.get("thread_ts"):
            body["thread_ts"] = row["thread_ts"]
        data = self._call("chat.postMessage", body)
        ts = data.get("ts")
        if not ts:
            raise RuntimeError("Slack chat.postMessage did not return ts.")
        return channel_id, ts

    def open_socket(self):
        data = self._call("apps.connections.open", token=self.app_token)
        url = data.get("url")
        if not url:
            raise RuntimeError("Slack apps.connections.open did not return url.")
        return url

    def listen(self, on_event, stop=None, timeout=30):
        self.auth()
        self.resolve_channel()
        ws = self.socket_factory(self.open_socket())
        try:
            while not (stop and stop.is_set()):
                try:
                    raw = ws.recv(timeout=timeout)
                except socket.timeout:
                    continue
                if raw is None or (stop and stop.is_set()):
                    break
                envelope = json.loads(raw)
                env_id = envelope.get("envelope_id")
                kind = envelope.get("type")
                if kind == "disconnect":
                    if env_id:
                        ws.send(json.dumps({"envelope_id": env_id}))
                    break
                if kind == "events_api":
                    parsed = self.parse_event(envelope)
                    if parsed:
                        for attempt in range(5):
                            try:
                                on_event(parsed)
                                break
                            except BlockingIOError:
                                if attempt == 4:
                                    raise
                                sleep(0.2 * (attempt + 1))
                if env_id:
                    ws.send(json.dumps({"envelope_id": env_id}))
        finally:
            ws.close()
