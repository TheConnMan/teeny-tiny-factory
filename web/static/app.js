/* Tiny Factory app · plain module, no library, no outside requests */

const KEYS = {
  mode: 'ttf.mode.v1',
  shelfW: 'ttf.shelf.working', shelfM: 'ttf.shelf.merging', shelfC: 'ttf.shelf.ci',
  sidebarW: 'ttf.sidebar.w', sidebarH: 'ttf.sidebar.hidden',
  folds: 'ttf.folds.v1', tab: 'ttf.tab.v2', mine: 'ttf.mine.v1', workOpen: 'ttf.workopen.v1'
};
const SHELF_KEYS = [['review', 'ttf.shelf.review'], ['working', KEYS.shelfW], ['merging', KEYS.shelfM], ['ci', KEYS.shelfC]];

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
  logout: ['M6 2.5H3.5v11H6', 'M9.5 5 12.5 8l-3 3', 'M6 8h6.5'],
  link: ['M6.8 9.2a2.8 2.8 0 0 0 4 0l2-2a2.8 2.8 0 0 0-4-4l-1 1', 'M9.2 6.8a2.8 2.8 0 0 0-4 0l-2 2a2.8 2.8 0 0 0 4 4l1-1'],
  repo: ['M4 2.8h7l2 2v8.4H4z', 'M6 5.8h4.5M6 8.2h5.5M6 10.6h3.5'],
  users: ['M6 7.2a2.2 2.2 0 1 0 0-4.4 2.2 2.2 0 0 0 0 4.4z', 'M2.2 13c0-2 1.7-3.4 3.8-3.4s3.8 1.4 3.8 3.4', 'M10.4 7a1.8 1.8 0 1 0 0-3.6', 'M10.8 9.8c1.8.2 3 1.5 3 3.2']
};

const GROUPS = ['needs', 'review', 'merging', 'ci', 'working', 'done'];
const STATUS_WORD = {
  queued: 'queued', running: 'running', question: 'question', no_pr: 'no pr',
  pr_open: 'pr open', waiting_ci: 'waiting for CI', merged: 'merged',
  closed: 'closed', failed: 'failed', stopped: 'stopped'
};
const ROW_FALLBACK = {
  question: 'Question', failed: 'Failed', stopped: 'Stopped', no_pr: 'Declined',
  merged: 'Merged', closed: 'Closed', running: 'Working', queued: 'Queued', pr_open: 'PR open'
};
const CI_LABELS = {
  none: 'No CI in this repo', no_ci: 'No CI in this repo', not_run: 'CI has not run',
  requested: 'CI requested', running: 'CI running', passed: 'CI passed',
  failed: 'CI failed', unknown: 'CI status unknown'
};
const STALE_CONFLICT_RE = /The conflict merge state is no longer available\.?/gi;
const ROW_PITCH = 51;
const MOBILE_MQ = '(max-width: 859px)';

const S = {
  data: null, settings: null, route: 'inbox', selected: null, missingTicket: null,
  detailOpen: false, pending: new Set(), pausePending: false, saving: false,
  adminDirty: false, adminTab: 'settings', evals: { loading: false, data: null, error: '' },
  returnTicket: null, discardTarget: null, etag: null, canGoBack: false,
  shelves: { review: true, merging: true, ci: true, working: true, done: false }, emptyOpen: new Set(), rowSections: new Map(),
  tabSelected: 'chat', currentTab: null, tabTicket: null, tabScroll: {},
  chatAtBottom: true, chatForceBottom: false, mineOnly: false, listScroll: 0, clockOffset: 0, output: blankOutput(null, true),
  stream: { ticket: null, es: null, fallbackTimer: null, disconnected: false },
  liveFlushPending: false, toastTimer: null, clearBatch: null, clearAnimTimer: null,
  hiddenCleared: new Set(), rowErrors: new Map(), foldState: {}, workOpen: {}, workRawOpen: {},
  mode: 'dark', themeToastTimer: null,
  quick: { query: '', active: 0, items: [] },
  answerSending: new Set(), answerErrors: new Map(), answerIds: new Map(), focusAnswerPending: null,
  mergeConfirm: null, closeConfirm: null, mergeErrors: new Map(),
  mergeFadeFor: null, mergePending: new Set(), mergeCancelPending: new Set(),
  closePending: new Set(), mergeMoment: null, trackerPrev: {}
};

/* ---------- core helpers ---------- */

const $ = (sel, root = document) => root.querySelector(sel);
const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));
const storeGet = (k) => { try { return localStorage.getItem(k); } catch { return null; } };
const storeSet = (k, v) => { try { v == null ? localStorage.removeItem(k) : localStorage.setItem(k, v); } catch {} };
const storeJson = (k) => {
  try {
    const v = JSON.parse(storeGet(k) || 'null');
    return v && typeof v === 'object' ? v : {};
  } catch { return {}; }
};
const storeSetJson = (k, v) => storeSet(k, JSON.stringify(v || {}));
const reducedMotion = () => matchMedia('(prefers-reduced-motion: reduce)').matches;
const isMobile = () => matchMedia(MOBILE_MQ).matches;
const isViewer = () => S.data?.role === 'viewer';
const nowSec = () => Date.now() / 1000 + S.clockOffset;
const normText = (s) => String(s || '').replace(/\s+/g, ' ').trim();
const sameText = (a, b) => { const x = normText(a), y = normText(b); return !!x && x === y; };
const cloneTicket = (t) => (t ? JSON.parse(JSON.stringify(t)) : null);
const stripAnsi = (s) => String(s ?? '').replace( /\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b\[[0-?]*[ -/]*[@-~]|\x1b[@-_]/g, '' );
const workKey = (n, run) => `${n}:${run}`;
const refreshInbox = () => { if (S.route === 'inbox' || S.route === 'admin') renderInbox({ preserve: true }); };
const chatAtBottom = (el) => el.scrollHeight - el.scrollTop - el.clientHeight < 40;
const setIf = (el, prop, val) => { if (el && el[prop] !== val) el[prop] = val; };
const setAttrIf = (el, attr, val) => {
  if (el && el.getAttribute(attr) !== val) el.setAttribute(attr, val);
};
const ordinal = (n) => {
  const v = Math.max(1, Number(n) || 1);
  return v + (['th', 'st', 'nd', 'rd'][(v % 100 - 20) % 10] || ['th', 'st', 'nd', 'rd'][v % 100] || 'th');
};
const cycleIndex = (len, cur, key) => {
  if (!len) return -1;
  if (key === 'Home') return 0;
  if (key === 'End') return len - 1;
  const d = (key === 'ArrowDown' || key === 'ArrowRight') ? 1 : -1;
  return (cur < 0 ? 0 : cur + d + len) % len;
};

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

function h(spec, ...args) {
  const [tag, ...cls] = spec.split('.');
  const el = document.createElement(tag);
  const hasAttrs = args[0] && typeof args[0] === 'object' && args[0].constructor === Object;
  const attrs = hasAttrs ? args.shift() : null;
  const names = [...cls];
  if (attrs) {
    for (const [k, v] of Object.entries(attrs)) {
      if (v == null || v === false) continue;
      if (k === 'class') names.push(...(Array.isArray(v) ? v : [v]).filter(Boolean).flatMap((x) => String(x).trim().split(/\s+/)).filter(Boolean));
      else if (k === 'text') el.textContent = v;
      else if (k === 'dataset') Object.assign(el.dataset, v);
      else el.setAttribute(k, v === true ? '' : String(v));
    }
  }
  if (names.length) el.className = names.join(' ');
  appendKids(el, args);
  return el;
}

const btn = (spec, ...args) => {
  const [tag, rest] = typeof spec === 'string' ? [spec, args] : ['button', [spec, ...args]];
  const attrs = rest[0]?.constructor === Object ? rest.shift() : {};
  return h(tag, { type: 'button', ...attrs }, ...rest);
};
const extLink = (href, spec, ...args) => {
  const [tag, rest] = typeof spec === 'string' ? [spec, args] : ['a', [spec, ...args]];
  const attrs = rest[0]?.constructor === Object ? rest.shift() : {};
  return h(tag, { href, target: '_blank', rel: 'noopener noreferrer', ...attrs }, ...rest);
};
const actionLabel = (long, short) => h('span.action-label',
  h('span.al-long', { text: long }),
  h('span.al-short', { text: short || long }));
const confirmProgress = (on) => on && h('span.merge-progress', { 'aria-hidden': 'true' });

const KEY_ATTRS = ['data-key', 'data-fold', 'data-work-run', 'data-shelf', 'data-timeline-key', 'data-ticket'];
const nodeKey = (n) => (n?.nodeType === 1 ? KEY_ATTRS.map((a) => n.getAttribute(a)).find(Boolean) || null : null);

function patchChildren(existing, desired) {
  const oldKids = Array.from(existing.childNodes);
  const newKids = Array.from(desired.childNodes);
  const keyed = new Map();
  for (const k of oldKids) {
    const key = nodeKey(k);
    if (key && !keyed.has(key)) keyed.set(key, k);
  }
  const used = new Set();
  const out = newKids.map((want, i) => {
    const key = nodeKey(want);
    let pick = (key && !used.has(keyed.get(key))) ? keyed.get(key) : null;
    const byPos = oldKids[i];
    if (!pick && byPos && !used.has(byPos) && !nodeKey(byPos) && !key
      && byPos.nodeType === want.nodeType
      && (byPos.nodeType !== 1 || byPos.tagName === want.tagName)) pick = byPos;
    if (!pick) return want;
    used.add(pick);
    patchNode(pick, want);
    return pick;
  });
  for (const k of oldKids) { if (!used.has(k) && !out.includes(k) && k.parentNode === existing) k.remove(); }
  out.forEach((node, i) => {
    if (existing.childNodes[i] !== node) existing.insertBefore(node, existing.childNodes[i] || null);
  });
}

function patchNode(existing, desired) {
  if (!existing || !desired) return existing || desired;
  if (existing.nodeType !== desired.nodeType
    || (existing.nodeType === 1 && existing.tagName !== desired.tagName)) {
    existing.parentNode?.replaceChild(desired, existing);
    return desired;
  }
  if (existing.nodeType !== 1) {
    if (existing.nodeValue !== desired.nodeValue) existing.nodeValue = desired.nodeValue;
    return existing;
  }
  const tag = existing.tagName;
  const isDetails = tag === 'DETAILS';
  const isField = tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT';
  const focused = document.activeElement === existing;
  const skip = (name) => (isDetails && name === 'open') || (focused && isField && (name === 'value' || name === 'checked'));
  for (const a of Array.from(existing.attributes)) {
    if (!skip(a.name) && !desired.hasAttribute(a.name)) existing.removeAttribute(a.name);
  }
  for (const a of Array.from(desired.attributes)) {
    if (!skip(a.name) && existing.getAttribute(a.name) !== a.value) existing.setAttribute(a.name, a.value);
  }
  if (isDetails && existing.open !== desired.hasAttribute('open')) { existing.open = desired.hasAttribute('open'); }
  if (isField && !focused) {
    if (tag === 'INPUT' && (existing.type === 'checkbox' || existing.type === 'radio')) {
      existing.checked = desired.checked;
    } else if (existing.value !== desired.value) { existing.value = desired.value;
    }
  }
  patchChildren(existing, desired);
  return existing;
}

const svgEl = (tag, attrs) => {
  const el = document.createElementNS(SVG_NS, tag);
  for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, String(v));
  return el;
};

function icon(name, size = 14) {
  const svg = svgEl('svg', {
    class: 'ico', viewBox: '0 0 16 16', width: size, height: size,
    'aria-hidden': 'true', focusable: 'false'
  });
  const raw = ICONS[name];
  for (const d of (Array.isArray(raw) ? raw : [raw || ''])) {
    svg.appendChild(svgEl('path', {
      d, fill: 'none', stroke: 'currentColor', 'stroke-width': '1.45',
      'stroke-linecap': 'round', 'stroke-linejoin': 'round'
    }));
  }
  return svg;
}

const BRANDS = {
  github: 'M12 .5C5.65.5.5 5.65.5 12c0 5.08 3.29 9.39 7.86 10.91.58.11.79-.25.79-.56 0-.28-.01-1.02-.02-2-3.2.7-3.88-1.54-3.88-1.54-.52-1.33-1.28-1.68-1.28-1.68-1.05-.72.08-.7.08-.7 1.16.08 1.77 1.19 1.77 1.19 1.03 1.77 2.7 1.26 3.36.96.1-.75.4-1.26.73-1.55-2.55-.29-5.23-1.28-5.23-5.68 0-1.26.45-2.28 1.19-3.09-.12-.29-.52-1.46.11-3.05 0 0 .97-.31 3.18 1.18a11.1 11.1 0 0 1 5.8 0c2.2-1.49 3.17-1.18 3.17-1.18.63 1.59.23 2.76.11 3.05.74.81 1.19 1.83 1.19 3.09 0 4.41-2.69 5.38-5.25 5.67.41.35.78 1.05.78 2.12 0 1.53-.01 2.77-.01 3.15 0 .31.21.67.8.56A11.51 11.51 0 0 0 23.5 12C23.5 5.65 18.35.5 12 .5z',
  linear: 'M2.886 14.9a10.06 10.06 0 0 0 6.214 6.214L2.886 14.9Zm-.663-1.773 10.65 10.65c.6.018 1.205.018 1.802 0L2.235 11.325c-.02.597-.02 1.202-.013 1.802ZM2.9 9.3l11.8 11.8c.65-.235 1.274-.545 1.85-.912L3.812 7.45A9.9 9.9 0 0 0 2.9 9.3Zm1.75-3.45 13.5 13.5c.5-.4.96-.84 1.37-1.33L5.98 4.48c-.49.41-.93.87-1.33 1.37Zm2.5-2.7 13.7 13.7c.43-.55.8-1.13 1.1-1.74L8.9 2.06c-.62.31-1.2.68-1.75 1.1Z',
  slack: 'M5.042 15.165a2.528 2.528 0 0 1-2.52 2.523A2.528 2.528 0 0 1 0 15.165a2.527 2.527 0 0 1 2.522-2.52h2.52v2.52zM6.313 15.165a2.527 2.527 0 0 1 2.521-2.52 2.527 2.527 0 0 1 2.521 2.52v6.313A2.528 2.528 0 0 1 8.834 24a2.528 2.528 0 0 1-2.521-2.522v-6.313zM8.834 5.042a2.528 2.528 0 0 1-2.521-2.52A2.528 2.528 0 0 1 8.834 0a2.528 2.528 0 0 1 2.521 2.522v2.52H8.834zM8.834 6.313a2.528 2.528 0 0 1 2.521 2.521 2.528 2.528 0 0 1-2.521 2.521H2.522A2.528 2.528 0 0 1 0 8.834a2.528 2.528 0 0 1 2.522-2.521h6.312zM18.956 8.834a2.528 2.528 0 0 1 2.522-2.521A2.528 2.528 0 0 1 24 8.834a2.528 2.528 0 0 1-2.522 2.521h-2.522V8.834zM17.688 8.834a2.528 2.528 0 0 1-2.523 2.521 2.527 2.527 0 0 1-2.52-2.521V2.522A2.527 2.527 0 0 1 15.165 0a2.528 2.528 0 0 1 2.523 2.522v6.312zM15.165 18.956a2.528 2.528 0 0 1 2.523 2.522A2.528 2.528 0 0 1 15.165 24a2.527 2.527 0 0 1-2.52-2.522v-2.522h2.52zM15.165 17.688a2.527 2.527 0 0 1-2.52-2.523 2.526 2.526 0 0 1 2.52-2.52h6.313A2.527 2.527 0 0 1 24 15.165a2.528 2.528 0 0 1-2.522 2.523h-6.313z'
};
function brandIcon(name, size = 16) {
  const svg = svgEl('svg', { class: 'ico brand-ico', viewBox: '0 0 24 24', width: size, height: size, 'aria-hidden': 'true', focusable: 'false' });
  svg.appendChild(svgEl('path', { d: BRANDS[name], fill: 'currentColor' }));
  return svg;
}

const setSr = (text) => {
  const el = $('#sr-status');
  if (el) { el.textContent = ''; setTimeout(() => { el.textContent = text; }, 40); }
};
const setAlert = (text) => { const el = $('#sr-alert'); if (el) el.textContent = text || ''; };
function flashShow(el, text, ms, key, kind = 'info') {
  if (!el) return;
  ($('.toast-text', el) || el).textContent = text;
  if (el.id === 'toast') {
    el.classList.toggle('error', kind === 'error');
    if (kind === 'error') setAlert(text);
  }
  el.hidden = false;
  clearTimeout(S[key]);
  S[key] = setTimeout(() => { el.hidden = true; }, ms);
}
const hideToast = () => {
  const el = $('#toast');
  if (el) el.hidden = true;
  clearTimeout(S.toastTimer);
};
const showToast = (msg, kind = 'info') =>
  flashShow($('#toast'), msg, kind === 'error' ? 8000 : 4000, 'toastTimer', kind);
const errorView = (eyebrow, heading, text, action) =>
  h('div.view.admin-view', { id: 'view' },
    h('div.admin-error',
      h('span.empty-k', { text: eyebrow }), h('h1', { text: heading }),
      h('p', { text }),
      btn('button.btn.primary', { 'data-action': action }, icon('retry'), h('span', { text: 'Try again' }))));

/* ---------- theme (Dusk light / dark only) ---------- */

function syncThemeUI() {
  const modeBtn = $('[data-theme-mode-toggle]');
  if (!modeBtn) return;
  const dark = S.mode !== 'light';
  const label = dark ? 'Switch to light' : 'Switch to dark';
  modeBtn.title = label;
  modeBtn.setAttribute('aria-label', label);
  modeBtn.replaceChildren(icon(dark ? 'moon' : 'sun', 16));
}

function setThemeMode(mode, save = true) {
  if (mode !== 'light' && mode !== 'dark') return;
  S.mode = mode;
  document.documentElement.setAttribute('data-look', 'dusk');
  document.documentElement.setAttribute('data-mode', mode);
  if (save) storeSet(KEYS.mode, mode);
  syncThemeUI();
}

function toggleThemeMode() {
  const next = S.mode === 'light' ? 'dark' : 'light';
  setThemeMode(next, true);
  flashShow($('#theme-toast'), next === 'light' ? 'Light' : 'Dark', 1000, 'themeToastTimer');
}

function initThemeUI() {
  S.mode = document.documentElement.getAttribute('data-mode') === 'light' ? 'light' : 'dark';
  $('[data-theme-mode-toggle]')?.addEventListener('click', (e) => { e.preventDefault(); toggleThemeMode(); });
  syncThemeUI();
  matchMedia('(prefers-color-scheme: light)')?.addEventListener?.('change', (e) => {
    if (!storeGet(KEYS.mode)) setThemeMode(e.matches ? 'light' : 'dark', false);
  });
}

/* ---------- formatting and markdown ---------- */

function safeUrl(u) {
  if (typeof u !== 'string') return null;
  const s = u.trim();
  if (!/^https?:\/\//i.test(s)) return null;
  try {
    const p = new URL(s);
    return (p.protocol === 'http:' || p.protocol === 'https:') ? p.href : null;
  } catch { return null; }
}

function placeName(url) {
  try {
    const host = new URL(url).hostname.replace(/^www\./i, '');
    return /(^|\.)github\.com$/i.test(host) ? 'GitHub' : /(^|\.)slack\.com$/i.test(host) ? '' : host;
  } catch { return ''; }
}

const fmtCost = (n) => '$' + Number(n).toFixed(2);
const fmtTime = (ts) => (ts
  ? new Date(ts * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false })
  : '');
const fmtFull = (ts) => (ts
  ? new Date(ts * 1000).toLocaleString([], {
    weekday: 'short', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', hour12: false
  })
  : '');
const fmtAge = (ts) => {
  if (!ts) return '';
  const d = Math.max(0, Math.floor(Date.now() / 1000) - ts);
  if (d < 60) return 'now';
  if (d < 3600) return Math.floor(d / 60) + 'm';
  return d < 86400 ? Math.floor(d / 3600) + 'h' : Math.floor(d / 86400) + 'd';
};
const pad2 = (n) => String(n).padStart(2, '0');
const secParts = (sec) => {
  const s = Math.max(0, Math.floor(sec));
  return [Math.floor(s / 3600), Math.floor((s % 3600) / 60), s % 60];
};
const fmtClock = (sec) => {
  const [hh, mm, ss] = secParts(sec);
  return hh ? `${hh}:${pad2(mm)}:${pad2(ss)}` : `${mm}:${pad2(ss)}`;
};
const fmtDuration = (sec) => {
  const [hh, mm, ss] = secParts(sec);
  return hh ? `${hh}h${pad2(mm)}m` : mm ? `${mm}m${pad2(ss)}s` : `${ss}s`;
};

function stripStaleConflict(text) {
  if (typeof text !== 'string') return '';
  const out = text.replace(STALE_CONFLICT_RE, '').replace(/\s+/g, ' ').trim();
  return /^(Update failed|Conflict fix failed|Conflict failed):?$/i.test(out) ? '' : out;
}

