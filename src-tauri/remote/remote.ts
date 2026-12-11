// The page for the owner's other devices, scoped by watch. The front page lists the
// watches this browser may see. A watch has a page of its own with only its changes, their
// before and after pictures, and Select / All / Delete inside that watch. The page can
// change three things only: this browser's own notifications, which watches notify this
// browser, and delete changes of the watch that is open.
// Every address is relative, so it works wherever Tailscale mounts it.
import type { Event as Change, PageChange, PageDeleted, PageOne, PageState, PageWatch } from './types/api.ts';

/// Of a change, what this page shows.
type Shown = Pick<Change, 'watch' | 'time' | 'before' | 'after' | 'percent'>;
/// A watch's own page as the computer answers it, with the changes read as far as shown.
type One = Omit<PageOne, 'changes'> & { changes: Shown[] };
/// The older changes asked for with "Show older".
type Older = Pick<One, 'changes' | 'more'>;

// ---------- what the computer answers, read and checked ----------

/// What the computer said is not what this page knows: an older or newer app, or not the app.
class Unread extends Error {
  constructor() { super('The computer answered something this page does not understand. Load the page again.'); }
}
type Said = Record<string, unknown>;
const said = (v: unknown): v is Said => typeof v === 'object' && v !== null && !Array.isArray(v);
function held(v: unknown): Said {
  if (!said(v)) throw new Unread();
  return v;
}
function text(o: Said, key: string): string {
  const v = o[key];
  if (typeof v !== 'string') throw new Unread();
  return v;
}
function number(o: Said, key: string): number {
  const v = o[key];
  if (typeof v !== 'number') throw new Unread();
  return v;
}
function yesNo(o: Said, key: string): boolean {
  const v = o[key];
  if (typeof v !== 'boolean') throw new Unread();
  return v;
}
function list<T>(o: Said, key: string, each: (v: unknown) => T): T[] {
  const v: unknown = o[key];
  if (!Array.isArray(v)) throw new Unread();
  return v.map(each);
}
/// A value that may be null (or left out) on the way.
const maybe = <T>(o: Said, key: string, read: (o: Said, key: string) => T): T | null => (o[key] === null || o[key] === undefined ? null : read(o, key));
function readWatch(v: unknown): PageWatch {
  const o = held(v);
  return {
    id: text(o, 'id'), name: text(o, 'name'), window: maybe(o, 'window', text), status: text(o, 'status'), note: maybe(o, 'note', text),
    lastChange: maybe(o, 'lastChange', number), changes: number(o, 'changes'), does: list(o, 'does', String), alerts: yesNo(o, 'alerts'), notify: maybe(o, 'notify', yesNo),
  };
}
function readState(v: unknown): PageState {
  const o = held(v);
  return { watches: list(o, 'watches', readWatch), notifications: yesNo(o, 'notifications'), now: number(o, 'now') };
}
function readShown(v: unknown): Shown {
  const o = held(v);
  return { watch: text(o, 'watch'), time: number(o, 'time'), before: text(o, 'before'), after: text(o, 'after'), percent: number(o, 'percent') };
}
function readOlder(v: unknown): Older {
  const o = held(v);
  return { changes: list(o, 'changes', readShown), more: yesNo(o, 'more') };
}
function readOne(v: unknown): One {
  const o = held(v);
  return { watch: readWatch(o['watch']), notifications: yesNo(o, 'notifications'), now: number(o, 'now'), ...readOlder(o) };
}
/// Of the answer to a delete, the changes that could not be deleted.
function readFailed(v: unknown): PageDeleted['failed'] {
  const each = (c: unknown): PageChange => { const o = held(c); return { watch: text(o, 'watch'), time: number(o, 'time') }; };
  return said(v) && Array.isArray(v['failed']) ? v['failed'].map(each) : [];
}

// ---------- the page ----------

