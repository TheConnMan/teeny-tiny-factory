import { $, $$, ADMIN_TABS, S, baseBranch, brandIcon, btn, cycleIndex, errorView, extLink, fetchJson,
  fmtCost, fmtTime, h, hideDiscardBar, icon, postAction, repoLink, setAlert, setIf, setSr, showToast, syncLive,
  syncTabSet, tabButton, tabPanel, updateChrome, updateDocTitle, updateNav } from './state.js';
import { renderInbox } from './inbox.js';
/* ---------- admin ---------- */

export async function loadSettings() {
  try {
    const { status, data } = await fetchJson('/api/settings');
    if (status === 401 || status === 304) return false;
    S.settings = data;
    return true;
  } catch { return false; }
}

const ADMIN_FIELDS = [
  { name: 'spend_limit_usd', label: 'Spending limit per ticket', prefix: '$', inputmode: 'decimal', hint: 'A run stops at this limit. It must be above zero.', num: true },
  { name: 'max_concurrent', label: 'Tickets at once', inputmode: 'numeric', hint: 'Other labelled tickets wait in the queue.', num: true },
  { name: 'check_timeout_s', label: 'Check timeout (seconds)', inputmode: 'numeric', hint: 'Setup and check commands stop after this many seconds (1-86400).', num: true },
  { name: 'step_timeout_s', label: 'Step timeout (seconds)', inputmode: 'numeric', hint: 'Each model step stops after this many seconds (1-86400).', num: true }
];
const ADMIN_SECS = [
  ['Repository', 'Where work starts and where results land.', [], true],
  ['Limits', 'Spending, concurrency and timeout caps.', ['spend_limit_usd', 'max_concurrent', 'check_timeout_s', 'step_timeout_s']]
];
const ADMIN_ICONS = { Connections: 'link', Repository: 'repo', Limits: 'cost', 'Pull requests': 'prOpen', People: 'users', Analytics: 'steps' };
const fieldInput = (attrs) => h('input.in', { type: 'text', autocomplete: 'off', spellcheck: 'false', ...attrs });
const fixedField = (label, value, attrs = {}, hint = '', cls = '') => h('div.field' + cls,
  h('span.col-label', { text: label }), h('div.fixed-value', { ...attrs, text: value }), hint && h('p.hint', { text: hint }));
const adminSecHead = (title, desc, extra) => h('div.form-sec-head',
  h('h2.sec-label', icon(ADMIN_ICONS[title], 15), h('span', { text: title })), desc && h('p', { text: desc }), extra);
const adminSection = (title, desc, body, cls = '', attrs = {}, extra = null) => h('section.form-sec' + (cls ? '.' + cls : ''), attrs, adminSecHead(title, desc, extra), body);
export let labelPickerApi = null;
let defaultModelDraft = false;

function buildLabelPicker() {
  const box = h('div.label-options', { role: 'group', 'aria-label': 'Labels that start work' });
  const search = h('input.in.has-prefix.label-picker-search', {
    type: 'search', placeholder: 'Search labels', 'aria-label': 'Search labels', autocomplete: 'off', spellcheck: 'false' });
  const empty = h('p.label-picker-empty', { role: 'status', hidden: true });
  const value = h('span.label-picker-value', { text: 'Loading labels…' });
  const more = h('span.label-picker-more', { hidden: true });
  const toggle = h('button.in.label-picker-toggle', {
    type: 'button', 'aria-haspopup': 'true', 'aria-expanded': 'false', 'aria-controls': 'label-picker-panel' },
    h('span.sr-only', { text: 'Labels that start work' }), value, more, icon('chevronRight', 12));
  const panel = h('div.label-picker-panel', { id: 'label-picker-panel', hidden: true }, h('div.input-wrap', h('span.prefix', icon('search', 13)), search), box, empty);
  const picker = h('div.label-picker', { 'data-label-picker': '', 'data-state': 'loading' }, toggle, panel);
  const options = () => $$('.label-option:not([hidden]) input[name="labels"]', box);
  const sync = () => {
    const state = picker.dataset.state || 'loading', query = search.value.trim().toLowerCase();
    const rows = $$('.label-option', box);
    let visible = 0;
    for (const row of rows) {
      const match = !query || $('input', row).value.toLowerCase().includes(query);
      row.hidden = !match;
      if (match) visible++;
    }
    const noMatch = state === 'ready' && rows.length > 0 && !visible;
    empty.hidden = !(noMatch || state === 'empty' || state === 'error');
    empty.textContent = state === 'error' ? 'Labels unavailable. Reload to retry.' : state === 'empty' ? 'No labels available.' : noMatch ? 'No labels match your search.' : '';
    const selected = state === 'ready' ? $$('input[name="labels"]:checked', box).map((el) => el.value) : [];
    value.textContent = state === 'loading' ? 'Loading labels…' : state === 'empty' ? 'No labels available' : state === 'error' ? 'Labels unavailable'
      : !selected.length ? 'Select labels' : selected.slice(0, 2).join(', ');
    more.hidden = state !== 'ready' || selected.length <= 2;
    more.textContent = more.hidden ? '' : `+${selected.length - 2}`;
    toggle.setAttribute('aria-expanded', String(!panel.hidden));
  };
  const setOpen = (on, restoreFocus = true) => {
    if (on === !panel.hidden) return;
    panel.hidden = !on;
    search.value = '';
    sync();
    if (on) search.focus();
    else if (restoreFocus) toggle.focus();
  };
  const close = (restoreFocus = true) => setOpen(false, restoreFocus);
  const refresh = async () => {
    delete box.dataset.source;
    picker.dataset.state = 'loading';
    box.replaceChildren();
    close(false);
    sync();
    try {
      const { data } = await fetchJson('/api/labels');
      if (!data?.labels) throw Error();
      box.dataset.source = data.source;
      box.replaceChildren(...data.labels.map(name => h('label.wf-check.label-option',
        h('input', { type: 'checkbox', name: 'labels', value: name, checked: data.selected.includes(name), 'data-saved': String(data.selected.includes(name)) }), h('span', { text: name }))));
      picker.dataset.state = data.labels.length ? 'ready' : 'empty';
    } catch { picker.dataset.state = 'error'; }
    sync();
  };
  toggle.onclick = () => toggle.getAttribute('aria-expanded') === 'true' ? close(false) : setOpen(true);
  search.addEventListener('input', sync);
  picker.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && toggle.getAttribute('aria-expanded') === 'true') {
      e.preventDefault();
      e.stopPropagation();
      close();
      return;
    }
    if (e.key === 'Enter' && e.target === search) { e.preventDefault(); e.stopPropagation(); return; }
    if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(e.key)) return;
    if (e.target !== search && !e.target?.matches?.('input[name="labels"]')) return;
    const list = options();
    if (!list.length) return;
    if (e.target === search) {
      e.preventDefault();
      return list[e.key === 'ArrowUp' || e.key === 'End' ? list.length - 1 : 0].focus();
    }
    const index = list.indexOf(e.target);
    if (index < 0) return;
    e.preventDefault();
    list[cycleIndex(list.length, index, e.key)]?.focus();
  });
  box.addEventListener('change', (e) => { if (e.target.matches('input[name="labels"]')) sync(); });
  labelPickerApi = { close, refresh, reload: refresh };
  return picker;
}
const refreshStartLabels = () => labelPickerApi?.reload?.();

