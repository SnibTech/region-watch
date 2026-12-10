// The page for the owner's other devices. It only looks: watches, recent changes, pictures.
// Every address is relative, so it works wherever Tailscale mounts it.
const $ = (sel) => document.querySelector(sel);
const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const LABEL = { watching: 'Watching', paused: 'Paused', waiting: 'Waiting', problem: 'Problem' };
const asked = new URLSearchParams(location.search);
let open = asked.get('t') ? asked.get('watch') + '/' + asked.get('t') : null; // the change whose pictures are shown
let last = '';

function when(ms) {
  const d = new Date(ms);
  const time = d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false });
  const days = Math.round((new Date().setHours(0, 0, 0, 0) - new Date(ms).setHours(0, 0, 0, 0)) / 86400000);
  return (days === 0 ? '' : days === 1 ? 'Yesterday ' : d.toLocaleDateString([], { month: 'short', day: 'numeric' }) + ' ') + time;
}
const pct = (p) => (p >= 10 ? p.toFixed(0) : p.toFixed(1)) + '%';

function draw(state) {
  $('#watches').innerHTML = state.watches.length ? state.watches.map((w) => `<div class="card">
      <img class="thumb" alt="" src="pic/${esc(w.id)}/thumb.png?${Math.floor(state.now / 10000)}">
      <div class="text"><b>${esc(w.name)}</b><span class="muted">${esc(w.note && w.status !== 'watching' ? w.note : w.lastChange ? 'Last change ' + when(w.lastChange) : w.window ? w.window : 'No change yet')}</span></div>
      <span class="pill ${esc(w.status)}">${LABEL[w.status] || esc(w.status)}</span></div>`).join('')
    : '<p class="muted">Nothing is being watched on the computer yet.</p>';
  $('#recent').innerHTML = state.recent.length ? state.recent.map((e) => {
    const key = e.watch + '/' + e.time;
    const shots = key === open ? `<div class="shots">
        <figure><figcaption>Before</figcaption><img alt="Before the change" src="pic/${esc(e.watch)}/${esc(e.before)}"></figure>
        <figure><figcaption>After</figcaption><img alt="After the change" src="pic/${esc(e.watch)}/${esc(e.after)}"></figure></div>` : '';
    return `<div class="change${key === open ? ' on' : ''}"><button type="button" class="row" data-key="${esc(key)}" aria-expanded="${key === open}">
        <span class="time">${when(e.time)}</span><span class="name">${esc(e.name)}</span><span class="pct">${pct(e.percent)}</span></button>${shots}</div>`;
  }).join('') : '<p class="muted">When something changes, the before and after show up here.</p>';
}

async function refresh(force) {
  try {
    const r = await fetch('api/state', { cache: 'no-store' });
    if (!r.ok) throw new Error(r.status === 403 ? 'Only the owner of the computer can open this page.' : 'The computer answered ' + r.status + '.');
    const state = await r.json();
    const sig = JSON.stringify([state.watches, state.recent.map((e) => e.time), open]);
    if (force || sig !== last) { last = sig; draw(state); }
    note('');
  } catch (e) {
    note(e instanceof TypeError ? 'Cannot reach the computer. Region Watch may be closed, or this device is off Tailscale.' : e.message);
  }
}

function note(text) {
  $('#note').textContent = text;
  $('#note').hidden = !text;
}

$('#recent').addEventListener('click', (e) => {
  const row = e.target.closest('[data-key]');
  if (!row) return;
  open = open === row.dataset.key ? null : row.dataset.key;
  refresh(true);
});

// ---------- notifications in this browser ----------

const post = (what, body) => fetch('api/' + what, { method: 'POST', headers: { 'Content-Type': 'application/json', 'X-Region-Watch': '1' }, body: JSON.stringify(body) });

async function setUpPush() {
  const btn = $('#push');
  const hint = document.createElement('p');
  hint.className = 'note';
  const iphone = /iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1);
  const installed = window.matchMedia('(display-mode: standalone)').matches || navigator.standalone === true;
  if (!('serviceWorker' in navigator) || !('PushManager' in window) || !('Notification' in window)) {
    if (iphone && !installed) {
      hint.textContent = 'For notifications on iPhone or iPad: tap Share, then "Add to Home Screen", and open Region Watch from there.';
      $('header').after(hint);
    }
    return;
  }
  const reg = await navigator.serviceWorker.register('sw.js');
  const label = (on) => { btn.textContent = on ? 'Notifications on' : 'Turn on notifications'; btn.setAttribute('aria-pressed', on); btn.hidden = false; };
  let sub = await reg.pushManager.getSubscription();
  if (sub) post('subscribe', sub.toJSON()).catch(() => {}); // keep the computer's list in step
  label(!!sub);
  btn.addEventListener('click', async () => {
    btn.disabled = true;
    try {
      sub = await reg.pushManager.getSubscription();
      if (sub) {
        await post('unsubscribe', { endpoint: sub.endpoint });
        await sub.unsubscribe();
        label(false);
      } else {
        if (await Notification.requestPermission() !== 'granted') { note('Notifications are blocked for this page in the browser\'s settings.'); return; }
        const key = (await (await fetch('api/push-key')).text()).trim();
        const raw = atob(key.replace(/-/g, '+').replace(/_/g, '/'));
        sub = await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: Uint8Array.from(raw, (c) => c.charCodeAt(0)) });
        const r = await post('subscribe', sub.toJSON());
        if (!r.ok) { await sub.unsubscribe(); throw new Error('The computer did not accept this browser (' + r.status + ').'); }
        label(true);
      }
    } catch (e) {
      note('Could not change notifications: ' + e.message);
    } finally {
      btn.disabled = false;
    }
  });
}

refresh(true);
setInterval(() => { if (!document.hidden) refresh(false); }, 5000);
document.addEventListener('visibilitychange', () => { if (!document.hidden) refresh(false); });
setUpPush().catch(() => {});
