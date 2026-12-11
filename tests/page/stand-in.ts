// A stand-in for the Rust side of the main window: answers the commands, lets a test send
// events, and plays the pickers as the app does (a pick has a number; giving it up or
// leaving it answers with that number and nothing picked).
import type { Args, Commands, Events } from '../../ui/types/commands.ts';
import type { PickedRegion, Trigger, Watch } from '../../ui/types/rust.ts';

const PX = 'data:image/gif;base64,R0lGODlhAQABAAAAACwAAAAAAQABAAA=';
const standInTrigger = (): Trigger => ({ actions: [], holdS: 0, colour: null, hours: null });
const saved: Watch[] = [
  { id: 'w1', name: 'Saved window', x: 0, y: 0, w: 800, h: 600, intervalMs: 2000, threshold: 1.5, ignoreFaint: true, quietS: 30, notify: true, enabled: true, window: { app: 'Editor', title: 'notes.txt', area: [0.1, 0.1, 0.5, 0.5] }, trigger: standInTrigger() },
  { id: 'w2', name: 'Saved area', x: 10, y: 20, w: 300, h: 200, intervalMs: 2000, threshold: 1.5, ignoreFaint: true, quietS: 30, notify: true, enabled: true, trigger: standInTrigger() },
  // as the app sends them: a limit of 2.3% kept as a 32-bit number, and the hours with their keys in the app's order
  { id: 'w3', name: 'Saved with hours', x: 0, y: 0, w: 1000, h: 500, intervalMs: 5000, threshold: 2.299999952316284, ignoreFaint: true, quietS: 30, notify: true, enabled: true, window: { app: 'Browser', title: 'News', area: null }, trigger: { actions: [], holdS: 5, colour: null, hours: { days: [true, true, true, true, true, false, false], from: 540, to: 1020 } } },
];
const calls: string[] = []; // every command asked, in order
const cancels: (number | null)[] = []; // the pick each picker_cancel named
const listeners: Partial<Record<string, ((event: { payload: unknown }) => void)[]>> = {};
const held: Partial<Record<string, (() => void)[]>> = {}; // held[cmd] = []: the answers of that command wait until a test lets them go
const picks: number[] = []; // the number of every pick asked for
let pickerUp = false;
const emit = (name: string, payload?: unknown): void => { (listeners[name] || []).forEach((fn) => { fn({ payload }); }); };
// The app's answer to a pick: `what` is { region }, { area } or {} for given up. `no` is the
// pick it answers, the last one asked for unless a test plays a late answer.
const picked = (what: { region?: PickedRegion; area?: [number, number, number, number] } = {}, no = picks.at(-1)): void => {
  if (no === picks.at(-1)) pickerUp = false;
  emit('picked', { pick: no, region: what.region ?? null, area: what.area ?? null });
};
const startPicker = (args: { pick: number }): null => { picks.push(args.pick); pickerUp = true; return null; };
// The commands it answers, each with the answer's type; any other is answered with null.
const answers: { [K in keyof Commands]?: (args: Commands[K]['args']) => Commands[K]['result'] } = {
  get_state: () => ({ watches: saved.map((watch) => ({ watch, unseen: false, lastChange: null, error: null, waiting: false })), recent: [], platform: 'windows', tray: true, pausedAll: false, version: '0.6.3', update: null, updating: null, updated: null, notice: null, screenAccess: true, sharing: null, sharingTrouble: null, settings: { autostart: false, keepInTray: true, notifications: true, keepDays: 30, folder: 'C:/x', remote: false, updates: true, cli: false }, setup: { note: null, json: '', agents: [] } }),
  action_help: () => ({ values: [], files: [], requests: [], commands: [] }),
  picture: () => PX,
  list_windows: () => [{ id: 1, app: 'Editor', title: 'notes.txt', w: 800, h: 600, thumb: PX }, { id: 2, app: 'Browser', title: 'News', w: 1000, h: 500, thumb: PX }],
  window_preview: (a) => (a.id === 1 ? { preview: PX, w: 800, h: 600 } : { preview: PX, w: 1000, h: 500 }),
  window_look: () => ({ preview: PX, w: 800, h: 600 }),
  show_region: () => null,
  history: () => [],
  trigger_log: () => [],
  remote_status: () => ({ tailscale: 'missing', why: '', url: null, error: null }),
  pair_state: () => ({ left: null, wrong: 0, devices: [] }),
  action_warnings: () => [],
  save_watch: (a) => a.watch.id || 'new',
  start_picker: startPicker,
  start_window_picker: startPicker,
  // as in the app: only a picker that is up is given up, and the page is told
  picker_cancel: (a) => { cancels.push(a.pick); if (pickerUp) setTimeout(() => { picked({}); }, 0); return null; },
};
const standInAnswer = <K extends keyof Commands>(cmd: K, args: Commands[K]['args']): Commands[K]['result'] | null => {
  const answer = answers[cmd];
  return answer ? answer(args) : null;
};
// Tauri's `invoke` and `listen` as the page sees them; inside, the stand-in answers loosely
// (null for a command it does not know, as a test double may).
function standInInvoke<K extends keyof Commands>(cmd: K, ...args: Args<K>): Promise<Commands[K]['result']>;
function standInInvoke(cmd: keyof Commands, args?: Commands[keyof Commands]['args']): Promise<unknown> {
  calls.push(cmd);
  const answer = (): unknown => standInAnswer(cmd, args);
  const wait = held[cmd];
  if (wait) return new Promise((ok) => { wait.push(() => { ok(answer()); }); });
  return Promise.resolve(answer());
}
function standInListen<K extends keyof Events>(name: K, fn: (event: { payload: Events[K] }) => void): Promise<() => void>;
function standInListen(name: string, fn: (event: { payload: unknown }) => void): Promise<() => void> {
  (listeners[name] ||= []).push(fn);
  return Promise.resolve(() => {});
}
window.__TAURI__ = {
  core: { invoke: standInInvoke },
  event: { listen: standInListen, emit: (name: string, payload: unknown) => { emit(name, payload); return Promise.resolve(); } },
};