function mdInline(text, opts = {}) {
  const depth = opts.depth || 0;
  const allowLinks = opts.allowLinks !== false;
  const frag = document.createDocumentFragment();
  const src = String(text ?? '');
  if (depth > 6) {
    frag.appendChild(document.createTextNode(src));
    return frag;
  }
  let i = 0;
  let buf = '';
  const flush = () => { if (buf) { frag.appendChild(document.createTextNode(buf)); buf = ''; } };
  const nested = (s) => mdInline(s, { ...opts, depth: depth + 1 });
  while (i < src.length) {
    const ch = src[i];
    if (ch === '`') {
      const end = src.indexOf('`', i + 1);
      if (end !== -1) { flush(); frag.appendChild(h('code.md-ic', { text: src.slice(i + 1, end) })); i = end + 1; continue; }
    }
    const dbl = src.startsWith('**', i) || src.startsWith('__', i);
    if (dbl || ch === '*' || ch === '_') {
      const delim = dbl ? src.slice(i, i + 2) : ch;
      const wordUnder = !dbl && ch === '_' && /[A-Za-z0-9]/.test(src[i - 1] || ' ') && /[A-Za-z0-9]/.test(src[i + 1] || ' ');
      const end = wordUnder ? -1 : src.indexOf(delim, i + delim.length);
      if (end > i + delim.length && (dbl || src[end + 1] !== ch)) {
        flush();
        frag.appendChild(h(dbl ? 'strong' : 'em', nested(src.slice(i + delim.length, end))));
        i = end + delim.length;
        continue;
      }
    }
    if (ch === '[') {
      const close = src.indexOf(']', i + 1);
      const endP = close !== -1 && src[close + 1] === '(' ? src.indexOf(')', close + 2) : -1;
      if (endP !== -1) {
        const rawUrl = src.slice(close + 2, endP).trim();
        const href = safeUrl(rawUrl);
        flush();
        const inner = nested(src.slice(i + 1, close));
        if (allowLinks && href) frag.appendChild(extLink(href, inner));
        else frag.append(inner, document.createTextNode(` (${rawUrl})`));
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

const LIST_RE = /^(\s*)([-*+]|\d+[.)])\s+(.*)$/;
function mdBlocks(text, depth = 0) {
  const frag = document.createDocumentFragment();
  const lines = String(text ?? '').replace(/\r\n?/g, '\n').split('\n');
  let i = 0;
  let para = [];
  const flushPara = () => {
    if (!para.length) return;
    const p = document.createElement('p');
    para.forEach((line, idx) => {
      if (idx) p.appendChild(document.createElement('br'));
      p.appendChild(mdInline(line));
    });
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
      frag.appendChild(h('pre.md-pre', h('code', { 'data-lang': fence[2] || null, text: body.join('\n') })));
      continue;
    }
    const hd = line.match(/^\s{0,3}(#{1,6})\s+(.*)$/);
    if (hd) {
      flushPara();
      frag.appendChild(h('h' + Math.min(4, hd[1].length) + '.md-h', mdInline(hd[2].replace(/\s+#+\s*$/, ''))));
      i++;
      continue;
    }
    if (/^\s{0,3}([-*_])(\s*\1){2,}\s*$/.test(line)) {
      flushPara();
      frag.appendChild(document.createElement('hr'));
      i++;
      continue;
    }
    if (/^\s{0,3}>\s?/.test(line)) {
      flushPara();
      const q = [];
      while (i < lines.length && /^\s{0,3}>\s?/.test(lines[i])) q.push(lines[i++].replace(/^\s{0,3}>\s?/, ''));
      const body = depth >= 4 ? h('p', mdInline(q.join(' '))) : mdBlocks(q.join('\n'), depth + 1);
      frag.appendChild(h('blockquote', body));
      continue;
    }
    if (LIST_RE.test(line)) {
      flushPara();
      const raw = [];
      for (; i < lines.length; i++) {
        const m = lines[i].match(LIST_RE);
        if (m) raw.push({ indent: Math.min(m[1].length, 12), ordered: /\d/.test(m[2]), text: m[3] });
        else if (!lines[i].trim()) break;
        else if (/^\s+/.test(lines[i])) {
          raw.push({ cont: true, indent: Math.min(lines[i].match(/^\s*/)[0].length, 12), line: lines[i] });
        } else break;
      }
      const buildList = (start, base, d) => {
        const el = document.createElement(raw[start].ordered ? 'ol' : 'ul');
        let k = start;
        while (k < raw.length) {
          const it = raw[k];
          if (it.cont) { k++; continue; }
          if (it.indent < base) break;
          if (it.indent > base) {
            if (d < 5 && el.lastChild) {
              const sub = buildList(k, it.indent, d + 1);
              el.lastChild.appendChild(sub.el);
              k = sub.next;
            } else k++;
            continue;
          }
          let txt = it.text;
          for (k++; k < raw.length && raw[k].cont && raw[k].indent > base; k++) txt += ' ' + raw[k].line.trim();
          el.appendChild(h('li', mdInline(txt)));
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
const hasOpenPr = (t) => !!t && (Number(t.pr_number || 0) > 0 || !!t.pr_url
  || ['pr_open', 'waiting_ci', 'merging'].includes(t.status));
const isMergingQueue = (t) => !!t && (t.status === 'merging' || t.group === 'merging' || Number(t.queue_position || 0) > 0);
const queueStepLabel = (t) => (t?.queue_step === 'waiting_ci' ? 'Waiting for CI' : 'Merging');
const isFixingCi = (t) => !!t && isActiveTicket(t) && (Number(t.ci_attempt || 0) > 0 || t.ci === 'failed');
const isWaitingCi = (t) => !!t && !isFixingCi(t)
  && (t.status === 'waiting_ci' || t.group === 'ci'
    || (t.status === 'pr_open' && (t.ci === 'running' || t.ci === 'requested')));
const ciSince = (t) => {
  const k = ['ci_started_at', 'ci_since', 'ci_at', 'ci_updated_at'].find((x) => Number(t?.[x]) > 0);
  return k ? Number(t[k]) : 0;
};

const hasMergeConflict = t => !!t?.conflict;
const mergeChecking = t => t?.status === 'pr_open' && !t.can_merge && !t.conflict && t.ci !== 'failed';
const mergeCanArm = t => !!t && isMergeStatus(t) && mergeShaReady(t) && (t.can_merge || t.can_fix_conflict);

function ciEffective(t) {
  const raw = t?.ci ? String(t.ci) : 'none';
  const checkPending = !!t?.check?.pending;
  const waiting = t?.status === 'waiting_ci';
  const state = (waiting || checkPending || raw === 'running' || raw === 'requested') ? 'running'
    : (['passed', 'failed', 'not_run'].includes(raw) ? raw : 'none');
  const label = state === 'running' ? (raw === 'requested' && !waiting && !checkPending ? 'CI requested' : 'CI running')
    : (CI_LABELS[state] || CI_LABELS[raw] || '');
  return { raw, state, checkPending, waiting, label };
}

const displayGroup = (t) => (isMergingQueue(t) ? 'merging' : isWaitingCi(t) ? 'ci'
  : t?.group === 'needs' && t.status === 'pr_open' && !hasMergeConflict(t) && t.ci !== 'failed' ? 'review' : (t?.group || 'needs'));

function groupRows(tickets, key) {
  const list = tickets.filter((t) => displayGroup(t) === key);
  if (key === 'merging') {
    return list.sort((a, b) =>
      (Number(a.queue_position || 9999) - Number(b.queue_position || 9999))
      || ((a.queued_at || 0) - (b.queued_at || 0)));
  }
  if (key === 'working') {
    const rank = (s) => (s === 'running' ? 0 : s === 'queued' ? 1 : 2);
    return list.sort((a, b) => (rank(a.status) - rank(b.status)) || ((b.updated_at || 0) - (a.updated_at || 0)));
  }
  return (key === 'ci' || key === 'done') ? list.sort((a, b) => (b.updated_at || 0) - (a.updated_at || 0)) : list;
}

function counts(tickets) {
  const c = { needs: 0, review: 0, merging: 0, ci: 0, working: 0, done: 0, running: 0, queued: 0, waiting: 0 };
  for (const t of tickets) {
    const g = displayGroup(t);
    if (c[g] !== undefined) c[g]++;
    if (t.status === 'running') c.running++;
    if (t.status === 'queued') c.queued++;
    if (isWaitingCi(t)) c.waiting++;
  }
  return c;
}

const currentSidebarTicket = () => (S.route === 'inbox' && S.missingTicket === null && S.selected != null
  ? findTicket(S.selected) : null);
const sidebarTicket = (t, cur) => !isClearedHidden(t.number) && (matchesMine(t) || (cur && t.number === cur.number));

function visibleTickets() {
  if (!S.data) return [];
  const cur = currentSidebarTicket();
  const all = S.data.tickets.filter((t) => sidebarTicket(t, cur));
  return [
    ...GROUPS.flatMap((g) => all.filter((t) => displayGroup(t) === g)),
    ...all.filter((t) => !GROUPS.includes(displayGroup(t)))
  ];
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
const buildCiMark = (state) => h('span.ci-mark', { class: 'is-' + state, 'aria-hidden': 'true' });
const statusIconName = (status) => ({
  pr_open: 'prOpen', waiting_ci: 'prOpen', merged: 'merged', merging: 'merged',
  closed: 'closedPr', no_pr: 'noPr'
}[status] || (ICONS[status] ? status : 'question'));

function liveStatus(t) {
  const branch = baseBranch();
  const updating = t.updating === true;
  const conflict = hasMergeConflict(t) && !updating;
  const merging = isMergingQueue(t);
  const fixing = isFixingCi(t) && !updating && !conflict;
  const ci = ciEffective(t);
  const attempt = Number(t.ci_attempt || 0);
  const pos = Math.max(1, Number(t.queue_position) || 1);
  return { branch, updating, conflict, merging, fixing, ci, attempt, pos };
}

function statusIcon(t, withHidden) {
  const st = liveStatus(t);
  const showCi = !st.updating && !st.conflict && !st.fixing
    && isMergeStatus(t) && ['running', 'passed', 'failed'].includes(st.ci.state);
  const word = st.updating ? 'Updating with ' + st.branch : st.conflict ? 'Conflicts with ' + st.branch
    : st.merging ? 'Merging · ' + ordinal(t.queue_position) + ' in line'
    : st.fixing ? 'Fixing CI' + (st.attempt > 1 ? ', try ' + st.attempt : '') : t.status === 'waiting_ci' ? 'Waiting for CI'
    : t.status === 'pr_open' ? 'PR open' + (t.unfinished ? ', unfinished' : '')
        + (showCi && st.ci.label ? ', ' + st.ci.label : '') + (t.behind === true ? ', Behind ' + st.branch : '')
    : STATUS_WORD[t.status] || t.status || 'unknown';
  const svg = icon(st.conflict ? 'prOpen' : statusIconName(t.status), 16);
  svg.classList.add('status-svg');
  if (t.status === 'running' && !st.conflict) svg.classList.add('is-spinning');
  const cls = [st.conflict && 'is-conflict', st.updating && 'is-updating', showCi && st.ci.state === 'failed' && 'is-ci-failed'];
  return h('span.status-ico', {
    class: cls, 'data-state': st.conflict ? 'conflict' : t.status,
    'data-key': 'status-ico', title: word
  }, svg,
    st.conflict && h('span.status-mark', { 'aria-hidden': 'true' }),
    st.updating && h('span.status-ring', { 'aria-hidden': 'true' }), showCi && buildCiMark(st.ci.state),
    withHidden && h('span.sr-only', { text: word }));
}

const visibleTimelineItems = (t) => (!Array.isArray(t?.timeline) ? [] : t.timeline
  .map((ev, i) => ({ ...ev, _i: i, text: stripStaleConflict(ev.text || '') })) .filter((ev) => ev.text)
  .sort((a, b) => (Number(b.at || 0) - Number(a.at || 0)) || (b._i - a._i)));

function mergeQueueFailure(t) {
  if (!t || t.status !== 'pr_open') return '';
  const text = String(visibleTimelineItems(t)[0]?.text || '');
  return text.startsWith('Merge queue: ') ? text.slice(13).trim() : '';
}

function mergeFailureWords(raw) {
  const s = String(raw || '');
  if (/fatal:|MERGE_HEAD/i.test(s)) {
    return { text: "the factory couldn't update this branch with main. Click Merge PR to try again.", raw: s };
  }
  if (/The branch changed since you looked/i.test(s)) {
    return { text: 'this PR changed after you clicked. Look again, then click Merge PR.', raw: s };
  }
  return { text: s, raw: s };
}

/* ---------- quick switcher ---------- */

const quickHintText = () => (/Mac|iPhone|iPad|iPod/i.test((navigator.platform || '') + ' ' + (navigator.userAgent || ''))
  ? '⌘K' : 'Ctrl K');
const quickInputEl = () => $('#quick-input');
const quickDialog = $('#quick');
const allIndices = (str) => Array.from({ length: String(str).length }, (_, i) => i);

function quickFuzzy(query, text) {
  const q = String(query || '').toLowerCase();
  const s = String(text || '').toLowerCase();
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
  const frag = document.createDocumentFragment();
  const set = new Set(indices || []);
  let buf = '';
  const flush = () => { if (buf) { frag.appendChild(document.createTextNode(buf)); buf = ''; } };
  for (let i = 0; i < text.length; i++) {
    if (set.has(i)) { flush(); frag.appendChild(h('span.quick-hl', { text: text[i] })); }
    else buf += text[i];
  }
  flush();
  return frag;
}

function parseGithubRef(input) {
  const raw = String(input || '').trim();
  const looksGh = /github\.com\//i.test(raw)
    || /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+\/(?:issues|pull|pulls)\/\d+/i.test(raw);
  if (!raw || !looksGh) return null;
  const m = raw.replace(/^https?:\/\//i, '').replace(/^www\./i, '')
    .match(/^github\.com\/([A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+)\/(issues|pull|pulls)\/(\d+)(?:[/?#].*)?$/i);
  return m ? { repo: m[1], kind: m[2].toLowerCase() === 'issues' ? 'issue' : 'pull', number: Number(m[3]) } : null;
}

function quickCommandsList() {
  const admin = S.data?.role === 'admin';
  const t = S.selected != null ? findTicket(S.selected) : null;
  const prUrl = t && (safeUrl(t.pr_url) || safeUrl(t.next?.url));
  const openPr = () => { try { open(prUrl, '_blank', 'noopener,noreferrer'); } catch {} };
  const canMerge = !!(t?.status === 'pr_open' && mergeShaReady(t) && t.can_merge !== false && !S.mergePending.has(t.number));
  return [
    ['cmd-inbox', 'Inbox', 'inbox', true, navigateInbox],
    ['cmd-merging', 'Merging', 'merged', true, () => setFilter('merging')],
    ['cmd-ci', 'Waiting on CI', 'prOpen', true, () => setFilter('ci')],
    ['cmd-working', 'Working', 'play', true, () => setFilter('working')],
    ['cmd-done', 'Done', 'check', true, () => setFilter('done')],
    ['cmd-admin', 'Admin', 'sliders', admin, navigateAdmin],
    ['cmd-clear-finished', 'Clear finished', 'checkAll', !isViewer(), clearFinished],
    ['cmd-pause', S.data?.paused ? 'Resume' : 'Pause', S.data?.paused ? 'play' : 'pause', admin, doPauseToggle],
    ['cmd-mine', S.mineOnly ? 'Show all' : 'Show mine', 'ticket', hasStartedBy(), () => {
      S.mineOnly = !S.mineOnly;
      storeSet(KEYS.mine, S.mineOnly ? '1' : '0');
      renderInbox({ preserve: true });
    }],
    ['cmd-theme-mode', S.mode === 'light' ? 'Switch to dark' : 'Switch to light',
      S.mode === 'light' ? 'moon' : 'sun', true, toggleThemeMode],
    ['cmd-review', t ? 'Review PR' + (t.pr_number ? ' #' + t.pr_number : '') : '',
      'prOpen', !!(t?.status === 'pr_open' && prUrl), openPr],
    ['cmd-merge', 'Merge PR', 'prOpen', canMerge, () => {
      armMerge(t);
      $(`[data-focus="merge-${t.number}"]`)?.focus({ preventScroll: true });
    }],
    ['cmd-retry', 'Retry', 'retry', !!t?.can_retry, () => doRetry(t.number)],
    ['cmd-stop', 'Stop', 'stop', !!t?.can_stop, () => doStop(t.number)]
  ].filter((d) => d[3]).map(([id, label, ico, , run]) => ({ kind: 'command', id, label, icon: ico, run }));
}

const ticketRef = t => t.identifier || '#' + t.number;
const trackerName = t => t.identifier ? 'Linear' : 'GitHub';

function quickMatchTicket(q, t) {
  const cands = [
    [t.title || '(untitled)', 0, 'title'],
    [ticketRef(t), 0.5, 'num'], ...(Number(t.pr_number) > 0 ? [['#' + t.pr_number, 0.4, 'pr']] : [])
  ];
  let best = null;
  for (const [str, bonus, kind] of cands) {
    const m = quickFuzzy(q, str);
    if (m && (!best || m.score + bonus > best.score)) {
      best = {
        score: m.score + bonus,
        titleIndices: kind === 'title' ? m.indices : [],
        numIndices: kind === 'num' ? m.indices : [],
        prMatch: kind === 'pr',
        prIndices: kind === 'pr' ? m.indices : []
      };
    }
  }
  return best;
}

const exactMatch = (t, isPr) => (isPr
  ? { titleIndices: [], numIndices: [], prMatch: true, prIndices: allIndices('#' + t.pr_number) }
  : { titleIndices: [], numIndices: allIndices(ticketRef(t)), prMatch: false });

function computeQuickItems() {
  const q = S.quick.query.trim();
  const all = S.data ? S.data.tickets.filter((t) => !isClearedHidden(t.number)) : [];
  const tItem = (ticket, match, exact) => ({
    kind: 'ticket', id: 't-' + ticket.number, label: ticket.title || '(untitled)', ticket, match, exact
  });
  if (!q) {
    const seen = new Set();
    const list = [];
    for (const g of GROUPS) {
      const rows = g === 'done' ? groupRows(all, g).slice(0, 10) : groupRows(all, g);
      for (const t of rows) if (!seen.has(t.number)) { seen.add(t.number); list.push(tItem(t)); }
    }
    return [...list, ...quickCommandsList()];
  }
  const ref = parseGithubRef(q);
  if (ref) {
    const repo = String(S.data?.repo || '');
    if (!repo || ref.repo.toLowerCase() !== repo.toLowerCase()) {
      return [{ kind: 'notice', id: 'notice-other-repo', label: 'Not this repo' }];
    }
    const find = (k) => all.find((t) => Number(t[k]) === ref.number);
    const ticket = ref.kind === 'pull' ? (find('pr_number') || find('number')) : (find('number') || find('pr_number'));
    if (ticket) {
      const isPr = Number(ticket.number) !== ref.number && Number(ticket.pr_number) === ref.number;
      return [tItem(ticket, exactMatch(ticket, isPr), true)];
    }
    const url = `https://github.com/${repo}/${ref.kind === 'pull' ? 'pull' : 'issues'}/${ref.number}`;
    return [{ kind: 'missing', id: 'missing-' + ref.number, label: `#${ref.number} isn't in the factory. Open on GitHub`, url }];
  }
  const numMatch = q.match(/^#?(\d+)$/);
  if (numMatch) {
    const num = Number(numMatch[1]);
    const exact = [
      ...all.filter((t) => Number(t.number) === num).map((t) => tItem(t, exactMatch(t, false), true)),
      ...all.filter((t) => Number(t.pr_number) === num && Number(t.number) !== num)
        .map((t) => tItem(t, exactMatch(t, true), true))
    ];
    if (exact.length) return exact;
  }
  const fuzzySort = (arr, fn) => arr.map(fn).filter(Boolean).sort((a, b) => b.match.score - a.match.score);
  return [
    ...fuzzySort(all, (t) => { const m = quickMatchTicket(q, t); return m && tItem(t, m); }),
    ...fuzzySort(quickCommandsList(), (c) => { const m = quickFuzzy(q, c.label); return m && { ...c, match: m }; })
  ];
}

function quickItemContent(it) {
  if (it.kind === 'ticket') {
    const numBase = ticketRef(it.ticket);
    let numText = numBase;
    let numIdx = it.match?.numIndices || [];
    if (it.match?.prMatch && Number(it.ticket.pr_number) > 0) {
      const prStr = '#' + it.ticket.pr_number;
      numText = `${numBase} · PR ${prStr}`;
      numIdx = (it.match.prIndices || []).map((i) => i + numText.indexOf(prStr, numBase.length));
    }
    return [
      statusIcon(it.ticket, false),
      h('span.quick-item-title', quickHighlight(it.ticket.title || '(untitled)', it.match?.titleIndices)),
      h('span.quick-item-num', quickHighlight(numText, numIdx))
    ];
  }
  const ico = it.kind === 'missing' ? 'external' : it.kind === 'notice' ? 'x' : (it.icon || 'arrowRight');
  const title = it.kind === 'command' ? quickHighlight(it.label, it.match?.indices) : it.label;
  return [h('span.quick-item-ico', icon(ico, 16)), h('span.quick-item-title', title)];
}

function setQuickActive(idx) {
  const list = $('#quick-list');
  if (!list) return;
  S.quick.active = idx;
  $$('.quick-item', list).forEach((el, i) => {
    el.classList.toggle('is-active', i === idx);
    el.setAttribute('aria-selected', String(i === idx));
  });
  quickInputEl()?.setAttribute('aria-activedescendant', 'quick-opt-' + idx);
  $('.quick-item.is-active', list)?.scrollIntoView({ block: 'nearest' });
}

function renderQuick() {
  const input = quickInputEl();
  const list = $('#quick-list');
  if (!input || !list) return;
  const items = computeQuickItems();
  S.quick.items = items;
  S.quick.active = Math.max(0, Math.min(S.quick.active, Math.max(0, items.length - 1)));
  if (!items.length) {
    list.replaceChildren(h('div.quick-empty', { text: 'No matches' }));
    return input.removeAttribute('aria-activedescendant');
  }
  const frag = document.createDocumentFragment();
  items.forEach((it, idx) => {
    const opt = h('div.quick-item', {
      class: [it.exact && 'is-exact', it.kind === 'notice' && 'is-notice'],
      id: 'quick-opt-' + idx, role: 'option', 'data-quick-index': String(idx)
    }, ...quickItemContent(it));
    opt.addEventListener('mousedown', (e) => e.preventDefault());
    opt.addEventListener('click', () => chooseQuick(idx));
    frag.appendChild(opt);
  });
  list.replaceChildren(frag);
  setQuickActive(S.quick.active);
}

function chooseQuick(idx) {
  const it = S.quick.items[idx];
  if (!it || it.kind === 'notice') return;
  quickDialog.close();
  if (it.kind === 'missing') {
    try { open(it.url, '_blank', 'noopener,noreferrer'); } catch {}
  } else if (it.kind === 'ticket') {
    if (S.route !== 'inbox') { S.route = 'inbox'; $('.main-pane')?.classList.remove('is-admin'); updateNav(); }
    openTicket(it.ticket.number, true);
  } else { it.run?.();
  }
}

function handleQuickKey(e) {
  const mod = e.ctrlKey || e.metaKey;
  const n = S.quick.items.length;
  if (e.key === 'ArrowDown' || (mod && !e.altKey && (e.key === 'n' || e.key === 'N'))) {
    e.preventDefault();
    if (n) setQuickActive((S.quick.active + 1) % n);
  } else if (e.key === 'ArrowUp' || (mod && !e.altKey && (e.key === 'p' || e.key === 'P'))) { e.preventDefault();
    if (n) setQuickActive((S.quick.active - 1 + n) % n);
  } else if (e.key === 'Enter') { e.preventDefault();
    chooseQuick(S.quick.active);
  }
}

function openQuick() {
  if (quickDialog.open) return;
  Object.assign(S.quick, { query: '', active: 0, items: [] });
  const input = quickInputEl();
  input.value = '';
  input.placeholder = 'Jump to a ticket or command';
  quickDialog.showModal();
  renderQuick();
}

function initQuickUI() {
  $$('[data-quick-hint]').forEach((el) => { el.textContent = quickHintText(); });
  $('[data-quick-open]')?.addEventListener('click', (e) => {
    e.preventDefault();
    S.route === 'admin' ? requestLeaveAdmin() : openQuick();
  });
  quickDialog.onclick = (e) => { if (e.target === quickDialog) quickDialog.close(); };
  quickInputEl()?.addEventListener('input', (e) => { S.quick.query = e.target.value; S.quick.active = 0; renderQuick(); });
}

/* ---------- shell and persistence ---------- */

const loadShelfState = () => SHELF_KEYS.forEach(([p, k]) => { S.shelves[p] = storeGet(k) !== '0'; });
const saveShelfState = () => SHELF_KEYS.forEach(([p, k]) => storeSet(k, S.shelves[p] ? '1' : '0'));

function toggleSidebar() {
  const shell = $('#app');
  if (!shell) return;
  const hidden = shell.classList.toggle('sidebar-hidden');
  storeSet(KEYS.sidebarH, hidden ? '1' : '0');
  const b = $('[data-sidebar-toggle]');
  if (b) b.hidden = !hidden;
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
      const sx = e.clientX, sw = getW(), ac = new AbortController(), { signal } = ac;
      try { resizer.setPointerCapture(e.pointerId); } catch {}
      const up = () => {
        ac.abort();
        try { resizer.releasePointerCapture(e.pointerId); } catch {}
        storeSet(KEYS.sidebarW, String(Math.round(getW())));
      };
      resizer.addEventListener('pointermove', (ev) => setW(sw + ev.clientX - sx), { signal });
      resizer.addEventListener('pointerup', up, { signal });
      resizer.addEventListener('pointercancel', up, { signal });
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
  sideMain?.addEventListener('scroll', () => {
    if (sideMain.offsetParent !== null) S.listScroll = sideMain.scrollTop;
  }, { passive: true });
}

const getWorkOpen = (t, run, isCur) => (typeof S.workOpen[workKey(t.number, run)] === 'boolean'
  ? S.workOpen[workKey(t.number, run)]
  : (!!isCur && t.status === 'running'));
const applyWorkOpen = (n, run, open) => $$(`.work-line[data-ticket="${n}"][data-work-run="${run}"]`).forEach((line) => {
  line.classList.toggle('is-open', open);
  $('.work-toggle', line)?.setAttribute('aria-expanded', String(open));
  for (const sel of ['.work-body', '.work-raw-toggle']) {
    const el = $(sel, line);
    if (el) el.hidden = !open;
  }
});

/* ---------- chrome, API and SSE ---------- */

function updateChrome() {
  const d = S.data;
  if (!d) return;
  $$('[data-repo]').forEach((el) => setIf(el, 'textContent', d.repo || ''));
  if (d.repo) setAttrIf($('.brand'), 'title', d.repo);
  $$('input[name="csrf"]').forEach((el) => setIf(el, 'value', d.csrf || ''));
  updateNav();
  const pill = $('.pill');
  if (pill) {
    const cts = counts(d.tickets);
    const live = cts.running + cts.waiting + cts.merging;
    const disc = !!S.stream.disconnected;
    const text = d.paused ? 'Paused' : disc ? 'reconnecting' : d.sync_delayed ? 'Sync delayed' : live ? 'Live' : 'Idle';
    const others = (d.online || []).filter((name) => name !== d.me);
    const title = (d.paused ? 'New work waits until you resume' : text)
      + (others.length ? ' · Online: ' + others.join(', ') : '');
    setIf(pill, 'textContent', text);
    setIf(pill, 'title', title);
    setAttrIf(pill, 'aria-label', title);
    setIf(pill, 'className', 'pill' + (d.paused ? ' hold' : disc || d.sync_delayed ? ' bad' : live ? ' live' : ''));
  }
  $$('[data-go="admin"], [data-action="pause"]').forEach((el) => { el.hidden = d.role !== 'admin'; });
  const pause = $('[data-action="pause"]');
  if (pause) {
    setIf(pause, 'disabled', S.pausePending);
    const label = d.paused ? 'Resume' : 'Pause';
    const state = d.paused ? 'resume' : 'pause';
    setIf(pause, 'title', label);
    setAttrIf(pause, 'aria-label', label);
    if (pause.dataset.state !== state) {
      pause.dataset.state = state;
      pause.replaceChildren(icon(d.paused ? 'play' : 'pause', 16));
    }
  }
  const lf = $('.logout-form');
  if (lf && !lf.hidden) lf.hidden = true;
}

const updateNav = () => $$('[data-go="admin"]').forEach((a) => {
  const on = S.route !== 'inbox';
  a.classList.toggle('is-on', on);
  on ? a.setAttribute('aria-current', 'page') : a.removeAttribute('aria-current');
});

const updateDocTitle = () => {
  const t = S.selected != null ? findTicket(S.selected) : null;
  setIf(document, 'title', S.route === 'admin' ? 'Admin · Tiny Factory'
    : (S.detailOpen && t) ? `${ticketRef(t)} ${t.title || ''} · Tiny Factory`
    : 'Decision inbox · Tiny Factory');
};

function announceChange(prev, next) {
  if (S.route !== 'inbox') return;
  const prevMap = new Map(prev.tickets.map((t) => [t.number, t]));
  for (const t of next.tickets) {
    const p = prevMap.get(t.number);
    if (p && (p.status !== t.status || p.summary !== t.summary || p.run !== t.run || p.title !== t.title)) {
      return setSr(`Ticket ${ticketRef(t)} updated: ${STATUS_WORD[t.status] || t.status}. ${t.summary || ''}`);
    }
  }
  if (prev.tickets.length !== next.tickets.length) {
    return setSr(`Inbox updated. ${next.tickets.length} tickets.`);
  }
  const a = counts(prev.tickets), b = counts(next.tickets);
  if (GROUPS.some((g) => a[g] !== b[g]) || prev.paused !== next.paused) {
    const paused = next.paused ? ' New work is paused.' : '';
    setSr(`Inbox updated. ${b.needs} need you, ${b.merging} merging, ${b.ci} waiting on CI, ${b.working} working, ${b.done} done.${paused}`);
  }
}

async function fetchJson(url, opts = {}) {
  const res = await fetch(url, { credentials: 'same-origin', cache: 'no-store', ...opts });
  if (res.status === 401) { location.href = '/login'; return { status: 401, data: null, res }; }
  if (res.status === 304) return { status: 304, data: null, res };
  if (!res.ok) throw new Error('Server answered ' + res.status);
  return { status: res.status, data: await res.json(), res };
}

async function loadState(opts = {}) {
  try {
    const headers = (!opts.force && S.etag) ? { 'If-None-Match': S.etag } : {};
    const { status, data: json, res } = await fetchJson('/api/state', { headers });
    if (status === 401) return false;
    if (status === 304) return true;
    const etag = res.headers.get('ETag');
    if (etag) S.etag = etag;
    const prev = S.data;
    const prevSel = prev && S.selected != null ? prev.tickets.find((x) => x.number === S.selected) : null;
    S.data = json;
    reconcileMergeState();
    const nowSel = S.selected != null ? findTicket(S.selected) : null;
    if (nowSel?.status === 'question' && nowSel.can_answer === true && prevSel?.status !== 'question') {
      S.focusAnswerPending = nowSel.number;
    }
    if (typeof json.now === 'number') S.clockOffset = json.now - Date.now() / 1000;
    if (prev && !opts.initial) announceChange(prev, json);
    updateChrome();
    if (!opts.initial) refreshInbox();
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
    const res = await fetch(url, { method: 'POST', body, credentials: 'same-origin', headers: { Accept: 'application/json' } });
    if (res.status === 401) {
      location.href = '/login';
      return { ok: false, error: 'Your session ended. Sign in again.' };
    }
    const json = await res.json().catch(() => null);
    return (json && typeof json.ok === 'boolean') ? json : { ok: false, error: 'The server sent an unreadable answer.' };
  } catch { return { ok: false, error: 'The server did not answer.' }; }
}

function blankOutput(ticket, finished) {
  return {
    ticket, lines: [], seen: new Set(), lastSeq: 0, autoFollow: true, scrollTop: 0,
    capped: false, finished: !!finished, finishedFetched: false, streamState: 'idle', newSincePause: false
  };
}
const stopFallback = () => {
  if (S.stream.fallbackTimer) { clearInterval(S.stream.fallbackTimer); S.stream.fallbackTimer = null; }
};
const stopLive = () => {
  try { S.stream.es?.close(); } catch {}
  stopFallback();
  S.stream = { ticket: null, es: null, fallbackTimer: null, disconnected: false };
};
function ensureOutputState(t) {
  const n = (t && S.route === 'inbox' && (!isMobile() || S.detailOpen)) ? t.number : null;
  if (S.output.ticket !== n || (n && S.output.run !== t.run)) {
    if (n && S.stream.ticket === n) stopLive();
    S.output = blankOutput(n, n ? !isActiveTicket(t) : true);
    S.output.run = t?.run;
  } else if (t && S.output.finished !== !isActiveTicket(t)) {
    const done = !isActiveTicket(t);
    Object.assign(S.output, { finished: done, finishedFetched: false, streamState: done ? 'finished' : 'idle' });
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
  S.output.seen ||= new Set();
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

const scheduleLiveFlush = () => {
  if (S.liveFlushPending) return;
  S.liveFlushPending = true;
  requestAnimationFrame(() => { S.liveFlushPending = false; tickLive(); updateLivePanelDom(); });
};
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
  const changed = Array.isArray(parsed) ? parsed
    : Array.isArray(parsed?.tickets) ? parsed.tickets : parsed?.number ? [parsed] : [];
  if (!changed.length || !S.data) return;
  let selChanged = null;
  const pos = new Map(S.data.tickets.map((t, i) => [t.number, i]));
  for (const nt of changed) {
    if (!nt || nt.number === undefined || S.mergeMoment?.ticket === nt.number) continue;
    const idx = pos.get(nt.number);
    if (idx !== undefined) {
      if (nt.number === S.selected) {
        selChanged = {
          before: S.data.tickets[idx].status, after: nt.status,
          number: nt.number, summary: nt.summary, can_answer: nt.can_answer
        };
      }
      S.data.tickets[idx] = nt;
    } else { pos.set(nt.number, S.data.tickets.length);
      S.data.tickets.push(nt);
    }
  }
  S.data.now = Math.floor(nowSec());
  reconcileMergeState();
  updateChrome();
  refreshInbox();
  if (selChanged && selChanged.before !== selChanged.after) {
    if (selChanged.after === 'question' && selChanged.can_answer === true) { S.focusAnswerPending = selChanged.number; }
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
  es.addEventListener('factory', (ev) => {
    if (S.stream.es === es && S.data) { Object.assign(S.data, JSON.parse(ev.data)); updateChrome(); }
  });
  es.addEventListener('online', (ev) => {
    if (S.stream.es === es && S.data) { S.data.online = JSON.parse(ev.data); updateChrome(); }
  });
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
    const { status, data } = await fetchJson(`/api/output?ticket=${n}&after=${full ? 0 : output.lastSeq}`);
    if (status === 401 || status === 304) return;
    const raw = Array.isArray(data) ? data
      : Array.isArray(data?.lines) ? data.lines : Array.isArray(data?.output) ? data.output : [];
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
  const source = String(raw || '');
  const trimmed = source.trim();
  const tryJson = (txt) => {
    try {
      const o = JSON.parse(txt);
      return (o && typeof o === 'object' && !Array.isArray(o) && ('decision' in o || 'outcome' in o)) ? o : null;
    } catch { return null; }
  };
  const cands = [trimmed, ...Array.from(trimmed.matchAll(/```[^\n]*\n?([\s\S]*?)```/g), (m) => m[1].trim())];
  const a = trimmed.indexOf('{'), b = trimmed.lastIndexOf('}');
  if (a >= 0 && b > a && /"(decision|outcome)"\s*:/.test(trimmed.slice(a, b + 1))) { cands.push(trimmed.slice(a, b + 1)); }
  const picked = cands.map(tryJson).find(Boolean);
  const fields = ['summary', 'title', 'question', 'recommendation', 'decision', 'outcome'];
  let out = picked ? (fields.map((k) => (typeof picked[k] === 'string' ? picked[k].trim() : '')).find(Boolean) || '') : '';
  if (!out) {
    for (const f of fields.slice(0, 4)) {
      const m = trimmed.match(new RegExp(`"${f}"\\s*:\\s*"((?:\\\\.|[^"\\\\])*)`, 'm'));
      if (m) {
        try { out = JSON.parse('"' + m[1] + '"').trim(); }
        catch { out = m[1].replace(/\\"/g, '"').replace(/\\n/g, '\n').replace(/\\\\/g, '\\').trim(); }
        if (out) break;
      }
    }
  }
  out = String(out || source).trim();
  return out && !/[.!?…]$/.test(out) ? out + '.' : out;
}

function stepActionText(ln) {
  const kind = String(ln?.kind || '');
  const raw = stripAnsi(ln?.text).trim();
  if (kind === 'run') {
    if (/^Running\s+/i.test(raw)) {
      const s = stripRepoPrefix(raw);
      return { kind, label: s, full: s, icon: 'run' };
    }
    const noPrefix = raw.replace(/^Ran\s+/i, '');
    const cut = noPrefix.indexOf(': ');
    const s = 'Ran ' + stripRepoPrefix(cut > 0 ? noPrefix.slice(0, cut) : noPrefix).trim();
    return { kind, label: s, full: s, icon: 'run' };
  }
  const meta = { read: [/^Read\s+/i, 'Read ', 'repo'], edit: [/^Edit(?:ed)?\s+/i, 'Edited ', ''] }[kind];
  const s = meta ? meta[1] + (stripRepoPrefix(raw.replace(meta[0], '')).trim() || meta[2]) : stripRepoPrefix(raw);
  return { kind, label: s, full: s, icon: meta ? kind : 'steps' };
}

function buildStepItems(t, run, lines, live) {
  const out = [];
  const nonraw = (Array.isArray(lines) ? lines : []).filter((l) => l && l.kind !== 'raw');
  const st = runStats(t).get(Number(run));
  const wfSteps = (Array.isArray(t.steps) ? t.steps : [])
    .map((s, i) => ({ key: s?.key || 'wf-' + i, name: String(s?.name || s?.key || ''), started_at: Number(s?.started_at || 0), i }))
    .filter((s) => s.started_at > 0 && (!st?.start || !st?.end || (s.started_at >= st.start - 2 && s.started_at <= st.end + 2)))
    .sort((a, b) => (a.started_at - b.started_at) || (a.i - b.i));
  let wfIdx = 0;
  let group = null;
  const flush = () => {
    if (!group) return;
    const g = group;
    group = null;
    if (g.lines.length === 1) {
      out.push({ type: 'action', key: 'step-' + g.lines[0].seq, ...stepActionText(g.lines[0]) });
    } else {
      const label = g.kind === 'read' ? `Read ${g.lines.length} files` : `Ran ${g.lines.length} commands`;
      out.push({ type: 'group', key: `grp-${g.kind}-${g.lines[0].seq}`, kind: g.kind, label, lines: g.lines });
    }
  };
  for (const ln of nonraw) {
    while (wfIdx < wfSteps.length && wfSteps[wfIdx].started_at <= (Number(ln.at) || 0)) {
      flush();
      const s = wfSteps[wfIdx++];
      out.push({ type: 'heading', key: 'wf-head-' + s.key, text: s.name });
    }
    const kind = String(ln.kind || '');
    if (kind === 'say' || kind === 'plan') {
      flush();
      out.push({ type: 'say', key: 'step-' + ln.seq, kind, text: sayStepText(ln.text) });
    } else if (kind === 'read' || kind === 'run') {
      if (group?.kind === kind) group.lines.push(ln);
      else { flush(); group = { kind, lines: [ln] }; }
    } else { flush();
      out.push({ type: 'action', key: 'step-' + ln.seq, ...stepActionText(ln) });
    }
  }
  flush();
  if (live && out.length) out[out.length - 1].newest = true;
  return out;
}

const stepActionEl = (a, key, extra = '') => h('div.live-step.live-action', { class: extra.trim() || null, 'data-key': key, 'data-kind': a.kind },
  h('span.step-ico', { 'aria-hidden': 'true' }, icon(a.icon || 'steps', 12)),
  h('span.step-text', { text: a.label, title: a.full }));

function renderStepList(box, t, run, lines, live) {
  if (!box) return;
  const items = buildStepItems(t, run, lines, live);
  if (!items.length) {
    const text = lines.length ? 'No readable steps yet. Raw output is behind the toggle.' : 'Waiting for the first step…';
    return patchChildren(box, h('div', h('div.live-empty', { text })));
  }
  const frag = document.createDocumentFragment();
  for (const it of items) {
    const newest = it.newest ? 'is-newest' : '';
    if (it.type === 'heading') {
      frag.appendChild(h('div.live-wf-head', { 'data-key': it.key, text: it.text }));
    } else if (it.type === 'say') {
      const paras = String(it.text || '').split(/\n{2,}/).map((x) => x.trim()).filter(Boolean);
      frag.appendChild(h('div.live-step.live-say', { class: newest || null, 'data-key': it.key, 'data-kind': it.kind },
        h('div.step-text', ...(paras.length ? paras : ['']).map((p) => h('p.step-p', { text: p })))));
    } else if (it.type === 'action') { frag.appendChild(stepActionEl(it, it.key, newest));
    } else {
      const fold = `${workKey(t.number, run)}:${it.key}`;
      frag.appendChild(h('details.live-step-group', {
        class: newest || null, 'data-key': it.key, 'data-kind': it.kind, 'data-fold': fold, open: !!S.foldState[fold]
      },
        h('summary',
          h('span.step-ico', { 'aria-hidden': 'true' }, icon(it.kind === 'read' ? 'read' : 'run', 12)),
          h('span.step-text', { text: it.label }),
          h('span.step-group-chevron', { 'aria-hidden': 'true' }, icon('chevronRight', 10))),
        h('div.live-step-group-body', ...it.lines.map((ln) => stepActionEl(stepActionText(ln), 'step-' + ln.seq)))));
    }
  }
  patchChildren(box, frag);
}

const buildRawRow = (ln) => h('div.raw-line', { 'data-key': 'raw-' + ln.seq },
  h('span.raw-at', { text: fmtTime(ln.at) }), h('span.raw-kind', { text: String(ln.kind || 'raw') }),
  h('span.raw-text', { text: stripAnsi(ln.text) }));

function fillRawBox(box, items, emptyText) {
  if (!box) return;
  const seen = box._seenSeqs;
  if (!seen || !box._seeded || items.length < seen.size) {
    box._seenSeqs = new Set(items.map((ln) => ln.seq));
    box._seeded = true;
    return box.replaceChildren(...(items.length ? items.map(buildRawRow) : [h('p.live-empty', { text: emptyText })]));
  }
  const fresh = items.filter((ln) => !seen.has(ln.seq));
  if (!fresh.length) return;
  $('.live-empty', box)?.remove();
  const stepMs = fresh.length > 1 ? Math.min(45, 300 / (fresh.length - 1)) : 0;
  fresh.forEach((ln, i) => {
    const row = buildRawRow(ln);
    seen.add(ln.seq);
    box.appendChild(row);
    animateEl(row,
      [{ opacity: 0, transform: 'translateY(5px)' }, { opacity: 1, transform: 'translateY(0)' }],
      { duration: 160, delay: i * stepMs, easing: 'cubic-bezier(.2,.7,.3,1)', fill: 'backwards' });
  });
}

function syncLivePanel(panel, t, run, lines, initial) {
  const out = S.output;
  const r = Number(run);
  const isCur = r === Number(t.run);
  const rawOpen = !!S.workRawOpen[workKey(t.number, r)];
  const stepsBox = $('.live-steps', panel);
  const rawBox = $('.live-raw', panel);
  const vp = $('.live-viewport', panel);
  const oldTop = vp ? vp.scrollTop : 0;
  const wasBottom = out.autoFollow;
  renderStepList(stepsBox, t, r, lines, isActiveTicket(t) && isCur && t.status === 'running');
  fillRawBox(rawBox, lines, lines.length ? 'No raw output.' : 'No output yet.');
  if (stepsBox) stepsBox.hidden = rawOpen;
  if (rawBox) rawBox.hidden = !rawOpen;
  const toggle = $('.work-raw-toggle', panel.closest('.work-line') || panel);
  if (toggle) {
    toggle.setAttribute('aria-pressed', String(rawOpen));
    setIf($('span', toggle), 'textContent', rawOpen ? 'Show steps' : 'Show raw log');
    if (!initial) toggle.hidden = false;
  }
  const cap = $('.live-cap', panel);
  const newest = $('.live-new', panel);
  if (cap) cap.hidden = !(out.capped && isCur);
  if (newest) newest.hidden = !(isCur && out.newSincePause && !out.autoFollow);
  setAttrIf(panel, 'data-stream-state', out.streamState);
  if (!initial && vp) {
    vp.scrollTop = (isCur && wasBottom) ? vp.scrollHeight : oldTop;
    if (isCur) out.scrollTop = vp.scrollTop;
  }
}

function buildLivePanel(t, run, lines) {
  if (S.output.ticket !== t.number) return null;
  const r = run == null ? Number(t.run) : Number(run);
  const runLines = Array.isArray(lines) ? lines : runOutputLines(t, r);
  if (!(isActiveTicket(t) && r === Number(t.run)) && !runLines.length) return null;
  const panel = h('section.live-panel.work-live', {
    'data-live-panel': '', 'data-run': String(r),
    'data-stream-state': S.output.streamState, 'aria-label': 'Steps'
  },
    h('div.live-cap', { hidden: true },
      h('span.mark', { 'data-state': 'stopped' }, h('span.mark-g'), h('span.mark-w', { text: 'cap' })),
      h('span', { text: 'Output cap reached. The rest was left out.' })),
    h('div.live-viewport', { 'data-live-viewport': '' },
      h('div.live-steps'), h('div.live-raw', { hidden: true }),
      btn('button.work-raw-toggle.live-raw-link', {
        'data-action': 'toggle-raw', 'aria-pressed': 'false', 'data-focus': 'raw-toggle'
      }, h('span', { text: 'Show raw log' }))),
    btn('button.btn.quiet.sm.live-new', { 'data-action': 'live-newest', hidden: true }, h('span', { text: 'New lines' })));
  syncLivePanel(panel, t, r, runLines, true);
  return panel;
}

function updateLivePanelDom() {
  if (S.output?.ticket === null) return;
  for (const panel of $$('[data-live-panel]')) {
    const line = panel.closest('.work-line');
    const n = line ? Number(line.dataset.ticket || 0) : Number(S.output.ticket);
    const run = line ? Number(line.dataset.workRun || 0) : Number(panel.dataset.run || 0);
    const t = findTicket(n);
    if (t) syncLivePanel(panel, t, run, runOutputLines(t, run), false);
  }
  const t = findTicket(S.output.ticket);
  if (!t) return;
  const stats = runStats(t);
  const wls = $$(`.work-line[data-ticket="${t.number}"]`);
  const ids = wls.map((wl) => Number(wl.dataset.workRun || 0));
  const want = ids.slice().sort((a, b) => ((stats.get(a)?.start || 0) - (stats.get(b)?.start || 0)) || (a - b));
  if (wls.length > 1 && ids.join(',') !== want.join(',')) return renderInbox({ preserve: true });
  wls.forEach((wl) => {
    const r = Number(wl.dataset.workRun || 0);
    const st = stats.get(r);
    if (st) setIf($('.work-label', wl), 'textContent', workLineLabel(t, r, r === Number(t.run), st.steps, st));
  });
}

/* ---------- runs and progress tracker ---------- */

function runStats(t) {
  const stats = new Map();
  const events = visibleTimelineItems(t).slice().sort((a, b) => a.at - b.at);
  const msgs = Array.isArray(t.messages) ? t.messages : [];
  let maxRun = Number(t.run) || 0;
  const starts = [];
  for (const ev of events) {
    const mm = ev.text.match(/^Run (\d+) started\.?$/);
    if (mm) {
      const r = Number(mm[1]);
      maxRun = Math.max(maxRun, r);
      starts.push([r, Number(ev.at) || 0]);
    }
  }
  for (const m of msgs) maxRun = Math.max(maxRun, Number(m.run) || 0);
  if (maxRun < 1) return stats;

  const ks = new Array(maxRun + 1).fill(0);
  const knownEnd = new Array(maxRun + 1).fill(0);
  for (const [r, at] of starts) if (r <= maxRun && !ks[r]) ks[r] = at;
  for (const m of msgs) {
    const r = Number(m.run) || 0;
    if (r < 1 || r > maxRun) continue;
    if (m.who === 'person' && !ks[r]) ks[r] = Number(m.at) || 0;
    if (m.who === 'agent' && Number(m.at)) knownEnd[r] = Math.max(knownEnd[r], Number(m.at));
  }
  const curRun = Number(t.run) || 0;
  if (curRun >= 1 && curRun <= maxRun && !ks[curRun]) ks[curRun] = Number(t.started_at || 0);

  const tagged = new Map();
  const sessions = [];
  if (S.output?.ticket === t.number && Array.isArray(S.output.lines)) {
    const untagged = [];
    for (const l of S.output.lines) {
      if (!l || l.kind === 'raw') continue;
      const r = Number(l.run) || 0;
      const at = Number(l.at) || 0;
      if (r > 0) {
        const c = tagged.get(r) || { start: at, end: at, steps: 0 };
        c.steps++;
        if (at && (!c.start || at < c.start)) c.start = at;
        if (at > c.end) c.end = at;
        tagged.set(r, c);
      } else if (at) untagged.push(l);
    }
    untagged.sort((a, b) => (Number(a.at) - Number(b.at)) || ((Number(a.seq) || 0) - (Number(b.seq) || 0)));
    let cur = null;
    for (const l of untagged) {
      const at = Number(l.at);
      if (!cur || (at - cur.end > 30 && events.some((ev) => ev.at >= cur.end && ev.at <= at))) {
        cur = { start: at, end: at, steps: 1 };
        sessions.push(cur);
      } else { cur.end = at;
        cur.steps++;
      }
    }
  }
  while (sessions.length > maxRun) {
    let bi = 1, bg = Infinity;
    for (let i = 1; i < sessions.length; i++) {
      if (sessions[i].start - sessions[i - 1].end < bg) { bg = sessions[i].start - sessions[i - 1].end; bi = i; }
    }
    sessions.splice(bi - 1, 2, {
      start: sessions[bi - 1].start, end: Math.max(sessions[bi - 1].end, sessions[bi].end),
      steps: sessions[bi - 1].steps + sessions[bi].steps
    });
  }
  const byRun = new Map();
  if (sessions.length === maxRun) {
    sessions.forEach((s, i) => byRun.set(i + 1, s));
  } else if (sessions.length) {
    let si = 0;
    for (let r = 1; r <= maxRun && si < sessions.length; r++) {
      const nextStart = r < maxRun ? ks[r + 1] : 0;
      if (ks[r] && sessions[si].start >= ks[r] - 2 && (!nextStart || sessions[si].start < nextStart)) {
        byRun.set(r, sessions[si++]);
      }
    }
    for (let r = 1; r <= maxRun && si < sessions.length; r++) { if (!byRun.has(r)) byRun.set(r, sessions[si++]); }
  }
  const completionRe = /^(Run failed|Agent replied|Agent finished|Pull request|Fixed a conflict|Update failed|Question asked|Updated with main)/;
  for (let r = 1; r <= maxRun; r++) {
    const s = byRun.get(r);
    const tg = tagged.get(r);
    let start = tg ? tg.start : (s?.start || 0);
    let end = tg ? tg.end : (s?.end || 0);
    const steps = (tg?.steps || 0) + (s?.steps || 0);
    if (s) {
      if (s.start && (!start || s.start < start)) start = s.start;
      if (s.end > end) end = s.end;
    }
    if (ks[r] && (!start || ks[r] < start)) start = ks[r];
    const near = end && events.find((ev) => ev.at >= end && ev.at <= end + 10 && completionRe.test(ev.text));
    if (near) end = Math.max(end, Number(near.at) || 0);
    if (knownEnd[r] > end) end = knownEnd[r];
    if (r === curRun) end = Math.max(end, Number(t.ended_at || 0) || nowSec());
    if (!start && end) start = end;
    if (end < start) end = start;
    const runEvs = events.filter((ev) => ev.at >= start && ev.at <= end);
    stats.set(r, {
      start, end, steps, sessionEnd: (tg ? tg.end : s?.end) || start,
      branchOnly: runEvs.length > 0 && runEvs.every((ev) => /^(Updated with |Restored )/i.test(ev.text))
    });
  }
  return stats;
}

function runOutputLines(t, run) {
  const r = Number(run) || 0;
  if (S.output?.ticket !== t.number || !Array.isArray(S.output.lines) || !r) return [];
  const st = runStats(t).get(r);
  return S.output.lines.filter((l) => l && ((Number(l.run) || 0) > 0
    ? Number(l.run) === r
    : (!!st?.start && Number(l.at) >= st.start && Number(l.at) <= st.end)));
}

function workLineLabel(t, run, isCur, steps, bounds) {
  const b = bounds || runStats(t).get(Number(run)) || { start: 0, end: Infinity };
  const running = isCur && t.status === 'running';
  const queued = isCur && t.status === 'queued';
  const secs = (!b.branchOnly && b.start && b.end && Number.isFinite(b.end))
    ? Math.max(0, (running ? nowSec() : b.end) - b.start) : 0;
  const dur = secs > 0 ? fmtDuration(secs) : '';
  const tail = steps ? ` · ${steps} ${steps === 1 ? 'step' : 'steps'}` : '';
  if (running) return 'Working' + (dur ? ' for ' + dur : '') + tail;
  if (queued) return 'Queued' + (steps ? ` · ${steps} earlier ${steps === 1 ? 'step' : 'steps'}` : '');
  return 'Worked' + (dur ? ' for ' + dur : '') + tail;
}

function buildWorkLine(t, run) {
  const isCur = Number(run) === Number(t.run);
  const st = runStats(t).get(Number(run));
  const open = getWorkOpen(t, run, isCur);
  const bodyId = `work-body-${t.number}-${run}`;
  const panel = buildLivePanel(t, run, runOutputLines(t, run));
  return h('section.work-line', {
    class: [isCur && t.status === 'running' && 'is-running', open && 'is-open'],
    'data-work-line': '', 'data-work-run': String(run), 'data-ticket': String(t.number)
  },
    h('div.work-head',
      btn('button.work-toggle', { 'aria-expanded': String(open), 'aria-controls': bodyId, 'data-focus': 'work-' + run },
        h('span.work-chevron', { 'aria-hidden': 'true' }, icon('chevronRight', 12)),
        h('span.work-label', { text: workLineLabel(t, run, isCur, st?.steps || 0, st) }))),
    h('div.work-body', { id: bodyId, hidden: !open },
      panel || h('div.live-empty', { text: 'No output was kept for this run.' })));
}

const TRACKER_ENDS = {
  question: ['Asked you', 'done', 'warn', 'question'],
  no_pr: ['No PR', 'done', 'ok', 'ok'],
  failed: ['Failed', 'failed', 'bad', 'bad'],
  stopped: ['Stopped', 'stopped', 'warn', 'warn']
};

function computeTracker(t) {
  const map = {};
  const stages = (Array.isArray(t.stages) ? t.stages : []) .filter((s) => s?.started_at > 0)
    .sort((a, b) => a.started_at - b.started_at);
  for (const st of stages) if (st.stage && map[st.stage] === undefined) map[st.stage] = Number(st.started_at);
  const { status } = t;
  const running = status === 'running';
  const queued = status === 'queued';
  const active = running || queued;
  const updating = t.updating === true;
  const hasPr = Number(t.pr_number || 0) > 0;
  const created = Number(t.created_at || 0);
  const startedAt = Number(t.started_at || 0);
  const ended = Number(t.ended_at || 0);
  const pick = (...names) => names.map((n) => map[n]).find((v) => v !== undefined);
  const starts = {
    planning: updating ? pick('merging', 'merge', 'updating', 'planning') : map.planning, working: pick('working', 'coding'),
    checking: map.checking
  };
  const order = ['planning', 'working', 'checking'];
  const started = order.map((key) => ({ key, at: starts[key] })) .filter((x) => Number.isFinite(x.at))
    .sort((a, b) => a.at - b.at);
  const lastStarted = started.at(-1)?.key || null;
  const step = (key, label, state, tone, extra = {}) => ({ key, label, state, tone, sub: '', liveSince: null, end: '', ...extra });
  const qEnd = startedAt || (started[0]?.at || 0);
  const steps = [step('queued', 'Queued', queued ? 'live' : created ? 'done' : 'pending', queued ? 'accent' : created ? 'ok' : 'muted', {
    liveSince: queued ? (created || null) : null,
    sub: !queued && created && qEnd > created ? fmtDuration(qEnd - created) : ''
  })];
  const ci = ciEffective(t);
  const fixingCi = isFixingCi(t);
  const noCi = t.ci === 'no_ci' || t.ci_expected === false;
  const wfSteps = (Array.isArray(t.steps) ? t.steps : []).filter((s) => s && (s.name || s.key));
  const workerActive = running || queued;
  if (wfSteps.length) {
    wfSteps.forEach((wf, i) => {
      let rs = String(wf.state || 'pending');
      if (rs === 'live' && !workerActive) rs = status === 'failed' ? 'failed' : 'done';
      const st = Number(wf.started_at || 0);
      const en = Number(wf.ended_at || 0);
      steps.push(step('wf_' + (wf.key || i), String(wf.name || wf.key || ''),
        ['live', 'done', 'failed', 'not_reported'].includes(rs) ? rs : 'pending',
        { live: 'accent', done: 'ok', failed: 'bad' }[rs] || 'muted',
        { liveSince: rs === 'live' ? (st || null) : null, sub: Number.isFinite(wf.cost_usd) ? preciseCost(wf.cost_usd) : (rs === 'done' || rs === 'failed') && st && en > st ? fmtDuration(en - st) : '' }));
    });
  } else {
    const labels = { planning: updating ? 'Merging main' : 'Planning', working: 'Coding', checking: 'Checking' };
    const runSt = runStats(t).get(Number(t.run));
    const keys = order.filter((k, idx) => starts[k] !== undefined || (active && !started.some((x) => order.indexOf(x.key) > idx)));
    for (const key of keys) {
      const start = starts[key];
      if (start === undefined) { steps.push(step(key, labels[key], 'pending', 'muted')); continue; }
      if (running && key === lastStarted && !fixingCi) {
        steps.push(step(key, labels[key], 'live', 'accent', { liveSince: start }));
        continue;
      }
      const later = started.filter((x) => order.indexOf(x.key) > order.indexOf(key) && x.at >= start);
      let end = later.length ? Math.min(...later.map((x) => x.at)) : (ended || 0);
      if (runSt?.branchOnly && start >= runSt.start && end > runSt.sessionEnd) {
        end = Math.max(start, runSt.sessionEnd || start);
      }
      steps.push(step(key, labels[key], 'done', 'ok', { sub: end > start ? fmtDuration(end - start) : '' }));
    }
  }
  const mergingQueue = isMergingQueue(t);
  const noPrEnd = status === 'question' || status === 'no_pr' || ((status === 'failed' || status === 'stopped') && !hasPr);
  const prDone = hasPr || ['pr_open', 'waiting_ci', 'merged', 'closed'].includes(status) || mergingQueue || updating || fixingCi;
  if (!noPrEnd) steps.push(status === 'pr_open' && hasMergeConflict(t)
    ? step('pr', 'Conflicts', 'conflict', 'warn', { end: 'conflict' })
    : step('pr', 'PR open', prDone ? 'done' : 'pending', prDone ? (t.unfinished ? 'warn' : 'ok') : 'muted', {
      title: prDone && ended ? 'PR open ' + fmtTime(ended) : null,
      end: prDone ? (t.unfinished ? 'warn' : 'ok') : ''
    }));
  if (mergingQueue) {
    const qIdx = Math.max(0, ['waiting_ci', 'merging'].indexOf(t.queue_step || 'waiting_ci'));
    const queuedAt = Number(t.queued_at || t.updated_at || 0) || null;
    [['queue_ci', 'CI'], ['ending', 'Merged']].forEach(([k, lab], i) => {
      const state = i < qIdx ? 'done' : i === qIdx ? 'live' : 'pending';
      steps.push(step(k, lab, state, state === 'done' ? 'ok' : state === 'live' ? 'accent' : 'muted', {
        liveSince: state === 'live' ? (i === 0 ? (ciSince(t) || queuedAt) : queuedAt) : null,
        end: i === 1 && state === 'done' ? 'ok' : ''
      }));
    });
  } else {
    const ciSpec = noCi ? ['No CI', 'off', 'muted'] : noPrEnd ? ['CI', 'not_reached', 'muted']
      : fixingCi ? ['Fixing CI', 'live', 'accent', { liveSince: ciSince(t) || startedAt || null }]
      : (status === 'waiting_ci' || ci.state === 'running') ? ['Waiting on CI', 'live', 'accent', { liveSince: ciSince(t) || null }]
      : ci.state === 'passed' ? ['CI passed', 'done', 'ok'] : ci.state === 'failed' ? ['CI failed', 'failed', 'bad']
      : ['CI', 'pending', 'muted'];
    if (!noPrEnd && !noCi) steps.push(step('ci', ...ciSpec));
    if (noPrEnd) {
      const [lab, st, tone, end] = TRACKER_ENDS[status] || ['Result', 'done', 'muted', ''];
      steps.push(step('ending', lab, st, tone, { sub: ended ? fmtTime(ended) : '', end }));
    } else {
      const closed = status === 'closed';
      const merged = status === 'merged';
      steps.push(step('ending', closed ? 'Closed' : 'Merged', closed || merged ? 'done' : 'pending', merged ? 'ok' : 'muted', {
        sub: (closed || merged) && ended ? fmtTime(ended) : '',
        end: closed ? 'closed' : merged ? 'ok' : ''
      }));
    }
  }
  const workDone = !mergingQueue && !noPrEnd && !updating && !fixingCi && !t.unfinished
    && (status === 'pr_open' || status === 'merged') && !hasMergeConflict(t)
    && !(Array.isArray(t.steps) && t.steps.some((s) => s?.state === 'failed'))
    && ci.state !== 'failed' && (noCi || ci.state === 'passed');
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
    const tStr = st.state === 'live' && st.liveSince ? '59s' : st.sub;
    const txt = st.label + (tStr ? ' ' + tStr : '');
    let w = txt.length * 7.5;
    if (ctx) {
      const cs = labelEl && getComputedStyle(labelEl);
      ctx.font = cs?.fontSize && cs?.fontFamily
        ? `${cs.fontWeight || '500'} ${cs.fontSize} ${cs.fontFamily}` : '500 12.5px monospace';
      w = ctx.measureText(txt).width;
    }
    if (w > Math.max(24, col - 2)) { fits = false; break; }
  }
  el.classList.toggle('is-compact', isMobile() || !fits);
}

function buildTracker(t) {
  const info = computeTracker(t);
  const prev = S.trackerPrev[t.number] || {};
  const liveIdx = info.steps.findIndex((s) => s.state === 'live');
  const focusIdx = liveIdx >= 0 ? liveIdx : info.steps.length - 1;
  const timeOf = (st) => (st.state === 'live' && st.liveSince
    ? fmtDuration(Math.max(0, nowSec() - st.liveSince)) : st.sub || '');
  const list = h('ol.tracker-steps', { 'data-count': String(info.steps.length) },
    info.steps.map((st, idx) => {
      const tm = timeOf(st);
      const full = st.title || (st.label + (tm ? ' ' + tm : ''));
      const newly = prev[st.key] && prev[st.key] !== 'live' && st.state === 'live';
      return h('li.tracker-step', {
        class: [idx === focusIdx && 'is-focus-label', newly && 'is-newly-live'],
        'data-key': 'tracker-' + st.key, 'data-step': st.key, 'data-state': st.state,
        'data-tone': st.tone, 'data-end': st.end || null,
        'aria-current': st.state === 'live' ? 'step' : null
      },
        h('span.tracker-seg', { 'aria-hidden': 'true' }),
        h('div.tracker-label-line', { title: full, 'aria-label': full },
          h('span.tracker-label', { text: st.label }),
          h('span.tracker-time', {
            hidden: !tm,
            'data-live-since': st.state === 'live' && st.liveSince ? String(st.liveSince) : null,
            text: tm || null
          })));
    }));
  S.trackerPrev[t.number] = Object.fromEntries(info.steps.map((s) => [s.key, s.state]));
  const f = info.steps[focusIdx];
  const ft = f ? timeOf(f) : '';
  const ff = f ? (f.title || (f.label + (ft ? ' ' + ft : ''))) : '';
  const el = h('section.tracker.tracker-pizza', {
    class: info.workDone ? 'is-work-done' : null,
    'data-tracker': '', 'data-key': 'tracker', 'aria-label': 'Progress'
  },
    list,
    h('div.tracker-compact-line', {
      title: f ? `${ff}, ${focusIdx + 1} of ${info.steps.length}` : null,
      'data-state': f?.state || null, 'data-end': f?.end || null
    },
      h('span.tracker-focus', { title: ff, 'aria-label': ff },
        h('span.tracker-focus-label', { text: f?.label || '' }),
        h('span.tracker-focus-time', {
          hidden: !ft,
          'data-live-since': f?.state === 'live' && f.liveSince ? String(f.liveSince) : null,
          text: ft || null
        })),
      h('span.tracker-count', { text: f ? `${focusIdx + 1} of ${info.steps.length}` : '' })));
  el._info = info;
  layoutTracker(el);
  requestAnimationFrame(() => layoutTracker(el));
  return el;
}

const tickLive = () => {
  const now = nowSec();
  $$('[data-live-since]').forEach((el) => {
    const secs = Math.max(0, now - Number(el.dataset.liveSince));
    el.textContent = el.dataset.liveClock ? fmtClock(secs)
      : el.dataset.liveLabel ? `${el.dataset.liveLabel} · ${fmtDuration(secs)}` : fmtDuration(secs);
  });
};

/* ---------- detail, thread, tabs and composer ---------- */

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
    h('span.row-add', { 'data-key': key ? 'add' : null, text: '+' + c.add }),
    h('span.row-del', { 'data-key': key ? 'del' : null, text: '−' + c.del }));
}

function buildChecksLine(t) {
  const items = [];
  const check = t.check && typeof t.check === 'object' ? t.check : null;
  if (check?.command && !check.pending) {
    const ok = check.passed !== false;
    const label = "Agent's check " + (ok ? 'passed' : 'failed');
    items.push(h('span.checks-item.check-agent', {
      class: ok ? 'ok' : 'bad', title: `${label}: ${check.command}`
    }, icon(ok ? 'check' : 'failed', 12), h('span', { text: `${label}: ${check.command}` })));
  }
  const ci = ciEffective(t);
  if (isMergeStatus(t) || ci.state !== 'none' || t.ci_note || t.ci_url) {
    let label = ['running', 'passed', 'failed'].includes(ci.state) ? ci.label : (t.ci_note || ci.label || 'CI ' + ci.raw);
    let mark = ['running', 'passed', 'failed'].includes(ci.state) ? buildCiMark(ci.state) : null;
    if (ci.state === 'not_run') {
      label = t.ci_needs_ok === true ? 'CI needs your OK' : 'CI runs when you merge';
      mark = null;
    }
    const since = ci.state === 'running' ? ciSince(t) : 0;
    const url = safeUrl(t.ci_url);
    const kids = [
      h('span', { text: label }),
      since > 0 && h('span.ci-time', { 'data-live-since': String(since), text: fmtDuration(Math.max(0, nowSec() - since)) })
    ];
    items.push(h('span.checks-item.check-ci', { 'data-ci': ci.raw }, mark,
      url ? extLink(url, 'a.text-link', ...kids, icon('external', 12)) : h('span.ci-text', ...kids),
      !isViewer() && t.ci_needs_ok === true && btn('button.btn.sm.quiet.tests-run-ci', {
        'data-action': 'run-ci', 'data-ticket': String(t.number),
        'data-focus': 'run-ci-' + t.number, disabled: S.pending.has(t.number), title: 'Allow CI to run'
      }, h('span', { text: S.pending.has(t.number) ? 'Allowing…' : 'Run CI' }))));
  }
  return items.length ? h('p.checks-line.ci-note', { 'aria-label': 'Checks' }, ...items) : null;
}

function buildChecks(t) {
  const tested = Array.isArray(t.tested) ? t.tested : [];
  const untested = Array.isArray(t.untested) ? t.untested : [];
  const detail = buildChecksLine(t);
  if (!tested.length && !untested.length && !detail) return null;
  const col = (items, cls, tone, label, ico) => items.length && h('div.check-col',
    h('h3.sec-label', { class: tone }, h('span', { text: label }), h('span.count', { text: String(items.length) })),
    h('ul.check-list', { class: cls }, items.map((item) => h('li', icon(ico), h('span', mdInline(item))))));
  return h('section.sec', { 'aria-label': 'Tests' }, detail,
    h('div.checks',
      col(tested, 'tested', 'ok', 'Tested', 'check'),
      col(untested, 'untested', 'warn', 'Not tested', 'dash')));
}

function buildOutcome(t) {
  let sp = null;
  if (t.status === 'question' && (t.question || t.recommendation)) {
    sp = ['question', 'Question', 'warn', [
      t.question && mdEl('div', 'q-text md', t.question, true),
      t.recommendation && h('div.sub-block',
        h('div.outcome-label', { text: 'Recommendation' }),
        mdEl('div', 'md', t.recommendation, true))
    ]];
  } else if (t.status === 'failed') {
    const body = stripStaleConflict(t.failure || t.summary) || 'The run stopped before it produced a usable result.';
    sp = ['failure', 'What failed', 'bad', [mdEl('div', 'md', body, true)], 'Failure'];
  } else if (t.status === 'stopped' && t.failure) {
    const f = stripStaleConflict(t.failure);
    if (f && !sameText(f, t.summary)) sp = ['stopped', 'Stopped', 'warn', [mdEl('div', 'md', f, true)]];
  } else if (t.unfinished && t.status === 'pr_open') {
    const msg = `${t.failure ? t.failure + ' ' : ''}PR${t.pr_number ? ' #' + t.pr_number : ''} is open with the gaps listed below. Read them before merging.`;
    sp = ['unfinished', 'Unfinished pull request', 'warn', [mdEl('div', 'md', msg, true)]];
  } else if (t.status === 'no_pr') {
    sp = ['nopr', 'Why no code changed', 'info', [mdEl('div', 'md', t.evidence || t.summary || 'No pull request was needed for this ticket.', true)]];
  }
  return sp && h('section.outcome', { class: sp[0], 'aria-label': sp[4] || sp[1] },
    h('div.outcome-label', { class: sp[2], text: sp[1] }), ...sp[3]);
}

function buildMetaLine(t) {
  const link = (url, ico, text, title) => (url
    ? extLink(url, 'a.det-meta-item.det-meta-link', { title }, icon(ico, 12), h('span', { text }))
    : h('span.det-meta-item', { title }, icon(ico, 12), h('span', { text })));
  const prUrl = safeUrl(t.pr_url);
  const tUrl = safeUrl(t.ticket_url);
  const models = Array.isArray(t.models) ? t.models : [];
  const costTitle = models.length
    ? `${models.length === 1 ? 'Model' : 'Models'}: ${models.join(', ')}` : 'Model: none recorded';
  return h('div.det-meta', { 'aria-label': 'Ticket summary' },
    link(tUrl, 'ticket', ticketRef(t), tUrl ? `Open ticket ${ticketRef(t)} on ${trackerName(t)}` : `Ticket ${ticketRef(t)}`),
    prUrl && link(prUrl, 'prOpen', t.pr_number ? '#' + t.pr_number : 'PR', `Open PR${t.pr_number ? ' #' + t.pr_number : ''} on GitHub`),
    prUrl && countsNode(t, 'det-meta-item det-meta-counts'),
    t.cost_usd != null && h('span.det-meta-item.det-meta-cost', { title: costTitle },
      icon('cost', 12), h('span', { text: fmtCost(t.cost_usd) })));
}

function buildThreadMessage(m) {
  const who = m.who === 'person' ? 'person' : m.who === 'agent' ? 'agent' : 'ticket';
  const text = who === 'agent' ? stripStaleConflict(m.text || '') : (m.text || '');
  if (who === 'agent' && !text) return null;
  const whoText = who === 'person' ? ((!m.name || m.name === S.data?.comment_author) ? 'You' : m.name.replace(/^local:/, ''))
    : (m.name || (who === 'agent' ? 'Agent' : 'Ticket'));
  return h('div.thread-msg', { class: `is-${who}${m.pending ? ' is-sending' : ''}` },
    h('div.msg-meta',
      h('span.msg-who', { text: whoText }), m.at && h('span.msg-at', { text: fmtTime(m.at), title: fmtFull(m.at) }),
      Number(m.run) > 1 && h('span.msg-run', { text: 'run ' + m.run }),
      m.pending && h('span.msg-sending', { text: 'Sending' })),
    mdEl('div', 'msg-text md', text, true));
}

function buildDetailTabs(t) {
  const tabs = [{
    key: 'chat', label: 'Chat',
    body: () => [
      buildThread(t),
      btn('button.chat-latest', { 'data-action': 'chat-latest', hidden: true }, h('span', { text: 'Latest' }))
    ]
  }];
  const plan = planText(t);
  if (plan) tabs.push({ key: 'plan', label: 'Plan', body: () => [mdEl('div', 'md plan-body', plan, true)] });
  const checks = buildChecks(t);
  if (checks) {
    const ci = ciEffective(t);
    const chk = t.check && typeof t.check === 'object' ? t.check : null;
    const mark = ['running', 'passed', 'failed'].includes(ci.state) ? buildCiMark(ci.state)
      : chk?.pending ? buildCiMark('running')
      : chk?.command ? (() => {
        const ic = icon(chk.passed !== false ? 'check' : 'failed', 12);
        ic.classList.add('tab-mark-ico', chk.passed !== false ? 'ok' : 'bad');
        return ic;
      })() : null;
    tabs.push({ key: 'tests', label: 'Tests', mark, body: () => [checks] });
  }
  const decisions = Array.isArray(t.decisions) ? t.decisions : [];
  if (decisions.length) {
    tabs.push({
      key: 'decisions', label: 'Decisions', count: decisions.length,
      body: () => [h('section.sec', { 'aria-label': 'Decisions made' },
        h('ul.decisions', ...decisions.map((it) => h('li', h('span', mdInline(it))))))]
    });
  }
  const timeline = visibleTimelineItems(t);
  if (timeline.length) {
    tabs.push({
      key: 'history', label: 'History', count: timeline.length,
      body: () => [h('section.sec', { 'aria-label': 'History' },
        h('ol.timeline', ...timeline.map((ev) => h('li', { 'data-timeline-key': `${ev.at || 0}|${ev.text}` },
          h('time', { datetime: ev.at ? new Date(ev.at * 1000).toISOString() : null, title: fmtFull(ev.at), text: fmtTime(ev.at) }),
          h('span.tl-mark', { 'aria-hidden': 'true' }),
          h('span.tl-text', mdInline(ev.text))))))]
    });
  }
  let ev = t.evidence || '';
  if (t.status === 'question' && t.summary
    && !sameText(t.summary, t.question) && !sameText(t.summary, t.recommendation) && !sameText(t.summary, ev)) {
    ev = ev ? ev + '\n\n' + t.summary : t.summary;
  }
  if (ev && t.status !== 'no_pr' && !sameText(ev, t.recommendation) && !sameText(ev, t.question)) {
    tabs.push({ key: 'evidence', label: 'Evidence', body: () => [mdEl('div', 'md', ev, true)] });
  }
  return tabs;
}

function selectThreadTab(key, focus) {
  const root = $('.main-pane');
  const b = root && $(`[data-tab="${key}"]`, root);
  if (!b) return;
  S.tabSelected = key;
  storeSet(KEYS.tab, key);
  $$('[role="tab"]', root).forEach((el) => {
    const on = el.dataset.tab === key;
    el.setAttribute('aria-selected', String(on));
    el.tabIndex = on ? 0 : -1;
  });
  const det = $('.detail-pane');
  if (det && S.currentTab) S.tabScroll[`${S.tabTicket || ''}:${S.currentTab}`] = det.scrollTop;
  $$('[role="tabpanel"]', root).forEach((p) => { p.hidden = p.dataset.tabPanel !== key; });
  S.currentTab = key;
  if (det) {
    const saved = S.tabScroll[`${S.tabTicket || ''}:${key}`];
    det.scrollTop = (key === 'chat' && (saved === undefined || S.chatAtBottom)) ? det.scrollHeight : (saved ?? 0);
    const lat = $('.chat-latest', det);
    if (lat) lat.hidden = key !== 'chat' || chatAtBottom(det);
  }
  if (focus) b.focus({ preventScroll: true });
}

function buildThread(t) {
  const wrap = h('article.detail.thread', { 'data-key': 'thread' });
  const msgs = (Array.isArray(t.messages) ? t.messages : []) .slice()
    .sort((a, b) => (Number(a.at) || 0) - (Number(b.at) || 0));
  const first = msgs[0]?.who === 'ticket' ? msgs[0] : null;
  if (first) { const node = buildThreadMessage(first); if (node) wrap.appendChild(node); }
  const rest = first ? msgs.slice(1) : msgs;
  const entries = [];
  const stats = runStats(t);
  for (const m of rest) {
    const node = buildThreadMessage(m);
    if (node) entries.push({ at: Number(m.at) || 0, prio: m.who === 'person' ? 0 : 3, node });
  }
  for (const r of Array.from(stats.keys()).sort((a, b) => a - b)) {
    entries.push({ at: stats.get(r).start || 0, prio: 1, node: buildWorkLine(t, r) });
  }
  const autoEvs = [];
  for (const ev of visibleTimelineItems(t).slice().sort((a, b) => a.at - b.at)) {
    const s = ev.text.replace(/\.$/, '');
    const m = s.match(/^Fixed a conflict (?:with .*? )?in (.+)$/);
    const norm = /^Updated with /.test(s) ? s : m ? 'Fixed a conflict in ' + m[1]
      : /^(Pull request #?\d+|PR) opened$/i.test(s) ? 'PR opened' : /^CI passed$/i.test(s) ? 'CI passed'
      : /^Merged(?: by .*)?$/i.test(s) ? 'Merged' : '';
    if (!norm) continue;
    const last = autoEvs.at(-1);
    last?.text === norm ? last.count++ : autoEvs.push({ at: Number(ev.at) || 0, text: norm, count: 1 });
  }
  for (const ev of autoEvs) {
    const text = ev.count > 1 ? `${ev.text} ×${ev.count}` : ev.text;
    entries.push({ at: ev.at, prio: 2, node: h('div.chat-auto', { 'data-key': `auto-${ev.at}-${text}`, text }) });
  }
  const mf = mergeQueueFailure(t);
  if (mf) {
    const words = mergeFailureWords(mf);
    const at = Number(visibleTimelineItems(t)[0]?.at) || nowSec();
    entries.push({
      at, prio: 2,
      node: h('div.chat-auto.chat-merge-fail', { 'data-key': 'merge-fail', title: words.raw, text: 'Not merged: ' + words.text })
    });
  }
  (Array.isArray(t.steps) ? t.steps : []).forEach((wf, i) => {
    const sum = String(wf?.summary || '').trim();
    const st = String(wf?.state || '');
    if (!sum || (st !== 'done' && st !== 'failed')) return;
    const name = String(wf.name || wf.key || 'Step');
    entries.push({
      at: Number(wf.ended_at || wf.started_at || t.ended_at || 0) || nowSec(), prio: 2,
      node: h('div.chat-auto.chat-step-summary', { 'data-key': `wf-sum-${i}-${name}`, text: `${name}: ${sum}` })
    });
  });
  if (!rest.some((m) => m.who === 'agent' && Number(m.run) === Number(t.run) && stripStaleConflict(m.text || ''))) {
    const reason = t.status === 'no_pr' ? (t.evidence || t.summary || 'No pull request was needed for this ticket.') : '';
    const sumTxt = stripStaleConflict(t.summary || ((t.status === 'stopped' && t.failure)
      ? t.failure : (t.status === 'queued' ? '' : ((STATUS_WORD[t.status] || t.status) + '.'))));
    const parts = [];
    const showSum = t.status !== 'question' && sumTxt && !sameText(sumTxt, t.question) && !sameText(sumTxt, t.recommendation)
      && !sameText(sumTxt, reason) && !(t.status === 'failed' && sameText(sumTxt, t.failure));
    if (showSum) parts.push(mdEl('div', 'md', sumTxt, true));
    const out = buildOutcome(t);
    if (out) parts.push(out);
    if (parts.length) {
      entries.push({
        at: Number(t.ended_at || 0) || nowSec(), prio: 3,
        node: h('div.thread-msg.is-agent',
          h('div.msg-meta', h('span.msg-who', { text: 'Agent' })),
          h('div.thread-reply', ...parts))
      });
    }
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
      label: cancelling ? 'Merging' : ordinal(pos) + ' in line', icon: 'merged',
      disabled: cancelling, title: cancelling ? 'Cancelling merge' : `Merging · ${ordinal(pos)} in line`,
      action: cancelling ? '' : 'merge-cancel', cancelX: !cancelling
    };
  }
  if (S.mergePending.has(n)) {
    return { cls: 'btn primary merge-btn', label: 'Merging', icon: 'prOpen', disabled: true, title: 'Merging pull request', action: '' };
  }
  if (S.mergeConfirm?.ticket === n) {
    const ci = ciEffective(t);
    const title = (hasMergeConflict(t) ? `Fixes the conflict with ${branch}. Esc to cancel.` : `Merges into ${branch}. Esc to cancel.`)
      + (ci.state === 'running' ? ' CI still running.' : ci.state === 'failed' ? ' CI failed.' : '');
    return { cls: 'btn primary merge-btn is-confirming', label: 'Confirm', icon: 'prOpen', disabled: false, title, aria: title, action: 'confirm-merge', progress: true };
  }
  if (t.updating === true) {
    return { cls: 'btn merge-btn updating-btn', label: 'Merging', icon: 'prOpen', disabled: true, title: `Updating with ${branch}…`, action: '' };
  }
  if (mergeChecking(t)) {
    return { cls: 'btn merge-btn checking-btn', label: 'Checking…', icon: 'prOpen', disabled: true, title: 'Checking for conflicts…', action: '' };
  }
  const hasSha = mergeShaReady(t);
  const canMerge = mergeCanArm(t);
  const conflict = hasMergeConflict(t);
  return {
    cls: 'btn primary merge-btn', label: conflict ? 'Fix conflict' : 'Merge PR', icon: 'prOpen',
    disabled: pending || !canMerge,
    title: !hasSha ? 'Ready in a few minutes'
      : canMerge ? (conflict ? `Fix the conflict with ${branch}` : 'Merge this pull request')
      : (conflict ? 'Fix conflict not available' : 'Merge not available'),
    action: canMerge ? 'arm-merge' : ''
  };
}

function buildMergeButton(t, pending) {
  const st = mergeButtonState(t, pending);
  const fade = S.mergeFadeFor === t.number;
  if (fade) { S.mergeFadeFor = null; setTimeout(() => $('[data-key="merge-btn"]')?.classList.remove('is-label-fade'), 200); }
  return btn({
    class: st.cls + (fade ? ' is-label-fade' : ''),
    'data-key': 'merge-btn', 'data-action': st.action || null,
    'data-ticket': String(t.number), 'data-focus': 'merge-' + t.number,
    disabled: st.disabled, title: st.title || null, 'aria-label': st.aria || null
  }, icon(st.icon), actionLabel(st.label, st.label), confirmProgress(st.progress),
    st.cancelX && h('span.merge-cancel-x', { 'aria-hidden': 'true' }, icon('x', 12)));
}

function buildCloseButton(t) {
  const n = t.number;
  const pending = S.closePending.has(n) || S.pending.has(n);
  if (!hasOpenPr(t)) {
    return btn('button.btn.sm.quiet.close-btn', {
      'data-key': 'close-btn', 'data-action': 'close-ticket',
      'data-ticket': String(n), 'data-focus': 'close-' + n, disabled: pending, title: 'Close'
    }, actionLabel('Close', 'Close'));
  }
  const hasField = Object.hasOwn(t, 'can_close') && t.can_close != null;
  const canClose = t.can_close === true;
  const confirming = S.closeConfirm?.ticket === n && canClose;
  const title = !hasField ? 'Coming in a few minutes'
    : canClose ? (confirming ? 'Closes the pull request. Esc to cancel.' : 'Close the pull request')
    : 'Closing not available';
  return btn('button.btn.sm.close-btn', {
    class: confirming ? 'primary is-confirming' : 'quiet',
    'data-key': 'close-btn', 'data-action': confirming ? 'confirm-close' : 'arm-close',
    'data-ticket': String(n), 'data-focus': 'close-' + n,
    disabled: pending || !canClose, title, 'aria-label': confirming ? title : null
  }, actionLabel(confirming ? 'Confirm' : 'Close', confirming ? 'Confirm' : 'Close'), confirmProgress(confirming));
}

function buildThreadHeader(t) {
  const pending = S.pending.has(t.number);
  const viewPr = safeUrl(t.pr_url);
  const branch = baseBranch();
  const notes = [];
  if (isMergeStatus(t)) {
    if (hasMergeConflict(t) && t.updating !== true) {
      notes.push(h('span.merge-message.merge-note.conflict-line', { text: `Conflicts with ${branch}. Fix it to merge.` }));
    } else if (t.updating !== true) {
      const err = S.mergeErrors.get(t.number);
      if (err) notes.push(h('span.merge-message.merge-error', { role: 'alert', text: err }));
    }
  }
  const rowErr = S.rowErrors.get(t.number);
  if (rowErr) notes.push(h('span.merge-message.merge-error', { role: 'alert', text: 'Not cleared: ' + rowErr }));
  if (t.status === 'question' && t.can_answer !== true && !(safeUrl(t.thread_url) || safeUrl(t.ticket_url))) {
    notes.push(h('span.outcome-hint', { text: 'Reply in the thread to continue.' }));
  }
  const prLabel = 'View PR' + (t.pr_number ? ' #' + t.pr_number : '');
  const acts = [
    !isViewer() && displayGroup(t) === 'needs' && buildCloseButton(t),
    viewPr && extLink(viewPr, 'a.btn.sm.quiet.view-pr-btn', {
      'data-key': 'view-pr-btn', title: prLabel, 'aria-label': prLabel, 'data-focus': 'thread-review'
    }, icon('external', 14), actionLabel('View PR', 'View PR')),
    !isViewer() && t.status === 'closed' && t.can_reopen === true && btn('button.btn.sm.quiet.reopen-btn', {
      'data-key': 'reopen-btn', 'data-action': 'reopen', 'data-ticket': String(t.number),
      'data-focus': 'reopen-' + t.number, disabled: pending, title: 'Reopen pull request'
    }, actionLabel('Reopen', 'Reopen')),
    !isViewer() && (isMergeStatus(t) || isMergingQueue(t)) && buildMergeButton(t, pending)
  ].filter(Boolean);
  return h('div.thread-head-wrap', { 'data-key': 'header' },
    h('header.thread-head',
      h('a.back', { href: '/', 'data-focus': 'back-btn' }, icon('arrowLeft'), h('span', { text: 'Inbox' })),
      h('div.thread-head-main',
        h('div.thread-head-top',
          statusIcon(t, true),
          h('h1.thread-title', { 'data-key': 'thread-title', text: t.title || '(untitled)', title: t.title || '' })),
        buildMetaLine(t)),
      acts.length > 0 && h('div.thread-actions', ...acts)),
    notes.length > 0 && h('div.thread-head-sub', h('p.thread-head-line', ...notes)));
}

function answerPlaceholder(t) {
  const n = t?.number !== undefined ? ticketRef(t) : 'this ticket';
  if (t.status === 'question') return 'Answer ' + n;
  if (t.status === 'pr_open') return 'Ask for a change on ' + n;
  if (['running', 'queued', 'waiting_ci'].includes(t.status)) return `Add something for ${n} when this finishes`;
  return ['failed', 'stopped', 'no_pr'].includes(t.status) ? `Add a note on ${n} and try again` : 'Add something for ' + n;
}
function autosizeAnswer(el) {
  if (!el) return;
  el.style.height = 'auto';
  const max = (parseFloat(getComputedStyle(el).lineHeight) || 21) * 8 + 4;
  el.style.height = Math.min(el.scrollHeight, max) + 'px';
  el.style.overflowY = el.scrollHeight > max ? 'auto' : 'hidden';
}

function composerStatusText(t) {
  const mf = mergeQueueFailure(t);
  if (mf) return 'Not merged: ' + mergeFailureWords(mf).text;
  const st = liveStatus(t);
  const out = st.fixing ? 'Fixing CI' + (st.attempt > 1 ? ', try ' + st.attempt : '') : isMergeStatus(t)
      ? (st.updating ? 'Updating with ' + st.branch
        : st.conflict ? `Conflicts with ${st.branch}. Fix it to merge.` : mergeChecking(t) ? 'Checking for conflicts'
        : t.status === 'waiting_ci' ? 'Waiting for CI'
        : ['running', 'passed', 'failed'].includes(st.ci.state) ? st.ci.label : 'Pull request open')
    : st.merging ? queueStepLabel(t)
    : ({ question: 'Waiting for you', running: 'Working', queued: 'Queued', failed: 'Failed', stopped: 'Stopped', no_pr: 'Declined' }[t.status]
      || STATUS_WORD[t.status] || t.status || '');
  return (t.behind === true && out && !/behind/i.test(out)) ? `${out} · Behind ${st.branch}` : out;
}

function updateComposerPrimary(el, t, text) {
  if (!el) return;
  el.dataset.ticket = String(t.number);
  const stop = ['running', 'queued', 'waiting_ci'].includes(t.status) && t.can_stop !== false && !String(text || '').trim();
  const canSend = t.can_answer === true || t.can_message === true;
  el.className = 'composer-send' + (stop ? ' is-stop' : '');
  el.dataset.action = stop ? 'stop' : 'send-answer';
  el.disabled = stop ? S.pending.has(t.number) : (!canSend || !String(text || '').trim() || S.answerSending.has(t.number));
  el.title = stop ? 'Stop' : 'Send';
  el.setAttribute('aria-label', el.title);
  el.replaceChildren(icon(stop ? 'stop' : 'arrowUp', 16));
}

function buildComposer(t) {
  if (isViewer() || !t || t.status === 'merged' || t.status === 'closed') return null;
  const canSend = t.can_answer === true || t.can_message === true;
  const ph = answerPlaceholder(t);
  const ta = h('textarea.answer-input.composer-input', {
    rows: '1', placeholder: ph, 'aria-label': ph, 'data-focus': 'answer-' + t.number,
    disabled: !canSend, title: canSend ? null : 'Coming soon'
  });
  let draft = getDraft(t.number);
  const lastMine = (Array.isArray(t.messages) ? t.messages : []) .slice().reverse()
    .find((m) => m?.who === 'person' && (!m.name || m.name === S.data?.comment_author));
  if (draft && lastMine && draft.trim() === String(lastMine.text || '').trim()) { setDraft(t.number, ''); draft = ''; }
  ta.value = draft;
  const primary = btn('button.composer-send');
  updateComposerPrimary(primary, t, ta.value);
  const since = ciSince(t);
  const ciLive = t.status === 'waiting_ci' || isFixingCi(t) || (t.status === 'pr_open' && ciEffective(t).state === 'running');
  const mf = mergeQueueFailure(t);
  const gh = safeUrl(t.thread_url) || safeUrl(t.ticket_url);
  const acts = [
    t.status === 'question' && t.can_answer === true && t.recommendation && btn('button.btn.sm.quiet.composer-action.use-rec-btn', {
      'data-action': 'use-recommendation', 'data-ticket': String(t.number), title: 'Use the recommendation'
    }, icon('check', 14), actionLabel('Use the recommendation', 'Use')),
    t.status === 'question' && t.can_answer === true && gh && extLink(gh, 'a.btn.sm.quiet.composer-action.answer-gh-link', {
      title: 'Answer on ' + trackerName(t), 'aria-label': 'Answer on ' + trackerName(t)
    }, icon('external', 14), actionLabel('Answer on ' + trackerName(t), trackerName(t))),
    t.status === 'question' && t.can_answer !== true && gh && extLink(gh, 'a.btn.sm.quiet.composer-action', {
      'data-focus': 'answer-link'
    }, h('span', { text: 'Answer in ' + (placeName(gh) || 'the thread') }), icon('arrowRight', 14)),
    t.can_retry && btn('button.btn.sm.quiet.composer-action', {
      'data-action': 'retry', 'data-ticket': String(t.number), title: 'Retry',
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
  ta.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing && e.keyCode !== 229) {
      e.preventDefault();
      sendAnswer(t.number);
    }
  });
  const err = S.answerErrors.get(t.number);
  return h('div.thread-composer', { 'data-key': 'composer-' + t.number, 'data-composer-ticket': String(t.number) },
    err && h('p.answer-error.composer-error', { role: 'alert', text: err }),
    h('div.composer-bar.composer-surface', { 'data-composer': String(t.number) }, ta,
      h('div.composer-row',
        h('div.composer-status', { class: mf ? 'is-warn' : null, title: mf || null },
          statusIcon(t, false), h('span.composer-status-text', { text: composerStatusText(t) }),
          ciLive && since > 0 && h('span.composer-status-time', {
            'data-live-since': String(since), text: fmtDuration(Math.max(0, nowSec() - since))
          })),
        h('div.composer-actions', ...acts), primary)));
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
  const snapshot = cloneTicket(t);
  const now = Math.floor(nowSec());
  t.messages = (Array.isArray(t.messages) ? t.messages : [])
    .concat([{ at: now, who: 'person', name: 'You', text, run: Number(t.run) || 0, pending: true, localId: id }]);
  if (isAnswer) Object.assign(t, { group: 'working', status: 'queued', can_answer: false });
  t.updated_at = now;
  S.answerSending.add(n);
  S.answerErrors.delete(n);
  Object.assign(S, { currentTab: 'chat', tabSelected: 'chat', tabTicket: n, chatForceBottom: true, focusAnswerPending: null });
  storeSet(KEYS.tab, 'chat');
  setDraft(n, '');
  if (ta) { ta.value = ''; ta.style.height = 'auto'; }
  renderInbox({ preserve: true });
  $(`.answer-input[data-focus="answer-${n}"]`)?.focus({ preventScroll: true });
  const params = new URLSearchParams({ csrf: S.data.csrf || '', text, id });
  if (!isAnswer) params.set('number', String(n));
  const res = await postAction(isAnswer ? '/api/answer?t=' + n : '/api/message', params);
  S.answerSending.delete(n);
  const cur = findTicket(n);
  if (res?.ok) {
    S.answerIds.delete(n);
    const sent = cur?.messages?.find((m) => m?.localId === id);
    if (sent) delete sent.pending;
    if (getDraft(n) === text) {
      setDraft(n, '');
      const box = $(`.answer-input[data-focus="answer-${n}"]`);
      if (box?.value === text) box.value = '';
    }
    setSr(`${isAnswer ? 'Answer' : 'Message'} sent for #${n}.`);
    refreshInbox();
  } else {
    if (cur) Object.assign(cur, snapshot);
    const restore = !getDraft(n);
    if (restore) setDraft(n, text);
    S.answerErrors.set(n, res?.error || 'The server did not answer.');
    refreshInbox();
    if (restore) {
      const box = $(`.answer-input[data-focus="answer-${n}"]`);
      if (box) { box.value = text; box.focus({ preventScroll: true }); autosizeAnswer(box); }
    }
    showToast(`Could not send ${isAnswer ? 'answer' : 'message'} for #${n}. ${res?.error || 'The server did not answer.'}`, 'error');
  }
}

/* ---------- inbox rendering ---------- */

const duskDigits = {
    '0': [12, 'M6 1.5a4.4 7.5 0 1 0 0 15 4.4 7.5 0 1 0 0-15z'],
    '1': [12, 'M3.8 4.6C5 3.8 6 2.8 6.6 1.5v15'],
    '2': [12, 'M2.2 5.2C2.5 3.1 4 1.5 6 1.5c2.3 0 4 1.4 4 3.5 0 1.5-.8 2.7-2.1 4L2.3 16.5h8.2'],
    '3': [12, 'M2.5 3.6A3.6 3.2 0 0 1 6 1.5a3 3 0 0 1 0 6M6 7.5a4.5 4.5 0 0 1 0 9 4.5 4.5 0 0 1-3.9-2.3'],
    '4': [12, 'M8.2 16.5v-15L1.6 11.8h9.2'],
    '5': [12, 'M9.5 1.5H3.6L2.9 8.3C3.7 7.6 4.8 7.2 6 7.2c2.6 0 4.4 1.9 4.4 4.6 0 2.8-1.9 4.7-4.5 4.7-1.8 0-3.3-.8-4-2.2'],
    '6': [12, 'M8.6 1.7C4.4 2.4 1.8 6 1.8 12M6 7.5a4.2 4.5 0 1 0 0 9 4.2 4.5 0 1 0 0-9z'],
    '7': [12, 'M1.8 1.5h8.3C7.8 6 6.2 10.5 5.2 16.5'],
    '8': [12, 'M6 1.5a3.2 3.1 0 1 0 0 6.2 3.2 3.1 0 1 0 0-6.2zM6 7.7a4.4 4.4 0 1 0 0 8.8 4.4 4.4 0 1 0 0-8.8z'],
    '9': [12, 'M8.6 1.7C4.4 2.4 1.8 6 1.8 12M6 7.5a4.2 4.5 0 1 0 0 9 4.2 4.5 0 1 0 0-9z', 'rotate(180 6 9)'],
};
function duskCount(number) {
  const digits = String(number);
  const width = 12 * digits.length;
  const svg = svgEl('svg', { viewBox: '0 0 ' + width + ' 28', width: width * .85, height: 23,
    'aria-hidden': true, fill: 'none', stroke: 'currentColor', 'stroke-width': 2, 'stroke-linecap': 'round' });
  Array.from(digits).forEach((digit, i) => {
    const [, d, turn = ''] = duskDigits[digit];
    svg.append(svgEl('path', { d, transform: 'translate(' + i * 12 + ' 0) ' + turn }));
  });
  svg.append(svgEl('path', { d: 'M0 26H' + width + ' M' + (width / 2 - 3) + ' 26a3 3 0 0 1 6 0',
    stroke: 'var(--accent)', 'stroke-width': 1.4 }));
  return h('span.grp-count', {}, h('span.sr-only', { text: digits }), svg);
}

function buildNeedsHeading(rows) {
  const started = hasStartedBy();
  const others = started
    ? S.data.tickets.filter((t) => !isClearedHidden(t.number) && displayGroup(t) === 'needs' && !matchesMine(t)).length : 0;
  return h('div.grp.grp-needs',
    h('span.grp-label', { text: 'Needs you' }), duskCount(rows.length),
    started && mineActive() && others > 0 && h('span.grp-others', { text: `${others} from others` }),
    started && h('span.mine-switch', { role: 'group', 'aria-label': 'Filter' },
      btn('button.mine-btn', { class: !S.mineOnly ? 'is-on' : null, 'data-mine': 'all', 'aria-pressed': String(!S.mineOnly) }, h('span', { text: 'All' })),
      btn('button.mine-btn', { class: S.mineOnly ? 'is-on' : null, 'data-mine': 'mine', 'aria-pressed': String(S.mineOnly) }, h('span', { text: 'Mine' }))));
}

function buildRow(t) {
  const title = t.title || '(untitled)';
  const selected = S.selected === t.number;
  const group = displayGroup(t);
  const gliding = S.rowSections.get(t.number) && S.rowSections.get(t.number) !== group;
  S.rowSections.set(t.number, group);
  const st = liveStatus(t);
  const merging = group === 'merging';
  const liveState = merging ? (st.pos === 1 ? queueStepLabel(t) : ordinal(st.pos) + ' in line')
    : st.fixing ? 'Fixing CI' + (st.attempt > 1 ? ' · try ' + st.attempt : '') : t.status === 'waiting_ci' ? 'Waiting for CI'
    : st.updating ? 'Updating with ' + st.branch : (st.conflict && isMergeStatus(t)) ? 'Conflicts' : null;
  const mf = mergeQueueFailure(t);
  const c = changeCounts(t);
  const left = mf ? h('span.row-notmerged', { 'data-key': 'notmerged', title: mf, text: 'Not merged' })
    : liveState ? h('span.row-live-state', { 'data-key': 'live', title: liveState, text: liveState })
    : (c && !c.add && !c.del) ? h('span.row-nochanges', { 'data-key': 'counts', text: 'No changes' })
    : c ? countsNode(t, 'row-counts', 'counts')
    : ROW_FALLBACK[t.status] ? h('span.row-live-state', { 'data-key': 'state', title: ROW_FALLBACK[t.status], text: ROW_FALLBACK[t.status] })
    : h('span.row-counts', { 'data-key': 'counts', hidden: true });
  const since = merging
    ? (st.pos === 1 ? (t.queue_step === 'waiting_ci' ? ciSince(t) || Number(t.queued_at || 0) : Number(t.queued_at || t.updated_at || 0)) : 0)
    : t.status === 'waiting_ci' ? ciSince(t) || Number(t.updated_at || 0)
    : st.fixing ? Number(t.ci_started_at || t.started_at || t.updated_at || 0)
    : st.updating ? Number(t.queued_at || t.started_at || t.updated_at || 0) : 0;
  const login = String(t.started_by || '');
  let hash = 0;
  for (const ch of login.toLowerCase()) hash = (hash * 31 + ch.charCodeAt(0)) >>> 0;
  const err = S.rowErrors.get(t.number);
  const cls = (!merging && group === 'needs' ? 'needs ' : '') + (selected ? 'is-selected ' : '')
    + (gliding ? 'is-gliding ' : '') + (S.mergeMoment?.ticket === t.number ? 'is-merged ' : '') + (err ? 'has-error' : '');
  const badge = login
    ? h('span.row-badge', { 'data-key': 'badge', 'data-tone': String(hash % 8), title: login, 'aria-label': 'Started by ' + login, text: login.slice(0, 2).toUpperCase() })
    : h('span.row-badge', { 'data-key': 'badge', hidden: true });
  const age = since > 0
    ? h('span.row-age', { 'data-key': 'age', 'data-live-since': String(since), 'data-live-clock': '1', title: fmtFull(t.updated_at), text: fmtClock(Math.max(0, nowSec() - since)) })
    : h('span.row-age', { 'data-key': 'age', text: fmtAge(t.updated_at), title: fmtFull(t.updated_at), 'data-age-at': String(t.updated_at) });
  return h('div.row', { class: cls.trim() || null, 'data-ticket': String(t.number), 'data-key': 'row-' + t.number, 'data-group': group },
    h('a.row-link', {
      class: merging ? 'merge-row-link' : null, href: '/t/' + t.number,
      'data-focus': 'row-' + t.number, 'aria-current': selected ? 'true' : null,
      title: merging ? `${title} · ${ordinal(st.pos)} in line` : title
    },
      h('span.row-ico', { class: merging ? 'merge-row-ico' : null, 'data-key': 'ico' },
        merging ? [icon('merged', 16), st.pos === 1 && h('span.queue-ring', { 'aria-hidden': 'true' })] : statusIcon(t, true)),
      h('span.row-main', { 'data-key': 'main' },
        h('span.row-t', { 'data-key': 'title', text: title, title }),
        h('span.row-subline', { 'data-key': 'subline' }, left,
          h('span.row-right', { 'data-key': 'right' },
            h('span.row-num', { 'data-key': 'num', text: ticketRef(t) }), badge, age)))),
    err && h('div.row-error', { role: 'alert', text: 'Not cleared: ' + err }));
}

function needsWindow(side, rows, top) {
  const start = Math.min(Math.floor(top / ROW_PITCH), Math.max(0, rows.length - 1));
  const first = Math.max(0, start - 12);
  const end = Math.min(rows.length, start + Math.ceil(innerHeight / ROW_PITCH) + 12);
  // Replace resized spacers rather than patching style attributes blocked by CSP.
  const spacer = (edge, count) => {
    const el = h('div', { 'aria-hidden': 'true', 'data-key': edge + count });
    el.style.height = count * ROW_PITCH + 'px';
    return el;
  };
  const nodes = rows.slice(first, end).map(buildRow);
  if (first) nodes.unshift(spacer('above', first));
  if (end < rows.length) nodes.push(spacer('below', rows.length - end));
  const height = innerHeight;
  side.onscroll = () => {
    if (height === innerHeight && Math.abs(Math.floor(side.scrollTop / ROW_PITCH) - start) < 6) return;
    patchChildren(side, h('div', buildNeedsHeading(rows), ...needsWindow(side, rows, side.scrollTop)));
  };
  return nodes;
}

function renderInbox(opts = {}) {
  if (!S.data || (S.route !== 'inbox' && S.route !== 'admin')) return;
  const oldView = $('#view');
  if (S.route === 'inbox' && !oldView) return;
  const oldList = $('#side-main');
  const oldDet = oldView && $('.detail-pane', oldView);
  const listTop = oldList ? oldList.scrollTop : S.listScroll;
  const detTop = oldDet ? oldDet.scrollTop : 0;
  const oldChatBottom = oldDet ? chatAtBottom(oldDet) : true;
  const oldTicket = S.tabTicket;
  const winY = scrollY;
  const ae = document.activeElement;
  const fk = ae?.dataset?.focus || null;
  const caret = (ae?.tagName === 'INPUT' && typeof ae.selectionStart === 'number')
    ? [ae.selectionStart, ae.selectionEnd] : null;
  const inDet = !!ae?.closest?.('.main-pane');
  const inList = !!ae?.closest?.('#side-main, #side-shelves, .sidebar');

  const visible = visibleTickets();
  const needsRows = visible.filter((t) => displayGroup(t) === 'needs');
  if (oldList) {
    let target = opts.preserve && !opts.resetList ? listTop : 0;
    oldList.onscroll = null;
    const nodes = [buildNeedsHeading(needsRows)];
    if (!visible.length) {
      nodes.push(h('div.empty', h('span.empty-k', { text: 'Inbox' }), h('p', { text: 'All clear. Nothing needs you right now.' })));
    } else if (!needsRows.length) { nodes.push(h('div.side-empty', { text: 'Nothing needs you right now.' }));
    } else {
      const idx = opts.reveal ? needsRows.findIndex((t) => t.number === opts.reveal) : -1;
      if (idx >= 0 && Math.abs(idx - Math.floor(target / ROW_PITCH)) > 10) target = idx * ROW_PITCH;
      nodes.push(...needsWindow(oldList, needsRows, target));
    }
    patchChildren(oldList, h('div', ...nodes));
    oldList.scrollTop = target;
    if (oldList.offsetParent !== null) S.listScroll = target;
  }

  const sideShelves = $('#side-shelves');
  if (sideShelves) {
    const cur = currentSidebarTicket();
    const all = S.data.tickets.filter((t) => sidebarTicket(t, cur));
    const defs = [
      ['review', 'Ready for Review', S.shelves.review], ['merging', 'Merging', S.shelves.merging], ['ci', 'Waiting on CI', S.shelves.ci],
      ['working', 'Working', S.shelves.working], ['done', 'Done', S.shelves.done]
    ];
    patchChildren(sideShelves, h('div', ...defs.map(([key, label, open]) => {
      const rows = groupRows(all, key);
      if (!rows.length) open = S.emptyOpen.has(key);
      const pinned = !open && !!cur && rows.some((t) => t.number === cur.number);
      return h('section.shelf', { class: [open && 'is-open', pinned && 'is-pinned'], 'data-shelf': key },
        btn('button.shelf-head', { 'data-shelf-toggle': key, 'aria-expanded': String(open), 'data-focus': 'shelf-' + key },
          h('span.shelf-caret', icon('chevronRight', 12)), h('span.shelf-label', { text: label }),
          h('span.shelf-count', { text: String(rows.length) })),
        (open || pinned) && (!rows.length ? h('div.shelf-empty', { text: 'Nothing running' }) :
          h('div.shelf-list', { class: pinned && 'is-pinned', 'data-shelf-list': key },
            ...(open ? rows : [cur]).map(buildRow))));
    })));
  }

  const selectedRow = $('.shelf-list .row.is-selected');
  if (selectedRow && (opts.reveal || !opts.preserve || selectedRow.classList.contains('is-gliding')))
    selectedRow.scrollIntoView({ block: 'nearest' });
  if (S.route === 'admin') { updateAnalytics(); return updateNav(); }
  const sel = S.missingTicket !== null ? null : (S.selected !== null ? findTicket(S.selected) : null);
  ensureOutputState(sel);
  const view = h('div.view', { id: 'view', class: S.detailOpen ? 'view-detail' : null });
  const detPane = h('section.detail-pane', { 'data-key': 'detail', 'aria-label': 'Ticket detail', tabindex: '-1' });
  if (sel) {
    const tabs = buildDetailTabs(sel);
    const keys = tabs.map((x) => x.key);
    if (S.tabTicket !== sel.number) {
      S.tabTicket = sel.number;
      S.currentTab = (sel.status === 'question' || sel.status === 'running')
        ? 'chat' : (keys.includes(S.tabSelected) ? S.tabSelected : 'chat');
    } else if (!keys.includes(S.currentTab)) { S.currentTab = keys.includes(S.tabSelected) ? S.tabSelected : 'chat';
    }
    const activeKey = S.currentTab || 'chat';
    view.append(buildThreadHeader(sel), buildTracker(sel),
      h('div.thread-tabbar-wrap', { 'data-key': 'tabbar' },
        h('div.tab-bar', { role: 'tablist', 'aria-label': 'Ticket details', 'data-key': 'tabbar-inner' },
          ...tabs.map((tab) => btn('button.tab-btn', {
            role: 'tab', id: 'tab-' + tab.key, 'aria-controls': 'panel-' + tab.key,
            'aria-selected': String(tab.key === activeKey), tabindex: tab.key === activeKey ? '0' : '-1',
            'data-tab': tab.key, 'data-key': 'tab-' + tab.key, 'data-focus': 'tab-' + tab.key
          }, h('span', { text: tab.label }), tab.mark,
            tab.count !== undefined && h('span.tab-count', { text: String(tab.count) }))))));
    for (const tab of tabs) {
      detPane.appendChild(h('div.tab-panel', {
        class: tab.key === 'chat' ? 'chat-panel' : 'tab-panel-body',
        role: 'tabpanel', id: 'panel-' + tab.key, 'aria-labelledby': 'tab-' + tab.key,
        'data-tab-panel': tab.key, 'data-key': 'panel-' + tab.key, hidden: tab.key !== activeKey
      }, ...tab.body()));
    }
    view.appendChild(detPane);
    const comp = buildComposer(sel);
    if (comp) view.appendChild(comp);
  } else if (S.missingTicket !== null) {
    detPane.appendChild(h('div.detail',
      h('a.back', { href: '/', 'data-focus': 'back-btn' }, icon('arrowLeft'), h('span', { text: 'Inbox' })),
      h('div.det-eyebrow', h('span', { text: 'Not found' })),
      h('h2', { text: `Ticket #${S.missingTicket} is not in this inbox.` }),
      h('p.det-summary', { text: 'The link may be old, or the ticket was removed from the list.' }),
      h('div.det-actions',
        h('a.btn.primary', { href: '/', 'data-go': 'inbox' }, icon('arrowLeft'), h('span', { text: 'Back to inbox' })))));
    view.appendChild(detPane);
  } else {
    const empty = !S.data.tickets.length || !visible.length;
    detPane.appendChild(h('div.detail-empty',
      !empty && h('span.empty-k', { text: 'Detail' }), h('h2', { text: empty ? 'All clear.' : 'No ticket selected.' }),
      h('p', { text: empty
        ? 'Nothing needs you right now. New work will show up here when it needs a decision.'
        : 'Pick a ticket from the list to see what happened.' })));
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
      const goEnd = !opts.preserve || !oldDet || opts.resetDetail
        || (oldChatBottom && oldTicket === S.tabTicket) || S.chatForceBottom;
      pane.scrollTop = goEnd ? pane.scrollHeight : detTop;
      S.chatForceBottom = false;
    } else {
      pane.scrollTop = (opts.preserve && !opts.resetDetail && oldTicket === S.tabTicket) ? (saved ?? detTop) : (saved ?? 0);
    }
    if (!pane._chatBound) {
      pane._chatBound = true;
      pane.addEventListener('scroll', () => {
        if (S.currentTab !== 'chat') return;
        const bottom = chatAtBottom(pane);
        S.chatAtBottom = bottom;
        const lat = $('.chat-latest', pane);
        if (lat) lat.hidden = bottom;
      }, { passive: true });
    }
    const lat = $('.chat-latest', pane);
    if (lat) lat.hidden = S.currentTab !== 'chat' || chatAtBottom(pane);
  }
  if (opts.resetWindow) scrollTo(0, 0);
  else if (opts.preserve) scrollTo(0, winY);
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
      if (bottom) {
        S.output.newSincePause = false;
        const nb = $('.live-new', $('#view'));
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
  $('#view')?.replaceWith(errorView('Connection', 'Could not load the inbox.', 'The server did not answer. Try again.', 'reload'));
  updateDocTitle();
}

/* ---------- routing and selection ---------- */

function parsePath() {
  const p = location.pathname;
  if (p === '/admin' || p.startsWith('/admin/')) return { route: 'admin', ticket: null, detail: false };
  const m = p.match(/^\/t\/(\d+)\/?$/);
  return m ? { route: 'inbox', ticket: Number(m[1]), detail: true } : { route: 'inbox', ticket: null, detail: false };
}

function selectRouteTicket(ticket) {
  if (ticket !== null && findTicket(ticket)) {
    S.missingTicket = null;
    S.selected = ticket;
  } else { S.missingTicket = ticket;
    if (S.selected === null || (ticket === null && !findTicket(S.selected))) S.selected = pickDefault();
  }
}

function resetInboxRoute(push) {
  if (push && (S.route !== 'inbox' || location.pathname !== '/')) history.pushState({}, '', '/');
  Object.assign(S, { route: 'inbox', detailOpen: false, canGoBack: false, missingTicket: null });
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
  resetInboxRoute(false);
  renderInbox({ preserve: true });
  updateNav();
  setSr('Back to the inbox list.');
}

function setFilter(f) {
  if (S.route !== 'inbox' || S.detailOpen || location.pathname !== '/') {
    $('.main-pane')?.classList.remove('is-admin');
    resetInboxRoute(true);
  }
  S.missingTicket = null;
  if (f in S.shelves) { S.shelves[f] = true; saveShelfState(); }
  updateNav();
  renderInbox({ preserve: true, resetList: true, resetDetail: true });
  setSr('Showing ' + ({ merging: 'Merging', ci: 'Waiting on CI', working: 'Working', done: 'Done' }[f] || 'Inbox') + '.');
}

function navigateInbox() {
  resetInboxRoute(true);
  if (S.selected === null || !findTicket(S.selected)) S.selected = pickDefault();
  if (S.data) renderInbox({ preserve: true, resetWindow: isMobile() });
  updateNav();
  updateDocTitle();
}

async function navigateAdmin() {
  if (S.route === 'admin' && location.pathname === '/admin') return;
  S.returnTicket = (S.route === 'inbox' && S.selected !== null && (S.detailOpen || !isMobile())) ? S.selected : null;
  S.adminDirty = false;
  history.pushState({}, '', '/admin');
  Object.assign(S, { route: 'admin', detailOpen: false });
  scrollTo(0, 0);
  updateNav();
  if (!S.settings) await loadSettings();
  renderAdmin();
}

function performLeaveAdmin(dest) {
  const ticket = dest?.ticket != null && findTicket(dest.ticket) ? Number(dest.ticket) : null;
  Object.assign(S, { adminDirty: false, discardTarget: null, route: 'inbox' });
  const bar = $('.discard-bar');
  if (bar) bar.hidden = true;
  $('#app')?.classList.remove('view-admin');
  if (ticket !== null) {
    Object.assign(S, { selected: ticket, missingTicket: null, detailOpen: true, canGoBack: false });
    history.pushState({}, '', '/t/' + ticket);
    renderInbox({ preserve: true, resetDetail: true, resetWindow: isMobile() });
    updateNav();
    updateDocTitle();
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
  selectRouteTicket(r.ticket);
  if (S.data) renderInbox({ preserve: true });
  updateNav();
}

function moveSelection(delta) {
  const vis = S.route === 'inbox' && S.data ? visibleTickets() : [];
  if (!vis.length) return;
  const cur = Math.max(0, vis.findIndex((x) => x.number === S.selected));
  const t = vis[Math.max(0, Math.min(vis.length - 1, cur + delta))];
  if (!t) return;
  S.selected = t.number;
  S.missingTicket = null;
  if (S.route === 'inbox' && S.detailOpen && location.pathname !== '/t/' + t.number) {
    history.replaceState(history.state, '', '/t/' + t.number);
  }
  if (t.status === 'question' && t.can_answer === true) S.focusAnswerPending = t.number;
  if (isMobile() && S.detailOpen) {
    renderInbox({ preserve: true, resetDetail: true, resetWindow: true });
    $('.detail-pane')?.focus({ preventScroll: true });
    updateDocTitle();
  } else { renderInbox({ preserve: true, resetDetail: true, reveal: t.number });
    const row = $(`[data-focus="row-${t.number}"]`);
    row?.focus({ preventScroll: true });
    row?.scrollIntoView({ block: 'nearest' });
  }
  setSr(`Ticket ${ticketRef(t)}. ${STATUS_WORD[t.status] || t.status}. ${t.title || ''}`);
}

/* ---------- actions, confirms and undo ---------- */

const appendTimeline = (t, at, text) => { t.timeline = (Array.isArray(t.timeline) ? t.timeline : []).concat([{ at, text }]); };
const setOutcomeSummary = (t, text, now, extra = {}) => Object.assign(t, {
  updated_at: now, summary: text, next: { text, action: 'none', url: '' }, ...extra
});
const markCleared = (t, now) => {
  setOutcomeSummary(t, 'Cleared by you.', now, { group: 'done', can_dismiss: false });
  appendTimeline(t, now, 'Cleared by you');
};
const confirmReady = (kind, t) => {
  const c = S[kind];
  return (t && c && c.ticket === t.number && Date.now() - c.at >= 400) ? c : null;
};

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
    if (shaChanged) {
      const msg = t.head_by === 'factory' ? `Just updated with ${baseBranch()}. Merge again.` : 'The branch changed. Review it again.';
      S.mergeErrors.set(t.number, msg);
    }
    return true;
  }
  return false;
}

async function confirmMerge(t) {
  const c = confirmReady('mergeConfirm', t);
  if (!c) return;
  if (!mergeShaReady(t) || t.head_sha !== c.sha || hasMergeConflict(t) !== c.conflict) {
    cancelConfirm('mergeConfirm', false);
    S.mergeErrors.set(t.number, 'The branch changed. Review it again.');
    return renderInbox({ preserve: true });
  }
  cancelConfirm('mergeConfirm', false);
  S.mergePending.add(t.number);
  S.mergeErrors.delete(t.number);
  S.mergeFadeFor = t.number;
  renderInbox({ preserve: true });
  const res = await postAction(
    (c.conflict ? '/api/fix-conflict?t=' : '/api/merge?t=') + t.number,
    new URLSearchParams({ csrf: S.data?.csrf || '', sha: c.sha })
  );
  S.mergePending.delete(t.number);
  if (!res?.ok) {
    S.mergeErrors.set(t.number, res?.error || 'The server did not answer.');
    return renderInbox({ preserve: true });
  }
  if (res.merged_by) t.merged_by = res.merged_by;
  if (res.ticket) Object.assign(t, res.ticket);
  const queued = !!(res.queued === true || res.status === 'merging' || res.queue_position !== undefined
    || res.queue_step || res.ticket?.status === 'merging' || res.ticket?.group === 'merging');
  if (queued) {
    if (!res.ticket) {
      Object.assign(t, {
        status: 'merging', group: 'merging', queue_position: res.queue_position || t.queue_position || 1,
        ...(res.queue_step && { queue_step: res.queue_step }), ...(res.queued_at && { queued_at: res.queued_at })
      });
    }
    S.mergeMoment = null;
    renderInbox({ preserve: true });
    setSr(`Merge queued for ${ticketRef(t)}.`);
  } else if (c.conflict) { renderInbox({ preserve: true });
    setSr(`Fixing conflict for ${ticketRef(t)}.`);
    loadState({ force: true });
  } else { S.mergeMoment = { ticket: t.number };
    renderInbox({ preserve: true });
    setTimeout(() => finalizeMerge(t.number), reducedMotion() ? 0 : 600);
  }
}

function finalizeMerge(n) {
  S.mergeMoment = null;
  const t = findTicket(n);
  if (t && !isMergingQueue(t)) {
    const now = Math.floor(nowSec());
    Object.assign(t, {
      status: 'merged', group: 'done', can_merge: false, can_dismiss: false,
      can_retry: false, can_stop: false, updated_at: now
    });
    appendTimeline(t, now, 'Merged by you');
    setSr(`Merged #${n}.`);
  }
  renderInbox({ preserve: true });
}

async function cancelMergeQueue(n) {
  const t = findTicket(n);
  if (!t || S.mergeCancelPending.has(n)) return;
  S.mergeCancelPending.add(n);
  S.mergeErrors.delete(n);
  renderInbox({ preserve: true });
  const res = await postAction('/api/merge/cancel?t=' + n,
    new URLSearchParams({ csrf: S.data?.csrf || '', sha: mergeShaReady(t) ? t.head_sha : '' }));
  S.mergeCancelPending.delete(n);
  if (res?.ok) {
    setSr(`Merge cancelled for #${n}.`);
    renderInbox({ preserve: true });
    loadState({ force: true });
  } else {
    const msg = res?.error || 'The server did not answer.';
    S.mergeErrors.set(n, msg);
    renderInbox({ preserve: true });
    showToast(`Could not cancel merge for #${n}. ${msg}`, 'error');
  }
}

async function confirmClose(t) {
  const c = confirmReady('closeConfirm', t);
  if (!c) return;
  cancelConfirm('closeConfirm', false);
  S.closePending.add(t.number);
  renderInbox({ preserve: true });
  const res = await postAction('/api/close?t=' + t.number,
    new URLSearchParams({ csrf: S.data?.csrf || '', sha: c.sha || t.head_sha || '' }));
  S.closePending.delete(t.number);
  if (res?.ok) {
    Object.assign(t, res.ticket || {
      status: 'closed', group: 'done', can_close: false, can_reopen: true, updated_at: Math.floor(nowSec())
    });
    renderInbox({ preserve: true });
    setSr(`Closed ${ticketRef(t)}.`);
    loadState({ force: true });
  } else { renderInbox({ preserve: true });
    showToast(`Could not close ${ticketRef(t)}. ${res?.error || 'The server did not answer.'}`, 'error');
  }
}

async function ticketAction(n, { can, url, mutate, okSr, errVerb, reload, applyRes }) {
  if (S.pending.has(n)) return;
  const t = findTicket(n);
  if (!t || !can(t)) return;
  const snapshot = { ...t };
  const now = Math.floor(Date.now() / 1000);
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
  } else { Object.assign(t, snapshot);
    renderInbox({ preserve: true });
    showToast(`Could not ${errVerb} #${n}. ${res?.error || 'The server did not answer.'}`, 'error');
  }
}

const doStop = (n) => ticketAction(n, {
  can: (t) => t.can_stop, url: '/api/stop?t=' + n, errVerb: 'stop', okSr: (id) => `Stopped #${id}.`,
  mutate: (t, now) => {
    const text = 'Stopped by you. No PR was opened.';
    setOutcomeSummary(t, text, now, {
      group: 'done', status: 'stopped', can_stop: false, can_retry: true, can_dismiss: false, ended_at: now
    });
    appendTimeline(t, now, text);
  }
});
const doRetry = (n) => ticketAction(n, {
  can: (t) => t.can_retry, url: '/api/retry?t=' + n, errVerb: 'retry', okSr: (id) => `Retry queued for #${id}.`,
  mutate: (t, now) => {
    setOutcomeSummary(t, 'Retry queued. The result appears here when it finishes.', now, {
      status: 'queued', group: 'working', run: (Number(t.run) || 0) + 1,
      can_retry: false, can_stop: false, can_dismiss: false,
      started_at: null, created_at: now, ended_at: 0, stages: []
    });
    appendTimeline(t, now, 'Retry queued by you');
  }
});
const doDismiss = (n) => ticketAction(n, {
  can: (t) => t.can_dismiss, url: `/tickets/${n}/dismiss`, errVerb: 'clear',
  okSr: (id) => `Cleared #${id}.`, mutate: markCleared
});
const doRunCi = (n) => ticketAction(n, {
  can: (t) => t.can_run_ci, url: `/tickets/${n}/run-ci`, errVerb: 'allow CI for',
  okSr: (id) => `CI requested for #${id}.`,
  mutate: (t, now) => {
    Object.assign(t, { ci: 'requested', can_run_ci: false, updated_at: now });
    appendTimeline(t, now, 'CI requested by you');
  }
});
const doReopen = (n) => ticketAction(n, {
  can: (t) => t.can_reopen === true, url: '/api/reopen?t=' + n, errVerb: 'reopen',
  okSr: (id) => `Reopened #${id}.`, reload: true,
  applyRes: (t, res) => Object.assign(t, res.ticket || {
    status: 'pr_open', group: 'needs', can_reopen: false, can_close: true
  })
});

async function doPauseToggle() {
  if (S.pausePending || !S.data) return;
  const was = !!S.data.paused;
  S.pausePending = true;
  S.data.paused = !was;
  updateChrome();
  renderInbox({ preserve: true });
  const res = await postAction(was ? '/api/resume' : '/api/pause');
  S.pausePending = false;
  if (res?.ok) setSr(S.data.paused ? 'New work paused.' : 'New work resumed.');
  else {
    S.data.paused = was;
    showToast(`Could not ${was ? 'resume' : 'pause'} new work. ${res?.error || 'The server did not answer.'}`, 'error');
  }
  updateChrome();
  renderInbox({ preserve: true });
}

function updateUndoBar() {
  const bar = $('#undo-bar');
  if (!bar) return;
  const count = S.clearBatch?.ids.size || 0;
  bar.hidden = !count;
  if (count) setIf($('.undo-text', bar), 'textContent', `${S.clearBatch.verb || 'Cleared'} ${count}`);
}
function dropClearBatch(batch) {
  clearTimeout(batch.timer);
  const ids = Array.from(batch.ids);
  if (S.clearBatch === batch) S.clearBatch = null;
  ids.forEach((n) => { S.hiddenCleared.delete(n); S.pending.delete(n); });
  updateUndoBar();
  return ids;
}
function clearRows(nums, opts = {}) {
  if (isViewer() || !S.data) return;
  const ids = [...new Set(nums.map(Number))]
    .filter((n) => Number.isFinite(n) && !isClearedHidden(n) && findTicket(n)?.can_dismiss !== false && findTicket(n));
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
  const finish = () => {
    S.clearAnimTimer = null;
    if (S.data && (S.route === 'inbox' || S.route === 'admin')) renderInbox({ preserve: true, resetDetail: true });
  };
  clearTimeout(S.clearAnimTimer);
  if (!reducedMotion() && rowEls.length) {
    rowEls.forEach((el, i) => {
      el.style.overflow = 'hidden';
      animateEl(el,
        [{ height: el.getBoundingClientRect().height + 'px', opacity: 1 }, { height: '0px', opacity: 0 }],
        { duration: 180, delay: Math.min(i * 22, 220), easing: 'cubic-bezier(.2,.7,.3,1)', fill: 'forwards' });
    });
    S.clearAnimTimer = setTimeout(finish, 180 + Math.min((rowEls.length - 1) * 22, 220));
  } else finish();
}
function undoClear() {
  if (!S.clearBatch) return;
  clearTimeout(S.clearAnimTimer);
  const ids = dropClearBatch(S.clearBatch);
  if (S.data && (S.route === 'inbox' || S.route === 'admin')) renderInbox({ preserve: true, resetDetail: true });
  setSr(`Restored ${ids.length} ${ids.length === 1 ? 'ticket' : 'tickets'}.`);
}
async function commitClearBatch(batch) {
  if (!batch || S.clearBatch !== batch) return;
  clearTimeout(batch.timer);
  S.clearBatch = null;
  updateUndoBar();
  const ids = Array.from(batch.ids);
  const now = Math.floor(Date.now() / 1000);
  const results = await Promise.all(ids.map(async (n) => ({ n, res: await postAction(`/tickets/${n}/dismiss`) })));
  let failed = 0;
  for (const { n, res } of results) {
    const t = findTicket(n);
    if (res?.ok && t) markCleared(t, now);
    else if (!res?.ok) {
      failed++;
      const r = res?.error || 'The server did not answer.';
      S.rowErrors.set(n, r);
      showToast(`Could not clear #${n}. ${r}`, 'error');
    }
    S.hiddenCleared.delete(n);
    S.pending.delete(n);
  }
  if (S.data && (S.route === 'inbox' || S.route === 'admin')) renderInbox({ preserve: true, resetDetail: true });
  failed ? setAlert(`Could not close ${failed} ${failed === 1 ? 'ticket' : 'tickets'}.`)
    : setSr(`${batch.verb || 'Cleared'} ${ids.length}.`);
}
function flushClearOnPageHide() {
  if (!S.clearBatch?.ids.size) return;
  for (const n of dropClearBatch(S.clearBatch)) {
    try {
      fetch(`/tickets/${n}/dismiss`, {
        method: 'POST', body: new URLSearchParams({ csrf: S.data?.csrf || '' }),
        credentials: 'same-origin', keepalive: true, headers: { Accept: 'application/json' }
      });
    } catch {}
  }
}
const clearFinished = () => {
  const rows = (S.data?.tickets || []).filter((t) =>
    !isClearedHidden(t.number) && t.can_dismiss !== false
    && ['failed', 'stopped', 'no_pr'].includes(t.status) && !hasOpenPr(t));
  if (rows.length) clearRows(rows.map((t) => t.number), { verb: 'Cleared' });
};

const ACTIONS = {
  stop: doStop, retry: doRetry, 'run-ci': doRunCi, reopen: doReopen, pause: doPauseToggle,
  'send-answer': sendAnswer, 'arm-merge': (_, t) => t && armMerge(t),
  'confirm-merge': (_, t) => t && confirmMerge(t), 'merge-cancel': cancelMergeQueue,
  'arm-close': (_, t) => t && armClose(t), 'confirm-close': (_, t) => t && confirmClose(t),
  'close-ticket': (n) => clearRows([n], { verb: 'Closed' }),
  dismiss: (n, t) => (t?.group === 'needs' ? clearRows([n]) : doDismiss(n)),
  'use-recommendation': (n, t) => {
    const ta = t?.recommendation && ($(`.answer-input[data-focus="answer-${n}"]`) || $('.answer-input'));
    if (ta) {
      ta.value = t.recommendation;
      setDraft(n, ta.value);
      autosizeAnswer(ta);
      S.answerErrors.delete(n);
      removeAnswerErrorNode();
      ta.focus({ preventScroll: true });
    }
  },
  'chat-latest': () => {
    const det = $('.detail-pane');
    if (det) { det.scrollTop = det.scrollHeight; S.chatAtBottom = true; }
  },
  'toggle-raw': (_, __, el) => {
    const line = el.closest('.work-line');
    if (line) {
      const k = workKey(Number(line.dataset.ticket || 0), Number(line.dataset.workRun || 0));
      S.workRawOpen[k] = !S.workRawOpen[k];
    }
    updateLivePanelDom();
  }, 'live-newest': () => { Object.assign(S.output, { autoFollow: true, newSincePause: false });
    const vp = $('.live-viewport');
    if (vp) { vp.scrollTop = vp.scrollHeight; S.output.scrollTop = vp.scrollTop; }
    updateLivePanelDom();
  },
  reload: async () => {
    if (await loadState({ initial: true, force: true })) { S.detailOpen = parsePath().detail; renderInbox(); updateNav(); }
  },
  'reload-settings': async () => { await loadSettings(); renderAdmin(); }
};
const handleAction = (el) => {
  const n = Number(el.dataset.ticket);
  return ACTIONS[el.dataset.action]?.(n, findTicket(n), el);
};

/* ---------- admin ---------- */

async function loadSettings() {
  try {
    const { status, data } = await fetchJson('/api/settings');
    if (status === 401 || status === 304) return false;
    S.settings = data;
    return true;
  } catch { return false; }
}

const ADMIN_FIELDS = [
  { name: 'spend_limit_usd', label: 'Spending limit per ticket', prefix: '$', inputmode: 'decimal', hint: 'A run stops at this limit. It must be above zero.', num: true },
  { name: 'max_concurrent', label: 'Tickets at once', inputmode: 'numeric', hint: 'Other labelled tickets wait in the queue.', num: true }
];
const ADMIN_SECS = [
  ['Repository', 'Where work starts and where results land.', [], true],
  ['Limits', 'Spending and concurrency caps.', ['spend_limit_usd', 'max_concurrent']]
];
const ADMIN_ICONS = { Connections: 'link', Repository: 'repo', Limits: 'cost', 'Pull requests': 'prOpen', People: 'users' };
const adminSecHead = (title, desc) => h('div.form-sec-head',
  h('h2.sec-label', icon(ADMIN_ICONS[title], 15), h('span', { text: title })),
  h('p', { text: desc }));
async function refreshStartLabels() {
  const box = $('.label-options');
  if (!box) return;
  delete box.dataset.source;
  box.textContent = 'Loading labels…';
  try {
    const { data } = await fetchJson('/api/labels');
    if (!data?.labels) throw Error();
    box.dataset.source = data.source;
    box.replaceChildren(...data.labels.map(name => h('label.wf-check.label-option',
      h('input', { type: 'checkbox', name: 'labels', value: name, checked: data.selected.includes(name), 'data-saved':String(data.selected.includes(name)) }),
      h('span', { text: name }))));
    if (!data.labels.length) box.textContent = 'No labels available.';
  } catch { box.textContent = 'Labels unavailable. Reload to retry.'; }
}

function adminField(f, value) {
  const id = 'f-' + f.name;
  return h('div.field', { class: f.wide ? 'wide' : null },
    h('label', { for: id, text: f.label }),
    h('div.input-wrap', f.prefix && h('span.prefix', { text: f.prefix }),
      h('input.in', {
        class: f.prefix ? 'has-prefix' : null, id, name: f.name, type: 'text',
        value: value == null ? '' : String(value), inputmode: f.inputmode || null,
        autocomplete: 'off', spellcheck: 'false',
        'aria-describedby': `${f.hint ? id + '-hint ' : ''}err-${f.name}`
      })),
    f.hint && h('p.hint', { id: id + '-hint', text: f.hint }),
    h('p.field-error', { id: 'err-' + f.name, 'data-err': f.name, hidden: true }));
}

const personRow = (p, i) => h('div.person',
  h('input.in', {
    type: 'text', value: p.github || '', placeholder: 'github-login', 'data-person': 'github',
    'aria-label': `GitHub login for person ${i + 1}`, autocomplete: 'off',
    spellcheck: 'false', 'aria-describedby': 'err-people'
  }),
  h('input', { type: 'hidden', value: p.chat || '', 'data-person': 'chat' }),
  btn('button.icon-btn.danger', { 'data-remove-person': '', 'aria-label': `Remove person ${i + 1}` }, icon('x')));

const WF_MAX = 8;
const wfReadStep = (st = {}) => ({
  name: String(st.name ?? st.key ?? '').trim(),
  do: String(st.do ?? '').trim(),
  read_only: st.read_only === true,
  model: typeof st.model === 'string' ? st.model.trim() : ''
});
const wfReadSteps = (set) => (Array.isArray(set.workflow_steps) ? set.workflow_steps : [])
  .filter((s) => s && typeof s === 'object').map(wfReadStep);
const wfReadRow = (row) => ({
  name: $('[data-wf="name"]', row).value.trim(),
  do: $('[data-wf="do"]', row).value.trim(),
  read_only: $('[data-wf="read_only"]', row).checked,
  model: $('[data-wf="model"]', row).value.trim()
});

function wfRow(st, i, total) {
  const n = i + 1;
  return h('li.wf-row', { 'data-wf-row': '' },
    h('div.wf-row-head',
      h('span.wf-step-num', { text: n + '.' }),
      h('input.in.wf-name', { type: 'text', value: st.name, placeholder: 'Step name', 'data-wf': 'name',
        'aria-label': `Step ${n} name`, autocomplete: 'off' }),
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
        h('input.in.wf-model', { type: 'text', value: st.model, placeholder: 'Default model', 'data-wf': 'model',
          'aria-label': `Step ${n} model (optional)`, autocomplete: 'off', spellcheck: 'false' }))));
}

function buildWorkflowSection(set) {
  const steps = wfReadSteps(set);
  const wfText = typeof set.workflow === 'string' ? set.workflow : '';
  const wfErr = typeof set.workflow_error === 'string' ? set.workflow_error.trim() : '';
  const repo = String(set.repo || S.data?.repo || '').replace(/^\/+|\/+$/g, '');
  const base = String(set.base_branch || baseBranch() || 'main').trim() || 'main';
  const checkRow = h('div.wf-check-row',
    h('span.wf-step-num', { 'data-wf-check-num': '', text: `${steps.length + 1}.` }),
    h('span.wf-step-name', { text: 'Check' }),
    h('span.wf-tag.wf-tag-factory', { text: 'run by the factory' }));
  const section = h('section.form-sec.wf-sec',
    h('div.form-sec-head', h('h2.sec-label', icon('steps', 15), h('span', { text: 'Workflow' })),
      repo && extLink(`https://github.com/${repo}/edit/${base}/tiny-factory.yaml`, 'a.btn.sm.wf-edit-btn',
        icon('external', 14), h('span', { text: 'Edit on GitHub' }))),
    h('p.hint.wf-help', { text: 'New runs use these steps as saved. Setup, Check and timeout stay in tiny-factory.yaml.' }),
    wfErr && h('p.wf-error', { role: 'alert', text: wfErr }));
  const managed = set.model_provider === true;
  const defaultModel = h('div.field.wf-default',
    h('label', { for: 'f-default_model', text: 'Default model' }),
    h('div.input-wrap', h('input.in', { id: 'f-default_model', name: 'default_model', type: 'text',
      value: set.default_model, placeholder: 'provider/model', autocomplete: 'off', spellcheck: 'false',
      readOnly: managed, disabled: managed, 'aria-describedby': 'f-default_model-hint' })),
    h('p.hint', { id: 'f-default_model-hint', text: managed ? 'Set in Connections → Model. Steps can override it.'
      : 'Used for steps that leave their model blank.' }));
  const list = h('ol.wf-steps', { 'aria-label': 'Workflow steps' });
  const addBtn = btn('button.btn.sm', { 'data-wf-add': '' }, icon('plus', 14), h('span', { text: 'Add step' }));
  const resetBtn = btn('button.btn.sm', { 'data-wf-reset': '' }, h('span', { text: 'Reset to repository steps' }));
  const resetNote = h('div.wf-reset-note', { role: 'status', hidden: true },
    h('span', { text: 'Repository steps will be restored when you save.' }),
    btn('button.btn.sm', { 'data-wf-cancel-reset': '' }, h('span', { text: 'Keep editing' })));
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
        if (b) {
          b.setAttribute('aria-label', label.replace('%', n));
          b.disabled = key === 'up' ? i === 0 : key === 'down' ? i === all.length - 1 : all.length <= 1;
        }
      }
    });
    addBtn.disabled = all.length >= WF_MAX;
    resetBtn.hidden = !set.workflow_custom;
    const count = $('[data-wf-count]', editor);
    if (count) count.textContent = `${all.length} of ${WF_MAX}`;
    $('[data-wf-check-num]', section).textContent = `${all.length + 1}.`;
  };
  list.replaceChildren(...steps.map((st, i) => wfRow(st, i, steps.length)));
  list.addEventListener('click', (e) => {
    const b = e.target.closest('button');
    const row = b?.closest('[data-wf-row]');
    if (!row) return;
    if (b.hasAttribute('data-wf-del')) {
      if (rows().length <= 1) return;
      const next = row.nextElementSibling || row.previousElementSibling;
      row.remove();
      sync();
      setAdminDirty(true);
      $('[data-wf="name"]', next || rows()[0])?.focus();
    } else if (b.hasAttribute('data-wf-up') && row.previousElementSibling) {
      list.insertBefore(row, row.previousElementSibling);
      sync();
      setAdminDirty(true);
    } else if (b.hasAttribute('data-wf-down') && row.nextElementSibling) {
      list.insertBefore(row.nextElementSibling, row);
      sync();
      setAdminDirty(true);
    }
  });
  addBtn.onclick = () => {
    const all = rows();
    if (all.length >= WF_MAX) return;
    const row = wfRow(wfReadStep(), all.length, all.length + 1);
    list.append(row);
    sync();
    setAdminDirty(true);
    $('[data-wf="name"]', row)?.focus();
  };
  resetBtn.onclick = () => {
    if (!confirm('Reset workflow steps to the repository version? Save changes to apply.')) return;
    editor.dataset.wfReset = 'true';
    list.hidden = true;
    addBtn.hidden = true;
    resetBtn.hidden = true;
    resetNote.hidden = false;
    setAdminDirty(true);
  };
  $('[data-wf-cancel-reset]', resetNote).onclick = () => {
    delete editor.dataset.wfReset;
    list.hidden = false;
    addBtn.hidden = false;
    resetNote.hidden = true;
    sync();
    setAdminDirty(true);
  };
  editor.append(
    defaultModel,
    h('div.wf-steps-head', h('h3.wf-subtitle', { text: 'Steps' }), h('span.hint', { 'data-wf-count': '' })),
    list,
    checkRow,
    resetNote,
    h('div.wf-editor-actions', addBtn, resetBtn));
  section.append(editor,
    wfText && h('details.wf-raw', h('summary', { text: 'tiny-factory.yaml' }),
      h('div.code-box', h('pre', { text: wfText }))));
  sync();
  return section;
}

function providerSetup() {
  const repo = S.settings.repo;
  const manifest = JSON.stringify({
    display_information: { name: 'Tiny Factory' },
    features: { bot_user: { display_name: 'Factory', always_online: true } },
    oauth_config: { scopes: { bot: ['chat:write', 'channels:read', 'groups:read', 'app_mentions:read',
      'channels:history', 'groups:history', 'reactions:read'] } },
    settings: { socket_mode_enabled: true, event_subscriptions: {
      bot_events: ['app_mention', 'message.channels', 'message.groups', 'reaction_added'] } }
  }, null, 2);
  const github = 'https://github.com/settings/apps/new?' + new URLSearchParams({
    name: 'Tiny Factory ' + repo.split('/').pop(), url: location.origin, webhook_active: 'false',
    contents: 'write', issues: 'write', pull_requests: 'write', actions: 'write', checks: 'read'
  });
  const root = h('section.form-sec.providers', adminSecHead('Connections', 'Changes here save separately.'));
  const rows = h('div', 'Loading connections…');
  const notice = h('p.hint', { role: 'status' });
  root.append(rows, notice);
  const button = (title, run, primary = false) => {
    const b = btn('button.btn.sm' + (primary ? '.primary' : ''), title);
    b.onclick = run;
    return b;
  };
  const link = (title, url) => extLink(url, 'a.btn.sm', title, icon('external'));
  const copy = (title, value) => button(title, async () => {
    try { await navigator.clipboard.writeText(value); showToast('Copied.'); }
    catch { window.prompt('Copy this value', value); }
  });
  const providerSpecs = () => ({
    github: ['Code · GitHub', [
      h('p', '1. Create a private GitHub App with the suggested permissions and webhooks off.'),
      h('div.provider-actions', link('Create GitHub App', github),
        link('Manage apps', 'https://github.com/settings/apps'), copy('Copy repo', repo)),
      h('p', '2. Install it on ' + repo + ' only. In General, copy the App ID and generate a private key.'),
      h('p', '3. Enter the App ID and choose the .pem file. Already configured: leave the key blank to reuse the saved key.')
    ], [['app_id', 'App ID', '123456'], ['pem', 'Private key (.pem)', '', true]]],
    linear: ['Tickets · Linear', [
      h('p', '1. Create a personal API key with read and comment access.'),
      h('div.provider-actions', link('Create API key', 'https://linear.app/settings/api'),
        link('Workspace members', 'https://linear.app/settings/members')),
      h('p', '2. The team key is the prefix in ENG-123. Copy each member ID from Workspace members and pair it with an approved GitHub login from People.'),
      h('p', '3. Enter the team key, API key and members, then Test connection and Connect. Select Use Linear for tickets.')
    ], [['team', 'Team key', 'ENG'], ['users', 'Team members'],
      ['key', 'API key', 'lin_api_…', true]]],
    slack: ['Chat · Slack', [
      h('p', '1. Create a Slack app from this manifest, install it and invite the bot to your channel.'),
      h('div.provider-actions', copy('Copy manifest', manifest),
        link('Create Slack app', 'https://api.slack.com/apps?new_app=1&manifest_json=' + encodeURIComponent(manifest)),
        link('Manage Slack apps', 'https://api.slack.com/apps')),
      h('p', '2. Under Basic Information, generate an app token with connections:write. Under OAuth & Permissions, copy the Bot User OAuth Token. Copy the Channel ID from channel details.'),
      copy('Copy scope', 'connections:write'),
      h('p', '3. In Slack, open your profile, choose More, then Copy member ID. Pair each member ID with an approved GitHub login from People.')
    ], [['channel', 'Channel ID', 'C…'], ['users', 'Members'], ['bot_token', 'Bot token', 'xoxb-…', true],
      ['app_token', 'App token', 'xapp-…', true]]],
    model: ['Model', [
      h('p', 'Use an OpenAI-compatible HTTPS Chat Completions endpoint. Saved settings apply to new runs.'),
      h('p', 'Use a base URL without credentials, query or fragment. Leave the key blank to keep it for the same URL.')
    ], [['base_url', 'Base URL', 'https://api.openai.com/v1'], ['key', 'API key', 'sk-…', true],
      ['model', 'Default model', 'provider/model']]]
  });
  const rowDefs = [
    ['chat', 'Chat', ['slack'], 'Chat provider'],
    ['tickets', 'Tickets', ['github', 'linear'], 'Ticket source'],
    ['code', 'Code', ['github'], 'Code provider'],
    ['model', 'Model', ['model'], 'Model provider']
  ];
  function render(data, picked = {}) {
    async function submit(provider, action, fields, status) {
      if (action === 'disconnect' && !confirm('Disconnect ' + providerSpecs()[provider][0] +
          '? This stops access here and clears saved credentials. Revoke tokens at the provider separately.')) return;
      const controls = $$('button', rows);
      const previous = data.tickets;
      const selection = $('select[aria-label="Ticket source"]', rows)?.value;
      controls.forEach((b) => { b.disabled = true; });
      status.textContent = action === 'disconnect' ? 'Disconnecting…' : provider === 'model' ? 'Saving…' : 'Checking access…';
      try {
        const body = new URLSearchParams({ ...fields, provider, action, version: data.version, csrf: S.data.csrf });
        const res = await fetch('/api/providers', { method: 'POST', body });
        const next = await res.json();
        if (!res.ok) { status.textContent = next.error || 'Check your settings.'; return; }
        if (action === 'test') { status.textContent = 'Access verified. Nothing saved.'; return; }
        render(next, { tickets: selection });
        notice.textContent = action === 'disconnect' ? 'Disconnected.'
          : provider === 'linear' && next.tickets === 'github' ? 'Connected. Choose Linear above and apply to start importing tickets.'
          : provider === 'model' ? 'Saved. Model provider configured.' : 'Access verified and settings saved.';
        if (provider === 'model') {
          const rowStatus = $('[data-provider-row="model"] [data-provider-status]', rows);
          if (rowStatus) rowStatus.textContent = 'Saved';
          await loadSettings();
          const field = $('#f-default_model');
          if (field && S.settings) { field.value = S.settings.default_model || ''; field.readOnly = field.disabled = Boolean(S.settings.model_provider); }
        }
        if (next.tickets !== previous || provider === next.tickets) refreshStartLabels();
        showToast(notice.textContent);
      } catch { status.textContent = 'Could not confirm the result. Reload to check.'; }
      finally { controls.forEach((b) => { b.disabled = false; }); }
    }
    const cards = rowDefs.map(([kind, label, options, aria]) => {
      const specs = providerSpecs();
      const active = kind === 'tickets' ? (data.tickets === 'linear' ? 'linear' : 'github') : options[0];
      const initial = options.includes(picked[kind]) ? picked[kind] : active;
      const picker = h('select.in', { 'aria-label': aria },
        ...options.map((name) => h('option', { value: name, selected: name === initial },
          kind === 'tickets' && name === 'github' ? 'GitHub Issues' : specs[name][0].split(' · ').pop())));
      if (kind === 'tickets' && data.tickets === 'both') picker.prepend(h('option', { selected: true, disabled: true }, 'Both (deployment)'));
      const headIcon = h('strong.provider-name', brandIcon(initial), h('span', { text: label }));
      const rowStatus = h('span', { 'data-provider-status': '' });
      const forms = {};
      let open = null;
      let apply = null;
      const toggle = button('Configure', () => {
        open = open === picker.value ? null : picker.value;
        sync();
      });
      const row = h('div.provider-row', headIcon, picker, rowStatus, toggle);
      for (const name of options) {
        const state = data[name];
        const status = h('p.hint', { role: 'status' });
        const shared = name === 'github' && kind === 'tickets' && state.configured;
        const form = h('form.provider-form.field', ...(!shared ? specs[name][1] : [
          h('p', '1. GitHub Issues uses the GitHub App under Code below. Test the connection here or change the key under Code.'),
          h('p', '2. Select the labels that start work under Repository and save changes.'),
          h('p', '3. To switch, choose Linear in Tickets, connect your team, then select Use Linear for tickets.')
        ]));
        form.onsubmit = (e) => e.preventDefault();
        const inputs = {};
        const members = h('div.provider-members');
        function addMember(id = '', login = '') {
          const member = name === 'slack' ? 'Slack member ID' : 'Linear member ID';
          const select = h('select.in', { 'aria-label': 'GitHub login' },
            h('option', { value: '' }, 'GitHub login'),
            ...[...new Set([...(S.settings.people || []).map((p) => p.github), login].filter(Boolean))]
              .map((loginName) => h('option', { value: loginName, selected: loginName === login }, loginName)));
          const memberRow = h('div.provider-actions',
            h('input.in', { value: id, placeholder: member, 'aria-label': member }),
            select, button('Remove', () => memberRow.remove()));
          members.append(memberRow);
        }
        let pem = '';
        for (const [key, fieldLabel, placeholder, secret] of specs[name][2]) {
          if (shared) break;
          const input = inputs[key] = h('input.in', { type: secret ? 'password' : 'text', autocomplete: 'off',
            placeholder: secret && state.configured ? 'Leave blank to keep saved value' : placeholder,
            value: state.fields[key] || '', spellcheck: 'false', autocapitalize: 'none' });
          if (key === 'users') {
            const saved = Object.entries(JSON.parse(state.fields.users || '{}'));
            if (!saved.length) addMember();
            for (const [id, login] of saved) addMember(id, login);
            form.append(members, button('Add member', () => addMember()));
          } else if (key === 'pem') {
            const file = h('input.in', { type: 'file', accept: '.pem', 'aria-label': fieldLabel });
            file.onchange = async () => {
              pem = '';
              try { if (file.files[0]) { pem = await file.files[0].text(); status.textContent = 'Key loaded. Test connection before saving.'; } }
              catch { status.textContent = 'Could not read the key file.'; }
            };
            form.append(h('label', fieldLabel, file));
          } else form.append(h('label', fieldLabel, input));
        }
        const send = (action) => {
          const fields = Object.fromEntries(Object.entries(inputs).map(([k, input]) => [k, input.value]));
          if (name === 'github') fields.pem = pem;
          if (inputs.users) {
            const pairs = [...members.children].map((memberRow) => [$('input', memberRow).value.trim(), $('select', memberRow).value]);
            if (!pairs.length || pairs.some(([id, login]) => !id || !login) || new Set(pairs.map(([id]) => id)).size !== pairs.length) {
              status.textContent = 'Pair each unique member ID with a GitHub login. Add approved logins in People first.';
              return;
            }
            fields.users = JSON.stringify(Object.fromEntries(pairs));
          }
          submit(name, action, fields, status);
        };
        const actions = name === 'model' ? [] : [button('Test connection', () => send('test'))];
        if (!shared) actions.push(button(name === 'model' ? 'Save' : state.configured ? 'Save changes' : 'Connect',
          () => send('connect'), true));
        if (state.configured && !shared && name !== 'model') actions.push(button('Disconnect', () => submit(name, 'disconnect', {}, status)));
        form.append(h('div.provider-actions', ...actions), status);
        form.hidden = true;
        forms[name] = form;
      }
      if (kind === 'tickets') {
        apply = button('Apply', () => submit('tickets', 'select', { choice: picker.value }, notice));
        row.append(apply);
      }
      const sync = () => {
        const choice = options.includes(picker.value) ? picker.value : active;
        const state = data[choice];
        headIcon.replaceChildren(brandIcon(choice), h('span', { text: label }));
        rowStatus.title = state.mounted ? 'Configured when the factory was installed.' : '';
        rowStatus.textContent = state.configured ? 'Configured' : 'Not set up';
        toggle.textContent = state.configured ? 'Configure' : 'Set up';
        toggle.setAttribute('aria-expanded', String(open === choice));
        for (const [name, form] of Object.entries(forms)) form.hidden = !(name === choice && open === name);
        if (apply) {
          apply.hidden = choice === data.tickets || !state.configured;
          apply.textContent = 'Use ' + (choice === 'github' ? 'GitHub Issues' : 'Linear') + ' for tickets';
        }
      };
      picker.addEventListener('change', () => { open = null; sync(); });
      sync();
      return h('div.provider-card', { 'data-provider-row': kind }, row, ...Object.values(forms));
    });
    rows.replaceChildren(...cards);
    if (!data.github.configured) notice.textContent = 'Set up GitHub for code before starting work.';
    else if (data.tickets === 'linear' && !data.linear.configured) notice.textContent = 'Set up Linear or switch tickets to GitHub Issues.';
  }
  fetchJson('/api/providers').then(({ data }) => render(data)).catch(() => {
    rows.textContent = 'Connections unavailable. Reload to retry.';
  });
  return root;
}

const preciseCost = (v) => v === 0 ? '$0' : '$' + v.toFixed(v < 0.01 ? 4 : 3);
const settledCost = (t) => Number.isFinite(t.cost_usd) && !['running','queued','publishing'].includes(t.status);
function analyticsCharts() {
  const tickets = S.data?.tickets || [];
  const runs = tickets.filter((t) => t.run > 0);
  const steps = new Map();
  for (const t of runs.filter(settledCost)) for (const step of t.steps || []) {
    if (!Number.isFinite(step.cost_usd)) continue;
    const row = steps.get(step.name) || { sum: 0, count: 0 };
    row.sum += step.cost_usd;
    row.count++;
    steps.set(step.name, row);
  }
  function chart(title, pairs, format = String) {
    const max = Math.max(0.000001, ...pairs.map(([, v]) => v));
    return h('section.chart', h('h3', title), !pairs.length && h('p.hint', 'No samples yet'),
      ...pairs.map(([label, value]) => h('div.bar', h('span', { text: label, title: label }),
        h('progress', { max, value, 'aria-label': label }), h('span', format(value)))));
  }
  function counts(rows, key, labels = []) {
    const bins = new Map(labels.map((k) => [k, 0]));
    for (const row of rows) {
      const k = key(row);
      if (!labels.length || bins.has(k)) bins.set(k, (bins.get(k) || 0) + 1);
    }
    return [...bins];
  }
  const day = (seconds) => new Date(seconds * 1000).toISOString().slice(5, 10);
  const days = Array.from({length: 7}, (_, i) => day(nowSec() - (6 - i) * 86400));
  const duration = (t) => t.ended_at - t.started_at;
  const bucket = (n, limits, labels) => labels[limits.filter((v) => n >= v).length];
  const times = ['< 1m', '1–5m', '5–15m', '15m+'], prices = ['< $0.05', '$0.05–0.25', '$0.25–1', '$1+'];
  return [
    chart('Avg spend per step · samples', [...steps].map(([name, r]) => [name + ' · ' + r.count, r.sum / r.count]), preciseCost),
    chart('Latest starts · UTC', counts(runs.filter((t) => t.started_at >= (Math.floor(nowSec()/86400)-6)*86400), (t) => day(t.started_at), days)),
    chart('Ticket status', counts(tickets, (t) => t.status.replaceAll('_', ' '))),
    chart('PR checks', counts(tickets.filter((t) => t.pr_number), (t) => t.ci || 'none')),
    chart('Runs per ticket', counts(runs, (t) => t.run >= 3 ? '3+' : String(t.run), ['1','2','3+'])),
    chart('Run duration', counts(runs.filter((t) => t.started_at && duration(t) >= 0), (t) => bucket(duration(t), [60,300,900], times), times)),
    chart('Estimated task spend', counts(tickets.filter(settledCost), (t) => bucket(t.cost_usd, [0.05,0.25,1], prices), prices))
  ];
}
function analyticsMetrics() {
  const tickets = S.data?.tickets || [];
  const costs = tickets.filter(settledCost).map((t) => t.cost_usd);
  const sum = costs.reduce((a, b) => a + b, 0);
  return {
    ran: tickets.filter((t) => Number(t.run) > 0).length,
    prs: tickets.filter((t) => t.pr_number || t.pr_url).length,
    merged: tickets.filter((t) => t.status === 'merged').length,
    failed: tickets.filter((t) => t.status === 'failed').length,
    average: costs.length ? preciseCost(sum / costs.length) : 'No data',
    spend: costs.length ? fmtCost(sum) : 'None recorded'
  };
}
function buildAnalyticsSection() {
  const m = analyticsMetrics();
  const cell = (key, label, title) => h('div.field',
    h('span.col-label', { text: label }),
    h('div.fixed-value', { 'data-metric': key, title, text: m[key] }));
  return h('section.form-sec.analytics', { 'data-analytics-panel': '' },
    adminSecHead('Analytics', 'Current tickets · spend covers the latest recorded run per ticket, excluding active runs.'),
    h('div.form-grid.analytics-grid',
      cell('ran', 'Tickets run', 'Tickets with at least one run'),
      cell('prs', 'PRs', 'Tickets with a pull request'),
      cell('merged', 'Merged', 'Tickets with merged status'),
      cell('failed', 'Failures', 'Tickets currently failed'),
      cell('spend', 'Est. spend', 'Estimated cost of the latest finished run on each ticket'),
      cell('average', 'Avg / task', 'Mean of finished tickets with a recorded cost')),
    h('div.charts', ...analyticsCharts()));
}

const EVAL_CMD = 'python3 -m pytest -q tests/test_evals.py';
function evalsBody() {
  if (S.evals.loading) return [h('p.evals-status', { role: 'status', text: 'Loading eval catalog…' })];
  if (S.evals.error) return [h('p.evals-error', { role: 'alert', text: 'Could not load the eval catalog. ' + S.evals.error }),
    btn('button.btn.sm', { 'data-evals-retry': '' }, icon('retry', 14), h('span', { text: 'Try again' }))];
  const data = S.evals.data;
  if (!data || !Array.isArray(data.cases)) return [h('p.evals-status', { text: 'No eval cases loaded.' })];
  const repo = 'curie-eng/tiny-factory';
  const byCat = new Map();
  for (const item of data.cases) {
    const cat = String(item?.category || 'uncategorized');
    if (!byCat.has(cat)) byCat.set(cat, []);
    byCat.get(cat).push(item);
  }
  const groups = [...byCat.entries()].map(([cat, cases]) => h('section.evals-group', { 'data-evals-group': cat },
    h('h3.evals-cat', { text: cat }),
    h('ul.evals-cases', ...cases.map((item) => h('li.evals-case', { 'data-evals-case': String(item?.name || '') },
      h('div.evals-name', { text: String(item?.name || '') }),
      h('ul.evals-criteria', ...(Array.isArray(item?.criteria) ? item.criteria : []).map((c) => h('li', { text: String(c) }))))))));
  return [
    h('p.evals-help', { text: 'These offline tests check factory behavior using scripted inputs. Each case shows expected behavior, not a pass or fail result. Run the command below from the factory repo or open CI. Model quality is not scored.' }),
    h('div.evals-run',
      h('div.code-box', h('pre', h('code', { text: EVAL_CMD }))),
      h('p', repo ? extLink(`https://github.com/${repo}/actions/workflows/check.yml`, 'a.text-link',
        icon('external', 14), h('span', { text: 'GitHub Actions · Check' })) : h('span', { text: 'Public GitHub Actions · Check' })),
      h('p.evals-revision', 'Revision ', h('code', { text: String(data.revision || 'unknown') }))),
    ...groups
  ];
}
function syncEvalsPanel() { const slot = $('[data-evals-panel]'); if (slot) slot.replaceChildren(...evalsBody()); }
async function loadEvals(force = false) {
  if (S.evals.loading || (S.evals.data && !force)) return;
  S.evals.loading = true; S.evals.error = '';
  syncEvalsPanel();
  try {
    const { status, data } = await fetchJson('/static/evals.json');
    if (status === 401) return;
    if (!data || !Array.isArray(data.cases)) throw Error('Unexpected response.');
    S.evals.data = data;
  } catch (err) { S.evals.error = err?.message || 'The server did not answer.'; }
  finally { S.evals.loading = false; syncEvalsPanel(); }
}
function selectAdminTab(name, focus) {
  if (!['settings', 'analytics', 'evals'].includes(name)) return;
  if (name !== S.adminTab) $('.admin-wrap').scrollTop = 0;
  S.adminTab = name;
  $$('[data-admin-tab]').forEach((b) => {
    const on = b.dataset.adminTab === name;
    b.setAttribute('aria-selected', String(on));
    b.tabIndex = on ? 0 : -1;
    if (on && focus) b.focus({ preventScroll: true });
  });
  $$('[data-admin-panel]').forEach((p) => { p.hidden = p.dataset.adminPanel !== name; });
  if (name === 'analytics') updateAnalytics();
  if (name === 'evals' && !S.evals.data && !S.evals.loading) loadEvals();
}
function updateAnalytics() {
  const panel = $('[data-analytics-panel]');
  if (!panel || S.adminTab !== 'analytics') return;
  $('.charts', panel).replaceChildren(...analyticsCharts());
  const m = analyticsMetrics();
  for (const el of $$('[data-metric]', panel)) el.textContent = m[el.dataset.metric];
}

const rules = [
  ['watch_alerts', 'Triage Dependabot alerts', 'Show open alerts and suggested upgrades here after sync. Requires Dependabot alerts read access.'],
  ['auto_ci', 'Request CI on publication', 'Leave off if CI can access secrets. Workflow changes skip CI.'],
  ['repair_ci', 'Repair failed checks', 'Try to reproduce and fix a failure locally.'],
  ['repair_conflicts', 'Resolve merge conflicts', 'Update the PR and run checks. Merging still needs approval.']
];

function buildAdminView() {
  const set = S.settings;
  const sec = (title, desc, body) => h('section.form-sec', adminSecHead(title, desc), body);
  const byName = Object.fromEntries(ADMIN_FIELDS.map((f) => [f.name, f]));
  const form = h('form', { id: 'settings-form', novalidate: true },
    h('p.form-summary', { id: 'form-summary', role: 'alert', hidden: true }),
    ...ADMIN_SECS.map(([title, desc, names, showRepo]) => sec(title, desc, h('div.form-grid',
      showRepo && h('div.field.wide',
        h('span.col-label', { text: 'Repo' }), h('div.fixed-value', { 'data-admin-repo': '', text: set.repo }),
        h('p.hint', { text: 'Set at install.' })),
      showRepo && h('div.field.wide', h('span.col-label', 'Labels that start work'),
        h('div.label-options', {role:'group', 'aria-label':'Labels that start work'}),
        h('p.hint', 'Any selected label can start work, including on existing tickets.')),
      ...names.map((n) => adminField(byName[n], set[n]))))),
    sec('Pull requests', 'One automatic repair per factory PR, within a new run’s limits.',
      h('div.form-grid', ...rules.filter(([key]) => key in set).map(([key, text, hint]) =>
        h('div.field.wide.switch-field',
          h('label.switch-row', h('input.switch-input', {type:'checkbox', role:'switch', name:key, checked:set[key]}),
            h('span.switch-track', h('span.switch-thumb')), h('span.switch-text', text)),
          h('p.hint', hint))))),
    set.watch_alerts && h('div.field', h('strong', 'Dependabot recommendations'),
      !set.alerts ? 'Check GitHub App permissions for Dependabot alerts.'
        : set.alerts === 'pending' ? 'Waiting for sync. Reopen Admin to see results.'
        : !set.alerts.length ? 'No open alerts.' : set.alerts.map(([id, severity, pkg, fix]) =>
          extLink('https://github.com/' + set.repo + '/security/dependabot/' + id, 'a',
            severity + ' · ' + pkg + (fix ? ' · Upgrade to ' + fix : ' · Review mitigations')))),
    sec('People', 'Only these people can start or answer work.', [
      h('div.people',
        h('div.person-head', { 'aria-hidden': 'true' }, h('span', { text: 'GitHub login' }), h('span')),
        ...(Array.isArray(set.people) ? set.people : []).map(personRow)),
      h('div.people-foot',
        btn('button.btn.sm', { 'data-add-person': '' }, icon('plus'), h('span', { text: 'Add person' })),
        h('span.hint', { text: 'One GitHub login per person.' })),
      h('p.field-error', { id: 'err-people', 'data-err': 'people', hidden: true })]),
    buildWorkflowSection(set),
    h('div.form-foot',
      h('span.save-state', { text: 'No unsaved changes' }), h('span.spacer'),
      h('a.btn', { href: '/', 'data-go': 'inbox' }, h('span', { text: 'Back to inbox' }))));
  form.addEventListener('submit', onSaveSettings);
  return form;
}

function renderAdmin() {
  S.route = 'admin';
  syncLive();
  updateChrome();
  updateNav();
  renderInbox({ preserve: true });
  $('.main-pane')?.classList.add('is-admin');
  $('#app')?.classList.remove('detail-open');
  $('#app')?.classList.add('view-admin');
  const tabDefs = [['settings', 'Settings'], ['analytics', 'Analytics'], ['evals', 'Evals']];
  const panel = (key, ...body) => h('div.admin-panel', {
    id: 'admin-panel-' + key, role: 'tabpanel', 'aria-labelledby': 'admin-tab-' + key,
    'data-admin-panel': key, hidden: S.adminTab !== key
  }, ...body);
  const view = S.settings ? h('div.view.admin-view', { id: 'view' },
    h('div.thread-head-wrap.admin-head-wrap', h('header.thread-head.admin-head',
      h('a.back.admin-back', { href: '/', 'data-go': 'inbox', 'data-focus': 'admin-back' },
        icon('arrowLeft'), h('span', { text: 'Back' })),
      h('div.thread-head-main',
        h('div.thread-head-top', h('h1.thread-title', { text: 'Admin' })),
        h('div.det-meta', 'admin / ', h('span', { 'data-repo': '', text: S.data?.repo || S.settings.repo }),
          h('span.sep', { text: '·' }), h('span', { text: 'Changes apply to new runs.' }))),
      h('div.thread-actions.admin-actions',
        h('button.btn.primary.admin-save', { type: 'submit', form: 'settings-form', 'data-focus': 'save-btn', hidden: true },
          icon('check'), h('span.js-save-label', { text: 'Save changes' }))))),
    h('div.admin-tabs-wrap', h('div.tab-bar.admin-tabbar', { role: 'tablist', 'aria-label': 'Admin sections' },
      ...tabDefs.map(([key, label]) => btn('button.tab-btn', {
        role: 'tab', id: 'admin-tab-' + key, 'aria-controls': 'admin-panel-' + key,
        'aria-selected': String(S.adminTab === key), tabindex: S.adminTab === key ? '0' : '-1',
        'data-admin-tab': key, 'data-focus': 'admin-tab-' + key
      }, h('span', { text: label }))))),
    h('div.discard-bar', { role: 'alertdialog', 'aria-label': 'Discard changes', hidden: true },
      h('span.discard-text', { text: 'Discard changes?' }),
      btn('button.btn.sm.danger', { 'data-discard-confirm': 'true' }, h('span', { text: 'Discard' })),
      btn('button.btn.sm', { 'data-discard-cancel': 'true' }, h('span', { text: 'Keep editing' }))),
    h('div.admin-wrap',
      panel('settings', providerSetup(), buildAdminView()),
      panel('analytics', buildAnalyticsSection()),
      panel('evals', h('section.form-sec.evals', { 'data-evals-panel': '' }, ...evalsBody()))))
    : errorView('Settings', 'Could not load settings.', 'The server did not answer. Nothing here has been changed.', 'reload-settings');
  const old = $('#view');
  const scroll = $('.admin-wrap', old)?.scrollTop || 0;
  if (old?.parentNode) old.replaceWith(view);
  if (scroll && S.settings) $('.admin-wrap', view).scrollTop = scroll;
  if (S.settings) { setAdminDirty(false); refreshStartLabels(); }
  updateDocTitle();
  updateChrome();
}

function setAdminDirty(dirty, text) {
  if (dirty && S.route !== 'admin') return;
  S.adminDirty = dirty;
  if (!dirty) S.discardTarget = null;
  const el = $('.save-state');
  const save = $('.admin-save');
  const bar = $('.discard-bar');
  if (el) {
    el.textContent = dirty ? 'Unsaved changes' : (text || 'No unsaved changes');
    el.classList.toggle('is-dirty', dirty);
  }
  if (save) save.hidden = !dirty;
  if (!dirty && bar) bar.hidden = true;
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
  const saveBtn = $('[data-focus="save-btn"]');
  const label = saveBtn && $('.js-save-label', saveBtn);
  if (saveBtn) saveBtn.disabled = true;
  if (label) label.textContent = 'Saving…';

  const fd = new FormData(form);
  const val = (name) => String(fd.get(name) ?? '').trim();
  const people = $$('.person', form)
    .map((row) => ({ github: $('[data-person="github"]', row).value.trim(), chat: $('[data-person="chat"]', row).value.trim() }))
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
  params.set('workflow_revision', set.workflow_revision);
  params.set('default_model', val('default_model') || (set.model_provider ? set.default_model : ''));
  const editor = $('[data-wf-editor]', form);
  const reset = editor?.dataset.wfReset === 'true';
  const steps = editor ? $$('[data-wf-row]', editor).map(wfReadRow) : [];
  if (reset || JSON.stringify(steps) !== JSON.stringify(wfReadSteps(set))) {
    params.set('workflow_edit', reset ? 'reset' : JSON.stringify(steps));
  }
  const res = await postAction('/api/settings', params);
  S.saving = false;
  if (saveBtn) saveBtn.disabled = false;
  if (label) label.textContent = 'Save changes';
  if (res?.ok) {
    await loadSettings();
    renderAdmin();
    setAdminDirty(false, 'Saved · ' + fmtTime(Date.now() / 1000));
    setSr('Settings saved.');
    showToast('Settings saved.');
  } else {
    const entries = Object.entries(res?.fields || {});
    for (const [name, msg] of entries) {
      const slot = $(`[data-err="${name}"]`, form);
      if (slot) { slot.textContent = msg; slot.hidden = false; }
      $$(name === 'people' ? '[data-person]' : `[name="${name}"]`, form)
        .forEach((el) => el.setAttribute('aria-invalid', 'true'));
    }
    if (summary) {
      summary.textContent = res?.error || 'Check the fields marked below.';
      summary.hidden = false;
      if (!entries.length) summary.scrollIntoView({ block: 'center' });
    }
    ($('[aria-invalid="true"]', form)
      || (entries.some(([n]) => n === 'people') ? $('[data-add-person]', form) : null))?.focus();
    setAlert(res?.error || 'Could not save settings.');
    if (!entries.length) showToast(`Could not save settings. ${res?.error || 'The server did not answer.'}`, 'error');
  }
}

/* ---------- events and boot ---------- */

const isModifiedClick = (e) => e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || (e.button !== undefined && e.button !== 0);
const CLICK_ROUTES = [
  ['.pill', (e) => { if (!S.data?.paused) return false; e.preventDefault(); doPauseToggle(); }],
  ['[data-go]', (e, el) => {
    if (isModifiedClick(e)) return false;
    e.preventDefault();
    if (el.dataset.go === 'admin') return S.route === 'admin' ? requestLeaveAdmin() : navigateAdmin();
    return S.route === 'admin' ? requestLeaveAdmin({ ticket: S.returnTicket }) : navigateInbox();
  }], ['[data-discard-cancel]', (e) => { e.preventDefault();
    const b = $('.discard-bar');
    if (b) b.hidden = true;
    S.discardTarget = null;
  }],
  ['[data-discard-confirm]', (e) => { e.preventDefault(); performLeaveAdmin(S.discardTarget || { ticket: S.returnTicket }); }],
  ['[data-undo-clear]', (e) => { e.preventDefault(); undoClear(); }],
  ['[data-logout]', (e) => { e.preventDefault(); $('.logout-form')?.submit(); }],
  ['[data-shelf-toggle]', (e, el) => {
    e.preventDefault();
    const key = el.dataset.shelfToggle;
    if (!(key in S.shelves)) return;
    if (el.querySelector('.shelf-count').textContent === '0') {
      if (S.emptyOpen.has(key)) S.emptyOpen.delete(key);
      else S.emptyOpen.add(key);
    } else S.shelves[key] = !S.shelves[key];
    saveShelfState();
    renderInbox({ preserve: true });
  }],
  ['.row', (e, el) => {
    if (isModifiedClick(e)) return false;
    e.preventDefault();
    return S.route === 'admin' ? requestLeaveAdmin({ ticket: Number(el.dataset.ticket) })
      : openTicket(Number(el.dataset.ticket), true);
  }],
  ['.back', (e) => { if (isModifiedClick(e)) return false; e.preventDefault(); goBackToList(); }],
  ['[data-toast-close]', () => hideToast()],
  ['[data-add-person]', () => {
    const p = $('.people');
    if (!p) return;
    const r = personRow({ github: '', chat: '' }, $$('.person', p).length);
    p.appendChild(r);
    $('input', r)?.focus();
    setAdminDirty(true);
  }],
  ['[data-remove-person]', (_, el) => {
    const r = el.closest('.person'), p = r?.parentElement;
    r?.remove();
    $('.person input', p)?.focus();
    setAdminDirty(true);
  }], ['.work-toggle', (e, el) => { e.preventDefault();
    const line = el.closest('.work-line');
    const n = Number(line?.dataset.ticket || 0), run = Number(line?.dataset.workRun || 0);
    const open = el.getAttribute('aria-expanded') !== 'true';
    S.workOpen[workKey(n, run)] = open;
    storeSetJson(KEYS.workOpen, S.workOpen);
    applyWorkOpen(n, run, open);
  }],
  ['[data-admin-tab]', (e, el) => { e.preventDefault(); selectAdminTab(el.dataset.adminTab, false); }],
  ['[data-evals-retry]', (e) => { e.preventDefault(); loadEvals(true); }],
  ['.tab-bar [data-tab]', (e, el) => { e.preventDefault(); selectThreadTab(el.dataset.tab, false); }],
  ['[data-mine]', (e, el) => {
    e.preventDefault();
    S.mineOnly = el.dataset.mine === 'mine';
    storeSet(KEYS.mine, S.mineOnly ? '1' : '0');
    renderInbox({ preserve: true });
  }],
  ['[data-action]', (_, el) => handleAction(el)]
];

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
    for (const [kind, cls, act] of [['closeConfirm', '.close-btn', 'confirm-close'], ['mergeConfirm', '.merge-btn', 'confirm-merge']]) {
      if (S[kind] && !e.target.closest(cls)) {
        cancelConfirm(kind, false);
        setTimeout(() => {
          if (S.route === 'inbox' && S.data && !S[kind] && $(`[data-action="${act}"]`)) renderInbox({ preserve: true });
        }, 0);
      }
    }
    for (const [sel, fn] of CLICK_ROUTES) {
      const el = e.target.closest(sel);
      if (el && fn(e, el) !== false) return;
    }
  });
  document.addEventListener('toggle', (e) => {
    const d = e.target;
    if (d?.matches?.('details[data-fold]')) {
      S.foldState[d.dataset.fold] = !!d.open;
      storeSetJson(KEYS.folds, S.foldState);
    }
  }, true);
  document.addEventListener('input', (e) => {
    const form = e.target.closest?.('#settings-form');
    if (!form) return;
    setAdminDirty(true);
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
    const t = e.target;
    const mod = e.ctrlKey || e.metaKey;
    const inField = !!t?.closest?.('input, textarea, select, [contenteditable="true"]');
    const tabEl = t?.closest?.('.tab-bar [data-tab]');
    if (tabEl && ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End'].includes(e.key)) {
      const all = $$('.tab-bar [data-tab]');
      const idx = cycleIndex(all.length, all.indexOf(tabEl), e.key);
      if (all[idx]) { e.preventDefault(); selectThreadTab(all[idx].dataset.tab, true); }
      return;
    }
    const adminTabEl = t?.closest?.('[data-admin-tab]');
    if (adminTabEl && ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End'].includes(e.key)) {
      const all = $$('[data-admin-tab]');
      const idx = cycleIndex(all.length, all.indexOf(adminTabEl), e.key);
      if (all[idx]) { e.preventDefault(); selectAdminTab(all[idx].dataset.adminTab, true); }
      return;
    }
    if (mod && !e.altKey && (e.key === 'k' || e.key === 'K')) {
      e.preventDefault();
      return S.route === 'admin' ? requestLeaveAdmin() : quickDialog.open ? quickDialog.close() : openQuick();
    }
    if (mod && !e.altKey && (e.key === 'b' || e.key === 'B')) { e.preventDefault(); return toggleSidebar(); }
    if (quickDialog.open) return handleQuickKey(e);
    if (e.key === '/' && !inField && !mod && !e.altKey) { e.preventDefault(); return openQuick(); }
    for (const [kind, prefix] of [['closeConfirm', 'close-'], ['mergeConfirm', 'merge-']]) {
      if (S[kind] && e.key === 'Escape') {
        e.preventDefault();
        const n = S[kind].ticket;
        cancelConfirm(kind, false);
        renderInbox({ preserve: true });
        return $(`[data-focus="${prefix}${n}"]`)?.focus({ preventScroll: true });
      }
    }
    if ((e.key === '[' || e.key === ']') && !inField && !mod && !e.altKey) {
      e.preventDefault();
      return toggleThemeMode();
    }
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
      if (sel && sel.group === 'needs' && sel.can_dismiss !== false && !isClearedHidden(sel.number)) {
        e.preventDefault();
        clearRows([sel.number]);
      }
    }
  });
  addEventListener('popstate', onPopState);
  addEventListener('pagehide', flushClearOnPageHide);
  addEventListener('resize', () => { $('#side-main')?.onscroll?.(); $$('[data-tracker]').forEach(layoutTracker); });
  matchMedia(MOBILE_MQ).addEventListener('change', () => {
    $$('[data-tracker]').forEach(layoutTracker);
    if (S.route === 'inbox' && S.data) renderInbox({ preserve: true });
  });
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
    selectRouteTicket(r.ticket);
    const initTicket = S.selected != null ? findTicket(S.selected) : null;
    if (initTicket?.status === 'question' && initTicket.can_answer === true) S.focusAnswerPending = initTicket.number;
    renderInbox();
    updateNav();
  } else if (!S.data) renderLoadError();
}

if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', init);
else init();
