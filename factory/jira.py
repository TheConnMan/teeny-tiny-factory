"""One Jira Cloud project via REST. Trust immutable account IDs."""
import base64
import hashlib
import re
from datetime import datetime, timezone

from .adapter import HTTPAdapter, marker_body, marker_comment, paginate, timestamp_us

JIRA_URL = re.compile(r"https://[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.atlassian\.net")


def _text(value):
    if isinstance(value, str):
        return value
    if not isinstance(value, dict):
        return ""
    if value.get("type") == "hardBreak":
        return "\n"
    parts = ([value["text"]] if isinstance(value.get("text"), str) else []) + [_text(c) for c in value.get("content") or []]
    return ("\n" if value.get("type") in ("doc", "bulletList", "orderedList") else "").join(p for p in parts if p)


def _jql_quote(value): return value.replace("\\", "\\\\").replace('"', '\\"')


class JiraTracker:
    login, source = "factory[bot]", "jira"

    def __init__(self, url, email, token, project, users, client=None):
        clean = url.rstrip("/") if isinstance(url, str) else ""
        if (not JIRA_URL.fullmatch(clean.lower()) or not email or not token
                or not re.fullmatch(r"[A-Z][A-Z0-9_]*", project or "")
                or not isinstance(users, dict) or not all(isinstance(u, str) and u for u in users.values())):
            raise ValueError("Configure a Jira Cloud URL (*.atlassian.net), email, token, project key and member ID mapping.")
        self.url, self.project, self.users, self._me = clean, project, dict(users), None
        auth = base64.b64encode(f"{email}:{token}".encode()).decode()
        self.client = client if isinstance(client, HTTPAdapter) else HTTPAdapter(
            "Jira", client=client, headers={"Authorization": "Basic " + auth, "Accept": "application/json"})

    def _call(self, method, path, **kwargs):
        return self.client.json(method, f"{self.url}/{path}", **kwargs) or {}

    def _myself(self):
        if not self._me:
            self._me = self._call("GET", "rest/api/2/myself").get("accountId")
            if not self._me:
                raise RuntimeError("Jira did not return an account ID.")
        return self._me

    def verify(self):
        try:
            self._myself()
            project = self._call("GET", f"rest/api/2/project/{self.project}")
            if not isinstance(project, dict) or project.get("key") != self.project:
                raise ValueError("Check the Jira project key and access.")
        finally:
            self.client.close()

    def _number(self, uid):
        return (1 << 52) | int(hashlib.sha256(f"jira:{uid}".encode()).hexdigest()[:13], 16)

    def _user(self, user):
        aid = (user or {}).get("accountId")
        if aid in self.users:
            return dict(login=self.users[aid], type="User")
        if aid and aid == self._me:
            return dict(login=self.login, type="Bot")
        return dict(login=(user or {}).get("displayName") or "Jira", type="Unmapped")

    def _is_bot_comment(self, row):
        aid = (row.get("author") or {}).get("accountId")
        if not aid or aid != self._me:
            return False
        if self._me not in self.users:
            return True
        body = _text(row.get("body"))
        return any(p.get("key") == "tf_bot" and isinstance(p.get("value"), dict)
                   and isinstance(p["value"].get("marker"), str) and p["value"]["marker"] in body
                   for p in (row.get("properties") or []))

    def _normalize_comment(self, row):
        author = dict(login=self.login, type="Bot") if self._is_bot_comment(row) else self._user(row.get("author"))
        return dict(id=timestamp_us(row["created"]), created_at=row["created"], user=author, body=_text(row.get("body")))

    def _issue_row(self, uid, key, title, body, user, created, updated, **extra):
        return dict(number=self._number(uid), external_id=str(uid), external_source=self.source, identifier=key,
                    title=title or key, html_url=f"{self.url}/browse/{key}", body=body, user=user,
                    created_at=created, updated_at=updated, **extra)

    def _search(self, jql, fields, expand=None):
        def fetch(token):
            extra = {"nextPageToken": token} if token is not None else {}
            if expand:
                extra["expand"] = expand
            return self._call("GET", "rest/api/3/search/jql",
                              params=dict(jql=jql, fields=",".join(fields), maxResults=50, **extra))
        yield from paginate(fetch, done=lambda page: page.get("isLast"))

    def _changelog(self, row):
        cl = row.get("changelog")
        histories = list(cl.get("histories") or []) if isinstance(cl, dict) else []
        if isinstance(cl, dict) and "total" in cl and int(cl["total"]) <= len(histories):
            return histories
        start, items = 0, []
        while True:
            page = self._call("GET", f"rest/api/3/issue/{row['id']}/changelog", params=dict(startAt=start, maxResults=100))
            values = page.get("values") or []
            items.extend(values)
            start += len(values)
            if not values or page.get("isLast", start >= int(page.get("total", len(items)))):
                return items

    def labels(self):
        start, names = 0, set()
        while True:
            page = self._call("GET", "rest/api/3/label", params=dict(startAt=start, maxResults=100))
            values = page.get("values") or []
            names.update(v for v in values if isinstance(v, str) and v)
            if page.get("isLast", True) or not values:
                return sorted(names)
            start += len(values)

    def issues(self, label):
        self._myself()
        jql = f'project = "{self.project}" AND labels = "{_jql_quote(label)}" AND statusCategory != Done'
        fields = ["summary", "description", "labels", "creator", "created", "updated"]
        for page in self._search(jql, fields, expand="changelog"):
            for row in page.get("issues") or []:
                f = row["fields"]
                if label not in (f.get("labels") or []):
                    continue
                histories = sorted(self._changelog(row), key=lambda h: (h.get("created", ""), str(h.get("id", ""))))
                actor, label_id, saw_event = "", None, False
                for hist in histories:
                    for item in hist.get("items") or []:
                        if item.get("field") != "labels":
                            continue
                        before, after = set((item.get("fromString") or "").split()), set((item.get("toString") or "").split())
                        if label in after - before:
                            saw_event = True
                            actor = self.users.get((hist.get("author") or {}).get("accountId"), "")
                            label_id = (hist.get("id") or hist.get("created")) if actor else None
                        elif label in before - after:
                            saw_event, actor, label_id = True, "", None
                if not saw_event:
                    actor = self.users.get((f.get("creator") or {}).get("accountId"), "")
                    label_id = f"created:{row['id']}" if actor else None
                yield self._issue_row(row["id"], row["key"], f.get("summary"), _text(f.get("description")),
                                      self._user(f.get("creator")), f["created"], f["updated"], comments=True,
                                      label_actor=actor, label_id=label_id)

    def comments(self, uid):
        self._myself()
        start, items = 0, []
        while True:
            page = self._call("GET", f"rest/api/2/issue/{uid}/comment", params=dict(
                startAt=start, maxResults=100, expand="properties"))
            rows = page.get("comments") or []
            items.extend(self._normalize_comment(row) for row in rows)
            start += len(rows)
            if not rows or start >= int(page.get("total", len(items))):
                return items

    def comment(self, uid, body, marker):
        if not marker or not marker.strip():
            raise ValueError("Missing comment marker.")
        self._myself()
        for existing in self.comments(uid):
            if existing["user"]["type"] == "Bot" and marker in existing["body"]:
                return existing
        props = [dict(key="tf_bot", value=dict(marker=marker))]
        created = self._call("POST", f"rest/api/2/issue/{uid}/comment",
                             json=dict(body=marker_comment(body, marker), properties=props))
        return self._normalize_comment(dict(created, properties=props))

    def create_issue(self, title, body, labels, marker):
        if not title.strip() or not marker.strip():
            raise ValueError("Missing issue title or marker.")
        self._myself()
        jql = f'project = "{self.project}" AND description ~ "{_jql_quote(marker)}"'
        fields = ["summary", "description", "creator", "created", "updated"]
        for page in self._search(jql, fields):
            for row in page.get("issues") or []:
                f = row["fields"]
                if marker in _text(f.get("description")) and (f.get("creator") or {}).get("accountId") == self._me:
                    return self._issue_row(row["id"], row["key"], f.get("summary"), _text(f.get("description")),
                                           dict(login=self.login, type="Bot"), f["created"], f["updated"])
        full = marker_body(body, marker)
        created = self._call("POST", "rest/api/2/issue", json=dict(fields=dict(
            project=dict(key=self.project), summary=title.strip()[:255], description=full,
            issuetype=dict(name="Task"), labels=[v for v in (labels or []) if v])))
        now = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
        return self._issue_row(created["id"], created["key"], title.strip()[:255], full,
                               dict(login=self.login, type="Bot"), now, now)
