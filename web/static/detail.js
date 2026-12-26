import { $, $$, KEYS, S, STALE_REVISION_NOTE, TICKET_TABS, actionLabel, baseBranch, btn, buildCiMark,
  changeCounts, ciEffective, cloneTicket, counts, displayGroup, extLink, findTicket, fmtCost,
  fmtDuration, fmtFull, fmtLiveDuration, fmtTime, h, hasMergeConflict, hasOpenPr, icon, isActiveTicket, isFixingCi,
  isMergeStatus, isMergingQueue, isViewer, liveStatus, md, mergeCanArm, mergeChecking, mergeShaReady,
  nowSec, placeName, postAction, refreshInbox, replaceKeeping, reviewedSha, safeUrl, sameText,
  setAttrIf, setIf, setSr, showToast, statusIcon, statusWord, storeGet, storeSet, stripAnsi,
  stripStaleConflict, svgEl, syncChatLatest, syncTabSet, workKey } from './state.js';
import { renderInbox, ticketRef, trackerName } from './inbox.js';
export const applyWorkOpen = (n, run, open) => $$(`.work-line[data-ticket="${n}"][data-work-run="${run}"]`).forEach((line) => {
  line.classList.toggle('is-open', open);
  $('.work-toggle', line)?.setAttribute('aria-expanded', String(open));
  setIf($('.work-body', line), 'hidden', !open);
});
/* ---------- live steps and output panels ---------- */

const stripRepoPrefix = (s) => String(s || '')
  .replace(/^cd\s+(?:\/tmp\/tf-worker-[^/\s]+\/repo|\/work\/repo)\s*&&\s*/, '')
  .replace(/(?:\/tmp\/tf-worker-[^/\s]+\/repo|\/work\/repo)\/?/g, '');

function sayStepText(raw) {
  const out = String(raw || '').trim();
  try {
    const obj = JSON.parse(out.replace(/^```(?:json)?\s*|\s*```$/g, ''));
    const text = obj && ['decision', 'outcome', 'verdict'].some((k) => k in obj)
      && [obj.question, obj.reason, obj.summary, obj.verdict, obj.outcome, obj.decision].find((x) => typeof x === 'string' && x.trim()) || out;
    return text && !/[.!?…]$/.test(text) ? text + '.' : text;
  } catch { return out && !/[.!?…]$/.test(out) ? out + '.' : out; }
}

function stepActionText(ln) {
  const kind = String(ln?.kind || '');
  const raw = stripAnsi(ln?.text).trim();
  let s = stripRepoPrefix(raw), icon = kind === 'run' ? 'run' : 'steps';
  if (kind === 'run' && !/^Running\s+/i.test(raw)) {
    const noPrefix = raw.replace(/^Ran\s+/i, '');
    const cut = noPrefix.indexOf(': ');
    s = 'Ran ' + stripRepoPrefix(cut > 0 ? noPrefix.slice(0, cut) : noPrefix).trim();
  } else if (kind !== 'run') {
    const meta = { read: [/^Read\s+/i, 'Read ', 'repo'], edit: [/^Edit(?:ed)?\s+/i, 'Edited ', ''] }[kind];
    if (meta) { s = meta[1] + (stripRepoPrefix(raw.replace(meta[0], '')).trim() || meta[2]); icon = kind; }
  }
  return { kind, label: s, full: s, icon };
}

