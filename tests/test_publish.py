import base64
import io
import json
import subprocess
import tarfile
from types import SimpleNamespace
import time

import pytest

from factory.publish import Publisher, _combined, _extends

BRANCH = "teeny-tiny/7-19"


def encode(text):
    return base64.b64encode(text.encode()).decode()


def unpack(source):
    with tarfile.open(fileobj=io.BytesIO(source), mode="r:gz") as tar:
        assert all(item.isfile() for item in tar)
        return {name: tar.extractfile(name).read() for name in tar.getnames()}


class Fake:
    repo = "org/project"
    _root = "/repos/org/project"
    login = "demo[bot]"
    created = False
    fail = False
    bot = True

    def __init__(self, path):
        self.path = path

    def git(self, *args):
        return (
            subprocess.check_output(
                [
                    "git",
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.org",
                    "-c",
                    "core.hooksPath=/dev/null",
                    *args,
                ],
                cwd=self.path,
                env={"PATH": "/usr/bin:/bin", "HOME": str(self.path), "GIT_CONFIG_NOSYSTEM": "1"},
            )
            .decode()
            .strip()
        )

    def main(self, **files):
        for name, content in files.items():
            (self.path / name).write_text(content)
        self.git("add", ".")
        self.git("commit", "-m", "Main change")
        return self.git("rev-parse", "HEAD")

    def _installation_token(self):
        return "synthetic"

    def pull(self):
        return {
            "number": 9,
            "state": "open",
            "head": {"ref": BRANCH, "sha": self.git("rev-parse", BRANCH)},
            "base": {"ref": "main"},
        }

    def _owned(self, pull):
        return self.bot

    def _current(self, number, sha):
        pull = self.pull()
        assert number == 9 and sha == pull["head"]["sha"]
        return pull

    def _pull(self, number, timeout=None):
        assert number == 9
        return self.pull()

    def _pages(self, path, **params):
        assert path == "/pulls" and params == {"state": "all", "head": "org:" + BRANCH}
        return [self.pull()] if self.created else []

    def _request(self, method, path, **kwargs):
        if method == "GET":
            assert path == self._root
            return SimpleNamespace(json=lambda: {"default_branch": "main"})
        assert path == self._root + "/pulls" and method == "POST" and not self.created
        assert kwargs["json"] == {"head": BRANCH, "base": "main", "title": "Change", "body": "Closes #7"}
        if self.fail:
            raise RuntimeError("Interrupted")
        self.created = True
        return SimpleNamespace(json=self.pull)

    def publish(self, meta, files, ci=True):
        return self.publisher.publish(
            7, BRANCH, json.loads(json.dumps(meta)), files, "Change", "Closes #7", ci
        )

    def prepare(self, head="", conflict=False):
        return self.publisher.prepare(7, BRANCH, head, conflict)


@pytest.fixture
def repo(tmp_path):
    gh = Fake(tmp_path)
    gh.git("init", "-b", "main")
    gh.publisher = Publisher(gh)
    gh.publisher._url = str(tmp_path)
    (tmp_path / "run").write_text("exit 1\n")
    (tmp_path / "run").chmod(0o755)
    gh.main(
        test="keep\nold\nkeep\n",
        other="existing\n",
        **{".gitignore": "ignored\n", ".gitattributes": "test export-ignore\n"},
    )
    return gh


def test_snapshot_retry_and_update(repo):
    source, meta = repo.prepare()
    files = unpack(source)
    assert set(files) == {"test", "run", "other", ".gitignore", ".gitattributes"}
    assert files["test"] == b"keep\nold\nkeep\n"
    changes = {
        "other": None,
        "run": encode("changed"),
        "ignored": encode("omit"),
        "node_modules/x": encode("omit"),
        "$(touch unsafe)": encode("text"),
    }
    repo.fail = True
    with pytest.raises(RuntimeError, match="Interrupted"):
        repo.publish(meta, changes)
    sha = repo.git("rev-parse", BRANCH)
    repo.fail = False
    pull = repo.publish(meta, changes)
    assert repo.publish(meta, changes) == pull and pull["head"]["sha"] == sha
    assert repo.git("ls-tree", sha, "run").startswith("100755")
    assert repo.git("log", "-1", "--format=%B", sha) == "Change"
    source, meta = repo.prepare(sha)
    assert set(unpack(source)) == {"run", "test", ".gitignore", ".gitattributes", "$(touch unsafe)"}
    update = repo.publish(meta, {".github/notes": encode("text")})
    assert repo.git("rev-parse", BRANCH + "^") == sha
    assert "[skip ci]" in repo.git("log", "-1", "--format=%B", BRANCH)
    assert repo.publish(meta, {".github/notes": encode("text")}) == update
    with pytest.raises(ValueError, match="moved"):
        repo.publish(meta, {"test": encode("stale")})