function adminField(f, value) {
  const id = 'f-' + f.name;
  return h('div.field', { class: f.wide ? 'wide' : null }, h('label', { for: id, text: f.label }),
    h('div.input-wrap', f.prefix && h('span.prefix', { text: f.prefix }),
      fieldInput({
        class: f.prefix ? 'has-prefix' : null, id, name: f.name,
        value: value == null ? '' : String(value), inputmode: f.inputmode || null,
        'aria-describedby': `${f.hint ? id + '-hint ' : ''}err-${f.name}`
      })), f.hint && h('p.hint', { id: id + '-hint', text: f.hint }),
    h('p.field-error', { id: 'err-' + f.name, 'data-err': f.name, hidden: true }));
}

export const personRow = (p, i) => h('div.person',
  fieldInput({
    value: p.github || '', placeholder: 'github-login', 'data-person': 'github',
    'aria-label': `GitHub login for person ${i + 1}`, 'aria-describedby': 'err-people'
  }),
  h('input', { type: 'hidden', value: p.chat || '', 'data-person': 'chat' }),
  btn('button.icon-btn.danger', { 'data-remove-person': '', 'aria-label': `Remove person ${i + 1}` }, icon('x')));

const WF_MAX = 8;
const readWorkflowStep = (src = {}) => {
  const dom = src?.nodeType === 1, get = (key) => $('[data-wf="' + key + '"]', src);
  const text = (key) => (dom ? get(key)?.value ?? '' : src[key] ?? '').trim();
  return {
    name: dom ? text('name') : String(src.name ?? src.key ?? '').trim(),
    do: dom ? text('do') : String(src.do ?? '').trim(),
    read_only: dom ? !!get('read_only')?.checked : src.read_only === true,
    model: dom ? text('model') : typeof src.model === 'string' ? src.model.trim() : ''
  };
};
const readWorkflowSteps = (set) => (Array.isArray(set.workflow_steps) ? set.workflow_steps : [])
  .filter((s) => s && typeof s === 'object').map(readWorkflowStep);

function wfRow(st, i, total) {
  const n = i + 1;
  return h('li.wf-row', { 'data-wf-row': '' }, h('div.wf-row-head',
      h('span.wf-step-num', { text: n + '.' }),
      fieldInput({ class: 'wf-name', value: st.name, placeholder: 'Step name', 'data-wf': 'name',
        'aria-label': `Step ${n} name`, spellcheck: null }),
      h('div.wf-row-tools',
        btn('button.icon-btn', { 'data-wf-up': '', 'aria-label': `Move step ${n} up`, disabled: i === 0 }, icon('arrowUp', 14)),
        btn('button.icon-btn.is-down', { 'data-wf-down': '', 'aria-label': `Move step ${n} down`, disabled: i === total - 1 }, icon('arrowUp', 14)),
        btn('button.icon-btn.danger', { 'data-wf-del': '', 'aria-label': `Delete step ${n}`, disabled: total <= 1 }, icon('x', 14)))),
    h('label.wf-field', h('span', { text: 'Instructions' }),
      h('textarea.in.wf-do', { rows: '8', 'data-wf': 'do', 'aria-label': `Step ${n} instructions`,
        placeholder: 'What this step should do', text: st.do })),
    h('div.wf-row-meta',
      h('label.wf-check', h('input', { type: 'checkbox', 'data-wf': 'read_only', checked: st.read_only }),
        h('span', { text: 'Read only' })),
      h('label.wf-model-label', h('span', { text: 'Model (optional)' }),
        fieldInput({ class: 'wf-model', value: st.model, placeholder: 'Default model', 'data-wf': 'model',
          'aria-label': `Step ${n} model (optional)` }))));
}

