"""Synchronous GitHub App adapter for one repository."""
import base64
import re
import time
from threading import Lock
from urllib.parse import urlsplit
from github import Auth, GithubIntegration
from github.PaginatedList import PaginatedList
from github.Requester import Requester

from .domain import dedupe_comment

API = "api.github.com"

def _id(value):
    if type(value) is not int or value < 1: raise ValueError("Expected a positive GitHub number.")
    return value

def _field(obj, key):
    if not isinstance(obj, dict) or not obj.get(key): raise RuntimeError("GitHub returned incomplete data.")
    return obj[key]

def _label_name(label):
    return ((label.get("name") if isinstance(label, dict) else label) or "").casefold()

def _origin(url):
    p = urlsplit(url)
    if p.scheme != "https" or p.hostname != API or p.username or p.password or p.query or p.fragment or p.path not in ("", "/"):
        raise ValueError("Invalid GitHub API URL.")
    return p.netloc

def _guard(url, origin):
    p = urlsplit(url)
    if p.netloc and (p.scheme != "https" or p.netloc != origin):
        raise RuntimeError("GitHub returned an unexpected pagination URL.")

def _next_link(headers):
    return next((part.split(";")[0].strip().strip("<>") for part in (headers.get("link") or "").split(",")
                 if 'rel="next"' in part), None)