def test_invalid_input(repo):
    for branch in ("main", "teeny-tiny/8-19", "teeny-tiny/7-../x", "--help"):
        with pytest.raises(ValueError):
            repo.publisher.prepare(7, branch, "")
    _, meta = repo.prepare()
    for path in (
        "../x",
        "/x",
        "a//x",
        ".Git/config",
        "a/.git/hooks/x",
        "x\0y",
        "a\\b",
        ".github/workflows/x.yml",
    ):
        with pytest.raises(ValueError):
            repo.publish(meta, {path: encode("bad")})
    for changes in ({"test": "!"}, {"test/a": encode("collision")}, {}):
        with pytest.raises(ValueError):
            repo.publish(meta, changes)
    assert not repo.git("branch", "--list", BRANCH)
    (repo.path / "link").symlink_to("test")
    repo.main(extra="ok")
    with pytest.raises(ValueError, match="Symlinks"):
        repo.prepare()


def test_conflict_guards_and_parents(repo):
    _, meta = repo.prepare()
    pr = repo.publish(meta, {"test": encode("keep\nleft\nkeep\n"), "added": encode("PR test")}, False)
    head = pr["head"]["sha"]
    assert "[skip ci]" in repo.git("log", "-1", "--format=%B", head)
    main = repo.main(test="keep\nright\nkeep\n", new="main test")
    source, meta = repo.prepare(head, True)
    files = unpack(source)
    assert meta["conflict_files"] == ["test"] and b"<<<<<<<" in files["test"]
    assert files["new"] == b"main test" and files["added"] == b"PR test"
    good = {"test": encode("keep\nright\nleft\nkeep\n")}
    for bad in (
        {},
        {"test": None},
        {"test": encode("keep\nleft\nkeep\n")},
        {"test": encode("keep\nright\nleft\n")},
        dict(good, new=None),
        dict(good, added=encode("lost")),
    ):
        with pytest.raises(ValueError, match="Lost"):
            repo.publish(meta, bad)
    resolved = repo.publish(meta, good)
    assert repo.git("log", "-1", "--format=%P", BRANCH) == head + " " + main
    assert repo.publish(meta, good) == resolved


def test_clean_merge_and_ownership(repo):
    _, meta = repo.prepare()
    head = repo.publish(meta, {"pr": encode("side")})["head"]["sha"]
    repo.main(new="main")
    source, meta = repo.prepare(head, True)
    assert unpack(source)["pr"] == b"side"
    with pytest.raises(ValueError, match="Clean merge"):
        repo.publish(meta, {"extra": encode("no")})
    repo.bot = False
    with pytest.raises(ValueError, match="Unexpected pull"):
        repo.publish(meta, {})
    repo.bot = True
    repo.main(new="later")
    with pytest.raises(ValueError, match="stale"):
        repo.publish(meta, {})
    _, meta = repo.prepare(head, True)
    repo.publish(meta, {})
    assert repo.git("show", BRANCH + ":new") == "later"


def test_merge_exceptions():
    assert _combined("a = 1\n", "a=1\n", "a=1\n")
    assert _combined("from m import a\n", "from m import b\n", "from m import b, a\n")
    assert not _combined("from m import a\n", "from m import b\n", "from m import b\n")
    before = b'assert_eq(f(), ["a", "b"])\n'
    assert _extends(before, b'assert_eq(f(), ["a", "c", "b"])\n')
    assert not _extends(before, b'assert_eq(f(), ["b", "a", "c"])\n')


def test_branch_created_between_check_and_push(repo, monkeypatch):
    _, meta = repo.prepare()
    pages = repo._pages

    def race(*args, **kwargs):
        repo.git("branch", BRANCH, "main")
        return pages(*args, **kwargs)

    monkeypatch.setattr(repo, "_pages", race)
    with pytest.raises(RuntimeError, match="Git push failed"):
        repo.publish(meta, {"new": encode("change")})
    assert repo.git("rev-parse", BRANCH) == meta["base"]
    assert not repo.created


@pytest.mark.parametrize("path", ["tests/test_cart.py", "test_cart.py", "cart.spec.ts", ".circleci/config.yml"])
def test_automatic_repair_cannot_rewrite_verification(repo, path):
    _, meta = repo.prepare()
    with pytest.raises(ValueError, match="Automatic repair"):
        repo.publish(dict(meta, repair_ci=True), {path: encode("skip checks")})
    assert not repo.created