/// A part of the page it is written with: without it the page is not this page.
function part<T extends Element>(sel: string, kind: new () => T): T {
  const found = document.querySelector(sel);
  if (!(found instanceof kind)) throw new Error(`The page has no ${sel}.`);
  return found;
}
const front = part('#front', HTMLElement);
const one = part('#one', HTMLElement);
const watchesList = part('#watches', HTMLElement);
const watchCard = part('#watch', HTMLElement);
const recent = part('#recent', HTMLElement);
const tools = part('#tools', HTMLElement);
const sure = part('#sure', HTMLElement);
const olderButton = part('#older', HTMLButtonElement);
const noteLine = part('#note', HTMLElement);
const pushLine = part('#push-note', HTMLElement);
/// What was clicked, or what it lies in, that matches.
function near(e: Event, sel: string): HTMLElement | null {
  const found = e.target instanceof Element ? e.target.closest(sel) : null;
  return found instanceof HTMLElement ? found : null;
}
const off = (b: HTMLElement, yes: boolean): void => { if (b instanceof HTMLButtonElement) b.disabled = yes; };
const AMP: Partial<Record<string, string>> = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };
const esc = (s: string): string => s.replace(/[&<>"']/g, (c) => AMP[c] ?? c);
const LABEL: Partial<Record<string, string>> = { watching: 'Watching', paused: 'Paused', waiting: 'Waiting', problem: 'Problem' };
const label = (status: string): string => LABEL[status] ?? esc(status);
// a pairing code in the address of a browser that is paired already is not used, and not left there
if (location.hash) history.replaceState(null, '', location.pathname + location.search);
// Which watch's page this is, from the address: "?watch=<id>", and with "&t=<time>" (what
// a tap on a notification opens) that change with its pictures. No watch: the front page.
let at: string | null = null; // the open watch's id
let open: string | null = null; // the change whose pictures are shown, as "watch/time"
let asking: string | null = null; // the change the user is asked about deleting
let picked: Set<string> | null = null; // while changes are being selected: the ones that are ticked
let askPicked = false; // the question about deleting the ticked ones is showing
let older: Shown[] = []; // changes older than the newest page, asked for with "Show older"
let more = false; // older changes are left on the computer
let listed: string[] = []; // the changes in the list, as "watch/time"
let last = '';
function route(): void {
  const asked = new URLSearchParams(location.search);
  at = asked.get('watch');
  const t = asked.get('t');
  open = at && t ? at + '/' + t : null;
  asking = null; picked = null; askPicked = false; older = []; more = false; listed = []; last = '';
  front.hidden = !!at;
  // what the other page showed is not kept under this one
  if (at) watchesList.innerHTML = ''; else { watchCard.innerHTML = ''; recent.innerHTML = ''; tools.innerHTML = ''; sure.innerHTML = ''; olderButton.hidden = true; }
  one.hidden = !at;
}
const GONE = "This can't be undone.";
const BIN = '<svg aria-hidden="true" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3"/></svg>';
const BELL = '<svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 16V11a6 6 0 0 1 12 0v5l2 2H4zM10 21h4"/></svg>';

// When something happened, written the way the app's own window writes it: the time
// today, "Yesterday 23:51", "Dec 8 23:51".
function when(ms: number): string {
  const d = new Date(ms);
  const days = Math.round((new Date().setHours(0, 0, 0, 0) - new Date(ms).setHours(0, 0, 0, 0)) / 86400000);
  const day = days === 0 ? '' : days === 1 ? 'Yesterday ' : d.toLocaleDateString([], { month: 'short', day: 'numeric' }) + ' ';
  return day + d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false });
}
const pct = (p: number): string => (p >= 10 ? p.toFixed(0) : p.toFixed(1)) + '%';
const count = (n: number): string => (n === 1 ? '1 change' : String(n) + ' changes');
const keyOf = (e: Pick<Shown, 'watch' | 'time'>): string => e.watch + '/' + String(e.time);

// Every status pill as wide as the widest status word in the font in use.
function sizePills(): void {
  const probe = document.createElement('span');
  probe.className = 'pill';
  probe.style.cssText = 'position:absolute;visibility:hidden;width:auto;padding:3px 10px';
  document.body.append(probe);
  let widest = 0;
  for (const word of Object.values(LABEL)) { probe.textContent = word ?? ''; widest = Math.max(widest, probe.getBoundingClientRect().width); }
  probe.remove();
  if (widest) document.documentElement.style.setProperty('--pill-w', String(Math.ceil(widest)) + 'px');
}
sizePills();
if ('fonts' in document) void document.fonts.ready.then(sizePills);

