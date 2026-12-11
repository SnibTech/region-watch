// Every command the pages can ask of the app, with what it takes and what it answers, and
// every event the app sends. Written by hand next to the Rust commands (src-tauri/src/main.rs);
// the types of what travels come from ./rust.ts, which is written from the Rust types.
// The Rust test `the_command_list_for_the_pages_is_the_apps` holds the names and the names of
// what each takes to the Rust side. One command a line, in this form, for that test.
//
// A command whose Rust side returns `Result<T, String>` answers `T` here and rejects with
// the sentence to show. `Option<T>` is `T | null`.
import type {
  ActionHelp, Done, Event, OnSheet, PairCode, PairState, Picked, RegionShown, RemoteStatus, Settings, State, Step, Tested, Watch, WindowListed,
  WindowPicked, WindowPicture,
} from './rust.ts';

type Share = [number, number, number, number];

export interface Commands {
  get_state: { args: undefined; result: State };
  hide_region: { args: undefined; result: null };
  action_warnings: { args: { watch: Watch }; result: (string | null)[] };
  dismiss_notice: { args: undefined; result: null };
  dismiss_updated: { args: undefined; result: null };
  save_watch: { args: { watch: Watch }; result: string };
  delete_watch: { args: { id: string }; result: null };
  set_enabled: { args: { id: string; enabled: boolean }; result: null };
  set_paused_all: { args: { paused: boolean }; result: null };
  history: { args: { id: string }; result: Event[] };
  trigger_log: { args: { id: string }; result: Done[] };
  test_action: { args: { watch: Watch; index: number }; result: Tested };
  picker_current: { args: undefined; result: OnSheet | null };
  picker_changing: { args: undefined; result: boolean };
  show_region: { args: { watch: Watch }; result: RegionShown | null };
  window_look: { args: { app: string; title: string }; result: WindowPicture };
  action_help: { args: undefined; result: ActionHelp };
  choose_path: { args: { folder: boolean }; result: string | null };
  picture: { args: { path: string }; result: string };
  save_settings: { args: { settings: Settings }; result: null };
  remote_status: { args: undefined; result: RemoteStatus };
  remote_test: { args: undefined; result: number };
  pair_start: { args: { watches: string[] | null }; result: PairCode };
  pair_stop: { args: undefined; result: null };
  pair_access: { args: { id: string; watches: string[] | null }; result: boolean };
  pair_state: { args: undefined; result: PairState };
  pair_forget: { args: { id: string | null }; result: null };
  check_update: { args: undefined; result: string | null };
  install_update: { args: undefined; result: null };
  choose_folder: { args: undefined; result: string | null };
  open_folder: { args: { id: string | null }; result: null };
  open_settings_folder: { args: undefined; result: null };
  open_site: { args: undefined; result: null };
  share_again: { args: undefined; result: null };
  picker_backdrop: { args: undefined; result: string | null };
  delete_changes: { args: { id: string; times: number[] }; result: number };
  clear_history: { args: { id: string }; result: number };
  request_screen_access: { args: undefined; result: boolean };
  list_windows: { args: undefined; result: WindowListed[] };
  window_preview: { args: { id: number }; result: WindowPicture };
  start_picker: { args: { current: [number, number, number, number] | null; pick: number }; result: null };
  start_window_picker: { args: { name: string; title: string; area: Share | null; large: boolean; pick: number }; result: null };
  picker_window: { args: undefined; result: WindowPicked | null };
  picker_done_window: { args: { area: Share }; result: null };
  picker_done: { args: { x: number; y: number; w: number; h: number }; result: null };
  picker_cancel: { args: { pick: number | null }; result: null };
}

/// What each event carries. "picker-took" goes from one picker sheet to the others and
/// names the sheet a box was started on.
export interface Events {
  state: null;
  picked: Picked;
  outline: boolean;
  updating: Step | null;
  'picker-took': string;
}

/// What a command is called with besides its name: nothing, or its arguments.
export type Args<K extends keyof Commands> = Commands[K]['args'] extends undefined ? [] : [args: Commands[K]['args']];

/// The part of Tauri's global (`withGlobalTauri`) the pages use, held to the lists above.
export interface Tauri {
  core: {
    invoke: <K extends keyof Commands>(command: K, ...args: Args<K>) => Promise<Commands[K]['result']>;
  };
  event: {
    listen: <K extends keyof Events>(event: K, handler: (event: { payload: Events[K] }) => void) => Promise<() => void>;
    emit: <K extends keyof Events>(event: K, payload: Events[K]) => Promise<void>;
  };
}

declare global {
  interface Window {
    __TAURI__: Tauri;
  }
}
