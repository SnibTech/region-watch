// Written by `cargo test the_types_for_the_other_devices` from the Rust types (src-tauri/src/wire.rs).
// Not to be changed by hand: change the Rust type, then run that test with REGION_WATCH_WRITE_TYPES=1.

export type PageState = { watches: Array<PageWatch>, 
/**
 * Whether this browser has notifications on.
 */
notifications: boolean, now: number, };

export type PageWatch = { id: string, name: string, 
/**
 * Of a window watch, the program whose window it is.
 */
window: string | null, 
/**
 * "watching", "paused", "waiting" or "problem".
 */
status: string, 
/**
 * What is wrong, when something is.
 */
note: string | null, 
/**
 * When it last changed, in milliseconds since 1970.
 */
lastChange: number | null, 
/**
 * How many changes it has.
 */
changes: number, 
/**
 * The kinds of its actions, never what they call.
 */
does: Array<string>, 
/**
 * Whether the watch notifies at all.
 */
alerts: boolean, 
/**
 * Whether it notifies this browser. Null while this browser has no notifications on.
 */
notify: boolean | null, };

export type PageOne = { watch: PageWatch, notifications: boolean, changes: Array<Event>, 
/**
 * Older changes are left.
 */
more: boolean, now: number, };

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

export type PageChange = { watch: string, time: number, };

export type PageDeleted = { deleted: number, notFound: Array<PageChange>, failed: Array<PageChange>, };
