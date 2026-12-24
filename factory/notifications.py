"""Send only a ticket reference, outcome and link to one configured Slack channel."""
import re
import httpx


class Slack:
    def __init__(self, url, public, client=None):
        if not re.fullmatch(r"https://hooks\.slack\.com/services/[\w-]+/[\w-]+/[\w-]+", url):
            raise ValueError("Expected a Slack incoming webhook.")
        if not public.startswith("https://"):
            raise ValueError("Set TF_PUBLIC_URL for Slack links.")
        self.url = url
        self.public = public.rstrip("/")
        self.client = client or httpx.Client(timeout=8)

    def send(self, event):
        link = f"{self.public}/t/{event['ticket']}"
        text = f"{event['reference']} {event['message']}\n{link}"
        try:
            r = self.client.post(self.url, json=dict(text=text, mrkdwn=False, unfurl_links=False, unfurl_media=False))
        except httpx.TransportError:
            return False
        return r.status_code == 200 and r.text.strip() == "ok"