// The switch that says whether a watch notifies this browser. Only there while this
// browser has notifications on, and only for a watch that notifies at all.
const bell = (w: PageWatch, words: boolean): string => (w.notify === null || !w.alerts ? '' : `<button type="button" class="bell${words ? ' wide' : ''}" role="switch" aria-checked="${String(w.notify)}" data-notify="${esc(w.id)}" aria-label="Notify this device about ${esc(w.name)}">${BELL}${words ? '<span>Notify this device</span>' : ''}<i aria-hidden="true"></i></button>`);
// under a watch's name: when it last changed, and how many changes it has
const meta = (w: PageWatch): string[] => (w.lastChange ? ['Last change ' + when(w.lastChange), count(w.changes)] : [w.window ? w.window : 'No change yet']);
const lines = (w: PageWatch): string => meta(w).map((line) => `<span class="muted">${esc(line)}</span>`).join('');
const thumb = (w: PageWatch, now: number): string => `pic/${esc(w.id)}/thumb.png?${String(Math.floor(now / 10000))}`;
const trouble = (w: PageWatch): string => (w.note && w.status !== 'watching' ? `<p class="msg${w.status === 'problem' ? ' bad' : ''}">${esc(w.note)}</p>` : '');

// The front page: the watches, each a way into its own page.
function drawFront(state: PageState): void {
  watchesList.innerHTML = state.watches.length ? state.watches.map((w) => `<div class="card w">
      <a class="go" href="?watch=${encodeURIComponent(w.id)}" data-go="${esc(w.id)}" aria-label="${esc(w.name)}, ${label(w.status)}, ${esc(meta(w).join(', '))}">
        <img class="thumb" alt="" src="${thumb(w, state.now)}">
        <span class="text"><b>${esc(w.name)}</b>${lines(w)}</span></a>
      <span class="side"><span class="pill ${esc(w.status)}">${label(w.status)}</span>${bell(w, false)}</span>
      ${trouble(w)}</div>`).join('')
    : '<p class="muted">No watch to show here. Either nothing is being watched on the computer yet, or this device was not given any watch.</p>';
}

// One watch's own page: the watch, then its changes and nothing else.
function drawOne(state: One): void {
  const w = state.watch;
  const all = state.changes;
  const ticked = picked;
  document.title = w.name + ' · Region Watch';
  watchCard.innerHTML = `<div class="card w">
      <span class="go"><img class="thumb" alt="" src="${thumb(w, state.now)}">
        <span class="text"><b>${esc(w.name)}</b>${lines(w)}</span></span>
      <span class="side"><span class="pill ${esc(w.status)}">${label(w.status)}</span></span>
      ${trouble(w)}</div>
    ${bell(w, true)}${state.notifications && !w.alerts ? '<p class="muted">This watch does not notify: "Show a notification" is off for it on the computer.</p>' : ''}`;
  recent.innerHTML = all.length ? all.map((e) => {
    const key = keyOf(e);
    const shots = key === open ? `<div class="shots">
        <figure><figcaption>Before</figcaption><img alt="Before the change" src="pic/${esc(e.watch)}/${esc(e.before)}"></figure>
        <figure><figcaption>After</figcaption><img alt="After the change" src="pic/${esc(e.watch)}/${esc(e.after)}"></figure></div>` : '';
    if (ticked) {
      const on = ticked.has(key);
      return `<div class="change"><div class="line"><button type="button" class="row" role="checkbox" aria-checked="${String(on)}" data-pick="${esc(key)}">
        <span class="tick" aria-hidden="true"></span><span class="time">${when(e.time)}</span><span class="name"></span><span class="pct">${pct(e.percent)}</span></button></div></div>`;
    }
    const sureOf = key === asking ? `<div class="ask"><span>Delete the change at ${when(e.time)} and its pictures? ${GONE}</span>
        <div class="acts"><button type="button" class="yes" data-delete="${esc(key)}">Delete</button><button type="button" data-cancel>Cancel</button></div></div>` : '';
    return `<div class="change${key === open ? ' on' : ''}"><div class="line"><button type="button" class="row" data-key="${esc(key)}" aria-expanded="${String(key === open)}">
        <span class="time">${when(e.time)}</span><span class="name"></span><span class="pct">${pct(e.percent)}</span></button>
        <button type="button" class="bin" data-ask="${esc(key)}" aria-label="Delete the change at ${when(e.time)}">${BIN}</button></div>${sureOf}${shots}</div>`;
  }).join('') : '<p class="muted">When this watch changes, the before and after show up here.</p>';
  olderButton.hidden = !more || !!ticked;
  // beside the title: "Select", and while selecting how many are ticked and what to do with them
  const n = ticked ? ticked.size : 0;
  const many = String(n);
  tools.innerHTML = !all.length ? ''
    : ticked ? `<span class="count" role="status">${many} selected</span><button type="button" data-do="all">${n === all.length ? 'None' : 'All'}</button><button type="button" class="danger" data-do="ask"${n ? '' : ' disabled'}>Delete${n ? ' ' + many : ''}</button><button type="button" data-do="done">Done</button>`
    : '<button type="button" data-do="select">Select</button>';
  sure.innerHTML = ticked && askPicked && n ? `<div class="ask" role="alertdialog" aria-label="Delete the selected changes"><span>Delete ${n === 1 ? '1 change and its pictures' : many + ' changes and their pictures'}? ${GONE}</span>
      <div class="acts"><button type="button" class="yes" data-do="delete">Delete ${many}</button><button type="button" data-do="cancel">Cancel</button></div></div>` : '';
  recent.style.setProperty('--time-w', String(Math.max(0, ...all.map((e) => when(e.time).length))) + 'ch');
}

