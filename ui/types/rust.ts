// Written by `cargo test the_types_for_the_window` from the Rust types (src-tauri/src/wire.rs).
// Not to be changed by hand: change the Rust type, then run that test with REGION_WATCH_WRITE_TYPES=1.

export type State = { watches: Array<WatchState>, settings: Settings, 
/**
 * The last three changes of all watches, the newest first.
 */
recent: Array<Event>, pausedAll: boolean, 
/**
 * "windows", "macos" or "linux".
 */
platform: string, setup: Setup, 
/**
 * Whether the desktop shows tray icons.
 */
tray: boolean, 
/**
 * macOS: whether the Screen Recording permission is given. True elsewhere.
 */
screenAccess: boolean, 
/**
 * Linux on Wayland: how the screen is shared right now. Null elsewhere.
 */
sharing: string | null, sharingTrouble: string | null, version: string, 
/**
 * A newer version that was found.
 */
update: string | null, updating: Step | null, updated: Updated | null, 
/**
 * Something to tell the user at the top of the window.
 */
notice: string | null, };

export type WatchState = { watch: Watch, unseen: boolean, 
/**
 * Milliseconds since 1970.
 */
lastChange: number | null, error: string | null, 
/**
 * True when `error` is no problem, only a window watch whose window is away.
 */
waiting: boolean, };

export type Watch = { id: string, name: string, 
/**
 * The watched area on the whole desktop, in the units of `compare::Rect`.
 */
x: number, y: number, w: number, h: number, intervalMs: number, 
/**
 * Alert when more than this share of the area changes, in percent.
 */
threshold: number, ignoreFaint: boolean, 
/**
 * After an alert, stay quiet for this long. Changes are still recorded.
 */
quietS: number, notify: boolean, enabled: boolean, 
/**
 * Set when the watch follows one window instead of a fixed part of the screen.
 * Then `x` and `y` are unused and `w`, `h` are the picture's size when it was picked.
 */
window?: WindowTarget | null, 
/**
 * When a change counts, and what happens besides the notification.
 */
trigger: Trigger, };

export type WindowTarget = { app: string, title: string, 
/**
 * The watched box inside the window as shares of its width and height,
 * [x, y, width, height] from 0 to 1, so it keeps its place when the window is resized.
 * None watches the whole window.
 */
area: [number, number, number, number] | null, };

export type Trigger = { 
/**
 * The change has to stay for this long before it counts. 0 counts it at once.
 */
holdS: number, colour: ColourRule | null, hours: Hours | null, actions: Array<Action>, };

export type ColourRule = { 
/**
 * False: fires when the area turns to the colour. True: when it turns away from it.
 */
away: boolean, rgb: [number, number, number], 
/**
 * How far a pixel may be from the colour, per channel, and still count as it.
 */
tolerance: number, 
/**
 * The colour has to cover at least this much of the area, in percent.
 */
share: number, };

export type Hours = { 
/**
 * Minutes after midnight, local time. `from` after `to` means through the night.
 */
from: number, to: number, 
/**
 * Monday first. For a night span, the day is the one it started on.
 */
days: [boolean, boolean, boolean, boolean, boolean, boolean, boolean], };

export type Action = { "kind": "web" } & Request | { "kind": "command" } & Run;

export type Request = { url: string, pictures: boolean, method: string, params: Array<Pair>, headers: Array<Pair>, body: Body, };

export type Body = { "kind": "standard" } | { "kind": "none" } | { "kind": "json", text: string, } | { "kind": "form", fields: Array<Pair>, } | { "kind": "multipart", fields: Array<Pair>, before: string, after: string, } | { "kind": "text", text: string, contentType: string, };

export type Pair = { name: string, value: string, 
/**
 * A header whose value is shown as dots in the window once it is saved.
 */
secret?: boolean, };

export type Run = { program: string, 
/**
 * One entry is one argument, whatever it holds.
 */
args: Array<string>, 
/**
 * The folder it runs in. Empty: wherever the app runs.
 */
folder: string, env: Array<Pair>, 
/**
 * Stopped after this many seconds. 0 in an older file means the usual minute.
 */
limitS: number, };

