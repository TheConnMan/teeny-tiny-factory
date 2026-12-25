"""The composition root alone wires adapters to the application."""
import ast
from pathlib import Path

root = Path(__file__).resolve().parents[1] / "factory"
allowed = {
    "domain": {"datetime", "re", "yaml"},
    "engine": {"domain", "hashlib", "re", "time"},
}
adapters = {"github", "bitbucket", "jira", "linear", "slack"}
modules = {p.stem for p in root.glob("*.py")}
for file in root.glob("*.py"):
    if file.stem == "main":
        continue
    for node in ast.walk(ast.parse(file.read_text())):
        if isinstance(node, ast.Import):
            names = [item.name.split(".")[0] for item in node.names]
        elif isinstance(node, ast.ImportFrom):
            names = [(node.module or "factory").split(".")[0]]
        else:
            continue
        for name in names:
            if file.stem in allowed:
                forbidden = name not in allowed[file.stem]
            elif file.stem in adapters:
                forbidden = name in (modules | {"factory"}) - {"adapter", "domain"}
            else:
                forbidden = name in modules | {"factory"}
                if file.stem in adapters and name == "domain":
                    forbidden = False
            if forbidden:
                raise SystemExit(f"{file.name}:{node.lineno} cannot import {name}")
