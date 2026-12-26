"""Count physical production lines. Only tests, tooling and assets are exempt."""
from collections import Counter
from pathlib import Path
import fnmatch
import io
import os
import re
import subprocess
import sys
import tokenize

ROOT = Path(__file__).resolve().parents[1]
LIMIT = 10_000
LONG_LINE_LIMIT = 140
LONG_LINE_BASELINE = 344
SKIP_DIRS = {".git", "__pycache__", ".pytest_cache", ".mypy_cache", ".ruff_cache",
             "node_modules", ".venv"}
SKIP_NAMES = {".coverage", ".DS_Store"}
SKIP_SUFFIXES = {".pyc", ".pyo"}
EXEMPT = {"deploy/check-size.py", "deploy/check-boundaries.py",
          "deploy/agent/Dockerfile.self-test", "requirements.txt",
          "docs/architecture.svg", "docs/workflow.gif"}


def _gitignore_rules(root):
    file = root / ".gitignore"
    if not file.is_file():
        return []
    rules = []
    for raw in file.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        negated = line.startswith("!")
        if negated:
            line = line[1:]
        rules.append((negated, line))
    return rules


def _matches_rule(path, pattern, is_dir=False):
    dir_only = pattern.endswith("/")
    anchored = pattern.startswith("/")
    pattern = pattern.strip("/")
    if not pattern:
        return False
    parts = path.split("/")
    if "/" in pattern or anchored:
        limit = len(parts) + 1 if is_dir or not dir_only else len(parts)
        candidates = ["/".join(parts[:i]) for i in range(1, limit)]
        if pattern.startswith("**/"):
            pattern = pattern[3:]
        return any(fnmatch.fnmatchcase(candidate, pattern) for candidate in candidates)
    if dir_only and not is_dir:
        parts = parts[:-1]
    return any(fnmatch.fnmatchcase(part, pattern) for part in parts)


def _ignored(path, rules, is_dir=False):
    ignored = False
    for negated, pattern in rules:
        if _matches_rule(path, pattern, is_dir):
            ignored = not negated
    return ignored


def _walk_files(root, rules):
    paths = []
    has_negation = any(negated for negated, _ in rules)
    for base, dirs, files in os.walk(root):
        relative = Path(base).relative_to(root)
        prefix = "" if relative == Path(".") else relative.as_posix() + "/"
        keep = []
        for name in sorted(dirs):
            if name in SKIP_DIRS or name.endswith(".egg-info"):
                continue
            rel = prefix + name
            if not has_negation and _ignored(rel, rules, is_dir=True):
                continue
            keep.append(name)
        dirs[:] = keep
        for name in sorted(files):
            if name in SKIP_NAMES or Path(name).suffix in SKIP_SUFFIXES:
                continue
            rel = prefix + name
            if not _ignored(rel, rules):
                paths.append(rel)
    return sorted(paths)


def enumerate_files(root=ROOT):
    root = Path(root)
    if (root / ".git").exists():
        output = subprocess.check_output(
            ["git", "ls-files", "--cached", "--others", "--exclude-standard", "-z"], cwd=root
        ).decode()
        return sorted(filter(None, output.split("\0")))
    return _walk_files(root, _gitignore_rules(root))


def _production_files(root=ROOT):
    root = Path(root)
    files = []
    for path in enumerate_files(root):
        file = root / path
        if not file.is_file() or path.startswith(("tests/", ".github/")):
            continue
        if path in EXEMPT:
            continue
        if file.suffix in {".woff2", ".txt", ".md"} or file.name == ".gitignore":
            continue
        files.append((path, file))
    return files


def count(root=ROOT):
    totals = Counter()
    for path, file in _production_files(root):
        group = "frontend" if "/static/" in path else "deploy" if path.startswith("deploy/") else "backend"
        totals[group] += len(file.read_bytes().splitlines())
    return totals


def _python_semicolons(text):
    counts = Counter()
    try:
        for token in tokenize.generate_tokens(io.StringIO(text).readline):
            if token.type == tokenize.OP and token.string == ";":
                counts[token.start[0]] += 1
    except (tokenize.TokenError, IndentationError, SyntaxError):
        pass
    return counts


def _scan_python(text):
    lines = text.splitlines()
    hits = []
    for lineno, semicolons in _python_semicolons(text).items():
        length = len(lines[lineno - 1]) if 0 < lineno <= len(lines) else 0
        if semicolons >= 2 or (semicolons == 1 and length > 150):
            hits.append(lineno)
    return hits


def _is_ident(ch):
    return ch.isalnum() or ch in "_$"