function buildWorkflowSection(set) {
  const steps = readWorkflowSteps(set);
  const wfText = typeof set.workflow === 'string' ? set.workflow : '', wfErr = typeof set.workflow_error === 'string' ? set.workflow_error.trim() : '';
  const repo = String(set.repo || S.data?.repo || '').replace(/^\/+|\/+$/g, ''), base = String(set.base_branch || baseBranch() || 'main').trim() || 'main';
  const checkRow = h('div.wf-check-row', h('span.wf-step-num', { 'data-wf-check-num': '', text: `${steps.length + 1}.` }),
    h('span.wf-step-name', { text: 'Check' }), h('span.wf-tag.wf-tag-factory', { text: 'run by the factory' }));
  const section = adminSection('Workflow', '', [
    h('p.hint.wf-help', { text: 'New runs use these steps as saved. Setup, Check and timeout stay in tiny-factory.yaml.' }),
    wfErr && h('p.wf-error', { role: 'alert', text: wfErr })], 'wf-sec', {},
    repo && extLink(`https://github.com/${repo}/edit/${base}/tiny-factory.yaml`, 'a.btn.sm.wf-edit-btn', icon('external', 14), h('span', { text: 'Edit on GitHub' })));
  const list = h('ol.wf-steps', { 'aria-label': 'Workflow steps' });
  const addBtn = btn('button.btn.sm', { 'data-wf-add': '' }, icon('plus', 14), h('span', { text: 'Add step' }));
  const resetBtn = btn('button.btn.sm', { 'data-wf-reset': '' }, h('span', { text: 'Reset to repository steps' }));
  const resetNote = h('div.wf-reset-note', { role: 'status', hidden: true },
    h('span', { text: 'Repository steps will be restored when you save.' }), btn('button.btn.sm', { 'data-wf-cancel-reset': '' }, h('span', { text: 'Keep editing' })));
  const editor = h('div.wf-editor', { 'data-wf-editor': '' });
  const rows = () => $$('[data-wf-row]', list);
  const sync = () => {
    const all = rows();
    all.forEach((row, i) => {
      const n = i + 1;
      for (const field of $$('[data-wf][aria-label]', row)) field.ariaLabel = field.ariaLabel.replace(/^Step [0-9]+/, 'Step ' + n);
      $('.wf-step-num', row).textContent = n + '.';
      for (const [key, label] of [['up', 'Move step % up'], ['down', 'Move step % down'], ['del', 'Delete step %']]) {
        const b = $(`[data-wf-${key}]`, row);
        if (!b) continue;
        b.setAttribute('aria-label', label.replace('%', n));
        b.disabled = key === 'up' ? i === 0 : key === 'down' ? i === all.length - 1 : all.length <= 1;
      }
    });
    addBtn.disabled = all.length >= WF_MAX;
    resetBtn.hidden = !set.workflow_custom;
    const count = $('[data-wf-count]', editor);
    if (count) count.textContent = `${all.length} of ${WF_MAX}`;
    $('[data-wf-check-num]', section).textContent = `${all.length + 1}.`;
  };
  const changed = () => { sync(); setAdminDirty(true); };
  list.replaceChildren(...steps.map((st, i) => wfRow(st, i, steps.length)));
  list.addEventListener('click', (e) => {
    const b = e.target.closest('button'), row = b?.closest('[data-wf-row]');
    if (!row) return;
    let focus = null;
    if (b.hasAttribute('data-wf-del')) {
      if (rows().length <= 1) return;
      const next = row.nextElementSibling || row.previousElementSibling;
      row.remove();
      focus = next || rows()[0];
    } else if (b.hasAttribute('data-wf-up') && row.previousElementSibling) list.insertBefore(row, row.previousElementSibling);
    else if (b.hasAttribute('data-wf-down') && row.nextElementSibling) list.insertBefore(row.nextElementSibling, row);
    else return;
    changed();
    if (focus) $('[data-wf="name"]', focus)?.focus();
  });
  addBtn.onclick = () => {
    const all = rows();
    if (all.length >= WF_MAX) return;
    const row = wfRow(readWorkflowStep(), all.length, all.length + 1);
    list.append(row);
    changed();
    $('[data-wf="name"]', row)?.focus();
  };
  const setReset = (on) => {
    if (on) editor.dataset.wfReset = 'true'; else delete editor.dataset.wfReset;
    list.hidden = on; addBtn.hidden = on; resetNote.hidden = !on;
    resetBtn.hidden = on || !set.workflow_custom;
    if (on) setAdminDirty(true); else changed();
  };
  resetBtn.onclick = () => {
    if (!confirm('Reset workflow steps to the repository version? Save changes to apply.')) return;
    setReset(true);
  };
  $('[data-wf-cancel-reset]', resetNote).onclick = () => setReset(false);
  editor.append(h('div.wf-steps-head', h('h3.wf-subtitle', { text: 'Steps' }), h('span.hint', { 'data-wf-count': '' })),
    list, checkRow, resetNote, h('div.wf-editor-actions', addBtn, resetBtn));
  section.append(editor, wfText && h('details.wf-raw', h('summary', { text: 'tiny-factory.yaml' }),
      h('div.code-box', h('pre', { text: wfText }))));
  sync();
  return section;
}

