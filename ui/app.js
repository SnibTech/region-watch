// The main window: Watches, Edit watch, History and Settings.
// Inline style attributes are blocked by the page's security policy, so every dynamic
// position or picture is set through the DOM after the HTML is in place.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (sel, root = document) => root.querySelector(sel);
const $$ = (sel, root = document) => [...root.querySelectorAll(sel)];
const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));

const INTERVALS = [[1000, '1 second'], [2000, '2 seconds'], [5000, '5 seconds'], [10000, '10 seconds'], [30000, '30 seconds'], [60000, '1 minute']];
const QUIET = [[0, 'No pause'], [30, '30 seconds'], [300, '5 minutes'], [1800, '30 minutes']];
const KEEP = [[1, '1 day'], [7, '7 days'], [30, '30 days'], [90, '90 days']];
const CLOCK = '<svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/></svg>';

let state = null;
let view = 'watches';
let draft = null; // the watch being made or edited
let hist = { id: null, events: [], time: null, showDiff: false };
const pictures = new Map(); // saved change pictures never change, so they are fetched once

const time = (ms) => new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false });
const shortTime = (ms) => new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false });
const pct = (p) => (p >= 10 ? p.toFixed(0) : p.toFixed(1)) + '%';
const every = (ms) => (ms >= 60000 ? ms / 60000 + ' min' : ms / 1000 + ' s');
const options = (list, value) => list.map(([v, label]) => `<option value="${v}"${v === value ? ' selected' : ''}>${label}</option>`).join('');

function dayLabel(ms) {
  const d = new Date(ms);
  const days = Math.round((new Date().setHours(0, 0, 0, 0) - new Date(ms).setHours(0, 0, 0, 0)) / 86400000);
  if (days === 0) return 'Today';
  if (days === 1) return 'Yesterday';
  return d.toLocaleDateString([], { weekday: 'short', month: 'short', day: 'numeric' });
}

let toastTimer = 0;
function fail(error) {
  const el = $('#toast');
  el.textContent = String(error);
  el.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { el.hidden = true; }, 6000);
}
const call = (cmd, args) => invoke(cmd, args).catch((e) => { fail(e); throw e; });

/** Fills every <img data-pic="watch/file.png"> under `root`. */
function loadPictures(root, cache) {
  for (const img of $$('img[data-pic]', root)) {
    const path = img.dataset.pic;
    const known = cache && pictures.get(path);
    if (known) { img.src = known; continue; }
    invoke('picture', { path }).then((url) => {
      if (cache) pictures.set(path, url);
      img.src = url;
    }).catch(() => { img.hidden = true; });
  }
}

function show(next) {
  view = next;
  for (const s of $$('main > section')) s.hidden = s.id !== view;
  const tab = view === 'edit' ? 'watches' : view;
  for (const b of $$('.tabs button')) {
    if (b.dataset.tab === tab) b.setAttribute('aria-current', 'page');
    else b.removeAttribute('aria-current');
  }
  render();
}

function render() {
  if (!state) return;
  if (view === 'watches') renderWatches();
  if (view === 'edit') renderEdit();
  if (view === 'history') renderHistory();
  if (view === 'settings') renderSettings();
}

async function refresh() {
  state = await call('get_state');
  if (view === 'history' && hist.id) await loadHistory(hist.id, hist.time);
  else if (view !== 'edit') render(); // never redraw a form someone is typing in
}

// ---------- Watches ----------

function statusOf(item) {
  if (!item.watch.enabled || state.pausedAll) return ['paused', 'Paused'];
  if (item.error) return ['problem', 'Problem'];
  if (item.unseen) return ['changed', 'Changed'];
  return ['watching', 'Watching'];
}

// macOS only: without the Screen Recording permission a capture shows just the wallpaper.
function accessBanner() {
  if (state.screenAccess !== false) return '';
  return '<div class="banner bad"><span>Region Watch is not allowed to see the screen. Turn it on under Privacy &amp; Security → Screen Recording, then quit and open Region Watch again.</span><button type="button" class="link push" data-do="access">Open settings</button></div>';
}

