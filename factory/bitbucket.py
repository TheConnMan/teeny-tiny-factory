"""Bitbucket Cloud code host adapter via atlassian-python-api."""
import base64
import re
from datetime import datetime
from threading import Lock
from urllib.parse import urlsplit

from atlassian.bitbucket import Cloud
from requests import HTTPError, RequestException, Session

from .domain import dedupe_comment, member_user

STATES = ["OPEN", "MERGED", "DECLINED", "SUPERSEDED"]


class _Session(Session):
    def request(self, *args, **kwargs):
        kwargs["allow_redirects"], kwargs["timeout"] = False, 20
        resp = super().request(*args, **kwargs)
        if 300 <= resp.status_code < 400:
            raise RequestException("Redirects are not allowed.")
        if resp.status_code == 429:
            resp.raise_for_status()
        return resp


class Bitbucket:
    can_reopen = False

    def __init__(self, repo, token, username="", api="https://api.bitbucket.org/", users=None, client=None):
        if (not re.fullmatch(r"[\w-]+/[\w.-]+", repo or "") or repo.split("/")[1] in (".", "..")
                or not isinstance(token, str) or not token.strip()
                or (users is not None and (not isinstance(users, dict) or not all(isinstance(u, str) and u for u in users.values())))):
            raise ValueError("Expected a workspace/repository name and token.")
        self.repo, self._ws, self._slug = repo, *repo.split("/", 1)
        self._token, self._username, self.users = token.strip(), (username or "").strip(), dict(users or {})
        self._api = api.rstrip("/")
        if client is not None:
            self._cloud = client
        else:
            kw = dict(url=api, timeout=20, retry_with_header=False, session=_Session())
            self._cloud = Cloud(username=self._username, password=self._token, **kw) if self._username else Cloud(token=self._token, **kw)
        self._auth_lock, self._comment_lock, self._actor = Lock(), Lock(), None

    def _call(self, fn, *args, missing=None, **kwargs):
        try:
            return fn(*args, **kwargs)
        except HTTPError as exc:
            code = getattr(exc.response, "status_code", 0)
            if missing is not None and code == missing:
                return None
            if missing is not None or not (400 <= code < 500 and code != 429):
                raise RuntimeError("Bitbucket request failed.") from None
            raise ValueError(f"Bitbucket refused the request (HTTP {code}).") from None
        except (RequestException, KeyError, TypeError):
            raise RuntimeError("Bitbucket request failed.") from None

    def _repository(self): return self._call(self._call(self._cloud.workspaces.get, self._ws).repositories.get, self._slug)
    def _owned_author(self, author): uuid, _ = self._identity(); return bool(uuid and (author or {}).get("uuid") == uuid)

    def _identity(self):
        with self._auth_lock:
            if self._actor is None:
                me = self._call(self._cloud.get, "user")
                if not isinstance(me, dict) or not me.get("uuid"):
                    raise ValueError("Bitbucket did not return a verified account identity.")
                self._actor = (me["uuid"], me.get("nickname") or me.get("username") or me.get("display_name") or "factory")
            return self._actor

    @property
    def login(self): return self._identity()[1]
    @property
    def author_email(self): return self.login + "@users.noreply.bitbucket.org"

    def git_remote(self):
        default = ((self._repository().data or {}).get("mainbranch") or {}).get("name")
        if not default:
            raise RuntimeError("Bitbucket did not report a main branch.")
        return f"https://bitbucket.org/{self.repo}.git", "Basic " + base64.b64encode(f"x-token-auth:{self._token}".encode()).decode(), default

    def verify(self):
        try:
            self._identity()
            repo = self._repository()
            if (repo.data or {}).get("full_name", "").lower() != self.repo.lower():
                raise ValueError("Grant access to the configured Bitbucket repository.")
            if not ((repo.data or {}).get("mainbranch") or {}).get("name"):
                raise ValueError("Bitbucket repository has no main branch.")
            self._call(self._cloud.get, f"repositories/{self._ws}/{self._slug}/pullrequests",
                       params=dict(state="OPEN", pagelen=1))
        finally:
            self._cloud.close()

    def _full_sha(self, repo, sha):
        if sha and len(sha) < 40 and hasattr(repo, "commits"):
            commit = self._call(repo.commits.get, sha)
            return getattr(commit, "hash", None) or (commit.data or {}).get("hash") or sha
        return sha

    def _user_dict(self, user):
        auuid = (user or {}).get("uuid") or ""
        fallback = (user or {}).get("nickname") or (user or {}).get("display_name") or "Bitbucket"
        if self._owned_author(user):
            return dict(type="Bot", login=self.login, uuid=auuid)
        return member_user(self.users, auuid, fallback, extra=dict(uuid=auuid))

    def _norm_pr(self, pr, repo=None, *, full=False, resolve_sha=False):
        data = pr.data if hasattr(pr, "data") else pr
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
            base=dict(ref=(dst.get("branch") or {}).get("name") or ""),
        )
        if full:
            statuses = self._call(lambda: list(pr.statuses()))
            ci = ("none" if not statuses else "running" if any((s.get("state") or "").upper() == "INPROGRESS" for s in statuses)
                  else "passed" if all((s.get("state") or "").upper() == "SUCCESSFUL" for s in statuses) else "failed")
            failed = [s["name"] for s in statuses if s.get("name") and (s.get("state") or "").upper() in ("FAILED", "STOPPED")]
            if failed:
                row["failed_checks"] = list(dict.fromkeys(failed))[:8]
            conflict = bool(self._call(lambda: pr.has_conflict)) if is_open else False
            row.update(ci=ci, ci_url=html_url, mergeable=is_open and not conflict,
                       mergeable_state="dirty" if conflict else "clean")
        return row

    def owned_pull(self, pull):
        user, head = pull.get("user") or {}, pull.get("head") or {}
        return (user.get("type") == "Bot"
                and (head.get("repo") or {}).get("full_name", "").casefold() == self.repo.casefold()
                and head.get("ref", "").startswith("teeny-tiny/"))

    def _pages(self, path, params=None):
        origin = urlsplit(getattr(self._cloud, "url", self._api))
        items, target, query, absolute = [], path, params, False
        while True:
            page = self._call(self._cloud.get, target, params=query, absolute=absolute) or {}
            items.extend(page.get("values") or [])
            nxt = page.get("next")
            if not nxt:
                return items
            parsed = urlsplit(nxt)
            if parsed.scheme != origin.scheme or parsed.netloc != origin.netloc:
                raise RuntimeError("Bitbucket returned an unexpected pagination URL.")
            target, query, absolute = nxt, None, True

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
        repo = self._repository()
        return self._norm_pr(self._call(repo.pullrequests.create, title, branch, base, description=body), repo, resolve_sha=True)

    def update_pull(self, number, body):
        self._raw_pull(number)
        path = f"repositories/{self._ws}/{self._slug}/pullrequests/{number}"
        return self._call(self._cloud.put, path, data={"description": body})

    def _raw_pull(self, number):
        if type(number) is not int or number < 1:
            raise ValueError("Expected a positive Bitbucket pull request number.")
        repo = self._repository()
        pr = self._call(repo.pullrequests.get, number)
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
        if (not sha or row["head"]["sha"] != sha or row["state"] != "open"
                or (base is not None and (row.get("base") or {}).get("ref") != base)):
            raise ValueError("The pull request changed. Refresh before continuing.")
        return repo, pr, row

    def merge(self, number, sha, base=None):
        res = self._call(self._current(number, sha, base=base)[1].merge)
        if not isinstance(res, dict) or (res.get("state") or "").upper() != "MERGED":
            raise RuntimeError("Bitbucket merge did not complete.")
        return res

    def close(self, number, sha): return self._call(self._current(number, sha)[1].decline)
    def reopen(self, number): self._raw_pull(number); raise ValueError("Bitbucket cannot reopen declined pull requests.")
    def rerun(self, number, sha): repo, _, row = self._current(number, sha); self._call(repo.pipelines.trigger, branch=row["head"]["ref"], commit=sha)

    def _norm_comment(self, row):
        data = row.data if hasattr(row, "data") else row
        return dict(id=int(datetime.fromisoformat(data["created_on"]).timestamp() * 1000000),
                    created_at=data["created_on"], user=self._user_dict(data.get("user")),
                    body=((data.get("content") or {}).get("raw") or ""))

    def comments(self, number):
        rows = self._call(lambda: list(self._raw_pull(number)[1].comments()))
        return [self._norm_comment(c) for c in rows if not ((c.data if hasattr(c, "data") else c) or {}).get("deleted")]

    def comment(self, number, body, marker, token=None):
        with self._comment_lock:
            existing, full = dedupe_comment(
                lambda: self.comments(number), body, marker, lambda: self.login, True)
            if existing:
                return existing
            return self._norm_comment(self._call(self._raw_pull(number)[1].comment, full))

    def commits(self, branch=None):
        rev = branch or ((self._repository().data or {}).get("mainbranch") or {}).get("name") or "main"
        return [dict(sha=row.get("hash", ""), message=row.get("message", "")) for row in
                self._pages(f"repositories/{self._ws}/{self._slug}/commits/{rev}", params={"pagelen": 100}) if isinstance(row, dict)]

    def workflow(self):
        repo = self._repository()
        raw = self._call(repo.get_source_file, ((repo.data or {}).get("mainbranch") or {}).get("name") or "main",
                         "tiny-factory.yaml", missing=404)
        return raw.decode("utf-8") if isinstance(raw, bytes) else str(raw or "")
