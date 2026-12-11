// A stand-in for the Rust side of the main window: answers the commands, lets a test send
// events, and plays the pickers as the app does (a pick has a number; giving it up or
// leaving it answers with that number and nothing picked).
const PX = 'data:image/gif;base64,R0lGODlhAQABAAAAACwAAAAAAQABAAA=';
const standInTrigger = () => ({ actions: [], holdS: 0, colour: null, hours: null });
const saved = [
  { id: 'w1', name: 'Saved window', x: 0, y: 0, w: 800, h: 600, intervalMs: 2000, threshold: 1.5, ignoreFaint: true, quietS: 30, notify: true, enabled: true, window: { app: 'Editor', title: 'notes.txt', area: [0.1, 0.1, 0.5, 0.5] }, trigger: standInTrigger() },
  { id: 'w2', name: 'Saved area', x: 10, y: 20, w: 300, h: 200, intervalMs: 2000, threshold: 1.5, ignoreFaint: true, quietS: 30, notify: true, enabled: true, trigger: standInTrigger() },
];
const calls = []; // every command asked, in order
const listeners = {};
const held = {}; // held[cmd] = []: the answers of that command wait until a test lets them go
const picks = []; // the number of every pick asked for
let pickerUp = false;
const emit = (name, payload) => (listeners[name] || []).forEach((fn) => fn({ payload }));
// The app's answer to a pick: `what` is { region }, { area } or {} for given up. `no` is the
// pick it answers, the last one asked for unless a test plays a late answer.
const picked = (what = {}, no = picks.at(-1)) => {
  if (no === picks.at(-1)) pickerUp = false;
  emit('picked', { pick: no, region: what.region ?? null, area: what.area ?? null });
};
const startPicker = (args) => { picks.push(args.pick); pickerUp = true; return null; };
const answers = {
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
  picker_cancel: () => { if (pickerUp) setTimeout(() => picked({}), 0); return null; },
};
window.__TAURI__ = {
  core: {
    invoke: (cmd, args) => {
      calls.push(cmd);
      const answer = () => (answers[cmd] ? answers[cmd](args || {}) : null);
      if (held[cmd]) return new Promise((ok) => { held[cmd].push(() => ok(answer())); });
      return Promise.resolve(answer());
    },
  },
  event: { listen: (name, fn) => { (listeners[name] ||= []).push(fn); return Promise.resolve(() => {}); } },
};
