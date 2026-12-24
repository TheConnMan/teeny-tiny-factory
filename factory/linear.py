"""One Linear team. Trust immutable member IDs, never display names."""
import hashlib
import re
from datetime import datetime
from uuid import NAMESPACE_URL, uuid5

import httpx

MARKER = re.compile(r"<!--[^>]{1,200}-->")


class Linear:
    login = "factory[bot]"
    source = "linear"

    def __init__(self, key, team, users, client=None):
        if not team or not isinstance(users, dict) or not all(isinstance(u, str) and u for u in users.values()):
            raise ValueError("Configure a Linear team and a member ID to GitHub login mapping.")
        self.team, self.users = team, users
        self.client = client or httpx.Client(timeout=20, headers={"Authorization": key})
        self.viewer = None

    def query(self, doc, **variables):
        try:
            response = self.client.post("https://api.linear.app/graphql",
                                        json={"query": doc, "variables": variables})
            data = response.raise_for_status().json()
            if data.get("errors") or not data.get("data"):
                raise ValueError
            return data["data"]
        except (httpx.HTTPError, ValueError):
            raise RuntimeError("Linear request failed.") from None

    def pages(self, field, fields, **variables):
        cursor = None
        while True:
            selection = "{nodes {" + fields + "} pageInfo {hasNextPage endCursor}}"
            if field == "issues":
                query = "query($filter: IssueFilter!, $after: String){issues(first:50,after:$after,filter:$filter)" + selection + "}"
                page = self.query(query, after=cursor, **variables)[field]
            else:
                query = ("query($id: String!, $after: String){issue(id:$id){" + field
                         + "(first:50,after:$after)" + selection + "}}")
                page = self.query(query, after=cursor, **variables)["issue"][field]
            yield from page["nodes"]
            info = page["pageInfo"]
            if not info["hasNextPage"]:
                break
            if not info["endCursor"] or info["endCursor"] == cursor:
                raise RuntimeError("Invalid Linear pagination.")
            cursor = info["endCursor"]

    def _viewer(self):
        if not self.viewer:
            self.viewer = self.query("{viewer{id}}")["viewer"]["id"]
        return self.viewer

    def user(self, user):
        uid = (user or {}).get("id")
        if uid in self.users:
            return dict(login=self.users[uid], type="User")
        if uid and uid == self.viewer:
            return dict(login=self.login, type="Bot")
        return dict(login=(user or {}).get("displayName") or "Linear", type="Unmapped")

    def _factory_comment(self, row, issue_id):
        uid = (row.get("user") or {}).get("id")
        if not uid or uid != self.viewer:
            return False
        if self.viewer not in self.users:
            return True
        cid = (row.get("id") or "").lower()
        if not issue_id or not cid:
            return False
        return any(cid == str(uuid5(NAMESPACE_URL, issue_id + m)) for m in MARKER.findall(row.get("body") or ""))

    def verify(self):
        try:
            result = self.query("""query($key:String!){viewer{id} teams(filter:{key:{eq:$key}}){
                nodes{key members(first:250){nodes{id}}}}}""", key=self.team)
            team = result["teams"]["nodes"][0]
            if not result["viewer"]["id"] or team["key"] != self.team or not set(self.users) <= {
                    u["id"] for u in team["members"]["nodes"]}:
                raise ValueError("Check the team key and member IDs.")
        finally:
            self.client.close()

    def labels(self):
        cursor, names = None, set()
        while True:
            page = self.query("""query($after:String){issueLabels(first:100,after:$after){
                nodes{name team{key}} pageInfo{hasNextPage endCursor}}}""", after=cursor)["issueLabels"]
            names.update(row["name"] for row in page["nodes"] if not row["team"] or row["team"]["key"] == self.team)
            if not page["pageInfo"]["hasNextPage"]:
                return sorted(names)
            cursor = page["pageInfo"]["endCursor"]

    def issues(self, label):
        self._viewer()
        filters = dict(team={"key": {"eq": self.team}}, labels={"some": {"name": {"eq": label}}},
                       state={"type": {"nin": ["canceled", "completed"]}})
        fields = "id identifier title description url createdAt updatedAt creator{id displayName}"
        for row in self.pages("issues", fields, filter=filters):
            uid = row["id"]
            labels = {item["id"] for item in self.pages("labels", "id name", id=uid) if item["name"] == label}
            events = self.pages("history", "createdAt actorId addedLabelIds removedLabelIds", id=uid)
            latest = max((e for e in events if labels.intersection((e["addedLabelIds"] or []) +
                                                                  (e["removedLabelIds"] or []))),
                         key=lambda e: e["createdAt"], default=None)
            actor = self.users.get(latest["actorId"], "") if latest and labels.intersection(latest["addedLabelIds"] or []) else ""
            # Reserve the high half of JavaScript's safe integer range for Linear.
            number = (1 << 52) | int(hashlib.sha256(uid.encode()).hexdigest()[:13], 16)
            yield dict(number=number, external_id=uid, external_source=self.source, identifier=row["identifier"],
                       title=row["title"], html_url=row["url"], body=row["description"], user=self.user(row["creator"]),
                       created_at=row["createdAt"], updated_at=row["updatedAt"], comments=True,
                       label_actor=actor, label_id=latest["createdAt"] if actor else None)

    def normalize(self, row, issue_id=None):
        author = dict(login=self.login, type="Bot") if self._factory_comment(row, issue_id) else self.user(row.get("user"))
        return dict(id=int(datetime.fromisoformat(row["createdAt"]).timestamp() * 1000000),
                    created_at=row["createdAt"], user=author, body=row["body"])

    def comments(self, uid):
        self._viewer()
        return [self.normalize(row, uid) for row in self.pages("comments", "id body createdAt user{id displayName}", id=uid)]

    def comment(self, uid, body, marker):
        if not marker or not marker.strip():
            raise ValueError("Missing comment marker.")
        self._viewer()
        for comment in self.comments(uid):
            if comment["user"]["type"] == "Bot" and marker in comment["body"]:
                return comment
        doc = """mutation($input:CommentCreateInput!){
          commentCreate(input:$input){success comment{id body createdAt user{id displayName}}}}"""
        payload = dict(issueId=uid, id=str(uuid5(NAMESPACE_URL, uid + marker)),
                       body=body if marker in body else body + "\n\n" + marker)
        result = self.query(doc, input=payload)["commentCreate"]
        if not result["success"]:
            raise RuntimeError("Linear did not accept the comment.")
        return self.normalize(result["comment"], uid)
