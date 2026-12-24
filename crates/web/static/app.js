/* Teeny Tiny Factory app · plain module, no library, no outside requests */

const THEMES = [
  ['orbit', 'Orbit', 'Current', 1], ['dusk', 'Dusk', 'Current', 1],
  ['meridian', 'Meridian', 'Current', 1], ['folio', 'Folio', 'Current', 1],
  ['console', 'Console', 'Current', 0], ['kiln', 'Kiln', 'Various', 1],
  ['verdigris', 'Verdigris', 'Various', 1], ['solari', 'Solari', 'Various', 1],
  ['ledger', 'Ledger', 'Various', 1], ['tracer', 'Tracer', 'Various', 0],
  ['diode', 'Diode', 'Various', 1], ['nightdrive', 'Nightdrive', 'Photos', 0],
  ['overlook', 'Overlook', 'Photos', 0], ['strata', 'Strata', 'Photos', 0],
  ['tuft', 'Tuft', 'Photos', 0], ['beacon', 'Beacon', 'Photos', 0],
  ['schooner', 'Schooner', 'Photos', 0], ['thermal', 'Thermal', 'Photos', 0],
  ['darksky', 'Darksky', 'Photos', 0], ['focal', 'Focal', 'Photos', 1]
].map(([id, name, group, light]) => ({ id, name, group, light: !!light }));

const KEYS = {
  theme: 'ttf.look.v2', mode: 'ttf.mode.v1', light: 'ttf.look.light.v1', dark: 'ttf.look.dark.v1',
  shelfW: 'ttf.shelf.working', shelfM: 'ttf.shelf.merging', shelfC: 'ttf.shelf.ci',
  sidebarW: 'ttf.sidebar.w', sidebarH: 'ttf.sidebar.hidden',
  folds: 'ttf.folds.v1', tab: 'ttf.tab.v2', mine: 'ttf.mine.v1', workOpen: 'ttf.workopen.v1'
};

const SVG_NS = 'http://www.w3.org/2000/svg';
const ICONS = {
  arrowRight: 'M3 8h9.4M8.8 4.2 12.6 8l-3.8 3.8',
  arrowUp: 'M8 13V3.2M4.2 7 8 3.2 11.8 7',
  arrowLeft: 'M13 8H3.6M7.2 4.2 3.4 8l3.8 3.8',
  external: 'M6.4 3.2h6.4v6.4M12.8 3.2 6.6 9.4M9.4 3.2H4.2a1 1 0 0 0-1 1v7.6a1 1 0 0 0 1 1h7.6a1 1 0 0 0 1-1V6.6',
  stop: 'M4.5 4.5h7v7h-7z',
  retry: 'M12.8 8a4.8 4.8 0 1 1-1.5-3.5M12.8 2.9v2.8H10',
  check: 'M3 8.5l3.1 3L13 4.5',
  dash: 'M4 8h8',
  x: 'M3.5 3.5l9 9M12.5 3.5l-9 9',
  plus: 'M8 3.5v9M3.5 8h9',
  sliders: 'M2.5 4.5h5.5M10.5 4.5h3M2.5 8h2M7 8h6.5M2.5 11.5h7M12 11.5h1.5M8 3.2v2.6M5 6.7v2.6M9.5 10.2v2.6',
  sun: ['M8 5.2a2.8 2.8 0 1 0 0 5.6 2.8 2.8 0 0 0 0-5.6z', 'M8 1.8v1.4M8 12.8v1.4M1.8 8h1.4M12.8 8h1.4M3.6 3.6l1 1M11.4 11.4l1 1M12.4 3.6l-1 1M4.6 11.4l-1 1'],
  moon: 'M12.8 9.7A5.2 5.2 0 0 1 6.3 3.2a5.6 5.6 0 1 0 6.5 6.5z',
  closedPr: ['M4 2.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3z', 'M4 10.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3z', 'M4 5.5v5', 'M12 2.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3z', 'M12 5.5c0 1.7-1.4 2.6-2.8 3.4', 'M9.5 9.5l4.5 4.5M14 9.5l-4.5 4.5'],
  play: 'M5 3.6v8.8L12 8z',
  pause: 'M5.2 3.8v8.4M10.8 3.8v8.4',
  search: 'M7 12.2a5.2 5.2 0 1 0 0-10.4 5.2 5.2 0 0 0 0 10.4ZM11 11l3 3',
  checkAll: ['M2.5 8.4l2.4 2.4 5.2-5.6', 'M7.2 8.4l2.4 2.4 4.2-4.6'],
  chevronRight: 'M6 3.5 10.5 8 6 12.5',
  prOpen: ['M4 2.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3z', 'M4 10.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3z', 'M4 5.5v5', 'M12 10.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3z', 'M12 10.5V7.5a3 3 0 0 0-3-3H8'],
  merged: ['M4 2.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3z', 'M12 2.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3z', 'M8 10.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3z', 'M4 5.5C4 8 8 7 8 10.5', 'M12 5.5C12 8 8 7 8 10.5'],
  question: ['M3 3.5h10v7H8l-3 2.5v-2.5H3z', 'M6.2 6.1a1.8 1.8 0 1 1 2.8 1.5c-.6.4-1 .8-1 1.5', 'M8 11.1v.2'],
  noPr: ['M8 2.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11z', 'M4.5 4.5l7 7'],
  failed: ['M8 2.5 14 13H2L8 2.5z', 'M8 6.3v3.6', 'M8 11.6v.2'],
  stopped: 'M4.5 4.5h7v7h-7z',
  queued: ['M8 2.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11z', 'M8 4.8V8l2.2 1.4'],
  running: 'M8 2.5a5.5 5.5 0 1 1-5.5 5.5',
  steps: 'M3 4.5h10M3 8h10M3 11.5h6',
  read: ['M4 2.5h5l3 3v8H4z', 'M9 2.5v3h3'],
  run: ['M3 4l4 4-4 4M8.5 12h4.5'],
  edit: ['M3.5 12.5l.7-3 6.8-6.8 2.3 2.3-6.8 6.8z', 'M9.8 3.9l2.3 2.3'],
  ticket: ['M2.5 4.5h11v2a1.5 1.5 0 0 0 0 3v2h-11v-2a1.5 1.5 0 0 0 0-3z', 'M6.5 4.5v1M6.5 7.5v1M6.5 10.5v1'],
  cost: ['M8 2.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11z', 'M9.4 6.1c-.4-.4-1-.6-1.6-.6-1 0-1.7.5-1.7 1.3 0 .7.5 1 1.7 1.3 1.2.3 1.7.6 1.7 1.3 0 .8-.7 1.3-1.7 1.3-.7 0-1.3-.2-1.8-.7'],
  inbox: ['M2.5 9.5 4 4h8l1.5 5.5v3h-11z', 'M2.5 9.5h3.2l.8 1.5h3l.8-1.5h3.2'],
  theme: ['M8 2.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11z', 'M8 2.5v11', 'M8 5.5h3M8 8h4.5M8 10.5h3'],
  logout: ['M6 2.5H3.5v11H6', 'M9.5 5 12.5 8l-3 3', 'M6 8h6.5']
};

const GROUPS = ['needs', 'merging', 'ci', 'working', 'done'];
const STATUS_WORD = {
  queued: 'queued', running: 'running', question: 'question', no_pr: 'no pr',
  pr_open: 'pr open', waiting_ci: 'waiting for CI', merged: 'merged',
  closed: 'closed', failed: 'failed', stopped: 'stopped'
};
const ROW_FALLBACK = {
  question: 'Question', failed: 'Failed', stopped: 'Stopped', no_pr: 'Declined',
  merged: 'Merged', closed: 'Closed', running: 'Working', queued: 'Queued', pr_open: 'PR open'
};
const STALE_CONFLICT_RE = /The conflict merge state is no longer available\.?/gi;
const ROW_PITCH = 51;
const MOBILE_MQ = '(max-width: 859px)';

const S = {
  data: null, settings: null, route: 'inbox', selected: null, missingTicket: null,
  detailOpen: false, filter: 'all', pending: new Set(), pausePending: false, saving: false,
  adminDirty: false, returnTicket: null, discardTarget: null, etag: null, canGoBack: false,
  shelves: { merging: true, ci: true, working: true }, shelfExpanded: null, rowSections: new Map(),
  tabSelected: 'chat', currentTab: null, tabTicket: null, tabScroll: {},
  chatAtBottom: true, chatForceBottom: false, mineOnly: false, listScroll: 0, clockOffset: 0,
  output: blankOutput(null, true),
  stream: { ticket: null, es: null, fallbackTimer: null, disconnected: false },
  liveFlushPending: false, toastTimer: null, clearBatch: null, clearAnimTimer: null,
  hiddenCleared: new Set(), rowErrors: new Map(), foldState: {}, workOpen: {}, workRawOpen: {},
  theme: 'console', mode: 'dark', themeMenuOpen: false, themeToastTimer: null,
  themeTransition: null, themeFadeTimer: null,
  quick: { open: false, mode: 'tickets', query: '', active: 0, items: [], returnFocus: null },
  answerSending: new Set(), answerErrors: new Map(), answerIds: new Map(), focusAnswerPending: null,
  mergeConfirm: null, closeConfirm: null, mergeErrors: new Map(), mergeCheckSeen: new Map(),
  mergeFadeFor: null, mergePending: new Set(), mergeCancelPending: new Set(),
  closePending: new Set(), mergeMoment: null, trackerPrev: {}
};

/* ---------- core helpers ---------- */

