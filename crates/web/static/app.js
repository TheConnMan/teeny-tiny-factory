/* Teeny Tiny Factory app · plain module, no library, no outside requests */

const THEMES = [
  { id: 'orbit', name: 'Orbit', group: 'Current', light: true },
  { id: 'dusk', name: 'Dusk', group: 'Current', light: true },
  { id: 'meridian', name: 'Meridian', group: 'Current', light: true },
  { id: 'folio', name: 'Folio', group: 'Current', light: true },
  { id: 'console', name: 'Console', group: 'Current', light: false },
  { id: 'kiln', name: 'Kiln', group: 'Various', light: true },
  { id: 'verdigris', name: 'Verdigris', group: 'Various', light: true },
  { id: 'solari', name: 'Solari', group: 'Various', light: true },
  { id: 'ledger', name: 'Ledger', group: 'Various', light: true },
  { id: 'tracer', name: 'Tracer', group: 'Various', light: false },
  { id: 'diode', name: 'Diode', group: 'Various', light: true },
  { id: 'nightdrive', name: 'Nightdrive', group: 'Photos', light: false },
  { id: 'overlook', name: 'Overlook', group: 'Photos', light: false },
  { id: 'strata', name: 'Strata', group: 'Photos', light: false },
  { id: 'tuft', name: 'Tuft', group: 'Photos', light: false },
  { id: 'beacon', name: 'Beacon', group: 'Photos', light: false },
  { id: 'schooner', name: 'Schooner', group: 'Photos', light: false },
  { id: 'thermal', name: 'Thermal', group: 'Photos', light: false },
  { id: 'darksky', name: 'Darksky', group: 'Photos', light: false },
  { id: 'focal', name: 'Focal', group: 'Photos', light: true }
];
const THEME_KEY = 'ttf.look.v2';
const MODE_KEY = 'ttf.mode.v1';
const LOOK_LIGHT_KEY = 'ttf.look.light.v1';
const LOOK_DARK_KEY = 'ttf.look.dark.v1';
function themeStorageGet(k) { try { return localStorage.getItem(k); } catch { return null; } }
function themeStorageSet(k, v) { try { localStorage.setItem(k, v); } catch {} }
function themeByIdStatic(id) { return THEMES.find((t) => t.id === id) || null; }
function lookSupportsMode(id, mode) {
  const t = themeByIdStatic(id);
  if (!t) return false;
  if (mode === 'light') return !!t.light;
  return true;
}
function partnerLookId(currentId, targetMode) {
  const cur = themeByIdStatic(currentId);
  const stored = themeStorageGet(targetMode === 'light' ? LOOK_LIGHT_KEY : LOOK_DARK_KEY);
  if (stored && lookSupportsMode(stored, targetMode)) return stored;
  const family = cur ? THEMES.filter((t) => t.group === cur.group && lookSupportsMode(t.id, targetMode)) : [];
  if (family.length) return family[0].id;
  const fallback = targetMode === 'light' ? THEMES.find((t) => t.light) : THEMES[0];
  return (fallback || THEMES[0]).id;
}
(function initThemeAtStart() {
  const saved = themeStorageGet(THEME_KEY);
  let look = THEMES.some((t) => t.id === saved) ? saved : 'console';
  let mode = themeStorageGet(MODE_KEY);
  if (mode !== 'light' && mode !== 'dark') {
    mode = (window.matchMedia && window.matchMedia('(prefers-color-scheme: light)').matches) ? 'light' : 'dark';
  }
  if (!lookSupportsMode(look, mode)) {
    look = partnerLookId(look, mode);
    themeStorageSet(THEME_KEY, look);
  }
  document.documentElement.setAttribute('data-look', look);
  document.documentElement.setAttribute('data-mode', mode);
})();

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
  plan: ['M4 2.5h8v11H4z', 'M6 5.5h4M6 8h4M6 10.5h2'],
  read: ['M4 2.5h5l3 3v8H4z', 'M9 2.5v3h3'],
  run: ['M3 4l4 4-4 4M8.5 12h4.5'],
  edit: ['M3.5 12.5l.7-3 6.8-6.8 2.3 2.3-6.8 6.8z', 'M9.8 3.9l2.3 2.3'],
  history: ['M8 2.5a5.5 5.5 0 1 0 5.2 7.2', 'M8 2.5v2.2M8 2.5 6.1 3.6', 'M8 5v3l2 1.2'],
  evidence: ['M4 2.5h5l3 3v8H4z', 'M9 2.5v3h3', 'M6 8h4M6 10.5h4'],
  ticket: ['M2.5 4.5h11v2a1.5 1.5 0 0 0 0 3v2h-11v-2a1.5 1.5 0 0 0 0-3z', 'M6.5 4.5v1M6.5 7.5v1M6.5 10.5v1'],
  cost: ['M8 2.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11z', 'M9.4 6.1c-.4-.4-1-.6-1.6-.6-1 0-1.7.5-1.7 1.3 0 .7.5 1 1.7 1.3 1.2.3 1.7.6 1.7 1.3 0 .8-.7 1.3-1.7 1.3-.7 0-1.3-.2-1.8-.7'],
  inbox: ['M2.5 9.5 4 4h8l1.5 5.5v3h-11z', 'M2.5 9.5h3.2l.8 1.5h3l.8-1.5h3.2'],
  theme: ['M8 2.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11z', 'M8 2.5v11', 'M8 5.5h3M8 8h4.5M8 10.5h3'],
  gear: ['M8 5.6a2.4 2.4 0 1 0 0 4.8 2.4 2.4 0 0 0 0-4.8z', 'M8 2.3v1.5M8 12.2v1.5M2.3 8h1.5M12.2 8h1.5M4 4l1.1 1.1M10.9 10.9 12 12M12 4l-1.1 1.1M5.1 10.9 4 12'],
  logout: ['M6 2.5H3.5v11H6', 'M9.5 5 12.5 8l-3 3', 'M6 8h6.5']
};
const GROUPS = [
  { key: 'needs', label: 'Needs you' },
  { key: 'merging', label: 'Merging' },
  { key: 'ci', label: 'Waiting on CI' },
  { key: 'working', label: 'Working' },
  { key: 'done', label: 'Done' }
];
const STATUS_WORD = {
  queued: 'queued', running: 'running', question: 'question', no_pr: 'no pr',
  pr_open: 'pr open', waiting_ci: 'waiting for CI', merged: 'merged', closed: 'closed', failed: 'failed', stopped: 'stopped'
};
const S = {
  data: null,
  settings: null,
  settingsError: null,
  route: 'inbox',
  selected: null,
  missingTicket: null,
  detailOpen: false,
  filter: 'all',
  pending: new Set(),
  pausePending: false,
  saving: false,
  adminDirty: false,
  returnTicket: null,
  discardTarget: null,
  etag: null,
  canGoBack: false,
  query: '',
  searchOpen: false,
  workingOpen: null,
  mergingOpen: null,
  ciOpen: null,
  doneOpen: false,
  rowSections: new Map(),
  rowCounts: new Map(),
  mergeCancelPending: new Set(),
  mergeNextTicket: null,
  closeConfirm: null,
  closePending: new Set(),
  closeErrors: new Map(),
  shelfExpanded: null,
  tabSelected: 'chat',
  currentTab: null,
  tabTicket: null,
  tabScroll: {},
  chatAtBottom: true,
  mineOnly: false,
  listScroll: 0,
  clockOffset: 0,
  output: { ticket: null, lines: [], lastSeq: 0, rawOpen: false, autoFollow: true, scrollTop: 0, capped: false, finished: true, finishedFetched: false, streamState: 'idle', newSincePause: false },
  stream: { ticket: null, es: null, fallbackTimer: null, disconnected: false },
  liveFlushPending: false,
  toastTimer: null,
  lastClear: null,
  clearBatch: null,
  hiddenCleared: new Set(),
  rowErrors: new Map(),
  clearAnimTimer: null,
  rowSig: new Map(),
  justLanded: new Set(),
  justCleared: new Set(),
  kpiPrev: null,
  kpiToken: 0,
  trackFillKey: null,
  settleDone: false,
  foldState: {},
  workOpen: {},
  workRawOpen: {},
  themeCurrent: 'console',
  themeMode: 'dark',
  themePreview: null,
  themeMenuOpen: false,
  themeToastTimer: null,
  themeTransition: null,
  themeFadeTimer: null,
  quick: { open: false, mode: 'tickets', query: '', active: 0, items: [], returnFocus: null },
  answerSending: new Set(),
  answerErrors: new Map(),
  answerIds: new Map(),
  focusAnswerPending: null,
  mergeConfirm: null,
  mergeTimer: null,
  mergeErrors: new Map(),
  mergeButtons: new Map(),
  mergeCheckSeen: new Map(),
  mergeFadeFor: null,
  trackers: new Map(),
  statusIcons: new Map(),
  mergePending: new Set(),
  mergeMoment: null,
  mergeError: null,
  branchChangedFor: null
};

function reducedMotion() {
  return window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}
function animateEl(el, frames, opts) {
  if (!el || reducedMotion() || typeof el.animate !== 'function') return null;
  try { return el.animate(frames, opts); } catch { return null; }
}
function cloneTicket(t) {
  return t ? JSON.parse(JSON.stringify(t)) : null;
}

function themeById(id) {
  return THEMES.find((t) => t.id === id) || THEMES.find((t) => t.id === 'console');
}
function updateThemeButton() {
  const t = themeById(S.themeCurrent);
  const name = document.querySelector('[data-theme-name]');
  if (name) name.textContent = t.name;
  const dots = document.querySelector('[data-theme-btn-dots]');
  if (dots) dots.setAttribute('data-look', t.id);
  const btn = document.querySelector('[data-theme-toggle]');
  if (btn) btn.setAttribute('aria-label', 'Theme: ' + t.name);
  updateDayNightButton();
}
function updateDayNightButton() {
  const btn = document.querySelector('[data-theme-mode-toggle]');
  if (!btn) return;
  const dark = S.themeMode !== 'light';
  const label = dark ? 'Switch to light' : 'Switch to dark';
  btn.title = label;
  btn.setAttribute('aria-label', label);
  btn.replaceChildren(icon(dark ? 'moon' : 'sun', 16));
}
function updateThemeChecks() {
  document.querySelectorAll('[data-theme-item]').forEach((el) => {
    el.setAttribute('aria-checked', String(el.dataset.themeItem === S.themeCurrent && el.dataset.themeGroupMode === S.themeMode));
  });
}
function updateThemeModeUI(lookId) {
  const t = themeById(lookId || S.themeCurrent);
  const wrap = document.querySelector('[data-theme-mode-wrap]');
  if (wrap) wrap.classList.toggle('is-disabled', !t.light);
  document.querySelectorAll('[data-theme-mode]').forEach((btn) => {
    btn.setAttribute('aria-pressed', String(btn.dataset.themeMode === S.themeMode));
    btn.disabled = !t.light;
    btn.title = t.light ? '' : 'This look is dark only';
  });
}
function applyLookAttribute(look) {
  const root = document.documentElement;
  if (root.getAttribute('data-look') === look) return;
  if (S.themeTransition && typeof S.themeTransition.skipTransition === 'function') {
    try { S.themeTransition.skipTransition(); } catch {}
  }
  S.themeTransition = null;
  if (S.themeFadeTimer) { clearTimeout(S.themeFadeTimer); S.themeFadeTimer = null; }
  root.classList.remove('theme-fade');
  const set = () => root.setAttribute('data-look', look);
  if (reducedMotion()) { set(); return; }
  if (typeof document.startViewTransition === 'function') {
    try {
      const tr = document.startViewTransition(set);
      S.themeTransition = tr;
      if (tr && tr.finished && typeof tr.finished.finally === 'function') {
        tr.finished.finally(() => { if (S.themeTransition === tr) S.themeTransition = null; }).catch(() => {});
      }
      return;
    } catch {}
  }
  root.classList.add('theme-fade');
  set();
  S.themeFadeTimer = window.setTimeout(() => {
    S.themeFadeTimer = null;
    root.classList.remove('theme-fade');
  }, 200);
}
function setThemeLook(id, opts = {}) {
  const t = themeById(id);
  let mode = S.themeMode;
  if (opts.mode === 'light' || opts.mode === 'dark') mode = opts.mode;
  if (!lookSupportsMode(t.id, mode)) mode = mode === 'light' ? 'dark' : 'light';
  S.themeMode = mode;
  document.documentElement.setAttribute('data-mode', mode);
  if (opts.save !== false) themeStorageSet(MODE_KEY, mode);
  themeStorageSet(mode === 'light' ? LOOK_LIGHT_KEY : LOOK_DARK_KEY, t.id);
  S.themeCurrent = t.id;
  applyLookAttribute(t.id);
  if (opts.save !== false) themeStorageSet(THEME_KEY, t.id);
  updateThemeButton();
  updateThemeChecks();
  updateThemeModeUI(t.id);
  updateDayNightButton();
}
function setThemeMode(mode, save = true) {
  if (mode !== 'light' && mode !== 'dark') return;
  S.themeMode = mode;
  document.documentElement.setAttribute('data-mode', mode);
  if (save) {
    themeStorageSet(MODE_KEY, mode);
    themeStorageSet(mode === 'light' ? LOOK_LIGHT_KEY : LOOK_DARK_KEY, S.themeCurrent);
  }
  updateThemeModeUI(S.themeCurrent);
  updateDayNightButton();
}
function toggleThemeMode() {
  const target = S.themeMode === 'light' ? 'dark' : 'light';
  const cur = themeById(S.themeCurrent);
  let nextId = cur.id;
  if (!lookSupportsMode(cur.id, target)) nextId = partnerLookId(cur.id, target);
  if (nextId !== cur.id) {
    setThemeLook(nextId, { save: true, mode: target });
  } else {
    setThemeMode(target, true);
  }
  showThemeToast(themeById(S.themeCurrent).name);
}
function showThemeToast(name) {
  const el = document.getElementById('theme-toast');
  if (!el) return;
  el.textContent = name;
  el.hidden = false;
  window.clearTimeout(S.themeToastTimer);
  S.themeToastTimer = window.setTimeout(() => { el.hidden = true; }, 1000);
}
function stepTheme(delta) {
  const idx = THEMES.findIndex((t) => t.id === S.themeCurrent);
  const next = THEMES[(idx + delta + THEMES.length) % THEMES.length];
  setThemeLook(next.id, { save: true });
  showThemeToast(next.name);
}
function buildThemeMenu() {
  const menu = document.querySelector('[data-theme-menu]');
  if (!menu || menu.children.length) return;
  const frag = document.createDocumentFragment();
  const groups = [
    { key: 'light', label: 'Light', items: THEMES.filter((t) => t.light) },
    { key: 'dark', label: 'Dark', items: THEMES.slice() }
  ];
  for (const group of groups) {
    const g = h('div', { class: 'theme-group', role: 'group', 'aria-label': group.label },
      h('div', { class: 'theme-group-k', text: group.label })
    );
    for (const t of group.items) {
      const item = h('button', {
        class: 'theme-item', type: 'button', role: 'menuitemradio',
        'aria-checked': String(t.id === S.themeCurrent && group.key === S.themeMode), 'data-theme-item': t.id,
        'data-theme-group-mode': group.key,
        'data-focus': 'theme-' + group.key + '-' + t.id
      },
        h('span', { class: 'theme-item-name', text: t.name }),
        h('span', { class: 'theme-dots', 'data-look': t.id, 'aria-hidden': 'true' },
          h('span', { class: 'td td-bg' }), h('span', { class: 'td td-accent' }), h('span', { class: 'td td-fg' })
        )
      );
      item.addEventListener('click', () => { setThemeLook(t.id, { save: true, mode: group.key }); });
      g.appendChild(item);
    }
    frag.appendChild(g);
  }
  menu.replaceChildren(frag);
  menu.addEventListener('keydown', (e) => {
    const items = Array.from(menu.querySelectorAll('[data-theme-item]'));
    const cur = items.indexOf(document.activeElement);
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (!items.length) return;
      const d = e.key === 'ArrowDown' ? 1 : -1;
      const ni = cur < 0 ? 0 : (cur + d + items.length) % items.length;
      items[ni].focus();
    } else if (e.key === 'Home') {
      e.preventDefault();
      if (items.length) items[0].focus();
    } else if (e.key === 'End') {
      e.preventDefault();
      if (items.length) items[items.length - 1].focus();
    } else if (e.key === 'Escape') {
      e.preventDefault();
      closeThemeMenu();
      const btn = document.querySelector('[data-theme-toggle]');
      if (btn) btn.focus();
    }
  });
  menu.addEventListener('click', (e) => {
    const mb = e.target.closest('[data-theme-mode]');
    if (!mb || mb.disabled) return;
    e.preventDefault();
    setThemeMode(mb.dataset.themeMode, true);
  });
}
function openThemeMenu() {
  const menu = document.querySelector('[data-theme-menu]');
  const btn = document.querySelector('[data-theme-toggle]');
  if (!menu || !btn) return;
  S.themeMenuOpen = true;
  menu.hidden = false;
  btn.setAttribute('aria-expanded', 'true');
  updateThemeModeUI(S.themeCurrent);
  const cur = menu.querySelector('[data-theme-item="' + S.themeCurrent + '"]');
  if (cur) cur.focus({ preventScroll: true });
}
function closeThemeMenu() {
  const menu = document.querySelector('[data-theme-menu]');
  const btn = document.querySelector('[data-theme-toggle]');
  S.themeMenuOpen = false;
  if (menu) menu.hidden = true;
  if (btn) btn.setAttribute('aria-expanded', 'false');
}
function initThemeUI() {
  S.themeCurrent = themeById(document.documentElement.getAttribute('data-look') || 'console').id;
  S.themeMode = document.documentElement.getAttribute('data-mode') === 'light' ? 'light' : 'dark';
  buildThemeMenu();
  const modeBtn = document.querySelector('[data-theme-mode-toggle]');
  if (modeBtn) modeBtn.addEventListener('click', (e) => { e.preventDefault(); toggleThemeMode(); });
  updateThemeButton();
  updateThemeChecks();
  updateThemeModeUI(S.themeCurrent);
  const mq = window.matchMedia('(prefers-color-scheme: light)');
  if (mq && mq.addEventListener) {
    mq.addEventListener('change', (e) => {
      if (!themeStorageGet(MODE_KEY)) setThemeMode(e.matches ? 'light' : 'dark', false);
    });
  }
}

function quickIsMac() {
  return /Mac|iPhone|iPad|iPod/i.test((navigator.platform || '') + ' ' + (navigator.userAgent || ''));
}
function quickHintText() { return quickIsMac() ? '⌘K' : 'Ctrl K'; }
function quickInputEl() { return document.getElementById('quick-input'); }
function quickOverlayEl() { return document.querySelector('[data-quick-overlay]'); }