function providerSetup() {
  const repo = S.settings.repo;
  const manifest = JSON.stringify({ display_information: { name: 'Tiny Factory' },
    features: { bot_user: { display_name: 'Factory', always_online: true } },
    oauth_config: { scopes: { bot: ['chat:write', 'channels:read', 'groups:read', 'app_mentions:read',
      'channels:history', 'groups:history'] } },
    settings: { socket_mode_enabled: true, event_subscriptions: {
      bot_events: ['app_mention', 'message.channels', 'message.groups'] } }
  }, null, 2);
  const github = 'https://github.com/settings/apps/new?' + new URLSearchParams({
    name: 'Tiny Factory ' + repo.split('/').pop(), url: location.origin, webhook_active: 'false',
    contents: 'write', issues: 'write', pull_requests: 'write', actions: 'write', checks: 'read'
  });
  const root = h('section.form-sec.providers', adminSecHead('Connections', 'Changes here save separately.'));
  const rows = h('div', 'Loading connections…');
  const notice = h('p.hint', { role: 'status' });
  root.append(rows, notice);
  const button = (title, run, primary = false, attrs = {}) =>
    Object.assign(btn('button.btn.sm' + (primary ? '.primary' : ''), attrs, title), { onclick: run });
  const link = (title, url) => extLink(url, 'a.btn.sm', title, icon('external'));
  const copy = (title, value) => button(title, async () => {
    try { await navigator.clipboard.writeText(value); showToast('Copied.'); }
    catch { window.prompt('Copy this value', value); }
  });
  const actionBar = (...kids) => h('div.provider-actions', ...kids);
  const formShell = (...kids) => Object.assign(h('form.provider-form.field', ...kids), { onsubmit: (e) => e.preventDefault(), hidden: true });
  const toggleButton = (label, run) => button(label, run, false, { 'aria-expanded': 'false' });
  const providerField = (label, input) => h('label', label, input);
  const providerTag = (tag) => h('span.provider-tag' + (tag === 'Required' ? '.is-required' : ''), { text: tag });
  const providerHead = (label, brand, tag) => h('strong.provider-name', brandIcon(brand), h('span', { text: label }), tag && providerTag(tag));
  const defaultModelInput = fieldInput({ id: 'f-default_model', name: 'default_model', form: 'settings-form',
    value: S.settings.default_model ?? '', placeholder: 'provider/model', 'aria-describedby': 'f-default_model-hint' });
  defaultModelInput.addEventListener('input', () => {
    if (!S.adminDirty) defaultModelDraft = true;
    setAdminDirty(true);
  });
  const defaultModel = h('div.field.provider-default', h('label', { for: 'f-default_model', text: 'Default model' }),
    h('div.input-wrap', defaultModelInput), h('p.hint', { id: 'f-default_model-hint', text: 'Used for steps that leave their model blank.' }));
  const providerCard = (kind, head, middle, status, toggle, kids = []) => {
    const row = h('div.provider-row', head, middle, status, toggle);
    return { row, card: h('div.provider-card', { 'data-provider-row': kind }, row, ...kids) };
  };
  const specs = {
    github: ['Code · GitHub', [
      h('p', 'Create a private GitHub App (webhooks off) installed on ' + repo + ' only. Enter its App ID and .pem key; leave the key blank to reuse a saved one.'),
      actionBar(link('Create GitHub App', github), link('Manage apps', 'https://github.com/settings/apps'), copy('Copy repo', repo))
    ], [['app_id', 'App ID', '123456'], ['pem', 'Private key (.pem)', '', true]]],
    bitbucket: ['Code · Bitbucket', [
      h('p', 'Use a service account email and API token with account read, repository write and pull request write access to ' + repo + '.')
    ], [['username', 'Account email', 'bot@example.com'], ['token', 'API token', 'ATBB…', true]]],
    linear: ['Tickets · Linear', [
      h('p', 'Create a personal API key with read and comment access. Team key is the prefix in ENG-123. Add members as member_id=github_login, one per line.'),
      actionBar(link('Create API key', 'https://linear.app/settings/api'), link('Workspace members', 'https://linear.app/settings/members'))
    ], [['team', 'Team key', 'ENG'], ['users', 'Team members'], ['key', 'API key', 'lin_api_…', true]]],
    jira: ['Tickets · Jira', [
      h('p', 'Enter your Jira Cloud site URL, project key, service account email and API token. Add members as member_id=github_login, one per line.')
    ], [['base_url', 'Site URL', 'https://org.atlassian.net'], ['project', 'Project key', 'ENG'],
      ['email', 'Account email', 'bot@example.com'], ['users', 'Team members'], ['token', 'API token', 'ATATT…', true]]],
    slack: ['Chat · Slack', [
      h('p', 'Create a Slack app from this manifest, install it, invite the bot to your channel, and enter the tokens and channel ID. Add members as member_id=github_login, one per line.'),
      actionBar(copy('Copy manifest', manifest), link('Create Slack app', 'https://api.slack.com/apps?new_app=1&manifest_json=' + encodeURIComponent(manifest)),
        link('Manage Slack apps', 'https://api.slack.com/apps'), copy('Copy scope', 'connections:write'))
    ], [['channel', 'Channel ID', 'C…'], ['users', 'Members'], ['bot_token', 'Bot token', 'xoxb-…', true], ['app_token', 'App token', 'xapp-…', true]]],
    model: ['Model', [
      h('p', 'Use an OpenAI-compatible HTTPS Chat Completions endpoint for new runs. Leave the base URL free of credentials, query and fragment; leave the key blank to keep it for the same URL.')
    ], [['base_url', 'Base URL', 'https://api.openai.com/v1'], ['key', 'API key', 'sk-…', true]]]
  };
  const rowDefs = [
    ['tickets', 'Tickets', ['github', 'linear', 'jira'], 'Ticket source'],
    ['code', 'Code', ['github', 'bitbucket'], 'Code provider'], ['model', 'Model', ['model'], 'Model provider'],
    ['chat', 'Chat', ['slack'], 'Chat provider']
  ];
  const providerName = (name) => specs[name][0].split(' · ').pop();
  function render(data, picked = {}) {
    const stateOf = (name) => data[name] || { configured: false, mounted: false, fields: {} };
    async function submit(provider, action, fields, status) {
      if (provider === 'signin' && action === 'disable' && !confirm('Disable GitHub sign-in? Existing GitHub sessions will be signed out; local accounts remain.')) return;
      if (action === 'disconnect' && !confirm('Disconnect ' + specs[provider][0] + '? This stops access here and clears saved credentials. Revoke tokens at the provider separately.')) return;
      const controls = $$('button', rows);
      const selection = $('select[aria-label="Ticket source"]', rows)?.value, codeSel = $('select[aria-label="Code provider"]', rows)?.value;
      controls.forEach((b) => { b.disabled = true; });
      status.textContent = action === 'disconnect' ? 'Disconnecting…' : action === 'disable' ? 'Disabling…' : provider === 'model' || provider === 'signin' ? 'Saving…' : 'Checking access…';
      try {
        const version = provider === 'signin' ? data.signin.version : data.version;
        const res = await fetch('/api/providers', { method: 'POST', body: new URLSearchParams({ ...fields, provider, action, version, csrf: S.data.csrf }) });
        const next = await res.json();
        if (!res.ok) { status.textContent = next.error || 'Check your settings.'; return; }
        if (action === 'test') { status.textContent = 'Access verified. Nothing saved.'; return; }
        render(next, { tickets: selection, code: codeSel });
        if (provider === 'signin') {
          notice.textContent = action === 'disable' ? 'GitHub sign-in disabled.' : 'GitHub sign-in saved.';
          return showToast(notice.textContent);
        }
        notice.textContent = action === 'disconnect' ? 'Disconnected.'
          : (provider === 'linear' || provider === 'jira') && next.tickets !== provider ? 'Connected. Apply above to start importing tickets.'
          : provider === 'model' ? 'Saved. Model provider configured.' : 'Access verified and settings saved.';
        if (provider === 'model') {
          setIf($('[data-provider-row="model"] [data-provider-status]', rows), 'textContent', 'Saved');
          await loadSettings();
          defaultModelInput.value = next.model?.fields?.model || S.settings.default_model || '';
          if (defaultModelDraft) setAdminDirty(false, 'Saved · ' + fmtTime(Date.now() / 1000));
        }
        refreshStartLabels();
        showToast(notice.textContent);
      } catch { status.textContent = 'Could not confirm the result. Reload to check.'; }
      finally { controls.forEach((b) => { b.disabled = false; }); }
    }
    const cards = rowDefs.map(([kind, label, options, aria]) => {
      const active = kind === 'tickets' ? (options.includes(data.tickets) ? data.tickets : 'github') : kind === 'code' ? (options.includes(data.code) ? data.code : 'github') : options[0];
      const initial = options.includes(picked[kind]) ? picked[kind] : active;
      const picker = h('select.in', { 'aria-label': aria }, ...options.map((name) => h('option', {
        value: name, selected: name === initial, text: kind === 'tickets' && name === 'github' ? 'GitHub Issues' : providerName(name) })));
      if (kind === 'tickets' && data.tickets === 'both') picker.prepend(h('option', { selected: true, disabled: true }, 'Both (deployment)'));
      const tag = kind === 'chat' ? 'Optional' : 'Required';
      const headIcon = providerHead(label, initial, tag), rowStatus = h('span', { 'data-provider-status': '' });
      const forms = {};
      let open = null, apply = null;
      const toggle = toggleButton('Configure', () => { open = open === picker.value ? null : picker.value; sync(); });
      const { row, card } = providerCard(kind, headIcon, picker, rowStatus, toggle);
      if (kind === 'model') card.append(defaultModel);
      for (const name of options) {
        const state = stateOf(name), status = h('p.hint', { role: 'status' });
        const shared = name === 'github' && kind === 'tickets' && state.configured;
        const form = formShell(...(!shared ? specs[name][1] : [
          h('p', 'GitHub Issues uses the GitHub App under Code. Test here, set labels under Repository, or switch by connecting Linear or Jira and applying above.') ]));
        const inputs = {};
        let pem = '';
        if (!shared) for (const [key, fieldLabel, placeholder, secret] of specs[name][2]) {
          if (key === 'pem') {
            const file = h('input.in', { type: 'file', accept: '.pem', 'aria-label': fieldLabel });
            file.onchange = async () => {
              pem = '';
              try { if (file.files[0]) { pem = await file.files[0].text(); status.textContent = 'Key loaded. Test connection before saving.'; } }
              catch { status.textContent = 'Could not read the key file.'; }
            };
            form.append(providerField(fieldLabel, file));
            continue;
          }
          const input = inputs[key] = key === 'users'
            ? h('textarea.in', { rows: '3', placeholder: 'member_id=github_login', autocomplete: 'off', spellcheck: 'false', autocapitalize: 'none' })
            : fieldInput({ type: secret ? 'password' : 'text',
                placeholder: secret && state.configured && !state.env ? 'Leave blank to keep saved value' : placeholder,
                value: state.fields[key] || '', autocapitalize: 'none' });
          if (key === 'users') input.value = Object.entries(JSON.parse(state.fields.users || '{}')).map(([id, login]) => `${id}=${login}`).join('\n');
          form.append(providerField(fieldLabel, input));
        }
        const send = (action) => {
          const fields = Object.fromEntries(Object.entries(inputs).map(([k, input]) => [k, input.value]));
          if (name === 'github') fields.pem = pem;
          if (name === 'model') fields.model = defaultModelInput.value.trim();
          if (inputs.users) {
            const pairs = inputs.users.value.split('\n').map((line) => line.trim()).filter(Boolean)
              .map((line) => line.split('=').map((part) => part.trim()));
            const valid = pairs.length && pairs.every((p) => p.length === 2 && p[0] && p[1])
              && new Set(pairs.map(([id]) => id)).size === pairs.length;
            if (!valid) { status.textContent = 'Pair each unique member ID with a GitHub login. Add approved logins in People first.'; return; }
            fields.users = JSON.stringify(Object.fromEntries(pairs));
          }
          submit(name, action, fields, status);
        };
        const actions = name === 'model' ? [] : [button('Test connection', () => send('test'))];
        if (!shared) actions.push(button(name === 'model' ? 'Save' : state.configured ? 'Save changes' : 'Connect', () => send('connect'), true));
        if (state.configured && !shared && name !== 'model') actions.push(button('Disconnect', () => submit(name, 'disconnect', {}, status)));
        form.append(actionBar(...actions), status);
        forms[name] = form;
      }
      if (kind === 'tickets' || kind === 'code') {
        apply = button('Apply', () => submit(kind, 'select', { choice: picker.value }, notice));
        row.append(apply);
      }
      const sync = () => {
        const choice = options.includes(picker.value) ? picker.value : active, state = stateOf(choice);
        headIcon.replaceChildren(brandIcon(choice), h('span', { text: label }), providerTag(tag));
        rowStatus.title = state.env ? 'Active from TF_MODEL_UPSTREAM. Save an override below.' : state.mounted ? 'Configured when the factory was installed.' : '';
        rowStatus.textContent = state.env ? `Configured (env · ${state.env.name && state.env.name !== state.env.host ? state.env.name + '/' + state.env.host : state.env.host})`
          : state.configured ? 'Configured' : 'Not set up';
        toggle.textContent = state.configured ? 'Configure' : 'Set up';
        toggle.setAttribute('aria-expanded', String(open === choice));
        for (const [name, form] of Object.entries(forms)) form.hidden = !(name === choice && open === name);
        if (apply) {
          apply.hidden = choice === (kind === 'code' ? (data.code || 'github') : data.tickets) || !state.configured;
          apply.textContent = 'Use ' + (kind === 'tickets' && choice === 'github' ? 'GitHub Issues' : providerName(choice)) + ' for ' + kind;
        }
      };
      picker.addEventListener('change', () => { open = null; sync(); });
      sync();
      card.append(...Object.values(forms));
      return card;
    });
    const signin = data.signin;
    const signinCard = signin && (() => {
      const configured = signin.configured;
      const stateLabel = signin.state || (signin.disabled ? 'Disabled' : configured ? (signin.mounted ? 'Mounted' : 'Saved') : 'Not set up');
      const rowStatus = h('span', { 'data-provider-status': '' }, stateLabel), form = formShell();
      const callback = fieldInput({ type: null, value: signin.callback || '', readOnly: true, 'aria-label': 'Callback URL', autocomplete: null });
      const clientId = fieldInput({ type: null, value: signin.fields?.client_id || '', placeholder: 'GitHub OAuth Client ID' });
      const secret = fieldInput({ type: 'password', value: '', placeholder: 'GitHub OAuth client secret', autocomplete: 'new-password' });
      const status = h('p.hint', { role: 'status' });
      const disable = configured ? button('Disable', () => submit('signin', 'disable', {}, status)) : null;
      const save = button('Save', () => submit('signin', 'save', { client_id: clientId.value, client_secret: secret.value }, status), true);
      form.append(
        h('p', 'Create a GitHub OAuth App under Developer settings and register the callback URL exactly. Client ID and secret here are for user sign-in, not the repository App ID or .pem key used by Code. Allowed logins sign in as members; TF_GITHUB_ADMIN maps one to admin. Keep a local admin for recovery.'),
        actionBar(link('GitHub OAuth settings', 'https://github.com/settings/developers'), copy('Copy callback', signin.callback || '')),
        providerField('Callback URL', callback), providerField('Client ID', clientId), providerField('Client secret', secret),
        actionBar(save, disable), status);
      const toggle = toggleButton(configured || signin.disabled ? 'Configure' : 'Set up', () => {
        form.hidden = !form.hidden;
        toggle.setAttribute('aria-expanded', String(!form.hidden));
      });
      const { card } = providerCard('signin', providerHead('GitHub sign-in', 'github', 'Optional'), h('span', { text: 'OAuth login' }), rowStatus, toggle, [form]);
      return card;
    })();
    rows.replaceChildren(...cards, ...(signinCard ? [signinCard] : []));
    const code = data.code || 'github';
    if (!(data[code] && data[code].configured)) notice.textContent = 'Set up a code host before starting work.';
    else if (data.tickets !== 'github' && data.tickets !== 'both' && !(data[data.tickets] && data[data.tickets].configured))
      notice.textContent = 'Set up the selected ticket source or switch tickets to GitHub Issues.';
  }
  fetchJson('/api/providers').then(({ data }) => render(data)).catch(() => {
    rows.textContent = 'Connections unavailable. Reload to retry.';
  });
  return root;
}

