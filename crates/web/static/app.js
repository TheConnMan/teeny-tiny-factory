/* Teeny Tiny Factory app · plain module, no library, no outside requests */

const SVG_NS = 'http://www.w3.org/2000/svg';
const ICONS = {
  arrowRight: 'M3 8h9.4M8.8 4.2 12.6 8l-3.8 3.8',
  arrowLeft: 'M13 8H3.6M7.2 4.2 3.4 8l3.8 3.8',
  external: 'M6.4 3.2h6.4v6.4M12.8 3.2 6.6 9.4M9.4 3.2H4.2a1 1 0 0 0-1 1v7.6a1 1 0 0 0 1 1h7.6a1 1 0 0 0 1-1V6.6',
  stop: 'M4.5 4.5h7v7h-7z',
  retry: 'M12.8 8a4.8 4.8 0 1 1-1.5-3.5M12.8 2.9v2.8H10',
  check: 'M3 8.5l3.1 3L13 4.5',
  dash: 'M4 8h8',
  x: 'M3.5 3.5l9 9M12.5 3.5l-9 9',
  plus: 'M8 3.5v9M3.5 8h9',
  sliders: 'M2.5 4.5h7M12 4.5h1.5M2.5 8h1.5M6.5 8h7M2.5 11.5h6M11 11.5h2.5',
  play: 'M5 3.6v8.8L12 8z',
  pause: 'M5.2 3.8v8.4M10.8 3.8v8.4',
  search: 'M7 12.2a5.2 5.2 0 1 0 0-10.4 5.2 5.2 0 0 0 0 10.4ZM11 11l3 3'
};
const GROUPS = [
  { key: 'needs', label: 'Needs you' },
  { key: 'working', label: 'Working' },
  { key: 'done', label: 'Done' }
];
const STATUS_WORD = {
  queued: 'queued', running: 'running', question: 'question', no_pr: 'no pr',
  pr_open: 'pr open', merged: 'merged', failed: 'failed', stopped: 'stopped'
};
const WORKFLOW_STEPS = [
  'image: ghcr.io/{repo}-dev   # the sandbox, with your tools in it',
  'setup: npm ci',
  'check: npm test',
  'timeout: 30m',
  'workflow:',
  '  - Check that the ticket is true today and needs a code change',
  '  - Reproduce the problem with a failing test',
  '  - Make the smallest fix',
  "  - Run the check and list anything you couldn't test"
];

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
  etag: null,
  canGoBack: false,
  query: '',
  listScroll: 0,
  clockOffset: 0,
  output: { ticket: null, lines: [], lastSeq: 0, rawOpen: false, autoFollow: true, scrollTop: 0, capped: false, finished: true, finishedFetched: false, streamState: 'idle', newSincePause: false },
  stream: { ticket: null, es: null, fallbackTimer: null, disconnected: false },
  liveFlushPending: false,
  toastTimer: null
};

/* ---------- tiny DOM helpers (textContent only for data) ---------- */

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

function icon(name, size = 14) {
  const svg = document.createElementNS(SVG_NS, 'svg');
  svg.setAttribute('class', 'ico');
  svg.setAttribute('viewBox', '0 0 16 16');
  svg.setAttribute('width', String(size));
  svg.setAttribute('height', String(size));
  svg.setAttribute('aria-hidden', 'true');
  svg.setAttribute('focusable', 'false');
  const path = document.createElementNS(SVG_NS, 'path');
  path.setAttribute('d', ICONS[name] || '');
  path.setAttribute('fill', 'none');
  path.setAttribute('stroke', 'currentColor');
  path.setAttribute('stroke-width', '1.45');
  path.setAttribute('stroke-linecap', 'round');
  path.setAttribute('stroke-linejoin', 'round');
  svg.appendChild(path);
  return svg;
}