function quickFuzzy(query, text) {
  const q = String(query || '').toLowerCase();
  const src = String(text || '');
  const s = src.toLowerCase();
  if (!q) return { score: 0, indices: [] };
  let qi = 0;
  let score = 0;
  let last = -1;
  const indices = [];
  for (let i = 0; i < s.length && qi < q.length; i++) {
    if (s[i] === q[qi]) {
      indices.push(i);
      score += 1;
      if (i === last + 1) score += 2;
      if (i === 0) score += 3;
      if (i > 0 && /[\s#\-_\/]/.test(s[i - 1])) score += 2;
      last = i;
      qi++;
    }
  }
  if (qi < q.length) return null;
  score -= (s.length - q.length) * 0.01;
  score -= indices[0] * 0.05;
  return { score, indices };
}

function quickHighlight(text, indices) {
  const frag = document.createDocumentFragment();
  const set = new Set(indices || []);
  let buf = '';
  const flush = () => { if (buf) { frag.appendChild(document.createTextNode(buf)); buf = ''; } };
  for (let i = 0; i < text.length; i++) {
    if (set.has(i)) {
      flush();
      frag.appendChild(h('span', { class: 'quick-hl', text: text[i] }));
    } else {
      buf += text[i];
    }
  }
  flush();
  return frag;
}

function quickTicketsEmpty() {
  const all = S.data ? S.data.tickets.filter((t) => !isClearedHidden(t.number)) : [];
  const seen = new Set();
  const out = [];
  const add = (arr) => {
    for (const t of arr) {
      if (seen.has(t.number)) continue;
      seen.add(t.number);
      out.push(t);
    }
  };
  add(all.filter((t) => displayGroup(t) === 'needs'));
  add(all.filter((t) => displayGroup(t) === 'merging')
    .sort((a, b) => (Number(a.queue_position || 9999) - Number(b.queue_position || 9999)) || ((a.queued_at || 0) - (b.queued_at || 0))));
  add(all.filter((t) => displayGroup(t) === 'ci')
    .sort((a, b) => (b.updated_at || 0) - (a.updated_at || 0)));
  const runRank = (st) => st === 'running' ? 0 : st === 'queued' ? 1 : 2;
  add(all.filter((t) => displayGroup(t) === 'working')
    .sort((a, b) => (runRank(a.status) - runRank(b.status)) || ((b.updated_at || 0) - (a.updated_at || 0))));
  add(all.filter((t) => displayGroup(t) === 'done')
    .sort((a, b) => (b.updated_at || 0) - (a.updated_at || 0))
    .slice(0, 10));
  return out;
}

function quickCommandsList() {
  const cmds = [];
  cmds.push({ id: 'cmd-inbox', label: 'Inbox', icon: 'inbox', run: () => navigateInbox() });
  cmds.push({ id: 'cmd-merging', label: 'Merging', icon: 'merged', run: () => setFilter('merging') });
  cmds.push({ id: 'cmd-ci', label: 'Waiting on CI', icon: 'prOpen', run: () => setFilter('ci') });
  cmds.push({ id: 'cmd-working', label: 'Working', icon: 'play', run: () => setFilter('working') });
  cmds.push({ id: 'cmd-done', label: 'Done', icon: 'check', run: () => setFilter('done') });
  if (S.data && S.data.role === 'admin') cmds.push({ id: 'cmd-admin', label: 'Admin', icon: 'sliders', run: () => navigateAdmin() });
  if (!isViewer()) cmds.push({ id: 'cmd-clear-finished', label: 'Clear finished', icon: 'checkAll', run: () => clearFinished() });
  const paused = !!(S.data && S.data.paused);
  if (S.data && S.data.role === 'admin') cmds.push({ id: 'cmd-pause', label: paused ? 'Resume' : 'Pause', icon: paused ? 'play' : 'pause', run: () => doPauseToggle() });
  if (hasStartedBy()) {
    cmds.push({ id: 'cmd-mine', label: S.mineOnly ? 'Show all' : 'Show mine', icon: 'ticket', run: () => {
      S.mineOnly = !S.mineOnly;
      themeStorageSet(MINE_KEY, S.mineOnly ? '1' : '0');
      renderInbox({ preserve: true });
    } });
  }
  cmds.push({ id: 'cmd-theme-mode', label: S.themeMode === 'light' ? 'Switch to dark' : 'Switch to light', icon: S.themeMode === 'light' ? 'moon' : 'sun', run: () => toggleThemeMode() });
  cmds.push({ id: 'cmd-theme', label: 'Change theme', icon: 'theme', run: null });
  const t = S.selected !== null ? findTicket(S.selected) : null;
  if (t) {
    const prUrl = safeUrl(t.pr_url) || (t.next && safeUrl(t.next.url));
    if (t.status === 'pr_open' && prUrl) {
      cmds.push({ id: 'cmd-review', label: 'Review PR' + (t.pr_number ? ' #' + t.pr_number : ''), icon: 'prOpen', run: () => { try { window.open(prUrl, '_blank', 'noopener,noreferrer'); } catch {} } });
    }
    if (t.status === 'pr_open' && mergeShaReady(t) && t.can_merge !== false && !S.mergePending.has(t.number)) {
      cmds.push({ id: 'cmd-merge', label: 'Merge PR', icon: 'prOpen', run: () => { armMerge(t); const btn = document.querySelector('[data-focus="merge-' + t.number + '"]'); if (btn) btn.focus({ preventScroll: true }); } });
    }
    if (t.can_retry) cmds.push({ id: 'cmd-retry', label: 'Retry', icon: 'retry', run: () => doRetry(t.number) });
    if (t.can_stop) cmds.push({ id: 'cmd-stop', label: 'Stop', icon: 'stop', run: () => doStop(t.number) });
  }
  return cmds;
}

function parseGithubRef(input) {
  const raw = String(input || '').trim();
  if (!raw) return null;
  if (!/github\.com\//i.test(raw) && !/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+\/(?:issues|pull|pulls)\/\d+/i.test(raw)) return null;
  const s = raw.replace(/^https?:\/\//i, '').replace(/^www\./i, '');
  const m = s.match(/^github\.com\/([A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+)\/(issues|pull|pulls)\/(\d+)(?:[/?#].*)?$/i);
  if (!m) return null;
  return { repo: m[1], kind: m[2].toLowerCase() === 'issues' ? 'issue' : 'pull', number: Number(m[3]) };
}
function allIndices(str) {
  return Array.from({ length: String(str).length }, (_, i) => i);
}
function quickMatchTicket(q, t) {
  const title = t.title || '(untitled)';
  const num = '#' + t.number;
  const mt = quickFuzzy(q, title);
  const mn = quickFuzzy(q, num);
  let best = null;
  if (mt) best = { score: mt.score, titleIndices: mt.indices, numIndices: [] };
  if (mn && (!best || mn.score + 0.5 > best.score)) best = { score: mn.score + 0.5, titleIndices: [], numIndices: mn.indices, prMatch: false };
  if (Number(t.pr_number) > 0) {
    const prStr = '#' + t.pr_number;
    const mp = quickFuzzy(q, prStr);
    if (mp && (!best || mp.score + 0.4 > best.score)) best = { score: mp.score + 0.4, titleIndices: [], numIndices: [], prMatch: true, prIndices: mp.indices };
  }
  return best;
}

function computeQuickItems() {
  const q = S.quick.query.trim();
  if (S.quick.mode === 'theme') {
    let list = THEMES.map((t) => ({ kind: 'theme', id: 'theme-' + t.id, label: t.name, theme: t }));
    if (q) {
      list = list.map((it) => {
        const m = quickFuzzy(q, it.label);
        return m ? { ...it, match: m } : null;
      }).filter(Boolean).sort((a, b) => b.match.score - a.match.score);
    }
    return list;
  }
  const all = S.data ? S.data.tickets.filter((t) => !isClearedHidden(t.number)) : [];
  if (!q) {
    const items = [];
    for (const t of quickTicketsEmpty()) items.push({ kind: 'ticket', id: 't-' + t.number, label: t.title || '(untitled)', ticket: t });
    for (const c of quickCommandsList()) items.push({ kind: 'command', id: c.id, label: c.label, command: c });
    return items;
  }
  const urlRef = parseGithubRef(q);
  if (urlRef) {
    const repo = String((S.data && S.data.repo) || '').toLowerCase();
    if (!repo || urlRef.repo.toLowerCase() !== repo) {
      return [{ kind: 'notice', id: 'notice-other-repo', label: 'Not this repo' }];
    }
    let ticket = null;
    if (urlRef.kind === 'pull') {
      ticket = all.find((t) => Number(t.pr_number) === urlRef.number) || all.find((t) => Number(t.number) === urlRef.number);
    } else {
      ticket = all.find((t) => Number(t.number) === urlRef.number) || all.find((t) => Number(t.pr_number) === urlRef.number);
    }
    if (ticket) {
      const prMatch = Number(ticket.number) !== urlRef.number && Number(ticket.pr_number) === urlRef.number;
      const match = prMatch
        ? { titleIndices: [], numIndices: [], prMatch: true, prIndices: allIndices('#' + ticket.pr_number) }
        : { titleIndices: [], numIndices: allIndices('#' + ticket.number), prMatch: false };
      return [{ kind: 'ticket', id: 't-' + ticket.number, label: ticket.title || '(untitled)', ticket, match, exact: true }];
    }
    const repoName = (S.data && S.data.repo) || '';
    const url = 'https://github.com/' + repoName + '/' + (urlRef.kind === 'pull' ? 'pull' : 'issues') + '/' + urlRef.number;
    return [{ kind: 'missing', id: 'missing-' + urlRef.number, label: '#' + urlRef.number + " isn't in the factory. Open on GitHub", url }];
  }
  const numMatch = q.match(/^#?(\\d+)$/);
  if (numMatch) {
    const num = Number(numMatch[1]);
    const exact = [];
    for (const t of all) {
      if (Number(t.number) === num) {
        exact.push({ kind: 'ticket', id: 't-' + t.number, label: t.title || '(untitled)', ticket: t, exact: true, match: { titleIndices: [], numIndices: allIndices('#' + t.number), prMatch: false } });
      }
    }
    for (const t of all) {
      if (Number(t.pr_number) === num && Number(t.number) !== num) {
        exact.push({ kind: 'ticket', id: 't-' + t.number, label: t.title || '(untitled)', ticket: t, exact: true, match: { titleIndices: [], numIndices: [], prMatch: true, prIndices: allIndices('#' + t.pr_number) } });
      }
    }
    if (exact.length) return exact;
  }
  const items = [];
  const tMatches = [];
  for (const t of all) {
    const m = quickMatchTicket(q, t);
    if (m) tMatches.push({ kind: 'ticket', id: 't-' + t.number, label: t.title || '(untitled)', ticket: t, match: m });
  }
  tMatches.sort((a, b) => b.match.score - a.match.score);
  items.push(...tMatches);
  const cMatches = [];
  for (const c of quickCommandsList()) {
    const m = quickFuzzy(q, c.label);
    if (m) cMatches.push({ kind: 'command', id: c.id, label: c.label, command: c, match: m });
  }
  cMatches.sort((a, b) => b.match.score - a.match.score);
  items.push(...cMatches);
  return items;
}

function quickItemContent(it) {
  if (it.kind === 'ticket') {
    const title = it.ticket.title || '(untitled)';
    const numBase = '#' + it.ticket.number;
    let numText = numBase;
    let numIndices = it.match && it.match.numIndices ? it.match.numIndices : [];
    if (it.match && it.match.prMatch && Number(it.ticket.pr_number) > 0) {
      const prStr = '#' + it.ticket.pr_number;
      numText = numBase + ' · PR ' + prStr;
      const offset = numText.indexOf(prStr, numBase.length);
      numIndices = (it.match.prIndices || []).map((i) => i + offset);
    }
    return [
      statusIcon(it.ticket, false),
      h('span', { class: 'quick-item-title' }, quickHighlight(title, it.match ? it.match.titleIndices : [])),
      h('span', { class: 'quick-item-num' }, quickHighlight(numText, numIndices))
    ];
  }
  if (it.kind === 'theme') {
    const dots = h('span', { class: 'theme-dots quick-dots', 'data-look': it.theme.id, 'aria-hidden': 'true' },
      h('span', { class: 'td td-bg' }), h('span', { class: 'td td-accent' }), h('span', { class: 'td td-fg' }));
    return [
      dots,
      h('span', { class: 'quick-item-title' }, quickHighlight(it.theme.name, it.match ? it.match.indices : [])),
      h('span', { class: 'quick-item-num', text: it.theme.light ? 'Light' : 'Dark' })
    ];
  }
  if (it.kind === 'missing') {
    return [
      h('span', { class: 'quick-item-ico' }, icon('external', 16)),
      h('span', { class: 'quick-item-title', text: it.label })
    ];
  }
  if (it.kind === 'notice') {
    return [
      h('span', { class: 'quick-item-ico' }, icon('x', 16)),
      h('span', { class: 'quick-item-title', text: it.label })
    ];
  }
  return [
    h('span', { class: 'quick-item-ico' }, icon(it.command.icon || 'arrowRight', 16)),
    h('span', { class: 'quick-item-title' }, quickHighlight(it.label, it.match ? it.match.indices : []))
  ];
}

function renderQuick() {
  const input = quickInputEl();
  const list = document.getElementById('quick-list');
  if (!input || !list) return;
  const items = computeQuickItems();
  S.quick.items = items;
  if (S.quick.active >= items.length) S.quick.active = Math.max(0, items.length - 1);
  if (S.quick.active < 0) S.quick.active = 0;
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
      id: 'quick-opt-' + idx, role: 'option', 'aria-selected': String(idx === S.quick.active),
      'data-quick-index': String(idx)
    }, ...quickItemContent(it));
    opt.addEventListener('mousedown', (e) => e.preventDefault());
    opt.addEventListener('click', () => chooseQuick(idx));
    frag.appendChild(opt);
  });
  list.appendChild(frag);
  input.setAttribute('aria-activedescendant', 'quick-opt-' + S.quick.active);
  const active = list.querySelector('.quick-item.is-active');
  if (active) active.scrollIntoView({ block: 'nearest' });
}

function setQuickActive(idx) {
  const items = S.quick.items || [];
  if (!items.length) return;
  const next = Math.max(0, Math.min(items.length - 1, idx));
  S.quick.active = next;
  const list = document.getElementById('quick-list');
  if (!list) return;
  list.querySelectorAll('.quick-item').forEach((el, i) => {
    el.classList.toggle('is-active', i === next);
    el.setAttribute('aria-selected', String(i === next));
  });
  const input = quickInputEl();
  if (input) input.setAttribute('aria-activedescendant', 'quick-opt-' + next);
  const active = list.querySelector('.quick-item.is-active');
  if (active) active.scrollIntoView({ block: 'nearest' });
}

function moveQuick(delta) {
  const n = (S.quick.items || []).length;
  if (!n) return;
  let next = S.quick.active + delta;
  if (next < 0) next = n - 1;
  if (next >= n) next = 0;
  setQuickActive(next);
}

function chooseQuick(idx) {
  const it = (S.quick.items || [])[idx];
  if (!it) return;
  if (it.kind === 'command' && it.command.id === 'cmd-theme') {
    S.quick.mode = 'theme';
    S.quick.query = '';
    S.quick.active = 0;
    const input = quickInputEl();
    if (input) {
      input.value = '';
      input.placeholder = 'Change theme';
    }
    renderQuick();
    if (input) input.focus({ preventScroll: true });
    return;
  }
  if (it.kind === 'notice') return;
  closeQuick();
  if (it.kind === 'missing') { try { window.open(it.url, '_blank', 'noopener,noreferrer'); } catch {} return; }
  if (it.kind === 'ticket') {
    if (S.route !== 'inbox') {
      S.route = 'inbox';
      document.querySelector('.main')?.classList.remove('is-admin');
      updateNav();
    }
    openTicket(it.ticket.number, true);
    return;
  }
  if (it.kind === 'theme') { setThemeLook(it.theme.id, { save: true }); return; }
  if (it.kind === 'command' && it.command.run) it.command.run();
}

function handleQuickKey(e) {
  if (e.key === 'Escape') { e.preventDefault(); closeQuick(); return; }
  if (e.key === 'Tab') {
    e.preventDefault();
    const input = quickInputEl();
    if (input) input.focus({ preventScroll: true });
    return;
  }
  const mod = e.ctrlKey || e.metaKey;
  if (e.key === 'ArrowDown' || (mod && !e.altKey && (e.key === 'n' || e.key === 'N'))) {
    e.preventDefault();
    moveQuick(1);
    return;
  }
  if (e.key === 'ArrowUp' || (mod && !e.altKey && (e.key === 'p' || e.key === 'P'))) {
    e.preventDefault();
    moveQuick(-1);
    return;
  }
  if (e.key === 'Enter') {
    e.preventDefault();
    chooseQuick(S.quick.active);
  }
}

function openQuick() {
  if (S.quick.open) return;
  S.quick.open = true;
  S.quick.mode = 'tickets';
  S.quick.query = '';
  S.quick.active = 0;
  S.quick.items = [];
  S.quick.returnFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const overlay = quickOverlayEl();
  const input = quickInputEl();
  if (!overlay || !input) { S.quick.open = false; return; }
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
  if (restore && rf && rf.isConnected && typeof rf.focus === 'function') {
    try { rf.focus({ preventScroll: true }); } catch {}
  }
}

function initQuickUI() {
  const hint = quickHintText();
  document.querySelectorAll('[data-quick-hint]').forEach((el) => { el.textContent = hint; });
  const btn = document.querySelector('[data-quick-open]');
  if (btn) btn.addEventListener('click', (e) => { e.preventDefault(); if (S.route === 'admin') requestLeaveAdmin(); else openQuick(); });
  const overlay = quickOverlayEl();
  if (overlay) overlay.addEventListener('click', (e) => { if (e.target === overlay) closeQuick(); });
  const input = quickInputEl();
  if (input) input.addEventListener('input', () => {
    S.quick.query = input.value;
    S.quick.active = 0;
    renderQuick();
  });
  document.addEventListener('focusin', (e) => {
    if (S.quick.open && !e.target.closest('.quick-panel')) {
      const inp = quickInputEl();
      if (inp) inp.focus({ preventScroll: true });
    }
  });
}

const SHELF_W_KEY = 'ttf.shelf.working';
const SHELF_M_KEY = 'ttf.shelf.merging';
const SHELF_C_KEY = 'ttf.shelf.ci';
const SHELF_D_KEY = 'ttf.shelf.done';
const SIDEBAR_W_KEY = 'ttf.sidebar.w';
const SIDEBAR_HIDDEN_KEY = 'ttf.sidebar.hidden';
function loadShelfState() {
  const w = themeStorageGet(SHELF_W_KEY);
  S.workingOpen = w === '1' ? true : (w === '0' ? false : true);
  const m = themeStorageGet(SHELF_M_KEY);
  S.mergingOpen = m === '1' ? true : (m === '0' ? false : true);
  const c = themeStorageGet(SHELF_C_KEY);
  S.ciOpen = c === '1' ? true : (c === '0' ? false : true);
  S.doneOpen = false;
}
function saveShelfState() {
  if (S.workingOpen === true) themeStorageSet(SHELF_W_KEY, '1');
  else if (S.workingOpen === false) themeStorageSet(SHELF_W_KEY, '0');
  if (S.mergingOpen === true) themeStorageSet(SHELF_M_KEY, '1');
  else if (S.mergingOpen === false) themeStorageSet(SHELF_M_KEY, '0');
  if (S.ciOpen === true) themeStorageSet(SHELF_C_KEY, '1');
  else if (S.ciOpen === false) themeStorageSet(SHELF_C_KEY, '0');
  themeStorageSet(SHELF_D_KEY, S.doneOpen ? '1' : '0');
}
function initShellIcons() {
  const set = (sel, name) => {
    const el = document.querySelector(sel);
    if (el) el.replaceChildren(icon(name, 16));
  };
  set('[data-icon-admin]', 'sliders');
  set('[data-icon-search]', 'search');
  set('[data-icon-logout]', 'logout');
}
function toggleSidebar() {
  const shell = document.getElementById('app');
  if (!shell) return;
  const hidden = shell.classList.toggle('sidebar-hidden');
  themeStorageSet(SIDEBAR_HIDDEN_KEY, hidden ? '1' : '0');
  const btn = document.querySelector('[data-sidebar-toggle]');
  if (btn) btn.hidden = !hidden;
}
function initShellUI() {
  const shell = document.getElementById('app');
  if (!shell) return;
  const w = Number(themeStorageGet(SIDEBAR_W_KEY));
  if (Number.isFinite(w) && w >= 220 && w <= 440) shell.style.setProperty('--sidebar-w', w + 'px');
  if (themeStorageGet(SIDEBAR_HIDDEN_KEY) === '1') shell.classList.add('sidebar-hidden');
  const showBtn = document.querySelector('[data-sidebar-toggle]');
  if (showBtn) {
    showBtn.replaceChildren(icon('arrowRight', 16));
    showBtn.hidden = !shell.classList.contains('sidebar-hidden');
    showBtn.addEventListener('click', toggleSidebar);
  }
  const resizer = document.querySelector('[data-side-resizer]');
  if (resizer) {
    resizer.addEventListener('pointerdown', (e) => {
      if (isMobile()) return;
      e.preventDefault();
      const startX = e.clientX;
      const startW = parseFloat(getComputedStyle(shell).getPropertyValue('--sidebar-w')) || 280;
      try { resizer.setPointerCapture(e.pointerId); } catch {}
      const move = (ev) => {
        const n = Math.max(220, Math.min(440, startW + ev.clientX - startX));
        shell.style.setProperty('--sidebar-w', n + 'px');
      };
      const up = (ev) => {
        resizer.removeEventListener('pointermove', move);
        resizer.removeEventListener('pointerup', up);
        resizer.removeEventListener('pointercancel', up);
        try { resizer.releasePointerCapture(ev.pointerId); } catch {}
        const cur = parseFloat(getComputedStyle(shell).getPropertyValue('--sidebar-w')) || 280;
        themeStorageSet(SIDEBAR_W_KEY, String(Math.round(cur)));
      };
      resizer.addEventListener('pointermove', move);
      resizer.addEventListener('pointerup', up);
      resizer.addEventListener('pointercancel', up);
    });
    resizer.addEventListener('keydown', (e) => {
      if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
      e.preventDefault();
      const cur = parseFloat(getComputedStyle(shell).getPropertyValue('--sidebar-w')) || 280;
      const n = Math.max(220, Math.min(440, cur + (e.key === 'ArrowRight' ? 16 : -16)));
      shell.style.setProperty('--sidebar-w', n + 'px');
      themeStorageSet(SIDEBAR_W_KEY, String(n));
    });
  }
  const sideMain = document.getElementById('side-main');
  if (sideMain) sideMain.addEventListener('scroll', () => {
    if (sideMain.offsetParent !== null) S.listScroll = sideMain.scrollTop;
  }, { passive: true });
}

const FOLD_KEY = 'ttf.folds.v1';
const TAB_KEY = 'ttf.tab.v2';
const MINE_KEY = 'ttf.mine.v1';
function normText(s) { return String(s || '').replace(/\s+/g, ' ').trim(); }
function sameText(a, b) { const x = normText(a), y = normText(b); return !!x && x === y; }
function loadFolds() {
  try {
    const raw = localStorage.getItem(FOLD_KEY);
    if (raw) { const o = JSON.parse(raw); if (o && typeof o === 'object') S.foldState = o; }
  } catch {}
}
function saveFolds() {
  try { localStorage.setItem(FOLD_KEY, JSON.stringify(S.foldState || {})); } catch {}
}
const WORK_OPEN_KEY = 'ttf.workopen.v1';
function loadWorkOpen() {
  try {
    const raw = localStorage.getItem(WORK_OPEN_KEY);
    if (raw) {
      const o = JSON.parse(raw);
      if (o && typeof o === 'object') S.workOpen = o;
    }
  } catch {}
}
function saveWorkOpen() {
  try { localStorage.setItem(WORK_OPEN_KEY, JSON.stringify(S.workOpen || {})); } catch {}
}
function workRunKey(n, run) { return String(n) + ':' + String(run); }
function getWorkOpen(t, run, isCurrent) {
  const v = S.workOpen ? S.workOpen[workRunKey(t.number, run)] : undefined;
  if (v === true || v === false) return v;
  return !!isCurrent && t.status === 'running';
}
function setWorkOpen(n, run, open) {
  if (!S.workOpen) S.workOpen = {};
  S.workOpen[workRunKey(n, run)] = !!open;
  saveWorkOpen();
}
function applyWorkOpen(n, run, open) {
  document.querySelectorAll('.work-line').forEach((line) => {
    if (Number(line.dataset.ticket) !== Number(n) || Number(line.dataset.workRun) !== Number(run)) return;
    line.classList.toggle('is-open', open);
    const btn = line.querySelector('.work-toggle');
    if (btn) btn.setAttribute('aria-expanded', open ? 'true' : 'false');
    const body = line.querySelector('.work-body');
    if (body) body.hidden = !open;
    const raw = line.querySelector('.work-raw-toggle');
    if (raw) raw.hidden = !open;
  });
}
function getRawOpen(n, run) {
  return !!(S.workRawOpen && S.workRawOpen[workRunKey(n, run)]);
}
function setRawOpen(n, run, open) {
  if (!S.workRawOpen) S.workRawOpen = {};
  S.workRawOpen[workRunKey(n, run)] = !!open;
}
function setFoldOpen(key, open) {
  if (!S.foldState) S.foldState = {};
  S.foldState[key] = !!open;
  saveFolds();
}
function h(tag, attrs, ...kids) {
  const el = document.createElement(tag);
  if (attrs) {
    for (const [k, v] of Object.entries(attrs)) {
      if (v === null || v === undefined || v === false) continue;
      if (k === 'class') el.className = v;
      else if (k === 'text') el.textContent = v;
      else if (k === 'dataset') Object.assign(el.dataset, v);
      else if (v === true) el.setAttribute(k, '');
      else el.setAttribute(k, String(v));
    }
  }
  appendKids(el, kids);
  return el;
}

function appendKids(el, kids) {
  for (const kid of kids) {
    if (kid === null || kid === undefined || kid === false) continue;
    if (Array.isArray(kid)) appendKids(el, kid);
    else if (kid instanceof Node) el.appendChild(kid);
    else el.appendChild(document.createTextNode(String(kid)));
  }
}

function nodeKey(node) {
  if (!node || node.nodeType !== 1) return null;
  return node.getAttribute('data-key') || node.getAttribute('data-fold') || node.getAttribute('data-work-run') || node.getAttribute('data-shelf') || node.getAttribute('data-timeline-key') || node.getAttribute('data-ticket') || null;
}
function patchChildren(existing, desired) {
  const oldKids = Array.from(existing.childNodes);
  const newKids = Array.from(desired.childNodes);
  const keyed = new Map();
  for (const k of oldKids) {
    const key = nodeKey(k);
    if (key && !keyed.has(key)) keyed.set(key, k);
  }
  const used = new Set();
  const out = [];
  for (let i = 0; i < newKids.length; i++) {
    const want = newKids[i];
    const key = nodeKey(want);
    let pick = null;
    if (key && keyed.has(key) && !used.has(keyed.get(key))) pick = keyed.get(key);
    if (!pick) {
      const byPos = oldKids[i];
      if (byPos && !used.has(byPos) && nodeKey(byPos) === null && nodeKey(want) === null && byPos.nodeType === want.nodeType && (byPos.nodeType !== 1 || byPos.tagName === want.tagName)) pick = byPos;
    }
    if (pick) {
      used.add(pick);
      patchNode(pick, want);
      out.push(pick);
    } else {
      out.push(want);
    }
  }
  for (const k of oldKids) {
    if (!used.has(k) && !out.includes(k) && k.parentNode === existing) existing.removeChild(k);
  }
  out.forEach((node, i) => {
    const cur = existing.childNodes[i];
    if (cur !== node) existing.insertBefore(node, cur || null);
  });
}
function patchNode(existing, desired) {
  if (!existing) return desired;
  if (!desired) return existing;
  if (existing.nodeType !== desired.nodeType) {
    if (existing.parentNode) existing.replaceWith(desired);
    return desired;
  }
  if (existing.nodeType !== 1) {
    if (existing.nodeValue !== desired.nodeValue) existing.nodeValue = desired.nodeValue;
    return existing;
  }
  if (existing.tagName !== desired.tagName) {
    if (existing.parentNode) existing.replaceWith(desired);
    return desired;
  }
  const tag = existing.tagName;
  const isField = tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT';
  const focused = document.activeElement === existing;
  const isDetails = tag === 'DETAILS';
  for (const attr of Array.from(existing.attributes)) {
    if (isDetails && attr.name === 'open') continue;
    if (focused && isField && (attr.name === 'value' || attr.name === 'checked')) continue;
    if (!desired.hasAttribute(attr.name)) existing.removeAttribute(attr.name);
  }
  for (const attr of Array.from(desired.attributes)) {
    if (isDetails && attr.name === 'open') continue;
    if (focused && isField && (attr.name === 'value' || attr.name === 'checked')) continue;
    if (existing.getAttribute(attr.name) !== attr.value) existing.setAttribute(attr.name, attr.value);
  }
  if (isDetails) {
    const wantOpen = desired.hasAttribute('open');
    if (existing.open !== wantOpen) existing.open = wantOpen;
  }
  if (isField && !focused) {
    if (tag === 'INPUT') {
      if (existing.type === 'checkbox' || existing.type === 'radio') {
        if (existing.checked !== desired.checked) existing.checked = desired.checked;
      } else if (existing.value !== desired.value) existing.value = desired.value;
    } else if (tag === 'TEXTAREA') {
      if (existing.value !== desired.value) existing.value = desired.value;
    } else if (tag === 'SELECT' && existing.value !== desired.value) existing.value = desired.value;
  }
  if (tag === 'TEXTAREA' && !focused) {
    if (existing.value !== desired.value) existing.value = desired.value;
  }
  patchChildren(existing, desired);
  return existing;
}

function icon(name, size = 14) {
  const svg = document.createElementNS(SVG_NS, 'svg');
  svg.setAttribute('class', 'ico');
  svg.setAttribute('viewBox', '0 0 16 16');
  svg.setAttribute('width', String(size));
  svg.setAttribute('height', String(size));
  svg.setAttribute('aria-hidden', 'true');
  svg.setAttribute('focusable', 'false');
  const raw = ICONS[name];
  const ds = Array.isArray(raw) ? raw : [raw || ''];
  for (const d of ds) {
    const path = document.createElementNS(SVG_NS, 'path');
    path.setAttribute('d', d);
    path.setAttribute('fill', 'none');
    path.setAttribute('stroke', 'currentColor');
    path.setAttribute('stroke-width', '1.45');
    path.setAttribute('stroke-linecap', 'round');
    path.setAttribute('stroke-linejoin', 'round');
    svg.appendChild(path);
  }
  return svg;
}

function statusIconName(status) {
  if (status === 'pr_open' || status === 'waiting_ci') return 'prOpen';
  if (status === 'merged' || status === 'merging') return 'merged';
  if (status === 'closed') return 'closedPr';
  if (status === 'question') return 'question';
  if (status === 'no_pr') return 'noPr';
  if (status === 'failed') return 'failed';
  if (status === 'stopped') return 'stopped';
  if (status === 'queued') return 'queued';
  if (status === 'running') return 'running';
  return 'question';
}

const STALE_CONFLICT_RE = /The conflict merge state is no longer available\.?/gi;

function stripStaleConflictSentence(text) {
  if (typeof text !== 'string') return '';
  let out = text.replace(STALE_CONFLICT_RE, '').replace(/[ \t]+/g, ' ').replace(/\s+/g, ' ').trim();
  if (/^(Update failed|Conflict fix failed|Conflict failed):?$/i.test(out)) return '';
  return out;
}

function visibleMergeNote(t) {
  return stripStaleConflictSentence(t && typeof t.merge_note === 'string' ? t.merge_note : '');
}

function hasMergeConflict(t) {
  if (!t) return false;
  if (typeof t.conflict === 'boolean') return t.conflict;
  const note = visibleMergeNote(t);
  return /onflict/i.test(note) && !/checking for conflicts/i.test(note);
}

function isStillCheckingNote(t) {
  const note = visibleMergeNote(t);
  return /still checking/i.test(note);
}

function stillCheckingInfo(t, nowMs) {
  if (!t || t.status !== 'pr_open' || !mergeShaReady(t) || t.can_merge !== false || !isStillCheckingNote(t)) {
    return { active: false, grace: false };
  }
  const now = nowMs === undefined ? Date.now() : nowMs;
  let rec = S.mergeCheckSeen.get(t.number);
  if (!rec || rec.sha !== t.head_sha) {
    if (rec && rec.timer) clearTimeout(rec.timer);
    rec = { sha: t.head_sha, since: now, timer: null };
    S.mergeCheckSeen.set(t.number, rec);
    rec.timer = window.setTimeout(() => {
      if (S.route === 'inbox' && S.data) renderInbox({ preserve: true });
    }, 20050);
  }
  return { active: true, grace: now - rec.since < 20000 };
}

function mergeChecking(t) {
  if (!t || !isMergeStatus(t)) return false;
  if (t.can_merge === true || t.conflict === true) return false;
  const note = visibleMergeNote(t);
  if (/checking for conflicts/i.test(note)) return true;
  if (isStillCheckingNote(t)) return !stillCheckingInfo(t).grace;
  return mergeShaReady(t) && t.can_merge === false && !hasMergeConflict(t) && !note && (t.conflict === undefined || t.conflict === null);
}

function isMergeStatus(t) {
  return !!t && (t.status === 'pr_open' || t.status === 'waiting_ci');
}

function mergeCanArm(t) {
  if (!t || !isMergeStatus(t) || !mergeShaReady(t)) return false;
  if (t.can_merge === false && !stillCheckingInfo(t).grace) return false;
  return true;
}

function ciSince(t) {
  if (!t) return 0;
  for (const k of ['ci_started_at', 'ci_since', 'ci_at', 'ci_updated_at']) {
    const v = Number(t[k]);
    if (v > 0) return v;
  }
  return 0;
}

function isFixingCi(t) {
  if (!t) return false;
  if (t.status !== 'running' && t.status !== 'queued') return false;
  if (Number(t.ci_attempt || 0) > 0) return true;
  return t.ci === 'failed';
}

function ciEffective(t) {
  const raw = t && t.ci ? String(t.ci) : 'none';
  const checkPending = !!(t && t.check && t.check.pending);
  const waiting = !!(t && t.status === 'waiting_ci');
  let state = 'none';
  if (waiting || checkPending) state = 'running';
  else if (raw === 'running' || raw === 'requested') state = 'running';
  else if (raw === 'passed') state = 'passed';
  else if (raw === 'failed') state = 'failed';
  else if (raw === 'not_run') state = 'not_run';
  const labels = {
    none: 'No CI in this repo', no_ci: 'No CI in this repo', not_run: 'CI has not run',
    requested: 'CI requested', running: 'CI running', passed: 'CI passed',
    failed: 'CI failed', unknown: 'CI status unknown'
  };
  let label = '';
  if (state === 'running') label = (raw === 'requested' && !waiting && !checkPending) ? 'CI requested' : 'CI running';
  else if (state === 'passed') label = 'CI passed';
  else if (state === 'failed') label = 'CI failed';
  else if (state === 'not_run') label = 'CI has not run';
  else label = labels[raw] || '';
  return { raw, state, checkPending, waiting, label };
}

function ordinal(n) {
  const v = Math.max(1, Number(n) || 1);
  const mod100 = v % 100;
  const suffix = ['th', 'st', 'nd', 'rd'];
  return v + (suffix[(mod100 - 20) % 10] || suffix[mod100] || suffix[0]);
}

function isMergingQueue(t) {
  return !!(t && (t.status === 'merging' || t.group === 'merging' || Number(t.queue_position || 0) > 0));
}

function queueStepLabel(t) {
  const step = t && t.queue_step;
  if (step === 'waiting_ci') return 'Waiting for CI';
  return 'Merging';
}

function isWaitingCi(t) {
  if (!t) return false;
  if (isFixingCi(t)) return false;
  if (t.status === 'waiting_ci' || t.group === 'ci') return true;
  return t.status === 'pr_open' && (t.ci === 'running' || t.ci === 'requested');
}

function displayGroup(t) {
  if (isMergingQueue(t)) return 'merging';
  if (isWaitingCi(t)) return 'ci';
  if (t && (t.group === 'needs' || t.group === 'working' || t.group === 'done')) return t.group;
  return (t && t.group) || 'needs';
}

function buildCiMark(state) {
  return h('span', { class: 'ci-mark is-' + state, 'aria-hidden': 'true' });
}

function statusIcon(t, withHidden, cacheKey) {
  const updating = t.updating === true;
  const conflict = hasMergeConflict(t) && !updating;
  const fixing = isFixingCi(t) && !updating && !conflict;
  const attempt = Number(t.ci_attempt || 0);
  const ci = ciEffective(t);
  const showCiMark = !updating && !conflict && !fixing && (t.status === 'pr_open' || t.status === 'waiting_ci') && (ci.state === 'running' || ci.state === 'passed' || ci.state === 'failed');
  const ciFailed = showCiMark && ci.state === 'failed';
  const unfinishedPr = t.status === 'pr_open' && !!t.unfinished;
  const branch = baseBranch();
  let word;
  if (updating) word = 'Updating with ' + branch;
  else if (conflict) word = 'Conflicts with ' + branch;
  else if (isMergingQueue(t)) word = 'Merging · ' + ordinal(t.queue_position) + ' in line';
  else if (fixing) word = 'Fixing CI' + (attempt > 1 ? ', try ' + attempt : '');
  else if (t.status === 'waiting_ci') word = 'Waiting for CI';
  else if (t.status === 'pr_open') word = 'PR open' + (unfinishedPr ? ', unfinished' : '') + (showCiMark && ci.label ? ', ' + ci.label : '') + (t.behind === true ? ', Behind ' + branch : '');
  else if (unfinishedPr) word = 'unfinished pr';
  else word = STATUS_WORD[t.status] || t.status || 'unknown';
  const wrap = h('span', { class: 'status-ico' + (conflict ? ' is-conflict' : '') + (updating ? ' is-updating' : '') + (ciFailed ? ' is-ci-failed' : ''), 'data-state': conflict ? 'conflict' : t.status, 'data-key': 'status-ico', title: word });
  const svg = icon(conflict ? 'prOpen' : statusIconName(t.status), 16);
  svg.classList.add('status-svg');
  if (t.status === 'running') svg.classList.add('is-spinning');
  wrap.appendChild(svg);
  if (conflict) wrap.appendChild(h('span', { class: 'status-mark', 'aria-hidden': 'true' }));
  if (updating) wrap.appendChild(h('span', { class: 'status-ring', 'aria-hidden': 'true' }));
  if (showCiMark) wrap.appendChild(buildCiMark(ci.state));
  if (withHidden) wrap.appendChild(h('span', { class: 'sr-only', text: word }));
  return wrap;
}
function mark(t) {
  const unfinishedPr = t.status === 'pr_open' && !!t.unfinished;
  const word = unfinishedPr ? 'unfinished pr' : (STATUS_WORD[t.status] || t.status || 'unknown');
  return h('span', { class: 'mark' + (unfinishedPr ? ' unfinished' : ''), 'data-state': t.status, title: word },
    statusIcon(t, false),
    h('span', { class: 'mark-w', text: word })
  );
}

/* ---------- formatting ---------- */

function safeUrl(u) {
  if (typeof u !== 'string') return null;
  const s = u.trim();
  if (!/^https?:\/\//i.test(s)) return null;
  try {
    const parsed = new URL(s);
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return null;
    return parsed.href;
  } catch {
    return null;
  }
}

function placeName(url) {
  if (!url) return '';
  try {
    const host = new URL(url).hostname.replace(/^www\./i, '');
    if (/(^|\.)github\.com$/i.test(host)) return 'GitHub';
    if (/(^|\.)slack\.com$/i.test(host)) return '';
    return host;
  } catch {
    return '';
  }
}

function fmtCost(n) {
  return '$' + Number(n).toFixed(2);
}

function fmtTime(ts) {
  if (!ts) return '';
  return new Date(ts * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false });
}

function fmtFull(ts) {
  if (!ts) return '';
  return new Date(ts * 1000).toLocaleString([], { weekday: 'short', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', hour12: false });
}

function fmtAge(ts) {
  if (!ts) return '';
  const diff = Math.max(0, Math.floor(Date.now() / 1000) - ts);
  if (diff < 60) return 'now';
  if (diff < 3600) return Math.floor(diff / 60) + 'm';
  if (diff < 86400) return Math.floor(diff / 3600) + 'h';
  return Math.floor(diff / 86400) + 'd';
}

function mdInline(text, opts) {
  const options = opts || {};
  const depth = options.depth || 0;
  const allowLinks = options.allowLinks !== false;
  const frag = document.createDocumentFragment();
  const src = String(text == null ? '' : text);
  if (depth > 6) { frag.appendChild(document.createTextNode(src)); return frag; }
  let i = 0;
  let buf = '';
  const flush = () => { if (buf) { frag.appendChild(document.createTextNode(buf)); buf = ''; } };
  while (i < src.length) {
    if (src[i] === '`') {
      const end = src.indexOf('`', i + 1);
      if (end !== -1) {
        flush();
        const code = document.createElement('code');
        code.className = 'md-ic';
        code.textContent = src.slice(i + 1, end);
        frag.appendChild(code);
        i = end + 1;
        continue;
      }
    }
    if (src.startsWith('**', i) || src.startsWith('__', i)) {
      const mk = src.slice(i, i + 2);
      const end = src.indexOf(mk, i + 2);
      if (end > i + 2) {
        flush();
        const strong = document.createElement('strong');
        appendKids(strong, [mdInline(src.slice(i + 2, end), { ...options, depth: depth + 1 })]);
        frag.appendChild(strong);
        i = end + 2;
        continue;
      }
    }
    if (src[i] === '*' || src[i] === '_') {
      const mk = src[i];
      const before = i > 0 ? src[i - 1] : ' ';
      const after = src[i + 1] || ' ';
      const wordUnderscore = mk === '_' && /[A-Za-z0-9]/.test(before) && /[A-Za-z0-9]/.test(after);
      const end = src.indexOf(mk, i + 1);
      if (!wordUnderscore && end > i + 1 && src[end + 1] !== mk) {
        flush();
        const em = document.createElement('em');
        appendKids(em, [mdInline(src.slice(i + 1, end), { ...options, depth: depth + 1 })]);
        frag.appendChild(em);
        i = end + 1;
        continue;
      }
    }
    if (src[i] === '[') {
      const close = src.indexOf(']', i + 1);
      if (close !== -1 && src[close + 1] === '(') {
        const endParen = src.indexOf(')', close + 2);
        if (endParen !== -1) {
          const label = src.slice(i + 1, close);
          const urlRaw = src.slice(close + 2, endParen).trim();
          flush();
          const href = safeUrl(urlRaw);
          if (allowLinks && href) {
            const a = document.createElement('a');
            a.href = href;
            a.target = '_blank';
            a.rel = 'noopener noreferrer';
            appendKids(a, [mdInline(label, { ...options, depth: depth + 1 })]);
            frag.appendChild(a);
          } else {
            appendKids(frag, [mdInline(label, { ...options, depth: depth + 1 })]);
            frag.appendChild(document.createTextNode(' (' + urlRaw + ')'));
          }
          i = endParen + 1;
          continue;
        }
      }
    }
    buf += src[i];
    i += 1;
  }
  flush();
  return frag;
}

function mdBlocks(text, depth) {
  const level = depth || 0;
  const frag = document.createDocumentFragment();
  const lines = String(text == null ? '' : text).replace(/\r\n?/g, '\n').split('\n');
  let i = 0;
  let para = [];
  const flushPara = () => {
    if (!para.length) return;
    const p = document.createElement('p');
    para.forEach((line, idx) => {
      if (idx) p.appendChild(document.createElement('br'));
      appendKids(p, [mdInline(line)]);
    });
    frag.appendChild(p);
    para = [];
  };
  while (i < lines.length) {
    const line = lines[i];
    const trimmed = line.trim();
    if (trimmed === '') { flushPara(); i += 1; continue; }
    const fence = line.match(/^\s*(`{3,}|~{3,})\s*([\w-]*)\s*$/);
    if (fence) {
      flushPara();
      const mk = fence[1][0];
      const len = fence[1].length;
      const codeLines = [];
      i += 1;
      while (i < lines.length) {
        const close = lines[i].match(/^\s*(`{3,}|~{3,})\s*$/);
        if (close && close[1][0] === mk && close[1].length >= len) { i += 1; break; }
        codeLines.push(lines[i]);
        i += 1;
      }
      const pre = document.createElement('pre');
      pre.className = 'md-pre';
      const code = document.createElement('code');
      if (fence[2]) code.dataset.lang = fence[2];
      code.textContent = codeLines.join('\n');
      pre.appendChild(code);
      frag.appendChild(pre);
      continue;
    }
    const hd = line.match(/^\s{0,3}(#{1,6})\s+(.*)$/);
    if (hd) {
      flushPara();
      const lvl = Math.min(4, Math.max(1, hd[1].length));
      const el = document.createElement('h' + lvl);
      el.className = 'md-h';
      appendKids(el, [mdInline(hd[2].replace(/\s+#+\s*$/, ''))]);
      frag.appendChild(el);
      i += 1;
      continue;
    }
    if (/^\s{0,3}([-*_])(\s*\1){2,}\s*$/.test(line)) {
      flushPara();
      frag.appendChild(document.createElement('hr'));
      i += 1;
      continue;
    }
    if (/^\s{0,3}>\s?/.test(line)) {
      flushPara();
      const quoteLines = [];
      while (i < lines.length && /^\s{0,3}>\s?/.test(lines[i])) {
        quoteLines.push(lines[i].replace(/^\s{0,3}>\s?/, ''));
        i += 1;
      }
      const bq = document.createElement('blockquote');
      if (level >= 4) {
        const p = document.createElement('p');
        appendKids(p, [mdInline(quoteLines.join(' '))]);
        bq.appendChild(p);
      } else {
        appendKids(bq, [mdBlocks(quoteLines.join('\n'), level + 1)]);
      }
      frag.appendChild(bq);
      continue;
    }
    const liMatch = line.match(/^(\s*)([-*+]|\d+[.)])\s+(.*)$/);
    if (liMatch) {
      flushPara();
      const raw = [];
      let j = i;
      while (j < lines.length) {
        const m = lines[j].match(/^(\s*)([-*+]|\d+[.)])\s+(.*)$/);
        if (m) {
          raw.push({ indent: Math.min(m[1].length, 12), ordered: /\d/.test(m[2]), text: m[3] });
          j += 1;
          continue;
        }
        if (lines[j].trim() === '') break;
        if (/^\s+/.test(lines[j])) {
          raw.push({ cont: true, indent: Math.min(lines[j].match(/^\s*/)[0].length, 12), line: lines[j] });
          j += 1;
          continue;
        }
        break;
      }
      i = j;
      const buildList = (items, startIdx, baseIndent, d) => {
        const tag = items[startIdx].ordered ? 'ol' : 'ul';
        const el = document.createElement(tag);
        let k = startIdx;
        while (k < items.length) {
          const it = items[k];
          if (it.cont) { k += 1; continue; }
          if (it.indent < baseIndent) break;
          if (it.indent > baseIndent) {
            if (d < 5 && el.lastChild) {
              const nested = buildList(items, k, it.indent, d + 1);
              el.lastChild.appendChild(nested.el);
              k = nested.next;
              continue;
            }
            k += 1;
            continue;
          }
          const li = document.createElement('li');
          let itemText = it.text;
          k += 1;
          while (k < items.length && items[k].cont && items[k].indent > baseIndent) {
            itemText += ' ' + items[k].line.trim();
            k += 1;
          }
          appendKids(li, [mdInline(itemText)]);
          el.appendChild(li);
        }
        return { el, next: k };
      };
      const built = buildList(raw, 0, raw[0].indent, 0);
      frag.appendChild(built.el);
      continue;
    }
    para.push(line.trim());
    i += 1;
  }
  flushPara();
  return frag;
}

function mdEl(tag, className, text, block) {
  const el = document.createElement(tag);
  if (className) el.className = className;
  el.appendChild(block ? mdBlocks(text) : mdInline(text));
  return el;
}

function stripAnsi(text) {
  return String(text == null ? '' : text)
    .replace(/\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/g, '')
    .replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, '')
    .replace(/\x1b[@-_]/g, '');
}

function isActiveTicket(t) {
  return !!(t && (t.status === 'running' || t.status === 'queued'));
}

function blankOutput(ticket, finished) {
  return {
    ticket: ticket, lines: [], seen: new Set(), lastSeq: 0, rawOpen: false, autoFollow: true, scrollTop: 0,
    capped: false, finished: !!finished, finishedFetched: false, streamState: 'idle', newSincePause: false
  };
}

function stopLive() {
  if (S.stream.es) { try { S.stream.es.close(); } catch {} }
  if (S.stream.fallbackTimer) clearInterval(S.stream.fallbackTimer);
  S.stream = { ticket: null, es: null, fallbackTimer: null, disconnected: false };
}

function stopFallback() {
  if (S.stream.fallbackTimer) { clearInterval(S.stream.fallbackTimer); S.stream.fallbackTimer = null; }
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
    seq: Number(ln && ln.seq) || 0,
    at: Number(ln && ln.at) || 0,
    kind: String((ln && ln.kind) || 'raw'),
    run: Number(ln && ln.run) || 0,
    text: String(ln && ln.text != null ? ln.text : '')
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

function handleOutputEvent(data) {
  let ln;
  try { ln = JSON.parse(data); } catch { return; }
  if (!ln) return;
  const seq = Number(ln.seq) || 0;
  if (seq > S.output.lastSeq + 1) fetchOutput(S.output.ticket, true, true);
  if (mergeOutputLines([ln])) scheduleLiveFlush();
}

function handleTicketsEvent(data) {
  let parsed;
  try { parsed = JSON.parse(data); } catch { return; }
  let changed = [];
  if (Array.isArray(parsed)) changed = parsed;
  else if (parsed && Array.isArray(parsed.tickets)) changed = parsed.tickets;
  else if (parsed && parsed.number) changed = [parsed];
  if (!changed.length || !S.data) return;
  let selectedChanged = null;
  const positions = new Map(S.data.tickets.map((t, i) => [t.number, i]));
  for (const nt of changed) {
    if (!nt || nt.number === undefined) continue;
    if (S.mergeMoment && S.mergeMoment.ticket === nt.number) continue;

    const idx = positions.get(nt.number);
    if (idx !== undefined) {
      if (nt.number === S.selected) selectedChanged = { before: S.data.tickets[idx].status, after: nt.status, number: nt.number, summary: nt.summary, can_answer: nt.can_answer };
      S.data.tickets[idx] = nt;
    } else {
      positions.set(nt.number, S.data.tickets.length);
      S.data.tickets.push(nt);
    }
  }
  S.data.now = Math.floor(nowSec());
  reconcileMergeState();
  updateChrome();
  if (S.route === 'inbox' || S.route === 'admin') renderInbox({ preserve: true });
  if (selectedChanged && selectedChanged.before !== selectedChanged.after) {
    if (selectedChanged.after === 'question' && selectedChanged.can_answer === true) S.focusAnswerPending = selectedChanged.number;
    setSr('Ticket #' + selectedChanged.number + ' is now ' + (STATUS_WORD[selectedChanged.after] || selectedChanged.after) + '. ' + (selectedChanged.summary || ''));
  }
}

function scheduleLiveFlush() {
  if (S.liveFlushPending) return;
  S.liveFlushPending = true;
  requestAnimationFrame(() => {
    S.liveFlushPending = false;
    tickLive();
    updateLivePanelDom();
  });
}

function openStream(n, reconnect = false) {
  stopLive();
  const notice = document.querySelector('.connection');
  if (n) S.output.streamState = 'connecting';
  const es = new EventSource('/api/stream' + (n ? '?ticket=' + n : ''));
  S.stream = { ticket: n, es, fallbackTimer: null, disconnected: reconnect };
  es.onopen = () => {
    if (S.stream.es !== es) return;
    stopFallback();
    notice.hidden = true;
    if (n) S.output.streamState = 'live';
    if (S.stream.disconnected || !S.data) loadState();
    S.stream.disconnected = false;
    updateLivePanelDom();
  };
  es.addEventListener('output', ev => {
    if (n && S.stream.es === es) handleOutputEvent(ev.data);
  });
  es.addEventListener('online', ev => {
    if (S.stream.es !== es || !S.data) return;
    S.data.online = JSON.parse(ev.data);
    updateChrome();
  });
  es.addEventListener('tickets', ev => {
    if (S.stream.es === es) handleTicketsEvent(ev.data);
  });
  es.onerror = () => {
    if (S.stream.es !== es || S.stream.fallbackTimer) return;
    S.stream.disconnected = true;
    notice.hidden = false;
    notice.textContent = 'Disconnected. Checking every 5 seconds.';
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
    const after = full ? 0 : S.output.lastSeq;
    const res = await fetch('/api/output?ticket=' + n + '&after=' + after, { credentials: 'same-origin', cache: 'no-store' });
    if (!res.ok) return;
    const data = await res.json();
    const raw = Array.isArray(data) ? data : (data && Array.isArray(data.lines) ? data.lines : (data && Array.isArray(data.output) ? data.output : []));
    if (S.output !== output || S.output.ticket !== n) return;
    const firstLoad = !output.lastSeq;
    const changed = mergeOutputLines(raw);
    if (!changed) return;
    if ((S.output.finished && !isFallback) || firstLoad) {
      renderInbox({ preserve: true });
    } else {
      scheduleLiveFlush();
    }
  } catch {}
}

function decodeJsonFragment(txt) {
  try { return JSON.parse('"' + String(txt) + '"'); } catch {
    return String(txt).replace(/\\"/g, '"').replace(/\\n/g, '\n').replace(/\\\\/g, '\\');
  }
}
function jsonPartialField(text, field) {
  const re = new RegExp('"' + field + '"\\s*:\\s*"((?:\\\\.|[^"\\\\])*)', 'm');
  const m = String(text || '').match(re);
  return m ? decodeJsonFragment(m[1]).trim() : '';
}
function sayStepText(raw) {
  const source = String(raw || '');
  const tryJson = (txt) => {
    try {
      const o = JSON.parse(txt);
      if (!o || typeof o !== 'object' || Array.isArray(o)) return null;
      if (!('decision' in o) && !('outcome' in o)) return null;
      return o;
    } catch { return null; }
  };
  const pick = (o) => {
    for (const k of ['summary', 'title', 'question', 'recommendation', 'decision', 'outcome']) {
      if (typeof o[k] === 'string' && o[k].trim()) return o[k].trim();
    }
    return '';
  };
  const trimmed = source.trim();
  let picked = tryJson(trimmed);
  if (!picked) {
    const fenceRe = /```[^\n]*\n?([\s\S]*?)```/g;
    let match;
    while ((match = fenceRe.exec(trimmed))) {
      picked = tryJson(match[1].trim());
      if (picked) break;
    }
  }
  if (!picked) {
    const start = trimmed.indexOf('{');
    const end = trimmed.lastIndexOf('}');
    if (start >= 0 && end > start) {
      const inner = trimmed.slice(start, end + 1);
      if (/"(decision|outcome)"\s*:/.test(inner)) picked = tryJson(inner);
    }
  }
  let out = picked ? pick(picked) : '';
  if (!out) {
    out = jsonPartialField(trimmed, 'summary')
      || jsonPartialField(trimmed, 'title')
      || jsonPartialField(trimmed, 'question')
      || jsonPartialField(trimmed, 'recommendation');
  }
  if (!out) out = source;
  out = String(out).trim();
  if (out && !/[.!?…]$/.test(out)) out += '.';
  return out;
}

function buildRawRow(ln) {
  return h('div', { class: 'raw-line', 'data-key': 'raw-' + ln.seq },
    h('span', { class: 'raw-at', text: fmtTime(ln.at) }),
    h('span', { class: 'raw-kind', text: String(ln.kind || 'raw') }),
    h('span', { class: 'raw-text', text: stripAnsi(ln.text) })
  );
}

function fillOneBox(box, items, buildRow, emptyText) {
  if (!box) return;
  const seen = box._seenSeqs;
  if (!seen || !box._seeded || items.length < seen.size) {
    box.replaceChildren();
    box._seenSeqs = new Set();
    if (!items.length) {
      box.appendChild(h('p', { class: 'live-empty', text: emptyText }));
    } else {
      const frag = document.createDocumentFragment();
      for (const ln of items) { frag.appendChild(buildRow(ln)); box._seenSeqs.add(ln.seq); }
      box.appendChild(frag);
    }
    box._seeded = true;
    return;
  }
  const fresh = items.filter((ln) => !seen.has(ln.seq));
  if (!fresh.length) return;
  const placeholder = box.querySelector('.live-empty');
  if (placeholder) placeholder.remove();
  const stepMs = fresh.length > 1 ? Math.min(45, 300 / (fresh.length - 1)) : 0;
  fresh.forEach((ln, i) => {
    const row = buildRow(ln);
    seen.add(ln.seq);
    box.appendChild(row);
    animateEl(row, [
      { opacity: 0, transform: 'translateY(5px)' },
      { opacity: 1, transform: 'translateY(0)' }
    ], { duration: 160, delay: i * stepMs, easing: 'cubic-bezier(.2,.7,.3,1)', fill: 'backwards' });
  });
}

function stripRepoPrefix(text) {
  return String(text || '').replace(/\/work\/repo\//g, '').replace(/\/work\/repo$/g, '');
}
function runCommandText(raw) {
  let s = String(raw || '').trim().replace(/^Ran\s+/i, '');
  const cut = s.indexOf(': ');
  if (cut > 0) s = s.slice(0, cut);
  return stripRepoPrefix(s).trim();
}
function stepActionText(ln) {
  const kind = String((ln && ln.kind) || '');
  const raw = stripAnsi(ln && ln.text);
  if (kind === 'read') {
    let s = raw.trim().replace(/^Read\s+/i, '');
    s = stripRepoPrefix(s).trim();
    if (!s) s = 'repo';
    return { kind, label: 'Read ' + s, full: 'Read ' + s, icon: 'read' };
  }
  if (kind === 'run') {
    if (/^Running\s+/i.test(raw.trim())) {
      const running = stripRepoPrefix(raw.trim());
      return { kind, label: running, full: running, icon: 'run' };
    }
    const cmd = runCommandText(raw);
    return { kind, label: 'Ran ' + cmd, full: 'Ran ' + cmd, icon: 'run' };
  }
  if (kind === 'edit') {
    let s = raw.trim().replace(/^Edited\s+/i, '').replace(/^Edit(?:ed)?\s+/i, '');
    s = stripRepoPrefix(s).trim();
    return { kind, label: 'Edited ' + s, full: 'Edited ' + s, icon: 'edit' };
  }
  const plain = stripRepoPrefix(raw.trim());
  return { kind, label: plain, full: plain, icon: 'steps' };
}
function buildStepItems(t, run, lines, live) {
  const out = [];
  const nonraw = (Array.isArray(lines) ? lines : []).filter((l) => l && l.kind !== 'raw');
  const stats = runStats(t).get(Number(run));
  const rStart = stats ? stats.start : 0;
  const rEnd = stats ? stats.end : 0;
  let wfSteps = [];
  if (Array.isArray(t.steps) && t.steps.length) {
    wfSteps = t.steps
      .map((st, i) => ({ st, i }))
      .filter(({ st }) => st && Number(st.started_at) > 0)
      .filter(({ st }) => !rStart || !rEnd || (Number(st.started_at) >= rStart - 2 && Number(st.started_at) <= rEnd + 2))
      .sort((a, b) => (Number(a.st.started_at) - Number(b.st.started_at)) || (a.i - b.i))
      .map(({ st, i }) => ({ key: st.key || ('wf-' + i), name: String(st.name || st.key || ''), started_at: Number(st.started_at) }));
  }
  let wfIdx = 0;
  let group = null;
  const flushGroup = () => {
    if (!group) return;
    const g = group;
    group = null;
    if (g.lines.length === 1) {
      const a = stepActionText(g.lines[0]);
      out.push({ type: 'action', key: 'step-' + g.lines[0].seq, kind: a.kind, label: a.label, full: a.full, icon: a.icon });
    } else {
      const label = g.kind === 'read' ? ('Read ' + g.lines.length + ' files') : ('Ran ' + g.lines.length + ' commands');
      out.push({ type: 'group', key: 'grp-' + g.kind + '-' + g.lines[0].seq, kind: g.kind, label, lines: g.lines });
    }
  };
  const addHeadings = (at) => {
    while (wfIdx < wfSteps.length && wfSteps[wfIdx].started_at <= at) {
      flushGroup();
      const st = wfSteps[wfIdx++];
      out.push({ type: 'heading', key: 'wf-head-' + st.key, text: st.name });
    }
  };
  for (const ln of nonraw) {
    const at = Number(ln.at) || 0;
    if (wfSteps.length) addHeadings(at);
    const kind = String(ln.kind || '');
    if (kind === 'say' || kind === 'plan') {
      flushGroup();
      out.push({ type: 'say', key: 'step-' + ln.seq, kind, text: sayStepText(ln.text) });
    } else if (kind === 'read' || kind === 'run') {
      if (group && group.kind === kind) group.lines.push(ln);
      else { flushGroup(); group = { kind, lines: [ln] }; }
    } else if (kind === 'edit') {
      flushGroup();
      const a = stepActionText(ln);
      out.push({ type: 'action', key: 'step-' + ln.seq, kind: a.kind, label: a.label, full: a.full, icon: a.icon });
    } else {
      flushGroup();
      const a = stepActionText(ln);
      out.push({ type: 'action', key: 'step-' + ln.seq, kind: a.kind, label: a.label, full: a.full, icon: a.icon });
    }
  }
  flushGroup();
  if (live && out.length) out[out.length - 1].newest = true;
  return out;
}
function renderStepList(box, t, run, lines, live) {
  if (!box) return;
  const items = buildStepItems(t, run, lines, live);
  if (!items.length) {
    const text = lines.length ? 'No readable steps yet. Raw output is behind the toggle.' : 'Waiting for the first step…';
    patchChildren(box, h('div', null, h('div', { class: 'live-empty', text })));
    return;
  }
  const frag = document.createDocumentFragment();
  for (const it of items) {
    if (it.type === 'heading') {
      frag.appendChild(h('div', { class: 'live-wf-head', 'data-key': it.key, text: it.text }));
    } else if (it.type === 'say') {
      const node = h('div', { class: 'live-step live-say' + (it.newest ? ' is-newest' : ''), 'data-key': it.key, 'data-kind': it.kind });
      const body = h('div', { class: 'step-text' });
      const paras = String(it.text || '').split(/\n{2,}/).map((x) => x.trim()).filter(Boolean);
      for (const p of (paras.length ? paras : [''])) body.appendChild(h('p', { class: 'step-p', text: p }));
      node.appendChild(body);
      frag.appendChild(node);
    } else if (it.type === 'action') {
      frag.appendChild(h('div', { class: 'live-step live-action' + (it.newest ? ' is-newest' : ''), 'data-key': it.key, 'data-kind': it.kind },
        h('span', { class: 'step-ico', 'aria-hidden': 'true' }, icon(it.icon || 'steps', 12)),
        h('span', { class: 'step-text', text: it.label, title: it.full })
      ));
    } else if (it.type === 'group') {
      const det = h('details', { class: 'live-step-group' + (it.newest ? ' is-newest' : ''), 'data-key': it.key, 'data-kind': it.kind },
        h('summary', null,
          h('span', { class: 'step-ico', 'aria-hidden': 'true' }, icon(it.kind === 'read' ? 'read' : 'run', 12)),
          h('span', { class: 'step-text', text: it.label }),
          h('span', { class: 'step-group-chevron', 'aria-hidden': 'true' }, icon('chevronRight', 10))
        )
      );
      const body = h('div', { class: 'live-step-group-body' });
      for (const ln of it.lines) {
        const a = stepActionText(ln);
        body.appendChild(h('div', { class: 'live-step live-action', 'data-key': 'step-' + ln.seq, 'data-kind': a.kind },
          h('span', { class: 'step-ico', 'aria-hidden': 'true' }, icon(a.icon || 'run', 12)),
          h('span', { class: 'step-text', text: a.label, title: a.full })
        ));
      }
      det.dataset.fold = workRunKey(t.number, run) + ':' + it.key;
      det.open = !!S.foldState[det.dataset.fold];
      det.appendChild(body);
      frag.appendChild(det);
    }
  }
  patchChildren(box, frag);
}

function fillLiveBoxes(stepsBox, rawBox, lines, t, run, live) {
  if (stepsBox) renderStepList(stepsBox, t, run, lines, live);
  if (rawBox) fillOneBox(rawBox, lines, buildRawRow, lines.length ? 'No raw output.' : 'No output yet.');
}

function buildLivePanel(t, run, lines) {
  const out = S.output;
  if (out.ticket !== t.number) return null;
  const r = (run === undefined || run === null) ? Number(t.run) : Number(run);
  const runLines = Array.isArray(lines) ? lines : runOutputLines(t, r);
  const active = isActiveTicket(t) && r === Number(t.run);
  if (!active && !runLines.length) return null;
  const rawOpen = getRawOpen(t.number, r);
  const cap = h('div', { class: 'live-cap', hidden: !(out.capped && r === Number(t.run)) },
    h('span', { class: 'mark', 'data-state': 'stopped' }, h('span', { class: 'mark-g' }), h('span', { class: 'mark-w', text: 'cap' })),
    h('span', { text: 'Output cap reached. The rest was left out.' })
  );
  const stepsBox = h('div', { class: 'live-steps', hidden: rawOpen });
  const rawBox = h('div', { class: 'live-raw', hidden: !rawOpen });
  const liveNow = active && t.status === 'running';
  fillLiveBoxes(stepsBox, rawBox, runLines, t, r, liveNow);
  const rawLink = h('button', {
    class: 'work-raw-toggle live-raw-link', type: 'button', 'data-action': 'toggle-raw',
    'aria-pressed': rawOpen ? 'true' : 'false', 'data-focus': 'raw-toggle'
  }, h('span', { text: rawOpen ? 'Show steps' : 'Show raw log' }));
  const viewport = h('div', { class: 'live-viewport', 'data-live-viewport': '' }, stepsBox, rawBox, rawLink);
  const newest = h('button', {
    class: 'btn quiet sm live-new', type: 'button', 'data-action': 'live-newest',
    hidden: !(r === Number(t.run) && out.newSincePause && !out.autoFollow)
  }, h('span', { text: 'New lines' }));
  return h('section', {
    class: 'live-panel work-live', 'data-live-panel': '', 'data-run': String(r), 'data-stream-state': out.streamState, 'aria-label': 'Steps'
  }, cap, viewport, newest);
}

function updateLivePanelDom() {
  if (!S.output || S.output.ticket === null) return;
  const out = S.output;
  const panels = Array.from(document.querySelectorAll('[data-live-panel]'));
  for (const panel of panels) {
    const line = panel.closest('.work-line');
    const n = line ? Number(line.dataset.ticket || 0) : Number(out.ticket);
    const run = line ? Number(line.dataset.workRun || 0) : Number(panel.dataset.run || 0);
    const t = findTicket(n);
    if (!t) continue;
    const lines = runOutputLines(t, run);
    const rawOpen = getRawOpen(n, run);
    const stepsBox = panel.querySelector('.live-steps');
    const rawBox = panel.querySelector('.live-raw');
    const viewport = panel.querySelector('.live-viewport');
    const oldTop = viewport ? viewport.scrollTop : 0;
    const wasAtBottom = out.autoFollow;
    const liveNow = isActiveTicket(t) && run === Number(t.run) && t.status === 'running';
    fillLiveBoxes(stepsBox, rawBox, lines, t, run, liveNow);
    if (stepsBox && stepsBox.hidden !== rawOpen) stepsBox.hidden = rawOpen;
    if (rawBox && rawBox.hidden !== !rawOpen) rawBox.hidden = !rawOpen;
    const btn = line ? line.querySelector('.work-raw-toggle') : panel.querySelector('.work-raw-toggle');
    if (btn) {
      const pressed = rawOpen ? 'true' : 'false';
      if (btn.getAttribute('aria-pressed') !== pressed) btn.setAttribute('aria-pressed', pressed);
      const sp = btn.querySelector('span');
      const txt = rawOpen ? 'Show steps' : 'Show raw log';
      if (sp && sp.textContent !== txt) sp.textContent = txt;
      if (btn.hidden) btn.hidden = false;
    }
    const cap = panel.querySelector('.live-cap');
    const wantCap = out.capped && run === Number(t.run);
    if (cap && cap.hidden !== !wantCap) cap.hidden = !wantCap;
    const newest = panel.querySelector('.live-new');
    const wantNewest = !(run === Number(t.run) && out.newSincePause && !out.autoFollow);
    if (newest && newest.hidden !== wantNewest) newest.hidden = wantNewest;
    if (panel.getAttribute('data-stream-state') !== out.streamState) panel.setAttribute('data-stream-state', out.streamState);
    if (viewport) {
      viewport.scrollTop = (run === Number(t.run) && wasAtBottom) ? viewport.scrollHeight : oldTop;
      if (run === Number(t.run)) out.scrollTop = viewport.scrollTop;
    }
  }
  const t = findTicket(out.ticket);
  if (t) {
    const stats = runStats(t);
    const wls = Array.from(document.querySelectorAll('.work-line[data-ticket="' + t.number + '"]'));
    const wantOrder = wls.map((wl) => Number(wl.dataset.workRun || 0))
      .sort((a, b) => ((stats.get(a) ? stats.get(a).start : 0) - (stats.get(b) ? stats.get(b).start : 0)) || (a - b));
    if (wls.length > 1 && wls.map((wl) => Number(wl.dataset.workRun || 0)).join(',') !== wantOrder.join(',')) {
      renderInbox({ preserve: true });
      return;
    }
    wls.forEach((wl) => {
      const r = Number(wl.dataset.workRun || 0);
      const st = stats.get(r);
      const lab = wl.querySelector('.work-label');
      if (!st || !lab) return;
      const nextLab = workLineLabel(t, r, r === Number(t.run), st.steps, out, st);
      if (lab.textContent !== nextLab) lab.textContent = nextLab;
    });
  }
}

function nowSec() {
  return Date.now() / 1000 + (S.clockOffset || 0);
}

function fmtClock(sec) {
  const s = Math.max(0, Math.floor(sec));
  const m = Math.floor(s / 60);
  const ss = String(s % 60).padStart(2, '0');
  if (m < 60) return m + ':' + ss;
  return Math.floor(m / 60) + ':' + String(m % 60).padStart(2, '0') + ':' + ss;
}

function fmtDuration(sec) {
  const s = Math.max(0, Math.floor(sec));
  if (s < 60) return s + 's';
  if (s < 3600) return Math.floor(s / 60) + 'm' + String(s % 60).padStart(2, '0') + 's';
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  return h + 'h' + String(m).padStart(2, '0') + 'm';
}

const STAGE_STEPS = [
  { key: 'queued', label: 'Queued', short: 'queued' },
  { key: 'planning', label: 'Planning', short: 'planning' },
  { key: 'working', label: 'Coding and testing', short: 'coding' },
  { key: 'checking', label: 'Checking the patch', short: 'checking' }
];
const STAGE_ORDER = ['planning', 'working', 'checking'];

function stageMap(t) {
  const map = {};
  const present = {};
  const raw = Array.isArray(t.stages) ? t.stages : [];
  const list = raw.filter(st => st && st.started_at > 0).sort((a, b) => a.started_at - b.started_at);
  for (const st of raw) {
    if (st && st.stage) present[st.stage] = true;
  }
  for (const st of list) {
    if (st && st.stage && map[st.stage] === undefined) map[st.stage] = Number(st.started_at);
  }
  return { map, list, present };
}

function computeTracker(t) {
  const { map } = stageMap(t);
  const status = t.status;
  const running = status === 'running';
  const queued = status === 'queued';
  const updating = t.updating === true;
  const hasPr = Number(t.pr_number || 0) > 0;
  const created = Number(t.created_at || 0);
  const startedAt = Number(t.started_at || 0);
  const ended = Number(t.ended_at || 0);
  const pick = (...names) => {
    for (const n of names) if (map[n] !== undefined) return Number(map[n]);
    return undefined;
  };
  const starts = {
    planning: updating ? pick('merging', 'merge', 'updating', 'planning') : map.planning,
    working: pick('working', 'coding'),
    checking: map.checking
  };
  const order = ['planning', 'working', 'checking'];
  const started = order
    .map((key) => ({ key, at: starts[key] }))
    .filter((x) => x.at !== undefined && Number.isFinite(Number(x.at)))
    .sort((a, b) => Number(a.at) - Number(b.at));
  const lastStarted = started.length ? started[started.length - 1].key : null;
  const steps = [];

  {
    let state = 'pending';
    let tone = 'muted';
    let sub = '';
    let liveSince = null;
    if (queued) {
      state = 'live'; tone = 'accent'; liveSince = created || null;
    } else if (created) {
      state = 'done'; tone = 'ok';
      const end = startedAt || (started.length ? Number(started[0].at) : 0);
      if (end && end > created) sub = fmtDuration(end - created);
    }
    steps.push({ key: 'queued', label: 'Queued', short: 'queued', state, tone, sub, liveSince, end: '' });
  }

  const ci = ciEffective(t);
  const fixingCi = isFixingCi(t);
  const attempt = Number(t.ci_attempt || 0);
  const rawCi = t.ci ? String(t.ci) : 'none';
  const active = queued || running;
  const workflowSteps = Array.isArray(t.steps) ? t.steps.filter((st) => st && (st.name || st.key)) : [];
  if (workflowSteps.length) {
    workflowSteps.forEach((wf, i) => {
      const rawState = String(wf.state || 'pending');
      let state = 'pending';
      let tone = 'muted';
      let sub = '';
      let liveSince = null;
      if (rawState === 'live') {
        state = 'live'; tone = 'accent';
        liveSince = Number(wf.started_at || 0) || null;
      } else if (rawState === 'done') {
        state = 'done'; tone = 'ok';
        const st = Number(wf.started_at || 0);
        const en = Number(wf.ended_at || 0);
        if (st && en && en > st) sub = fmtDuration(en - st);
      } else if (rawState === 'failed') {
        state = 'failed'; tone = 'bad';
        const st = Number(wf.started_at || 0);
        const en = Number(wf.ended_at || 0);
        if (st && en && en > st) sub = fmtDuration(en - st);
      } else if (rawState === 'not_reported') {
        state = 'not_reported'; tone = 'muted';
      }
      const name = String(wf.name || wf.key || '');
      steps.push({ key: 'wf_' + String(wf.key || i), label: name, short: name.toLowerCase(), state, tone, sub, liveSince, end: '' });
    });
  } else {
    const labels = {
      planning: updating ? 'Merging main' : 'Planning',
      working: 'Coding',
      checking: 'Checking'
    };
    const needed = order.filter((key, idx) => {
      if (starts[key] !== undefined) return true;
      if (!active) return false;
      return !started.some((x) => order.indexOf(x.key) > idx);
    });
    const runSt = runStats(t).get(Number(t.run));
    needed.forEach((key) => {
      const start = starts[key];
      let state = 'pending';
      let tone = 'muted';
      let sub = '';
      let liveSince = null;
      if (start !== undefined) {
        const isLast = key === lastStarted;
        if (running && isLast && !fixingCi) {
          state = 'live'; tone = 'accent'; liveSince = start;
        } else {
          state = 'done'; tone = 'ok';
          const idx = order.indexOf(key);
          const later = started.filter((x) => order.indexOf(x.key) > idx && Number(x.at) >= start);
          let end = later.length ? Math.min(...later.map((x) => Number(x.at))) : (ended || 0);
          if (runSt && runSt.branchOnly && start >= runSt.start && end > runSt.sessionEnd) end = Math.max(start, runSt.sessionEnd || start);
          if (end && end > start) sub = fmtDuration(end - start);
        }
      }
      steps.push({ key, label: labels[key], short: key, state, tone, sub, liveSince, end: '' });
    });
  }

  const mergingQueue = isMergingQueue(t);
  const noPrEnding = status === 'question' || status === 'no_pr' || ((status === 'failed' || status === 'stopped') && !hasPr);
  const noCi = rawCi === 'no_ci' || t.ci_expected === false;
  const prDone = hasPr || status === 'pr_open' || status === 'waiting_ci' || status === 'merged' || status === 'closed' || mergingQueue || updating || fixingCi;
  const prConflict = status === 'pr_open' && hasMergeConflict(t);
  const prStep = prConflict
    ? { key: 'pr', label: 'Conflicts', short: 'conflicts', state: 'conflict', tone: 'warn', sub: '', liveSince: null, end: 'conflict' }
    : { key: 'pr', label: 'PR open', short: 'pr', state: prDone ? 'done' : 'pending', tone: prDone ? (t.unfinished ? 'warn' : 'ok') : 'muted', sub: '', title: (prDone && ended) ? ('PR open ' + fmtTime(ended)) : null, liveSince: null, end: prDone ? (t.unfinished ? 'warn' : 'ok') : '' };

  const buildCiStep = () => {
    if (noCi) {
      return { key: 'ci', label: 'No CI', short: 'no ci', state: 'off', tone: 'muted', sub: '', liveSince: null, end: '' };
    }
    if (noPrEnding) {
      return { key: 'ci', label: 'CI', short: 'ci', state: 'not_reached', tone: 'muted', sub: '', liveSince: null, end: '' };
    }
    let label = 'CI';
    let short = 'ci';
    let state = 'pending';
    let tone = 'muted';
    let liveSince = null;
    if (fixingCi) {
      label = 'Fixing CI';
      short = 'fixing CI';
      state = 'live'; tone = 'accent';
      liveSince = ciSince(t) || startedAt || null;
    } else if (status === 'waiting_ci' || ci.state === 'running') {
      label = 'Waiting on CI';
      short = 'waiting on CI';
      state = 'live'; tone = 'accent';
      liveSince = ciSince(t) || null;
    } else if (ci.state === 'passed') {
      label = 'CI passed';
      short = 'CI passed';
      state = 'done'; tone = 'ok';
    } else if (ci.state === 'failed') {
      label = 'CI failed';
      short = 'CI failed';
      state = 'failed'; tone = 'bad';
    }
    return { key: 'ci', label, short, state, tone, sub: '', liveSince, end: '' };
  };

  if (mergingQueue) {
    steps.push(prStep);
    const qOrder = ['waiting_ci', 'merging'];
    let qIdx = qOrder.indexOf(t.queue_step || 'waiting_ci');
    if (qIdx < 0) qIdx = 0;
    const qLabels = ['CI', 'Merged'];
    const qKeys = ['queue_ci', 'ending'];
    const queuedAt = Number(t.queued_at || t.updated_at || 0) || null;
    for (let i = 0; i < qOrder.length; i++) {
      let state = 'pending';
      let tone = 'muted';
      let liveSince = null;
      if (i < qIdx) { state = 'done'; tone = 'ok'; }
      else if (i === qIdx) {
        state = 'live'; tone = 'accent';
        liveSince = qOrder[i] === 'waiting_ci' ? (ciSince(t) || queuedAt) : queuedAt;
      }
      const endKind = (i === 1 && state === 'done') ? 'ok' : '';
      steps.push({ key: qKeys[i], label: qLabels[i], short: qLabels[i].toLowerCase(), state, tone, sub: '', liveSince, end: endKind });
    }
  } else {
    steps.push(prStep);
    steps.push(buildCiStep());
    if (noPrEnding) {
      let label = 'Result';
      let short = 'result';
      let state = 'done';
      let tone = 'muted';
      let endKind = '';
      if (status === 'question') { label = 'Asked you'; short = 'question'; tone = 'warn'; endKind = 'question'; }
      else if (status === 'no_pr') { label = 'No PR'; short = 'no pr'; tone = 'ok'; endKind = 'ok'; }
      else if (status === 'failed') { label = 'Failed'; short = 'failed'; state = 'failed'; tone = 'bad'; endKind = 'bad'; }
      else if (status === 'stopped') { label = 'Stopped'; short = 'stopped'; state = 'stopped'; tone = 'warn'; endKind = 'warn'; }
      const sub = ended ? fmtTime(ended) : '';
      steps.push({ key: 'ending', label, short, state, tone, sub, liveSince: null, end: endKind });
    } else {
      const closed = status === 'closed';
      const merged = status === 'merged';
      steps.push({
        key: 'ending',
        label: closed ? 'Closed' : 'Merged',
        short: closed ? 'closed' : 'merged',
        state: (closed || merged) ? 'done' : 'pending',
        tone: closed ? 'muted' : (merged ? 'ok' : 'muted'),
        sub: (closed || merged) && ended ? fmtTime(ended) : '',
        liveSince: null,
        end: closed ? 'closed' : (merged ? 'ok' : '')
      });
    }
  }

  const liveStep = steps.find((st) => st.state === 'live') || null;
  const stepsFailed = Array.isArray(t.steps) && t.steps.some((st) => st && String(st.state || '') === 'failed');
  const workDone = !mergingQueue && !noPrEnding && !updating && !fixingCi && !t.unfinished
    && (status === 'pr_open' || status === 'merged')
    && !hasMergeConflict(t) && !stepsFailed && ci.state !== 'failed'
    && (noCi || ci.state === 'passed');
  return { steps, liveStep, workDone };
}

function trackerTextWidth(el, text) {
  const labelEl = el.querySelector('.tracker-label');
  let ctx = trackerTextWidth._ctx;
  if (!ctx) {
    const canvas = document.createElement('canvas');
    ctx = canvas.getContext('2d');
    trackerTextWidth._ctx = ctx;
  }
  if (ctx) {
    let font = '500 12.5px monospace';
    if (labelEl) {
      const cs = getComputedStyle(labelEl);
      if (cs && cs.fontSize && cs.fontFamily) font = (cs.fontWeight || '500') + ' ' + cs.fontSize + ' ' + cs.fontFamily;
    }
    ctx.font = font;
    return ctx.measureText(String(text || '')).width;
  }
  return String(text || '').length * 7.5;
}

function layoutTracker(el) {
  if (!el || !el._info || !el.isConnected) return;
  const info = el._info;
  const n = info.steps.length;
  if (!n) return;
  const width = el.clientWidth || 700;
  const col = (width - 3 * (n - 1)) / n;
  let fits = true;
  for (const st of info.steps) {
    const time = st.state === 'live' && st.liveSince ? '59s' : (st.sub || '');
    const text = st.label + (time ? ' ' + time : '');
    if (trackerTextWidth(el, text) > Math.max(24, col - 2)) { fits = false; break; }
  }
  const phone = window.matchMedia('(max-width: 859px)').matches;
  el.classList.toggle('is-compact', phone || !fits);
}

function buildTracker(t) {
  const info = computeTracker(t);
  const prevMap = S.trackerPrevStates || (S.trackerPrevStates = {});
  const prev = prevMap[t.number] || {};
  const liveIdx = info.steps.findIndex((st) => st.state === 'live');
  const focusIdx = liveIdx >= 0 ? liveIdx : info.steps.length - 1;
  const list = h('ol', { class: 'tracker-steps', 'data-count': String(info.steps.length) });
  info.steps.forEach((st, idx) => {
    const prevState = prev[st.key];
    const timeText = st.state === 'live' && st.liveSince ? fmtDuration(Math.max(0, nowSec() - st.liveSince)) : (st.sub || '');
    const full = st.title || (st.label + (timeText ? ' ' + timeText : ''));
    const newlyLive = !!(prevState && prevState !== 'live' && st.state === 'live');
    const li = h('li', {
      class: 'tracker-step' + (idx === focusIdx ? ' is-focus-label' : '') + (newlyLive ? ' is-newly-live' : ''),
      'data-key': 'tracker-' + st.key, 'data-step': st.key, 'data-state': st.state, 'data-tone': st.tone,
      'data-end': st.end || null, 'aria-current': st.state === 'live' ? 'step' : null
    },
      h('span', { class: 'tracker-seg', 'aria-hidden': 'true' }),
      h('div', { class: 'tracker-label-line', title: full, 'aria-label': full },
        h('span', { class: 'tracker-label', text: st.label }),
        timeText ? h('span', { class: 'tracker-time', hidden: false, 'data-live-since': st.state === 'live' && st.liveSince ? String(st.liveSince) : null, text: timeText }) : h('span', { class: 'tracker-time', hidden: true })
      )
    );
    list.appendChild(li);
  });
  prevMap[t.number] = Object.fromEntries(info.steps.map((st) => [st.key, st.state]));
  const focusSt = info.steps[focusIdx];
  const timeText = focusSt ? (focusSt.state === 'live' && focusSt.liveSince ? fmtDuration(Math.max(0, nowSec() - focusSt.liveSince)) : (focusSt.sub || '')) : '';
  const full = focusSt ? (focusSt.title || (focusSt.label + (timeText ? ' ' + timeText : ''))) : '';
  const compactLine = h('div', { class: 'tracker-compact-line', title: focusSt ? full + ', ' + (focusIdx + 1) + ' of ' + info.steps.length : null, 'data-state': focusSt ? focusSt.state : null, 'data-end': focusSt && focusSt.end ? focusSt.end : null },
    h('span', { class: 'tracker-focus', title: full, 'aria-label': full },
      h('span', { class: 'tracker-focus-label', text: focusSt ? focusSt.label : '' }),
      timeText ? h('span', { class: 'tracker-focus-time', 'data-live-since': focusSt.state === 'live' && focusSt.liveSince ? String(focusSt.liveSince) : null, text: timeText }) : h('span', { class: 'tracker-focus-time', hidden: true })
    ),
    h('span', { class: 'tracker-count', text: focusSt ? (focusIdx + 1) + ' of ' + info.steps.length : '' })
  );
  const el = h('section', { class: 'tracker tracker-pizza' + (info.workDone ? ' is-work-done' : ''), 'data-tracker': '', 'data-key': 'tracker', 'aria-label': 'Progress' }, list, compactLine);
  el._info = info;
  layoutTracker(el);
  requestAnimationFrame(() => layoutTracker(el));
  return el;
}

function tickLive() {
  const now = nowSec();
  document.querySelectorAll('[data-live-since]').forEach((el) => {
    const since = Number(el.dataset.liveSince);
    const dur = fmtDuration(Math.max(0, now - since));
    if (el.dataset.liveClock) el.textContent = fmtClock(Math.max(0, now - since));
    else if (el.dataset.liveLabel) el.textContent = el.dataset.liveLabel + ' · ' + dur;
    else el.textContent = dur;
  });
}

/* ---------- derived data ---------- */

function counts(tickets) {
  const c = { needs: 0, merging: 0, ci: 0, working: 0, done: 0, running: 0, queued: 0, waiting: 0 };
  for (const t of tickets) {
    const g = displayGroup(t);
    if (c[g] !== undefined) c[g] += 1;
    if (t.status === 'running') c.running += 1;
    if (t.status === 'queued') c.queued += 1;
    if (isWaitingCi(t)) c.waiting += 1;
  }
  return c;
}

function findTicket(n) {
  if (!S.data || n === null || n === undefined) return null;
  return S.data.tickets.find((t) => t.number === Number(n)) || null;
}

function isClearedHidden(n) {
  return S.hiddenCleared.has(Number(n));
}

function hasStartedBy() {
  return !!(S.data && S.data.tickets.some((t) => !!t.started_by));
}

function mineActive() {
  return S.mineOnly && !!(S.data && S.data.me) && hasStartedBy();
}

function matchesMine(t) {
  return !mineActive() || String(t.started_by || '').toLowerCase() === S.data.me.toLowerCase();
}

function assigneeBadge(t) {
  const login = String(t.started_by || '');
  if (!login) return h('span', { class: 'row-badge', 'data-key': 'badge', hidden: true });
  let hash = 0;
  for (const ch of login.toLowerCase()) hash = (hash * 31 + ch.charCodeAt(0)) >>> 0;
  return h('span', { class: 'row-badge', 'data-key': 'badge', 'data-tone': String(hash % 8), title: login, 'aria-label': 'Started by ' + login, text: login.slice(0, 2).toUpperCase() });
}

function visibleTickets() {
  if (!S.data) return [];
  const all = S.data.tickets.filter((t) => !isClearedHidden(t.number));
  const mineAll = all.filter(matchesMine);
  let list = S.filter === 'all' ? mineAll : mineAll.filter((t) => displayGroup(t) === S.filter);
  const q = S.query.trim().toLowerCase().replace(/^#/, '');
  if (q) {
    list = list.filter((t) => String(t.number).includes(q) || String(t.title || '').toLowerCase().includes(q));
  }
  const out = [];
  for (const g of GROUPS) {
    for (const t of list) if (displayGroup(t) === g.key) out.push(t);
  }
  for (const t of list) if (!GROUPS.some((g) => g.key === displayGroup(t))) out.push(t);
  return out;
}

function pickDefault() {
  const all = S.data ? S.data.tickets.filter((t) => !isClearedHidden(t.number)) : [];
  const need = all.find((t) => displayGroup(t) === 'needs');
  return need ? need.number : (all[0] ? all[0].number : null);
}

function isMobile() {
  return window.matchMedia('(max-width: 859px)').matches;
}

function isViewer() { return S.data?.role === 'viewer'; }

function baseBranch() {
  const b = S.settings && typeof S.settings.base_branch === 'string' ? S.settings.base_branch.trim() : '';
  return b || S.data?.base_branch || 'main';
}

function setText(sel, text) {
  document.querySelectorAll(sel).forEach((el) => { if (el.textContent !== text) el.textContent = text; });
}

function updateChrome() {
  const d = S.data;
  if (!d) return;
  setText('[data-repo]', d.repo || '');
  const brand = document.querySelector('.brand');
  if (brand && d.repo && brand.getAttribute('title') !== d.repo) brand.setAttribute('title', d.repo);
  document.querySelectorAll('input[name="csrf"]').forEach((el) => { const v = d.csrf || ''; if (el.value !== v) el.value = v; });
  updateNav();
  const pill = document.querySelector('.pill');
  const cts = counts(d.tickets);
  const live = cts.running + cts.waiting + cts.merging;
  const disconnected = !!(S.stream && S.stream.disconnected);
  const pillText = d.paused ? 'Paused' : disconnected ? 'reconnecting' : d.sync_delayed ? 'Sync delayed' : live ? 'Live' : 'Idle';
  if (pill.textContent !== pillText) pill.textContent = pillText;
  const others = (d.online || []).filter(name => name !== d.me);
  const pillTitle = (d.paused ? 'New work waits until you resume' : pillText)
    + (others.length ? ' · Online: ' + others.join(', ') : '');
  if (pill.title !== pillTitle) pill.title = pillTitle;
  if (pill.getAttribute('aria-label') !== pillTitle) pill.setAttribute('aria-label', pillTitle);
  const pillCls = 'pill' + (d.paused ? ' hold' : disconnected || d.sync_delayed ? ' bad' : live ? ' live' : '');
  if (pill.className !== pillCls) pill.className = pillCls;
  document.querySelectorAll('[data-go="admin"], [data-action="pause"]').forEach(el => { el.hidden = d.role !== 'admin'; });
  const pause = document.querySelector('[data-action="pause"]');
  if (pause) {
    if (pause.disabled !== S.pausePending) pause.disabled = S.pausePending;
    const label = d.paused ? 'Resume' : 'Pause';
    if (pause.title !== label) pause.title = label;
    if (pause.getAttribute('aria-label') !== label) pause.setAttribute('aria-label', label);
    const state = d.paused ? 'resume' : 'pause';
    if (pause.dataset.state !== state) {
      pause.dataset.state = state;
      pause.replaceChildren(icon(d.paused ? 'play' : 'pause', 16));
    }
  }
  const lf = document.querySelector('.logout-form');
  if (lf && !lf.hidden) lf.hidden = true;
}

function updateNav() {
  const onInbox = S.route === 'inbox';
  document.querySelectorAll('[data-nav-filter]').forEach((btn) => {
    const on = onInbox && (S.filter === 'needs' ? 'all' : S.filter) === btn.dataset.navFilter;
    if (btn.classList.contains('is-on') !== on) btn.classList.toggle('is-on', on);
    if (on) { if (btn.getAttribute('aria-current') !== 'page') btn.setAttribute('aria-current', 'page'); }
    else if (btn.hasAttribute('aria-current')) btn.removeAttribute('aria-current');
  });
  document.querySelectorAll('[data-go="admin"]').forEach((a) => {
    const on = !onInbox;
    if (a.classList.contains('is-on') !== on) a.classList.toggle('is-on', on);
    if (on) { if (a.getAttribute('aria-current') !== 'page') a.setAttribute('aria-current', 'page'); }
    else if (a.hasAttribute('aria-current')) a.removeAttribute('aria-current');
  });
}

function updateDocTitle() {
  let title;
  if (S.route === 'admin') title = 'Admin · Teeny Tiny Factory';
  else {
    const t = S.selected !== null ? findTicket(S.selected) : null;
    if (S.detailOpen && t) title = '#' + t.number + ' ' + (t.title || '') + ' · Teeny Tiny Factory';
    else title = 'Decision inbox · Teeny Tiny Factory';
  }
  if (document.title !== title) document.title = title;
}

/* ---------- announcements ---------- */

function setSr(text) {
  const el = document.getElementById('sr-status');
  if (!el) return;
  el.textContent = '';
  window.setTimeout(() => { el.textContent = text; }, 40);
}

function setAlert(text) {
  const el = document.getElementById('sr-alert');
  if (el) el.textContent = text || '';
}

function showToast(message, kind = 'info') {
  const toast = document.getElementById('toast');
  if (!toast) return;
  const txt = toast.querySelector('.toast-text');
  if (txt) txt.textContent = message;
  toast.classList.toggle('error', kind === 'error');
  toast.hidden = false;
  if (kind === 'error') setAlert(message);
  window.clearTimeout(S.toastTimer);
  S.toastTimer = window.setTimeout(hideToast, kind === 'error' ? 8000 : 4000);
}

function hideToast() {
  const toast = document.getElementById('toast');
  if (toast) toast.hidden = true;
  window.clearTimeout(S.toastTimer);
}

/* ---------- API ---------- */

async function loadState(opts = {}) {
  const { force = false, initial = false } = opts;
  try {
    const headers = {};
    if (!force && S.etag) headers['If-None-Match'] = S.etag;
    const res = await fetch('/api/state', { headers, credentials: 'same-origin', cache: 'no-store' });
    if (res.status === 401) { location.href = '/login'; return false; }
    if (res.status === 304) {
      return true;
    }
    if (!res.ok) throw new Error('Server answered ' + res.status);
    const json = await res.json();
    const etag = res.headers.get('ETag');
    if (etag) S.etag = etag;
    const prev = S.data;
    const prevSel = prev && S.selected !== null ? prev.tickets.find((x) => x.number === S.selected) : null;
    S.data = json;
    reconcileMergeState();
    const nowSel = S.selected !== null ? findTicket(S.selected) : null;
    if (nowSel && nowSel.status === 'question' && nowSel.can_answer === true && (!prevSel || prevSel.status !== 'question')) {
      S.focusAnswerPending = nowSel.number;
    }
    if (typeof json.now === 'number') S.clockOffset = json.now - Date.now() / 1000;
    if (prev && !initial) announceChange(prev, json);
    updateChrome();
    if (S.route === 'inbox') {
      if (!initial) renderInbox({ preserve: true });
    } else if (S.route === 'admin' && !initial) {
      renderInbox({ preserve: true });
    }
    return true;
  } catch (err) {
    if (initial && S.route === 'inbox' && !S.data) renderLoadError();
    return false;
  }
}

async function postAction(url, params) {
  try {
    const body = params || new URLSearchParams();
    if (!params) body.set('csrf', (S.data && S.data.csrf) || '');
    const res = await fetch(url, {
      method: 'POST',
      body,
      credentials: 'same-origin',
      headers: { 'Accept': 'application/json' }
    });
    if (res.status === 401) { location.href = '/login'; return { ok: false, error: 'Your session ended. Sign in again.' }; }
    const json = await res.json().catch(() => null);
    if (!json || typeof json.ok !== 'boolean') return { ok: false, error: 'The server sent an unreadable answer.' };
    return json;
  } catch {
    return { ok: false, error: 'The server did not answer.' };
  }
}

function announceChange(prev, next) {
  if (S.route !== 'inbox') return;
  const prevMap = new Map(prev.tickets.map((t) => [t.number, t]));
  for (const t of next.tickets) {
    const p = prevMap.get(t.number);
    if (p && (p.status !== t.status || p.summary !== t.summary || p.run !== t.run || p.title !== t.title)) {
      setSr('Ticket #' + t.number + ' updated: ' + (STATUS_WORD[t.status] || t.status) + '. ' + (t.summary || ''));
      return;
    }
  }
  if (prev.tickets.length !== next.tickets.length) {
    setSr('Inbox updated. ' + next.tickets.length + ' tickets.');
    return;
  }
  const a = counts(prev.tickets);
  const b = counts(next.tickets);
  if (a.needs !== b.needs || a.merging !== b.merging || a.ci !== b.ci || a.working !== b.working || a.done !== b.done || prev.paused !== next.paused) {
    setSr('Inbox updated. ' + b.needs + ' need you, ' + b.merging + ' merging, ' + b.ci + ' waiting on CI, ' + b.working + ' working, ' + b.done + ' done.' + (next.paused ? ' New work is paused.' : ''));
  }
}

/* ---------- inbox rendering ---------- */

function openSearch() {
  S.searchOpen = true;
  renderInbox({ preserve: true });
  const inp = document.querySelector('[data-focus="list-search"]');
  if (inp) { inp.focus(); inp.select(); }
}

function buildNeedsHeading(rows) {
  const kids = [
    h('span', { class: 'grp-label', text: 'Needs you' }),
    h('span', { class: 'grp-count', text: String(rows.length) })
  ];
  if (hasStartedBy()) {
    const others = S.data.tickets.filter((t) => !isClearedHidden(t.number) && displayGroup(t) === 'needs' && !matchesMine(t)).length;
    if (mineActive() && others > 0) kids.push(h('span', { class: 'grp-others', text: others + ' from others' }));
    const sw = h('span', { class: 'mine-switch', role: 'group', 'aria-label': 'Filter' },
      h('button', { class: 'mine-btn' + (!S.mineOnly ? ' is-on' : ''), type: 'button', 'data-mine': 'all', 'aria-pressed': String(!S.mineOnly) }, h('span', { text: 'All' })),
      h('button', { class: 'mine-btn' + (S.mineOnly ? ' is-on' : ''), type: 'button', 'data-mine': 'mine', 'aria-pressed': String(S.mineOnly) }, h('span', { text: 'Mine' }))
    );
    kids.push(sw);
  }
  return h('div', { class: 'grp grp-needs' }, ...kids);
}

function changeCounts(t) {
  if (!t) return null;
  if (t.additions === null || t.additions === undefined || t.deletions === null || t.deletions === undefined) return null;
  const add = Number(t.additions);
  const del = Number(t.deletions);
  if (!Number.isFinite(add) || !Number.isFinite(del)) return null;
  return { add, del };
}

function rowCountsNode(t) {
  const c = changeCounts(t);
  if (!c) return h('span', { class: 'row-counts', 'data-key': 'counts', hidden: true });
  return h('span', { class: 'row-counts', 'data-key': 'counts', title: c.add + ' additions, ' + c.del + ' deletions' },
    h('span', { class: 'row-add', 'data-key': 'add', text: '+' + c.add }),
    h('span', { class: 'row-del', 'data-key': 'del', text: '−' + c.del })
  );
}
function headerCountsNode(t) {
  const c = changeCounts(t);
  if (!c) return null;
  return h('span', { class: 'det-meta-item det-meta-counts', title: c.add + ' additions, ' + c.del + ' deletions' },
    h('span', { class: 'row-add', text: '+' + c.add }),
    h('span', { class: 'row-del', text: '−' + c.del })
  );
}

function rowLiveState(t, group) {
  const branch = baseBranch();
  if (group === 'merging' || isMergingQueue(t)) {
    const pos = Math.max(1, Number(t.queue_position) || 1);
    return pos === 1 ? queueStepLabel(t) : ordinal(pos) + ' in line';
  }
  if (isFixingCi(t)) {
    const attempt = Number(t.ci_attempt || 0);
    return 'Fixing CI' + (attempt > 1 ? ' · try ' + attempt : '');
  }
  if (t.status === 'waiting_ci') return 'Waiting for CI';
  if (t.updating === true) return 'Updating with ' + branch;
  if (hasMergeConflict(t) && (t.status === 'pr_open' || t.status === 'waiting_ci')) return 'Conflicts';
  return null;
}

function rowLiveSince(t, group) {
  if (group === 'merging' || isMergingQueue(t)) {
    const pos = Math.max(1, Number(t.queue_position) || 1);
    if (pos !== 1) return 0;
    if (t.queue_step === 'waiting_ci') return ciSince(t) || Number(t.queued_at || 0) || 0;
    return Number(t.queued_at || t.updated_at || 0) || 0;
  }
  if (t.status === 'waiting_ci') return ciSince(t) || Number(t.updated_at || 0) || 0;
  if (isFixingCi(t)) return Number(t.ci_started_at || t.started_at || t.updated_at || 0) || 0;
  if (t.updating === true) return Number(t.queued_at || t.started_at || t.updated_at || 0) || 0;
  return 0;
}

function rowStatusFallback(t) {
  const map = { question: 'Question', failed: 'Failed', stopped: 'Stopped', no_pr: 'Declined', merged: 'Merged', closed: 'Closed', running: 'Working', queued: 'Queued', pr_open: 'PR open' };
  return map[t && t.status] || '';
}

function buildRowSubline(t, group) {
  const liveState = rowLiveState(t, group);
  const counts = changeCounts(t);
  const mergeFail = mergeQueueFailure(t);
  let left;
  if (mergeFail) {
    left = h('span', { class: 'row-notmerged', 'data-key': 'notmerged', title: mergeFail, text: 'Not merged' });
  } else if (liveState) {
    left = h('span', { class: 'row-live-state', 'data-key': 'live', title: liveState, text: liveState });
  } else if (counts && counts.add === 0 && counts.del === 0) {
    left = h('span', { class: 'row-nochanges', 'data-key': 'counts', text: 'No changes' });
  } else if (counts) {
    left = rowCountsNode(t);
  } else {
    const fb = rowStatusFallback(t);
    left = fb ? h('span', { class: 'row-live-state', 'data-key': 'state', title: fb, text: fb }) : h('span', { class: 'row-counts', 'data-key': 'counts', hidden: true });
  }
  const num = h('span', { class: 'row-num', 'data-key': 'num', text: '#' + t.number });
  const badge = assigneeBadge(t);
  const since = rowLiveSince(t, group);
  let age;
  if (since > 0) {
    age = h('span', { class: 'row-age', 'data-key': 'age', 'data-live-since': String(since), 'data-live-clock': '1', title: fmtFull(t.updated_at), text: fmtClock(Math.max(0, nowSec() - since)) });
  } else {
    age = h('span', { class: 'row-age', 'data-key': 'age', text: fmtAge(t.updated_at), title: fmtFull(t.updated_at), 'data-age-at': String(t.updated_at) });
  }
  return h('span', { class: 'row-subline', 'data-key': 'subline' },
    left,
    h('span', { class: 'row-right', 'data-key': 'right' }, num, badge, age)
  );
}

function buildRow(t) {
  const titleText = t.title || '(untitled)';
  const selected = S.selected === t.number;
  const group = displayGroup(t);
  const prevSection = S.rowSections.get(t.number);
  const gliding = !!(prevSection && prevSection !== group);
  S.rowSections.set(t.number, group);
  if (group === 'merging') {
    const pos = Math.max(1, Number(t.queue_position) || 1);
    const front = pos === 1;
    const link = h('a', {
      class: 'row-link merge-row-link',
      href: '/t/' + t.number,
      'data-focus': 'row-' + t.number,
      'aria-current': selected ? 'true' : null,
      title: titleText + ' · ' + ordinal(pos) + ' in line'
    },
      h('span', { class: 'row-ico merge-row-ico', 'data-key': 'ico' },
        icon('merged', 16),
        front ? h('span', { class: 'queue-ring', 'aria-hidden': 'true' }) : null
      ),
      h('span', { class: 'row-main', 'data-key': 'main' },
        h('span', { class: 'row-t', 'data-key': 'title', text: titleText, title: titleText }),
        buildRowSubline(t, group)
      )
    );
    return h('div', {
      class: 'row' + (selected ? ' is-selected' : '') + (gliding ? ' is-gliding' : '') + (S.mergeMoment && S.mergeMoment.ticket === t.number ? ' is-merged' : ''),
      'data-ticket': String(t.number),
      'data-key': 'row-' + t.number,
      'data-group': 'merging'
    }, link);
  }
  const link = h('a', {
    class: 'row-link',
    href: '/t/' + t.number,
    'data-focus': 'row-' + t.number,
    'aria-current': selected ? 'true' : null,
    title: titleText
  },
    h('span', { class: 'row-ico', 'data-key': 'ico' }, statusIcon(t, true, 'row:' + t.number)),
    h('span', { class: 'row-main', 'data-key': 'main' },
      h('span', { class: 'row-t', 'data-key': 'title', text: titleText, title: titleText }),
      buildRowSubline(t, group)
    )
  );
  const err = S.rowErrors.get(t.number);
  const kids = [link];
  if (err) kids.push(h('div', { class: 'row-error', role: 'alert', text: 'Not cleared: ' + err }));
  return h('div', {
    class: 'row' + (group === 'needs' ? ' needs' : '') + (selected ? ' is-selected' : '') + (gliding ? ' is-gliding' : '') + (S.mergeMoment && S.mergeMoment.ticket === t.number ? ' is-merged' : '') + (err ? ' has-error' : ''),
    'data-ticket': String(t.number),
    'data-key': 'row-' + t.number,
    'data-group': group
  }, ...kids);
}

function buildEmptyList() {
  if (!S.data.tickets.length || (!visibleTickets().length && !S.query.trim() && (S.filter === 'all' || S.filter === 'needs'))) {
    return h('div', { class: 'empty' },
      h('span', { class: 'empty-k', text: 'Inbox' }),
      h('p', { text: 'All clear. Nothing needs you right now.' })
    );
  }
  if (S.query.trim()) {
    return h('div', { class: 'empty' },
      h('span', { class: 'empty-k', text: 'No matches' }),
      h('p', { text: 'No tickets match "' + S.query.trim() + '". Try a number or part of a title.' })
    );
  }
  return h('div', { class: 'empty' },
    h('span', { class: 'empty-k', text: 'No tickets here' }),
    h('p', { text: 'Nothing in this view right now. Choose Inbox to see every ticket.' })
  );
}

function buildEmptyDetail() {
  if (!S.data.tickets.length || (!visibleTickets().length && !S.query.trim())) {
    return h('div', { class: 'detail-empty' },
      h('h2', { text: 'All clear.' }),
      h('p', { text: 'Nothing needs you right now. New work will show up here when it needs a decision.' })
    );
  }
  return h('div', { class: 'detail-empty' },
    h('span', { class: 'empty-k', text: 'Detail' }),
    h('h2', { text: 'No ticket selected.' }),
    h('p', { text: 'Pick a ticket from the list to see what happened.' })
  );
}

function actionLabel(long, short) {
  return h('span', { class: 'action-label' },
    h('span', { class: 'al-long', text: long }),
    h('span', { class: 'al-short', text: short || long })
  );
}

function mergeShaReady(t) {
  return !!(t && typeof t.head_sha === 'string' && t.head_sha.trim());
}

function buildChecksLine(t, compact) {
  const items = [];
  const check = t.check && typeof t.check === 'object' ? t.check : null;
  if (check && check.command && !check.pending) {
    const passed = check.passed !== false;
    const label = "Agent's check " + (passed ? 'passed' : 'failed');
    items.push(h('span', { class: 'checks-item check-agent' + (passed ? ' ok' : ' bad'), title: label + ': ' + check.command },
      icon(passed ? 'check' : 'failed', 12),
      h('span', { text: compact ? label : label + ': ' + check.command })
    ));
  }
  const ci = ciEffective(t);
  if (t.status === 'pr_open' || t.status === 'waiting_ci' || ci.state !== 'none' || t.ci_note || t.ci_url) {
    let label = (ci.state === 'running' || ci.state === 'passed' || ci.state === 'failed')
      ? ci.label
      : (t.ci_note || ci.label || ('CI ' + ci.raw));
    let mark = null;
    if (ci.state === 'running' || ci.state === 'passed' || ci.state === 'failed') mark = buildCiMark(ci.state);
    if (ci.state === 'not_run') {
      label = t.ci_needs_ok === true ? 'CI needs your OK' : 'CI runs when you merge';
      mark = null;
    }
    const timeSince = ci.state === 'running' ? ciSince(t) : 0;
    const kids = [];
    kids.push(h('span', { text: label }));
    if (timeSince > 0) kids.push(h('span', { class: 'ci-time', 'data-live-since': String(timeSince), text: fmtDuration(Math.max(0, nowSec() - timeSince)) }));
    const url = safeUrl(t.ci_url);
    const textNode = url
      ? h('a', { class: 'text-link', href: url, target: '_blank', rel: 'noopener noreferrer' }, ...kids, icon('external', 12))
      : h('span', { class: 'ci-text' }, ...kids);
    const itemKids = [mark, textNode];
    if (!isViewer() && !compact && t.ci_needs_ok === true) {
      const pending = S.pending.has(t.number);
      itemKids.push(h('button', {
        class: 'btn sm quiet tests-run-ci', type: 'button', 'data-action': 'run-ci', 'data-ticket': String(t.number),
        'data-focus': 'run-ci-' + t.number, disabled: pending, title: 'Allow CI to run'
      }, h('span', { text: pending ? 'Allowing…' : 'Run CI' })));
    }
    items.push(h('span', { class: 'checks-item check-ci', 'data-ci': ci.raw }, ...itemKids));
  }
  if (!items.length) return null;
  return h('p', { class: 'checks-line ci-note', 'aria-label': 'Checks' }, ...items);
}

function cancelMergeConfirm(render) {
  if (!S.mergeConfirm) return;
  if (S.mergeTimer) { clearTimeout(S.mergeTimer); S.mergeTimer = null; }
  S.mergeConfirm = null;
  if (render && S.route === 'inbox') renderInbox({ preserve: true });
}

function reconcileMergeState() {
  if (!S.mergeConfirm) return false;
  const c = S.mergeConfirm;
  const t = findTicket(c.ticket);
  const shaChanged = !!(t && t.status === 'pr_open' && mergeShaReady(t) && t.head_sha !== c.sha);
  if (!t || !isMergeStatus(t) || !mergeShaReady(t) || shaChanged || t.updating === true) {
    cancelMergeConfirm(false);
    if (shaChanged) {
      if (t.head_by === 'factory') {
        S.mergeErrors.set(t.number, 'Just updated with ' + baseBranch() + '. Merge again.');
      } else {
        S.mergeErrors.set(t.number, 'The branch changed. Review it again.');
      }
    }
    return true;
  }
  return false;
}

function armMerge(t) {
  if (!mergeCanArm(t)) return;
  S.mergeErrors.delete(t.number);
  if (S.mergeTimer) clearTimeout(S.mergeTimer);
  S.mergeConfirm = { ticket: t.number, sha: t.head_sha, conflict: hasMergeConflict(t), at: Date.now() };
  S.mergeFadeFor = t.number;
  S.mergeTimer = setTimeout(() => {
    if (S.mergeConfirm && S.mergeConfirm.ticket === t.number) {
      S.mergeConfirm = null;
      S.mergeTimer = null;
      if (S.route === 'inbox' && S.data) renderInbox({ preserve: true });
    }
  }, 5000);
  renderInbox({ preserve: true });
}

async function confirmMerge(t) {
  if (!t || !S.mergeConfirm || S.mergeConfirm.ticket !== t.number) return;
  if (Date.now() - S.mergeConfirm.at < 400) return;
  if (!mergeShaReady(t) || t.head_sha !== S.mergeConfirm.sha || hasMergeConflict(t) !== S.mergeConfirm.conflict) {
    cancelMergeConfirm(false);
    S.mergeErrors.set(t.number, 'The branch changed. Review it again.');
    if (S.route === 'inbox' || S.route === 'admin') renderInbox({ preserve: true });
    return;
  }
  const sha = S.mergeConfirm.sha;
  const wasConflict = hasMergeConflict(t);
  cancelMergeConfirm(false);
  S.mergePending.add(t.number);
  S.mergeErrors.delete(t.number);
  S.mergeFadeFor = t.number;
  renderInbox({ preserve: true });
  const params = new URLSearchParams();
  params.set('csrf', (S.data && S.data.csrf) || '');
  params.set('sha', sha);
  const res = await postAction((wasConflict ? '/api/fix-conflict?t=' : '/api/merge?t=') + t.number, params);
  S.mergePending.delete(t.number);
  if (res && res.ok) {
    if (t && res.merged_by) t.merged_by = res.merged_by;
    if (res.ticket && t) Object.assign(t, res.ticket);
    const queued = !!(res && (res.queued === true || res.status === 'merging' || res.queue_position !== undefined || res.queue_step || (res.ticket && (res.ticket.status === 'merging' || res.ticket.group === 'merging'))));
    if (queued) {
      if (res.ticket && t) Object.assign(t, res.ticket);
      else if (t) {
        t.status = 'merging';
        t.group = 'merging';
        if (res.queue_position !== undefined) t.queue_position = res.queue_position;
        if (res.queue_step) t.queue_step = res.queue_step;
        if (res.queued_at) t.queued_at = res.queued_at;
        if (!t.queue_position) t.queue_position = 1;
      }
      S.mergeMoment = null;
      S.mergeNextTicket = null;
      if (S.route === 'inbox' || S.route === 'admin') renderInbox({ preserve: true });
      setSr('Merge queued for #' + t.number + '.');
    } else if (wasConflict) {
      if (S.route === 'inbox' || S.route === 'admin') renderInbox({ preserve: true });
      setSr('Fixing conflict for #' + t.number + '.');
      loadState({ force: true });
    } else {
      S.mergeMoment = { ticket: t.number };
      if (S.route === 'inbox' || S.route === 'admin') renderInbox({ preserve: true });
      const wait = reducedMotion() ? 0 : 600;
      window.setTimeout(() => finalizeMerge(t.number), wait);
    }
  } else {
    S.mergeErrors.set(t.number, (res && res.error) || 'The server did not answer.');
    if (S.route === 'inbox' || S.route === 'admin') renderInbox({ preserve: true });
  }
}

async function cancelMergeQueue(n) {
  const t = findTicket(n);
  if (!t || S.mergeCancelPending.has(n)) return;
  S.mergeCancelPending.add(n);
  S.mergeErrors.delete(n);
  if (S.route === 'inbox' || S.route === 'admin') renderInbox({ preserve: true });
  const params = new URLSearchParams();
  params.set('csrf', (S.data && S.data.csrf) || '');
  params.set('sha', mergeShaReady(t) ? t.head_sha : '');
  const res = await postAction('/api/merge/cancel?t=' + n, params);
  S.mergeCancelPending.delete(n);
  if (res && res.ok) {
    setSr('Merge cancelled for #' + n + '.');
    if (S.route === 'inbox' || S.route === 'admin') renderInbox({ preserve: true });
    loadState({ force: true });
  } else {
    S.mergeErrors.set(n, (res && res.error) || 'The server did not answer.');
    if (S.route === 'inbox' || S.route === 'admin') renderInbox({ preserve: true });
    showToast('Could not cancel merge for #' + n + '. ' + ((res && res.error) || 'The server did not answer.'), 'error');
  }
}

function selectTicket(n, opts = {}) {
  const num = (n === null || n === undefined) ? null : Number(n);
  S.selected = num;
  if (num !== null) S.missingTicket = null;
  if (opts.detailOpen !== undefined) S.detailOpen = !!opts.detailOpen;
  if (S.route === 'inbox' && S.detailOpen) {
    const path = num !== null ? '/t/' + num : '/';
    if (location.pathname !== path) {
      if (opts.push) { history.pushState({ fromInbox: true }, '', path); S.canGoBack = true; }
      else history.replaceState(history.state, '', path);
    }
  }
}

function finalizeMerge(n) {
  S.mergeMoment = null;
  const t = findTicket(n);
  if (!t) {
    if (S.route === 'inbox' || S.route === 'admin') renderInbox({ preserve: true });
    return;
  }
  if (isMergingQueue(t)) {
    S.mergeNextTicket = null;
    if (S.route === 'inbox' || S.route === 'admin') renderInbox({ preserve: true });
    return;
  }
  S.mergeNextTicket = null;
  const now = Math.floor(nowSec());
  t.status = 'merged';
  t.group = 'done';
  t.can_merge = false;
  t.can_dismiss = false;
  t.can_retry = false;
  t.can_stop = false;
  t.updated_at = now;
  if (!Array.isArray(t.timeline)) t.timeline = [];
  t.timeline = t.timeline.concat([{ at: now, text: 'Merged by you' }]);
  if (S.route === 'inbox' || S.route === 'admin') renderInbox({ preserve: true });
  setSr('Merged #' + n + '.');
}

function buildOutcome(t, showActions) {
  if (t.status === 'question' && (t.question || t.recommendation)) {
    const box = h('section', { class: 'outcome question', 'aria-label': 'Question' },
      h('div', { class: 'outcome-label warn', text: 'Question' })
    );
    if (t.question) box.appendChild(mdEl('div', 'q-text md', t.question, true));
    if (t.recommendation) {
      box.appendChild(h('div', { class: 'sub-block' },
        h('div', { class: 'outcome-label', text: 'Recommendation' }),
        mdEl('div', 'md', t.recommendation, true)
      ));
    }
    if (showActions) {
      const thread = safeUrl(t.thread_url);
      const ticket = safeUrl(t.ticket_url);
      const actions = h('div', { class: 'outcome-actions' });
      if (thread) {
        actions.appendChild(h('a', {
          class: 'btn primary', href: thread, target: '_blank', rel: 'noopener noreferrer', 'data-focus': 'answer-link'
        }, h('span', { text: 'Answer in ' + (placeName(thread) || 'the thread') }), icon('arrowRight')));
      }
      if (ticket) {
        actions.appendChild(h('a', {
          class: 'btn' + (thread ? '' : ' primary'), href: ticket, target: '_blank', rel: 'noopener noreferrer', 'data-focus': 'answer-github'
        }, h('span', { text: 'Answer on ' + (placeName(ticket) || 'the ticket') }), icon('arrowRight')));
      }
      if (!thread && !ticket) {
        actions.appendChild(h('span', { class: 'outcome-hint', text: 'Reply in the thread to continue.' }));
      }
      box.appendChild(actions);
    }
    return box;
  }
  if (t.status === 'failed') {
    return h('section', { class: 'outcome failure', 'aria-label': 'Failure' },
      h('div', { class: 'outcome-label bad', text: 'What failed' }),
      mdEl('div', 'md', stripStaleConflictSentence(t.failure || t.summary) || 'The run stopped before it produced a usable result.', true)
    );
  }
  if (t.status === 'stopped' && t.failure) {
    const failure = stripStaleConflictSentence(t.failure);
    if (!failure || sameText(failure, t.summary)) return null;
    return h('section', { class: 'outcome stopped', 'aria-label': 'Stopped' },
      h('div', { class: 'outcome-label warn', text: 'Stopped' }),
      mdEl('div', 'md', failure, true)
    );
  }
  if (t.unfinished && t.status === 'pr_open') {
    return h('section', { class: 'outcome unfinished', 'aria-label': 'Unfinished pull request' },
      h('div', { class: 'outcome-label warn', text: 'Unfinished pull request' }),
      mdEl('div', 'md', (t.failure ? t.failure + ' ' : '') + 'PR' + (t.pr_number ? ' #' + t.pr_number : '') + ' is open with the gaps listed below. Read them before merging.', true)
    );
  }
  if (t.status === 'no_pr') {
    return h('section', { class: 'outcome nopr', 'aria-label': 'Why no code changed' },
      h('div', { class: 'outcome-label info', text: 'Why no code changed' }),
      mdEl('div', 'md', t.evidence || t.summary || 'No pull request was needed for this ticket.', true)
    );
  }
  return null;
}

function buildChecks(t) {
  const tested = Array.isArray(t.tested) ? t.tested : [];
  const untested = Array.isArray(t.untested) ? t.untested : [];
  const detail = buildChecksLine(t);
  if (!tested.length && !untested.length && !detail) return null;
  const wrap = h('div', { class: 'checks' });
  if (tested.length) {
    const ul = h('ul', { class: 'check-list tested' });
    for (const item of tested) { const sp = h('span'); sp.appendChild(mdInline(item)); ul.appendChild(h('li', null, icon('check'), sp)); }
    wrap.appendChild(h('div', { class: 'check-col' },
      h('h3', { class: 'sec-label ok' }, h('span', { text: 'Tested' }), h('span', { class: 'count', text: String(tested.length) })),
      ul
    ));
  }
  if (untested.length) {
    const ul = h('ul', { class: 'check-list untested' });
    for (const item of untested) { const sp = h('span'); sp.appendChild(mdInline(item)); ul.appendChild(h('li', null, icon('dash'), sp)); }
    wrap.appendChild(h('div', { class: 'check-col' },
      h('h3', { class: 'sec-label warn' }, h('span', { text: 'Not tested' }), h('span', { class: 'count', text: String(untested.length) })),
      ul
    ));
  }
  return h('section', { class: 'sec', 'aria-label': 'Tests' }, detail, wrap);
}

function buildDecisions(t) {
  const items = Array.isArray(t.decisions) ? t.decisions : [];
  if (!items.length) return null;
  const ul = h('ul', { class: 'decisions' });
  for (const item of items) { const sp = h('span'); sp.appendChild(mdInline(item)); ul.appendChild(h('li', null, sp)); }
  return h('section', { class: 'sec', 'aria-label': 'Decisions made' }, ul);
}

function visibleTimelineItems(t) {
  if (!Array.isArray(t.timeline)) return [];
  return t.timeline
    .map((ev, i) => ({ ...ev, _i: i, text: stripStaleConflictSentence(ev.text || '') }))
    .filter((ev) => ev.text)
    .sort((a, b) => (Number(b.at || 0) - Number(a.at || 0)) || (b._i - a._i));
}

function mergeQueueFailure(t) {
  if (!t || t.status !== 'pr_open') return '';
  const items = visibleTimelineItems(t);
  const newest = items[0];
  if (!newest) return '';
  const text = String(newest.text || '');
  if (!text.startsWith('Merge queue: ')) return '';
  return text.slice('Merge queue: '.length).trim();
}
function mergeFailureWords(raw) {
  const reason = String(raw || '');
  if (/fatal:|MERGE_HEAD/i.test(reason)) {
    return { text: "the factory couldn't update this branch with main. Click Merge PR to try again.", raw: reason };
  }
  if (/The branch changed since you looked/i.test(reason)) {
    return { text: 'this PR changed after you clicked. Look again, then click Merge PR.', raw: reason };
  }
  return { text: reason, raw: reason };
}

function buildTimeline(t) {
  const items = visibleTimelineItems(t);
  if (!items.length) return null;
  const ol = h('ol', { class: 'timeline' });
  for (const ev of items) {
    ol.appendChild(h('li', { 'data-timeline-key': String(ev.at || 0) + '|' + ev.text },
      h('time', { datetime: ev.at ? new Date(ev.at * 1000).toISOString() : null, title: fmtFull(ev.at), text: fmtTime(ev.at) }),
      h('span', { class: 'tl-mark', 'aria-hidden': 'true' }),
      (() => { const sp = h('span', { class: 'tl-text' }); sp.appendChild(mdInline(ev.text)); return sp; })()
    ));
  }
  return h('section', { class: 'sec', 'aria-label': 'History' }, ol);
}

function planText(t) {
  let raw = t.plan;
  if (Array.isArray(raw)) raw = raw.join('\n');
  raw = String(raw || '');
  if (!raw.trim()) return '';
  return raw.replace(/^\s*#\s+Plan\s*\n/i, '');
}

function buildMetaLine(t) {
  const items = [];
  const ticketUrl = safeUrl(t.ticket_url);
  if (ticketUrl) {
    items.push(h('a', {
      class: 'det-meta-item det-meta-link', href: ticketUrl, target: '_blank', rel: 'noopener noreferrer',
      title: 'Open ticket #' + t.number + ' on GitHub'
    }, icon('ticket', 12), h('span', { text: '#' + t.number })));
  } else {
    items.push(h('span', { class: 'det-meta-item', title: 'Ticket #' + t.number },
      icon('ticket', 12), h('span', { text: '#' + t.number })));
  }
  const prUrl = safeUrl(t.pr_url);
  if (prUrl) {
    const prText = t.pr_number ? '#' + t.pr_number : 'PR';
    items.push(h('a', {
      class: 'det-meta-item det-meta-link', href: prUrl, target: '_blank', rel: 'noopener noreferrer',
      title: 'Open PR' + (t.pr_number ? ' #' + t.pr_number : '') + ' on GitHub'
    }, icon('prOpen', 12), h('span', { text: prText })));
    const counts = headerCountsNode(t);
    if (counts) items.push(counts);
  }
  const models = Array.isArray(t.models) ? t.models : [];
  if (t.cost_usd !== null && t.cost_usd !== undefined) {
    const modelTip = models.length
      ? (models.length === 1 ? 'Model: ' : 'Models: ') + models.join(', ')
      : 'Model: none recorded';
    items.push(h('span', { class: 'det-meta-item det-meta-cost', title: modelTip },
      icon('cost', 12), h('span', { text: fmtCost(t.cost_usd) })));
  }
  return h('div', { class: 'det-meta', 'aria-label': 'Ticket summary' }, ...items);
}

function getDraft(n) {
  try { return localStorage.getItem('ttf.draft.' + n) || ''; } catch { return ''; }
}
function setDraft(n, text) {
  try {
    if (text) localStorage.setItem('ttf.draft.' + n, text);
    else localStorage.removeItem('ttf.draft.' + n);
  } catch {}
}
function answerPlaceholder(t) {
  const n = t && t.number !== undefined ? '#' + t.number : 'this ticket';
  if (t.status === 'question') return 'Answer ' + n;
  if (t.status === 'pr_open') return 'Ask for a change on ' + n;
  if (t.status === 'running' || t.status === 'queued' || t.status === 'waiting_ci') return 'Add something for ' + n + ' when this finishes';
  if (t.status === 'failed' || t.status === 'stopped' || t.status === 'no_pr') return 'Add a note on ' + n + ' and try again';
  return 'Add something for ' + n;
}
function autosizeAnswer(el) {
  if (!el) return;
  el.style.height = 'auto';
  const lh = parseFloat(getComputedStyle(el).lineHeight) || 21;
  const max = lh * 8 + 4;
  el.style.height = Math.min(el.scrollHeight, max) + 'px';
  el.style.overflowY = el.scrollHeight > max ? 'auto' : 'hidden';
}

function buildThreadMessage(m) {
  const who = m.who === 'person' ? 'person' : m.who === 'agent' ? 'agent' : 'ticket';
  const text = who === 'agent' ? stripStaleConflictSentence(m.text || '') : (m.text || '');
  if (who === 'agent' && !text) return null;
  const meta = h('div', { class: 'msg-meta' });
  const me = S.data?.comment_author;
  const whoText = who === 'person' ? ((!m.name || m.name === me) ? 'You' : m.name.replace(/^local:/, '')) : (m.name || (who === 'agent' ? 'Agent' : 'Ticket'));
  meta.appendChild(h('span', { class: 'msg-who', text: whoText }));
  if (m.at) meta.appendChild(h('span', { class: 'msg-at', text: fmtTime(m.at), title: fmtFull(m.at) }));
  if (Number(m.run) > 1) meta.appendChild(h('span', { class: 'msg-run', text: 'run ' + m.run }));
  if (m.pending) meta.appendChild(h('span', { class: 'msg-sending', text: 'Sending' }));
  return h('div', { class: 'thread-msg is-' + who + (m.pending ? ' is-sending' : '') }, meta, mdEl('div', 'msg-text md', text, who !== 'ticket'));
}

function runMax(t) {
  let maxRun = Number(t.run) || 0;
  for (const m of (Array.isArray(t.messages) ? t.messages : [])) {
    const r = Number(m.run) || 0;
    if (r > maxRun) maxRun = r;
  }
  for (const ev of visibleTimelineItems(t)) {
    const mm = String(ev.text || '').match(/^Run (\d+) started\.?$/);
    if (mm && Number(mm[1]) > maxRun) maxRun = Number(mm[1]);
  }
  return maxRun;
}
function runKnownStarts(t, maxRun) {
  const ks = new Array(maxRun + 1).fill(0);
  for (const ev of visibleTimelineItems(t)) {
    const mm = String(ev.text || '').match(/^Run (\d+) started\.?$/);
    if (mm) {
      const n = Number(mm[1]);
      if (n >= 1 && n <= maxRun && !ks[n]) ks[n] = Number(ev.at) || 0;
    }
  }
  for (const m of (Array.isArray(t.messages) ? t.messages : [])) {
    const n = Number(m.run) || 0;
    if (m.who === 'person' && n >= 1 && n <= maxRun && !ks[n]) ks[n] = Number(m.at) || 0;
  }
  const cur = Number(t.run) || 0;
  if (cur >= 1 && cur <= maxRun && !ks[cur]) ks[cur] = Number(t.started_at || 0);
  return ks;
}
function outputSessions(t, untaggedOnly) {
  const out = S.output;
  if (!out || out.ticket !== t.number || !Array.isArray(out.lines)) return [];
  const lines = out.lines
    .filter((l) => l && l.kind !== 'raw' && Number(l.at) && (!untaggedOnly || !(Number(l.run) > 0)))
    .slice()
    .sort((a, b) => (Number(a.at) - Number(b.at)) || ((Number(a.seq) || 0) - (Number(b.seq) || 0)));
  const events = visibleTimelineItems(t).slice().sort((a, b) => a.at - b.at);
  const sessions = [];
  let cur = null;
  for (const l of lines) {
    const at = Number(l.at);
    if (!cur) {
      cur = { start: at, end: at, steps: 1 };
      sessions.push(cur);
      continue;
    }
    const crossed = at - cur.end > 30 && events.some((ev) => ev.at >= cur.end && ev.at <= at);
    if (crossed) {
      cur = { start: at, end: at, steps: 1 };
      sessions.push(cur);
    } else {
      cur.end = at;
      cur.steps += 1;
    }
  }
  return sessions;
}
function runStats(t) {
  const stats = new Map();
  const maxRun = runMax(t);
  if (maxRun < 1) return stats;
  const out = S.output;
  const taggedByRun = new Map();
  if (out && out.ticket === t.number && Array.isArray(out.lines)) {
    for (const l of out.lines) {
      if (!l || l.kind === 'raw') continue;
      const r = Number(l.run) || 0;
      if (r <= 0) continue;
      const at = Number(l.at) || 0;
      const cur = taggedByRun.get(r) || { start: at, end: at, steps: 0 };
      cur.steps += 1;
      if (at && (!cur.start || at < cur.start)) cur.start = at;
      if (at > cur.end) cur.end = at;
      taggedByRun.set(r, cur);
    }
  }
  let sessions = outputSessions(t, true);
  const byRun = new Map();
  if (sessions.length === maxRun) {
    sessions.forEach((s, i) => byRun.set(i + 1, s));
  } else if (sessions.length > maxRun) {
    const arr = sessions.slice();
    while (arr.length > maxRun) {
      let bi = 1;
      let bg = Infinity;
      for (let i = 1; i < arr.length; i++) {
        const g = arr[i].start - arr[i - 1].end;
        if (g < bg) { bg = g; bi = i; }
      }
      const merged = { start: arr[bi - 1].start, end: Math.max(arr[bi - 1].end, arr[bi].end), steps: arr[bi - 1].steps + arr[bi].steps };
      arr.splice(bi - 1, 2, merged);
    }
    arr.forEach((s, i) => byRun.set(i + 1, s));
  } else if (sessions.length) {
    const ks = runKnownStarts(t, maxRun);
    let si = 0;
    for (let r = 1; r <= maxRun && si < sessions.length; r++) {
      const nextStart = r < maxRun ? ks[r + 1] : 0;
      if (ks[r] && sessions[si].start >= ks[r] - 2 && (!nextStart || sessions[si].start < nextStart)) {
        byRun.set(r, sessions[si++]);
      }
    }
    for (let r = 1; r <= maxRun && si < sessions.length; r++) {
      if (!byRun.has(r)) byRun.set(r, sessions[si++]);
    }
  }
  const ks = runKnownStarts(t, maxRun);
  const knownEnd = new Array(maxRun + 1).fill(0);
  for (const m of (Array.isArray(t.messages) ? t.messages : [])) {
    const n = Number(m.run) || 0;
    if (m.who === 'agent' && n >= 1 && n <= maxRun && Number(m.at)) knownEnd[n] = Math.max(knownEnd[n], Number(m.at));
  }
  const events = visibleTimelineItems(t).slice().sort((a, b) => a.at - b.at);
  const completionRe = /^(Run failed|Agent replied|Agent finished|Pull request|Fixed a conflict|Update failed|Question asked|Updated with main)/;
  for (let r = 1; r <= maxRun; r++) {
    const s = byRun.get(r);
    const tagged = taggedByRun.get(r);
    let sStart = tagged ? tagged.start : (s ? s.start : 0);
    let sEnd = tagged ? tagged.end : (s ? s.end : 0);
    let sSteps = tagged ? tagged.steps : 0;
    if (s) {
      sSteps += s.steps;
      if (s.start && (!sStart || s.start < sStart)) sStart = s.start;
      if (s.end > sEnd) sEnd = s.end;
    }
    let start = sStart;
    if (ks[r] && (!start || ks[r] < start)) start = ks[r];
    let end = sEnd;
    if (end) {
      const near = events.find((ev) => ev.at >= end && ev.at <= end + 10 && completionRe.test(String(ev.text || '')));
      if (near) end = Math.max(end, Number(near.at) || 0);
    }
    if (knownEnd[r] > end) end = knownEnd[r];
    const cur = Number(t.run) || 0;
    if (r === cur) {
      const ce = Number(t.ended_at || 0) || nowSec();
      if (ce > end) end = ce;
    }
    if (!start && end) start = end;
    if (end < start) end = start;
    const runEvents = events.filter((ev) => ev.at >= start && ev.at <= end);
    const branchOnly = runEvents.length > 0 && runEvents.every((ev) => /^(Updated with |Restored )/i.test(String(ev.text || '')));
    stats.set(r, { start, end, steps: sSteps, sessionEnd: sEnd || start, branchOnly });
  }
  return stats;
}
function runOutputLines(t, run) {
  const out = S.output;
  const r = Number(run) || 0;
  if (!out || out.ticket !== t.number || !Array.isArray(out.lines) || !r) return [];
  const st = runStats(t).get(r);
  const start = st ? st.start : 0;
  const end = st ? st.end : 0;
  return out.lines.filter((l) => {
    if (!l) return false;
    const lr = Number(l.run) || 0;
    if (lr > 0) return lr === r;
    if (!start) return false;
    const at = Number(l.at) || 0;
    return at >= start && at <= end;
  });
}
function runBounds(t, run) {
  const st = runStats(t).get(Number(run));
  return st ? { start: st.start, end: st.end } : { start: 0, end: Infinity };
}
function runStepCount(t, run) {
  const st = runStats(t).get(Number(run));
  return st ? st.steps : 0;
}
function workLineLabel(t, run, isCurrent, steps, out, bounds) {
  const running = isCurrent && t.status === 'running';
  const queued = isCurrent && t.status === 'queued';
  const b = bounds || runBounds(t, run);
  const start = b.start;
  const end = b.end;
  const branchOnly = !!(b && b.branchOnly);
  let dur = '';
  if (!branchOnly && start && end && Number.isFinite(end)) {
    const secs = running ? Math.max(0, nowSec() - start) : Math.max(0, end - start);
    if (secs > 0) dur = fmtDuration(secs);
  }
  const stepWord = steps === 1 ? 'step' : 'steps';
  if (running) return 'Working' + (dur ? ' for ' + dur : '') + (steps ? ' · ' + steps + ' ' + stepWord : '');
  if (queued) return 'Queued' + (steps ? ' · ' + steps + ' earlier ' + stepWord : '');
  return 'Worked' + (dur ? ' for ' + dur : '') + (steps ? ' · ' + steps + ' ' + stepWord : '');
}
function buildWorkLine(t, run) {
  const isCurrent = Number(run) === Number(t.run);
  const running = isCurrent && t.status === 'running';
  const out = S.output;
  const bounds = runBounds(t, run);
  const steps = runStepCount(t, run);
  const label = workLineLabel(t, run, isCurrent, steps, out, bounds);
  const open = getWorkOpen(t, run, isCurrent);
  const lines = runOutputLines(t, run);
  const bodyId = 'work-body-' + t.number + '-' + run;
  const toggle = h('button', { class: 'work-toggle', type: 'button', 'aria-expanded': open ? 'true' : 'false', 'aria-controls': bodyId, 'data-focus': 'work-' + run },
    h('span', { class: 'work-chevron', 'aria-hidden': 'true' }, icon('chevronRight', 12)),
    h('span', { class: 'work-label', text: label })
  );
  const body = h('div', { class: 'work-body', id: bodyId, hidden: !open });
  const panel = buildLivePanel(t, run, lines);
  if (panel) body.appendChild(panel);
  else body.appendChild(h('div', { class: 'live-empty', text: 'No output was kept for this run.' }));
  return h('section', { class: 'work-line' + (running ? ' is-running' : '') + (open ? ' is-open' : ''), 'data-work-line': '', 'data-work-run': String(run), 'data-ticket': String(t.number) },
    h('div', { class: 'work-head' }, toggle),
    body
  );
}

function buildThreadReply(t) {
  const noPr = t.status === 'no_pr';
  const reason = noPr ? (t.evidence || t.summary || 'No pull request was needed for this ticket.') : '';
  const summaryText = stripStaleConflictSentence(t.summary || ((t.status === 'stopped' && t.failure) ? t.failure : (t.status === 'queued' ? '' : ((STATUS_WORD[t.status] || t.status) + '.'))));
  const outcome = buildOutcome(t, false);
  const parts = [];
  if (outcome) parts.push(outcome);
  if (t.status !== 'question' && summaryText && !sameText(summaryText, t.question) && !sameText(summaryText, t.recommendation) && !sameText(summaryText, reason) && !(t.status === 'failed' && sameText(summaryText, t.failure))) {
    parts.unshift(mdEl('div', 'md', summaryText, true));
  }
  if (!parts.length) return null;
  return h('div', { class: 'thread-reply' }, ...parts);
}

function testsTabMark(t) {
  const ci = ciEffective(t);
  if (ci.state === 'running' || ci.state === 'passed' || ci.state === 'failed') return buildCiMark(ci.state);
  const check = t.check && typeof t.check === 'object' ? t.check : null;
  if (check && check.pending) return buildCiMark('running');
  if (check && check.command && !check.pending) {
    const ic = icon(check.passed !== false ? 'check' : 'failed', 12);
    ic.classList.add('tab-mark-ico', check.passed !== false ? 'ok' : 'bad');
    return ic;
  }
  return null;
}

function selectThreadTab(key, focus) {
  const root = document.querySelector('.main-pane');
  if (!root) return;
  const btn = root.querySelector('[data-tab="' + key + '"]');
  if (!btn) return;
  S.tabSelected = key;
  themeStorageSet(TAB_KEY, key);
  root.querySelectorAll('[role="tab"]').forEach((b) => {
    const on = b.dataset.tab === key;
    if (b.getAttribute('aria-selected') !== String(on)) b.setAttribute('aria-selected', String(on));
    const ti = on ? 0 : -1;
    if (b.tabIndex !== ti) b.tabIndex = ti;
  });
  const det = document.querySelector('.detail-pane');
  const prevKey = S.currentTab;
  if (det && prevKey) S.tabScroll[(S.tabTicket || '') + ':' + prevKey] = det.scrollTop;
  root.querySelectorAll('[role="tabpanel"]').forEach((panel) => {
    const on = panel.dataset.tabPanel === key;
    if (panel.hidden !== !on) panel.hidden = !on;
  });
  S.currentTab = key;
  if (det) {
    const saved = S.tabScroll[(S.tabTicket || '') + ':' + key];
    if (key === 'chat' && (saved === undefined || S.chatAtBottom)) det.scrollTop = det.scrollHeight;
    else if (saved !== undefined) det.scrollTop = saved;
    else det.scrollTop = 0;
    const latest = det.querySelector('.chat-latest');
    if (latest) latest.hidden = key !== 'chat' || det.scrollHeight - det.scrollTop - det.clientHeight < 40;
  }
  if (focus) btn.focus({ preventScroll: true });
}

function threadTabsData(t) {
  const tabs = [{ key: 'chat', label: 'Chat' }];
  const rawPlan = planText(t);
  if (rawPlan) tabs.push({ key: 'plan', label: 'Plan' });
  if (buildChecks(t)) tabs.push({ key: 'tests', label: 'Tests', mark: testsTabMark(t) });
  const decisionsList = Array.isArray(t.decisions) ? t.decisions : [];
  if (decisionsList.length) tabs.push({ key: 'decisions', label: 'Decisions', count: decisionsList.length });
  const timelineList = visibleTimelineItems(t);
  if (timelineList.length) tabs.push({ key: 'history', label: 'History', count: timelineList.length });
  let evidenceText = t.evidence || '';
  if (t.status === 'question' && t.summary && !sameText(t.summary, t.question) && !sameText(t.summary, t.recommendation) && !sameText(t.summary, evidenceText)) {
    evidenceText = evidenceText ? evidenceText + '\n\n' + t.summary : t.summary;
  }
  if (evidenceText && t.status !== 'no_pr' && !sameText(evidenceText, t.recommendation) && !sameText(evidenceText, t.question)) tabs.push({ key: 'evidence', label: 'Evidence' });
  return tabs;
}
function buildThreadTabBar(t, activeKey) {
  const bar = h('div', { class: 'tab-bar', role: 'tablist', 'aria-label': 'Ticket details', 'data-key': 'tabbar-inner' });
  for (const tab of threadTabsData(t)) {
    const on = tab.key === activeKey;
    const btn = h('button', {
      class: 'tab-btn', type: 'button', role: 'tab', id: 'tab-' + tab.key,
      'aria-controls': 'panel-' + tab.key, 'aria-selected': String(on), tabindex: on ? '0' : '-1',
      'data-tab': tab.key, 'data-key': 'tab-' + tab.key, 'data-focus': 'tab-' + tab.key
    }, h('span', { text: tab.label }));
    if (tab.mark) btn.appendChild(tab.mark);
    if (tab.count !== undefined) btn.appendChild(h('span', { class: 'tab-count', text: String(tab.count) }));
    bar.appendChild(btn);
  }
  return h('div', { class: 'thread-tabbar-wrap', 'data-key': 'tabbar' }, bar);
}
function buildThreadPanels(t, activeKey) {
  const panels = [];
  for (const tab of threadTabsData(t)) {
    const on = tab.key === activeKey;
    let body;
    if (tab.key === 'chat') body = [buildThread(t), h('button', { class: 'chat-latest', type: 'button', 'data-action': 'chat-latest', hidden: true }, h('span', { text: 'Latest' }))];
    else if (tab.key === 'plan') body = [mdEl('div', 'md plan-body', planText(t), true)];
    else if (tab.key === 'tests') body = [buildChecks(t)];
    else if (tab.key === 'decisions') body = [buildDecisions(t)];
    else if (tab.key === 'history') body = [buildTimeline(t)];
    else if (tab.key === 'evidence') {
      let ev = t.evidence || '';
      if (t.status === 'question' && t.summary && !sameText(t.summary, t.question) && !sameText(t.summary, t.recommendation) && !sameText(t.summary, ev)) ev = ev ? ev + '\n\n' + t.summary : t.summary;
      body = [mdEl('div', 'md', ev, true)];
    }
    panels.push(h('div', {
      class: 'tab-panel' + (tab.key === 'chat' ? ' chat-panel' : ' tab-panel-body'), role: 'tabpanel', id: 'panel-' + tab.key,
      'aria-labelledby': 'tab-' + tab.key, 'data-tab-panel': tab.key, 'data-key': 'panel-' + tab.key, hidden: !on
    }, ...body));
  }
  return panels;
}
function normalizeAutoEvent(text) {
  let s = String(text || '').trim().replace(/\.$/, '');
  if (/^Updated with /.test(s)) return s;
  let m = s.match(/^Fixed a conflict (?:with .*? )?in (.+)$/);
  if (m) return 'Fixed a conflict in ' + m[1];
  if (/^Pull request #?\d+ opened$/i.test(s) || /^PR opened$/i.test(s)) return 'PR opened';
  if (/^CI passed$/i.test(s)) return 'CI passed';
  if (/^Merged(?: by .*)?$/i.test(s)) return 'Merged';
  return '';
}
function chatAutoEvents(t) {
  const raw = visibleTimelineItems(t).slice().sort((a, b) => a.at - b.at)
    .map((ev) => ({ at: Number(ev.at) || 0, text: normalizeAutoEvent(ev.text) }))
    .filter((ev) => ev.text);
  const grouped = [];
  for (const ev of raw) {
    const last = grouped[grouped.length - 1];
    if (last && last.text === ev.text) { last.count += 1; continue; }
    grouped.push({ at: ev.at, text: ev.text, count: 1 });
  }
  return grouped.map((ev) => ({ at: ev.at, text: ev.count > 1 ? ev.text + ' ×' + ev.count : ev.text }));
}
function buildThread(t) {
  const wrap = h('article', { class: 'detail thread', 'data-key': 'thread' });
  const messages = Array.isArray(t.messages) ? t.messages.slice().sort((a, b) => (Number(a.at) || 0) - (Number(b.at) || 0)) : [];
  const firstMsg = messages[0] && messages[0].who === 'ticket' ? messages[0] : null;
  if (firstMsg) { const node = buildThreadMessage(firstMsg); if (node) wrap.appendChild(node); }
  const rest = firstMsg ? messages.slice(1) : messages.slice();
  const entries = [];
  for (const m of rest) {
    const node = buildThreadMessage(m);
    if (!node) continue;
    const prio = m.who === 'person' ? 0 : 3;
    entries.push({ at: Number(m.at) || 0, prio, node });
  }
  const stats = runStats(t);
  for (const r of Array.from(stats.keys()).sort((a, b) => a - b)) {
    const b = stats.get(r);
    entries.push({ at: b.start || 0, prio: 1, node: buildWorkLine(t, r) });
  }
  for (const ev of chatAutoEvents(t)) {
    entries.push({ at: ev.at, prio: 2, node: h('div', { class: 'chat-auto', 'data-key': 'auto-' + ev.at + '-' + ev.text, text: ev.text }) });
  }
  const mergeFail = mergeQueueFailure(t);
  if (mergeFail) {
    const items = visibleTimelineItems(t);
    const at = items[0] ? (Number(items[0].at) || 0) : nowSec();
    const mf = mergeFailureWords(mergeFail);
    entries.push({ at, prio: 2, node: h('div', { class: 'chat-auto chat-merge-fail', 'data-key': 'merge-fail', title: mf.raw, text: 'Not merged: ' + mf.text }) });
  }
  if (Array.isArray(t.steps)) {
    t.steps.forEach((wf, i) => {
      if (!wf) return;
      const st = String(wf.state || '');
      const summary = String(wf.summary || '').trim();
      if (!summary || (st !== 'done' && st !== 'failed')) return;
      const name = String(wf.name || wf.key || 'Step');
      const at = Number(wf.ended_at || wf.started_at || 0) || Number(t.ended_at || 0) || nowSec();
      entries.push({ at, prio: 2, node: h('div', { class: 'chat-auto chat-step-summary', 'data-key': 'wf-sum-' + i + '-' + name, text: name + ': ' + summary }) });
    });
  }
  const hasAgentCurrent = rest.some((m) => m.who === 'agent' && Number(m.run) === Number(t.run) && stripStaleConflictSentence(m.text || ''));
  if (!hasAgentCurrent) {
    const reply = buildThreadReply(t);
    if (reply) entries.push({ at: Number(t.ended_at || 0) || nowSec(), prio: 3, node: h('div', { class: 'thread-msg is-agent' }, h('div', { class: 'msg-meta' }, h('span', { class: 'msg-who', text: 'Agent' })), reply) });
  }
  entries.sort((a, b) => (a.at - b.at) || (a.prio - b.prio));
  for (const en of entries) wrap.appendChild(en.node);
  return wrap;
}

function buildThreadHeadSub(t) {
  const notes = [];
  const branch = baseBranch();
  if (isMergeStatus(t)) {
    const updating = t.updating === true;
    const conflict = hasMergeConflict(t) && !updating;
    if (conflict) notes.push(h('span', { class: 'merge-message merge-note conflict-line', text: 'Conflicts with ' + branch + '. Fix it to merge.' }));
    else if (!updating) {
      const err = S.mergeErrors.get(t.number);
      if (err) notes.push(h('span', { class: 'merge-message merge-error', role: 'alert', text: err }));
      else {
        const note = visibleMergeNote(t);
        const hideStill = isStillCheckingNote(t) && (stillCheckingInfo(t).grace || t.can_merge === true);
        if (note && !hideStill) notes.push(h('span', { class: 'merge-message merge-note', text: note }));
      }
    }
  }
  const rowErr = S.rowErrors.get(t.number);
  if (rowErr) notes.push(h('span', { class: 'merge-message merge-error', role: 'alert', text: 'Not cleared: ' + rowErr }));
  if (t.status === 'question' && t.can_answer !== true && !(safeUrl(t.thread_url) || safeUrl(t.ticket_url))) {
    notes.push(h('span', { class: 'outcome-hint', text: 'Reply in the thread to continue.' }));
  }
  if (!notes.length) return null;
  return h('div', { class: 'thread-head-sub' }, h('p', { class: 'thread-head-line' }, ...notes));
}

function getMergeButton(t) {
  const btn = document.createElement('button');
  btn.type = 'button';
  btn.className = 'btn primary merge-btn';
  btn.setAttribute('data-key', 'merge-btn');
  return btn;
}

function mergeButtonState(t, pending) {
  const n = t.number;
  const branch = baseBranch();
  if (isMergingQueue(t)) {
    const pos = Math.max(1, Number(t.queue_position) || 1);
    const cancelling = S.mergeCancelPending.has(n);
    return {
      key: 'queue:' + pos + ':' + (cancelling ? 'cancelling' : 'queued'),
      cls: 'btn merge-btn merging-btn',
      label: cancelling ? 'Merging' : (ordinal(pos) + ' in line'),
      short: cancelling ? 'Merging' : (ordinal(pos) + ' in line'),
      icon: 'merged',
      disabled: cancelling,
      title: cancelling ? 'Cancelling merge' : ('Merging · ' + ordinal(pos) + ' in line'),
      action: cancelling ? '' : 'merge-cancel',
      cancelX: !cancelling
    };
  }
  if (S.mergePending.has(n)) {
    return { key: 'merging', cls: 'btn primary merge-btn', label: 'Merging', short: 'Merging', icon: 'prOpen', disabled: true, title: 'Merging pull request', action: '' };
  }
  const confirm = S.mergeConfirm && S.mergeConfirm.ticket === n;
  if (confirm) {
    const ci = ciEffective(t);
    const base = hasMergeConflict(t)
      ? ('Fixes the conflict with ' + branch + '. Esc to cancel.')
      : ('Merges into ' + branch + '. Esc to cancel.');
    const title = base + (ci.state === 'running' ? ' CI still running.' : ci.state === 'failed' ? ' CI failed.' : '');
    return { key: 'confirm:' + title, cls: 'btn primary merge-btn is-confirming', label: 'Confirm', short: 'Confirm', icon: 'prOpen', disabled: false, title, aria: title, action: 'confirm-merge' };
  }
  if (t.updating === true) {
    return { key: 'updating', cls: 'btn merge-btn updating-btn', label: 'Merging', short: 'Merging', icon: 'prOpen', disabled: true, title: 'Updating with ' + branch + '…', action: '' };
  }
  if (mergeChecking(t)) {
    return { key: 'checking', cls: 'btn merge-btn checking-btn', label: 'Merging', short: 'Merging', icon: 'prOpen', disabled: true, title: 'Checking for conflicts…', action: '' };
  }
  const hasSha = mergeShaReady(t);
  const stillGrace = stillCheckingInfo(t).grace;
  const canMerge = hasSha && (t.can_merge !== false || stillGrace);
  if (hasMergeConflict(t)) {
    return {
      key: 'conflict:' + hasSha + ':' + canMerge,
      cls: 'btn primary merge-btn',
      label: 'Fix conflict',
      short: 'Fix conflict',
      icon: 'prOpen',
      disabled: pending || !canMerge,
      title: !hasSha ? 'Ready in a few minutes' : (canMerge ? ('Fix the conflict with ' + branch) : (visibleMergeNote(t) || 'Fix conflict not available')),
      action: canMerge ? 'arm-merge' : ''
    };
  }
  return {
    key: 'merge:' + hasSha + ':' + canMerge,
    cls: 'btn primary merge-btn',
    label: 'Merge PR',
    short: 'Merge PR',
    icon: 'prOpen',
    disabled: pending || !canMerge,
    title: !hasSha ? 'Ready in a few minutes' : (canMerge ? 'Merge this pull request' : (visibleMergeNote(t) || 'Merge not available')),
    action: canMerge ? 'arm-merge' : ''
  };
}

function updateMergeButton(btn, t, pending) {
  const st = mergeButtonState(t, pending);
  btn.className = st.cls + (S.mergeFadeFor === t.number ? ' is-label-fade' : '');
  if (S.mergeFadeFor === t.number) { S.mergeFadeFor = null; setTimeout(() => { const b = document.querySelector('[data-key="merge-btn"]'); if (b) b.classList.remove('is-label-fade'); }, 200); }
  btn.disabled = st.disabled;
  if (st.title) btn.title = st.title; else btn.removeAttribute('title');
  if (st.aria) btn.setAttribute('aria-label', st.aria); else btn.removeAttribute('aria-label');
  if (st.action) btn.setAttribute('data-action', st.action); else btn.removeAttribute('data-action');
  btn.setAttribute('data-ticket', String(t.number));
  btn.setAttribute('data-focus', 'merge-' + t.number);
  const kids = [icon(st.icon), actionLabel(st.label, st.short)];
  if (st.key === 'confirm') kids.push(h('span', { class: 'merge-progress', 'aria-hidden': 'true' }));
  if (st.cancelX) kids.push(h('span', { class: 'merge-cancel-x', 'aria-hidden': 'true' }, icon('x', 12)));
  btn.replaceChildren(...kids);
  return btn;
}

function hasOpenPr(t) {
  return !!(t && (Number(t.pr_number || 0) > 0 || t.pr_url || t.status === 'pr_open' || t.status === 'waiting_ci' || t.status === 'merging'));
}
function buildCloseButton(t) {
  const n = t.number;
  const pending = S.closePending.has(n) || S.pending.has(n);
  const openPr = hasOpenPr(t);
  const confirming = !!(S.closeConfirm && S.closeConfirm.ticket === n);
  if (!openPr) {
    return h('button', { class: 'btn sm quiet close-btn', type: 'button', 'data-key': 'close-btn', 'data-action': 'close-ticket', 'data-ticket': String(n), 'data-focus': 'close-' + n, disabled: pending, title: 'Close' },
      actionLabel('Close', 'Close'));
  }
  const hasField = Object.prototype.hasOwnProperty.call(t, 'can_close') && t.can_close !== undefined && t.can_close !== null;
  const canClose = t.can_close === true;
  const disabled = pending || !canClose;
  const title = !hasField ? 'Coming in a few minutes' : (canClose ? (confirming ? 'Closes the pull request. Esc to cancel.' : 'Close the pull request') : 'Closing not available');
  if (confirming && canClose) {
    return h('button', { class: 'btn sm primary close-btn is-confirming', type: 'button', 'data-key': 'close-btn', 'data-action': 'confirm-close', 'data-ticket': String(n), 'data-focus': 'close-' + n, disabled: pending, title, 'aria-label': title },
      actionLabel('Confirm', 'Confirm'), h('span', { class: 'merge-progress', 'aria-hidden': 'true' }));
  }
  return h('button', { class: 'btn sm quiet close-btn', type: 'button', 'data-key': 'close-btn', 'data-action': 'arm-close', 'data-ticket': String(n), 'data-focus': 'close-' + n, disabled, title },
    actionLabel('Close', 'Close'));
}
function cancelCloseConfirm(render) {
  if (!S.closeConfirm) return;
  if (S.closeTimer) { clearTimeout(S.closeTimer); S.closeTimer = null; }
  S.closeConfirm = null;
  if (render && S.route === 'inbox') renderInbox({ preserve: true });
}
function armClose(t) {
  if (!t || !hasOpenPr(t) || t.can_close !== true) return;
  if (S.closeTimer) clearTimeout(S.closeTimer);
  S.closeConfirm = { ticket: t.number, sha: t.head_sha, at: Date.now() };
  S.closeTimer = setTimeout(() => {
    if (S.closeConfirm && S.closeConfirm.ticket === t.number) { S.closeConfirm = null; S.closeTimer = null; if (S.route === 'inbox' && S.data) renderInbox({ preserve: true }); }
  }, 5000);
  renderInbox({ preserve: true });
}
async function confirmClose(t) {
  if (!t || !S.closeConfirm || S.closeConfirm.ticket !== t.number) return;
  if (Date.now() - S.closeConfirm.at < 400) return;
  const sha = S.closeConfirm.sha;
  cancelCloseConfirm(false);
  S.closePending.add(t.number);
  S.closeErrors.delete(t.number);
  renderInbox({ preserve: true });
  const params = new URLSearchParams();
  params.set('csrf', (S.data && S.data.csrf) || '');
  params.set('sha', sha || t.head_sha || '');
  const res = await postAction('/api/close?t=' + t.number, params);
  S.closePending.delete(t.number);
  if (res && res.ok) {
    if (res.ticket) Object.assign(t, res.ticket);
    else { t.status = 'closed'; t.group = 'done'; t.can_close = false; t.can_reopen = true; t.updated_at = Math.floor(nowSec()); }
    renderInbox({ preserve: true });
    setSr('Closed #' + t.number + '.');
    loadState({ force: true });
  } else {
    S.closeErrors.set(t.number, (res && res.error) || 'The server did not answer.');
    renderInbox({ preserve: true });
    showToast('Could not close #' + t.number + '. ' + ((res && res.error) || 'The server did not answer.'), 'error');
  }
}
async function doReopen(n) {
  const t = findTicket(n);
  if (!t || t.can_reopen !== true || S.pending.has(n)) return;
  S.pending.add(n);
  renderInbox({ preserve: true });
  const params = new URLSearchParams();
  params.set('csrf', (S.data && S.data.csrf) || '');
  const res = await postAction('/api/reopen?t=' + n, params);
  S.pending.delete(n);
  if (res && res.ok) {
    if (res.ticket) Object.assign(t, res.ticket);
    else { t.status = 'pr_open'; t.group = 'needs'; t.can_reopen = false; t.can_close = true; }
    renderInbox({ preserve: true });
    setSr('Reopened #' + n + '.');
    loadState({ force: true });
  } else {
    showToast('Could not reopen #' + n + '. ' + ((res && res.error) || 'The server did not answer.'), 'error');
    renderInbox({ preserve: true });
  }
}
function buildThreadHeader(t) {
  const header = h('header', { class: 'thread-head' });
  header.appendChild(h('a', { class: 'back', href: '/', 'data-focus': 'back-btn' }, icon('arrowLeft'), h('span', { text: 'Inbox' })));
  const main = h('div', { class: 'thread-head-main' },
    h('div', { class: 'thread-head-top' },
      statusIcon(t, true, 'head:' + t.number),
      h('h1', { class: 'thread-title', 'data-key': 'thread-title', text: t.title || '(untitled)', title: t.title || '' })
    ),
    buildMetaLine(t)
  );
  header.appendChild(main);
  const acts = h('div', { class: 'thread-actions' });
  const pending = S.pending.has(t.number);
  if (!isViewer() && displayGroup(t) === 'needs') acts.appendChild(buildCloseButton(t));
  const viewPr = safeUrl(t.pr_url);
  if (viewPr) {
    acts.appendChild(h('a', { class: 'btn sm quiet view-pr-btn', 'data-key': 'view-pr-btn', href: viewPr, target: '_blank', rel: 'noopener noreferrer', title: 'View PR' + (t.pr_number ? ' #' + t.pr_number : ''), 'aria-label': 'View PR' + (t.pr_number ? ' #' + t.pr_number : ''), 'data-focus': 'thread-review' },
      icon('external', 14), actionLabel('View PR', 'View PR')));
  }
  if (!isViewer() && t.status === 'closed' && t.can_reopen === true) {
    acts.appendChild(h('button', { class: 'btn sm quiet reopen-btn', type: 'button', 'data-key': 'reopen-btn', 'data-action': 'reopen', 'data-ticket': String(t.number), 'data-focus': 'reopen-' + t.number, disabled: pending, title: 'Reopen pull request' },
      actionLabel('Reopen', 'Reopen')));
  }
  if (!isViewer() && (isMergeStatus(t) || isMergingQueue(t))) {
    acts.appendChild(updateMergeButton(getMergeButton(t), t, pending));
  }
  if (acts.children.length) header.appendChild(acts);
  const sub = buildThreadHeadSub(t);
  return h('div', { class: 'thread-head-wrap', 'data-key': 'header' }, header, sub);
}

function removeAnswerErrorNode() {
  const err = document.querySelector('.answer-error');
  if (err) err.remove();
}

function composerVisible(t) {
  return !isViewer() && !!(t && t.status !== 'merged' && t.status !== 'closed');
}

function composerStatusText(t) {
  const branch = baseBranch();
  const mergeFail = mergeQueueFailure(t);
  if (mergeFail) return 'Not merged: ' + mergeFailureWords(mergeFail).text;
  let out = '';
  if (isFixingCi(t)) {
    const attempt = Number(t.ci_attempt || 0);
    out = 'Fixing CI' + (attempt > 1 ? ', try ' + attempt : '');
  } else if (t.status === 'pr_open' || t.status === 'waiting_ci') {
    if (t.updating === true) out = 'Updating with ' + branch;
    else if (hasMergeConflict(t)) out = 'Conflicts with ' + branch + '. Fix it to merge.';
    else if (mergeChecking(t)) out = 'Checking for conflicts';
    else if (t.status === 'waiting_ci') out = 'Waiting for CI';
    else {
      const ci = ciEffective(t);
      if (ci.state === 'running' || ci.state === 'passed' || ci.state === 'failed') out = ci.label;
      else out = 'Pull request open';
    }
  } else if (t.status === 'merging' || t.group === 'merging') {
    out = queueStepLabel(t);
  } else if (t.status === 'question') out = 'Waiting for you';
  else if (t.status === 'running') out = 'Working';
  else if (t.status === 'queued') out = 'Queued';
  else if (t.status === 'failed') out = 'Failed';
  else if (t.status === 'stopped') out = 'Stopped';
  else if (t.status === 'no_pr') out = 'Declined';
  else out = STATUS_WORD[t.status] || t.status || '';
  if (t.behind === true && out && !/behind/i.test(out)) out += ' · Behind ' + branch;
  return out;
}

function updateComposerPrimary(btn, t, text) {
  if (!btn) return;
  btn.dataset.ticket = String(t.number);
  const working = (t.status === 'running' || t.status === 'queued' || t.status === 'waiting_ci') && t.can_stop !== false;
  const empty = !String(text || '').trim();
  const canSend = t.can_answer === true || t.can_message === true;
  const sending = S.answerSending.has(t.number);
  if (working && empty) {
    btn.className = 'composer-send is-stop';
    btn.dataset.action = 'stop';
    btn.disabled = S.pending.has(t.number);
    btn.title = 'Stop';
    btn.setAttribute('aria-label', 'Stop');
    btn.replaceChildren(icon('stop', 16));
  } else {
    btn.className = 'composer-send';
    btn.dataset.action = 'send-answer';
    btn.disabled = !canSend || empty || sending;
    btn.title = 'Send';
    btn.setAttribute('aria-label', 'Send');
    btn.replaceChildren(icon('arrowUp', 16));
  }
}

function buildComposerActions(t) {
  const pending = S.pending.has(t.number);
  const acts = h('div', { class: 'composer-actions' });
  const prUrl = safeUrl(t.pr_url) || (t.next && safeUrl(t.next.url));
  if (t.status === 'question') {
    const thread = safeUrl(t.thread_url);
    const ticket = safeUrl(t.ticket_url);
    if (t.can_answer === true) {
      if (t.recommendation) {
        acts.appendChild(h('button', { class: 'btn sm quiet composer-action use-rec-btn', type: 'button', 'data-action': 'use-recommendation', 'data-ticket': String(t.number), title: 'Use the recommendation' },
          icon('check', 14), actionLabel('Use the recommendation', 'Use')));
      }
      const gh = thread || ticket;
      if (gh) {
        acts.appendChild(h('a', { class: 'btn sm quiet composer-action answer-gh-link', href: gh, target: '_blank', rel: 'noopener noreferrer', title: 'Answer on GitHub', 'aria-label': 'Answer on GitHub' },
          icon('external', 14), actionLabel('Answer on GitHub', 'GitHub')));
      }
    } else {
      const link = thread || ticket;
      if (link) {
        acts.appendChild(h('a', { class: 'btn sm quiet composer-action', href: link, target: '_blank', rel: 'noopener noreferrer', 'data-focus': 'answer-link' },
          h('span', { text: 'Answer in ' + (placeName(link) || 'the thread') }), icon('arrowRight', 14)));
      }
    }
  }
  if (t.can_retry) {
    acts.appendChild(h('button', { class: 'btn sm quiet composer-action', type: 'button', 'data-action': 'retry', 'data-ticket': String(t.number), title: 'Retry', 'data-focus': 'retry-' + t.number, disabled: pending },
      icon('retry', 14), actionLabel('Retry', 'Retry')));
  }
  return acts;
}

function buildComposer(t) {
  if (!composerVisible(t)) return null;
  const canSend = t.can_answer === true || t.can_message === true;
  const placeholder = answerPlaceholder(t);
  const ta = h('textarea', {
    class: 'answer-input composer-input', rows: '1', placeholder, 'aria-label': placeholder,
    'data-focus': 'answer-' + t.number,
    disabled: canSend ? null : true,
    title: canSend ? null : 'Coming soon'
  });
  let draft = getDraft(t.number);
  const msgs = Array.isArray(t.messages) ? t.messages : [];
  const lastMine = msgs.slice().reverse().find((m) => m && m.who === 'person' && (!m.name || m.name === S.data?.comment_author));
  if (draft && lastMine && draft.trim() === String(lastMine.text || '').trim()) { setDraft(t.number, ''); draft = ''; }
  ta.value = draft;
  const primary = h('button', { class: 'composer-send', type: 'button' });
  updateComposerPrimary(primary, t, ta.value);
  const surface = h('div', { class: 'composer-bar composer-surface', 'data-composer': String(t.number) },
    ta,
    h('div', { class: 'composer-row' },
      (() => {
        const statusKids = [
          statusIcon(t, false, 'comp:' + t.number),
          h('span', { class: 'composer-status-text', text: composerStatusText(t) })
        ];
        const since = ciSince(t);
        const ciLive = t.status === 'waiting_ci' || isFixingCi(t) || ((t.status === 'pr_open') && ciEffective(t).state === 'running');
        if (ciLive && since > 0) {
          statusKids.push(h('span', { class: 'composer-status-time', 'data-live-since': String(since), text: fmtDuration(Math.max(0, nowSec() - since)) }));
        }
        const mfRaw = mergeQueueFailure(t);
        return h('div', { class: 'composer-status' + (mfRaw ? ' is-warn' : ''), title: mfRaw || null }, ...statusKids);
      })(),
      buildComposerActions(t),
      primary
    )
  );
  const owner = t.number;
  ta.addEventListener('input', () => {
    if (S.selected !== owner) return;
    setDraft(owner, ta.value);
    autosizeAnswer(ta);
    if (S.answerErrors.has(owner)) {
      S.answerErrors.delete(owner);
      removeAnswerErrorNode();
    }
    const cur = findTicket(owner) || t;
    updateComposerPrimary(primary, cur, ta.value);
  });
  ta.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing && e.keyCode !== 229) {
      e.preventDefault();
      sendAnswer(t.number);
    }
  });
  const err = S.answerErrors.get(t.number);
  return h('div', { class: 'thread-composer', 'data-key': 'composer-' + t.number, 'data-composer-ticket': String(t.number) },
    err ? h('p', { class: 'answer-error composer-error', role: 'alert', text: err }) : null,
    surface
  );
}

async function sendAnswer(n) {
  if (!S.data || S.answerSending.has(n)) return;
  if (S.selected !== n) return;
  const t = findTicket(n);
  if (!t) return;
  const isAnswer = t.can_answer === true;
  if (!isAnswer && t.can_message !== true) return;
  const ta = document.querySelector('.answer-input[data-focus="answer-' + n + '"]');
  if (ta) {
    const box = ta.closest('[data-composer]');
    if (!box || Number(box.dataset.composer) !== Number(n)) return;
  }
  const text = (ta ? ta.value : getDraft(n)).trim();
  if (!text) { if (ta) ta.focus(); return; }
  let id = S.answerIds.get(n);
  if (!id) {
    id = (window.crypto && typeof window.crypto.randomUUID === 'function') ? window.crypto.randomUUID() : String(Date.now()) + '-' + Math.random().toString(16).slice(2);
    S.answerIds.set(n, id);
  }
  const snapshot = cloneTicket(t);
  const now = Math.floor(nowSec());
  if (!Array.isArray(t.messages)) t.messages = [];
  t.messages = t.messages.concat([{ at: now, who: 'person', name: 'You', text, run: Number(t.run) || 0, pending: true, localId: id }]);
  if (isAnswer) {
    t.group = 'working';
    t.status = 'queued';
    t.can_answer = false;
  }
  t.updated_at = now;
  S.answerSending.add(n);
  S.answerErrors.delete(n);
  S.currentTab = 'chat'; S.tabSelected = 'chat'; S.tabTicket = n; S.chatForceBottom = true; themeStorageSet(TAB_KEY, 'chat');
  setDraft(n, '');
  if (ta) { ta.value = ''; ta.style.height = 'auto'; }
  S.focusAnswerPending = null;
  renderInbox({ preserve: true });
  const focused = document.querySelector('.answer-input[data-focus="answer-' + n + '"]');
  if (focused) focused.focus({ preventScroll: true });
  const params = new URLSearchParams();
  params.set('csrf', (S.data && S.data.csrf) || '');
  params.set('text', text);
  if (isAnswer) {
    params.set('id', id);
  } else {
    params.set('number', String(n));
  }
  const res = await postAction(isAnswer ? '/api/answer?t=' + n : '/api/message', params);
  S.answerSending.delete(n);
  if (res && res.ok) {
    S.answerIds.delete(n);
    const cur = findTicket(n);
    if (cur && Array.isArray(cur.messages)) {
      const sent = cur.messages.find((m) => m && m.localId === id);
      if (sent) delete sent.pending;
    }
    if (getDraft(n) === text) {
      setDraft(n, '');
      const box = document.querySelector('.answer-input[data-focus="answer-' + n + '"]');
      if (box && box.value === text) box.value = '';
    }
    setSr((isAnswer ? 'Answer' : 'Message') + ' sent for #' + n + '.');
    if (S.route === 'inbox' || S.route === 'admin') renderInbox({ preserve: true });
  } else {
    const cur = findTicket(n);
    if (cur) Object.assign(cur, snapshot);
    const restore = !getDraft(n);
    if (restore) setDraft(n, text);
    S.answerErrors.set(n, (res && res.error) || 'The server did not answer.');
    if (S.route === 'inbox' || S.route === 'admin') renderInbox({ preserve: true });
    if (restore) {
      const box = document.querySelector('.answer-input[data-focus="answer-' + n + '"]');
      if (box) { box.value = text; box.focus({ preventScroll: true }); autosizeAnswer(box); }
    }
    const msg = 'Could not send ' + (isAnswer ? 'answer' : 'message') + ' for #' + n + '. ' + ((res && res.error) || 'The server did not answer.');
    showToast(msg, 'error');
  }
}

function buildMissingDetail(n) {
  return h('div', { class: 'detail' },
    h('a', { class: 'back', href: '/', 'data-focus': 'back-btn' }, icon('arrowLeft'), h('span', { text: 'Inbox' })),
    h('div', { class: 'det-eyebrow' }, h('span', { text: 'Not found' })),
    h('h2', { text: 'Ticket #' + n + ' is not in this inbox.' }),
    h('p', { class: 'det-summary', text: 'The link may be old, or the ticket was removed from the list.' }),
    h('div', { class: 'det-actions' },
      h('a', { class: 'btn primary', href: '/', 'data-go': 'inbox' }, icon('arrowLeft'), h('span', { text: 'Back to inbox' }))
    )
  );
}

// The sidebar uses a 50px link and a 1px gap. Keep extra rows on both
// sides so scrolling and tabbing can advance before the window moves.
const rowPitch = 51;
function needsWindow(side, rows, top) {
  const start = Math.min(Math.floor(top / rowPitch), Math.max(0, rows.length - 1));
  const first = Math.max(0, start - 12);
  const end = Math.min(rows.length, start + Math.ceil(window.innerHeight / rowPitch) + 12);
  const spacer = (edge, count) => {
    // Replace resized spacers. Patching a style attribute is blocked by CSP.
    const el = h('div', { 'aria-hidden': 'true', 'data-key': edge + count });
    el.style.height = count * rowPitch + 'px';
    return el;
  };
  const nodes = rows.slice(first, end).map(buildRow);
  if (first) nodes.unshift(spacer('above', first));
  if (end < rows.length) nodes.push(spacer('below', rows.length - end));
  const height = window.innerHeight;
  side.onscroll = () => {
    if (height === window.innerHeight && Math.abs(Math.floor(side.scrollTop / rowPitch) - start) < 6) return;
    const next = needsWindow(side, rows, side.scrollTop);
    patchChildren(side, h('div', null, buildNeedsHeading(rows), ...next));
  };
  return nodes;
}

function renderInbox(opts = {}) {
  if (!S.data) return;
  if (S.route !== 'inbox' && S.route !== 'admin') return;
  const oldView = document.getElementById('view');
  if (S.route === 'inbox' && !oldView) return;
  const oldList = document.getElementById('side-main');
  const oldDet = oldView ? oldView.querySelector('.detail-pane') : null;
  const listTop = oldList ? oldList.scrollTop : S.listScroll;
  const detTop = oldDet ? oldDet.scrollTop : 0;
  const oldChatBottom = oldDet ? (oldDet.scrollHeight - oldDet.scrollTop - oldDet.clientHeight < 40) : true;
  const oldTicket = S.tabTicket;
  let timelineAnchor = null;
  if (oldDet && opts.preserve && !opts.resetDetail) {
    const paneTop = oldDet.getBoundingClientRect().top;
    const a = Array.from(oldDet.querySelectorAll('.timeline li[data-timeline-key]'))
      .find((li) => li.getBoundingClientRect().bottom > paneTop + 1);
    if (a) timelineAnchor = { key: a.dataset.timelineKey, offset: a.getBoundingClientRect().top - paneTop };
  }
  const winY = window.scrollY;
  const ae = document.activeElement;
  const fk = ae && ae.dataset ? ae.dataset.focus : null;
  const caret = (ae && ae.tagName === 'INPUT' && typeof ae.selectionStart === 'number') ? [ae.selectionStart, ae.selectionEnd] : null;
  const focusInDetail = !!(ae && ae.closest && ae.closest('.main-pane'));
  const focusInList = !!(ae && ae.closest && (ae.closest('#side-main') || ae.closest('#side-shelves') || ae.closest('.sidebar')));

  const visible = visibleTickets();
  const needsRows = visible.filter((t) => displayGroup(t) === 'needs');
  const sideMain = document.getElementById('side-main');
  if (sideMain) {
    const nodes = [buildNeedsHeading(needsRows)];
    let target = opts.preserve && !opts.resetList ? listTop : 0;
    sideMain.onscroll = null;
    if (!visible.length) {
      nodes.push(buildEmptyList());
    } else if (!needsRows.length) {
      nodes.push(h('div', { class: 'side-empty', text: 'Nothing needs you right now.' }));
    } else {
      if (opts.reveal) {
        const index = needsRows.findIndex(t => t.number === opts.reveal);
        if (index >= 0 && Math.abs(index - Math.floor(target / rowPitch)) > 10) target = index * rowPitch;
      }
      nodes.push(...needsWindow(sideMain, needsRows, target));
    }
    patchChildren(sideMain, h('div', null, ...nodes));
    sideMain.scrollTop = target;
    if (sideMain.offsetParent !== null) S.listScroll = target;
  }

  const sideShelves = document.getElementById('side-shelves');
  if (sideShelves) {
    const all = S.data.tickets.filter((t) => !isClearedHidden(t.number)).filter(matchesMine);
    const rank = (s) => s === 'running' ? 0 : s === 'queued' ? 1 : 2;
    const mergingRows = all
      .filter((t) => displayGroup(t) === 'merging')
      .sort((a, b) => (Number(a.queue_position || 9999) - Number(b.queue_position || 9999)) || ((a.queued_at || 0) - (b.queued_at || 0)));
    const waitingRows = all
      .filter((t) => displayGroup(t) === 'ci')
      .sort((a, b) => (b.updated_at || 0) - (a.updated_at || 0));
    const workingRows = all
      .filter((t) => displayGroup(t) === 'working')
      .sort((a, b) => (rank(a.status) - rank(b.status)) || ((b.updated_at || 0) - (a.updated_at || 0)));
    const doneRows = all
      .filter((t) => displayGroup(t) === 'done')
      .sort((a, b) => (b.updated_at || 0) - (a.updated_at || 0));
    const workingOpen = S.workingOpen !== false;
    const mergingOpen = S.mergingOpen !== false;
    const ciOpen = S.ciOpen !== false;
    const makeShelf = (key, label, rows, open) => {
      const sec = h('section', { class: 'shelf' + (open ? ' is-open' : ''), 'data-shelf': key });
      sec.appendChild(h('button', {
        class: 'shelf-head', type: 'button', 'data-shelf-toggle': key,
        'aria-expanded': String(open), 'data-focus': 'shelf-' + key
      },
        h('span', { class: 'shelf-caret' }, icon('chevronRight', 12)),
        h('span', { class: 'shelf-label', text: label }),
        h('span', { class: 'shelf-count', text: String(rows.length) })
      ));
      if (open) {
        if (!rows.length) {
          sec.appendChild(h('div', { class: 'shelf-empty', text: 'Nothing running' }));
        } else {
          const expanded = S.shelfExpanded === key;
          const shown = expanded ? rows : rows.slice(0, 4);
          const list = h('div', { class: 'shelf-list' + (expanded ? ' is-expanded' : ''), 'data-shelf-list': key });
          for (const t of shown) list.appendChild(buildRow(t));
          sec.appendChild(list);
          if (rows.length > 4 && !expanded) {
            sec.appendChild(h('button', { class: 'shelf-more', type: 'button', 'data-shelf-more': key, 'data-focus': 'shelf-more-' + key },
              h('span', { text: (rows.length - 4) + ' more' })));
          }
        }
      }
      return sec;
    };
    const shelves = [];
    shelves.push(makeShelf('merging', 'Merging', mergingRows, mergingOpen));
    shelves.push(makeShelf('ci', 'Waiting on CI', waitingRows, ciOpen));
    shelves.push(makeShelf('working', 'Working', workingRows, workingOpen));
    shelves.push(makeShelf('done', 'Done', doneRows, false));
    patchChildren(sideShelves, h('div', null, ...shelves));
  }

  if (S.route === 'admin') { updateNav(); return; }

  const view = h('div', { id: 'view', class: 'view' + (S.detailOpen ? ' view-detail' : '') });
  const selTicket = S.missingTicket !== null ? null : (S.selected !== null ? findTicket(S.selected) : null);
  ensureOutputState(selTicket);
  let activeKey = 'chat';
  if (selTicket) {
    const tabs = threadTabsData(selTicket);
    const keys = tabs.map((x) => x.key);
    if (S.tabTicket !== selTicket.number) {
      S.tabTicket = selTicket.number;
      if (selTicket.status === 'question' || selTicket.status === 'running') S.currentTab = 'chat';
      else S.currentTab = keys.includes(S.tabSelected) ? S.tabSelected : 'chat';
    } else if (!keys.includes(S.currentTab)) S.currentTab = keys.includes(S.tabSelected) ? S.tabSelected : 'chat';
    activeKey = S.currentTab || 'chat';
    view.appendChild(buildThreadHeader(selTicket));
    view.appendChild(buildTracker(selTicket));
    view.appendChild(buildThreadTabBar(selTicket, activeKey));
  }
  const detailPane = h('section', { class: 'detail-pane', 'data-key': 'detail', 'aria-label': 'Ticket detail', tabindex: '-1' });
  if (S.missingTicket !== null) detailPane.appendChild(buildMissingDetail(S.missingTicket));
  else if (selTicket) { for (const panel of buildThreadPanels(selTicket, activeKey)) detailPane.appendChild(panel); }
  else detailPane.appendChild(buildEmptyDetail());
  view.appendChild(detailPane);
  if (selTicket) {
    const composer = buildComposer(selTicket);
    if (composer) view.appendChild(composer);
  }

  if (oldView.parentNode) patchNode(oldView, view);

  const shell = document.getElementById('app');
  if (shell) {
    if (shell.classList.contains('detail-open') !== !!S.detailOpen) shell.classList.toggle('detail-open', !!S.detailOpen);
    if (shell.classList.contains('view-admin')) shell.classList.remove('view-admin');
  }
  const mp = document.querySelector('.main-pane');
  if (mp && mp.classList.contains('is-admin')) mp.classList.remove('is-admin');

  const newDet = oldView === view ? oldDet : view.querySelector('.detail-pane');
  const paneNow = document.querySelector('.detail-pane');
  if (paneNow) {
    const chatTab = S.currentTab === 'chat';
    const saved = S.tabScroll[(S.tabTicket || '') + ':' + (S.currentTab || 'chat')];
    if (chatTab) {
      const wasBottom = oldChatBottom && oldTicket === S.tabTicket;
      if (!opts.preserve || !oldDet || opts.resetDetail || wasBottom || S.chatForceBottom) paneNow.scrollTop = paneNow.scrollHeight;
      else paneNow.scrollTop = detTop;
      S.chatForceBottom = false;
    } else if (opts.preserve && !opts.resetDetail && oldTicket === S.tabTicket) {
      paneNow.scrollTop = saved !== undefined ? saved : detTop;
    } else if (saved !== undefined) paneNow.scrollTop = saved;
    else paneNow.scrollTop = 0;
    if (!paneNow._chatBound) {
      paneNow._chatBound = true;
      paneNow.addEventListener('scroll', () => {
        if (S.currentTab === 'chat') {
          const atBottom = paneNow.scrollHeight - paneNow.scrollTop - paneNow.clientHeight < 40;
          S.chatAtBottom = atBottom;
          const latest = paneNow.querySelector('.chat-latest');
          if (latest) latest.hidden = atBottom;
        }
      }, { passive: true });
    }
    const latest = paneNow.querySelector('.chat-latest');
    if (latest) latest.hidden = S.currentTab !== 'chat' || paneNow.scrollHeight - paneNow.scrollTop - paneNow.clientHeight < 40;
  }

  if (opts.resetWindow) window.scrollTo(0, 0);
  else if (opts.preserve) window.scrollTo(0, winY);

  let focused = false;
  if (fk) {
    const el = document.querySelector('[data-focus="' + fk + '"]');
    if (el) {
      el.focus({ preventScroll: true });
      if (caret && el.tagName === 'INPUT' && typeof el.setSelectionRange === 'function') {
        try { el.setSelectionRange(caret[0], caret[1]); } catch {}
      }
      focused = true;
    }
  }
  if (!focused && fk) {
    if (focusInDetail && newDet) newDet.focus({ preventScroll: true });
    else if (focusInList && sideMain) sideMain.focus({ preventScroll: true });
  }

  const answerBox = view.querySelector('.answer-input');
  if (answerBox) autosizeAnswer(answerBox);
  if (selTicket && S.focusAnswerPending === selTicket.number) {
    S.focusAnswerPending = null;
    if (selTicket.can_answer === true && selTicket.status === 'question' && !isMobile()) {
      const box = view.querySelector('.answer-input');
      if (box) box.focus({ preventScroll: true });
    }
  }

  const liveVp = view.querySelector('.live-viewport');
  if (liveVp) {
    liveVp.scrollTop = S.output.autoFollow ? liveVp.scrollHeight : S.output.scrollTop;
    S.output.scrollTop = liveVp.scrollTop;
    liveVp.addEventListener('scroll', () => {
      S.output.scrollTop = liveVp.scrollTop;
      const bottom = liveVp.scrollHeight - liveVp.scrollTop - liveVp.clientHeight < 24;
      S.output.autoFollow = bottom;
      if (bottom) {
        S.output.newSincePause = false;
        const nb = view.querySelector('.live-new');
        if (nb) nb.hidden = true;
      }
    }, { passive: true });
  }

  updateChrome();
  tickLive();
  updateDocTitle();
  syncLive();
  updateLivePanelDom();
}

function renderLoadError() {
  const view = document.createElement('div');
  view.id = 'view';
  view.className = 'view admin-view';
  view.appendChild(h('div', { class: 'admin-error' },
    h('span', { class: 'empty-k', text: 'Connection' }),
    h('h1', { text: 'Could not load the inbox.' }),
    h('p', { text: 'The server did not answer. Try again.' }),
    h('button', { class: 'btn primary', type: 'button', 'data-action': 'reload' }, icon('retry'), h('span', { text: 'Try again' }))
  ));
  const old = document.getElementById('view');
  if (old) old.replaceWith(view);
  updateDocTitle();
}

/* ---------- routing and selection ---------- */

function parsePath() {
  const p = location.pathname;
  if (p === '/admin' || p.startsWith('/admin/')) return { route: 'admin', ticket: null, detail: false };
  const m = p.match(/^\/t\/(\d+)\/?$/);
  if (m) return { route: 'inbox', ticket: Number(m[1]), detail: true };
  return { route: 'inbox', ticket: null, detail: false };
}

function openTicket(n, push) {
  if (!findTicket(n)) return;
  S.missingTicket = null;
  S.selected = n;
  S.detailOpen = true;
  const opened = findTicket(n);
  if (opened && opened.status === 'question' && opened.can_answer === true) S.focusAnswerPending = n;
  if (push) {
    S.canGoBack = true;
    history.pushState({ fromInbox: true }, '', '/t/' + n);
  }
  renderInbox({ preserve: true, resetDetail: true, resetWindow: isMobile() });
  if (isMobile()) {
    const dp = document.querySelector('.detail-pane');
    if (dp) dp.focus({ preventScroll: true });
  }
  updateDocTitle();
  setSr('Ticket #' + n + ' opened. ' + (findTicket(n).title || ''));
}

function goBackToList() {
  if (S.canGoBack) {
    history.back();
    return;
  }
  history.pushState({}, '', '/');
  S.route = 'inbox';
  S.detailOpen = false;
  S.canGoBack = false;
  S.missingTicket = null;
  renderInbox({ preserve: true });
  updateNav();
  setSr('Back to the inbox list.');
}

function onQueryInput(value) {
  S.query = value;
  const vis = visibleTickets();
  S.missingTicket = null;
  if (S.selected === null || !vis.some((t) => t.number === S.selected)) {
    selectTicket(vis.length ? vis[0].number : null);
  }
  renderInbox({ preserve: true, resetList: true, resetDetail: true });
}

function setFilter(f) {
  if (S.route !== 'inbox' || S.detailOpen || location.pathname !== '/') {
    document.querySelector('.main-pane')?.classList.remove('is-admin');
    S.missingTicket = null;
    history.pushState({}, '', '/');
    S.route = 'inbox';
    S.detailOpen = false;
    S.canGoBack = false;
  }
  S.filter = 'all';
  if (f === 'merging') { S.mergingOpen = true; saveShelfState(); }
  else if (f === 'ci') { S.ciOpen = true; saveShelfState(); }
  else if (f === 'working') { S.workingOpen = true; saveShelfState(); }
  S.missingTicket = null;
  updateNav();
  renderInbox({ preserve: true, resetList: true, resetDetail: true });
  const label = f === 'merging' ? 'Merging' : f === 'ci' ? 'Waiting on CI' : f === 'working' ? 'Working' : f === 'done' ? 'Done' : 'Inbox';
  setSr('Showing ' + label + '.');
}

function navigateInbox() {
  if (S.route !== 'inbox' || location.pathname !== '/') {
    history.pushState({}, '', '/');
  }
  S.route = 'inbox';
  S.filter = 'all';
  S.detailOpen = false;
  S.canGoBack = false;
  S.missingTicket = null;
  if (S.selected === null || !findTicket(S.selected)) S.selected = pickDefault();
  document.querySelector('.main')?.classList.remove('is-admin');
  if (S.data) renderInbox({ preserve: true, resetWindow: isMobile() });
  updateNav();
  updateDocTitle();
}

async function navigateAdmin() {
  if (S.route === 'admin' && location.pathname === '/admin') return;
  S.returnTicket = (S.route === 'inbox' && S.selected !== null && (S.detailOpen || !isMobile())) ? S.selected : null;
  S.adminDirty = false;
  history.pushState({}, '', '/admin');
  S.route = 'admin';
  S.detailOpen = false;
  window.scrollTo(0, 0);
  updateNav();
  if (!S.settings) await loadSettings();
  renderAdmin();
}

function requestLeaveAdmin(target) {
  if (S.route !== 'admin') return false;
  const dest = target && target.ticket !== undefined ? target : { ticket: S.returnTicket };
  if (S.adminDirty) {
    S.discardTarget = dest;
    const bar = document.querySelector('.discard-bar');
    if (bar) {
      bar.hidden = false;
      const keep = bar.querySelector('[data-discard-cancel]');
      if (keep) keep.focus({ preventScroll: true });
    }
    return true;
  }
  performLeaveAdmin(dest);
  return true;
}

function performLeaveAdmin(dest) {
  const ticket = dest && dest.ticket !== null && dest.ticket !== undefined && findTicket(dest.ticket) ? Number(dest.ticket) : null;
  S.adminDirty = false;
  S.discardTarget = null;
  const bar = document.querySelector('.discard-bar');
  if (bar) bar.hidden = true;
  document.querySelector('.main')?.classList.remove('is-admin');
  const shell = document.getElementById('app');
  if (shell) shell.classList.remove('view-admin');
  S.route = 'inbox';
  if (ticket !== null) {
    S.selected = ticket;
    S.missingTicket = null;
    S.detailOpen = true;
    S.canGoBack = false;
    history.pushState({}, '', '/t/' + ticket);
    renderInbox({ preserve: true, resetDetail: true, resetWindow: isMobile() });
    updateNav();
    updateDocTitle();
  } else {
    navigateInbox();
  }
}

function onPopState() {
  const r = parsePath();
  if (r.route === 'admin') {
    S.route = 'admin';
    S.detailOpen = false;
    updateNav();
    if (!S.settings) loadSettings().then(renderAdmin);
    else renderAdmin();
    return;
  }
  S.route = 'inbox';
  S.canGoBack = false;
  document.querySelector('.main')?.classList.remove('is-admin');
  if (r.ticket !== null) {
    if (findTicket(r.ticket)) {
      S.missingTicket = null;
      S.selected = r.ticket;
    } else {
      S.missingTicket = r.ticket;
      if (S.selected === null) S.selected = pickDefault();
    }
    S.detailOpen = true;
  } else {
    S.detailOpen = false;
    S.missingTicket = null;
    if (S.selected === null || !findTicket(S.selected)) S.selected = pickDefault();
  }
  if (S.data) renderInboxSafe();
  updateNav();
}

function renderInboxSafe() {
  renderInbox({ preserve: true, resetWindow: false });
}

function moveSelection(delta) {
  if (S.route !== 'inbox' || !S.data) return;
  const vis = visibleTickets();
  if (!vis.length) return;
  let idx = vis.findIndex((t) => t.number === S.selected);
  if (idx === -1) idx = 0;
  const next = Math.max(0, Math.min(vis.length - 1, idx + delta));
  const t = vis[next];
  if (!t) return;
  selectTicket(t.number);
  if (t.status === 'question' && t.can_answer === true) S.focusAnswerPending = t.number;
  if (isMobile() && S.detailOpen) {
    renderInbox({ preserve: true, resetDetail: true, resetWindow: true });
    const dp = document.querySelector('.detail-pane');
    if (dp) dp.focus({ preventScroll: true });
    updateDocTitle();
    setSr('Ticket #' + t.number + '. ' + (STATUS_WORD[t.status] || t.status) + '. ' + (t.title || ''));
    return;
  }
  renderInbox({ preserve: true, resetDetail: true, reveal: t.number });
  const row = document.querySelector('[data-focus="row-' + t.number + '"]');
  if (row) {
    row.focus({ preventScroll: true });
    row.scrollIntoView({ block: 'nearest' });
  }
  setSr('Ticket #' + t.number + '. ' + (STATUS_WORD[t.status] || t.status) + '. ' + (t.title || ''));
}

/* ---------- actions (optimistic with rollback) ---------- */

async function doStop(n) {
  if (S.pending.has(n)) return;
  const t = findTicket(n);
  if (!t || !t.can_stop) return;
  const snapshot = { ...t };
  const now = Math.floor(Date.now() / 1000);
  S.pending.add(n);
  t.group = 'done';
  t.status = 'stopped';
  t.can_stop = false;
  t.can_retry = true;
  t.can_dismiss = false;
  t.ended_at = now;
  t.summary = 'Stopped by you. No PR was opened.';
  t.next = { text: 'Stopped by you. No PR was opened.', action: 'none', url: '' };
  t.updated_at = now;
  t.timeline = Array.isArray(t.timeline) ? t.timeline.concat([{ at: now, text: 'Stopped by you. No PR was opened.' }]) : [{ at: now, text: 'Stopped by you. No PR was opened.' }];
  renderInbox({ preserve: true });

  const res = await postAction('/api/stop?t=' + n);
  if (res.ok) {
    S.pending.delete(n);
    setSr('Stopped #' + n + '.');
    renderInboxSafe();
  } else {
    Object.assign(t, snapshot);
    S.pending.delete(n);
    renderInbox({ preserve: true });
    const msg = 'Could not stop #' + n + '. ' + (res.error || 'The server did not answer.');
    showToast(msg, 'error');
  }
}

async function doRetry(n) {
  if (S.pending.has(n)) return;
  const t = findTicket(n);
  if (!t || !t.can_retry) return;
  const snapshot = { ...t };
  const now = Math.floor(Date.now() / 1000);
  S.pending.add(n);
  t.status = 'queued';
  t.group = 'working';
  t.run = (Number(t.run) || 0) + 1;
  t.can_retry = false;
  t.can_stop = false;
  t.can_dismiss = false;
  t.started_at = null;
  t.created_at = now;
  t.ended_at = 0;
  t.stages = [];
  t.updated_at = now;
  t.summary = 'Retry queued. The result appears here when it finishes.';
  t.next = { text: 'Retry queued. The result appears here when it finishes.', action: 'none', url: '' };
  t.timeline = Array.isArray(t.timeline) ? t.timeline.concat([{ at: now, text: 'Retry queued by you' }]) : [{ at: now, text: 'Retry queued by you' }];
  renderInbox({ preserve: true });

  const res = await postAction('/api/retry?t=' + n);
  if (res.ok) {
    S.pending.delete(n);
    setSr('Retry queued for #' + n + '.');
    renderInboxSafe();
  } else {
    Object.assign(t, snapshot);
    S.pending.delete(n);
    renderInbox({ preserve: true });
    const msg = 'Could not retry #' + n + '. ' + (res.error || 'The server did not answer.');
    showToast(msg, 'error');
  }
}

function updateUndoBar() {
  const bar = document.getElementById('undo-bar');
  if (!bar) return;
  const count = S.clearBatch ? S.clearBatch.ids.size : 0;
  if (!count) { bar.hidden = true; return; }
  const txt = bar.querySelector('.undo-text');
  if (txt) txt.textContent = (S.clearBatch.verb || 'Cleared') + ' ' + count;
  bar.hidden = false;
}

function clearRows(nums, opts = {}) {
  if (isViewer()) return;
  if (!S.data) return;
  const ids = [];
  for (const raw of nums) {
    const n = Number(raw);
    if (!Number.isFinite(n) || isClearedHidden(n) || ids.includes(n)) continue;
    const t = findTicket(n);
    if (!t || t.can_dismiss === false) continue;
    ids.push(n);
  }
  if (!ids.length) return;
  const verb = opts.verb || 'Cleared';
  if (!S.clearBatch) S.clearBatch = { ids: new Set(), timer: null, verb };
  const batch = S.clearBatch;
  batch.verb = verb;
  for (const n of ids) {
    batch.ids.add(n);
    S.hiddenCleared.add(n);
    S.pending.add(n);
    S.rowErrors.delete(n);
  }
  let next = null;
  if (batch.timer) clearTimeout(batch.timer);
  batch.timer = setTimeout(() => { commitClearBatch(batch); }, 6000);
  updateUndoBar();
  setSr(verb + ' ' + ids.length + ' ' + (ids.length === 1 ? 'ticket' : 'tickets') + '. Undo for 6 seconds.');

  const ae = document.activeElement;
  const fromList = !ae || ae === document.body || !!(ae.closest && ae.closest('.list-pane'));
  const rowEls = ids.map((n) => document.querySelector('.row[data-ticket="' + n + '"]')).filter(Boolean);
  const finish = () => {
    S.clearAnimTimer = null;
    if ((S.route === 'inbox' || S.route === 'admin') && S.data) renderInbox({ preserve: true, resetDetail: true });
    if (next && fromList && !isMobile()) {
      const el = document.querySelector('[data-focus="row-' + next.number + '"]');
      if (el) el.focus({ preventScroll: true });
    }
  };
  if (S.clearAnimTimer) { clearTimeout(S.clearAnimTimer); S.clearAnimTimer = null; }
  if (!reducedMotion() && rowEls.length) {
    const maxDelay = rowEls.length > 1 ? Math.min((rowEls.length - 1) * 22, 220) : 0;
    rowEls.forEach((el, i) => {
      el.style.overflow = 'hidden';
      animateEl(el, [
        { height: el.getBoundingClientRect().height + 'px', opacity: 1 },
        { height: '0px', opacity: 0 }
      ], { duration: 180, delay: Math.min(i * 22, 220), easing: 'cubic-bezier(.2,.7,.3,1)', fill: 'forwards' });
    });
    S.clearAnimTimer = setTimeout(finish, 180 + maxDelay);
  } else {
    finish();
  }
}

function undoClear() {
  const batch = S.clearBatch;
  if (!batch) return;
  if (batch.timer) { clearTimeout(batch.timer); batch.timer = null; }
  if (S.clearAnimTimer) { clearTimeout(S.clearAnimTimer); S.clearAnimTimer = null; }
  const ids = Array.from(batch.ids);
  for (const n of ids) {
    S.hiddenCleared.delete(n);
    S.pending.delete(n);
  }
  S.clearBatch = null;
  updateUndoBar();
  if ((S.route === 'inbox' || S.route === 'admin') && S.data) renderInbox({ preserve: true, resetDetail: true });
  setSr('Restored ' + ids.length + ' ' + (ids.length === 1 ? 'ticket' : 'tickets') + '.');
}

async function commitClearBatch(batch) {
  if (!batch || S.clearBatch !== batch) return;
  if (batch.timer) { clearTimeout(batch.timer); batch.timer = null; }
  S.clearBatch = null;
  updateUndoBar();
  const ids = Array.from(batch.ids);
  const now = Math.floor(Date.now() / 1000);
  const results = await Promise.all(ids.map(async (n) => ({ n, res: await postAction('/tickets/' + n + '/dismiss') })));
  let failed = 0;
  for (const { n, res } of results) {
    const t = findTicket(n);
    if (res && res.ok) {
      if (t) {
        t.group = 'done';
        t.can_dismiss = false;
        t.updated_at = now;
        t.summary = 'Cleared by you.';
        t.next = { text: 'Cleared by you.', action: 'none', url: '' };
        t.timeline = Array.isArray(t.timeline) ? t.timeline.concat([{ at: now, text: 'Cleared by you' }]) : [{ at: now, text: 'Cleared by you' }];
      }
    } else {
      failed++;
      const reason = (res && res.error) || 'The server did not answer.';
      S.rowErrors.set(n, reason);
      showToast('Could not clear #' + n + '. ' + reason, 'error');
    }
    S.hiddenCleared.delete(n);
    S.pending.delete(n);
  }
  if ((S.route === 'inbox' || S.route === 'admin') && S.data) renderInbox({ preserve: true, resetDetail: true });
  if (failed) setAlert('Could not close ' + failed + ' ' + (failed === 1 ? 'ticket' : 'tickets') + '.');
  else setSr((batch.verb || 'Cleared') + ' ' + ids.length + '.');
}

function flushClearOnPageHide() {
  const batch = S.clearBatch;
  if (!batch || !batch.ids.size) return;
  if (batch.timer) { clearTimeout(batch.timer); batch.timer = null; }
  const ids = Array.from(batch.ids);
  S.clearBatch = null;
  for (const n of ids) {
    S.hiddenCleared.delete(n);
    S.pending.delete(n);
  }
  updateUndoBar();
  const csrf = (S.data && S.data.csrf) || '';
  for (const n of ids) {
    try {
      const body = new URLSearchParams();
      body.set('csrf', csrf);
      fetch('/tickets/' + n + '/dismiss', {
        method: 'POST', body, credentials: 'same-origin', keepalive: true,
        headers: { 'Accept': 'application/json' }
      });
    } catch {}
  }
}

function clearFinished() {
  const rows = (S.data ? S.data.tickets : []).filter((t) => {
    if (isClearedHidden(t.number) || t.can_dismiss === false) return false;
    if (!['failed', 'stopped', 'no_pr'].includes(t.status)) return false;
    if (Number(t.pr_number || 0) > 0 || t.pr_url) return false;
    if (t.status === 'pr_open' || t.status === 'waiting_ci' || t.status === 'merging') return false;
    return true;
  });
  if (rows.length) clearRows(rows.map((t) => t.number), { verb: 'Cleared' });
}

async function doDismiss(n) {
  if (S.pending.has(n)) return;
  const t = findTicket(n);
  if (!t || !t.can_dismiss) return;
  const snapshot = { ...t };
  const now = Math.floor(Date.now() / 1000);
  S.pending.add(n);
  t.group = 'done';
  t.can_dismiss = false;
  t.updated_at = now;
  t.summary = 'Cleared by you.';
  t.next = { text: 'Cleared by you.', action: 'none', url: '' };
  t.timeline = Array.isArray(t.timeline) ? t.timeline.concat([{ at: now, text: 'Cleared by you' }]) : [{ at: now, text: 'Cleared by you' }];
  renderInbox({ preserve: true });

  const res = await postAction('/tickets/' + n + '/dismiss');
  if (res.ok) {
    S.pending.delete(n);
    setSr('Cleared #' + n + '.');
    renderInboxSafe();
  } else {
    Object.assign(t, snapshot);
    S.pending.delete(n);
    renderInbox({ preserve: true });
    const msg = 'Could not clear #' + n + '. ' + (res.error || 'The server did not answer.');
    showToast(msg, 'error');
  }
}

async function doRunCi(n) {
  if (S.pending.has(n)) return;
  const t = findTicket(n);
  if (!t || !t.can_run_ci) return;
  const snapshot = { ...t };
  const now = Math.floor(Date.now() / 1000);
  S.pending.add(n);
  t.ci = 'requested';
  t.can_run_ci = false;
  t.updated_at = now;
  t.timeline = Array.isArray(t.timeline) ? t.timeline.concat([{ at: now, text: 'CI requested by you' }]) : [{ at: now, text: 'CI requested by you' }];
  renderInbox({ preserve: true });

  const res = await postAction('/tickets/' + n + '/run-ci');
  if (res.ok) {
    S.pending.delete(n);
    setSr('CI requested for #' + n + '.');
    renderInboxSafe();
  } else {
    Object.assign(t, snapshot);
    S.pending.delete(n);
    renderInbox({ preserve: true });
    const msg = 'Could not allow CI for #' + n + '. ' + (res.error || 'The server did not answer.');
    showToast(msg, 'error');
  }
}

async function doPauseToggle() {
  if (S.pausePending || !S.data) return;
  const wasPaused = !!S.data.paused;
  S.pausePending = true;
  S.data.paused = !wasPaused;
  updateChrome();
  renderInboxSafe();

  const res = await postAction(wasPaused ? '/api/resume' : '/api/pause');
  if (res.ok) {
    S.pausePending = false;
    updateChrome();
    setSr(S.data.paused ? 'New work paused.' : 'New work resumed.');
    renderInboxSafe();
  } else {
    S.data.paused = wasPaused;
    S.pausePending = false;
    updateChrome();
    renderInboxSafe();
    const msg = (wasPaused ? 'Could not resume new work. ' : 'Could not pause new work. ') + (res.error || 'The server did not answer.');
    showToast(msg, 'error');
  }
}

async function handleAction(action) {
  const kind = action.dataset.action;
  if (kind === 'stop') await doStop(Number(action.dataset.ticket));
  else if (kind === 'retry') await doRetry(Number(action.dataset.ticket));
  else if (kind === 'dismiss') {
    const n = Number(action.dataset.ticket);
    const t = findTicket(n);
    if (t && t.group === 'needs') clearRows([n]);
    else await doDismiss(n);
  }
  else if (kind === 'run-ci') await doRunCi(Number(action.dataset.ticket));
  else if (kind === 'open-search') openSearch();
  else if (kind === 'send-answer') await sendAnswer(Number(action.dataset.ticket));
  else if (kind === 'use-recommendation') {
    const n = Number(action.dataset.ticket);
    const t = findTicket(n);
    const ta = document.querySelector('.answer-input[data-focus="answer-' + n + '"]') || document.querySelector('.answer-input');
    if (t && ta && t.recommendation) {
      ta.value = t.recommendation;
      setDraft(n, ta.value);
      autosizeAnswer(ta);
      S.answerErrors.delete(n);
      removeAnswerErrorNode();
      ta.focus({ preventScroll: true });
    }
  }
  else if (kind === 'arm-merge') {
    const t = findTicket(Number(action.dataset.ticket));
    if (t) armMerge(t);
  } else if (kind === 'confirm-merge') {
    const t = findTicket(Number(action.dataset.ticket));
    if (t) await confirmMerge(t);
  } else if (kind === 'cancel-merge') {
    const n = Number(action.dataset.ticket);
    cancelMergeConfirm(false);
    renderInbox({ preserve: true });
    const btn = document.querySelector('[data-focus="merge-' + n + '"]');
    if (btn) btn.focus({ preventScroll: true });
  } else if (kind === 'merge-cancel') {
    await cancelMergeQueue(Number(action.dataset.ticket));
  } else if (kind === 'close-ticket') {
    clearRows([Number(action.dataset.ticket)], { verb: 'Closed', nextNeeds: true });
  } else if (kind === 'arm-close') {
    const t = findTicket(Number(action.dataset.ticket));
    if (t) armClose(t);
  } else if (kind === 'confirm-close') {
    const t = findTicket(Number(action.dataset.ticket));
    if (t) await confirmClose(t);
  } else if (kind === 'reopen') {
    await doReopen(Number(action.dataset.ticket));
  }
  else if (kind === 'chat-latest') { const det = document.querySelector('.detail-pane'); if (det) { det.scrollTop = det.scrollHeight; S.chatAtBottom = true; } return; }
  else if (kind === 'toggle-plan') {
    const body = document.getElementById(action.getAttribute('aria-controls') || '');
    if (body) {
      const open = body.classList.toggle('is-open');
      body.classList.toggle('is-folded', !open);
      action.setAttribute('aria-expanded', open ? 'true' : 'false');
      const label = action.querySelector('span');
      if (label) label.textContent = open ? 'Show less' : 'Show the whole plan';
    }
  }
  else if (kind === 'pause') await doPauseToggle();
  else if (kind === 'toggle-raw') {
    const line = action.closest('.work-line');
    if (line) {
      const n = Number(line.dataset.ticket || 0);
      const run = Number(line.dataset.workRun || 0);
      setRawOpen(n, run, !getRawOpen(n, run));
      updateLivePanelDom();
    } else {
      S.output.rawOpen = !S.output.rawOpen;
      updateLivePanelDom();
    }
  } else if (kind === 'live-newest') {
    S.output.autoFollow = true;
    S.output.newSincePause = false;
    const vp = document.querySelector('.live-viewport');
    if (vp) { vp.scrollTop = vp.scrollHeight; S.output.scrollTop = vp.scrollTop; }
    updateLivePanelDom();
  }
  else if (kind === 'reload') { const ok = await loadState({ initial: true, force: true }); if (ok) { S.detailOpen = parsePath().detail; renderInbox(); updateNav(); } }
  else if (kind === 'reload-settings') { await loadSettings(); renderAdmin(); }
}

/* ---------- admin ---------- */

async function loadSettings() {
  try {
    const res = await fetch('/api/settings', { credentials: 'same-origin', cache: 'no-store' });
    if (res.status === 401) { location.href = '/login'; return false; }
    if (!res.ok) throw new Error('Server answered ' + res.status);
    S.settings = await res.json();
    S.settingsError = null;
    return true;
  } catch (err) {
    S.settingsError = (err && err.message) || 'Network error';
    return false;
  }
}

function adminField(cfg) {
  const { name, label, value, hint, prefix, wide, inputmode } = cfg;
  const id = 'f-' + name;
  const wrap = h('div', { class: 'field' + (wide ? ' wide' : '') });
  wrap.appendChild(h('label', { for: id, text: label }));
  const iw = h('div', { class: 'input-wrap' });
  if (prefix) iw.appendChild(h('span', { class: 'prefix', text: prefix }));
  const input = h('input', {
    class: 'in' + (prefix ? ' has-prefix' : ''),
    id, name, type: 'text',
    value: value === null || value === undefined ? '' : String(value),
    inputmode: inputmode || null,
    autocomplete: 'off', spellcheck: 'false',
    'aria-describedby': (hint ? id + '-hint ' : '') + 'err-' + name
  });
  iw.appendChild(input);
  wrap.appendChild(iw);
  if (hint) wrap.appendChild(h('p', { class: 'hint', id: id + '-hint', text: hint }));
  wrap.appendChild(h('p', { class: 'field-error', id: 'err-' + name, 'data-err': name, hidden: true }));
  return wrap;
}

function personRow(person, index) {
  const row = h('div', { class: 'person' });
  row.appendChild(h('input', {
    class: 'in', type: 'text', value: person.github || '', placeholder: 'github-login',
    'data-person': 'github', 'aria-label': 'GitHub login for person ' + (index + 1),
    autocomplete: 'off', spellcheck: 'false', 'aria-describedby': 'err-people'
  }));
  row.appendChild(h('input', {
    type: 'hidden', value: person.chat || '', 'data-person': 'chat'
  }));
  const rm = h('button', { class: 'icon-btn danger', type: 'button', 'data-remove-person': '', 'aria-label': 'Remove person ' + (index + 1) }, icon('x'));
  row.appendChild(rm);
  return row;
}

function buildAdminSwitch(set, opts) {
  const { name, label, hint } = opts;
  const supported = Object.prototype.hasOwnProperty.call(set, name);
  const checked = supported ? set[name] === true : true;
  const id = 'f-' + name;
  const hintId = id + '-hint';
  const input = h('input', {
    class: 'switch-input', type: 'checkbox', role: 'switch', id, name,
    'aria-checked': checked ? 'true' : 'false', 'aria-describedby': hintId,
    checked: checked ? true : null, disabled: supported ? null : true,
    title: supported ? null : 'Coming in a few minutes'
  });
  input.addEventListener('change', () => {
    input.setAttribute('aria-checked', input.checked ? 'true' : 'false');
    markDirty();
  });
  input.addEventListener('keydown', (e) => {
    if (e.key !== 'Enter' || input.disabled) return;
    e.preventDefault();
    input.checked = !input.checked;
    input.dispatchEvent(new Event('change', { bubbles: true }));
  });
  return h('div', { class: 'field wide switch-field' },
    h('label', { class: 'switch-row', for: id, title: supported ? null : 'Coming in a few minutes' },
      input,
      h('span', { class: 'switch-track', 'aria-hidden': 'true' }, h('span', { class: 'switch-thumb' })),
      h('span', { class: 'switch-text', text: label })
    ),
    h('p', { class: 'hint', id: hintId, text: hint })
  );
}

function buildUpdatePrsField(set) {
  const supported = Object.prototype.hasOwnProperty.call(set, 'update_prs');
  const branch = baseBranch();
  const current = supported
    ? (set.update_prs === 'always' ? 'always' : 'when_needed')
    : (set.auto_update === false ? 'when_needed' : 'always');
  const options = [
    { value: 'when_needed', label: 'Only when needed', hint: 'GitHub merges branches that are behind. Conflicts wait for your click.' },
    { value: 'always', label: 'Always', hint: 'Keep every open PR updated with main. Runs CI each time.' }
  ];
  const group = h('div', { class: 'choice-group', role: 'radiogroup', 'aria-label': 'Keep open PRs up to date with ' + branch });
  for (const opt of options) {
    const id = 'f-update_prs-' + opt.value;
    const input = h('input', {
      class: 'choice-input', type: 'radio', name: 'update_prs', id, value: opt.value,
      checked: current === opt.value ? true : null,
      disabled: supported ? null : true,
      title: supported ? null : 'Coming in a few minutes'
    });
    input.addEventListener('change', markDirty);
    group.appendChild(h('label', { class: 'choice-card', for: id, title: supported ? null : 'Coming in a few minutes' },
      input,
      h('span', { class: 'choice-radio', 'aria-hidden': 'true' }),
      h('span', { class: 'choice-text' },
        h('span', { class: 'choice-label', text: opt.label }),
        h('span', { class: 'choice-hint', text: opt.hint })
      )
    ));
  }
  return h('div', { class: 'field wide update-prs-field' },
    h('span', { class: 'col-label', text: 'Keep open PRs up to date with ' + branch }),
    group
  );
}

function buildAutoCiField(set) {
  return buildAdminSwitch(set, {
    name: 'auto_ci',
    label: 'Run CI and fix failures',
    hint: 'Start CI by itself, wait for it, and send the agent back in if it fails. CI runs code the agent wrote, so leave this off if CI can reach secrets.'
  });
}

function buildAdminView() {
  const set = S.settings;
  const form = h('form', { id: 'settings-form', novalidate: true });

  const summary = h('p', { class: 'form-summary', id: 'form-summary', role: 'alert', hidden: true });
  form.appendChild(summary);

  // Repository
  const secRepo = h('section', { class: 'form-sec' },
    h('div', { class: 'form-sec-head' },
      h('h2', { class: 'sec-label', text: 'Repository' }),
      h('p', { text: 'Where work starts and where results land.' })
    ),
    h('div', { class: 'form-grid' },
      h('div', { class: 'field wide' },
        h('span', { class: 'col-label', text: 'Repo' }),
        h('div', { class: 'fixed-value', 'data-admin-repo': '', text: set.repo }),
        h('p', { class: 'hint', text: 'Set at install.' })
      ),
      adminField({ name: 'label', label: 'Label that starts work', value: set.label, hint: 'Adding this label to a ticket starts a run.', wide: true })
    )
  );
  form.appendChild(secRepo);

  // Models
  form.appendChild(h('section', { class: 'form-sec' },
    h('div', { class: 'form-sec-head' },
      h('h2', { class: 'sec-label', text: 'Models' }),
      h('p', { text: 'Two levels, each on the work it suits.' })
    ),
    h('div', { class: 'form-grid' },
      adminField({ name: 'planner_model', label: 'Planner model', value: set.planner_model, hint: 'Reads the ticket, plans the change and asks any question.' }),
      adminField({ name: 'implementer_model', label: 'Implementer model', value: set.implementer_model, hint: 'Writes the patch and runs the checks.' })
    )
  ));

  // Limits
  form.appendChild(h('section', { class: 'form-sec' },
    h('div', { class: 'form-sec-head' },
      h('h2', { class: 'sec-label', text: 'Limits' }),
      h('p', { text: 'Spending and concurrency caps.' })
    ),
    h('div', { class: 'form-grid' },
      adminField({ name: 'spend_limit_usd', label: 'Spending limit per ticket', value: set.spend_limit_usd, prefix: '$', inputmode: 'decimal', hint: 'A run stops at this limit. It must be above zero.' }),
      adminField({ name: 'max_concurrent', label: 'Tickets at once', value: set.max_concurrent, inputmode: 'numeric', hint: 'Other labelled tickets wait in the queue.' })
    )
  ));

  // Pull requests
  form.appendChild(h('section', { class: 'form-sec' },
    h('div', { class: 'form-sec-head' },
      h('h2', { class: 'sec-label', text: 'Pull requests' }),
      h('p', { text: 'How open pull requests stay current.' })
    ),
    h('div', { class: 'form-grid' }, buildUpdatePrsField(set), buildAutoCiField(set))
  ));

  // People
  const peopleWrap = h('div', { class: 'people' },
    h('div', { class: 'person-head', 'aria-hidden': 'true' }, h('span', { text: 'GitHub login' }), h('span'))
  );
  const people = Array.isArray(set.people) ? set.people : [];
  people.forEach((p, i) => peopleWrap.appendChild(personRow(p, i)));
  const secPeople = h('section', { class: 'form-sec' },
    h('div', { class: 'form-sec-head' },
      h('h2', { class: 'sec-label', text: 'People' }),
      h('p', { text: 'Only these people can start or answer work.' })
    ),
    peopleWrap,
    h('div', { class: 'people-foot' },
      h('button', { class: 'btn sm', type: 'button', 'data-add-person': '' }, icon('plus'), h('span', { text: 'Add person' })),
      h('span', { class: 'hint', text: 'One GitHub login per person.' })
    ),
    h('p', { class: 'field-error', id: 'err-people', 'data-err': 'people', hidden: true })
  );
  form.appendChild(secPeople);

  // Workflow
  const workflowText = typeof set.workflow === 'string' ? set.workflow : ((S.settings && typeof S.settings.workflow === 'string') ? S.settings.workflow : '');
  const wfSteps = Array.isArray(set.workflow_steps) ? set.workflow_steps.filter((st) => st && typeof st === 'object') : [];
  const wfError = typeof set.workflow_error === 'string' ? set.workflow_error.trim() : '';
  const wfUnused = Array.isArray(set.workflow_unused) ? set.workflow_unused.filter((k) => typeof k === 'string' && k.trim()) : [];
  const wfBase = String(set.base_branch || baseBranch() || 'main').trim() || 'main';
  const wfRepo = String(set.repo || (S.data && S.data.repo) || '').replace(/^\/+|\/+$/g, '');
  const wfEdit = wfRepo ? h('a', {
    class: 'btn sm wf-edit-btn', href: 'https://github.com/' + wfRepo + '/edit/' + wfBase + '/tiny-factory.yaml',
    target: '_blank', rel: 'noopener noreferrer'
  }, icon('external', 14), h('span', { text: 'Edit on GitHub' })) : null;
  const wfHead = h('div', { class: 'form-sec-head' },
    h('h2', { class: 'sec-label', text: 'Workflow' }),
    wfEdit
  );
  const wfBody = [];
  if (wfError) wfBody.push(h('p', { class: 'wf-error', role: 'alert', text: wfError }));
  if (wfSteps.length) {
    const list = h('ol', { class: 'wf-steps' });
    wfSteps.forEach((st, i) => {
      const name = String(st.name || st.key || 'Step');
      const doText = typeof st.do === 'string' ? st.do.trim() : '';
      const sum = h('summary', null,
        h('span', { class: 'wf-step-num', text: String(i + 1) + '.' }),
        h('span', { class: 'wf-step-name', text: name }),
        st.read_only ? h('span', { class: 'wf-tag', text: 'read only' }) : null
      );
      const inner = doText ? [h('p', { class: 'wf-step-do', text: doText })] : [h('p', { class: 'wf-step-do wf-step-do-empty', text: 'No details.' })];
      list.appendChild(h('li', { class: 'wf-step' }, h('details', { class: 'wf-step-fold' }, sum, ...inner)));
    });
    list.appendChild(h('li', { class: 'wf-step wf-step-check' },
      h('div', { class: 'wf-step-static' },
        h('span', { class: 'wf-step-num', text: String(wfSteps.length + 1) + '.' }),
        h('span', { class: 'wf-step-name', text: 'Check' }),
        h('span', { class: 'wf-tag wf-tag-factory', text: 'run by the factory' })
      )
    ));
    wfBody.push(list);
  } else if (!workflowText) {
    wfBody.push(h('p', { class: 'wf-empty', text: 'No tiny-factory.yaml file yet. The built-in steps are Plan, Implement, Check.' }));
  }
  if (wfUnused.length) {
    wfBody.push(h('p', { class: 'wf-unused', text: wfUnused.map((k) => k + ' is not used yet').join(', ') }));
  }
  if (workflowText) {
    wfBody.push(h('details', { class: 'wf-raw' },
      h('summary', { text: 'tiny-factory.yaml' }),
      h('div', { class: 'code-box' }, h('pre', { text: workflowText }))
    ));
  }
  const wfSection = h('section', { class: 'form-sec' },
    wfHead,
    h('p', { class: 'hint wf-help', text: 'New runs use the file as it is on the default branch. Runs already started keep theirs.' }),
    ...wfBody
  );
  form.appendChild(wfSection);

  form.appendChild(h('div', { class: 'form-foot' },
    h('span', { class: 'save-state', text: 'No unsaved changes' }),
    h('span', { class: 'spacer' }),
    h('a', { class: 'btn', href: '/', 'data-go': 'inbox' }, h('span', { text: 'Back to inbox' }))
  ));

  form.addEventListener('submit', onSaveSettings);
  return form;
}

function renderAdmin() {
  S.route = 'admin';
  syncLive();
  updateChrome();
  updateNav();
  renderInbox({ preserve: true });
  const view = document.createElement('div');
  view.id = 'view';
  view.className = 'view admin-view';
  const main = document.querySelector('.main-pane');
  if (main) main.classList.add('is-admin');
  const shell = document.getElementById('app');
  if (shell) {
    shell.classList.remove('detail-open');
    shell.classList.add('view-admin');
  }

  if (!S.settings) {
    view.appendChild(h('div', { class: 'admin-error' },
      h('span', { class: 'empty-k', text: 'Settings' }),
      h('h1', { text: 'Could not load settings.' }),
      h('p', { text: 'The server did not answer. Nothing here has been changed.' }),
      h('button', { class: 'btn primary', type: 'button', 'data-action': 'reload-settings' }, icon('retry'), h('span', { text: 'Try again' }))
    ));
    const old = document.getElementById('view');
    if (old && old.parentNode) patchNode(old, view); else { const v = document.getElementById('view'); if (v && v.parentNode) v.replaceWith(view); }
    updateDocTitle();
    return;
  }

  const set = S.settings;
  const saveBtn = h('button', { class: 'btn primary admin-save', type: 'submit', form: 'settings-form', 'data-focus': 'save-btn', hidden: true },
    icon('check'), h('span', { class: 'js-save-label', text: 'Save changes' }));
  const head = h('div', { class: 'thread-head-wrap admin-head-wrap' },
    h('header', { class: 'thread-head admin-head' },
      h('a', { class: 'back admin-back', href: '/', 'data-go': 'inbox', 'data-focus': 'admin-back' }, icon('arrowLeft'), h('span', { text: 'Back' })),
      h('div', { class: 'thread-head-main' },
        h('div', { class: 'thread-head-top' }, h('h1', { class: 'thread-title', text: 'Admin' })),
        h('div', { class: 'det-meta' },
          'admin / ',
          h('span', { 'data-repo': '', text: (S.data && S.data.repo) || set.repo }),
          h('span', { class: 'sep', text: '·' }),
          h('span', { text: 'Changes apply to new runs.' })
        )
      ),
      h('div', { class: 'thread-actions admin-actions' }, saveBtn)
    )
  );
  const discard = h('div', { class: 'discard-bar', role: 'alertdialog', 'aria-label': 'Discard changes', hidden: true },
    h('span', { class: 'discard-text', text: 'Discard changes?' }),
    h('button', { class: 'btn sm danger', type: 'button', 'data-discard-confirm': 'true' }, h('span', { text: 'Discard' })),
    h('button', { class: 'btn sm', type: 'button', 'data-discard-cancel': 'true' }, h('span', { text: 'Keep editing' }))
  );
  view.appendChild(head);
  view.appendChild(discard);
  view.appendChild(h('div', { class: 'admin-wrap' }, buildAdminView()));

  const old = document.getElementById('view');
  if (old && old.parentNode) patchNode(old, view);
  markClean();
  updateDocTitle();
  updateChrome();
}

function markDirty() {
  if (S.route !== 'admin') return;
  S.adminDirty = true;
  const el = document.querySelector('.save-state');
  if (el) { el.textContent = 'Unsaved changes'; el.classList.add('is-dirty'); }
  const save = document.querySelector('.admin-save');
  if (save) save.hidden = false;
}

function markClean(text) {
  S.adminDirty = false;
  const el = document.querySelector('.save-state');
  if (el) { el.textContent = text || 'No unsaved changes'; el.classList.remove('is-dirty'); }
  const save = document.querySelector('.admin-save');
  if (save) save.hidden = true;
  const bar = document.querySelector('.discard-bar');
  if (bar) bar.hidden = true;
  S.discardTarget = null;
}

function clearFormErrors(form) {
  form.querySelectorAll('.field-error').forEach((el) => { el.hidden = true; el.textContent = ''; });
  form.querySelectorAll('[aria-invalid="true"]').forEach((el) => el.removeAttribute('aria-invalid'));
  const summary = form.querySelector('#form-summary');
  if (summary) { summary.hidden = true; summary.textContent = ''; }
}

function showFormErrors(form, fields, topError) {
  const entries = Object.entries(fields || {});
  for (const [name, msg] of entries) {
    const slot = form.querySelector('[data-err="' + name + '"]');
    if (slot) { slot.textContent = msg; slot.hidden = false; }
    if (name === 'people') {
      form.querySelectorAll('[data-person]').forEach((el) => el.setAttribute('aria-invalid', 'true'));
    } else {
      form.querySelectorAll('[name="' + name + '"]').forEach((el) => el.setAttribute('aria-invalid', 'true'));
    }
  }
  const summary = form.querySelector('#form-summary');
  if (summary) {
    summary.textContent = topError || 'Check the fields marked below.';
    summary.hidden = false;
  }
  const first = form.querySelector('[aria-invalid="true"]') || (entries.some(([n]) => n === 'people') ? form.querySelector('[data-add-person]') : null);
  if (first) first.focus();
}

async function onSaveSettings(e) {
  e.preventDefault();
  const form = e.currentTarget;
  if (S.saving) return;
  clearFormErrors(form);
  S.saving = true;
  const saveBtn = document.querySelector('[data-focus="save-btn"]');
  const saveLabel = saveBtn ? saveBtn.querySelector('.js-save-label') : null;
  if (saveBtn) saveBtn.disabled = true;
  if (saveLabel) saveLabel.textContent = 'Saving…';

  const val = (name) => {
    const el = form.elements[name];
    return el ? String(el.value).trim() : '';
  };
  const people = Array.from(form.querySelectorAll('.person')).map((row) => ({
    github: row.querySelector('[data-person="github"]').value.trim(),
    chat: row.querySelector('[data-person="chat"]').value.trim()
  })).filter((p) => p.github || p.chat);

  const params = new URLSearchParams();
  params.set('csrf', (S.data && S.data.csrf) || '');
  params.set('repo', (S.settings && S.settings.repo) || '');
  const savedChannel = (S.settings && S.settings.channel) || '';
  for (const name of ['label', 'planner_model', 'implementer_model', 'spend_limit_usd', 'max_concurrent']) {
    params.set(name, val(name));
  }
  params.set('channel', form.elements['channel'] ? val('channel') : savedChannel);
  const hasUpdatePrs = Object.prototype.hasOwnProperty.call(S.settings || {}, 'update_prs');
  const updatePrsInput = form.querySelector('input[name="update_prs"]:checked');
  const updatePrsVal = updatePrsInput && updatePrsInput.value === 'always' ? 'always' : 'when_needed';
  if (hasUpdatePrs) params.set('update_prs', updatePrsVal);
  else if (S.settings && Object.prototype.hasOwnProperty.call(S.settings, 'auto_update')) {
    params.set('auto_update', S.settings.auto_update ? 'true' : 'false');
  }
  const autoCiInput = form.elements['auto_ci'];
  const hasAutoCi = Object.prototype.hasOwnProperty.call(S.settings || {}, 'auto_ci');
  const autoCiVal = autoCiInput ? !!autoCiInput.checked : false;
  if (hasAutoCi) params.set('auto_ci', autoCiVal ? 'true' : 'false');
  params.set('people', people.map((p) => p.github + ', ' + p.chat).join('\n'));

  const res = await postAction('/api/settings', params);
  S.saving = false;
  if (saveBtn) saveBtn.disabled = false;
  if (saveLabel) saveLabel.textContent = 'Save changes';

  if (res.ok) {
    const nextSettings = {
      ...(S.settings || {}),
      repo: (S.settings && S.settings.repo) || '', label: val('label'), channel: form.elements['channel'] ? val('channel') : savedChannel,
      planner_model: val('planner_model'), implementer_model: val('implementer_model'),
      spend_limit_usd: Number(val('spend_limit_usd')), max_concurrent: Number(val('max_concurrent')),
      people
    };
    if (hasUpdatePrs) nextSettings.update_prs = updatePrsVal;
    if (hasAutoCi) nextSettings.auto_ci = autoCiVal;
    S.settings = nextSettings;
    markClean('Saved · ' + fmtTime(Date.now() / 1000));
    setSr('Settings saved.');
    showToast('Settings saved.');
    renderInboxSafe();
    updateChrome();
  } else {
    showFormErrors(form, res.fields || {}, res.error);
    setAlert(res.error || 'Could not save settings.');
    if (!res.fields || !Object.keys(res.fields).length) {
      showToast('Could not save settings. ' + (res.error || 'The server did not answer.'), 'error');
    }
  }
}

/* ---------- events ---------- */

function isModifiedClick(e) {
  return e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || (e.button !== undefined && e.button !== 0);
}

function bindEvents() {
  document.addEventListener('click', (e) => {
    if (S.mergeErrors.size) {
      S.mergeErrors.clear();
      document.querySelectorAll('.merge-message').forEach((el) => {
        const line = el.parentElement;
        el.remove();
        if (line && line.classList.contains('thread-head-line') && !line.children.length) {
          const sub = line.parentElement;
          if (sub) sub.remove();
        }
      });
    }
    const pausedPill = e.target.closest('.pill');
    if (pausedPill && S.data && S.data.paused) { e.preventDefault(); doPauseToggle(); return; }
    if (S.closeConfirm && !e.target.closest('.close-btn')) {
      cancelCloseConfirm(false);
      window.setTimeout(() => { if (S.route === 'inbox' && S.data && !S.closeConfirm && document.querySelector('[data-action="confirm-close"]')) renderInbox({ preserve: true }); }, 0);
    }
    if (S.mergeConfirm && !e.target.closest('.merge-btn')) {
      cancelMergeConfirm(false);
      window.setTimeout(() => {
        if (S.route === 'inbox' && S.data && !S.mergeConfirm && document.querySelector('[data-action="confirm-merge"]')) {
          renderInbox({ preserve: true });
        }
      }, 0);
    }
    const themeToggle = e.target.closest('[data-theme-toggle]');
    if (themeToggle) {
      e.preventDefault();
      if (S.themeMenuOpen) closeThemeMenu();
      else openThemeMenu();
      return;
    }
    if (S.themeMenuOpen && !e.target.closest('.theme-pick')) closeThemeMenu();
    const go = e.target.closest('[data-go]');
    if (go && !isModifiedClick(e)) {
      e.preventDefault();
      if (go.dataset.go === 'admin') {
        if (S.route === 'admin') requestLeaveAdmin(); else navigateAdmin();
      } else if (S.route === 'admin') {
        requestLeaveAdmin({ ticket: S.returnTicket });
      } else {
        navigateInbox();
      }
      return;
    }
    if (e.target.closest('[data-discard-cancel]')) {
      e.preventDefault();
      const bar = document.querySelector('.discard-bar');
      if (bar) bar.hidden = true;
      S.discardTarget = null;
      return;
    }
    if (e.target.closest('[data-discard-confirm]')) {
      e.preventDefault();
      performLeaveAdmin(S.discardTarget || { ticket: S.returnTicket });
      return;
    }
    if (e.target.closest('[data-undo-clear]')) { e.preventDefault(); undoClear(); return; }
    if (e.target.closest('[data-logout]')) {
      e.preventDefault();
      const lf = document.querySelector('.logout-form');
      if (lf) lf.submit();
      return;
    }
    const shelfMore = e.target.closest('[data-shelf-more]');
    if (shelfMore) {
      e.preventDefault();
      S.shelfExpanded = shelfMore.dataset.shelfMore;
      renderInbox({ preserve: true });
      return;
    }
    const shelfToggle = e.target.closest('[data-shelf-toggle]');
    if (shelfToggle) {
      e.preventDefault();
      const key = shelfToggle.dataset.shelfToggle;
      if (key === 'done') return;
      if (key === 'merging') S.mergingOpen = S.mergingOpen === false ? true : false;
      else if (key === 'ci') S.ciOpen = S.ciOpen === false ? true : false;
      else if (key === 'working') S.workingOpen = S.workingOpen === false ? true : false;
      if (S.shelfExpanded === key) S.shelfExpanded = null;
      saveShelfState();
      renderInbox({ preserve: true });
      return;
    }
    const grpToggle = e.target.closest('[data-group-toggle]');
    if (grpToggle) {
      e.preventDefault();
      if (grpToggle.dataset.groupToggle === 'done') S.doneOpen = !S.doneOpen;
      renderInbox({ preserve: true });
      return;
    }
    const row = e.target.closest('.row');
    if (row && !isModifiedClick(e)) {
      e.preventDefault();
      if (S.route === 'admin') requestLeaveAdmin({ ticket: Number(row.dataset.ticket) });
      else openTicket(Number(row.dataset.ticket), true);
      return;
    }
    const back = e.target.closest('.back');
    if (back && !isModifiedClick(e)) {
      e.preventDefault();
      goBackToList();
      return;
    }
    const filterBtn = e.target.closest('[data-filter]');
    if (filterBtn) { setFilter(filterBtn.dataset.filter); return; }
    const navFilter = e.target.closest('[data-nav-filter]');
    if (navFilter) { setFilter(navFilter.dataset.navFilter); return; }
    if (e.target.closest('[data-toast-close]')) { hideToast(); return; }
    const addPerson = e.target.closest('[data-add-person]');
    if (addPerson) {
      const people = document.querySelector('.people');
      if (people) {
        const count = people.querySelectorAll('.person').length;
        const row = personRow({ github: '', chat: '' }, count);
        people.appendChild(row);
        const first = row.querySelector('input');
        if (first) first.focus();
        markDirty();
      }
      return;
    }
    const removePerson = e.target.closest('[data-remove-person]');
    if (removePerson) {
      const row = removePerson.closest('.person');
      if (row) {
        const parent = row.parentElement;
        row.remove();
        const next = parent ? parent.querySelector('.person input') : null;
        if (next) next.focus();
        markDirty();
      }
      return;
    }
    const workToggle = e.target.closest('.work-toggle');
    if (workToggle) {
      e.preventDefault();
      const line = workToggle.closest('.work-line');
      const n = line ? Number(line.dataset.ticket) : 0;
      const run = line ? Number(line.dataset.workRun) : 0;
      const open = workToggle.getAttribute('aria-expanded') !== 'true';
      setWorkOpen(n, run, open);
      applyWorkOpen(n, run, open);
      return;
    }
    const tabBtn = e.target.closest('.tab-bar [role="tab"]');
    if (tabBtn) { e.preventDefault(); selectThreadTab(tabBtn.dataset.tab, false); return; }
    const mineBtn = e.target.closest('[data-mine]');
    if (mineBtn) {
      e.preventDefault();
      S.mineOnly = mineBtn.dataset.mine === 'mine';
      themeStorageSet(MINE_KEY, S.mineOnly ? '1' : '0');
      renderInbox({ preserve: true });
      return;
    }
    const action = e.target.closest('[data-action]');
    if (action) { handleAction(action); return; }
  });

  document.addEventListener('toggle', (e) => {
    const d = e.target;
    if (d && d.matches && d.matches('details[data-fold]')) setFoldOpen(d.dataset.fold, d.open);
  }, true);

  document.addEventListener('input', (e) => {
    if (e.target.matches && e.target.matches('[data-focus="list-search"]')) {
      onQueryInput(e.target.value);
      return;
    }
    const form = e.target.closest ? e.target.closest('#settings-form') : null;
    if (!form) return;
    markDirty();
    if (e.target.getAttribute('aria-invalid') === 'true') {
      e.target.removeAttribute('aria-invalid');
      const name = e.target.name || (e.target.dataset.person ? 'people' : null);
      if (name) {
        const slot = form.querySelector('[data-err="' + name + '"]');
        if (slot) { slot.hidden = true; slot.textContent = ''; }
      }
      const summary = form.querySelector('#form-summary');
      if (summary) { summary.hidden = true; summary.textContent = ''; }
    }
  });

  document.addEventListener('keydown', (e) => {
    const t = e.target;
    const inField = !!(t && t.closest && t.closest('input, textarea, select, [contenteditable="true"]'));
    const inSearch = !!(t && t.matches && t.matches('[data-focus="list-search"]'));
    const tabEl = t && t.closest ? t.closest('.tab-bar [role="tab"]') : null;
    if (tabEl && ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End'].includes(e.key)) {
      const all = Array.from(document.querySelectorAll('.tab-bar [role="tab"]'));
      const idx = all.indexOf(tabEl);
      let next = idx;
      if (e.key === 'Home') next = 0;
      else if (e.key === 'End') next = all.length - 1;
      else if (e.key === 'ArrowRight' || e.key === 'ArrowDown') next = (idx + 1) % all.length;
      else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') next = (idx - 1 + all.length) % all.length;
      if (all[next]) { e.preventDefault(); selectThreadTab(all[next].dataset.tab, true); }
      return;
    }
    if ((e.ctrlKey || e.metaKey) && !e.altKey && (e.key === 'k' || e.key === 'K')) {
      e.preventDefault();
      if (S.route === 'admin') { requestLeaveAdmin(); return; }
      if (S.quick.open) closeQuick(); else openQuick();
      return;
    }
    if ((e.ctrlKey || e.metaKey) && !e.altKey && (e.key === 'b' || e.key === 'B')) {
      e.preventDefault();
      toggleSidebar();
      return;
    }
    if (S.quick.open) { handleQuickKey(e); return; }
    if (e.key === '/' && !inField && !e.metaKey && !e.ctrlKey && !e.altKey) {
      e.preventDefault();
      openQuick();
      return;
    }
    if (S.themeMenuOpen && e.key === 'Escape') {
      e.preventDefault();
      closeThemeMenu();
      const btn = document.querySelector('[data-theme-toggle]');
      if (btn) btn.focus();
      return;
    }
    if (S.closeConfirm && e.key === 'Escape') {
      e.preventDefault();
      const n = S.closeConfirm.ticket;
      cancelCloseConfirm(false);
      renderInbox({ preserve: true });
      const btn = document.querySelector('[data-focus="close-' + n + '"]');
      if (btn) btn.focus({ preventScroll: true });
      return;
    }
    if (S.mergeConfirm && e.key === 'Escape') {
      e.preventDefault();
      const n = S.mergeConfirm.ticket;
      cancelMergeConfirm(false);
      renderInbox({ preserve: true });
      const btn = document.querySelector('[data-focus="merge-' + n + '"]');
      if (btn) btn.focus({ preventScroll: true });
      return;
    }
    if ((e.key === '[' || e.key === ']') && !inField && !e.metaKey && !e.ctrlKey && !e.altKey) {
      e.preventDefault();
      stepTheme(e.key === ']' ? 1 : -1);
      return;
    }
    if (S.route === 'admin' && e.key === 'Escape') {
      const bar = document.querySelector('.discard-bar');
      if (bar && !bar.hidden) { e.preventDefault(); bar.hidden = true; S.discardTarget = null; return; }
      if (inField) { e.preventDefault(); t.blur(); return; }
      e.preventDefault();
      requestLeaveAdmin();
      return;
    }
    if (e.key === 'Escape') {
      const toast = document.getElementById('toast');
      if (toast && !toast.hidden) { hideToast(); return; }
      if (inSearch) {
        if (S.query) { e.preventDefault(); t.value = ''; onQueryInput(''); }
        else { e.preventDefault(); S.searchOpen = false; renderInbox({ preserve: true }); }
        return;
      }
      if (S.route === 'inbox' && isMobile() && S.detailOpen) { e.preventDefault(); goBackToList(); return; }
    }
    if (S.route !== 'inbox' || !S.data) return;
    if (inSearch) {
      if (e.key === 'Enter' && S.selected !== null) { e.preventDefault(); openTicket(S.selected, true); }
      return;
    }
    if (inField) return;
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    if (e.key === 'j' || e.key === 'ArrowDown') { e.preventDefault(); moveSelection(1); }
    else if (e.key === 'k' || e.key === 'ArrowUp') { e.preventDefault(); moveSelection(-1); }
    else if (e.key === 'e') {
      const sel = S.selected !== null ? findTicket(S.selected) : null;
      if (sel && sel.group === 'needs' && sel.can_dismiss !== false && !isClearedHidden(sel.number)) {
        e.preventDefault();
        clearRows([sel.number]);
      }
    }
  });

  window.addEventListener('popstate', onPopState);
  window.addEventListener('pagehide', flushClearOnPageHide);

  window.addEventListener('resize', () => {
    const side = document.getElementById('side-main');
    if (side && side.onscroll) side.onscroll();
    S.trackers.forEach((el) => layoutTracker(el));
  });
  window.matchMedia('(max-width: 859px)').addEventListener('change', () => {
    S.trackers.forEach((el) => layoutTracker(el));
    if (S.route !== 'inbox' || !S.data) return;
    renderInboxSafe();
  });
}

/* ---------- boot ---------- */

async function init() {
  initThemeUI();
  initQuickUI();
  initShellIcons();
  initShellUI();
  loadShelfState();
  loadFolds();
  loadWorkOpen();
  S.tabSelected = themeStorageGet(TAB_KEY) || 'chat';
  S.mineOnly = themeStorageGet(MINE_KEY) === '1';
  bindEvents();
  const r = parsePath();
  S.route = r.route;

  if (r.route === 'admin') {
    updateNav();
    if (!await loadState({ initial: true })) return renderLoadError();
    if (S.data.role !== 'admin') return navigateInbox();
    await loadSettings();
    renderAdmin();
  } else {
    const ok = await loadState({ initial: true });
    if (ok && S.data.role === 'admin') await loadSettings();
    if (ok && S.data) {
      S.detailOpen = !!r.detail;
      if (r.ticket !== null) {
        if (findTicket(r.ticket)) { S.selected = r.ticket; S.missingTicket = null; }
        else { S.missingTicket = r.ticket; S.selected = pickDefault(); }
      } else {
        S.selected = pickDefault();
        S.missingTicket = null;
      }
      const initTicket = S.selected !== null ? findTicket(S.selected) : null;
      if (initTicket && initTicket.status === 'question' && initTicket.can_answer === true) S.focusAnswerPending = initTicket.number;
      renderInbox();
      updateNav();
    } else if (!S.data) {
      renderLoadError();
    }
  }
}

if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', init);
else init();
