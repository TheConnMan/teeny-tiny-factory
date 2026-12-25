"""Count physical production lines. Only tests, tooling and assets are exempt."""
from collections import Counter
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
LIMIT = 10_000


def count(root=ROOT):
    totals = Counter()
    paths = subprocess.check_output(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard", "-z"], cwd=root
    ).decode().split("\0")
    for path in filter(None, paths):
        file = root / path
        if not file.is_file() or path.startswith(("tests/", ".github/")):
            continue
        if path in {"deploy/check-size.py", "deploy/check-boundaries.py", "deploy/agent/Dockerfile.self-test", "requirements.txt"}:
            continue
        if path in {"docs/architecture.svg", "docs/workflow.gif"}:
            continue
        if file.suffix in {".woff2", ".txt", ".md"} or file.name == ".gitignore":
            continue
        group = "frontend" if "/static/" in path else "deploy" if path.startswith("deploy/") else "backend"
        totals[group] += len(file.read_bytes().splitlines())
    return totals


if __name__ == "__main__":
    totals = count()
    for name, lines in sorted(totals.items()):
        print(f"{name:12} {lines:6,}")
    print(f"Production   {totals.total():6,} / {LIMIT:,}")
    sys.exit(totals.total() > LIMIT)
