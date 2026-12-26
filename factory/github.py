"""Synchronous GitHub App adapter for one repository."""

import base64
import re
import time
from datetime import datetime
from threading import Lock

import httpx
import jwt

from .domain import dedupe_comment


def _id(value):
    if type(value) is not int or value < 1:
        raise ValueError("Expected a positive GitHub number.")
    return value


def _json(response):
    try:
        return response.json()
    except ValueError:
        raise RuntimeError("GitHub returned invalid JSON.") from None


def _field(obj, key):
    if not isinstance(obj, dict) or not obj.get(key):
        raise RuntimeError("GitHub returned incomplete data.")
    return obj[key]


def _label_name(label):
    if isinstance(label, dict):
        label = label.get("name")
    return (label or "").casefold()


class GitHub:
    can_reopen = True

    def __init__(self, repo, app_id, pem, api="https://api.github.com"):
        if not re.fullmatch(r"[\w-]+/[\w.-]+", repo) or repo.split("/")[1] in (
            ".",
            "..",
        ):
            raise ValueError("Expected an owner/repository name.")
        self.repo = repo
        self._root = f"/repos/{repo}"
        self._app_id = str(app_id)
        self._pem = pem
        self._client = httpx.Client(base_url=api, timeout=20, follow_redirects=False)
        self._auth_lock = Lock()
        self._comment_lock = Lock()
        self._login = None
        self._token = None
        self._expires = 0
        self._labels = {}

    def _jwt(self):
        now = int(time.time())
        claims = {"iat": now - 60, "exp": now + 540, "iss": self._app_id}
        try:
            return jwt.encode(claims, self._pem, algorithm="RS256")
        except (jwt.PyJWTError, TypeError, ValueError):
            raise ValueError("Invalid GitHub App signing key.") from None

    @property
    def login(self):
        with self._auth_lock:
            if self._login is None:
                app = _json(self._request("GET", "/app", token=self._jwt()))
                self._login = _field(app, "slug") + "[bot]"
            return self._login

    @property
    def author_email(self):
        return self.login + "@users.noreply.github.com"

    def git_remote(self):
        default = _field(_json(self._request("GET", self._root)), "default_branch")
        auth = "Basic " + base64.b64encode(f"x-access-token:{self._installation_token()}".encode()).decode()
        return f"https://github.com/{self.repo}.git", auth, default

    def verify(self):
        try:
            install = _json(self._request("GET", self._root + "/installation", token=self._jwt()))
            permissions = install["permissions"]
            if any(permissions.get(k) != "write" for k in ("contents", "issues", "pull_requests", "actions")):
                raise ValueError("Grant write access to contents, issues, pull requests and Actions.")
            if permissions.get("checks") not in ("read", "write"):
                raise ValueError("Grant read access to checks.")
            if _json(self._request("GET", self._root))["full_name"].lower() != self.repo.lower():
                raise ValueError("Install the app on the configured repository.")
        finally:
            self._client.close()

    def _installation_token(self):
        with self._auth_lock:
            if time.time() < self._expires:
                return self._token
            signed = self._jwt()
            install = self._request("GET", self._root + "/installation", token=signed)
            installation = _id(_field(_json(install), "id"))
            path = f"/app/installations/{installation}/access_tokens"
            data = _json(self._request("POST", path, token=signed))
            token = _field(data, "token")
            try:
                expires = datetime.fromisoformat(_field(data, "expires_at")).timestamp()
            except (TypeError, ValueError):
                raise RuntimeError("Invalid GitHub token expiry.") from None
            self._token = token
            self._expires = expires - 60
            return token

    def _request(self, method, path, *, token=None, raw=False, **kwargs):
        installed = token is None
        if installed:
            token = self._installation_token()
        if not token:
            raise ValueError("Missing GitHub token.")
        accept = (
            "application/vnd.github.raw+json" if raw else "application/vnd.github+json"
        )
        for attempt in range(3):
            headers = {"Authorization": f"Bearer {token}", "Accept": accept}
            try:
                response = self._client.request(method, path, headers=headers, **kwargs)
            except (httpx.HTTPError, UnicodeError):
                if method != "GET" or attempt == 2:
                    raise RuntimeError("GitHub connection failed.") from None
                time.sleep(0.25 * 2**attempt)
                continue
            code = response.status_code
            if response.is_success or (raw and code == 404):
                return response
            if code == 401 and installed:
                with self._auth_lock:
                    if token == self._token:
                        self._expires = 0
                if method == "GET" and attempt == 0:
                    token = self._installation_token()
                    continue
                raise RuntimeError("GitHub rejected the installation token.")
            limited = code == 429 or (code == 403 and (response.headers.get("x-ratelimit-remaining") == "0"
                or "retry-after" in response.headers or "rate limit" in response.text.lower()))
            if limited:
                raise RuntimeError("GitHub rate limit reached.")
            if code >= 500 or code == 408:
                if method == "GET" and attempt < 2 and "retry-after" not in response.headers:
                    time.sleep(0.25 * 2**attempt)
                    continue
                raise RuntimeError(f"GitHub unavailable (HTTP {code}).")
            raise ValueError(f"GitHub refused the request (HTTP {code}).")

    def _pages(self, path, field=None, max_pages=None, stop=None, **params):
        # Keep the repository and filters fixed. Never send credentials to a Link URL.
        items = []
        page = 1
        while True:
            query = dict(params, per_page=100, page=page)
            response = self._request("GET", self._root + path, params=query)
            data = _json(response)
            if field and isinstance(data, dict):
                data = data.get(field)
            if not isinstance(data, list) or not all(
                isinstance(row, dict) for row in data
            ):
                raise RuntimeError("Invalid GitHub page.")
            items.extend(data)
            if "next" not in response.links or (max_pages and page >= max_pages) or (stop and any(stop(row) for row in data)):
                return items
            page += 1

    def labels(self):
        return [row["name"] for row in self._pages("/labels")]

    def issues(self, label):
        rows = self._pages("/issues", labels=label, state="open")
        issues = []
        current = {k:v for k,v in self._labels.items() if k[1] != label.casefold()}
        for row in rows:
            if "pull_request" in row or row.get("state") == "closed":
                continue
            if "labels" in row and not any(
                _label_name(item) == label.casefold() for item in row["labels"]
            ):
                continue
            number = _id(row["number"])
            key = (number, label.casefold(), row.get("updated_at"))
            event = self._labels.get(key)
            if event is None:
                events = self._pages(f"/issues/{number}/events")
                matches = (
                    e
                    for e in events
                    if e.get("event") == "labeled"
                    and _label_name(e.get("label")) == label.casefold()
                )
                event = max(
                    matches,
                    key=lambda e: (e.get("created_at", ""), e["id"]),
                    default={},
                )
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
        return _json(self._request("POST", self._root + "/pulls",
                                   json={"head": branch, "base": base, "title": title, "body": body}))

    def update_pull(self, number, body):
        return _json(self._request("PATCH", f"{self._root}/pulls/{_id(number)}", json={"body": body}))

    def comments(self, number):
        return self._pages(f"/issues/{_id(number)}/comments")
    def reviews(self, number): return self._pages(f"/pulls/{_id(number)}/reviews")
    def review_comments(self, number): return self._pages(f"/pulls/{_id(number)}/comments")

    def comment(self, number, body, marker, token=None):
        with self._comment_lock:
            existing, full = dedupe_comment(
                lambda: self.comments(number), body, marker,
                lambda: self.login if token is None else _field(_json(self._request("GET", "/user", token=token)), "login"),
                token is None)
            if existing:
                return existing
            path = f"{self._root}/issues/{number}/comments"
            return _json(self._request("POST", path, token=token, json={"body": full}))

    def create_issue(self, title, body, labels, marker):
        if not title.strip() or not marker.strip():
            raise ValueError("Missing issue title or marker.")
        clean_labels = [label for label in (labels or []) if label]
        params = dict(state="all", labels=",".join(clean_labels)) if clean_labels else dict(state="all")
        with self._comment_lock:
            for issue in self._pages("/issues", **params):
                if "pull_request" in issue:
                    continue
                user = issue.get("user") or {}
                if user.get("type") != "Bot" or user.get("login", "").casefold() != self.login.casefold():
                    continue
                if marker in (issue.get("body") or ""):
                    return issue
            full_body = body if marker in body else (f"{body}\n\n{marker}" if body else marker)
            payload = {"title": title.strip()[:256], "body": full_body, "labels": clean_labels}
            return _json(self._request("POST", f"{self._root}/issues", json=payload))

    def pull(self, number, timeout=None):
        extra = {} if timeout is None else {"timeout": timeout}
        pull = _json(self._request("GET", f"{self._root}/pulls/{_id(number)}", **extra))
        if not self.owned_pull(pull):
            raise ValueError("This pull request does not belong to the factory.")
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
        combined = _json(self._request("GET", f"{self._root}/commits/{head['sha']}/status"))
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
        result = _json(self._request("PUT", f"{self._root}/pulls/{number}/merge", json={"sha": sha}))
        if result.get("merged") is not True:
            raise ValueError("GitHub did not merge the pull request.")
        return result

    def update_branch(self, number, sha):
        self._current(number, sha)
        return _json(self._request("PUT", f"{self._root}/pulls/{number}/update-branch",
                                   json={"expected_head_sha": sha}))

    def close(self, number, sha):
        self._current(number, sha)
        return _json(self._request("PATCH", f"{self._root}/pulls/{number}", json={"state": "closed"}))

    def reopen(self, number):
        self.pull(number)
        return _json(self._request("PATCH", f"{self._root}/pulls/{number}", json={"state": "open"}))

    def rerun(self, number, sha):
        runs = self._runs(self._current(number, sha)["head"])
        if not runs:
            raise ValueError("No workflow run found for this revision.")
        latest = max(runs, key=lambda run: run["id"])
        if latest.get("status") != "completed":
            raise ValueError("The workflow is still running.")
        self._request("POST", f"{self._root}/actions/runs/{_id(latest['id'])}/rerun")

    def workflow(self):
        path = self._root + "/contents/tiny-factory.yaml"
        response = self._request("GET", path, raw=True)
        return "" if response.status_code == 404 else response.text

    def commits(self, branch=None, stop_sha=None):
        stop = (lambda row: row.get("sha") == stop_sha) if stop_sha else None
        limit = 1 if branch else 10
        return [dict(row, sha=row.get("sha", ""), message=(row.get("commit") or {}).get("message", ""))
                for row in self._pages("/commits", max_pages=limit, stop=stop, **({"sha": branch} if branch else {}))]
