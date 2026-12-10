// The page for the owner's other devices, scoped by watch. The front page lists the
// watches this browser may see. A watch has a page of its own with only its changes, their
// before and after pictures, and Select / All / Delete inside that watch. The page can
// change three things only: this browser's own notifications, which watches notify this
// browser, and delete changes of the watch that is open.
// Every address is relative, so it works wherever Tailscale mounts it.
const $ = (sel) => document.querySelector(sel);
const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const LABEL = { watching: 'Watching', paused: 'Paused', waiting: 'Waiting', problem: 'Problem' };
// a pairing code in the address of a browser that is paired already is not used, and not left there
if (location.hash) history.replaceState(null, '', location.pathname + location.search);
// Which watch's page this is, from the address: "?watch=<id>", and with "&t=<time>" (what
// a tap on a notification opens) that change with its pictures. No watch: the front page.
let at = null;       // the open watch's id
let open = null;     // the change whose pictures are shown, as "watch/time"
let asking = null;   // the change the user is asked about deleting
let picked = null;   // while changes are being selected: the ones that are ticked
let askPicked = false; // the question about deleting the ticked ones is showing
let older = [];      // changes older than the newest page, asked for with "Show older"
let more = false;    // older changes are left on the computer
let listed = [];     // the changes in the list, as "watch/time"
let last = '';
function route() {
  const asked = new URLSearchParams(location.search);
  at = asked.get('watch');
  open = at && asked.get('t') ? at + '/' + asked.get('t') : null;
  asking = null; picked = null; askPicked = false; older = []; more = false; listed = []; last = '';
  $('#front').hidden = !!at;
  // what the other page showed is not kept under this one
  if (at) $('#watches').innerHTML = ''; else { $('#watch').innerHTML = ''; $('#recent').innerHTML = ''; $('#tools').innerHTML = ''; $('#sure').innerHTML = ''; $('#older').hidden = true; }
  $('#one').hidden = !at;
}
const GONE = "This can't be undone.";
const BIN = '<svg aria-hidden="true" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3"/></svg>';
const BELL = '<svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 16V11a6 6 0 0 1 12 0v5l2 2H4zM10 21h4"/></svg>';

// When something happened, written the way the app's own window writes it: the time
// today, "Yesterday 23:51", "Dec 8 23:51".
function when(ms) {
  const d = new Date(ms);
  const days = Math.round((new Date().setHours(0, 0, 0, 0) - new Date(ms).setHours(0, 0, 0, 0)) / 86400000);
  const day = days === 0 ? '' : days === 1 ? 'Yesterday ' : d.toLocaleDateString([], { month: 'short', day: 'numeric' }) + ' ';
  return day + d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false });
}
const pct = (p) => (p >= 10 ? p.toFixed(0) : p.toFixed(1)) + '%';
const count = (n) => (n === 1 ? '1 change' : n + ' changes');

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

// The switch that says whether a watch notifies this browser. Only there while this
// browser has notifications on, and only for a watch that notifies at all.
const bell = (w, words) => (w.notify === null || w.notify === undefined || !w.alerts ? '' : `<button type="button" class="bell${words ? ' wide' : ''}" role="switch" aria-checked="${w.notify}" data-notify="${esc(w.id)}" aria-label="Notify this device about ${esc(w.name)}">${BELL}${words ? '<span>Notify this device</span>' : ''}<i aria-hidden="true"></i></button>`);
// under a watch's name: when it last changed, and how many changes it has
const meta = (w) => (w.lastChange ? ['Last change ' + when(w.lastChange), count(w.changes)] : [w.window ? w.window : 'No change yet']);
const lines = (w) => meta(w).map((line) => `<span class="muted">${esc(line)}</span>`).join('');

// The front page: the watches, each a way into its own page.
function drawFront(state) {
  $('#watches').innerHTML = state.watches.length ? state.watches.map((w) => `<div class="card w">
      <a class="go" href="?watch=${encodeURIComponent(w.id)}" data-go="${esc(w.id)}" aria-label="${esc(w.name)}, ${LABEL[w.status] || esc(w.status)}, ${esc(meta(w).join(', '))}">
        <img class="thumb" alt="" src="pic/${esc(w.id)}/thumb.png?${Math.floor(state.now / 10000)}">
        <span class="text"><b>${esc(w.name)}</b>${lines(w)}</span></a>
      <span class="side"><span class="pill ${esc(w.status)}">${LABEL[w.status] || esc(w.status)}</span>${bell(w, false)}</span>
      ${w.note && w.status !== 'watching' ? `<p class="msg${w.status === 'problem' ? ' bad' : ''}">${esc(w.note)}</p>` : ''}</div>`).join('')
    : '<p class="muted">No watch to show here. Either nothing is being watched on the computer yet, or this device was not given any watch.</p>';
}

