"""Build snapshots and commits from Git objects without checking out or running repo code."""

import base64
import io
import re
import subprocess
import tarfile
import time
from contextlib import contextmanager
from pathlib import Path
from tempfile import TemporaryDirectory


class PublicationUnconfirmed(ValueError):
    def __init__(self, sha, number):
        super().__init__(
            "Publication is unconfirmed: the commit was pushed, but GitHub did not confirm it in time."
        )
        self.sha, self.number = sha, number


def _path(path):
    if (
        not isinstance(path, str)
        or path.startswith(":")
        or re.search(r"[\x00-\x1f\\\x7f]", path)
        or any(p.lower() in ("", ".", "..", ".git") for p in path.split("/"))
    ):
        raise ValueError("Unsafe repository path.")
    return path


def _generated(path):
    return (
        any(
            p in (".venv", "node_modules", "__pycache__", ".pytest_cache", ".mypy_cache", ".ruff_cache")
            or p.endswith(".egg-info")
            for p in path.split("/")
        )
        or path.endswith((".pyc", ".pyo"))
        or (path.split("/")[-1] in (".coverage", ".DS_Store"))
    )


def _ci(path):
    return path.startswith((".github/", ".circleci/", ".buildkite/", ".gitlab/", ".woodpecker")) or path in (
        ".gitlab-ci.yml",
        ".travis.yml",
        "azure-pipelines.yml",
        "appveyor.yml",
        "Jenkinsfile",
        "bitbucket-pipelines.yml",
        ".drone.yml",
        "cloudbuild.yaml",
        "cloudbuild.yml",
    )


def _combined(a, b, line):
    assignment = r"(\w+) *= *(\d+) *\n"
    x, y = (re.fullmatch(assignment, s, re.ASCII) for s in (a, b))
    if x and y and x.groups() == y.groups() and line in (a, b):
        return True
    imports = [re.fullmatch(r"from (\w+) import (\w+(?:, \w+)*)\n", s, re.ASCII) for s in (a, b, line)]
    if not all(imports) or len({m[1] for m in imports}) != 1:
        return False
    names = [m[2].split(", ") for m in imports]
    return all(len(n) == len(set(n)) for n in names) and set(names[0] + names[1]) == set(names[2])


def _lines(data):
    if b"\0" in data:
        raise ValueError("Cannot verify a binary conflict.")
    return re.findall(r"[^\n]*\n|[^\n]+$", data.decode())


def _extends(before, after):
    a, b = _lines(before), _lines(after)
    changes = [(x, y) for x, y in zip(a, b) if x != y]
    if len(a) != len(b) or len(changes) != 1:
        return False
    assertion = (
        r"( *(?:self\.assertEqual|assert_eq)\(\w+(?:\.\w+)*(?:\(\))?, \[)"
        r'("[^"\\\x00-\x1f]+"(?:, "[^"\\\x00-\x1f]+")*)(\]\)(?:\r?\n)?)'
    )
    x, y = (re.fullmatch(assertion, s, re.ASCII) for s in changes[0])
    if not x or not y or (x[1], x[3]) != (y[1], y[3]):
        return False
    old, new = (re.findall(r'"([^"]+)"', m[2]) for m in (x, y))
    existing = set(old)
    return len(new) == len(old) + 1 and [v for v in new if v in existing] == old


def _preserves(merged, resolved, head, default):
    # Consume each hunk in place. Repeated lines elsewhere cannot cover a deletion.
    lines, result = _lines(merged), _lines(resolved)
    start, end = f"<<<<<<< {head}\n", f">>>>>>> {default}\n"
    i = j = 0
    seen = False
    while i < len(lines):
        if lines[i] != start:
            if j >= len(result) or lines[i] != result[j]:
                return False
            i += 1
            j += 1
            continue
        seen = True
        mid = lines.index("=======\n", i + 1)
        stop = lines.index(end, mid + 1)
        a, b = lines[i + 1 : mid], lines[mid + 1 : stop]
        if not a or not b:
            return False
        size = len(a) + len(b)
        if result[j : j + size] in (a + b, b + a):
            j += size
        elif size == 2 and j < len(result) and _combined(a[0], b[0], result[j]):
            j += 1
        else:
            return False
        i = stop + 1
    return seen and j == len(result)