function buildStepItems(lines, live) {
  const out = [];
  const nonraw = (Array.isArray(lines) ? lines : []).filter((l) => l && l.kind !== 'raw');
  let group = null;
  const flush = () => {
    if (!group) return;
    const g = group;
    group = null;
    if (g.lines.length === 1) out.push({ type: 'action', key: 'step-' + g.lines[0].seq, ...stepActionText(g.lines[0]) });
    else out.push({ type: 'group', key: `grp-${g.kind}-${g.lines[0].seq}`, kind: g.kind,
      label: g.kind === 'read' ? `Read ${g.lines.length} files` : `Ran ${g.lines.length} commands`, lines: g.lines });
  };
  for (const ln of nonraw) {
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
  const items = buildStepItems(lines, live);
  if (!items.length) {
    const text = lines.length ? 'No readable steps yet.' : 'Waiting for the first step…';
    return replaceKeeping(box, h('div', h('div.live-empty', { text })));
  }
  const frag = document.createDocumentFragment();
  for (const it of items) {
    const newest = it.newest ? 'is-newest' : '';
    if (it.type === 'say') {
      const paras = String(it.text || '').split(/\n{2,}/).map((x) => x.trim()).filter(Boolean);
      frag.appendChild(h('div.live-step.live-say', { class: newest || null, 'data-key': it.key, 'data-kind': it.kind },
        h('div.step-text', ...(paras.length ? paras : ['']).map((p) => h('p.step-p', { text: p })))));
    } else if (it.type === 'action') frag.appendChild(stepActionEl(it, it.key, newest));
    else {
      const fold = `${workKey(t.number, run)}:${it.key}`;
      frag.appendChild(h('details.live-step-group', {
        class: newest || null, 'data-key': it.key, 'data-kind': it.kind, 'data-fold': fold, open: !!S.foldState[fold]
      }, h('summary', h('span.step-ico', { 'aria-hidden': 'true' }, icon(it.kind === 'read' ? 'read' : 'run', 12)),
          h('span.step-text', { text: it.label }), h('span.step-group-chevron', { 'aria-hidden': 'true' }, icon('chevronRight', 10))),
        h('div.live-step-group-body', ...it.lines.map((ln) => stepActionEl(stepActionText(ln), 'step-' + ln.seq)))));
    }
  }
  replaceKeeping(box, frag);
}

function syncLivePanel(panel, t, run, lines, initial) {
  const out = S.output;
  const r = Number(run);
  const isCur = r === Number(t.run);
  const stepsBox = $('.live-steps', panel);
  const vp = $('.live-viewport', panel);
  const oldTop = vp ? vp.scrollTop : 0;
  const wasBottom = out.autoFollow;
  renderStepList(stepsBox, t, r, lines, isActiveTicket(t) && isCur && t.status === 'running');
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

export function updateLivePanelDom() {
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
  const curRun = Number(t.run) || 0;
  if (S.output?.ticket === t.number && Array.isArray(S.output.lines)) {
    for (const l of S.output.lines) {
      if (!l || l.kind === 'raw') continue;
      const r = Number(l.run) || 0;
      const at = Number(l.at) || 0;
      if (r < 1) continue;
      const c = stats.get(r) || { start: at, end: at, steps: 0 };
      c.steps++;
      if (at && (!c.start || at < c.start)) c.start = at;
      if (at > c.end) c.end = at;
      stats.set(r, c);
    }
  }
  if (curRun > 0) {
    const c = stats.get(curRun) || { start: 0, end: 0, steps: 0 };
    const started = Number(t.started_at || 0);
    const ended = Number(t.ended_at || 0);
    if (started && (!c.start || started < c.start)) c.start = started;
    if (ended && ended > c.end) c.end = ended;
    if (!c.start && c.end) c.start = c.end;
    stats.set(curRun, c);
  }
  return stats;
}

function runOutputLines(t, run) {
  const r = Number(run) || 0;
  if (S.output?.ticket !== t.number || !Array.isArray(S.output.lines) || !r) return [];
  return S.output.lines.filter((l) => l && Number(l.run) === r);
}

function workLineLabel(t, run, isCur, steps, bounds) {
  const b = bounds || runStats(t).get(Number(run)) || { start: 0, end: Infinity };
  const running = isCur && t.status === 'running';
  const queued = isCur && t.status === 'queued';
  const end = running ? nowSec() : b.end;
  const secs = (b.start && end && Number.isFinite(end)) ? Math.max(0, end - b.start) : 0;
  const dur = secs > 0 ? fmtDuration(secs) : '';
  const tail = steps ? ` · ${steps} ${steps === 1 ? 'step' : 'steps'}` : '';
  if (running) return 'Working' + (dur ? ' for ' + dur : '') + tail;
  if (queued) return 'Queued' + (steps ? ` · ${steps} earlier ${steps === 1 ? 'step' : 'steps'}` : '');
  return 'Worked' + (dur ? ' for ' + dur : '') + tail;
}

function buildWorkLine(t, run) {
  const r = Number(run);
  const isCur = r === Number(t.run);
  const st = runStats(t).get(r);
  const open = S.workOpen[workKey(t.number, r)] === true;
  const bodyId = `work-body-${t.number}-${run}`;
  let panel = null;
  if (S.output.ticket === t.number) {
    const runLines = runOutputLines(t, r);
    if ((isActiveTicket(t) && isCur) || runLines.length) {
      panel = h('section.live-panel.work-live', { 'data-live-panel': '', 'data-run': String(r), 'data-stream-state': S.output.streamState, 'aria-label': 'Steps' },
        h('div.live-cap', { hidden: true }, h('span.mark', { 'data-state': 'stopped' }, h('span.mark-g'), h('span.mark-w', { text: 'cap' })),
          h('span', { text: 'Output cap reached. The rest was left out.' })),
        h('div.live-viewport', { 'data-live-viewport': '' }, h('div.live-steps')),
        btn('button.btn.quiet.sm.live-new', { 'data-action': 'live-newest', hidden: true }, h('span', { text: 'New lines' })));
      syncLivePanel(panel, t, r, runLines, true);
    }
  }
  return h('section.work-line', { class: [isCur && t.status === 'running' && 'is-running', open && 'is-open'],
    'data-work-line': '', 'data-work-run': String(run), 'data-ticket': String(t.number) },
    h('div.work-head', btn('button.work-toggle', { 'aria-expanded': String(open), 'aria-controls': bodyId, 'data-focus': 'work-' + run },
        h('span.work-chevron', { 'aria-hidden': 'true' }, icon('chevronRight', 12)),
        h('span.work-label', { text: workLineLabel(t, run, isCur, st?.steps || 0, st) }))),
    h('div.work-body', { id: bodyId, hidden: !open }, panel || h('div.live-empty', { text: 'No output was kept for this run.' })));
}

const TRACKER_ENDS = {
  question: ['Asked you', 'done', 'warn', 'question'],
  no_pr: ['No PR', 'done', 'ok', 'ok'],
  failed: ['Failed', 'failed', 'bad', 'bad'],
  stopped: ['Stopped', 'stopped', 'warn', 'warn']
};

const preciseCost = (v) => v === 0 ? '$0' : '$' + v.toFixed(v < 0.01 ? 4 : 3);
function computeTracker(t) {
  const status = t.status, running = status === 'running', queued = status === 'queued';
  const hasPr = Number(t.pr_number || 0) > 0;
  const created = Number(t.created_at || 0), startedAt = Number(t.started_at || 0), ended = Number(t.ended_at || 0);
  const step = (key, label, state, tone, extra = {}) => ({ key, label, state, tone, sub: '', liveSince: null, end: '', ...extra });
  const steps = [step('queued', 'Queued', queued ? 'live' : created ? 'done' : 'pending', queued ? 'accent' : created ? 'ok' : 'muted', {
    liveSince: queued ? (created || null) : null, sub: !queued && created && startedAt > created ? fmtDuration(startedAt - created) : '' })];
  const ci = ciEffective(t), fixingCi = isFixingCi(t), noCi = t.ci === 'no_ci' || t.ci_expected === false;
  const wfSteps = (Array.isArray(t.steps) ? t.steps : []).filter((s) => s && (s.name || s.key));
  if (wfSteps.length) {
    wfSteps.forEach((wf, i) => {
      const state = String(wf.state || 'pending'), rs = state === 'live' && !running ? 'done' : state;
      const valid = ['live', 'done', 'failed'].includes(rs) ? rs : 'pending';
      steps.push(step('wf_' + (wf.key || i), String(wf.name || wf.key || ''), valid, { live: 'accent', done: 'ok', failed: 'bad' }[valid] || 'muted',
        { sub: Number.isFinite(wf.cost_usd) ? preciseCost(wf.cost_usd) : '' }));
    });
  }
  const noPrEnd = status === 'question' || status === 'no_pr' || ((status === 'failed' || status === 'stopped') && !hasPr);
  const prDone = hasPr || ['pr_open', 'waiting_ci', 'merged', 'closed'].includes(status) || fixingCi;
  if (!noPrEnd) steps.push(status === 'pr_open' && hasMergeConflict(t)
    ? step('pr', 'Conflicts', 'conflict', 'warn', { end: 'conflict' })
    : step('pr', 'PR open', prDone ? 'done' : 'pending', prDone ? 'ok' : 'muted', { title: prDone && ended ? 'PR open ' + fmtTime(ended) : null, end: prDone ? 'ok' : '' }));
  const ciSpec = noCi ? ['No CI', 'off', 'muted'] : noPrEnd ? ['CI', 'not_reached', 'muted']
    : fixingCi ? ['Fixing CI', 'live', 'accent', { liveSince: startedAt || null }]
    : (status === 'waiting_ci' || status === 'merging' || ci.state === 'running') ? ['Waiting on CI', 'live', 'accent']
    : ci.state === 'passed' ? ['CI passed', 'done', 'ok'] : ci.state === 'failed' ? ['CI failed', 'failed', 'bad']
    : ['CI', 'pending', 'muted'];
  if (!noPrEnd && !noCi) steps.push(step('ci', ...ciSpec));
  if (noPrEnd) {
    const [lab, st, tone, end] = TRACKER_ENDS[status] || ['Result', 'done', 'muted', ''];
    steps.push(step('ending', lab, st, tone, { sub: ended ? fmtTime(ended) : '', end }));
  } else {
    const closed = status === 'closed', merged = status === 'merged';
    steps.push(step('ending', closed ? 'Closed' : 'Merged', closed || merged ? 'done' : 'pending', merged ? 'ok' : 'muted', {
      sub: (closed || merged) && ended ? fmtTime(ended) : '', end: closed ? 'closed' : merged ? 'ok' : ''
    }));
  }
  const workDone = !noPrEnd && !fixingCi && (status === 'pr_open' || status === 'merged') && !hasMergeConflict(t)
    && !(Array.isArray(t.steps) && t.steps.some((s) => s?.state === 'failed')) && ci.state !== 'failed' && (noCi || ci.state === 'passed');
  return { steps, workDone };
}

export function buildTracker(t) {
  const info = computeTracker(t), prev = S.trackerPrev[t.number] || {}, liveIdx = info.steps.findIndex((s) => s.state === 'live');
  const focusIdx = liveIdx >= 0 ? liveIdx : info.steps.length - 1;
  const timeOf = (st) => (st.state === 'live' && st.liveSince ? fmtDuration(Math.max(0, nowSec() - st.liveSince)) : st.sub || '');
  const titleOf = (st, tm = timeOf(st)) => st.title || (st.label + (tm ? ' ' + tm : ''));
  const list = h('ol.tracker-steps', { 'data-count': String(info.steps.length) },
    info.steps.map((st, idx) => {
      const tm = timeOf(st), full = titleOf(st, tm), newly = prev[st.key] && prev[st.key] !== 'live' && st.state === 'live';
      return h('li.tracker-step', {
        class: [idx === focusIdx && 'is-focus-label', newly && 'is-newly-live'],
        'data-key': 'tracker-' + st.key, 'data-step': st.key, 'data-state': st.state, 'data-tone': st.tone,
        'data-end': st.end || null, 'aria-current': st.state === 'live' ? 'step' : null
      }, h('span.tracker-seg', { 'aria-hidden': 'true' }),
        h('div.tracker-label-line', { title: full, 'aria-label': full }, h('span.tracker-label', { text: st.label }),
          h('span.tracker-time', { hidden: !tm, 'data-live-since': st.state === 'live' && st.liveSince ? String(st.liveSince) : null, text: tm || null })));
    }));
  S.trackerPrev[t.number] = Object.fromEntries(info.steps.map((s) => [s.key, s.state]));
  return h('section.tracker.tracker-pizza', {
    class: info.workDone ? 'is-work-done' : null, 'data-tracker': '', 'data-key': 'tracker', 'aria-label': 'Progress' }, list);
}

export const tickLive = () => {
  const now = nowSec();
  $$('[data-live-since]').forEach((el) => {
    const secs = Math.max(0, now - Number(el.dataset.liveSince));
    el.textContent = el.dataset.liveClock ? fmtLiveDuration(secs)
      : el.dataset.liveLabel ? `${el.dataset.liveLabel} · ${fmtDuration(secs)}` : fmtDuration(secs);
  });
};

/* ---------- detail, thread, tabs and composer ---------- */

const getDraft = (n) => storeGet('ttf.draft.' + n) || '';
const setDraft = (n, txt) => storeSet('ttf.draft.' + n, txt || null);
const composerInput = (n) => $(`.answer-input[data-focus="answer-${n}"]`);
function syncComposerDraft(n, text, { focus = false, clear = false } = {}) {
  if (clear) {
    if (getDraft(n) !== text) return;
    setDraft(n, '');
  } else setDraft(n, text);
  const box = composerInput(n);
  if (!box || (clear && box.value !== text)) return;
  box.value = clear ? '' : text;
  autosizeAnswer(box);
  if (focus) box.focus({ preventScroll: true });
}
const removeAnswerErrorNode = () => $('.answer-error')?.remove();

const IMPACT_BARS = { low: 1, medium: 2, high: 3 };
export const impactBadge = (t, cls = '') => {
  if (!t.impact) return null;
  const active = IMPACT_BARS[t.impact] || 0;
  const svg = svgEl('svg', { viewBox: '0 0 14 12', width: 14, height: 12, 'aria-hidden': 'true', focusable: 'false' });
  for (const [i, [x, y, height]] of [[1, 7, 4], [5.5, 4, 7], [10, 1, 10]].entries()) {
    svg.appendChild(svgEl('rect', { x, y, width: 3, height, rx: 1, class: 'impact-bar' + (i < active ? ' is-on' : '') }));
  }
  return h('span.impact-badge' + cls, {
    'data-key': 'impact', 'data-impact': t.impact, title: 'Impact: ' + t.impact,
    role: 'img', 'aria-label': 'Impact: ' + t.impact
  }, svg);
};

export function countsNode(t, cls, key) {
  const c = changeCounts(t);
  if (!c) return key ? h('span', { class: cls, 'data-key': key, hidden: true }) : null;
  return h('span', { class: cls, 'data-key': key || null, title: `${c.add} additions, ${c.del} deletions` },
    h('span.row-add', { 'data-key': key ? 'add' : null, text: '+' + c.add }),
    h('span.row-del', { 'data-key': key ? 'del' : null, text: '−' + c.del }));
}

function buildChecksLine(t) {
  const items = [];
  const ci = ciEffective(t);
  if (isMergeStatus(t) || ci.state !== 'none' || t.ci_url) {
    const label = ci.label || 'CI ' + ci.raw;
    const mark = ['running', 'passed', 'failed'].includes(ci.state) ? buildCiMark(ci.state) : null;
    const url = safeUrl(t.ci_url);
    items.push(h('span.checks-item.check-ci', { 'data-ci': ci.raw }, mark,
      url ? extLink(url, 'a.text-link', h('span', { text: label }), icon('external', 12))
        : h('span.ci-text', h('span', { text: label })),
      !isViewer() && t.can_run_ci === true && btn('button.btn.sm.quiet.tests-run-ci', {
        'data-action': 'run-ci', 'data-ticket': String(t.number),
        'data-focus': 'run-ci-' + t.number, disabled: S.pending.has(t.number), title: 'Allow CI to run'
      }, h('span', { text: S.pending.has(t.number) ? 'Allowing…' : 'Run CI' }))));
  }
  return items.length ? h('p.checks-line.ci-note', { 'aria-label': 'Checks' }, ...items) : null;
}

function buildChecks(t) {
  const tested = Array.isArray(t.tested) ? t.tested : [], html = Array.isArray(t.tested_html) ? t.tested_html : [];
  const detail = buildChecksLine(t);
  if (!tested.length && !detail) return null;
  const col = tested.length && h('div.check-col',
    h('h3.sec-label', { class: 'ok' }, h('span', { text: 'Tested' }), h('span.count', { text: String(tested.length) })),
    h('ul.check-list.tested', tested.map((item, i) => h('li', icon('check'), md('span', null, html[i], item)))));
  return h('section.sec', { 'aria-label': 'Tests' }, detail, h('div.checks', col));
}

function buildOutcome(t) {
  let sp = null;
  if (t.status === 'question' && t.question) {
    sp = ['question', 'Question', 'warn', [md('div', 'q-text md', t.question_html, t.question)]];
  } else if (t.status === 'failed') {
    const body = stripStaleConflict(t.failure || t.summary) || 'The run stopped before it produced a usable result.';
    sp = ['failure', 'What failed', 'bad', [md('div', 'md', stripStaleConflict(t.failure) ? t.failure_html : stripStaleConflict(t.summary) ? t.summary_html : null, body)], 'Failure'];
  } else if (t.status === 'stopped' && t.failure) {
    const f = stripStaleConflict(t.failure);
    if (f && !sameText(f, t.summary)) sp = ['stopped', 'Stopped', 'warn', [md('div', 'md', t.failure_html, f)]];
  } else if (t.status === 'no_pr') {
    sp = ['nopr', 'Why no code changed', 'info', [md('div', 'md', stripStaleConflict(t.summary) ? t.summary_html : null, stripStaleConflict(t.summary) || 'No pull request was needed for this ticket.')]];
  }
  return sp && h('section.outcome', { class: sp[0], 'aria-label': sp[4] || sp[1] },
    h('div.outcome-label', { class: sp[2], text: sp[1] }), ...sp[3]);
}

function buildMetaLine(t) {
  const link = (url, ico, text, title) => (url
    ? extLink(url, 'a.det-meta-item.det-meta-link', { title }, icon(ico, 12), h('span', { text }))
    : h('span.det-meta-item', { title }, icon(ico, 12), h('span', { text })));
  const prUrl = safeUrl(t.pr_url), tUrl = safeUrl(t.ticket_url), models = Array.isArray(t.models) ? t.models : [];
  const costTitle = models.length ? `${models.length === 1 ? 'Model' : 'Models'}: ${models.join(', ')}` : 'Model: none recorded';
  return h('div.det-meta', { 'aria-label': 'Ticket summary' },
    link(tUrl, 'ticket', ticketRef(t), tUrl ? `Open ticket ${ticketRef(t)} on ${trackerName(t)}` : `Ticket ${ticketRef(t)}`),
    prUrl && link(prUrl, 'prOpen', t.pr_number ? '#' + t.pr_number : 'PR', `Open PR${t.pr_number ? ' #' + t.pr_number : ''} on GitHub`),
    prUrl && countsNode(t, 'det-meta-item det-meta-counts'),
    impactBadge(t, ' det-meta-item'),
    t.cost_usd != null && h('span.det-meta-item.det-meta-cost', { title: costTitle }, icon('cost', 12), h('span', { text: fmtCost(t.cost_usd) })));
}

function buildThreadMessage(m) {
  const who = m.who === 'person' ? 'person' : m.who === 'agent' ? 'agent' : 'ticket';
  const text = who === 'agent' ? stripStaleConflict(m.text || '') : (m.text || '');
  if (who === 'agent' && !text) return null;
  const whoText = who === 'person' ? ((!m.name || m.name === S.data?.comment_author) ? 'You' : m.name.replace(/^local:/, '')) : (m.name || (who === 'agent' ? 'Agent' : 'Ticket'));
  return h('div.thread-msg', { class: `is-${who}${m.pending ? ' is-sending' : ''}` },
    h('div.msg-meta', h('span.msg-who', { text: whoText }), m.at && h('span.msg-at', { text: fmtTime(m.at), title: fmtFull(m.at) }),
      m.pending && h('span.msg-sending', { text: 'Sending' })), md('div', 'msg-text md', m.text_html, text));
}

export function buildDetailTabs(t) {
  const tabs = [{ key: 'chat', label: 'Chat', body: () => [buildThread(t), btn('button.chat-latest', { 'data-action': 'chat-latest', hidden: true }, h('span', { text: 'Latest' }))] }];
  const checks = buildChecks(t);
  if (checks) {
    const ci = ciEffective(t), mark = ['running', 'passed', 'failed'].includes(ci.state) ? buildCiMark(ci.state) : null;
    tabs.push({ key: 'tests', label: 'Tests', mark, body: () => [checks] });
  }
  return tabs;
}

export function selectThreadTab(key, focus) {
  const root = $('.main-pane');
  const b = root && $(`[data-tab="${key}"]`, root);
  if (!b) return;
  S.tabSelected = key;
  storeSet(KEYS.tab, key);
  syncTabSet($$('[role="tab"]', root), $$('[role="tabpanel"]', root), key, TICKET_TABS, focus);
  const det = $('.detail-pane');
  if (det && S.currentTab) S.tabScroll[`${S.tabTicket || ''}:${S.currentTab}`] = det.scrollTop;
  S.currentTab = key;
  if (det) {
    const saved = S.tabScroll[`${S.tabTicket || ''}:${key}`];
    det.scrollTop = (key === 'chat' && (saved === undefined || S.chatAtBottom)) ? det.scrollHeight : (saved ?? 0);
    syncChatLatest(det);
  }
}

function buildThread(t) {
  const wrap = h('article.detail.thread', { 'data-key': 'thread' });
  const msgs = (Array.isArray(t.messages) ? t.messages : []).slice().sort((a, b) => (Number(a.at) || 0) - (Number(b.at) || 0));
  const first = msgs[0]?.who === 'ticket' ? msgs[0] : null;
  if (first) { const node = buildThreadMessage(first); if (node) wrap.appendChild(node); }
  const rest = first ? msgs.slice(1) : msgs, entries = [];
  const add = (at, prio, node) => entries.push({ at: Number(at) || 0, prio, node });
  for (const m of rest) {
    const node = buildThreadMessage(m);
    if (node) add(m.at, m.who === 'person' ? 0 : 3, node);
  }
  const stats = runStats(t);
  for (const r of Array.from(stats.keys()).sort((a, b) => a - b)) add(stats.get(r).start, 1, buildWorkLine(t, r));
  if (!rest.some((m) => m.who === 'agent' && Number(m.run) === Number(t.run) && stripStaleConflict(m.text || ''))) {
    const reason = t.status === 'no_pr' ? (t.summary || 'No pull request was needed for this ticket.') : '';
    const sumTxt = stripStaleConflict(t.summary || ((t.status === 'stopped' && t.failure) ? t.failure
      : ((t.status === 'queued' || t.status === 'running') ? '' : (statusWord(t.status) + '.'))));
    const parts = [];
    const showSum = t.status !== 'question' && sumTxt && !sameText(sumTxt, t.question)
      && !sameText(sumTxt, reason) && !(t.status === 'failed' && sameText(sumTxt, t.failure));
    const sumHtml = sameText(sumTxt, stripStaleConflict(t.summary || '')) ? t.summary_html : null;
    if (showSum) parts.push(md('div', 'md', sumHtml, sumTxt));
    const out = buildOutcome(t);
    if (out) parts.push(out);
    if (parts.length) add(Number(t.ended_at || 0) || nowSec(), 3,
      h('div.thread-msg.is-agent', h('div.msg-meta', h('span.msg-who', { text: 'Agent' })), h('div.thread-reply', ...parts)));
  }
  entries.sort((a, b) => (a.at - b.at) || (a.prio - b.prio)).forEach((e) => wrap.appendChild(e.node));
  return wrap;
}

function mergeButtonState(t, pending) {
  const n = t.number, branch = baseBranch();
  const base = { cls: 'btn primary merge-btn', icon: 'prOpen', disabled: true, title: 'Merging pull request', action: '' };
  if (isMergingQueue(t)) {
    const cancelling = S.mergeCancelPending.has(n);
    return { ...base, cls: 'btn merge-btn merging-btn', label: cancelling ? 'Merging' : 'Cancel merge', icon: 'merged',
      disabled: cancelling, title: cancelling ? 'Cancelling merge' : 'Cancel merge',
      action: cancelling ? '' : 'merge-cancel', cancelX: !cancelling };
  }
  if (S.mergePending.has(n)) return { ...base, label: 'Merging' };
  if (mergeChecking(t)) return { ...base, cls: 'btn merge-btn checking-btn', label: 'Checking…', title: 'Checking for conflicts…' };
  const hasSha = mergeShaReady(t), canMerge = mergeCanArm(t), conflict = hasMergeConflict(t);
  const title = !hasSha ? 'Ready in a few minutes'
    : canMerge ? (conflict ? `Fix the conflict with ${branch}` : 'Merge this pull request')
    : (conflict ? 'Fix conflict not available' : 'Merge not available');
  return { ...base, label: conflict ? 'Fix conflict' : 'Merge PR', disabled: pending || !canMerge, title,
    action: canMerge ? 'merge' : '' };
}

function headerButton(t, spec, ...kids) {
  return btn({
    class: spec.cls, 'data-key': spec.key, 'data-action': spec.action || null,
    'data-ticket': String(t.number), 'data-focus': spec.focus || spec.key.replace(/-btn$/, '') + '-' + t.number,
    disabled: spec.disabled, title: spec.title || null
  }, ...kids);
}

function buildMergeButton(t, pending) {
  const st = mergeButtonState(t, pending);
  return headerButton(t, { key: 'merge-btn', action: st.action, cls: st.cls, disabled: st.disabled, title: st.title, focus: 'merge-' + t.number },
    icon(st.icon), actionLabel(st.label, st.label),
    st.cancelX && h('span.merge-cancel-x', { 'aria-hidden': 'true' }, icon('x', 12)));
}

function buildCloseButton(t) {
  const n = t.number;
  const pending = S.closePending.has(n) || S.pending.has(n);
  const spec = { key: 'close-btn', cls: 'btn sm quiet close-btn', disabled: pending, focus: 'close-' + n };
  if (!hasOpenPr(t)) {
    return headerButton(t, { ...spec, action: 'close-ticket', title: 'Close' }, actionLabel('Close', 'Close'));
  }
  const hasField = Object.hasOwn(t, 'can_close') && t.can_close != null;
  const canClose = t.can_close === true;
  const title = !hasField ? 'Coming in a few minutes' : canClose ? 'Close the pull request' : 'Closing not available';
  return headerButton(t, { ...spec, action: 'close', disabled: pending || !canClose, title }, actionLabel('Close', 'Close'));
}

export function buildThreadHeader(t) {
  const pending = S.pending.has(t.number);
  const viewPr = safeUrl(t.pr_url);
  const notes = [];
  const note = (cls, text, attrs = {}) => notes.push(h('span.merge-message ' + cls, { ...attrs, text }));
  if (isMergeStatus(t)) {
    const err = S.mergeErrors.get(t.number);
    if (hasMergeConflict(t)) note('merge-note conflict-line', `Conflicts with ${baseBranch()}. Fix it to merge.`);
    else if (err) note('merge-error', err, { role: 'alert' });
    if (mergeShaReady(t) && reviewedSha(t) !== t.head_sha) {
      note('merge-note stale-revision', STALE_REVISION_NOTE, { role: 'status' });
      notes.push(btn('button.btn.sm.quiet.ack-revision-btn', { 'data-key': 'ack-revision',
        'data-action': 'ack-revision', 'data-ticket': String(t.number) }, 'Acknowledge new revision'));
    }
  }
  const rowErr = S.rowErrors.get(t.number);
  if (rowErr) note('merge-error', 'Not cleared: ' + rowErr, { role: 'alert' });
  if (t.status === 'question' && t.can_answer !== true && !safeUrl(t.ticket_url)) notes.push(h('span.outcome-hint', { text: 'Reply in the thread to continue.' }));
  const prLabel = 'View PR' + (t.pr_number ? ' #' + t.pr_number : '');
  const reviewed = reviewedSha(t);
  const acts = [
    isMergeStatus(t) && reviewed && h('span.reviewed-sha', { 'data-key': 'reviewed-sha', title: 'Reviewed commit ' + reviewed, text: 'Reviewed ' + reviewed.slice(0, 7) }),
    !isViewer() && displayGroup(t) === 'needs' && buildCloseButton(t),
    viewPr && extLink(viewPr, 'a.btn.sm.quiet.view-pr-btn', {
      'data-key': 'view-pr-btn', title: prLabel, 'aria-label': prLabel, 'data-focus': 'thread-review'
    }, icon('external', 14), actionLabel('View PR', 'View PR')),
    !isViewer() && t.status === 'closed' && t.can_reopen === true && headerButton(t, {
      key: 'reopen-btn', action: 'reopen', cls: 'btn sm quiet reopen-btn', disabled: pending, title: 'Reopen pull request'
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
  if (t.status === 'closed') return 'Ask for a new PR on ' + n;
  return ['failed', 'stopped', 'no_pr'].includes(t.status) ? `Add a note on ${n} and try again` : 'Add something for ' + n;
}
export function autosizeAnswer(el) {
  if (!el) return;
  el.style.height = 'auto';
  const max = (parseFloat(getComputedStyle(el).lineHeight) || 21) * 8 + 4;
  el.style.height = Math.min(el.scrollHeight, max) + 'px';
  el.style.overflowY = el.scrollHeight > max ? 'auto' : 'hidden';
}

function composerStatusText(t) {
  const st = liveStatus(t);
  const out = st.fixing ? 'Fixing CI' : isMergeStatus(t)
      ? (st.conflict ? `Conflicts with ${st.branch}. Fix it to merge.` : mergeChecking(t) ? 'Checking for conflicts'
        : t.status === 'waiting_ci' ? 'Waiting for CI'
        : ['running', 'passed', 'failed'].includes(st.ci.state) ? st.ci.label : 'Pull request open')
    : st.merging ? 'Merging'
    : ({ question: 'Waiting for you', running: 'Working', queued: 'Queued', failed: 'Failed', stopped: 'Stopped', no_pr: 'Declined' }[t.status]
      || statusWord(t.status) || '');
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

export function buildComposer(t) {
  if (isViewer() || !t || t.status === 'merged') return null;
  const canSend = t.can_answer === true || t.can_message === true, ph = answerPlaceholder(t);
  const ta = h('textarea.answer-input.composer-input', {
    rows: '1', placeholder: ph, 'aria-label': ph, 'data-focus': 'answer-' + t.number, disabled: !canSend, title: canSend ? null : 'Coming soon'
  });
  let draft = getDraft(t.number);
  const lastMine = (Array.isArray(t.messages) ? t.messages : []).slice().reverse().find((m) => m?.who === 'person' && (!m.name || m.name === S.data?.comment_author));
  if (draft && lastMine && draft.trim() === String(lastMine.text || '').trim()) { setDraft(t.number, ''); draft = ''; }
  ta.value = draft;
  const primary = btn('button.composer-send');
  updateComposerPrimary(primary, t, ta.value);
  const gh = safeUrl(t.ticket_url);
  const acts = [
    t.status === 'question' && t.can_answer === true && gh && extLink(gh, 'a.btn.sm.quiet.composer-action.answer-gh-link', {
      title: 'Answer on ' + trackerName(t), 'aria-label': 'Answer on ' + trackerName(t) }, icon('external', 14), actionLabel('Answer on ' + trackerName(t), trackerName(t))),
    t.status === 'question' && t.can_answer !== true && gh && extLink(gh, 'a.btn.sm.quiet.composer-action', {
      'data-focus': 'answer-link' }, h('span', { text: 'Answer in ' + (placeName(gh) || 'the thread') }), icon('arrowRight', 14)),
    t.can_retry && btn('button.btn.sm.quiet.composer-action', {
      'data-action': 'retry', 'data-ticket': String(t.number), title: t.status === 'closed' ? 'Start a new PR' : 'Retry',
      'data-focus': 'retry-' + t.number, disabled: S.pending.has(t.number)
    }, icon('retry', 14), actionLabel(t.status === 'closed' ? 'New PR' : 'Retry', t.status === 'closed' ? 'New PR' : 'Retry'))
  ].filter(Boolean);
  ta.addEventListener('input', () => {
    if (S.selected !== t.number) return;
    setDraft(t.number, ta.value);
    autosizeAnswer(ta);
    if (S.answerErrors.delete(t.number)) removeAnswerErrorNode();
    updateComposerPrimary(primary, findTicket(t.number) || t, ta.value);
  });
  ta.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing && e.keyCode !== 229) { e.preventDefault(); sendAnswer(t.number); }
  });
  const err = S.answerErrors.get(t.number);
  return h('div.thread-composer', { 'data-key': 'composer-' + t.number, 'data-composer-ticket': String(t.number) },
    err && h('p.answer-error.composer-error', { role: 'alert', text: err }),
    h('div.composer-bar.composer-surface', { 'data-composer': String(t.number) }, ta,
      h('div.composer-row', h('div.composer-status', statusIcon(t, false), h('span.composer-status-text', { text: composerStatusText(t) })),
        h('div.composer-actions', ...acts), primary)));
}

export async function sendAnswer(n) {
  if (!S.data || S.answerSending.has(n) || S.selected !== n) return;
  const t = findTicket(n);
  if (!t || (t.can_answer !== true && t.can_message !== true)) return;
  const isAnswer = t.can_answer === true;
  const ta = composerInput(n);
  if (ta && Number(ta.closest('[data-composer]')?.dataset.composer) !== Number(n)) return;
  const text = (ta ? ta.value : getDraft(n)).trim();
  if (!text) return ta?.focus();
  let id = S.answerIds.get(n);
  if (!id) { id = crypto?.randomUUID?.() || `${Date.now()}-${Math.random().toString(16).slice(2)}`; S.answerIds.set(n, id); }
  const snapshot = cloneTicket(t), now = Math.floor(nowSec());
  t.messages = (Array.isArray(t.messages) ? t.messages : []).concat([{ at: now, who: 'person', name: 'You', text, run: Number(t.run) || 0, pending: true, localId: id }]);
  if (isAnswer) Object.assign(t, { group: 'working', status: 'queued', can_answer: false });
  t.updated_at = now;
  S.answerSending.add(n);
  S.answerErrors.delete(n);
  Object.assign(S, { currentTab: 'chat', tabSelected: 'chat', tabTicket: n, chatForceBottom: true, focusAnswerPending: null });
  storeSet(KEYS.tab, 'chat');
  setDraft(n, '');
  if (ta) { ta.value = ''; ta.style.height = 'auto'; }
  renderInbox({ preserve: true });
  composerInput(n)?.focus({ preventScroll: true });
  const params = new URLSearchParams({ csrf: S.data.csrf || '', text, id });
  if (!isAnswer) params.set('number', String(n));
  const res = await postAction(isAnswer ? '/api/answer?t=' + n : '/api/message', params);
  S.answerSending.delete(n);
  const cur = findTicket(n);
  if (res?.ok) {
    S.answerIds.delete(n);
    const sent = cur?.messages?.find((m) => m?.localId === id);
    if (sent) delete sent.pending;
    syncComposerDraft(n, text, { clear: true });
    setSr(`${isAnswer ? 'Answer' : 'Message'} sent for #${n}.`);
    refreshInbox();
    return;
  }
  if (cur) Object.assign(cur, snapshot);
  const restore = !getDraft(n);
  S.answerErrors.set(n, res?.error || 'The server did not answer.');
  refreshInbox();
  if (restore) syncComposerDraft(n, text, { focus: true });
  showToast(`Could not send ${isAnswer ? 'answer' : 'message'} for #${n}. ${res?.error || 'The server did not answer.'}`, 'error');
}
