import { $, $$, GROUPS, S, SHELF_KEYS, TICKET_TABS, btn, changeCounts, chatAtBottom, clearFinished,
  counts, currentSidebarTicket, displayGroup, doMerge, doPauseToggle, doRetry, doStop,
  ensureOutputState, errorView, findTicket, fmtAge, fmtFull, fmtLiveDuration, groupRows, h, hasStartedBy, icon,
  isMergeStatus, isMobile, isViewer, liveStatus, loadState, matchesMine, mergeShaReady, mineActive,
  navigateAdmin, navigateInbox, nowSec, openTicket, replaceKeeping, requestLeaveAdmin, reviewedSha,
  safeUrl, setFilter, setMineOnly, sidebarTicket, statusIcon, statusRow, storeGet, storeSet,
  syncChatLatest, syncLive, tabButton, tabPanel, updateChrome, updateDocTitle, updateNav, visibleTickets } from './state.js';
import { autosizeAnswer, buildComposer, buildDetailTabs, buildThreadHeader, buildTracker, countsNode,
  impactBadge, tickLive, updateLivePanelDom } from './detail.js';
import { updateAnalytics } from './admin.js';
/* ---------- quick switcher ---------- */

const quickHintText = () => (/Mac|iPhone|iPad|iPod/i.test((navigator.platform || '') + ' ' + (navigator.userAgent || ''))
  ? '⌘K' : 'Ctrl K');
const quickInputEl = () => $('#quick-input');
export const quickDialog = () => $('#quick');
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
  const prUrl = t && safeUrl(t.pr_url);
  const openPr = () => { try { open(prUrl, '_blank', 'noopener,noreferrer'); } catch {} };
  const canMerge = !!(t?.status === 'pr_open' && mergeShaReady(t) && reviewedSha(t) === t.head_sha
    && t.can_merge !== false && !S.mergePending.has(t.number));
  return [
    ['cmd-inbox', 'Inbox', 'inbox', true, navigateInbox],
    ['cmd-ci', 'Waiting on CI', 'prOpen', true, () => setFilter('ci')],
    ['cmd-working', 'Working', 'play', true, () => setFilter('working')],
    ['cmd-done', 'Done', 'check', true, () => setFilter('done')],
    ['cmd-admin', 'Admin', 'sliders', admin, navigateAdmin],
    ['cmd-clear-finished', 'Clear finished', 'checkAll', !isViewer(), clearFinished],
    ['cmd-pause', S.data?.paused ? 'Resume' : 'Pause', S.data?.paused ? 'play' : 'pause', admin, doPauseToggle],
    ['cmd-mine', S.mineOnly ? 'Show all' : 'Show mine', 'ticket', hasStartedBy(), () => setMineOnly(!S.mineOnly)],
    ['cmd-review', t ? 'Review PR' + (t.pr_number ? ' #' + t.pr_number : '') : '', 'prOpen', !!(t?.status === 'pr_open' && prUrl), openPr],
    ['cmd-merge', 'Merge PR', 'prOpen', canMerge, () => doMerge(t)],
    ['cmd-retry', 'Retry', 'retry', !!t?.can_retry, () => doRetry(t.number)],
    ['cmd-stop', 'Stop', 'stop', !!t?.can_stop, () => doStop(t.number)]
  ].filter((d) => d[3]).map(([id, label, ico, , run]) => ({ kind: 'command', id, label, icon: ico, run }));
}

