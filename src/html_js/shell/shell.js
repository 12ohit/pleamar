// The page's side of what a live document may reach beyond its own page (src/html_js/shell/): the system
// (`pleamar.sys`, `pleamar.run`, `pleamar.spawn`) and the network it was granted (`fetch`, XMLHttpRequest, WebSocket,
// EventSource). Evaluated once after the DOM layer; it is given the natives of shell/mod.rs and returns nothing.
// What waits goes on a thread of the host and comes back as a message to `pleamar.on('@sys', …)`.
(function (S) {
  'use strict';
  const g = globalThis, pl = g.pleamar;
  const J = JSON.parse;
  let seq = 1;
  const tell = (e) => { try { (g.reportError || console.error)(e); } catch (_) { /* nothing to do */ } };
  const refusal = (m) => { const e = new Error(m); e.name = 'PermissionError'; return e; };

  // ---------- the bytes that cross as base64 ----------
  const A = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
  const D = new Uint8Array(128).fill(255);
  for (let i = 0; i < 64; i++) D[A.charCodeAt(i)] = i;
  D[45] = 62; D[95] = 63;
  const fromB64 = (s) => {
    const out = new Uint8Array(Math.floor(s.length * 3 / 4));
    let n = 0, acc = 0, bits = 0;
    for (let i = 0; i < s.length; i++) {
      const v = D[s.charCodeAt(i)];
      if (v === undefined || v === 255) continue;
      acc = (acc << 6) | v; bits += 6;
      if (bits >= 8) { bits -= 8; out[n++] = (acc >> bits) & 255; acc &= (1 << bits) - 1; }
    }
    return out.subarray(0, n);
  };
  const toB64 = (u8) => {
    let out = '';
    for (let i = 0; i < u8.length; i += 3) {
      const n = (u8[i] << 16) | ((u8[i + 1] || 0) << 8) | (u8[i + 2] || 0);
      out += A[(n >> 18) & 63] + A[(n >> 12) & 63] + (i + 1 < u8.length ? A[(n >> 6) & 63] : '=') + (i + 2 < u8.length ? A[n & 63] : '=');
    }
    return out;
  };
  const bytesOf = (b) => b instanceof ArrayBuffer ? new Uint8Array(b) : new Uint8Array(b.buffer, b.byteOffset, b.byteLength);
  const utf8 = (u8) => new TextDecoder().decode(u8);

  // ---------- the system ----------
  const pending = new Map();   // id -> { resolve, reject }
  const spawned = new Map();   // id -> { line, exit }
  const watching = new Map();  // name -> { fns, has, last }
  const fetches = new Map();   // id -> { head, chunk, end }
  const sockets = new Map();   // id -> WebSocket

  const sys = {
    watch(name, fn) {
      name = String(name);
      if (typeof fn !== 'function') throw new TypeError('pleamar.sys.watch(name, fn): fn is a function');
      let w = watching.get(name);
      if (!w) {
        const r = J(S.sysWatch(name));
        if (r.error) throw refusal(r.error);
        w = { fns: new Set(), has: false, last: undefined, found: r.ok };
        watching.set(name, w);
        if (!r.ok) console.warn('pleamar.sys.watch("' + name + '"): this system has no such service');
      }
      w.fns.add(fn);
      if (w.has) queueMicrotask(() => { if (w.fns.has(fn)) { try { fn(w.last); } catch (e) { tell(e); } } });
      const off = () => { w.fns.delete(fn); };
      off.found = w.found;
      return off;
    },
    call(name, ...args) {
      const e = S.sysCall(String(name), JSON.stringify(args));
      if (e) throw refusal(e);
    },
    ask(name, ...args) {
      return new Promise((resolve, reject) => {
        const id = seq++;
        pending.set(id, { resolve, reject });
        const e = S.sysAsk(String(name), JSON.stringify(args), id);
        if (e) { pending.delete(id); reject(refusal(e)); }
      });
    },
  };
  pl.sys = sys;

  pl.run = function run(command, args, how) {
    if (args && !Array.isArray(args)) { how = args; args = []; }
    return new Promise((resolve, reject) => {
      const id = seq++;
      pending.set(id, { resolve, reject });
      const e = S.sysRun(String(command), JSON.stringify((args || []).map(String)), JSON.stringify(how || {}), id);
      if (e) { pending.delete(id); reject(refusal(e)); }
    });
  };
  pl.spawn = function spawn(command, args, onLine, onExit, how) {
    if (typeof args === 'function') { how = onExit; onExit = onLine; onLine = args; args = []; }
    const r = J(S.sysSpawn(String(command), JSON.stringify((args || []).map(String)), JSON.stringify(how || {})));
    if (r.error) throw refusal(r.error);
    spawned.set(r.id, { line: onLine, exit: onExit });
    return {
      id: r.id,
      kill: (sig) => { const e = S.sysKill(r.id, sig === undefined ? null : String(sig)); if (e) throw new Error(e); },
      write: (text) => S.sysWrite(r.id, text === undefined ? null : String(text)),
      close: () => S.sysWrite(r.id, null),
    };
  };
  pl.kill = (id, sig) => { const e = S.sysKill(id, sig === undefined ? null : String(sig)); if (e) throw new Error(e); };
  pl.write = (id, text) => S.sysWrite(id, text === undefined ? null : String(text));
  Object.defineProperty(pl, 'hosts', { get() { return J(S.hosts()); }, enumerable: true, configurable: true });

  // The screen this copy is on (`screens: each` makes one document for each monitor).
  const screen0 = Object.getOwnPropertyDescriptor(pl, 'screen');
  Object.defineProperty(pl, 'screen', {
    enumerable: true, configurable: true,
    get() { const s = screen0 && screen0.get ? screen0.get.call(pl) : {}; return Object.assign(s, J(S.screen())); },
  });

  // ---------- Headers, Request, Response ----------
  if (typeof g.Headers === 'undefined') {
    g.Headers = class Headers {
      constructor(init) {
        this._m = new Map();
        if (init instanceof Headers) init.forEach((v, k) => this.append(k, v));
        else if (Array.isArray(init)) for (const [k, v] of init) this.append(k, v);
        else if (init && typeof init === 'object') for (const k of Object.keys(init)) this.append(k, init[k]);
      }
      append(k, v) { k = String(k).toLowerCase(); const o = this._m.get(k); this._m.set(k, o === undefined ? String(v) : o + ', ' + v); }
      get(k) { const v = this._m.get(String(k).toLowerCase()); return v === undefined ? null : v; }
      set(k, v) { this._m.set(String(k).toLowerCase(), String(v)); }
      has(k) { return this._m.has(String(k).toLowerCase()); }
      delete(k) { this._m.delete(String(k).toLowerCase()); }
      forEach(f, t) { for (const [k, v] of this._m) f.call(t, v, k, this); }
      entries() { return this._m.entries(); } keys() { return this._m.keys(); } values() { return this._m.values(); }
      [Symbol.iterator]() { return this._m.entries(); }
    };
  }
  const bodyBytes = (b) => {
    if (b == null) return new Uint8Array(0);
    if (typeof b === 'string') return new TextEncoder().encode(b);
    if (b instanceof URLSearchParams) return new TextEncoder().encode(b.toString());
    if (b instanceof ArrayBuffer || ArrayBuffer.isView(b)) return bytesOf(b);
    return new TextEncoder().encode(String(b));
  };
  if (typeof g.Response === 'undefined') {
    g.Response = class Response {
      constructor(body, init) {
        init = init || {};
        this._b = bodyBytes(body);
        this.status = init.status === undefined ? 200 : init.status;
        this.statusText = init.statusText || '';
        this.headers = new g.Headers(init.headers);
        this.url = init.url || '';
        this.redirected = false; this.type = 'basic'; this.bodyUsed = false;
      }
      get ok() { return this.status >= 200 && this.status < 300; }
      _take() { if (this.bodyUsed) return Promise.reject(new TypeError('Body has already been consumed')); this.bodyUsed = true; return Promise.resolve(this._b); }
      text() { return this._take().then(utf8); }
      json() { return this.text().then((t) => JSON.parse(t)); }
      arrayBuffer() { return this._take().then((b) => b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength)); }
      blob() { return Promise.reject(new DOMException('Response.blob is not supported in pleamar: use arrayBuffer()', 'NotSupportedError')); }
      clone() { const r = new Response(this._b.slice(), { status: this.status, statusText: this.statusText, headers: this.headers, url: this.url }); return r; }
      static json(data, init) { const r = new Response(JSON.stringify(data), init); r.headers.set('content-type', 'application/json'); return r; }
      static error() { const r = new Response(null, { status: 0 }); r.type = 'error'; return r; }
    };
  }
  if (typeof g.Request === 'undefined') {
    g.Request = class Request {
      constructor(input, init) {
        init = init || {};
        const from = input instanceof Request ? input : null;
        this.url = from ? from.url : String(input);
        this.method = String(init.method || (from && from.method) || 'GET').toUpperCase();
        this.headers = new g.Headers(init.headers || (from && from.headers));
        this._body = init.body !== undefined ? init.body : (from ? from._body : null);
        this.signal = init.signal || (from && from.signal) || null;
      }
      text() { return Promise.resolve(utf8(bodyBytes(this._body))); }
      json() { return this.text().then((t) => JSON.parse(t)); }
      clone() { return new Request(this); }
    };
  }

  // ---------- fetch ----------
  const message = (u, e) => 'Failed to fetch ' + u + ': ' + e;
  // The request goes out; `head`, `chunk` and `end` are told what comes back. Returns the way to stop it.
  const send = (req, h) => {
    const id = seq++;
    fetches.set(id, h);
    const body = req.body == null ? undefined : (typeof req.body === 'string' ? { text: req.body } : { b64: toB64(bodyBytes(req.body)) });
    const e = S.netFetch(JSON.stringify({ url: req.url, method: req.method, headers: req.headers, body }), id);
    if (e) { fetches.delete(id); queueMicrotask(() => h.end(e)); }
    return () => { if (fetches.delete(id)) S.netAbort(id); };
  };
  const absolute = (u) => {
    u = String(u);
    if (/^[a-z][a-z0-9+.-]*:/i.test(u)) return u;
    return u; // a path: the host reads it inside the document's own folder
  };
  g.fetch = function fetch(input, init) {
    return new Promise((resolve, reject) => {
      const req = input instanceof g.Request ? input : new g.Request(input, init);
      if (init && init.body !== undefined) req._body = init.body;
      if (input instanceof g.Request && init) { if (init.method) req.method = String(init.method).toUpperCase(); if (init.headers) req.headers = new g.Headers(init.headers); }
      const url = absolute(req.url);
      const signal = (init && init.signal) || req.signal;
      if (signal && signal.aborted) return reject(signal.reason);
      const parts = []; let head = null;
      let stop = null;
      const onAbort = () => { if (stop) stop(); reject(signal.reason); };
      if (signal) signal.addEventListener('abort', onAbort, { once: true });
      stop = send({ url, method: req.method, headers: [...req.headers], body: req._body }, {
        head: (m) => { head = m; },
        chunk: (b) => { parts.push(b); },
        end: (e) => {
          if (signal) signal.removeEventListener('abort', onAbort);
          if (e || !head) return reject(new TypeError(message(url, e || 'no answer')));
          let n = 0; for (const p of parts) n += p.length;
          const all = new Uint8Array(n); n = 0; for (const p of parts) { all.set(p, n); n += p.length; }
          const r = new g.Response(all, { status: head.status, statusText: head.statusText, headers: head.headers, url: head.url });
          resolve(r);
        },
      });
    });
  };

  // ---------- XMLHttpRequest (over the same) ----------
  const XT = g.EventTarget;
  const fire = (t, type, init) => {
    const ev = new g.Event(type); if (init) Object.assign(ev, init); ev.target = t;
    const h = t['on' + type]; if (typeof h === 'function') { try { h.call(t, ev); } catch (e) { tell(e); } }
    t.dispatchEvent(ev);
  };
  g.XMLHttpRequest = class XMLHttpRequest extends XT {
    constructor() { super(); this.readyState = 0; this.status = 0; this.statusText = ''; this.responseText = ''; this.response = null; this.responseType = ''; this.responseURL = ''; this.timeout = 0; this.withCredentials = false; this._h = []; this._rh = new g.Headers(); }
    open(method, url, async) {
      if (async === false) throw new DOMException('Synchronous XMLHttpRequest is not supported in pleamar: use fetch or an asynchronous XHR', 'NotSupportedError');
      this._method = String(method).toUpperCase(); this._url = String(url); this._h = []; this._set(1);
    }
    _set(n) { this.readyState = n; fire(this, 'readystatechange'); }
    setRequestHeader(k, v) { this._h.push([String(k), String(v)]); }
    getResponseHeader(k) { return this._rh.get(k); }
    getAllResponseHeaders() { let s = ''; this._rh.forEach((v, k) => { s += k + ': ' + v + '\r\n'; }); return s; }
    overrideMimeType() {}
    abort() { if (this._stop) { this._stop(); this._stop = null; this._set(0); fire(this, 'abort'); fire(this, 'loadend'); } }
    send(body) {
      if (this.readyState !== 1) throw new DOMException('The object is in an invalid state.', 'InvalidStateError');
      const parts = []; let timer = null; let done = false;
      const finish = (type, init) => { if (done) return; done = true; if (timer) clearTimeout(timer); this._stop = null; fire(this, type, init); fire(this, 'loadend', init); };
      if (this.timeout > 0) timer = setTimeout(() => { if (this._stop) this._stop(); this._set(4); finish('timeout'); }, this.timeout);
      this._stop = send({ url: absolute(this._url), method: this._method, headers: this._h, body: body === undefined ? null : body }, {
        head: (m) => { this.status = m.status; this.statusText = m.statusText; this.responseURL = m.url; this._rh = new g.Headers(m.headers); this._set(2); },
        chunk: (b) => { parts.push(b); },
        end: (e) => {
          if (done) return;
          if (e) { this._set(4); return finish('error', { message: e }); }
          let n = 0; for (const p of parts) n += p.length;
          const all = new Uint8Array(n); n = 0; for (const p of parts) { all.set(p, n); n += p.length; }
          this._set(3);
          if (this.responseType === 'arraybuffer') this.response = all.buffer;
          else {
            this.responseText = utf8(all);
            if (this.responseType === 'json') { try { this.response = JSON.parse(this.responseText); } catch (_) { this.response = null; } } else this.response = this.responseText;
          }
          this._set(4);
          finish('load');
        },
      });
    }
  };
  Object.assign(g.XMLHttpRequest, { UNSENT: 0, OPENED: 1, HEADERS_RECEIVED: 2, LOADING: 3, DONE: 4 });

  // ---------- WebSocket ----------
  class CloseEvent extends g.Event { constructor(t, i) { super(t, i); i = i || {}; this.code = i.code || 0; this.reason = i.reason || ''; this.wasClean = !!i.wasClean; } }
  g.CloseEvent = CloseEvent;
  g.WebSocket = class WebSocket extends XT {
    constructor(url, protocols) {
      super();
      this.url = String(url); this.readyState = 0; this.protocol = ''; this.extensions = ''; this.bufferedAmount = 0; this.binaryType = 'blob';
      const list = protocols === undefined ? [] : (Array.isArray(protocols) ? protocols : [protocols]);
      this._id = seq++;
      const e = S.wsOpen(this.url, JSON.stringify(list.map(String)), this._id);
      if (e) throw new DOMException(e, 'SecurityError');
      sockets.set(this._id, this);
    }
    send(data) {
      if (this.readyState === 0) throw new DOMException('Still in CONNECTING state', 'InvalidStateError');
      if (this.readyState !== 1) return;
      if (typeof data === 'string') S.wsSend(this._id, 'text', data);
      else S.wsSend(this._id, 'b64', toB64(bodyBytes(data)));
    }
    close(code, reason) { if (this.readyState >= 2) return; this.readyState = 2; S.wsClose(this._id, code || 1000, reason || ''); }
    _event(m) {
      if (m.ev === 'open') { this.readyState = 1; this.protocol = m.protocol || ''; fire(this, 'open'); }
      else if (m.ev === 'message') {
        let data = m.text;
        if (data === undefined) { const u8 = fromB64(m.b64); data = u8.buffer.slice(u8.byteOffset, u8.byteOffset + u8.byteLength); }
        const ev = new g.MessageEvent('message', { data, origin: this.url }); ev.target = this;
        if (typeof this.onmessage === 'function') { try { this.onmessage(ev); } catch (e) { tell(e); } }
        this.dispatchEvent(ev);
      } else if (m.ev === 'error') { this.readyState = 3; fire(this, 'error', { message: m.msg }); const ev = new CloseEvent('close', { code: 1006, wasClean: false }); ev.target = this; if (typeof this.onclose === 'function') this.onclose(ev); this.dispatchEvent(ev); sockets.delete(this._id); }
      else if (m.ev === 'close') {
        this.readyState = 3;
        const ev = new CloseEvent('close', { code: m.code, reason: m.reason, wasClean: m.clean }); ev.target = this;
        if (typeof this.onclose === 'function') { try { this.onclose(ev); } catch (e) { tell(e); } }
        this.dispatchEvent(ev); sockets.delete(this._id);
      }
    }
  };
  Object.assign(g.WebSocket, { CONNECTING: 0, OPEN: 1, CLOSING: 2, CLOSED: 3 });

  // ---------- EventSource (server-sent events over the same) ----------
  g.EventSource = class EventSource extends XT {
    constructor(url) {
      super();
      this.url = String(url); this.readyState = 0; this.withCredentials = false; this._retry = 3000; this._last = ''; this._closed = false;
      this._connect();
    }
    _connect() {
      if (this._closed) return;
      this.readyState = 0;
      let buf = '', ev = { type: '', data: [] }, ok = false;
      const dec = new TextDecoder();
      const dispatch = () => {
        if (ev.data.length) {
          const m = new g.MessageEvent(ev.type || 'message', { data: ev.data.join('\n'), origin: this.url, lastEventId: this._last }); m.lastEventId = this._last; m.target = this;
          const h = this['on' + m.type]; if (typeof h === 'function') { try { h.call(this, m); } catch (e) { tell(e); } }
          this.dispatchEvent(m);
        }
        ev = { type: '', data: [] };
      };
      const line = (l) => {
        if (l === '') return dispatch();
        if (l[0] === ':') return;
        const i = l.indexOf(':'); const f = i < 0 ? l : l.slice(0, i); let v = i < 0 ? '' : l.slice(i + 1); if (v[0] === ' ') v = v.slice(1);
        if (f === 'data') ev.data.push(v); else if (f === 'event') ev.type = v; else if (f === 'id') this._last = v; else if (f === 'retry' && /^\d+$/.test(v)) this._retry = +v;
      };
      this._stop = send({ url: absolute(this.url), method: 'GET', headers: [['Accept', 'text/event-stream'], ['Cache-Control', 'no-cache']].concat(this._last ? [['Last-Event-ID', this._last]] : []), body: null }, {
        head: (m) => { if (m.status === 200) { ok = true; this.readyState = 1; fire(this, 'open'); } },
        chunk: (b) => {
          buf += dec.decode(b, { stream: true });
          let i;
          while ((i = buf.search(/\r\n|\n|\r/)) >= 0) {
            const l = buf.slice(0, i); buf = buf.slice(i + (buf.startsWith('\r\n', i) ? 2 : 1));
            line(l);
          }
        },
        end: () => {
          if (this._closed) return;
          if (!ok) { this.readyState = 2; this._closed = true; fire(this, 'error'); return; }
          this.readyState = 0; fire(this, 'error');
          setTimeout(() => this._connect(), this._retry);
        },
      });
    }
    close() { this._closed = true; this.readyState = 2; if (this._stop) this._stop(); }
  };
  Object.assign(g.EventSource, { CONNECTING: 0, OPEN: 1, CLOSED: 2 });

  // ---------- what the host tells ----------
  pl.on('@sys', (m) => {
    switch (m.k) {
      case 'watch': { const w = watching.get(m.name); if (w) { w.has = true; w.last = m.v; for (const f of [...w.fns]) { try { f(m.v); } catch (e) { tell(e); } } } break; }
      case 'ask': { const p = pending.get(m.id); pending.delete(m.id); if (p) { if ('e' in m) p.reject(new Error(m.e)); else p.resolve(m.v); } break; }
      case 'run': { const p = pending.get(m.id); pending.delete(m.id); if (p) p.resolve({ code: m.code, out: m.out, cut: !!m.cut }); break; }
      case 'line': { const s = spawned.get(m.id); if (s && s.line) { try { s.line(m.line); } catch (e) { tell(e); } } break; }
      case 'exit': { const s = spawned.get(m.id); spawned.delete(m.id); if (s && s.exit) { try { s.exit(m.code); } catch (e) { tell(e); } } break; }
      case 'fh': { const h = fetches.get(m.id); if (h) h.head({ status: m.status, statusText: m.statusText, url: m.url, headers: m.headers }); break; }
      case 'fc': { const h = fetches.get(m.id); if (h) h.chunk(fromB64(m.b64)); break; }
      case 'fe': { const h = fetches.get(m.id); fetches.delete(m.id); if (h) h.end(m.e); break; }
      case 'ws': { const w = sockets.get(m.id); if (w) w._event(m); break; }
    }
  });
})
