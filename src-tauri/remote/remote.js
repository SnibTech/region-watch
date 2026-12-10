// The page for the owner's other devices. It looks: watches, recent changes, pictures. It
// can change two things only: this browser's own notifications, and delete one change.
// Every address is relative, so it works wherever Tailscale mounts it.
const $ = (sel) => document.querySelector(sel);
const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const LABEL = { watching: 'Watching', paused: 'Paused', waiting: 'Waiting', problem: 'Problem' };
const asked = new URLSearchParams(location.search);
let open = asked.get('t') ? asked.get('watch') + '/' + asked.get('t') : null; // the change whose pictures are shown
let asking = null; // the change the user is asked about deleting
let last = '';
const BIN = '<svg aria-hidden="true" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3"/></svg>';

// When something happened, written the way the app's own window writes it: the time
// today, "Yesterday 23:51", "Dec 8 23:51".
function when(ms) {
  const d = new Date(ms);
  const days = Math.round((new Date().setHours(0, 0, 0, 0) - new Date(ms).setHours(0, 0, 0, 0)) / 86400000);
  const day = days === 0 ? '' : days === 1 ? 'Yesterday ' : d.toLocaleDateString([], { month: 'short', day: 'numeric' }) + ' ';
  return day + d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false });
}
const pct = (p) => (p >= 10 ? p.toFixed(0) : p.toFixed(1)) + '%';

// Every status pill as wide as the widest status word in the font in use.
function sizePills() {
  const probe = document.createElement('span');
  probe.className = 'pill';
  probe.style.cssText = 'position:absolute;visibility:hidden;width:auto;padding:3px 10px';
  document.body.append(probe);
  let widest = 0;
  for (const word of Object.values(LABEL)) { probe.textContent = word; widest = Math.max(widest, probe.getBoundingClientRect().width); }
  probe.remove();
  if (widest) document.documentElement.style.setProperty('--pill-w', Math.ceil(widest) + 'px');
}
sizePills();
if (document.fonts) document.fonts.ready.then(sizePills);

function draw(state) {
  $('#watches').innerHTML = state.watches.length ? state.watches.map((w) => `<div class="card">
      <img class="thumb" alt="" src="pic/${esc(w.id)}/thumb.png?${Math.floor(state.now / 10000)}">
      <div class="text"><b>${esc(w.name)}</b><span class="muted">${esc(w.lastChange ? 'Last change ' + when(w.lastChange) : w.window ? w.window : 'No change yet')}</span></div>
      <span class="pill ${esc(w.status)}">${LABEL[w.status] || esc(w.status)}</span>
      ${w.note && w.status !== 'watching' ? `<p class="msg${w.status === 'problem' ? ' bad' : ''}">${esc(w.note)}</p>` : ''}</div>`).join('')
    : '<p class="muted">Nothing is being watched on the computer yet.</p>';
  $('#recent').innerHTML = state.recent.length ? state.recent.map((e) => {
    const key = e.watch + '/' + e.time;
    const shots = key === open ? `<div class="shots">
        <figure><figcaption>Before</figcaption><img alt="Before the change" src="pic/${esc(e.watch)}/${esc(e.before)}"></figure>
        <figure><figcaption>After</figcaption><img alt="After the change" src="pic/${esc(e.watch)}/${esc(e.after)}"></figure></div>` : '';
    const sure = key === asking ? `<div class="ask"><span>Delete the change of ${esc(e.name)} at ${when(e.time)} and its pictures? This can't be undone.</span>
        <div class="acts"><button type="button" class="yes" data-delete="${esc(key)}">Delete</button><button type="button" data-cancel>Cancel</button></div></div>` : '';
    return `<div class="change${key === open ? ' on' : ''}"><div class="line"><button type="button" class="row" data-key="${esc(key)}" aria-expanded="${key === open}">
        <span class="time">${when(e.time)}</span><span class="name">${esc(e.name)}</span><span class="pct">${pct(e.percent)}</span></button>
        <button type="button" class="bin" data-ask="${esc(key)}" aria-label="Delete the change of ${esc(e.name)} at ${when(e.time)}">${BIN}</button></div>${sure}${shots}</div>`;
  }).join('') : '<p class="muted">When something changes, the before and after show up here.</p>';
  // the names start at one place, whatever the times before them say
  $('#recent').style.setProperty('--time-w', Math.max(0, ...state.recent.map((e) => when(e.time).length)) + 'ch');
}