def _js_semicolons(text):
    counts = Counter()
    i = 0
    line = 1
    n = len(text)
    for_depth = 0
    while i < n:
        ch = text[i]
        if ch == "\n":
            line += 1
            i += 1
            continue
        if ch == "/" and i + 1 < n and text[i + 1] == "/":
            i += 2
            while i < n and text[i] != "\n":
                i += 1
            continue
        if ch == "/" and i + 1 < n and text[i + 1] == "*":
            i += 2
            while i < n and not (text[i] == "*" and i + 1 < n and text[i + 1] == "/"):
                if text[i] == "\n":
                    line += 1
                i += 1
            i += 2
            continue
        if ch in "'\"":
            quote = ch
            i += 1
            while i < n:
                if text[i] == "\\":
                    if i + 1 < n and text[i + 1] == "\n":
                        line += 1
                    i += 2
                    continue
                if text[i] == quote:
                    i += 1
                    break
                if text[i] == "\n":
                    line += 1
                i += 1
            continue
        if ch == "`":
            i += 1
            while i < n:
                if text[i] == "\\":
                    if i + 1 < n and text[i + 1] == "\n":
                        line += 1
                    i += 2
                    continue
                if text[i] == "`":
                    i += 1
                    break
                if text[i] == "\n":
                    line += 1
                i += 1
            continue
        if ch.isalpha() or ch in "_$":
            start = i
            i += 1
            while i < n and _is_ident(text[i]):
                i += 1
            if text[start:i] == "for" and for_depth == 0:
                j = i
                while j < n and text[j] in " \t\r\n":
                    j += 1
                if text.startswith("await", j) and (j + 5 >= n or not _is_ident(text[j + 5])):
                    j += 5
                    while j < n and text[j] in " \t\r\n":
                        j += 1
                if j < n and text[j] == "(":
                    line += text.count("\n", i, j)
                    i = j + 1
                    for_depth = 1
            continue
        if ch == "(" and for_depth:
            for_depth += 1
        elif ch == ")" and for_depth:
            for_depth -= 1
        elif ch == ";" and not for_depth:
            counts[line] += 1
        i += 1
    return counts


def _scan_js(text):
    lines = text.splitlines()
    hits = []
    for lineno, semicolons in _js_semicolons(text).items():
        length = len(lines[lineno - 1]) if 0 < lineno <= len(lines) else 0
        if semicolons >= 2 and length >= 250:
            hits.append(lineno)
    return hits


def _css_blocks(text):
    blocks = Counter()
    i = 0
    line = 1
    n = len(text)
    prelude = ""
    skip_depth = 0
    while i < n:
        ch = text[i]
        if ch == "\n":
            line += 1
            prelude += " "
            i += 1
            continue
        if ch == "/" and i + 1 < n and text[i + 1] == "*":
            i += 2
            while i < n and not (text[i] == "*" and i + 1 < n and text[i + 1] == "/"):
                if text[i] == "\n":
                    line += 1
                i += 1
            i += 2
            continue
        if ch in "'\"":
            quote = ch
            i += 1
            while i < n:
                if text[i] == "\\":
                    if i + 1 < n and text[i + 1] == "\n":
                        line += 1
                    i += 2
                    continue
                if text[i] == quote:
                    i += 1
                    break
                if text[i] == "\n":
                    line += 1
                i += 1
            continue
        if ch in "uU" and text[i:i + 4].lower() == "url(" and (
            i == 0 or not (text[i - 1].isalnum() or text[i - 1] in "_-")
        ):
            i += 4
            depth = 1
            while i < n and depth:
                if text[i] == "\\":
                    i += 2
                    continue
                if text[i] in "'\"":
                    quote = text[i]
                    i += 1
                    while i < n:
                        if text[i] == "\\":
                            i += 2
                            continue
                        if text[i] == "\n":
                            line += 1
                        if text[i] == quote:
                            i += 1
                            break
                        i += 1
                    continue
                if text[i] == "\n":
                    line += 1
                elif text[i] == "(":
                    depth += 1
                elif text[i] == ")":
                    depth -= 1
                i += 1
            continue
        if skip_depth:
            if ch == "{":
                skip_depth += 1
            elif ch == "}":
                skip_depth -= 1
            i += 1
            continue
        if ch == "{":
            if re.match(r"@(?:-[a-z]+-)?keyframes\b", prelude.strip(), re.I):
                skip_depth = 1
            else:
                blocks[line] += 1
            prelude = ""
        elif ch == "}":
            prelude = ""
        elif ch == ";":
            prelude = ""
        else:
            prelude += ch
        i += 1
    return blocks


def _scan_css(text):
    lines = text.splitlines()
    hits = []
    for lineno, blocks in _css_blocks(text).items():
        length = len(lines[lineno - 1]) if 0 < lineno <= len(lines) else 0
        if blocks >= 2 and (blocks > 3 or length > 354):
            hits.append(lineno)
    return hits


def long_line_violations(root=ROOT):
    violations = []
    for path, file in _production_files(root):
        if file.suffix not in {".py", ".js", ".css"}:
            continue
        for lineno, line in enumerate(file.read_text(encoding="utf-8").splitlines(), 1):
            if len(line) > LONG_LINE_LIMIT:
                violations.append(f"{path}:{lineno}")
    return violations


def line_packing_violations(root=ROOT):
    scanners = {".py": _scan_python, ".js": _scan_js, ".css": _scan_css}
    violations = []
    for path, file in _production_files(root):
        scanner = scanners.get(file.suffix)
        if not scanner:
            continue
        for lineno in scanner(file.read_text(encoding="utf-8")):
            violations.append(f"{path}:{lineno}")
    return violations


if __name__ == "__main__":
    totals = count()
    for name, lines in sorted(totals.items()):
        print(f"{name:12} {lines:6,}")
    print(f"Production   {totals.total():6,} / {LIMIT:,}")
    violations = line_packing_violations()
    for violation in violations:
        print(violation)
    long_lines = long_line_violations()
    if len(long_lines) > LONG_LINE_BASELINE:
        for violation in long_lines:
            print(violation)
    sys.exit(totals.total() > LIMIT or bool(violations) or len(long_lines) > LONG_LINE_BASELINE)
