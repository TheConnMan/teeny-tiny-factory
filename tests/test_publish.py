import base64
import io
import json
import subprocess
import tarfile
from types import SimpleNamespace

import pytest

from factory.publish import Publisher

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

    def _pull(self, number, timeout=None):
        pull = self.pull()
        assert number == 9
        return pull

    def _current(self, number, sha):
        pull = self._pull(number)
        assert sha == pull["head"]["sha"]
        return pull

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


def test_conflict_resolution_and_parents(repo):
    _, meta = repo.prepare()
    pr = repo.publish(meta, {"test": encode("f(a, b=1, c=0)\n"), "added": encode("PR test")}, False)
    head = pr["head"]["sha"]
    assert "[skip ci]" in repo.git("log", "-1", "--format=%B", head)
    main = repo.main(test="f(a, b=0, c=2)\n", new="main test")
    source, meta = repo.prepare(head, True)
    files = unpack(source)
    assert meta["conflict_files"] == ["test"] and b"<<<<<<<" in files["test"]
    assert files["new"] == b"main test" and files["added"] == b"PR test"
    good = {"test": encode("f(a, b=1, c=2)\n")}
    for bad in (
        {},
        {"test": None},
        {"test": encode("<<<<<<< HEAD\nf(a, b=1, c=2)\n=======\n>>>>>>> main\n")},
        {"test": encode("f(a, b=1, c=2)\n||||||| base\n")},
        dict(good, new=None),
        {**good, ".github/workflows/x.yml": encode("on: push\n")},
    ):
        with pytest.raises(ValueError):
            repo.publish(meta, bad)
    resolved = repo.publish(meta, good)
    assert repo.git("log", "-1", "--format=%P", BRANCH) == head + " " + main
    assert repo.git("show", BRANCH + ":test") == "f(a, b=1, c=2)"
    assert repo.publish(meta, good) == resolved


@pytest.mark.parametrize("version", ["1.1.0", "2.0.0"])
def test_conflict_accepts_one_version_bump(repo, version):
    _, meta = repo.prepare()
    head = repo.publish(meta, {"test": encode("version = 1.1.0\n")}, False)["head"]["sha"]
    main = repo.main(test="version = 2.0.0\n")
    source, meta = repo.prepare(head, True)
    assert b"<<<<<<<" in unpack(source)["test"]
    repo.publish(meta, {"test": encode(f"version = {version}\n")})
    assert repo.git("show", BRANCH + ":test") == f"version = {version}"
    assert repo.git("log", "-1", "--format=%P", BRANCH) == head + " " + main


def test_symlink_and_submodule_entries_preserved(repo):
    (repo.path / "link").symlink_to("test")
    repo.git("add", "link")
    missing = "a" * 40
    repo.git("update-index", "--add", "--cacheinfo", f"160000,{missing},sub")
    repo.git("commit", "-m", "Add link and submodule")
    link = repo.git("ls-tree", "main", "link")
    sub = repo.git("ls-tree", "main", "sub")
    assert link.startswith("120000 ") and sub.startswith("160000 ")
    source, meta = repo.prepare()
    assert set(unpack(source)) == {"test", "run", "other", ".gitignore", ".gitattributes"}
    repo.publish(meta, {"other": encode("changed\n")})
    assert repo.git("ls-tree", BRANCH, "link") == link
    assert repo.git("ls-tree", BRANCH, "sub") == sub
    assert repo.git("show", BRANCH + ":other") == "changed"
    for changes in (
        {"link": encode("new")},
        {"link": None},
        {"sub": encode("new")},
        {"sub": None},
        {"link/child": encode("new")},
    ):
        with pytest.raises(ValueError, match="Symlink"):
            repo.publish(meta, changes)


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
