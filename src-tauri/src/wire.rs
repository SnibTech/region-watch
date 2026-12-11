//! What the commands answer the window, the pickers and the outline with, and what the
//! events carry: one type for each, so that the TypeScript of `ui/` can be held to them.
//! `ui/types/rust.ts` is written from these types (and from the ones they are made of in
//! store.rs, trigger.rs, presets.rs and update.rs) by the test `the_types_for_the_window`
//! at the end of this file, which also fails when the file is not what it would write.

use crate::presets::Preset;
use crate::store::{Event, Settings, Watch};
use crate::update::Step;
use serde::Serialize;

/// An answer as it goes over to the page. Before these types the answers were put together
/// by hand as JSON values, whose keys come out in the order of the alphabet and whose `f32`
/// numbers are written as the `f64` they widen to. Going through a JSON value here keeps
/// every answer the same, byte for byte, whatever order a type names its fields in.
#[derive(Clone, Debug, PartialEq)]
pub struct Wire<T>(pub T);

impl<T: Serialize> Serialize for Wire<T> {
    fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        serde_json::to_value(&self.0).map_err(serde::ser::Error::custom)?.serialize(to)
    }
}

/// `get_state`: everything the main window shows.
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub watches: Vec<WatchState>,
    pub settings: Settings,
    /// The last three changes of all watches, the newest first.
    pub recent: Vec<Event>,
    pub paused_all: bool,
    /// "windows", "macos" or "linux".
    pub platform: &'static str,
    pub setup: Setup,
    /// Whether the desktop shows tray icons.
    pub tray: bool,
    /// macOS: whether the Screen Recording permission is given. True elsewhere.
    pub screen_access: bool,
    /// Linux on Wayland: how the screen is shared right now. Null elsewhere.
    pub sharing: Option<&'static str>,
    pub sharing_trouble: Option<String>,
    pub version: String,
    /// A newer version that was found.
    pub update: Option<String>,
    pub updating: Option<Step>,
    pub updated: Option<Updated>,
    /// Something to tell the user at the top of the window.
    pub notice: Option<String>,
}

/// A watch with how it is doing.
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct WatchState {
    pub watch: Watch,
    pub unseen: bool,
    /// Milliseconds since 1970.
    pub last_change: Option<i64>,
    pub error: Option<String>,
    /// True when `error` is no problem, only a window watch whose window is away.
    pub waiting: bool,
}

/// How the update went, said once after the restart.
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Updated {
    pub text: String,
    pub ok: bool,
}

/// What Settings shows for connecting an agent to this copy.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Setup {
    pub agents: Vec<Agent>,
    /// The entry for an agent's settings file, as text.
    pub json: String,
    pub note: Option<&'static str>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Agent {
    pub name: &'static str,
    /// The command line that adds Region Watch to this agent.
    pub line: String,
}

/// `test_action`: how the action went, with what was sent and what came back.
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Tested {
    pub ok: bool,
    pub result: String,
    pub ms: u64,
    pub sent: String,
    pub got: String,
}

/// `action_help`: the values an action can use, and the requests and commands to start from.
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ActionHelp {
    pub values: Vec<&'static str>,
    pub files: Vec<&'static str>,
    pub requests: Vec<Preset>,
    pub commands: Vec<Preset>,
}

/// `remote_status`: Tailscale and the page for other devices.
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct RemoteStatus {
    /// "missing", "stopped", "failed", "no-https" or "ready".
    pub tailscale: &'static str,
    pub why: String,
    pub url: Option<String>,
    pub error: Option<String>,
}

/// `pair_start`: a new code to pair a browser with.
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PairCode {
    pub url: String,
    /// The address as a QR code, an SVG picture as text.
    pub qr: String,
    /// How long the code works, in milliseconds.
    pub left: i64,
    /// The watches the browser will see, by id. Null: all of them.
    pub watches: Option<Vec<String>>,
}

/// `pair_state`: the code that is up, and the paired browsers.
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PairState {
    pub left: Option<i64>,
    pub wrong: usize,
    pub devices: Vec<Paired>,
}

#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Paired {
    pub id: String,
    pub name: String,
    pub paired: i64,
    pub seen: i64,
    pub watches: Option<Vec<String>>,
}

/// `list_windows`: a window that can be watched, with a small picture of it.
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct WindowListed {
    pub id: u32,
    pub app: String,
    pub title: String,
    pub w: u32,
    pub h: u32,
    pub thumb: Option<String>,
}

/// `window_preview` and `window_look`: a window's picture and its size.
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct WindowPicture {
    pub w: u32,
    pub h: u32,
    pub preview: Option<String>,
}