// Where the keyboard is, as something that can be found again after the list is drawn anew.
function place(): string {
  const el = document.activeElement;
  if (!(el instanceof HTMLElement)) return '';
  for (const name of ['pick', 'do', 'key', 'ask', 'delete', 'go', 'notify']) {
    const value = el.dataset[name];
    if (value !== undefined) return `[data-${name}="${CSS.escape(value)}"]`;
  }
  return 'cancel' in el.dataset ? '[data-cancel]' : '';
}

async function refresh(force: boolean, focus = ''): Promise<void> {
  const page = at;
  try {
    const r = await fetch(page ? 'api/watch/' + encodeURIComponent(page) : 'api/state', { cache: 'no-store' });
    if (page !== at) return; // another page was opened meanwhile
    // The watch is not there: deleted on the computer, or not one this device may see.
    // Or nothing is there at all: this browser is not paired any more, and the same
    // address now says how to pair.
    if (r.status === 404) {
      if (!page) { location.reload(); return; }
      const first = await fetch('api/state', { cache: 'no-store' });
      if (first.status === 404) { location.reload(); return; }
      history.replaceState(null, '', location.pathname);
      route();
      note('That watch is not here any more.');
      await refresh(true);
      return;
    }
    if (!r.ok) throw new Error(r.status === 403 ? 'Only the owner of the computer can open this page.' : 'The computer answered ' + String(r.status) + '.');
    const answer: unknown = await r.json();
    const state = page ? readOne(answer) : null;
    const all = page ? null : readState(answer);
    if (state) {
      // the newest page from the computer, then the older ones that were asked for
      const oldest = state.changes[state.changes.length - 1]?.time ?? Infinity;
      older = older.filter((e) => e.time < oldest);
      if (!older.length) more = state.more;
      state.changes = state.changes.concat(older);
      listed = state.changes.map(keyOf);
      if (asking && !listed.includes(asking)) asking = null;
      // a ticked change that is gone, from the computer or another device, is not counted
      if (picked) for (const key of [...picked]) if (!listed.includes(key)) picked.delete(key);
      if (picked && !picked.size) askPicked = false;
      if (!listed.length) { picked = null; askPicked = false; }
    } else document.title = 'Region Watch';
    const sig = JSON.stringify([page, all ? all.watches : state?.watch, listed, open, asking, picked && [...picked], askPicked, more, (all ?? state)?.notifications]);
    if (force || sig !== last) {
      last = sig;
      const was = focus || place();
      if (state) drawOne(state); else if (all) drawFront(all);
      // drawn anew, the button that was pressed is a new one: the keyboard goes on from it
      const next = was ? document.querySelector(was) ?? (page ? tools.querySelector('button') : null) : null;
      if (next instanceof HTMLElement) next.focus({ preventScroll: true });
    }
    if (!force) note('');
  } catch (e) {
    note(e instanceof TypeError ? 'Cannot reach the computer. Region Watch may be closed, or this device is off Tailscale.' : e instanceof Error ? e.message : String(e));
  }
}

function note(words: string): void {
  noteLine.textContent = words;
  noteLine.hidden = !words;
}

// From the front page into a watch's page and back, without loading the page again. The
// browser's own back button does the same, and the address survives a reload.
function go(search: string): Promise<void> {
  history.pushState(null, '', location.pathname + search);
  route();
  note('');
  window.scrollTo(0, 0);
  return refresh(true, search ? '#back' : '');
}
window.addEventListener('popstate', () => { route(); void refresh(true); });
document.addEventListener('click', (e) => {
  const link = near(e, 'a[data-go], #back');
  if (!link || e.metaKey || e.ctrlKey || e.shiftKey || e.button) return;
  e.preventDefault();
  const from = at;
  const back = link.id === 'back';
  void go(back ? '' : '?watch=' + encodeURIComponent(link.dataset['go'] ?? '')).then(() => {
    const was = back && from ? document.querySelector(`[data-go="${CSS.escape(from)}"]`) : null;
    if (was instanceof HTMLElement) was.focus({ preventScroll: true });
  });
});

