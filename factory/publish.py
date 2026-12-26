"""Build snapshots and commits from Git objects without checking out or running repo code."""

import base64
import io
import json
import re
import subprocess
import tarfile
import time
from contextlib import contextmanager
from pathlib import Path
from tempfile import TemporaryDirectory

from .domain import generated_path as _generated, safe_path as _path

_SOURCE_META = ".tiny-factory-meta.json"
_META_KEY = "tiny-factory-meta"
_META_MEMBER_KEY = "tiny-factory-meta-member"
_PROTECTED_PATHS = (".github/", "deploy/", "Dockerfile", "auth", "secret", "migration", "schema")

class PublicationUnconfirmed(ValueError):
    def __init__(self, sha, number):
        super().__init__("Publication is unconfirmed: the commit was pushed, but GitHub did not confirm it in time.")
        self.sha, self.number = sha, number

def _ci(path):
    return path.startswith((".github/", ".circleci/", ".buildkite/", ".gitlab/", ".woodpecker")) or path in {
        ".gitlab-ci.yml", ".travis.yml", "azure-pipelines.yml", "appveyor.yml", "Jenkinsfile",
        "bitbucket-pipelines.yml", ".drone.yml", "cloudbuild.yaml", "cloudbuild.yml",
    }

_HELD = re.compile(
    r"(?i)(^|[/_.-])(tests?|specs?|__tests__)([/_.-]|$)|Test\.[^.]+$|(^|/)(\.github|\.circleci|\.buildkite|\.gitlab|\.woodpecker)/|"
    r"(^|/)(\.gitlab-ci\.yml|\.travis\.yml|azure-pipelines\.yml|appveyor\.yml|Jenkinsfile|bitbucket-pipelines\.yml|\.drone\.yml|cloudbuild\.ya?ml)$")

def _check_markers(data, message):
    if re.search(rb"(?m)^(<<<<<<<|>>>>>>>|=======|\|{7})(?: |$)", data):
        raise ValueError(message)

def _validate_meta(meta, branch, default, sha):
    head, base = meta["head"], meta["base"]
    if (branch != meta["branch"] or default != meta["default"] or base != (meta.get("pinned_base") or head or meta["default_sha"])
            or not all(re.fullmatch("[a-f0-9]{40}", x) for x in (base, meta["default_sha"]))
            or (meta["conflict"] and (not head or sha != meta["default_sha"]))):
        raise ValueError("Invalid or stale publication base.")
    return head, base

def _lines(data):
    if b"\0" in data:
        raise ValueError("Cannot verify a binary conflict.")
    return re.findall(r"[^\n]*\n|[^\n]+$", data.decode())

def _tree(git, ref):
    entries = {}
    for row in git("ls-tree", "-rz", ref).split(b"\0")[:-1]:
        info, path = row.decode().split("\t", 1)
        mode, _, sha = info.split()
        if mode not in ("100644", "100755", "120000", "160000"):
            raise ValueError("Unsupported file mode.")
        entries[_path(path)] = (mode, sha)
    return entries

def _contents(git, entries):
    paths = sorted(path for path, (mode, _) in entries.items() if mode not in ("120000", "160000"))
    ids = "".join(entries[path][1] + "\n" for path in paths).encode()
    blobs = io.BytesIO(git("cat-file", "--batch", data=ids))
    contents = {}
    for path in paths:
        sha = entries[path][1]
        digest, kind, size = blobs.readline().decode().split()
        if digest != sha or kind != "blob":
            raise ValueError("Missing repository file.")
        contents[path] = base64.b64encode(blobs.read(int(size))).decode("ascii")
        blobs.read(1)
    return contents

def _archive(git, entries, extra=None):
    data = io.BytesIO()
    entries = {p: e for p, e in entries.items() if e[0] not in ("120000", "160000")}
    ids = "".join(sha + "\n" for _, sha in entries.values()).encode()
    blobs = io.BytesIO(git("cat-file", "--batch", data=ids))
    meta = json.dumps(extra or {}, sort_keys=True)
    headers = {_META_KEY: meta}
    member = _SOURCE_META not in entries
    if member:
        headers[_META_MEMBER_KEY] = "1"
    with tarfile.open(fileobj=data, mode="w:gz", format=tarfile.PAX_FORMAT, pax_headers=headers) as tar:
        for path, (mode, sha) in entries.items():
            digest, kind, size = blobs.readline().decode().split()
            if digest != sha or kind != "blob":
                raise ValueError("Missing repository file.")
            item = tarfile.TarInfo(path)
            item.mode, item.size = int(mode[-3:], 8), int(size)
            tar.addfile(item, blobs)
            blobs.read(1)
        if member:
            raw = meta.encode("utf-8")
            item = tarfile.TarInfo(_SOURCE_META)
            item.mode, item.size = 0o600, len(raw)
            tar.addfile(item, io.BytesIO(raw))
    return data.getvalue()

