// The page for the owner's other devices. It looks: watches, recent changes, pictures. It
// can change two things only: this browser's own notifications, and delete changes that
// are in its list, one by its bin or several that were ticked.
// Every address is relative, so it works wherever Tailscale mounts it.
const $ = (sel) => document.querySelector(sel);
const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const LABEL = { watching: 'Watching', paused: 'Paused', waiting: 'Waiting', problem: 'Problem' };
// a pairing code in the address of a browser that is paired already is not used, and not left there
if (location.hash) history.replaceState(null, '', location.pathname + location.search);
const asked = new URLSearchParams(location.search);
let open = asked.get('t') ? asked.get('watch') + '/' + asked.get('t') : null; // the change whose pictures are shown
let asking = null; // the change the user is asked about deleting
let picked = null; // while changes are being selected: the ones that are ticked
let askPicked = false; // the question about deleting the ticked ones is showing
const GONE = "This can't be undone.";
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
    if (picked) {
      const on = picked.has(key);
      return `<div class="change"><div class="line"><button type="button" class="row" role="checkbox" aria-checked="${on}" data-pick="${esc(key)}">
        <span class="tick" aria-hidden="true"></span><span class="time">${when(e.time)}</span><span class="name">${esc(e.name)}</span><span class="pct">${pct(e.percent)}</span></button></div></div>`;
    }
    const sure = key === asking ? `<div class="ask"><span>Delete the change of ${esc(e.name)} at ${when(e.time)} and its pictures? ${GONE}</span>
        <div class="acts"><button type="button" class="yes" data-delete="${esc(key)}">Delete</button><button type="button" data-cancel>Cancel</button></div></div>` : '';
    return `<div class="change${key === open ? ' on' : ''}"><div class="line"><button type="button" class="row" data-key="${esc(key)}" aria-expanded="${key === open}">
        <span class="time">${when(e.time)}</span><span class="name">${esc(e.name)}</span><span class="pct">${pct(e.percent)}</span></button>
        <button type="button" class="bin" data-ask="${esc(key)}" aria-label="Delete the change of ${esc(e.name)} at ${when(e.time)}">${BIN}</button></div>${sure}${shots}</div>`;
  }).join('') : '<p class="muted">When something changes, the before and after show up here.</p>';
  // beside the title: "Select", and while selecting how many are ticked and what to do with them
  const count = picked ? picked.size : 0;
  $('#tools').innerHTML = !state.recent.length ? ''
    : picked ? `<span class="count" role="status">${count} selected</span><button type="button" data-do="all">${count === state.recent.length ? 'None' : 'All'}</button><button type="button" class="danger" data-do="ask"${count ? '' : ' disabled'}>Delete${count ? ' ' + count : ''}</button><button type="button" data-do="done">Done</button>`
    : '<button type="button" data-do="select">Select</button>';
  $('#sure').innerHTML = picked && askPicked && count ? `<div class="ask" role="alertdialog" aria-label="Delete the selected changes"><span>Delete ${count === 1 ? '1 change and its pictures' : count + ' changes and their pictures'}? ${GONE}</span>
      <div class="acts"><button type="button" class="yes" data-do="delete">Delete ${count}</button><button type="button" data-do="cancel">Cancel</button></div></div>` : '';
  // the names start at one place, whatever the times before them say
  $('#recent').style.setProperty('--time-w', Math.max(0, ...state.recent.map((e) => when(e.time).length)) + 'ch');
}

// Where the keyboard is, as something that can be found again after the list is drawn anew.
function place() {
  const at = document.activeElement;
  if (!at || !at.dataset) return '';
  for (const name of ['pick', 'do', 'key', 'ask', 'delete']) if (name in at.dataset) return `[data-${name}="${CSS.escape(at.dataset[name])}"]`;
  return 'cancel' in at.dataset ? '[data-cancel]' : '';
}