def _tree(git, ref):
    entries = {}
    for row in git("ls-tree", "-rz", ref).split(b"\0")[:-1]:
        info, path = row.decode().split("\t", 1)
        mode, _, sha = info.split()
        if mode not in ("100644", "100755"):
            raise ValueError("Symlinks and submodules are unsupported.")
        entries[_path(path)] = (mode, sha)
    return entries


def _archive(git, entries):
    data = io.BytesIO()
    ids = "".join(sha + "\n" for _, sha in entries.values()).encode()
    blobs = io.BytesIO(git("cat-file", "--batch", data=ids))
    with tarfile.open(fileobj=data, mode="w:gz") as tar:
        for path, (mode, sha) in entries.items():
            digest, kind, size = blobs.readline().decode().split()
            if digest != sha or kind != "blob":
                raise ValueError("Missing repository file.")
            item = tarfile.TarInfo(path)
            item.mode, item.size = int(mode[-3:], 8), int(size)
            tar.addfile(item, blobs)
            blobs.read(1)
    return data.getvalue()


def _snapshot(git, meta):
    head, default = meta["base"], meta["default_sha"]
    original = _tree(git, head)
    if not meta["conflict"]:
        return original, original, {}, []
    trusted = _tree(git, default)
    raw = git("merge-tree", "--write-tree", "--name-only", "-z", head, default, allow=1)
    tree, *names = raw.decode().split("\0\0", 1)[0].rstrip("\0").split("\0")
    merged = _tree(git, tree)
    conflicts = []
    for path in names:
        if _generated(path):
            merged.pop(path, None)
            if path in trusted:
                merged[path] = trusted[path]
            continue
        if path not in merged or any(
            path not in side or side[path][0] != merged[path][0] for side in (original, trusted)
        ):
            raise ValueError("Unsupported conflict in " + path)
        for side in (original, trusted):
            lines = _lines(git("cat-file", "blob", side[path][1]))
            if any(
                s.startswith(("<<<<<<<", "=======", ">>>>>>>", "|||||||")) or not s.endswith("\n")
                for s in lines
            ):
                raise ValueError("Ambiguous conflict boundaries in " + path)
        conflicts.append(path)
    if (
        not names
        and merged == trusted
        and original != _tree(git, git("merge-base", head, default).decode().strip())
    ):
        raise ValueError("Merge would discard the pull request.")
    return original, merged, trusted, conflicts


def _apply(git, directory, meta, files):
    original, merged, trusted, conflicts = _snapshot(git, meta)
    if conflicts != meta["conflict_files"] or not isinstance(files, dict):
        raise ValueError("Invalid publication data.")
    result = merged.copy()
    for path, encoded in files.items():
        if _generated(_path(path)):
            continue
        if encoded is None:
            result.pop(path, None)
            continue
        if type(encoded) is not str or not encoded.isascii():
            raise ValueError("Expected base64 file content.")
        data = base64.b64decode(encoded, validate=True)
        if meta["conflict"] and re.search(rb"(?m)^(<<<<<<<|>>>>>>>|=======|\|{7})(?: |$)", data):
            raise ValueError("Lost resolution or remaining conflict markers.")
        mode = merged.get(path, ("100644",))[0]
        result[path] = mode, git("hash-object", "-w", "--stdin", data=data).decode().strip()

    # Consult only ignore rules from the prepared snapshot.
    added = result.keys() - merged.keys()
    if added:
        for path, (_, sha) in merged.items():
            if path.split("/")[-1] == ".gitignore":
                dest = Path(directory, path)
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(git("cat-file", "blob", sha))
        ignored = git(
            "check-ignore",
            "--no-index",
            "-z",
            "--stdin",
            data="".join(p + "\0" for p in added).encode(),
            allow=1,
        )
        for path in ignored.decode().split("\0")[:-1]:
            result.pop(path)
    baseline = trusted if meta["conflict"] else original
    for path in baseline.keys() | result.keys():
        if path.startswith(".github/workflows/") and baseline.get(path) != result.get(path):
            raise ValueError("Workflow changes are forbidden.")
    if meta["conflict"]:
        if not conflicts and result != merged:
            raise ValueError("Clean merge must match Git.")
        for path, entry in merged.items():
            if path not in conflicts and result.get(path) == entry:
                continue
            if path not in result:
                raise ValueError("Lost merged file " + path)
            before, after = (git("cat-file", "blob", e[1]) for e in (entry, result[path]))
            if path in conflicts:
                if _preserves(before, after, meta["base"], meta["default_sha"]):
                    continue
            elif entry[0] == "100644" and not path.startswith(".github/") and _extends(before, after):
                continue
            raise ValueError("Lost merged lines in " + path)
    index = "".join(f"{mode} {sha}\t{p}\0" for p, (mode, sha) in sorted(result.items()))
    git("update-index", "-z", "--index-info", data=index.encode())
    tree = git("write-tree").decode().strip()
    if _tree(git, tree) != result:
        raise ValueError("Conflicting file paths.")
    return tree, {p for p in original.keys() | result.keys() if original.get(p) != result.get(p)}


