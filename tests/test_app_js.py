"""Regression checks for the split frontend modules."""
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
STATIC = ROOT / "web/static"


def js_files():
    return sorted(STATIC.glob("*.js"))


def run_node(source):
    result = subprocess.run(
        ["node", "--input-type=module", "-e", source],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )
    assert result.returncode == 0, result.stderr


def test_app_js_is_split_into_native_es_modules():
    run_node("""
    import { pathToFileURL } from 'node:url';
    const root = pathToFileURL(process.cwd() + '/');
    const expected = {
      state: ['init', 'h', 'extLink', 'repoLink', 'baseBranch', 'hideDiscardBar'],
      inbox: ['renderInbox', 'ticketRef', 'trackerName'],
      detail: ['applyWorkOpen', 'selectThreadTab', 'sendAnswer'],
      admin: ['loadSettings', 'renderAdmin', 'clearSettingsErrors', 'setAdminDirty'],
    };
    for (const [name, keys] of Object.entries(expected)) {
      const mod = await import(new URL(`web/static/${name}.js`, root));
      for (const key of keys) {
        if (typeof mod[key] !== 'function') throw new Error(`${name}.${key} is not exported`);
      }
    }
    """)


def test_static_js_modules_pass_node_syntax_check():
    for path in js_files():
        result = subprocess.run(
            ["node", "--input-type=module", "--check"],
            input=path.read_bytes(),
            capture_output=True,
        )
        assert result.returncode == 0, f"{path.name}: {result.stderr.decode()}"


def test_app_js_core_helpers_handle_inputs():
    run_node("""
    import { pathToFileURL } from 'node:url';
    const mod = await import(new URL('web/static/state.js', pathToFileURL(process.cwd() + '/')));
    const checks = [
      [mod.placeName('https://github.com/org/repo'), 'GitHub'],
      [mod.placeName('https://bitbucket.org/org/repo'), 'Bitbucket'],
      [mod.safeUrl('javascript:alert(1)'), null],
      [mod.cycleIndex(3, 2, 'ArrowDown'), 0],
      [mod.sameText('  a   b ', 'a b'), true],
      [mod.stripAnsi('\\x1b[31mred\\x1b[0m'), 'red'],
      [mod.baseBranch(), 'main'],
    ];
    for (const [actual, expected] of checks) {
      if (actual !== expected) throw new Error(`${String(actual)} !== ${String(expected)}`);
    }
    """)


def test_app_js_shell_and_admin_helpers_update_dom():
    run_node("""
    import { pathToFileURL } from 'node:url';
    const root = pathToFileURL(process.cwd() + '/');
    const bar = { hidden: false };
    globalThis.document = { querySelector: (sel) => sel === '.discard-bar' ? bar : null };
    const state = await import(new URL('web/static/state.js', root));
    state.S.discardTarget = { ticket: 7 };
    state.hideDiscardBar();
    if (!bar.hidden || state.S.discardTarget !== null) throw new Error('hideDiscardBar failed');
    const admin = await import(new URL('web/static/admin.js', root));
    const err = { hidden: false, textContent: 'bad' };
    const field = {
      name: 'repo',
      dataset: {},
      classList: { contains: () => false },
      removeAttribute: (name) => { field.removed = name; },
    };
    const form = {
      querySelectorAll: () => [field],
      querySelector: (sel) => sel === '[data-err="repo"]' ? err : null,
    };
    admin.clearSettingsErrors(form);
    if (!err.hidden || err.textContent !== '' || field.removed !== 'aria-invalid') {
      throw new Error('clearSettingsErrors failed');
    }
    """)
