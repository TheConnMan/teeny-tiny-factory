"""Shared HTTP transport guards for provider adapters."""
from datetime import datetime

import httpx


def positive_int(value, message="Expected a positive number."):
    if type(value) is not int or value < 1:
        raise ValueError(message)
    return value


def timestamp_us(value): return int(datetime.fromisoformat(value).timestamp() * 1000000)
def marker_body(body, marker): return body if marker in body else (f"{body}\n\n{marker}" if body else marker)
def marker_comment(body, marker): return body if marker in body else body + "\n\n" + marker


def check_revision(row, sha, base=None):
    if not sha or (row.get("head") or {}).get("sha") != sha:
        raise ValueError("The pull request changed. Refresh before continuing.")
    if base is not None and (row.get("base") or {}).get("ref") != base:
        raise ValueError("The pull request base branch changed. Refresh before continuing.")


def paginate(fetch, token_of=lambda page: page.get("nextPageToken"), done=lambda page: False):
    token, seen = None, set()
    while True:
        page = fetch(token)
        yield page
        if done(page):
            return
        token = token_of(page)
        if not token:
            return
        if token in seen:
            raise RuntimeError("Invalid pagination token.")
        seen.add(token)


class HTTPAdapter:
    def __init__(self, name, client=None, *, timeout=20, headers=None):
        self.name, self.headers = name, headers or {}
        self.client = client or httpx.Client(timeout=timeout, follow_redirects=False)

    def request(self, method, path, **kwargs):
        headers = {**self.headers, **(kwargs.pop("headers", None) or {})}
        try:
            response = self.client.request(method, path, headers=headers, follow_redirects=False, **kwargs)
        except httpx.HTTPError:
            raise RuntimeError(f"{self.name} request failed.") from None
        code = response.status_code
        if not 200 <= code < 300:
            if 400 <= code < 500 and code != 429:
                error = ValueError(f"{self.name} refused the request (HTTP {code}).")
                error.status = code
                raise error
            raise RuntimeError(f"{self.name} request failed.")
        return response

    def json(self, method, path, **kwargs):
        response = self.request(method, path, **kwargs)
        try:
            return response.json()
        except ValueError:
            raise RuntimeError(f"{self.name} request failed.") from None

    def close(self): self.client.close()