// One watch's own page: the watch, then its changes and nothing else.
function drawOne(state) {
  const w = state.watch;
  const all = state.changes;
  document.title = w.name + ' · Region Watch';
  $('#watch').innerHTML = `<div class="card w">
      <span class="go"><img class="thumb" alt="" src="pic/${esc(w.id)}/thumb.png?${Math.floor(state.now / 10000)}">
        <span class="text"><b>${esc(w.name)}</b>${lines(w)}</span></span>
      <span class="side"><span class="pill ${esc(w.status)}">${LABEL[w.status] || esc(w.status)}</span></span>
      ${w.note && w.status !== 'watching' ? `<p class="msg${w.status === 'problem' ? ' bad' : ''}">${esc(w.note)}</p>` : ''}</div>
    ${bell(w, true)}${state.notifications && !w.alerts ? '<p class="muted">This watch does not notify: "Show a notification" is off for it on the computer.</p>' : ''}`;
  $('#recent').innerHTML = all.length ? all.map((e) => {
    const key = e.watch + '/' + e.time;
    const shots = key === open ? `<div class="shots">
        <figure><figcaption>Before</figcaption><img alt="Before the change" src="pic/${esc(e.watch)}/${esc(e.before)}"></figure>
        <figure><figcaption>After</figcaption><img alt="After the change" src="pic/${esc(e.watch)}/${esc(e.after)}"></figure></div>` : '';
    if (picked) {
      const on = picked.has(key);
      return `<div class="change"><div class="line"><button type="button" class="row" role="checkbox" aria-checked="${on}" data-pick="${esc(key)}">
        <span class="tick" aria-hidden="true"></span><span class="time">${when(e.time)}</span><span class="name"></span><span class="pct">${pct(e.percent)}</span></button></div></div>`;
    }
    const sure = key === asking ? `<div class="ask"><span>Delete the change at ${when(e.time)} and its pictures? ${GONE}</span>
        <div class="acts"><button type="button" class="yes" data-delete="${esc(key)}">Delete</button><button type="button" data-cancel>Cancel</button></div></div>` : '';
    return `<div class="change${key === open ? ' on' : ''}"><div class="line"><button type="button" class="row" data-key="${esc(key)}" aria-expanded="${key === open}">
        <span class="time">${when(e.time)}</span><span class="name"></span><span class="pct">${pct(e.percent)}</span></button>
        <button type="button" class="bin" data-ask="${esc(key)}" aria-label="Delete the change at ${when(e.time)}">${BIN}</button></div>${sure}${shots}</div>`;
  }).join('') : '<p class="muted">When this watch changes, the before and after show up here.</p>';
  $('#older').hidden = !more || !!picked;
  // beside the title: "Select", and while selecting how many are ticked and what to do with them
  const n = picked ? picked.size : 0;
  $('#tools').innerHTML = !all.length ? ''
    : picked ? `<span class="count" role="status">${n} selected</span><button type="button" data-do="all">${n === all.length ? 'None' : 'All'}</button><button type="button" class="danger" data-do="ask"${n ? '' : ' disabled'}>Delete${n ? ' ' + n : ''}</button><button type="button" data-do="done">Done</button>`
    : '<button type="button" data-do="select">Select</button>';
  $('#sure').innerHTML = picked && askPicked && n ? `<div class="ask" role="alertdialog" aria-label="Delete the selected changes"><span>Delete ${n === 1 ? '1 change and its pictures' : n + ' changes and their pictures'}? ${GONE}</span>
      <div class="acts"><button type="button" class="yes" data-do="delete">Delete ${n}</button><button type="button" data-do="cancel">Cancel</button></div></div>` : '';
  $('#recent').style.setProperty('--time-w', Math.max(0, ...all.map((e) => when(e.time).length)) + 'ch');
}

// Where the keyboard is, as something that can be found again after the list is drawn anew.
function place() {
  const el = document.activeElement;
  if (!el || !el.dataset) return '';
  for (const name of ['pick', 'do', 'key', 'ask', 'delete', 'go', 'notify']) if (name in el.dataset) return `[data-${name}="${CSS.escape(el.dataset[name])}"]`;
  return 'cancel' in el.dataset ? '[data-cancel]' : '';
}