class Publisher:
    def __init__(self, github):
        self.github = github
        self._url = f"https://github.com/{github.repo}.git"

    @contextmanager
    def _repo(self, number, branch, deadline=None):
        if (
            type(number) != int
            or number < 1
            or not re.fullmatch(rf"teeny-tiny/{number}-[0-9]+", branch, re.ASCII)
        ):
            raise ValueError("Invalid factory branch.")
        gh = self.github
        default = gh._request("GET", gh._root).json()["default_branch"]
        if default == branch:
            raise ValueError("Cannot publish to the default branch.")
        credentials = ":".join(("x-access-token", gh._installation_token()))
        auth = base64.b64encode(credentials.encode()).decode()
        with TemporaryDirectory() as directory:

            def git(*args, data=b"", allow=0, date=None):
                env = {
                    "PATH": "/usr/bin:/bin",
                    "HOME": directory,
                    "GIT_CONFIG_NOSYSTEM": "1",
                    "GIT_TERMINAL_PROMPT": "0",
                    "GIT_CONFIG_COUNT": "1",
                    "GIT_CONFIG_KEY_0": "http.extraHeader",
                    "GIT_CONFIG_VALUE_0": "Authorization: Basic " + auth,
                }
                if date:
                    for role in ("AUTHOR", "COMMITTER"):
                        env[f"GIT_{role}_NAME"] = gh.login
                        env[f"GIT_{role}_EMAIL"] = gh.login + "@users.noreply.github.com"
                        env[f"GIT_{role}_DATE"] = f"@{date} +0000"
                timeout = 120 if deadline is None else min(120, max(0, deadline - time.time()))
                try:
                    proc = subprocess.run(
                        ["git", *args],
                        check=False,
                        cwd=directory,
                        env=env,
                        input=data,
                        capture_output=True,
                        timeout=timeout,
                    )
                except subprocess.TimeoutExpired:
                    raise RuntimeError(f"Git {args[0]} timed out.") from None
                if proc.returncode not in (0, allow):
                    raise RuntimeError(f"Git {args[0]} failed.")
                return proc.stdout

            git("init", "--template=")
            ref = "refs/heads/" + branch
            main = "refs/heads/" + default
            git("check-ref-format", main)
            git("fetch", "--no-tags", self._url, main)
            sha = git("rev-parse", "FETCH_HEAD").decode().strip()
            remote = git("ls-remote", "--refs", self._url, ref).decode().partition("\t")[0]
            if remote:
                git("fetch", "--no-tags", self._url, ref)
                if git("rev-parse", "FETCH_HEAD").decode().strip() != remote:
                    raise ValueError("Branch moved during fetch.")
            yield git, directory, default, sha, remote

    def prepare(self, number, branch, head, conflict=False, deadline=None):
        with self._repo(number, branch, deadline) as (git, _, default, sha, remote):
            if remote != head or (conflict and not head):
                raise ValueError("Unexpected branch head.")
            meta = {
                "branch": branch,
                "head": head,
                "base": head or sha,
                "default": default,
                "default_sha": sha,
                "conflict": conflict,
                "date": int(time.time()),
            }
            _, merged, _, meta["conflict_files"] = _snapshot(git, meta)
            return _archive(git, merged), meta

    def publish(self, number, branch, meta, files, title, body, auto_ci, deadline=None):
        gh = self.github
        deadline = deadline if deadline is not None else meta.get("deadline") or time.time() + 2
        with self._repo(number, branch, deadline) as (git, directory, default, sha, remote):
            head, base = meta["head"], meta["base"]
            if (
                branch != meta["branch"]
                or default != meta["default"]
                or base != (head or meta["default_sha"])
                or not all(re.fullmatch("[a-f0-9]{40}", x) for x in (base, meta["default_sha"]))
                or (meta["conflict"] and (not head or sha != meta["default_sha"]))
            ):
                raise ValueError("Invalid or stale publication base.")
            tree, changed = _apply(git, directory, meta, files)
            if meta.get("repair_ci") and any(_ci(p) or re.search(
                    r"(?i)(^|[/_.-])(tests?|specs?|__tests__)([/_.-]|$)|Test\.[^.]+$", p) for p in changed):
                raise ValueError("Automatic repair cannot edit tests or CI configuration.")
            parents = ["-p", base]
            if meta["conflict"] and git("merge-base", base, sha).decode().strip() != sha:
                parents.extend(["-p", sha])
            if not changed and len(parents) == 2:
                if not head:
                    raise ValueError("No changes to publish.")
                commit = head
            else:
                message = title.strip() or "Update"
                # Keep CI held on subsequent revisions of a PR that still edits .github.
                github_diff = git(
                    "diff",
                    "--name-only",
                    "--no-renames",
                    git("merge-base", base, sha).decode().strip() if not meta["conflict"] else sha,
                    tree,
                    "--",
                    ".github",
                )
                if not auto_ci or github_diff or any(map(_ci, changed)):
                    message += "\n\n[skip ci]"
                # A resumed run rebuilds exactly the same object after a lost push response.
                commit = (
                    git("commit-tree", tree, *parents, data=(message + "\n").encode(), date=meta["date"])
                    .decode()
                    .strip()
                )
            if remote not in (head, commit):
                raise ValueError("Branch moved before publication.")
            owner = gh.repo.split("/")[0]
            pulls = gh._pages("/pulls", state="all", head=f"{owner}:{branch}")
            pull = next((p for p in pulls if p["head"]["ref"] == branch), None)
            if pull and (
                not gh._owned(pull)
                or pull["state"] != "open"
                or pull["base"]["ref"] != default
                or pull["head"]["sha"] != remote
            ):
                raise ValueError("Unexpected pull request.")
            if head and not pull:
                raise ValueError("Missing bot pull request.")
            if remote != commit:
                ref = "refs/heads/" + branch
                git("push", f"--force-with-lease={ref}:{head}", self._url, f"{commit}:{ref}")
            if pull:
                pr = None
                for attempt in range(5):
                    remaining = deadline - time.time()
                    if remaining <= 0:
                        break
                    current = gh._pull(pull["number"], timeout=min(10, remaining))
                    if (not gh._owned(current) or current["number"] != pull["number"]
                            or current["state"] != "open" or current["head"]["ref"] != branch
                            or current["base"]["ref"] != default):
                        raise ValueError("Unexpected published pull request.")
                    if current["head"]["sha"] == commit:
                        pr = current
                        break
                    if current["head"]["sha"] != remote:
                        raise ValueError("Unexpected published pull request.")
                    if attempt < 4:
                        time.sleep(min(0.2, max(0, deadline - time.time())))
                if pr is None:
                    raise PublicationUnconfirmed(commit, pull["number"])
            else:
                pr = gh._request(
                    "POST",
                    gh._root + "/pulls",
                    json={"head": branch, "base": default, "title": title, "body": body},
                ).json()
            if not gh._owned(pr) or pr["head"]["ref"] != branch or pr["head"]["sha"] != commit:
                raise ValueError("Unexpected published pull request.")
            return pr
