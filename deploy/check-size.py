"""Count physical production lines, including comments and whitespace."""
import re
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LIMIT = 10_000
TEST_ITEM = re.compile(
    r"^( *)#\[cfg\(test\)\]\n"
    r"(?:\1[^\n]+;\n?|\1(?:mod (?:tests|durability)|pub fn tokens\b[^\n]*) \{\n.*?^\1\}\n?)",
    re.M | re.S,
)
TEST_FILES = {
    "core/src/fakes.rs", "core/src/engine/tests.rs", "core/src/store/tests.rs",
    "factory/src/tests.rs", "factory/src/restart_tests.rs", "factory/src/talk_tests.rs",
    "github/src/tests.rs", "github/src/reconstruction.rs",
    "core/src/engine/tests/reconstruction.rs", "factory/src/restart_tests/reconstruction.rs",
}


def count():
    totals = Counter()
    for path in (ROOT / "crates").rglob("*"):
        rel = path.relative_to(ROOT / "crates")
        if rel.as_posix() in TEST_FILES or rel.parts[1:2] in (("examples",), ("tests",), ("benches",)):
            continue
        if path.suffix not in {".rs", ".js", ".css", ".html", ".ts", ".sql", ".py", ".sh", ".mjs", ".tsx", ".jsx", ".vue", ".svelte"}:
            continue
        source = path.read_text()
        if path.suffix == ".rs":
            source = TEST_ITEM.sub("", source)
        totals["frontend" if "static" in rel.parts else rel.parts[0]] += len(source.splitlines())
    return totals


if __name__ == "__main__":
    totals = count()
    for name, lines in sorted(totals.items()):
        print(f"{name:12} {lines:6,}")
    print(f"Production   {totals.total():6,} / {LIMIT:,}")
    sys.exit(totals.total() > LIMIT)
