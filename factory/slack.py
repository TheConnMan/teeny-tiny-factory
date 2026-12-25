"""Two-way Slack Socket Mode and Block Kit adapter for one configured channel."""
import re
from contextlib import suppress
from threading import Event
from time import sleep

from slack_sdk import WebClient
from slack_sdk.errors import SlackApiError
from slack_sdk.socket_mode.response import SocketModeResponse
from slack_sdk.socket_mode.websocket_client import SocketModeClient

STATUS_LABELS = {
    "queued": "Queued", "running": "Running", "publishing": "Publishing",
    "waiting_ci": "Waiting on checks", "merging": "Merging after checks", "pr_open": "PR ready",
    "question": "Needs answer", "merged": "Merged", "failed": "Failed",
    "stopped": "Stopped", "no_pr": "Done (no PR)", "closed": "Closed",
}

class SlackRateLimit(RuntimeError):
    def __init__(self, retry_after):
        super().__init__("Slack rate limit reached.")
        self.retry_after = max(1, int(retry_after))

def _esc(text):
    return str(text or "").replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")

def _trim(text, limit):
    text = str(text or "").strip()
    return text if len(text) <= limit else text[: limit - 3].rstrip() + "..."

class SlackBot:
    def __init__(self, bot_token, app_token, channel, users, public_url="",
                 api="https://slack.com/api", web_client=None, socket_client=None):
        if not bot_token or not app_token or not channel:
            raise ValueError("Configure Slack bot token, app token and channel.")
        if not isinstance(users, dict) or not all(
            isinstance(k, str) and k and isinstance(v, str) and v for k, v in users.items()
        ):
            raise ValueError("Configure a Slack user ID to GitHub login mapping.")
        if public_url and not public_url.startswith(("https://", "http://")):
            raise ValueError("Invalid TF_PUBLIC_URL for Slack links.")
        self.bot_token, self.app_token, self.channel = bot_token, app_token, channel.strip()
        self.users, self.public = dict(users), public_url.rstrip("/")
        self.api, self.socket_client = api.rstrip("/"), socket_client
        self.web_client = web_client or WebClient(token=bot_token, base_url=self.api, timeout=15, retry_handlers=[])
        self._channel_id = self.channel if re.fullmatch(r"[CG][A-Z0-9]{8,}", self.channel) else ""

    def _call(self, method, payload=None):
        try:
            response = self.web_client.api_call(method, json=payload or {})
        except SlackApiError as exc:
            status = exc.response.status_code or 0
            if status == 429:
                retry = exc.response.headers.get("Retry-After", "5")
                raise SlackRateLimit(int(retry) if str(retry).isdigit() else 5) from None
            error = exc.response.get("error", "unknown")
            raise RuntimeError(f"Slack {method} unavailable (HTTP {status})." if status >= 500
                               else f"Slack {method} failed: {error}") from None
        except OSError:
            raise RuntimeError(f"Slack {method} connection failed.") from None
        if not response.get("ok"):
            raise RuntimeError(f"Slack {method} failed: {response.get('error', 'unknown')}")
        return response.data

    def auth(self):
        self._bot_user_id = getattr(self, "_bot_user_id", "") or self._call("auth.test").get("user_id") or ""
        if not self._bot_user_id: raise RuntimeError("Slack auth.test did not return user_id.")
        return self._bot_user_id

    def resolve_channel(self):
        if self._channel_id:
            return self._channel_id
        target, cursor = self.channel.lstrip("#").casefold(), ""
        while True:
            payload = dict(types="public_channel,private_channel", exclude_archived=True, limit=200,
                           **({"cursor": cursor} if cursor else {}))
            data = self._call("conversations.list", payload)
            for item in data.get("channels") or []:
                if (item.get("name") or "").casefold() == target and item.get("id"):
                    self._channel_id = item["id"]
                    return self._channel_id
            cursor = ((data.get("response_metadata") or {}).get("next_cursor") or "").strip()
            if not cursor:
                raise RuntimeError(f"Slack channel {self.channel} not found.")

    def parse_event(self, envelope):
        event = (envelope.get("payload") or {}).get("event") or {} if (
            isinstance(envelope, dict) and envelope.get("type") == "events_api") else {}
        if event.get("type") not in ("app_mention", "message"):
            return None
        channel_id, bot_user_id = self.resolve_channel(), self.auth()
        if (event.get("channel") != channel_id or event.get("bot_id")
                or event.get("bot_profile") or event.get("subtype")):
            return None
        user_id, ts = str(event.get("user") or ""), str(event.get("ts") or "")
        login = self.users.get(user_id)
        if not user_id or user_id == bot_user_id or not login or not ts:
            return None
        thread_ts = str(event.get("thread_ts") or "")
        thread_ts = "" if thread_ts == ts else thread_ts
        raw = (event.get("text") or "").strip()
        pattern = re.compile(rf"<@{re.escape(bot_user_id)}(?:\|[^>]*)?>")
        mentioned = event.get("type") == "app_mention" or bool(pattern.search(raw))
        return dict(channel=channel_id, ts=ts, thread_ts=thread_ts, user_id=user_id,
                    login=login, text=pattern.sub("", raw).strip(), mentioned=mentioned)

    def render_run(self, payload):
        ref = payload.get("reference") or f"#{payload.get('ticket', '')}"
        title, status, ci = _trim(payload.get("title", ""), 140), payload.get("status", "queued"), payload.get("ci", "none")
        label = "Checks failed" if status == "pr_open" and ci == "failed" else STATUS_LABELS.get(status, status)
        blocks = [{"type": "section", "text": {"type": "mrkdwn", "text": f"*{_esc(ref)}* | {_esc(title)}\n*Status:* {_esc(label)}"}}]
        if steps := payload.get("steps") or []:
            lines = []
            for step in steps:
                state, name = step.get("state", "pending"), _esc(_trim(step.get("name", ""), 60))
                mark = ("[!]" if status == "failed" else "[>]") if state == "live" else "[x]" if state == "done" else "[ ]"
                lines.append(f"`{mark}` {f'*{name}*' if state == 'live' else name}")
            blocks.append({"type": "section", "text": {"type": "mrkdwn", "text": "\n".join(lines)}})
        detail = ""
        if status == "question" and (question := payload.get("question")):
            detail = f"*Question:*\n{_esc(_trim(question, 2200))}\n_Reply in this thread to answer._"
        elif status == "failed" and (failure := payload.get("failure")):
            detail = f"*Error:* {_esc(_trim(failure, 1200))}"
            limited = "limit" in failure.lower() or "timed out" in failure.lower()
            detail += ("\n*Recommendation:* Reply with a smaller scope, or ask an admin to adjust limits first. "
                       "Reply `retry` to authorize a new run under current limits. Otherwise work stays stopped."
                       if limited else "\nCheck the failed step in the inbox. Reply with a correction or `retry` after fixing it.")
        elif status in ("queued", "running", "publishing") and (activity := payload.get("activity")):
            detail = f"*Activity:* {_esc(_trim(activity, 260))}"
        elif summary := payload.get("summary"):
            detail = _esc(_trim(summary, 1800))
        if detail:
            blocks.append({"type": "section", "text": {"type": "mrkdwn", "text": detail}})
        links = ([f"<{payload['ticket_url']}|{_esc(ref)}>"] if payload.get("ticket_url") else []) + (
            [f"<{self.public}/t/{payload['ticket']}|Inbox>"] if self.public and payload.get("ticket") else []) + (
            [f"<{payload['pr_url']}|PR #{payload['pr_number']}>"] if payload.get("pr_url") and payload.get("pr_number") else []) + (
            [f"<{payload['ci_url']}|Checks: {_esc(ci)}>"] if payload.get("ci_url") and ci and ci != "none" else [])
        meta = ([f"Run {payload['run']}"] if payload.get("run") else []) + (
            [f"${float(payload['cost_usd']):.2f}"] if payload.get("cost_usd") else [])
        if footer := " | ".join(links + meta):
            blocks.append({"type": "context", "elements": [{"type": "mrkdwn", "text": footer}]})
        return _trim(f"{ref} {title} - {label}", 240), blocks

    def send_run(self, row):
        channel_id = self.resolve_channel()
        if row.get("channel") and row["channel"] != channel_id:
            raise ValueError("This run belongs to a different Slack channel.")
        text, blocks = self.render_run(row["payload"])
        if row.get("message_ts"):
            data = self._call("chat.update", dict(channel=channel_id, ts=row["message_ts"], text=text, blocks=blocks))
            return channel_id, data.get("ts") or row["message_ts"]
        body = dict(channel=channel_id, text=text, blocks=blocks, unfurl_links=False, unfurl_media=False,
                    **({"thread_ts": row["thread_ts"]} if row.get("thread_ts") else {}))
        if not (ts := self._call("chat.postMessage", body).get("ts")):
            raise RuntimeError("Slack chat.postMessage did not return ts.")
        return channel_id, ts

    def listen(self, on_event, stop=None, timeout=30):
        self.auth()
        self.resolve_channel()
        client = (self.socket_client or SocketModeClient)(
            app_token=self.app_token, web_client=self.web_client, auto_reconnect_enabled=False, request_timeout=timeout)
        done, failure = Event(), []

        def handle_request(sock, request):
            try:
                if request.type == "events_api" and (parsed := self.parse_event(request.to_dict())):
                    for attempt in range(5):
                        try:
                            on_event(parsed)
                            break
                        except BlockingIOError:
                            if attempt == 4: raise
                            sleep(0.2 * (attempt + 1))
                if request.envelope_id:
                    sock.send_socket_mode_response(SocketModeResponse(envelope_id=request.envelope_id))
                if request.type == "disconnect": done.set()
            except BaseException as exc:
                failure.append(exc)
                done.set()

        client.socket_mode_request_listeners.append(handle_request)
        try:
            client.connect()
            while not done.is_set() and not (stop and stop.is_set()) and client.is_connected():
                done.wait(0.05)
            if failure: raise failure[0]
        finally:
            with suppress(Exception):
                client.close()
