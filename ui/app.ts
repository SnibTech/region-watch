// The main window: Watches, What to watch, Edit watch, History and Settings.
// Every dynamic position or picture is set through the DOM after the HTML is in place,
// never as a style attribute inside the HTML that is built here from data.
import type { Args, Commands } from './types/commands.ts';
import type { Draft, View } from './types/app.ts';
import type { Action, ActionHelp, Done, Event as Change, Hours, Pair, Paired, Preset, RemoteStatus, State, Step, Trigger, Watch, WatchState, WindowListed } from './types/rust.ts';

/// A box as shares of the whole window: left, top, width, height.
type Share = [number, number, number, number];
type Web = Extract<Action, { kind: 'web' }>;
type Command = Extract<Action, { kind: 'command' }>;
/// The pick whose answer is awaited, with the watch it is for.
interface Picking { no: number; draft: Draft | null }
/// What an action's Test button said.
interface Said { ok: boolean; result: string; sent?: string; got?: string }
interface Hist { id: string | null; events: Change[]; done: Done[]; time: number | null; showDiff: boolean; picked: Set<number> | null; ask: string | null; askTime: number | null }
interface CropFrom { r: DOMRect; x: number; y: number; kind: string; from: Share | null | undefined }

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = <T extends Element>(sel: string, kind: new () => T, root: ParentNode = document): T | null => {
  const found = root.querySelector(sel);
  return found instanceof kind ? found : null;
};
const $$ = <T extends Element>(sel: string, kind: new () => T, root: ParentNode = document): T[] => [...root.querySelectorAll(sel)].filter((el): el is T => el instanceof kind);
/// An element the page is written with: without it the page is not this page.
const part = <T extends Element>(sel: string, kind: new () => T, root: ParentNode = document): T => {
  const found = $(sel, kind, root);
  if (!found) throw new Error(`The page has no ${sel}.`);
  return found;
};
/// The element of `sel` that an event happened in, or `from` itself is in.
function near(e: Event, sel: string): HTMLElement | null {
  return e.target instanceof Element ? up(e.target, sel) : null;
}
function up(from: Element, sel: string): HTMLElement | null {
  const found = from.closest(sel);
  return found instanceof HTMLElement ? found : null;
}
/// What the page is built to have at this point: checked, and an error where it is not.
function must<T>(value: T | null | undefined, what = 'value'): T {
  if (value === null || value === undefined) throw new Error(`The page has no ${what} here.`);
  return value;
}
const off = (b: HTMLElement, yes: boolean): void => { if (b instanceof HTMLButtonElement) b.disabled = yes; };
const isText = (el: unknown): el is HTMLInputElement | HTMLTextAreaElement => el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement;
const VIEWS: string[] = ['watches', 'pick', 'edit', 'trigger', 'history', 'settings'] satisfies View[];
const isView = (v: unknown): v is View => typeof v === 'string' && VIEWS.includes(v);
const AMP: Partial<Record<string, string>> = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };
const esc = (s: string | number): string => String(s).replace(/[&<>"']/g, (c) => AMP[c] ?? c);

const INTERVALS: [number, string][] = [[1000, '1 second'], [2000, '2 seconds'], [5000, '5 seconds'], [10000, '10 seconds'], [30000, '30 seconds'], [60000, '1 minute']];
const QUIET: [number, string][] = [[0, 'No pause'], [30, '30 seconds'], [300, '5 minutes'], [1800, '30 minutes']];
const KEEP: [number, string][] = [[1, '1 day'], [7, '7 days'], [30, '30 days'], [90, '90 days']];
const SVG = (size: number, paths: string): string => `<svg aria-hidden="true" width="${String(size)}" height="${String(size)}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">${paths}</svg>`;
const PAST = SVG(18, '<path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><path d="M3 3v5h5"/><path d="M12 7v5l3 2"/>'); // a clock running back: History
const BACK = SVG(18, '<path d="M19 12H5M11 6l-6 6 6 6"/>');
const AREA = SVG(24, '<path d="M4 9V5h4M16 5h4v4M20 15v4h-4M8 19H4v-4"/>');
const WINDOW = SVG(24, '<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M3 9h18"/>');
// The way back at the top of a page that was opened from another.
const back = (act: string, label: string): string => `<button type="button" class="icon" data-do="${act}" aria-label="${label}" title="${label}">${BACK}</button>`;

let state: State | null = null;
let view: View = 'watches';
const infoOpen = new Set<string>(); // the "i" explanations in Settings that are open
let whereUp = false; // the outline of the watch being edited is on the screen
let draft: Draft | null = null; // the watch being made or edited
// One rule for everything that answers later (a picker, a window's picture): the answer
// names what asked for it, and it is dropped when that is not what is open any more.
// A pick carries a number through the app and back; `picking` is the pick whose answer is
// awaited, with the watch it is for. Leaving the watch ends it.
let pickNo = Date.now(); // never a number an earlier page of this window used
let picking: Picking | null = null;
const inDraft = (): boolean => view === 'edit' || view === 'pick' || view === 'trigger';
type Picker = 'start_picker' | 'start_window_picker';
type NoPick<T> = T extends unknown ? Omit<T, 'pick'> : never;
// The buttons that ask for a picker are off while a pick is awaited: one pick at a time.
function pickButtons(): void {
  for (const b of $$('#pick [data-do="region"], #edit [data-do="change"], #edit [data-do="on-window"], #edit [data-do="larger"]', HTMLButtonElement)) b.disabled = !!picking;
}
function startPick(cmd: Picker, args: NoPick<Commands[Picker]['args']>): Promise<unknown> {
  // a second asking while one is awaited is not sent: its picker would take the first one's place
  if (picking) return Promise.resolve();
  const mine = (picking = { no: ++pickNo, draft });
  pickButtons();
  return call(cmd, { ...args, pick: mine.no }).catch(() => { if (picking === mine) { picking = null; pickButtons(); } });
}
// The page of a watch is left: a picker that is still up has nobody to answer to.
function endPick(): void {
  if (!picking) return;
  const pick = picking.no;
  picking = null;
  pickButtons();
  // with its number: a picker that is still being put up for it must not come up
  invoke('picker_cancel', { pick }).catch(() => {});
}
const BIN = SVG(18, '<path d="M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3"/>');
// picked: the changes ticked for deleting, or null when not selecting. ask: what the user is
// asked to confirm, 'one', 'picked' or 'all'.
let hist: Hist = { id: null, events: [], done: [], time: null, showDiff: false, picked: null, ask: null, askTime: null };
let dropRecent: string | null = null; // the recent change ("watch/time") the user is asked about deleting
const pictures = new Map<string, string>(); // saved change pictures never change, so they are fetched once
// The app's state, where it has to have come already.
function loaded(): State {
  if (!state) throw new Error('The state of the app has not come yet.');
  return state;
}

const time = (ms: number): string => new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false });
// When something happened, the one way it is written (the phone page writes it the same
// way): the time today, "Yesterday 23:51", "Dec 8 23:51". Seconds only in History's list.
function when(ms: number): string {
  const d = new Date(ms);
  const days = Math.round((new Date().setHours(0, 0, 0, 0) - new Date(ms).setHours(0, 0, 0, 0)) / 86400000);
  const day = days === 0 ? '' : days === 1 ? 'Yesterday ' : d.toLocaleDateString([], { month: 'short', day: 'numeric' }) + ' ';
  return day + d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false });
}
// The one question before anything is deleted: what, a filled button that does it, Cancel.
// The buttons are `${act}-yes` and `${act}-no`. With another `word` it is a question that
// deletes nothing.
function ask(text: string, act: string, attrs = '', word = 'Delete', no = 'Cancel'): string {
  return `<div class="ask${word === 'Delete' ? '' : ' plain'}" role="group" aria-label="${esc(text)}"><span>${esc(text)}</span><div class="acts"><button type="button" class="btn small${word === 'Delete' ? ' danger solid' : ''}" data-do="${act}-yes"${attrs}>${word}</button><button type="button" class="btn small" data-do="${act}-no">${no}</button></div></div>`;
}
const GONE = "This can't be undone.";
const pct = (p: number): string => (p >= 10 ? p.toFixed(0) : p.toFixed(1)) + '%';
const every = (ms: number): string => (ms >= 60000 ? String(ms / 60000) + ' min' : String(ms / 1000) + ' s');
const options = (list: [string | number, string][], value: string | number | null): string => list.map(([v, label]) => `<option value="${String(v)}"${v === value ? ' selected' : ''}>${label}</option>`).join('');

function dayLabel(ms: number): string {
  const d = new Date(ms);
  const days = Math.round((new Date().setHours(0, 0, 0, 0) - new Date(ms).setHours(0, 0, 0, 0)) / 86400000);
  if (days === 0) return 'Today';
  if (days === 1) return 'Yesterday';
  return d.toLocaleDateString([], { weekday: 'short', month: 'short', day: 'numeric' });
}

let toastTimer = 0;
function toast(text: unknown, ok: boolean): void {
  const el = part('#toast', HTMLElement);
  el.textContent = String(text);
  el.className = ok ? 'ok' : '';
  el.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { el.hidden = true; }, ok ? 2000 : 6000);
}
const fail = (error: unknown): void => { toast(error, false); };
const say = (text: string): void => { toast(text, true); };
const call = <K extends keyof Commands>(cmd: K, ...args: Args<K>): Promise<Commands[K]['result']> => invoke(cmd, ...args).catch((e: unknown) => { fail(e); throw e; });

/** Fills every <img data-pic="watch/file.png"> under `root`. */
function loadPictures(root: ParentNode, cache: boolean): void {
  for (const img of $$('img[data-pic]', HTMLImageElement, root)) {
    const path = img.dataset.pic;
    if (path === undefined) continue;
    const known = cache && pictures.get(path);
    if (known) { img.src = known; continue; }
    invoke('picture', { path }).then((url) => {
      if (cache) pictures.set(path, url);
      img.src = url;
    }).catch(() => { img.hidden = true; });
  }
}

function show(next: View): void {
  if (next !== 'edit') hideWhere(); // the outline belongs to the watch's own screen
  if (next !== 'settings' && infoOpen.size) closeInfos();
  if (next !== 'edit') deleteAsk = false;
  leaveAsk = false;
  // A page opens at its top, not where it was left the last time (the browser keeps that
  // place while the page is hidden). Coming back from "Set up" the watch's page stays put.
  const fromTop = next !== view && !(view === 'trigger' && next === 'edit');
  view = next;
  if (!inDraft()) endPick();
  for (const s of $$('main > section', HTMLElement)) s.hidden = s.id !== view;
  if (fromTop) part('#' + view, HTMLElement).scrollTop = 0;
  // changes that came in while another page was open are not in the list yet
  if (view === 'history' && hist.id) void loadHistory(hist.id, hist.time);
  const tab = view === 'edit' || view === 'pick' || view === 'trigger' ? 'watches' : view;
  for (const b of $$('.tabs button', HTMLElement)) {
    if (b.dataset.tab === tab) b.setAttribute('aria-current', 'page');
    else b.removeAttribute('aria-current');
  }
  render();
  // Tab goes on from the top of a page that was just opened
  // (a page without a way back starts from its tab, so the keyboard is never left nowhere)
  if (state) ($(`#${view} .head .icon`, HTMLElement) || $('.tabs button[aria-current]', HTMLElement))?.focus({ preventScroll: true });
}

// A tooltip with the whole text only where the text does not fit.
function tips(): void {
  for (const el of $$(`#${view} [title]`, HTMLElement)) {
    const texts = el.matches('.name, .clip') ? [el] : $$('.name', HTMLElement, el);
    if (texts.length && !texts.some((t) => t.scrollWidth > t.clientWidth)) el.title = '';
    if (el.matches('.msg') && el.scrollHeight <= el.clientHeight + 1) el.title = '';
  }
}

function render(): void {
  if (!state) return;
  // the list of watches is drawn again whenever something changes: what had the focus
  // (a switch just pressed with Space) has it again afterwards
  const had = view === 'watches' && document.activeElement instanceof HTMLElement && document.activeElement.closest('#watches') ? document.activeElement.dataset : null;
  draw();
  if (had && had.do && !document.activeElement?.closest('#watches')) $$(`#watches [data-do="${had.do}"]`, HTMLElement).find((el) => el.dataset.id === had.id && el.dataset.time === had.time)?.focus();
  tips();
}

function draw(): void {
  if (view === 'watches') renderWatches();
  if (view === 'pick') renderPick();
  if (view === 'edit') renderEdit();
  if (view === 'trigger') renderTrigger();
  if (view === 'history') renderHistory();
  if (view === 'settings') renderSettings();
}

async function refresh(): Promise<void> {
  state = await call('get_state');
  if (view === 'history' && hist.id) await loadHistory(hist.id, hist.time);
  else if (view !== 'edit' && view !== 'trigger') render(); // never redraw a form someone is typing in
}

// ---------- Watches ----------

// Every status pill is as wide as the widest status word in the font in use, so what
// stands next to it is at the same place in every row.
function sizePills(): void {
  const probe = document.createElement('span');
  probe.className = 'pill';
  probe.style.cssText = 'position:absolute;visibility:hidden;width:auto;padding:3px 9px';
  document.body.append(probe);
  let widest = 0;
  for (const word of ['Paused', 'Waiting', 'Problem', 'Changed', 'Watching']) { probe.textContent = word; widest = Math.max(widest, probe.getBoundingClientRect().width); }
  probe.remove();
  if (widest) document.documentElement.style.setProperty('--pill-w', String(Math.ceil(widest)) + 'px');
}
sizePills();
if ('fonts' in document) void document.fonts.ready.then(sizePills);

function statusOf(item: WatchState): [string, string] {
  if (!item.watch.enabled || loaded().pausedAll) return ['paused', 'Paused'];
  if (item.waiting) return ['paused', 'Waiting'];
  if (item.error) return ['problem', 'Problem'];
  if (item.unseen) return ['changed', 'Changed'];
  return ['watching', 'Watching'];
}