class GitHub:
    can_reopen = True

    def __init__(self, repo, app_id, pem, api="https://api.github.com"):
        if not re.fullmatch(r"[\w-]+/[\w.-]+", repo) or repo.split("/")[1] in (".", ".."):
            raise ValueError("Expected an owner/repository name.")
        self.repo, self._root = repo, f"/repos/{repo}"
        self._api, self._origin = api.rstrip("/"), _origin(api)
        self._app_auth = Auth.AppAuth(str(app_id), pem)
        self._integration = GithubIntegration(auth=self._app_auth, base_url=self._api, timeout=20, retry=0)
        self._auth_lock, self._comment_lock = Lock(), Lock()
        self._login = self._installation_id = self._auth = self._requester = self._app_requester = None
        self._labels = {}

    def _close(self):
        for requester in (self._requester, self._app_requester):
            if requester is not None: requester.close()

    def _check_key(self):
        try:
            self._app_auth.token()
        except Exception:
            raise ValueError("Invalid GitHub App signing key.") from None

    def _make_requester(self, auth, timeout=20):
        return Requester(auth=auth, base_url=self._api, timeout=timeout, user_agent="PyGithub/Python",
                         per_page=100, verify=True, retry=0, pool_size=None)

    def _app(self):
        if self._app_requester is None:
            self._check_key()
            self._app_requester = self._make_requester(self._app_auth)
        return self._app_requester

    def _new_installed(self):
        self._auth = Auth.AppInstallationAuth(self._app_auth, self._installation_id)
        return self._make_requester(self._auth)

    def _installed(self):
        with self._auth_lock:
            if self._requester is None:
                self._check_key()
                self._installation_id = self._integration.get_repo_installation(*self.repo.split("/", 1)).id
                self._requester = self._new_installed()
            return self._requester

    def requestJsonAndCheck(self, verb, url, parameters=None, headers=None, input=None):
        _, response_headers, data = self._request(verb, url, parameters=parameters, input=input)
        return response_headers, data

    def _request(self, method, path, *, token=None, raw=False, requester=None, **kwargs):
        _guard(path, self._origin)
        installed = token is None and requester is None
        if token is not None:
            if not token: raise ValueError("Missing GitHub token.")
            requester = self._make_requester(Auth.Token(token))
        elif requester is None: requester = self._installed()
        accept = "application/vnd.github.raw+json" if raw else "application/vnd.github+json"
        for attempt in range(3):
            try:
                call = requester.requestBytes if raw else requester.requestJson
                status, headers, data = call(method, path, headers={"Accept": accept}, **kwargs)
            except Exception:
                if method != "GET" or attempt == 2: raise RuntimeError("GitHub connection failed.") from None
                time.sleep(0.25 * 2**attempt)
                continue
            if 200 <= status < 300 or (raw and status == 404): return status, headers, data
            if status == 401 and installed:
                with self._auth_lock:
                    if requester is self._requester: self._requester = self._new_installed()
                if method == "GET" and attempt == 0:
                    requester = self._requester
                    continue
                raise RuntimeError("GitHub rejected the installation token.")
            limited = status == 429 or (status == 403 and (
                headers.get("x-ratelimit-remaining") == "0" or "retry-after" in headers
                or "rate limit" in str(data).lower()))
            if limited: raise RuntimeError("GitHub rate limit reached.")
            if status >= 500 or status == 408:
                if method == "GET" and attempt < 2 and "retry-after" not in headers:
                    time.sleep(0.25 * 2**attempt)
                    continue
                raise RuntimeError(f"GitHub unavailable (HTTP {status}).")
            raise ValueError(f"GitHub refused the request (HTTP {status}).")

    def _json(self, method, path, **kwargs):
        return self._request(method, path, **kwargs)[2]

    def _pages(self, path, field=None, **params):
        if field is None:
            return list(PaginatedList(self._root + path, dict(params, per_page=100), None, self, lambda data: data))
        items, target, query = [], self._root + path, dict(params, per_page=100)
        while True:
            _, headers, data = self._request("GET", target, parameters=query)
            rows = data.get(field) if isinstance(data, dict) else None
            if not isinstance(rows, list) or not all(isinstance(row, dict) for row in rows):
                raise RuntimeError("Invalid GitHub page.")
            items.extend(rows)
            link = _next_link(headers)
            if not link: return items
            target, query = link, None

    @property
    def login(self):
        with self._auth_lock:
            if self._login is None:
                self._login = _field(self._json("GET", "/app", requester=self._app()), "slug") + "[bot]"
            return self._login

    @property
    def author_email(self):
        return self.login + "@users.noreply.github.com"

    def git_remote(self):
        default = _field(self._json("GET", self._root), "default_branch")
        self._installed()
        auth = "Basic " + base64.b64encode(f"x-access-token:{self._auth.token()}".encode()).decode()
        return f"https://github.com/{self.repo}.git", auth, default

    def verify(self):
        try:
            install = self._json("GET", self._root + "/installation", requester=self._app())
            permissions = install["permissions"]
            if any(permissions.get(k) != "write" for k in ("contents", "issues", "pull_requests", "actions")):
                raise ValueError("Grant write access to contents, issues, pull requests and Actions.")
            if permissions.get("checks") not in ("read", "write"): raise ValueError("Grant read access to checks.")
            if self._json("GET", self._root, requester=self._app())["full_name"].lower() != self.repo.lower():
                raise ValueError("Install the app on the configured repository.")
        finally:
            self._close()

    def labels(self):
        return [row["name"] for row in self._pages("/labels")]

    def issues(self, label):
        rows = self._pages("/issues", labels=label, state="open")
        issues = []
        current = {k: v for k, v in self._labels.items() if k[1] != label.casefold()}
        for row in rows:
            if "pull_request" in row or row.get("state") == "closed": continue
            if "labels" in row and not any(_label_name(item) == label.casefold() for item in row["labels"]): continue
            number = _id(row["number"])
            key = (number, label.casefold(), row.get("updated_at"))
            event = self._labels.get(key)
            if event is None:
                events = self._pages(f"/issues/{number}/events")
                event = max((e for e in events if e.get("event") == "labeled"
                             and _label_name(e.get("label")) == label.casefold()),
                            key=lambda e: (e.get("created_at", ""), e["id"]), default={})
            if key[2] and event.get("id"):
                current[key] = event
            actor = event.get("actor") or {}
            row["label_actor"] = actor.get("login", "")
            if type(actor.get("id")) is int and actor["id"] > 0:
                row["label_actor_id"] = actor["id"]
            row["label_id"] = event.get("id", 0)
            issues.append(row)
        self._labels = current
        return issues

    def owned_pull(self, pull):
        user, head = pull.get("user") or {}, pull.get("head") or {}
        source = head.get("repo") or {}
        return (user.get("type") == "Bot" and user.get("login", "").casefold() == self.login.casefold()
                and source.get("full_name", "").casefold() == self.repo.casefold()
                and head.get("ref", "").startswith("teeny-tiny/"))

    def pulls(self):
        return [p for p in self._pages("/pulls", state="open")
                if self.owned_pull(p) and p.get("state", "open") == "open"]

    def find_pull(self, branch):
        pulls = self._pages("/pulls", state="all", head=f"{self.repo.split('/')[0]}:{branch}")
        return next((p for p in pulls if p["head"]["ref"] == branch), None)

    def create_pull(self, branch, base, title, body):
        return self._json("POST", self._root + "/pulls",
                          input={"head": branch, "base": base, "title": title, "body": body})

    def comments(self, number):
        return self._pages(f"/issues/{_id(number)}/comments")
    def reviews(self, number): return self._pages(f"/pulls/{_id(number)}/reviews")
    def review_comments(self, number): return self._pages(f"/pulls/{_id(number)}/comments")

    def comment(self, number, body, marker, token=None):
        with self._comment_lock:
            existing, full = dedupe_comment(
                lambda: self.comments(number), body, marker,
                lambda: self.login if token is None else _field(self._json("GET", "/user", token=token), "login"),
                token is None)
            if existing:
                return existing
            return self._json("POST", f"{self._root}/issues/{number}/comments", token=token, input={"body": full})

    def create_issue(self, title, body, labels, marker):
        if not title.strip() or not marker.strip(): raise ValueError("Missing issue title or marker.")
        clean_labels = [label for label in (labels or []) if label]
        params = dict(state="all", labels=",".join(clean_labels)) if clean_labels else dict(state="all")
        with self._comment_lock:
            for issue in self._pages("/issues", **params):
                if "pull_request" in issue: continue
                user = issue.get("user") or {}
                if user.get("type") != "Bot" or user.get("login", "").casefold() != self.login.casefold(): continue
                if marker in (issue.get("body") or ""): return issue
            full_body = body if marker in body else (f"{body}\n\n{marker}" if body else marker)
            payload = {"title": title.strip()[:256], "body": full_body, "labels": clean_labels}
            return self._json("POST", f"{self._root}/issues", input=payload)

    def pull(self, number, timeout=None):
        requester = None
        if timeout is not None:
            self._installed()
            requester = self._make_requester(self._auth, timeout)
        pull = self._json("GET", f"{self._root}/pulls/{_id(number)}", requester=requester)
        if not self.owned_pull(pull): raise ValueError("This pull request does not belong to the factory.")
        _field(pull["head"], "sha")
        return pull

    def _current(self, number, sha, base=None):
        pull = self.pull(number)
        if not sha or pull["head"]["sha"] != sha:
            raise ValueError("The pull request changed. Refresh before continuing.")
        if base is not None and (pull.get("base") or {}).get("ref") != base:
            raise ValueError("The pull request base branch changed. Refresh before continuing.")
        return pull

    def _runs(self, head):
        runs = self._pages("/actions/runs", "workflow_runs", head_sha=head["sha"], branch=head["ref"])
        return [r for r in runs if r.get("head_sha") == head["sha"] and r.get("head_branch") == head["ref"]
                and (r.get("head_repository") or {}).get("full_name", "").casefold() == self.repo.casefold()]

    def pr(self, number):
        pull = self.pull(number)
        head = pull["head"]
        checks = self._pages(f"/commits/{head['sha']}/check-runs", "check_runs") + self._runs(head)
        combined = self._json("GET", f"{self._root}/commits/{head['sha']}/status")
        if isinstance(combined, dict) and combined.get("statuses"):
            state = {"success": ("completed", "success"), "pending": ("in_progress", None)}
            check_status, conclusion = state.get(combined.get("state"), ("completed", "failure"))
            checks.append(dict(name="Commit status", status=check_status, conclusion=conclusion))
        ci = ("none" if not checks else "running" if any(c.get("status") != "completed" for c in checks)
              else "passed" if all(c.get("conclusion") in ("success", "neutral", "skipped") for c in checks) else "failed")
        failed = [c["name"] for c in checks if c.get("name") and c.get("conclusion") in ("failure", "timed_out")]
        if failed:
            pull["failed_checks"] = list(dict.fromkeys(failed))[:8]
        pull.update(ci=ci, ci_url=pull["html_url"].rstrip("/") + "/checks")
        return pull

    def merge(self, number, sha, base=None):
        self._current(number, sha, base=base)
        result = self._json("PUT", f"{self._root}/pulls/{number}/merge", input={"sha": sha})
        if result.get("merged") is not True: raise ValueError("GitHub did not merge the pull request.")
        return result

    def update_branch(self, number, sha):
        self._current(number, sha)
        return _json(self._request("PUT", f"{self._root}/pulls/{number}/update-branch",
                                   json={"expected_head_sha": sha}))

    def close(self, number, sha):
        self._current(number, sha)
        return self._json("PATCH", f"{self._root}/pulls/{number}", input={"state": "closed"})

    def reopen(self, number):
        self.pull(number)
        return self._json("PATCH", f"{self._root}/pulls/{number}", input={"state": "open"})

    def rerun(self, number, sha):
        runs = self._runs(self._current(number, sha)["head"])
        if not runs: raise ValueError("No workflow run found for this revision.")
        latest = max(runs, key=lambda run: run["id"])
        if latest.get("status") != "completed": raise ValueError("The workflow is still running.")
        self._json("POST", f"{self._root}/actions/runs/{_id(latest['id'])}/rerun")

    def workflow(self):
        status, _, data = self._request("GET", self._root + "/contents/tiny-factory.yaml", raw=True)
        if status == 404: return ""
        return data.decode() if isinstance(data, bytes) else str(data)

    def commits(self, branch=None):
        return [dict(row, sha=row.get("sha", ""), message=(row.get("commit") or {}).get("message", ""))
                for row in self._pages("/commits", **({"sha": branch} if branch else {}))]
