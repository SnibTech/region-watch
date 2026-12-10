// The main window: Watches, What to watch, Edit watch, History and Settings.
// Every dynamic position or picture is set through the DOM after the HTML is in place,
// never as a style attribute inside the HTML that is built here from data.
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
const BIN = '<svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3"/></svg>';
// picked: the changes ticked for deleting, or null when not selecting. ask: what the user is
// asked to confirm, 'one', 'picked' or 'all'.
let hist = { id: null, events: [], done: [], time: null, showDiff: false, picked: null, ask: null };
let dropRecent = null; // the recent change ("watch/time") the user is asked about deleting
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
function toast(text, ok) {
  const el = $('#toast');
  el.textContent = String(text);
  el.className = ok ? 'ok' : '';
  el.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { el.hidden = true; }, ok ? 2000 : 6000);
}
const fail = (error) => toast(error, false);
const say = (text) => toast(text, true);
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
  if (next !== 'edit') deleteAsk = false;
  view = next;
  for (const s of $$('main > section')) s.hidden = s.id !== view;
  // changes that came in while another page was open are not in the list yet
  if (view === 'history' && hist.id) loadHistory(hist.id, hist.time);
  const tab = view === 'edit' || view === 'pick' || view === 'trigger' ? 'watches' : view;
  for (const b of $$('.tabs button')) {
    if (b.dataset.tab === tab) b.setAttribute('aria-current', 'page');
    else b.removeAttribute('aria-current');
  }
  render();
  // Tab goes on from the top of a page that was just opened
  if (state) $(`#${view} .head .link`)?.focus({ preventScroll: true });
}

// A tooltip with the whole text only where the text does not fit.
function tips() {
  for (const el of $$(`#${view} [title]`)) {
    const texts = el.matches('.name, .clip') ? [el] : $$('.name', el);
    if (texts.length && !texts.some((t) => t.scrollWidth > t.clientWidth)) el.title = '';
  }
}

function render() {
  if (!state) return;
  draw();
  tips();
}

function draw() {
  if (view === 'watches') renderWatches();
  if (view === 'pick') renderPick();
  if (view === 'edit') renderEdit();
  if (view === 'trigger') renderTrigger();
  if (view === 'history') renderHistory();
  if (view === 'settings') renderSettings();
}

async function refresh() {
  state = await call('get_state');
  if (view === 'history' && hist.id) await loadHistory(hist.id, hist.time);
  else if (view !== 'edit' && view !== 'trigger') render(); // never redraw a form someone is typing in
}

// ---------- Watches ----------

// Every status pill is as wide as the widest status word in the font in use, so what
// stands next to it is at the same place in every row.
function sizePills() {
  const probe = document.createElement('span');
  probe.className = 'pill';
  probe.style.cssText = 'position:absolute;visibility:hidden;width:auto;padding:3px 9px';
  document.body.append(probe);
  let widest = 0;
  for (const word of ['Paused', 'Waiting', 'Problem', 'Changed', 'Watching']) { probe.textContent = word; widest = Math.max(widest, probe.getBoundingClientRect().width); }
  probe.remove();
  if (widest) document.documentElement.style.setProperty('--pill-w', Math.ceil(widest) + 'px');
}
sizePills();
document.fonts?.ready.then(sizePills);

function statusOf(item) {
  if (!item.watch.enabled || state.pausedAll) return ['paused', 'Paused'];
  if (item.waiting) return ['paused', 'Waiting'];
  if (item.error) return ['problem', 'Problem'];
  if (item.unseen) return ['changed', 'Changed'];
  return ['watching', 'Watching'];
}

// Linux on Wayland: the desktop's screen share was stopped or refused. Nothing is asked
// again until the button is pressed.
function sharingBanner() {
  if (state.sharing !== 'stopped') return '';
  return '<div class="banner bad"><span>The screen is not being shared with Region Watch, so nothing is watched. Regions are places on the screen you share.</span><button type="button" class="link" data-do="share">Share the screen again</button></div>';
}

// Something that went wrong while starting, such as a settings file that could not be read.
function noticeBanner() {
  if (!state.notice) return '';
  return `<div class="banner bad"><span>${esc(state.notice)}</span><button type="button" class="link" data-do="notice">OK</button></div>`;
}

// macOS only: without the Screen Recording permission a capture shows just the wallpaper.
function accessBanner() {
  if (state.screenAccess !== false) return '';
  return '<div class="banner bad"><span>Region Watch is not allowed to see the screen. Turn it on under Privacy &amp; Security → Screen Recording, then quit and open Region Watch again. If it already looks on there, remove Region Watch from that list with the minus button, add it again, then quit and open Region Watch.</span><button type="button" class="link" data-do="access">Open settings</button></div>';
}

// A newer version was found. Nothing is installed until the button is pressed.
function updateBanner() {
  if (!state.update) return '';
  return `<div class="banner"><span>Version ${esc(state.update)} is ready. Region Watch closes, updates and opens again.</span><button type="button" class="link" data-do="update">Update now</button></div>`;
}

async function installUpdate(b) {
  b.disabled = true;
  b.textContent = 'Updating…';
  try { await call('install_update'); } finally { if (b.isConnected) { b.disabled = false; b.textContent = 'Update now'; } }
}

