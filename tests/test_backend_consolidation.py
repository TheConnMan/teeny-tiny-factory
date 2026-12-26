"""Regression coverage for the consolidated backend helpers."""
import time
from contextlib import contextmanager, nullcontext
from types import SimpleNamespace

import httpx
import pytest
from requests import HTTPError, RequestException, Response

from factory.bitbucket import Bitbucket
from factory.cluster import Cluster
from factory.gate import upstream
from factory.hooks import hooks
from factory.publish import _check_markers, _validate_meta
from factory.store import Store


class FakeConnection:
    def __init__(self):
        self.executed = []

    def execute(self, sql, params=()):
        self.executed.append((sql, params))
        return self

    def fetchone(self):
        return None


class FakePool:
    def __init__(self):
        self.opened = 0
        self.conn = FakeConnection()

    @contextmanager
    def connection(self):
        self.opened += 1
        yield self.conn


def test_store_conn_reuses_supplied_connection_and_retains_linear_migration():
    pool = FakePool()
    store = Store(pool)
    assert pool.opened == 1
    assert any("linear_id" in sql for sql, _ in pool.conn.executed)
    supplied = FakeConnection()
    with store._conn(supplied) as conn:
        assert conn is supplied
    assert pool.opened == 1
    with store._conn() as conn:
        assert conn is pool.conn
    assert pool.opened == 2


def test_publish_marker_and_meta_helpers():
    _check_markers(b"clean\n", "unexpected marker")
    with pytest.raises(ValueError, match="remaining conflict markers"):
        _check_markers(b"<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> main\n",
                       "Lost resolution or remaining conflict markers.")
    meta = {
        "branch": "teeny-tiny/7-19", "head": "", "base": "a" * 40, "default": "main",
        "default_sha": "a" * 40, "conflict": False,
    }
    assert _validate_meta(meta, "teeny-tiny/7-19", "main", "a" * 40) == ("", "a" * 40)
    with pytest.raises(ValueError, match="stale publication base"):
        _validate_meta(dict(meta, default_sha="b" * 40), "teeny-tiny/7-19", "main", "a" * 40)
    conflict = dict(meta, head="c" * 40, conflict=True)
    with pytest.raises(ValueError, match="stale publication base"):
        _validate_meta(conflict, "teeny-tiny/7-19", "main", "b" * 40)


def test_cluster_job_body_and_condition_ended():
    cluster = object.__new__(Cluster)
    cluster.key = b"k" * 32
    cluster.internal = "http://factory:8081"
    body = cluster._job_body(7, 1, int(time.time()) + 300, "worker:v1")
    assert body["metadata"]["name"] == "tf-7-1"
    container = body["spec"]["template"]["spec"]["containers"][0]
    assert container["image"] == "worker:v1"
    assert container["env"][1] == {"name": "TF_GRANT", "value": cluster.token(7, 1)}
    assert cluster._condition_ended({"conditions": [{"type": "Failed", "status": "True"}]})
    assert not cluster._condition_ended({"conditions": [{"type": "Complete", "status": "False"}]})
    assert not cluster._condition_ended({})


def test_gate_unified_upstream_uses_legacy_transport(monkeypatch):
    seen = {}

    def stream(self, method, url, **kwargs):
        seen.update(method=method, url=url, trust_env=self._trust_env, **kwargs)
        return nullcontext(httpx.Response(200, content=b"response"))

    monkeypatch.setattr(httpx.Client, "stream", stream)
    assert upstream(None, "https://upstream.test/v1", "key", b"{}", time.time() + 10) == b"response"
    assert seen["method"] == "POST" and seen["url"] == "https://upstream.test/v1/chat/completions"
    assert "Authorization" in seen["headers"]
    assert seen["headers"]["Content-Type"] == "application/json"
    assert seen["trust_env"] is False


class HookStore:
    def __init__(self):
        self.connection = FakeConnection()
        self.dirty = []
        self.deliveries = set()

    @property
    def pool(self):
        store = self

        class Pool:
            @contextmanager
            def connection(self):
                yield store.connection

        return Pool()

    def delivered(self, conn, delivery):
        if delivery in self.deliveries:
            return False
        self.deliveries.add(delivery)
        return True

    def put(self, conn, key, value):
        self.dirty.append((key, value))


def test_hooks_signature_provider_and_delivery_checks():
    store = HookStore()
    client = hooks(store, "org/repo", github=b"github-key", linear=b"linear-key").test_client()
    assert client.post("/hooks/unknown", data=b"{}", content_type="application/json").status_code == 404
    assert client.post("/hooks/github", data=b"{}", content_type="application/json").status_code == 403
    import hashlib
    import hmac
    raw = b'{"repository":{"full_name":"other/repo"}}'
    signature = "sha256=" + hmac.digest(b"github-key", raw, hashlib.sha256).hex()
    assert client.post("/hooks/github", data=raw, headers={"X-Hub-Signature-256": signature},
                       content_type="application/json").status_code == 403
    raw = b'{"repository":{"full_name":"ORG/REPO"}}'
    signature = "sha256=" + hmac.digest(b"github-key", raw, hashlib.sha256).hex()
    assert client.post("/hooks/github", data=raw, headers={"X-Hub-Signature-256": signature},
                       content_type="application/json").status_code == 202
    assert client.post("/hooks/github", data=raw, headers={"X-Hub-Signature-256": signature},
                       content_type="application/json").status_code == 202
    assert len(store.dirty) == 1
    linear_raw = b'{"webhookTimestamp": 0}'
    linear_sig = hmac.digest(b"linear-key", linear_raw, hashlib.sha256).hex()
    assert client.post("/hooks/linear", data=linear_raw, headers={"Linear-Signature": linear_sig},
                       content_type="application/json").status_code == 403
    linear_raw = ('{"webhookTimestamp": %d}' % int(time.time() * 1000)).encode()
    linear_sig = hmac.digest(b"linear-key", linear_raw, hashlib.sha256).hex()
    assert client.post("/hooks/linear", data=linear_raw, headers={"Linear-Signature": linear_sig},
                       content_type="application/json").status_code == 202


def http_error(status):
    response = Response()
    response.status_code = status
    return HTTPError(f"HTTP {status}", response=response)


class FakeBitbucketCloud:
    def __init__(self, outcome):
        repo = SimpleNamespace(
            data={"full_name": "org/project", "mainbranch": {"name": "main"}},
            get_source_file=self.get_source_file,
        )
        self.outcome = outcome
        self.repo = repo
        self.workspaces = SimpleNamespace(
            get=lambda ws: SimpleNamespace(repositories=SimpleNamespace(get=lambda slug: repo))
        )

    def get_source_file(self, ref, path):
        if isinstance(self.outcome, Exception):
            raise self.outcome
        return self.outcome


def test_bitbucket_workflow_404_and_error_mapping():
    cloud = FakeBitbucketCloud(http_error(404))
    assert Bitbucket("org/project", "token", client=cloud).workflow() == ""
    cloud = FakeBitbucketCloud(b"check: pytest\n")
    assert Bitbucket("org/project", "token", client=cloud).workflow() == "check: pytest\n"
    for error in (http_error(403), http_error(503), RequestException("network")):
        cloud = FakeBitbucketCloud(error)
        with pytest.raises(RuntimeError, match="Bitbucket request failed"):
            Bitbucket("org/project", "token", client=cloud).workflow()
