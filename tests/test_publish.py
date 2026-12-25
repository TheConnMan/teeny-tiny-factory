import base64
import io
import json
import subprocess
import tarfile
import time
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
    login = "demo[bot]"
    author_email = "demo[bot]@users.noreply.test"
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

    def git_remote(self):
        return str(self.path), "", "main"

    def commits(self, branch=None):
        out = self.git("log", "--format=%H%x1f%P%x1f%an%x1f%ae%x1f%cn%x1f%ce%x1f%B%x1e", "-n", "100", branch or "main")
        rows = []
        for item in out.split("\x1e"):
            item = item.strip()
            if item:
                sha, parents, an, ae, cn, ce, message = item.split("\x1f", 6)
                rows.append(dict(
                    sha=sha.strip(), message=message.strip(),
                    parents=[{"sha": p} for p in parents.split()],
                    commit=dict(author=dict(name=an, email=ae), committer=dict(name=cn, email=ce))))
        return rows

    def pull(self, number=None, timeout=None):
        assert number is None or number == 9
        return {
            "number": 9,
            "state": "open",
            "head": {"ref": BRANCH, "sha": self.git("rev-parse", BRANCH)},
            "base": {"ref": "main"},
        }

    def owned_pull(self, pull):
        return self.bot

    def find_pull(self, branch):
        assert branch == BRANCH
        return self.pull() if self.created else None

    def create_pull(self, branch, base, title, body):
        assert branch == BRANCH and base == "main" and title == "Change" and body == "Closes #7" and not self.created
        if self.fail:
            raise RuntimeError("Interrupted")
        self.created = True
        return self.pull()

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


def test_symlink_and_submodule_entries_preserved(repo):
    (repo.path / "link").symlink_to("test")
    head = repo.main(extra="ok")
    repo.git("update-index", "--add", "--cacheinfo", f"160000,{head},sub")
    repo.git("commit", "-m", "Add submodule")
    source, meta = repo.prepare()
    files = unpack(source)
    assert "link" not in files and "sub" not in files
    assert files["extra"] == b"ok"
    link = repo.git("ls-tree", "main", "link")
    sub = repo.git("ls-tree", "main", "sub")
    assert link.startswith("120000 ") and sub.startswith("160000 ")
    sha = repo.publish(meta, {"test": encode("changed\n")})["head"]["sha"]
    assert repo.git("ls-tree", sha, "link") == link
    assert repo.git("ls-tree", sha, "sub") == sub
    _, meta = repo.prepare(sha)
    for path, value in (("link", encode("bad")), ("link", None), ("sub", encode("bad")), ("sub", None)):
        with pytest.raises(ValueError, match="Symlinks and submodules"):
            repo.publish(meta, {path: value})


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
        {"test": encode("<<<<<<< HEAD\nkeep\n=======\nright\n>>>>>>> main\n")},
        dict(good, new=None),
    ):
        with pytest.raises(ValueError, match="Lost|Remaining conflict"):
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


def test_conflict_non_concatenative_resolution_and_invariants(repo):
    (repo.path / ".github" / "workflows").mkdir(parents=True)
    (repo.path / ".github/workflows/check.yml").write_text("on: push\n")
    repo.main(config="version = '1.0.0'\n", untouched="keep\n")
    _, meta = repo.prepare()
    head = repo.publish(meta, {"config": encode("version = '1.1.0'\n")}, False)["head"]["sha"]
    main = repo.main(config="version = '1.0.1'\n")
    source, meta = repo.prepare(head, True)
    assert meta["conflict_files"] == ["config"]
    resolved = "version = '1.2.0'\n"
    with pytest.raises(ValueError, match="Lost resolution"):
        repo.publish(meta, {"config": encode(
            "<<<<<<< HEAD\nversion = '1.0.1'\n=======\nversion = '1.1.0'\n>>>>>>> main\n")})
    with pytest.raises(ValueError, match="Workflow changes"):
        repo.publish(meta, {
            "config": encode(resolved),
            ".github/workflows/check.yml": encode("on: pull_request\n"),
        })
    with pytest.raises(ValueError, match="Lost merged file"):
        repo.publish(meta, {"config": encode(resolved), "untouched": None})
    pull = repo.publish(meta, {"config": encode(resolved)})
    sha = pull["head"]["sha"]
    assert repo.git("show", sha + ":config") == resolved.strip()
    assert repo.git("log", "-1", "--format=%P", BRANCH) == head + " " + main


