import { K, loadCodec } from './codec.js';

const $ = (id) => document.getElementById(id);
const enc = new TextEncoder();
const dec = new TextDecoder();
const XTerm = window.Terminal.Terminal || window.Terminal;
const Fit = window.FitAddon.FitAddon || window.FitAddon;

let codec, ws, nextChan = 1, active = 'overview', statsTimer = null;
const tabs = new Map(); // chan -> { term, fit, el, tab, exited }

async function api(path, opts) {
  const r = await fetch(path, { credentials: 'same-origin', ...opts });
  return r;
}

async function boot() {
  codec = await loadCodec();
  const r = await api('/api/me');
  if (r.ok) return showApp(await r.json());
  $('login').hidden = false;
}

$('login-form').addEventListener('submit', async (e) => {
  e.preventDefault();
  $('login-err').textContent = '';
  const f = new FormData(e.target);
  const r = await api('/api/login', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ user: f.get('user'), password: f.get('password'), code: f.get('code') }),
  });
  e.target.reset();
  if (r.ok) { $('login').hidden = true; return showApp(await r.json()); }
  const j = await r.json().catch(() => ({}));
  $('login-err').textContent = j.error || 'Sign-in failed';
});

$('logout').onclick = async () => {
  await api('/api/logout', { method: 'POST' });
  location.reload();
};

function showApp(me) {
  $('app').hidden = false;
  $('who').textContent = `${me.user} (shell as ${me.run_as})`;
  renderTabs();
  select('overview');
  connect();
}

function connect() {
  const proto = location.protocol === 'https:' ? 'wss' : 'ws';
  ws = new WebSocket(`${proto}://${location.host}/api/ws`);
  ws.binaryType = 'arraybuffer';
  ws.onopen = () => { $('banner').hidden = true; };
  ws.onclose = () => {
    $('banner').hidden = false;
    for (const t of tabs.values()) t.exited = true;
  };
  ws.onmessage = (ev) => {
    const buf = new Uint8Array(ev.data);
    const kind = codec.kind(buf), chan = codec.chan(buf), t = tabs.get(chan);
    if (!t) return;
    const p = codec.payload(buf);
    if (kind === K.DATA) t.term.write(p);
    else if (kind === K.EXIT) { t.exited = true; t.term.write('\r\n\x1b[2m[process exited]\x1b[0m\r\n'); }
    else if (kind === K.ERROR) { t.exited = true; t.term.write(`\r\n\x1b[31m${dec.decode(p)}\x1b[0m\r\n`); }
  };
}
$('reconnect').onclick = connect;

function send(kind, chan, payload = new Uint8Array(0)) {
  if (ws && ws.readyState === WebSocket.OPEN) ws.send(codec.encode(kind, chan, payload));
}

function newTerminal() {
  if (!ws || ws.readyState !== WebSocket.OPEN) return;
  const chan = nextChan++;
  const el = document.createElement('div');
  el.className = 'term';
  $('terms').appendChild(el);
  const term = new XTerm({ cursorBlink: true, fontSize: 14, scrollback: 5000, fontFamily: 'ui-monospace, Menlo, monospace' });
  const fit = new Fit();
  term.loadAddon(fit);
  term.open(el);
  const t = { term, fit, el, exited: false };
  tabs.set(chan, t);
  select(chan);
  fit.fit();
  send(K.OPEN, chan, codec.size(term.cols, term.rows));
  term.onData((s) => { if (!t.exited) send(K.DATA, chan, enc.encode(s)); });
  term.onResize(({ cols, rows }) => send(K.RESIZE, chan, codec.size(cols, rows)));
  new ResizeObserver(() => { if (active === chan) fit.fit(); }).observe(el);
}
$('new-term').onclick = newTerminal;

function closeTerminal(chan) {
  const t = tabs.get(chan);
  if (!t) return;
  send(K.CLOSE, chan);
  t.term.dispose();
  t.el.remove();
  tabs.delete(chan);
  select(tabs.size ? [...tabs.keys()].pop() : 'overview');
}