function analyticsMetrics() {
  const ns = S.data?.north_star || {};
  const pct = (v) => ((Number(v) || 0) * 100).toFixed(1) + '%';
  return { decisions_per_merged_pr: (Number(ns.decisions_per_merged_pr) || 0).toFixed(1), stopped_declined: String(ns.stopped_declined ?? 0),
    shadow_agreement_streak: String(ns.shadow_agreement_streak ?? 0), circuit_breaker: ns.circuit_breaker || 'clear',
    first_try_ci_pass_rate: pct(ns.first_try_ci_pass_rate), auto_repair_count: String(ns.auto_repair_count ?? 0),
    review_revision_rate: pct(ns.review_revision_rate), cost_per_merged_pr: fmtCost(ns.cost_per_merged_pr ?? 0) };
}
function buildAnalyticsSection() {
  const m = analyticsMetrics();
  const cell = (key, label, title) => fixedField(label, m[key], { 'data-metric': key, title });
  return adminSection('Analytics', 'North-star decisions from recorded events.',
    h('div.form-grid.analytics-grid', { 'data-north-star': '' },
      cell('decisions_per_merged_pr', 'Decisions / merged PR', 'Human decisions per merged pull request'), cell('stopped_declined', 'Stopped / declined', 'Tickets stopped or finished without a PR'),
      cell('shadow_agreement_streak', 'Shadow agreement streak', 'Consecutive shadow merges matching a human merge'), cell('circuit_breaker', 'Circuit breaker', 'Tripped after a revert of a factory auto-merge'),
      cell('first_try_ci_pass_rate', 'First-try CI pass', 'Passed CI results before any auto repair'), cell('auto_repair_count', 'Auto repairs', 'Recorded automatic CI or conflict repairs'),
      cell('review_revision_rate', 'Review revisions', 'Reviewed pull requests with a changes-requested review'), cell('cost_per_merged_pr', 'Cost / merged PR', 'Average run spend per merged pull request')),
    'analytics', { 'data-analytics-panel': '' });
}