let listed = []; // the changes in the list, as "watch/time"
async function refresh(force, focus) {
  try {
    const r = await fetch('api/state', { cache: 'no-store' });
    // not there: this browser is not paired any more. The same address now says how to pair.
    if (r.status === 404) return location.reload();
    if (!r.ok) throw new Error(r.status === 403 ? 'Only the owner of the computer can open this page.' : 'The computer answered ' + r.status + '.');
    const state = await r.json();
    listed = state.recent.map((e) => e.watch + '/' + e.time);
    if (asking && !listed.includes(asking)) asking = null;
    // a ticked change that is gone, from the computer or another device, is not counted
    if (picked) for (const key of [...picked]) if (!listed.includes(key)) picked.delete(key);
    if (picked && !picked.size) askPicked = false;
    if (!listed.length) { picked = null; askPicked = false; }
    const sig = JSON.stringify([state.watches, listed, open, asking, picked && [...picked], askPicked]);
    if (force || sig !== last) {
      last = sig;
      const at = focus || place();
      draw(state);
      // drawn anew, the button that was pressed is a new one: the keyboard goes on from it
      const next = at && (document.querySelector(at) || $('#tools button'));
      if (next) next.focus({ preventScroll: true });
    }
    note('');
  } catch (e) {
    note(e instanceof TypeError ? 'Cannot reach the computer. Region Watch may be closed, or this device is off Tailscale.' : e.message);
  }
}

function note(text) {
  $('#note').textContent = text;
  $('#note').hidden = !text;
}

// Asks the computer to delete these changes ("watch/time"), and says what went wrong, if
// anything. A change that was gone already is no trouble: it is gone.
async function remove(keys) {
  try {
    const r = await post('delete', { changes: keys.map((key) => { const [watch, time] = key.split('/'); return { watch, time: Number(time) }; }) });
    if (r.status === 429) return 'Too many deleted at once, so nothing was deleted. Try again in a minute.';
    const said = await r.json().catch(() => null);
    if (said && said.failed && said.failed.length) return `The computer could not delete ${said.failed.length === 1 ? '1 change' : said.failed.length + ' changes'}.`;
    return r.ok ? '' : 'The computer did not delete anything (' + r.status + ').';
  } catch { return 'Cannot reach the computer, so nothing was deleted.'; }
}

// "Select" and what follows it: tick, all or none, delete the ticked ones after one question.
document.addEventListener('click', async (e) => {
  const b = e.target.closest('#tools [data-do], #sure [data-do]');
  if (!b) return;
  const what = b.dataset.do;
  if (what === 'select') { picked = new Set(); asking = null; open = null; refresh(true); return; }
  if (what === 'done') { picked = null; askPicked = false; refresh(true, '[data-do="select"]'); return; }
  if (what === 'all') { picked = picked.size === listed.length ? new Set() : new Set(listed); askPicked = false; refresh(true); return; }
  if (what === 'ask') { askPicked = true; refresh(true, '[data-do="cancel"]'); return; }
  if (what === 'cancel') { askPicked = false; refresh(true, '[data-do="ask"]'); return; }
  if (what === 'delete') {
    b.disabled = true;
    const said = await remove([...picked]);
    // the selecting ends when they are gone; when nothing went, the ticks stay for another try
    if (!said) picked = null;
    askPicked = false;
    await refresh(true, '[data-do="select"]');
    if (said) note(said);
  }
});
document.addEventListener('keydown', (e) => {
  if (e.key !== 'Escape' || !picked) return;
  if (askPicked) { askPicked = false; refresh(true, '[data-do="ask"]'); } else { picked = null; refresh(true, '[data-do="select"]'); }
});

$('#recent').addEventListener('click', async (e) => {
  const tick = e.target.closest('[data-pick]');
  if (tick) {
    if (!picked) return;
    if (!picked.delete(tick.dataset.pick)) picked.add(tick.dataset.pick);
    askPicked = false;
    refresh(true);
    return;
  }
  const ask = e.target.closest('[data-ask]');
  if (ask) { asking = asking === ask.dataset.ask ? null : ask.dataset.ask; refresh(true); return; }
  if (e.target.closest('[data-cancel]')) { asking = null; refresh(true); return; }
  const yes = e.target.closest('[data-delete]');
  if (yes) {
    yes.disabled = true;
    const said = await remove([yes.dataset.delete]);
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