function renderWatches() {
  const el = $('#watches');
  if (!state.watches.length) {
    el.innerHTML = `<h1>Watches</h1>${accessBanner()}
      <p class="empty"><b>Nothing is being watched yet</b>Pick a part of the screen and Region Watch tells you when it changes.</p>
      <div class="bottom"><button type="button" class="btn primary" data-do="new">+ New watch</button></div>`;
    return;
  }
  const rows = state.watches.map((item) => {
    const w = item.watch;
    const [cls, label] = statusOf(item);
    const meta = item.error && w.enabled
      ? `<span class="meta bad">${esc(item.error)}</span>`
      : `<span class="meta">${w.w} × ${w.h} · ${every(w.intervalMs)} · ${w.threshold}%</span>`;
    return `<div class="watch ${cls}">
      <div class="thumb"><img alt="" data-pic="${esc(w.id)}/thumb.png"></div>
      <button type="button" class="text" data-do="edit" data-id="${esc(w.id)}" aria-label="Edit ${esc(w.name)}"><span class="name">${esc(w.name)}</span>${meta}</button>
      <button type="button" class="icon" data-do="history" data-id="${esc(w.id)}" aria-label="History of ${esc(w.name)}" title="History">${CLOCK}</button>
      <span class="pill ${cls}">${label}</span>
      <input type="checkbox" data-do="toggle" data-id="${esc(w.id)}" aria-label="Watch ${esc(w.name)}"${w.enabled ? ' checked' : ''}>
    </div>`;
  }).join('');
  const recent = state.recent.map((e) => `<button type="button" class="row recent" data-do="history" data-id="${esc(e.watch)}" data-time="${e.time}">
      <span class="time muted">${shortTime(e.time)}</span><span>${esc(e.name)}</span><span class="pct">${pct(e.percent)}</span></button>`).join('');
  el.innerHTML = `<h1>Watches</h1>
    ${accessBanner()}${state.pausedAll ? '<div class="banner"><span>All watches are paused.</span><button type="button" class="link push" data-do="resume">Resume</button></div>' : ''}
    <div class="list">${rows}</div>
    ${recent ? `<h2>Recent changes</h2><div class="list">${recent}</div>` : ''}
    <div class="bottom"><button type="button" class="btn primary" data-do="new">+ New watch</button></div>`;
  loadPictures(el, false);
}

$('#watches').addEventListener('click', (e) => {
  const b = e.target.closest('[data-do]');
  if (!b) return;
  const id = b.dataset.id;
  if (b.dataset.do === 'new') {
    draft = { id: '', name: 'Watch ' + (state.watches.length + 1), x: 0, y: 0, w: 0, h: 0, intervalMs: 2000, threshold: 1.5, ignoreFaint: true, quietS: 30, notify: true, enabled: true, preview: null };
    call('start_picker').catch(() => {});
  }
  if (b.dataset.do === 'edit') {
    draft = { ...state.watches.find((i) => i.watch.id === id).watch, preview: null };
    show('edit');
  }
  if (b.dataset.do === 'history') openHistory(id, b.dataset.time ? Number(b.dataset.time) : null);
  if (b.dataset.do === 'toggle') call('set_enabled', { id, enabled: b.checked });
  if (b.dataset.do === 'resume') call('set_paused_all', { paused: false });
  if (b.dataset.do === 'access') call('request_screen_access');
});

// ---------- Edit watch ----------

function renderEdit() {
  const d = draft;
  const el = $('#edit');
  el.innerHTML = `<div class="head"><button type="button" class="link" data-do="cancel" aria-label="Back to watches">←</button><h1>${d.id ? 'Edit watch' : 'New watch'}</h1></div>
    <div class="region"><div class="thumb"><img alt="The watched part of the screen" id="preview"></div>
      <span class="mono small muted">${d.w} × ${d.h} ${state.platform === 'macos' ? 'pt' : 'px'}</span><button type="button" class="link push" data-do="pick">Pick again</button></div>
    <div class="field"><label for="f-name">Name</label><input id="f-name" type="text" maxlength="60" value="${esc(d.name)}"></div>
    <div class="two">
      <div class="field"><label for="f-int">Check every</label><select id="f-int">${options(INTERVALS, d.intervalMs)}</select></div>
      <div class="field"><label for="f-quiet">Quiet after an alert</label><select id="f-quiet">${options(QUIET, d.quietS)}</select></div>
    </div>
    <div class="field"><label for="f-thr">Alert when more than <b id="thr">${d.threshold}%</b> of it changes</label>
      <input id="f-thr" type="range" min="1" max="200" value="${Math.round(d.threshold * 10)}"></div>
    <div class="checks">
      <label class="check"><input id="f-faint" type="checkbox"${d.ignoreFaint ? ' checked' : ''}> Ignore faint differences (blinking cursor, noise)</label>
      <label class="check"><input id="f-notify" type="checkbox"${d.notify ? ' checked' : ''}> Show a desktop notification</label>
    </div>
    <div class="bottom">
      <button type="button" class="btn primary" data-do="save">${d.id ? 'Save' : 'Start watching'}</button>
      <button type="button" class="btn" data-do="cancel">Cancel</button>
      ${d.id ? '<button type="button" class="btn danger" data-do="delete">Delete</button>' : ''}
    </div>`;
  const img = $('#preview');
  if (d.preview) img.src = d.preview;
  else { img.dataset.pic = d.id + '/thumb.png'; loadPictures(el, false); }
}

