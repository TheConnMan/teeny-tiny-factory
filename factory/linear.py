"""One Linear team. Trust immutable member IDs, never display names."""
import hashlib
from datetime import datetime
from uuid import NAMESPACE_URL, uuid5

import httpx


class Linear:
    login = "factory[bot]"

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

    def user(self, user):
        uid = (user or {}).get("id")
        if uid and uid == self.viewer:
            return dict(login=self.login, type="Bot")
        if uid in self.users:
            return dict(login=self.users[uid], type="User")
        return dict(login=(user or {}).get("displayName") or "Linear", type="Unmapped")

    def issues(self, label):
        if not self.viewer:
            self.viewer = self.query("{viewer{id}}")["viewer"]["id"]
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
            yield dict(number=number, linear_id=uid, identifier=row["identifier"], title=row["title"],
                       html_url=row["url"], body=row["description"], user=self.user(row["creator"]),
                       created_at=row["createdAt"], updated_at=row["updatedAt"], comments=True,
                       label_actor=actor, label_id=latest["createdAt"] if actor else None)

    def normalize(self, row):
        return dict(id=int(datetime.fromisoformat(row["createdAt"]).timestamp() * 1000000),
                    created_at=row["createdAt"], user=self.user(row["user"]), body=row["body"])

    def comments(self, uid):
        return [self.normalize(row) for row in self.pages("comments", "body createdAt user{id displayName}", id=uid)]

    def comment(self, uid, body, marker):
        if not self.viewer:
            self.viewer = self.query("{viewer{id}}")["viewer"]["id"]
        for comment in self.comments(uid):
            if comment["user"]["type"] == "Bot" and marker in comment["body"]:
                return comment
        doc = """mutation($input:CommentCreateInput!){
          commentCreate(input:$input){success comment{body createdAt user{id displayName}}}}"""
        payload = dict(issueId=uid, id=str(uuid5(NAMESPACE_URL, uid + marker)),
                       body=body if marker in body else body + "\n\n" + marker)
        result = self.query(doc, input=payload)["commentCreate"]
        if not result["success"]:
            raise RuntimeError("Linear did not accept the comment.")
        return self.normalize(result["comment"])