def test_branch_created_between_check_and_push(repo, monkeypatch):
    _, meta = repo.prepare()
    find = repo.find_pull

    def race(branch):
        repo.git("branch", BRANCH, "main")
        return find(branch)

    monkeypatch.setattr(repo, "find_pull", race)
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


def test_nested_gitignore_and_negation(repo):
    (repo.path / "sub" / "deep").mkdir(parents=True)
    (repo.path / "sub" / "build").mkdir()
    (repo.path / ".gitignore").write_text("*.log\n!top.log\n")
    (repo.path / "sub" / ".gitignore").write_text("*.log\n!keep.log\n!deep/keep.log\nbuild/\n")
    repo.main()
    _, meta = repo.prepare()
    changes = {
        "a.log": encode("omit"),
        "top.log": encode("keep"),
        "sub/a.log": encode("omit"),
        "sub/keep.log": encode("keep"),
        "sub/deep/a.log": encode("omit"),
        "sub/deep/keep.log": encode("keep"),
        "sub/build/x": encode("omit"),
        "sub/keep.txt": encode("keep"),
    }
    pull = repo.publish(meta, changes)
    names = set(repo.git("ls-tree", "-r", "--name-only", pull["head"]["sha"]).splitlines())
    assert {"top.log", "sub/keep.log", "sub/deep/keep.log", "sub/keep.txt"} <= names
    assert not ({"a.log", "sub/a.log", "sub/deep/a.log", "sub/build/x"} & names)


def test_pr_confirmation_retries_until_new_head(repo, monkeypatch):
    _, meta = repo.prepare()
    first = repo.publish(meta, {"a": encode("one")})
    old = first["head"]["sha"]
    _, meta = repo.prepare(old)
    real_pull = repo.pull
    repo.find_pull = lambda branch: real_pull()
    seen = []

    def flaky(number=None, timeout=None):
        seen.append(timeout)
        current = real_pull(number, timeout)
        if len(seen) < 3:
            current = json.loads(json.dumps(current))
            current["head"]["sha"] = old
        return current

    monkeypatch.setattr(repo, "pull", flaky)
    monkeypatch.setattr("factory.publish.time", SimpleNamespace(time=time.time, sleep=lambda delay: None))
    pull = repo.publish(meta, {"a": encode("two")})
    assert len(seen) == 3 and all(0 < timeout <= 10 for timeout in seen)
    assert pull["head"]["sha"] != old


def test_pr_confirmation_deadline_and_unconfirmed(repo, monkeypatch):
    from factory.publish import PublicationUnconfirmed

    _, meta = repo.prepare()
    first = repo.publish(meta, {"a": encode("one")})
    old = first["head"]["sha"]
    _, meta = repo.prepare(old)
    real_pull = repo.pull
    repo.find_pull = lambda branch: real_pull()
    clock = [1000.0]
    monkeypatch.setattr("factory.publish.time", SimpleNamespace(
        time=lambda: clock[0], sleep=lambda delay: clock.__setitem__(0, clock[0] + delay)))
    seen = []

    def stale(number=None, timeout=None):
        seen.append(timeout)
        current = json.loads(json.dumps(real_pull(number, timeout)))
        current["head"]["sha"] = old
        return current

    monkeypatch.setattr(repo, "pull", stale)
    with pytest.raises(PublicationUnconfirmed):
        repo.publisher.publish(7, BRANCH, meta, {"a": encode("two")}, "Change", "Closes #7", True,
                               deadline=clock[0] + 0.9)
    assert 1 <= len(seen) <= 5