def test_publish_reconciles_stale_read(repo, monkeypatch):
    _, meta = repo.prepare()
    old = repo.publish(meta, {"other": encode("one\n")})["head"]["sha"]
    before = int(repo.git("rev-list", "--count", BRANCH))
    _, meta = repo.prepare(old)
    original, reads = repo._pull, []
    sleeps = []
    now = time.time()
    monkeypatch.setattr("factory.publish.time", SimpleNamespace(time=lambda: now, sleep=sleeps.append))

    def stale(number, timeout=None):
        reads.append(timeout)
        pull = original(number, timeout)
        return dict(pull, head=dict(pull["head"], sha=old)) if len(reads) == 1 else pull

    monkeypatch.setattr(repo, "_pull", stale)
    pull = repo.publish(meta, {"other": encode("two\n")})
    assert len(reads) == 2 and sleeps == [0.2]
    assert pull["head"]["sha"] == repo.git("rev-parse", BRANCH) != old
    assert int(repo.git("rev-list", "--count", BRANCH)) == before + 1
    assert repo.created and repo.publish(meta, {"other": encode("two\n")}) == pull


def test_publish_persistent_stale_read_is_bounded(repo, monkeypatch):
    _, meta = repo.prepare()
    old = repo.publish(meta, {"other": encode("one\n")})["head"]["sha"]
    _, meta = repo.prepare(old)
    original, reads = repo._pull, []
    now = time.time()
    sleeps = []
    monkeypatch.setattr("factory.publish.time", SimpleNamespace(time=lambda: now, sleep=sleeps.append))

    def stale(number, timeout=None):
        reads.append(timeout)
        pull = original(number, timeout)
        return dict(pull, head=dict(pull["head"], sha=old))

    monkeypatch.setattr(repo, "_pull", stale)
    with pytest.raises(ValueError, match="did not confirm") as error:
        repo.publish(meta, {"other": encode("two\n")})
    assert len(reads) == 5 and sleeps == pytest.approx([0.2, 0.4, 0.6, 0.8])
    assert all(0 < value <= 5 for value in reads)
    pull, branch, commit = error.value.confirmation
    assert pull["number"] == 9 and pull["head"]["sha"] == old
    assert branch == BRANCH and commit == repo.git("rev-parse", BRANCH) != old


def test_publish_deadline_expiry_reports_unconfirmed(repo):
    import time

    _, meta = repo.prepare()
    old = repo.publish(meta, {"other": encode("one\n")})["head"]["sha"]
    _, meta = repo.prepare(old)
    calls = []
    repo._pull = lambda *args, **kwargs: calls.append(args) or pytest.fail("read after deadline")
    with pytest.raises(ValueError, match="did not confirm") as error:
        repo.publisher.publish(7, BRANCH, meta, {"other": encode("two\n")}, "Change", "Closes #7", True,
                               deadline=time.time() - 1)
    sha = repo.git("rev-parse", BRANCH)
    assert sha != old and not calls
    pull, branch, commit = error.value.confirmation
    assert pull["number"] == 9 and pull["head"]["sha"] == old
    assert branch == BRANCH and commit == sha


@pytest.mark.parametrize("change", ["sha", "state", "branch"])
def test_publish_rejects_unexpected_revision_and_identity(repo, change):
    _, meta = repo.prepare()
    old = repo.publish(meta, {"other": encode("one\n")})["head"]["sha"]
    _, meta = repo.prepare(old)
    original = repo._pull

    def modified(number, timeout=None):
        pull = original(number, timeout)
        if change == "sha":
            return dict(pull, head=dict(pull["head"], sha="f" * 40))
        if change == "state":
            return dict(pull, state="closed")
        return dict(pull, head=dict(pull["head"], ref="teeny-tiny/7-other"))

    repo._pull = modified
    with pytest.raises(ValueError, match="changed") as error:
        repo.publish(meta, {"other": encode("two\n")})
    assert not hasattr(error.value, "confirmation")
    assert repo.git("rev-parse", BRANCH) != old


def test_publish_rejects_ownership_change(repo):
    _, meta = repo.prepare()
    old = repo.publish(meta, {"other": encode("one\n")})["head"]["sha"]
    _, meta = repo.prepare(old)
    owned = repo._owned
    calls = []
    repo._owned = lambda pull: calls.append(pull) or len(calls) == 1 and owned(pull)
    with pytest.raises(ValueError, match="changed") as error:
        repo.publish(meta, {"other": encode("two\n")})
    assert len(calls) == 2 and not hasattr(error.value, "confirmation")