function mark(t) {
  const unfinishedPr = t.status === 'pr_open' && !!t.unfinished;
  const word = unfinishedPr ? 'unfinished pr' : (STATUS_WORD[t.status] || t.status || 'unknown');
  return h('span', { class: 'mark' + (unfinishedPr ? ' unfinished' : ''), 'data-state': t.status },
    h('span', { class: 'mark-g' }),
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
    if (/(^|\.)slack\.com$/i.test(host)) return 'Slack';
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

function fmtDay(ts) {
  if (!ts) return '';
  return new Date(ts * 1000).toLocaleDateString('en-GB', { weekday: 'short', day: 'numeric', month: 'short' }).replace(/,/g, '').toLowerCase();
}

function fmtAge(ts) {
  if (!ts) return '';
  const diff = Math.max(0, Math.floor(Date.now() / 1000) - ts);
  if (diff < 60) return 'now';
  if (diff < 3600) return Math.floor(diff / 60) + 'm';
  if (diff < 86400) return Math.floor(diff / 3600) + 'h';
  return Math.floor(diff / 86400) + 'd';
}

function fmtAgeLong(ts) {
  if (!ts) return '';
  const diff = Math.max(0, Math.floor(Date.now() / 1000) - ts);
  if (diff < 60) return 'just now';
  if (diff < 3600) return Math.floor(diff / 60) + 'm ago';
  if (diff < 86400) return Math.floor(diff / 3600) + 'h ago';
  return Math.floor(diff / 86400) + 'd ago';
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
  for (const nt of changed) {
    if (!nt || nt.number === undefined) continue;

    const idx = S.data.tickets.findIndex((x) => x.number === nt.number);
    if (idx >= 0) {
      if (nt.number === S.selected) selectedChanged = { before: S.data.tickets[idx].status, after: nt.status, number: nt.number, summary: nt.summary };
      S.data.tickets[idx] = nt;
    } else {
      S.data.tickets.push(nt);
    }
  }
  S.data.now = Math.floor(nowSec());
  if (S.selected === null) S.selected = pickDefault();
  updateChrome();
  if (S.route === 'inbox') renderInbox({ preserve: true });
  if (selectedChanged && selectedChanged.before !== selectedChanged.after) {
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
    const changed = mergeOutputLines(raw);
    if (!changed) return;
    if (S.output.finished && !isFallback) {
      renderInbox({ preserve: true });
    } else {
      scheduleLiveFlush();
    }
  } catch {}
}

function buildStepRow(ln) {
  const kind = String(ln.kind || 'raw');
  return h('div', { class: 'live-step', 'data-kind': kind },
    h('span', { class: 'step-kind', text: kind }),
    h('span', { class: 'step-text', text: stripAnsi(ln.text) })
  );
}

function buildRawRow(ln) {
  return h('div', { class: 'raw-line' },
    h('span', { class: 'raw-at', text: fmtTime(ln.at) }),
    h('span', { class: 'raw-kind', text: String(ln.kind || 'raw') }),
    h('span', { class: 'raw-text', text: stripAnsi(ln.text) })
  );
}

function fillLiveBoxes(stepsBox, rawBox, lines) {
  if (stepsBox) {
    const steps = lines.filter((l) => l.kind !== 'raw');
    stepsBox.replaceChildren();
    if (!steps.length) {
      stepsBox.appendChild(h('p', { class: 'live-empty', text: lines.length ? 'No readable steps yet. Raw output is behind the toggle.' : 'Waiting for the first step…' }));
    } else {
      const frag = document.createDocumentFragment();
      for (const ln of steps) frag.appendChild(buildStepRow(ln));
      stepsBox.appendChild(frag);
    }
  }
  if (rawBox) {
    rawBox.replaceChildren();
    if (!lines.length) rawBox.appendChild(h('p', { class: 'live-empty', text: 'No output yet.' }));
    else {
      const frag = document.createDocumentFragment();
      for (const ln of lines) frag.appendChild(buildRawRow(ln));
      rawBox.appendChild(frag);
    }
  }
}

function buildLivePanel(t) {
  const out = S.output;
  if (out.ticket !== t.number) return null;
  const active = isActiveTicket(t);
  if (!active && !out.lines.length) return null;
  const stepsCount = out.lines.filter((l) => l.kind !== 'raw').length;
  const head = h('div', { class: 'live-head' },
    h('div', { class: 'live-title' },
      active ? h('span', { class: 'live-dot' + (out.streamState === 'live' ? '' : ' is-quiet') }) : null,
      h('span', { text: 'Steps' }),
      h('span', { class: 'live-count', text: String(stepsCount) })
    ),
    h('button', {
      class: 'btn quiet sm live-raw-toggle', type: 'button', 'data-action': 'toggle-raw',
      'aria-pressed': out.rawOpen ? 'true' : 'false', 'data-focus': 'raw-toggle'
    }, h('span', { text: out.rawOpen ? 'Show steps' : 'Show raw log' }))
  );
  const cap = h('div', { class: 'live-cap', hidden: !out.capped },
    h('span', { class: 'mark', 'data-state': 'stopped' }, h('span', { class: 'mark-g' }), h('span', { class: 'mark-w', text: 'cap' })),
    h('span', { text: 'Output cap reached. The rest was left out.' })
  );
  const stepsBox = h('div', { class: 'live-steps', hidden: out.rawOpen });
  const rawBox = h('div', { class: 'live-raw', hidden: !out.rawOpen });
  fillLiveBoxes(stepsBox, rawBox, out.lines);
  const viewport = h('div', { class: 'live-viewport', 'data-live-viewport': '' }, stepsBox, rawBox);
  const newest = h('button', {
    class: 'btn quiet sm live-new', type: 'button', 'data-action': 'live-newest',
    hidden: !(out.newSincePause && !out.autoFollow)
  }, h('span', { text: 'New lines' }));

  if (!active) {
    const body = h('div', { class: 'live-body' }, head, cap, viewport, newest);
    return h('details', { class: 'live-fold', 'data-live-finished': '' },
      h('summary', null,
        h('span', { text: 'Steps' }),
        h('span', { class: 'count', text: String(stepsCount) }),
        h('span', { class: 'live-fold-lines', text: out.lines.length + ' lines' })
      ),
      body
    );
  }
  return h('section', {
    class: 'live-panel', 'data-live-panel': '', 'data-stream-state': out.streamState, 'aria-label': 'Live steps'
  }, head, cap, viewport, newest);
}

function updateLivePanelDom() {
  const panel = document.querySelector('[data-live-panel], [data-live-finished]');
  if (!panel || !S.output || S.output.ticket === null) return;
  const out = S.output;
  const stepsBox = panel.querySelector('.live-steps');
  const rawBox = panel.querySelector('.live-raw');
  const viewport = panel.querySelector('.live-viewport');
  const oldTop = viewport ? viewport.scrollTop : 0;
  const wasAtBottom = out.autoFollow;
  fillLiveBoxes(stepsBox, rawBox, out.lines);
  if (stepsBox) stepsBox.hidden = out.rawOpen;
  if (rawBox) rawBox.hidden = !out.rawOpen;
  const count = panel.querySelector('.live-count');
  if (count) count.textContent = String(out.lines.filter((l) => l.kind !== 'raw').length);
  const btn = panel.querySelector('.live-raw-toggle');
  if (btn) {
    btn.setAttribute('aria-pressed', out.rawOpen ? 'true' : 'false');
    const sp = btn.querySelector('span');
    if (sp) sp.textContent = out.rawOpen ? 'Show steps' : 'Show raw log';
  }
  const cap = panel.querySelector('.live-cap');
  if (cap) cap.hidden = !out.capped;
  const newest = panel.querySelector('.live-new');
  if (newest) newest.hidden = !(out.newSincePause && !out.autoFollow);
  const dot = panel.querySelector('.live-title .live-dot');
  if (dot) dot.classList.toggle('is-quiet', out.streamState !== 'live');
  if (panel.matches('[data-live-panel]')) panel.setAttribute('data-stream-state', out.streamState);
  if (viewport) {
    viewport.scrollTop = wasAtBottom ? viewport.scrollHeight : oldTop;
    out.scrollTop = viewport.scrollTop;
  }
}

function nowSec() {
  return Date.now() / 1000 + (S.clockOffset || 0);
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
  const list = Array.isArray(t.stages) ? t.stages.filter(st => st.started_at > 0).sort((a, b) => a.started_at - b.started_at) : [];
  for (const st of list) {
    if (st && st.stage && map[st.stage] === undefined) map[st.stage] = Number(st.started_at);
  }
  return { map, list };
}

function computeTracker(t) {
  const now = nowSec();
  const { map, list } = stageMap(t);
  const status = t.status;
  const running = status === 'running';
  const queued = status === 'queued';
  const terminal = ['question', 'pr_open', 'merged', 'no_pr', 'failed', 'stopped'].includes(status);
  const stoppedEarly = status === 'failed' || status === 'stopped';
  const created = Number(t.created_at || 0);
  const ended = Number(t.ended_at || 0);
  const firstStage = list.length ? Number(list[0].started_at) : 0;
  const steps = [];

  // Queued
  {
    let state = 'pending';
    let sub = '';
    let liveSince = null;
    if (!created) state = 'unknown';
    else if (queued) { state = 'live'; liveSince = created; }
    else {
      state = 'done';
      const end = t.started_at || firstStage || ended;
      if (end) sub = fmtDuration(Math.max(0, end - created));
    }
    steps.push({ key: 'queued', label: 'Queued', short: 'queued', state, tone: 'ok', sub, liveSince });
  }

  // Planning / Working / Checking
  STAGE_ORDER.forEach((stage, idx) => {
    const meta = STAGE_STEPS[idx + 1];
    const start = map[stage];
    const laterExists = list.some((st) => STAGE_ORDER.indexOf(st.stage) > idx);
    let state = 'pending';
    let sub = '';
    let tone = 'ok';
    let liveSince = null;
    if (start !== undefined) {
      const nextStarts = list.filter((st) => STAGE_ORDER.indexOf(st.stage) > idx && Number(st.started_at) >= start);
      const nextStart = nextStarts.length ? Math.min(...nextStarts.map((st) => Number(st.started_at))) : 0;
      const isLast = list.length && list[list.length - 1].stage === stage;
      if (running && isLast) {
        state = 'live'; tone = 'accent'; liveSince = start;
      } else if (stoppedEarly && isLast) {
        state = status === 'failed' ? 'failed' : 'stopped';
        tone = status === 'failed' ? 'bad' : 'warn';
        if (ended) sub = fmtDuration(Math.max(0, ended - start));
      } else {
        state = 'done'; tone = 'ok';
        const end = nextStart || ended;
        if (end) sub = fmtDuration(Math.max(0, end - start));
      }
    } else if (laterExists) {
      state = 'unknown'; tone = 'warn'; sub = 'unknown';
    } else if (terminal) {
      state = 'unknown'; tone = 'warn'; sub = 'unknown';
    } else if (running && list.length === 0 && idx === 0) {
      state = 'unknown'; tone = 'warn'; sub = 'unknown';
    } else {
      state = 'pending'; tone = 'muted';
    }
    steps.push({ key: stage, label: meta.label, short: meta.short, state, tone, sub, liveSince });
  });

  // Ending
  {
    let label = 'Result';
    let short = 'result';
    let state = 'pending';
    let tone = 'muted';
    let sub = '';
    let liveSince = null;
    if (status === 'pr_open' || status === 'merged') {
      label = 'PR'; short = 'pr'; state = 'done';
      tone = t.unfinished ? 'warn' : 'ok';
      sub = t.unfinished ? 'unfinished' : (status === 'merged' ? 'merged' : 'ready');
    } else if (status === 'question') {
      label = 'Question'; short = 'question'; state = 'done'; tone = 'warn'; sub = 'asked';
    } else if (status === 'no_pr') {
      label = 'No PR'; short = 'no pr'; state = 'done'; tone = 'ok'; sub = 'intended';
    } else if (status === 'failed') {
      label = 'Failed'; short = 'failed'; state = 'failed'; tone = 'bad'; sub = '';
    } else if (status === 'stopped') {
      label = 'Stopped'; short = 'stopped'; state = 'stopped'; tone = 'warn'; sub = '';
    } else if (queued) {
      label = 'Result'; state = 'pending'; tone = 'muted';
    } else {
      label = 'Result'; state = 'pending'; tone = 'muted';
    }
    steps.push({ key: 'ending', label, short, state, tone, sub, liveSince });
  }

  const liveStep = steps.find((st) => st.state === 'live');
  return { steps, liveStep };
}

function buildTracker(t) {
  const info = computeTracker(t);
  const statusMark = t.status === 'running'
    ? h('span', { class: 'mark live-mark', 'data-state': 'live' }, h('span', { class: 'mark-g' }), h('span', { class: 'mark-w', text: 'live' }))
    : mark(t);
  const list = h('ol', { class: 'tracker-steps' });
  for (const st of info.steps) {
    const sub = h('div', { class: 'tracker-sub' });
    if (st.state === 'live') {
      sub.appendChild(h('span', { class: 't-live', text: 'live · ' }));
      sub.appendChild(h('span', { class: 'tracker-time', 'data-live-since': String(st.liveSince), text: fmtDuration(Math.max(0, nowSec() - st.liveSince)) }));
    } else if (st.state === 'unknown') {
      sub.appendChild(h('span', { class: 't-unknown', text: 'unknown' }));
    } else if (st.state === 'failed') {
      if (st.key !== 'ending') {
        sub.appendChild(h('span', { class: 't-state', text: st.sub ? 'failed · ' : 'failed' }));
        if (st.sub) sub.appendChild(h('span', { class: 'tracker-time', text: st.sub }));
      }
    } else if (st.state === 'stopped') {
      if (st.key !== 'ending') {
        sub.appendChild(h('span', { class: 't-state', text: st.sub ? 'stopped · ' : 'stopped' }));
        if (st.sub) sub.appendChild(h('span', { class: 'tracker-time', text: st.sub }));
      }
    } else if (st.state === 'done' && st.sub) {
      sub.appendChild(h('span', { class: 'tracker-time', text: st.sub }));
    } else if (st.sub) {
      sub.appendChild(h('span', { class: 'tracker-time', text: st.sub }));
    }
    if (st.key === 'ending' && t.ended_at) sub.appendChild(h('div', { text: fmtTime(t.ended_at) }));
    const li = h('li', {
      class: 'tracker-step', 'data-step': st.key, 'data-state': st.state, 'data-tone': st.tone,
      'aria-current': st.state === 'live' ? 'step' : null
    },
      h('span', { class: 'tracker-node', 'aria-hidden': 'true' }),
      h('div', { class: 'tracker-label', text: st.label }),
      sub
    );
    list.appendChild(li);
  }
  return h('section', { class: 'tracker', 'data-tracker': '', 'aria-label': 'Progress' },
    h('div', { class: 'tracker-head' },
      h('span', { class: 'tracker-k', text: 'Progress' }),
      statusMark
    ),
    list
  );
}

function buildRowTracker(t) {
  const info = computeTracker(t);
  const stages = info.steps.slice(0, 4);
  const wrap = h('span', { class: 'row-track', 'aria-hidden': 'true' });
  for (const st of stages) {
    wrap.appendChild(h('i', { class: 'tick', 'data-state': st.state, 'data-tone': st.tone }));
  }
  const live = info.liveStep;
  if (live) {
    wrap.appendChild(h('span', {
      class: 'row-track-text',
      'data-live-since': String(live.liveSince),
      'data-live-label': live.short,
      text: live.short + ' · ' + fmtDuration(Math.max(0, nowSec() - live.liveSince))
    }));
  } else if (t.status === 'running' || t.status === 'queued') {
    const unknown = stages.find((st) => st.state === 'unknown');
    wrap.appendChild(h('span', { class: 'row-track-text', text: unknown ? unknown.short + ' unknown' : t.status }));
  }
  return wrap;
}

function tickLive() {
  const now = nowSec();
  document.querySelectorAll('[data-live-since]').forEach((el) => {
    const since = Number(el.dataset.liveSince);
    const dur = fmtDuration(Math.max(0, now - since));
    if (el.dataset.liveLabel) el.textContent = el.dataset.liveLabel + ' · ' + dur;
    else el.textContent = dur;
  });
}

/* ---------- derived data ---------- */

function counts(tickets) {
  const c = { needs: 0, working: 0, done: 0, running: 0, queued: 0 };
  for (const t of tickets) {
    if (c[t.group] !== undefined) c[t.group] += 1;
    if (t.status === 'running') c.running += 1;
    if (t.status === 'queued') c.queued += 1;
  }
  return c;
}

function findTicket(n) {
  if (!S.data || n === null || n === undefined) return null;
  return S.data.tickets.find((t) => t.number === Number(n)) || null;
}

function visibleTickets() {
  if (!S.data) return [];
  const all = S.data.tickets;
  let list = S.filter === 'all' ? all : all.filter((t) => t.group === S.filter);
  const q = S.query.trim().toLowerCase().replace(/^#/, '');
  if (q) {
    list = list.filter((t) => String(t.number).includes(q) || String(t.title || '').toLowerCase().includes(q));
  }
  const out = [];
  for (const g of GROUPS) {
    for (const t of list) if (t.group === g.key) out.push(t);
  }
  for (const t of list) if (!GROUPS.some((g) => g.key === t.group)) out.push(t);
  return out;
}

function pickDefault() {
  const all = S.data ? S.data.tickets : [];
  const need = all.find((t) => t.group === 'needs');
  return need ? need.number : (all[0] ? all[0].number : null);
}

function isMobile() {
  return window.matchMedia('(max-width: 859px)').matches;
}

function setText(sel, text) {
  document.querySelectorAll(sel).forEach((el) => { el.textContent = text; });
}

function updateChrome() {
  const d = S.data;
  if (!d) return;
  setText('[data-repo]', d.repo || '');
  document.querySelectorAll('input[name="csrf"]').forEach((el) => { el.value = d.csrf || ''; });
  updateNav();
  const pill = document.querySelector('.pill');
  const live = counts(d.tickets).running;
  pill.textContent = d.paused ? 'Paused' : live ? 'Live' : 'Idle';
  pill.className = 'pill' + (d.paused ? ' hold' : live ? ' live' : '');
  const pause = document.querySelector('[data-action="pause"]');
  pause.disabled = S.pausePending;
  pause.textContent = d.paused ? 'Resume' : 'Pause';
  document.querySelector('.logout-form').hidden = S.route !== 'admin';
}

function updateNav() {
  const onInbox = S.route === 'inbox';
  document.querySelectorAll('[data-nav-filter]').forEach((btn) => {
    const on = onInbox && (S.filter === 'needs' ? 'all' : S.filter) === btn.dataset.navFilter;
    btn.classList.toggle('is-on', on);
    if (on) btn.setAttribute('aria-current', 'page'); else btn.removeAttribute('aria-current');
  });
  document.querySelectorAll('.nav-i[data-go="admin"]').forEach((a) => {
    const on = !onInbox;
    a.classList.toggle('is-on', on && a.classList.contains('nav-i'));
    if (on) a.setAttribute('aria-current', 'page'); else a.removeAttribute('aria-current');
  });
}

function updateDocTitle() {
  if (S.route === 'admin') { document.title = 'Admin · Teeny Tiny Factory'; return; }
  const t = S.selected !== null ? findTicket(S.selected) : null;
  if (S.detailOpen && t) document.title = '#' + t.number + ' ' + (t.title || '') + ' · Teeny Tiny Factory';
  else document.title = 'Decision inbox · Teeny Tiny Factory';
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
    S.data = json;
    if (typeof json.now === 'number') S.clockOffset = json.now - Date.now() / 1000;
    if (prev && !initial) announceChange(prev, json);
    updateChrome();
    if (S.route === 'inbox') {
      if (S.selected === null || (!findTicket(S.selected) && !S.missingTicket)) S.selected = pickDefault();
      if (!initial) renderInbox({ preserve: true });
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
  if (a.needs !== b.needs || a.working !== b.working || a.done !== b.done || prev.paused !== next.paused) {
    setSr('Inbox updated. ' + b.needs + ' need you, ' + b.working + ' working, ' + b.done + ' done.' + (next.paused ? ' New work is paused.' : ''));
  }
}

/* ---------- inbox rendering ---------- */

function kpiCell(k, v, caption, live) {
  return h('div', { class: 'kpi' + (live ? ' live' : '') },
    h('div', { class: 'kpi-k', text: k }),
    h('div', { class: 'kpi-v', text: v }),
    h('div', { class: 'kpi-c', text: caption })
  );
}

function buildKpis() {
  const tickets = S.data.tickets;
  const c = counts(tickets);
  const known = tickets.filter((t) => t.cost_usd !== null && t.cost_usd !== undefined && typeof t.cost_usd === 'number');
  const spend = known.reduce((sum, t) => sum + t.cost_usd, 0);
  return h('section', { class: 'kpis', 'aria-label': 'Inbox summary' },
    kpiCell('Needs you', String(c.needs), c.needs ? 'waiting on you' : 'nothing waiting', false),
    kpiCell('Working', String(c.working), c.running + ' running · ' + c.queued + ' queued', c.running > 0),
    kpiCell('Done', String(c.done), c.done ? 'finished tickets' : 'nothing finished', false),
    kpiCell('Spend', known.length ? fmtCost(spend) : 'n/a', known.length ? known.length + ' of ' + tickets.length + ' reported cost' : 'no cost reported yet', false)
  );
}

function buildInboxHeader() {
  return h('header', { class: 'page-head inbox-head' },
    h('div', { class: 'head-text' },
      h('div', { class: 'crumb', text: S.data.repo + ' · ' + fmtDay(S.data.now) }),
      h('h1', { text: 'Decision inbox' })
    )
  );
}

function buildSearchHead() {
  const wrap = h('div', { class: 'search-wrap' },
    h('span', { class: 'search-ico' }, icon('search', 13)),
    h('input', {
      class: 'search-in', type: 'search', placeholder: 'Filter by number or title',
      'aria-label': 'Filter tickets by number or title', 'data-focus': 'list-search',
      value: S.query, autocomplete: 'off', spellcheck: 'false'
    })
  );
  const head = h('div', { class: 'list-head' }, h('div', { class: 'list-search', role: 'search' }, wrap));
  const needs = S.filter === 'needs';
  head.firstChild.appendChild(h('button', {
    class: 'btn sm needs-filter', 'data-filter': needs ? 'all' : 'needs',
    'data-focus': 'needs-filter', 'aria-pressed': String(needs), text: 'Needs you'
  }));
  return head;
}

function buildRow(t) {
  const rowText = (t.group === 'needs' && t.next && t.next.text) ? t.next.text : (t.summary || (t.status === 'stopped' && t.failure ? t.failure : ''));
  const main = h('span', { class: 'row-main' },
    h('span', { class: 'row-t', text: t.title || '(untitled)', title: t.title || '' }),
    h('span', { class: 'row-sub' },
      mark(t),
      (() => { const el = h('span', { class: 'row-sum', title: rowText }); el.appendChild(mdInline(rowText, { allowLinks: false })); return el; })()
    )
  );
  if (t.group === 'working') main.appendChild(buildRowTracker(t));
  return h('a', {
    class: 'row' + (t.group === 'needs' ? ' needs' : ''),
    href: '/t/' + t.number,
    'data-ticket': String(t.number),
    'data-group': t.group,
    'data-focus': 'row-' + t.number,
    'aria-current': S.selected === t.number ? 'true' : null
  },
    h('span', { class: 'row-n', text: '#' + t.number }),
    main,
    h('span', { class: 'row-side' },
      h('span', { class: 'row-cost', text: t.cost_usd === null || t.cost_usd === undefined ? '' : fmtCost(t.cost_usd) }),
      h('span', { class: 'row-age', text: fmtAge(t.updated_at), title: fmtFull(t.updated_at), 'data-age-at': String(t.updated_at) })
    )
  );
}

function buildEmptyList() {
  if (!S.data.tickets.length) {
    return h('div', { class: 'empty' },
      h('span', { class: 'empty-k', text: 'Inbox' }),
      h('span', { class: 'empty-v', text: '0' }),
      h('span', { class: 'empty-rule' }),
      h('p', { text: 'Nothing needs you. New work appears here when a ticket gets the label.' })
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
  if (!S.data.tickets.length) {
    return h('div', { class: 'detail-empty' },
      h('h2', { text: 'Nothing needs you.' }),
      h('p', { text: 'Give a ticket the label and the work starts. If the agent needs a decision, the question lands here with a recommendation.' })
    );
  }
  return h('div', { class: 'detail-empty' },
    h('span', { class: 'empty-k', text: 'Detail' }),
    h('h2', { text: 'No ticket selected.' }),
    h('p', { text: 'Pick a ticket from the list to see what happened.' })
  );
}

function linkBtn(href, label, primary, focus) {
  return h('a', {
    class: 'btn' + (primary ? ' primary' : ''),
    href, target: '_blank', rel: 'noopener noreferrer',
    'data-focus': focus || null
  }, h('span', { text: label }), icon('external'));
}

function buildNextStep(t) {
  if (t.group !== 'needs' || !t.next || !t.next.action || t.next.action === 'none') return null;
  const pending = S.pending.has(t.number);
  const action = t.next.action;
  const sec = h('section', { class: 'next-step', 'data-next': action, 'aria-label': 'Next step' });
  sec.appendChild(mdEl('div', 'next-text', t.next.text || t.summary || '', false));
  const acts = h('div', { class: 'next-actions' });
  if (action === 'review') {
    const href = safeUrl(t.next.url) || safeUrl(t.pr_url);
    if (href) acts.appendChild(linkBtn(href, 'Review PR' + (t.pr_number ? ' #' + t.pr_number : ''), true, 'next-primary'));
    else acts.appendChild(h('span', { class: 'outcome-hint', text: 'Open the pull request to review it.' }));
  } else if (action === 'answer') {
    const ticket = safeUrl(t.ticket_url);
    const thread = safeUrl(t.thread_url) || (t.next.url !== ticket && safeUrl(t.next.url));
    const primary = thread || ticket;
    if (thread) {
      acts.appendChild(h('a', {
        class: 'btn primary', href: thread, target: '_blank', rel: 'noopener noreferrer', 'data-focus': 'next-primary'
      }, h('span', { text: 'Answer in ' + (placeName(thread) || 'the thread') }), icon('arrowRight')));
    } else if (ticket) {
      acts.appendChild(h('a', {
        class: 'btn primary', href: ticket, target: '_blank', rel: 'noopener noreferrer', 'data-focus': 'next-primary'
      }, h('span', { text: 'Answer on ' + (placeName(ticket) || 'the ticket') }), icon('arrowRight')));
    }
    if (thread && ticket) {
      acts.appendChild(h('a', {
        class: 'text-link', href: ticket, target: '_blank', rel: 'noopener noreferrer', 'data-focus': 'answer-github'
      }, h('span', { text: 'Answer on ' + (placeName(ticket) || 'the ticket') }), icon('external', 12)));
    }
    if (!primary) acts.appendChild(h('span', { class: 'outcome-hint', text: 'Reply in the thread to continue.' }));
  } else if (action === 'retry') {
    acts.appendChild(h('button', {
      class: 'btn primary', type: 'button', 'data-action': 'retry', 'data-ticket': String(t.number),
      'data-focus': 'retry-' + t.number, disabled: pending
    }, icon('retry'), h('span', { text: pending ? 'Retrying…' : 'Retry' })));
  }
  if (t.can_run_ci && (t.status === 'pr_open' || t.ci === 'not_run')) {
    acts.appendChild(h('button', {
      class: 'btn quiet run-ci-btn', type: 'button', 'data-action': 'run-ci', 'data-ticket': String(t.number),
      'data-focus': 'run-ci-' + t.number, disabled: pending
    }, h('span', { text: pending ? 'Allowing…' : 'Run CI' })));
  }
  if (t.can_dismiss) {
    acts.appendChild(h('button', {
      class: 'btn quiet clear-btn', type: 'button', 'data-action': 'dismiss', 'data-ticket': String(t.number),
      'data-focus': 'clear-' + t.number, disabled: pending
    }, h('span', { text: pending ? 'Clearing…' : 'Clear' })));
  }
  sec.appendChild(acts);
  if (t.status === 'pr_open') {
    if (t.ci === 'not_run' && t.can_run_ci) {
      sec.appendChild(h('p', { class: 'ci-note', text: "CI has not run. It starts when you allow it, because it can reach this repo's secrets." }));
    } else if (t.ci === 'requested') {
      sec.appendChild(h('p', { class: 'ci-note ci-requested', text: 'CI requested. The service will start it shortly.' }));
    } else if (t.ci === 'allowed') {
      sec.appendChild(h('p', { class: 'ci-note', text: 'CI is allowed to run for this PR.' }));
    }
  }
  return sec;
}

function buildDetailActions(t) {
  const acts = [];
  const pending = S.pending.has(t.number);
  const pr = safeUrl(t.pr_url);
  const ticket = safeUrl(t.ticket_url);
  const hasNext = !!(t.group === 'needs' && t.next && t.next.action && t.next.action !== 'none');
  let hasPrimary = hasNext;

  if (t.group !== 'needs') {
    if (t.status === 'pr_open' && pr) {
      acts.push(linkBtn(pr, 'Open PR' + (t.pr_number ? ' #' + t.pr_number : ''), true, 'open-pr'));
      hasPrimary = true;
    }
    if (t.status === 'no_pr' && ticket) {
      acts.push(linkBtn(ticket, 'Open ticket #' + t.number, true, 'open-ticket'));
      hasPrimary = true;
    }
    if (t.status === 'merged' && pr) {
      acts.push(linkBtn(pr, 'Open PR' + (t.pr_number ? ' #' + t.pr_number : ''), false, 'open-pr'));
    }
  }
  if (t.can_retry && !(hasNext && t.next.action === 'retry')) {
    const primary = !hasPrimary && (t.status === 'failed' || t.status === 'stopped');
    if (primary) hasPrimary = true;
    acts.push(h('button', {
      class: 'btn' + (primary ? ' primary' : ''), type: 'button',
      'data-action': 'retry', 'data-ticket': String(t.number), 'data-focus': 'retry-' + t.number,
      disabled: pending
    }, icon('retry'), h('span', { text: pending ? 'Retrying…' : 'Retry' })));
  }
  if (t.can_dismiss && !(hasNext && t.can_dismiss)) {
    acts.push(h('button', {
      class: 'btn quiet clear-btn', type: 'button', 'data-action': 'dismiss', 'data-ticket': String(t.number),
      'data-focus': 'clear-' + t.number, disabled: pending
    }, h('span', { text: pending ? 'Clearing…' : 'Clear' })));
  }
  if (t.can_stop) {
    acts.push(h('button', {
      class: 'btn danger', type: 'button',
      'data-action': 'stop', 'data-ticket': String(t.number), 'data-focus': 'stop-' + t.number,
      disabled: pending
    }, icon('stop'), h('span', { text: pending ? 'Stopping…' : 'Stop' })));
  }
  return acts;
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
    if (t.evidence) {
      box.appendChild(h('div', { class: 'sub-block' },
        h('div', { class: 'outcome-label', text: 'Evidence' }),
        mdEl('div', 'md', t.evidence, true)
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
      mdEl('div', 'md', t.failure || 'The run stopped before it produced a usable result.', true)
    );
  }
  if (t.status === 'stopped' && t.failure) {
    return h('section', { class: 'outcome stopped', 'aria-label': 'Stopped' },
      h('div', { class: 'outcome-label warn', text: 'Stopped' }),
      mdEl('div', 'md', t.failure, true)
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

function buildPlan(t) {
  let raw = t.plan;
  if (Array.isArray(raw)) raw = raw.join('\n');
  raw = String(raw || '');
  if (!raw.trim()) return null;
  raw = raw.replace(/^\s*#\s+Plan\s*\n/i, '');
  const lineCount = raw.split('\n').filter((l) => l.trim()).length;
  const isLong = raw.length > 420 || lineCount > 9;
  const bodyId = 'plan-body-' + t.number;
  const expanded = document.getElementById(bodyId)?.classList.contains('is-open');
  const body = mdEl('div', 'md plan-body' + (expanded ? ' is-open' : isLong ? ' is-folded' : ''), raw, true);
  body.id = bodyId;
  const sec = h('section', { class: 'sec plan-sec', 'aria-label': 'Plan' },
    h('h3', { class: 'sec-label' }, h('span', { text: 'Plan' }), isLong ? h('span', { class: 'count', text: lineCount + ' lines' }) : null)
  );
  sec.appendChild(body);
  if (isLong) {
    sec.appendChild(h('button', {
      class: 'btn quiet plan-fold', type: 'button', 'data-action': 'toggle-plan',
      'aria-expanded': String(!!expanded), 'aria-controls': bodyId, 'data-focus': 'plan-toggle-' + t.number
    }, h('span', { text: expanded ? 'Show less' : 'Show the whole plan' })));
  }
  return sec;
}

function buildChecks(t) {
  const tested = Array.isArray(t.tested) ? t.tested : [];
  const untested = Array.isArray(t.untested) ? t.untested : [];
  if (!tested.length && !untested.length) return null;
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
  return h('section', { class: 'sec', 'aria-label': 'Tests' }, wrap);
}

function buildDecisions(t) {
  const items = Array.isArray(t.decisions) ? t.decisions : [];
  if (!items.length) return null;
  const ul = h('ul', { class: 'decisions' });
  for (const item of items) { const sp = h('span'); sp.appendChild(mdInline(item)); ul.appendChild(h('li', null, sp)); }
  return h('section', { class: 'sec', 'aria-label': 'Decisions made' },
    h('h3', { class: 'sec-label' }, h('span', { text: 'Decisions made' }), h('span', { class: 'count', text: String(items.length) })),
    ul
  );
}

function buildTimeline(t) {
  const items = Array.isArray(t.timeline) ? t.timeline.slice().sort((a, b) => a.at - b.at) : [];
  if (!items.length) return null;
  const ol = h('ol', { class: 'timeline' });
  for (const ev of items) {
    ol.appendChild(h('li', null,
      h('time', { datetime: ev.at ? new Date(ev.at * 1000).toISOString() : null, title: fmtFull(ev.at), text: fmtTime(ev.at) }),
      h('span', { class: 'tl-mark', 'aria-hidden': 'true' }),
      (() => { const sp = h('span', { class: 'tl-text' }); sp.appendChild(mdInline(ev.text)); return sp; })()
    ));
  }
  return h('section', { class: 'sec', 'aria-label': 'History' },
    h('h3', { class: 'sec-label' }, h('span', { text: 'History' }), h('span', { class: 'count', text: String(items.length) })),
    ol
  );
}

function buildMeta(t) {
  const models = Array.isArray(t.models) ? t.models : [];
  const chips = h('div', { class: 'chips' });
  if (models.length) {
    for (const m of models) chips.appendChild(h('span', { class: 'chip', text: m }));
  } else {
    chips.appendChild(h('span', { class: 'meta-v', text: 'none recorded' }));
  }
  const meta = h('section', { class: 'sec', 'aria-label': 'Ticket details' },
    h('h3', { class: 'sec-label', text: 'Details' }),
    h('div', { class: 'meta-grid' },
      h('div', { class: 'meta-item' },
        h('div', { class: 'meta-k', text: 'Ticket' }),
        h('div', { class: 'meta-v', text: '#' + t.number })
      ),
      h('div', { class: 'meta-item' },
        h('div', { class: 'meta-k', text: 'Cost' }),
        h('div', { class: 'meta-v', text: t.cost_usd === null || t.cost_usd === undefined ? 'unknown' : fmtCost(t.cost_usd) })
      ),
      h('div', { class: 'meta-item' },
        h('div', { class: 'meta-k', text: 'Run' }),
        h('div', { class: 'meta-v', text: 'run ' + t.run })
      ),
      h('div', { class: 'meta-item' },
        h('div', { class: 'meta-k', text: 'Updated' }),
        h('div', { class: 'meta-v', text: t.updated_at ? fmtTime(t.updated_at) + ' · ' + fmtAgeLong(t.updated_at) : '' })
      ),
      h('div', { class: 'meta-item wide' },
        h('div', { class: 'meta-k', text: 'Models' }),
        chips
      )
    )
  );
  return meta;
}

function buildDetailLinks(t) {
  const links = h('div', { class: 'det-links' });
  const ticket = safeUrl(t.ticket_url);
  const pr = safeUrl(t.pr_url);
  const thread = safeUrl(t.thread_url);
  if (ticket) {
    links.appendChild(h('a', { class: 'text-link', href: ticket, target: '_blank', rel: 'noopener noreferrer' },
      h('span', { text: (placeName(ticket) || 'Ticket') + ' ticket #' + t.number }), icon('external', 12)));
  }
  if (pr) {
    links.appendChild(h('a', { class: 'text-link', href: pr, target: '_blank', rel: 'noopener noreferrer' },
      h('span', { text: (placeName(pr) || 'PR') + ' PR' + (t.pr_number ? ' #' + t.pr_number : '') }), icon('external', 12)));
  }
  if (thread) {
    links.appendChild(h('a', { class: 'text-link', href: thread, target: '_blank', rel: 'noopener noreferrer' },
      h('span', { text: (placeName(thread) || 'Thread') + ' thread' }), icon('external', 12)));
  }
  return links.children.length ? links : null;
}

function buildDetail(t) {
  const article = h('article', { class: 'detail' });
  article.appendChild(h('a', { class: 'back', href: '/', 'data-focus': 'back-btn' }, icon('arrowLeft'), h('span', { text: 'Inbox' })));
  article.appendChild(buildTracker(t));
  article.appendChild(h('h2', { text: t.title || '(untitled)' }));
  const summaryText = t.summary || ((t.status === 'stopped' && t.failure) ? t.failure : ((STATUS_WORD[t.status] || t.status) + '.'));
  article.appendChild(mdEl('div', 'det-summary md', summaryText, true));
  article.appendChild(h('div', { class: 'det-top' },
    h('span', { text: '#' + t.number }),
    h('span', { class: 'sep', text: '·' }),
    mark(t),
    h('span', { class: 'sep', text: '·' }),
    h('span', { text: 'run ' + t.run }),
    h('span', { class: 'sep', text: '·' }),
    h('span', { text: t.updated_at ? 'updated ' + fmtAgeLong(t.updated_at) : '' })
  ));
  const headerLinks = buildDetailLinks(t);
  if (headerLinks) article.appendChild(headerLinks);

  const nextStep = buildNextStep(t);
  const hasNext = !!nextStep;
  if (nextStep) article.appendChild(nextStep);

  const outcome = buildOutcome(t, !hasNext);
  if (outcome) article.appendChild(outcome);

  const actions = buildDetailActions(t);
  if (actions.length) article.appendChild(h('div', { class: 'det-actions' }, actions));

  const livePanel = buildLivePanel(t);
  if (livePanel) article.appendChild(livePanel);

  const plan = buildPlan(t);
  if (plan) article.appendChild(plan);
  const checks = buildChecks(t);
  if (checks) article.appendChild(checks);
  const decisions = buildDecisions(t);
  if (decisions) article.appendChild(decisions);
  const timeline = buildTimeline(t);
  if (timeline) article.appendChild(timeline);
  article.appendChild(buildMeta(t));
  return article;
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

function renderInbox(opts = {}) {
  if (!S.data || S.route !== 'inbox') return;
  const oldView = document.getElementById('view');
  if (!oldView) return;
  const oldList = oldView.querySelector('.list-pane');
  const oldDet = oldView.querySelector('.detail-pane');
  const listVisible = !!(oldList && oldList.offsetParent !== null);
  const detVisible = !!(oldDet && oldDet.offsetParent !== null);
  const listTop = listVisible ? oldList.scrollTop : S.listScroll;
  const detTop = detVisible ? oldDet.scrollTop : 0;
  const winY = window.scrollY;
  const ae = document.activeElement;
  const fk = ae && ae.dataset ? ae.dataset.focus : null;
  const caret = (ae && ae.tagName === 'INPUT' && typeof ae.selectionStart === 'number') ? [ae.selectionStart, ae.selectionEnd] : null;
  const focusInDetail = !!(ae && ae.closest && ae.closest('.detail-pane'));
  const focusInList = !!(ae && ae.closest && ae.closest('.list-pane'));

  const view = h('div', { id: 'view', class: 'view' + (S.detailOpen ? ' view-detail' : '') });
  view.appendChild(buildInboxHeader());
  view.appendChild(buildKpis());
  if (S.data.paused) {
    view.appendChild(h('div', { class: 'paused-bar', role: 'status' },
      h('span', { class: 'mark', 'data-state': 'stopped' }, h('span', { class: 'mark-g' }), h('span', { class: 'mark-w', text: 'paused' })),
      h('span', { text: 'New work is paused. Labels and Slack mentions wait until you resume.' })
    ));
  }

  const listPane = h('section', { class: 'list-pane', 'aria-label': 'Tickets', tabindex: '-1' });
  listPane.appendChild(buildSearchHead());
  const visible = visibleTickets();
  if (!visible.length) {
    listPane.appendChild(buildEmptyList());
  } else {
    for (const g of GROUPS) {
      const rows = visible.filter((t) => t.group === g.key);
      if (!rows.length) continue;
      listPane.appendChild(h('div', { class: 'grp' }, h('span', { text: g.label })));
      for (const t of rows) listPane.appendChild(buildRow(t));
    }
  }

  const detailPane = h('section', { class: 'detail-pane', 'aria-label': 'Ticket detail', tabindex: '-1' });
  let detailNode = null;
  const selTicket = S.missingTicket !== null ? null : (S.selected !== null ? findTicket(S.selected) : null);
  ensureOutputState(selTicket);
  if (S.missingTicket !== null) detailNode = buildMissingDetail(S.missingTicket);
  else detailNode = selTicket ? buildDetail(selTicket) : buildEmptyDetail();
  detailPane.appendChild(detailNode);

  const split = h('div', { class: 'split' }, listPane, detailPane);
  view.appendChild(split);

  if (oldView.querySelector('.live-fold[open]') && !opts.resetDetail) {
    view.querySelector('.live-fold')?.setAttribute('open', '');
  }
  oldView.replaceWith(view);

  const newList = view.querySelector('.list-pane');
  const newDet = view.querySelector('.detail-pane');
  if (newList) {
    const target = opts.preserve ? (opts.resetList ? 0 : listTop) : 0;
    newList.scrollTop = target;
    if (newList.offsetParent !== null) S.listScroll = target;
    newList.addEventListener('scroll', () => {
      if (newList.offsetParent !== null) S.listScroll = newList.scrollTop;
    }, { passive: true });
  }
  if (newDet) newDet.scrollTop = (opts.preserve && !opts.resetDetail) ? detTop : 0;

  if (opts.resetWindow) window.scrollTo(0, 0);
  else if (opts.preserve) window.scrollTo(0, winY);

  let focused = false;
  if (fk) {
    const el = view.querySelector('[data-focus="' + fk + '"]');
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
    else if (focusInList && newList) newList.focus({ preventScroll: true });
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
    S.selected = vis.length ? vis[0].number : null;
  }
  renderInbox({ preserve: true, resetList: true, resetDetail: true });
}

function setFilter(f) {
  if (S.route !== 'inbox' || S.detailOpen || location.pathname !== '/') {
    document.querySelector('.main').classList.remove('is-admin');
    S.missingTicket = null;
    history.pushState({}, '', '/');
    S.route = 'inbox';
    S.detailOpen = false;
    S.canGoBack = false;
  }
  if (S.filter === f) {
    renderInbox({ preserve: true, resetWindow: true });
    return;
  }
  S.filter = f;
  S.missingTicket = null;
  const vis = visibleTickets();
  if (S.selected === null || !vis.some((t) => t.number === S.selected)) {
    S.selected = vis.length ? vis[0].number : null;
  }
  updateNav();
  renderInbox({ preserve: true, resetList: true, resetDetail: true });
  setSr('Showing ' + (f === 'all' ? 'all tickets' : f + ' tickets') + '. ' + vis.length + ' in view.');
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
  history.pushState({}, '', '/admin');
  S.route = 'admin';
  S.detailOpen = false;
  window.scrollTo(0, 0);
  updateNav();
  if (!S.settings) await loadSettings();
  renderAdmin();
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
  S.selected = t.number;
  S.missingTicket = null;
  if (isMobile() && S.detailOpen) {
    history.replaceState(history.state, '', '/t/' + t.number);
    renderInbox({ preserve: true, resetDetail: true, resetWindow: true });
    const dp = document.querySelector('.detail-pane');
    if (dp) dp.focus({ preventScroll: true });
    updateDocTitle();
    setSr('Ticket #' + t.number + '. ' + (STATUS_WORD[t.status] || t.status) + '. ' + (t.title || ''));
    return;
  }
  renderInbox({ preserve: true, resetDetail: true });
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
  else if (kind === 'dismiss') await doDismiss(Number(action.dataset.ticket));
  else if (kind === 'run-ci') await doRunCi(Number(action.dataset.ticket));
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
    S.output.rawOpen = !S.output.rawOpen;
    updateLivePanelDom();
  } else if (kind === 'live-newest') {
    S.output.autoFollow = true;
    S.output.newSincePause = false;
    const vp = document.querySelector('.live-viewport');
    if (vp) { vp.scrollTop = vp.scrollHeight; S.output.scrollTop = vp.scrollTop; }
    updateLivePanelDom();
  }
  else if (kind === 'reload') { const ok = await loadState({ initial: true, force: true }); if (ok) { if (S.selected === null || !findTicket(S.selected)) S.selected = pickDefault(); S.detailOpen = parsePath().detail; renderInbox(); updateNav(); } }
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
    class: 'in', type: 'text', value: person.chat || '', placeholder: '@slack',
    'data-person': 'chat', 'aria-label': 'Slack user for person ' + (index + 1),
    autocomplete: 'off', spellcheck: 'false', 'aria-describedby': 'err-people'
  }));
  const rm = h('button', { class: 'icon-btn danger', type: 'button', 'data-remove-person': '', 'aria-label': 'Remove person ' + (index + 1) }, icon('x'));
  row.appendChild(rm);
  return row;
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
      adminField({ name: 'label', label: 'Label that starts work', value: set.label, hint: 'Adding this label to a ticket starts a run.' }),
      adminField({ name: 'channel', label: 'Slack channel', value: set.channel, hint: 'Questions and results are posted here.' })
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

  // People
  const peopleWrap = h('div', { class: 'people' },
    h('div', { class: 'person-head', 'aria-hidden': 'true' }, h('span', { text: 'GitHub login' }), h('span', { text: 'Slack user' }), h('span'))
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
      h('span', { class: 'hint', text: 'One GitHub login and one Slack user per person.' })
    ),
    h('p', { class: 'field-error', id: 'err-people', 'data-err': 'people', hidden: true })
  );
  form.appendChild(secPeople);

  // Workflow
  const pre = h('pre');
  for (const raw of WORKFLOW_STEPS) {
    const line = raw.replace('{repo}', set.repo || '');
    const at = line.indexOf('  #');
    if (at !== -1) {
      pre.appendChild(document.createTextNode(line.slice(0, at)));
      pre.appendChild(h('span', { class: 'c', text: line.slice(at) }));
    } else {
      pre.appendChild(document.createTextNode(line));
    }
    pre.appendChild(document.createTextNode('\n'));
  }
  form.appendChild(h('section', { class: 'form-sec' },
    h('div', { class: 'form-sec-head' },
      h('h2', { class: 'sec-label', text: 'Workflow' }),
      h('p', { text: 'Read from the workflow file on the main branch. Without that file, the built-in default runs.' })
    ),
    h('div', { class: 'code-box' }, pre)
  ));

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
  const view = document.createElement('div');
  view.id = 'view';
  view.className = 'view admin-view';
  const main = document.querySelector('.main');
  if (main) main.classList.add('is-admin');

  if (!S.settings) {
    view.appendChild(h('div', { class: 'admin-error' },
      h('span', { class: 'empty-k', text: 'Settings' }),
      h('h1', { text: 'Could not load settings.' }),
      h('p', { text: 'The server did not answer. Nothing here has been changed.' }),
      h('button', { class: 'btn primary', type: 'button', 'data-action': 'reload-settings' }, icon('retry'), h('span', { text: 'Try again' }))
    ));
    const old = document.getElementById('view');
    if (old) old.replaceWith(view);
    updateDocTitle();
    return;
  }

  const set = S.settings;
  const head = h('header', { class: 'page-head admin-head' },
    h('div', { class: 'head-text' },
      h('div', { class: 'crumb' }, 'admin / ', h('span', { 'data-repo': '', text: (S.data && S.data.repo) || set.repo })),
      h('h1', { text: 'Admin' }),
      h('div', { class: 'statusline' }, h('span', { text: 'Changes apply to new runs.' }))
    ),
    h('div', { class: 'head-actions' },
      h('a', { class: 'btn admin-back', href: '/', 'data-go': 'inbox', 'data-focus': 'admin-back' }, icon('arrowLeft'), h('span', { text: 'Inbox' })),
      h('button', { class: 'btn primary', type: 'submit', form: 'settings-form', 'data-focus': 'save-btn' }, icon('check'), h('span', { class: 'js-save-label', text: 'Save changes' }))
    )
  );
  view.appendChild(head);
  view.appendChild(h('div', { class: 'admin-wrap' }, buildAdminView()));

  const old = document.getElementById('view');
  if (old) old.replaceWith(view);
  markClean();
  updateDocTitle();
  updateChrome();
}

function markDirty() {
  if (S.route !== 'admin') return;
  S.adminDirty = true;
  const el = document.querySelector('.save-state');
  if (el) { el.textContent = 'Unsaved changes'; el.classList.add('is-dirty'); }
}

function markClean(text) {
  S.adminDirty = false;
  const el = document.querySelector('.save-state');
  if (el) { el.textContent = text || 'No unsaved changes'; el.classList.remove('is-dirty'); }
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
  for (const name of ['label', 'channel', 'planner_model', 'implementer_model', 'spend_limit_usd', 'max_concurrent']) {
    params.set(name, val(name));
  }
  params.set('people', people.map((p) => p.github + ', ' + p.chat).join('\n'));

  const res = await postAction('/api/settings', params);
  S.saving = false;
  if (saveBtn) saveBtn.disabled = false;
  if (saveLabel) saveLabel.textContent = 'Save changes';

  if (res.ok) {
    S.settings = {
      repo: (S.settings && S.settings.repo) || '', label: val('label'), channel: val('channel'),
      planner_model: val('planner_model'), implementer_model: val('implementer_model'),
      spend_limit_usd: Number(val('spend_limit_usd')), max_concurrent: Number(val('max_concurrent')),
      people
    };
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
    const go = e.target.closest('[data-go]');
    if (go && !isModifiedClick(e)) {
      e.preventDefault();
      if (go.dataset.go === 'admin') navigateAdmin(); else navigateInbox();
      return;
    }
    const row = e.target.closest('.row');
    if (row && !isModifiedClick(e)) {
      e.preventDefault();
      openTicket(Number(row.dataset.ticket), true);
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
    const action = e.target.closest('[data-action]');
    if (action) { handleAction(action); return; }
  });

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
    if (e.key === 'Escape') {
      const toast = document.getElementById('toast');
      if (toast && !toast.hidden) { hideToast(); return; }
      if (inSearch) {
        if (S.query) { e.preventDefault(); t.value = ''; onQueryInput(''); } else { t.blur(); }
        return;
      }
      if (S.route === 'inbox' && isMobile() && S.detailOpen) { e.preventDefault(); goBackToList(); return; }
    }
    if (S.route !== 'inbox' || !S.data) return;
    if (e.key === '/' && !inField && !e.metaKey && !e.ctrlKey && !e.altKey) {
      const inp = document.querySelector('[data-focus="list-search"]');
      if (inp) { e.preventDefault(); inp.focus(); inp.select(); }
      return;
    }
    if (inSearch) {
      if (e.key === 'Enter' && S.selected !== null) { e.preventDefault(); openTicket(S.selected, true); }
      return;
    }
    if (inField) return;
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    if (e.key === 'j' || e.key === 'ArrowDown') { e.preventDefault(); moveSelection(1); }
    else if (e.key === 'k' || e.key === 'ArrowUp') { e.preventDefault(); moveSelection(-1); }
  });

  window.addEventListener('popstate', onPopState);

  window.matchMedia('(max-width: 859px)').addEventListener('change', () => {
    if (S.route !== 'inbox' || !S.data) return;
    renderInboxSafe();
  });
}

/* ---------- boot ---------- */

async function init() {
  bindEvents();
  const r = parsePath();
  S.route = r.route;

  if (r.route === 'admin') {
    updateNav();
    const [okState] = await Promise.all([loadState({ initial: true }), loadSettings()]);
    if (!okState && !S.data) {
      // still render admin with what we have; settings may have loaded
    }
    renderAdmin();
  } else {
    const ok = await loadState({ initial: true });
    if (ok && S.data) {
      S.detailOpen = !!r.detail;
      if (r.ticket !== null) {
        if (findTicket(r.ticket)) { S.selected = r.ticket; S.missingTicket = null; }
        else { S.missingTicket = r.ticket; S.selected = pickDefault(); }
      } else {
        S.selected = pickDefault();
        S.missingTicket = null;
      }
      renderInbox();
      updateNav();
    } else if (!S.data) {
      renderLoadError();
    }
  }
}

if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', init);
else init();
