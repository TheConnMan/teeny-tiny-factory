import { handleQuickKey, initQuickUI, initShellUI, loadShelfState, openQuick, quickDialog, renderInbox,
  renderLoadError, renderQuick, saveShelfState, ticketRef } from './inbox.js';
import { applyWorkOpen, selectThreadTab, sendAnswer, tickLive, updateLivePanelDom } from './detail.js';
import { clearSettingsErrors, labelPickerApi, loadSettings, personRow, renderAdmin, selectAdminTab,
  setAdminDirty } from './admin.js';
/* Tiny Factory app · plain module, no library, no outside requests */

export const KEYS = {
  shelfQ: 'ttf.shelf.queued', shelfW: 'ttf.shelf.working', shelfC: 'ttf.shelf.ci',
  folds: 'ttf.folds.v1', tab: 'ttf.tab.v2', mine: 'ttf.mine.v1', workOpen: 'ttf.workopen.v1'
};
export const SHELF_KEYS = [['review', 'ttf.shelf.review'], ['queued', KEYS.shelfQ], ['working', KEYS.shelfW], ['ci', KEYS.shelfC]];

const SVG_NS = 'http://www.w3.org/2000/svg';
const ICONS = {
  arrowRight: 'M3 8h9.4M8.8 4.2 12.6 8l-3.8 3.8',
  arrowUp: 'M8 13V3.2M4.2 7 8 3.2 11.8 7',
  arrowLeft: 'M13 8H3.6M7.2 4.2 3.4 8l3.8 3.8',
  external: 'M6.4 3.2h6.4v6.4M12.8 3.2 6.6 9.4M9.4 3.2H4.2a1 1 0 0 0-1 1v7.6a1 1 0 0 0 1 1h7.6a1 1 0 0 0 1-1V6.6',
  stop: 'M4.5 4.5h7v7h-7z',
  retry: 'M12.8 8a4.8 4.8 0 1 1-1.5-3.5M12.8 2.9v2.8H10',
  check: 'M3 8.5l3.1 3L13 4.5',
  x: 'M3.5 3.5l9 9M12.5 3.5l-9 9',
  plus: 'M8 3.5v9M3.5 8h9',
  sliders: 'M2.5 4.5h5.5M10.5 4.5h3M2.5 8h2M7 8h6.5M2.5 11.5h7M12 11.5h1.5M8 3.2v2.6M5 6.7v2.6M9.5 10.2v2.6',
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
  ticket: ['M2.5 4.5h11v2a1.5 1.5 0 0 0 0 3v2h-11v-2a1.5 1.5 0 0 0 0-3z', 'M6.5 4.5v1M6.5 7.5v1M6.5 10.5v1'],
  cost: ['M8 2.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11z', 'M9.4 6.1c-.4-.4-1-.6-1.6-.6-1 0-1.7.5-1.7 1.3 0 .7.5 1 1.7 1.3 1.2.3 1.7.6 1.7 1.3 0 .8-.7 1.3-1.7 1.3-.7 0-1.3-.2-1.8-.7'],
  inbox: ['M2.5 9.5 4 4h8l1.5 5.5v3h-11z', 'M2.5 9.5h3.2l.8 1.5h3l.8-1.5h3.2'],
  logout: ['M6 2.5H3.5v11H6', 'M9.5 5 12.5 8l-3 3', 'M6 8h6.5'],
  link: ['M6.8 9.2a2.8 2.8 0 0 0 4 0l2-2a2.8 2.8 0 0 0-4-4l-1 1', 'M9.2 6.8a2.8 2.8 0 0 0-4 0l-2 2a2.8 2.8 0 0 0 4 4l1-1'],
  repo: ['M4 2.8h7l2 2v8.4H4z', 'M6 5.8h4.5M6 8.2h5.5M6 10.6h3.5'],
  users: ['M6 7.2a2.2 2.2 0 1 0 0-4.4 2.2 2.2 0 0 0 0 4.4z', 'M2.2 13c0-2 1.7-3.4 3.8-3.4s3.8 1.4 3.8 3.4', 'M10.4 7a1.8 1.8 0 1 0 0-3.6', 'M10.8 9.8c1.8.2 3 1.5 3 3.2']
};

export const GROUPS = ['needs', 'review', 'ci', 'queued', 'working', 'done'];
const STATUS = {
  queued: ['queued', 'Queued'], running: ['running', 'Working'], question: ['question', 'Question'],
  no_pr: ['no pr', 'Declined'], pr_open: ['pr open', 'PR open'], waiting_ci: ['waiting for CI', ''],
  merged: ['merged', 'Merged'], closed: ['closed', 'Closed'], failed: ['failed', 'Failed'], stopped: ['stopped', 'Stopped']
};
export const statusWord = (status) => STATUS[status]?.[0] || status;
export const statusRow = (status) => STATUS[status]?.[1];
const CI_LABELS = {
  none: 'No CI in this repo', running: 'CI running', passed: 'CI passed', failed: 'CI failed'
};
const STALE_CONFLICT_RE = /The conflict merge state is no longer available\.?/gi;
const MOBILE_MQ = '(max-width: 859px)';

export const S = {
  data: null, settings: null, route: 'inbox', selected: null, missingTicket: null,
  detailOpen: false, pending: new Set(), pausePending: false, saving: false,
  adminDirty: false, adminTab: 'settings',
  returnTicket: null, discardTarget: null, etag: null, canGoBack: false,
  shelves: { review: true, ci: true, queued: true, working: true, done: false }, emptyOpen: new Set(), rowSections: new Map(),
  tabSelected: 'chat', currentTab: null, tabTicket: null, tabScroll: {},
  chatAtBottom: true, chatForceBottom: false, mineOnly: false, listScroll: 0, clockOffset: 0, output: blankOutput(null, true),
  stream: { ticket: null, es: null, fallbackTimer: null, disconnected: false },
  liveFlushPending: false, toastTimer: null, rowErrors: new Map(), foldState: {}, workOpen: {},
  quick: { query: '', active: 0, items: [] },
  answerSending: new Set(), answerErrors: new Map(), answerIds: new Map(), focusAnswerPending: null,
  mergeErrors: new Map(), reviewed: new Map(),
  mergePending: new Set(), mergeCancelPending: new Set(),
  closePending: new Set(), trackerPrev: {}, failedAvatars: new Set()
};