export type Settings = { 
/**
 * Read from the system when shown; kept here only to carry the choice from the window.
 */
autostart: boolean, keepInTray: boolean, notifications: boolean, keepDays: number, folder: string, 
/**
 * Show the web page to the owner's other devices over Tailscale, with notifications there.
 */
remote: boolean, 
/**
 * Look for a newer version on GitHub now and then. Installing is always the user's choice.
 */
updates: boolean, 
/**
 * Let command line tools and agents on this computer use Region Watch (see cli.rs).
 */
cli: boolean, 
/**
 * Folders the pictures went to before `folder`, which still hold changes: cleaned by
 * the keep time like the present one, and forgotten once nothing is left in them.
 */
oldFolders?: Array<string>, };

export type Event = { 
/**
 * Milliseconds since 1970.
 */
time: number, watch: string, name: string, percent: number, before: string, after: string, 
/**
 * The box around what changed: [x, y, width, height] in the picture's pixels.
 */
bbox: [number, number, number, number] | null, w: number, h: number, notified: boolean, 
/**
 * True when the alert was skipped because of the quiet time.
 */
quiet: boolean, 
/**
 * Why the change did not fire, when a condition said no. None when it fired.
 */
skipped?: string | null, };

export type Done = { 
/**
 * When the action ran, milliseconds since 1970.
 */
time: number, 
/**
 * The change it belongs to (its time), so the history can show them together.
 */
change: number, word: string, label: string, ok: boolean, result: string, ms: number, test: boolean, };

export type Setup = { agents: Array<Agent>, 
/**
 * The entry for an agent's settings file, as text.
 */
json: string, note: string | null, };

export type Agent = { name: string, 
/**
 * The command line that adds Region Watch to this agent.
 */
line: string, };

export type Step = { 
/**
 * "downloading", "installing" or "restarting".
 */
stage: string, 
/**
 * Bytes that have come, and how many there will be when the server said so.
 */
done: number, total: number | null, 
/**
 * The line under the bar.
 */
text: string, };

export type Updated = { text: string, ok: boolean, };

export type Tested = { ok: boolean, result: string, ms: number, sent: string, got: string, };

export type ActionHelp = { values: Array<string>, files: Array<string>, requests: Array<Preset>, commands: Array<Preset>, };

export type Preset = { name: string, 
/**
 * What to put in, in a sentence.
 */
note: string, action: Action, };

export type RemoteStatus = { 
/**
 * "missing", "stopped", "failed", "no-https" or "ready".
 */
tailscale: string, why: string, url: string | null, error: string | null, };

export type PairCode = { url: string, 
/**
 * The address as a QR code, an SVG picture as text.
 */
qr: string, 
/**
 * How long the code works, in milliseconds.
 */
left: number, 
/**
 * The watches the browser will see, by id. Null: all of them.
 */
watches: Array<string> | null, };

export type PairState = { left: number | null, wrong: number, devices: Array<Paired>, };

export type Paired = { id: string, name: string, paired: number, seen: number, watches: Array<string> | null, };

export type WindowListed = { id: number, app: string, title: string, w: number, h: number, thumb: string | null, };

export type WindowPicture = { w: number, h: number, preview: string | null, };

export type OnSheet = { x: number, y: number, w: number, h: number, };

export type RegionShown = { picture: string | null, box: [number, number, number, number], };

export type Outline = { 
/**
 * The watch's name, shown on the outline.
 */
name: string, 
/**
 * The name goes above the area; otherwise below.
 */
above: boolean, };

export type WindowPicked = { picture: string, 
/**
 * The box the watch has now, as shares of the window.
 */
area: [number, number, number, number] | null, full?: [number, number, number, number], bounds?: [number, number, number, number], 
/**
 * True when not all of the window can be picked on this sheet.
 */
clipped?: boolean, };

export type PickedArea = { 
/**
 * [x, y, width, height] as shares of the window.
 */
area: [number, number, number, number], };

export type PickedRegion = { x: number, y: number, w: number, h: number, preview: string | null, };
