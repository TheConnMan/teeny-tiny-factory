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
        skip = {".tiny-factory-meta.json"} if tar.pax_headers.get("tiny-factory-meta-member") == "1" else set()
        return {name: tar.extractfile(name).read() for name in tar.getnames() if name not in skip}


def unpack_meta(source):
    with tarfile.open(fileobj=io.BytesIO(source), mode="r:gz") as tar:
        raw = tar.pax_headers.get("tiny-factory-meta")
        assert raw is not None
        return json.loads(raw)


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
            path = self.path / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content)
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


def test_conflict_skip_ci_main_workflow_does_not_skip(repo):
    _, meta = repo.prepare()
    head = repo.publish(meta, {"test": encode("keep\nleft\nkeep\n")})["head"]["sha"]
    workflows = repo.path / ".github" / "workflows"
    workflows.mkdir(parents=True)
    (workflows / "check.yml").write_text("on: push\n")
    repo.main(test="keep\nright\nkeep\n")
    _, meta = repo.prepare(head, True)
    assert meta["conflict_files"] == ["test"]
    pull = repo.publish(meta, {"test": encode("keep\nright\nleft\nkeep\n")})
    assert "[skip ci]" not in repo.git("log", "-1", "--format=%B", pull["head"]["sha"])


def test_conflict_skip_ci_auto_ci_false_still_skips(repo):
    _, meta = repo.prepare()
    head = repo.publish(meta, {"test": encode("keep\nleft\nkeep\n")}, False)["head"]["sha"]
    repo.main(test="keep\nright\nkeep\n")
    _, meta = repo.prepare(head, True)
    pull = repo.publish(meta, {"test": encode("keep\nright\nleft\nkeep\n")}, False)
    assert "[skip ci]" in repo.git("log", "-1", "--format=%B", pull["head"]["sha"])


def test_conflict_skip_ci_pr_ci_change_and_workflow_rejected(repo):
    _, meta = repo.prepare()
    head = repo.publish(meta, {
        "test": encode("keep\nleft\nkeep\n"),
        ".circleci/config.yml": encode("version: 1\n"),
    })["head"]["sha"]
    workflows = repo.path / ".github" / "workflows"
    workflows.mkdir(parents=True)
    (workflows / "check.yml").write_text("on: push\n")
    repo.main(test="keep\nright\nkeep\n")
    _, meta = repo.prepare(head, True)
    resolved = {"test": encode("keep\nright\nleft\nkeep\n")}
    with pytest.raises(ValueError, match="Workflow changes"):
        repo.publish(meta, {
            **resolved,
            ".github/workflows/check.yml": encode("on: pull_request\n"),
        })
    pull = repo.publish(meta, resolved)
    assert "[skip ci]" in repo.git("log", "-1", "--format=%B", pull["head"]["sha"])


def test_pin_base_and_eval_prepare_excludes_held_out(tmp_path):
    gh = Fake(tmp_path)
    gh.git("init", "-b", "main")
    base = gh.main(**{"README.md": "base\n", "tests/old.py": "old\n"})
    gh.git("checkout", "-b", BRANCH)
    head = gh.main(**{"tests/new.py": "new\n", "README.md": "changed\n"})
    gh.git("checkout", "main")
    gh.git("merge", "--no-ff", BRANCH, "-m", "Merge PR")
    merge = gh.git("rev-parse", "HEAD")
    pub = Publisher(gh)
    pull = {"number": 9, "state": "closed", "merged": True, "merge_commit_sha": merge,
            "head": {"ref": BRANCH, "sha": head}, "base": {"ref": "main", "sha": base}}
    base_sha, held = pub.pin_base(7, BRANCH, pull)
    assert base_sha == base and set(held) == {"tests/new.py"}
    source, meta = pub.prepare(8, "teeny-tiny/8-1", "", pinned_base=base_sha, exclude=held.keys())
    files = unpack(source)
    assert "tests/new.py" not in files and "tests/old.py" in files and meta["base"] == base


def test_pin_base_normalized_merged_pr_pins_original_base(tmp_path):
    gh = Fake(tmp_path)
    gh.git("init", "-b", "main")
    base = gh.main(**{"README.md": "base\n"})
    gh.git("checkout", "-b", BRANCH)
    head = gh.main(**{"tests/new.py": "new\n"})
    gh.git("checkout", "main")
    gh.git("merge", "--no-ff", BRANCH, "-m", "Merge PR")
    pub = Publisher(gh)
    pull = {"number": 9, "state": "closed", "merged": True,
            "head": {"ref": BRANCH, "sha": head}, "base": {"ref": "main"}}
    base_sha, held = pub.pin_base(7, BRANCH, pull)
    assert base_sha == base and set(held) == {"tests/new.py"}


