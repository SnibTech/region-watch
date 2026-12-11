// The watch being made or edited is never lost without the question. Each case plays one
// way through making or editing a watch against the stand-in and says what was kept.
// Run by tests/page/run.mts, in `npm run check`.
import type { Draft, View } from '../../ui/types/app.ts';
import type { PickedRegion, WindowTarget } from '../../ui/types/rust.ts';

// The page's own globals (ui/app.ts) and the stand-in's (stand-in.ts): the three scripts
// share one global scope.
declare let view: View;
declare let draft: Draft | null;
declare const PX: string;
declare const calls: string[];
declare const cancels: (number | null)[];
declare const held: Partial<Record<string, (() => void)[]>>;
declare const picks: number[];
declare const emit: (name: string, payload?: unknown) => void;
declare const picked: (what?: { region?: PickedRegion; area?: [number, number, number, number] }, no?: number) => void;
declare global {
  interface Window { done: Promise<string[]> }
}
/// What a case got, and whether that is what was to be kept.
type Got = Record<string, unknown>;

const tick = (ms = 30): Promise<void> => new Promise((ok) => setTimeout(ok, ms));
const q = (s: string): Element | null => document.querySelector(s);
// a field of the page, where a case types into it
const field = (s: string): HTMLInputElement | HTMLSelectElement => {
  const el = q(s);
  if (!(el instanceof HTMLInputElement || el instanceof HTMLSelectElement)) throw new Error('no ' + s);
  return el;
};
const tickBox = (s: string): HTMLInputElement => {
  const el = q(s);
  if (!(el instanceof HTMLInputElement)) throw new Error('no ' + s);
  return el;
};
const button = (s: string): HTMLElement => {
  const el = q(s);
  if (!(el instanceof HTMLElement)) throw new Error('no ' + s);
  return el;
};
// the watch that is open, and the window it watches
const editing = (): Draft => {
  if (!draft) throw new Error('no watch is open');
  return draft;
};
const inWindow = (): WindowTarget => {
  const w = editing().window;
  if (!w) throw new Error('the watch has no window');
  return w;
};
const click = async (s: string | Element): Promise<void> => {
  const el = typeof s === 'string' ? q(s) : s;
  if (!(el instanceof HTMLElement)) throw new Error('no ' + (typeof s === 'string' ? s : s.tagName));
  el.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));
  el.dispatchEvent(new MouseEvent('mouseup', { bubbles: true }));
  el.click();
  await tick();
};
const key = async (name: string): Promise<void> => { window.dispatchEvent(new KeyboardEvent('keydown', { key: name, bubbles: true, cancelable: true })); await tick(); };
const type = (s: string, v: string): void => { const el = field(s); el.value = v; el.dispatchEvent(new Event('input', { bubbles: true })); }; // typed, focus still in the field
const textBox = (s: string): HTMLInputElement => { const el = q(s); if (!(el instanceof HTMLInputElement)) throw new Error('no text field ' + s); return el; }; // a field with a caret
const isOff = (s: string): boolean => { const b = q(s); return b instanceof HTMLButtonElement && b.disabled; }; // a button that takes no press
const region = { x: 100, y: 100, w: 400, h: 300, preview: PX };
const asked = (): boolean => !!q('#edit [data-do="leave-yes"]') && !button('#edit').hidden;
const leave = async (): Promise<void> => { if (asked()) await click('#edit [data-do="leave-yes"]'); };
const home = async (): Promise<void> => { // back to the list, whatever is open
  for (let i = 0; i < 4 && view !== 'watches'; i++) { await click('.tabs [data-tab="watches"]'); await leave(); }
  await tick();
};
const newArea = async (name?: string): Promise<void> => { await click('#watches [data-do="new"]'); await click('#pick [data-do="region"]'); picked({ region }); await tick(); if (name) type('#f-name', name); };
const newWindow = async (name?: string): Promise<void> => { await click('#watches [data-do="new"]'); await click('#pick [data-do="windows"]'); await click('#pick [data-win="0"]'); if (name) type('#f-name', name); };
const snap = (): Got => ({
  view,
  name: draft && draft.name,
  shown: q('#f-name') && !button('#edit').hidden ? field('#f-name').value : null,
  win: draft && draft.window ? draft.window.app + ' ' + JSON.stringify(inWindow().area) : null,
  size: draft && [draft.w, draft.h].join('x'),
  full: draft && draft.full ? String(draft.full.w) + 'x' + String(draft.full.h) : null,
  interval: draft && draft.intervalMs,
  actions: draft && draft.trigger.actions.length,
});
const cases: Record<string, () => Promise<[Got, (s: Got) => unknown]>> = {
  // ---- A: a part of the screen
  'A1 new area, name typed, Change the area, cancelled': async () => { await newArea('Alpha'); await click('#edit [data-do="change"]'); picked({}); await tick(); return [snap(), (s) => s.view === 'edit' && s.shown === 'Alpha']; },
  'A2 new area, name typed, Change the area, picked again': async () => { await newArea('Alpha'); await click('#edit [data-do="change"]'); picked({ region: { ...region, w: 50, h: 60 } }); await tick(); return [snap(), (s) => s.view === 'edit' && s.shown === 'Alpha' && s.size === '50x60']; },
  'A3 name typed, the app sends "state" (a watch saw a change)': async () => { await newArea('Alpha'); emit('state'); await tick(); return [snap(), (s) => s.shown === 'Alpha']; },
  'A4 name and interval typed, Pick again, Back': async () => { await newArea('Alpha'); field('#f-int').value = '10000'; await click('#edit [data-do="change"]'); picked({}); await tick(); return [snap(), (s) => s.shown === 'Alpha' && s.interval === 10000]; },
  // ---- B: "What to watch" opened from a watch
  'B1 new window, name typed, Pick again, Back': async () => { await newWindow('Beta'); await click('#edit [data-do="pick"]'); await click('#pick [data-do="cancel"]'); return [snap(), (s) => s.view === 'edit' && s.shown === 'Beta' && s.win === 'Editor null']; },
  'B2 new window, name typed, Pick again, then the Watches tab': async () => { await newWindow('Beta'); await click('#edit [data-do="pick"]'); await click('.tabs [data-tab="watches"]'); return [{ ...snap(), asked: asked() }, (s) => s.asked && s.shown === 'Beta']; },
  'B3 new window, name typed, Pick again, then the History tab': async () => { await newWindow('Beta'); await click('#edit [data-do="pick"]'); await click('.tabs [data-tab="history"]'); return [{ ...snap(), asked: asked() }, (s) => s.asked && s.shown === 'Beta']; },
  'B4 saved watch edited, name changed, Pick again, then the Settings tab': async () => { await click('#watches [data-do="edit"][data-id="w2"]'); type('#f-name', 'Changed'); await click('#edit [data-do="change"]'); picked({}); await tick(); await click('#edit [data-do="pick"]').catch(() => {}); const had = view; await click('.tabs [data-tab="settings"]'); return [{ ...snap(), had, asked: asked() }, (s) => s.asked && s.shown === 'Changed']; },
  'B5 saved window watch, name changed, Pick again, Esc, Esc': async () => { await click('#watches [data-do="edit"][data-id="w1"]'); type('#f-name', 'Changed'); await click('#edit [data-do="pick"]'); await key('Escape'); const back = view; await key('Escape'); return [{ ...snap(), back, asked: asked() }, (s) => s.back === 'edit' && s.asked && s.shown === 'Changed']; },
  'B6 new watch, nothing picked yet, the History tab: nothing to lose, no question': async () => { await click('#watches [data-do="new"]'); await click('.tabs [data-tab="history"]'); return [{ view, asked: asked() }, (s) => s.view === 'history' && !s.asked]; },
  // ---- C: the larger picture, were the main window usable while it is open (the app hides
  // it; the page holds the rule all the same)
  'C1 new window, Larger picture left open, Cancel + Leave, then its answer comes': async () => { await newWindow('Gamma'); await click('#edit [data-do="larger"]'); const no = picks.at(-1); await click('#edit [data-do="cancel"]'); await leave(); await tick(); const before = view; picked({ area: [0.2, 0.2, 0.3, 0.3] }, no); await tick(); return [{ before, after: view, cancelled: calls.includes('picker_cancel') }, (s) => s.before === 'watches' && s.after === 'watches' && s.cancelled]; },
  'C2 Larger picture left open, user goes to Settings, the picture is closed': async () => { await newWindow('Gamma'); await click('#edit [data-do="larger"]'); const no = picks.at(-1); await click('.tabs [data-tab="settings"]'); await leave(); await tick(); const before = view; picked({}, no); await tick(); return [{ before, after: view }, (s) => s.before === 'settings' && s.after === 'settings']; },
  'C3 Larger picture left open, user opens Set up and ticks off the notification, the picture is closed': async () => { await newWindow('Gamma'); await click('#edit [data-do="larger"]'); await click('#edit [data-do="trigger"]'); tickBox('#t-notify').checked = false; const before = view; picked({}); await tick(); return [{ before, after: view, notify: editing().notify }, (s) => s.after === 'trigger' && s.notify === false]; },
  'C4 Larger picture left open for watch A, user leaves and edits saved window watch B, the answer comes': async () => { await newWindow('Gamma'); await click('#edit [data-do="larger"]'); const no = picks.at(-1); await home(); await click('#watches [data-do="edit"][data-id="w1"]'); await tick(); const before = JSON.stringify(inWindow().area); picked({ area: [0.7, 0.7, 0.2, 0.2] }, no); await tick(); return [{ watch: editing().id, before, after: JSON.stringify(inWindow().area) }, (s) => s.watch === 'w1' && s.after === s.before]; },
  'C5 Larger picture open, name typed meanwhile in the main window, then the part is picked': async () => { await newWindow('Gamma'); await click('#edit [data-do="larger"]'); type('#f-name', 'Typed meanwhile'); field('#f-int').value = '10000'; picked({ area: [0.2, 0.2, 0.3, 0.3] }); await tick(); return [snap(), (s) => s.shown === 'Typed meanwhile' && s.interval === 10000 && s.win === 'Editor [0.2,0.2,0.3,0.3]']; },
  'C6 Larger picture open, Set up opened, the part is picked: Set up stays, the watch has the part': async () => { await newWindow('Gamma'); await click('#edit [data-do="larger"]'); await click('#edit [data-do="trigger"]'); tickBox('#t-notify').checked = false; picked({ area: [0.2, 0.2, 0.3, 0.3] }); await tick(); return [{ ...snap(), notify: editing().notify }, (s) => s.view === 'trigger' && s.notify === false && s.win === 'Editor [0.2,0.2,0.3,0.3]']; },
  // ---- D: answers that come late
  'D1 saved window watch opened, at once Pick again and another window, then the first look answers': async () => { held.window_look = []; await click('#watches [data-do="edit"][data-id="w1"]'); await click('#edit [data-do="pick"]'); await click('#pick [data-do="windows"]'); await click('#pick [data-win="1"]'); const was = snap(); held.window_look.forEach((go) => { go(); }); delete held.window_look; await tick(); return [{ picked: was.full, after: snap().full, win: snap().win }, (s) => s.picked === '1000x500' && s.after === s.picked]; },
  'D2 window row pressed twice while its picture is fetched': async () => { await click('#watches [data-do="new"]'); await click('#pick [data-do="windows"]'); held.window_preview = []; button('#pick [data-win="0"]').click(); button('#pick [data-win="1"]').click(); await tick(); held.window_preview.reverse().forEach((go) => { go(); }); delete held.window_preview; await tick(); return [snap(), (s) => s.win === 'Browser null' && s.full === '1000x500']; },
  'D3 the picker asked for twice while the first is awaited: the second is not sent, the answer of the first counts': async () => { await newArea('Eta'); await click('#edit [data-do="change"]'); const first = picks.at(-1); const sent = picks.length; button('#edit [data-do="change"]').click(); await tick(); const again = picks.length; picked({ region: { ...region, w: 50, h: 60 } }, first); await tick(); return [{ ...snap(), sent: again - sent }, (s) => s.sent === 0 && s.size === '50x60' && s.shown === 'Eta']; },
  'D6 while a pick is awaited the buttons that ask for one are off, also after the page is drawn again, and on again with the answer': async () => { await newWindow('Theta'); await click('#edit [data-do="larger"]'); const offNow = ['on-window', 'larger'].map((d) => isOff(`#edit [data-do="${d}"]`)).join(); type('#f-name', 'Theta 2'); field('#f-name').dispatchEvent(new Event('change', { bubbles: true })); await tick(); await tick(); const offDrawn = isOff('#edit [data-do="on-window"]'); picked({ area: [0.1, 0.1, 0.5, 0.5] }); await tick(); const onAgain = !isOff('#edit [data-do="larger"]'); return [{ ...snap(), offNow, offDrawn, onAgain }, (s) => s.offNow === 'true,true' && s.offDrawn === true && s.onAgain === true && s.shown === 'Theta 2']; },
  'D7 the watch left while its picker is still asked for: the app is told which pick was given up': async () => { await newArea('Kappa'); await click('#edit [data-do="change"]'); const no = picks.at(-1); cancels.length = 0; await click('.tabs [data-tab="settings"]'); await leave(); return [{ view, told: cancels.length === 1 && cancels[0] === no }, (s) => s.view === 'settings' && s.told === true]; },
  'D4 the list of windows asked for, the watch left, another opened: the late list is not shown for it': async () => { await click('#watches [data-do="new"]'); held.list_windows = []; button('#pick [data-do="windows"]').click(); await tick(); await click('#pick [data-do="cancel"]'); await click('#watches [data-do="edit"][data-id="w1"]'); await click('#edit [data-do="pick"]'); held.list_windows.forEach((go) => { go(); }); delete held.list_windows; await tick(); return [{ view, rows: document.querySelectorAll('#pick [data-win]').length }, (s) => s.view === 'pick' && s.rows === 0]; },
  'D5 a window row pressed, the page left before its picture comes: the page is not taken back': async () => { await click('#watches [data-do="new"]'); await click('#pick [data-do="windows"]'); held.window_preview = []; button('#pick [data-win="0"]').click(); await tick(); await click('.tabs [data-tab="settings"]'); held.window_preview.forEach((go) => { go(); }); delete held.window_preview; await tick(); return [{ view }, (s) => s.view === 'settings']; },
  // ---- E: the rest of what a watch holds
  'E1 window part dragged, then Pick again and the same window: the part is kept': async () => { await newWindow('Delta'); inWindow().area = [0.1, 0.1, 0.4, 0.4]; await click('#edit [data-do="pick"]'); await click('#pick [data-do="windows"]'); await click('#pick [data-win="0"]'); return [snap(), (s) => s.shown === 'Delta' && s.win === 'Editor [0.1,0.1,0.4,0.4]' && s.size === '320x240']; },
  'E2 new window with an action set up, switched to a part of the screen': async () => { await newWindow('Delta'); editing().trigger.actions.push({ kind: 'web', url: 'https://example.test/hook', pictures: false, method: 'POST', params: [], headers: [], body: { kind: 'standard' } }); await click('#edit [data-do="pick"]'); await click('#pick [data-do="region"]'); picked({ region }); await tick(); return [snap(), (s) => s.shown === 'Delta' && s.actions === 1 && s.win === null]; },
  'E3 numbers typed (focus still in the field), Show on screen, Set up, Back': async () => { await newArea('Eps'); type('#f-w', '123'); await click('#edit [data-do="where"]'); await click('#edit [data-do="trigger"]'); await click('#trigger [data-do="cancel"], #trigger .head .icon'); return [snap(), (s) => s.view === 'edit' && s.size === '123x300' && s.shown === 'Eps']; },
  'E4 name typed, History tab, "Stay" on the question': async () => { await newArea('Zeta'); await click('.tabs [data-tab="history"]'); await click('#edit [data-do="leave-no"]'); return [snap(), (s) => s.view === 'edit' && s.shown === 'Zeta']; },
  'E5 saved area watch, name changed, picker cancelled, Save': async () => { await click('#watches [data-do="edit"][data-id="w2"]'); type('#f-name', 'Renamed'); await click('#edit [data-do="change"]'); picked({}); await tick(); const before = calls.length; await click('#edit [data-do="save"]'); return [{ ...snap(), saved: calls.slice(before).includes('save_watch'), name: editing().name }, (s) => s.saved && s.name === 'Renamed']; },
  'E6 window part dragged, Pick again and another window: that window whole': async () => { await newWindow('Delta'); inWindow().area = [0.1, 0.1, 0.4, 0.4]; await click('#edit [data-do="pick"]'); await click('#pick [data-do="windows"]'); await click('#pick [data-win="1"]'); return [snap(), (s) => s.shown === 'Delta' && s.win === 'Browser null' && s.size === '1000x500']; },
  // ---- F: every way off a changed watch asks
  'F1 new area, name typed, the Cancel button': async () => { await newArea('Theta'); await click('#edit .bottom [data-do="cancel"]'); return [{ ...snap(), asked: asked() }, (s) => s.asked && s.shown === 'Theta']; },
  'F2 new area, name typed, the arrow back': async () => { await newArea('Theta'); await click('#edit .head [data-do="cancel"]'); return [{ ...snap(), asked: asked() }, (s) => s.asked && s.shown === 'Theta']; },
  'F3 saved watch, name changed, Cancel, "Stay"': async () => { await click('#watches [data-do="edit"][data-id="w2"]'); type('#f-name', 'Changed'); await click('#edit .bottom [data-do="cancel"]'); const was = asked(); await click('#edit [data-do="leave-no"]'); return [{ ...snap(), was }, (s) => s.was && s.view === 'edit' && s.shown === 'Changed']; },
  'F4 saved watch, nothing changed, Cancel: no question': async () => { await click('#watches [data-do="edit"][data-id="w2"]'); await click('#edit .bottom [data-do="cancel"]'); return [{ view, asked: asked() }, (s) => s.view === 'watches' && !s.asked]; },
  'F8 every saved watch opened and left by a tab with nothing touched: no question': async () => { const left: string[] = []; for (const id of ['w1', 'w2', 'w3']) { await click(`#watches [data-do="edit"][data-id="${id}"]`); await tick(); await click('.tabs [data-tab="settings"]'); left.push(id + (asked() ? ' asked' : ' ' + view)); await leave(); await click('.tabs [data-tab="watches"]'); } return [{ left: left.join() }, (s) => s.left === 'w1 settings,w2 settings,w3 settings']; },
  'F9 saved watch with hours, Set up opened and closed with nothing touched, Cancel: no question': async () => { await click('#watches [data-do="edit"][data-id="w3"]'); await click('#edit [data-do="trigger"]'); await click('#trigger [data-do="back"]'); await click('#edit .bottom [data-do="cancel"]'); return [{ view, asked: asked() }, (s) => s.view === 'watches' && !s.asked]; },
  'F10 saved watch whose limit is not a round number in the file, limit moved: it asks': async () => { await click('#watches [data-do="edit"][data-id="w3"]'); const thr = field('#f-thr'); thr.value = '30'; thr.dispatchEvent(new Event('input', { bubbles: true })); await click('.tabs [data-tab="settings"]'); return [{ view, asked: asked() }, (s) => s.view === 'edit' && s.asked]; },
  'F11 the question, then "Keep editing": the focus is back in the field it was in, not on Save': async () => { await click('#watches [data-do="edit"][data-id="w2"]'); field('#f-name').focus(); type('#f-name', 'Changed'); textBox('#f-name').setSelectionRange(3, 3); await key('Escape'); const word = q('#edit [data-do="leave-no"]')?.textContent; await key('Escape'); const caret = [textBox('#f-name').selectionStart, textBox('#f-name').selectionEnd].join(); return [{ ...snap(), asked: asked(), word, focus: document.activeElement?.id, caret }, (s) => !s.asked && s.word === 'Keep editing' && s.focus === 'f-name' && s.shown === 'Changed' && s.caret === '3,3']; },
  'F12 the question by a tab, then "Keep editing" by a click: the caret is where it was, nothing selected': async () => { await click('#watches [data-do="edit"][data-id="w2"]'); field('#f-name').focus(); type('#f-name', 'Changed'); textBox('#f-name').setSelectionRange(2, 2); button('.tabs [data-tab="settings"]').focus(); await click('.tabs [data-tab="settings"]'); const was = asked(); await click('#edit [data-do="leave-no"]'); const caret = [textBox('#f-name').selectionStart, textBox('#f-name').selectionEnd].join(); return [{ view, was, focus: document.activeElement?.id, caret }, (s) => s.view === 'edit' && s.was === true && s.focus === 'f-name' && s.caret === '2,2']; },
  'F5 saved watch, name changed, Esc': async () => { await click('#watches [data-do="edit"][data-id="w2"]'); type('#f-name', 'Changed'); await key('Escape'); return [{ ...snap(), asked: asked() }, (s) => s.asked && s.shown === 'Changed']; },
  'F6 saved watch, an action changed in Set up, the Settings tab': async () => { await click('#watches [data-do="edit"][data-id="w2"]'); await click('#edit [data-do="trigger"]'); tickBox('#t-notify').checked = false; await click('.tabs [data-tab="settings"]'); return [{ view, asked: asked(), notify: editing().notify }, (s) => s.view === 'edit' && s.asked && s.notify === false]; },
  'F7 new area, the question answered "Leave": the watch is left, and a picker is not left up': async () => { await newArea('Iota'); await click('#edit [data-do="change"]'); await click('.tabs [data-tab="history"]'); const was = asked(); await leave(); await tick(); return [{ view, was, cancelled: calls.includes('picker_cancel') }, (s) => s.was && s.view === 'history' && s.cancelled]; },
};
window.done = (async () => {
  await tick(200);
  const lines: string[] = [];
  for (const [name, play] of Object.entries(cases)) {
    let line: string;
    try {
      await home();
      calls.length = 0;
      const [got, ok] = await play();
      line = (ok(got) ? 'KEPT  ' : 'LOST  ') + name + '  ' + JSON.stringify(got);
    } catch (e) {
      line = 'ERROR ' + name + '  ' + (e instanceof Error ? e.message : String(e));
    }
    lines.push(line);
    for (const k of Object.keys(held)) { held[k]?.forEach((go) => { go(); }); Reflect.deleteProperty(held, k); }
    await tick();
  }
  return lines;
})();