// "Show older": the next page of this watch's changes.
olderButton.addEventListener('click', () => {
  const page = at;
  const before = listed[listed.length - 1]?.split('/')[1];
  if (!page || before === undefined) return;
  olderButton.disabled = true;
  void (async () => {
    try {
      const r = await fetch('api/watch/' + encodeURIComponent(page) + '?before=' + String(Number(before)), { cache: 'no-store' });
      if (r.ok && page === at) {
        const next = readOlder(await r.json());
        older = older.concat(next.changes);
        more = next.more;
      }
    } catch { note('Cannot reach the computer.'); }
    olderButton.disabled = false;
    void refresh(true);
  })();
});

// Whether a watch notifies this browser.
document.addEventListener('click', (e) => {
  const b = near(e, '[data-notify]');
  const watch = b?.dataset['notify'];
  if (!b || watch === undefined) return;
  const on = b.getAttribute('aria-checked') !== 'true';
  off(b, true);
  void (async () => {
    const r = await post('notify', { watch, on }).catch(() => null);
    if (!r?.ok) note(r?.status === 409 ? 'Turn on notifications for this browser first.' : 'The computer did not take that.');
    await refresh(true, `[data-notify="${CSS.escape(watch)}"]`);
  })();
});

// Asks the computer to delete these changes ("watch/time") of the open watch, and says
// what went wrong, if anything. A change that was gone already is no trouble: it is gone.
async function remove(keys: string[]): Promise<string> {
  // only ever changes of the watch whose page this is
  const mine = keys.map((key) => key.split('/')).filter(([watch]) => watch === at);
  if (!mine.length) return '';
  try {
    const r = await post('delete', { changes: mine.map(([watch, time]) => ({ watch, time: Number(time) })) });
    if (r.status === 429) return 'Too many deleted at once, so nothing was deleted. Try again in a minute.';
    const failed = readFailed(await r.json().catch(() => null)).length;
    if (failed) return `The computer could not delete ${failed === 1 ? '1 change' : String(failed) + ' changes'}.`;
    older = older.filter((e) => !keys.includes(keyOf(e)));
    return r.ok ? '' : 'The computer did not delete anything (' + String(r.status) + ').';
  } catch { return 'Cannot reach the computer, so nothing was deleted.'; }
}

// "Select" and what follows it: tick, all or none, delete the ticked ones after one question.
document.addEventListener('click', (e) => {
  const b = near(e, '#tools [data-do], #sure [data-do]');
  if (!b) return;
  const what = b.dataset['do'];
  if (what === 'select') { picked = new Set(); asking = null; open = null; void refresh(true); return; }
  if (what === 'done') { picked = null; askPicked = false; void refresh(true, '[data-do="select"]'); return; }
  if (what === 'all') { picked = picked?.size === listed.length ? new Set() : new Set(listed); askPicked = false; void refresh(true); return; }
  if (what === 'ask') { askPicked = true; void refresh(true, '[data-do="cancel"]'); return; }
  if (what === 'cancel') { askPicked = false; void refresh(true, '[data-do="ask"]'); return; }
  if (what === 'delete') {
    off(b, true);
    // 50 at most go in one request
    const keys = [...picked ?? []];
    void (async () => {
      let trouble = '';
      for (let i = 0; i < keys.length && !trouble; i += 50) trouble = await remove(keys.slice(i, i + 50));
      // the selecting ends when they are gone; when nothing went, the ticks stay for another try
      if (!trouble) picked = null;
      askPicked = false;
      await refresh(true, '[data-do="select"]');
      if (trouble) note(trouble);
    })();
  }
});
document.addEventListener('keydown', (e) => {
  if (e.key !== 'Escape' || !picked) return;
  if (askPicked) { askPicked = false; void refresh(true, '[data-do="ask"]'); } else { picked = null; void refresh(true, '[data-do="select"]'); }
});