export function selectAdminTab(name, focus) {
  if (!['settings', 'analytics'].includes(name)) return;
  if (name !== S.adminTab) $('.admin-wrap').scrollTop = 0;
  S.adminTab = name;
  syncTabSet($$('[data-admin-tab]'), $$('[data-admin-panel]'), name, ADMIN_TABS, focus);
  if (name === 'analytics') updateAnalytics();
}
export function updateAnalytics() {
  const panel = $('[data-analytics-panel]');
  if (!panel || S.adminTab !== 'analytics') return;
  const m = analyticsMetrics();
  for (const el of $$('[data-metric]', panel)) el.textContent = m[el.dataset.metric];
}

const rules = [
  ['auto_ci', 'Request CI on publication', 'Leave off if CI can access secrets. Workflow changes skip CI.'],
  ['repair_ci', 'Repair failed checks', 'Try to reproduce and fix a failure locally.'],
  ['repair_conflicts', 'Resolve merge conflicts', 'Update the PR and run checks. Merging still needs approval.']
];

function buildAdminView() {
  const set = S.settings;
  const byName = Object.fromEntries(ADMIN_FIELDS.map((f) => [f.name, f]));
  const form = h('form', { id: 'settings-form', novalidate: true },
    h('p.form-summary', { id: 'form-summary', role: 'alert', hidden: true }),
    ...ADMIN_SECS.map(([title, desc, names, showRepo]) => adminSection(title, desc, h('div.form-grid',
      showRepo && fixedField('Repo', set.repo, { 'data-admin-repo': '' }, 'Set at install.'),
      showRepo && h('div.field', h('span.col-label', 'Labels that start work'),
        buildLabelPicker(),
        h('p.hint', 'Any selected label can start work, including on existing tickets.')),
      ...names.map((n) => adminField(byName[n], set[n]))), title === 'Limits' ? 'limits-sec' : '')),
    adminSection('Pull requests', 'One automatic repair per factory PR, within a new run’s limits.',
      h('div.form-grid',
        h('div.field.wide', h('label', { for: 'f-auto_merge_level', text: 'Auto-merge impact level' }),
          h('select.in', { id: 'f-auto_merge_level', name: 'auto_merge_level' },
            ...[['off', 'Off'], ['shadow', 'Shadow only'], ['low', 'Low impact'], ['low_medium', 'Low and medium']].map(([value, label]) => h('option', { value, selected: set.auto_merge_level === value, text: label }))),
          h('p.hint', { text: 'Shadow records decisions without merging. High impact always stays manual.' })),
        ...rules.filter(([key]) => key in set).map(([key, text, hint]) =>
        h('div.field.wide.switch-field',
          h('label.switch-row', h('input.switch-input', {type:'checkbox', role:'switch', name:key, checked:set[key]}),
            h('span.switch-track', h('span.switch-thumb')), h('span.switch-text', text)),
          h('p.hint', hint))))),
    adminSection('People', 'Only these people can start or answer work.', [
      h('div.people', h('div.person-head', { 'aria-hidden': 'true' }, h('span', { text: 'GitHub login' }), h('span')),
        ...(Array.isArray(set.people) ? set.people : []).map(personRow)),
      h('div.people-foot',
        btn('button.btn.sm', { 'data-add-person': '' }, icon('plus'), h('span', { text: 'Add person' })),
        h('span.hint', { text: 'One GitHub login per person.' })),
      h('p.field-error', { id: 'err-people', 'data-err': 'people', hidden: true })]),
    buildWorkflowSection(set), buildTokensSection(), h('div.form-foot',
      h('span.save-state', { text: 'No unsaved changes' }), h('span.spacer'),
      h('a.btn', { href: '/', 'data-go': 'inbox' }, h('span', { text: 'Back to inbox' }))));
  form.addEventListener('submit', onSaveSettings);
  form.addEventListener('input', () => { defaultModelDraft = false; });
  form.addEventListener('click', (e) => {
    if (e.target.closest('[data-wf-add],[data-wf-del],[data-wf-up],[data-wf-down],[data-wf-reset],[data-wf-cancel-reset],[data-add-person],[data-remove-person]')) defaultModelDraft = false;
  });
  return form;
}
function buildTokensSection() {
  const name = fieldInput({ id: 'token-name', name: 'name', placeholder: 'ci-agent', autocomplete: 'off', 'data-token-name': '' });
  const role = h('select.in', { id: 'token-role', name: 'role', 'data-token-role': '' }, ...['viewer', 'member', 'admin'].map((value) => h('option', { value, selected: value === 'member', text: value })));
  const create = btn('button.btn.sm.primary', { 'data-token-create': '' }, h('span', { text: 'Create token' }));
  const secret = h('div.field.wide', { 'data-token-secret': '', hidden: true });
  const list = h('div.tokens-list', { 'data-token-list': '' }, 'Loading tokens…');
  const load = async () => {
    try {
      const rows = (await fetchJson('/api/tokens')).data?.tokens || [];
      list.replaceChildren(...rows.map((t) => h('div.provider-row', { 'data-token-row': t.id },
        h('strong.provider-name', h('span', { text: t.name })), h('span', { text: t.role }), btn('button.btn.sm.danger', { 'data-token-revoke': t.id, 'aria-label': `Revoke token ${t.name}` }, h('span', { text: 'Revoke' })))));
    } catch { list.textContent = 'Tokens unavailable. Reload to retry.'; }
  };
  const show = (token) => {
    const copy = btn('button.btn.sm', { 'data-token-copy': '' }, h('span', { text: 'Copy' }));
    copy.onclick = () => navigator.clipboard.writeText(token).then(() => showToast('Copied.'), () => window.prompt('Copy this token', token));
    secret.replaceChildren(h('label', { for: 'new-token', text: 'New token (shown once)' }), h('div.provider-actions',
      fieldInput({ id: 'new-token', value: token, readOnly: true, 'aria-label': 'New API token' }), copy));
    secret.hidden = false;
  };
  create.onclick = async () => {
    const res = await postAction('/api/tokens', new URLSearchParams({ name: name.value.trim(), role: role.value }));
    if (!res?.ok) return showToast(res?.error || 'Could not create token.', 'error');
    name.value = '';
    show(res.token);
    showToast('Token created.');
    await load();
  };
  list.addEventListener('click', async (e) => {
    const button = e.target.closest('[data-token-revoke]');
    if (!button) return;
    const res = await postAction('/api/tokens/revoke', new URLSearchParams({ id: button.dataset.tokenRevoke }));
    if (!res?.ok) return showToast(res?.error || 'Could not revoke token.', 'error');
    showToast('Token revoked.');
    await load();
  });
  const section = adminSection('API tokens', 'Create an API token for scripts and the MCP endpoint. Copy it when shown; it is never shown again.',
    [h('div.form-grid', h('div.field', h('label', { for: 'token-name', text: 'Token name' }), name), h('div.field', h('label', { for: 'token-role', text: 'Role' }), role)),
      h('div.provider-actions', create), secret, list], 'tokens-sec', { 'data-tokens-section': '' });
  load();
  return section;
}
export function renderAdmin() {
  S.route = 'admin';
  syncLive();
  updateChrome();
  updateNav();
  renderInbox({ preserve: true });
  $('.main-pane')?.classList.add('is-admin');
  $('#app')?.classList.remove('detail-open');
  $('#app')?.classList.add('view-admin');
  const tabDefs = [['settings', 'Settings'], ['analytics', 'Analytics']];
  const panel = (key, ...body) => tabPanel(key, S.adminTab, ADMIN_TABS, 'admin-panel', body);
  const view = S.settings ? h('div.view.admin-view', { id: 'view' },
    h('div.thread-head-wrap.admin-head-wrap', h('header.thread-head.admin-head',
      h('a.back.admin-back', { href: '/', 'data-go': 'inbox', 'data-focus': 'admin-back' }, icon('arrowLeft'), h('span', { text: 'Back' })), h('div.thread-head-main',
        h('div.thread-head-top', h('h1.thread-title', { text: 'Admin' })),
        h('div.det-meta', 'admin / ', repoLink(S.data?.repo || S.settings.repo, S.data?.code, 'det-meta-item det-meta-link'),
          h('span.sep', { text: '·' }), h('span', { text: 'Changes apply to new runs.' }))),
      h('div.thread-actions.admin-actions',
        h('button.btn.primary.admin-save', { type: 'submit', form: 'settings-form', 'data-focus': 'save-btn', hidden: true }, icon('check'), h('span.js-save-label', { text: 'Save changes' }))))),
    h('div.admin-tabs-wrap', h('div.tab-bar.admin-tabbar', { role: 'tablist', 'aria-label': 'Admin sections' },
      ...tabDefs.map(([key, label]) => tabButton({ key, label }, S.adminTab, ADMIN_TABS)))),
    h('div.discard-bar', { role: 'alertdialog', 'aria-label': 'Discard changes', hidden: true },
      h('span.discard-text', { text: 'Discard changes?' }), btn('button.btn.sm.danger', { 'data-discard-confirm': 'true' }, h('span', { text: 'Discard' })),
      btn('button.btn.sm', { 'data-discard-cancel': 'true' }, h('span', { text: 'Keep editing' }))),
    h('div.admin-wrap', panel('settings', providerSetup(), buildAdminView()),
      panel('analytics', buildAnalyticsSection())))
    : errorView('Settings', 'Could not load settings.', 'The server did not answer. Nothing here has been changed.', 'reload-settings');
  const old = $('#view');
  const scroll = $('.admin-wrap', old)?.scrollTop || 0;
  if (old?.parentNode) old.replaceWith(view);
  if (scroll && S.settings) $('.admin-wrap', view).scrollTop = scroll;
  if (S.settings) { setAdminDirty(false); refreshStartLabels(); }
  updateDocTitle();
  updateChrome();
}