def test_pin_base_explicit_base_validates_reachability_and_skips_held_out(tmp_path):
    gh = Fake(tmp_path)
    gh.git("init", "-b", "main")
    base = gh.main(**{"README.md": "base\n"})
    gh.git("checkout", "-b", BRANCH)
    head = gh.main(**{"tests/new.py": "new\n"})
    gh.git("checkout", "main")
    gh.git("merge", "--no-ff", BRANCH, "-m", "Merge PR")
    merge = gh.git("rev-parse", "HEAD")
    pub = Publisher(gh)
    pull = {"number": 9, "state": "closed", "merged": True, "merge_commit_sha": merge,
            "head": {"ref": BRANCH, "sha": head}, "base": {"ref": "main", "sha": base}}
    base_sha, held = pub.pin_base(7, BRANCH, pull, base_sha=base)
    assert base_sha == base and held == {}
    with pytest.raises(ValueError, match="not reachable"):
        pub.pin_base(7, BRANCH, pull, base_sha="0" * 40)


def test_prepare_followup_embeds_cumulative_metadata(repo):
    _, meta = repo.prepare()
    head = repo.publish(meta, {"other": encode("changed\none\n")}, False)["head"]["sha"]
    source, followup = repo.prepare(head)
    info = unpack_meta(source)
    assert info["merge_base"] == meta["default_sha"]
    assert info["prior_paths"] == ["other"]
    assert info["prior_added"] == 2 and info["prior_deleted"] == 1
    assert base64.b64decode(info["baseline"]["other"]) == b"existing\n"
    assert base64.b64decode(info["baseline"]["test"]) == b"keep\nold\nkeep\n"
    assert followup["merge_base"] == info["merge_base"]
    assert followup["prior_paths"] == ["other"]
    assert followup["prior_added"] == 2 and followup["prior_deleted"] == 1


def test_followup_publish_refreshes_pr_body_when_supported(repo):
    calls = []
    repo.update_pull = lambda number, body: calls.append((number, body))
    _, meta = repo.prepare()
    head = repo.publish(meta, {"other": encode("first\n")})["head"]["sha"]
    assert calls == []
    source, meta = repo.prepare(head)
    repo.publish(meta, {"test": encode("keep\nnew\nkeep\n")})
    assert calls == [(9, "Closes #7")]


def test_prepare_conflict_baseline_uses_target_tip(repo):
    _, meta = repo.prepare()
    head = repo.publish(meta, {"test": encode("keep\nleft\nkeep\n"), "pr-only": encode("pr\n")}, False)["head"]["sha"]
    main = repo.main(test="keep\nright\nkeep\n", main_only="target\n")
    source, conflict = repo.prepare(head, True)
    info = unpack_meta(source)
    assert info["baseline_ref"] == main
    assert base64.b64decode(info["baseline"]["main_only"]) == b"target\n"
    assert base64.b64decode(info["baseline"]["test"]) == b"keep\nright\nkeep\n"
    assert info["prior_paths"] == ["pr-only", "test"]
    assert conflict["prior_paths"] == ["pr-only", "test"]


def test_prepare_followup_emits_prior_impact_floor(repo):
    _, meta = repo.prepare()
    big = "".join(f"line {i}\n" for i in range(160))
    head = repo.publish(meta, {"big": encode(big)}, False)["head"]["sha"]
    source, followup = repo.prepare(head)
    info = unpack_meta(source)
    assert info["prior_impact"] == "high"
    assert followup["prior_impact"] == "high"


def test_prepare_repo_meta_file_does_not_spoof_archive_metadata(repo):
    from factory import worker

    spoof = json.dumps({"baseline": {"test": encode("evil")}, "prior_impact": "low"})
    repo.main(**{".tiny-factory-meta.json": spoof})
    source, meta = repo.prepare()
    assert unpack(source)[".tiny-factory-meta.json"].decode() == spoof
    assert unpack_meta(source) == {}
    assert worker.read_source_meta(source) == {}
    head = repo.publish(meta, {"other": encode("changed\n")}, False)["head"]["sha"]
    source, _ = repo.prepare(head)
    info = worker.read_source_meta(source)
    assert info["prior_paths"] == ["other"]
    assert info["prior_impact"] == "low"
    assert info["baseline"]["test"] != encode("evil")