/* ---------- core helpers ---------- */

export const $ = (sel, root = document) => root.querySelector(sel);
export const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));
export const storeGet = (k) => { try { return localStorage.getItem(k); } catch { return null; } };
export const storeSet = (k, v) => { try { v == null ? localStorage.removeItem(k) : localStorage.setItem(k, v); } catch {} };
const storeJson = (k) => {
  try {
    const v = JSON.parse(storeGet(k) || 'null');
    return v && typeof v === 'object' ? v : {};
  } catch { return {}; }
};
const storeSetJson = (k, v) => storeSet(k, JSON.stringify(v || {}));
export const isMobile = () => matchMedia(MOBILE_MQ).matches;
export const isViewer = () => S.data?.role === 'viewer';
export const nowSec = () => Date.now() / 1000 + S.clockOffset;
const normText = (s) => String(s || '').replace(/\s+/g, ' ').trim();
export const sameText = (a, b) => { const x = normText(a), y = normText(b); return !!x && x === y; };
export const cloneTicket = (t) => (t ? JSON.parse(JSON.stringify(t)) : null);
export const stripAnsi = (s) => String(s ?? '').replace( /\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b\[[0-?]*[ -/]*[@-~]|\x1b[@-_]/g, '' );
export const workKey = (n, run) => `${n}:${run}`;
export const refreshInbox = () => { if (S.route === 'inbox' || S.route === 'admin') renderInbox({ preserve: true }); };
function showInbox(opts = {}) {
  if (!S.data) return;
  renderInbox({ preserve: true, ...opts });
  updateNav();
  updateDocTitle();
}
export const setMineOnly = (on) => {
  S.mineOnly = !!on;
  storeSet(KEYS.mine, S.mineOnly ? '1' : '0');
  renderInbox({ preserve: true });
};
export const chatAtBottom = (el) => el.scrollHeight - el.scrollTop - el.clientHeight < 40;
export const syncChatLatest = (pane) => {
  const lat = pane && $('.chat-latest', pane);
  if (lat) lat.hidden = S.currentTab !== 'chat' || chatAtBottom(pane);
};
export const setIf = (el, prop, val) => { if (el && el[prop] !== val) el[prop] = val; };
export const setAttrIf = (el, attr, val) => {
  if (el && el.getAttribute(attr) !== val) el.setAttribute(attr, val);
};
export const cycleIndex = (len, cur, key) => {
  if (!len) return -1;
  if (key === 'Home') return 0;
  if (key === 'End') return len - 1;
  const d = (key === 'ArrowDown' || key === 'ArrowRight') ? 1 : -1;
  return (cur < 0 ? 0 : cur + d + len) % len;
};

function appendKids(el, kids) {
  for (const kid of kids) {
    if (kid == null || kid === false) continue;
    if (Array.isArray(kid)) appendKids(el, kid);
    else el.appendChild(kid instanceof Node ? kid : document.createTextNode(String(kid)));
  }
}
export function replaceKeeping(el, ...kids) {
  const open = $$('details[open]', el).map((d) => d.dataset.fold || d.dataset.key).filter(Boolean);
  const ae = document.activeElement;
  const fk = el.contains(ae) ? ae.dataset?.focus : null;
  const field = fk && /^(INPUT|TEXTAREA|SELECT)$/.test(ae.tagName)
    ? { value: ae.value, checked: ae.checked, sel: typeof ae.selectionStart === 'number' ? [ae.selectionStart, ae.selectionEnd] : null } : null;
  el.replaceChildren(...kids);
  for (const key of open) {
    const d = $$('details', el).find((x) => (x.dataset.fold || x.dataset.key) === key);
    if (d) d.open = true;
  }
  const target = fk && $(`[data-focus="${fk}"]`, el);
  if (!target) return;
  if (field) Object.assign(target, { value: field.value, checked: field.checked });
  target.focus({ preventScroll: true });
  if (field?.sel) { try { target.setSelectionRange(field.sel[0], field.sel[1]); } catch {} }
}

export function h(spec, ...args) {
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
      else if (k === 'html') el.innerHTML = v;
      else if (k === 'dataset') Object.assign(el.dataset, v);
      else el.setAttribute(k, v === true ? '' : String(v));
    }
  }
  if (names.length) el.className = names.join(' ');
  appendKids(el, args);
  return el;
}

export const btn = (spec, ...args) => {
  const [tag, rest] = typeof spec === 'string' ? [spec, args] : ['button', [spec, ...args]];
  const attrs = rest[0]?.constructor === Object ? rest.shift() : {};
  return h(tag, { type: 'button', ...attrs }, ...rest);
};
export const extLink = (href, spec, ...args) => {
  const [tag, rest] = typeof spec === 'string' ? [spec, args] : ['a', [spec, ...args]];
  const attrs = rest[0]?.constructor === Object ? rest.shift() : {};
  return h(tag, { href, target: '_blank', rel: 'noopener noreferrer', ...attrs }, ...rest);
};
export const repoLink = (repo, code, cls) => {
  const slug = String(repo || '');
  const attrs = { class: cls, 'data-repo': '', 'data-repo-key': `${slug}\0${code || ''}` };
  const part = slug.split('/')[1];
  if (!/^[\w-]+\/[\w.-]+$/.test(slug) || part === '.' || part === '..') return h('span', attrs, slug);
  return extLink(`https://${code === 'bitbucket' ? 'bitbucket.org' : 'github.com'}/${slug}`, 'a', attrs, slug);
};
export const actionLabel = (long, short) => h('span.action-label',
  h('span.al-long', { text: long }),
  h('span.al-short', { text: short || long }));

export const svgEl = (tag, attrs) => {
  const el = document.createElementNS(SVG_NS, tag);
  for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, String(v));
  return el;
};