export const ticketRef = t => t.identifier || '#' + t.number;
export const trackerName = (t) => (!t.identifier ? 'GitHub' : /atlassian\.net|\/browse\//i.test(t.ticket_url || '') ? 'Jira' : 'Linear');

function computeQuickItems() {
  const q = S.quick.query.trim();
  const all = S.data ? S.data.tickets : [];
  const tItem = (ticket, exact, prMatch = false) => ({
    kind: 'ticket', id: 't-' + ticket.number, label: ticket.title || '(untitled)', ticket, exact, prMatch
  });
  if (!q) {
    const seen = new Set(), list = [];
    for (const g of GROUPS) for (const t of (g === 'done' ? groupRows(all, g).slice(0, 10) : groupRows(all, g))) {
      if (!seen.has(t.number)) { seen.add(t.number); list.push(tItem(t)); }
    }
    return [...list, ...quickCommandsList()];
  }
  const ref = parseGithubRef(q);
  if (ref) {
    const repo = String(S.data?.repo || '');
    if (!repo || ref.repo.toLowerCase() !== repo.toLowerCase()) return [{ kind: 'notice', id: 'notice-other-repo', label: 'Not this repo' }];
    const find = (k) => all.find((t) => Number(t[k]) === ref.number);
    const ticket = ref.kind === 'pull' ? (find('pr_number') || find('number')) : (find('number') || find('pr_number'));
    if (ticket) return [tItem(ticket, true, Number(ticket.number) !== ref.number && Number(ticket.pr_number) === ref.number)];
    const url = `https://github.com/${repo}/${ref.kind === 'pull' ? 'pull' : 'issues'}/${ref.number}`;
    return [{ kind: 'missing', id: 'missing-' + ref.number, label: `#${ref.number} isn't in the factory. Open on GitHub`, url }];
  }
  const numMatch = q.match(/^#?(\d+)$/);
  if (numMatch) {
    const num = Number(numMatch[1]);
    const exact = [
      ...all.filter((t) => Number(t.number) === num).map((t) => tItem(t, true)),
      ...all.filter((t) => Number(t.pr_number) === num && Number(t.number) !== num).map((t) => tItem(t, true, true))
    ];
    if (exact.length) return exact;
  }
  const needle = q.toLowerCase();
  const tickets = all.map((t) => {
    const pr = Number(t.pr_number) > 0 ? '#' + t.pr_number : '';
    const titleHit = (t.title || '').toLowerCase().includes(needle);
    const refHit = ticketRef(t).toLowerCase().includes(needle);
    const prHit = !!pr && pr.includes(needle);
    return (titleHit || refHit || prHit) && tItem(t, false, prHit && !titleHit && !refHit);
  }).filter(Boolean);
  const commands = quickCommandsList().filter((c) => c.label.toLowerCase().includes(needle));
  return [...tickets, ...commands];
}

function quickItemContent(it) {
  if (it.kind === 'ticket') {
    const numBase = ticketRef(it.ticket);
    const pr = Number(it.ticket.pr_number);
    const numText = it.prMatch && pr > 0 ? `${numBase} · PR #${pr}` : numBase;
    return [
      statusIcon(it.ticket, false),
      h('span.quick-item-title', { text: it.ticket.title || '(untitled)' }),
      h('span.quick-item-num', { text: numText })
    ];
  }
  const ico = it.kind === 'missing' ? 'external' : it.kind === 'notice' ? 'x' : (it.icon || 'arrowRight');
  return [h('span.quick-item-ico', icon(ico, 16)), h('span.quick-item-title', { text: it.label })];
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

export function renderQuick() {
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

async function chooseQuick(idx) {
  if (!S.data) {
    if (!await loadState({ initial: true }) || !S.data) return;
    if (!quickDialog().open) return;
    renderQuick();
    idx = S.quick.active;
  }
  const it = S.quick.items[idx];
  if (!it || it.kind === 'notice') return;
  quickDialog().close();
  if (it.kind === 'missing') {
    try { open(it.url, '_blank', 'noopener,noreferrer'); } catch {}
  } else if (it.kind === 'ticket') {
    if (S.route !== 'inbox') { S.route = 'inbox'; $('.main-pane')?.classList.remove('is-admin'); updateNav(); }
    openTicket(it.ticket.number, true);
  } else { it.run?.();
  }
}

export function handleQuickKey(e) {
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

export function openQuick() {
  if (quickDialog().open) return;
  Object.assign(S.quick, { query: '', active: 0, items: [] });
  const input = quickInputEl();
  input.value = '';
  input.placeholder = 'Jump to a ticket or command';
  quickDialog().showModal();
  renderQuick();
}

export function initQuickUI() {
  $$('[data-quick-hint]').forEach((el) => { el.textContent = quickHintText(); });
  $('[data-quick-open]')?.addEventListener('click', (e) => {
    e.preventDefault();
    S.route === 'admin' ? requestLeaveAdmin() : openQuick();
  });
  quickDialog().onclick = (e) => { if (e.target === quickDialog) quickDialog().close(); };
  quickInputEl()?.addEventListener('input', (e) => { S.quick.query = e.target.value; S.quick.active = 0; renderQuick(); });
}

/* ---------- shell and persistence ---------- */

export const loadShelfState = () => SHELF_KEYS.forEach(([p, k]) => { S.shelves[p] = storeGet(k) !== '0'; });
export const saveShelfState = () => SHELF_KEYS.forEach(([p, k]) => storeSet(k, S.shelves[p] ? '1' : '0'));

export function initShellUI() {
  for (const [sel, name] of [['[data-icon-admin]', 'sliders'], ['[data-icon-search]', 'search'], ['[data-icon-logout]', 'logout']]) {
    $(sel)?.replaceChildren(icon(name, 16));
  }
  const sideMain = $('#side-main');
  sideMain?.addEventListener('scroll', () => {
    if (sideMain.offsetParent !== null) S.listScroll = sideMain.scrollTop;
  }, { passive: true });
}

/* ---------- inbox rendering ---------- */

const SETUP_LABELS = { tickets: 'Ticket source', code: 'Code host', model: 'Model' };
function setupChecklist() {
  const missing = S.data?.missing_setup || [];
  return missing.length && h('div.setup', { 'data-missing-setup': '' },
    h('p', { text: 'Finish setup before work can start.' }),
    h('ul.setup-list', ...missing.map((k) => h('li', { text: SETUP_LABELS[k] || k }))),
    S.data?.role === 'admin' ? h('a.text-link', { href: '/admin', 'data-go': 'admin', text: 'Open Admin connections' })
      : h('p', { text: 'Ask an admin to finish setup in Admin connections.' }));
}

function buildNeedsHeading(rows) {
  const started = hasStartedBy();
  const others = started
    ? S.data.tickets.filter((t) => displayGroup(t) === 'needs' && !matchesMine(t)).length : 0;
  return h('div.grp.grp-needs',
    h('span.grp-label', { text: 'Needs you' }), h('span.grp-count', { text: String(rows.length) }),
    started && mineActive() && others > 0 && h('span.grp-others', { text: `${others} from others` }),
    started && h('span.mine-switch', { role: 'group', 'aria-label': 'Filter' },
      btn('button.mine-btn', { class: !S.mineOnly ? 'is-on' : null, 'data-mine': 'all', 'aria-pressed': String(!S.mineOnly) }, h('span', { text: 'All' })),
      btn('button.mine-btn', { class: S.mineOnly ? 'is-on' : null, 'data-mine': 'mine', 'aria-pressed': String(S.mineOnly) }, h('span', { text: 'Mine' }))));
}

function avatarNode(id) {
  if (S.failedAvatars.has(String(id))) return null;
  const img = h('img.row-avatar', { 'data-key': 'avatar-' + id, src: `https://avatars.githubusercontent.com/u/${id}?s=32&v=4`, alt: '', 'aria-hidden': 'true', referrerpolicy: 'no-referrer', decoding: 'async', draggable: 'false', hidden: true });
  img.addEventListener('load', () => { img.hidden = false; });
  img.addEventListener('error', () => { S.failedAvatars.add(String(id)); img.remove(); });
  return img;
}

function startedById(t) {
  if (Number.isSafeInteger(t.started_by_id) && t.started_by_id > 0) return t.started_by_id;
  const login = String(t.started_by || '');
  if (!login) return 0;
  const known = (S.data?.tickets || []).find((x) => String(x.started_by || '') === login
    && Number.isSafeInteger(x.started_by_id) && x.started_by_id > 0);
  return known ? known.started_by_id : 0;
}

function buildRow(t) {
  const title = t.title || '(untitled)', selected = S.selected === t.number;
  const group = displayGroup(t), gliding = S.rowSections.get(t.number) && S.rowSections.get(t.number) !== group;
  S.rowSections.set(t.number, group);
  const st = liveStatus(t);
  const live = t.status === 'running' && (st.conflict || st.fixing);
  const liveState = (t.status === 'running' && st.conflict) ? 'Fixing conflict'
    : st.fixing ? 'Fixing CI' : t.status === 'waiting_ci' ? 'Waiting for CI'
    : st.merging ? 'Merging' : (st.conflict && isMergeStatus(t)) ? 'Conflicts' : null;
  const c = changeCounts(t);
  const left = liveState ? h('span.row-live-state', { class: live ? 'is-live' : null, 'data-key': 'live', title: liveState, text: liveState })
    : (c && !c.add && !c.del) ? h('span.row-nochanges', { 'data-key': 'counts', text: 'No changes' })
    : c ? countsNode(t, 'row-counts', 'counts')
    : statusRow(t.status) ? h('span.row-live-state', { 'data-key': 'state', title: statusRow(t.status), text: statusRow(t.status) })
    : h('span.row-counts', { 'data-key': 'counts', hidden: true });
  const since = t.status === 'running' ? Number(t.started_at || t.updated_at || 0) : t.status === 'merging' || t.status === 'waiting_ci' ? Number(t.updated_at || 0) : 0;
  const login = String(t.started_by || ''), err = S.rowErrors.get(t.number), avatarId = startedById(t);
  let hash = 0;
  for (const ch of login.toLowerCase()) hash = (hash * 31 + ch.charCodeAt(0)) >>> 0;
  const cls = (group === 'needs' ? 'needs ' : '') + (selected ? 'is-selected ' : '')
    + (gliding ? 'is-gliding ' : '') + (err ? 'has-error' : '');
  const badge = login ? h('span.row-badge', { 'data-key': 'badge', 'data-tone': String(hash % 8), title: login,
      'aria-label': 'Started by ' + login }, login.slice(0, 2).toUpperCase(), avatarId ? avatarNode(avatarId) : null)
    : h('span.row-badge', { 'data-key': 'badge', hidden: true });
  const age = since > 0
    ? h('span.row-age', { 'data-key': 'age', 'data-live-since': String(since), 'data-live-clock': '1', title: fmtFull(t.updated_at), text: fmtLiveDuration(Math.max(0, nowSec() - since)) })
    : h('span.row-age', { 'data-key': 'age', text: fmtAge(t.updated_at), title: fmtFull(t.updated_at), 'data-age-at': String(t.updated_at) });
  return h('div.row', { class: cls.trim() || null, 'data-ticket': String(t.number), 'data-key': 'row-' + t.number, 'data-group': group },
    h('a.row-link', { href: '/t/' + t.number, 'data-focus': 'row-' + t.number, 'aria-current': selected ? 'true' : null, title },
      h('span.row-ico', { 'data-key': 'ico' }, statusIcon(t, true)),
      h('span.row-main', { 'data-key': 'main' },
        h('span.row-t', { 'data-key': 'title', text: title, title }),
        h('span.row-subline', { 'data-key': 'subline' }, left, impactBadge(t, ' row-impact'),
          h('span.row-right', { 'data-key': 'right' },
            h('span.row-num', { 'data-key': 'num', text: ticketRef(t) }), badge, age)))),
    err && h('div.row-error', { role: 'alert', text: 'Not cleared: ' + err }));
}

export function renderInbox(opts = {}) {
  if (!S.data || (S.route !== 'inbox' && S.route !== 'admin')) return;
  const oldView = $('#view');
  if (S.route === 'inbox' && !oldView) return;
  const oldList = $('#side-main'), oldDet = oldView && $('.detail-pane', oldView);
  const listTop = oldList ? oldList.scrollTop : S.listScroll, detTop = oldDet ? oldDet.scrollTop : 0;
  const oldChatBottom = oldDet ? chatAtBottom(oldDet) : true, oldTicket = S.tabTicket, winY = scrollY;

  const visible = visibleTickets(), needsRows = visible.filter((t) => displayGroup(t) === 'needs');
  if (oldList) {
    const target = opts.preserve && !opts.resetList ? listTop : 0;
    const nodes = [buildNeedsHeading(needsRows)];
    if (!visible.length) {
      nodes.push(h('div.empty', h('span.empty-k', { text: 'Inbox' }),
        setupChecklist() || h('p', { text: 'All clear. Nothing needs you right now.' })));
    } else if (!needsRows.length) nodes.push(h('div.side-empty', { text: 'Nothing needs you right now.' }));
    else nodes.push(...needsRows.map(buildRow));
    replaceKeeping(oldList, ...nodes);
    oldList.scrollTop = target;
    if (opts.reveal) $(`[data-ticket="${opts.reveal}"]`, oldList)?.scrollIntoView({ block: 'nearest' });
    if (oldList.offsetParent !== null) S.listScroll = oldList.scrollTop;
  }

  const sideShelves = $('#side-shelves');
  if (sideShelves) {
    const cur = currentSidebarTicket(), all = S.data.tickets.filter((t) => sidebarTicket(t, cur));
    const defs = [['review', 'Ready for Review', S.shelves.review], ['ci', 'Waiting on CI', S.shelves.ci],
      ['queued', 'Queued', S.shelves.queued], ['working', 'Working', S.shelves.working], ['done', 'Done', S.shelves.done]];
    replaceKeeping(sideShelves, ...defs.map(([key, label, open]) => {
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
    }));
  }

  const selectedRow = $('.shelf-list .row.is-selected');
  if (selectedRow && (opts.reveal || !opts.preserve || selectedRow.classList.contains('is-gliding'))) selectedRow.scrollIntoView({ block: 'nearest' });
  if (S.route === 'admin') { updateAnalytics(); return updateNav(); }
  const sel = S.missingTicket !== null ? null : (S.selected !== null ? findTicket(S.selected) : null);
  if (sel && isMergeStatus(sel) && mergeShaReady(sel) && !S.reviewed.has(sel.number)) S.reviewed.set(sel.number, sel.head_sha);
  ensureOutputState(sel);
  const view = h('div.view', { id: 'view', class: S.detailOpen ? 'view-detail' : null });
  const detPane = h('section.detail-pane', { 'data-key': 'detail', 'aria-label': 'Ticket detail', tabindex: '-1' });
  if (sel) {
    const tabs = buildDetailTabs(sel), keys = tabs.map((x) => x.key);
    if (S.tabTicket !== sel.number) {
      S.tabTicket = sel.number;
      S.currentTab = (sel.status === 'question' || sel.status === 'running') ? 'chat' : (keys.includes(S.tabSelected) ? S.tabSelected : 'chat');
    } else if (!keys.includes(S.currentTab)) S.currentTab = keys.includes(S.tabSelected) ? S.tabSelected : 'chat';
    const activeKey = S.currentTab || 'chat';
    view.append(buildThreadHeader(sel), buildTracker(sel), h('div.thread-tabbar-wrap', { 'data-key': 'tabbar' },
      h('div.tab-bar', { role: 'tablist', 'aria-label': 'Ticket details', 'data-key': 'tabbar-inner' }, ...tabs.map((tab) => tabButton(tab, activeKey, TICKET_TABS)))));
    detPane.append(...tabs.map((tab) => tabPanel(tab.key, activeKey, TICKET_TABS, tab.key === 'chat' ? 'chat-panel' : 'tab-panel-body', tab.body())));
  } else if (S.missingTicket !== null) {
    detPane.appendChild(h('div.detail',
      h('a.back', { href: '/', 'data-focus': 'back-btn' }, icon('arrowLeft'), h('span', { text: 'Inbox' })),
      h('div.det-eyebrow', h('span', { text: 'Not found' })),
      h('h2', { text: `Ticket #${S.missingTicket} is not in this inbox.` }),
      h('p.det-summary', { text: 'The link may be old, or the ticket was removed from the list.' }),
      h('div.det-actions', h('a.btn.primary', { href: '/', 'data-go': 'inbox' }, icon('arrowLeft'), h('span', { text: 'Back to inbox' })))));
  } else {
    const empty = !S.data.tickets.length || !visible.length, setup = empty && setupChecklist();
    detPane.appendChild(h('div.detail-empty.home',
      h('img.horizon', { src: '/static/horizon.svg', alt: '', 'aria-hidden': 'true' }),
      h('h2', { text: 'Tiny Factory' }),
      empty ? (setup || h('p', { text: 'Nothing needs you right now. New work will show up here when it needs a decision.' }))
        : h('p', { text: 'Pick a ticket from the list to see what happened.' })));
  }
  view.appendChild(detPane);
  if (sel) {
    const comp = buildComposer(sel);
    if (comp) view.appendChild(comp);
  }

  if (oldView.parentNode) {
    oldView.className = view.className;
    replaceKeeping(oldView, ...view.childNodes);
  }
  $('#app')?.classList.toggle('detail-open', !!S.detailOpen);
  $('#app')?.classList.remove('view-admin');
  $('.main-pane')?.classList.remove('is-admin');
  const pane = $('.detail-pane');
  if (pane) {
    const saved = S.tabScroll[`${S.tabTicket || ''}:${S.currentTab || 'chat'}`];
    if (S.currentTab === 'chat') {
      const goEnd = !opts.preserve || !oldDet || opts.resetDetail || (oldChatBottom && oldTicket === S.tabTicket) || S.chatForceBottom;
      pane.scrollTop = goEnd ? pane.scrollHeight : detTop;
      S.chatForceBottom = false;
    } else pane.scrollTop = (opts.preserve && !opts.resetDetail && oldTicket === S.tabTicket) ? (saved ?? detTop) : (saved ?? 0);
    if (!pane._chatBound) {
      pane._chatBound = true;
      pane.addEventListener('scroll', () => {
        if (S.currentTab !== 'chat') return;
        S.chatAtBottom = chatAtBottom(pane);
        syncChatLatest(pane);
      }, { passive: true });
    }
    syncChatLatest(pane);
  }
  if (opts.resetWindow) scrollTo(0, 0);
  else if (opts.preserve) scrollTo(0, winY);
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

export function renderLoadError() {
  $('#view')?.replaceWith(errorView('Connection', 'Could not load the inbox.', 'The server did not answer. Try again.', 'reload'));
  updateDocTitle();
}