function select(id) {
  active = id;
  for (const [c, t] of tabs) t.el.classList.toggle('active', c === id);
  $('overview').hidden = id !== 'overview';
  $('terms').hidden = id === 'overview';
  renderTabs();
  if (id === 'overview') startStats(); else stopStats();
  const t = tabs.get(id);
  if (t) requestAnimationFrame(() => { t.fit.fit(); t.term.focus(); });
}

function renderTabs() {
  const nav = $('tabs');
  nav.replaceChildren();
  const mk = (id, label, closable) => {
    const b = document.createElement('button');
    b.className = 'tab' + (active === id ? ' active' : '');
    const s = document.createElement('span');
    s.textContent = label;
    b.appendChild(s);
    b.onclick = () => select(id);
    if (closable) {
      const x = document.createElement('span');
      x.className = 'x'; x.textContent = '×';
      x.onclick = (e) => { e.stopPropagation(); closeTerminal(id); };
      b.appendChild(x);
    }
    nav.appendChild(b);
  };
  mk('overview', 'Overview', false);
  for (const c of tabs.keys()) mk(c, `Terminal ${c}`, true);
}

// ---- Overview: polls only while the Overview tab is open and the page is visible ----
const fmtB = (n) => { const u = ['B','KB','MB','GB','TB']; let i = 0; while (n >= 1024 && i < 4) { n /= 1024; i++; } return `${n.toFixed(i ? 1 : 0)} ${u[i]}`; };
const fmtUp = (s) => { const d = Math.floor(s / 86400), h = Math.floor(s % 86400 / 3600), m = Math.floor(s % 3600 / 60); return `${d}d ${h}h ${m}m`; };

function card(title, big, sub, pct) {
  const c = document.createElement('div'); c.className = 'card';
  const h = document.createElement('h3'); h.textContent = title; c.appendChild(h);
  const b = document.createElement('div'); b.className = 'big'; b.textContent = big; c.appendChild(b);
  const s = document.createElement('div'); s.className = 'dim'; s.textContent = sub; c.appendChild(s);
  if (pct != null) {
    const bar = document.createElement('div'); bar.className = 'bar';
    const i = document.createElement('i'); i.style.width = `${Math.min(100, Math.max(0, pct))}%`;
    bar.appendChild(i); c.appendChild(bar);
  }
  return c;
}

async function refreshStats() {
  if (document.hidden || active !== 'overview') return;
  const r = await api('/api/stats');
  if (r.status === 401) return location.reload();
  if (!r.ok) return;
  const s = await r.json();
  const memUsed = s.mem.total - s.mem.avail;
  const g = document.createElement('div'); g.className = 'grid';
  g.append(
    card('Host', s.host, `${s.cores} cores, up ${fmtUp(s.uptime_s)}`),
    card('CPU', s.cpu_pct == null ? '...' : `${s.cpu_pct.toFixed(1)}%`, `load ${s.load.join(' / ')}`, s.cpu_pct),
    card('Memory', `${fmtB(memUsed)} / ${fmtB(s.mem.total)}`, s.swap.total ? `swap ${fmtB(s.swap.total - s.swap.free)} / ${fmtB(s.swap.total)}` : 'no swap', memUsed * 100 / s.mem.total),
  );
  if (s.disk) { const u = s.disk.total - s.disk.avail; g.append(card('Disk /', `${fmtB(u)} / ${fmtB(s.disk.total)}`, `${fmtB(s.disk.avail)} free`, u * 100 / s.disk.total)); }
  if (s.procs != null) g.append(card('Processes', String(s.procs), 'total'));
  $('overview').replaceChildren(g);
}

function startStats() { refreshStats(); clearInterval(statsTimer); statsTimer = setInterval(refreshStats, 5000); }
function stopStats() { clearInterval(statsTimer); statsTimer = null; }
document.addEventListener('visibilitychange', () => { if (!document.hidden && active === 'overview') refreshStats(); });

boot();