export function icon(name, size = 14) {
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
  bitbucket: 'M2.65 3C2.1 3 1.67 3.49 1.76 4.03l2.7 16.37c.08.48.5.84.99.84h13.15c.37 0 .69-.27.75-.64L22.24 4.03c.09-.54-.33-1.03-.88-1.03H2.65zm11.9 11.77H9.48l-.84-4.36h6.72l-.81 4.36z',
  linear: 'M2.886 14.9a10.06 10.06 0 0 0 6.214 6.214L2.886 14.9Zm-.663-1.773 10.65 10.65c.6.018 1.205.018 1.802 0L2.235 11.325c-.02.597-.02 1.202-.013 1.802ZM2.9 9.3l11.8 11.8c.65-.235 1.274-.545 1.85-.912L3.812 7.45A9.9 9.9 0 0 0 2.9 9.3Zm1.75-3.45 13.5 13.5c.5-.4.96-.84 1.37-1.33L5.98 4.48c-.49.41-.93.87-1.33 1.37Zm2.5-2.7 13.7 13.7c.43-.55.8-1.13 1.1-1.74L8.9 2.06c-.62.31-1.2.68-1.75 1.1Z',
  jira: 'M11.53 2c0 2.4 1.97 4.35 4.35 4.35h1.78v1.7c0 2.4 1.94 4.34 4.34 4.35V2.84a.84.84 0 0 0-.84-.84h-9.63zM6.77 6.8a4.362 4.362 0 0 0 4.34 4.34h1.8v1.72a4.362 4.362 0 0 0 4.34 4.34V7.63a.84.84 0 0 0-.83-.83H6.77zM2 11.6c0 2.4 1.95 4.34 4.35 4.35h1.78v1.72c.01 2.39 1.95 4.34 4.35 4.34v-9.57a.84.84 0 0 0-.84-.84H2z',
  slack: 'M5.042 15.165a2.528 2.528 0 0 1-2.52 2.523A2.528 2.528 0 0 1 0 15.165a2.527 2.527 0 0 1 2.522-2.52h2.52v2.52zM6.313 15.165a2.527 2.527 0 0 1 2.521-2.52 2.527 2.527 0 0 1 2.521 2.52v6.313A2.528 2.528 0 0 1 8.834 24a2.528 2.528 0 0 1-2.521-2.522v-6.313zM8.834 5.042a2.528 2.528 0 0 1-2.521-2.52A2.528 2.528 0 0 1 8.834 0a2.528 2.528 0 0 1 2.521 2.522v2.52H8.834zM8.834 6.313a2.528 2.528 0 0 1 2.521 2.521 2.528 2.528 0 0 1-2.521 2.521H2.522A2.528 2.528 0 0 1 0 8.834a2.528 2.528 0 0 1 2.522-2.521h6.312zM18.956 8.834a2.528 2.528 0 0 1 2.522-2.521A2.528 2.528 0 0 1 24 8.834a2.528 2.528 0 0 1-2.522 2.521h-2.522V8.834zM17.688 8.834a2.528 2.528 0 0 1-2.523 2.521 2.527 2.527 0 0 1-2.52-2.521V2.522A2.527 2.527 0 0 1 15.165 0a2.528 2.528 0 0 1 2.523 2.522v6.312zM15.165 18.956a2.528 2.528 0 0 1 2.523 2.522A2.528 2.528 0 0 1 15.165 24a2.527 2.527 0 0 1-2.52-2.522v-2.522h2.52zM15.165 17.688a2.527 2.527 0 0 1-2.52-2.523 2.526 2.526 0 0 1 2.52-2.52h6.313A2.527 2.527 0 0 1 24 15.165a2.528 2.528 0 0 1-2.522 2.523h-6.313z',
  model: 'M12 2 3 7v10l9 5 9-5V7l-9-5zm0 2.3L18.8 8 12 11.8 5.2 8 12 4.3zM5 10.1l6 3.4v6.4l-6-3.3v-6.5zm14 0v6.5l-6 3.3v-6.4l6-3.4z'
};
export function brandIcon(name, size = 16) {
  const svg = svgEl('svg', { class: 'ico brand-ico', viewBox: '0 0 24 24', width: size, height: size, 'aria-hidden': 'true', focusable: 'false' });
  svg.appendChild(svgEl('path', { d: BRANDS[name], fill: 'currentColor' }));
  return svg;
}

export const setSr = (text) => {
  const el = $('#sr-status');
  if (el) { el.textContent = ''; setTimeout(() => { el.textContent = text; }, 40); }
};
export const setAlert = (text) => { const el = $('#sr-alert'); if (el) el.textContent = text || ''; };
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
export const showToast = (msg, kind = 'info') =>
  flashShow($('#toast'), msg, kind === 'error' ? 8000 : 4000, 'toastTimer', kind);
export const errorView = (eyebrow, heading, text, action) =>
  h('div.view.admin-view', { id: 'view' },
    h('div.admin-error',
      h('span.empty-k', { text: eyebrow }), h('h1', { text: heading }),
      h('p', { text }),
      btn('button.btn.primary', { 'data-action': action }, icon('retry'), h('span', { text: 'Try again' }))));

/* ---------- formatting and markdown ---------- */

export function safeUrl(u) {
  if (typeof u !== 'string') return null;
  const s = u.trim();
  if (!/^https?:\/\//i.test(s)) return null;
  try {
    const p = new URL(s);
    return (p.protocol === 'http:' || p.protocol === 'https:') ? p.href : null;
  } catch { return null; }
}

export function placeName(url) {
  try {
    const host = new URL(url).hostname.replace(/^www\./i, '');
    return /(^|\.)github\.com$/i.test(host) ? 'GitHub' : /(^|\.)bitbucket\.org$/i.test(host) ? 'Bitbucket'
      : /(^|\.)atlassian\.net$/i.test(host) ? 'Jira' : /(^|\.)slack\.com$/i.test(host) ? '' : host;
  } catch { return ''; }
}

export const fmtCost = (n) => '$' + Number(n).toFixed(2);
export const fmtTime = (ts) => (ts
  ? new Date(ts * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false })
  : '');
export const fmtFull = (ts) => (ts
  ? new Date(ts * 1000).toLocaleString([], {
    weekday: 'short', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', hour12: false
  })
  : '');
