"""Keep integrations outside the engine and side effects outside domain rules."""
import re
import sys
import tomllib
from pathlib import Path

crates = Path(__file__).resolve().parents[1] / "crates"
errors = []
for manifest in crates.glob("*/Cargo.toml"):
    if manifest.parent.name == "factory":
        continue
    deps = tomllib.loads(manifest.read_text())["dependencies"]
    for name, spec in deps.items():
        if isinstance(spec, dict) and "path" in spec:
            errors.append(f"{manifest.parent.name} depends on {name} outside the composition root")

core = crates / "core/src"
for path in core.rglob("*.rs"):
    if path.name in {"tests.rs", "store.rs", "fakes.rs"} or "tests" in path.parts:
        continue
    forbidden = r"\b(?:rusqlite|axum|reqwest|tf_\w+)\b|\b(?:std|tokio)::(?:fs|io|process|net|env)\b"
    if path.stem in {"ports", "view", "workflow"}:
        forbidden += r"|\b(?:tokio|store|engine|fakes)\s*::"
    for number, line in enumerate(path.read_text().splitlines(), 1):
        if re.search(forbidden, line.split("//", 1)[0]):
            errors.append(f"{path.relative_to(core)}:{number} contains an adapter dependency")
if errors:
    sys.exit("\n".join(errors))