def _prior_impact(paths, added, deleted):
    files, total = len(set(paths)), added + deleted
    protected = any(any(t.lower() in path.lower() for t in _PROTECTED_PATHS) for path in paths)
    return "high" if protected or files > 5 or total > 150 else "low"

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
        if path not in merged or any(path not in side or side[path][0] != merged[path][0] for side in (original, trusted)):
            raise ValueError("Unsupported conflict in " + path)
        for side in (original, trusted):
            lines = _lines(git("cat-file", "blob", side[path][1]))
            if any(s.startswith(("<<<<<<<", "=======", ">>>>>>>", "|||||||")) or not s.endswith("\n") for s in lines):
                raise ValueError("Ambiguous conflict boundaries in " + path)
        conflicts.append(path)
    if not names and merged == trusted and original != _tree(git, git("merge-base", head, default).decode().strip()):
        raise ValueError("Merge would discard the pull request.")
    return original, merged, trusted, conflicts

def _apply(git, directory, meta, files):
    original, merged, trusted, conflicts = _snapshot(git, meta)
    if conflicts != meta["conflict_files"] or not isinstance(files, dict):
        raise ValueError("Invalid publication data.")
    result = merged.copy()
    for path, encoded in files.items():
        path = _path(path)
        if merged.get(path, ("",))[0] in ("120000", "160000"):
            raise ValueError("Symlinks and submodules cannot be edited.")
        if _generated(path):
            continue
        if encoded is None:
            result.pop(path, None)
            continue
        if type(encoded) is not str or not encoded.isascii():
            raise ValueError("Expected base64 file content.")
        data = base64.b64decode(encoded, validate=True)
        if meta["conflict"]:
            _check_markers(data, "Lost resolution or remaining conflict markers.")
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
        ignored = git("check-ignore", "--no-index", "-z", "--stdin", data="".join(p + "\0" for p in added).encode(), allow=1)
        for path in ignored.decode().split("\0")[:-1]:
            result.pop(path)
    baseline = trusted if meta["conflict"] else original
    for path in baseline.keys() | result.keys():
        if path.startswith(".github/workflows/") and baseline.get(path) != result.get(path):
            raise ValueError("Workflow changes are forbidden.")
    if meta["conflict"]:
        if not conflicts and result != merged:
            raise ValueError("Clean merge must match Git.")
        for path in (p for p in merged if p not in conflicts):
            if path not in result:
                raise ValueError("Lost merged file " + path)
        for path in set(conflicts) & result.keys():
            _check_markers(git("cat-file", "blob", result[path][1]), "Remaining conflict markers in " + path)
    index = "".join(f"{mode} {sha}\t{p}\0" for p, (mode, sha) in sorted(result.items()))
    git("update-index", "-z", "--index-info", data=index.encode())
    tree = git("write-tree").decode().strip()
    if _tree(git, tree) != result:
        raise ValueError("Conflicting file paths.")
    return ( tree, {p for p in original.keys() | result.keys() if original.get(p) != result.get(p)}, {p for p in baseline.keys() | result.keys() if baseline.get(p) != result.get(p)}, )