// Linux on Wayland: the desktop's screen share was stopped or refused. Nothing is asked
// again until the button is pressed.
function sharingBanner(): string {
  const state = loaded();
  if (state.sharing !== 'stopped') return '';
  // something failed: said as it is, not as if the screen had been refused or stopped
  const said = state.sharingTrouble ? esc(state.sharingTrouble) + ' Try again, and share the same screen as before.'
    : 'The screen is not being shared with Region Watch, so nothing is being watched. Share the same screen as before, so that every watch finds its area.';
  return `<div class="banner bad long"><span>${said}</span>` + '<button type="button" class="btn small" data-do="share">Share the screen again</button></div>';
}

// Something that went wrong while starting, such as a settings file that could not be read.
function noticeBanner(): string {
  const state = loaded();
  if (!state.notice) return '';
  return `<div class="banner bad long"><span>${esc(state.notice)}</span><div class="acts"><button type="button" class="btn small" data-do="notice-folder">Open its folder</button><button type="button" class="btn small" data-do="notice">OK</button></div></div>`;
}

// macOS only: without the Screen Recording permission a capture shows just the wallpaper.
function accessBanner(): string {
  if (loaded().screenAccess) return '';
  return '<div class="banner bad long"><span>Region Watch is not allowed to see the screen. Turn it on under Privacy &amp; Security → Screen Recording, then quit and open Region Watch again. If it is already on there, remove Region Watch from that list with the minus button, add it again, then quit and open Region Watch.</span><button type="button" class="btn small" data-do="access">Open settings</button></div>';
}

// A newer version was found. Nothing is installed until the button is pressed.
// "Update now" at work: a bar and a line under it. Without a known size the bar only moves.
function updateBar(): string {
  const u = must(loaded().updating, 'update');
  const value = u.total ? ` max="${String(u.total)}" value="${String(Math.min(u.done, u.total))}"` : '';
  return `<div class="updating" role="group" aria-label="Updating Region Watch"><progress${value} aria-label="Update progress"></progress><span class="small" aria-live="polite">${esc(u.text)}</span></div>`;
}
function updateBanner(): string {
  const state = loaded();
  // the start after an update says how it went, once
  if (state.updated) return `<div class="banner long${state.updated.ok ? ' good' : ' bad'}" role="status"><span>${esc(state.updated.text)}</span><div class="acts"><button type="button" class="btn small" data-do="updated-ok">OK</button></div></div>`;
  if (state.updating) return `<div class="banner long"><span>Updating to version ${esc(state.update || '')}</span>${updateBar()}</div>`;
  if (!state.update) return '';
  return `<div class="banner"><span>New update available</span><button type="button" class="btn small" data-do="update">Update now</button></div>`;
}

// The bar and its line are changed where they stand: the page is not drawn again for every step.
function showUpdating(step: Step | null): void {
  const state = loaded();
  const was = state.updating;
  state.updating = step;
  const bars = $$('.updating', HTMLElement);
  if (!step || !was || !bars.length) {
    render();
    return;
  }
  for (const el of bars) {
    const bar = part('progress', HTMLProgressElement, el);
    if (step.total) { bar.max = step.total; bar.value = Math.min(step.done, step.total); } else bar.removeAttribute('value');
    const line = part('span', HTMLElement, el);
    if (line.textContent !== step.text) line.textContent = step.text;
  }
}

async function installUpdate(b: HTMLElement): Promise<void> {
  off(b, true);
  // a failure is said by `call`; the button comes back with the next drawing
  try { await call('install_update'); } finally { if (b.isConnected) off(b, false); }
}

function renderWatches(): void {
  const state = loaded();
  const el = part('#watches', HTMLElement);
  const banners = `${noticeBanner()}${updateBanner()}${accessBanner()}${sharingBanner()}`;
  const bottom = '<div class="bottom"><button type="button" class="btn primary" data-do="new">+ New watch</button></div>';
  if (!state.watches.length) {
    el.innerHTML = `<div class="head"><h1>Watches</h1></div>${banners}
      <p class="empty"><b>Nothing is being watched yet</b>Press + New watch to pick a part of the screen or a window. Region Watch tells you when it changes.</p>${bottom}`;
    return;
  }
  const rows = state.watches.map((item) => {
    const w = item.watch;
    const [cls, label] = statusOf(item);
    // why it waits or what is wrong: on a line of its own, under the row
    const said = item.error && w.enabled && !state.pausedAll ? `<p class="msg${item.waiting ? '' : ' bad'}" title="${esc(item.error)}">${esc(item.error)}</p>` : '';
    return `<div class="watch ${cls}">
      <div class="thumb"><img alt="" data-pic="${esc(w.id)}/thumb.png"></div>
      <button type="button" class="text" data-do="edit" data-id="${esc(w.id)}" aria-label="Edit ${esc(w.name)}" title="${esc(w.name)}"><span class="name">${esc(w.name)}</span><span class="meta">${w.window ? esc(w.window.app) : String(w.w) + ' × ' + String(w.h)} · ${every(w.intervalMs)} · ${String(+w.threshold.toFixed(2))}%</span></button>
      <button type="button" class="icon" data-do="history" data-id="${esc(w.id)}" aria-label="History of ${esc(w.name)}" title="History">${PAST}</button>
      <span class="pill ${cls}">${label}</span>
      <label class="tick-box" title="${w.enabled ? 'Watching: switch off to pause' : 'Paused: switch on to watch'}"><input type="checkbox" role="switch" class="switch" data-do="toggle" data-id="${esc(w.id)}" aria-label="Watch ${esc(w.name)}"${w.enabled ? ' checked' : ''}></label>
      ${said}
    </div>`;
  }).join('');
  if (dropRecent && !state.recent.some((e) => e.watch + '/' + String(e.time) === dropRecent)) dropRecent = null;
  const recent = state.recent.map((e) => (e.watch + '/' + String(e.time) === dropRecent
    ? ask(`Delete the change of ${e.name} at ${when(e.time)} and its pictures? ${GONE}`, 'drop', ` data-id="${esc(e.watch)}" data-time="${String(e.time)}"`)
    : `<div class="pair"><button type="button" class="row recent" data-do="history" data-id="${esc(e.watch)}" data-time="${String(e.time)}">
      <span class="time">${when(e.time)}</span><span class="name" title="${esc(e.name)}">${esc(e.name)}</span><span class="pct">${pct(e.percent)}</span></button>
      <button type="button" class="icon bin" data-do="drop" data-id="${esc(e.watch)}" data-time="${String(e.time)}" aria-label="Delete the change of ${esc(e.name)} at ${when(e.time)}" title="Delete this change">${BIN}</button></div>`)).join('');
  el.innerHTML = `<div class="head"><h1>Watches</h1></div>
    ${banners}${state.pausedAll ? '<div class="banner"><span>All watches are paused.</span><button type="button" class="btn small" data-do="resume">Resume</button></div>' : ''}
    <div class="list">${rows}</div>
    ${recent ? `<h2>Recent changes</h2><div class="list" id="recent">${recent}</div>` : ''}
    ${bottom}`;
  // the names start at one place, whatever the times before them say
  $('#recent', HTMLElement)?.style.setProperty('--time-w', String(Math.max(...state.recent.map((e) => when(e.time).length))) + 'ch');
  loadPictures(el, false);
}

part('#watches', HTMLElement).addEventListener('click', (e) => {
  const b = near(e, '[data-do]');
  if (!b) return;
  const id = b.dataset.id;
  if (b.dataset.do === 'new') {
    savedDraft = null;
    draft = { id: '', name: 'Watch ' + String(loaded().watches.length + 1), x: 0, y: 0, w: 0, h: 0, intervalMs: 2000, threshold: 1.5, ignoreFaint: true, quietS: 30, notify: true, enabled: true, preview: null, trigger: noTrigger() };
    wins = null;
    show('pick');
  }
  if (b.dataset.do === 'edit') {
    draft = { ...structuredClone(must(loaded().watches.find((i) => i.watch.id === id), 'watch').watch), preview: null };
    draft.trigger = { ...noTrigger(), ...draft.trigger };
    draft.trigger.actions = draft.trigger.actions.map(whole);
    savedDraft = core(draft);
    started = {};
    if (draft.window) {
      const mine = draft;
      const target = draft.window; // another window picked meanwhile is another object
      const still = (): boolean => draft === mine && mine.window === target;
      invoke('window_look', { app: target.app, title: target.title })
        .then((p) => { if (still()) mine.full = { url: p.preview, w: p.w, h: p.h }; })
        .catch((why: unknown) => { if (still()) mine.fullWhy = String(why) + ' Its picture, to move the box on, shows here when it is open.'; })
        .finally(() => { if (still() && view === 'edit') { readForm(); renderEdit(); } });
    }
    show('edit');
    // What the form itself makes of the saved watch is not a change: the limit is kept as a
    // 32-bit number (2.3% comes back as 2.299999952316284) and the form reads tenths.
    readForm();
    savedDraft = core(draft);
  }
  if (b.dataset.do === 'history') void openHistory(must(id, 'watch id'), b.dataset.time ? Number(b.dataset.time) : null);
  if (b.dataset.do === 'drop') { dropRecent = String(id) + '/' + String(b.dataset.time); renderWatches(); $('#watches [data-do="drop-no"]', HTMLElement)?.focus(); }
  if (b.dataset.do === 'drop-no') { dropRecent = null; renderWatches(); }
  if (b.dataset.do === 'drop-yes') {
    dropRecent = null;
    off(b, true);
    // the window is told when it is done and draws the list again
    call('delete_changes', { id: must(id, 'watch id'), times: [Number(b.dataset.time)] }).catch(() => { renderWatches(); });
  }
  if (b.dataset.do === 'toggle') void call('set_enabled', { id: must(id, 'watch id'), enabled: b instanceof HTMLInputElement && b.checked });
  if (b.dataset.do === 'resume') void call('set_paused_all', { paused: false });
  if (b.dataset.do === 'notice') void call('dismiss_notice');
  if (b.dataset.do === 'updated-ok') void call('dismiss_updated');
  if (b.dataset.do === 'notice-folder') void call('open_settings_folder');
  if (b.dataset.do === 'access') void call('request_screen_access');
  if (b.dataset.do === 'share') void call('share_again');
  if (b.dataset.do === 'update') void installUpdate(b);
});

// ---------- What to watch: a part of the screen, or one window ----------

let wins: null | 'loading' | WindowListed[] = null; // null: not asked for, 'loading', or the open windows
let rowRuns = 0; // counts the window rows pressed: only the last one's picture is taken

function renderPick(): void {
  const el = part('#pick', HTMLElement);
  let list = '';
  if (wins === 'loading') list = '<p class="small muted">Looking for open windows…</p>';
  else if (wins && !wins.length) list = '<p class="small muted">No open windows found. Minimised windows are not listed.</p>';
  else if (wins) {
    list = '<h2>Open windows</h2><div class="list">' + wins.map((w, i) => `<button type="button" class="row win" data-win="${String(i)}">
      <span class="thumb"><img alt=""></span><span class="text"><span class="name" title="${esc(w.title)}">${esc(w.title)}</span><span class="meta">${esc(w.app)} · ${String(w.w)} × ${String(w.h)}</span></span></button>`).join('') + '</div>';
  }
  el.innerHTML = `<div class="head">${back('cancel', 'Back')}<h1>What to watch</h1></div>
    <button type="button" class="choice" data-do="region">${AREA}<b>Part of the screen</b><span>Stays where it is on the screen.</span></button>
    <button type="button" class="choice" data-do="windows" aria-pressed="${String(wins !== null)}">${WINDOW}<b>A window</b><span>Followed when it moves, and seen even when other windows cover it.</span></button>
    ${list}`;
  const shown = wins;
  if (Array.isArray(shown)) $$('.win img', HTMLImageElement, el).forEach((img, i) => { const thumb = shown[i]?.thumb; if (thumb) img.src = thumb; });
  pickButtons(); // drawn again while a pick is awaited: still off
}

part('#pick', HTMLElement).addEventListener('click', (e) => {
  void (async () => {
    const row = near(e, '[data-win]');
    if (row && Array.isArray(wins)) {
      const w = must(wins[Number(row.dataset.win)], 'window');
      const mine = draft;
      const run = ++rowRuns;
      const p = await call('window_preview', { id: w.id });
      // another row was pressed meanwhile, or this page was left
      if (run !== rowRuns || draft !== mine || view !== 'pick' || !draft) return;
      if (!draft.id && /^Watch \d+$/.test(draft.name)) draft.name = w.app.slice(0, 60);
      // the same window picked again keeps the part that was dragged on it
      const was = draft.window;
      const area = was && was.app === w.app && was.title === w.title ? was.area : null;
      const part = (full: number, share: number | undefined): number => (area && share !== undefined ? Math.max(8, Math.round(full * share)) : full);
      Object.assign(draft, { x: 0, y: 0, w: part(p.w, area?.[2]), h: part(p.h, area?.[3]), window: { app: w.app, title: w.title, area }, preview: p.preview, full: { url: p.preview, w: p.w, h: p.h }, fullWhy: undefined });
      show('edit');
      return;
    }
    const b = near(e, '[data-do]');
    if (!b) return;
    if (b.dataset.do === 'cancel') show(draft && draft.w ? 'edit' : 'watches');
    if (b.dataset.do === 'region') void startPick('start_picker', { current: null });
    if (b.dataset.do === 'windows') {
      wins = 'loading';
      renderPick();
      const mine = draft;
      const found = await call('list_windows').catch(() => null);
      if (draft !== mine) return; // the list was for another watch
      wins = found;
      if (view === 'pick') renderPick();
    }
  })();
});

// ---------- Edit watch ----------