function readForm() {
  if (view !== 'edit' || !$('#f-name')) return;
  draft.name = $('#f-name').value;
  draft.intervalMs = Number($('#f-int').value);
  draft.quietS = Number($('#f-quiet').value);
  draft.threshold = Number($('#f-thr').value) / 10;
  draft.ignoreFaint = $('#f-faint').checked;
  draft.notify = $('#f-notify').checked;
}

$('#edit').addEventListener('input', (e) => {
  if (e.target.id === 'f-thr') $('#thr').textContent = Number(e.target.value) / 10 + '%';
});

let deleteArmed = 0;
$('#edit').addEventListener('click', async (e) => {
  const b = e.target.closest('[data-do]');
  if (!b) return;
  readForm();
  if (b.dataset.do === 'pick') call('start_picker');
  if (b.dataset.do === 'cancel') show('watches');
  if (b.dataset.do === 'save') {
    const { preview, ...watch } = draft;
    await call('save_watch', { watch });
    await refresh();
    show('watches');
  }
  if (b.dataset.do === 'delete') {
    if (Date.now() > deleteArmed) { // first press asks, second press within 4 seconds deletes
      deleteArmed = Date.now() + 4000;
      b.textContent = 'Really?';
      setTimeout(() => { if (b.isConnected) b.textContent = 'Delete'; }, 4000);
      return;
    }
    deleteArmed = 0;
    await call('delete_watch', { id: draft.id });
    await refresh();
    show('watches');
  }
});

listen('picked', ({ payload }) => {
  if (!draft) return;
  if (!payload) { // cancelled: a new watch with no region has nothing to edit
    show(draft.w ? 'edit' : 'watches');
    return;
  }
  Object.assign(draft, { x: payload.x, y: payload.y, w: payload.w, h: payload.h, preview: payload.preview });
  show('edit');
});

// ---------- History ----------

async function openHistory(id, selectTime) {
  show('history');
  await loadHistory(id, selectTime);
}

async function loadHistory(id, selectTime) {
  const events = await call('history', { id });
  const item = state.watches.find((i) => i.watch.id === id);
  if (item) item.unseen = false;
  const keep = events.find((e) => e.time === selectTime);
  hist = { ...hist, id, events, time: keep ? keep.time : events[0] ? events[0].time : null };
  if (view === 'history') renderHistory();
}