function renderWatches() {
  const el = $('#watches');
  if (!state.watches.length) {
    el.innerHTML = `<h1>Watches</h1>${noticeBanner()}${updateBanner()}${accessBanner()}${sharingBanner()}
      <p class="empty"><b>Nothing is being watched yet</b>Pick a part of the screen and Region Watch tells you when it changes.</p>
      <div class="bottom"><button type="button" class="btn primary" data-do="new">+ New watch</button></div>`;
    return;
  }
  const rows = state.watches.map((item) => {
    const w = item.watch;
    const [cls, label] = statusOf(item);
    const meta = item.error && w.enabled
      ? `<span class="meta${item.waiting ? ' note' : ' bad'}">${esc(item.error)}</span>`
      : `<span class="meta">${w.window ? esc(w.window.app) : w.w + ' × ' + w.h} · ${every(w.intervalMs)} · ${w.threshold}%</span>`;
    return `<div class="watch ${cls}">
      <div class="thumb"><img alt="" data-pic="${esc(w.id)}/thumb.png"></div>
      <button type="button" class="text" data-do="edit" data-id="${esc(w.id)}" aria-label="Edit ${esc(w.name)}" title="${esc(w.name)}"><span class="name">${esc(w.name)}</span>${meta}</button>
      <button type="button" class="icon" data-do="history" data-id="${esc(w.id)}" aria-label="History of ${esc(w.name)}" title="History">${CLOCK}</button>
      <span class="pill ${cls}">${label}</span>
      <label class="tick-box"><input type="checkbox" data-do="toggle" data-id="${esc(w.id)}" aria-label="Watch ${esc(w.name)}"${w.enabled ? ' checked' : ''}></label>
    </div>`;
  }).join('');
  if (dropRecent && !state.recent.some((e) => e.watch + '/' + e.time === dropRecent)) dropRecent = null;
  const recent = state.recent.map((e) => (e.watch + '/' + e.time === dropRecent
    ? `<div class="banner bad ask"><span>Delete this change of ${esc(e.name)} and its pictures?</span><button type="button" class="link danger" data-do="drop-yes" data-id="${esc(e.watch)}" data-time="${e.time}">Delete</button><button type="button" class="link" data-do="drop-no">Cancel</button></div>`
    : `<div class="pair"><button type="button" class="row recent" data-do="history" data-id="${esc(e.watch)}" data-time="${e.time}">
      <span class="time muted">${shortTime(e.time)}</span><span class="name" title="${esc(e.name)}">${esc(e.name)}</span><span class="pct">${pct(e.percent)}</span></button>
      <button type="button" class="icon" data-do="drop" data-id="${esc(e.watch)}" data-time="${e.time}" aria-label="Delete the change of ${esc(e.name)} at ${shortTime(e.time)}" title="Delete">${BIN}</button></div>`)).join('');
  el.innerHTML = `<h1>Watches</h1>
    ${noticeBanner()}${updateBanner()}${accessBanner()}${sharingBanner()}${state.pausedAll ? '<div class="banner"><span>All watches are paused.</span><button type="button" class="link" data-do="resume">Resume</button></div>' : ''}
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
    draft = { id: '', name: 'Watch ' + (state.watches.length + 1), x: 0, y: 0, w: 0, h: 0, intervalMs: 2000, threshold: 1.5, ignoreFaint: true, quietS: 30, notify: true, enabled: true, preview: null, trigger: noTrigger() };
    wins = null;
    show('pick');
  }
  if (b.dataset.do === 'edit') {
    draft = { ...structuredClone(state.watches.find((i) => i.watch.id === id).watch), preview: null };
    draft.trigger = { ...noTrigger(), ...draft.trigger };
    draft.trigger.actions = draft.trigger.actions.map(whole);
    started = {};
    if (draft.window) {
      const mine = draft;
      invoke('window_look', { app: mine.window.app, title: mine.window.title })
        .then((p) => { mine.full = { url: p.preview, w: p.w, h: p.h }; })
        .catch((why) => { mine.fullWhy = String(why) + ' Its picture, to move the box on, shows here when it is open.'; })
        .finally(() => { if (draft === mine && view === 'edit') { readForm(); renderEdit(); } });
    }
    show('edit');
  }
  if (b.dataset.do === 'history') openHistory(id, b.dataset.time ? Number(b.dataset.time) : null);
  if (b.dataset.do === 'drop') { dropRecent = id + '/' + b.dataset.time; renderWatches(); $('#watches [data-do="drop-no"]')?.focus(); }
  if (b.dataset.do === 'drop-no') { dropRecent = null; renderWatches(); }
  if (b.dataset.do === 'drop-yes') {
    dropRecent = null;
    b.disabled = true;
    // the window is told when it is done and draws the list again
    call('delete_changes', { id, times: [Number(b.dataset.time)] }).catch(() => renderWatches());
  }
  if (b.dataset.do === 'toggle') call('set_enabled', { id, enabled: b.checked });
  if (b.dataset.do === 'resume') call('set_paused_all', { paused: false });
  if (b.dataset.do === 'notice') call('dismiss_notice');
  if (b.dataset.do === 'access') call('request_screen_access');
  if (b.dataset.do === 'share') call('share_again');
  if (b.dataset.do === 'update') installUpdate(b);
});

// ---------- What to watch: a part of the screen, or one window ----------

let wins = null; // null: not asked for, 'loading', or the open windows

function renderPick() {
  const el = $('#pick');
  let list = '<p class="small muted">A part of the screen stays where it is. A window is followed when it moves, and seen even when other windows cover it.</p>';
  if (wins === 'loading') list = '<p class="small muted">Looking for open windows…</p>';
  else if (wins && !wins.length) list = '<p class="small muted">No open windows found. Minimized windows are not listed.</p>';
  else if (wins) {
    list = '<h2>Open windows</h2><div class="list">' + wins.map((w, i) => `<button type="button" class="row win" data-win="${i}">
      <span class="thumb"><img alt=""></span><span class="text"><span class="name" title="${esc(w.title)}">${esc(w.title)}</span><span class="meta">${esc(w.app)} · ${w.w} × ${w.h}</span></span></button>`).join('') + '</div>';
  }
  el.innerHTML = `<div class="head"><button type="button" class="link" data-do="cancel" aria-label="Back">←</button><h1>What to watch</h1></div>
    <div class="buttons"><button type="button" class="btn" data-do="region">Part of the screen</button><button type="button" class="btn" data-do="windows" aria-pressed="${wins !== null}">A window</button></div>
    ${list}`;
  if (Array.isArray(wins)) $$('.win img', el).forEach((img, i) => { if (wins[i].thumb) img.src = wins[i].thumb; });
}

$('#pick').addEventListener('click', async (e) => {
  const row = e.target.closest('[data-win]');
  if (row && Array.isArray(wins)) {
    const w = wins[Number(row.dataset.win)];
    const p = await call('window_preview', { id: w.id });
    if (!draft.id && /^Watch \d+$/.test(draft.name)) draft.name = w.app.slice(0, 60);
    Object.assign(draft, { x: 0, y: 0, w: p.w, h: p.h, window: { app: w.app, title: w.title, area: null }, preview: p.preview, full: { url: p.preview, w: p.w, h: p.h } });
    show('edit');
    return;
  }
  const b = e.target.closest('[data-do]');
  if (!b) return;
  if (b.dataset.do === 'cancel') show(draft && draft.w ? 'edit' : 'watches');
  if (b.dataset.do === 'region') call('start_picker', { current: null }).catch(() => {});
  if (b.dataset.do === 'windows') {
    wins = 'loading';
    renderPick();
    wins = await call('list_windows').catch(() => null);
    if (view === 'pick') renderPick();
  }
});

// ---------- Edit watch ----------

function renderEdit() {
  const d = draft;
  const el = $('#edit');
  el.innerHTML = `<div class="head"><button type="button" class="link" data-do="cancel" aria-label="Back to watches">←</button><h1>${d.id ? 'Edit watch' : 'New watch'}</h1></div>
    ${d.window ? `<div class="region"><button type="button" class="thumb" data-do="where" title="Show on screen"${d.full ? ' hidden' : ''}><img alt="The watched window" id="preview"></button>
      <span class="small muted clip" title="${esc(d.window.app)} · ${esc(d.window.title)}">${esc(d.window.app)} · ${esc(d.window.title)}</span><button type="button" class="link push" data-do="where">Show on screen</button><button type="button" class="link" data-do="pick">Pick again</button></div>
      ${d.full ? `<div class="crop" id="crop"><img alt="The window" id="full" draggable="false"><span class="mark-box" id="crop-box" hidden>${['n', 's', 'w', 'e', 'nw', 'ne', 'sw', 'se'].map((h) => `<i data-h="${h}"></i>`).join('')}</span></div>
      <p class="small muted hint">${d.window.area ? 'Watching the box: drag it to move it, its edges to resize it, or drag elsewhere for a new one. <button type="button" class="link" data-do="whole">Watch the whole window</button>' : 'Watching the whole window. Drag on the picture to watch only a part of it.'}</p>` : (d.fullWhy ? `<p class="small muted hint">${esc(d.fullWhy)}</p>` : '')}`
    : `<div class="region"><button type="button" class="thumb" data-do="where" title="Show on screen"><img alt="The watched part of the screen" id="preview"></button>
      <span class="small muted">In ${state.platform === 'macos' ? 'points' : 'pixels'}</span><button type="button" class="link push" data-do="where">Show on screen</button><button type="button" class="link" data-do="change">Change the area</button></div>
      <div class="four">${[['x', 'Left'], ['y', 'Top'], ['w', 'Width'], ['h', 'Height']].map(([k, label]) => `<div class="field"><label for="f-${k}">${label}</label><input id="f-${k}" type="number" step="1"${k === 'w' || k === 'h' ? ' min="8"' : ''} value="${d[k]}"></div>`).join('')}</div>
      ${d.moved ? '<p class="small muted hint">The picture is from before these numbers changed. "Show on screen" shows where the area is now.</p>' : ''}`}
    <div class="field"><label for="f-name">Name</label><input id="f-name" type="text" maxlength="60" value="${esc(d.name)}"></div>
    <div class="two">
      <div class="field"><label for="f-int">Check every</label><select id="f-int">${options(INTERVALS, d.intervalMs)}</select></div>
      <div class="field"><label for="f-quiet">Quiet after an alert</label><select id="f-quiet">${options(QUIET, d.quietS)}</select></div>
    </div>
    <div class="field"><label for="f-thr">Alert when more than <b id="thr">${d.threshold}%</b> of it changes</label>
      <input id="f-thr" type="range" min="1" max="200" value="${Math.round(d.threshold * 10)}"></div>
    <div class="checks">
      <label class="check"><input id="f-faint" type="checkbox"${d.ignoreFaint ? ' checked' : ''}> Ignore faint differences (blinking cursor, noise)</label>
      <label class="check"><input id="f-notify" type="checkbox"${d.notify ? ' checked' : ''}> Show a notification</label>
    </div>
    <div class="region"><span class="small clip" title="${esc(triggerSummary(d))}"><b>When it changes</b> · ${esc(triggerSummary(d))}</span><button type="button" class="link push" data-do="trigger">Set up</button></div>
    ${deleteAsk ? '<div class="banner bad ask"><span>Delete this watch? This cannot be undone.</span><button type="button" class="link danger" data-do="delete-yes">Delete</button><button type="button" class="link" data-do="delete-no">Cancel</button></div>' : ''}
    <div class="bottom">
      <button type="button" class="btn primary" data-do="save">${d.id ? 'Save' : 'Start watching'}</button>
      <button type="button" class="btn" data-do="cancel">Cancel</button>
      ${d.id ? '<button type="button" class="btn danger" data-do="delete">Delete</button>' : ''}
    </div>`;
  const img = $('#preview');
  if (d.preview) img.src = d.preview;
  else { img.dataset.pic = d.id + '/thumb.png'; loadPictures(el, false); }
  if (d.full) { $('#full').src = d.full.url; drawCrop(d.window.area); }
}

// The box dragged on the window's picture, kept as shares of its width and height.
let cropFrom = null;

function drawCrop(area) {
  const box = $('#crop-box');
  if (!box) return;
  box.hidden = !area;
  if (!area) return;
  ['left', 'top', 'width', 'height'].forEach((side, i) => { box.style[side] = (100 * area[i]) + '%'; });
}

function cropArea(e) {
  const { r, x, y, kind, from } = cropFrom;
  const cx = Math.min(Math.max(e.clientX, r.left), r.right);
  const cy = Math.min(Math.max(e.clientY, r.top), r.bottom);
  if (kind === 'new') return [(Math.min(x, cx) - r.left) / r.width, (Math.min(y, cy) - r.top) / r.height, Math.abs(cx - x) / r.width, Math.abs(cy - y) / r.height];
  const dx = (e.clientX - x) / r.width;
  const dy = (e.clientY - y) / r.height;
  const within = (v, low, high) => Math.min(Math.max(v, low), high);
  if (kind === 'move') return [within(from[0] + dx, 0, 1 - from[2]), within(from[1] + dy, 0, 1 - from[3]), from[2], from[3]];
  let [left, top] = from;
  let right = from[0] + from[2];
  let bottom = from[1] + from[3];
  const lx = 8 / r.width;
  const ly = 8 / r.height;
  if (kind.includes('w')) left = within(from[0] + dx, 0, right - lx);
  if (kind.includes('e')) right = within(right + dx, left + lx, 1);
  if (kind.includes('n')) top = within(from[1] + dy, 0, bottom - ly);
  if (kind.includes('s')) bottom = within(bottom + dy, top + ly, 1);
  return [left, top, right - left, bottom - top];
}

$('#edit').addEventListener('mousedown', (e) => {
  const stage = e.target.closest('#crop');
  if (!stage || e.button !== 0) return;
  e.preventDefault();
  const area = draft.window && draft.window.area;
  const kind = area && e.target.dataset.h ? e.target.dataset.h : area && e.target.id === 'crop-box' ? 'move' : 'new';
  cropFrom = { r: stage.getBoundingClientRect(), x: e.clientX, y: e.clientY, kind, from: area };
});
window.addEventListener('mousemove', (e) => { if (cropFrom) drawCrop(cropArea(e)); });
window.addEventListener('mouseup', (e) => {
  if (!cropFrom) return;
  const area = cropArea(e);
  const { r, kind } = cropFrom;
  cropFrom = null;
  if (view !== 'edit' || !draft || !draft.window || !draft.full) return;
  if (kind === 'new' && (area[2] * r.width < 8 || area[3] * r.height < 8)) { drawCrop(draft.window.area); return; } // a click, not a drag
  readForm();
  draft.window.area = area;
  draft.w = Math.max(8, Math.round(draft.full.w * area[2]));
  draft.h = Math.max(8, Math.round(draft.full.h * area[3]));
  renderEdit();
});

// Where the watch looks, shown on the real screen for a few seconds. Where the app cannot
// draw on the screen (Wayland), a fresh picture of the screen with the area marked on it.
async function showWhere() {
  const { preview, full, fullWhy, moved, ...watch } = draft;
  const inside = await call('show_region', { watch }).catch(() => undefined);
  if (!inside) return;
  const [x, y, w, h] = inside.box.map((v) => 100 * v + '%');
  const el = $('#where');
  el.innerHTML = `<div class="crop"><img alt="The screen, with the watched area marked" src="${inside.picture}"><span class="mark-box" style="left:${x};top:${y};width:${w};height:${h}"></span></div><p class="small muted">This desktop does not let an app draw on the screen, so here is the screen as it is now. Click to close.</p>`;
  el.hidden = false;
}
$('#where').addEventListener('click', () => { $('#where').hidden = true; });

function readForm() {
  if (view !== 'edit' || !$('#f-name')) return;
  draft.name = $('#f-name').value;
  draft.intervalMs = Number($('#f-int').value);
  draft.quietS = Number($('#f-quiet').value);
  draft.threshold = Number($('#f-thr').value) / 10;
  draft.ignoreFaint = $('#f-faint').checked;
  draft.notify = $('#f-notify').checked;
  if (!draft.window && $('#f-x')) {
    const was = [draft.x, draft.y, draft.w, draft.h].join();
    const n = (id, least) => { const v = Math.round(Number($(id).value)); return Number.isFinite(v) ? Math.max(v, least) : least; };
    Object.assign(draft, { x: n('#f-x', -100000), y: n('#f-y', -100000), w: n('#f-w', 8), h: n('#f-h', 8) });
    if (was !== [draft.x, draft.y, draft.w, draft.h].join()) draft.moved = true;
  }
}

$('#edit').addEventListener('input', (e) => {
  if (e.target.id === 'f-thr') $('#thr').textContent = Number(e.target.value) / 10 + '%';
});
// A field's "change" comes when the mouse goes down somewhere else. Drawing the page again
// right then would take away what is being clicked: the click would be lost, and so would
// the focus. So while a button is down the drawing waits for the click to be over, and what
// had the focus (found by its place in the page) has it again afterwards.
let pressed = false;
const waiting = new Set();
function redraw(draw) {
  waiting.add(draw);
  // from the keyboard too: Tab moves the focus right after "change", and the field it
  // moves to must still be there, so the drawing comes after it
  if (!pressed) setTimeout(drawWaiting, 0);
}
function drawWaiting() {
  for (const draw of waiting) {
    const page = $('#' + (draw === renderEdit ? 'edit' : 'trigger'));
    if (page.hidden) continue;
    const had = document.activeElement;
    const path = [];
    for (let el = had; el && el !== page && page.contains(el); el = el.parentElement) path.unshift([...el.parentElement.children].indexOf(el));
    const marks = had && 'selectionStart' in had ? [had.selectionStart, had.selectionEnd] : null;
    draw();
    if (!path.length) continue;
    const now = path.reduce((el, i) => el && el.children[i], page);
    if (now && now.tagName === had.tagName) {
      now.focus();
      try { if (marks && marks[0] !== null) now.setSelectionRange(marks[0], marks[1]); } catch { /* a number field has no selection */ }
    }
  }
  waiting.clear();
}
document.addEventListener('mousedown', () => { pressed = true; }, true);
document.addEventListener('mouseup', () => { pressed = false; setTimeout(drawWaiting, 0); }, true);
window.addEventListener('blur', () => { pressed = false; drawWaiting(); });

$('#edit').addEventListener('change', (e) => {
  if (['f-x', 'f-y', 'f-w', 'f-h'].includes(e.target.id)) { readForm(); redraw(renderEdit); }
});

let deleteAsk = false; // the question before a watch is deleted is on the page
$('#edit').addEventListener('click', async (e) => {
  const b = e.target.closest('[data-do]');
  if (!b) return;
  readForm();
  if (b.dataset.do === 'pick') { wins = null; show('pick'); }
  if (b.dataset.do === 'change') call('start_picker', { current: [draft.x, draft.y, draft.w, draft.h] }).catch(() => {});
  if (b.dataset.do === 'where') showWhere();
  if (b.dataset.do === 'whole') {
    draft.window.area = null;
    draft.w = draft.full.w;
    draft.h = draft.full.h;
    renderEdit();
  }
  if (b.dataset.do === 'trigger') { tested = {}; revealed = {}; show('trigger'); } // results belong to one visit of the screen
  if (b.dataset.do === 'cancel') show('watches');
  if (b.dataset.do === 'save') {
    const { preview, full, fullWhy, moved, ...watch } = draft;
    b.disabled = true;
    try { await call('save_watch', { watch }); } finally { b.disabled = false; }
    await refresh();
    show('watches');
    say(watch.id ? 'Saved.' : 'Watching.');
  }
  if (b.dataset.do === 'delete' || b.dataset.do === 'delete-no') {
    deleteAsk = b.dataset.do === 'delete';
    renderEdit();
    if (deleteAsk) { $('#edit .banner.ask').scrollIntoView({ block: 'nearest' }); $('#edit [data-do="delete-no"]').focus(); }
  }
  if (b.dataset.do === 'delete-yes') {
    b.disabled = true;
    await call('delete_watch', { id: draft.id });
    await refresh();
    show('watches');
    say('Watch deleted.');
  }
});

// ---------- When it changes: conditions and actions ----------

const HOLD = [[0, 'At once'], [5, 'After it stayed 5 seconds'], [15, 'After it stayed 15 seconds'], [60, 'After it stayed 1 minute'], [300, 'After it stayed 5 minutes']];
const SHARE = [[10, '10%'], [25, '25%'], [50, 'half'], [75, '75%'], [90, '90%']];
const NEAR = [[8, 'Exactly this colour'], [24, 'Close to it'], [48, 'Roughly it']];
const DAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
const noTrigger = () => ({ holdS: 0, colour: null, hours: null, actions: [] });
const hex = (rgb) => '#' + rgb.map((v) => v.toString(16).padStart(2, '0')).join('');
const clock = (m) => String(Math.floor(m / 60)).padStart(2, '0') + ':' + String(m % 60).padStart(2, '0');
// "9", "9:30", "09.30" or "0930" as minutes of the day, in the app's 24-hour way; `was` when it is none of these.
const minutes = (text, was) => {
  const m = /^(\d{1,2})(?:[:.h ]?(\d{2}))?$/.exec(String(text).trim());
  return m && Number(m[1]) < 24 && Number(m[2] || 0) < 60 ? Number(m[1]) * 60 + Number(m[2] || 0) : was;
};
let tested = {}; // what each action's Test button said, by its place in the list

function triggerSummary(d) {
  const t = d.trigger || noTrigger();
  const does = [...(d.notify ? ['Notification'] : []), ...t.actions.map((a) => (a.kind === 'web' ? 'Web request' : 'Command'))];
  const when = [t.holdS ? 'has to last' : '', t.colour ? 'colour' : '', t.hours ? 'hours' : ''].filter(Boolean);
  return (does.join(', ') || 'Only recorded') + (when.length ? ' · ' + when.join(', ') : '');
}

// What the screen offers: the values a text can hold, and what to start from.
let help = { values: [], files: [], requests: [], commands: [] };
invoke('action_help').then((h) => { help = h; if (view === 'trigger') renderTrigger(); }).catch(() => {});
// The note of what an action was started from, by its place in the list.
let started = {};
// The actions whose address is shown in clear, by their place in the list.
let revealed = {};
const SECRET_NAME = /authorization|key|token|secret|password|cookie/i;
const BODIES = [['standard', 'The change as JSON (as before)'], ['none', 'No body'], ['json', 'JSON'], ['form', 'Form'], ['multipart', 'Form with the pictures'], ['text', 'Text']];
const newWeb = () => ({ kind: 'web', url: '', pictures: false, method: 'POST', params: [], headers: [], body: { kind: 'standard' } });
const newCommand = () => ({ kind: 'command', program: '', args: [], folder: '', env: [], limitS: 60 });
// An action from an older version of the app, filled up to today's shape.
const whole = (a) => (a.kind === 'web' ? { ...newWeb(), ...a } : { ...newCommand(), ...a });

// Rows of name and value. `secret`: with the tick that hides the value.
function pairs(list, rows, what, secret) {
  const lines = rows.map((r, n) => `<div class="kv${secret ? ' secret' : ''}" data-row="${n}">
      <input type="text" data-n aria-label="Name of the ${what}" placeholder="Name" spellcheck="false" autocomplete="off" value="${esc(r.name)}">
      <input type="${secret && r.secret ? 'password' : 'text'}" data-v data-fill aria-label="Value of the ${what}" placeholder="Value" spellcheck="false" autocomplete="off" value="${esc(r.value)}">
      ${secret ? `<label class="hide" title="Shown as dots here, and never in History or the log"><input type="checkbox" data-s${r.secret ? ' checked' : ''}> Secret</label>` : ''}
      <button type="button" class="link" data-do="row-drop" data-list="${list}" data-n="${n}" aria-label="Remove this ${what}">×</button></div>`).join('');
  return `<div class="rows" data-rows="${list}">${lines}<button type="button" class="link add" data-do="row-add" data-list="${list}"${rows.length >= 20 ? ' disabled' : ''}>+ ${what[0].toUpperCase() + what.slice(1)}</button></div>`;
}

function startFrom(list, i) {
  return `<select data-do-change="start" data-i="${i}" aria-label="Start from"><option value="">Start from…</option>${list.map((p, n) => `<option value="${n}">${esc(p.name)}</option>`).join('')}</select>`;
}

function insertValue(names) {
  return `<select data-do-change="insert" aria-label="Insert a value"><option value="">Insert a value…</option>${names.map((n) => `<option value="${n}">${VALUE_SAYS[n] || n}</option>`).join('')}</select>`;
}
const VALUE_SAYS = {
  'watch.name': 'The watch\'s name',
  'watch.id': 'The watch\'s id',
  time: 'The time (2026-01-31T14:05:09Z)',
  timeMs: 'The time in milliseconds',
  'time.local': 'The time here (2026-01-31 15:05:09)',
  percent: 'How much changed, in percent',
  'picture.width': 'The picture\'s width',
  'picture.height': 'The picture\'s height',
  test: 'Is it a test? (true or false)',
  before: 'The before picture\'s file',
  after: 'The after picture\'s file',
};

function foot(i, sent, got) {
  const said = tested[i];
  const pane = (title, text) => (text ? `<div class="field"><span>${title}</span><pre class="shown">${esc(text)}</pre></div>` : '');
  return `<div class="line"><button type="button" class="btn small" data-do="test" data-i="${i}">Test</button><button type="button" class="link danger push" data-do="remove" data-i="${i}">Remove</button></div>
    <p class="result${said ? (said.ok ? ' ok' : ' bad') : ''}" data-result="${i}">${said ? esc(said.result) : ''}</p>
    <div data-shown="${i}">${said ? pane(sent, said.sent) + pane(got, said.got) : ''}</div>`;
}

function requestCard(a, i) {
  const b = a.body;
  const bare = a.method === 'GET' || a.method === 'DELETE';
  let body = '';
  if (b.kind === 'standard') body = `<label class="check"><input type="checkbox" data-f="pictures"${a.pictures ? ' checked' : ''}> Send the before and after pictures along</label>`;
  if (b.kind === 'json') body = `<textarea data-f="text" data-fill rows="6" spellcheck="false" aria-label="The JSON body">${esc(b.text)}</textarea><p class="small muted hint">A value inside quotes is escaped for you.</p>`;
  if (b.kind === 'form') body = pairs('fields', b.fields, 'field', false);
  if (b.kind === 'multipart') body = `${pairs('fields', b.fields, 'field', false)}
      <div class="kv two"><div class="field"><label>Field name of the before picture</label><input type="text" data-f="before" spellcheck="false" placeholder="Leave empty to send none" value="${esc(b.before)}"></div>
      <div class="field"><label>Field name of the after picture</label><input type="text" data-f="after" spellcheck="false" placeholder="Leave empty to send none" value="${esc(b.after)}"></div></div>`;
  if (b.kind === 'text') body = `<div class="field"><label>Content type</label><input type="text" data-f="contentType" spellcheck="false" placeholder="text/plain; charset=utf-8" value="${esc(b.contentType)}"></div><textarea data-f="text" data-fill rows="4" spellcheck="false" aria-label="The text">${esc(b.text)}</textarea>`;
  return `<div class="card" data-action="${i}"><div class="line"><span class="title clip">Send a web request</span><span class="push"></span>${startFrom(help.requests, i)}</div>
    ${started[i] ? `<p class="small muted hint">${esc(started[i])}</p>` : ''}
    <h3>Request</h3>
    <div class="field"><label>Method and address</label>
      <div class="line"><select data-f="method" class="narrow" aria-label="Method">${options(['GET', 'POST', 'PUT', 'PATCH', 'DELETE'].map((m) => [m, m]), a.method)}</select>
      <input type="${revealed[i] ? 'text' : 'password'}" data-f="url" data-fill aria-label="Address" placeholder="https://…" autocomplete="off" spellcheck="false" value="${esc(a.url)}"><button type="button" class="link" data-do="reveal" data-i="${i}">${revealed[i] ? 'Hide' : 'Show'}</button></div></div>
    <div class="field"><span>Parameters</span>${pairs('params', a.params, 'parameter', true)}</div>
    <div class="field"><span>Headers</span>${pairs('headers', a.headers, 'header', true)}</div>
    <div class="field"><label>Body</label><select data-f="body">${options(bare ? BODIES.slice(1, 2) : BODIES, b.kind)}</select>${body}</div>
    <div class="line">${insertValue(help.values)}</div>
    <p class="small muted hint">Values from the change are written safely for where they land: escaped in JSON, encoded in the address, one line in a header. The address and anything ticked Secret never appear in History or on the phone page. An answer that points to another address is not followed.</p>
    ${foot(i, 'What was sent', 'What came back')}</div>`;
}

function commandCard(a, i) {
  const args = a.args.map((arg, n) => `<div class="kv one" data-row="${n}"><input type="text" data-v data-fill aria-label="Argument ${n + 1}" spellcheck="false" autocomplete="off" value="${esc(arg)}">
      <button type="button" class="link" data-do="row-drop" data-list="args" data-n="${n}" aria-label="Remove this argument">×</button></div>`).join('');
  return `<div class="card" data-action="${i}"><div class="line"><span class="title clip">Run a command</span><span class="push"></span>${startFrom(help.commands, i)}</div>
    ${started[i] ? `<p class="small muted hint">${esc(started[i])}</p>` : ''}
    <p class="warn">This command runs with your rights on this computer, every time this watch fires.</p>
    <h3>Command</h3>
    <div class="field"><label>Command</label><div class="line"><input type="text" data-f="program" spellcheck="false" placeholder="${state.platform === 'windows' ? 'C:\\Tools\\notify.exe' : '/usr/local/bin/notify'}" value="${esc(a.program)}"><button type="button" class="btn small" data-do="browse" data-i="${i}">Browse…</button></div></div>
    <div class="field"><span>Arguments, one in each row</span><div class="rows" data-rows="args">${args}<button type="button" class="link add" data-do="row-add" data-list="args"${a.args.length >= 20 ? ' disabled' : ''}>+ Argument</button></div></div>
    <div class="field"><label>Folder to run it in (optional)</label><div class="line"><input type="text" data-f="folder" data-fill spellcheck="false" value="${esc(a.folder)}"><button type="button" class="btn small" data-do="browse-folder" data-i="${i}">Browse…</button></div></div>
    <div class="field"><span>Environment</span>${pairs('env', a.env, 'environment value', false)}</div>
    <div class="field"><label>Stop it after</label><div class="line"><input type="number" data-f="limitS" class="narrow" min="1" max="600" step="1" value="${Number(a.limitS) || 60}"><span class="muted">seconds</span></div></div>
    <div class="line">${insertValue([...help.values, ...help.files])}</div>
    <p class="small muted hint">No shell reads any of this. A row is one argument, whatever it holds, and a value from the change stays inside its row: it never adds arguments. The command itself takes no values. A command known to read its arguments again as commands (.bat, cmd, a shell with -c and the like) is refused with a value in them; that list cannot know every program. The change is also in the environment as REGION_WATCH_NAME, _ID, _TIME, _PERCENT, _BEFORE, _AFTER and _TEST.</p>
    ${foot(i, 'What ran', 'What it printed')}</div>`;
}

function renderTrigger() {
  const t = draft.trigger;
  const c = t.colour;
  const h = t.hours;
  const cards = t.actions.map((a, i) => (a.kind === 'web' ? requestCard(a, i) : commandCard(a, i))).join('');
  $('#trigger').innerHTML = `<div class="head"><button type="button" class="link" data-do="back" aria-label="Back to the watch">←</button><h1>When it changes</h1></div>
    <h2>It counts</h2>
    <div class="field"><label for="t-hold">When</label><select id="t-hold">${options(HOLD, t.holdS)}</select></div>
    <div class="field"><label for="t-colour">Colour</label>
      <div class="line"><select id="t-colour">${options([['', 'Any change'], ['to', 'Only when it turns to'], ['away', 'Only when it turns away from']], c ? (c.away ? 'away' : 'to') : '')}</select>
        <input type="color" id="t-rgb" aria-label="The colour" value="${hex(c ? c.rgb : [220, 20, 60])}"${c ? '' : ' hidden'}></div>
      <div class="line"${c ? '' : ' hidden'}><select id="t-near" aria-label="How close to the colour">${options(NEAR, c ? c.tolerance : 24)}</select>
        <select id="t-share" aria-label="How much of the area">${options(SHARE.map(([v, l]) => [v, 'covering ' + l]), c ? c.share : 50)}</select></div>
      <p class="hint small muted"${c ? '' : ' hidden'}>Take the colour from the screen itself, with the eyedropper of the colour chooser: a colour picked by eye is easily too far off.</p></div>
    <div class="field"><label class="check"><input type="checkbox" id="t-hours"${h ? ' checked' : ''}> Only at certain hours</label>
      <div class="line"${h ? '' : ' hidden'}><input type="text" class="hour" id="t-from" inputmode="numeric" maxlength="5" placeholder="09:00" autocomplete="off" aria-label="From, as hours and minutes on the 24-hour clock" value="${clock(h ? h.from : 540)}"><span class="muted">to</span><input type="text" class="hour" id="t-to" inputmode="numeric" maxlength="5" placeholder="17:00" autocomplete="off" aria-label="To, as hours and minutes on the 24-hour clock" value="${clock(h ? h.to : 1020)}"><span class="small muted">24-hour clock</span></div>
      <div class="days"${h ? '' : ' hidden'}>${DAYS.map((d, i) => `<label>${d}<input type="checkbox" data-day="${i}"${!h || h.days[i] ? ' checked' : ''}></label>`).join('')}</div></div>
    <h2>Then</h2>
    <label class="check"><input type="checkbox" id="t-notify"${draft.notify ? ' checked' : ''}> Show a notification</label>
    ${cards}
    <div class="line"><button type="button" class="btn small" data-do="add-web"${t.actions.length >= 5 ? ' disabled' : ''}>+ Web request</button><button type="button" class="btn small" data-do="add-command"${t.actions.length >= 5 ? ' disabled' : ''}>+ Command</button></div>
    <p class="small muted hint">A watch with a web request or a command fires at most every 5 seconds and 30 times an hour. Every change is still recorded, and History shows what each action did.</p>
    <div class="bottom"><button type="button" class="btn primary" data-do="back">Done</button></div>`;
}

function readTrigger() {
  if (view !== 'trigger' || !$('#t-hold')) return;
  const t = draft.trigger;
  t.holdS = Number($('#t-hold').value);
  const how = $('#t-colour').value;
  const rgb = $('#t-rgb').value;
  t.colour = how ? { away: how === 'away', rgb: [1, 3, 5].map((i) => parseInt(rgb.slice(i, i + 2), 16)), tolerance: Number($('#t-near').value), share: Number($('#t-share').value) } : null;
  t.hours = $('#t-hours').checked ? { from: minutes($('#t-from').value, t.hours ? t.hours.from : 540), to: minutes($('#t-to').value, t.hours ? t.hours.to : 1020), days: $$('#trigger [data-day]').map((b) => b.checked) } : null;
  draft.notify = $('#t-notify').checked;
  for (const card of $$('#trigger [data-action]')) {
    const a = t.actions[Number(card.dataset.action)];
    const f = (name) => $(`[data-f="${name}"]`, card);
    const rows = (list) => $$(`[data-rows="${list}"] [data-row]`, card).map((r) => ({ name: $('[data-n]', r).value, value: $('[data-v]', r).value, secret: !!$('[data-s]', r)?.checked }));
    if (a.kind === 'web') {
      a.url = f('url').value.trim();
      a.method = f('method').value;
      a.params = rows('params');
      a.headers = rows('headers');
      const b = a.body;
      if (b.kind === 'standard') a.pictures = f('pictures').checked;
      if (b.kind === 'json' || b.kind === 'text') b.text = f('text').value;
      if (b.kind === 'text') b.contentType = f('contentType').value;
      if (b.kind === 'form' || b.kind === 'multipart') b.fields = rows('fields');
      if (b.kind === 'multipart') { b.before = f('before').value; b.after = f('after').value; }
    } else {
      a.program = f('program').value.trim();
      a.args = $$('[data-rows="args"] [data-v]', card).map((box) => box.value);
      a.folder = f('folder').value;
      a.env = rows('env');
      a.limitS = Math.min(600, Math.max(1, Math.round(Number(f('limitS').value) || 60)));
    }
  }
}

// The body of a request when its kind is chosen, keeping what was typed where it fits.
function bodyOf(kind, was) {
  const text = was.text || '';
  const fields = was.fields || [];
  if (kind === 'json') return { kind, text: was.kind === 'json' ? text : '{\n  "text": "{{watch.name}} changed"\n}' };
  if (kind === 'form') return { kind, fields };
  if (kind === 'multipart') return { kind, fields, before: was.before ?? 'before', after: was.after ?? 'after' };
  if (kind === 'text') return { kind, text: was.kind === 'text' ? text : '{{watch.name}} changed', contentType: was.contentType || 'text/plain; charset=utf-8' };
  return { kind };
}

// The text box a value goes into: the one last typed in, in the same card.
let lastBox = null;
$('#trigger').addEventListener('focusin', (e) => { if (e.target.matches('[data-fill]')) lastBox = e.target; });

$('#trigger').addEventListener('change', (e) => {
  if (['t-colour', 't-hours'].includes(e.target.id)) { readTrigger(); redraw(renderTrigger); }
  // an hour is written back the one way the app writes times; what is no time goes back to what it was
  if (['t-from', 't-to'].includes(e.target.id)) { readTrigger(); e.target.value = clock(draft.trigger.hours[e.target.id === 't-from' ? 'from' : 'to']); }
  const card = e.target.closest('[data-action]');
  if (!card) return;
  const i = Number(card.dataset.action);
  const t = draft.trigger;
  const what = e.target.dataset.doChange;
  if (what === 'insert') {
    const name = e.target.value;
    e.target.value = '';
    const box = lastBox && lastBox.isConnected && card.contains(lastBox) ? lastBox : null;
    if (!name || !box) { if (name) fail("Click into the text the value should go into first."); return; }
    const at = box.selectionStart ?? box.value.length;
    box.setRangeText(`{{${name}}}`, at, box.selectionEnd ?? at, 'end');
    box.focus();
    return;
  }
  if (what === 'start') {
    const from = (t.actions[i].kind === 'web' ? help.requests : help.commands)[Number(e.target.value)];
    if (!from) return;
    t.actions[i] = JSON.parse(JSON.stringify(from.action));
    started[i] = from.note;
    delete tested[i];
    // the address of what one starts from is an example to write over: in clear, and marked
    revealed[i] = t.actions[i].kind === 'web';
    renderTrigger();
    const box = $(`[data-action="${i}"] [data-f="url"]`);
    if (box) { box.focus(); box.select(); }
    return;
  }
  readTrigger();
  const a = t.actions[i];
  if (e.target.dataset.f === 'body') { a.body = bodyOf(e.target.value, a.body); redraw(renderTrigger); }
  if (e.target.dataset.f === 'method' && ['GET', 'DELETE'].includes(a.method) && a.body.kind !== 'none') { a.body = { kind: 'none' }; redraw(renderTrigger); }
  if (e.target.dataset.f === 'method' && !['GET', 'DELETE'].includes(a.method)) redraw(renderTrigger);
  if (e.target.matches('[data-s]')) redraw(renderTrigger);
  // a header or parameter named like a secret is one, until its tick is taken off
  const named = e.target.matches('[data-rows="headers"] [data-n], [data-rows="params"] [data-n]') && e.target.closest('[data-rows]').dataset.rows;
  if (named && SECRET_NAME.test(e.target.value)) {
    const row = a[named][Number(e.target.closest('[data-row]').dataset.row)];
    if (row && !row.secret) {
      row.secret = true;
      // ticked on the page too, so a click that reads the page before it is drawn again keeps it
      const tick = e.target.closest('[data-row]').querySelector('[data-s]');
      if (tick) tick.checked = true;
      redraw(renderTrigger);
    }
  }
});
$('#trigger').addEventListener('click', async (e) => {
  const b = e.target.closest('[data-do]');
  if (!b) return;
  readTrigger();
  const i = Number(b.dataset.i);
  const t = draft.trigger;
  if (b.dataset.do === 'back') { tested = {}; show('edit'); }
  if (b.dataset.do === 'add-web') { t.actions.push(newWeb()); renderTrigger(); }
  if (b.dataset.do === 'add-command') { t.actions.push(newCommand()); renderTrigger(); }
  if (b.dataset.do === 'remove') { t.actions.splice(i, 1); tested = {}; started = {}; revealed = {}; renderTrigger(); $('#trigger [data-do="add-web"]').focus(); }
  if (b.dataset.do === 'row-add' || b.dataset.do === 'row-drop') {
    const a = t.actions[Number(b.closest('[data-action]').dataset.action)];
    const list = b.dataset.list;
    const rows = list === 'fields' ? a.body.fields : a[list];
    if (b.dataset.do === 'row-drop') rows.splice(Number(b.dataset.n), 1);
    else rows.push(list === 'args' ? '' : { name: '', value: '', secret: false });
    renderTrigger();
    if (b.dataset.do === 'row-drop') $(`[data-action="${b.closest('[data-action]').dataset.action}"] [data-rows="${list}"] .add`)?.focus(); // the row took the focus with it
    if (b.dataset.do === 'row-add') $(`[data-action="${b.closest('[data-action]').dataset.action}"] [data-rows="${list}"] [data-row]:last-of-type input`)?.focus();
  }
  if (b.dataset.do === 'browse' || b.dataset.do === 'browse-folder') {
    const folder = b.dataset.do === 'browse-folder';
    const picked = await invoke('choose_path', { folder }).catch(() => null);
    if (picked && view === 'trigger') { readTrigger(); t.actions[i][folder ? 'folder' : 'program'] = picked; renderTrigger(); }
  }
  if (b.dataset.do === 'reveal') {
    const box = $('[data-f="url"]', b.closest('.card'));
    revealed[i] = !revealed[i];
    box.type = revealed[i] ? 'text' : 'password';
    b.textContent = revealed[i] ? 'Hide' : 'Show';
  }
  if (b.dataset.do === 'test') {
    const line = $(`[data-result="${i}"]`);
    b.disabled = true;
    line.className = 'result';
    line.textContent = 'Running…';
    const { preview, full, fullWhy, moved, ...watch } = draft;
    tested[i] = await invoke('test_action', { watch, index: i }).catch((err) => ({ ok: false, result: String(err) }));
    if (view === 'trigger' && b.isConnected) { readTrigger(); renderTrigger(); }
  }
});

listen('picked', ({ payload }) => {
  if (!draft) return;
  if (!payload) { // cancelled: back to where the picker was opened from
    show(view === 'edit' ? 'edit' : 'pick');
    return;
  }
  Object.assign(draft, { x: payload.x, y: payload.y, w: payload.w, h: payload.h, preview: payload.preview, window: null, full: null, moved: false });
  show('edit');
});

// ---------- History ----------

async function openHistory(id, selectTime) {
  show('history');
  await loadHistory(id, selectTime);
}

async function loadHistory(id, selectTime) {
  const events = await call('history', { id });
  const done = await invoke('trigger_log', { id }).catch(() => []);
  const item = state.watches.find((i) => i.watch.id === id);
  if (item) item.unseen = false;
  const keep = events.find((e) => e.time === selectTime);
  const same = hist.id === id;
  // what was ticked stays ticked while it is still there; another watch starts fresh
  const picked = same && hist.picked ? new Set(events.map((e) => e.time).filter((t) => hist.picked.has(t))) : null;
  hist = { ...hist, id, events, done, time: keep ? keep.time : events[0] ? events[0].time : null, picked, ask: same && events.length ? hist.ask : null };
  if (hist.ask === 'picked' && !(picked && picked.size)) hist.ask = null;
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
    const ran = (hist.done || []).filter((d) => d.change === e.time);
    const mark = [e.notified ? 'Notified' : e.skipped || (e.quiet ? 'Quiet time' : ''), ran.length ? (ran.every((d) => d.ok) ? `${ran.length} done` : 'Action failed') : ''].filter(Boolean).join(' · ');
    if (hist.picked) {
      const on = hist.picked.has(e.time);
      return `${head}<button type="button" class="row pick${on ? ' on' : ''}" data-time="${e.time}" role="checkbox" aria-checked="${on}">
      <span class="tick" aria-hidden="true">${on ? '✓' : ''}</span><span class="time">${time(e.time)}</span><span class="mark">${mark}</span><span class="pct">${pct(e.percent)}</span></button>`;
    }
    return `${head}<button type="button" class="row${e.time === sel.time ? ' on' : ''}" data-time="${e.time}"${e.time === sel.time ? ' aria-current="true"' : ''}>
      <span class="time">${time(e.time)}</span><span class="mark">${mark}</span><span class="pct">${pct(e.percent)}</span></button>`;
  }).join('');
  const scroll = $('.scroll', el) ? $('.scroll', el).scrollTop : 0;
  const count = hist.picked ? hist.picked.size : 0;
  const name = esc((state.watches.find((i) => i.watch.id === hist.id) || { watch: { name: '' } }).watch.name);
  const question = { one: `Delete the change of ${time(sel.time)} and its pictures?`, picked: `Delete ${count} ${count === 1 ? 'change' : 'changes'} and their pictures?`, all: `Delete all ${hist.events.length} changes of ${name} and their pictures? The watch itself stays.` }[hist.ask];
  const asking = question ? `<div class="banner bad ask"><span>${question} This cannot be undone.</span><button type="button" class="link danger" data-do="delete-yes">Delete</button><button type="button" class="link" data-do="delete-no">Cancel</button></div>` : '';
  const tools = hist.picked
    ? `<div class="tools"><span>${count} selected</span><button type="button" class="link push" data-do="pick-all">${count === hist.events.length ? 'None' : 'All'}</button><button type="button" class="link danger" data-do="ask-picked"${count ? '' : ' disabled'}>Delete</button><button type="button" class="link" data-do="pick-stop">Done</button></div>`
    : `<div class="tools"><button type="button" class="link push" data-do="pick-start">Select</button><button type="button" class="link danger" data-do="ask-all">Clear history</button></div>`;
  const did = (hist.done || []).filter((d) => d.change === sel.time).reverse()
    .map((d) => `<p class="result ${d.ok ? 'ok' : 'bad'}">${esc(d.word)} · ${esc(d.label)}: ${esc(d.result)}${d.ms >= 1000 ? ` (${(d.ms / 1000).toFixed(1)} s)` : ''}</p>`).join('');
  el.innerHTML = `${picker}
    <div class="shots">
      <div class="shot"><span class="cap">Before</span><div class="stage"><span class="frame"><img alt="Before the change" data-pic="${esc(hist.id)}/${esc(sel.before)}"></span></div></div>
      <div class="shot after"><span class="cap">After · ${time(sel.time)}</span><div class="stage"><span class="frame"><img alt="After the change" data-pic="${esc(hist.id)}/${esc(sel.after)}"><span class="mark-box" hidden></span></span></div></div>
    </div>
    <div class="buttons">
      <button type="button" class="btn small" data-do="diff" aria-pressed="${hist.showDiff}">Show what changed</button>
      <button type="button" class="btn small" data-do="folder">Open folder</button>
      <button type="button" class="btn small danger narrow" data-do="ask-one" aria-label="Delete this change" title="Delete this change">${BIN}</button>
    </div>
    ${did ? `<div class="done">${did}</div>` : ''}
    ${asking || tools}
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
  if (row) {
    const t = Number(row.dataset.time);
    if (hist.picked) {
      if (!hist.picked.delete(t)) hist.picked.add(t);
      if (hist.ask === 'picked') hist.ask = null;
    } else {
      hist.time = t;
      if (hist.ask === 'one') hist.ask = null;
    }
    renderHistory();
    return;
  }
  const b = e.target.closest('[data-do]');
  if (!b) return;
  const act = b.dataset.do;
  if (act === 'diff') { hist.showDiff = !hist.showDiff; renderHistory(); }
  if (act === 'folder') call('open_folder', { id: hist.id });
  if (act === 'pick-start') { hist.picked = new Set(); hist.ask = null; renderHistory(); }
  if (act === 'pick-stop') { hist.picked = null; hist.ask = null; renderHistory(); }
  if (act === 'pick-all') { hist.picked = new Set(hist.picked.size === hist.events.length ? [] : hist.events.map((x) => x.time)); hist.ask = null; renderHistory(); }
  if (act === 'ask-one' || act === 'ask-picked' || act === 'ask-all') { hist.ask = act.slice(4); renderHistory(); $('#history [data-do="delete-no"]')?.focus(); }
  if (act === 'delete-no') { hist.ask = null; renderHistory(); }
  if (act === 'delete-yes') deleteAsked(b);
});

