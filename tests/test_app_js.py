"""Regression checks for the deduplicated split frontend modules."""
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
STATIC = ROOT / "web/static"


def js_files():
    return sorted(STATIC.glob("*.js"))


def combined_js():
    return "\n".join(path.read_text(encoding="utf-8") for path in js_files())


def test_app_js_is_split_into_native_es_modules():
    for name in ("state", "inbox", "detail", "admin"):
        assert (STATIC / f"{name}.js").is_file()
    app = (STATIC / "app.js").read_text(encoding="utf-8")
    assert len(app.splitlines()) <= 10
    for name in ("state", "inbox", "detail", "admin"):
        assert f"./{name}.js" in app


def test_static_js_modules_pass_node_syntax_check():
    for path in js_files():
        result = subprocess.run(
            ["node", "--input-type=module", "--check"],
            input=path.read_bytes(),
            capture_output=True,
        )
        assert result.returncode == 0, f"{path.name}: {result.stderr.decode()}"


def test_app_js_drops_dead_theme_and_animation_leftovers():
    text = combined_js()
    for dead in ("ttf.mode.v1", "ttf.sidebar.w", "ttf.sidebar.hidden", "reducedMotion", "animateEl"):
        assert dead not in text


def test_app_js_keeps_shared_dedup_helpers():
    text = combined_js()
    for helper in ("showInbox", "hideDiscardBar", "setFieldError", "readWorkflowStep",
                   "TICKET_ACTION_SPECS", "syncComposerDraft"):
        assert helper in text


def test_app_js_line_budget_is_at_most_3019():
    lines = sum(len(path.read_bytes().splitlines()) for path in js_files())
    assert lines <= 3019