export function setAdminDirty(dirty, text) {
  if (dirty && S.route !== 'admin') return;
  if (!dirty) defaultModelDraft = false;
  S.adminDirty = dirty;
  if (!dirty) hideDiscardBar();
  const el = $('.save-state');
  const save = $('.admin-save');
  if (el) {
    el.textContent = dirty ? 'Unsaved changes' : (text || 'No unsaved changes');
    el.classList.toggle('is-dirty', dirty);
  }
  if (save) save.hidden = !dirty;
}

const setFieldError = (node, text = '') => { if (node) Object.assign(node, { hidden: !text, textContent: text }); };
export function clearSettingsErrors(form, field = null) {
  const targets = field ? (field.getAttribute('aria-invalid') === 'true' ? [field] : null) : $$('.field-error, [aria-invalid="true"]', form);
  if (!targets) return;
  for (const el of targets) {
    if (el.classList.contains('field-error')) { setFieldError(el); continue; }
    el.removeAttribute('aria-invalid');
    const name = el.name || (el.dataset.person ? 'people' : null);
    setFieldError(name && $(`[data-err="${name}"]`, form));
  }
  setFieldError($('#form-summary', form));
}

function serializeSettings(form) {
  const fd = new FormData(form), val = (name) => String(fd.get(name) ?? '').trim();
  const people = $$('.person', form).map((row) => ({ github: $('[data-person="github"]', row).value.trim(), chat: $('[data-person="chat"]', row).value.trim() }))
    .filter((p) => p.github || p.chat);
  const set = S.settings || {};
  const params = new URLSearchParams({
    csrf: S.data?.csrf || '', repo: set.repo || '', channel: form.elements.channel ? val('channel') : (set.channel || ''),
    people: people.map((p) => `${p.github}, ${p.chat}`).join('\n')
  });
  for (const f of ADMIN_FIELDS) params.set(f.name, val(f.name));
  const box = $('.label-options', form);
  if (box?.dataset.source && box.querySelector('input:checked[data-saved=false], input[data-saved=true]:not(:checked)')) {
    params.set('labels', JSON.stringify(fd.getAll('labels')));
    params.set('label_source', box.dataset.source);
  }
  for (const [key] of rules) if (key in set) params.set(key, String(fd.has(key)));
  if (form.elements.auto_merge_level) params.set('auto_merge_level', val('auto_merge_level'));
  params.set('workflow_revision', set.workflow_revision);
  params.set('default_model', $('#f-default_model')?.value ?? set.default_model ?? '');
  const editor = $('[data-wf-editor]', form), reset = editor?.dataset.wfReset === 'true';
  const steps = editor ? $$('[data-wf-row]', editor).map(readWorkflowStep) : [];
  if (reset || JSON.stringify(steps) !== JSON.stringify(readWorkflowSteps(set))) params.set('workflow_edit', reset ? 'reset' : JSON.stringify(steps));
  return params;
}

