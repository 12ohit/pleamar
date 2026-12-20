// The sidebar's logic. Everything the system gives comes through `pleamar.sys`, under the permissions
// the <meta name="pleamar-permissions"> tag declares; nothing else is reachable.
const $ = (id) => document.getElementById(id);

// ── clock ─────────────────────────────────────────────────────
pleamar.sys.watch('clock', (c) => {
  $('clock').textContent = c.time;
  $('date').textContent = c.date || '';
});

// ── workspaces ────────────────────────────────────────────────
pleamar.sys.watch('workspaces', (w) => {
  const box = $('desks');
  box.replaceChildren(...w.list.slice(0, 10).map((d) => {
    const b = document.createElement('button');
    b.textContent = d.id;
    b.className = (d.id === w.active ? 'on ' : '') + (d.windows > 0 ? 'busy' : '');
    b.onclick = () => pleamar.sys.call('workspaces.focus', d.id);
    return b;
  }));
});

// ── volume ────────────────────────────────────────────────────
let dragging = false;
pleamar.sys.watch('audio', (a) => {
  $('vol-text').textContent = a.muted ? 'muted' : Math.round(a.volume * 100) + ' %';
  $('mute').textContent = a.muted ? 'Unmute' : 'Mute';
  if (!dragging) $('vol').value = Math.round(a.volume * 100);
});
$('vol').addEventListener('input', (e) => { dragging = true; pleamar.sys.call('audio.volume', e.target.value / 100); });
$('vol').addEventListener('change', () => { dragging = false; });
$('mute').onclick = () => pleamar.sys.call('audio.mute');

// ── battery (a desktop machine answers present: false) ────────
pleamar.sys.watch('battery', (b) => {
  $('power').hidden = !b.present;
  if (!b.present) return;
  $('bat-text').textContent = Math.round(b.percent) + ' %' + (b.charging ? ' ⚡' : '');
  $('bat').value = b.percent;
});

// ── buttons ───────────────────────────────────────────────────
$('launch').onclick = () => pleamar.emit('launcher');            // the scene (or the WM) opens its launcher
$('off').onclick = () => pleamar.run('wlogout', []).catch((e) => console.warn(e.message));