function renderEdit(): void {
  const d = must(draft, 'watch');
  const el = part('#edit', HTMLElement);
  const unit = loaded().platform === 'macos' ? 'pt' : 'px';
  const [does, only] = triggerSummary(d);
  el.innerHTML = `<div class="head">${back('cancel', 'Back to watches')}<h1>${d.id ? 'Edit watch' : 'New watch'}</h1></div>
    ${d.window ? `<div class="region"><button type="button" class="thumb" data-do="where" aria-pressed="${String(whereUp)}" title="${whereUp ? 'Hide on screen' : 'Show on screen'}"${d.full ? ' hidden' : ''}><img alt="The watched window" id="preview"></button>
      <span class="small muted clip" title="${esc(d.window.app)} · ${esc(d.window.title)}">${esc(d.window.app)} · ${esc(d.window.title)}</span><button type="button" class="link push" data-do="where" aria-pressed="${String(whereUp)}">${whereUp ? 'Hide on screen' : 'Show on screen'}</button><button type="button" class="link" data-do="pick">Pick again</button></div>
      ${d.full ? `<div class="crop" id="crop"><img alt="The window" id="full" draggable="false"><span class="mark-box" id="crop-box" hidden>${['n', 's', 'w', 'e', 'nw', 'ne', 'sw', 'se'].map((h) => `<i data-h="${h}"></i>`).join('')}</span></div>
      <div class="pick-part"><button type="button" class="btn small" data-do="on-window">Pick on the window</button><button type="button" class="btn small" data-do="larger">Larger picture</button>${d.window.area ? '<button type="button" class="btn small" data-do="whole">Whole window</button>' : ''}</div>
      <p class="small muted hint">${d.window.area ? 'Watching the box.' : 'Watching the whole window.'} A part can be dragged here too.</p>` : (d.fullWhy ? `<p class="small muted hint">${esc(d.fullWhy)}</p>` : '')}`
    : `<div class="region"><button type="button" class="thumb" data-do="where" aria-pressed="${String(whereUp)}" title="${whereUp ? 'Hide on screen' : 'Show on screen'}"><img alt="The watched part of the screen" id="preview"></button>
      <button type="button" class="link push" data-do="where" aria-pressed="${String(whereUp)}">${whereUp ? 'Hide on screen' : 'Show on screen'}</button><button type="button" class="link" data-do="change">Change the area</button></div>
      <div class="four">${([['x', 'Left'], ['y', 'Top'], ['w', 'Width'], ['h', 'Height']] satisfies ['x' | 'y' | 'w' | 'h', string][]).map(([k, label]) => `<div class="field"><label for="f-${k}">${label} (${unit})</label><input id="f-${k}" type="number" step="1"${k === 'w' || k === 'h' ? ' min="8"' : ''} value="${String(d[k])}"></div>`).join('')}</div>
      ${d.moved ? '<p class="small muted hint">The picture is from before these numbers changed. "Show on screen" shows where the area is now.</p>' : ''}`}
    <div class="field"><label for="f-name">Name</label><input id="f-name" type="text" maxlength="60" value="${esc(d.name)}"></div>
    <h2>When it changes</h2>
    <div class="region"><div class="text"><span>${esc(does)}</span>${only ? `<span class="small muted">${esc(only)}</span>` : ''}</div><button type="button" class="btn small" data-do="trigger">Set up</button></div>
    <h2>Checking</h2>
    <div class="two">
      <div class="field"><label for="f-int">Check every</label><select id="f-int">${options(INTERVALS, d.intervalMs)}</select></div>
      <div class="field"><label for="f-quiet">Quiet after an alert</label><select id="f-quiet">${options(QUIET, d.quietS)}</select></div>
    </div>
    <div class="field"><label for="f-thr">Alert when more than <b id="thr">${String(+d.threshold.toFixed(2))}%</b> of it changes</label>
      <input id="f-thr" type="range" min="1" max="200" value="${String(Math.round(d.threshold * 10))}"></div>
    <label class="check"><input id="f-faint" type="checkbox"${d.ignoreFaint ? ' checked' : ''}> Ignore faint differences (blinking cursor, noise)</label>
    <div class="bottom">${deleteAsk ? ask(`Delete this watch? ${GONE}`, 'delete') : leaveAsk ? ask(d.id ? 'Leave without saving the changes to this watch?' : 'Leave without saving this new watch?', 'leave', '', 'Leave', 'Keep editing') : `
      <button type="button" class="btn primary" data-do="save">${d.id ? 'Save' : 'Start watching'}</button>
      <button type="button" class="btn" data-do="cancel">Cancel</button>
      ${d.id ? '<button type="button" class="btn danger" data-do="delete">Delete</button>' : ''}`}
    </div>`;
  const img = part('#preview', HTMLImageElement);
  if (d.preview) img.src = d.preview;
  else { img.dataset.pic = d.id + '/thumb.png'; loadPictures(el, false); }
  if (d.full) { part('#full', HTMLImageElement).src = String(d.full.url); drawCrop(must(d.window, 'window').area); }
  fillRange(part('#f-thr', HTMLInputElement));
  pickButtons(); // drawn again while a pick is awaited: still off
}

// A slider's track is coloured up to where its knob is.
function fillRange(r: HTMLInputElement): void {
  r.style.setProperty('--fill', String(100 * (Number(r.value) - Number(r.min)) / (Number(r.max) - Number(r.min))) + '%');
}

// The box dragged on the window's picture, kept as shares of its width and height.
let cropFrom: CropFrom | null = null;

function drawCrop(area: Share | null): void {
  const box = $('#crop-box', HTMLElement);
  if (!box) return;
  box.hidden = !area;
  if (!area) return;
  ['left', 'top', 'width', 'height'].forEach((side, i) => { box.style.setProperty(side, String(100 * (area[i] ?? NaN)) + '%'); });
}