const $ = (sel, root = document) => root.querySelector(sel);
const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));
const storeGet = (k) => { try { return localStorage.getItem(k); } catch { return null; } };
const storeSet = (k, v) => { try { if (v == null) localStorage.removeItem(k); else localStorage.setItem(k, v); } catch {} };
const storeJson = (k) => { try { const v = JSON.parse(storeGet(k) || 'null'); return v && typeof v === 'object' ? v : {}; } catch { return {}; } };
const storeSetJson = (k, v) => storeSet(k, JSON.stringify(v || {}));
const reducedMotion = () => window.matchMedia('(prefers-reduced-motion: reduce)').matches;
const isMobile = () => window.matchMedia(MOBILE_MQ).matches;
const isViewer = () => S.data?.role === 'viewer';
const nowSec = () => Date.now() / 1000 + S.clockOffset;
const normText = (s) => String(s || '').replace(/\s+/g, ' ').trim();
const sameText = (a, b) => { const x = normText(a), y = normText(b); return !!x && x === y; };
const cloneTicket = (t) => (t ? JSON.parse(JSON.stringify(t)) : null);
const stripAnsi = (s) => String(s ?? '').replace(/\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b\[[0-?]*[ -/]*[@-~]|\x1b[@-_]/g, '');
const workKey = (n, run) => `${n}:${run}`;
const ordinal = (n) => {
  const v = Math.max(1, Number(n) || 1);
  return v + (['th', 'st', 'nd', 'rd'][(v % 100 - 20) % 10] || ['th', 'st', 'nd', 'rd'][v % 100] || 'th');
};

const btn = (attrs, ...kids) => h('button', { type: 'button', ...attrs }, ...kids);
const extLink = (href, attrs, ...kids) => h('a', { href, target: '_blank', rel: 'noopener noreferrer', ...attrs }, ...kids);

function animateEl(el, frames, opts) {
  if (!el || reducedMotion() || typeof el.animate !== 'function') return null;
  try { return el.animate(frames, opts); } catch { return null; }
}

function appendKids(el, kids) {
  for (const kid of kids) {
    if (kid == null || kid === false) continue;
    if (Array.isArray(kid)) appendKids(el, kid);
    else el.appendChild(kid instanceof Node ? kid : document.createTextNode(String(kid)));
  }
}

function h(tag, attrs, ...kids) {
  const el = document.createElement(tag);
  if (attrs) {
    for (const [k, v] of Object.entries(attrs)) {
      if (v == null || v === false) continue;
      if (k === 'class') el.className = v;
      else if (k === 'text') el.textContent = v;
      else if (k === 'dataset') Object.assign(el.dataset, v);
      else el.setAttribute(k, v === true ? '' : String(v));
    }
  }
  appendKids(el, kids);
  return el;
}

const nodeKey = (n) => (n && n.nodeType === 1)
  ? ['data-key', 'data-fold', 'data-work-run', 'data-shelf', 'data-timeline-key', 'data-ticket']
    .map((a) => n.getAttribute(a)).find(Boolean) || null
  : null;

function patchChildren(existing, desired) {
  const oldKids = Array.from(existing.childNodes);
  const newKids = Array.from(desired.childNodes);
  const keyed = new Map();
  for (const k of oldKids) { const key = nodeKey(k); if (key && !keyed.has(key)) keyed.set(key, k); }
  const used = new Set();
  const out = newKids.map((want, i) => {
    const key = nodeKey(want);
    let pick = (key && !used.has(keyed.get(key))) ? keyed.get(key) : null;
    const byPos = oldKids[i];
    if (!pick && byPos && !used.has(byPos) && !nodeKey(byPos) && !key && byPos.nodeType === want.nodeType
      && (byPos.nodeType !== 1 || byPos.tagName === want.tagName)) pick = byPos;
    if (!pick) return want;
    used.add(pick);
    patchNode(pick, want);
    return pick;
  });
  for (const k of oldKids) if (!used.has(k) && !out.includes(k) && k.parentNode === existing) existing.removeChild(k);
  out.forEach((node, i) => { if (existing.childNodes[i] !== node) existing.insertBefore(node, existing.childNodes[i] || null); });
}

function patchNode(existing, desired) {
  if (!existing || !desired) return existing || desired;
  if (existing.nodeType !== desired.nodeType || (existing.nodeType === 1 && existing.tagName !== desired.tagName)) {
    if (existing.parentNode) existing.replaceWith(desired);
    return desired;
  }
  if (existing.nodeType !== 1) {
    if (existing.nodeValue !== desired.nodeValue) existing.nodeValue = desired.nodeValue;
    return existing;
  }
  const tag = existing.tagName;
  const isField = tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT';
  const focused = document.activeElement === existing;
  const isDetails = tag === 'DETAILS';
  const skip = (name) => (isDetails && name === 'open') || (focused && isField && (name === 'value' || name === 'checked'));
  for (const a of Array.from(existing.attributes)) if (!skip(a.name) && !desired.hasAttribute(a.name)) existing.removeAttribute(a.name);
  for (const a of Array.from(desired.attributes)) {
    if (!skip(a.name) && existing.getAttribute(a.name) !== a.value) existing.setAttribute(a.name, a.value);
  }
  if (isDetails && existing.open !== desired.hasAttribute('open')) existing.open = desired.hasAttribute('open');
  if (isField && !focused) {
    if (tag === 'INPUT' && (existing.type === 'checkbox' || existing.type === 'radio')) existing.checked = desired.checked;
    else if (existing.value !== desired.value) existing.value = desired.value;
  }
  patchChildren(existing, desired);
  return existing;
}

function icon(name, size = 14) {
  const svg = document.createElementNS(SVG_NS, 'svg');
  for (const [k, v] of [['class', 'ico'], ['viewBox', '0 0 16 16'], ['width', size], ['height', size], ['aria-hidden', 'true'], ['focusable', 'false']]) {
    svg.setAttribute(k, String(v));
  }
  const raw = ICONS[name];
  for (const d of (Array.isArray(raw) ? raw : [raw || ''])) {
    const p = document.createElementNS(SVG_NS, 'path');
    for (const [k, v] of [['d', d], ['fill', 'none'], ['stroke', 'currentColor'], ['stroke-width', '1.45'], ['stroke-linecap', 'round'], ['stroke-linejoin', 'round']]) {
      p.setAttribute(k, v);
    }
    svg.appendChild(p);
  }
  return svg;
}

function setSr(text) {
  const el = $('#sr-status');
  if (!el) return;
  el.textContent = '';
  setTimeout(() => { el.textContent = text; }, 40);
}
const setAlert = (text) => { const el = $('#sr-alert'); if (el) el.textContent = text || ''; };
function hideToast() { const el = $('#toast'); if (el) el.hidden = true; clearTimeout(S.toastTimer); }
function showToast(msg, kind = 'info') {
  const el = $('#toast');
  if (!el) return;
  const txt = $('.toast-text', el);
  if (txt) txt.textContent = msg;
  el.classList.toggle('error', kind === 'error');
  el.hidden = false;
  if (kind === 'error') setAlert(msg);
  clearTimeout(S.toastTimer);
  S.toastTimer = setTimeout(hideToast, kind === 'error' ? 8000 : 4000);
}

/* ---------- themes ---------- */

const findTheme = (id) => THEMES.find((t) => t.id === id) || null;
const themeById = (id) => findTheme(id) || findTheme('console');
const lookSupportsMode = (id, mode) => { const t = findTheme(id); return !!t && (mode !== 'light' || t.light); };

function partnerLookId(currentId, targetMode) {
  const stored = storeGet(targetMode === 'light' ? KEYS.light : KEYS.dark);
  if (stored && lookSupportsMode(stored, targetMode)) return stored;
  const cur = findTheme(currentId);
  const fam = cur && THEMES.find((t) => t.group === cur.group && lookSupportsMode(t.id, targetMode));
  return (fam || (targetMode === 'light' ? THEMES.find((t) => t.light) : THEMES[0]) || THEMES[0]).id;
}

(function initThemeAtStart() {
  const saved = storeGet(KEYS.theme);
  let look = findTheme(saved) ? saved : 'console';
  let mode = storeGet(KEYS.mode);
  if (mode !== 'light' && mode !== 'dark') {
    mode = window.matchMedia?.('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
  }
  if (!lookSupportsMode(look, mode)) { look = partnerLookId(look, mode); storeSet(KEYS.theme, look); }
  document.documentElement.setAttribute('data-look', look);
  document.documentElement.setAttribute('data-mode', mode);
})();

function themeDots(look, cls = 'theme-dots') {
  return h('span', { class: cls, 'data-look': look, 'aria-hidden': 'true' },
    h('span', { class: 'td td-bg' }), h('span', { class: 'td td-accent' }), h('span', { class: 'td td-fg' }));
}

function syncThemeUI() {
  const t = themeById(S.theme);
  const name = $('[data-theme-name]');
  if (name) name.textContent = t.name;
  $('[data-theme-btn-dots]')?.setAttribute('data-look', t.id);
  $('[data-theme-toggle]')?.setAttribute('aria-label', 'Theme: ' + t.name);
  const modeBtn = $('[data-theme-mode-toggle]');
  if (modeBtn) {
    const dark = S.mode !== 'light';
    const label = dark ? 'Switch to light' : 'Switch to dark';
    modeBtn.title = label;
    modeBtn.setAttribute('aria-label', label);
    modeBtn.replaceChildren(icon(dark ? 'moon' : 'sun', 16));
  }
  $$('[data-theme-item]').forEach((el) => {
    el.setAttribute('aria-checked', String(el.dataset.themeItem === S.theme && el.dataset.themeGroupMode === S.mode));
  });
}

function applyLookAttribute(look) {
  const root = document.documentElement;
  if (root.getAttribute('data-look') === look) return;
  try { S.themeTransition?.skipTransition?.(); } catch {}
  S.themeTransition = null;
  clearTimeout(S.themeFadeTimer);
  root.classList.remove('theme-fade');
  const set = () => root.setAttribute('data-look', look);
  if (reducedMotion()) return set();
  if (typeof document.startViewTransition === 'function') {
    try {
      const tr = document.startViewTransition(set);
      S.themeTransition = tr;
      tr?.finished?.finally(() => { if (S.themeTransition === tr) S.themeTransition = null; }).catch(() => {});
      return;
    } catch {}
  }
  root.classList.add('theme-fade');
  set();
  S.themeFadeTimer = setTimeout(() => { S.themeFadeTimer = null; root.classList.remove('theme-fade'); }, 200);
}

function setThemeLook(id, opts = {}) {
  const t = themeById(id);
  let mode = (opts.mode === 'light' || opts.mode === 'dark') ? opts.mode : S.mode;
  if (!lookSupportsMode(t.id, mode)) mode = mode === 'light' ? 'dark' : 'light';
  S.mode = mode;
  S.theme = t.id;
  document.documentElement.setAttribute('data-mode', mode);
  if (opts.save !== false) { storeSet(KEYS.mode, mode); storeSet(KEYS.theme, t.id); }
  storeSet(mode === 'light' ? KEYS.light : KEYS.dark, t.id);
  applyLookAttribute(t.id);
  syncThemeUI();
}

function setThemeMode(mode, save = true) {
  if (mode !== 'light' && mode !== 'dark') return;
  S.mode = mode;
  document.documentElement.setAttribute('data-mode', mode);
  if (save) { storeSet(KEYS.mode, mode); storeSet(mode === 'light' ? KEYS.light : KEYS.dark, S.theme); }
  syncThemeUI();
}

function toggleThemeMode() {
  const target = S.mode === 'light' ? 'dark' : 'light';
  const cur = themeById(S.theme);
  const nextId = lookSupportsMode(cur.id, target) ? cur.id : partnerLookId(cur.id, target);
  if (nextId !== cur.id) setThemeLook(nextId, { save: true, mode: target });
  else setThemeMode(target, true);
  showThemeToast(themeById(S.theme).name);
}

function showThemeToast(name) {
  const el = $('#theme-toast');
  if (!el) return;
  el.textContent = name;
  el.hidden = false;
  clearTimeout(S.themeToastTimer);
  S.themeToastTimer = setTimeout(() => { el.hidden = true; }, 1000);
}

function stepTheme(delta) {
  const idx = THEMES.findIndex((t) => t.id === S.theme);
  const next = THEMES[(idx + delta + THEMES.length) % THEMES.length];
  setThemeLook(next.id, { save: true });
  showThemeToast(next.name);
}

function closeThemeMenu(restore) {
  S.themeMenuOpen = false;
  const menu = $('[data-theme-menu]');
  const btn = $('[data-theme-toggle]');
  if (menu) menu.hidden = true;
  btn?.setAttribute('aria-expanded', 'false');
  if (restore) btn?.focus();
}

function openThemeMenu() {
  const menu = $('[data-theme-menu]');
  const btn = $('[data-theme-toggle]');
  if (!menu || !btn) return;
  S.themeMenuOpen = true;
  menu.hidden = false;
  btn.setAttribute('aria-expanded', 'true');
  $(`[data-theme-item="${S.theme}"]`, menu)?.focus({ preventScroll: true });
}

function initThemeUI() {
  S.theme = themeById(document.documentElement.getAttribute('data-look') || 'console').id;
  S.mode = document.documentElement.getAttribute('data-mode') === 'light' ? 'light' : 'dark';
  const menu = $('[data-theme-menu]');
  if (menu && !menu.children.length) {
    const groups = [
      ['light', 'Light', THEMES.filter((t) => t.light)],
      ['dark', 'Dark', THEMES]
    ];
    const frag = document.createDocumentFragment();
    for (const [key, label, list] of groups) {
      const g = h('div', { class: 'theme-group', role: 'group', 'aria-label': label },
        h('div', { class: 'theme-group-k', text: label }));
      for (const t of list) {
        const item = h('button', {
          class: 'theme-item', type: 'button', role: 'menuitemradio',
          'aria-checked': String(t.id === S.theme && key === S.mode),
          'data-theme-item': t.id, 'data-theme-group-mode': key, 'data-focus': `theme-${key}-${t.id}`
        }, h('span', { class: 'theme-item-name', text: t.name }), themeDots(t.id));
        item.addEventListener('click', () => setThemeLook(t.id, { save: true, mode: key }));
        g.appendChild(item);
      }
      frag.appendChild(g);
    }
    menu.replaceChildren(frag);
    menu.addEventListener('keydown', (e) => {
      const items = $$('[data-theme-item]', menu);
      const cur = items.indexOf(document.activeElement);
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault();
        if (items.length) items[cur < 0 ? 0 : (cur + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length].focus();
      } else if (e.key === 'Home' || e.key === 'End') {
        e.preventDefault();
        if (items.length) items[e.key === 'Home' ? 0 : items.length - 1].focus();
      } else if (e.key === 'Escape') {
        e.preventDefault();
        closeThemeMenu(true);
      }
    });
  }
  $('[data-theme-mode-toggle]')?.addEventListener('click', (e) => { e.preventDefault(); toggleThemeMode(); });
  syncThemeUI();
  window.matchMedia('(prefers-color-scheme: light)')?.addEventListener?.('change', (e) => {
    if (!storeGet(KEYS.mode)) setThemeMode(e.matches ? 'light' : 'dark', false);
  });
}

/* ---------- formatting and markdown ---------- */

function safeUrl(u) {
  if (typeof u !== 'string') return null;
  const s = u.trim();
  if (!/^https?:\/\//i.test(s)) return null;
  try { const p = new URL(s); return (p.protocol === 'http:' || p.protocol === 'https:') ? p.href : null; } catch { return null; }
}

function placeName(url) {
  if (!url) return '';
  try {
    const host = new URL(url).hostname.replace(/^www\./i, '');
    return /(^|\.)github\.com$/i.test(host) ? 'GitHub' : /(^|\.)slack\.com$/i.test(host) ? '' : host;
  } catch { return ''; }
}

const fmtCost = (n) => '$' + Number(n).toFixed(2);
const fmtTime = (ts) => (ts ? new Date(ts * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false }) : '');
const fmtFull = (ts) => (ts ? new Date(ts * 1000).toLocaleString([], { weekday: 'short', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', hour12: false }) : '');
const fmtAge = (ts) => {
  if (!ts) return '';
  const d = Math.max(0, Math.floor(Date.now() / 1000) - ts);
  return d < 60 ? 'now' : d < 3600 ? Math.floor(d / 60) + 'm' : d < 86400 ? Math.floor(d / 3600) + 'h' : Math.floor(d / 86400) + 'd';
};
const fmtClock = (sec) => {
  const s = Math.max(0, Math.floor(sec)), m = Math.floor(s / 60), ss = String(s % 60).padStart(2, '0');
  return m < 60 ? `${m}:${ss}` : `${Math.floor(m / 60)}:${String(m % 60).padStart(2, '0')}:${ss}`;
};
const fmtDuration = (sec) => {
  const s = Math.max(0, Math.floor(sec));
  if (s < 60) return s + 's';
  if (s < 3600) return Math.floor(s / 60) + 'm' + String(s % 60).padStart(2, '0') + 's';
  return Math.floor(s / 3600) + 'h' + String(Math.floor((s % 3600) / 60)).padStart(2, '0') + 'm';
};

function stripStaleConflict(text) {
  if (typeof text !== 'string') return '';
  const out = text.replace(STALE_CONFLICT_RE, '').replace(/\s+/g, ' ').trim();
  return /^(Update failed|Conflict fix failed|Conflict failed):?$/i.test(out) ? '' : out;
}

function mdInline(text, opts = {}) {
  const depth = opts.depth || 0, allowLinks = opts.allowLinks !== false;
  const frag = document.createDocumentFragment();
  const src = String(text ?? '');
  if (depth > 6) { frag.appendChild(document.createTextNode(src)); return frag; }
  let i = 0, buf = '';
  const flush = () => { if (buf) { frag.appendChild(document.createTextNode(buf)); buf = ''; } };
  while (i < src.length) {
    const ch = src[i];
    if (ch === '`') {
      const end = src.indexOf('`', i + 1);
      if (end !== -1) { flush(); frag.appendChild(h('code', { class: 'md-ic', text: src.slice(i + 1, end) })); i = end + 1; continue; }
    }
    if (src.startsWith('**', i) || src.startsWith('__', i)) {
      const end = src.indexOf(src.slice(i, i + 2), i + 2);
      if (end > i + 2) {
        flush();
        frag.appendChild(h('strong', null, mdInline(src.slice(i + 2, end), { ...opts, depth: depth + 1 })));
        i = end + 2;
        continue;
      }
    }
    if (ch === '*' || ch === '_') {
      const wordUnder = ch === '_' && /[A-Za-z0-9]/.test(src[i - 1] || ' ') && /[A-Za-z0-9]/.test(src[i + 1] || ' ');
      const end = src.indexOf(ch, i + 1);
      if (!wordUnder && end > i + 1 && src[end + 1] !== ch) {
        flush();
        frag.appendChild(h('em', null, mdInline(src.slice(i + 1, end), { ...opts, depth: depth + 1 })));
        i = end + 1;
        continue;
      }
    }
    if (ch === '[') {
      const close = src.indexOf(']', i + 1);
      const endP = close !== -1 && src[close + 1] === '(' ? src.indexOf(')', close + 2) : -1;
      if (endP !== -1) {
        const label = src.slice(i + 1, close), rawUrl = src.slice(close + 2, endP).trim();
        const href = safeUrl(rawUrl);
        flush();
        const inner = mdInline(label, { ...opts, depth: depth + 1 });
        if (allowLinks && href) frag.appendChild(h('a', { href, target: '_blank', rel: 'noopener noreferrer' }, inner));
        else { frag.appendChild(inner); frag.appendChild(document.createTextNode(` (${rawUrl})`)); }
        i = endP + 1;
        continue;
      }
    }
    buf += ch;
    i++;
  }
  flush();
  return frag;
}

function mdBlocks(text, depth = 0) {
  const frag = document.createDocumentFragment();
  const lines = String(text ?? '').replace(/\r\n?/g, '\n').split('\n');
  let i = 0, para = [];
  const flushPara = () => {
    if (!para.length) return;
    const p = document.createElement('p');
    para.forEach((line, idx) => { if (idx) p.appendChild(document.createElement('br')); p.appendChild(mdInline(line)); });
    frag.appendChild(p);
    para = [];
  };
  while (i < lines.length) {
    const line = lines[i];
    if (!line.trim()) { flushPara(); i++; continue; }
    const fence = line.match(/^\s*(`{3,}|~{3,})\s*([\w-]*)\s*$/);
    if (fence) {
      flushPara();
      const body = [];
      for (i++; i < lines.length; i++) {
        const c = lines[i].match(/^\s*(`{3,}|~{3,})\s*$/);
        if (c && c[1][0] === fence[1][0] && c[1].length >= fence[1].length) { i++; break; }
        body.push(lines[i]);
      }
      frag.appendChild(h('pre', { class: 'md-pre' }, h('code', { 'data-lang': fence[2] || null, text: body.join('\n') })));
      continue;
    }
    const hd = line.match(/^\s{0,3}(#{1,6})\s+(.*)$/);
    if (hd) {
      flushPara();
      frag.appendChild(h('h' + Math.min(4, Math.max(1, hd[1].length)), { class: 'md-h' }, mdInline(hd[2].replace(/\s+#+\s*$/, ''))));
      i++; continue;
    }
    if (/^\s{0,3}([-*_])(\s*\1){2,}\s*$/.test(line)) { flushPara(); frag.appendChild(document.createElement('hr')); i++; continue; }
    if (/^\s{0,3}>\s?/.test(line)) {
      flushPara();
      const q = [];
      while (i < lines.length && /^\s{0,3}>\s?/.test(lines[i])) q.push(lines[i++].replace(/^\s{0,3}>\s?/, ''));
      frag.appendChild(h('blockquote', null, depth >= 4 ? h('p', null, mdInline(q.join(' '))) : mdBlocks(q.join('\n'), depth + 1)));
      continue;
    }
    if (/^(\s*)([-*+]|\d+[.)])\s+(.*)$/.test(line)) {
      flushPara();
      const raw = [];
      while (i < lines.length) {
        const m = lines[i].match(/^(\s*)([-*+]|\d+[.)])\s+(.*)$/);
        if (m) raw.push({ indent: Math.min(m[1].length, 12), ordered: /\d/.test(m[2]), text: m[3] });
        else if (!lines[i].trim()) break;
        else if (/^\s+/.test(lines[i])) raw.push({ cont: true, indent: Math.min(lines[i].match(/^\s*/)[0].length, 12), line: lines[i] });
        else break;
        i++;
      }
      const buildList = (start, base, d) => {
        const el = document.createElement(raw[start].ordered ? 'ol' : 'ul');
        let k = start;
        while (k < raw.length) {
          const it = raw[k];
          if (it.cont) { k++; continue; }
          if (it.indent < base) break;
          if (it.indent > base) {
            if (d < 5 && el.lastChild) { const sub = buildList(k, it.indent, d + 1); el.lastChild.appendChild(sub.el); k = sub.next; }
            else k++;
            continue;
          }
          let txt = it.text;
          for (k++; k < raw.length && raw[k].cont && raw[k].indent > base; k++) txt += ' ' + raw[k].line.trim();
          el.appendChild(h('li', null, mdInline(txt)));
        }
        return { el, next: k };
      };
      frag.appendChild(buildList(0, raw[0].indent, 0).el);
      continue;
    }
    para.push(line.trim());
    i++;
  }
  flushPara();
  return frag;
}

const mdEl = (tag, cls, text, block) => h(tag, { class: cls || null }, block ? mdBlocks(text) : mdInline(text));

/* ---------- domain helpers ---------- */

const baseBranch = () => (S.settings?.base_branch?.trim?.() || S.data?.base_branch || 'main');
const findTicket = (n) => (S.data && n != null ? S.data.tickets.find((t) => t.number === Number(n)) || null : null);
const isClearedHidden = (n) => S.hiddenCleared.has(Number(n));
const hasStartedBy = () => !!S.data?.tickets.some((t) => !!t.started_by);
const mineActive = () => S.mineOnly && !!S.data?.me && hasStartedBy();
const matchesMine = (t) => !mineActive() || String(t.started_by || '').toLowerCase() === S.data.me.toLowerCase();
const isActiveTicket = (t) => !!t && (t.status === 'running' || t.status === 'queued');
const isMergeStatus = (t) => !!t && (t.status === 'pr_open' || t.status === 'waiting_ci');
const mergeShaReady = (t) => !!(t && typeof t.head_sha === 'string' && t.head_sha.trim());
const hasOpenPr = (t) => !!t && (Number(t.pr_number || 0) > 0 || !!t.pr_url || ['pr_open', 'waiting_ci', 'merging'].includes(t.status));
const visibleMergeNote = (t) => stripStaleConflict(typeof t?.merge_note === 'string' ? t.merge_note : '');
const isStillCheckingNote = (t) => /still checking/i.test(visibleMergeNote(t));
const isMergingQueue = (t) => !!t && (t.status === 'merging' || t.group === 'merging' || Number(t.queue_position || 0) > 0);
const queueStepLabel = (t) => (t?.queue_step === 'waiting_ci' ? 'Waiting for CI' : 'Merging');
const isFixingCi = (t) => !!t && (t.status === 'running' || t.status === 'queued') && (Number(t.ci_attempt || 0) > 0 || t.ci === 'failed');
const isWaitingCi = (t) => !!t && !isFixingCi(t) && (t.status === 'waiting_ci' || t.group === 'ci' || (t.status === 'pr_open' && (t.ci === 'running' || t.ci === 'requested')));
const ciSince = (t) => {
  if (!t) return 0;
  for (const k of ['ci_started_at', 'ci_since', 'ci_at', 'ci_updated_at']) if (Number(t[k]) > 0) return Number(t[k]);
  return 0;
};

function hasMergeConflict(t) {
  if (!t) return false;
  if (typeof t.conflict === 'boolean') return t.conflict;
  const note = visibleMergeNote(t);
  return /onflict/i.test(note) && !/checking for conflicts/i.test(note);
}

function stillCheckingInfo(t, nowMs = Date.now()) {
  if (!t || t.status !== 'pr_open' || !mergeShaReady(t) || t.can_merge !== false || !isStillCheckingNote(t)) {
    return { active: false, grace: false };
  }
  let rec = S.mergeCheckSeen.get(t.number);
  if (!rec || rec.sha !== t.head_sha) {
    if (rec?.timer) clearTimeout(rec.timer);
    rec = { sha: t.head_sha, since: nowMs, timer: setTimeout(() => { if (S.route === 'inbox' && S.data) renderInbox({ preserve: true }); }, 20050) };
    S.mergeCheckSeen.set(t.number, rec);
  }
  return { active: true, grace: nowMs - rec.since < 20000 };
}

function mergeChecking(t) {
  if (!t || !isMergeStatus(t) || t.can_merge === true || t.conflict === true) return false;
  const note = visibleMergeNote(t);
  if (/checking for conflicts/i.test(note)) return true;
  if (isStillCheckingNote(t)) return !stillCheckingInfo(t).grace;
  return mergeShaReady(t) && t.can_merge === false && !hasMergeConflict(t) && !note && t.conflict == null;
}

const mergeCanArm = (t) => !!t && isMergeStatus(t) && mergeShaReady(t) && (t.can_merge !== false || stillCheckingInfo(t).grace);

function ciEffective(t) {
  const raw = t?.ci ? String(t.ci) : 'none';
  const checkPending = !!t?.check?.pending;
  const waiting = t?.status === 'waiting_ci';
  let state = 'none';
  if (waiting || checkPending || raw === 'running' || raw === 'requested') state = 'running';
  else if (raw === 'passed' || raw === 'failed' || raw === 'not_run') state = raw;
  const labels = {
    none: 'No CI in this repo', no_ci: 'No CI in this repo', not_run: 'CI has not run',
    requested: 'CI requested', running: 'CI running', passed: 'CI passed',
    failed: 'CI failed', unknown: 'CI status unknown'
  };
  const label = state === 'running'
    ? (raw === 'requested' && !waiting && !checkPending ? 'CI requested' : 'CI running')
    : (labels[state] || labels[raw] || '');
  return { raw, state, checkPending, waiting, label };
}

function displayGroup(t) {
  if (isMergingQueue(t)) return 'merging';
  if (isWaitingCi(t)) return 'ci';
  return (t && ['needs', 'working', 'done'].includes(t.group)) ? t.group : (t?.group || 'needs');
}

function groupRows(tickets, key) {
  const list = tickets.filter((t) => displayGroup(t) === key);
  if (key === 'merging') return list.sort((a, b) => (Number(a.queue_position || 9999) - Number(b.queue_position || 9999)) || ((a.queued_at || 0) - (b.queued_at || 0)));
  if (key === 'working') {
    const rank = (s) => (s === 'running' ? 0 : s === 'queued' ? 1 : 2);
    return list.sort((a, b) => (rank(a.status) - rank(b.status)) || ((b.updated_at || 0) - (a.updated_at || 0)));
  }
  if (key === 'ci' || key === 'done') return list.sort((a, b) => (b.updated_at || 0) - (a.updated_at || 0));
  return list;
}

function counts(tickets) {
  const c = { needs: 0, merging: 0, ci: 0, working: 0, done: 0, running: 0, queued: 0, waiting: 0 };
  for (const t of tickets) {
    const g = displayGroup(t);
    if (c[g] !== undefined) c[g]++;
    if (t.status === 'running') c.running++;
    if (t.status === 'queued') c.queued++;
    if (isWaitingCi(t)) c.waiting++;
  }
  return c;
}

function visibleTickets() {
  if (!S.data) return [];
  const all = S.data.tickets.filter((t) => !isClearedHidden(t.number) && matchesMine(t));
  const out = [];
  for (const g of GROUPS) for (const t of all) if (displayGroup(t) === g) out.push(t);
  for (const t of all) if (!GROUPS.includes(displayGroup(t))) out.push(t);
  return out;
}

function pickDefault() {
  const all = S.data ? S.data.tickets.filter((t) => !isClearedHidden(t.number)) : [];
  return (all.find((t) => displayGroup(t) === 'needs') || all[0])?.number ?? null;
}

function changeCounts(t) {
  if (!t || t.additions == null || t.deletions == null) return null;
  const add = Number(t.additions), del = Number(t.deletions);
  return Number.isFinite(add) && Number.isFinite(del) ? { add, del } : null;
}

const buildCiMark = (state) => h('span', { class: 'ci-mark is-' + state, 'aria-hidden': 'true' });

function statusIconName(status) {
  if (status === 'pr_open' || status === 'waiting_ci') return 'prOpen';
  if (status === 'merged' || status === 'merging') return 'merged';
  if (status === 'closed') return 'closedPr';
  if (status === 'no_pr') return 'noPr';
  return ICONS[status] ? status : 'question';
}

function statusIcon(t, withHidden) {
  const updating = t.updating === true;
  const conflict = hasMergeConflict(t) && !updating;
  const fixing = isFixingCi(t) && !updating && !conflict;
  const attempt = Number(t.ci_attempt || 0);
  const ci = ciEffective(t);
  const showCi = !updating && !conflict && !fixing && isMergeStatus(t) && ['running', 'passed', 'failed'].includes(ci.state);
  const branch = baseBranch();
  let word = STATUS_WORD[t.status] || t.status || 'unknown';
  if (updating) word = 'Updating with ' + branch;
  else if (conflict) word = 'Conflicts with ' + branch;
  else if (isMergingQueue(t)) word = 'Merging · ' + ordinal(t.queue_position) + ' in line';
  else if (fixing) word = 'Fixing CI' + (attempt > 1 ? ', try ' + attempt : '');
  else if (t.status === 'waiting_ci') word = 'Waiting for CI';
  else if (t.status === 'pr_open') {
    word = 'PR open' + (t.unfinished ? ', unfinished' : '') + (showCi && ci.label ? ', ' + ci.label : '') + (t.behind === true ? ', Behind ' + branch : '');
  }
  const svg = icon(conflict ? 'prOpen' : statusIconName(t.status), 16);
  svg.classList.add('status-svg');
  if (t.status === 'running') svg.classList.add('is-spinning');
  return h('span', {
    class: 'status-ico' + (conflict ? ' is-conflict' : '') + (updating ? ' is-updating' : '') + (showCi && ci.state === 'failed' ? ' is-ci-failed' : ''),
    'data-state': conflict ? 'conflict' : t.status, 'data-key': 'status-ico', title: word
  },
    svg,
    conflict && h('span', { class: 'status-mark', 'aria-hidden': 'true' }),
    updating && h('span', { class: 'status-ring', 'aria-hidden': 'true' }),
    showCi && buildCiMark(ci.state),
    withHidden && h('span', { class: 'sr-only', text: word })
  );
}

function visibleTimelineItems(t) {
  if (!Array.isArray(t?.timeline)) return [];
  return t.timeline
    .map((ev, i) => ({ ...ev, _i: i, text: stripStaleConflict(ev.text || '') }))
    .filter((ev) => ev.text)
    .sort((a, b) => (Number(b.at || 0) - Number(a.at || 0)) || (b._i - a._i));
}

function mergeQueueFailure(t) {
  if (!t || t.status !== 'pr_open') return '';
  const newest = visibleTimelineItems(t)[0];
  const text = String(newest?.text || '');
  return text.startsWith('Merge queue: ') ? text.slice(13).trim() : '';
}

function mergeFailureWords(raw) {
  const s = String(raw || '');
  if (/fatal:|MERGE_HEAD/i.test(s)) return { text: "the factory couldn't update this branch with main. Click Merge PR to try again.", raw: s };
  if (/The branch changed since you looked/i.test(s)) return { text: 'this PR changed after you clicked. Look again, then click Merge PR.', raw: s };
  return { text: s, raw: s };
}

/* ---------- quick switcher ---------- */

const quickHintText = () => (/Mac|iPhone|iPad|iPod/i.test((navigator.platform || '') + ' ' + (navigator.userAgent || '')) ? '⌘K' : 'Ctrl K');
const quickInputEl = () => $('#quick-input');
const quickOverlayEl = () => $('[data-quick-overlay]');
const allIndices = (str) => Array.from({ length: String(str).length }, (_, i) => i);

function quickFuzzy(query, text) {
  const q = String(query || '').toLowerCase(), s = String(text || '').toLowerCase();
  if (!q) return { score: 0, indices: [] };
  let qi = 0, score = 0, last = -1;
  const indices = [];
  for (let i = 0; i < s.length && qi < q.length; i++) {
    if (s[i] !== q[qi]) continue;
    indices.push(i);
    score += 1 + (i === last + 1 ? 2 : 0) + (i === 0 ? 3 : 0) + (i > 0 && /[\s#\-_/]/.test(s[i - 1]) ? 2 : 0);
    last = i;
    qi++;
  }
  return qi < q.length ? null : { score: score - (s.length - q.length) * 0.01 - indices[0] * 0.05, indices };
}

function quickHighlight(text, indices) {
  const frag = document.createDocumentFragment(), set = new Set(indices || []);
  let buf = '';
  const flush = () => { if (buf) { frag.appendChild(document.createTextNode(buf)); buf = ''; } };
  for (let i = 0; i < text.length; i++) {
    if (set.has(i)) { flush(); frag.appendChild(h('span', { class: 'quick-hl', text: text[i] })); }
    else buf += text[i];
  }
  flush();
  return frag;
}

function parseGithubRef(input) {
  const raw = String(input || '').trim();
  if (!raw || (!/github\.com\//i.test(raw) && !/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+\/(?:issues|pull|pulls)\/\d+/i.test(raw))) return null;
  const m = raw.replace(/^https?:\/\//i, '').replace(/^www\./i, '').match(/^github\.com\/([A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+)\/(issues|pull|pulls)\/(\d+)(?:[/?#].*)?$/i);
  return m ? { repo: m[1], kind: m[2].toLowerCase() === 'issues' ? 'issue' : 'pull', number: Number(m[3]) } : null;
}

function quickTicketsEmpty() {
  const all = S.data ? S.data.tickets.filter((t) => !isClearedHidden(t.number)) : [];
  const seen = new Set(), out = [];
  for (const g of GROUPS) {
    const rows = g === 'done' ? groupRows(all, g).slice(0, 10) : groupRows(all, g);
    for (const t of rows) if (!seen.has(t.number)) { seen.add(t.number); out.push(t); }
  }
  return out;
}

function quickCommandsList() {
  const cmds = [
    ['cmd-inbox', 'Inbox', 'inbox', () => navigateInbox()],
    ['cmd-merging', 'Merging', 'merged', () => setFilter('merging')],
    ['cmd-ci', 'Waiting on CI', 'prOpen', () => setFilter('ci')],
    ['cmd-working', 'Working', 'play', () => setFilter('working')],
    ['cmd-done', 'Done', 'check', () => setFilter('done')]
  ];
  if (S.data?.role === 'admin') cmds.push(['cmd-admin', 'Admin', 'sliders', () => navigateAdmin()]);
  if (!isViewer()) cmds.push(['cmd-clear-finished', 'Clear finished', 'checkAll', () => clearFinished()]);
  if (S.data?.role === 'admin') cmds.push(['cmd-pause', S.data.paused ? 'Resume' : 'Pause', S.data.paused ? 'play' : 'pause', () => doPauseToggle()]);
  if (hasStartedBy()) cmds.push(['cmd-mine', S.mineOnly ? 'Show all' : 'Show mine', 'ticket', () => { S.mineOnly = !S.mineOnly; storeSet(KEYS.mine, S.mineOnly ? '1' : '0'); renderInbox({ preserve: true }); }]);
  cmds.push(['cmd-theme-mode', S.mode === 'light' ? 'Switch to dark' : 'Switch to light', S.mode === 'light' ? 'moon' : 'sun', () => toggleThemeMode()]);
  cmds.push(['cmd-theme', 'Change theme', 'theme', null]);
  const t = S.selected != null ? findTicket(S.selected) : null;
  if (t) {
    const prUrl = safeUrl(t.pr_url) || safeUrl(t.next?.url);
    if (t.status === 'pr_open' && prUrl) cmds.push(['cmd-review', 'Review PR' + (t.pr_number ? ' #' + t.pr_number : ''), 'prOpen', () => { try { window.open(prUrl, '_blank', 'noopener,noreferrer'); } catch {} }]);
    if (t.status === 'pr_open' && mergeShaReady(t) && t.can_merge !== false && !S.mergePending.has(t.number)) {
      cmds.push(['cmd-merge', 'Merge PR', 'prOpen', () => { armMerge(t); $(`[data-focus="merge-${t.number}"]`)?.focus({ preventScroll: true }); }]);
    }
    if (t.can_retry) cmds.push(['cmd-retry', 'Retry', 'retry', () => doRetry(t.number)]);
    if (t.can_stop) cmds.push(['cmd-stop', 'Stop', 'stop', () => doStop(t.number)]);
  }
  return cmds.map(([id, label, ico, run]) => ({ id, label, icon: ico, run }));
}

function quickMatchTicket(q, t) {
  const mt = quickFuzzy(q, t.title || '(untitled)');
  const mn = quickFuzzy(q, '#' + t.number);
  let best = mt ? { score: mt.score, titleIndices: mt.indices, numIndices: [] } : null;
  if (mn && (!best || mn.score + 0.5 > best.score)) best = { score: mn.score + 0.5, titleIndices: [], numIndices: mn.indices, prMatch: false };
  if (Number(t.pr_number) > 0) {
    const mp = quickFuzzy(q, '#' + t.pr_number);
    if (mp && (!best || mp.score + 0.4 > best.score)) best = { score: mp.score + 0.4, titleIndices: [], numIndices: [], prMatch: true, prIndices: mp.indices };
  }
  return best;
}

function computeQuickItems() {
  const q = S.quick.query.trim();
  if (S.quick.mode === 'theme') {
    const list = THEMES.map((t) => ({ kind: 'theme', id: 'theme-' + t.id, label: t.name, theme: t }));
    if (!q) return list;
    return list.map((it) => { const m = quickFuzzy(q, it.label); return m ? { ...it, match: m } : null; })
      .filter(Boolean).sort((a, b) => b.match.score - a.match.score);
  }
  const all = S.data ? S.data.tickets.filter((t) => !isClearedHidden(t.number)) : [];
  const tItem = (t, match, exact) => ({ kind: 'ticket', id: 't-' + t.number, label: t.title || '(untitled)', ticket: t, match, exact });
  if (!q) {
    return [
      ...quickTicketsEmpty().map((t) => tItem(t)),
      ...quickCommandsList().map((c) => ({ kind: 'command', id: c.id, label: c.label, command: c }))
    ];
  }
  const ref = parseGithubRef(q);
  if (ref) {
    const repo = String(S.data?.repo || '');
    if (!repo || ref.repo.toLowerCase() !== repo.toLowerCase()) return [{ kind: 'notice', id: 'notice-other-repo', label: 'Not this repo' }];
    const find = (k) => all.find((t) => Number(t[k]) === ref.number);
    const ticket = ref.kind === 'pull' ? (find('pr_number') || find('number')) : (find('number') || find('pr_number'));
    if (ticket) {
      const prMatch = Number(ticket.number) !== ref.number && Number(ticket.pr_number) === ref.number;
      const match = prMatch ? { titleIndices: [], numIndices: [], prMatch: true, prIndices: allIndices('#' + ticket.pr_number) }
        : { titleIndices: [], numIndices: allIndices('#' + ticket.number), prMatch: false };
      return [tItem(ticket, match, true)];
    }
    const url = `https://github.com/${repo}/${ref.kind === 'pull' ? 'pull' : 'issues'}/${ref.number}`;
    return [{ kind: 'missing', id: 'missing-' + ref.number, label: `#${ref.number} isn't in the factory. Open on GitHub`, url }];
  }
  const numMatch = q.match(/^#?(\d+)$/);
  if (numMatch) {
    const num = Number(numMatch[1]);
    const exact = [
      ...all.filter((t) => Number(t.number) === num).map((t) => tItem(t, { titleIndices: [], numIndices: allIndices('#' + t.number), prMatch: false }, true)),
      ...all.filter((t) => Number(t.pr_number) === num && Number(t.number) !== num).map((t) => tItem(t, { titleIndices: [], numIndices: [], prMatch: true, prIndices: allIndices('#' + t.pr_number) }, true))
    ];
    if (exact.length) return exact;
  }
  const tMatches = all.map((t) => { const m = quickMatchTicket(q, t); return m ? tItem(t, m) : null; }).filter(Boolean).sort((a, b) => b.match.score - a.match.score);
  const cMatches = quickCommandsList().map((c) => { const m = quickFuzzy(q, c.label); return m ? { kind: 'command', id: c.id, label: c.label, command: c, match: m } : null; }).filter(Boolean).sort((a, b) => b.match.score - a.match.score);
  return [...tMatches, ...cMatches];
}

function quickItemContent(it) {
  if (it.kind === 'ticket') {
    const numBase = '#' + it.ticket.number;
    let numText = numBase, numIdx = it.match?.numIndices || [];
    if (it.match?.prMatch && Number(it.ticket.pr_number) > 0) {
      const prStr = '#' + it.ticket.pr_number;
      numText = `${numBase} · PR ${prStr}`;
      const off = numText.indexOf(prStr, numBase.length);
      numIdx = (it.match.prIndices || []).map((i) => i + off);
    }
    return [statusIcon(it.ticket, false), h('span', { class: 'quick-item-title' }, quickHighlight(it.ticket.title || '(untitled)', it.match?.titleIndices)), h('span', { class: 'quick-item-num' }, quickHighlight(numText, numIdx))];
  }
  if (it.kind === 'theme') return [themeDots(it.theme.id, 'theme-dots quick-dots'), h('span', { class: 'quick-item-title' }, quickHighlight(it.theme.name, it.match?.indices)), h('span', { class: 'quick-item-num', text: it.theme.light ? 'Light' : 'Dark' })];
  const ico = it.kind === 'missing' ? 'external' : it.kind === 'notice' ? 'x' : (it.command.icon || 'arrowRight');
  const title = it.kind === 'command' ? quickHighlight(it.label, it.match?.indices) : it.label;
  return [h('span', { class: 'quick-item-ico' }, icon(ico, 16)), h('span', { class: 'quick-item-title' }, title)];
}

function renderQuick() {
  const input = quickInputEl(), list = $('#quick-list');
  if (!input || !list) return;
  const items = computeQuickItems();
  S.quick.items = items;
  S.quick.active = Math.max(0, Math.min(S.quick.active, Math.max(0, items.length - 1)));
  list.replaceChildren();
  if (!items.length) {
    list.appendChild(h('div', { class: 'quick-empty', text: 'No matches' }));
    input.removeAttribute('aria-activedescendant');
    return;
  }
  const frag = document.createDocumentFragment();
  items.forEach((it, idx) => {
    const opt = h('div', {
      class: 'quick-item' + (idx === S.quick.active ? ' is-active' : '') + (it.exact ? ' is-exact' : '') + (it.kind === 'notice' ? ' is-notice' : ''),
      id: 'quick-opt-' + idx, role: 'option', 'aria-selected': String(idx === S.quick.active), 'data-quick-index': String(idx)
    }, ...quickItemContent(it));
    opt.addEventListener('mousedown', (e) => e.preventDefault());
    opt.addEventListener('click', () => chooseQuick(idx));
    frag.appendChild(opt);
  });
  list.appendChild(frag);
  input.setAttribute('aria-activedescendant', 'quick-opt-' + S.quick.active);
  $('.quick-item.is-active', list)?.scrollIntoView({ block: 'nearest' });
}

function moveQuick(delta) {
  const n = S.quick.items.length;
  if (!n) return;
  const next = (S.quick.active + delta + n) % n;
  S.quick.active = next;
  const list = $('#quick-list');
  if (!list) return;
  $$('.quick-item', list).forEach((el, i) => {
    el.classList.toggle('is-active', i === next);
    el.setAttribute('aria-selected', String(i === next));
  });
  quickInputEl()?.setAttribute('aria-activedescendant', 'quick-opt-' + next);
  $('.quick-item.is-active', list)?.scrollIntoView({ block: 'nearest' });
}

function chooseQuick(idx) {
  const it = S.quick.items[idx];
  if (!it || it.kind === 'notice') return;
  if (it.kind === 'command' && it.command.id === 'cmd-theme') {
    Object.assign(S.quick, { mode: 'theme', query: '', active: 0 });
    const input = quickInputEl();
    if (input) { input.value = ''; input.placeholder = 'Change theme'; }
    renderQuick();
    input?.focus({ preventScroll: true });
    return;
  }
  closeQuick();
  if (it.kind === 'missing') { try { window.open(it.url, '_blank', 'noopener,noreferrer'); } catch {} }
  else if (it.kind === 'ticket') {
    if (S.route !== 'inbox') { S.route = 'inbox'; $('.main-pane')?.classList.remove('is-admin'); updateNav(); }
    openTicket(it.ticket.number, true);
  } else if (it.kind === 'theme') setThemeLook(it.theme.id, { save: true });
  else it.command.run?.();
}

function handleQuickKey(e) {
  const mod = e.ctrlKey || e.metaKey;
  if (e.key === 'Escape') { e.preventDefault(); closeQuick(); }
  else if (e.key === 'Tab') { e.preventDefault(); quickInputEl()?.focus({ preventScroll: true }); }
  else if (e.key === 'ArrowDown' || (mod && !e.altKey && (e.key === 'n' || e.key === 'N'))) { e.preventDefault(); moveQuick(1); }
  else if (e.key === 'ArrowUp' || (mod && !e.altKey && (e.key === 'p' || e.key === 'P'))) { e.preventDefault(); moveQuick(-1); }
  else if (e.key === 'Enter') { e.preventDefault(); chooseQuick(S.quick.active); }
}

function openQuick() {
  if (S.quick.open) return;
  const overlay = quickOverlayEl(), input = quickInputEl();
  if (!overlay || !input) return;
  Object.assign(S.quick, { open: true, mode: 'tickets', query: '', active: 0, items: [], returnFocus: document.activeElement instanceof HTMLElement ? document.activeElement : null });
  input.value = '';
  input.placeholder = 'Jump to a ticket or command';
  overlay.hidden = false;
  renderQuick();
  input.focus({ preventScroll: true });
}

function closeQuick(restore = true) {
  if (!S.quick.open) return;
  S.quick.open = false;
  const overlay = quickOverlayEl();
  if (overlay) overlay.hidden = true;
  const rf = S.quick.returnFocus;
  S.quick.returnFocus = null;
  if (restore && rf?.isConnected) { try { rf.focus({ preventScroll: true }); } catch {} }
}

function initQuickUI() {
  const hint = quickHintText();
  $$('[data-quick-hint]').forEach((el) => { el.textContent = hint; });
  $('[data-quick-open]')?.addEventListener('click', (e) => { e.preventDefault(); if (S.route === 'admin') requestLeaveAdmin(); else openQuick(); });
  const overlay = quickOverlayEl();
  overlay?.addEventListener('click', (e) => { if (e.target === overlay) closeQuick(); });
  const input = quickInputEl();
  input?.addEventListener('input', () => { S.quick.query = input.value; S.quick.active = 0; renderQuick(); });
  document.addEventListener('focusin', (e) => { if (S.quick.open && !e.target.closest?.('.quick-panel')) quickInputEl()?.focus({ preventScroll: true }); });
}

/* ---------- shell and persistence ---------- */

function loadShelfState() {
  for (const [prop, key] of [['working', KEYS.shelfW], ['merging', KEYS.shelfM], ['ci', KEYS.shelfC]]) {
    S.shelves[prop] = storeGet(key) !== '0';
  }
}
function saveShelfState() {
  for (const [prop, key] of [['working', KEYS.shelfW], ['merging', KEYS.shelfM], ['ci', KEYS.shelfC]]) {
    storeSet(key, S.shelves[prop] ? '1' : '0');
  }
}
function toggleSidebar() {
  const shell = $('#app');
  if (!shell) return;
  const hidden = shell.classList.toggle('sidebar-hidden');
  storeSet(KEYS.sidebarH, hidden ? '1' : '0');
  const btn = $('[data-sidebar-toggle]');
  if (btn) btn.hidden = !hidden;
}
function initShellUI() {
  for (const [sel, name] of [['[data-icon-admin]', 'sliders'], ['[data-icon-search]', 'search'], ['[data-icon-logout]', 'logout']]) {
    $(sel)?.replaceChildren(icon(name, 16));
  }
  const shell = $('#app');
  if (!shell) return;
  const w = Number(storeGet(KEYS.sidebarW));
  if (Number.isFinite(w) && w >= 220 && w <= 440) shell.style.setProperty('--sidebar-w', w + 'px');
  if (storeGet(KEYS.sidebarH) === '1') shell.classList.add('sidebar-hidden');
  const showBtn = $('[data-sidebar-toggle]');
  if (showBtn) {
    showBtn.replaceChildren(icon('arrowRight', 16));
    showBtn.hidden = !shell.classList.contains('sidebar-hidden');
    showBtn.addEventListener('click', toggleSidebar);
  }
  const resizer = $('[data-side-resizer]');
  if (resizer) {
    const getW = () => parseFloat(getComputedStyle(shell).getPropertyValue('--sidebar-w')) || 280;
    const setW = (n) => shell.style.setProperty('--sidebar-w', Math.max(220, Math.min(440, n)) + 'px');
    resizer.addEventListener('pointerdown', (e) => {
      if (isMobile()) return;
      e.preventDefault();
      const sx = e.clientX, sw = getW();
      try { resizer.setPointerCapture(e.pointerId); } catch {}
      const move = (ev) => setW(sw + ev.clientX - sx);
      const up = (ev) => {
        for (const evName of ['pointermove', 'pointerup', 'pointercancel']) resizer.removeEventListener(evName, evName === 'pointermove' ? move : up);
        try { resizer.releasePointerCapture(ev.pointerId); } catch {}
        storeSet(KEYS.sidebarW, String(Math.round(getW())));
      };
      resizer.addEventListener('pointermove', move);
      resizer.addEventListener('pointerup', up);
      resizer.addEventListener('pointercancel', up);
    });
    resizer.addEventListener('keydown', (e) => {
      if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
      e.preventDefault();
      const n = Math.max(220, Math.min(440, getW() + (e.key === 'ArrowRight' ? 16 : -16)));
      setW(n);
      storeSet(KEYS.sidebarW, String(n));
    });
  }
  const sideMain = $('#side-main');
  sideMain?.addEventListener('scroll', () => { if (sideMain.offsetParent !== null) S.listScroll = sideMain.scrollTop; }, { passive: true });
}

const getWorkOpen = (t, run, isCur) => {
  const v = S.workOpen[workKey(t.number, run)];
  return typeof v === 'boolean' ? v : (!!isCur && t.status === 'running');
};
function applyWorkOpen(n, run, open) {
  $$('.work-line').forEach((line) => {
    if (Number(line.dataset.ticket) !== Number(n) || Number(line.dataset.workRun) !== Number(run)) return;
    line.classList.toggle('is-open', open);
    $('.work-toggle', line)?.setAttribute('aria-expanded', String(open));
    const body = $('.work-body', line), raw = $('.work-raw-toggle', line);
    if (body) body.hidden = !open;
    if (raw) raw.hidden = !open;
  });
}

/* ---------- chrome, API and SSE ---------- */

function updateChrome() {
  const d = S.data;
  if (!d) return;
  $$('[data-repo]').forEach((el) => { if (el.textContent !== (d.repo || '')) el.textContent = d.repo || ''; });
  const brand = $('.brand');
  if (brand && d.repo && brand.getAttribute('title') !== d.repo) brand.setAttribute('title', d.repo);
  $$('input[name="csrf"]').forEach((el) => { const v = d.csrf || ''; if (el.value !== v) el.value = v; });
  updateNav();
  const pill = $('.pill');
  if (pill) {
    const cts = counts(d.tickets), live = cts.running + cts.waiting + cts.merging, disc = !!S.stream.disconnected;
    const text = d.paused ? 'Paused' : disc ? 'reconnecting' : d.sync_delayed ? 'Sync delayed' : live ? 'Live' : 'Idle';
    const others = (d.online || []).filter((name) => name !== d.me);
    const title = (d.paused ? 'New work waits until you resume' : text) + (others.length ? ' · Online: ' + others.join(', ') : '');
    const cls = 'pill' + (d.paused ? ' hold' : disc || d.sync_delayed ? ' bad' : live ? ' live' : '');
    if (pill.textContent !== text) pill.textContent = text;
    if (pill.title !== title) pill.title = title;
    if (pill.getAttribute('aria-label') !== title) pill.setAttribute('aria-label', title);
    if (pill.className !== cls) pill.className = cls;
  }
  $$('[data-go="admin"], [data-action="pause"]').forEach((el) => { el.hidden = d.role !== 'admin'; });
  const pause = $('[data-action="pause"]');
  if (pause) {
    if (pause.disabled !== S.pausePending) pause.disabled = S.pausePending;
    const label = d.paused ? 'Resume' : 'Pause', state = d.paused ? 'resume' : 'pause';
    if (pause.title !== label) pause.title = label;
    if (pause.getAttribute('aria-label') !== label) pause.setAttribute('aria-label', label);
    if (pause.dataset.state !== state) { pause.dataset.state = state; pause.replaceChildren(icon(d.paused ? 'play' : 'pause', 16)); }
  }
  const lf = $('.logout-form');
  if (lf && !lf.hidden) lf.hidden = true;
}

function updateNav() {
  const onAdmin = S.route !== 'inbox';
  $$('[data-go="admin"]').forEach((a) => {
    a.classList.toggle('is-on', onAdmin);
    if (onAdmin) a.setAttribute('aria-current', 'page');
    else a.removeAttribute('aria-current');
  });
}

function updateDocTitle() {
  const t = S.selected != null ? findTicket(S.selected) : null;
  const title = S.route === 'admin' ? 'Admin · Teeny Tiny Factory'
    : (S.detailOpen && t) ? `#${t.number} ${t.title || ''} · Teeny Tiny Factory`
    : 'Decision inbox · Teeny Tiny Factory';
  if (document.title !== title) document.title = title;
}

function announceChange(prev, next) {
  if (S.route !== 'inbox') return;
  const prevMap = new Map(prev.tickets.map((t) => [t.number, t]));
  for (const t of next.tickets) {
    const p = prevMap.get(t.number);
    if (p && (p.status !== t.status || p.summary !== t.summary || p.run !== t.run || p.title !== t.title)) {
      return setSr(`Ticket #${t.number} updated: ${STATUS_WORD[t.status] || t.status}. ${t.summary || ''}`);
    }
  }
  if (prev.tickets.length !== next.tickets.length) return setSr(`Inbox updated. ${next.tickets.length} tickets.`);
  const a = counts(prev.tickets), b = counts(next.tickets);
  if (GROUPS.some((g) => a[g] !== b[g]) || prev.paused !== next.paused) {
    setSr(`Inbox updated. ${b.needs} need you, ${b.merging} merging, ${b.ci} waiting on CI, ${b.working} working, ${b.done} done.${next.paused ? ' New work is paused.' : ''}`);
  }
}

async function loadState(opts = {}) {
  try {
    const headers = (!opts.force && S.etag) ? { 'If-None-Match': S.etag } : {};
    const res = await fetch('/api/state', { headers, credentials: 'same-origin', cache: 'no-store' });
    if (res.status === 401) { location.href = '/login'; return false; }
    if (res.status === 304) return true;
    if (!res.ok) throw new Error('Server answered ' + res.status);
    const json = await res.json();
    const etag = res.headers.get('ETag');
    if (etag) S.etag = etag;
    const prev = S.data, prevSel = prev && S.selected != null ? prev.tickets.find((x) => x.number === S.selected) : null;
    S.data = json;
    reconcileMergeState();
    const nowSel = S.selected != null ? findTicket(S.selected) : null;
    if (nowSel?.status === 'question' && nowSel.can_answer === true && prevSel?.status !== 'question') S.focusAnswerPending = nowSel.number;
    if (typeof json.now === 'number') S.clockOffset = json.now - Date.now() / 1000;
    if (prev && !opts.initial) announceChange(prev, json);
    updateChrome();
    if (!opts.initial && (S.route === 'inbox' || S.route === 'admin')) renderInbox({ preserve: true });
    return true;
  } catch {
    if (opts.initial && S.route === 'inbox' && !S.data) renderLoadError();
    return false;
  }
}

async function postAction(url, params) {
  try {
    const body = params || new URLSearchParams();
    if (!body.has('csrf')) body.set('csrf', S.data?.csrf || '');
    const res = await fetch(url, {
      method: 'POST', body, credentials: 'same-origin', headers: { Accept: 'application/json' }
    });
    if (res.status === 401) {
      location.href = '/login';
      return { ok: false, error: 'Your session ended. Sign in again.' };
    }
    const json = await res.json().catch(() => null);
    return (json && typeof json.ok === 'boolean')
      ? json
      : { ok: false, error: 'The server sent an unreadable answer.' };
  } catch {
    return { ok: false, error: 'The server did not answer.' };
  }
}

function blankOutput(ticket, finished) {
  return { ticket, lines: [], seen: new Set(), lastSeq: 0, rawOpen: false, autoFollow: true, scrollTop: 0, capped: false, finished: !!finished, finishedFetched: false, streamState: 'idle', newSincePause: false };
}
function stopFallback() { if (S.stream.fallbackTimer) { clearInterval(S.stream.fallbackTimer); S.stream.fallbackTimer = null; } }
function stopLive() {
  try { S.stream.es?.close(); } catch {}
  stopFallback();
  S.stream = { ticket: null, es: null, fallbackTimer: null, disconnected: false };
}
function ensureOutputState(t) {
  const open = !!t && S.route === 'inbox' && (!isMobile() || S.detailOpen);
  const n = open ? t.number : null;
  if (S.output.ticket !== n || (n && S.output.run !== t.run)) {
    if (n && S.stream.ticket === n) stopLive();
    S.output = blankOutput(n, n ? !isActiveTicket(t) : true);
    S.output.run = t?.run;
  } else if (t && S.output.finished !== !isActiveTicket(t)) {
    S.output.finished = !isActiveTicket(t);
    S.output.finishedFetched = false;
    S.output.streamState = S.output.finished ? 'finished' : 'idle';
  }
}
function syncLive() {
  const t = S.route === 'inbox' && S.output.ticket ? findTicket(S.output.ticket) : null;
  const ticket = isActiveTicket(t) ? t.number : null;
  if (!S.stream.es || S.stream.ticket !== ticket) openStream(ticket);
  if (t && !ticket && !S.output.finishedFetched) {
    S.output.finishedFetched = true;
    S.output.streamState = 'finished';
    fetchOutput(t.number, false);
  }
}
function mergeOutputLines(raw) {
  const incoming = (raw || []).map((ln) => ({
    seq: Number(ln?.seq) || 0, at: Number(ln?.at) || 0, kind: String(ln?.kind || 'raw'),
    run: Number(ln?.run) || 0, text: String(ln?.text ?? '')
  })).sort((a, b) => a.seq - b.seq);
  let changed = false;
  if (!S.output.seen) S.output.seen = new Set();
  for (const ln of incoming) {
    if (!ln.seq) ln.seq = S.output.lastSeq + 1;
    if (S.output.seen.has(ln.seq)) continue;
    S.output.seen.add(ln.seq);
    S.output.lines.push(ln);
    if (ln.seq > S.output.lastSeq) S.output.lastSeq = ln.seq;
    if (/output cap|rest was left out/i.test(ln.text)) S.output.capped = true;
    changed = true;
  }
  if (changed) S.output.lines.sort((a, b) => a.seq - b.seq);
  if (changed && !S.output.autoFollow) S.output.newSincePause = true;
  return changed;
}
function scheduleLiveFlush() {
  if (S.liveFlushPending) return;
  S.liveFlushPending = true;
  requestAnimationFrame(() => { S.liveFlushPending = false; tickLive(); updateLivePanelDom(); });
}
function handleOutputEvent(data) {
  let ln;
  try { ln = JSON.parse(data); } catch { return; }
  if (!ln) return;
  if ((Number(ln.seq) || 0) > S.output.lastSeq + 1) fetchOutput(S.output.ticket, true, true);
  if (mergeOutputLines([ln])) scheduleLiveFlush();
}
function handleTicketsEvent(data) {
  let parsed;
  try { parsed = JSON.parse(data); } catch { return; }
  const changed = Array.isArray(parsed) ? parsed : Array.isArray(parsed?.tickets) ? parsed.tickets : parsed?.number ? [parsed] : [];
  if (!changed.length || !S.data) return;
  let selChanged = null;
  const pos = new Map(S.data.tickets.map((t, i) => [t.number, i]));
  for (const nt of changed) {
    if (!nt || nt.number === undefined || S.mergeMoment?.ticket === nt.number) continue;
    const idx = pos.get(nt.number);
    if (idx !== undefined) {
      if (nt.number === S.selected) selChanged = { before: S.data.tickets[idx].status, after: nt.status, number: nt.number, summary: nt.summary, can_answer: nt.can_answer };
      S.data.tickets[idx] = nt;
    } else { pos.set(nt.number, S.data.tickets.length); S.data.tickets.push(nt); }
  }
  S.data.now = Math.floor(nowSec());
  reconcileMergeState();
  updateChrome();
  if (S.route === 'inbox' || S.route === 'admin') renderInbox({ preserve: true });
  if (selChanged && selChanged.before !== selChanged.after) {
    if (selChanged.after === 'question' && selChanged.can_answer === true) S.focusAnswerPending = selChanged.number;
    setSr(`Ticket #${selChanged.number} is now ${STATUS_WORD[selChanged.after] || selChanged.after}. ${selChanged.summary || ''}`);
  }
}
function openStream(n, reconnect = false) {
  stopLive();
  const notice = $('.connection');
  if (n) S.output.streamState = 'connecting';
  const es = new EventSource('/api/stream' + (n ? '?ticket=' + n : ''));
  S.stream = { ticket: n, es, fallbackTimer: null, disconnected: reconnect };
  es.onopen = () => {
    if (S.stream.es !== es) return;
    stopFallback();
    if (notice) notice.hidden = true;
    if (n) S.output.streamState = 'live';
    if (S.stream.disconnected || !S.data) loadState();
    S.stream.disconnected = false;
    updateLivePanelDom();
  };
  es.addEventListener('output', (ev) => { if (n && S.stream.es === es) handleOutputEvent(ev.data); });
  es.addEventListener('online', (ev) => { if (S.stream.es === es && S.data) { S.data.online = JSON.parse(ev.data); updateChrome(); } });
  es.addEventListener('tickets', (ev) => { if (S.stream.es === es) handleTicketsEvent(ev.data); });
  es.onerror = () => {
    if (S.stream.es !== es || S.stream.fallbackTimer) return;
    S.stream.disconnected = true;
    if (notice) { notice.hidden = false; notice.textContent = 'Disconnected. Checking every 5 seconds.'; }
    if (n) S.output.streamState = 'fallback';
    updateLivePanelDom();
    S.stream.fallbackTimer = setInterval(() => {
      loadState();
      if (n) fetchOutput(n, true);
      if (es.readyState === EventSource.CLOSED) openStream(n, true);
    }, 5000);
  };
}
async function fetchOutput(n, isFallback, full) {
  try {
    const output = S.output;
    const res = await fetch(`/api/output?ticket=${n}&after=${full ? 0 : output.lastSeq}`, { credentials: 'same-origin', cache: 'no-store' });
    if (!res.ok) return;
    const data = await res.json();
    const raw = Array.isArray(data) ? data : (Array.isArray(data?.lines) ? data.lines : (Array.isArray(data?.output) ? data.output : []));
    if (S.output !== output || S.output.ticket !== n) return;
    const firstLoad = !output.lastSeq;
    if (!mergeOutputLines(raw)) return;
    if ((output.finished && !isFallback) || firstLoad) renderInbox({ preserve: true });
    else scheduleLiveFlush();
  } catch {}
}

/* ---------- live steps and output panels ---------- */

const stripRepoPrefix = (s) => String(s || '').replace(/\/work\/repo\//g, '').replace(/\/work\/repo$/g, '');

function sayStepText(raw) {
  const source = String(raw || ''), trimmed = source.trim();
  const tryJson = (txt) => {
    try {
      const o = JSON.parse(txt);
      return (o && typeof o === 'object' && !Array.isArray(o) && ('decision' in o || 'outcome' in o)) ? o : null;
    } catch { return null; }
  };
  let picked = tryJson(trimmed);
  if (!picked) {
    const re = /```[^\n]*\n?([\s\S]*?)```/g;
    for (let m; (m = re.exec(trimmed));) { picked = tryJson(m[1].trim()); if (picked) break; }
  }
  if (!picked) {
    const a = trimmed.indexOf('{'), b = trimmed.lastIndexOf('}');
    if (a >= 0 && b > a && /"(decision|outcome)"\s*:/.test(trimmed.slice(a, b + 1))) picked = tryJson(trimmed.slice(a, b + 1));
  }
  const fields = ['summary', 'title', 'question', 'recommendation', 'decision', 'outcome'];
  let out = picked ? (fields.map((k) => (typeof picked[k] === 'string' ? picked[k].trim() : '')).find(Boolean) || '') : '';
  if (!out) {
    for (const f of fields.slice(0, 4)) {
      const m = trimmed.match(new RegExp(`"${f}"\\s*:\\s*"((?:\\\\.|[^"\\\\])*)`, 'm'));
      if (m) {
        try { out = JSON.parse('"' + m[1] + '"').trim(); } catch { out = m[1].replace(/\\"/g, '"').replace(/\\n/g, '\n').replace(/\\\\/g, '\\').trim(); }
        if (out) break;
      }
    }
  }
  out = String(out || source).trim();
  return out && !/[.!?…]$/.test(out) ? out + '.' : out;
}

function stepActionText(ln) {
  const kind = String(ln?.kind || ''), raw = stripAnsi(ln?.text).trim();
  if (kind === 'read') { const s = stripRepoPrefix(raw.replace(/^Read\s+/i, '')).trim() || 'repo'; return { kind, label: 'Read ' + s, full: 'Read ' + s, icon: 'read' }; }
  if (kind === 'run') {
    if (/^Running\s+/i.test(raw)) { const s = stripRepoPrefix(raw); return { kind, label: s, full: s, icon: 'run' }; }
    const noPrefix = raw.replace(/^Ran\s+/i, ''), cut = noPrefix.indexOf(': ');
    const cmd = stripRepoPrefix(cut > 0 ? noPrefix.slice(0, cut) : noPrefix).trim();
    return { kind, label: 'Ran ' + cmd, full: 'Ran ' + cmd, icon: 'run' };
  }
  if (kind === 'edit') { const s = stripRepoPrefix(raw.replace(/^Edit(?:ed)?\s+/i, '')).trim(); return { kind, label: 'Edited ' + s, full: 'Edited ' + s, icon: 'edit' }; }
  const plain = stripRepoPrefix(raw);
  return { kind, label: plain, full: plain, icon: 'steps' };
}

function buildStepItems(t, run, lines, live) {
  const out = [];
  const nonraw = (Array.isArray(lines) ? lines : []).filter((l) => l && l.kind !== 'raw');
  const st = runStats(t).get(Number(run));
  const wfSteps = (Array.isArray(t.steps) ? t.steps : [])
    .map((s, i) => ({ key: s?.key || 'wf-' + i, name: String(s?.name || s?.key || ''), started_at: Number(s?.started_at || 0), i }))
    .filter((s) => s.started_at > 0 && (!st?.start || !st?.end || (s.started_at >= st.start - 2 && s.started_at <= st.end + 2)))
    .sort((a, b) => (a.started_at - b.started_at) || (a.i - b.i));
  let wfIdx = 0, group = null;
  const flush = () => {
    if (!group) return;
    const g = group; group = null;
    if (g.lines.length === 1) {
      const a = stepActionText(g.lines[0]);
      out.push({ type: 'action', key: 'step-' + g.lines[0].seq, ...a });
    } else {
      out.push({ type: 'group', key: `grp-${g.kind}-${g.lines[0].seq}`, kind: g.kind, label: g.kind === 'read' ? `Read ${g.lines.length} files` : `Ran ${g.lines.length} commands`, lines: g.lines });
    }
  };
  for (const ln of nonraw) {
    while (wfIdx < wfSteps.length && wfSteps[wfIdx].started_at <= (Number(ln.at) || 0)) {
      flush();
      const s = wfSteps[wfIdx++];
      out.push({ type: 'heading', key: 'wf-head-' + s.key, text: s.name });
    }
    const kind = String(ln.kind || '');
    if (kind === 'say' || kind === 'plan') { flush(); out.push({ type: 'say', key: 'step-' + ln.seq, kind, text: sayStepText(ln.text) }); }
    else if (kind === 'read' || kind === 'run') {
      if (group && group.kind === kind) group.lines.push(ln);
      else { flush(); group = { kind, lines: [ln] }; }
    } else { flush(); out.push({ type: 'action', key: 'step-' + ln.seq, ...stepActionText(ln) }); }
  }
  flush();
  if (live && out.length) out[out.length - 1].newest = true;
  return out;
}

function renderStepList(box, t, run, lines, live) {
  if (!box) return;
  const items = buildStepItems(t, run, lines, live);
  if (!items.length) {
    const text = lines.length ? 'No readable steps yet. Raw output is behind the toggle.' : 'Waiting for the first step…';
    return patchChildren(box, h('div', null, h('div', { class: 'live-empty', text })));
  }
  const frag = document.createDocumentFragment();
  for (const it of items) {
    const newest = it.newest ? ' is-newest' : '';
    if (it.type === 'heading') frag.appendChild(h('div', { class: 'live-wf-head', 'data-key': it.key, text: it.text }));
    else if (it.type === 'say') {
      const paras = String(it.text || '').split(/\n{2,}/).map((x) => x.trim()).filter(Boolean);
      frag.appendChild(h('div', { class: 'live-step live-say' + newest, 'data-key': it.key, 'data-kind': it.kind },
        h('div', { class: 'step-text' }, ...(paras.length ? paras : ['']).map((p) => h('p', { class: 'step-p', text: p })))));
    } else if (it.type === 'action') {
      frag.appendChild(h('div', { class: 'live-step live-action' + newest, 'data-key': it.key, 'data-kind': it.kind },
        h('span', { class: 'step-ico', 'aria-hidden': 'true' }, icon(it.icon || 'steps', 12)),
        h('span', { class: 'step-text', text: it.label, title: it.full })));
    } else {
      const fold = `${workKey(t.number, run)}:${it.key}`;
      frag.appendChild(h('details', { class: 'live-step-group' + newest, 'data-key': it.key, 'data-kind': it.kind, 'data-fold': fold, open: !!S.foldState[fold] },
        h('summary', null,
          h('span', { class: 'step-ico', 'aria-hidden': 'true' }, icon(it.kind === 'read' ? 'read' : 'run', 12)),
          h('span', { class: 'step-text', text: it.label }),
          h('span', { class: 'step-group-chevron', 'aria-hidden': 'true' }, icon('chevronRight', 10))),
        h('div', { class: 'live-step-group-body' }, ...it.lines.map((ln) => {
          const a = stepActionText(ln);
          return h('div', { class: 'live-step live-action', 'data-key': 'step-' + ln.seq, 'data-kind': a.kind },
            h('span', { class: 'step-ico', 'aria-hidden': 'true' }, icon(a.icon || 'run', 12)),
            h('span', { class: 'step-text', text: a.label, title: a.full }));
        }))));
    }
  }
  patchChildren(box, frag);
}

const buildRawRow = (ln) => h('div', { class: 'raw-line', 'data-key': 'raw-' + ln.seq },
  h('span', { class: 'raw-at', text: fmtTime(ln.at) }),
  h('span', { class: 'raw-kind', text: String(ln.kind || 'raw') }),
  h('span', { class: 'raw-text', text: stripAnsi(ln.text) }));

function fillRawBox(box, items, emptyText) {
  if (!box) return;
  const seen = box._seenSeqs;
  if (!seen || !box._seeded || items.length < seen.size) {
    box._seenSeqs = new Set(items.map((ln) => ln.seq));
    box._seeded = true;
    return box.replaceChildren(...(items.length ? items.map(buildRawRow) : [h('p', { class: 'live-empty', text: emptyText })]));
  }
  const fresh = items.filter((ln) => !seen.has(ln.seq));
  if (!fresh.length) return;
  $('.live-empty', box)?.remove();
  const stepMs = fresh.length > 1 ? Math.min(45, 300 / (fresh.length - 1)) : 0;
  fresh.forEach((ln, i) => {
    const row = buildRawRow(ln);
    seen.add(ln.seq);
    box.appendChild(row);
    animateEl(row, [{ opacity: 0, transform: 'translateY(5px)' }, { opacity: 1, transform: 'translateY(0)' }],
      { duration: 160, delay: i * stepMs, easing: 'cubic-bezier(.2,.7,.3,1)', fill: 'backwards' });
  });
}

function buildLivePanel(t, run, lines) {
  const out = S.output;
  if (out.ticket !== t.number) return null;
  const r = run == null ? Number(t.run) : Number(run);
  const runLines = Array.isArray(lines) ? lines : runOutputLines(t, r);
  const active = isActiveTicket(t) && r === Number(t.run);
  if (!active && !runLines.length) return null;
  const rawOpen = !!S.workRawOpen[workKey(t.number, r)];
  const stepsBox = h('div', { class: 'live-steps', hidden: rawOpen });
  const rawBox = h('div', { class: 'live-raw', hidden: !rawOpen });
  renderStepList(stepsBox, t, r, runLines, active && t.status === 'running');
  fillRawBox(rawBox, runLines, runLines.length ? 'No raw output.' : 'No output yet.');
  return h('section', { class: 'live-panel work-live', 'data-live-panel': '', 'data-run': String(r), 'data-stream-state': out.streamState, 'aria-label': 'Steps' },
    h('div', { class: 'live-cap', hidden: !(out.capped && r === Number(t.run)) },
      h('span', { class: 'mark', 'data-state': 'stopped' }, h('span', { class: 'mark-g' }), h('span', { class: 'mark-w', text: 'cap' })),
      h('span', { text: 'Output cap reached. The rest was left out.' })),
    h('div', { class: 'live-viewport', 'data-live-viewport': '' }, stepsBox, rawBox,
      h('button', { class: 'work-raw-toggle live-raw-link', type: 'button', 'data-action': 'toggle-raw', 'aria-pressed': String(rawOpen), 'data-focus': 'raw-toggle' },
        h('span', { text: rawOpen ? 'Show steps' : 'Show raw log' }))),
    h('button', { class: 'btn quiet sm live-new', type: 'button', 'data-action': 'live-newest', hidden: !(r === Number(t.run) && out.newSincePause && !out.autoFollow) },
      h('span', { text: 'New lines' })));
}

function updateLivePanelDom() {
  const out = S.output;
  if (!out || out.ticket === null) return;
  for (const panel of $$('[data-live-panel]')) {
    const line = panel.closest('.work-line');
    const n = line ? Number(line.dataset.ticket || 0) : Number(out.ticket);
    const run = line ? Number(line.dataset.workRun || 0) : Number(panel.dataset.run || 0);
    const t = findTicket(n);
    if (!t) continue;
    const lines = runOutputLines(t, run);
    const rawOpen = !!S.workRawOpen[workKey(n, run)];
    const stepsBox = $('.live-steps', panel), rawBox = $('.live-raw', panel), vp = $('.live-viewport', panel);
    const oldTop = vp ? vp.scrollTop : 0, wasBottom = out.autoFollow;
    renderStepList(stepsBox, t, run, lines, isActiveTicket(t) && run === Number(t.run) && t.status === 'running');
    fillRawBox(rawBox, lines, lines.length ? 'No raw output.' : 'No output yet.');
    if (stepsBox) stepsBox.hidden = rawOpen;
    if (rawBox) rawBox.hidden = !rawOpen;
    const btn = $('.work-raw-toggle', line || panel);
    if (btn) {
      btn.setAttribute('aria-pressed', String(rawOpen));
      const sp = $('span', btn);
      if (sp) sp.textContent = rawOpen ? 'Show steps' : 'Show raw log';
      btn.hidden = false;
    }
    const cap = $('.live-cap', panel), newest = $('.live-new', panel);
    if (cap) cap.hidden = !(out.capped && run === Number(t.run));
    if (newest) newest.hidden = !(run === Number(t.run) && out.newSincePause && !out.autoFollow);
    if (panel.getAttribute('data-stream-state') !== out.streamState) panel.setAttribute('data-stream-state', out.streamState);
    if (vp) { vp.scrollTop = (run === Number(t.run) && wasBottom) ? vp.scrollHeight : oldTop; if (run === Number(t.run)) out.scrollTop = vp.scrollTop; }
  }
  const t = findTicket(out.ticket);
  if (!t) return;
  const stats = runStats(t), wls = $$(`.work-line[data-ticket="${t.number}"]`);
  const want = wls.map((wl) => Number(wl.dataset.workRun || 0)).sort((a, b) => ((stats.get(a)?.start || 0) - (stats.get(b)?.start || 0)) || (a - b));
  if (wls.length > 1 && wls.map((wl) => Number(wl.dataset.workRun || 0)).join(',') !== want.join(',')) return renderInbox({ preserve: true });
  wls.forEach((wl) => {
    const r = Number(wl.dataset.workRun || 0), st = stats.get(r), lab = $('.work-label', wl);
    if (st && lab) { const next = workLineLabel(t, r, r === Number(t.run), st.steps, st); if (lab.textContent !== next) lab.textContent = next; }
  });
}

/* ---------- runs and progress tracker ---------- */

function runStats(t) {
  const stats = new Map();
  const events = visibleTimelineItems(t).slice().sort((a, b) => a.at - b.at);
  const msgs = Array.isArray(t.messages) ? t.messages : [];
  let maxRun = Number(t.run) || 0;
  for (const m of msgs) if (Number(m.run) > maxRun) maxRun = Number(m.run);
  for (const ev of events) { const mm = ev.text.match(/^Run (\d+) started\.?$/); if (mm && Number(mm[1]) > maxRun) maxRun = Number(mm[1]); }
  if (maxRun < 1) return stats;

  const ks = new Array(maxRun + 1).fill(0), knownEnd = new Array(maxRun + 1).fill(0);
  for (const ev of events) { const mm = ev.text.match(/^Run (\d+) started\.?$/); if (mm && Number(mm[1]) <= maxRun && !ks[mm[1]]) ks[mm[1]] = Number(ev.at) || 0; }
  for (const m of msgs) {
    const r = Number(m.run) || 0;
    if (r >= 1 && r <= maxRun && m.who === 'person' && !ks[r]) ks[r] = Number(m.at) || 0;
    if (r >= 1 && r <= maxRun && m.who === 'agent' && Number(m.at)) knownEnd[r] = Math.max(knownEnd[r], Number(m.at));
  }
  const curRun = Number(t.run) || 0;
  if (curRun >= 1 && curRun <= maxRun && !ks[curRun]) ks[curRun] = Number(t.started_at || 0);

  const tagged = new Map(), sessions = [];
  if (S.output?.ticket === t.number && Array.isArray(S.output.lines)) {
    const untagged = [];
    for (const l of S.output.lines) {
      if (!l || l.kind === 'raw') continue;
      const r = Number(l.run) || 0, at = Number(l.at) || 0;
      if (r > 0) {
        const c = tagged.get(r) || { start: at, end: at, steps: 0 };
        c.steps++; if (at && (!c.start || at < c.start)) c.start = at; if (at > c.end) c.end = at;
        tagged.set(r, c);
      } else if (at) untagged.push(l);
    }
    untagged.sort((a, b) => (Number(a.at) - Number(b.at)) || ((Number(a.seq) || 0) - (Number(b.seq) || 0)));
    let cur = null;
    for (const l of untagged) {
      const at = Number(l.at);
      if (!cur || (at - cur.end > 30 && events.some((ev) => ev.at >= cur.end && ev.at <= at))) {
        cur = { start: at, end: at, steps: 1 }; sessions.push(cur);
      } else { cur.end = at; cur.steps++; }
    }
  }
  const byRun = new Map();
  if (sessions.length > maxRun) {
    while (sessions.length > maxRun) {
      let bi = 1, bg = Infinity;
      for (let i = 1; i < sessions.length; i++) if (sessions[i].start - sessions[i - 1].end < bg) { bg = sessions[i].start - sessions[i - 1].end; bi = i; }
      sessions.splice(bi - 1, 2, { start: sessions[bi - 1].start, end: Math.max(sessions[bi - 1].end, sessions[bi].end), steps: sessions[bi - 1].steps + sessions[bi].steps });
    }
  }
  if (sessions.length === maxRun) sessions.forEach((s, i) => byRun.set(i + 1, s));
  else if (sessions.length) {
    let si = 0;
    for (let r = 1; r <= maxRun && si < sessions.length; r++) {
      const nextStart = r < maxRun ? ks[r + 1] : 0;
      if (ks[r] && sessions[si].start >= ks[r] - 2 && (!nextStart || sessions[si].start < nextStart)) byRun.set(r, sessions[si++]);
    }
    for (let r = 1; r <= maxRun && si < sessions.length; r++) if (!byRun.has(r)) byRun.set(r, sessions[si++]);
  }
  const completionRe = /^(Run failed|Agent replied|Agent finished|Pull request|Fixed a conflict|Update failed|Question asked|Updated with main)/;
  for (let r = 1; r <= maxRun; r++) {
    const s = byRun.get(r), tg = tagged.get(r);
    let start = tg ? tg.start : (s?.start || 0), end = tg ? tg.end : (s?.end || 0), steps = (tg?.steps || 0) + (s?.steps || 0);
    if (s) { if (s.start && (!start || s.start < start)) start = s.start; if (s.end > end) end = s.end; }
    if (ks[r] && (!start || ks[r] < start)) start = ks[r];
    const near = end && events.find((ev) => ev.at >= end && ev.at <= end + 10 && completionRe.test(ev.text));
    if (near) end = Math.max(end, Number(near.at) || 0);
    if (knownEnd[r] > end) end = knownEnd[r];
    if (r === curRun) end = Math.max(end, Number(t.ended_at || 0) || nowSec());
    if (!start && end) start = end;
    if (end < start) end = start;
    const runEvs = events.filter((ev) => ev.at >= start && ev.at <= end);
    stats.set(r, { start, end, steps, sessionEnd: (tg ? tg.end : s?.end) || start, branchOnly: runEvs.length > 0 && runEvs.every((ev) => /^(Updated with |Restored )/i.test(ev.text)) });
  }
  return stats;
}

function runOutputLines(t, run) {
  const r = Number(run) || 0;
  if (S.output?.ticket !== t.number || !Array.isArray(S.output.lines) || !r) return [];
  const st = runStats(t).get(r);
  return S.output.lines.filter((l) => {
    if (!l) return false;
    const lr = Number(l.run) || 0;
    return lr > 0 ? lr === r : (!!st?.start && Number(l.at) >= st.start && Number(l.at) <= st.end);
  });
}

function workLineLabel(t, run, isCur, steps, bounds) {
  const b = bounds || runStats(t).get(Number(run)) || { start: 0, end: Infinity };
  const running = isCur && t.status === 'running', queued = isCur && t.status === 'queued';
  let dur = '';
  if (!b.branchOnly && b.start && b.end && Number.isFinite(b.end)) {
    const secs = Math.max(0, (running ? nowSec() : b.end) - b.start);
    if (secs > 0) dur = fmtDuration(secs);
  }
  const tail = steps ? ` · ${steps} ${steps === 1 ? 'step' : 'steps'}` : '';
  if (running) return 'Working' + (dur ? ' for ' + dur : '') + tail;
  if (queued) return 'Queued' + (steps ? ` · ${steps} earlier ${steps === 1 ? 'step' : 'steps'}` : '');
  return 'Worked' + (dur ? ' for ' + dur : '') + tail;
}

function buildWorkLine(t, run) {
  const isCur = Number(run) === Number(t.run), st = runStats(t).get(Number(run));
  const open = getWorkOpen(t, run, isCur), bodyId = `work-body-${t.number}-${run}`;
  const panel = buildLivePanel(t, run, runOutputLines(t, run));
  return h('section', { class: 'work-line' + (isCur && t.status === 'running' ? ' is-running' : '') + (open ? ' is-open' : ''), 'data-work-line': '', 'data-work-run': String(run), 'data-ticket': String(t.number) },
    h('div', { class: 'work-head' },
      h('button', { class: 'work-toggle', type: 'button', 'aria-expanded': String(open), 'aria-controls': bodyId, 'data-focus': 'work-' + run },
        h('span', { class: 'work-chevron', 'aria-hidden': 'true' }, icon('chevronRight', 12)),
        h('span', { class: 'work-label', text: workLineLabel(t, run, isCur, st?.steps || 0, st) }))),
    h('div', { class: 'work-body', id: bodyId, hidden: !open }, panel || h('div', { class: 'live-empty', text: 'No output was kept for this run.' })));
}

function computeTracker(t) {
  const map = {};
  for (const st of (Array.isArray(t.stages) ? t.stages : []).filter((s) => s?.started_at > 0).sort((a, b) => a.started_at - b.started_at)) {
    if (st.stage && map[st.stage] === undefined) map[st.stage] = Number(st.started_at);
  }
  const { status } = t, running = status === 'running', queued = status === 'queued', active = running || queued;
  const updating = t.updating === true, hasPr = Number(t.pr_number || 0) > 0;
  const created = Number(t.created_at || 0), startedAt = Number(t.started_at || 0), ended = Number(t.ended_at || 0);
  const pick = (...names) => names.map((n) => map[n]).find((v) => v !== undefined);
  const starts = { planning: updating ? pick('merging', 'merge', 'updating', 'planning') : map.planning, working: pick('working', 'coding'), checking: map.checking };
  const order = ['planning', 'working', 'checking'];
  const started = order.map((key) => ({ key, at: starts[key] })).filter((x) => Number.isFinite(x.at)).sort((a, b) => a.at - b.at);
  const lastStarted = started.at(-1)?.key || null;
  const step = (key, label, state, tone, extra = {}) => ({ key, label, state, tone, sub: '', liveSince: null, end: '', ...extra });
  const qEnd = startedAt || (started[0]?.at || 0);
  const steps = [step('queued', 'Queued', queued ? 'live' : created ? 'done' : 'pending', queued ? 'accent' : created ? 'ok' : 'muted',
    { liveSince: queued ? (created || null) : null, sub: !queued && created && qEnd > created ? fmtDuration(qEnd - created) : '' })];
  const ci = ciEffective(t), fixingCi = isFixingCi(t), noCi = t.ci === 'no_ci' || t.ci_expected === false;
  const wfSteps = (Array.isArray(t.steps) ? t.steps : []).filter((s) => s && (s.name || s.key));
  if (wfSteps.length) {
    wfSteps.forEach((wf, i) => {
      const rs = String(wf.state || 'pending'), st = Number(wf.started_at || 0), en = Number(wf.ended_at || 0);
      const state = ['live', 'done', 'failed', 'not_reported'].includes(rs) ? rs : 'pending';
      const tone = rs === 'live' ? 'accent' : rs === 'done' ? 'ok' : rs === 'failed' ? 'bad' : 'muted';
      steps.push(step('wf_' + (wf.key || i), String(wf.name || wf.key || ''), state, tone,
        { liveSince: rs === 'live' ? (st || null) : null, sub: (rs === 'done' || rs === 'failed') && st && en > st ? fmtDuration(en - st) : '' }));
    });
  } else {
    const labels = { planning: updating ? 'Merging main' : 'Planning', working: 'Coding', checking: 'Checking' };
    const runSt = runStats(t).get(Number(t.run));
    for (const key of order.filter((k, idx) => starts[k] !== undefined || (active && !started.some((x) => order.indexOf(x.key) > idx)))) {
      const start = starts[key];
      if (start === undefined) { steps.push(step(key, labels[key], 'pending', 'muted')); continue; }
      if (running && key === lastStarted && !fixingCi) { steps.push(step(key, labels[key], 'live', 'accent', { liveSince: start })); continue; }
      const later = started.filter((x) => order.indexOf(x.key) > order.indexOf(key) && x.at >= start);
      let end = later.length ? Math.min(...later.map((x) => x.at)) : (ended || 0);
      if (runSt?.branchOnly && start >= runSt.start && end > runSt.sessionEnd) end = Math.max(start, runSt.sessionEnd || start);
      steps.push(step(key, labels[key], 'done', 'ok', { sub: end > start ? fmtDuration(end - start) : '' }));
    }
  }
  const mergingQueue = isMergingQueue(t);
  const noPrEnd = status === 'question' || status === 'no_pr' || ((status === 'failed' || status === 'stopped') && !hasPr);
  const prDone = hasPr || ['pr_open', 'waiting_ci', 'merged', 'closed'].includes(status) || mergingQueue || updating || fixingCi;
  steps.push(status === 'pr_open' && hasMergeConflict(t)
    ? step('pr', 'Conflicts', 'conflict', 'warn', { end: 'conflict' })
    : step('pr', 'PR open', prDone ? 'done' : 'pending', prDone ? (t.unfinished ? 'warn' : 'ok') : 'muted',
      { title: prDone && ended ? 'PR open ' + fmtTime(ended) : null, end: prDone ? (t.unfinished ? 'warn' : 'ok') : '' }));
  if (mergingQueue) {
    const qIdx = Math.max(0, ['waiting_ci', 'merging'].indexOf(t.queue_step || 'waiting_ci'));
    const queuedAt = Number(t.queued_at || t.updated_at || 0) || null;
    [['queue_ci', 'CI'], ['ending', 'Merged']].forEach(([k, lab], i) => {
      const state = i < qIdx ? 'done' : i === qIdx ? 'live' : 'pending';
      steps.push(step(k, lab, state, state === 'done' ? 'ok' : state === 'live' ? 'accent' : 'muted',
        { liveSince: state === 'live' ? (i === 0 ? (ciSince(t) || queuedAt) : queuedAt) : null, end: i === 1 && state === 'done' ? 'ok' : '' }));
    });
  } else {
    if (noCi) steps.push(step('ci', 'No CI', 'off', 'muted'));
    else if (noPrEnd) steps.push(step('ci', 'CI', 'not_reached', 'muted'));
    else if (fixingCi) steps.push(step('ci', 'Fixing CI', 'live', 'accent', { liveSince: ciSince(t) || startedAt || null }));
    else if (status === 'waiting_ci' || ci.state === 'running') steps.push(step('ci', 'Waiting on CI', 'live', 'accent', { liveSince: ciSince(t) || null }));
    else if (ci.state === 'passed') steps.push(step('ci', 'CI passed', 'done', 'ok'));
    else if (ci.state === 'failed') steps.push(step('ci', 'CI failed', 'failed', 'bad'));
    else steps.push(step('ci', 'CI', 'pending', 'muted'));
    if (noPrEnd) {
      const ends = { question: ['Asked you', 'done', 'warn', 'question'], no_pr: ['No PR', 'done', 'ok', 'ok'], failed: ['Failed', 'failed', 'bad', 'bad'], stopped: ['Stopped', 'stopped', 'warn', 'warn'] };
      const [lab, st, tone, end] = ends[status] || ['Result', 'done', 'muted', ''];
      steps.push(step('ending', lab, st, tone, { sub: ended ? fmtTime(ended) : '', end }));
    } else {
      const closed = status === 'closed', merged = status === 'merged';
      steps.push(step('ending', closed ? 'Closed' : 'Merged', closed || merged ? 'done' : 'pending', closed ? 'muted' : merged ? 'ok' : 'muted',
        { sub: (closed || merged) && ended ? fmtTime(ended) : '', end: closed ? 'closed' : merged ? 'ok' : '' }));
    }
  }
  const stepsFailed = Array.isArray(t.steps) && t.steps.some((s) => s?.state === 'failed');
  const workDone = !mergingQueue && !noPrEnd && !updating && !fixingCi && !t.unfinished
    && (status === 'pr_open' || status === 'merged') && !hasMergeConflict(t) && !stepsFailed && ci.state !== 'failed' && (noCi || ci.state === 'passed');
  return { steps, workDone };
}

function layoutTracker(el) {
  if (!el?._info || !el.isConnected) return;
  const { steps } = el._info;
  if (!steps.length) return;
  const col = ((el.clientWidth || 700) - 3 * (steps.length - 1)) / steps.length;
  const ctx = (layoutTracker._ctx ||= document.createElement('canvas').getContext('2d'));
  const labelEl = $('.tracker-label', el);
  let fits = true;
  for (const st of steps) {
    const txt = st.label + ((st.state === 'live' && st.liveSince ? '59s' : st.sub) ? ' ' + (st.state === 'live' && st.liveSince ? '59s' : st.sub) : '');
    let w = txt.length * 7.5;
    if (ctx) {
      if (labelEl) { const cs = getComputedStyle(labelEl); if (cs?.fontSize && cs?.fontFamily) ctx.font = `${cs.fontWeight || '500'} ${cs.fontSize} ${cs.fontFamily}`; }
      else ctx.font = '500 12.5px monospace';
      w = ctx.measureText(txt).width;
    }
    if (w > Math.max(24, col - 2)) { fits = false; break; }
  }
  el.classList.toggle('is-compact', isMobile() || !fits);
}

function buildTracker(t) {
  const info = computeTracker(t), prev = S.trackerPrev[t.number] || {};
  const liveIdx = info.steps.findIndex((s) => s.state === 'live');
  const focusIdx = liveIdx >= 0 ? liveIdx : info.steps.length - 1;
  const timeOf = (st) => (st.state === 'live' && st.liveSince ? fmtDuration(Math.max(0, nowSec() - st.liveSince)) : st.sub || '');
  const list = h('ol', { class: 'tracker-steps', 'data-count': String(info.steps.length) },
    info.steps.map((st, idx) => {
      const tm = timeOf(st), full = st.title || (st.label + (tm ? ' ' + tm : ''));
      const newly = prev[st.key] && prev[st.key] !== 'live' && st.state === 'live';
      return h('li', {
        class: 'tracker-step' + (idx === focusIdx ? ' is-focus-label' : '') + (newly ? ' is-newly-live' : ''),
        'data-key': 'tracker-' + st.key, 'data-step': st.key, 'data-state': st.state, 'data-tone': st.tone,
        'data-end': st.end || null, 'aria-current': st.state === 'live' ? 'step' : null
      },
        h('span', { class: 'tracker-seg', 'aria-hidden': 'true' }),
        h('div', { class: 'tracker-label-line', title: full, 'aria-label': full },
          h('span', { class: 'tracker-label', text: st.label }),
          h('span', { class: 'tracker-time', hidden: !tm, 'data-live-since': st.state === 'live' && st.liveSince ? String(st.liveSince) : null, text: tm || null })));
    }));
  S.trackerPrev[t.number] = Object.fromEntries(info.steps.map((s) => [s.key, s.state]));
  const f = info.steps[focusIdx], ft = f ? timeOf(f) : '', ff = f ? (f.title || (f.label + (ft ? ' ' + ft : ''))) : '';
  const el = h('section', { class: 'tracker tracker-pizza' + (info.workDone ? ' is-work-done' : ''), 'data-tracker': '', 'data-key': 'tracker', 'aria-label': 'Progress' },
    list,
    h('div', { class: 'tracker-compact-line', title: f ? `${ff}, ${focusIdx + 1} of ${info.steps.length}` : null, 'data-state': f?.state || null, 'data-end': f?.end || null },
      h('span', { class: 'tracker-focus', title: ff, 'aria-label': ff },
        h('span', { class: 'tracker-focus-label', text: f?.label || '' }),
        h('span', { class: 'tracker-focus-time', hidden: !ft, 'data-live-since': f?.state === 'live' && f.liveSince ? String(f.liveSince) : null, text: ft || null })),
      h('span', { class: 'tracker-count', text: f ? `${focusIdx + 1} of ${info.steps.length}` : '' })));
  el._info = info;
  layoutTracker(el);
  requestAnimationFrame(() => layoutTracker(el));
  return el;
}

function tickLive() {
  const now = nowSec();
  $$('[data-live-since]').forEach((el) => {
    const secs = Math.max(0, now - Number(el.dataset.liveSince));
    el.textContent = el.dataset.liveClock ? fmtClock(secs) : el.dataset.liveLabel ? `${el.dataset.liveLabel} · ${fmtDuration(secs)}` : fmtDuration(secs);
  });
}

/* ---------- detail, thread, tabs and composer ---------- */

const actionLabel = (long, short) => h('span', { class: 'action-label' }, h('span', { class: 'al-long', text: long }), h('span', { class: 'al-short', text: short || long }));
const planText = (t) => {
  const raw = Array.isArray(t.plan) ? t.plan.join('\n') : String(t.plan || '');
  return raw.trim() ? raw.replace(/^\s*#\s+Plan\s*\n/i, '') : '';
};
const getDraft = (n) => storeGet('ttf.draft.' + n) || '';
const setDraft = (n, txt) => storeSet('ttf.draft.' + n, txt || null);
const removeAnswerErrorNode = () => $('.answer-error')?.remove();

function countsNode(t, cls, key) {
  const c = changeCounts(t);
  if (!c) return key ? h('span', { class: cls, 'data-key': key, hidden: true }) : null;
  return h('span', { class: cls, 'data-key': key || null, title: `${c.add} additions, ${c.del} deletions` },
    h('span', { class: 'row-add', 'data-key': key ? 'add' : null, text: '+' + c.add }),
    h('span', { class: 'row-del', 'data-key': key ? 'del' : null, text: '−' + c.del }));
}

function buildChecksLine(t) {
  const items = [], check = t.check && typeof t.check === 'object' ? t.check : null;
  if (check?.command && !check.pending) {
    const ok = check.passed !== false, label = "Agent's check " + (ok ? 'passed' : 'failed');
    items.push(h('span', { class: 'checks-item check-agent' + (ok ? ' ok' : ' bad'), title: `${label}: ${check.command}` }, icon(ok ? 'check' : 'failed', 12), h('span', { text: `${label}: ${check.command}` })));
  }
  const ci = ciEffective(t);
  if (isMergeStatus(t) || ci.state !== 'none' || t.ci_note || t.ci_url) {
    let label = ['running', 'passed', 'failed'].includes(ci.state) ? ci.label : (t.ci_note || ci.label || 'CI ' + ci.raw);
    let mark = ['running', 'passed', 'failed'].includes(ci.state) ? buildCiMark(ci.state) : null;
    if (ci.state === 'not_run') { label = t.ci_needs_ok === true ? 'CI needs your OK' : 'CI runs when you merge'; mark = null; }
    const since = ci.state === 'running' ? ciSince(t) : 0, url = safeUrl(t.ci_url);
    const kids = [h('span', { text: label }), since > 0 && h('span', { class: 'ci-time', 'data-live-since': String(since), text: fmtDuration(Math.max(0, nowSec() - since)) })];
    items.push(h('span', { class: 'checks-item check-ci', 'data-ci': ci.raw },
      mark,
      url ? h('a', { class: 'text-link', href: url, target: '_blank', rel: 'noopener noreferrer' }, ...kids, icon('external', 12)) : h('span', { class: 'ci-text' }, ...kids),
      !isViewer() && t.ci_needs_ok === true && h('button', {
        class: 'btn sm quiet tests-run-ci', type: 'button', 'data-action': 'run-ci', 'data-ticket': String(t.number),
        'data-focus': 'run-ci-' + t.number, disabled: S.pending.has(t.number), title: 'Allow CI to run'
      }, h('span', { text: S.pending.has(t.number) ? 'Allowing…' : 'Run CI' }))));
  }
  return items.length ? h('p', { class: 'checks-line ci-note', 'aria-label': 'Checks' }, ...items) : null;
}

function buildChecks(t) {
  const tested = Array.isArray(t.tested) ? t.tested : [], untested = Array.isArray(t.untested) ? t.untested : [];
  const detail = buildChecksLine(t);
  if (!tested.length && !untested.length && !detail) return null;
  const col = (items, cls, tone, label, ico) => items.length && h('div', { class: 'check-col' },
    h('h3', { class: 'sec-label ' + tone }, h('span', { text: label }), h('span', { class: 'count', text: String(items.length) })),
    h('ul', { class: 'check-list ' + cls }, items.map((item) => h('li', null, icon(ico), h('span', null, mdInline(item))))));
  return h('section', { class: 'sec', 'aria-label': 'Tests' }, detail,
    h('div', { class: 'checks' }, col(tested, 'tested', 'ok', 'Tested', 'check'), col(untested, 'untested', 'warn', 'Not tested', 'dash')));
}

function buildOutcome(t) {
  if (t.status === 'question' && (t.question || t.recommendation)) {
    return h('section', { class: 'outcome question', 'aria-label': 'Question' },
      h('div', { class: 'outcome-label warn', text: 'Question' }),
      t.question && mdEl('div', 'q-text md', t.question, true),
      t.recommendation && h('div', { class: 'sub-block' }, h('div', { class: 'outcome-label', text: 'Recommendation' }), mdEl('div', 'md', t.recommendation, true)));
  }
  if (t.status === 'failed') {
    return h('section', { class: 'outcome failure', 'aria-label': 'Failure' },
      h('div', { class: 'outcome-label bad', text: 'What failed' }),
      mdEl('div', 'md', stripStaleConflict(t.failure || t.summary) || 'The run stopped before it produced a usable result.', true));
  }
  if (t.status === 'stopped' && t.failure) {
    const f = stripStaleConflict(t.failure);
    if (f && !sameText(f, t.summary)) return h('section', { class: 'outcome stopped', 'aria-label': 'Stopped' }, h('div', { class: 'outcome-label warn', text: 'Stopped' }), mdEl('div', 'md', f, true));
  }
  if (t.unfinished && t.status === 'pr_open') {
    return h('section', { class: 'outcome unfinished', 'aria-label': 'Unfinished pull request' },
      h('div', { class: 'outcome-label warn', text: 'Unfinished pull request' }),
      mdEl('div', 'md', `${t.failure ? t.failure + ' ' : ''}PR${t.pr_number ? ' #' + t.pr_number : ''} is open with the gaps listed below. Read them before merging.`, true));
  }
  if (t.status === 'no_pr') {
    return h('section', { class: 'outcome nopr', 'aria-label': 'Why no code changed' },
      h('div', { class: 'outcome-label info', text: 'Why no code changed' }),
      mdEl('div', 'md', t.evidence || t.summary || 'No pull request was needed for this ticket.', true));
  }
  return null;
}

function buildMetaLine(t) {
  const link = (url, ico, text, title) => url
    ? extLink(url, { class: 'det-meta-item det-meta-link', title }, icon(ico, 12), h('span', { text }))
    : h('span', { class: 'det-meta-item', title }, icon(ico, 12), h('span', { text }));
  const prUrl = safeUrl(t.pr_url), models = Array.isArray(t.models) ? t.models : [];
  return h('div', { class: 'det-meta', 'aria-label': 'Ticket summary' },
    link(safeUrl(t.ticket_url), 'ticket', '#' + t.number, safeUrl(t.ticket_url) ? `Open ticket #${t.number} on GitHub` : `Ticket #${t.number}`),
    prUrl && link(prUrl, 'prOpen', t.pr_number ? '#' + t.pr_number : 'PR', `Open PR${t.pr_number ? ' #' + t.pr_number : ''} on GitHub`),
    prUrl && countsNode(t, 'det-meta-item det-meta-counts'),
    t.cost_usd != null && h('span', { class: 'det-meta-item det-meta-cost', title: models.length ? `${models.length === 1 ? 'Model' : 'Models'}: ${models.join(', ')}` : 'Model: none recorded' },
      icon('cost', 12), h('span', { text: fmtCost(t.cost_usd) })));
}

function buildThreadMessage(m) {
  const who = m.who === 'person' ? 'person' : m.who === 'agent' ? 'agent' : 'ticket';
  const text = who === 'agent' ? stripStaleConflict(m.text || '') : (m.text || '');
  if (who === 'agent' && !text) return null;
  const whoText = who === 'person' ? ((!m.name || m.name === S.data?.comment_author) ? 'You' : m.name.replace(/^local:/, '')) : (m.name || (who === 'agent' ? 'Agent' : 'Ticket'));
  return h('div', { class: `thread-msg is-${who}${m.pending ? ' is-sending' : ''}` },
    h('div', { class: 'msg-meta' },
      h('span', { class: 'msg-who', text: whoText }),
      m.at && h('span', { class: 'msg-at', text: fmtTime(m.at), title: fmtFull(m.at) }),
      Number(m.run) > 1 && h('span', { class: 'msg-run', text: 'run ' + m.run }),
      m.pending && h('span', { class: 'msg-sending', text: 'Sending' })),
    mdEl('div', 'msg-text md', text, who !== 'ticket'));
}

function threadTabsData(t) {
  const tabs = [{ key: 'chat', label: 'Chat' }];
  if (planText(t)) tabs.push({ key: 'plan', label: 'Plan' });
  if (buildChecks(t)) {
    const ci = ciEffective(t), chk = t.check && typeof t.check === 'object' ? t.check : null;
    const mark = ['running', 'passed', 'failed'].includes(ci.state) ? buildCiMark(ci.state)
      : chk?.pending ? buildCiMark('running')
      : chk?.command ? (() => { const ic = icon(chk.passed !== false ? 'check' : 'failed', 12); ic.classList.add('tab-mark-ico', chk.passed !== false ? 'ok' : 'bad'); return ic; })() : null;
    tabs.push({ key: 'tests', label: 'Tests', mark });
  }
  const decisions = Array.isArray(t.decisions) ? t.decisions : [];
  if (decisions.length) tabs.push({ key: 'decisions', label: 'Decisions', count: decisions.length });
  const timeline = visibleTimelineItems(t);
  if (timeline.length) tabs.push({ key: 'history', label: 'History', count: timeline.length });
  let ev = t.evidence || '';
  if (t.status === 'question' && t.summary && !sameText(t.summary, t.question) && !sameText(t.summary, t.recommendation) && !sameText(t.summary, ev)) {
    ev = ev ? ev + '\n\n' + t.summary : t.summary;
  }
  if (ev && t.status !== 'no_pr' && !sameText(ev, t.recommendation) && !sameText(ev, t.question)) tabs.push({ key: 'evidence', label: 'Evidence', evidence: ev });
  return tabs;
}

function selectThreadTab(key, focus) {
  const root = $('.main-pane'), btn = root && $(`[data-tab="${key}"]`, root);
  if (!btn) return;
  S.tabSelected = key;
  storeSet(KEYS.tab, key);
  $$('[role="tab"]', root).forEach((b) => {
    const on = b.dataset.tab === key;
    b.setAttribute('aria-selected', String(on));
    b.tabIndex = on ? 0 : -1;
  });
  const det = $('.detail-pane');
  if (det && S.currentTab) S.tabScroll[`${S.tabTicket || ''}:${S.currentTab}`] = det.scrollTop;
  $$('[role="tabpanel"]', root).forEach((p) => { p.hidden = p.dataset.tabPanel !== key; });
  S.currentTab = key;
  if (det) {
    const saved = S.tabScroll[`${S.tabTicket || ''}:${key}`];
    det.scrollTop = (key === 'chat' && (saved === undefined || S.chatAtBottom)) ? det.scrollHeight : (saved ?? 0);
    const latest = $('.chat-latest', det);
    if (latest) latest.hidden = key !== 'chat' || det.scrollHeight - det.scrollTop - det.clientHeight < 40;
  }
  if (focus) btn.focus({ preventScroll: true });
}

function buildThread(t) {
  const wrap = h('article', { class: 'detail thread', 'data-key': 'thread' });
  const msgs = (Array.isArray(t.messages) ? t.messages : []).slice().sort((a, b) => (Number(a.at) || 0) - (Number(b.at) || 0));
  const first = msgs[0]?.who === 'ticket' ? msgs[0] : null;
  if (first) { const node = buildThreadMessage(first); if (node) wrap.appendChild(node); }
  const rest = first ? msgs.slice(1) : msgs;
  const entries = [];
  for (const m of rest) { const node = buildThreadMessage(m); if (node) entries.push({ at: Number(m.at) || 0, prio: m.who === 'person' ? 0 : 3, node }); }
  const stats = runStats(t);
  for (const r of Array.from(stats.keys()).sort((a, b) => a - b)) entries.push({ at: stats.get(r).start || 0, prio: 1, node: buildWorkLine(t, r) });
  const autoEvs = [];
  for (const ev of visibleTimelineItems(t).slice().sort((a, b) => a.at - b.at)) {
    const s = ev.text.replace(/\.$/, '');
    const m = s.match(/^Fixed a conflict (?:with .*? )?in (.+)$/);
    const norm = /^Updated with /.test(s) ? s : m ? 'Fixed a conflict in ' + m[1]
      : /^(Pull request #?\d+|PR) opened$/i.test(s) ? 'PR opened'
      : /^CI passed$/i.test(s) ? 'CI passed' : /^Merged(?: by .*)?$/i.test(s) ? 'Merged' : '';
    if (!norm) continue;
    const last = autoEvs.at(-1);
    if (last?.text === norm) last.count++;
    else autoEvs.push({ at: Number(ev.at) || 0, text: norm, count: 1 });
  }
  for (const ev of autoEvs) {
    const text = ev.count > 1 ? `${ev.text} ×${ev.count}` : ev.text;
    entries.push({ at: ev.at, prio: 2, node: h('div', { class: 'chat-auto', 'data-key': `auto-${ev.at}-${text}`, text }) });
  }
  const mf = mergeQueueFailure(t);
  if (mf) {
    const words = mergeFailureWords(mf), at = Number(visibleTimelineItems(t)[0]?.at) || nowSec();
    entries.push({ at, prio: 2, node: h('div', { class: 'chat-auto chat-merge-fail', 'data-key': 'merge-fail', title: words.raw, text: 'Not merged: ' + words.text }) });
  }
  (Array.isArray(t.steps) ? t.steps : []).forEach((wf, i) => {
    const sum = String(wf?.summary || '').trim(), st = String(wf?.state || '');
    if (!sum || (st !== 'done' && st !== 'failed')) return;
    const name = String(wf.name || wf.key || 'Step');
    entries.push({ at: Number(wf.ended_at || wf.started_at || t.ended_at || 0) || nowSec(), prio: 2, node: h('div', { class: 'chat-auto chat-step-summary', 'data-key': `wf-sum-${i}-${name}`, text: `${name}: ${sum}` }) });
  });
  if (!rest.some((m) => m.who === 'agent' && Number(m.run) === Number(t.run) && stripStaleConflict(m.text || ''))) {
    const reason = t.status === 'no_pr' ? (t.evidence || t.summary || 'No pull request was needed for this ticket.') : '';
    const sumTxt = stripStaleConflict(t.summary || ((t.status === 'stopped' && t.failure) ? t.failure : (t.status === 'queued' ? '' : ((STATUS_WORD[t.status] || t.status) + '.'))));
    const parts = [];
    if (t.status !== 'question' && sumTxt && !sameText(sumTxt, t.question) && !sameText(sumTxt, t.recommendation) && !sameText(sumTxt, reason) && !(t.status === 'failed' && sameText(sumTxt, t.failure))) parts.push(mdEl('div', 'md', sumTxt, true));
    const out = buildOutcome(t);
    if (out) parts.push(out);
    if (parts.length) entries.push({ at: Number(t.ended_at || 0) || nowSec(), prio: 3, node: h('div', { class: 'thread-msg is-agent' }, h('div', { class: 'msg-meta' }, h('span', { class: 'msg-who', text: 'Agent' })), h('div', { class: 'thread-reply' }, ...parts)) });
  }
  entries.sort((a, b) => (a.at - b.at) || (a.prio - b.prio)).forEach((e) => wrap.appendChild(e.node));
  return wrap;
}

function mergeButtonState(t, pending) {
  const n = t.number;
  const branch = baseBranch();
  if (isMergingQueue(t)) {
    const pos = Math.max(1, Number(t.queue_position) || 1);
    const cancelling = S.mergeCancelPending.has(n);
    return {
      cls: 'btn merge-btn merging-btn',
      label: cancelling ? 'Merging' : ordinal(pos) + ' in line',
      icon: 'merged',
      disabled: cancelling,
      title: cancelling ? 'Cancelling merge' : `Merging · ${ordinal(pos)} in line`,
      action: cancelling ? '' : 'merge-cancel',
      cancelX: !cancelling
    };
  }
  if (S.mergePending.has(n)) {
    return { cls: 'btn primary merge-btn', label: 'Merging', icon: 'prOpen', disabled: true, title: 'Merging pull request', action: '' };
  }
  if (S.mergeConfirm?.ticket === n) {
    const ci = ciEffective(t);
    const base = hasMergeConflict(t)
      ? `Fixes the conflict with ${branch}. Esc to cancel.`
      : `Merges into ${branch}. Esc to cancel.`;
    const title = base + (ci.state === 'running' ? ' CI still running.' : ci.state === 'failed' ? ' CI failed.' : '');
    return { cls: 'btn primary merge-btn is-confirming', label: 'Confirm', icon: 'prOpen', disabled: false, title, aria: title, action: 'confirm-merge', progress: true };
  }
  if (t.updating === true) {
    return { cls: 'btn merge-btn updating-btn', label: 'Merging', icon: 'prOpen', disabled: true, title: `Updating with ${branch}…`, action: '' };
  }
  if (mergeChecking(t)) {
    return { cls: 'btn merge-btn checking-btn', label: 'Merging', icon: 'prOpen', disabled: true, title: 'Checking for conflicts…', action: '' };
  }
  const hasSha = mergeShaReady(t);
  const canMerge = hasSha && (t.can_merge !== false || stillCheckingInfo(t).grace);
  const conflict = hasMergeConflict(t);
  return {
    cls: 'btn primary merge-btn',
    label: conflict ? 'Fix conflict' : 'Merge PR',
    icon: 'prOpen',
    disabled: pending || !canMerge,
    title: !hasSha
      ? 'Ready in a few minutes'
      : canMerge
        ? (conflict ? `Fix the conflict with ${branch}` : 'Merge this pull request')
        : (visibleMergeNote(t) || (conflict ? 'Fix conflict not available' : 'Merge not available')),
    action: canMerge ? 'arm-merge' : ''
  };
}

function buildMergeButton(t, pending) {
  const st = mergeButtonState(t, pending);
  const fade = S.mergeFadeFor === t.number;
  if (fade) {
    S.mergeFadeFor = null;
    setTimeout(() => $('[data-key="merge-btn"]')?.classList.remove('is-label-fade'), 200);
  }
  return btn({
    class: st.cls + (fade ? ' is-label-fade' : ''),
    'data-key': 'merge-btn',
    'data-action': st.action || null,
    'data-ticket': String(t.number),
    'data-focus': 'merge-' + t.number,
    disabled: st.disabled,
    title: st.title || null,
    'aria-label': st.aria || null
  },
    icon(st.icon),
    actionLabel(st.label, st.label),
    st.progress && h('span', { class: 'merge-progress', 'aria-hidden': 'true' }),
    st.cancelX && h('span', { class: 'merge-cancel-x', 'aria-hidden': 'true' }, icon('x', 12)));
}

function buildCloseButton(t) {
  const n = t.number;
  const pending = S.closePending.has(n) || S.pending.has(n);
  if (!hasOpenPr(t)) {
    return btn({
      class: 'btn sm quiet close-btn',
      'data-key': 'close-btn', 'data-action': 'close-ticket',
      'data-ticket': String(n), 'data-focus': 'close-' + n,
      disabled: pending, title: 'Close'
    }, actionLabel('Close', 'Close'));
  }
  const hasField = Object.prototype.hasOwnProperty.call(t, 'can_close') && t.can_close != null;
  const canClose = t.can_close === true;
  const confirming = S.closeConfirm?.ticket === n && canClose;
  const title = !hasField
    ? 'Coming in a few minutes'
    : canClose
      ? (confirming ? 'Closes the pull request. Esc to cancel.' : 'Close the pull request')
      : 'Closing not available';
  return btn({
    class: `btn sm ${confirming ? 'primary is-confirming' : 'quiet'} close-btn`,
    'data-key': 'close-btn',
    'data-action': confirming ? 'confirm-close' : 'arm-close',
    'data-ticket': String(n),
    'data-focus': 'close-' + n,
    disabled: pending || !canClose,
    title,
    'aria-label': confirming ? title : null
  },
    actionLabel(confirming ? 'Confirm' : 'Close', confirming ? 'Confirm' : 'Close'),
    confirming && h('span', { class: 'merge-progress', 'aria-hidden': 'true' }));
}

function buildThreadHeader(t) {
  const pending = S.pending.has(t.number);
  const viewPr = safeUrl(t.pr_url);
  const branch = baseBranch();
  const notes = [];
  if (isMergeStatus(t)) {
    if (hasMergeConflict(t) && t.updating !== true) {
      notes.push(h('span', { class: 'merge-message merge-note conflict-line', text: `Conflicts with ${branch}. Fix it to merge.` }));
    } else if (t.updating !== true) {
      const err = S.mergeErrors.get(t.number);
      const note = visibleMergeNote(t);
      if (err) notes.push(h('span', { class: 'merge-message merge-error', role: 'alert', text: err }));
      else if (note && !(isStillCheckingNote(t) && (stillCheckingInfo(t).grace || t.can_merge === true))) {
        notes.push(h('span', { class: 'merge-message merge-note', text: note }));
      }
    }
  }
  const rowErr = S.rowErrors.get(t.number);
  if (rowErr) notes.push(h('span', { class: 'merge-message merge-error', role: 'alert', text: 'Not cleared: ' + rowErr }));
  if (t.status === 'question' && t.can_answer !== true && !(safeUrl(t.thread_url) || safeUrl(t.ticket_url))) {
    notes.push(h('span', { class: 'outcome-hint', text: 'Reply in the thread to continue.' }));
  }
  const prLabel = 'View PR' + (t.pr_number ? ' #' + t.pr_number : '');
  const acts = [
    !isViewer() && displayGroup(t) === 'needs' && buildCloseButton(t),
    viewPr && extLink(viewPr, {
      class: 'btn sm quiet view-pr-btn', 'data-key': 'view-pr-btn',
      title: prLabel, 'aria-label': prLabel, 'data-focus': 'thread-review'
    }, icon('external', 14), actionLabel('View PR', 'View PR')),
    !isViewer() && t.status === 'closed' && t.can_reopen === true && btn({
      class: 'btn sm quiet reopen-btn', 'data-key': 'reopen-btn',
      'data-action': 'reopen', 'data-ticket': String(t.number),
      'data-focus': 'reopen-' + t.number, disabled: pending, title: 'Reopen pull request'
    }, actionLabel('Reopen', 'Reopen')),
    !isViewer() && (isMergeStatus(t) || isMergingQueue(t)) && buildMergeButton(t, pending)
  ].filter(Boolean);
  return h('div', { class: 'thread-head-wrap', 'data-key': 'header' },
    h('header', { class: 'thread-head' },
      h('a', { class: 'back', href: '/', 'data-focus': 'back-btn' }, icon('arrowLeft'), h('span', { text: 'Inbox' })),
      h('div', { class: 'thread-head-main' },
        h('div', { class: 'thread-head-top' },
          statusIcon(t, true),
          h('h1', { class: 'thread-title', 'data-key': 'thread-title', text: t.title || '(untitled)', title: t.title || '' })),
        buildMetaLine(t)),
      acts.length > 0 && h('div', { class: 'thread-actions' }, ...acts)),
    notes.length > 0 && h('div', { class: 'thread-head-sub' }, h('p', { class: 'thread-head-line' }, ...notes)));
}

function answerPlaceholder(t) {
  const n = t?.number !== undefined ? '#' + t.number : 'this ticket';
  if (t.status === 'question') return 'Answer ' + n;
  if (t.status === 'pr_open') return 'Ask for a change on ' + n;
  if (['running', 'queued', 'waiting_ci'].includes(t.status)) return `Add something for ${n} when this finishes`;
  if (['failed', 'stopped', 'no_pr'].includes(t.status)) return `Add a note on ${n} and try again`;
  return 'Add something for ' + n;
}
function autosizeAnswer(el) {
  if (!el) return;
  el.style.height = 'auto';
  const max = (parseFloat(getComputedStyle(el).lineHeight) || 21) * 8 + 4;
  el.style.height = Math.min(el.scrollHeight, max) + 'px';
  el.style.overflowY = el.scrollHeight > max ? 'auto' : 'hidden';
}

function composerStatusText(t) {
  const branch = baseBranch(), mf = mergeQueueFailure(t);
  if (mf) return 'Not merged: ' + mergeFailureWords(mf).text;
  let out = '';
  if (isFixingCi(t)) out = 'Fixing CI' + (Number(t.ci_attempt || 0) > 1 ? ', try ' + t.ci_attempt : '');
  else if (isMergeStatus(t)) {
    const ci = ciEffective(t);
    out = t.updating === true ? 'Updating with ' + branch : hasMergeConflict(t) ? `Conflicts with ${branch}. Fix it to merge.`
      : mergeChecking(t) ? 'Checking for conflicts' : t.status === 'waiting_ci' ? 'Waiting for CI'
      : ['running', 'passed', 'failed'].includes(ci.state) ? ci.label : 'Pull request open';
  } else if (isMergingQueue(t)) out = queueStepLabel(t);
  else out = { question: 'Waiting for you', running: 'Working', queued: 'Queued', failed: 'Failed', stopped: 'Stopped', no_pr: 'Declined' }[t.status] || STATUS_WORD[t.status] || t.status || '';
  return (t.behind === true && out && !/behind/i.test(out)) ? `${out} · Behind ${branch}` : out;
}

function updateComposerPrimary(btn, t, text) {
  if (!btn) return;
  btn.dataset.ticket = String(t.number);
  const stop = ['running', 'queued', 'waiting_ci'].includes(t.status) && t.can_stop !== false && !String(text || '').trim();
  const canSend = t.can_answer === true || t.can_message === true;
  btn.className = 'composer-send' + (stop ? ' is-stop' : '');
  btn.dataset.action = stop ? 'stop' : 'send-answer';
  btn.disabled = stop ? S.pending.has(t.number) : (!canSend || !String(text || '').trim() || S.answerSending.has(t.number));
  btn.title = stop ? 'Stop' : 'Send';
  btn.setAttribute('aria-label', btn.title);
  btn.replaceChildren(icon(stop ? 'stop' : 'arrowUp', 16));
}

function buildComposer(t) {
  if (isViewer() || !t || t.status === 'merged' || t.status === 'closed') return null;
  const canSend = t.can_answer === true || t.can_message === true, ph = answerPlaceholder(t);
  const ta = h('textarea', { class: 'answer-input composer-input', rows: '1', placeholder: ph, 'aria-label': ph, 'data-focus': 'answer-' + t.number, disabled: !canSend, title: canSend ? null : 'Coming soon' });
  let draft = getDraft(t.number);
  const lastMine = (Array.isArray(t.messages) ? t.messages : []).slice().reverse().find((m) => m?.who === 'person' && (!m.name || m.name === S.data?.comment_author));
  if (draft && lastMine && draft.trim() === String(lastMine.text || '').trim()) { setDraft(t.number, ''); draft = ''; }
  ta.value = draft;
  const primary = h('button', { class: 'composer-send', type: 'button' });
  updateComposerPrimary(primary, t, ta.value);
  const since = ciSince(t), ciLive = t.status === 'waiting_ci' || isFixingCi(t) || (t.status === 'pr_open' && ciEffective(t).state === 'running');
  const mf = mergeQueueFailure(t), thread = safeUrl(t.thread_url), ticketUrl = safeUrl(t.ticket_url), gh = thread || ticketUrl;
  const acts = [
    t.status === 'question' && t.can_answer === true && t.recommendation && btn({
      class: 'btn sm quiet composer-action use-rec-btn',
      'data-action': 'use-recommendation', 'data-ticket': String(t.number),
      title: 'Use the recommendation'
    }, icon('check', 14), actionLabel('Use the recommendation', 'Use')),
    t.status === 'question' && t.can_answer === true && gh && extLink(gh, {
      class: 'btn sm quiet composer-action answer-gh-link',
      title: 'Answer on GitHub', 'aria-label': 'Answer on GitHub'
    }, icon('external', 14), actionLabel('Answer on GitHub', 'GitHub')),
    t.status === 'question' && t.can_answer !== true && gh && extLink(gh, {
      class: 'btn sm quiet composer-action', 'data-focus': 'answer-link'
    }, h('span', { text: 'Answer in ' + (placeName(gh) || 'the thread') }), icon('arrowRight', 14)),
    t.can_retry && btn({
      class: 'btn sm quiet composer-action', 'data-action': 'retry',
      'data-ticket': String(t.number), title: 'Retry',
      'data-focus': 'retry-' + t.number, disabled: S.pending.has(t.number)
    }, icon('retry', 14), actionLabel('Retry', 'Retry'))
  ].filter(Boolean);
  ta.addEventListener('input', () => {
    if (S.selected !== t.number) return;
    setDraft(t.number, ta.value);
    autosizeAnswer(ta);
    if (S.answerErrors.delete(t.number)) removeAnswerErrorNode();
    updateComposerPrimary(primary, findTicket(t.number) || t, ta.value);
  });
  ta.addEventListener('keydown', (e) => { if (e.key === 'Enter' && !e.shiftKey && !e.isComposing && e.keyCode !== 229) { e.preventDefault(); sendAnswer(t.number); } });
  const err = S.answerErrors.get(t.number);
  return h('div', { class: 'thread-composer', 'data-key': 'composer-' + t.number, 'data-composer-ticket': String(t.number) },
    err && h('p', { class: 'answer-error composer-error', role: 'alert', text: err }),
    h('div', { class: 'composer-bar composer-surface', 'data-composer': String(t.number) }, ta,
      h('div', { class: 'composer-row' },
        h('div', { class: 'composer-status' + (mf ? ' is-warn' : ''), title: mf || null },
          statusIcon(t, false),
          h('span', { class: 'composer-status-text', text: composerStatusText(t) }),
          ciLive && since > 0 && h('span', { class: 'composer-status-time', 'data-live-since': String(since), text: fmtDuration(Math.max(0, nowSec() - since)) })),
        h('div', { class: 'composer-actions' }, ...acts),
        primary)));
}

async function sendAnswer(n) {
  if (!S.data || S.answerSending.has(n) || S.selected !== n) return;
  const t = findTicket(n);
  if (!t || (t.can_answer !== true && t.can_message !== true)) return;
  const isAnswer = t.can_answer === true;
  const ta = $(`.answer-input[data-focus="answer-${n}"]`);
  if (ta && Number(ta.closest('[data-composer]')?.dataset.composer) !== Number(n)) return;
  const text = (ta ? ta.value : getDraft(n)).trim();
  if (!text) return ta?.focus();
  let id = S.answerIds.get(n);
  if (!id) { id = crypto?.randomUUID?.() || `${Date.now()}-${Math.random().toString(16).slice(2)}`; S.answerIds.set(n, id); }
  const snapshot = cloneTicket(t), now = Math.floor(nowSec());
  t.messages = (Array.isArray(t.messages) ? t.messages : []).concat([{ at: now, who: 'person', name: 'You', text, run: Number(t.run) || 0, pending: true, localId: id }]);
  if (isAnswer) Object.assign(t, { group: 'working', status: 'queued', can_answer: false });
  t.updated_at = now;
  S.answerSending.add(n); S.answerErrors.delete(n);
  Object.assign(S, { currentTab: 'chat', tabSelected: 'chat', tabTicket: n, chatForceBottom: true, focusAnswerPending: null });
  storeSet(KEYS.tab, 'chat');
  setDraft(n, '');
  if (ta) { ta.value = ''; ta.style.height = 'auto'; }
  renderInbox({ preserve: true });
  $(`.answer-input[data-focus="answer-${n}"]`)?.focus({ preventScroll: true });
  const params = new URLSearchParams({ csrf: S.data.csrf || '', text });
  params.set(isAnswer ? 'id' : 'number', isAnswer ? id : String(n));
  const res = await postAction(isAnswer ? '/api/answer?t=' + n : '/api/message', params);
  S.answerSending.delete(n);
  const cur = findTicket(n);
  if (res?.ok) {
    S.answerIds.delete(n);
    const sent = cur?.messages?.find((m) => m?.localId === id);
    if (sent) delete sent.pending;
    if (getDraft(n) === text) { setDraft(n, ''); const box = $(`.answer-input[data-focus="answer-${n}"]`); if (box?.value === text) box.value = ''; }
    setSr(`${isAnswer ? 'Answer' : 'Message'} sent for #${n}.`);
    if (S.route === 'inbox' || S.route === 'admin') renderInbox({ preserve: true });
  } else {
    if (cur) Object.assign(cur, snapshot);
    const restore = !getDraft(n);
    if (restore) setDraft(n, text);
    S.answerErrors.set(n, res?.error || 'The server did not answer.');
    if (S.route === 'inbox' || S.route === 'admin') renderInbox({ preserve: true });
    if (restore) { const box = $(`.answer-input[data-focus="answer-${n}"]`); if (box) { box.value = text; box.focus({ preventScroll: true }); autosizeAnswer(box); } }
    showToast(`Could not send ${isAnswer ? 'answer' : 'message'} for #${n}. ${res?.error || 'The server did not answer.'}`, 'error');
  }
}

/* ---------- inbox rendering ---------- */

function buildNeedsHeading(rows) {
  const others = hasStartedBy() ? S.data.tickets.filter((t) => !isClearedHidden(t.number) && displayGroup(t) === 'needs' && !matchesMine(t)).length : 0;
  return h('div', { class: 'grp grp-needs' },
    h('span', { class: 'grp-label', text: 'Needs you' }),
    h('span', { class: 'grp-count', text: String(rows.length) }),
    hasStartedBy() && mineActive() && others > 0 && h('span', { class: 'grp-others', text: `${others} from others` }),
    hasStartedBy() && h('span', { class: 'mine-switch', role: 'group', 'aria-label': 'Filter' },
      h('button', { class: 'mine-btn' + (!S.mineOnly ? ' is-on' : ''), type: 'button', 'data-mine': 'all', 'aria-pressed': String(!S.mineOnly) }, h('span', { text: 'All' })),
      h('button', { class: 'mine-btn' + (S.mineOnly ? ' is-on' : ''), type: 'button', 'data-mine': 'mine', 'aria-pressed': String(S.mineOnly) }, h('span', { text: 'Mine' }))));
}

function buildRow(t) {
  const title = t.title || '(untitled)', selected = S.selected === t.number, group = displayGroup(t);
  const gliding = S.rowSections.get(t.number) && S.rowSections.get(t.number) !== group;
  S.rowSections.set(t.number, group);
  const merging = group === 'merging', pos = Math.max(1, Number(t.queue_position) || 1);
  const branch = baseBranch();
  const liveState = merging ? (pos === 1 ? queueStepLabel(t) : ordinal(pos) + ' in line')
    : isFixingCi(t) ? 'Fixing CI' + (Number(t.ci_attempt || 0) > 1 ? ' · try ' + t.ci_attempt : '')
    : t.status === 'waiting_ci' ? 'Waiting for CI'
    : t.updating === true ? 'Updating with ' + branch
    : (hasMergeConflict(t) && isMergeStatus(t)) ? 'Conflicts' : null;
  const mf = mergeQueueFailure(t), c = changeCounts(t);
  const left = mf ? h('span', { class: 'row-notmerged', 'data-key': 'notmerged', title: mf, text: 'Not merged' })
    : liveState ? h('span', { class: 'row-live-state', 'data-key': 'live', title: liveState, text: liveState })
    : (c && !c.add && !c.del) ? h('span', { class: 'row-nochanges', 'data-key': 'counts', text: 'No changes' })
    : c ? countsNode(t, 'row-counts', 'counts')
    : ROW_FALLBACK[t.status] ? h('span', { class: 'row-live-state', 'data-key': 'state', title: ROW_FALLBACK[t.status], text: ROW_FALLBACK[t.status] })
    : h('span', { class: 'row-counts', 'data-key': 'counts', hidden: true });
  const since = merging ? (pos === 1 ? (t.queue_step === 'waiting_ci' ? ciSince(t) || Number(t.queued_at || 0) : Number(t.queued_at || t.updated_at || 0)) : 0)
    : t.status === 'waiting_ci' ? ciSince(t) || Number(t.updated_at || 0)
    : isFixingCi(t) ? Number(t.ci_started_at || t.started_at || t.updated_at || 0)
    : t.updating === true ? Number(t.queued_at || t.started_at || t.updated_at || 0) : 0;
  const login = String(t.started_by || '');
  let hash = 0; for (const ch of login.toLowerCase()) hash = (hash * 31 + ch.charCodeAt(0)) >>> 0;
  const err = S.rowErrors.get(t.number);
  return h('div', {
    class: `row${!merging && group === 'needs' ? ' needs' : ''}${selected ? ' is-selected' : ''}${gliding ? ' is-gliding' : ''}${S.mergeMoment?.ticket === t.number ? ' is-merged' : ''}${err ? ' has-error' : ''}`,
    'data-ticket': String(t.number), 'data-key': 'row-' + t.number, 'data-group': group
  },
    h('a', { class: 'row-link' + (merging ? ' merge-row-link' : ''), href: '/t/' + t.number, 'data-focus': 'row-' + t.number, 'aria-current': selected ? 'true' : null, title: merging ? `${title} · ${ordinal(pos)} in line` : title },
      h('span', { class: 'row-ico' + (merging ? ' merge-row-ico' : ''), 'data-key': 'ico' }, merging ? [icon('merged', 16), pos === 1 && h('span', { class: 'queue-ring', 'aria-hidden': 'true' })] : statusIcon(t, true)),
      h('span', { class: 'row-main', 'data-key': 'main' },
        h('span', { class: 'row-t', 'data-key': 'title', text: title, title }),
        h('span', { class: 'row-subline', 'data-key': 'subline' }, left,
          h('span', { class: 'row-right', 'data-key': 'right' },
            h('span', { class: 'row-num', 'data-key': 'num', text: '#' + t.number }),
            login ? h('span', { class: 'row-badge', 'data-key': 'badge', 'data-tone': String(hash % 8), title: login, 'aria-label': 'Started by ' + login, text: login.slice(0, 2).toUpperCase() }) : h('span', { class: 'row-badge', 'data-key': 'badge', hidden: true }),
            since > 0 ? h('span', { class: 'row-age', 'data-key': 'age', 'data-live-since': String(since), 'data-live-clock': '1', title: fmtFull(t.updated_at), text: fmtClock(Math.max(0, nowSec() - since)) })
              : h('span', { class: 'row-age', 'data-key': 'age', text: fmtAge(t.updated_at), title: fmtFull(t.updated_at), 'data-age-at': String(t.updated_at) }))))),
    err && h('div', { class: 'row-error', role: 'alert', text: 'Not cleared: ' + err }));
}

function needsWindow(side, rows, top) {
  const start = Math.min(Math.floor(top / ROW_PITCH), Math.max(0, rows.length - 1));
  const first = Math.max(0, start - 12), end = Math.min(rows.length, start + Math.ceil(window.innerHeight / ROW_PITCH) + 12);
  // Replace resized spacers rather than patching style attributes blocked by CSP.
  const spacer = (edge, count) => { const el = h('div', { 'aria-hidden': 'true', 'data-key': edge + count }); el.style.height = count * ROW_PITCH + 'px'; return el; };
  const nodes = rows.slice(first, end).map(buildRow);
  if (first) nodes.unshift(spacer('above', first));
  if (end < rows.length) nodes.push(spacer('below', rows.length - end));
  const height = window.innerHeight;
  side.onscroll = () => {
    if (height === window.innerHeight && Math.abs(Math.floor(side.scrollTop / ROW_PITCH) - start) < 6) return;
    patchChildren(side, h('div', null, buildNeedsHeading(rows), ...needsWindow(side, rows, side.scrollTop)));
  };
  return nodes;
}

function renderInbox(opts = {}) {
  if (!S.data || (S.route !== 'inbox' && S.route !== 'admin')) return;
  const oldView = $('#view');
  if (S.route === 'inbox' && !oldView) return;
  const oldList = $('#side-main'), oldDet = oldView && $('.detail-pane', oldView);
  const listTop = oldList ? oldList.scrollTop : S.listScroll, detTop = oldDet ? oldDet.scrollTop : 0;
  const oldChatBottom = oldDet ? oldDet.scrollHeight - oldDet.scrollTop - oldDet.clientHeight < 40 : true;
  const oldTicket = S.tabTicket, winY = window.scrollY;
  const ae = document.activeElement, fk = ae?.dataset?.focus || null;
  const caret = (ae?.tagName === 'INPUT' && typeof ae.selectionStart === 'number') ? [ae.selectionStart, ae.selectionEnd] : null;
  const inDet = !!ae?.closest?.('.main-pane'), inList = !!ae?.closest?.('#side-main, #side-shelves, .sidebar');

  const visible = visibleTickets(), needsRows = visible.filter((t) => displayGroup(t) === 'needs');
  if (oldList) {
    let target = opts.preserve && !opts.resetList ? listTop : 0;
    oldList.onscroll = null;
    const nodes = [buildNeedsHeading(needsRows)];
    if (!visible.length) nodes.push(h('div', { class: 'empty' }, h('span', { class: 'empty-k', text: 'Inbox' }), h('p', { text: 'All clear. Nothing needs you right now.' })));
    else if (!needsRows.length) nodes.push(h('div', { class: 'side-empty', text: 'Nothing needs you right now.' }));
    else {
      const idx = opts.reveal ? needsRows.findIndex((t) => t.number === opts.reveal) : -1;
      if (idx >= 0 && Math.abs(idx - Math.floor(target / ROW_PITCH)) > 10) target = idx * ROW_PITCH;
      nodes.push(...needsWindow(oldList, needsRows, target));
    }
    patchChildren(oldList, h('div', null, ...nodes));
    oldList.scrollTop = target;
    if (oldList.offsetParent !== null) S.listScroll = target;
  }

  const sideShelves = $('#side-shelves');
  if (sideShelves) {
    const all = S.data.tickets.filter((t) => !isClearedHidden(t.number) && matchesMine(t));
    const defs = [['merging', 'Merging', S.shelves.merging], ['ci', 'Waiting on CI', S.shelves.ci], ['working', 'Working', S.shelves.working], ['done', 'Done', false]];
    patchChildren(sideShelves, h('div', null, ...defs.map(([key, label, open]) => {
      const rows = groupRows(all, key), expanded = S.shelfExpanded === key;
      return h('section', { class: 'shelf' + (open ? ' is-open' : ''), 'data-shelf': key },
        h('button', { class: 'shelf-head', type: 'button', 'data-shelf-toggle': key, 'aria-expanded': String(open), 'data-focus': 'shelf-' + key },
          h('span', { class: 'shelf-caret' }, icon('chevronRight', 12)), h('span', { class: 'shelf-label', text: label }), h('span', { class: 'shelf-count', text: String(rows.length) })),
        open && (!rows.length ? h('div', { class: 'shelf-empty', text: 'Nothing running' }) : [
          h('div', { class: 'shelf-list' + (expanded ? ' is-expanded' : ''), 'data-shelf-list': key }, ...(expanded ? rows : rows.slice(0, 4)).map(buildRow)),
          rows.length > 4 && !expanded && h('button', { class: 'shelf-more', type: 'button', 'data-shelf-more': key, 'data-focus': 'shelf-more-' + key }, h('span', { text: `${rows.length - 4} more` }))
        ]));
    })));
  }

  if (S.route === 'admin') return updateNav();
  const sel = S.missingTicket !== null ? null : (S.selected !== null ? findTicket(S.selected) : null);
  ensureOutputState(sel);
  let activeKey = 'chat';
  const view = h('div', { id: 'view', class: 'view' + (S.detailOpen ? ' view-detail' : '') });
  const detPane = h('section', { class: 'detail-pane', 'data-key': 'detail', 'aria-label': 'Ticket detail', tabindex: '-1' });
  if (sel) {
    const tabs = threadTabsData(sel), keys = tabs.map((x) => x.key);
    if (S.tabTicket !== sel.number) { S.tabTicket = sel.number; S.currentTab = (sel.status === 'question' || sel.status === 'running') ? 'chat' : (keys.includes(S.tabSelected) ? S.tabSelected : 'chat'); }
    else if (!keys.includes(S.currentTab)) S.currentTab = keys.includes(S.tabSelected) ? S.tabSelected : 'chat';
    activeKey = S.currentTab || 'chat';
    view.appendChild(buildThreadHeader(sel));
    view.appendChild(buildTracker(sel));
    view.appendChild(h('div', { class: 'thread-tabbar-wrap', 'data-key': 'tabbar' },
      h('div', { class: 'tab-bar', role: 'tablist', 'aria-label': 'Ticket details', 'data-key': 'tabbar-inner' },
        ...tabs.map((tab) => h('button', {
          class: 'tab-btn', type: 'button', role: 'tab', id: 'tab-' + tab.key, 'aria-controls': 'panel-' + tab.key,
          'aria-selected': String(tab.key === activeKey), tabindex: tab.key === activeKey ? '0' : '-1',
          'data-tab': tab.key, 'data-key': 'tab-' + tab.key, 'data-focus': 'tab-' + tab.key
        }, h('span', { text: tab.label }), tab.mark, tab.count !== undefined && h('span', { class: 'tab-count', text: String(tab.count) }))))));
    const panelBody = {
      chat: () => [
        buildThread(sel),
        btn({ class: 'chat-latest', 'data-action': 'chat-latest', hidden: true }, h('span', { text: 'Latest' }))
      ],
      plan: () => [mdEl('div', 'md plan-body', planText(sel), true)],
      tests: () => [buildChecks(sel)],
      decisions: () => [h('section', { class: 'sec', 'aria-label': 'Decisions made' },
        h('ul', { class: 'decisions' }, ...(sel.decisions || []).map((it) => h('li', null, h('span', null, mdInline(it))))))],
      history: () => [h('section', { class: 'sec', 'aria-label': 'History' },
        h('ol', { class: 'timeline' }, ...visibleTimelineItems(sel).map((ev) => h('li', { 'data-timeline-key': `${ev.at || 0}|${ev.text}` },
          h('time', { datetime: ev.at ? new Date(ev.at * 1000).toISOString() : null, title: fmtFull(ev.at), text: fmtTime(ev.at) }),
          h('span', { class: 'tl-mark', 'aria-hidden': 'true' }),
          h('span', { class: 'tl-text' }, mdInline(ev.text))))))]
    };
    for (const tab of tabs) {
      const body = panelBody[tab.key] ? panelBody[tab.key]() : [mdEl('div', 'md', tab.evidence, true)];
      detPane.appendChild(h('div', {
        class: 'tab-panel' + (tab.key === 'chat' ? ' chat-panel' : ' tab-panel-body'),
        role: 'tabpanel', id: 'panel-' + tab.key, 'aria-labelledby': 'tab-' + tab.key,
        'data-tab-panel': tab.key, 'data-key': 'panel-' + tab.key, hidden: tab.key !== activeKey
      }, ...body));
    }
    view.appendChild(detPane);
    const comp = buildComposer(sel);
    if (comp) view.appendChild(comp);
  } else if (S.missingTicket !== null) {
    detPane.appendChild(h('div', { class: 'detail' },
      h('a', { class: 'back', href: '/', 'data-focus': 'back-btn' }, icon('arrowLeft'), h('span', { text: 'Inbox' })),
      h('div', { class: 'det-eyebrow' }, h('span', { text: 'Not found' })),
      h('h2', { text: `Ticket #${S.missingTicket} is not in this inbox.` }),
      h('p', { class: 'det-summary', text: 'The link may be old, or the ticket was removed from the list.' }),
      h('div', { class: 'det-actions' }, h('a', { class: 'btn primary', href: '/', 'data-go': 'inbox' }, icon('arrowLeft'), h('span', { text: 'Back to inbox' })))));
    view.appendChild(detPane);
  } else {
    detPane.appendChild(!S.data.tickets.length || !visible.length
      ? h('div', { class: 'detail-empty' }, h('h2', { text: 'All clear.' }), h('p', { text: 'Nothing needs you right now. New work will show up here when it needs a decision.' }))
      : h('div', { class: 'detail-empty' }, h('span', { class: 'empty-k', text: 'Detail' }), h('h2', { text: 'No ticket selected.' }), h('p', { text: 'Pick a ticket from the list to see what happened.' })));
    view.appendChild(detPane);
  }

  if (oldView.parentNode) patchNode(oldView, view);
  $('#app')?.classList.toggle('detail-open', !!S.detailOpen);
  $('#app')?.classList.remove('view-admin');
  $('.main-pane')?.classList.remove('is-admin');

  const pane = $('.detail-pane');
  if (pane) {
    const saved = S.tabScroll[`${S.tabTicket || ''}:${S.currentTab || 'chat'}`];
    if (S.currentTab === 'chat') {
      pane.scrollTop = (!opts.preserve || !oldDet || opts.resetDetail || (oldChatBottom && oldTicket === S.tabTicket) || S.chatForceBottom) ? pane.scrollHeight : detTop;
      S.chatForceBottom = false;
    } else pane.scrollTop = (opts.preserve && !opts.resetDetail && oldTicket === S.tabTicket) ? (saved ?? detTop) : (saved ?? 0);
    if (!pane._chatBound) {
      pane._chatBound = true;
      pane.addEventListener('scroll', () => {
        if (S.currentTab !== 'chat') return;
        const atBottom = pane.scrollHeight - pane.scrollTop - pane.clientHeight < 40;
        S.chatAtBottom = atBottom;
        const lat = $('.chat-latest', pane);
        if (lat) lat.hidden = atBottom;
      }, { passive: true });
    }
    const lat = $('.chat-latest', pane);
    if (lat) lat.hidden = S.currentTab !== 'chat' || pane.scrollHeight - pane.scrollTop - pane.clientHeight < 40;
  }

  if (opts.resetWindow) window.scrollTo(0, 0);
  else if (opts.preserve) window.scrollTo(0, winY);
  if (fk) {
    const el = $(`[data-focus="${fk}"]`);
    if (el) {
      el.focus({ preventScroll: true });
      if (caret && el.tagName === 'INPUT') { try { el.setSelectionRange(caret[0], caret[1]); } catch {} }
    } else if (inDet) pane?.focus({ preventScroll: true });
    else if (inList) oldList?.focus({ preventScroll: true });
  }
  const ansBox = $('.answer-input', $('#view'));
  if (ansBox) autosizeAnswer(ansBox);
  if (sel && S.focusAnswerPending === sel.number) {
    S.focusAnswerPending = null;
    if (sel.can_answer === true && sel.status === 'question' && !isMobile()) ansBox?.focus({ preventScroll: true });
  }
  const vp = $('.live-viewport', $('#view'));
  if (vp) {
    vp.scrollTop = S.output.autoFollow ? vp.scrollHeight : S.output.scrollTop;
    S.output.scrollTop = vp.scrollTop;
    vp.addEventListener('scroll', () => {
      S.output.scrollTop = vp.scrollTop;
      const bottom = vp.scrollHeight - vp.scrollTop - vp.clientHeight < 24;
      S.output.autoFollow = bottom;
      if (bottom) { S.output.newSincePause = false; const nb = $('.live-new', $('#view')); if (nb) nb.hidden = true; }
    }, { passive: true });
  }
  updateChrome(); tickLive(); updateDocTitle(); syncLive(); updateLivePanelDom();
}

function renderLoadError() {
  $('#view')?.replaceWith(h('div', { id: 'view', class: 'view admin-view' },
    h('div', { class: 'admin-error' },
      h('span', { class: 'empty-k', text: 'Connection' }),
      h('h1', { text: 'Could not load the inbox.' }),
      h('p', { text: 'The server did not answer. Try again.' }),
      h('button', { class: 'btn primary', type: 'button', 'data-action': 'reload' }, icon('retry'), h('span', { text: 'Try again' })))));
  updateDocTitle();
}

/* ---------- routing and selection ---------- */

function parsePath() {
  const p = location.pathname;
  if (p === '/admin' || p.startsWith('/admin/')) return { route: 'admin', ticket: null, detail: false };
  const m = p.match(/^\/t\/(\d+)\/?$/);
  return m ? { route: 'inbox', ticket: Number(m[1]), detail: true } : { route: 'inbox', ticket: null, detail: false };
}

function openTicket(n, push) {
  const t = findTicket(n);
  if (!t) return;
  Object.assign(S, { missingTicket: null, selected: n, detailOpen: true });
  if (t.status === 'question' && t.can_answer === true) S.focusAnswerPending = n;
  if (push) { S.canGoBack = true; history.pushState({ fromInbox: true }, '', '/t/' + n); }
  renderInbox({ preserve: true, resetDetail: true, resetWindow: isMobile() });
  if (isMobile()) $('.detail-pane')?.focus({ preventScroll: true });
  updateDocTitle();
  setSr(`Ticket #${n} opened. ${t.title || ''}`);
}

function goBackToList() {
  if (S.canGoBack) return history.back();
  history.pushState({}, '', '/');
  Object.assign(S, { route: 'inbox', detailOpen: false, canGoBack: false, missingTicket: null });
  renderInbox({ preserve: true });
  updateNav();
  setSr('Back to the inbox list.');
}

function setFilter(f) {
  if (S.route !== 'inbox' || S.detailOpen || location.pathname !== '/') {
    $('.main-pane')?.classList.remove('is-admin');
    history.pushState({}, '', '/');
    Object.assign(S, { route: 'inbox', detailOpen: false, canGoBack: false });
  }
  S.filter = 'all'; S.missingTicket = null;
  if (f in S.shelves) { S.shelves[f] = true; saveShelfState(); }
  updateNav();
  renderInbox({ preserve: true, resetList: true, resetDetail: true });
  setSr('Showing ' + ({ merging: 'Merging', ci: 'Waiting on CI', working: 'Working', done: 'Done' }[f] || 'Inbox') + '.');
}

function navigateInbox() {
  if (S.route !== 'inbox' || location.pathname !== '/') history.pushState({}, '', '/');
  Object.assign(S, { route: 'inbox', filter: 'all', detailOpen: false, canGoBack: false, missingTicket: null });
  if (S.selected === null || !findTicket(S.selected)) S.selected = pickDefault();
  if (S.data) renderInbox({ preserve: true, resetWindow: isMobile() });
  updateNav(); updateDocTitle();
}

async function navigateAdmin() {
  if (S.route === 'admin' && location.pathname === '/admin') return;
  S.returnTicket = (S.route === 'inbox' && S.selected !== null && (S.detailOpen || !isMobile())) ? S.selected : null;
  S.adminDirty = false;
  history.pushState({}, '', '/admin');
  Object.assign(S, { route: 'admin', detailOpen: false });
  window.scrollTo(0, 0);
  updateNav();
  if (!S.settings) await loadSettings();
  renderAdmin();
}

function performLeaveAdmin(dest) {
  const ticket = dest?.ticket != null && findTicket(dest.ticket) ? Number(dest.ticket) : null;
  Object.assign(S, { adminDirty: false, discardTarget: null, route: 'inbox' });
  const bar = $('.discard-bar'); if (bar) bar.hidden = true;
  $('#app')?.classList.remove('view-admin');
  if (ticket !== null) {
    Object.assign(S, { selected: ticket, missingTicket: null, detailOpen: true, canGoBack: false });
    history.pushState({}, '', '/t/' + ticket);
    renderInbox({ preserve: true, resetDetail: true, resetWindow: isMobile() });
    updateNav(); updateDocTitle();
  } else navigateInbox();
}

function requestLeaveAdmin(target) {
  if (S.route !== 'admin') return false;
  const dest = target?.ticket !== undefined ? target : { ticket: S.returnTicket };
  if (!S.adminDirty) { performLeaveAdmin(dest); return true; }
  S.discardTarget = dest;
  const bar = $('.discard-bar');
  if (bar) { bar.hidden = false; $('[data-discard-cancel]', bar)?.focus({ preventScroll: true }); }
  return true;
}

function onPopState() {
  const r = parsePath();
  if (r.route === 'admin') {
    Object.assign(S, { route: 'admin', detailOpen: false });
    updateNav();
    return S.settings ? renderAdmin() : loadSettings().then(renderAdmin);
  }
  Object.assign(S, { route: 'inbox', canGoBack: false, detailOpen: r.ticket !== null });
  if (r.ticket !== null) {
    if (findTicket(r.ticket)) { S.missingTicket = null; S.selected = r.ticket; }
    else { S.missingTicket = r.ticket; if (S.selected === null) S.selected = pickDefault(); }
  } else {
    S.missingTicket = null;
    if (S.selected === null || !findTicket(S.selected)) S.selected = pickDefault();
  }
  if (S.data) renderInbox({ preserve: true });
  updateNav();
}

function moveSelection(delta) {
  const vis = S.route === 'inbox' && S.data ? visibleTickets() : [];
  if (!vis.length) return;
  const cur = Math.max(0, vis.findIndex((t) => t.number === S.selected));
  const t = vis[Math.max(0, Math.min(vis.length - 1, cur + delta))];
  if (!t) return;
  S.selected = t.number; S.missingTicket = null;
  if (S.route === 'inbox' && S.detailOpen && location.pathname !== '/t/' + t.number) history.replaceState(history.state, '', '/t/' + t.number);
  if (t.status === 'question' && t.can_answer === true) S.focusAnswerPending = t.number;
  if (isMobile() && S.detailOpen) {
    renderInbox({ preserve: true, resetDetail: true, resetWindow: true });
    $('.detail-pane')?.focus({ preventScroll: true });
    updateDocTitle();
  } else {
    renderInbox({ preserve: true, resetDetail: true, reveal: t.number });
    const row = $(`[data-focus="row-${t.number}"]`);
    row?.focus({ preventScroll: true });
    row?.scrollIntoView({ block: 'nearest' });
  }
  setSr(`Ticket #${t.number}. ${STATUS_WORD[t.status] || t.status}. ${t.title || ''}`);
}

/* ---------- actions, confirms and undo ---------- */

function cancelConfirm(kind, render) {
  const c = S[kind];
  if (!c) return;
  clearTimeout(c.timer);
  S[kind] = null;
  if (render && S.route === 'inbox') renderInbox({ preserve: true });
}
function armConfirm(kind, t) {
  cancelConfirm(kind, false);
  const timer = setTimeout(() => {
    if (S[kind]?.ticket === t.number) { S[kind] = null; if (S.route === 'inbox' && S.data) renderInbox({ preserve: true }); }
  }, 5000);
  S[kind] = { ticket: t.number, sha: t.head_sha, conflict: hasMergeConflict(t), at: Date.now(), timer };
  if (kind === 'mergeConfirm') { S.mergeErrors.delete(t.number); S.mergeFadeFor = t.number; }
  renderInbox({ preserve: true });
}
const armMerge = (t) => { if (mergeCanArm(t)) armConfirm('mergeConfirm', t); };
const armClose = (t) => { if (t && hasOpenPr(t) && t.can_close === true) armConfirm('closeConfirm', t); };

function reconcileMergeState() {
  const c = S.mergeConfirm;
  if (!c) return false;
  const t = findTicket(c.ticket);
  const shaChanged = !!t && t.status === 'pr_open' && mergeShaReady(t) && t.head_sha !== c.sha;
  if (!t || !isMergeStatus(t) || !mergeShaReady(t) || shaChanged || t.updating === true) {
    cancelConfirm('mergeConfirm', false);
    if (shaChanged) S.mergeErrors.set(t.number, t.head_by === 'factory' ? `Just updated with ${baseBranch()}. Merge again.` : 'The branch changed. Review it again.');
    return true;
  }
  return false;
}

async function confirmMerge(t) {
  const c = S.mergeConfirm;
  if (!t || !c || c.ticket !== t.number || Date.now() - c.at < 400) return;
  if (!mergeShaReady(t) || t.head_sha !== c.sha || hasMergeConflict(t) !== c.conflict) {
    cancelConfirm('mergeConfirm', false);
    S.mergeErrors.set(t.number, 'The branch changed. Review it again.');
    return renderInbox({ preserve: true });
  }
  cancelConfirm('mergeConfirm', false);
  S.mergePending.add(t.number); S.mergeErrors.delete(t.number); S.mergeFadeFor = t.number;
  renderInbox({ preserve: true });
  const params = new URLSearchParams({ csrf: S.data?.csrf || '', sha: c.sha });
  const res = await postAction((c.conflict ? '/api/fix-conflict?t=' : '/api/merge?t=') + t.number, params);
  S.mergePending.delete(t.number);
  if (!res?.ok) { S.mergeErrors.set(t.number, res?.error || 'The server did not answer.'); return renderInbox({ preserve: true }); }
  if (res.merged_by) t.merged_by = res.merged_by;
  if (res.ticket) Object.assign(t, res.ticket);
  const queued = !!(res.queued === true || res.status === 'merging' || res.queue_position !== undefined || res.queue_step || ['merging'].includes(res.ticket?.status) || ['merging'].includes(res.ticket?.group));
  if (queued) {
    if (!res.ticket) Object.assign(t, { status: 'merging', group: 'merging', queue_position: res.queue_position || t.queue_position || 1, ...(res.queue_step && { queue_step: res.queue_step }), ...(res.queued_at && { queued_at: res.queued_at }) });
    S.mergeMoment = null;
    renderInbox({ preserve: true });
    setSr(`Merge queued for #${t.number}.`);
  } else if (c.conflict) {
    renderInbox({ preserve: true });
    setSr(`Fixing conflict for #${t.number}.`);
    loadState({ force: true });
  } else {
    S.mergeMoment = { ticket: t.number };
    renderInbox({ preserve: true });
    setTimeout(() => finalizeMerge(t.number), reducedMotion() ? 0 : 600);
  }
}

function finalizeMerge(n) {
  S.mergeMoment = null;
  const t = findTicket(n);
  if (t && !isMergingQueue(t)) {
    const now = Math.floor(nowSec());
    Object.assign(t, { status: 'merged', group: 'done', can_merge: false, can_dismiss: false, can_retry: false, can_stop: false, updated_at: now });
    t.timeline = (Array.isArray(t.timeline) ? t.timeline : []).concat([{ at: now, text: 'Merged by you' }]);
    setSr(`Merged #${n}.`);
  }
  renderInbox({ preserve: true });
}

async function cancelMergeQueue(n) {
  const t = findTicket(n);
  if (!t || S.mergeCancelPending.has(n)) return;
  S.mergeCancelPending.add(n); S.mergeErrors.delete(n);
  renderInbox({ preserve: true });
  const res = await postAction('/api/merge/cancel?t=' + n, new URLSearchParams({ csrf: S.data?.csrf || '', sha: mergeShaReady(t) ? t.head_sha : '' }));
  S.mergeCancelPending.delete(n);
  if (res?.ok) { setSr(`Merge cancelled for #${n}.`); renderInbox({ preserve: true }); loadState({ force: true }); }
  else {
    const msg = res?.error || 'The server did not answer.';
    S.mergeErrors.set(n, msg);
    renderInbox({ preserve: true });
    showToast(`Could not cancel merge for #${n}. ${msg}`, 'error');
  }
}

async function confirmClose(t) {
  const c = S.closeConfirm;
  if (!t || !c || c.ticket !== t.number || Date.now() - c.at < 400) return;
  cancelConfirm('closeConfirm', false);
  S.closePending.add(t.number);
  renderInbox({ preserve: true });
  const res = await postAction('/api/close?t=' + t.number, new URLSearchParams({ csrf: S.data?.csrf || '', sha: c.sha || t.head_sha || '' }));
  S.closePending.delete(t.number);
  if (res?.ok) {
    if (res.ticket) Object.assign(t, res.ticket);
    else Object.assign(t, { status: 'closed', group: 'done', can_close: false, can_reopen: true, updated_at: Math.floor(nowSec()) });
    renderInbox({ preserve: true });
    setSr(`Closed #${t.number}.`);
    loadState({ force: true });
  } else {
    renderInbox({ preserve: true });
    showToast(`Could not close #${t.number}. ${res?.error || 'The server did not answer.'}`, 'error');
  }
}

async function ticketAction(n, { can, url, mutate, okSr, errVerb, reload, applyRes }) {
  if (S.pending.has(n)) return;
  const t = findTicket(n);
  if (!t || !can(t)) return;
  const snapshot = { ...t }, now = Math.floor(Date.now() / 1000);
  S.pending.add(n);
  mutate?.(t, now);
  renderInbox({ preserve: true });
  const res = await postAction(url, new URLSearchParams({ csrf: S.data?.csrf || '' }));
  S.pending.delete(n);
  if (res?.ok) {
    applyRes?.(t, res);
    setSr(okSr(n));
    renderInbox({ preserve: true });
    if (reload) loadState({ force: true });
  } else {
    Object.assign(t, snapshot);
    renderInbox({ preserve: true });
    showToast(`Could not ${errVerb} #${n}. ${res?.error || 'The server did not answer.'}`, 'error');
  }
}

const appendTimeline = (t, at, text) => { t.timeline = (Array.isArray(t.timeline) ? t.timeline : []).concat([{ at, text }]); };
const doStop = (n) => ticketAction(n, {
  can: (t) => t.can_stop,
  url: '/api/stop?t=' + n,
  errVerb: 'stop',
  okSr: (id) => `Stopped #${id}.`,
  mutate: (t, now) => {
    const text = 'Stopped by you. No PR was opened.';
    Object.assign(t, {
      group: 'done', status: 'stopped', can_stop: false, can_retry: true,
      can_dismiss: false, ended_at: now, updated_at: now, summary: text,
      next: { text, action: 'none', url: '' }
    });
    appendTimeline(t, now, text);
  }
});
const doRetry = (n) => ticketAction(n, {
  can: (t) => t.can_retry,
  url: '/api/retry?t=' + n,
  errVerb: 'retry',
  okSr: (id) => `Retry queued for #${id}.`,
  mutate: (t, now) => {
    const text = 'Retry queued. The result appears here when it finishes.';
    Object.assign(t, {
      status: 'queued', group: 'working', run: (Number(t.run) || 0) + 1,
      can_retry: false, can_stop: false, can_dismiss: false,
      started_at: null, created_at: now, ended_at: 0, stages: [],
      updated_at: now, summary: text, next: { text, action: 'none', url: '' }
    });
    appendTimeline(t, now, 'Retry queued by you');
  }
});
const doDismiss = (n) => ticketAction(n, {
  can: (t) => t.can_dismiss, url: `/tickets/${n}/dismiss`, errVerb: 'clear', okSr: (id) => `Cleared #${id}.`,
  mutate: (t, now) => { Object.assign(t, { group: 'done', can_dismiss: false, updated_at: now, summary: 'Cleared by you.', next: { text: 'Cleared by you.', action: 'none', url: '' } }); appendTimeline(t, now, 'Cleared by you'); }
});
const doRunCi = (n) => ticketAction(n, {
  can: (t) => t.can_run_ci, url: `/tickets/${n}/run-ci`, errVerb: 'allow CI for', okSr: (id) => `CI requested for #${id}.`,
  mutate: (t, now) => { Object.assign(t, { ci: 'requested', can_run_ci: false, updated_at: now }); appendTimeline(t, now, 'CI requested by you'); }
});
const doReopen = (n) => ticketAction(n, {
  can: (t) => t.can_reopen === true, url: '/api/reopen?t=' + n, errVerb: 'reopen', okSr: (id) => `Reopened #${id}.`, reload: true,
  applyRes: (t, res) => { if (res.ticket) Object.assign(t, res.ticket); else Object.assign(t, { status: 'pr_open', group: 'needs', can_reopen: false, can_close: true }); }
});

async function doPauseToggle() {
  if (S.pausePending || !S.data) return;
  const was = !!S.data.paused;
  S.pausePending = true; S.data.paused = !was;
  updateChrome(); renderInbox({ preserve: true });
  const res = await postAction(was ? '/api/resume' : '/api/pause');
  S.pausePending = false;
  if (res?.ok) setSr(S.data.paused ? 'New work paused.' : 'New work resumed.');
  else { S.data.paused = was; showToast(`Could not ${was ? 'resume' : 'pause'} new work. ${res?.error || 'The server did not answer.'}`, 'error'); }
  updateChrome(); renderInbox({ preserve: true });
}

function updateUndoBar() {
  const bar = $('#undo-bar');
  if (!bar) return;
  const count = S.clearBatch?.ids.size || 0;
  bar.hidden = !count;
  if (count) { const txt = $('.undo-text', bar); if (txt) txt.textContent = `${S.clearBatch.verb || 'Cleared'} ${count}`; }
}

function clearRows(nums, opts = {}) {
  if (isViewer() || !S.data) return;
  const ids = [...new Set(nums.map(Number))].filter((n) => Number.isFinite(n) && !isClearedHidden(n) && findTicket(n)?.can_dismiss !== false && findTicket(n));
  if (!ids.length) return;
  const verb = opts.verb || 'Cleared';
  const batch = (S.clearBatch ||= { ids: new Set(), timer: null, verb });
  batch.verb = verb;
  ids.forEach((n) => { batch.ids.add(n); S.hiddenCleared.add(n); S.pending.add(n); S.rowErrors.delete(n); });
  clearTimeout(batch.timer);
  batch.timer = setTimeout(() => commitClearBatch(batch), 6000);
  updateUndoBar();
  setSr(`${verb} ${ids.length} ${ids.length === 1 ? 'ticket' : 'tickets'}. Undo for 6 seconds.`);
  const rowEls = ids.map((n) => $(`.row[data-ticket="${n}"]`)).filter(Boolean);
  const finish = () => { S.clearAnimTimer = null; if (S.data && (S.route === 'inbox' || S.route === 'admin')) renderInbox({ preserve: true, resetDetail: true }); };
  clearTimeout(S.clearAnimTimer);
  if (!reducedMotion() && rowEls.length) {
    const maxDelay = Math.min((rowEls.length - 1) * 22, 220);
    rowEls.forEach((el, i) => {
      el.style.overflow = 'hidden';
      animateEl(el, [{ height: el.getBoundingClientRect().height + 'px', opacity: 1 }, { height: '0px', opacity: 0 }],
        { duration: 180, delay: Math.min(i * 22, 220), easing: 'cubic-bezier(.2,.7,.3,1)', fill: 'forwards' });
    });
    S.clearAnimTimer = setTimeout(finish, 180 + maxDelay);
  } else finish();
}

function undoClear() {
  const batch = S.clearBatch;
  if (!batch) return;
  clearTimeout(batch.timer); clearTimeout(S.clearAnimTimer);
  const ids = Array.from(batch.ids);
  ids.forEach((n) => { S.hiddenCleared.delete(n); S.pending.delete(n); });
  S.clearBatch = null;
  updateUndoBar();
  if (S.data && (S.route === 'inbox' || S.route === 'admin')) renderInbox({ preserve: true, resetDetail: true });
  setSr(`Restored ${ids.length} ${ids.length === 1 ? 'ticket' : 'tickets'}.`);
}

async function commitClearBatch(batch) {
  if (!batch || S.clearBatch !== batch) return;
  clearTimeout(batch.timer); S.clearBatch = null; updateUndoBar();
  const ids = Array.from(batch.ids), now = Math.floor(Date.now() / 1000);
  const results = await Promise.all(ids.map(async (n) => ({ n, res: await postAction(`/tickets/${n}/dismiss`) })));
  let failed = 0;
  for (const { n, res } of results) {
    const t = findTicket(n);
    if (res?.ok && t) { Object.assign(t, { group: 'done', can_dismiss: false, updated_at: now, summary: 'Cleared by you.', next: { text: 'Cleared by you.', action: 'none', url: '' } }); appendTimeline(t, now, 'Cleared by you'); }
    else if (!res?.ok) { failed++; const r = res?.error || 'The server did not answer.'; S.rowErrors.set(n, r); showToast(`Could not clear #${n}. ${r}`, 'error'); }
    S.hiddenCleared.delete(n); S.pending.delete(n);
  }
  if (S.data && (S.route === 'inbox' || S.route === 'admin')) renderInbox({ preserve: true, resetDetail: true });
  if (failed) setAlert(`Could not close ${failed} ${failed === 1 ? 'ticket' : 'tickets'}.`);
  else setSr(`${batch.verb || 'Cleared'} ${ids.length}.`);
}

function flushClearOnPageHide() {
  const batch = S.clearBatch;
  if (!batch?.ids.size) return;
  clearTimeout(batch.timer);
  const ids = Array.from(batch.ids);
  S.clearBatch = null;
  ids.forEach((n) => { S.hiddenCleared.delete(n); S.pending.delete(n); });
  updateUndoBar();
  for (const n of ids) {
    try { fetch(`/tickets/${n}/dismiss`, { method: 'POST', body: new URLSearchParams({ csrf: S.data?.csrf || '' }), credentials: 'same-origin', keepalive: true, headers: { Accept: 'application/json' } }); } catch {}
  }
}

function clearFinished() {
  const rows = (S.data?.tickets || []).filter((t) => !isClearedHidden(t.number) && t.can_dismiss !== false && ['failed', 'stopped', 'no_pr'].includes(t.status) && !hasOpenPr(t));
  if (rows.length) clearRows(rows.map((t) => t.number), { verb: 'Cleared' });
}

async function handleAction(el) {
  const kind = el.dataset.action, n = Number(el.dataset.ticket), t = findTicket(n);
  if (kind === 'stop') return doStop(n);
  if (kind === 'retry') return doRetry(n);
  if (kind === 'run-ci') return doRunCi(n);
  if (kind === 'reopen') return doReopen(n);
  if (kind === 'pause') return doPauseToggle();
  if (kind === 'send-answer') return sendAnswer(n);
  if (kind === 'arm-merge' && t) return armMerge(t);
  if (kind === 'confirm-merge' && t) return confirmMerge(t);
  if (kind === 'merge-cancel') return cancelMergeQueue(n);
  if (kind === 'arm-close' && t) return armClose(t);
  if (kind === 'confirm-close' && t) return confirmClose(t);
  if (kind === 'close-ticket') return clearRows([n], { verb: 'Closed' });
  if (kind === 'dismiss') return t?.group === 'needs' ? clearRows([n]) : doDismiss(n);
  if (kind === 'use-recommendation' && t?.recommendation) {
    const ta = $(`.answer-input[data-focus="answer-${n}"]`) || $('.answer-input');
    if (ta) { ta.value = t.recommendation; setDraft(n, ta.value); autosizeAnswer(ta); S.answerErrors.delete(n); removeAnswerErrorNode(); ta.focus({ preventScroll: true }); }
  } else if (kind === 'chat-latest') {
    const det = $('.detail-pane'); if (det) { det.scrollTop = det.scrollHeight; S.chatAtBottom = true; }
  } else if (kind === 'toggle-raw') {
    const line = el.closest('.work-line');
    if (line) { const k = workKey(Number(line.dataset.ticket || 0), Number(line.dataset.workRun || 0)); S.workRawOpen[k] = !S.workRawOpen[k]; }
    else S.output.rawOpen = !S.output.rawOpen;
    updateLivePanelDom();
  } else if (kind === 'live-newest') {
    Object.assign(S.output, { autoFollow: true, newSincePause: false });
    const vp = $('.live-viewport'); if (vp) { vp.scrollTop = vp.scrollHeight; S.output.scrollTop = vp.scrollTop; }
    updateLivePanelDom();
  } else if (kind === 'reload') {
    if (await loadState({ initial: true, force: true })) { S.detailOpen = parsePath().detail; renderInbox(); updateNav(); }
  } else if (kind === 'reload-settings') { await loadSettings(); renderAdmin(); }
}

/* ---------- admin ---------- */

async function loadSettings() {
  try {
    const res = await fetch('/api/settings', { credentials: 'same-origin', cache: 'no-store' });
    if (res.status === 401) { location.href = '/login'; return false; }
    if (!res.ok) throw new Error('Server answered ' + res.status);
    S.settings = await res.json();
    return true;
  } catch { return false; }
}

function adminField({ name, label, value, hint, prefix, wide, inputmode }) {
  const id = 'f-' + name;
  return h('div', { class: 'field' + (wide ? ' wide' : '') },
    h('label', { for: id, text: label }),
    h('div', { class: 'input-wrap' },
      prefix && h('span', { class: 'prefix', text: prefix }),
      h('input', {
        class: 'in' + (prefix ? ' has-prefix' : ''), id, name, type: 'text',
        value: value == null ? '' : String(value), inputmode: inputmode || null,
        autocomplete: 'off', spellcheck: 'false',
        'aria-describedby': `${hint ? id + '-hint ' : ''}err-${name}`
      })),
    hint && h('p', { class: 'hint', id: id + '-hint', text: hint }),
    h('p', { class: 'field-error', id: 'err-' + name, 'data-err': name, hidden: true }));
}

const personRow = (p, i) => h('div', { class: 'person' },
  h('input', {
    class: 'in', type: 'text', value: p.github || '', placeholder: 'github-login',
    'data-person': 'github', 'aria-label': `GitHub login for person ${i + 1}`,
    autocomplete: 'off', spellcheck: 'false', 'aria-describedby': 'err-people'
  }),
  h('input', { type: 'hidden', value: p.chat || '', 'data-person': 'chat' }),
  btn({ class: 'icon-btn danger', 'data-remove-person': '', 'aria-label': `Remove person ${i + 1}` }, icon('x')));

function buildWorkflowSection(set) {
  const wfText = typeof set.workflow === 'string' ? set.workflow : '';
  const steps = Array.isArray(set.workflow_steps) ? set.workflow_steps.filter((s) => s && typeof s === 'object') : [];
  const wfErr = typeof set.workflow_error === 'string' ? set.workflow_error.trim() : '';
  const unused = Array.isArray(set.workflow_unused) ? set.workflow_unused.filter((k) => typeof k === 'string' && k.trim()) : [];
  const repo = String(set.repo || S.data?.repo || '').replace(/^\/+|\/+$/g, '');
  const base = String(set.base_branch || baseBranch() || 'main').trim() || 'main';
  return h('section', { class: 'form-sec' },
    h('div', { class: 'form-sec-head' },
      h('h2', { class: 'sec-label', text: 'Workflow' }),
      repo && extLink(`https://github.com/${repo}/edit/${base}/tiny-factory.yaml`, { class: 'btn sm wf-edit-btn' },
        icon('external', 14), h('span', { text: 'Edit on GitHub' }))),
    h('p', { class: 'hint wf-help', text: 'New runs use the file as it is on the default branch. Runs already started keep theirs.' }),
    wfErr && h('p', { class: 'wf-error', role: 'alert', text: wfErr }),
    steps.length > 0 ? h('ol', { class: 'wf-steps' },
      ...steps.map((st, i) => {
        const doText = typeof st.do === 'string' && st.do.trim();
        return h('li', { class: 'wf-step' },
          h('details', { class: 'wf-step-fold' },
            h('summary', null,
              h('span', { class: 'wf-step-num', text: `${i + 1}.` }),
              h('span', { class: 'wf-step-name', text: String(st.name || st.key || 'Step') }),
              st.read_only && h('span', { class: 'wf-tag', text: 'read only' })),
            h('p', { class: 'wf-step-do' + (doText ? '' : ' wf-step-do-empty'), text: doText || 'No details.' })));
      }),
      h('li', { class: 'wf-step wf-step-check' },
        h('div', { class: 'wf-step-static' },
          h('span', { class: 'wf-step-num', text: `${steps.length + 1}.` }),
          h('span', { class: 'wf-step-name', text: 'Check' }),
          h('span', { class: 'wf-tag wf-tag-factory', text: 'run by the factory' }))))
      : (!wfText && h('p', { class: 'wf-empty', text: 'No tiny-factory.yaml file yet. The built-in steps are Plan, Implement, Check.' })),
    unused.length > 0 && h('p', { class: 'wf-unused', text: unused.map((k) => `${k} is not used yet`).join(', ') }),
    wfText && h('details', { class: 'wf-raw' }, h('summary', { text: 'tiny-factory.yaml' }), h('div', { class: 'code-box' }, h('pre', { text: wfText }))));
}

function buildAdminView() {
  const set = S.settings;
  const branch = baseBranch();
  const hasUpd = Object.prototype.hasOwnProperty.call(set, 'update_prs');
  const curUpd = hasUpd ? (set.update_prs === 'always' ? 'always' : 'when_needed') : (set.auto_update === false ? 'when_needed' : 'always');
  const hasCi = Object.prototype.hasOwnProperty.call(set, 'auto_ci');
  const ciOn = hasCi ? set.auto_ci === true : true;
  const ciInput = h('input', {
    class: 'switch-input', type: 'checkbox', role: 'switch', id: 'f-auto_ci', name: 'auto_ci',
    'aria-checked': String(ciOn), 'aria-describedby': 'f-auto_ci-hint',
    checked: ciOn, disabled: !hasCi, title: hasCi ? null : 'Coming in a few minutes'
  });
  ciInput.addEventListener('change', () => { ciInput.setAttribute('aria-checked', String(ciInput.checked)); markDirty(); });
  ciInput.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !ciInput.disabled) {
      e.preventDefault();
      ciInput.checked = !ciInput.checked;
      ciInput.dispatchEvent(new Event('change', { bubbles: true }));
    }
  });
  const sec = (title, desc, body) => h('section', { class: 'form-sec' },
    h('div', { class: 'form-sec-head' }, h('h2', { class: 'sec-label', text: title }), h('p', { text: desc })), body);
  const updateOptions = [
    ['when_needed', 'Only when needed', 'GitHub merges branches that are behind. Conflicts wait for your click.'],
    ['always', 'Always', 'Keep every open PR updated with main. Runs CI each time.']
  ];
  const form = h('form', { id: 'settings-form', novalidate: true },
    h('p', { class: 'form-summary', id: 'form-summary', role: 'alert', hidden: true }),
    sec('Repository', 'Where work starts and where results land.', h('div', { class: 'form-grid' },
      h('div', { class: 'field wide' },
        h('span', { class: 'col-label', text: 'Repo' }),
        h('div', { class: 'fixed-value', 'data-admin-repo': '', text: set.repo }),
        h('p', { class: 'hint', text: 'Set at install.' })),
      adminField({ name: 'label', label: 'Label that starts work', value: set.label, hint: 'Adding this label to a ticket starts a run.', wide: true }))),
    sec('Models', 'Two levels, each on the work it suits.', h('div', { class: 'form-grid' },
      adminField({ name: 'planner_model', label: 'Planner model', value: set.planner_model, hint: 'Reads the ticket, plans the change and asks any question.' }),
      adminField({ name: 'implementer_model', label: 'Implementer model', value: set.implementer_model, hint: 'Writes the patch and runs the checks.' }))),
    sec('Limits', 'Spending and concurrency caps.', h('div', { class: 'form-grid' },
      adminField({ name: 'spend_limit_usd', label: 'Spending limit per ticket', value: set.spend_limit_usd, prefix: '$', inputmode: 'decimal', hint: 'A run stops at this limit. It must be above zero.' }),
      adminField({ name: 'max_concurrent', label: 'Tickets at once', value: set.max_concurrent, inputmode: 'numeric', hint: 'Other labelled tickets wait in the queue.' }))),
    sec('Pull requests', 'How open pull requests stay current.', h('div', { class: 'form-grid' },
      h('div', { class: 'field wide update-prs-field' },
        h('span', { class: 'col-label', text: 'Keep open PRs up to date with ' + branch }),
        h('div', { class: 'choice-group', role: 'radiogroup', 'aria-label': 'Keep open PRs up to date with ' + branch },
          ...updateOptions.map(([val, label, hint]) => {
            const inp = h('input', {
              class: 'choice-input', type: 'radio', name: 'update_prs', id: 'f-update_prs-' + val, value: val,
              checked: curUpd === val, disabled: !hasUpd, title: hasUpd ? null : 'Coming in a few minutes'
            });
            inp.addEventListener('change', markDirty);
            return h('label', { class: 'choice-card', for: 'f-update_prs-' + val, title: hasUpd ? null : 'Coming in a few minutes' },
              inp, h('span', { class: 'choice-radio', 'aria-hidden': 'true' }),
              h('span', { class: 'choice-text' },
                h('span', { class: 'choice-label', text: label }),
                h('span', { class: 'choice-hint', text: hint })));
          }))),
      h('div', { class: 'field wide switch-field' },
        h('label', { class: 'switch-row', for: 'f-auto_ci', title: hasCi ? null : 'Coming in a few minutes' },
          ciInput,
          h('span', { class: 'switch-track', 'aria-hidden': 'true' }, h('span', { class: 'switch-thumb' })),
          h('span', { class: 'switch-text', text: 'Run CI and fix failures' })),
        h('p', { class: 'hint', id: 'f-auto_ci-hint', text: 'Start CI by itself, wait for it, and send the agent back in if it fails. CI runs code the agent wrote, so leave this off if CI can reach secrets.' })))),
    h('section', { class: 'form-sec' },
      h('div', { class: 'form-sec-head' }, h('h2', { class: 'sec-label', text: 'People' }), h('p', { text: 'Only these people can start or answer work.' })),
      h('div', { class: 'people' },
        h('div', { class: 'person-head', 'aria-hidden': 'true' }, h('span', { text: 'GitHub login' }), h('span')),
        ...(Array.isArray(set.people) ? set.people : []).map(personRow)),
      h('div', { class: 'people-foot' },
        btn({ class: 'btn sm', 'data-add-person': '' }, icon('plus'), h('span', { text: 'Add person' })),
        h('span', { class: 'hint', text: 'One GitHub login per person.' })),
      h('p', { class: 'field-error', id: 'err-people', 'data-err': 'people', hidden: true })),
    buildWorkflowSection(set),
    h('div', { class: 'form-foot' },
      h('span', { class: 'save-state', text: 'No unsaved changes' }),
      h('span', { class: 'spacer' }),
      h('a', { class: 'btn', href: '/', 'data-go': 'inbox' }, h('span', { text: 'Back to inbox' }))));
  form.addEventListener('submit', onSaveSettings);
  return form;
}

function renderAdmin() {
  S.route = 'admin';
  syncLive(); updateChrome(); updateNav(); renderInbox({ preserve: true });
  const view = h('div', { id: 'view', class: 'view admin-view' });
  $('.main-pane')?.classList.add('is-admin');
  $('#app')?.classList.remove('detail-open');
  $('#app')?.classList.add('view-admin');
  if (!S.settings) {
    view.appendChild(h('div', { class: 'admin-error' },
      h('span', { class: 'empty-k', text: 'Settings' }), h('h1', { text: 'Could not load settings.' }),
      h('p', { text: 'The server did not answer. Nothing here has been changed.' }),
      h('button', { class: 'btn primary', type: 'button', 'data-action': 'reload-settings' }, icon('retry'), h('span', { text: 'Try again' }))));
  } else {
    view.appendChild(h('div', { class: 'thread-head-wrap admin-head-wrap' },
      h('header', { class: 'thread-head admin-head' },
        h('a', { class: 'back admin-back', href: '/', 'data-go': 'inbox', 'data-focus': 'admin-back' }, icon('arrowLeft'), h('span', { text: 'Back' })),
        h('div', { class: 'thread-head-main' },
          h('div', { class: 'thread-head-top' }, h('h1', { class: 'thread-title', text: 'Admin' })),
          h('div', { class: 'det-meta' }, 'admin / ', h('span', { 'data-repo': '', text: S.data?.repo || S.settings.repo }), h('span', { class: 'sep', text: '·' }), h('span', { text: 'Changes apply to new runs.' }))),
        h('div', { class: 'thread-actions admin-actions' }, h('button', { class: 'btn primary admin-save', type: 'submit', form: 'settings-form', 'data-focus': 'save-btn', hidden: true }, icon('check'), h('span', { class: 'js-save-label', text: 'Save changes' }))))));
    view.appendChild(h('div', { class: 'discard-bar', role: 'alertdialog', 'aria-label': 'Discard changes', hidden: true },
      h('span', { class: 'discard-text', text: 'Discard changes?' }),
      h('button', { class: 'btn sm danger', type: 'button', 'data-discard-confirm': 'true' }, h('span', { text: 'Discard' })),
      h('button', { class: 'btn sm', type: 'button', 'data-discard-cancel': 'true' }, h('span', { text: 'Keep editing' }))));
    view.appendChild(h('div', { class: 'admin-wrap' }, buildAdminView()));
  }
  const old = $('#view');
  if (old?.parentNode) patchNode(old, view);
  if (S.settings) markClean();
  updateDocTitle(); updateChrome();
}

function markDirty() {
  if (S.route !== 'admin') return;
  S.adminDirty = true;
  const el = $('.save-state'), save = $('.admin-save');
  if (el) { el.textContent = 'Unsaved changes'; el.classList.add('is-dirty'); }
  if (save) save.hidden = false;
}
function markClean(text) {
  S.adminDirty = false; S.discardTarget = null;
  const el = $('.save-state'), save = $('.admin-save'), bar = $('.discard-bar');
  if (el) { el.textContent = text || 'No unsaved changes'; el.classList.remove('is-dirty'); }
  if (save) save.hidden = true;
  if (bar) bar.hidden = true;
}

async function onSaveSettings(e) {
  e.preventDefault();
  const form = e.currentTarget;
  if (S.saving) return;
  $$('.field-error', form).forEach((el) => { el.hidden = true; el.textContent = ''; });
  $$('[aria-invalid="true"]', form).forEach((el) => el.removeAttribute('aria-invalid'));
  const summary = $('#form-summary', form);
  if (summary) { summary.hidden = true; summary.textContent = ''; }
  S.saving = true;
  const btn = $('[data-focus="save-btn"]'), label = btn && $('.js-save-label', btn);
  if (btn) btn.disabled = true;
  if (label) label.textContent = 'Saving…';

  const val = (name) => String(form.elements[name]?.value ?? '').trim();
  const people = $$('.person', form).map((row) => ({ github: $('[data-person="github"]', row).value.trim(), chat: $('[data-person="chat"]', row).value.trim() })).filter((p) => p.github || p.chat);
  const set = S.settings || {};
  const hasUpd = Object.prototype.hasOwnProperty.call(set, 'update_prs'), hasCi = Object.prototype.hasOwnProperty.call(set, 'auto_ci');
  const updVal = $('input[name="update_prs"]:checked', form)?.value === 'always' ? 'always' : 'when_needed';
  const ciVal = !!form.elements.auto_ci?.checked;
  const params = new URLSearchParams({
    csrf: S.data?.csrf || '', repo: set.repo || '',
    channel: form.elements.channel ? val('channel') : (set.channel || ''),
    people: people.map((p) => `${p.github}, ${p.chat}`).join('\n')
  });
  for (const name of ['label', 'planner_model', 'implementer_model', 'spend_limit_usd', 'max_concurrent']) params.set(name, val(name));
  if (hasUpd) params.set('update_prs', updVal);
  else if (Object.prototype.hasOwnProperty.call(set, 'auto_update')) params.set('auto_update', set.auto_update ? 'true' : 'false');
  if (hasCi) params.set('auto_ci', ciVal ? 'true' : 'false');

  const res = await postAction('/api/settings', params);
  S.saving = false;
  if (btn) btn.disabled = false;
  if (label) label.textContent = 'Save changes';
  if (res?.ok) {
    S.settings = {
      ...set, repo: set.repo || '', label: val('label'), channel: params.get('channel'),
      planner_model: val('planner_model'), implementer_model: val('implementer_model'),
      spend_limit_usd: Number(val('spend_limit_usd')), max_concurrent: Number(val('max_concurrent')), people,
      ...(hasUpd && { update_prs: updVal }), ...(hasCi && { auto_ci: ciVal })
    };
    markClean('Saved · ' + fmtTime(Date.now() / 1000));
    setSr('Settings saved.'); showToast('Settings saved.');
    renderInbox({ preserve: true }); updateChrome();
  } else {
    const entries = Object.entries(res?.fields || {});
    for (const [name, msg] of entries) {
      const slot = $(`[data-err="${name}"]`, form);
      if (slot) { slot.textContent = msg; slot.hidden = false; }
      $$(name === 'people' ? '[data-person]' : `[name="${name}"]`, form).forEach((el) => el.setAttribute('aria-invalid', 'true'));
    }
    if (summary) { summary.textContent = res?.error || 'Check the fields marked below.'; summary.hidden = false; }
    ($('[aria-invalid="true"]', form) || (entries.some(([n]) => n === 'people') ? $('[data-add-person]', form) : null))?.focus();
    setAlert(res?.error || 'Could not save settings.');
    if (!entries.length) showToast(`Could not save settings. ${res?.error || 'The server did not answer.'}`, 'error');
  }
}

/* ---------- events and boot ---------- */

const isModifiedClick = (e) => e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || (e.button !== undefined && e.button !== 0);

function bindEvents() {
  document.addEventListener('click', (e) => {
    if (S.mergeErrors.size) {
      S.mergeErrors.clear();
      $$('.merge-message').forEach((el) => {
        const line = el.parentElement;
        el.remove();
        if (line?.classList.contains('thread-head-line') && !line.children.length) line.parentElement?.remove();
      });
    }
    if (e.target.closest('.pill') && S.data?.paused) { e.preventDefault(); return doPauseToggle(); }
    if (S.closeConfirm && !e.target.closest('.close-btn')) {
      cancelConfirm('closeConfirm', false);
      setTimeout(() => { if (S.route === 'inbox' && S.data && !S.closeConfirm && $('[data-action="confirm-close"]')) renderInbox({ preserve: true }); }, 0);
    }
    if (S.mergeConfirm && !e.target.closest('.merge-btn')) {
      cancelConfirm('mergeConfirm', false);
      setTimeout(() => { if (S.route === 'inbox' && S.data && !S.mergeConfirm && $('[data-action="confirm-merge"]')) renderInbox({ preserve: true }); }, 0);
    }
    if (e.target.closest('[data-theme-toggle]')) { e.preventDefault(); return S.themeMenuOpen ? closeThemeMenu() : openThemeMenu(); }
    if (S.themeMenuOpen && !e.target.closest('.theme-pick')) closeThemeMenu();
    const go = e.target.closest('[data-go]');
    if (go && !isModifiedClick(e)) {
      e.preventDefault();
      if (go.dataset.go === 'admin') return S.route === 'admin' ? requestLeaveAdmin() : navigateAdmin();
      return S.route === 'admin' ? requestLeaveAdmin({ ticket: S.returnTicket }) : navigateInbox();
    }
    if (e.target.closest('[data-discard-cancel]')) { e.preventDefault(); const b = $('.discard-bar'); if (b) b.hidden = true; S.discardTarget = null; return; }
    if (e.target.closest('[data-discard-confirm]')) { e.preventDefault(); return performLeaveAdmin(S.discardTarget || { ticket: S.returnTicket }); }
    if (e.target.closest('[data-undo-clear]')) { e.preventDefault(); return undoClear(); }
    if (e.target.closest('[data-logout]')) { e.preventDefault(); return $('.logout-form')?.submit(); }
    const shelfMore = e.target.closest('[data-shelf-more]');
    if (shelfMore) { e.preventDefault(); S.shelfExpanded = shelfMore.dataset.shelfMore; return renderInbox({ preserve: true }); }
    const shelfToggle = e.target.closest('[data-shelf-toggle]');
    if (shelfToggle) {
      e.preventDefault();
      const key = shelfToggle.dataset.shelfToggle;
      if (!(key in S.shelves)) return;
      S.shelves[key] = !S.shelves[key];
      if (S.shelfExpanded === key) S.shelfExpanded = null;
      saveShelfState();
      return renderInbox({ preserve: true });
    }
    const row = e.target.closest('.row');
    if (row && !isModifiedClick(e)) {
      e.preventDefault();
      return S.route === 'admin' ? requestLeaveAdmin({ ticket: Number(row.dataset.ticket) }) : openTicket(Number(row.dataset.ticket), true);
    }
    if (e.target.closest('.back') && !isModifiedClick(e)) { e.preventDefault(); return goBackToList(); }
    if (e.target.closest('[data-toast-close]')) return hideToast();
    if (e.target.closest('[data-add-person]')) {
      const people = $('.people');
      if (people) { const r = personRow({ github: '', chat: '' }, $$('.person', people).length); people.appendChild(r); $('input', r)?.focus(); markDirty(); }
      return;
    }
    const rmPerson = e.target.closest('[data-remove-person]');
    if (rmPerson) { const r = rmPerson.closest('.person'), p = r?.parentElement; r?.remove(); $('.person input', p)?.focus(); markDirty(); return; }
    const workToggle = e.target.closest('.work-toggle');
    if (workToggle) {
      e.preventDefault();
      const line = workToggle.closest('.work-line');
      const n = Number(line?.dataset.ticket || 0), run = Number(line?.dataset.workRun || 0);
      const open = workToggle.getAttribute('aria-expanded') !== 'true';
      S.workOpen[workKey(n, run)] = open;
      storeSetJson(KEYS.workOpen, S.workOpen);
      return applyWorkOpen(n, run, open);
    }
    const tabBtn = e.target.closest('.tab-bar [role="tab"]');
    if (tabBtn) { e.preventDefault(); return selectThreadTab(tabBtn.dataset.tab, false); }
    const mineBtn = e.target.closest('[data-mine]');
    if (mineBtn) { e.preventDefault(); S.mineOnly = mineBtn.dataset.mine === 'mine'; storeSet(KEYS.mine, S.mineOnly ? '1' : '0'); return renderInbox({ preserve: true }); }
    const action = e.target.closest('[data-action]');
    if (action) handleAction(action);
  });

  document.addEventListener('toggle', (e) => {
    const d = e.target;
    if (d?.matches?.('details[data-fold]')) { S.foldState[d.dataset.fold] = !!d.open; storeSetJson(KEYS.folds, S.foldState); }
  }, true);

  document.addEventListener('input', (e) => {
    const form = e.target.closest?.('#settings-form');
    if (!form) return;
    markDirty();
    if (e.target.getAttribute('aria-invalid') === 'true') {
      e.target.removeAttribute('aria-invalid');
      const name = e.target.name || (e.target.dataset.person ? 'people' : null);
      const slot = name && $(`[data-err="${name}"]`, form);
      if (slot) { slot.hidden = true; slot.textContent = ''; }
      const sum = $('#form-summary', form);
      if (sum) { sum.hidden = true; sum.textContent = ''; }
    }
  });

  document.addEventListener('keydown', (e) => {
    const t = e.target, mod = e.ctrlKey || e.metaKey;
    const inField = !!t?.closest?.('input, textarea, select, [contenteditable="true"]');
    const tabEl = t?.closest?.('.tab-bar [role="tab"]');
    if (tabEl && ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End'].includes(e.key)) {
      const all = $$('.tab-bar [role="tab"]'), idx = all.indexOf(tabEl);
      const next = e.key === 'Home' ? 0 : e.key === 'End' ? all.length - 1 : (idx + ((e.key === 'ArrowRight' || e.key === 'ArrowDown') ? 1 : -1) + all.length) % all.length;
      if (all[next]) { e.preventDefault(); selectThreadTab(all[next].dataset.tab, true); }
      return;
    }
    if (mod && !e.altKey && (e.key === 'k' || e.key === 'K')) { e.preventDefault(); return S.route === 'admin' ? requestLeaveAdmin() : S.quick.open ? closeQuick() : openQuick(); }
    if (mod && !e.altKey && (e.key === 'b' || e.key === 'B')) { e.preventDefault(); return toggleSidebar(); }
    if (S.quick.open) return handleQuickKey(e);
    if (e.key === '/' && !inField && !mod && !e.altKey) { e.preventDefault(); return openQuick(); }
    if (S.themeMenuOpen && e.key === 'Escape') { e.preventDefault(); return closeThemeMenu(true); }
    for (const [kind, prefix] of [['closeConfirm', 'close-'], ['mergeConfirm', 'merge-']]) {
      if (S[kind] && e.key === 'Escape') {
        e.preventDefault();
        const n = S[kind].ticket;
        cancelConfirm(kind, false);
        renderInbox({ preserve: true });
        return $(`[data-focus="${prefix}${n}"]`)?.focus({ preventScroll: true });
      }
    }
    if ((e.key === '[' || e.key === ']') && !inField && !mod && !e.altKey) { e.preventDefault(); return stepTheme(e.key === ']' ? 1 : -1); }
    if (S.route === 'admin' && e.key === 'Escape') {
      const bar = $('.discard-bar');
      if (bar && !bar.hidden) { e.preventDefault(); bar.hidden = true; S.discardTarget = null; return; }
      e.preventDefault();
      return inField ? t.blur() : requestLeaveAdmin();
    }
    if (e.key === 'Escape') {
      const toast = $('#toast');
      if (toast && !toast.hidden) return hideToast();
      if (S.route === 'inbox' && isMobile() && S.detailOpen) { e.preventDefault(); return goBackToList(); }
    }
    if (S.route !== 'inbox' || !S.data || inField || mod || e.altKey) return;
    if (e.key === 'j' || e.key === 'ArrowDown') { e.preventDefault(); moveSelection(1); }
    else if (e.key === 'k' || e.key === 'ArrowUp') { e.preventDefault(); moveSelection(-1); }
    else if (e.key === 'e') {
      const sel = S.selected != null ? findTicket(S.selected) : null;
      if (sel && sel.group === 'needs' && sel.can_dismiss !== false && !isClearedHidden(sel.number)) { e.preventDefault(); clearRows([sel.number]); }
    }
  });

  window.addEventListener('popstate', onPopState);
  window.addEventListener('pagehide', flushClearOnPageHide);
  window.addEventListener('resize', () => { const side = $('#side-main'); side?.onscroll?.(); $$('[data-tracker]').forEach(layoutTracker); });
  window.matchMedia(MOBILE_MQ).addEventListener('change', () => { $$('[data-tracker]').forEach(layoutTracker); if (S.route === 'inbox' && S.data) renderInbox({ preserve: true }); });
}

async function init() {
  initThemeUI();
  initQuickUI();
  initShellUI();
  loadShelfState();
  S.foldState = storeJson(KEYS.folds);
  S.workOpen = storeJson(KEYS.workOpen);
  S.tabSelected = storeGet(KEYS.tab) || 'chat';
  S.mineOnly = storeGet(KEYS.mine) === '1';
  bindEvents();
  const r = parsePath();
  S.route = r.route;
  if (r.route === 'admin') {
    updateNav();
    if (!await loadState({ initial: true })) return renderLoadError();
    if (S.data.role !== 'admin') return navigateInbox();
    await loadSettings();
    return renderAdmin();
  }
  const ok = await loadState({ initial: true });
  if (ok && S.data?.role === 'admin') await loadSettings();
  if (ok && S.data) {
    S.detailOpen = !!r.detail;
    if (r.ticket !== null) {
      if (findTicket(r.ticket)) { S.selected = r.ticket; S.missingTicket = null; }
      else { S.missingTicket = r.ticket; S.selected = pickDefault(); }
    } else { S.selected = pickDefault(); S.missingTicket = null; }
    const initTicket = S.selected != null ? findTicket(S.selected) : null;
    if (initTicket?.status === 'question' && initTicket.can_answer === true) S.focusAnswerPending = initTicket.number;
    renderInbox();
    updateNav();
  } else if (!S.data) renderLoadError();
}

if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', init);
else init();