async function onSaveSettings(e) {
  e.preventDefault();
  const form = e.currentTarget;
  if (S.saving) return;
  clearSettingsErrors(form);
  S.saving = true;
  const saveBtn = $('[data-focus="save-btn"]'), label = saveBtn && $('.js-save-label', saveBtn);
  if (saveBtn) saveBtn.disabled = true;
  if (label) label.textContent = 'Saving…';
  const res = await postAction('/api/settings', serializeSettings(form));
  S.saving = false;
  if (saveBtn) saveBtn.disabled = false;
  if (label) label.textContent = 'Save changes';
  if (res?.ok) {
    await loadSettings();
    renderAdmin();
    setAdminDirty(false, 'Saved · ' + fmtTime(Date.now() / 1000));
    setSr('Settings saved.');
    showToast('Settings saved.');
    return;
  }
  const entries = Object.entries(res?.fields || {});
  for (const [name, msg] of entries) {
    setFieldError($(`[data-err="${name}"]`, form), msg);
    $$(name === 'people' ? '[data-person]' : `[name="${name}"]`, form).forEach((el) => el.setAttribute('aria-invalid', 'true'));
  }
  const summary = $('#form-summary', form);
  setFieldError(summary, res?.error || 'Check the fields marked below.');
  if (summary && !entries.length) summary.scrollIntoView({ block: 'center' });
  ($('[aria-invalid="true"]', form) || (entries.some(([n]) => n === 'people') ? $('[data-add-person]', form) : null))?.focus();
  setAlert(res?.error || 'Could not save settings.');
  if (!entries.length) showToast(`Could not save settings. ${res?.error || 'The server did not answer.'}`, 'error');
}