/// `picker_current`: the region a watch has now, in the pixels of the sheet that asks.
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct OnSheet {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// `show_region` where no outline can be drawn on the screen: a picture of the screen and
/// the area on it, [x, y, width, height] as shares of the picture.
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct RegionShown {
    pub picture: Option<String>,
    #[serde(rename = "box")]
    pub area: [f64; 4],
}

/// What an outline window is told when it is made (`window.OUTLINE`).
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Outline {
    /// The watch's name, shown on the outline.
    pub name: String,
    /// The name goes above the area; otherwise below.
    pub above: bool,
}

/// `picker_window`: the window a part is picked of. `full` is the whole window and `bounds`
/// the part of it that can be picked, both in the pixels of the sheet that asks; the large
/// picture gets neither.
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct WindowPicked {
    pub picture: String,
    /// The box the watch has now, as shares of the window.
    pub area: Option<[f32; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub full: Option<[f64; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub bounds: Option<[f64; 4]>,
    /// True when not all of the window can be picked on this sheet.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub clipped: Option<bool>,
}

/// The event "picked": how a pick ended. `pick` is the number the page gave when it asked
/// for the picker. `region` is a part of the screen, `area` a part of the watched window as
/// shares of it, [x, y, width, height]; both null when the pick was given up.
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Picked {
    pub pick: u64,
    pub region: Option<PickedRegion>,
    pub area: Option<[f32; 4]>,
}

/// A part of the screen that was picked, in the units of a region, with its picture.
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PickedRegion {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub preview: Option<String>,
}

// ---------- the page for other devices (src-tauri/remote) ----------
//
// What the little web server answers that page with. These are put into a JSON value
// where they are sent (web.rs), as before, so the bytes are the ones they always were.
// `remote/types/api.ts` is written from them by the test `the_types_for_the_other_devices`.

/// One watch as the page shows it.
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PageWatch {
    pub id: String,
    pub name: String,
    /// Of a window watch, the program whose window it is.
    pub window: Option<String>,
    /// "watching", "paused", "waiting" or "problem".
    pub status: &'static str,
    /// What is wrong, when something is.
    pub note: Option<String>,
    /// When it last changed, in milliseconds since 1970.
    pub last_change: Option<i64>,
    /// How many changes it has.
    pub changes: usize,
    /// The kinds of its actions, never what they call.
    pub does: Vec<&'static str>,
    /// Whether the watch notifies at all.
    pub alerts: bool,
    /// Whether it notifies this browser. Null while this browser has no notifications on.
    pub notify: Option<bool>,
}

/// `api/state`: the front page.
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PageState {
    pub watches: Vec<PageWatch>,
    /// Whether this browser has notifications on.
    pub notifications: bool,
    pub now: i64,
}

/// `api/watch/<id>`: one watch and a page of its changes, the newest first.
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PageOne {
    pub watch: PageWatch,
    pub notifications: bool,
    pub changes: Vec<Event>,
    /// Older changes are left.
    pub more: bool,
    pub now: i64,
}

/// A change, named by its watch and its time.
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PageChange {
    pub watch: String,
    pub time: i64,
}

/// `api/delete`: what became of the changes that were to be deleted.
#[derive(Serialize, Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PageDeleted {
    pub deleted: usize,
    pub not_found: Vec<PageChange>,
    pub failed: Vec<PageChange>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trigger::{Action, Run};
    use ts_rs::TS;

    fn bytes<T: Serialize>(answer: T) -> String {
        serde_json::to_string(&Wire(answer)).unwrap()
    }

    fn watch() -> Watch {
        Watch {
            id: "w1".into(),
            name: "Build".into(),
            x: -20,
            y: 40,
            w: 300,
            h: 200,
            interval_ms: 1000,
            threshold: 0.1,
            ignore_faint: true,
            quiet_s: 30,
            notify: true,
            enabled: true,
            window: Some(crate::store::WindowTarget { app: "Editor".into(), title: "main.rs".into(), area: Some([0.25, 0.5, 0.3, 0.2]) }),
            trigger: crate::trigger::Trigger::default(),
        }
    }

    /// Every answer is the bytes it was while it was still put together by hand: recorded
    /// from that code at 3f22f14, with these same values. The page reads no order of keys,
    /// but nothing else may change either: a name, a null against a missing key, how a
    /// number is written.
    #[test]
    fn every_answer_is_the_bytes_it_was() {
        let settings = Settings { autostart: true, keep_in_tray: true, notifications: false, keep_days: 14, folder: "C:\\Pictures".into(), remote: false, updates: true, cli: false, old_folders: Vec::new() };
        let event = Event { time: 1_700_000_000_000, watch: "w1".into(), name: "Build".into(), percent: 12.5, before: "b.png".into(), after: "a.png".into(), bbox: Some([1, 2, 30, 40]), w: 300, h: 200, notified: true, quiet: false, skipped: None };
        let state = State {
            watches: vec![WatchState { watch: watch(), unseen: true, last_change: Some(1_700_000_000_000), error: None, waiting: false }],
            settings,
            recent: vec![event],
            paused_all: false,
            platform: "windows",
            setup: Setup { agents: vec![Agent { name: "Claude Code", line: "claude mcp add".into() }], json: "{}".into(), note: None },
            tray: true,
            screen_access: true,
            sharing: None,
            sharing_trouble: None,
            version: "0.6.3".into(),
            update: Some("0.6.4".into()),
            updating: Some(Step { stage: "downloading", done: 10, total: Some(20), text: "Downloading".into() }),
            updated: Some(Updated { text: "Updated".into(), ok: true }),
            notice: None,
        };
        assert_eq!(bytes(state), RECORDED[0]);
        assert_eq!(bytes(Tested { ok: true, result: "200 OK".into(), ms: 31, sent: "POST".into(), got: "ok".into() }), RECORDED[1]);
        let preset = Preset { name: "Run", note: "A program.", action: Action::Command(Run { program: "echo".into(), args: vec!["hi".into()], folder: String::new(), env: Vec::new(), limit_s: 30 }) };
        assert_eq!(bytes(ActionHelp { values: vec!["time"], files: vec!["before"], requests: Vec::new(), commands: vec![preset] }), RECORDED[2]);
        assert_eq!(bytes(RemoteStatus { tailscale: "ready", why: String::new(), url: Some("https://pc.example.ts.net".into()), error: None }), RECORDED[3]);
        assert_eq!(bytes(PairCode { url: "https://pc.example.ts.net/#pair=abc".into(), qr: "<svg/>".into(), left: 600_000, watches: Some(vec!["w1".into()]) }), RECORDED[4]);
        assert_eq!(bytes(PairState { left: None, wrong: 2, devices: vec![Paired { id: "d1".into(), name: "Phone".into(), paired: 5, seen: 6, watches: None }] }), RECORDED[5]);
        assert_eq!(bytes(vec![WindowListed { id: 7, app: "Editor".into(), title: "main.rs".into(), w: 800, h: 600, thumb: None }]), RECORDED[6]);
        assert_eq!(bytes(WindowPicture { w: 800, h: 600, preview: Some("data:image/png;base64,AA==".into()) }), RECORDED[7]);
        assert_eq!(bytes(OnSheet { x: 10.0, y: -4.0, w: 300.0, h: 200.0 }), RECORDED[8]);
        assert_eq!(bytes(RegionShown { picture: None, area: [0.1, 0.25, 0.5, 0.125] }), RECORDED[9]);
        assert_eq!(bytes(Outline { name: "Build".into(), above: true }), RECORDED[10]);
        assert_eq!(bytes(WindowPicked { picture: "data:,".into(), area: None, full: None, bounds: None, clipped: None }), RECORDED[11]);
        assert_eq!(bytes(WindowPicked { picture: "data:,".into(), area: Some([0.1, 0.2, 0.3, 0.4]), full: Some([0.0, 10.5, 640.0, 480.0]), bounds: Some([0.0, 10.5, 600.0, 480.0]), clipped: Some(true) }), RECORDED[12]);
        // "picked" was three shapes (a region, an area, null) until it got the pick's number
        // at 0.6.4: these three are the new shape, written down when it was made
        assert_eq!(bytes(Picked { pick: 7, region: None, area: Some([0.25, 0.5, 0.5, 0.1]) }), RECORDED[13]);
        assert_eq!(bytes(Picked { pick: 7, region: Some(PickedRegion { x: -20, y: 40, w: 300, h: 200, preview: None }), area: None }), RECORDED[14]);
        assert_eq!(bytes(Picked { pick: 7, region: None, area: None }), RECORDED[15]);
    }

    /// `ui/types/rust.ts`, as it is written from the types: every type the window is sent
    /// or sends. A whole number of 64 bits is a `number` there: the times, in milliseconds,
    /// stay far below where a JavaScript number stops being exact.
    fn typescript() -> String {
        let cfg = ts_rs::Config::new().with_large_int("number");
        macro_rules! all {
            ($($t:ty),* $(,)?) => { vec![$(<$t as TS>::decl(&cfg)),*] };
        }
        use crate::trigger::{Body, ColourRule, Done, Hours, Pair, Request, Trigger};
        let types = all![
            State, WatchState, Watch, crate::store::WindowTarget, Trigger, ColourRule, Hours, Action, Request, Body, Pair, Run, Settings, Event, Done, Setup, Agent, Step, Updated, Tested, ActionHelp, Preset,
            RemoteStatus, PairCode, PairState, Paired, WindowListed, WindowPicture, OnSheet, RegionShown, Outline, WindowPicked, Picked, PickedRegion,
        ];
        let mut text = String::from("// Written by `cargo test the_types_for_the_window` from the Rust types (src-tauri/src/wire.rs).\n// Not to be changed by hand: change the Rust type, then run that test with REGION_WATCH_WRITE_TYPES=1.\n");
        for decl in types {
            text += "\nexport ";
            text += &decl;
            text += "\n";
        }
        text
    }

    /// The committed file is what the types say. With REGION_WATCH_WRITE_TYPES set the file
    /// is written instead, which is how it is brought up to date after a type changed.
    #[test]
    fn the_types_for_the_window() {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/types/rust.ts");
        let now = typescript();
        if std::env::var_os("REGION_WATCH_WRITE_TYPES").is_some() {
            std::fs::write(&file, &now).unwrap();
        }
        let kept = std::fs::read_to_string(&file).unwrap_or_default().replace("\r\n", "\n");
        assert!(kept == now, "ui/types/rust.ts is not what the Rust types say. Run: REGION_WATCH_WRITE_TYPES=1 cargo test the_types_for_the_window");
    }

    /// The page for other devices is answered with the same bytes as when its answers were
    /// put together by hand, which is how they are written out here once more.
    #[test]
    fn the_other_devices_are_answered_with_the_bytes_they_were() {
        use serde_json::json;
        let event = Event { time: 1_700_000_000_000, watch: "w1".into(), name: "Build".into(), percent: 0.3, before: "b.png".into(), after: "a.png".into(), bbox: None, w: 300, h: 200, notified: true, quiet: false, skipped: Some("quiet".into()) };
        let watch = |notify: Option<bool>, note: Option<&str>| PageWatch {
            id: "w1".into(),
            name: "Build".into(),
            window: note.map(|_| "zenity".to_string()),
            status: "problem",
            note: note.map(String::from),
            last_change: note.map(|_| 1_700_000_000_000),
            changes: 3,
            does: vec!["Web request", "Command"],
            alerts: true,
            notify,
        };
        let by_hand = |w: &PageWatch| json!({ "id": w.id, "name": w.name, "window": w.window, "status": w.status, "note": w.note, "lastChange": w.last_change, "changes": w.changes, "does": w.does, "alerts": w.alerts, "notify": w.notify });
        for w in [watch(None, None), watch(Some(false), Some("The window is closed."))] {
            let now = json!(PageState { watches: vec![w.clone()], notifications: true, now: 5 }).to_string();
            assert_eq!(now, json!({ "watches": [by_hand(&w)], "notifications": true, "now": 5 }).to_string());
            let now = json!(PageOne { watch: w.clone(), notifications: false, changes: vec![event.clone()], more: true, now: 5 }).to_string();
            assert_eq!(now, json!({ "watch": by_hand(&w), "notifications": false, "changes": [event], "more": true, "now": 5 }).to_string());
        }
        let gone = |watch: &str, time: i64| PageChange { watch: watch.into(), time };
        let now = json!(PageDeleted { deleted: 2, not_found: vec![gone("w1", 7)], failed: Vec::new() }).to_string();
        assert_eq!(now, json!({ "deleted": 2, "notFound": [json!({ "watch": "w1", "time": 7 })], "failed": [] }).to_string());
    }

    /// `remote/types/api.ts`, written from the types the page for other devices is answered with.
    fn typescript_for_the_page() -> String {
        let cfg = ts_rs::Config::new().with_large_int("number");
        macro_rules! all {
            ($($t:ty),* $(,)?) => { vec![$(<$t as TS>::decl(&cfg)),*] };
        }
        let types = all![PageState, PageWatch, PageOne, Event, PageChange, PageDeleted];
        let mut text = String::from("// Written by `cargo test the_types_for_the_other_devices` from the Rust types (src-tauri/src/wire.rs).\n// Not to be changed by hand: change the Rust type, then run that test with REGION_WATCH_WRITE_TYPES=1.\n");
        for decl in types {
            text += "\nexport ";
            text += &decl;
            text += "\n";
        }
        text
    }

    /// As `the_types_for_the_window`, for the page for other devices.
    #[test]
    fn the_types_for_the_other_devices() {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("remote/types/api.ts");
        let now = typescript_for_the_page();
        if std::env::var_os("REGION_WATCH_WRITE_TYPES").is_some() {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, &now).unwrap();
        }
        let kept = std::fs::read_to_string(&file).unwrap_or_default().replace("\r\n", "\n");
        assert!(kept == now, "remote/types/api.ts is not what the Rust types say. Run: REGION_WATCH_WRITE_TYPES=1 cargo test the_types_for_the_other_devices");
    }

    const RECORDED: [&str; 16] = include!("wire_recorded.in");
}