function cropArea(e: MouseEvent): Share {
  const { r, x, y, kind, from } = must(cropFrom, 'drag');
  const cx = Math.min(Math.max(e.clientX, r.left), r.right);
  const cy = Math.min(Math.max(e.clientY, r.top), r.bottom);
  // (only a new box starts without one that was there)
  if (kind === 'new' || !from) return [(Math.min(x, cx) - r.left) / r.width, (Math.min(y, cy) - r.top) / r.height, Math.abs(cx - x) / r.width, Math.abs(cy - y) / r.height];
  const dx = (e.clientX - x) / r.width;
  const dy = (e.clientY - y) / r.height;
  const within = (v: number, low: number, high: number): number => Math.min(Math.max(v, low), high);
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

part('#edit', HTMLElement).addEventListener('mousedown', (e) => {
  const stage = near(e, '#crop');
  if (!stage || e.button !== 0) return;
  e.preventDefault();
  const area = draft?.window && draft.window.area;
  const kind = area && e.target instanceof HTMLElement && e.target.dataset.h ? e.target.dataset.h : area && e.target instanceof Element && e.target.id === 'crop-box' ? 'move' : 'new';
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

// Where the watch looks, outlined on the real screen until the same button is pressed again
// ("Hide on screen"), the watch's screen is left, or a minute has gone by. Where the app
// cannot draw on the screen (Wayland), a fresh picture of the screen with the area marked.
function whereButtons(): void {
  for (const b of $$('#edit [data-do="where"]', HTMLElement)) {
    b.setAttribute('aria-pressed', String(whereUp));
    const says = whereUp ? 'Hide on screen' : 'Show on screen';
    if (b.classList.contains('thumb')) b.title = says;
    else b.textContent = says;
  }
}
function hideWhere(): void {
  if (!whereUp) return;
  whereUp = false;
  part('#where', HTMLElement).hidden = true;
  call('hide_region').catch(() => {});
  whereButtons();
}
// taken away from the app's side: after its minute, or when the picker opens
void listen('outline', () => { whereUp = false; whereButtons(); });
async function showWhere(): Promise<void> {
  if (whereUp) { hideWhere(); return; }
  const watch = watchOf(must(draft, 'watch'));
  const inside = await call('show_region', { watch }).catch((): 'failed' => 'failed');
  if (inside === 'failed' || view !== 'edit') { if (inside !== 'failed') call('hide_region').catch(() => {}); return; }
  whereUp = true;
  whereButtons();
  if (!inside) return;
  const [x, y, w, h] = inside.box.map((v) => String(100 * v) + '%');
  const el = part('#where', HTMLElement);
  el.innerHTML = `<div class="crop"><img alt="The screen, with the watched area marked" src="${String(inside.picture)}"><span class="mark-box" style="left:${String(x)};top:${String(y)};width:${String(w)};height:${String(h)}"></span></div><p class="small muted">This desktop does not let an app draw on the screen, so here is the screen as it is now. Click to close.</p>`;
  el.hidden = false;
}
part('#where', HTMLElement).addEventListener('click', hideWhere);

function readForm(): void {
  if (view !== 'edit' || !$('#f-name', HTMLInputElement) || !draft) return;
  draft.name = part('#f-name', HTMLInputElement).value;
  draft.intervalMs = Number(part('#f-int', HTMLSelectElement).value);
  draft.quietS = Number(part('#f-quiet', HTMLSelectElement).value);
  draft.threshold = Number(part('#f-thr', HTMLInputElement).value) / 10;
  draft.ignoreFaint = part('#f-faint', HTMLInputElement).checked;
  if (!draft.window && $('#f-x', HTMLInputElement)) {
    const was = [draft.x, draft.y, draft.w, draft.h].join();
    // kept within what a watch can hold: a number too large is not sent on to be refused
    const n = (id: string, least: number, most: number): number => { const v = Math.round(Number(part(id, HTMLInputElement).value)); return Number.isFinite(v) ? Math.min(Math.max(v, least), most) : least; };
    Object.assign(draft, { x: n('#f-x', -100000, 100000), y: n('#f-y', -100000, 100000), w: n('#f-w', 8, 65535), h: n('#f-h', 8, 65535) });
    if (was !== [draft.x, draft.y, draft.w, draft.h].join()) draft.moved = true;
  }
}

part('#edit', HTMLElement).addEventListener('input', (e) => {
  if (e.target instanceof HTMLInputElement && e.target.id === 'f-thr') { part('#thr', HTMLElement).textContent = String(Number(e.target.value) / 10) + '%'; fillRange(e.target); }
});
// A field's "change" comes when the mouse goes down somewhere else. Drawing the page again
// right then would take away what is being clicked: the click would be lost, and so would
// the focus. So while a button is down the drawing waits for the click to be over, and what
// had the focus (found by its place in the page) has it again afterwards.
let pressed = false;
const waiting = new Set<() => void>();
function redraw(draw: () => void): void {
  waiting.add(draw);
  // from the keyboard too: Tab moves the focus right after "change", and the field it
  // moves to must still be there, so the drawing comes after it
  if (!pressed) setTimeout(drawWaiting, 0);
}
function drawWaiting(): void {
  for (const draw of waiting) {
    const page = part('#' + (draw === renderEdit ? 'edit' : 'trigger'), HTMLElement);
    if (page.hidden) continue;
    const had = document.activeElement;
    const path: number[] = [];
    for (let el = had; el && el !== page && page.contains(el); el = el.parentElement) path.unshift([...must(el.parentElement, 'parent').children].indexOf(el));
    const marks: [number | null, number | null] | null = had instanceof HTMLInputElement || had instanceof HTMLTextAreaElement ? [had.selectionStart, had.selectionEnd] : null;
    draw();
    if (!path.length) continue;
    const now = path.reduce<Element | undefined>((el, i) => el && el.children[i], page);
    if (now instanceof HTMLElement && had && now.tagName === had.tagName) {
      now.focus();
      try { if (marks && marks[0] !== null && isText(now)) now.setSelectionRange(marks[0], marks[1]); } catch { /* a number field has no selection */ }
    }
  }
  waiting.clear();
}
document.addEventListener('mousedown', () => { pressed = true; }, true);
document.addEventListener('mouseup', () => { pressed = false; setTimeout(drawWaiting, 0); }, true);
window.addEventListener('blur', () => { pressed = false; drawWaiting(); });

part('#edit', HTMLElement).addEventListener('change', (e) => {
  if (e.target instanceof Element && ['f-x', 'f-y', 'f-w', 'f-h'].includes(e.target.id)) { readForm(); redraw(renderEdit); }
});

let deleteAsk = false; // the question before a watch is deleted is on the page
let leaveAsk = false; // the question before Esc or a tab throws away what was changed is on the page
let leaveTo: View = 'watches'; // where "Leave" goes: the page of the tab that was pressed
// What had the focus on the watch's page last, by where it is found again after the page is
// drawn: "Keep editing" gives the focus back to it, so that the next key goes where the
// last one went (and Enter does not land on "Save").
let lastOnEdit: string | null = null;
// Where the caret stood in it, when it is a field of text: a field given the focus again
// by the page may come back with all of its text selected (WebKit), and the next key
// would then replace the whole text.
let lastMarks: [number, number] | null = null;
const marksOf = (el: EventTarget | null): [number, number] | null => {
  try { return isText(el) && el.selectionStart !== null && el.selectionEnd !== null ? [el.selectionStart, el.selectionEnd] : null; } catch { return null; /* a number field has no selection */ }
};
part('#edit', HTMLElement).addEventListener('focusin', (e) => {
  const el = e.target;
  if (!(el instanceof HTMLElement) || el.closest('.ask')) return;
  lastOnEdit = el.id ? '#' + el.id : el.dataset.do ? `#edit [data-do="${el.dataset.do}"]` : null;
  lastMarks = null;
});
// the focus goes elsewhere (a tab is pressed): the caret as it was then
part('#edit', HTMLElement).addEventListener('focusout', (e) => { if (e.target instanceof HTMLElement && !e.target.closest('.ask')) lastMarks = marksOf(e.target) ?? lastMarks; });
// The focus back on what had it, a field of text with its caret where it was (at the end
// when that is not known), never with its text selected.
function focusBack(): void {
  const el = (lastOnEdit ? $(lastOnEdit, HTMLElement) : null) ?? part('#edit .head .icon', HTMLElement);
  const marks = lastMarks; // read first: the focus coming in forgets them
  el.focus();
  if (!isText(el)) return;
  const [from, to] = marks ?? [el.value.length, el.value.length];
  try { el.setSelectionRange(Math.min(from, el.value.length), Math.min(to, el.value.length)); } catch { /* a number field has no selection */ }
}
let savedDraft: string | null = null; // the watch as it was when Edit watch opened; null for a new one
// A watch without what belongs to the page only: what is saved.
const watchOf = (d: Draft): Watch => {
  const watch = { ...d };
  delete watch.preview;
  delete watch.full;
  delete watch.fullWhy;
  delete watch.moved;
  return watch;
};
// ... as text to compare.
// The names in one order: the app sends the hours as days, from, to, and the page puts them
// together as from, to, days, which is the same watch.
const inOrder = (_: string, v: unknown): unknown => (typeof v === 'object' && v !== null && !Array.isArray(v) ? Object.fromEntries(Object.entries(v).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))) : v);
const core = (d: Draft): string => JSON.stringify(watchOf(d), inOrder);
const changed = (): boolean => !savedDraft || core(must(draft, 'watch')) !== savedDraft;
part('#edit', HTMLElement).addEventListener('click', (e) => {
  void (async () => {
    const b = near(e, '[data-do]');
    if (!b) return;
    readForm();
    if (!draft) return;
    if (b.dataset.do === 'pick') { wins = null; show('pick'); }
    if (b.dataset.do === 'change') void startPick('start_picker', { current: [draft.x, draft.y, draft.w, draft.h] });
    if (b.dataset.do === 'where') void showWhere();
    if ((b.dataset.do === 'on-window' || b.dataset.do === 'larger') && draft.window) {
      void startPick('start_window_picker', { name: draft.window.app, title: draft.window.title, area: draft.window.area, large: b.dataset.do === 'larger' });
    }
    if (b.dataset.do === 'whole' && draft.window && draft.full) {
      draft.window.area = null;
      draft.w = draft.full.w;
      draft.h = draft.full.h;
      renderEdit();
    }
    if (b.dataset.do === 'trigger') { forgetTests(); revealed = {}; menu = null; startAsk = null; show('trigger'); } // results belong to one visit of the screen
    // Cancel and the arrow back ask like Esc and the tabs do: no way off a changed watch is silent
    if (b.dataset.do === 'cancel') leaveBy('watches');
    if (b.dataset.do === 'leave-yes') { const to = leaveTo; leaveTo = 'watches'; show(to); }
    if (b.dataset.do === 'leave-no') { leaveAsk = false; renderEdit(); focusBack(); }
    if (b.dataset.do === 'save') {
      const watch = watchOf(draft);
      off(b, true);
      try { await call('save_watch', { watch }); } finally { off(b, false); }
      await refresh();
      show('watches');
      say(watch.id ? 'Saved.' : 'Watching.');
    }
    if (b.dataset.do === 'delete' || b.dataset.do === 'delete-no') {
      deleteAsk = b.dataset.do === 'delete';
      renderEdit();
      part(deleteAsk ? '#edit [data-do="delete-no"]' : '#edit [data-do="delete"]', HTMLElement).focus();
    }
    if (b.dataset.do === 'delete-yes') {
      off(b, true);
      await call('delete_watch', { id: draft.id });
      await refresh();
      show('watches');
      say('Watch deleted.');
    }
  })();
});

// ---------- When it changes: conditions and actions ----------

const HOLD: [number, string][] = [[0, 'At once'], [5, 'After it stayed 5 seconds'], [15, 'After it stayed 15 seconds'], [60, 'After it stayed 1 minute'], [300, 'After it stayed 5 minutes']];
const SHARE: [number, string][] = [[10, '10%'], [25, '25%'], [50, 'half'], [75, '75%'], [90, '90%']];
const NEAR: [number, string][] = [[8, 'Exactly this colour'], [24, 'Close to it'], [48, 'Roughly it']];
const DAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
const noTrigger = (): Trigger => ({ holdS: 0, colour: null, hours: null, actions: [] });
const hex = (rgb: number[]): string => '#' + rgb.map((v) => v.toString(16).padStart(2, '0')).join('');
const clock = (m: number): string => String(Math.floor(m / 60)).padStart(2, '0') + ':' + String(m % 60).padStart(2, '0');
// "9", "9:30", "09.30" or "0930" as minutes of the day, in the app's 24-hour way; `was` when it is none of these.
const minutes = <T>(text: string, was: T): number | T => {
  const m = /^(\d{1,2})(?:[:.h ]?(\d{2}))?$/.exec(text.trim());
  return m && Number(m[1]) < 24 && Number(m[2] || 0) < 60 ? Number(m[1]) * 60 + Number(m[2] || 0) : was;
};
// The seven ticks of the days, Monday first, as a watch holds them.
function week(ticks: boolean[]): Hours['days'] {
  const [mo, tu, we, th, fr, sa, su] = ticks;
  if (mo === undefined || tu === undefined || we === undefined || th === undefined || fr === undefined || sa === undefined || su === undefined) throw new Error('The page has no seven days.');
  return [mo, tu, we, th, fr, sa, su];
}
let tested: Partial<Record<number, Said>> = {}; // what each action's Test button said, by its place in the list
let testing: Partial<Record<number, number>> = {}; // the test that is running for each place: its number
let testRuns = 0;
// The results belong to the actions as they stand. One that was removed, replaced or left
// behind takes its result with it, also one that is still on its way.
function forgetTests(i?: number): void {
  if (i === undefined) { tested = {}; testing = {}; } else { Reflect.deleteProperty(tested, i); Reflect.deleteProperty(testing, i); }
}

// What a watch does at a change, and the conditions it has, as two short lines.
function triggerSummary(d: Draft): [string, string] {
  const t = d.trigger;
  const does = [...(d.notify ? ['notification'] : []), ...t.actions.map((a) => (a.kind === 'web' ? 'web request' : 'command'))].join(', ');
  const only = [t.holdS ? 'it stays' : '', t.colour ? 'the colour fits' : '', t.hours ? 'it is within the hours' : ''].filter(Boolean).join(', ');
  return [does ? does.charAt(0).toUpperCase() + does.slice(1) : 'Only recorded in History', only ? 'Only when ' + only : ''];
}

// What the screen offers: the values a text can hold, and what to start from.
let help: ActionHelp = { values: [], files: [], requests: [], commands: [] };
invoke('action_help').then((h) => { help = h; if (view === 'trigger') renderTrigger(); }).catch(() => {});
// The note of what an action was started from, by its place in the list.
let started: Partial<Record<number, string>> = {};
// The actions whose address is shown in clear, by their place in the list.
let revealed: Partial<Record<number, boolean>> = {};
let menu: number | null = null; // the action whose "Start from" list is open
let startAsk: { i: number; n: number } | null = null; // { i, n }: the action about to be replaced by what it would start from
// An example to write over, as the things to start from have them: YOUR_ID, YOUR_TOKEN.
const EXAMPLE = /YOUR_[A-Z0-9_]*/g;
// An action nothing was put into yet: starting it from something loses nothing.
const blank = (a: Action): boolean => (a.kind === 'web'
  ? !a.url && !a.params.length && !a.headers.length && a.body.kind === 'standard' && !a.pictures
  : !a.program && !a.args.length && !a.env.length && !a.folder);
const SECRET_NAME = /authorization|key|token|secret|password|cookie/i;
const BODIES: [string, string][] = [['standard', 'The change as JSON (as before)'], ['none', 'No body'], ['json', 'JSON'], ['form', 'Form'], ['multipart', 'Form with the pictures'], ['text', 'Text']];
const newWeb = (): Web => ({ kind: 'web', url: '', pictures: false, method: 'POST', params: [], headers: [], body: { kind: 'standard' } });
const newCommand = (): Command => ({ kind: 'command', program: '', args: [], folder: '', env: [], limitS: 60 });
// An action from an older version of the app, filled up to today's shape.
const whole = (a: Action): Action => (a.kind === 'web' ? { ...newWeb(), ...a } : { ...newCommand(), ...a });
// The rows a card's "+" and "×" work on: a command's arguments, or a list of names and values.
function argRows(a: Action): string[] {
  if (a.kind !== 'command') throw new Error('Only a command has arguments.');
  return a.args;
}
function pairRows(a: Action, list: string | undefined): Pair[] {
  if (a.kind === 'command' && list === 'env') return a.env;
  if (a.kind === 'web' && (list === 'params' || list === 'headers')) return a[list];
  if (a.kind === 'web' && list === 'fields' && 'fields' in a.body) return a.body.fields;
  throw new Error(`This action has no ${String(list)}.`);
}

// Rows of name and value. `secret`: with the tick that hides the value.
const addLink = (list: string, what: string, full: boolean): string => `<button type="button" class="link add" data-do="row-add" data-list="${list}"${full ? ' disabled' : ''}>+ ${what.charAt(0).toUpperCase() + what.slice(1)}</button>`;
function pairs(list: string, rows: Pair[], what: string, secret: boolean): string {
  const lines = rows.map((r, n) => `<div class="kv${secret ? ' secret' : ''}" data-row="${String(n)}">
      <input type="text" data-n aria-label="Name of the ${what}" placeholder="Name" spellcheck="false" autocomplete="off" value="${esc(r.name)}">
      <input type="${secret && r.secret ? 'password' : 'text'}" data-v data-fill aria-label="Value of the ${what}" placeholder="Value" spellcheck="false" autocomplete="off" value="${esc(r.value)}">
      ${secret ? `<label class="hide" title="Shown as dots here, and never in History or the log"><input type="checkbox" data-s${r.secret ? ' checked' : ''}> Secret</label>` : ''}
      <button type="button" class="link" data-do="row-drop" data-list="${list}" data-n="${String(n)}" aria-label="Remove this ${what}">×</button></div>`).join('');
  return `<div class="rows" data-rows="${list}">${lines}${addLink(list, what, rows.length >= 20)}</div>`;
}

// "Start from…": a button that opens the list under the card's title. A card that holds
// something is asked about before it is replaced.
function startFrom(i: number): string {
  return `<button type="button" class="btn small" data-do="menu" data-i="${String(i)}" aria-expanded="${String(menu === i)}">Start from…</button>`;
}
function startList(list: Preset[], i: number): string {
  if (startAsk && startAsk.i === i) return ask(`Replace what is in this card with "${must(list[startAsk.n], 'preset').name}"?`, 'start', '', 'Replace');
  if (menu !== i) return '';
  return `<div class="menu" role="group" aria-label="Start from">${list.map((p, n) => `<button type="button" data-do="start" data-i="${String(i)}" data-n="${String(n)}">${esc(p.name)}</button>`).join('')}</div>`;
}
function startWith(i: number, n: number): void {
  const t = must(draft, 'watch').trigger;
  const from = (must(t.actions[i], 'action').kind === 'web' ? help.requests : help.commands)[n];
  menu = null;
  startAsk = null;
  if (!from) return;
  t.actions[i] = structuredClone(from.action);
  started[i] = from.note;
  forgetTests(i);
  Reflect.deleteProperty(revealed, i);
  renderTrigger();
  // the address of what one starts from is an example to write over
  const box = $(`[data-action="${String(i)}"] [data-f="url"], [data-action="${String(i)}"] [data-f="program"]`, HTMLInputElement);
  if (box) { box.focus(); box.select(); }
}

// Marks what still holds an example (YOUR_ID), and shows an address in clear while it is
// empty or an untouched example: there is nothing to hide yet, and it has to be read to be replaced.
function markExamples(): void {
  for (const card of $$('#trigger [data-action]', HTMLElement)) {
    const i = Number(card.dataset.action);
    const left = new Set<string>();
    for (const box of $$('[data-f="url"], textarea, [data-v]', Element, card).filter(isText)) {
      const found = box.value.match(EXAMPLE);
      if (found) { box.setAttribute('aria-invalid', 'true'); found.forEach((f) => left.add(f)); } else box.removeAttribute('aria-invalid');
    }
    const url = $('[data-f="url"]', HTMLInputElement, card);
    if (url) {
      // in clear only while it is empty or still exactly what a card starts from: once it
      // is edited it may hold a real token, whatever of the example is left in it
      const nothingToHide = !url.value || help.requests.some((r) => r.action.kind === 'web' && r.action.url === url.value);
      if (nothingToHide) url.type = 'text';
      else if (!revealed[i] && document.activeElement !== url) url.type = 'password';
      const reveal = part('[data-do="reveal"]', HTMLElement, card);
      reveal.hidden = nothingToHide;
      reveal.textContent = url.type === 'text' ? 'Hide' : 'Show';
    }
    const note = $('[data-example]', HTMLElement, card);
    if (note) note.textContent = left.size ? `Still an example: put your own in place of ${[...left].join(' and ')}.` : '';
  }
}

function insertValue(names: string[]): string {
  return `<div class="field"><span>Insert a value from the change</span><select data-do-change="insert" aria-label="Insert a value from the change"><option value="">Choose a value…</option>${names.map((n) => `<option value="${n}">${VALUE_SAYS[n] || n}</option>`).join('')}</select><span class="muted">It goes in at the cursor, in the field you typed in last.</span></div>`;
}
const more = (key: string, title: string, text: string): string => `<details class="more" data-k="${key}"><summary>${title}</summary><p>${text}</p></details>`;
const VALUE_SAYS: Partial<Record<string, string>> = {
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
  folder: 'The folder of this watch\'s pictures',
};

function foot(i: number, sent: string, got: string): string {
  const said = tested[i];
  const pane = (title: string, text: string | undefined): string => (text ? `<div class="field"><span>${title}</span><pre class="shown">${esc(text)}</pre></div>` : '');
  return `<div class="line"><button type="button" class="btn small" data-do="test" data-i="${String(i)}">Test</button><button type="button" class="link danger push" data-do="remove" data-i="${String(i)}">Remove</button></div>
    <p class="result${said ? (said.ok ? ' ok' : ' bad') : ''}" data-result="${String(i)}">${said ? esc(said.result) : ''}</p>
    <div data-shown="${String(i)}">${said ? pane(sent, said.sent) + pane(got, said.got) : ''}</div>`;
}

function requestCard(a: Web, i: number): string {
  const b = a.body;
  const bare = a.method === 'GET' || a.method === 'DELETE';
  let body = '';
  if (b.kind === 'standard') body = `<label class="check"><input type="checkbox" data-f="pictures"${a.pictures ? ' checked' : ''}> Send the before and after pictures along</label>`;
  if (b.kind === 'json') body = `<textarea data-f="text" data-fill rows="6" spellcheck="false" aria-label="The JSON body">${esc(b.text)}</textarea>`;
  if (b.kind === 'form') body = pairs('fields', b.fields, 'field', false);
  if (b.kind === 'multipart') body = `${pairs('fields', b.fields, 'field', false)}
      <div class="kv two"><div class="field"><label>Before picture is sent as</label><input type="text" data-f="before" spellcheck="false" placeholder="Empty: not sent" value="${esc(b.before)}"></div>
      <div class="field"><label>After picture is sent as</label><input type="text" data-f="after" spellcheck="false" placeholder="Empty: not sent" value="${esc(b.after)}"></div></div>
      <p class="small muted hint">The field name the service expects for each picture. Discord takes files[0] and files[1].</p>`;
  if (b.kind === 'text') body = `<div class="field"><label>Content type</label><input type="text" data-f="contentType" spellcheck="false" placeholder="text/plain; charset=utf-8" value="${esc(b.contentType)}"></div><textarea data-f="text" data-fill rows="4" spellcheck="false" aria-label="The text">${esc(b.text)}</textarea>`;
  // parameters and headers take room only once there are some
  const lists: [string, string, string, Pair[]][] = [['params', 'parameter', 'Parameters', a.params], ['headers', 'header', 'Headers', a.headers]];
  const filled = lists.filter((l) => l[3].length).map(([list, what, title, rows]) => `<div class="field"><span>${title}</span>${pairs(list, rows, what, true)}</div>`).join('');
  const adds = lists.filter((l) => !l[3].length).map(([list, what]) => addLink(list, what, false)).join('');
  return `<div class="card" data-action="${String(i)}"><div class="line"><span class="title clip">Send a web request</span><span class="push"></span>${startFrom(i)}</div>
    ${startList(help.requests, i)}
    ${started[i] ? `<p class="banner">${esc(started[i])}</p>` : ''}
    <div class="field"><label>Method and address</label>
      <div class="line"><select data-f="method" class="narrow" aria-label="Method">${options(['GET', 'POST', 'PUT', 'PATCH', 'DELETE'].map((m): [string, string] => [m, m]), a.method)}</select>
      <input type="${revealed[i] ? 'text' : 'password'}" data-f="url" data-fill aria-label="Address" placeholder="https://…" autocomplete="off" spellcheck="false" value="${esc(a.url)}"><button type="button" class="link" data-do="reveal" data-i="${String(i)}">Show</button></div>
      <p class="result bad" data-example></p></div>
    ${filled}${adds ? `<div class="line">${adds}</div>` : ''}
    <div class="field"><label>Body</label><select data-f="body">${options(bare ? BODIES.slice(1, 2) : BODIES, b.kind)}</select>${body}</div>
    ${insertValue(help.values)}
    <p class="warn" data-warn="${String(i)}" role="status" hidden></p>
    <p class="small muted hint">The address and anything ticked Secret never show in History or on the phone page.</p>
    ${more(String(i) + '-how', 'How values are inserted', 'A value from the change is written safely for the place it lands in: escaped inside JSON, encoded in the address, kept to one line in a header. If the server answers that the page has moved to another address, the request does not go there: put the final address in.')}
    ${foot(i, 'What was sent', 'What came back')}</div>`;
}

function commandCard(a: Command, i: number): string {
  const args = a.args.map((arg, n) => `<div class="kv one" data-row="${String(n)}"><input type="text" data-v data-fill aria-label="Argument ${String(n + 1)}" spellcheck="false" autocomplete="off" value="${esc(arg)}">
      <button type="button" class="link" data-do="row-drop" data-list="args" data-n="${String(n)}" aria-label="Remove this argument">×</button></div>`).join('');
  return `<div class="card" data-action="${String(i)}"><div class="line"><span class="title clip">Run a command</span><span class="push"></span>${startFrom(i)}</div>
    ${startList(help.commands, i)}
    <p class="warn">This command runs with your rights on this computer, every time this watch reports a change.</p>
    ${started[i] ? `<p class="banner">${esc(started[i])}</p>` : ''}
    <div class="field"><label>Command</label><div class="line"><input type="text" data-f="program" spellcheck="false" placeholder="${loaded().platform === 'windows' ? 'C:\\Tools\\notify.exe' : '/usr/local/bin/notify'}" value="${esc(a.program)}"><button type="button" class="btn small" data-do="browse" data-i="${String(i)}">Browse…</button></div></div>
    <div class="field"><span>Arguments, one in each row</span><div class="rows" data-rows="args">${args}${addLink('args', 'argument', a.args.length >= 20)}</div></div>
    <div class="field"><label>Folder to run it in (optional)</label><div class="line"><input type="text" data-f="folder" data-fill spellcheck="false" value="${esc(a.folder)}"><button type="button" class="btn small" data-do="browse-folder" data-i="${String(i)}">Browse…</button></div></div>
    ${a.env.length ? `<div class="field"><span>Environment</span>${pairs('env', a.env, 'environment value', false)}</div>` : `<div class="line">${addLink('env', 'environment value', false)}</div>`}
    <div class="field"><label>Stop it after</label><div class="line"><input type="number" data-f="limitS" class="narrow" min="1" max="600" step="1" value="${String(a.limitS || 60)}"><span class="muted">seconds</span></div></div>
    ${insertValue([...help.values, ...help.files])}
    <p class="small muted hint">Each row is one argument, passed on exactly as written.</p>
    ${more(String(i) + '-how', 'More about commands and values', 'No shell reads any of this, so a value from the change stays inside its row and never adds arguments. The command itself takes no values. A command known to read its arguments again as commands (a .bat file, cmd, a shell with -c and the like) is refused when an argument holds a value; that list cannot know every program. The change is also in the environment as REGION_WATCH_NAME, _ID, _TIME, _PERCENT, _BEFORE, _AFTER, _FOLDER and _TEST.')}
    ${foot(i, 'What ran', 'What it printed')}</div>`;
}

function renderTrigger(): void {
  const d = must(draft, 'watch');
  const t = d.trigger;
  const c = t.colour;
  const h = t.hours;
  const cards = t.actions.map((a, i) => (a.kind === 'web' ? requestCard(a, i) : commandCard(a, i))).join('');
  const open = $$('#trigger details[open]', HTMLDetailsElement).map((d) => d.dataset.k);
  part('#trigger', HTMLElement).innerHTML = `<div class="head">${back('back', 'Back to the watch')}<h1>When it changes</h1></div>
    <h2>It counts</h2>
    <div class="field"><label for="t-hold">When</label><select id="t-hold">${options(HOLD, t.holdS)}</select></div>
    <div class="field"><label for="t-colour">Colour</label>
      <div class="line"><select id="t-colour">${options([['', 'Any change'], ['to', 'Only when it turns to'], ['away', 'Only when it turns away from']], c ? (c.away ? 'away' : 'to') : '')}</select>
        <input type="color" id="t-rgb" aria-label="The colour" value="${hex(c ? c.rgb : [220, 20, 60])}"${c ? '' : ' hidden'}></div>
      <div class="line"${c ? '' : ' hidden'}><select id="t-near" aria-label="How close to the colour">${options(NEAR, c ? c.tolerance : 24)}</select>
        <select id="t-share" aria-label="How much of the area">${options(SHARE.map(([v, l]): [number, string] => [v, 'covering ' + l]), c ? c.share : 50)}</select></div>
      <p class="hint small muted"${c ? '' : ' hidden'}>Take the colour from the screen itself, with the eyedropper of the colour chooser: a colour picked by eye is easily too far off.</p></div>
    <div class="field"><label class="check"><input type="checkbox" id="t-hours"${h ? ' checked' : ''}> Only at certain hours</label>
      <div class="line"${h ? '' : ' hidden'}><input type="text" class="hour" id="t-from" inputmode="numeric" maxlength="5" placeholder="09:00" autocomplete="off" aria-label="From, as hours and minutes on the 24-hour clock" value="${clock(h ? h.from : 540)}"><span class="muted">to</span><input type="text" class="hour" id="t-to" inputmode="numeric" maxlength="5" placeholder="17:00" autocomplete="off" aria-label="To, as hours and minutes on the 24-hour clock" value="${clock(h ? h.to : 1020)}"><span class="small muted">24-hour clock</span></div>
      <div class="days"${h ? '' : ' hidden'}>${DAYS.map((d, i) => `<label>${d}<input type="checkbox" data-day="${String(i)}"${!h || h.days[i] ? ' checked' : ''}></label>`).join('')}</div></div>
    <h2>Then</h2>
    <label class="check"><input type="checkbox" id="t-notify"${d.notify ? ' checked' : ''}> Show a notification</label>
    ${cards}
    <div class="line"><button type="button" class="btn small" data-do="add-web"${t.actions.length >= 5 ? ' disabled' : ''}>+ Web request</button><button type="button" class="btn small" data-do="add-command"${t.actions.length >= 5 ? ' disabled' : ''}>+ Command</button></div>
    <p class="small muted hint">Web requests and commands run at most once every 5 seconds and 30 times an hour. Every change is still recorded, and History shows what each one did. Nothing here is saved before Save on the watch's page.</p>
    <div class="bottom"><button type="button" class="btn primary" data-do="back">Back to the watch</button></div>`;
  for (const d of $$('#trigger details', HTMLDetailsElement)) d.open = open.includes(d.dataset.k);
  markExamples();
  warnActions(0);
}

// Asks the app what to warn about under each action as it stands now, and shows it there.
let warnTimer: number | undefined;
function warnActions(after = 300): void {
  clearTimeout(warnTimer);
  warnTimer = setTimeout(async () => {
    if (view !== 'trigger') return;
    readTrigger();
    const watch = watchOf(must(draft, 'watch'));
    const said = await invoke('action_warnings', { watch }).catch(() => []);
    for (const p of $$('#trigger [data-warn]', HTMLElement)) {
      const text = said[Number(p.dataset.warn)] || '';
      if (p.textContent !== text) p.textContent = text;
      p.hidden = !text;
    }
  }, after);
}
part('#trigger', HTMLElement).addEventListener('input', () => { warnActions(); });

function readTrigger(): void {
  if (view !== 'trigger' || !$('#t-hold', HTMLSelectElement) || !draft) return;
  const t = draft.trigger;
  t.holdS = Number(part('#t-hold', HTMLSelectElement).value);
  const how = part('#t-colour', HTMLSelectElement).value;
  const rgb = part('#t-rgb', HTMLInputElement).value;
  const byte = (i: number): number => parseInt(rgb.slice(i, i + 2), 16);
  t.colour = how ? { away: how === 'away', rgb: [byte(1), byte(3), byte(5)], tolerance: Number(part('#t-near', HTMLSelectElement).value), share: Number(part('#t-share', HTMLSelectElement).value) } : null;
  t.hours = part('#t-hours', HTMLInputElement).checked ? { from: minutes(part('#t-from', HTMLInputElement).value, t.hours ? t.hours.from : 540), to: minutes(part('#t-to', HTMLInputElement).value, t.hours ? t.hours.to : 1020), days: week($$('#trigger [data-day]', HTMLInputElement).map((b) => b.checked)) } : null;
  draft.notify = part('#t-notify', HTMLInputElement).checked;
  for (const card of $$('#trigger [data-action]', HTMLElement)) {
    const a = must(t.actions[Number(card.dataset.action)], 'action');
    const f = <T extends Element>(name: string, kind: new () => T): T => part(`[data-f="${name}"]`, kind, card);
    const rows = (list: string): Pair[] => $$(`[data-rows="${list}"] [data-row]`, HTMLElement, card).map((r) => ({ name: part('[data-n]', HTMLInputElement, r).value, value: part('[data-v]', HTMLInputElement, r).value, secret: !!$('[data-s]', HTMLInputElement, r)?.checked }));
    if (a.kind === 'web') {
      a.url = f('url', HTMLInputElement).value.trim();
      a.method = f('method', HTMLSelectElement).value;
      a.params = rows('params');
      a.headers = rows('headers');
      const b = a.body;
      if (b.kind === 'standard') a.pictures = f('pictures', HTMLInputElement).checked;
      if (b.kind === 'json' || b.kind === 'text') b.text = f('text', HTMLTextAreaElement).value;
      if (b.kind === 'text') b.contentType = f('contentType', HTMLInputElement).value;
      if (b.kind === 'form' || b.kind === 'multipart') b.fields = rows('fields');
      if (b.kind === 'multipart') { b.before = f('before', HTMLInputElement).value; b.after = f('after', HTMLInputElement).value; }
    } else {
      a.program = f('program', HTMLInputElement).value.trim();
      a.args = $$('[data-rows="args"] [data-v]', HTMLInputElement, card).map((box) => box.value);
      a.folder = f('folder', HTMLInputElement).value;
      a.env = rows('env');
      a.limitS = Math.min(600, Math.max(1, Math.round(Number(f('limitS', HTMLInputElement).value) || 60)));
    }
  }
}

// The body of a request when its kind is chosen, keeping what was typed where it fits.
function bodyOf(kind: string, was: Web['body']): Web['body'] {
  const text = ('text' in was && was.text) || '';
  const fields = 'fields' in was ? was.fields : [];
  if (kind === 'json') return { kind, text: was.kind === 'json' ? text : '{\n  "text": "{{watch.name}} changed"\n}' };
  if (kind === 'form') return { kind, fields };
  if (kind === 'multipart') return { kind, fields, before: 'before' in was ? was.before : 'before', after: 'after' in was ? was.after : 'after' };
  if (kind === 'text') return { kind, text: was.kind === 'text' ? text : '{{watch.name}} changed', contentType: ('contentType' in was && was.contentType) || 'text/plain; charset=utf-8' };
  return { kind: kind === 'none' ? kind : 'standard' };
}

// The text box a value goes into: the one last typed in, in the same card.
let lastBox: HTMLInputElement | HTMLTextAreaElement | null = null;
part('#trigger', HTMLElement).addEventListener('focusin', (e) => { if (isText(e.target) && e.target.matches('[data-fill]')) lastBox = e.target; });
part('#trigger', HTMLElement).addEventListener('input', markExamples);
part('#trigger', HTMLElement).addEventListener('focusout', (e) => { if (e.target instanceof Element && e.target.matches('[data-f="url"]')) setTimeout(markExamples, 0); });

part('#trigger', HTMLElement).addEventListener('change', (e) => {
  warnActions();
  if (!(e.target instanceof HTMLInputElement || e.target instanceof HTMLSelectElement || e.target instanceof HTMLTextAreaElement)) return;
  if (['t-colour', 't-hours'].includes(e.target.id)) { readTrigger(); redraw(renderTrigger); }
  // an hour is written back the one way the app writes times; what is no time goes back to what it was
  if (['t-from', 't-to'].includes(e.target.id)) {
    if (minutes(e.target.value, null) === null) fail('An hour is written like 07:30 or 19:45, from 00:00 to 23:59.');
    readTrigger(); e.target.value = clock(must(draft?.trigger.hours, 'hours')[e.target.id === 't-from' ? 'from' : 'to']);
  }
  const card = near(e, '[data-action]');
  if (!card) return;
  const i = Number(card.dataset.action);
  const t = must(draft, 'watch').trigger;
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
  readTrigger();
  const a = t.actions[i];
  if (e.target.dataset.f === 'body' && a?.kind === 'web') { a.body = bodyOf(e.target.value, a.body); redraw(renderTrigger); }
  if (e.target.dataset.f === 'method' && a?.kind === 'web' && ['GET', 'DELETE'].includes(a.method) && a.body.kind !== 'none') { a.body = { kind: 'none' }; redraw(renderTrigger); }
  if (e.target.dataset.f === 'method' && a?.kind === 'web' && !['GET', 'DELETE'].includes(a.method)) redraw(renderTrigger);
  if (e.target.matches('[data-s]')) redraw(renderTrigger);
  // a header or parameter named like a secret is one, until its tick is taken off
  const named = e.target.matches('[data-rows="headers"] [data-n], [data-rows="params"] [data-n]') && near(e, '[data-rows]')?.dataset.rows;
  if ((named === 'headers' || named === 'params') && a?.kind === 'web' && SECRET_NAME.test(e.target.value)) {
    const row = a[named][Number(near(e, '[data-row]')?.dataset.row)];
    if (row && !row.secret) {
      row.secret = true;
      // ticked on the page too, so a click that reads the page before it is drawn again keeps it
      const tick = near(e, '[data-row]')?.querySelector('[data-s]');
      if (tick instanceof HTMLInputElement) tick.checked = true;
      redraw(renderTrigger);
    }
  }
});
part('#trigger', HTMLElement).addEventListener('click', (e) => {
  void (async () => {
    const b = near(e, '[data-do]');
    if (!b) return;
    readTrigger();
    const i = Number(b.dataset.i);
    const t = must(draft, 'watch').trigger;
    if (b.dataset.do === 'back') { forgetTests(); show('edit'); }
    if (b.dataset.do === 'menu') {
      menu = menu === i ? null : i;
      startAsk = null;
      renderTrigger();
      $(menu === i ? `[data-action="${String(i)}"] .menu button` : `[data-action="${String(i)}"] [data-do="menu"]`, HTMLElement)?.focus();
    }
    if (b.dataset.do === 'start') {
      const n = Number(b.dataset.n);
      if (blank(must(t.actions[i], 'action'))) startWith(i, n);
      else { startAsk = { i, n }; menu = null; renderTrigger(); part('#trigger [data-do="start-no"]', HTMLElement).focus(); }
    }
    if (b.dataset.do === 'start-yes' && startAsk) startWith(startAsk.i, startAsk.n);
    if (b.dataset.do === 'start-no' && startAsk) { const at = startAsk.i; startAsk = null; renderTrigger(); $(`[data-action="${String(at)}"] [data-do="menu"]`, HTMLElement)?.focus(); }
    if (b.dataset.do === 'add-web') { t.actions.push(newWeb()); renderTrigger(); }
    if (b.dataset.do === 'add-command') { t.actions.push(newCommand()); renderTrigger(); }
    if (b.dataset.do === 'remove') { t.actions.splice(i, 1); forgetTests(); started = {}; revealed = {}; menu = null; startAsk = null; renderTrigger(); part('#trigger [data-do="add-web"]', HTMLElement).focus(); }
    if (b.dataset.do === 'row-add' || b.dataset.do === 'row-drop') {
      const card = must(up(b, '[data-action]'), 'card');
      const a = must(t.actions[Number(card.dataset.action)], 'action');
      const list = b.dataset.list;
      if (b.dataset.do === 'row-drop' && list === 'args') argRows(a).splice(Number(b.dataset.n), 1);
      else if (b.dataset.do === 'row-drop') pairRows(a, list).splice(Number(b.dataset.n), 1);
      else if (list === 'args') argRows(a).push('');
      else pairRows(a, list).push({ name: '', value: '', secret: false });
      renderTrigger();
      if (b.dataset.do === 'row-drop') $(`[data-action="${String(card.dataset.action)}"] [data-do="row-add"][data-list="${String(list)}"]`, HTMLElement)?.focus(); // the row took the focus with it
      if (b.dataset.do === 'row-add') $(`[data-action="${String(card.dataset.action)}"] [data-rows="${String(list)}"] [data-row]:last-of-type input`, HTMLElement)?.focus();
    }
    if (b.dataset.do === 'browse' || b.dataset.do === 'browse-folder') {
      const folder = b.dataset.do === 'browse-folder';
      const picked = await invoke('choose_path', { folder }).catch(() => null);
      if (picked && view === 'trigger') { readTrigger(); const a = t.actions[i]; if (a?.kind === 'command') a[folder ? 'folder' : 'program'] = picked; renderTrigger(); }
    }
    if (b.dataset.do === 'reveal') {
      const box = part('[data-f="url"]', HTMLInputElement, must(b.closest('.card'), 'card'));
      revealed[i] = box.type !== 'text';
      box.type = revealed[i] ? 'text' : 'password';
      b.textContent = revealed[i] ? 'Hide' : 'Show';
    }
    if (b.dataset.do === 'test') {
      const line = part(`[data-result="${String(i)}"]`, HTMLElement);
      // nothing is sent to an address that is still the example
      const act = must(t.actions[i], 'action');
      if (act.kind === 'web' && act.url.match(EXAMPLE)) {
        tested[i] = { ok: false, result: 'Not sent: the address is still the example. Put your own address in first.' };
        renderTrigger();
        return;
      }
      off(b, true);
      line.className = 'result';
      line.textContent = 'Running…';
      const watch = watchOf(must(draft, 'watch'));
      const mine = (testing[i] = ++testRuns);
      const said = await invoke('test_action', { watch, index: i }).catch((err: unknown) => ({ ok: false, result: String(err) }));
      // the action was removed, replaced or left meanwhile: this is not its result any more
      if (testing[i] !== mine) return;
      Reflect.deleteProperty(testing, i);
      tested[i] = said;
      if (view === 'trigger') { readTrigger(); renderTrigger(); }
    }
  })();
});

// A picker's answer: a part of the screen, a part of the watched window, or neither when
// it was given up. It counts only for the pick that is awaited and the watch it was for,
// while that watch is still open; what was typed meanwhile is read before the page is drawn.
void listen('picked', ({ payload }) => {
  const pick = picking;
  if (!pick || payload.pick !== pick.no) return;
  picking = null;
  pickButtons();
  if (pick.draft !== draft || !inDraft() || !draft) return;
  if (view === 'trigger') readTrigger(); else readForm();
  if (payload.area) { // a part of the watched window, as shares of it
    if (!draft.window) return;
    draft.window.area = payload.area;
    if (draft.full) {
      draft.w = Math.max(8, Math.round(draft.full.w * payload.area[2]));
      draft.h = Math.max(8, Math.round(draft.full.h * payload.area[3]));
    }
  } else if (payload.region) {
    const r = payload.region;
    Object.assign(draft, { x: r.x, y: r.y, w: r.w, h: r.h, preview: r.preview, window: null, full: null, fullWhy: undefined, moved: false });
  } else if (view === 'pick') { // given up: back to where the picker was opened from
    show('pick');
    return;
  }
  // "Set up" stays open when it is: the watch has the answer, and the page is not taken away
  if (view === 'trigger') renderTrigger(); else show('edit');
});

// ---------- History ----------

async function openHistory(id: string, selectTime: number | null): Promise<void> {
  show('history');
  await loadHistory(id, selectTime);
}

async function loadHistory(id: string, selectTime: number | null): Promise<void> {
  const events = await call('history', { id });
  const done = await invoke('trigger_log', { id }).catch(() => []);
  const item = loaded().watches.find((i) => i.watch.id === id);
  if (item) item.unseen = false;
  const keep = events.find((e) => e.time === selectTime);
  const same = hist.id === id;
  // what was ticked stays ticked while it is still there; another watch starts fresh
  const picked = same && hist.picked ? new Set(events.map((e) => e.time).filter((t) => hist.picked?.has(t))) : null;
  hist = { ...hist, id, events, done, time: keep ? keep.time : events[0] ? events[0].time : null, picked, ask: same && events.length ? hist.ask : null };
  if (hist.ask === 'picked' && !(picked && picked.size)) hist.ask = null;
  if (hist.ask === 'one' && !events.some((e) => e.time === hist.askTime)) hist.ask = null;
  if (view === 'history') renderHistory();
}

function renderHistory(): void {
  const state = loaded();
  const el = part('#history', HTMLElement);
  if (!state.watches.length) {
    el.innerHTML = '<div class="head"><h1>History</h1></div><p class="empty"><b>No changes yet</b>Changes show up here once a watch is running.</p>';
    return;
  }
  if (!hist.id || !state.watches.some((i) => i.watch.id === hist.id)) {
    void loadHistory(must(state.watches[0], 'watch').watch.id, null);
    return;
  }
  const picker = `<div class="head"><h1>History</h1><select class="push" id="h-watch" aria-label="Watch">${options(state.watches.map((i): [string, string] => [i.watch.id, esc(i.watch.name)]), hist.id)}</select></div>`;
  const sel = hist.events.find((e) => e.time === hist.time);
  if (!sel) {
    el.innerHTML = picker + '<p class="empty"><b>No changes yet</b>When this part of the screen changes, the before and after are kept here.</p>';
    return;
  }
  let lastDay = '';
  const rows = hist.events.map((e) => {
    const day = dayLabel(e.time);
    const head = day !== lastDay ? `<h2>${day} · ${String(hist.events.filter((x) => dayLabel(x.time) === day).length)} changes</h2>` : '';
    lastDay = day;
    const ran = hist.done.filter((d) => d.change === e.time);
    const mark = [e.notified ? 'Notified' : e.skipped || (e.quiet ? 'Quiet after an alert' : ''), ran.length ? (ran.every((d) => d.ok) ? `${String(ran.length)} done` : 'Action failed') : ''].filter(Boolean).join(' · ');
    const inside = `<span class="time">${time(e.time)}</span><span class="mark">${esc(mark)}</span><span class="pct">${pct(e.percent)}</span>`;
    if (hist.picked) {
      const on = hist.picked.has(e.time);
      return `${head}<button type="button" class="row pick${on ? ' on' : ''}" data-time="${String(e.time)}" role="checkbox" aria-checked="${String(on)}"><span class="tick" aria-hidden="true"></span>${inside}</button>`;
    }
    if (hist.ask === 'one' && hist.askTime === e.time) return head + ask(`Delete the change at ${time(e.time)} and its pictures? ${GONE}`, 'delete');
    return `${head}<div class="pair"><button type="button" class="row${e.time === sel.time ? ' on' : ''}" data-time="${String(e.time)}"${e.time === sel.time ? ' aria-current="true"' : ''}>${inside}</button>
      <button type="button" class="icon bin" data-do="ask-one" data-time="${String(e.time)}" aria-label="Delete the change at ${time(e.time)}" title="Delete this change">${BIN}</button></div>`;
  }).join('');
  const scroll = $('.scroll', Element, el) ? part('.scroll', Element, el).scrollTop : 0;
  const count = hist.picked ? hist.picked.size : 0;
  const name = (state.watches.find((i) => i.watch.id === hist.id) || { watch: { name: '' } }).watch.name;
  const questions: Partial<Record<string, string>> = { picked: `Delete ${count === 1 ? '1 change and its pictures' : String(count) + ' changes and their pictures'}? ${GONE}`, all: `Delete all ${String(hist.events.length)} changes of ${name} and their pictures? ${GONE} The watch itself stays.` };
  const question = questions[String(hist.ask)];
  const tools = hist.picked
    ? `<div class="tools"><span>${String(count)} selected</span><button type="button" class="link push" data-do="pick-all">${count === hist.events.length ? 'None' : 'All'}</button><button type="button" class="link danger" data-do="ask-picked"${count ? '' : ' disabled'}>Delete</button><button type="button" class="link" data-do="pick-stop">Done</button></div>`
    : `<div class="tools"><button type="button" class="link push" data-do="pick-start">Select</button><button type="button" class="link danger" data-do="ask-all">Clear history</button></div>`;
  // what each action did at this change: how it went, what it was, what it said
  const did = hist.done.filter((d) => d.change === sel.time).reverse()
    .map((d) => `<div class="did ${d.ok ? 'ok' : 'bad'}"><i></i><span class="what">${d.ok ? 'Done' : 'Failed'} · ${esc(d.word)} · ${esc(d.label)}</span><span class="said">${esc(d.result)}${d.ms >= 1000 ? ` <span class="nowrap">(${(d.ms / 1000).toFixed(1)} s)</span>` : ''}</span></div>`).join('');
  el.innerHTML = `${picker}
    <div class="shots">
      <div class="shot"><span class="cap">Before</span><div class="stage"><span class="frame"><img alt="Before the change" data-pic="${esc(hist.id)}/${esc(sel.before)}"></span></div></div>
      <div class="shot after"><span class="cap">After</span><div class="stage"><span class="frame"><img alt="After the change" data-pic="${esc(hist.id)}/${esc(sel.after)}"><span class="mark-box" hidden></span></span></div></div>
    </div>
    <div class="buttons">
      <button type="button" class="btn small" data-do="diff" aria-pressed="${String(hist.showDiff)}">Show what changed</button>
      <button type="button" class="btn small" data-do="folder">Open folder</button>
    </div>
    ${did ? `<div class="done">${did}</div>` : ''}
    ${question ? ask(question, 'delete') : tools}
    <div class="scroll">${rows}</div>`;
  part('.scroll', Element, el).scrollTop = scroll;
  const box = part('.mark-box', HTMLElement, el);
  if (hist.showDiff && sel.bbox && sel.w && sel.h) {
    const [x, y, w, h] = sel.bbox;
    box.style.left = String(100 * x / sel.w) + '%';
    box.style.top = String(100 * y / sel.h) + '%';
    box.style.width = String(100 * w / sel.w) + '%';
    box.style.height = String(100 * h / sel.h) + '%';
    box.hidden = false;
  }
  loadPictures(el, true);
}

part('#history', HTMLElement).addEventListener('click', (e) => {
  const row = near(e, '.row');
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
  const b = near(e, '[data-do]');
  if (!b) return;
  const act = b.dataset.do;
  if (act === 'diff') { hist.showDiff = !hist.showDiff; renderHistory(); }
  if (act === 'folder') void call('open_folder', { id: hist.id });
  if (act === 'pick-start') { hist.picked = new Set(); hist.ask = null; renderHistory(); }
  if (act === 'pick-stop') { hist.picked = null; hist.ask = null; renderHistory(); }
  if (act === 'pick-all') { hist.picked = new Set(hist.picked?.size === hist.events.length ? [] : hist.events.map((x) => x.time)); hist.ask = null; renderHistory(); }
  if (act === 'ask-one' || act === 'ask-picked' || act === 'ask-all') { hist.ask = act.slice(4); hist.askTime = Number(b.dataset.time); renderHistory(); $('#history [data-do="delete-no"]', HTMLElement)?.focus(); }
  if (act === 'delete-no') { hist.ask = null; renderHistory(); }
  if (act === 'delete-yes') void deleteAsked(b);
});

/** Deletes what the user just confirmed in History, then shows what is left. */
async function deleteAsked(button: HTMLElement): Promise<void> {
  const { ask } = hist;
  const id = must(hist.id, 'watch id');
  off(button, true);
  // after one change is deleted, the one that was next to it is shown
  const at = hist.events.findIndex((e) => e.time === hist.time);
  const next = ask === 'one' && hist.askTime === hist.time ? (hist.events[at + 1] || hist.events[at - 1])?.time : hist.time;
  try {
    if (ask === 'all') await call('clear_history', { id });
    else await call('delete_changes', { id, times: ask === 'one' ? [must(hist.askTime, 'change')] : [...must(hist.picked, 'selection')] });
    for (const path of [...pictures.keys()]) if (path.startsWith(id + '/')) pictures.delete(path);
    if (ask !== 'one') hist.picked = null;
  } catch { /* said in the toast; show what is really there */ }
  hist.ask = null;
  await loadHistory(id, next == null ? null : next);
}
part('#history', HTMLElement).addEventListener('change', (e) => {
  if (e.target instanceof HTMLSelectElement && e.target.id === 'h-watch') void loadHistory(e.target.value, null);
});

// ---------- Settings ----------

// The "i" beside a setting that has more to say than its one line, and the words it opens
// under the row. Which ones are open is kept here, so a redraw leaves them as they were.
const info = (key: string, about: string): string => `<button type="button" class="info" data-info="${key}" aria-label="About ${about}" aria-expanded="${String(infoOpen.has(key))}" aria-controls="info-${key}">i</button>`;
const infoText = (key: string, html: string): string => `<p class="small tip" id="info-${key}"${infoOpen.has(key) ? '' : ' hidden'}>${html}</p>`;
// The words behind an "i": a bubble under the button, over the page, so nothing moves.
// One at a time; a press on the button again, a press anywhere else, Esc or scrolling closes it.
function setInfo(key: string, open: boolean): void {
  if (open) for (const other of [...infoOpen]) if (other !== key) setInfo(other, false);
  if (open) infoOpen.add(key); else infoOpen.delete(key);
  const b = $(`#settings [data-info="${key}"]`, HTMLElement);
  if (!b) return;
  b.setAttribute('aria-expanded', String(open));
  const text = part(`#info-${key}`, HTMLElement);
  text.hidden = !open || !text.textContent;
  if (text.hidden) return;
  // placed by the button: below it when there is room, else above; never off the window
  const at = b.getBoundingClientRect();
  const wide = Math.min(300, window.innerWidth - 24);
  text.style.width = String(wide) + 'px';
  text.style.left = String(Math.round(Math.min(Math.max(12, at.left + at.width / 2 - wide / 2), window.innerWidth - wide - 12))) + 'px';
  const tall = text.getBoundingClientRect().height;
  text.style.top = String(Math.round(at.bottom + 8 + tall <= window.innerHeight - 8 ? at.bottom + 8 : Math.max(8, at.top - 8 - tall))) + 'px';
}
const closeInfos = (): void => { for (const key of [...infoOpen]) setInfo(key, false); };
// a press that is not on an "i" or in its bubble, and any scrolling, closes the bubble
document.addEventListener('click', (e) => { if (infoOpen.size && !near(e, '[data-info], .tip')) closeInfos(); });
document.addEventListener('scroll', () => { if (infoOpen.size) closeInfos(); }, true);
window.addEventListener('resize', closeInfos);

function renderSettings(): void {
  const state = loaded();
  const s = state.settings;
  // a path the way this system writes it, whatever it was put together from
  const folder = state.platform === 'windows' ? s.folder.replace(/\//g, '\\') : s.folder;
  // what was opened stays open when the page is drawn again
  const open = $$('#settings details[open]', HTMLDetailsElement).map((d) => d.dataset.k);
  part('#settings', HTMLElement).innerHTML = `<div class="head"><h1>Settings</h1></div>
    <h2>General</h2>
    <div class="checks">
      <label class="check"><input type="checkbox" data-key="autostart"${s.autostart ? ' checked' : ''}> Start when I sign in</label>
      <div class="with-info"><label class="check"><input type="checkbox" data-key="keepInTray"${s.keepInTray ? ' checked' : ''}> Keep watching ${!state.tray ? '' : `in the ${state.platform === 'macos' ? 'menu bar' : 'tray'} `}when the window is closed</label>${!state.tray ? info('tray', 'keeping on watching when the window is closed') : ''}</div>
      ${!state.tray ? `<p class="small muted hint under">Closing the window only minimises it here.</p>${infoText('tray', 'This desktop shows no tray icons. To quit Region Watch, untick this and close the window.')}` : ''}
      <label class="check"><input type="checkbox" data-key="notifications"${s.notifications ? ' checked' : ''}> Desktop notifications</label>
    </div>
    <h2>Phone and other devices</h2>
    <div class="checks">
      <div class="with-info"><label class="check"><input type="checkbox" data-key="remote" id="s-remote"${s.remote ? ' checked' : ''} disabled> Show on my other devices over Tailscale</label>${info('remote', 'showing on my other devices')}</div>
      <p class="small muted hint under" id="remote-note">Looking for Tailscale…</p>
      ${infoText('remote', '')}
      <div class="folder under" id="remote-url" hidden><span class="path"><bdi></bdi></span>
        <button type="button" class="btn small" data-do="copy">Copy</button><button type="button" class="btn small" data-do="test">Test</button></div>
      <div class="under" id="pairing" hidden></div>
    </div>
    <h2>Command line and agents</h2>
    <div class="checks">
      <div class="with-info"><label class="check"><input type="checkbox" data-key="cli"${s.cli ? ' checked' : ''}> Let command line tools and agents on this computer use Region Watch</label>${info('cli', 'the command line and agents')}</div>
      <p class="small muted hint under">Programs running as you can make, pause and read watches.</p>
      ${infoText('cli', 'They can read the pictures of changes too. They cannot make Region Watch send or run anything, and cannot edit or delete a watch, an action or a setting.')}
      ${s.cli ? `<details class="more setup under" data-k="agent"><summary>Connect an agent</summary><div class="rows">
        <p>Run a line once in a terminal. The agent then starts the server by itself; Region Watch has to be running.</p>
        ${state.setup.agents.map((a, n) => `<div class="agent"><div class="agent-top"><b>${esc(a.name)}</b><button type="button" class="btn small" data-do="copy-setup" data-n="${String(n)}" aria-label="Copy the line for ${esc(a.name)}">Copy</button></div><code>${esc(a.line)}</code></div>`).join('')}
        <div class="agent"><div class="agent-top"><b>Another agent</b><span>JSON for its settings file</span><button type="button" class="btn small" data-do="copy-setup" data-n="json" aria-label="Copy the JSON for another agent">Copy</button></div></div>
        ${state.setup.note ? `<p>${esc(state.setup.note)}</p>` : ''}
      </div></details>` : ''}
    </div>
    <h2>Pictures</h2>
    <div class="field"><label for="s-keep">Keep changes for</label><select id="s-keep" data-key="keepDays">${options(KEEP, s.keepDays)}</select></div>
    <div class="field"><span>Pictures folder</span>
      <div class="folder"><span class="path" title="${esc(folder)}"><bdi>${esc(folder)}</bdi></span>
        <button type="button" class="btn small" data-do="open">Open</button><button type="button" class="btn small" data-do="change">Change</button></div></div>
    <h2>Updates</h2>
    <label class="check"><input type="checkbox" data-key="updates"${s.updates ? ' checked' : ''}> Look for updates</label>
    ${state.updating ? `<p class="small muted">Updating to version ${esc(state.update || '')}. This is version ${esc(state.version)}.</p>${updateBar()}` : ''}
    <div class="line"${state.updating ? ' hidden' : ''}>${state.update ? '<button type="button" class="btn small" data-do="update">Update now</button>' : '<button type="button" class="btn small" data-do="check">Check for updates</button>'}<span class="small muted" id="update-note">${state.update ? `Version ${esc(state.update)} is available. This is version ${esc(state.version)}.` : `This is version ${esc(state.version)}.`}</span></div>
    <h2>About</h2>
    <div class="line small muted"><span>Pictures stay on this computer. Region Watch is made by Nando Sangenetto.</span><button type="button" class="link push" data-do="site">Project page</button></div>`;
  for (const d of $$('#settings details', HTMLDetailsElement)) d.open = open.includes(d.dataset.k);
  for (const key of [...infoOpen]) setInfo(key, true); // drawn anew: an open bubble goes back to its button
  if (remoteInfo && Date.now() - remoteInfo.at < 10000) showRemote(remoteInfo);
  else invoke('remote_status').then((info) => { remoteInfo = { ...info, at: Date.now() }; if (view === 'settings') showRemote(remoteInfo); }).catch(() => {});
}

// The web page for the owner's other devices. Asking Tailscale takes a moment, so the answer is kept for a while.
let remoteInfo: (RemoteStatus & { at: number }) | null = null;

function showRemote(info: RemoteStatus): void {
  const box = $('#s-remote', HTMLInputElement);
  if (!box) return;
  const ready = info.tailscale === 'ready';
  box.disabled = !ready && !box.checked;
  part('#remote-note', HTMLElement).textContent = !ready ? info.why
    : info.error ? info.error
    : box.checked && info.url ? 'The page is on, for your own devices only.'
    : box.checked ? 'Starting…'
    : 'The page is off.';
  const on = box.checked && !!info.url;
  const shared = ' Each browser has to be paired once, with Pair a device below.';
  // the longer words, behind "More", for the two states that have them
  const rest = !ready || info.error || (box.checked && !info.url) ? ''
    : on ? 'Open this address on a phone or another computer that is signed in to Tailscale as you. Nobody else on the tailnet can open it.' + shared
    : 'Tick this to see the watches and changes in a browser on your own devices, with notifications there. Never on the open internet.' + shared;
  part('#info-remote', HTMLElement).textContent = rest;
  part('#settings [data-info="remote"]', HTMLElement).hidden = !rest;
  setInfo('remote', infoOpen.has('remote'));
  part('#remote-url', HTMLElement).hidden = !on;
  part('#remote-url bdi', HTMLElement).textContent = info.url || '';
  part('#pairing', HTMLElement).hidden = !on;
  if (!on) { pairUp = null; pairChoosing = false; }
  else { drawPairing(); void loadPairing(); }
}

// ---------- pairing a browser with the page ----------

let pairUp: { url: string; qr: string; until: number; wrong: number } | null = null;     // while a code is showing: { url, qr, until }
let devices: Paired[] = [];      // the paired browsers, as the app said last
let pairSaid = '';     // what happened last, under the button
let forgetAsk = false; // the question about forgetting all is showing

let pairAccess: string[] | null = null;  // the watches the device being paired will see, by id; null: all
let pairChoosing = false; // "Pair a device" was pressed: what it will see is chosen first, then the code is made
let accessOpen: string | null = null;  // the paired device whose watches are being chosen

// Which watches a device sees: all of them, or the ticked ones. `key` is the paired
// device's id, or "code" for the device that is being paired.
function accessPicker(key: string, watches: string[] | null): string {
  const all = loaded().watches.map((i) => i.watch);
  const ticks = watches === null ? '' : all.length ? all.map((w) => `<label class="check small"><input type="checkbox" data-access="${esc(key)}" value="${esc(w.id)}"${watches.includes(w.id) ? ' checked' : ''}> ${esc(w.name)}</label>`).join('')
    : '<p class="small muted hint">There is no watch yet.</p>';
  return `<fieldset class="access"><legend class="small muted">This device sees</legend>
    <label class="check small"><input type="radio" name="access-${esc(key)}" data-access="${esc(key)}" value="all"${watches === null ? ' checked' : ''}> All watches, also new ones</label>
    <label class="check small"><input type="radio" name="access-${esc(key)}" data-access="${esc(key)}" value="some"${watches === null ? '' : ' checked'}> Only these</label>
    ${ticks ? `<div class="ticks">${ticks}</div>` : ''}</fieldset>`;
}
// in a few words, for a paired device's line
const accessWords = (watches: string[] | null | undefined): string => (watches === null || watches === undefined ? 'All watches' : watches.length === 0 ? 'No watch' : watches.length === 1 ? '1 watch' : String(watches.length) + ' watches');

function drawPairing(): void {
  const box = $('#pairing', HTMLElement);
  if (!box) return;
  const rows = devices.map((d) => `<li><div class="dev-top"><span class="dev"><b>${esc(d.name)}</b><span class="small muted">Paired ${esc(when(d.paired))} · last seen ${esc(when(d.seen))}</span>
      <button type="button" class="link" data-do="access" data-id="${esc(d.id)}" aria-expanded="${String(accessOpen === d.id)}" aria-label="${esc(d.name)} sees: ${accessWords(d.watches)}. Change">${accessWords(d.watches)}</button></span>
    <button type="button" class="btn small" data-do="forget" data-id="${esc(d.id)}" aria-label="Remove ${esc(d.name)}, paired ${esc(when(d.paired))}">Remove</button></div>
    ${accessOpen === d.id ? accessPicker(d.id, d.watches ?? null) : ''}</li>`).join('');
  box.innerHTML = `<div class="with-info"><div class="pair-top">${pairChoosing && !pairUp ? '<button type="button" class="btn small primary" data-do="pair-code">Show the code</button><button type="button" class="btn small" data-do="pair-stop">Cancel</button>' : `<button type="button" class="btn small" data-do="${pairUp ? 'pair-code' : 'pair'}">${pairUp ? 'New code' : 'Pair a device'}</button>${pairUp ? '<button type="button" class="btn small" data-do="pair-stop">Done</button>' : ''}`}</div>${info('pair', 'pairing a device')}</div>
    ${infoText('pair', 'Each browser is paired once. The code works one time, for 10 minutes. A browser that is not paired sees nothing of your watches, also when it is signed in to Tailscale as you. A device can be given all watches or only some: one it was not given does not exist for it, and that can be changed later in the list below. After pairing, press <b>Turn on notifications</b> at the top of the page. On an iPhone or iPad first add the page to the Home Screen (Share, then Add to Home Screen) and open it from there.')}
    ${pairUp ? `<div class="qr"><img alt="The pairing address as a QR code" width="132" height="132" src="${pairUp.qr}"><p class="small muted hint">Point the device's camera here. The code works once, until ${esc(time(pairUp.until).slice(0, 5))}.${pairUp.wrong ? ` ${pairUp.wrong === 1 ? '1 wrong try' : String(pairUp.wrong) + ' wrong tries'} on this code.` : ''}</p></div>
    <div class="folder"><span class="path"><bdi>${esc(pairUp.url)}</bdi></span><button type="button" class="btn small" data-do="copy-pair">Copy</button></div>
    ${accessPicker('code', pairAccess)}` : pairChoosing ? accessPicker('code', pairAccess) : ''}
    <p class="small muted hint" id="pair-said" role="status"${pairSaid ? '' : ' hidden'}>${esc(pairSaid)}</p>
    <p class="small muted pair-head">Paired devices</p>
    ${rows ? `<ul class="devices">${rows}</ul>` : '<p class="small muted hint">No device is paired yet.</p>'}
    ${!rows ? '' : forgetAsk ? `<div class="pair-top"><span class="small">Forget all devices? Each has to be paired again.</span><button type="button" class="btn small danger" data-do="forget-all-yes">Forget all</button><button type="button" class="btn small" data-do="forget-all-no">Cancel</button></div>`
      : '<button type="button" class="link danger" data-do="forget-all">Forget all devices</button>'}`;
  if (infoOpen.has('pair')) setInfo('pair', true);
}

// Makes a code for the access that is chosen, and shows it. A code that was showing is
// no good from then on. The access shown beside it is the one the app says it applied.
async function makeCode(): Promise<void> {
  const made = await call('pair_start', { watches: pairAccess }).catch(() => null);
  // no new code: the one that was showing is taken back too, it is not shown any more
  if (!made) await invoke('pair_stop').catch(() => {});
  pairUp = made ? { url: made.url, qr: made.qr, until: Date.now() + made.left, wrong: 0 } : null;
  if (made) pairAccess = made.watches;
  pairSaid = made ? '' : 'No code could be made. Is the page on?';
  drawPairing();
}

// Asks the app which browsers are paired and whether the code that is showing was used.
async function loadPairing(): Promise<void> {
  const now = await invoke('pair_state').catch(() => null);
  if (!now || !$('#pairing', HTMLElement)) return;
  const known = devices.map((d) => d.id);
  const fresh = now.devices.find((d) => !known.includes(d.id));
  const before = JSON.stringify([devices, pairUp && pairUp.wrong, !!pairUp]);
  if (pairUp && now.left == null) {
    pairSaid = fresh ? `Paired: ${fresh.name}, for ${accessWords(fresh.watches).toLowerCase()}.` : 'The code is no longer good. Press Pair a device for a new one.';
    pairUp = null;
    pairChoosing = false;
  } else if (pairUp) pairUp.wrong = now.wrong;
  devices = now.devices;
  if (JSON.stringify([devices, pairUp && pairUp.wrong, !!pairUp]) !== before) drawPairing();
}
// while a code is showing, Settings sees within two seconds that a device took it
setInterval(() => { if (pairUp && view === 'settings') void loadPairing(); }, 2000);

// Copies and says on the button whether it worked.
async function copied(b: HTMLElement, text: string): Promise<void> {
  const done = await navigator.clipboard.writeText(text).then(() => true, () => false);
  b.textContent = done ? 'Copied' : 'Could not copy';
  setTimeout(() => { if (b.isConnected) b.textContent = 'Copy'; }, 2000);
}

part('#settings', HTMLElement).addEventListener('change', (e) => {
  void (async () => {
    if (!(e.target instanceof HTMLInputElement || e.target instanceof HTMLSelectElement)) return;
    // which watches a device sees: the one being paired, or a paired one
    const who = e.target.dataset.access;
    if (who) {
      const group = must(e.target.closest('.access'), 'list of watches');
      const ticked = $$('input[type="checkbox"]', HTMLInputElement, group).filter((i) => i.checked).map((i) => i.value);
      const was = who === 'code' ? pairAccess : devices.find((d) => d.id === who)?.watches;
      // "Only these" starts from every watch ticked, so nothing is taken away by choosing it
      const watches = e.target.type === 'radio' ? (e.target.value === 'all' ? null : (was || loaded().watches.map((i) => i.watch.id))) : ticked;
      if (who === 'code') {
        // What a code gives is fixed when it is made. Before there is one this is only a
        // choice; once one is showing, another choice is another code, and the one that
        // was showing is worth nothing.
        pairAccess = watches;
        if (pairUp) await makeCode(); else drawPairing();
      } else {
        // only what the app says it changed is shown: the list is read again either way
        const done = await call('pair_access', { id: who, watches }).catch(() => false);
        pairSaid = done ? '' : 'That device is not paired any more, so nothing was changed.';
        await loadPairing();
        drawPairing();
      }
      $(`#pairing input[data-access="${CSS.escape(who)}"]${e.target.type === 'radio' ? ':checked' : `[value="${CSS.escape(e.target.value)}"]`}`, HTMLElement)?.focus();
      return;
    }
    const key = e.target.dataset.key;
    if (!key) return;
    const settings = { ...loaded().settings, [key]: e.target instanceof HTMLInputElement && e.target.type === 'checkbox' ? e.target.checked : Number(e.target.value) };
    if (key === 'remote' && e.target instanceof HTMLInputElement) { remoteInfo = null; e.target.disabled = true; part('#remote-note', HTMLElement).textContent = e.target.checked ? 'Starting…' : 'Stopping…'; }
    try { await call('save_settings', { settings }); } finally { await refresh(); }
  })();
});
// Esc closes what an "i" opened, wherever the focus is: a click does not move it to the
// button on a Mac, so the page as a whole listens.
document.addEventListener('keydown', (e) => {
  if (e.key !== 'Escape' || !infoOpen.size || view !== 'settings') return;
  for (const key of [...infoOpen]) setInfo(key, false);
  e.preventDefault();
});
part('#settings', HTMLElement).addEventListener('click', (e) => {
  void (async () => {
    const i = near(e, '[data-info]');
    if (i) {
      const key = must(i.dataset.info, 'info');
      setInfo(key, !infoOpen.has(key));
      return;
    }
    const b = near(e, '[data-do]');
    if (!b) return;
    if (b.dataset.do === 'open') void call('open_folder', { id: null });
    if (b.dataset.do === 'site') void call('open_site');
    if (b.dataset.do === 'change') { await call('choose_folder'); await refresh(); }
    if (b.dataset.do === 'copy') {
      await copied(b, part('#remote-url bdi', HTMLElement).textContent);
    }
    // first what the device will see, then the code: no code is out before that is settled
    if (b.dataset.do === 'pair') { pairChoosing = true; pairAccess = null; pairSaid = ''; drawPairing(); $('#pairing [data-do="pair-code"]', HTMLElement)?.focus(); }
    if (b.dataset.do === 'pair-code') { off(b, true); await makeCode(); $('#pairing [data-do="pair-code"]', HTMLElement)?.focus(); }
    if (b.dataset.do === 'pair-stop') { await invoke('pair_stop'); pairUp = null; pairChoosing = false; drawPairing(); $('#pairing [data-do="pair"]', HTMLElement)?.focus(); }
    if (b.dataset.do === 'copy-pair' && pairUp) await copied(b, pairUp.url);
    if (b.dataset.do === 'access') { const id = must(b.dataset.id, 'device id'); accessOpen = accessOpen === id ? null : id; drawPairing(); $(`#pairing [data-do="access"][data-id="${CSS.escape(id)}"]`, HTMLElement)?.focus(); }
    if (b.dataset.do === 'forget') { await call('pair_forget', { id: must(b.dataset.id, 'device id') }); pairSaid = ''; await loadPairing(); }
    if (b.dataset.do === 'forget-all') { forgetAsk = true; drawPairing(); }
    if (b.dataset.do === 'forget-all-no') { forgetAsk = false; drawPairing(); }
    if (b.dataset.do === 'forget-all-yes') { await call('pair_forget', { id: null }); forgetAsk = false; pairUp = null; pairSaid = 'All devices were forgotten.'; await loadPairing(); drawPairing(); }
    if (b.dataset.do === 'copy-setup') {
      const { setup } = loaded();
      await copied(b, b.dataset.n === 'json' ? setup.json : must(setup.agents[Number(b.dataset.n)], 'agent').line);
    }
    if (b.dataset.do === 'update') await installUpdate(b);
    if (b.dataset.do === 'check') {
      off(b, true);
      part('#update-note', HTMLElement).textContent = 'Checking…';
      // a found version redraws this page with the "Update now" button
      const say = await invoke('check_update').then((v) => (v ? null : 'This is the newest version.'), (e: unknown) => String(e));
      if (say && b.isConnected) { off(b, false); part('#update-note', HTMLElement).textContent = say; }
    }
    if (b.dataset.do === 'test') {
      off(b, true);
      const told = await call('remote_test').finally(() => { off(b, false); });
      part('#remote-note', HTMLElement).textContent = told ? `Sent to ${String(told)} ${told === 1 ? 'browser' : 'browsers'}.` : 'No browser has turned on notifications yet. Open the address on the other device first.';
    }
  })();
});

// ---------- keys ----------

// Esc goes back or takes a question away; Enter in a field of Edit watch saves.
window.addEventListener('keydown', (e) => {
  if (e.isComposing || e.ctrlKey || e.altKey || e.metaKey) return;
  const press = (sel: string): void => { const b = $(sel, HTMLElement); if (b && !(b instanceof HTMLButtonElement && b.disabled)) { e.preventDefault(); b.click(); } };
  if (e.key === 'Escape' && !(e.target instanceof Element && e.target.tagName === 'SELECT')) {
    if (!part('#where', HTMLElement).hidden) { hideWhere(); return; }
    const at = view; // one Esc is one step back: the page it leads to does not get it too
    if (at === 'watches') press('#watches [data-do="drop-no"]');
    if (at === 'pick') press('#pick [data-do="cancel"]');
    if (at === 'edit') {
      if (deleteAsk) press('#edit [data-do="delete-no"]');
      else if (leaveAsk) press('#edit [data-do="leave-no"]');
      else {
        // Esc never throws away what was changed without asking
        e.preventDefault();
        leaveBy('watches');
      }
    }
    if (at === 'trigger') {
      // first the list or the question that is open, then the page
      if (menu !== null || startAsk) { e.preventDefault(); const at = startAsk ? startAsk.i : menu; readTrigger(); menu = null; startAsk = null; renderTrigger(); $(`[data-action="${String(at)}"] [data-do="menu"]`, HTMLElement)?.focus(); } else press('#trigger [data-do="back"]');
    }
    if (at === 'history') press(hist.ask ? '#history [data-do="delete-no"]' : '#history [data-do="pick-stop"]');
  }
  if (e.key === 'Enter' && view === 'edit' && e.target instanceof Element && e.target.matches('#edit input[type=text], #edit input[type=number]')) press('#edit [data-do="save"]');
});

// ---------- start ----------

// A tab, Cancel or the arrow back leaves the page. From a watch that was changed, from its
// actions and from "What to watch" opened for it, it first asks what Esc asks: no way off
// may lose the changes without a word. A new watch that has nothing picked yet has nothing
// to lose.
function leaveBy(tab: View): void {
  if (!inDraft() || (view === 'pick' && !(draft && draft.w))) {
    show(tab);
    return;
  }
  if (view === 'trigger') readTrigger(); else readForm();
  if (!changed()) {
    show(tab);
    return;
  }
  if (view === 'trigger') forgetTests();
  if (view !== 'edit') show('edit');
  leaveTo = tab;
  leaveAsk = true;
  // Esc in a field: the field goes with the page that is drawn again, so its caret is read now
  if (document.activeElement instanceof HTMLElement && document.activeElement.closest('#edit')) lastMarks = marksOf(document.activeElement) ?? lastMarks;
  renderEdit();
  const no = part('#edit [data-do="leave-no"]', HTMLElement);
  no.scrollIntoView({ block: 'nearest' });
  no.focus();
}
for (const b of $$('.tabs button', HTMLElement)) b.addEventListener('click', () => { const tab = b.dataset.tab; if (isView(tab)) leaveBy(tab); });
window.addEventListener('contextmenu', (e) => { e.preventDefault(); });
void listen('state', () => { refresh().catch(() => {}); });
void listen('updating', ({ payload }) => { if (state) showUpdating(payload); });
void refresh().then(() => { show('watches'); });
