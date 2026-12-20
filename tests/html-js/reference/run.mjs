// Reference pictures + DOM probes of the corpus from headless Chromium (raw CDP, Node >= 22 for WebSocket).
// usage: node run.mjs <escalon dir> <out dir> [case-name-filter]
// Chromium is the playwright one in ~/.cache/ms-playwright; the profile lives in a short dir under
// /run/user/<uid> (socket paths are short) and is deleted at the end; the browser is closed by PID.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';

const [, , corpus, out, filter] = process.argv;
const W = 480, H = 360;
const home = os.homedir();
const base = path.join(home, '.cache/ms-playwright');
const shellDir = fs.readdirSync(base).filter((d) => d.startsWith('chromium_headless_shell')).sort().pop();
const exe = path.join(base, shellDir, 'chrome-headless-shell-linux64/chrome-headless-shell');
const profile = fs.mkdtempSync(`/run/user/${process.getuid()}/hjd-`);
const probeJs = fs.readFileSync(new URL('../probe.js', import.meta.url), 'utf8');
fs.mkdirSync(out, { recursive: true });

const proc = spawn(exe, ['--headless', '--no-sandbox', '--disable-gpu', '--hide-scrollbars', '--force-device-scale-factor=1',
  `--user-data-dir=${profile}`, '--remote-debugging-port=0', '--font-render-hinting=none', 'about:blank'], { stdio: ['ignore', 'ignore', 'pipe'] });
const pid = proc.pid;
const wsUrl = await new Promise((res, rej) => {
  let buf = '';
  proc.stderr.on('data', (d) => { buf += d; const m = buf.match(/ws:\/\/\S+/); if (m) res(m[0]); });
  proc.on('exit', () => rej(new Error('chromium exited: ' + buf)));
  setTimeout(() => rej(new Error('no ws url: ' + buf)), 15000);
});

let id = 0; const pending = new Map(); const listeners = [];
const ws = new WebSocket(wsUrl);
await new Promise((r) => (ws.onopen = r));
ws.onmessage = (m) => {
  const d = JSON.parse(m.data);
  if (d.id && pending.has(d.id)) { const { res, rej } = pending.get(d.id); pending.delete(d.id); d.error ? rej(new Error(JSON.stringify(d.error))) : res(d.result); }
  else listeners.forEach((l) => l(d));
};
const send = (method, params = {}, sessionId) => new Promise((res, rej) => { const i = ++id; pending.set(i, { res, rej }); ws.send(JSON.stringify({ id: i, method, params, sessionId })); });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const KEYS = {
  Enter: { code: 'Enter', vk: 13, text: '\r' }, Escape: { code: 'Escape', vk: 27 }, Tab: { code: 'Tab', vk: 9 },
  Backspace: { code: 'Backspace', vk: 8 }, Delete: { code: 'Delete', vk: 46 }, ArrowLeft: { code: 'ArrowLeft', vk: 37 },
  ArrowRight: { code: 'ArrowRight', vk: 39 }, ArrowUp: { code: 'ArrowUp', vk: 38 }, ArrowDown: { code: 'ArrowDown', vk: 40 },
  Home: { code: 'Home', vk: 36 }, End: { code: 'End', vk: 35 },
};
const VERBS = ['click', 'hover', 'focus', 'type', 'press', 'wait', 'wheel', 'drag', 'eval'];