async function refresh(force) {
  try {
    const r = await fetch('api/state', { cache: 'no-store' });
    if (!r.ok) throw new Error(r.status === 403 ? 'Only the owner of the computer can open this page.' : 'The computer answered ' + r.status + '.');
    const state = await r.json();
    if (asking && !state.recent.some((e) => e.watch + '/' + e.time === asking)) asking = null;
    const sig = JSON.stringify([state.watches, state.recent.map((e) => e.time), open, asking]);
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

$('#recent').addEventListener('click', async (e) => {
  const ask = e.target.closest('[data-ask]');
  if (ask) { asking = asking === ask.dataset.ask ? null : ask.dataset.ask; refresh(true); return; }
  if (e.target.closest('[data-cancel]')) { asking = null; refresh(true); return; }
  const yes = e.target.closest('[data-delete]');
  if (yes) {
    const [watch, time] = yes.dataset.delete.split('/');
    yes.disabled = true;
    let said = '';
    try {
      const r = await post('delete', { watch, time: Number(time) });
      // 404: it is gone already, from the computer or another device
      if (!r.ok && r.status !== 404) said = r.status === 429 ? 'Too many deleted at once. Try again in a minute.' : 'The computer did not delete it (' + r.status + ').';
    } catch { said = 'Cannot reach the computer, so nothing was deleted.'; }
    asking = null;
    if (open === yes.dataset.delete) open = null;
    await refresh(true);
    if (said) note(said);
    return;
  }
  const row = e.target.closest('[data-key]');
  if (!row) return;
  open = open === row.dataset.key ? null : row.dataset.key;
  refresh(true);
});

// ---------- notifications in this browser ----------

const post = (what, body) => fetch('api/' + what, { method: 'POST', headers: { 'Content-Type': 'application/json', 'X-Region-Watch': '1' }, body: JSON.stringify(body) });

// What this browser can do about notifications, in words. Kept apart from the note about
// reaching the computer, which comes and goes with every look.
function pushNote(text) {
  $('#push-note').textContent = text;
  $('#push-note').hidden = !text;
}

// Why there is no button, when there is none: always one sentence, never nothing.
function whyNoPush() {
  const iphone = /iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1);
  const installed = window.matchMedia('(display-mode: standalone)').matches || navigator.standalone === true;
  if (!window.isSecureContext) return 'Notifications need the https address of this page, the one Region Watch shows in its Settings.';
  if ('serviceWorker' in navigator && 'PushManager' in window && 'Notification' in window) return '';
  if (iphone && !installed) return 'For notifications on iPhone or iPad: tap Share, then "Add to Home Screen", and open Region Watch from the Home Screen. The button to turn them on is there.';
  if (iphone) return 'Notifications need iOS or iPadOS 16.4 or newer.';
  return 'This browser cannot show notifications from a web page. Chrome, Edge, Firefox and Safari can; a private window cannot.';
}

async function setUpPush() {
  const btn = $('#push');
  const why = whyNoPush();
  if (why) { pushNote(why); return; }
  const reg = await navigator.serviceWorker.register('sw.js');
  const label = (on) => { btn.textContent = on ? 'Notifications on' : 'Turn on notifications'; btn.setAttribute('aria-pressed', on); btn.hidden = false; };
  // the button first: whatever goes wrong after this, there is something to press
  label(false);
  let sub = await reg.pushManager.getSubscription();
  if (sub) post('subscribe', sub.toJSON()).catch(() => {}); // keep the computer's list in step
  label(!!sub);
  if (!sub && Notification.permission === 'denied') pushNote('Notifications are blocked for this page. Allow them in the browser\'s settings for this site, then press the button.');
  btn.addEventListener('click', async () => {
    btn.disabled = true;
    pushNote('');
    try {
      sub = await reg.pushManager.getSubscription();
      if (sub) {
        await post('unsubscribe', { endpoint: sub.endpoint });
        await sub.unsubscribe();
        label(false);
      } else {
        if (await Notification.requestPermission() !== 'granted') { pushNote('Notifications are blocked for this page. Allow them in the browser\'s settings for this site, then press the button again.'); return; }
        const key = (await (await fetch('api/push-key')).text()).trim();
        const raw = atob(key.replace(/-/g, '+').replace(/_/g, '/'));
        sub = await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: Uint8Array.from(raw, (c) => c.charCodeAt(0)) });
        const r = await post('subscribe', sub.toJSON());
        if (!r.ok) { await sub.unsubscribe(); throw new Error('The computer did not accept this browser (' + r.status + ').'); }
        label(true);
        pushNote('Notifications are on for this browser. "Test" in Region Watch\'s Settings on the computer sends one now.');
      }
    } catch (e) {
      pushNote('Could not change notifications: ' + e.message);
    } finally {
      btn.disabled = false;
    }
  });
}

refresh(true);
setInterval(() => { if (!document.hidden) refresh(false); }, 5000);
document.addEventListener('visibilitychange', () => { if (!document.hidden) refresh(false); });
setUpPush().catch((e) => pushNote('Notifications could not be set up in this browser: ' + e.message));