/** Deletes what the user just confirmed in History, then shows what is left. */
async function deleteAsked(button) {
  const { id, ask } = hist;
  button.disabled = true;
  // after one change is deleted, the one that was next to it is shown
  const at = hist.events.findIndex((e) => e.time === hist.time);
  const next = ask === 'one' ? (hist.events[at + 1] || hist.events[at - 1] || {}).time : hist.time;
  try {
    if (ask === 'all') await call('clear_history', { id });
    else await call('delete_changes', { id, times: ask === 'one' ? [hist.time] : [...hist.picked] });
    for (const path of [...pictures.keys()]) if (path.startsWith(id + '/')) pictures.delete(path);
    if (ask !== 'one') hist.picked = null;
  } catch { /* said in the toast; show what is really there */ }
  hist.ask = null;
  await loadHistory(id, next == null ? null : next);
}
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
      <label class="check"><input type="checkbox" data-key="remote" id="s-remote"${s.remote ? ' checked' : ''} disabled> Show on my other devices over Tailscale</label>
      <p class="small muted hint under" id="remote-note">Looking for Tailscale…</p>
      <div class="folder under" id="remote-url" hidden><span class="path"><bdi></bdi></span>
        <button type="button" class="btn small" data-do="copy">Copy</button><button type="button" class="btn small" data-do="test">Test</button></div>
      <div class="qr under" id="remote-qr" hidden><img alt="The address as a QR code" width="132" height="132"><p class="small muted hint">On your phone: be signed in to Tailscale, point the camera here, then press <b>Turn on notifications</b> at the top of the page. On an iPhone or iPad first add the page to the Home Screen (Share, then Add to Home Screen) and open it from there.</p></div>
      <label class="check"><input type="checkbox" data-key="updates"${s.updates ? ' checked' : ''}> Look for updates</label>
    </div>
    <div class="field"><label for="s-keep">Keep changes for</label><select id="s-keep" data-key="keepDays">${options(KEEP, s.keepDays)}</select></div>
    <div class="field"><span>Pictures folder</span>
      <div class="folder"><span class="path" title="${esc(s.folder)}"><bdi>${esc(s.folder)}</bdi></span>
        <button type="button" class="btn small" data-do="open">Open</button><button type="button" class="btn small" data-do="change">Change</button></div></div>
    <div class="field"><span>Version ${esc(state.version)}</span>
      <div class="line">${state.update ? '<button type="button" class="btn small" data-do="update">Update now</button>' : '<button type="button" class="btn small" data-do="check">Check for updates</button>'}<span class="small muted" id="update-note">${state.update ? `Version ${esc(state.update)} is ready.` : ''}</span></div></div>
    <div class="line small muted push-down"><span>Pictures stay on this computer. Region Watch is made by Nando Sangenetto.</span><button type="button" class="link push" data-do="site">Project page</button></div>`;
  if (remoteInfo && Date.now() - remoteInfo.at < 10000) showRemote(remoteInfo);
  else invoke('remote_status').then((info) => { remoteInfo = { ...info, at: Date.now() }; if (view === 'settings') showRemote(remoteInfo); }).catch(() => {});
}

// The web page for the owner's other devices. Asking Tailscale takes a moment, so the answer is kept for a while.
let remoteInfo = null;

function showRemote(info) {
  const box = $('#s-remote');
  if (!box) return;
  const ready = info.tailscale === 'ready';
  box.disabled = !ready && !box.checked;
  $('#remote-note').textContent = !ready ? info.why
    : info.error ? info.error
    : box.checked && info.url ? 'The page is on. Open this address on a phone or another computer that is signed in to Tailscale as you. Nobody else can open it.'
    : box.checked ? 'Starting…'
    : 'The page is off. Tick this to see the watches and changes in a browser on your own devices, with notifications there. Never on the open internet.';
  const on = box.checked && !!info.url;
  $('#remote-url').hidden = !on;
  $('#remote-url bdi').textContent = info.url || '';
  $('#remote-qr').hidden = true;
  if (on) invoke('remote_qr').then((qr) => { if (qr && $('#remote-qr')) { $('#remote-qr img').src = qr; $('#remote-qr').hidden = false; } }).catch(() => {});
}

$('#settings').addEventListener('change', async (e) => {
  const key = e.target.dataset.key;
  if (!key) return;
  const settings = { ...state.settings, [key]: e.target.type === 'checkbox' ? e.target.checked : Number(e.target.value) };
  if (key === 'remote') { remoteInfo = null; e.target.disabled = true; $('#remote-note').textContent = e.target.checked ? 'Starting…' : 'Stopping…'; }
  try { await call('save_settings', { settings }); } finally { await refresh(); }
});
$('#settings').addEventListener('click', async (e) => {
  const b = e.target.closest('[data-do]');
  if (!b) return;
  if (b.dataset.do === 'open') call('open_folder', { id: null });
  if (b.dataset.do === 'site') call('open_site');
  if (b.dataset.do === 'change') { await call('choose_folder'); await refresh(); }
  if (b.dataset.do === 'copy') {
    await navigator.clipboard.writeText($('#remote-url bdi').textContent).catch(() => fail('Could not copy the address.'));
    b.textContent = 'Copied';
    setTimeout(() => { if (b.isConnected) b.textContent = 'Copy'; }, 2000);
  }
  if (b.dataset.do === 'update') await installUpdate(b);
  if (b.dataset.do === 'check') {
    b.disabled = true;
    $('#update-note').textContent = 'Checking…';
    // a found version redraws this page with the "Update now" button
    const say = await invoke('check_update').then((v) => (v ? null : 'This is the newest version.'), (e) => String(e));
    if (say && b.isConnected) { b.disabled = false; $('#update-note').textContent = say; }
  }
  if (b.dataset.do === 'test') {
    b.disabled = true;
    const told = await call('remote_test').finally(() => { b.disabled = false; });
    $('#remote-note').textContent = told ? `Sent to ${told} ${told === 1 ? 'browser' : 'browsers'}.` : 'No browser has turned on notifications yet. Open the address on the other device first.';
  }
});

// ---------- keys ----------

// Esc goes back or takes a question away; Enter in a field of Edit watch saves.
window.addEventListener('keydown', (e) => {
  if (e.isComposing || e.ctrlKey || e.altKey || e.metaKey) return;
  const press = (sel) => { const b = $(sel); if (b && !b.disabled) { e.preventDefault(); b.click(); } };
  if (e.key === 'Escape' && e.target.tagName !== 'SELECT') {
    if (!$('#where').hidden) { $('#where').hidden = true; return; }
    if (view === 'watches') press('#watches [data-do="drop-no"]');
    if (view === 'pick') press('#pick [data-do="cancel"]');
    if (view === 'edit') press(deleteAsk ? '#edit [data-do="delete-no"]' : '#edit [data-do="cancel"]');
    if (view === 'trigger') press('#trigger [data-do="back"]');
    if (view === 'history') press(hist.ask ? '#history [data-do="delete-no"]' : '#history [data-do="pick-stop"]');
  }
  if (e.key === 'Enter' && view === 'edit' && e.target.matches('#edit input[type=text], #edit input[type=number]')) press('#edit [data-do="save"]');
});

// ---------- start ----------

for (const b of $$('.tabs button')) b.addEventListener('click', () => show(b.dataset.tab));
window.addEventListener('contextmenu', (e) => e.preventDefault());
listen('state', () => refresh().catch(() => {}));
refresh().then(() => show('watches'));
