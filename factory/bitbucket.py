"""Bitbucket Cloud code host adapter via REST 2.0."""
import base64
import re
from threading import Lock
from urllib.parse import quote, urlsplit

from .adapter import HTTPAdapter, check_revision, paginate, positive_int, timestamp_us

from .domain import dedupe_comment, member_user

STATES = ["OPEN", "MERGED", "DECLINED", "SUPERSEDED"]


def _id(value):
    return positive_int(value, "Expected a positive Bitbucket pull request number.")


class Bitbucket:
    can_reopen = False

    def __init__(self, repo, token, username="", api="https://api.bitbucket.org/", users=None, client=None):
        if (not re.fullmatch(r"[\w-]+/[\w.-]+", repo or "") or repo.split("/")[1] in (".", "..")
                or not isinstance(token, str) or not token.strip()
                or (users is not None and (not isinstance(users, dict) or not all(isinstance(u, str) and u for u in users.values())))):
            raise ValueError("Expected a workspace/repository name and token.")
        self.repo, self._ws, self._slug = repo, *repo.split("/", 1)
        self._token, self._username, self.users = token.strip(), (username or "").strip(), dict(users or {})
        root = api.rstrip("/")
        self._root = root if root.endswith("/2.0") else root + "/2.0"
        auth = ("Basic " + base64.b64encode(f"{self._username}:{self._token}".encode()).decode()
                if self._username else "Bearer " + self._token)
        self.client = client if isinstance(client, HTTPAdapter) else HTTPAdapter(
            "Bitbucket", client=client, headers={"Authorization": auth, "Accept": "application/json"})
        self._auth_lock, self._comment_lock, self._actor = Lock(), Lock(), None

    def _get(self, path, params=None, *, absolute=False):
        url = path if absolute else f"{self._root}/{path.lstrip('/')}"
        return self.client.json("GET", url, params=params) or {}

    def _post(self, path, payload=None):
        return self.client.json("POST", f"{self._root}/{path.lstrip('/')}", json=payload) or {}

    def _repository(self): return self._get(f"repositories/{self._ws}/{self._slug}")
    def _owned_author(self, author): uuid, _ = self._identity(); return bool(uuid and (author or {}).get("uuid") == uuid)

    def _identity(self):
        with self._auth_lock:
            if self._actor is None:
                me = self._get("user")
                if not isinstance(me, dict) or not me.get("uuid"):
                    raise ValueError("Bitbucket did not return a verified account identity.")
                self._actor = (me["uuid"], me.get("nickname") or me.get("username") or me.get("display_name") or "factory")
            return self._actor

    @property
    def login(self): return self._identity()[1]
    @property
    def author_email(self): return self.login + "@users.noreply.bitbucket.org"

    def git_remote(self):
        default = ((self._repository().get("mainbranch") or {}).get("name"))
        if not default:
            raise RuntimeError("Bitbucket did not report a main branch.")
        auth = "Basic " + base64.b64encode(f"x-token-auth:{self._token}".encode()).decode()
        return f"https://bitbucket.org/{self.repo}.git", auth, default

    def verify(self):
        try:
            self._identity()
            repo = self._repository()
            if (repo.get("full_name") or "").lower() != self.repo.lower():
                raise ValueError("Grant access to the configured Bitbucket repository.")
            if not ((repo.get("mainbranch") or {}).get("name")):
                raise ValueError("Bitbucket repository has no main branch.")
            self._get(f"repositories/{self._ws}/{self._slug}/pullrequests", params=dict(state="OPEN", pagelen=1))
        finally:
            self.client.close()

    def _full_sha(self, repo, sha):
        if sha and len(sha) < 40:
            commit = self._get(f"repositories/{self._ws}/{self._slug}/commit/{sha}")
            return commit.get("hash") or sha
        return sha

    def _user_dict(self, user):
        auuid = (user or {}).get("uuid") or ""
        fallback = (user or {}).get("nickname") or (user or {}).get("display_name") or "Bitbucket"
        if self._owned_author(user):
            return dict(type="Bot", login=self.login, uuid=auuid)
        return member_user(self.users, auuid, fallback, extra=dict(uuid=auuid))

    def _norm_pr(self, data, repo=None, *, full=False, resolve_sha=False):
        src, dst = data.get("source") or {}, data.get("destination") or {}
        state_raw = (data.get("state") or "").upper()
        is_open, is_merged = state_raw == "OPEN", state_raw == "MERGED"
        closed_by = data.get("closed_by") or {}
        sha = ((src.get("commit") or {}).get("hash") or "")
        if resolve_sha and repo is not None:
            sha = self._full_sha(repo, sha)
        html_url = ((data.get("links") or {}).get("html") or {}).get("href") or ""
        row = dict(
            number=int(data["id"]), state="open" if is_open else "closed", merged=is_merged,
            merged_at=data.get("updated_on") if is_merged else None,
            merged_by=dict(login=closed_by.get("nickname") or closed_by.get("display_name") or "") if is_merged else None,
            html_url=html_url, user=self._user_dict(data.get("author")),
            head=dict(ref=(src.get("branch") or {}).get("name") or "", sha=sha,
                      repo=dict(full_name=(src.get("repository") or {}).get("full_name") or "")),
            base=dict(ref=(dst.get("branch") or {}).get("name") or ""))
        if full:
            number = row["number"]
            statuses = self._pages(f"repositories/{self._ws}/{self._slug}/pullrequests/{number}/statuses")
            ci = ("none" if not statuses else "running" if any((s.get("state") or "").upper() == "INPROGRESS" for s in statuses)
                  else "passed" if all((s.get("state") or "").upper() == "SUCCESSFUL" for s in statuses) else "failed")
            failed = [s["name"] for s in statuses if s.get("name") and (s.get("state") or "").upper() in ("FAILED", "STOPPED")]
            if failed:
                row["failed_checks"] = list(dict.fromkeys(failed))[:8]
            conflict = bool(self._pages(f"repositories/{self._ws}/{self._slug}/pullrequests/{number}/conflicts")) if is_open else False
            row.update(ci=ci, ci_url=html_url, mergeable=is_open and not conflict, mergeable_state="dirty" if conflict else "clean")
        return row

    def owned_pull(self, pull):
        user, head = pull.get("user") or {}, pull.get("head") or {}
        return (user.get("type") == "Bot" and (head.get("repo") or {}).get("full_name", "").casefold() == self.repo.casefold()
                and head.get("ref", "").startswith("teeny-tiny/"))

    def _pages(self, path, params=None):
        origin = urlsplit(self._root)
        def fetch(next_url):
            if next_url is not None:
                parsed = urlsplit(next_url)
                if parsed.scheme != origin.scheme or parsed.netloc != origin.netloc:
                    raise RuntimeError("Bitbucket returned an unexpected pagination URL.")
                return self._get(next_url, absolute=True)
            return self._get(path, params=params)
        return [item for page in paginate(fetch, token_of=lambda page: page.get("next"))
                for item in page.get("values") or []]

    def _list_prs(self, query):
        rows = self._pages(f"repositories/{self._ws}/{self._slug}/pullrequests",
                           params=dict(q=query, state=STATES, pagelen=50))
        return [self._norm_pr(r) for r in rows]

    def pulls(self):
        return [p for p in self._list_prs('source.branch.name ~ "teeny-tiny/"') if self.owned_pull(p)]

    def find_pull(self, branch):
        escaped = branch.replace("\\", "\\\\").replace('"', '\\"')
        matches = [p for p in self._list_prs(f'source.branch.name = "{escaped}"') if p["head"]["ref"] == branch]
        best = max(matches, key=lambda p: p["number"], default=None)
        if best and len(best["head"]["sha"]) < 40:
            best["head"]["sha"] = self._full_sha(self._repository(), best["head"]["sha"])
        return best

    def create_pull(self, branch, base, title, body):
        pr = self._post(f"repositories/{self._ws}/{self._slug}/pullrequests", dict(
            title=title, source=dict(branch=dict(name=branch)), destination=dict(branch=dict(name=base)),
            description=body, close_source_branch=None, reviewers=[]))
        return self._norm_pr(pr, self._repository(), resolve_sha=True)

    def _raw_pull(self, number):
        repo = self._repository()
        pr = self._get(f"repositories/{self._ws}/{self._slug}/pullrequests/{_id(number)}")
        row = self._norm_pr(pr, repo, resolve_sha=True)
        if not self.owned_pull(row):
            raise ValueError("This pull request does not belong to the factory.")
        if not row["head"]["sha"]:
            raise RuntimeError("Bitbucket returned incomplete pull request data.")
        return repo, pr, row

    def pull(self, number, timeout=None): return self._raw_pull(number)[2]
    def pr(self, number): repo, pr, _ = self._raw_pull(number); return self._norm_pr(pr, repo, full=True, resolve_sha=True)

    def _current(self, number, sha, base=None):
        repo, pr, row = self._raw_pull(number)
        if row["state"] != "open":
            raise ValueError("The pull request changed. Refresh before continuing.")
        check_revision(row, sha, base)
        return repo, pr, row

    def merge(self, number, sha, base=None):
        repo, pr, _ = self._current(number, sha, base=base)
        res = self._post(f"repositories/{self._ws}/{self._slug}/pullrequests/{_id(number)}/merge",
                         dict(close_source_branch=pr.get("close_source_branch"), merge_strategy=None))
        if not isinstance(res, dict) or (res.get("state") or "").upper() != "MERGED":
            raise RuntimeError("Bitbucket merge did not complete.")
        return res

    def close(self, number, sha):
        return self._post(f"repositories/{self._ws}/{self._slug}/pullrequests/{_id(number)}/decline", dict(id=_id(number)))
    def reopen(self, number): self._raw_pull(number); raise ValueError("Bitbucket cannot reopen declined pull requests.")
    def rerun(self, number, sha):
        repo, _, row = self._current(number, sha)
        self._post(f"repositories/{self._ws}/{self._slug}/pipelines/", dict(target=dict(
            ref_type="branch", type="pipeline_ref_target", ref_name=row["head"]["ref"],
            commit=dict(type="commit", hash=sha))))

    def _norm_comment(self, row):
        return dict(id=timestamp_us(row["created_on"]), created_at=row["created_on"],
                    user=self._user_dict(row.get("user")), body=((row.get("content") or {}).get("raw") or ""))

    def comments(self, number):
        rows = self._pages(f"repositories/{self._ws}/{self._slug}/pullrequests/{_id(number)}/comments")
        return [self._norm_comment(c) for c in rows if not (c or {}).get("deleted")]

    def comment(self, number, body, marker, token=None):
        with self._comment_lock:
            existing, full = dedupe_comment(
                lambda: self.comments(number), body, marker, lambda: self.login, True)
            if existing:
                return existing
            created = self._post(f"repositories/{self._ws}/{self._slug}/pullrequests/{_id(number)}/comments",
                                 dict(content=dict(raw=full)))
            return self._norm_comment(created)

    def commits(self, branch=None):
        rev = branch or ((self._repository().get("mainbranch") or {}).get("name")) or "main"
        return [dict(sha=row.get("hash", ""), message=row.get("message", "")) for row in
                self._pages(f"repositories/{self._ws}/{self._slug}/commits/{rev}",
                            params={"pagelen": 100}) if isinstance(row, dict)]

    def workflow(self):
        repo = self._repository()
        branch = ((repo.get("mainbranch") or {}).get("name")) or "main"
        path = f"repositories/{self._ws}/{self._slug}/src/{quote(branch, safe='')}/tiny-factory.yaml"
        try:
            response = self.client.request("GET", f"{self._root}/{path}")
        except ValueError as exc:
            if getattr(exc, "status", None) == 404:
                return ""
            raise RuntimeError("Bitbucket request failed.") from None
        return response.content.decode("utf-8")
