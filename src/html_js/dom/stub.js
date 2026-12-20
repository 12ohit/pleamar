// PROVISIONAL DOM layer: just enough of `document` for the view machinery to be exercised (a counter, a timer,
// pleamar.emit/on/state/theme). The real one (the other builder's) replaces this whole `dom` module.
(function (g) {
  'use strict';
  const N = g.__n;
  const cache = new Map();
  let timers = [], tid = 1, rafs = [], rid = 1;
  const fmt = (a) => a.map((x) => (typeof x === 'string' ? x : (() => { try { return JSON.stringify(x); } catch (e) { return String(x); } })())).join(' ');
  g.console = { log: (...a) => N.log(0, fmt(a)), info: (...a) => N.log(0, fmt(a)), warn: (...a) => N.log(1, fmt(a)), error: (...a) => N.log(2, fmt(a)) };
  class Node {
    constructor(id) { this._id = id; this._l = {}; }
    get textContent() { return N.text(this._id); }
    set textContent(v) { N.setText(this._id, String(v)); }
    get value() { return N.getAttr(this._id, 'value'); }
    set value(v) { N.setAttr(this._id, 'value', String(v)); }
    getAttribute(n) { const v = N.getAttr(this._id, n); return v === null ? null : v; }
    setAttribute(n, v) { N.setAttr(this._id, n, String(v)); }
    addEventListener(t, f) { (this._l[t] = this._l[t] || []).push(f); N.listen(t); }
    removeEventListener(t, f) { this._l[t] = (this._l[t] || []).filter((x) => x !== f); }
  }
  const wrap = (id) => { if (id < 0) return null; let n = cache.get(id); if (!n) { n = new Node(id); cache.set(id, n); } return n; };
  const doc = new Node(-2);
  doc.getElementById = (id) => wrap(N.byId(String(id)));
  doc.querySelector = (s) => (s.startsWith('#') ? wrap(N.byId(s.slice(1))) : null);
  Object.defineProperty(doc, 'body', { get: () => wrap(N.body()) });
  g.document = doc;
  g.window = g;
  g.performance = { now: () => N.now() };
  g.setTimeout = (f, ms, ...a) => { const id = tid++; timers.push({ id, f, a, due: N.now() + (+ms || 0), rep: null }); N.wake(); return id; };
  g.setInterval = (f, ms, ...a) => { const id = tid++; const r = Math.max(1, +ms || 1); timers.push({ id, f, a, due: N.now() + r, rep: r }); N.wake(); return id; };
  g.clearTimeout = g.clearInterval = (id) => { timers = timers.filter((t) => t.id !== id); };
  g.requestAnimationFrame = (f) => { const id = rid++; rafs.push({ id, f }); N.wake(); return id; };
  g.cancelAnimationFrame = (id) => { rafs = rafs.filter((r) => r.id !== id); };
  const protect = (what, f) => { try { f(); } catch (e) { N.log(2, what + ': ' + (e && e.message || e)); } };
  g.__run_due = (now) => {
    const due = timers.filter((t) => t.due <= now);
    timers = timers.filter((t) => t.due > now);
    // An interval is set again before it runs: a run that is cut still comes back, and three cuts stop the view.
    for (const t of due) { if (t.rep !== null) { t.due = now + t.rep; timers.push(t); } protect('timer', () => t.f(...t.a)); }
    if (rafs.length) { const r = rafs; rafs = []; for (const x of r) protect('rAF', () => x.f(now)); }
    let next = -1;
    for (const t of timers) if (next < 0 || t.due < next) next = t.due;
    if (rafs.length) next = next < 0 ? now + 16.7 : Math.min(next, now + 16.7);
    return next;
  };
  g.__dispatch = (type, ids, p) => {
    const chain = ids.map(wrap).filter(Boolean);
    const ev = { type, target: chain[0], currentTarget: null, defaultPrevented: false, _stop: false, preventDefault() { this.defaultPrevented = true; }, stopPropagation() { this._stop = true; } };
    for (const k in p) ev[k] = p[k];
    for (const n of chain.concat([doc])) {
      ev.currentTarget = n;
      for (const f of (n._l[type] || []).slice()) protect(type, () => f.call(n, ev));
      if (ev._stop) break;
    }
    return (ev.defaultPrevented ? 1 : 0) | (ev._stop ? 2 : 0);
  };
  const handlers = {};
  g.pleamar = {
    emit: (name, data) => N.emit(String(name), JSON.stringify(data === undefined ? null : data)),
    on: (name, f) => { (handlers[name] = handlers[name] || []).push(f); return () => { handlers[name] = (handlers[name] || []).filter((x) => x !== f); }; },
    state: { get: () => JSON.parse(N.stateGet()), set: (o) => N.stateSet(JSON.stringify(o === undefined ? null : o)) },
    get theme() { return JSON.parse(N.theme()); },
  };
  g.__deliver = (name, json) => { const v = JSON.parse(json); for (const f of (handlers[name] || []).slice()) protect('on ' + name, () => f(v)); };
  g.__ready = (what) => { N.log(0, what); };
})(globalThis);