class Publisher:
    def __init__(self, host):
        self.host = host

    @contextmanager
    def _repo(self, number, branch, deadline=None):
        if type(number) != int or number < 1 or not re.fullmatch(rf"teeny-tiny/{number}-[0-9]+", branch, re.ASCII):
            raise ValueError("Invalid factory branch.")
        host = self.host
        remote_url, auth_header, default = host.git_remote()
        if default == branch:
            raise ValueError("Cannot publish to the default branch.")
        with TemporaryDirectory() as directory:

            def git(*args, data=b"", allow=0, date=None):
                env = {
                    "PATH": "/usr/bin:/bin",
                    "HOME": directory,
                    "GIT_CONFIG_NOSYSTEM": "1",
                    "GIT_TERMINAL_PROMPT": "0",
                }
                if auth_header:
                    env.update(GIT_CONFIG_COUNT="1", GIT_CONFIG_KEY_0="http.extraHeader", GIT_CONFIG_VALUE_0="Authorization: " + auth_header)
                if date:
                    env.update({f"GIT_{role}_{field}": value for role in ("AUTHOR", "COMMITTER")
                                for field, value in (("NAME", host.login), ("EMAIL", host.author_email),
                                                     ("DATE", f"@{date} +0000"))})
                timeout = 120 if deadline is None else min(120, max(0, deadline - time.time()))
                try:
                    proc = subprocess.run(["git", *args], check=False, cwd=directory, env=env, input=data, capture_output=True, timeout=timeout)
                except subprocess.TimeoutExpired:
                    raise RuntimeError(f"Git {args[0]} timed out.") from None
                if proc.returncode not in (0, allow):
                    detail = proc.stderr.decode("utf-8", "replace").strip()
                    raise RuntimeError(f"Git {args[0]} failed." + (f" {detail}" if detail else ""))
                return proc.stdout

            git("init", "--template=")
            ref = "refs/heads/" + branch
            main = "refs/heads/" + default
            git("check-ref-format", main)
            git("fetch", "--no-tags", remote_url, main)
            sha = git("rev-parse", "FETCH_HEAD").decode().strip()
            remote = git("ls-remote", "--refs", remote_url, ref).decode().partition("\t")[0]
            if remote:
                git("fetch", "--no-tags", remote_url, ref)
                if git("rev-parse", "FETCH_HEAD").decode().strip() != remote:
                    raise ValueError("Branch moved during fetch.")
            yield git, directory, default, sha, remote, remote_url

    def _commit(self, git, ref):
        return git("rev-parse", "--verify", "--quiet", ref + "^{commit}", allow=1).decode().strip()

    def _fetch_commit(self, git, remote_url, ref):
        if not self._commit(git, ref):
            try:
                git("fetch", "--no-tags", remote_url, ref, allow=1)
            except RuntimeError as exc:
                if not any(text in str(exc) for text in ("not our ref", "couldn't find remote ref", "could not find remote ref")):
                    raise
                return ""
        return self._commit(git, ref)

    def pin_base(self, number, branch, pull=None, deadline=None, base_sha=None):
        pull = pull or {}
        with self._repo(number, branch, deadline) as (git, _, default, sha, remote, remote_url):
            if base_sha is not None:
                if not re.fullmatch("[a-f0-9]{40}", base_sha) or not self._fetch_commit(git, remote_url, base_sha):
                    raise ValueError("Eval base commit is not reachable.")
                return base_sha, {}
            base = pull.get("base") or {}
            ref = base.get("ref") or default
            if ref != default:
                git("fetch", "--no-tags", remote_url, "refs/heads/" + ref, allow=1)
            merged = bool(pull.get("merged") or pull.get("merged_at") or pull.get("state") == "merged")
            base_sha, held, diff_ref = "", {}, ""
            if merged:
                merge_sha = pull.get("merge_commit_sha") or ""
                if merge_sha:
                    self._fetch_commit(git, remote_url, merge_sha)
                    base_sha, diff_ref = self._commit(git, merge_sha + "^1"), merge_sha
                else:
                    head_sha = (pull.get("head") or {}).get("sha") or ""
                    if head_sha and self._fetch_commit(git, remote_url, head_sha):
                        diff_ref = head_sha
                    base_sha = base.get("sha") or ""
                    if not re.fullmatch("[a-f0-9]{40}", base_sha):
                        if not diff_ref:
                            raise ValueError("Eval base commit is not reachable.")
                        for row in git("rev-list", "--first-parent", "--parents", sha).decode().splitlines():
                            parents = row.split()
                            if len(parents) > 2 and diff_ref in parents[1:]:
                                base_sha = parents[1]
                                break
            else:
                base_sha = base.get("sha") or sha
            if base_sha and diff_ref:
                changed = git("diff", "--name-only", "--no-renames", "--diff-filter=ACMR", base_sha, diff_ref)
                for path in changed.decode().splitlines():
                    if _HELD.search(path):
                        data = git("cat-file", "blob", diff_ref + ":" + path)
                        held[_path(path)] = base64.b64encode(data).decode("ascii")
            if not re.fullmatch("[a-f0-9]{40}", base_sha) or not self._fetch_commit(git, remote_url, base_sha):
                raise ValueError("Eval base commit is not reachable.")
            return base_sha, held

    def prepare(self, number, branch, head, conflict=False, deadline=None, pinned_base=None, exclude=None):
        with self._repo(number, branch, deadline) as (git, _, default, sha, remote, remote_url):
            if remote != head or (conflict and not head):
                raise ValueError("Unexpected branch head.")
            if pinned_base and (not re.fullmatch("[a-f0-9]{40}", pinned_base) or not self._fetch_commit(git, remote_url, pinned_base)):
                raise ValueError("Pinned base commit is not reachable.")
            meta = {"branch": branch, "head": head, "base": pinned_base or head or sha, "default": default,
                    "default_sha": sha, "conflict": conflict, "date": int(time.time()), **({"pinned_base": pinned_base} if pinned_base else {})}
            _validate_meta(meta, branch, default, sha)
            _, merged, _, meta["conflict_files"] = _snapshot(git, meta)
            excluded = {_path(path) for path in exclude} if exclude else set()
            if excluded:
                merged = {path: entry for path, entry in merged.items() if path not in excluded}
            extra = None
            if head:
                merge_base = git("merge-base", meta["default_sha"], head).decode().strip()
                if not re.fullmatch("[a-f0-9]{40}", merge_base):
                    raise ValueError("Missing merge base.")
                prior_paths, prior_added, prior_deleted = [], 0, 0
                numstat = git("diff", "--numstat", "-z", "--no-renames", merge_base, head)
                for row in numstat.split(b"\0"):
                    if not row:
                        continue
                    added, deleted, raw_path = row.split(b"\t", 2)
                    prior_paths.append(_path(raw_path.decode()))
                    if added.isdigit():
                        prior_added += int(added)
                    if deleted.isdigit():
                        prior_deleted += int(deleted)
                baseline_ref = meta["default_sha"] if conflict else merge_base
                baseline = {
                    path: encoded
                    for path, encoded in _contents(git, _tree(git, baseline_ref)).items()
                    if path not in excluded
                }
                prior_paths = sorted(set(prior_paths))
                prior_impact = _prior_impact(prior_paths, prior_added, prior_deleted)
                extra = {
                    "merge_base": merge_base,
                    "baseline_ref": baseline_ref,
                    "prior_paths": prior_paths,
                    "prior_added": prior_added,
                    "prior_deleted": prior_deleted,
                    "prior_impact": prior_impact,
                    "baseline": baseline,
                }
                meta.update({key: extra[key] for key in (
                    "merge_base", "baseline_ref", "prior_paths", "prior_added", "prior_deleted", "prior_impact")})
            return _archive(git, merged, extra), meta

    def publish(self, number, branch, meta, files, title, body, auto_ci, deadline=None):
        host = self.host
        deadline = deadline if deadline is not None else meta.get("deadline") or time.time() + 2
        with self._repo(number, branch, deadline) as (git, directory, default, sha, remote, remote_url):
            head, base = _validate_meta(meta, branch, default, sha)
            tree, changed, destination_changed = _apply(git, directory, meta, files)
            if meta.get("repair_ci") and any(_ci(p) or re.search(r"(?i)(^|[/_.-])(tests?|specs?|__tests__)([/_.-]|$)|Test\.[^.]+$", p) for p in destination_changed):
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
                # Keep CI held on subsequent revisions of a PR that still edits CI config.
                pr_files = git("diff", "--name-only", "--no-renames", git("merge-base", base, sha).decode().strip() if not meta["conflict"] else sha, tree).decode().splitlines()
                if not auto_ci or any(_ci(p) for p in pr_files) or any(map(_ci, destination_changed)):
                    message += "\n\n[skip ci]"
                # A resumed run rebuilds exactly the same object after a lost push response.
                commit = git("commit-tree", tree, *parents, data=(message + "\n").encode(), date=meta["date"]).decode().strip()
            if remote not in (head, commit):
                raise ValueError("Branch moved before publication.")
            pull = host.find_pull(branch)
            if pull and (not host.owned_pull(pull) or pull["state"] != "open" or pull["base"]["ref"] != default or pull["head"]["sha"] != remote):
                raise ValueError("Unexpected pull request.")
            if head and not pull:
                raise ValueError("Missing bot pull request.")
            if remote != commit:
                ref = "refs/heads/" + branch
                git("push", f"--force-with-lease={ref}:{head}", remote_url, f"{commit}:{ref}")
            if pull:
                pr = None
                for attempt in range(5):
                    remaining = deadline - time.time()
                    if remaining <= 0:
                        break
                    current = host.pull(pull["number"], timeout=min(10, remaining))
                    if (not host.owned_pull(current) or current["number"] != pull["number"] or current["state"] != "open" or current["head"]["ref"] != branch or current["base"]["ref"] != default or current["head"]["sha"] not in (commit, remote)):
                        raise ValueError("Unexpected published pull request.")
                    if current["head"]["sha"] == commit:
                        pr = current
                        break
                    if attempt < 4:
                        time.sleep(min(0.2, max(0, deadline - time.time())))
                if pr is None:
                    raise PublicationUnconfirmed(commit, pull["number"])
            else:
                pr = host.create_pull(branch, default, title, body)
            if not host.owned_pull(pr) or pr["head"]["ref"] != branch or pr["head"]["sha"] != commit:
                raise ValueError("Unexpected published pull request.")
            if pull and callable(getattr(host, "update_pull", None)):
                host.update_pull(pull["number"], body)
            return pr