export const fmtAge = (ts) => {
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
export const fmtClock = (sec) => {
  const [hh, mm, ss] = secParts(sec);
  return hh ? `${hh}:${pad2(mm)}:${pad2(ss)}` : `${mm}:${pad2(ss)}`;
};
export const fmtDuration = (sec) => {
  const [hh, mm, ss] = secParts(sec);
  return hh ? `${hh}h${pad2(mm)}m` : mm ? `${mm}m${pad2(ss)}s` : `${ss}s`;
};

export function stripStaleConflict(text) {
  if (typeof text !== 'string') return '';
  const out = text.replace(STALE_CONFLICT_RE, '').replace(/\s+/g, ' ').trim();
  return /^(Update failed|Conflict fix failed|Conflict failed):?$/i.test(out) ? '' : out;
}
export const md = (tag, cls, html, text) => h(tag, { class: cls, ...(html != null ? { html } : { text: text || '' }) });

/* ---------- domain helpers ---------- */

export const baseBranch = () => (S.settings?.base_branch?.trim?.() || S.data?.base_branch || 'main');
export const findTicket = (n) => (S.data && n != null ? S.data.tickets.find((t) => t.number === Number(n)) || null : null);
export const hasStartedBy = () => !!S.data?.tickets.some((t) => !!t.started_by);
export const mineActive = () => S.mineOnly && !!S.data?.me && hasStartedBy();
export const matchesMine = (t) => !mineActive() || String(t.started_by || '').toLowerCase() === S.data.me.toLowerCase();
export const isActiveTicket = (t) => !!t && (t.status === 'running' || t.status === 'queued');
export const isMergeStatus = (t) => !!t && (t.status === 'pr_open' || t.status === 'waiting_ci');
export const mergeShaReady = (t) => !!(t && typeof t.head_sha === 'string' && t.head_sha.trim());
export const hasOpenPr = (t) => !!t && (Number(t.pr_number || 0) > 0 || !!t.pr_url
  || ['pr_open', 'waiting_ci', 'merging'].includes(t.status));
export const isMergingQueue = (t) => !!t && t.status === 'merging';
export const isFixingCi = (t) => !!t && isActiveTicket(t) && t.ci === 'failed';
const isWaitingCi = (t) => !!t && !isFixingCi(t)
  && (t.status === 'waiting_ci' || t.status === 'merging' || t.group === 'ci'
    || (t.status === 'pr_open' && t.ci === 'running'));

export const hasMergeConflict = t => !!t?.conflict;
export const STALE_REVISION_NOTE = 'New revision pushed while viewing. Review it, then acknowledge to merge.';
export const reviewedSha = (t) => (t ? S.reviewed.get(t.number) || '' : '');
export const mergeChecking = t => t?.status === 'pr_open' && !t.can_merge && !t.conflict && t.ci !== 'failed';
export const mergeCanArm = t => !!t && isMergeStatus(t) && mergeShaReady(t) && reviewedSha(t) === t.head_sha
  && (t.can_merge || t.can_fix_conflict);

export function ciEffective(t) {
  const raw = t?.ci ? String(t.ci) : 'none';
  const waiting = t?.status === 'waiting_ci';
  const state = (waiting || raw === 'running') ? 'running'
    : (['passed', 'failed'].includes(raw) ? raw : 'none');
  return { raw, state, waiting, label: CI_LABELS[state] || CI_LABELS[raw] || '' };
}

export const displayGroup = (t) => (isWaitingCi(t) ? 'ci' : t?.status === 'queued' ? 'queued'
  : t?.group === 'needs' && t.status === 'pr_open' && !hasMergeConflict(t) && t.ci !== 'failed' ? 'review' : (t?.group || 'needs'));

export function groupRows(tickets, key) {
  const list = tickets.filter((t) => displayGroup(t) === key);
  if (key === 'working') {
    const rank = (s) => (s === 'running' ? 0 : s === 'queued' ? 1 : 2);
    return list.sort((a, b) => (rank(a.status) - rank(b.status)) || ((b.updated_at || 0) - (a.updated_at || 0)));
  }
  return (key === 'ci' || key === 'done') ? list.sort((a, b) => (b.updated_at || 0) - (a.updated_at || 0)) : list;
}

export function counts(tickets) {
  const c = { needs: 0, review: 0, ci: 0, working: 0, done: 0, running: 0, queued: 0, waiting: 0 };
  for (const t of tickets) {
    const g = displayGroup(t);
    if (c[g] !== undefined) c[g]++;
    if (t.status === 'running') c.running++;
    if (isWaitingCi(t)) c.waiting++;
  }
  return c;
}

export const currentSidebarTicket = () => (S.route === 'inbox' && S.missingTicket === null && S.selected != null
  ? findTicket(S.selected) : null);
export const sidebarTicket = (t, cur) => matchesMine(t) || (cur && t.number === cur.number);

export function visibleTickets() {
  if (!S.data) return [];
  const cur = currentSidebarTicket();
  const all = S.data.tickets.filter((t) => sidebarTicket(t, cur));
  return [
    ...GROUPS.flatMap((g) => all.filter((t) => displayGroup(t) === g)),
    ...all.filter((t) => !GROUPS.includes(displayGroup(t)))
  ];
}
function pickDefault() {
  const all = S.data ? S.data.tickets : [];
  return (all.find((t) => displayGroup(t) === 'needs') || all[0])?.number ?? null;
}
export function changeCounts(t) {
  if (!t || t.additions == null || t.deletions == null) return null;
  const add = Number(t.additions), del = Number(t.deletions);
  return Number.isFinite(add) && Number.isFinite(del) ? { add, del } : null;
}
export const buildCiMark = (state) => h('span.ci-mark', { class: 'is-' + state, 'aria-hidden': 'true' });
const statusIconName = (status) => ({
  pr_open: 'prOpen', waiting_ci: 'prOpen', merged: 'merged', merging: 'merged',
  closed: 'closedPr', no_pr: 'noPr'
}[status] || (ICONS[status] ? status : 'question'));

export function liveStatus(t) {
  const branch = baseBranch();
  const conflict = hasMergeConflict(t);
  const merging = isMergingQueue(t);
  const fixing = isFixingCi(t) && !conflict;
  const ci = ciEffective(t);
  return { branch, conflict, merging, fixing, ci };
}

export function statusIcon(t, withHidden) {
  const st = liveStatus(t);
  const showCi = !st.conflict && !st.fixing
    && isMergeStatus(t) && ['running', 'passed', 'failed'].includes(st.ci.state);
  const word = st.conflict ? 'Conflicts with ' + st.branch
    : st.merging ? 'Merging'
    : st.fixing ? 'Fixing CI' : t.status === 'waiting_ci' ? 'Waiting for CI'
    : t.status === 'pr_open' ? 'PR open'
        + (showCi && st.ci.label ? ', ' + st.ci.label : '') + (t.behind === true ? ', Behind ' + st.branch : '')
    : statusWord(t.status) || 'unknown';
  const svg = icon(st.conflict ? 'prOpen' : statusIconName(t.status), 16);
  svg.classList.add('status-svg');
  if (t.status === 'running' && !st.conflict) svg.classList.add('is-spinning');
  const cls = [st.conflict && 'is-conflict', showCi && st.ci.state === 'failed' && 'is-ci-failed'];
  return h('span.status-ico', {
    class: cls, 'data-state': st.conflict ? 'conflict' : t.status,
    'data-key': 'status-ico', title: word
  }, svg,
    st.conflict && h('span.status-mark', { 'aria-hidden': 'true' }),
    showCi && buildCiMark(st.ci.state),
    withHidden && h('span.sr-only', { text: word }));
}

/* ---------- chrome, API and SSE ---------- */

export function updateChrome() {
  const d = S.data;
  if (!d) return;
  const repoKey = `${d.repo || ''}\0${d.code || ''}`;
  $$('[data-repo]').forEach((el) => {
    if (el.dataset.repoKey !== repoKey) el.replaceWith(repoLink(d.repo, d.code, el.className));
  });
  if (d.repo) setAttrIf($('.brand'), 'title', d.repo);
  const sideVersion = $('.side-version');
  if (sideVersion) {
    const version = d.version || 'dev';
    const versionKey = `${version}\0${repoKey}`;
    if (sideVersion.dataset.versionKey !== versionKey) {
      const el = repoLink(d.repo, d.code, 'side-version');
      delete el.dataset.repo;
      delete el.dataset.repoKey;
      el.dataset.versionKey = versionKey;
      el.textContent = version;
      if (el.tagName === 'A') el.title = String(d.repo || '');
      sideVersion.replaceWith(el);
    }
  }
  $$('input[name="csrf"]').forEach((el) => setIf(el, 'value', d.csrf || ''));
  updateNav();
  const pill = $('.pill');
  if (pill) {
    const cts = counts(d.tickets);
    const live = cts.running + cts.waiting;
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
    const label = d.paused ? 'Resume' : 'Pause', state = d.paused ? 'resume' : 'pause';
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

export const updateNav = () => $$('[data-go="admin"]').forEach((a) => {
  const on = S.route !== 'inbox';
  a.classList.toggle('is-on', on);
  on ? a.setAttribute('aria-current', 'page') : a.removeAttribute('aria-current');
});

export const updateDocTitle = () => {
  const t = S.selected != null ? findTicket(S.selected) : null;
  setIf(document, 'title', S.route === 'admin' ? 'Admin · Tiny Factory'
    : (S.detailOpen && t) ? `${ticketRef(t)} ${t.title || ''} · Tiny Factory`
    : 'Tiny Factory');
};

function announceChange(prev, next) {
  if (S.route !== 'inbox') return;
  const prevMap = new Map(prev.tickets.map((t) => [t.number, t]));
  for (const t of next.tickets) {
    const p = prevMap.get(t.number);
    if (p && (p.status !== t.status || p.summary !== t.summary || p.run !== t.run || p.title !== t.title)) {
      return setSr(`Ticket ${ticketRef(t)} updated: ${statusWord(t.status)}. ${t.summary || ''}`);
    }
  }
  if (prev.tickets.length !== next.tickets.length) {
    return setSr(`Inbox updated. ${next.tickets.length} tickets.`);
  }
  const a = counts(prev.tickets), b = counts(next.tickets);
  if (GROUPS.some((g) => a[g] !== b[g]) || prev.paused !== next.paused) {
    const paused = next.paused ? ' New work is paused.' : '';
    setSr(`Inbox updated. ${b.needs} need you, ${b.ci} waiting on CI, ${b.queued} queued, ${b.working} working, ${b.done} done.${paused}`);
  }
}

export async function fetchJson(url, opts = {}) {
  const res = await fetch(url, { credentials: 'same-origin', cache: 'no-store', ...opts });
  if (res.status === 401) { location.href = '/login'; return { status: 401, data: null, res }; }
  if (res.status === 304) return { status: 304, data: null, res };
  if (!res.ok) throw new Error('Server answered ' + res.status);
  return { status: res.status, data: await res.json(), res };
}

export async function loadState(opts = {}) {
  try {
    const headers = (!opts.force && S.etag) ? { 'If-None-Match': S.etag } : {};
    const { status, data: json, res } = await fetchJson('/api/state', { headers });
    if (status === 401) return false;
    if (status === 304) return true;
    const etag = res.headers.get('ETag');
    if (etag) S.etag = etag;
    const prev = S.data;
    const prevSel = prev && S.selected != null ? prev.tickets.find((x) => x.number === S.selected) : null;
    const prevCleared = new Map((prev?.tickets || [])
      .filter((t) => t.summary === 'Cleared by you.')
      .map((t) => [t.number, t]));
    for (const t of json.tickets) {
      const p = prevCleared.get(t.number);
      if (!p || (!t.dismissed && Number(t.updated_at) > Number(p.updated_at))) continue;
      Object.assign(t, {
        summary: p.summary, summary_html: p.summary_html, group: p.group,
        can_dismiss: p.can_dismiss, updated_at: p.updated_at
      });
    }
    S.data = json;
    if (quickDialog().open) renderQuick();
    const nowSel = S.selected != null ? findTicket(S.selected) : null;
    if (nowSel?.status === 'question' && nowSel.can_answer === true && prevSel?.status !== 'question') S.focusAnswerPending = nowSel.number;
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

export async function postAction(url, params) {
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
export function ensureOutputState(t) {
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
export function syncLive() {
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
  es.addEventListener('tickets', () => { if (S.stream.es === es) loadState(); });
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
    const raw = Array.isArray(data?.lines) ? data.lines : [];
    if (S.output !== output || S.output.ticket !== n) return;
    const firstLoad = !output.lastSeq;
    if (!mergeOutputLines(raw)) return;
    if ((output.finished && !isFallback) || firstLoad) renderInbox({ preserve: true });
    else scheduleLiveFlush();
  } catch {}
}

export const TICKET_TABS = { tab: 'data-tab', panel: 'data-tab-panel', tabId: 'tab-', panelId: 'panel-', keyed: true };
export const ADMIN_TABS = { tab: 'data-admin-tab', panel: 'data-admin-panel', tabId: 'admin-tab-', panelId: 'admin-panel-', keyed: false };
const TAB_KEYS = ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End'];

export function tabButton(tab, active, cfg) {
  const id = cfg.tabId + tab.key, on = tab.key === active;
  return btn('button.tab-btn', { role: 'tab', id, 'aria-controls': cfg.panelId + tab.key, 'aria-selected': String(on),
    tabindex: on ? '0' : '-1', [cfg.tab]: tab.key, 'data-key': cfg.keyed ? id : null, 'data-focus': id },
  h('span', { text: tab.label }), tab.mark);
}

export function tabPanel(key, active, cfg, cls, body) {
  return h('div', { class: cls, role: 'tabpanel', id: cfg.panelId + key, 'aria-labelledby': cfg.tabId + key,
    [cfg.panel]: key, 'data-key': cfg.keyed ? cfg.panelId + key : null, hidden: key !== active }, ...body);
}

export function syncTabSet(tabs, panels, key, cfg, focus) {
  for (const tab of tabs) {
    const on = tab.getAttribute(cfg.tab) === key;
    tab.setAttribute('aria-selected', String(on)); tab.tabIndex = on ? 0 : -1;
    if (on && focus) tab.focus({ preventScroll: true });
  }
  for (const panel of panels) panel.hidden = panel.getAttribute(cfg.panel) !== key;
}

function handleTabKeys(e) {
  const tab = e.target?.closest?.('.tab-bar [role="tab"]');
  if (!tab || !TAB_KEYS.includes(e.key)) return false;
  const all = $$('[role="tab"]', tab.closest('[role="tablist"]'));
  const next = all[cycleIndex(all.length, all.indexOf(tab), e.key)];
  if (next) { e.preventDefault(); next.dataset.tab ? selectThreadTab(next.dataset.tab, true)
    : next.dataset.adminTab && selectAdminTab(next.dataset.adminTab, true); }
  return true;
}

/* ---------- routing and selection ---------- */

function parsePath() {
  const p = location.pathname;
  if (p === '/admin' || p.startsWith('/admin/')) return { route: 'admin', ticket: null, detail: false };
  const m = p.match(/^\/t\/(\d+)\/?$/);
  return m ? { route: 'inbox', ticket: Number(m[1]), detail: true } : { route: 'inbox', ticket: null, detail: false };
}

function selectRouteTicket(ticket) {
  if (ticket === null) {
    S.missingTicket = null;
    S.selected = null;
  } else if (findTicket(ticket)) {
    S.missingTicket = null;
    S.selected = ticket;
  } else {
    S.missingTicket = ticket;
    if (S.selected === null || !findTicket(S.selected)) S.selected = pickDefault();
  }
}

function resetInboxRoute(push) {
  if (push && (S.route !== 'inbox' || location.pathname !== '/')) history.pushState({}, '', '/');
  Object.assign(S, { route: 'inbox', detailOpen: false, canGoBack: false, selected: null, missingTicket: null });
}

export function openTicket(n, push) {
  const t = findTicket(n);
  if (!t) return;
  if (isMergeStatus(t) && mergeShaReady(t)) S.reviewed.set(t.number, t.head_sha);
  Object.assign(S, { missingTicket: null, selected: n, detailOpen: true });
  if (t.status === 'question' && t.can_answer === true) S.focusAnswerPending = n;
  if (push) { S.canGoBack = true; history.pushState({ fromInbox: true }, '', '/t/' + n); }
  showInbox({ resetDetail: true, resetWindow: isMobile() });
  if (isMobile()) $('.detail-pane')?.focus({ preventScroll: true });
  setSr(`Ticket #${n} opened. ${t.title || ''}`);
}

function goBackToList() {
  if (S.canGoBack) return history.back();
  history.pushState({}, '', '/');
  resetInboxRoute(false);
  showInbox();
  setSr('Back to the inbox list.');
}

export function setFilter(f) {
  if (S.route !== 'inbox' || S.detailOpen || location.pathname !== '/') {
    $('.main-pane')?.classList.remove('is-admin');
    resetInboxRoute(true);
  }
  S.missingTicket = null;
  if (f in S.shelves) { S.shelves[f] = true; saveShelfState(); }
  showInbox({ resetList: true, resetDetail: true });
  setSr('Showing ' + ({ ci: 'Waiting on CI', queued: 'Queued', working: 'Working', done: 'Done' }[f] || 'Inbox') + '.');
}

export function navigateInbox() {
  resetInboxRoute(true);
  if (S.data) renderInbox({ preserve: true, resetWindow: isMobile() });
  updateNav();
  updateDocTitle();
}

export async function navigateAdmin() {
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

export const hideDiscardBar = () => {
  const bar = $('.discard-bar');
  if (bar) bar.hidden = true;
  S.discardTarget = null;
};

function performLeaveAdmin(dest) {
  const ticket = dest?.ticket != null && findTicket(dest.ticket) ? Number(dest.ticket) : null;
  Object.assign(S, { adminDirty: false, route: 'inbox' });
  hideDiscardBar();
  $('#app')?.classList.remove('view-admin');
  if (ticket !== null) {
    Object.assign(S, { selected: ticket, missingTicket: null, detailOpen: true, canGoBack: false });
    history.pushState({}, '', '/t/' + ticket);
    showInbox({ resetDetail: true, resetWindow: isMobile() });
  } else navigateInbox();
}

export function requestLeaveAdmin(target) {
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
  showInbox();
}

function moveSelection(delta) {
  const vis = S.route === 'inbox' && S.data ? visibleTickets() : [];
  if (!vis.length) return;
  const idx = vis.findIndex((x) => x.number === S.selected);
  const cur = idx < 0 ? (delta > 0 ? -1 : vis.length) : idx;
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
  setSr(`Ticket ${ticketRef(t)}. ${statusWord(t.status)}. ${t.title || ''}`);
}

/* ---------- actions ---------- */

const setOutcomeSummary = (t, text, now, extra = {}) => Object.assign(t, { updated_at: now, summary: text, summary_html: null, ...extra });
const markCleared = (t, now) => {
  setOutcomeSummary(t, 'Cleared by you.', now, { group: 'done', can_dismiss: false });
};
const applyTicket = (t, res) => Object.assign(t, res.ticket || {});
export const doMerge = (t) => {
  if (!t || S.mergePending.has(t.number)) return;
  const sha = reviewedSha(t);
  if (!sha || sha !== t.head_sha) {
    S.mergeErrors.set(t.number, STALE_REVISION_NOTE);
    return renderInbox({ preserve: true });
  }
  const conflict = hasMergeConflict(t);
  return ticketAction(t.number, {
    can: mergeCanArm, pending: S.mergePending,
    url: (conflict ? '/api/fix-conflict?t=' : '/api/merge?t=') + t.number,
    data: (x) => ({ sha: x.head_sha }),
    mutate: (x) => S.mergeErrors.delete(x.number), applyRes: applyTicket,
    okSr: (n, res, x) => res.status === 'merging' || res.ticket?.status === 'merging'
      ? `Merge queued for ${ticketRef(x)}.` : conflict ? `Fixing conflict for ${ticketRef(x)}.` : `Merged #${x.number}.`,
    reload: (res) => conflict && res.status !== 'merging' && res.ticket?.status !== 'merging',
    onErr: (x, msg) => S.mergeErrors.set(x.number, msg)
  });
};

const TICKET_ACTION_SPECS = {
  stop: {
    can: (t) => t.can_stop, url: (t) => `/api/stop?t=${t.number}`, errVerb: 'stop', okSr: (id) => `Stopped #${id}.`,
    mutate: (t, now) => setOutcomeSummary(t, 'Stopped by you. No PR was opened.', now, {
      group: 'done', status: 'stopped', can_stop: false, can_retry: true, can_dismiss: false, ended_at: now })
  },
  retry: {
    can: (t) => t.can_retry, url: (t) => `/api/retry?t=${t.number}`, errVerb: 'retry', okSr: (id) => `Retry queued for #${id}.`,
    mutate: (t, now) => {
      for (const key of ['pr_number', 'pr_url', 'branch', 'head_sha', 'conflict', 'ci', 'ci_url', 'behind', 'mergeable', 'resume', 'auto_repairs', 'approval']) delete t[key];
      return setOutcomeSummary(t, 'Retry queued. The result appears here when it finishes.', now, {
        status: 'queued', group: 'working', run: (Number(t.run) || 0) + 1, can_retry: false, can_stop: false,
        can_dismiss: false, can_reopen: false, started_at: null, created_at: now, ended_at: 0 });
    }
  },
  'run-ci': { can: (t) => t.can_run_ci === true, url: (t) => `/tickets/${t.number}/run-ci`, errVerb: 'allow CI for',
    okSr: (id) => `CI requested for #${id}.`, mutate: (t, now) => Object.assign(t, { can_run_ci: false, updated_at: now }), applyRes: applyTicket },
  reopen: { can: (t) => t.can_reopen === true, url: (t) => `/api/reopen?t=${t.number}`, errVerb: 'reopen',
    okSr: (id) => `Reopened #${id}.`, reload: true, applyRes: applyTicket },
  close: { can: (x) => hasOpenPr(x) && x.can_close === true, pending: S.closePending, url: (t) => `/api/close?t=${t.number}`,
    data: (x) => ({ sha: x.head_sha || '' }), applyRes: applyTicket, okSr: (n, res, x) => `Closed ${ticketRef(x)}.`, reload: true,
    onErr: (x, msg) => showToast(`Could not close ${ticketRef(x)}. ${msg}`, 'error') },
  'merge-cancel': { can: () => true, pending: S.mergeCancelPending, url: (t) => `/api/merge/cancel?t=${t.number}`,
    data: (x) => ({ sha: mergeShaReady(x) ? x.head_sha : '' }), mutate: (x) => S.mergeErrors.delete(x.number), applyRes: applyTicket,
    okSr: (id) => `Merge cancelled for #${id}.`, reload: true,
    onErr: (x, msg) => { S.mergeErrors.set(x.number, msg);
      showToast(`Could not cancel merge for #${x.number}. ${msg}`, 'error'); } }
};
const ticketActionFor = (key) => (arg) => {
  const t = typeof arg === 'object' ? arg : findTicket(arg);
  return t && ticketAction(t.number, TICKET_ACTION_SPECS[key]);
};
const cancelMergeQueue = ticketActionFor('merge-cancel');
const doClose = ticketActionFor('close');

async function ticketAction(n, { can, url, data, pending = S.pending, mutate, okSr, errVerb, reload, applyRes, onErr }) {
  if (pending.has(n)) return;
  const t = findTicket(n);
  if (!t || !can(t)) return;
  const snapshot = { ...t };
  const now = Math.floor(Date.now() / 1000);
  pending.add(n);
  mutate?.(t, now);
  renderInbox({ preserve: true });
  const params = { csrf: S.data?.csrf || '', ...data?.(t) };
  const res = await postAction(typeof url === 'function' ? url(t) : url, new URLSearchParams(params));
  pending.delete(n);
  if (res?.ok) {
    applyRes?.(t, res);
    setSr(okSr(n, res, t));
    renderInbox({ preserve: true });
    if (typeof reload === 'function' ? reload(res, t) : reload) loadState({ force: true });
  } else {
    const msg = res?.error || 'The server did not answer.';
    Object.assign(t, snapshot);
    if (onErr) onErr(t, msg); else showToast(`Could not ${errVerb} #${n}. ${msg}`, 'error');
    renderInbox({ preserve: true });
  }
}

export const doStop = ticketActionFor('stop');
export const doRetry = ticketActionFor('retry');
const doRunCi = ticketActionFor('run-ci');
const doReopen = ticketActionFor('reopen');

export async function doPauseToggle() {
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

async function dismissRows(nums, verb = 'Cleared') {
  if (isViewer() || !S.data) return;
  const ids = [...new Set(nums.map(Number))].filter((n) => {
    const t = findTicket(n);
    return t && t.can_dismiss !== false && !S.pending.has(n);
  });
  if (!ids.length) return;
  ids.forEach((n) => { S.pending.add(n); S.rowErrors.delete(n); });
  renderInbox({ preserve: true });
  const now = Math.floor(Date.now() / 1000);
  let failed = 0, error = '';
  for (let i = 0; i < ids.length; i += 500) {
    const chunk = ids.slice(i, i + 500);
    const res = await postAction('/api/dismiss', new URLSearchParams({ t: chunk.join(',') }));
    for (const n of chunk) {
      const t = findTicket(n);
      if (res?.ok && t) markCleared(t, now);
      else if (!res?.ok) {
        failed++;
        error = res?.error || 'The server did not answer.';
        S.rowErrors.set(n, error);
      }
      S.pending.delete(n);
    }
  }
  if (S.data && (S.route === 'inbox' || S.route === 'admin')) renderInbox({ preserve: true, resetDetail: true });
  if (failed) {
    const msg = `Could not clear ${failed} ${failed === 1 ? 'ticket' : 'tickets'}. ${error}`;
    setAlert(msg);
    showToast(msg, 'error');
  } else setSr(`${verb} ${ids.length}.`);
}
export const clearFinished = () => {
  const rows = (S.data?.tickets || []).filter((t) =>
    t.can_dismiss !== false && ['failed', 'stopped', 'no_pr'].includes(t.status) && !hasOpenPr(t));
  if (rows.length) dismissRows(rows.map((t) => t.number));
};

const ACTIONS = {
  stop: doStop, retry: doRetry, 'run-ci': doRunCi, reopen: doReopen, pause: doPauseToggle,
  'send-answer': sendAnswer, merge: (_, t) => t && doMerge(t), 'merge-cancel': cancelMergeQueue,
  'ack-revision': (n, t) => {
    if (!t) return;
    if (isMergeStatus(t) && mergeShaReady(t)) S.reviewed.set(t.number, t.head_sha);
    S.mergeErrors.delete(n);
    renderInbox({ preserve: true });
  },
  close: (_, t) => t && doClose(t),
  'close-ticket': (n) => dismissRows([n], 'Closed'),
  dismiss: (n) => dismissRows([n]),
  'chat-latest': () => {
    const det = $('.detail-pane');
    if (det) { det.scrollTop = det.scrollHeight; S.chatAtBottom = true; syncChatLatest(det); }
  },
  'live-newest': () => { Object.assign(S.output, { autoFollow: true, newSincePause: false });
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
/* ---------- events and boot ---------- */
const isModifiedClick = (e) => e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || (e.button !== undefined && e.button !== 0);
const CLICK_ROUTES = [
  ['.pill', (e) => { if (!S.data?.paused) return false; e.preventDefault(); doPauseToggle(); }],
  ['[data-go]', (e, el) => {
    if (isModifiedClick(e)) return false;
    e.preventDefault();
    if (el.dataset.go === 'admin') return S.route === 'admin' ? requestLeaveAdmin() : navigateAdmin();
    return S.route === 'admin' ? requestLeaveAdmin({ ticket: S.returnTicket }) : navigateInbox();
  }],
  ['[data-discard-cancel]', (e) => {
    e.preventDefault();
    hideDiscardBar();
  }],
  ['[data-discard-confirm]', (e) => { e.preventDefault(); performLeaveAdmin(S.discardTarget || { ticket: S.returnTicket }); }],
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
  ['.tab-bar [role="tab"]', (e, el) => { e.preventDefault();
    el.dataset.tab ? selectThreadTab(el.dataset.tab, false) : selectAdminTab(el.dataset.adminTab, false); }],
  ['[data-mine]', (e, el) => { e.preventDefault(); setMineOnly(el.dataset.mine === 'mine'); }],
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
    const picker = $('.label-picker');
    if (picker && !picker.contains(e.target)) labelPickerApi?.close(false);
    for (const [sel, fn] of CLICK_ROUTES) {
      const el = e.target.closest(sel);
      if (el && fn(e, el) !== false) return;
    }
  });
  document.addEventListener('toggle', (e) => {
    const d = e.target;
    if (!d?.matches?.('details[data-fold]')) return;
    S.foldState[d.dataset.fold] = !!d.open;
    storeSetJson(KEYS.folds, S.foldState);
  }, true);
  document.addEventListener('input', (e) => {
    if (e.target.matches?.('.label-picker-search')) return;
    const form = e.target.closest?.('#settings-form');
    if (!form) return;
    setAdminDirty(true);
    clearSettingsErrors(form, e.target);
  });
  document.addEventListener('keydown', (e) => {
    const t = e.target, mod = e.ctrlKey || e.metaKey;
    const inField = !!t?.closest?.('input, textarea, select, [contenteditable="true"]');
    if (handleTabKeys(e)) return;
    if (mod && !e.altKey && (e.key === 'k' || e.key === 'K')) {
      e.preventDefault();
      return S.route === 'admin' ? requestLeaveAdmin() : quickDialog().open ? quickDialog().close() : openQuick();
    }
    if (quickDialog().open) return handleQuickKey(e);
    if (e.key === '/' && !inField && !mod && !e.altKey) { e.preventDefault(); return openQuick(); }
    if (S.route === 'admin' && e.key === 'Escape') {
      const bar = $('.discard-bar');
      if (bar && !bar.hidden) { e.preventDefault(); hideDiscardBar(); return; }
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
      if (sel && sel.group === 'needs' && sel.can_dismiss !== false) {
        e.preventDefault();
        dismissRows([sel.number]);
      }
    }
  });
  addEventListener('popstate', onPopState);
  matchMedia(MOBILE_MQ).addEventListener('change', () => {
    if (S.route === 'inbox' && S.data) renderInbox({ preserve: true });
  });
}

export async function init() {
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
    const cur = parsePath();
    if (cur.route === 'admin') return renderAdmin();
    S.detailOpen = !!cur.detail;
    selectRouteTicket(cur.ticket);
    const initTicket = S.selected != null ? findTicket(S.selected) : null;
    if (initTicket?.status === 'question' && initTicket.can_answer === true) S.focusAnswerPending = initTicket.number;
    renderInbox();
    updateNav();
  } else if (!S.data) renderLoadError();
}