const cases = fs.readdirSync(corpus).filter((d) => fs.existsSync(path.join(corpus, d, 'index.html')) && (!filter || d.includes(filter))).sort();
const results = [];
try {
  for (const name of cases) {
    const dir = path.resolve(corpus, name);
    const steps = fs.existsSync(path.join(dir, 'steps.json')) ? JSON.parse(fs.readFileSync(path.join(dir, 'steps.json'), 'utf8')) : [];
    const { targetId } = await send('Target.createTarget', { url: 'about:blank' });
    const { sessionId } = await send('Target.attachToTarget', { targetId, flatten: true });
    const S = (m, p) => send(m, p, sessionId);
    const logs = [];
    const l = (d) => {
      if (d.sessionId !== sessionId) return;
      if (d.method === 'Runtime.consoleAPICalled') logs.push(`${d.params.type}: ${d.params.args.map((a) => a.value ?? a.description).join(' ')}`);
      if (d.method === 'Runtime.exceptionThrown') logs.push('Error: ' + (d.params.exceptionDetails.exception?.description ?? d.params.exceptionDetails.text));
    };
    listeners.push(l);
    await S('Runtime.enable'); await S('Page.enable');
    await S('Emulation.setDeviceMetricsOverride', { width: W, height: H, deviceScaleFactor: 1, mobile: false });
    await S('Page.navigate', { url: 'file://' + path.join(dir, 'index.html') });
    await sleep(350);
    const ev = async (expr) => (await S('Runtime.evaluate', { expression: expr, returnByValue: true })).result.value;
    const centre = async (sel) => {
      const v = await ev(`(function(){var e=document.querySelector(${JSON.stringify(sel)});if(!e)return null;var r=e.getBoundingClientRect();return [r.left+r.width/2,r.top+r.height/2]})()`);
      return v;
    };
    const mouse = (type, x, y, extra = {}) => S('Input.dispatchMouseEvent', { type, x, y, button: 'left', buttons: type === 'mouseReleased' || type === 'mouseMoved' ? 0 : 1, clickCount: 1, ...extra });
    const bad = [];
    for (const st of steps) {
      const verb = VERBS.find((v) => v in st);
      const v = st[verb];
      if (verb === 'click') {
        const c = typeof v === 'string' ? await centre(v) : v;
        if (!c) bad.push('click: no ' + v); else { await mouse('mouseMoved', c[0], c[1]); await mouse('mousePressed', c[0], c[1]); await mouse('mouseReleased', c[0], c[1]); }
      } else if (verb === 'hover') {
        const c = typeof v === 'string' ? await centre(v) : v; if (!c) bad.push('hover: no ' + v); else await mouse('mouseMoved', c[0], c[1]);
      } else if (verb === 'focus') await ev(`document.querySelector(${JSON.stringify(v)}).focus()`);
      else if (verb === 'type') for (const ch of v) { await S('Input.dispatchKeyEvent', { type: 'keyDown', key: ch, text: ch }); await S('Input.dispatchKeyEvent', { type: 'keyUp', key: ch }); }
      else if (verb === 'press') {
        const k = KEYS[v] ?? { code: v.length === 1 ? 'Key' + v.toUpperCase() : v, vk: v.length === 1 ? v.toUpperCase().charCodeAt(0) : 0 };
        const modifiers = (st.ctrl ? 2 : 0) | (st.shift ? 8 : 0);
        await S('Input.dispatchKeyEvent', { type: k.text && !st.ctrl ? 'keyDown' : 'rawKeyDown', key: v, code: k.code, windowsVirtualKeyCode: k.vk, text: st.ctrl ? undefined : k.text ?? (v.length === 1 ? v : undefined), modifiers });
        await S('Input.dispatchKeyEvent', { type: 'keyUp', key: v, code: k.code, windowsVirtualKeyCode: k.vk, modifiers });
      } else if (verb === 'wait') await sleep(v);
      else if (verb === 'wheel') { const c = await centre(v[0]); await S('Input.dispatchMouseEvent', { type: 'mouseWheel', x: c[0], y: c[1], deltaX: v[1], deltaY: v[2] }); }
      else if (verb === 'drag') {
        const c = await centre(v[0]); await mouse('mouseMoved', c[0], c[1]); await mouse('mousePressed', c[0], c[1]);
        for (let i = 1; i <= 8; i++) { await sleep(16); await mouse('mouseMoved', c[0] + v[1] * i / 8, c[1] + v[2] * i / 8, { buttons: 1 }); }
        await mouse('mouseReleased', c[0] + v[1], c[1] + v[2]);
      } else if (verb === 'eval') await ev(v);
      else bad.push('unknown step ' + JSON.stringify(st));
      await sleep(40);
    }
    await sleep(150);
    const probe = await ev(probeJs);
    const shot = await S('Page.captureScreenshot', { format: 'png' });
    const od = path.join(out, name); fs.mkdirSync(od, { recursive: true });
    fs.writeFileSync(path.join(od, 'shot.png'), Buffer.from(shot.data, 'base64'));
    fs.writeFileSync(path.join(od, 'probe.txt'), probe ?? '');
    fs.writeFileSync(path.join(od, 'logs.txt'), [...logs, ...bad].join('\n'));
    listeners.splice(listeners.indexOf(l), 1);
    await send('Target.closeTarget', { targetId });
    results.push(name);
  }
} finally {
  try { ws.close(); } catch {}
  try { process.kill(pid); } catch {}
  await sleep(300);
  fs.rmSync(profile, { recursive: true, force: true });
}
console.log('reference done:', results.length, 'cases');
process.exit(0);