function renderHistory() {
  const el = $('#history');
  if (!state.watches.length) {
    el.innerHTML = '<h1>History</h1><p class="empty"><b>No changes yet</b>Changes show up here once a watch is running.</p>';
    return;
  }
  if (!hist.id || !state.watches.some((i) => i.watch.id === hist.id)) {
    loadHistory(state.watches[0].watch.id, null);
    return;
  }
  const picker = `<div class="head"><h1>History</h1><select class="push" id="h-watch" aria-label="Watch">${options(state.watches.map((i) => [i.watch.id, esc(i.watch.name)]), hist.id)}</select></div>`;
  const sel = hist.events.find((e) => e.time === hist.time);
  if (!sel) {
    el.innerHTML = picker + '<p class="empty"><b>No changes yet</b>When this part of the screen changes, the before and after are kept here.</p>';
    return;
  }
  let lastDay = '';
  const rows = hist.events.map((e) => {
    const day = dayLabel(e.time);
    const head = day !== lastDay ? `<h2>${day} · ${hist.events.filter((x) => dayLabel(x.time) === day).length} changes</h2>` : '';
    lastDay = day;
    const mark = e.notified ? 'Notified' : e.quiet ? 'Quiet time' : '';
    return `${head}<button type="button" class="row${e.time === sel.time ? ' on' : ''}" data-time="${e.time}"${e.time === sel.time ? ' aria-current="true"' : ''}>
      <span class="time">${time(e.time)}</span><span class="mark">${mark}</span><span class="pct">${pct(e.percent)}</span></button>`;
  }).join('');
  const scroll = $('.scroll', el) ? $('.scroll', el).scrollTop : 0;
  el.innerHTML = `${picker}
    <div class="shots">
      <div class="shot"><span class="cap">Before</span><div class="stage"><span class="frame"><img alt="Before the change" data-pic="${esc(hist.id)}/${esc(sel.before)}"></span></div></div>
      <div class="shot after"><span class="cap">After · ${time(sel.time)}</span><div class="stage"><span class="frame"><img alt="After the change" data-pic="${esc(hist.id)}/${esc(sel.after)}"><span class="mark-box" hidden></span></span></div></div>
    </div>
    <div class="buttons">
      <button type="button" class="btn small" data-do="diff" aria-pressed="${hist.showDiff}">Show what changed</button>
      <button type="button" class="btn small" data-do="folder">Open folder</button>
    </div>
    <div class="scroll">${rows}</div>`;
  $('.scroll', el).scrollTop = scroll;
  const box = $('.mark-box', el);
  if (hist.showDiff && sel.bbox && sel.w && sel.h) {
    const [x, y, w, h] = sel.bbox;
    box.style.left = (100 * x / sel.w) + '%';
    box.style.top = (100 * y / sel.h) + '%';
    box.style.width = (100 * w / sel.w) + '%';
    box.style.height = (100 * h / sel.h) + '%';
    box.hidden = false;
  }
  loadPictures(el, true);
}

$('#history').addEventListener('click', (e) => {
  const row = e.target.closest('.row');
  if (row) { hist.time = Number(row.dataset.time); renderHistory(); return; }
  const b = e.target.closest('[data-do]');
  if (!b) return;
  if (b.dataset.do === 'diff') { hist.showDiff = !hist.showDiff; renderHistory(); }
  if (b.dataset.do === 'folder') call('open_folder', { id: hist.id });
});
$('#history').addEventListener('change', (e) => {
  if (e.target.id === 'h-watch') loadHistory(e.target.value, null);
});

// ---------- Settings ----------

function renderSettings() {
  const s = state.settings;
  $('#settings').innerHTML = `<h1>Settings</h1>
    <div class="checks">
      <label class="check"><input type="checkbox" data-key="autostart"${s.autostart ? ' checked' : ''}> Start when I sign in</label>
      <label class="check"><input type="checkbox" data-key="keepInTray"${s.keepInTray ? ' checked' : ''}> Keep watching in the ${state.platform === 'macos' ? 'menu bar' : 'tray'} when the window is closed</label>
      <label class="check"><input type="checkbox" data-key="notifications"${s.notifications ? ' checked' : ''}> Desktop notifications</label>
    </div>
    <div class="field"><label for="s-keep">Keep changes for</label><select id="s-keep" data-key="keepDays">${options(KEEP, s.keepDays)}</select></div>
    <div class="field"><span>Pictures folder</span>
      <div class="folder"><span class="path" title="${esc(s.folder)}"><bdi>${esc(s.folder)}</bdi></span>
        <button type="button" class="btn small" data-do="open">Open</button><button type="button" class="btn small" data-do="change">Change</button></div></div>
    <p class="small muted push-down">Version ${esc(state.version)} · Pictures stay on this computer.</p>`;
}

$('#settings').addEventListener('change', async (e) => {
  const key = e.target.dataset.key;
  if (!key) return;
  const settings = { ...state.settings, [key]: e.target.type === 'checkbox' ? e.target.checked : Number(e.target.value) };
  try { await call('save_settings', { settings }); } finally { await refresh(); }
});
$('#settings').addEventListener('click', async (e) => {
  const b = e.target.closest('[data-do]');
  if (!b) return;
  if (b.dataset.do === 'open') call('open_folder', { id: null });
  if (b.dataset.do === 'change') { await call('choose_folder'); await refresh(); }
});

// ---------- start ----------

for (const b of $$('.tabs button')) b.addEventListener('click', () => show(b.dataset.tab));
window.addEventListener('contextmenu', (e) => e.preventDefault());
listen('state', () => refresh().catch(() => {}));
refresh().then(() => show('watches'));
