"""Regression checks for the deduplicated frontend app module."""
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
APP_JS = ROOT / "web/static/app.js"


def test_app_js_drops_dead_theme_and_animation_leftovers():
    text = APP_JS.read_text(encoding="utf-8")
    for dead in ("ttf.mode.v1", "ttf.sidebar.w", "ttf.sidebar.hidden", "reducedMotion", "animateEl"):
        assert dead not in text


def test_app_js_keeps_shared_dedup_helpers():
    text = APP_JS.read_text(encoding="utf-8")
    for helper in ("showInbox", "hideDiscardBar", "setFieldError", "readWorkflowStep",
                   "TICKET_ACTION_SPECS", "syncComposerDraft"):
        assert helper in text


def test_app_js_line_budget_is_reduced_by_at_least_135():
    lines = len(APP_JS.read_bytes().splitlines())
    assert lines <= 3124 - 135
    assert lines <= 2989