async function refresh(force, focus) {
  const page = at;
  try {
    const r = await fetch(page ? 'api/watch/' + encodeURIComponent(page) : 'api/state', { cache: 'no-store' });
    if (page !== at) return; // another page was opened meanwhile
    // The watch is not there: deleted on the computer, or not one this device may see.
    // Or nothing is there at all: this browser is not paired any more, and the same
    // address now says how to pair.
    if (r.status === 404) {
      if (!page) return location.reload();
      const front = await fetch('api/state', { cache: 'no-store' });
      if (front.status === 404) return location.reload();
      history.replaceState(null, '', location.pathname);
      route();
      note('That watch is not here any more.');
      return refresh(true);
    }
    if (!r.ok) throw new Error(r.status === 403 ? 'Only the owner of the computer can open this page.' : 'The computer answered ' + r.status + '.');
    const state = await r.json();
    if (page) {
      // the newest page from the computer, then the older ones that were asked for
      const oldest = state.changes.length ? state.changes[state.changes.length - 1].time : Infinity;
      older = older.filter((e) => e.time < oldest);
      if (!older.length) more = state.more;
      state.changes = state.changes.concat(older);
      listed = state.changes.map((e) => e.watch + '/' + e.time);
      if (asking && !listed.includes(asking)) asking = null;
      // a ticked change that is gone, from the computer or another device, is not counted
      if (picked) for (const key of [...picked]) if (!listed.includes(key)) picked.delete(key);
      if (picked && !picked.size) askPicked = false;
      if (!listed.length) { picked = null; askPicked = false; }
    } else document.title = 'Region Watch';
    const sig = JSON.stringify([page, state.watches || state.watch, listed, open, asking, picked && [...picked], askPicked, more, state.notifications]);
    if (force || sig !== last) {
      last = sig;
      const was = focus || place();
      if (page) drawOne(state); else drawFront(state);
      // drawn anew, the button that was pressed is a new one: the keyboard goes on from it
      const next = was && (document.querySelector(was) || (page ? $('#tools button') : null));
      if (next) next.focus({ preventScroll: true });
    }
    if (!force) note('');
  } catch (e) {
    note(e instanceof TypeError ? 'Cannot reach the computer. Region Watch may be closed, or this device is off Tailscale.' : e.message);
  }
}

function note(text) {
  $('#note').textContent = text;
  $('#note').hidden = !text;
}

// From the front page into a watch's page and back, without loading the page again. The
// browser's own back button does the same, and the address survives a reload.
function go(search) {
  history.pushState(null, '', location.pathname + search);
  route();
  note('');
  window.scrollTo(0, 0);
  return refresh(true, search ? '#back' : '');
}
window.addEventListener('popstate', () => { route(); refresh(true); });
document.addEventListener('click', (e) => {
  const link = e.target.closest('a[data-go], #back');
  if (!link || e.metaKey || e.ctrlKey || e.shiftKey || e.button) return;
  e.preventDefault();
  const from = at;
  go(link.id === 'back' ? '' : '?watch=' + encodeURIComponent(link.dataset.go)).then(() => { if (link.id === 'back' && from) document.querySelector(`[data-go="${CSS.escape(from)}"]`)?.focus({ preventScroll: true }); });
});

// "Show older": the next page of this watch's changes.
$('#older').addEventListener('click', async () => {
  const page = at;
  const before = Number(listed[listed.length - 1].split('/')[1]);
  $('#older').disabled = true;
  try {
    const r = await fetch('api/watch/' + encodeURIComponent(page) + '?before=' + before, { cache: 'no-store' });
    if (r.ok && page === at) {
      const said = await r.json();
      older = older.concat(said.changes);
      more = said.more;
    }
  } catch { note('Cannot reach the computer.'); }
  $('#older').disabled = false;
  refresh(true);
});

// Whether a watch notifies this browser.
document.addEventListener('click', async (e) => {
  const b = e.target.closest('[data-notify]');
  if (!b) return;
  const on = b.getAttribute('aria-checked') !== 'true';
  b.disabled = true;
  const r = await post('notify', { watch: b.dataset.notify, on }).catch(() => null);
  if (!r || !r.ok) note(r && r.status === 409 ? 'Turn on notifications for this browser first.' : 'The computer did not take that.');
  await refresh(true, `[data-notify="${CSS.escape(b.dataset.notify)}"]`);
});

// Asks the computer to delete these changes ("watch/time") of the open watch, and says
// what went wrong, if anything. A change that was gone already is no trouble: it is gone.
async function remove(keys) {
  // only ever changes of the watch whose page this is
  const mine = keys.map((key) => key.split('/')).filter(([watch]) => watch === at);
  if (!mine.length) return '';
  try {
    const r = await post('delete', { changes: mine.map(([watch, time]) => ({ watch, time: Number(time) })) });
    if (r.status === 429) return 'Too many deleted at once, so nothing was deleted. Try again in a minute.';
    const said = await r.json().catch(() => null);
    if (said && said.failed && said.failed.length) return `The computer could not delete ${said.failed.length === 1 ? '1 change' : said.failed.length + ' changes'}.`;
    older = older.filter((e) => !keys.includes(e.watch + '/' + e.time));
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
    // 50 at most go in one request
    const keys = [...picked];
    let said = '';
    for (let i = 0; i < keys.length && !said; i += 50) said = await remove(keys.slice(i, i + 50));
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
        pushNote('Notifications are on for this browser. Each watch has its own switch. "Test" in Region Watch\'s Settings on the computer sends one now.');
      }
    } catch (e) {
      pushNote('Could not change notifications: ' + e.message);
    } finally {
      btn.disabled = false;
      refresh(true); // the watches' own switches come and go with this one
    }
  });
}

route();
refresh(true);
setInterval(() => { if (!document.hidden) refresh(false); }, 5000);
document.addEventListener('visibilitychange', () => { if (!document.hidden) refresh(false); });
setUpPush().catch((e) => pushNote('Notifications could not be set up in this browser: ' + e.message));