recent.addEventListener('click', (e) => {
  const tick = near(e, '[data-pick]')?.dataset['pick'];
  if (tick !== undefined) {
    if (!picked) return;
    if (!picked.delete(tick)) picked.add(tick);
    askPicked = false;
    void refresh(true);
    return;
  }
  const ask = near(e, '[data-ask]')?.dataset['ask'];
  if (ask !== undefined) { asking = asking === ask ? null : ask; void refresh(true); return; }
  if (near(e, '[data-cancel]')) { asking = null; void refresh(true); return; }
  const yes = near(e, '[data-delete]');
  const gone = yes?.dataset['delete'];
  if (yes && gone !== undefined) {
    off(yes, true);
    void (async () => {
      const trouble = await remove([gone]);
      asking = null;
      if (open === gone) open = null;
      await refresh(true);
      if (trouble) note(trouble);
    })();
    return;
  }
  const row = near(e, '[data-key]')?.dataset['key'];
  if (row === undefined) return;
  open = open === row ? null : row;
  void refresh(true);
});

// ---------- notifications in this browser ----------

const post = (what: string, body: unknown): Promise<Response> => fetch('api/' + what, { method: 'POST', headers: { 'Content-Type': 'application/json', 'X-Region-Watch': '1' }, body: JSON.stringify(body) });

// What this browser can do about notifications, in words. Kept apart from the note about
// reaching the computer, which comes and goes with every look.
function pushNote(words: string): void {
  pushLine.textContent = words;
  pushLine.hidden = !words;
}

// Why there is no button, when there is none: always one sentence, never nothing.
function whyNoPush(): string {
  const iphone = /iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1);
  const installed = window.matchMedia('(display-mode: standalone)').matches || ('standalone' in navigator && navigator.standalone === true);
  if (!window.isSecureContext) return 'Notifications need the https address of this page, the one Region Watch shows in its Settings.';
  if ('serviceWorker' in navigator && 'PushManager' in window && 'Notification' in window) return '';
  if (iphone && !installed) return 'For notifications on iPhone or iPad: tap Share, then "Add to Home Screen", and open Region Watch from the Home Screen. The button to turn them on is there.';
  if (iphone) return 'Notifications need iOS or iPadOS 16.4 or newer.';
  return 'This browser cannot show notifications from a web page. Chrome, Edge, Firefox and Safari can; a private window cannot.';
}

async function setUpPush(): Promise<void> {
  const btn = part('#push', HTMLButtonElement);
  const why = whyNoPush();
  if (why) { pushNote(why); return; }
  const reg = await navigator.serviceWorker.register('sw.js');
  const shows = (on: boolean): void => { btn.textContent = on ? 'Notifications on' : 'Turn on notifications'; btn.setAttribute('aria-pressed', String(on)); btn.hidden = false; };
  // the button first: whatever goes wrong after this, there is something to press
  shows(false);
  let sub = await reg.pushManager.getSubscription();
  if (sub) post('subscribe', sub.toJSON()).catch(() => undefined); // keep the computer's list in step
  shows(!!sub);
  if (!sub && Notification.permission === 'denied') pushNote('Notifications are blocked for this page. Allow them in the browser\'s settings for this site, then press the button.');
  btn.addEventListener('click', () => {
    btn.disabled = true;
    pushNote('');
    void (async () => {
      try {
        sub = await reg.pushManager.getSubscription();
        if (sub) {
          await post('unsubscribe', { endpoint: sub.endpoint });
          await sub.unsubscribe();
          shows(false);
        } else {
          if (await Notification.requestPermission() !== 'granted') { pushNote('Notifications are blocked for this page. Allow them in the browser\'s settings for this site, then press the button again.'); return; }
          const key = (await (await fetch('api/push-key')).text()).trim();
          const raw = atob(key.replace(/-/g, '+').replace(/_/g, '/'));
          sub = await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: Uint8Array.from(raw, (c) => c.charCodeAt(0)) });
          const r = await post('subscribe', sub.toJSON());
          if (!r.ok) { await sub.unsubscribe(); throw new Error('The computer did not accept this browser (' + String(r.status) + ').'); }
          shows(true);
          pushNote('Notifications are on for this browser. Each watch has its own switch. "Test" in Region Watch\'s Settings on the computer sends one now.');
        }
      } catch (e) {
        pushNote('Could not change notifications: ' + (e instanceof Error ? e.message : String(e)));
      } finally {
        btn.disabled = false;
        void refresh(true); // the watches' own switches come and go with this one
      }
    })();
  });
}

route();
void refresh(true);
setInterval(() => { if (!document.hidden) void refresh(false); }, 5000);
document.addEventListener('visibilitychange', () => { if (!document.hidden) void refresh(false); });
setUpPush().catch((e: unknown) => { pushNote('Notifications could not be set up in this browser: ' + (e instanceof Error ? e.message : String(e))); });
