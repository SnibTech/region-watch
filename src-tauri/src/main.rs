#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod access;
mod cli;
mod compare;
mod fill;
mod mcp;
mod setup;
mod presets;
mod net;
mod pair;
#[cfg(target_os = "linux")]
mod wayland;
mod proc;
mod push;
mod store;
mod tailnet;
mod trigger;
mod update;
mod web;
mod wire;
use wire::Wire;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use base64::Engine as _;
use compare::Rect;
use image::RgbaImage;
use store::{now_ms, Config, Event, Settings, Watch};
use tauri::menu::{CheckMenuItem, CheckMenuItemBuilder, MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent, Wry};
#[cfg(not(target_os = "macos"))]
use tauri::{PhysicalPosition, PhysicalSize};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_dialog::DialogExt as _;
#[cfg(not(target_os = "linux"))]
use tauri_plugin_notification::NotificationExt as _;
use tauri_plugin_opener::OpenerExt as _;

/// Pixels that moved by this much or less are noise when "ignore faint differences" is on.
const FAINT: u8 = 24;
/// While a change is still moving, look again this soon, so the alert is not a whole interval late.
const SETTLE: Duration = Duration::from_millis(400);

#[derive(Default, Clone)]
struct Status {
    unseen: bool,
    last_change: Option<i64>,
    error: Option<String>,
    /// True when `error` is no problem, only a window watch whose window is away.
    waiting: bool,
}

struct Shared {
    config_file: PathBuf,
    config: Mutex<Config>,
    status: Mutex<HashMap<String, Status>>,
    /// Watches whose baseline must be taken again (edited, or their region moved).
    resets: Mutex<HashSet<String>>,
    /// Until when something of this app lies over the screen (a picker sheet, the outline
    /// of a region): no look at a part of the screen is taken meanwhile, so none of it is
    /// ever in a picture or counted as a change.
    covered: Mutex<Option<Instant>>,
    paused_all: AtomicBool,
    /// Notifications in browsers on other devices.
    push: push::Push,
    /// Which browsers may open the page for other devices.
    pairing: pair::Pairing,
    /// The web page for other devices, while it is switched on and running.
    web: Mutex<Option<web::Web>>,
    /// The page on the tailnet: the `tailscale serve` command that holds it there. It
    /// ends with this app, however the app ends.
    serving: Mutex<Option<tailnet::Serving>>,
    remote: Mutex<Remote>,
    /// Watches whose actions are running right now. A watch runs one batch at a time.
    acting: Mutex<HashSet<String>>,
    /// Held while the page for other devices is switched on or off, with the setting itself:
    /// the start-up and a click in Settings take turns and each sees what the other left.
    switching: Mutex<()>,
    /// Something the user has to be told once, shown at the top of the window until dismissed.
    notice: Mutex<Option<String>>,
    /// Set when the settings file was there but could not be opened: nothing is saved then.
    read_only: AtomicBool,
    /// Set when the page for other devices changed something the window shows.
    stale: AtomicBool,
    /// When the page for other devices deleted changes lately, for each paired browser.
    page_deletes: Mutex<std::collections::HashMap<String, std::collections::VecDeque<Instant>>>,
    /// The channel of the command line, while its switch in Settings is on.
    cli: Mutex<Option<cli::Server>>,
}

/// The app as the command line reaches it.
struct ForCli(AppHandle, App);

impl cli::Host for ForCli {
    fn version(&self) -> String {
        self.0.package_info().version.to_string()
    }
    fn paused_all(&self) -> bool {
        self.1.paused_all.load(Ordering::Relaxed)
    }
    fn config(&self) -> Config {
        self.1.config.held().clone()
    }
    /// The same windows, found the same way, as the list in the window; no pictures.
    fn windows(&self) -> Result<Vec<cli::Open>, String> {
        #[cfg(target_os = "linux")]
        if wayland::active() {
            return Err(wayland::WINDOWS.into());
        }
        if !access::allowed() {
            return Err(access::DENIED.into());
        }
        Ok(compare::windows()?.into_iter().map(|w| cli::Open { id: w.id, app: w.app, title: w.title, w: w.picture.width(), h: w.picture.height() }).collect())
    }
    fn change(&self, step: &mut dyn FnMut(&mut Config) -> Result<Option<String>, String>) -> Result<(), String> {
        let again = step(&mut self.1.config.held())?;
        if let Some(id) = again {
            self.1.resets.held().insert(id);
        }
        self.1.save()?;
        let _ = self.0.emit("state", ());
        Ok(())
    }
    fn trouble(&self, why: String) {
        *self.1.notice.held() = Some(why);
        let _ = self.0.emit("state", ());
    }
    fn seeing(&self, id: &str) -> Option<(String, bool)> {
        let status = self.1.status.held();
        let s = status.get(id)?;
        Some((s.error.clone()?, s.waiting))
    }
}

/// Opens or closes the command line's channel. Asked for again when it is already so, nothing happens.
fn set_cli(app: &AppHandle, shared: &App, on: bool) -> Result<(), String> {
    let mut server = shared.cli.held();
    if !on {
        *server = None;
    } else if server.is_none() {
        *server = Some(cli::Server::start(Arc::new(ForCli(app.clone(), shared.clone())))?);
    }
    Ok(())
}

/// How the page for other devices is doing: its address on the tailnet, or why it is not up.
#[derive(Default, Clone)]
struct Remote {
    url: Option<String>,
    error: Option<String>,
}

type App = Arc<Shared>;

/// Taking a lock that is still good after a thread panicked while holding it. What the locks
/// guard here is plain data that is whole after every single step, so one thread's accident
/// must not take every later look, save and click down with it.
pub(crate) trait Held<T> {
    fn held(&self) -> MutexGuard<'_, T>;
}

impl<T> Held<T> for Mutex<T> {
    fn held(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}
struct PauseItem(CheckMenuItem<Wry>);

impl Shared {
    fn folder(&self) -> PathBuf {
        PathBuf::from(&self.config.held().settings.folder)
    }
    /// Takes changes out of a watch's history, all of them when `times` is none, and says
    /// how many went. What the window and the page show as the watch's last change follows.
    fn delete_changes(&self, id: &str, times: Option<&[i64]>) -> Result<usize, String> {
        if !web::plain(id) {
            return Err("There is no such watch.".into());
        }
        let dir = self.folder().join(id);
        let gone = match times {
            Some(times) => store::delete_events(&dir, times),
            None => store::clear_events(&dir),
        }
        .map_err(|e| format!("Could not delete: {e}"))?;
        if gone > 0 {
            // read while the status is held: a change recorded just now sets its own time
            // after this, and is not put back to an older one
            let mut status = self.status.held();
            let newest = store::read_events(&dir, 1).first().map(|e| e.time);
            if let Some(s) = status.get_mut(id) {
                if s.last_change.is_some() {
                    s.last_change = newest;
                }
                if newest.is_none() {
                    s.unseen = false;
                }
            }
        }
        Ok(gone)
    }
    fn save(&self) -> Result<(), String> {
        if self.read_only.load(Ordering::Relaxed) {
            return Err("Nothing is saved: the settings file could not be opened when Region Watch started. Close whatever is using it, then quit and open Region Watch again.".into());
        }
        store::save_config(&self.config_file, &self.config.held())
    }
}

// ---------- the watching loop ----------

/// Where a change that counts is told: on this desktop, and on the phone page's browsers.
/// Both follow the watch's own "Show a notification". "Desktop notifications" in Settings
/// is about this desktop only: the phone follows the page's own switch instead.
fn tells(counts: bool, watch_notifies: bool, desktop: bool, remote: bool) -> (bool, bool) {
    let told = counts && watch_notifies;
    (told && desktop, told && remote)
}

#[derive(Default)]
struct Local {
    baseline: Option<RgbaImage>,
    pending: Option<RgbaImage>,
    next_due: Option<Instant>,
    /// What is known of the watched window from the last look.
    window: compare::Seen,
    /// Since when the picture has been different from the baseline without a break.
    changed_since: Option<Instant>,
    /// The app's own window lay on the area at the last turn.
    under_own: bool,
    /// The last change could not be saved: said in the watch's row until one is saved again.
    unsaved: Option<String>,
    /// The size the picture had at the last look, when that was not the baseline's size.
    other_size: Option<(u32, u32)>,
}

/// A picture came in a size that is not the baseline's (the watched window was resized, or
/// is on its way to being minimised or full screen). Is it the new baseline? Only when the
/// look before it had this very size too: one picture caught on the way from one size to
/// another replaces nothing, and the baseline from before goes on counting.
fn new_size_holds(seen: &mut Option<(u32, u32)>, size: (u32, u32)) -> bool {
    seen.replace(size) == Some(size)
}

/// What limits a watch's alerts. Kept apart from `Local`, which starts over whenever the
/// watch is saved, paused or loses its window: the quiet time and the hourly limit must
/// not start over with it. (They do start over when the app is restarted.)
#[derive(Default)]
struct Alerts {
    last: Option<Instant>,
    /// When the watch's actions fired, for the hourly limit.
    fired: trigger::Fired,
    /// Changes recorded since the folder was last cleaned up.
    recorded: u32,
}

/// After this many changes of one watch the clean-up runs without waiting for the hour, so
/// a watch that records all the time stays near its limits.
const SWEEP_AFTER: u32 = 200;

/// Runs `step` and, if it panics, comes back with what the panic said instead of taking
/// the thread down.
fn guarded<T>(step: impl FnOnce() -> T) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(step)).map_err(|panic| {
        let said = panic.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| panic.downcast_ref::<String>().cloned());
        said.unwrap_or_else(|| "no reason given".into())
    })
}

/// What a watch says while this app's own window lies on its area.
const UNDER_OWN: &str = "Covered by the Region Watch window. Watching goes on when it is out of the way.";
/// How often the engine asks where the app's own window is.
const OWN_EVERY: Duration = Duration::from_millis(300);

/// The parts of the screen that are being watched.
fn areas(cfg: &store::Config) -> Vec<Rect> {
    cfg.watches.iter().filter(|w| w.enabled && w.window.is_none()).map(|w| Rect { x: w.x, y: w.y, w: w.w, h: w.h }).collect()
}

/// Where this app's main window is, in the units of a region, when it can be lying on one.
/// Windows: wherever it shows (whether it is on top there is asked per area, see
/// `own_on_top`). macOS and X11: only while it is the window in front, since a window
/// behind others covers nothing and must not stop a watch. Wayland tells a program
/// neither where its window is nor what is above it: nothing there.
fn own_window(app: &AppHandle, areas: &[Rect]) -> Option<Rect> {
    #[cfg(target_os = "linux")]
    if wayland::active() {
        return None;
    }
    let w = app.get_webview_window("main")?;
    if !w.is_visible().unwrap_or(false) || w.is_minimized().unwrap_or(false) {
        return None;
    }
    let focused = w.is_focused().unwrap_or(false);
    if !cfg!(any(windows, target_os = "macos")) && !focused {
        return None;
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
        let hwnd = w.hwnd().ok()?.0 as windows_sys::Win32::Foundation::HWND;
        // A window on another virtual desktop is "cloaked": it is there, and covers nothing.
        let mut cloaked = 0u32;
        // SAFETY: the window is this app's own, and each buffer is as large as it is said to be
        unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&mut cloaked as *mut u32).cast(), 4) };
        if cloaked != 0 {
            return None;
        }
        // What shows of the window, without the unseen border it is resized by.
        let mut seen = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        // SAFETY: as above
        let found = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS as u32, (&mut seen as *mut RECT).cast(), std::mem::size_of::<RECT>() as u32) };
        if found == 0 && seen.right > seen.left && seen.bottom > seen.top {
            return Some(Rect { x: seen.left, y: seen.top, w: (seen.right - seen.left) as u32, h: (seen.bottom - seen.top) as u32 });
        }
    }
    let (at, size) = (w.outer_position().ok()?, w.outer_size().ok()?);
    if cfg!(target_os = "macos") {
        // a region is kept in points there (see `Rect`)
        let scale = w.scale_factor().ok()?;
        let (at, size) = (at.to_logical::<f64>(scale), size.to_logical::<f64>(scale));
        let place = with_shadow(Rect { x: at.x.floor() as i32, y: at.y.floor() as i32, w: size.width.ceil() as u32, h: size.height.ceil() as u32 });
        // Without the keyboard it can still be the window in front (just back on its
        // desktop). Listing the windows costs something, so only when it lies on an area.
        #[cfg(target_os = "macos")]
        let in_front = focused || (areas.iter().any(|a| overlap(&place, a).is_some()) && compare::own_in_front());
        #[cfg(not(target_os = "macos"))]
        let in_front = focused;
        return in_front.then_some(place);
    }
    let _ = areas;
    Some(if cfg!(windows) { Rect { x: at.x, y: at.y, w: size.width, h: size.height } } else { with_shadow(Rect { x: at.x, y: at.y, w: size.width, h: size.height }) })
}

/// A window with the shadow the desktop draws around it, which darkens what lies next to
/// the window and would be recorded as a change: about 30 at the sides and above, more
/// below (measured on macOS). Windows needs none: there the question is what is on top.
fn with_shadow(r: Rect) -> Rect {
    const SIDE: u32 = 32;
    const BELOW: u32 = 52;
    Rect { x: r.x.saturating_sub(SIDE as i32), y: r.y.saturating_sub(SIDE as i32), w: r.w.saturating_add(2 * SIDE), h: r.h.saturating_add(SIDE + BELOW) }
}

/// The part two rectangles share, if any.
fn overlap(a: &Rect, b: &Rect) -> Option<Rect> {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let right = (a.x as i64 + a.w as i64).min(b.x as i64 + b.w as i64);
    let bottom = (a.y as i64 + a.h as i64).min(b.y as i64 + b.h as i64);
    (right > x as i64 && bottom > y as i64).then(|| Rect { x, y, w: (right - x as i64) as u32, h: (bottom - y as i64) as u32 })
}

/// Of `screens`, the one most of `window` is on, and the part of the window that is on it.
/// None when the window is on no screen at all.
fn most_on(window: &Rect, screens: &[Rect]) -> Option<(usize, Rect)> {
    screens.iter().enumerate().filter_map(|(i, s)| overlap(window, s).map(|part| (i, part))).max_by_key(|(_, part)| part.w as u64 * part.h as u64)
}

/// A rectangle in the units of a region as [left, top, width, height] in the pixels of a
/// sheet that starts at (`ox`, `oy`) and has `scale` pixels to a unit.
fn on_sheet(r: &Rect, ox: f64, oy: f64, scale: f64) -> [f64; 4] {
    [(r.x as f64 - ox) * scale, (r.y as f64 - oy) * scale, r.w as f64 * scale, r.h as f64 * scale]
}

/// A box inside a window as shares of its width and height, as the picker hands it in:
/// brought inside the window, and None when nothing of it is left or it is no number.
fn share_within(area: [f32; 4]) -> Option<[f32; 4]> {
    if area.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let (left, top) = (area[0].clamp(0.0, 1.0), area[1].clamp(0.0, 1.0));
    let (right, bottom) = ((area[0] + area[2]).clamp(0.0, 1.0), (area[1] + area[3]).clamp(0.0, 1.0));
    (right - left > 0.0005 && bottom - top > 0.0005).then_some([left, top, right - left, bottom - top])
}

/// Whether a window of this app is what shows somewhere in `part` of the screen. Windows
/// can say which window is on top at a point, so a Region Watch window lying under other
/// windows stops nothing; a grid of points is asked. Elsewhere `own_window` has answered
/// that already, as well as it can be known.
#[cfg(windows)]
fn own_on_top(part: &Rect) -> bool {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, GetWindowThreadProcessId, WindowFromPoint, GA_ROOT};
    const STEPS: i32 = 4;
    let me = std::process::id();
    (0..=STEPS).any(|i| {
        (0..=STEPS).any(|j| {
            let x = part.x + ((part.w as i64 - 1) * i as i64 / STEPS as i64) as i32;
            let y = part.y + ((part.h as i64 - 1) * j as i64 / STEPS as i64) as i32;
            let mut pid = 0u32;
            // The page of a window is drawn by a child window of another process (the web
            // view), so it is the window at the top of its family that is asked about.
            // SAFETY: plain calls; a null window gives thread 0 and leaves `pid` at 0
            unsafe { GetWindowThreadProcessId(GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT), &mut pid) };
            pid == me
        })
    })
}

#[cfg(not(windows))]
fn own_on_top(_part: &Rect) -> bool {
    true
}

/// How long to leave a watch alone after looking at it went wrong.
const AFTER_TROUBLE: Duration = Duration::from_secs(5);

fn engine(app: AppHandle, shared: App) {
    let mut local: HashMap<String, Local> = HashMap::new();
    let mut alerts: HashMap<String, Alerts> = HashMap::new();
    let mut next_sweep = Instant::now();
    let mut allowed = (access::allowed(), Instant::now());
    let mut own: (Option<Rect>, Instant) = (own_window(&app, &areas(&shared.config.held())), Instant::now()); // known before the first look
    loop {
        std::thread::sleep(Duration::from_millis(100));
        let cfg = shared.config.held().clone();
        let folder = PathBuf::from(&cfg.settings.folder);
        if Instant::now() >= next_sweep {
            store::sweep(&folder, cfg.settings.keep_days);
            // the folders the pictures went to before, too
            let mut old = cfg.settings.old_folders.clone();
            if store::sweep_old(&mut old, cfg.settings.keep_days) {
                // only what was cleaned is taken off: a folder left meanwhile stays on
                shared.config.held().settings.old_folders.retain(|f| old.contains(f) || !cfg.settings.old_folders.contains(f));
                let _ = shared.save();
            }
            next_sweep = Instant::now() + Duration::from_secs(3600);
        }
        for id in shared.resets.held().drain() {
            local.remove(&id);
        }
        if shared.stale.swap(false, Ordering::Relaxed) {
            let _ = app.emit("state", ());
        }
        alerts.retain(|id, _| cfg.watches.iter().any(|w| &w.id == id));
        let paused = shared.paused_all.load(Ordering::Relaxed);
        local.retain(|id, _| !paused && cfg.watches.iter().any(|w| &w.id == id && w.enabled));
        // a watch that is not watching is not "covered": the note goes with the watching
        for w in cfg.watches.iter().filter(|w| paused || !w.enabled) {
            let noted = shared.status.held().get(&w.id).is_some_and(|s| s.error.as_deref() == Some(UNDER_OWN));
            if noted {
                set_status(&app, &shared, &w.id, None, false);
            }
        }
        // Wayland: the screen share stays open only while a watch of a part of the screen runs.
        #[cfg(target_os = "linux")]
        if wayland::active() {
            wayland::wanted(!paused && cfg.watches.iter().any(|w| w.enabled && w.window.is_none()));
        }
        if paused {
            continue;
        }
        // Without the permission macOS hands back the wallpaper, not an error, so say it here.
        if allowed.1.elapsed() >= Duration::from_secs(2) {
            allowed = (access::allowed(), Instant::now());
        }
        if !allowed.0 {
            local.clear();
            for w in cfg.watches.iter().filter(|w| w.enabled) {
                set_error(&app, &shared, &w.id, Some(access::DENIED.into()));
            }
            continue;
        }
        // While the picker's sheets are up nothing is looked at, however long they stay; the
        // timed cover is for the moments around them and for the outline.
        let covered = PICKING.load(Ordering::SeqCst) || shared.covered.held().is_some_and(|until| Instant::now() < until);
        if own.1.elapsed() >= OWN_EVERY {
            own = (own_window(&app, &areas(&cfg)), Instant::now());
        }
        for w in cfg.watches.iter().filter(|w| w.enabled) {
            if covered && w.window.is_none() {
                continue;
            }
            let st = local.entry(w.id.clone()).or_default();
            // This app's own window lying on the area is no change of it: no look while it
            // does, and the old baseline goes on counting afterwards.
            let under = w.window.is_none() && own.0.and_then(|o| overlap(&o, &Rect { x: w.x, y: w.y, w: w.w, h: w.h })).is_some_and(|both| own_on_top(&both));
            if under {
                st.pending = None;
                st.changed_since = None;
                st.under_own = true;
                set_status(&app, &shared, &w.id, Some(UNDER_OWN.into()), true);
                continue;
            }
            if std::mem::take(&mut st.under_own) {
                // look right away, and let whatever was fading out on the screen settle first
                st.next_due = Some(Instant::now() + AFTER_SHEET);
                set_status(&app, &shared, &w.id, None, false);
            }
            let alert = alerts.entry(w.id.clone()).or_default();
            // One watch going wrong (a window or a monitor that vanished mid-look) must not
            // end the watching of all of them: say so on that watch and try again shortly.
            if let Err(why) = guarded(|| look(&app, &shared, &cfg, &folder, w, st, alert)) {
                *st = Local { next_due: Some(Instant::now() + AFTER_TROUBLE), ..Default::default() };
                set_error(&app, &shared, &w.id, Some(format!("Looking at this went wrong, trying again: {why}")));
            }
        }
    }
}

/// Writes a picture that a page may be reading at that moment (the small picture of a
/// watch): under another name first, then put in the old one's place in one step, so that
/// what is read is the old picture or the new one, never half of one.
fn save_whole(img: &RgbaImage, path: &std::path::Path) {
    let part = path.with_extension("part");
    if img.save_with_format(&part, image::ImageFormat::Png).is_ok() && std::fs::rename(&part, path).is_err() {
        let _ = std::fs::remove_file(&part);
    }
}

/// One look at one watch, when it is due: take the picture, compare, and when it changed
/// for good, record it and alert.
fn look(app: &AppHandle, shared: &App, cfg: &Config, folder: &std::path::Path, w: &Watch, st: &mut Local, alert: &mut Alerts) {
    let now = Instant::now();
    if st.next_due.is_some_and(|t| now < t) {
        return;
    }
    st.next_due = Some(now + Duration::from_millis(w.interval_ms.max(250)));
    let captured = match &w.window {
        Some(t) => compare::capture_window(&t.app, &t.title, t.area, &mut st.window),
        None => compare::capture(Rect { x: w.x, y: w.y, w: w.w, h: w.h }).map_err(compare::Miss::Failed),
    };
    let img = match captured {
        Ok(img) => img,
        Err(compare::Miss::Failed(e)) => {
            set_error(app, shared, &w.id, Some(e));
            return;
        }
        // The window is away. Keep the baseline: if it comes back different, that is a change.
        Err(compare::Miss::Waiting(why)) => {
            st.pending = None;
            set_status(app, shared, &w.id, Some(why), true);
            return;
        }
    };
    set_error(app, shared, &w.id, st.unsaved.clone());
    let dir = folder.join(&w.id);
    let Some(base) = st.baseline.as_ref().filter(|b| b.dimensions() == img.dimensions()) else {
        if st.baseline.is_some() && !new_size_holds(&mut st.other_size, img.dimensions()) {
            // look again soon: a window that really has a new size has it then too
            st.pending = None;
            st.next_due = Some(now + SETTLE.min(Duration::from_millis(w.interval_ms.max(250))));
            return;
        }
        st.other_size = None;
        let _ = std::fs::create_dir_all(&dir);
        save_whole(&img, &dir.join("thumb.png"));
        st.baseline = Some(img);
        st.pending = None;
        let _ = app.emit("state", ());
        return;
    };
    st.other_size = None; // back at the baseline's size: whatever came between was on the way
    let tolerance = if w.ignore_faint { FAINT } else { 0 };
    let (percent, bbox) = compare::diff(base, &img, tolerance);
    if percent < w.threshold {
        st.pending = None;
        st.changed_since = None; // it went back: a change that did not last is none
        return;
    }
    let since = *st.changed_since.get_or_insert(now);
    // Wait until two looks in a row match, so an animation gives one change, not twenty.
    let settled = st.pending.as_ref().is_some_and(|p| compare::diff(p, &img, tolerance).0 < w.threshold);
    if !settled {
        st.pending = Some(img);
        st.next_due = Some(now + SETTLE.min(Duration::from_millis(w.interval_ms.max(250))));
        return;
    }
    // "Stays changed for": keep looking until it has lasted that long, as often as the watch
    // looks anyway, and once more right when the time is up.
    let lasted = now.duration_since(since);
    let hold = Duration::from_secs(w.trigger.hold_s);
    if lasted < hold {
        st.pending = Some(img);
        st.next_due = Some(now + Duration::from_millis(w.interval_ms.max(250)).min(hold - lasted).max(Duration::from_millis(100)));
        return;
    }
    st.pending = None;
    st.changed_since = None;
    let time = now_ms();
    let (minute, weekday) = trigger::local_now();
    let moment = trigger::Moment { minute, weekday, since_last: alert.last.map(|t| now.duration_since(t)), cap_full: alert.fired.full(now) };
    let verdict = trigger::decide(&w.trigger, w.quiet_s, base, &img, &moment);
    let quiet = verdict == Err(trigger::Skip::Quiet);
    let (on_desktop, on_phone) = tells(verdict.is_ok(), w.notify, cfg.settings.notifications, cfg.settings.remote);
    let notified = on_desktop || on_phone;
    let acts = verdict.is_ok() && !w.trigger.actions.is_empty();
    let event = Event {
        time,
        watch: w.id.clone(),
        name: w.name.clone(),
        percent,
        before: format!("{time}_before.png"),
        after: format!("{time}_after.png"),
        bbox,
        w: img.width(),
        h: img.height(),
        notified,
        quiet,
        skipped: verdict.err().map(|why| why.text().to_string()),
    };
    let _ = std::fs::create_dir_all(&dir);
    let pictures = base.save(dir.join(&event.before)).and_then(|_| img.save(dir.join(&event.after))).map_err(|e| e.to_string());
    let saved = pictures.clone().and_then(|_| store::append_event(&dir, &event));
    save_whole(&img, &dir.join("thumb.png"));
    st.baseline = Some(img);
    // stays in the row until a later change is saved: the next look would take it away at once
    st.unsaved = saved.err().map(|e| {
        let uses = acts && w.trigger.actions.iter().any(trigger::uses_pictures);
        format!("Could not save the last change: {e}{}", if pictures.is_err() && uses { " Actions that use its pictures were not run." } else { "" })
    });
    set_error(app, shared, &w.id, st.unsaved.clone());
    alert.recorded += 1;
    if alert.recorded >= SWEEP_AFTER {
        alert.recorded = 0;
        store::sweep(folder, cfg.settings.keep_days);
    }
    if notified || acts {
        alert.last = Some(now);
    }
    if acts {
        alert.fired.add(now);
        let fact = trigger::Fact { watch_id: w.id.clone(), watch_name: w.name.clone(), time, percent, w: event.w, h: event.h, before: dir.join(&event.before), after: dir.join(&event.after), test: false };
        act(app, shared, w.trigger.actions.clone(), fact, dir.clone(), pictures.err());
    }
    if notified {
        let (title, body) = (format!("{} changed", w.name), format!("{percent:.1}% of the area is different."));
        if on_desktop {
            notify(app, &title, &body);
        }
        if on_phone {
            // The browsers on other devices too. Their push services can be slow: not on this thread.
            let (shared, url) = (shared.clone(), format!("./?watch={}&t={time}", w.id));
            let watch = w.id.clone();
            std::thread::spawn(move || {
                shared.tell_devices(&watch, Some((&title, &body, &url)));
            });
        }
    }
    {
        let mut status = shared.status.held();
        let s = status.entry(w.id.clone()).or_default();
        s.unseen = true;
        s.last_change = Some(time);
    }
    let _ = app.emit("state", ());
}

/// How one action of a change went. An action that uses the pictures is not run when they
/// could not be saved (`no_pictures` says why), and none is while the last batch still runs.
fn one(action: &trigger::Action, fact: &trigger::Fact, free: bool, no_pictures: Option<&str>, run: impl FnOnce(&trigger::Action, &trigger::Fact) -> trigger::Done) -> trigger::Done {
    if let Some(unsent) = no_pictures.and_then(|why| trigger::without_pictures(action, fact, why)) {
        unsent
    } else if free {
        run(action, fact)
    } else {
        trigger::Done { time: now_ms(), change: fact.time, word: action.word().into(), label: action.label(), ok: false, result: "Skipped: the last run was still going".into(), ms: 0, test: false }
    }
}

/// Runs a watch's actions one after the other, away from the watching loop, and writes
/// down how each went. While a batch is still running, the next one is only noted as skipped.
fn act(app: &AppHandle, shared: &App, actions: Vec<trigger::Action>, fact: trigger::Fact, dir: PathBuf, no_pictures: Option<String>) {
    let (app, shared) = (app.clone(), shared.clone());
    std::thread::spawn(move || {
        let free = shared.acting.held().insert(fact.watch_id.clone());
        // given back when this thread ends, also when an action panics: otherwise the watch
        // would say "the last run was still going" for ever
        let _busy = free.then(|| Acting(shared.clone(), fact.watch_id.clone()));
        for action in &actions {
            let done = one(action, &fact, free, no_pictures.as_deref(), trigger::run);
            trigger::append(&dir, &done);
            let _ = app.emit("state", ());
        }
    });
}

/// A watch whose actions are running. Dropping it frees the watch for its next batch.
struct Acting(App, String);

impl Drop for Acting {
    fn drop(&mut self) {
        self.0.acting.held().remove(&self.1);
    }
}

fn set_error(app: &AppHandle, shared: &Shared, id: &str, error: Option<String>) {
    set_status(app, shared, id, error, false);
}

fn set_status(app: &AppHandle, shared: &Shared, id: &str, error: Option<String>, waiting: bool) {
    let mut status = shared.status.held();
    let s = status.entry(id.to_string()).or_default();
    if s.error != error || s.waiting != waiting {
        s.error = error;
        s.waiting = waiting;
        drop(status);
        let _ = app.emit("state", ());
    }
}

// ---------- commands for the window ----------

fn data_url(img: &RgbaImage) -> Option<String> {
    let mut bytes = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).ok()?;
    Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

#[tauri::command]
fn get_state(app: AppHandle, shared: State<App>) -> Wire<wire::State> {
    let mut cfg = shared.config.held().clone();
    cfg.settings.autostart = app.autolaunch().is_enabled().unwrap_or(false);
    let status = shared.status.held().clone();
    let folder = PathBuf::from(&cfg.settings.folder);
    let mut recent: Vec<Event> = cfg.watches.iter().flat_map(|w| store::read_events(&folder.join(&w.id), 3)).collect();
    recent.sort_by_key(|e| -e.time);
    recent.truncate(3);
    let watches: Vec<_> = cfg
        .watches
        .iter()
        .map(|w| {
            let s = status.get(&w.id).cloned().unwrap_or_default();
            wire::WatchState { watch: w.clone(), unseen: s.unseen, last_change: s.last_change, error: s.error, waiting: s.waiting }
        })
        .collect();
    Wire(wire::State {
        watches,
        settings: cfg.settings,
        recent,
        paused_all: shared.paused_all.load(Ordering::Relaxed),
        platform: std::env::consts::OS,
        setup: setup::shown(
            std::env::consts::OS,
            &std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
            std::env::var("APPIMAGE").ok().as_deref(),
        ),
        tray: tray_shown(),
        screen_access: access::allowed(),
        sharing: sharing(),
        sharing_trouble: sharing_trouble(),
        version: app.package_info().version.to_string(),
        update: app.state::<update::Found>().version(),
        updating: app.state::<update::Progress>().now(),
        updated: app.state::<update::Outcome>().0.held().as_ref().map(|(text, ok)| wire::Updated { text: text.clone(), ok: *ok }),
        notice: shared.notice.held().clone(),
    })
}

/// The user has read how the update went.
#[tauri::command]
fn dismiss_updated(app: AppHandle) {
    *app.state::<update::Outcome>().0.held() = None;
    let _ = app.emit("state", ());
}

/// The user has read the notice at the top of the window.
#[tauri::command]
fn dismiss_notice(app: AppHandle, shared: State<App>) {
    *shared.notice.held() = None;
    let _ = app.emit("state", ());
}

#[tauri::command]
fn save_watch(app: AppHandle, shared: State<App>, mut watch: Watch) -> Result<String, String> {
    watch.check()?;
    {
        let mut cfg = shared.config.held();
        if let Some(old) = cfg.watches.iter_mut().find(|w| w.id == watch.id && !watch.id.is_empty()) {
            watch.enabled = old.enabled;
            *old = watch.clone();
        } else {
            watch.id = format!("w{}", now_ms());
            watch.enabled = true;
            cfg.watches.push(watch.clone());
        }
    }
    shared.resets.held().insert(watch.id.clone());
    shared.save()?;
    let _ = app.emit("state", ());
    Ok(watch.id)
}

/// Removes the watch. Its saved pictures stay in the folder until they are older than the keep time.
#[tauri::command]
fn delete_watch(app: AppHandle, shared: State<App>, id: String) -> Result<(), String> {
    shared.config.held().watches.retain(|w| w.id != id);
    shared.status.held().remove(&id);
    shared.save()?;
    // nothing about it is kept for the page's browsers either
    shared.pairing.forget_watch(&id, store::now_ms());
    shared.push.forget_watch(&id);
    let _ = app.emit("state", ());
    Ok(())
}

#[tauri::command]
fn set_enabled(app: AppHandle, shared: State<App>, id: String, enabled: bool) -> Result<(), String> {
    if let Some(w) = shared.config.held().watches.iter_mut().find(|w| w.id == id) {
        w.enabled = enabled;
    }
    shared.save()?;
    let _ = app.emit("state", ());
    Ok(())
}

#[tauri::command]
fn set_paused_all(app: AppHandle, shared: State<App>, pause: State<PauseItem>, paused: bool) {
    shared.paused_all.store(paused, Ordering::Relaxed);
    let _ = pause.0.set_checked(paused);
    let _ = app.emit("state", ());
}

/// The changes of one watch, newest first. Opening them marks the watch as seen.
#[tauri::command]
fn history(shared: State<App>, id: String) -> Vec<Event> {
    if let Some(s) = shared.status.held().get_mut(&id) {
        s.unseen = false;
    }
    store::read_events(&shared.folder().join(&id), 2000)
}

/// Deletes these changes of one watch for good: their lines, pictures and what their actions did.
#[tauri::command]
fn delete_changes(app: AppHandle, shared: State<App>, id: String, times: Vec<i64>) -> Result<usize, String> {
    let gone = shared.delete_changes(&id, Some(&times))?;
    let _ = app.emit("state", ());
    Ok(gone)
}

/// Deletes every change of one watch for good. The watch itself stays as it is.
#[tauri::command]
fn clear_history(app: AppHandle, shared: State<App>, id: String) -> Result<usize, String> {
    let gone = shared.delete_changes(&id, None)?;
    let _ = app.emit("state", ());
    Ok(gone)
}

/// What the watch's actions did, newest first.
#[tauri::command]
fn trigger_log(shared: State<App>, id: String) -> Vec<trigger::Done> {
    trigger::read(&shared.folder().join(&id), 500)
}

/// The Test button of one action: runs it once, now, marked as a test, with the watch's
/// latest picture. Works on the watch as it is in the window, saved or not.
#[tauri::command(async)]
fn test_action(shared: State<App>, mut watch: Watch, index: usize) -> Result<Wire<wire::Tested>, String> {
    watch.trigger.check()?;
    let action = watch.trigger.actions.get(index).ok_or("That action is gone.")?.clone();
    let dir = shared.folder().join(if watch.id.is_empty() { "test" } else { &watch.id });
    let picture = dir.join("thumb.png");
    if let Some(why) = trigger::no_test(&action, !watch.id.is_empty(), picture.is_file()) {
        return Err(why.into());
    }
    if trigger::names_the_folder(&action) {
        let _ = std::fs::create_dir_all(&dir);
    }
    let fact = trigger::Fact { watch_id: watch.id.clone(), watch_name: watch.name.trim().to_string(), time: now_ms(), percent: 100.0, w: watch.w, h: watch.h, before: picture.clone(), after: picture, test: true };
    let (done, shown) = trigger::run_shown(&action, &fact);
    if !watch.id.is_empty() {
        trigger::append(&dir, &done);
    }
    Ok(Wire(wire::Tested { ok: done.ok, result: done.result, ms: done.ms, sent: shown.sent, got: shown.got }))
}

/// What to warn about under each action of the watch as it is in the window, in their order.
#[tauri::command]
fn action_warnings(watch: Watch) -> Vec<Option<&'static str>> {
    watch.trigger.actions.iter().map(trigger::warning).collect()
}

/// What the "When it changes" screen offers: the values a text can hold and the requests
/// and commands to start from, for this system.
#[tauri::command]
fn action_help() -> Wire<wire::ActionHelp> {
    Wire(wire::ActionHelp { values: fill::NAMES.to_vec(), files: fill::FILES.to_vec(), requests: presets::requests(), commands: presets::commands(std::env::consts::OS) })
}

/// The Browse buttons of a command: a file to run, or the folder to run it in.
#[tauri::command(async)]
fn choose_path(app: AppHandle, folder: bool) -> Option<String> {
    let dialog = app.dialog().file().set_title(if folder { "Folder to run the command in" } else { "Command to run" });
    let picked = if folder { dialog.blocking_pick_folder() } else { dialog.blocking_pick_file() };
    picked?.into_path().ok().map(|p| p.to_string_lossy().to_string())
}

/// A saved picture as a data URL. `path` is "<watch id>/<file>" inside the captures folder.
#[tauri::command]
fn picture(shared: State<App>, path: String) -> Result<String, String> {
    let mut parts = path.split('/');
    let (Some(dir), Some(file), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err("Bad path".into());
    };
    let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.') && !s.contains("..");
    if !ok(dir) || !ok(file) || !file.ends_with(".png") {
        return Err("Bad path".into());
    }
    let bytes = std::fs::read(shared.folder().join(dir).join(file)).map_err(|e| e.to_string())?;
    Ok(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

/// Switches the web page for other devices on or off: the page on this computer, and its
/// place on the tailnet. Switching on fails with the reason when Tailscale is not ready.
/// The caller holds `shared.switching`.
/// Beside the settings: there while the page's entry in Tailscale should be gone but could
/// not be taken off, because Tailscale did not answer. Kept in a file so that it is not
/// forgotten when the app is closed in between.
const SERVE_OWED: &str = "serve-owed";

/// Takes the page's entry off Tailscale, or notes that this is still owed. An entry that is
/// not ours is never touched, now or later.
fn take_off(dir: &std::path::Path) -> bool {
    take_off_with(dir, tailnet::status(), |net, secret| tailnet::unserve(net, web::PORT, secret))
}

/// The page could not be put on this computer's port (`why`), so nothing of this app
/// answers there. Its entry in Tailscale, from this run or left by one that ended without
/// tidying up, must not stay: it would send the owner's devices, with the secret path and
/// their cookies, to whatever else takes the port. It comes off, or is owed. Gives back
/// what Settings says.
fn port_not_ours(dir: &std::path::Path, why: &str, state: tailnet::State, unserve: impl FnOnce(&tailnet::Tailnet, &str) -> bool) -> String {
    if take_off_with(dir, state, unserve) {
        format!("{why} The page is off, and it is not on Tailscale either, until the port is free. Then switch it on again.")
    } else {
        format!("{why} The page is off. Its entry in Tailscale could not be taken off yet, because Tailscale did not answer: Region Watch keeps trying. Until then, do not open the page's address.")
    }
}

/// `take_off` with Tailscale's answer and the removing handed in. True when nothing of
/// this app is left on Tailscale; false when that is still owed.
fn take_off_with(dir: &std::path::Path, state: tailnet::State, unserve: impl FnOnce(&tailnet::Tailnet, &str) -> bool) -> bool {
    let done = match state {
        // without a secret path this copy never served anything: there is no entry of its
        // own to find, and none is made here just to look for it
        tailnet::State::Ready(net) => web::kept_secret(dir).map(|secret| unserve(&net, &secret)).unwrap_or(true),
        tailnet::State::Missing => true, // no Tailscale, no entry
        _ => false,
    };
    let mark = dir.join(SERVE_OWED);
    if done {
        let _ = std::fs::remove_file(mark);
    } else {
        let _ = std::fs::write(mark, b"");
    }
    done
}

/// How long to wait before the page is put on the tailnet again: 2 seconds, then 4, 8
/// and so on up to a minute. It starts over only once the page has stayed up for a
/// minute, so a command that comes up and ends again within seconds is not started
/// every few seconds for ever.
struct Backoff(Duration);

impl Backoff {
    const FIRST: Duration = Duration::from_secs(2);
    const MOST: Duration = Duration::from_secs(60);
    /// How long the page has to stay up before a failure counts as a first one again.
    const STEADY: Duration = Duration::from_secs(60);

    fn new() -> Backoff {
        Backoff(Backoff::FIRST)
    }

    /// The wait after a failure; the next one is twice as long.
    fn failed(&mut self) -> Duration {
        let wait = self.0;
        self.0 = (wait * 2).min(Backoff::MOST);
        wait
    }

    /// The page has been up for this long.
    fn up_for(&mut self, time: Duration) {
        if time >= Backoff::STEADY {
            self.0 = Backoff::FIRST;
        }
    }
}

/// Keeps the page on the tailnet while its setting is on. What serves it is a command of
/// Tailscale's that this app runs, and that ends when Tailscale is restarted, signed out
/// or stopped; and at sign-in this app is often up before Tailscale is. So whenever the
/// page should be on and is not, it is tried again, with longer and longer waits (see
/// `Backoff`), for as long as it takes. Settings says how it stands meanwhile.
fn keep_serving(app: AppHandle, shared: App) {
    std::thread::spawn(move || {
        let (mut backoff, mut next) = (Backoff::new(), Instant::now());
        let mut up_since: Option<Instant> = None;
        loop {
            std::thread::sleep(Duration::from_secs(2));
            if !shared.config.held().settings.remote {
                (backoff, next, up_since) = (Backoff::new(), Instant::now(), None);
                continue;
            }
            let ended = shared.serving.held().as_mut().and_then(|s| s.ended());
            if let Some(said) = &ended {
                // nothing is on the tailnet any more: say so at once, then try
                drop(shared.serving.held().take());
                shared.pairing.drop_code(); // a code that was showing must not come back to life with the page
                let why = said.lines().last().filter(|l| !l.trim().is_empty() && !l.contains("Ctrl+C")).map(|l| format!(" ({})", l.trim())).unwrap_or_default();
                *shared.remote.held() = Remote { url: None, error: Some(format!("Tailscale stopped serving the page{why}. Region Watch is trying again.")) };
                let _ = app.emit("state", ());
                up_since = None;
                next = Instant::now() + backoff.failed();
            }
            if shared.serving.held().is_some() {
                backoff.up_for(up_since.get_or_insert_with(Instant::now).elapsed());
                continue;
            }
            up_since = None;
            if Instant::now() < next {
                continue;
            }
            let _turn = shared.switching.held();
            // asked again now: it may have been switched, off or on, while this waited
            if !shared.config.held().settings.remote || shared.serving.held().is_some() {
                continue;
            }
            let before = shared.remote.held().error.clone();
            if set_remote(&shared, true).is_err() {
                next = Instant::now() + backoff.failed();
            }
            if shared.remote.held().error != before {
                let _ = app.emit("state", ());
            }
        }
    });
}

/// Now and then: when taking the entry off is owed and the page is still not up, tries
/// again. Tailscale may have been started since.
fn settle_serve(shared: App) {
    std::thread::spawn(move || {
        let dir = shared.config_file.parent().map(PathBuf::from).unwrap_or_default();
        std::thread::sleep(Duration::from_secs(5));
        loop {
            if dir.join(SERVE_OWED).is_file() {
                // not while the page is being switched: it may be on its way up
                let _turn = shared.switching.held();
                // whenever the page is not on the tailnet: switched off, or could not come up
                if shared.serving.held().is_none() {
                    take_off(&dir);
                }
            }
            std::thread::sleep(Duration::from_secs(60));
        }
    });
}

/// The app is ending. The command that serves the page is ended at once, and its entry
/// with it; should one just be starting, it ends with the app anyway. Nothing here waits
/// for the switch (`switching`), which may be held for as long as Tailscale takes to
/// answer. Only an entry of an older version that is still owed is asked off, and that
/// gets three seconds: it is asked again at the next start.
fn quit_page(shared: &App) {
    drop(shared.serving.held().take());
    shared.pairing.drop_code();
    let dir = shared.config_file.parent().map(PathBuf::from).unwrap_or_default();
    if dir.join(SERVE_OWED).is_file() {
        let (tell, done) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            take_off(&dir);
            let _ = tell.send(());
        });
        let _ = done.recv_timeout(Duration::from_secs(3));
    }
}

fn set_remote(shared: &App, on: bool) -> Result<(), String> {
    let dir = shared.config_file.parent().map(PathBuf::from).unwrap_or_default();
    if !on {
        shared.pairing.drop_code(); // a code that was showing is no good once the page is off
        // off the tailnet first (the command ends, and its entry with it), then off the port
        drop(shared.serving.held().take());
        let was_up = shared.web.held().take().is_some();
        // also when the page never came up this time: its entry may be there from before
        if was_up || shared.config.held().settings.remote || dir.join(SERVE_OWED).is_file() {
            take_off(&dir);
        }
        *shared.remote.held() = Remote::default();
        return Ok(());
    }
    let no_port = std::cell::Cell::new(false);
    let up = || -> Result<String, String> {
        let secret = web::secret(&dir)?;
        let state = tailnet::status();
        // The port first, and it is kept for as long as the setting is on, whether or not
        // the page gets onto the tailnet: whatever of this app's may still be forwarded
        // there (a command of an earlier run that outlived it, an entry of 0.6.1) then
        // reaches this app, never another program. Until Tailscale says who the owner is,
        // nobody gets an answer.
        let owner = match &state {
            tailnet::State::Ready(net) => net.login.clone(),
            // no Tailscale on this computer: nothing can be forwarded, and no port is taken
            tailnet::State::Missing => {
                shared.web.held().take();
                return Err(state.describe().1);
            }
            _ => None,
        };
        {
            let mut web = shared.web.held();
            match web.as_ref() {
                Some(web) => web.set_owner(owner),
                None => match web::Web::start(shared.clone(), owner, secret.clone()) {
                    Ok(started) => *web = Some(started),
                    // never serve to a port this app does not hold
                    Err(why) => {
                        no_port.set(true);
                        // a command of an earlier run of this app must not go on sending
                        // requests to whatever has the port
                        tailnet::end_leftover_for(web::PORT, &secret);
                        return Err(port_not_ours(&dir, &why, state, |net, secret| tailnet::unserve(net, web::PORT, secret)));
                    }
                },
            }
        }
        let net = match state {
            tailnet::State::Ready(net) => net,
            other => return Err(other.describe().1),
        };
        // on already, and its command still runs: nothing to do
        if shared.serving.held().as_mut().is_some_and(|s| s.ended().is_none()) {
            return Ok(tailnet::address(&net));
        }
        drop(shared.serving.held().take());
        // not held while Tailscale is asked, which can take its time: quitting must not wait for it
        let (url, command) = tailnet::serve(&net, web::PORT, &secret)?;
        *shared.serving.held() = Some(command);
        Ok(url)
    };
    let result = up();
    if result.is_err() {
        drop(shared.serving.held().take());
        shared.pairing.drop_code(); // without an address no code is any use, and none stays valid unseen
        if no_port.get() {
            shared.web.held().take();
        } else {
            // an entry kept for good by an older version, if there is one
            take_off(&dir);
        }
    } else {
        // the entry is wanted again
        let _ = std::fs::remove_file(dir.join(SERVE_OWED));
    }
    *shared.remote.held() = Remote { url: result.clone().ok(), error: result.clone().err() };
    result.map(|_| ())
}

/// For the Settings page: whether Tailscale is there, and the page's address when it is up.
#[tauri::command(async)]
fn remote_status(shared: State<App>) -> Wire<wire::RemoteStatus> {
    let (word, why) = tailnet::status().describe();
    let remote = shared.remote.held().clone();
    Wire(wire::RemoteStatus { tailscale: word, why, url: remote.url, error: remote.error })
}

/// "Pair a device": makes a new code and gives the page's address with the code after its
/// "#", as text and as a QR code (an SVG picture as a data URL) to point a camera at. The
/// part after "#" stays in the browser: it is not in any request and so in nobody's log.
/// A code made before is no good from now on. Nothing of this is written down or logged.
/// `watches` are the watches the browser will see, by id; none given means all of them.
#[tauri::command]
fn pair_start(shared: State<App>, watches: Option<Vec<String>>) -> Result<Wire<wire::PairCode>, String> {
    make_code(shared.inner(), watches)
}

/// `pair_start`. Whenever no new code comes of it, the one made before is gone as well:
/// the window stops showing it then, and a code nobody sees must not go on working,
/// least of all one that gives more than what was asked for now.
fn make_code(shared: &App, watches: Option<Vec<String>>) -> Result<Wire<wire::PairCode>, String> {
    let made = new_code(shared, watches);
    if made.is_err() {
        shared.pairing.drop_code();
    }
    made
}

fn new_code(shared: &App, watches: Option<Vec<String>>) -> Result<Wire<wire::PairCode>, String> {
    let url = shared.remote.held().url.clone().ok_or("The page is not on.")?;
    // what the code gives is settled here, before there is a code: the window shows what
    // comes back, which is what was applied
    let watches = watches.map(|list| existing(shared, list));
    let code = shared.pairing.new_code_for(store::now_ms(), watches.clone())?;
    let (url, qr) = pair_address(&url, &code)?;
    Ok(Wire(wire::PairCode { url, qr, left: pair::CODE_LIFE_MS, watches }))
}

/// The page's address with a pairing code, and the same as a QR code. The code goes after
/// the "#": never in the path or after a "?", which travel with the request.
fn pair_address(page: &str, code: &str) -> Result<(String, String), String> {
    let url = format!("{}/#pair={code}", page.trim_end_matches('/'));
    let svg = qrcode::QrCode::new(url.as_bytes()).map_err(|e| e.to_string())?.render::<qrcode::render::svg::Color>().min_dimensions(180, 180).quiet_zone(true).build();
    Ok((url, format!("data:image/svg+xml;base64,{}", base64::engine::general_purpose::STANDARD.encode(svg))))
}

/// Only ids of watches there are, each once.
fn existing(shared: &App, list: Vec<String>) -> Vec<String> {
    let cfg = shared.config.held();
    cfg.watches.iter().map(|w| w.id.clone()).filter(|id| list.contains(id)).collect()
}

/// Changes which watches the paired browser `id` sees. `watches` none means all of them.
/// False when it is not paired (any more): nothing was changed. What a code gives is
/// fixed when the code is made, by `pair_start`.
#[tauri::command]
fn pair_access(shared: State<App>, id: String, watches: Option<Vec<String>>) -> bool {
    let watches = watches.map(|list| existing(&shared, list));
    shared.pairing.set_access(&id, watches, store::now_ms())
}

/// Takes the code back that "Pair a device" is showing.
#[tauri::command]
fn pair_stop(shared: State<App>) {
    shared.pairing.drop_code();
}

/// For Settings: how long the code that is showing still works (none when it was used, is
/// too old or was guessed at too often), and the paired browsers, the one seen last first.
#[tauri::command]
fn pair_state(shared: State<App>) -> Wire<wire::PairState> {
    let now = store::now_ms();
    let devices: Vec<_> = shared.pairing.devices(now).into_iter().map(|d| wire::Paired { id: d.id, name: d.name, paired: d.paired, seen: d.seen, watches: d.watches }).collect();
    Wire(wire::PairState { left: shared.pairing.code_left(now), wrong: shared.pairing.code_wrong(), devices })
}

/// Takes the pairing of one browser away, or of all with no `id`, and with it the
/// notifications those browsers asked for.
#[tauri::command]
fn pair_forget(shared: State<App>, id: Option<String>) {
    let now = store::now_ms();
    match id {
        Some(id) => {
            shared.pairing.remove(&id, now);
        }
        None => shared.pairing.forget_all(),
    }
    shared.push.keep_only(&shared.pairing.ids(now));
}

/// Sends a notification to every browser that turned them on. Says how many were told.
#[tauri::command(async)]
fn remote_test(shared: State<App>) -> usize {
    shared.push.send_all("Region Watch", "This is a test. Notifications from this computer reach this device.", "./", &shared.pairing.ids(store::now_ms()))
}

#[tauri::command(async)]
fn save_settings(app: AppHandle, shared: State<App>, settings: Settings) -> Result<(), String> {
    let auto = app.autolaunch();
    if settings.autostart { auto.enable() } else { auto.disable() }.map_err(|e| e.to_string()).or_else(|e| if settings.autostart { Err(e) } else { Ok(()) })?;
    {
        // The page and its setting change together, so the start-up cannot slip in between
        // and bring up a page that was just switched off.
        let _turn = shared.switching.held();
        let was_remote = shared.config.held().settings.remote;
        if settings.remote != was_remote {
            set_remote(shared.inner(), settings.remote)?;
        }
        set_cli(&app, shared.inner(), settings.cli)?;
        let mut cfg = shared.config.held();
        let (folder, old) = (cfg.settings.folder.clone(), std::mem::take(&mut cfg.settings.old_folders));
        cfg.settings = settings;
        cfg.settings.folder = folder; // the folder only changes through choose_folder
        cfg.settings.old_folders = old;
        cfg.settings.keep_days = cfg.settings.keep_days.clamp(1, 365);
    }
    shared.save()?;
    let _ = app.emit("state", ());
    Ok(())
}

/// Asks GitHub for a newer version now. Answers with its number, or nothing when this is the newest.
#[tauri::command]
async fn check_update(app: AppHandle) -> Result<Option<String>, String> {
    update::check(&app).await
}

/// Installs the version that was found. Only ever called from the "Update now" button.
#[tauri::command]
async fn install_update(app: AppHandle, shared: State<'_, App>) -> Result<(), String> {
    let dir = shared.config_file.parent().map(PathBuf::from).unwrap_or_default();
    update::install(&app, &dir).await
}

/// Lets the user pick where new pictures go. Pictures already saved stay where they are.
#[tauri::command(async)]
fn choose_folder(app: AppHandle, shared: State<App>) -> Result<Option<String>, String> {
    let Some(picked) = app.dialog().file().set_title("Folder for Region Watch pictures").blocking_pick_folder() else {
        return Ok(None);
    };
    let path = picked.into_path().map_err(|e| e.to_string())?;
    let folder = path.to_string_lossy().to_string();
    {
        let mut cfg = shared.config.held();
        let from = std::mem::replace(&mut cfg.settings.folder, folder.clone());
        store::left_folder(&mut cfg.settings.old_folders, &from, &folder);
        let ids: Vec<String> = cfg.watches.iter().map(|w| w.id.clone()).collect();
        shared.resets.held().extend(ids);
    }
    shared.save()?;
    let _ = app.emit("state", ());
    Ok(Some(folder))
}

/// Linux on Wayland: where the desktop's screen share stands ("off", "asking", "on",
/// "stopped"). Null everywhere else, where the screen is read directly.
fn sharing() -> Option<&'static str> {
    #[cfg(target_os = "linux")]
    if wayland::active() {
        return Some(wayland::status());
    }
    None
}

/// Linux on Wayland: what failed, when the screen is not shared because something failed
/// and not because the user said no or stopped it.
fn sharing_trouble() -> Option<String> {
    #[cfg(target_os = "linux")]
    if wayland::active() {
        return wayland::trouble();
    }
    None
}

/// The user wants the desktop to be asked for the screen again, after stopping or refusing.
#[tauri::command]
fn share_again(app: AppHandle) {
    #[cfg(target_os = "linux")]
    wayland::ask_again();
    let _ = app.emit("state", ());
}

/// The project page, opened in the browser. The address is fixed here, never taken from the window.
#[tauri::command]
fn open_site(app: AppHandle) -> Result<(), String> {
    app.opener().open_url("https://snibtech.github.io/region-watch/", None::<&str>).map_err(|e| e.to_string())
}

/// The folder the settings file is in, opened in the file manager: where a settings file
/// that could not be read was set aside.
#[tauri::command]
fn open_settings_folder(app: AppHandle, shared: State<App>) -> Result<(), String> {
    let dir = shared.config_file.parent().ok_or("The settings file has no folder.")?;
    app.opener().open_path(dir.to_string_lossy(), None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
fn open_folder(app: AppHandle, shared: State<App>, id: Option<String>) -> Result<(), String> {
    let mut dir = shared.folder();
    if let Some(id) = id.filter(|i| i.chars().all(|c| c.is_ascii_alphanumeric())) {
        dir = dir.join(id);
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    app.opener().open_path(dir.to_string_lossy(), None::<&str>).map_err(|e| e.to_string())
}

/// Asks macOS for the Screen Recording permission. The system asks only once, so when
/// the answer is still no this opens the page of System Settings where it is switched on.
#[tauri::command]
fn request_screen_access(app: AppHandle) -> bool {
    let allowed = access::ask();
    #[cfg(target_os = "macos")]
    if !allowed {
        let _ = app.opener().open_url(access::SETTINGS_URL, None::<&str>);
    }
    let _ = app.emit("state", ());
    allowed
}

// ---------- picking a window ----------

/// The picture no wider than `max`, for showing in the window.
fn shrink(img: &RgbaImage, max: u32) -> RgbaImage {
    if img.width() <= max {
        return img.clone();
    }
    let h = (img.height() as u64 * max as u64 / img.width() as u64).max(1) as u32;
    image::imageops::thumbnail(img, max, h)
}

/// The open windows a watch can follow, front to back, each with a small picture.
#[tauri::command(async)]
fn list_windows(app: AppHandle) -> Result<Wire<Vec<wire::WindowListed>>, String> {
    #[cfg(target_os = "linux")]
    if wayland::active() {
        return Err(wayland::WINDOWS.into());
    }
    if !access::allowed() {
        access::ask();
        let _ = app.emit("state", ());
        return Err(access::DENIED.into());
    }
    let open = compare::windows()?;
    Ok(Wire(open.iter().map(|w| wire::WindowListed { id: w.id, app: w.app.clone(), title: w.title.clone(), w: w.picture.width(), h: w.picture.height(), thumb: data_url(&shrink(&w.picture, 120)) }).collect()))
}

/// A bigger picture of one window, to drag the watched box on, and its real size.
#[tauri::command(async)]
fn window_preview(id: u32) -> Result<Wire<wire::WindowPicture>, String> {
    let img = compare::window_picture(id)?;
    Ok(Wire(wire::WindowPicture { w: img.width(), h: img.height(), preview: data_url(&shrink(&img, 800)) }))
}

// ---------- picking a region ----------

/// True from when the picker's sheets go up until the app takes them down itself. A sheet
/// that goes any other way (closed with the keyboard, by the desktop) ends the pick too.
static PICKING: AtomicBool = AtomicBool::new(false);

impl Shared {
    /// A change of `watch` goes to the paired browsers that may see this watch and did
    /// not switch it off: with a message it is sent, and how many were told comes back;
    /// without one nothing is sent, and the addresses it would go to come back.
    fn tell_devices(&self, watch: &str, message: Option<(&str, &str, &str)>) -> (usize, Vec<String>) {
        let devices = self.pairing.devices(store::now_ms());
        let ids: Vec<String> = devices.iter().map(|d| d.id.clone()).collect();
        let sees = |device: &str| devices.iter().any(|d| d.id == device && d.sees(watch));
        match message {
            Some((title, body, url)) => (self.push.send_for(watch, title, body, url, &ids, &sees), Vec::new()),
            None => (0, self.push.would_tell(watch, &ids, &sees)),
        }
    }
}

/// Takes every picker sheet down. Always ends the long cover the picker holds, whether or
/// not a sheet was ever up: no path out of the picker may leave the watches not looking.
fn close_pickers(app: &AppHandle) {
    // before the windows go: their going must not be taken for a pick that was given up
    PICKING.store(false, Ordering::SeqCst);
    end_window_pick();
    put_back_raised(); // the window the part was picked on
    for (label, w) in app.webview_windows() {
        if label.starts_with("picker-") {
            TAKEN_DOWN.held().push((label.clone(), Instant::now()));
            let _ = w.destroy();
        }
    }
    #[cfg(target_os = "linux")]
    BACKDROPS.held().clear(); // full-screen pictures: not kept once the sheets are gone
    cover(app, AFTER_SHEET); // until the sheets are off the screen
}

/// How long after a sheet or an outline is taken down it may still be on the screen.
const AFTER_SHEET: Duration = Duration::from_millis(600);

/// The number of the pick that is under way, or of the last one: the page gives it when it
/// asks for a picker and gets it back with the answer, so an answer can never be taken for
/// that of another pick (one that was left, or replaced by a new one).
static PICK: AtomicU64 = AtomicU64::new(0);

/// The number of the pick the page gave up on last (it left the watch, or Esc): a picker
/// that is still being put up for that pick must not come up any more.
static LEFT: AtomicU64 = AtomicU64::new(0);

/// Whether the pick numbered `mine` is still to be gone on with after a wait: `now` is the
/// number of the latest pick asked for and `left` that of the last one the page gave up on.
fn goes_on(mine: u64, now: u64, left: u64) -> bool {
    now == mine && left != mine
}

/// After a wait while a picker is put up for `pick`: true when nobody awaits it any more
/// (the page gave it up, or asked for another), and then what was done for it so far is
/// undone here. `hidden`: the main window was hidden for it already. A newer pick is left
/// alone: the window, the cover and what was raised are its business from then on.
fn pick_dropped(app: &AppHandle, pick: u64, hidden: bool) -> bool {
    let (now, left) = (PICK.load(Ordering::SeqCst), LEFT.load(Ordering::SeqCst));
    if goes_on(pick, now, left) {
        return false;
    }
    if now == pick {
        if hidden {
            picker_gave_up(app);
        } else {
            put_back_raised();
        }
    }
    true
}

/// The sheets the app took down itself a moment ago, by label: their going is not a pick
/// that was given up, however late the word of it comes (a new pick may be up by then).
static TAKEN_DOWN: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());

/// Was the window with this label, which is gone now, one the app took down itself? Each
/// taking down answers for one going, and only for a short while.
fn taken_down(label: &str) -> bool {
    let mut taken = TAKEN_DOWN.held();
    taken.retain(|(_, when)| when.elapsed() < Duration::from_secs(5));
    match taken.iter().position(|(l, _)| l == label) {
        Some(i) => {
            taken.remove(i);
            true
        }
        None => false,
    }
}

/// Tells the main window how the pick ended: with a part of the screen, with a part of the
/// window, or with neither.
fn tell_picked(app: &AppHandle, pick: u64, region: Option<wire::PickedRegion>, area: Option<[f32; 4]>) {
    let _ = app.emit_to("main", "picked", Wire(wire::Picked { pick, region, area }));
}

/// The pick ends with nothing picked: sheets down, main window back, and the screen told.
fn picker_gave_up(app: &AppHandle) {
    close_pickers(app);
    show_main(app);
    tell_picked(app, PICK.load(Ordering::SeqCst), None, None);
}

/// A window of this app is gone. When it was a picker sheet that the app did not take down
/// itself, the pick is over: without this the other sheets, the hidden main window and the
/// cover over the watches would all stay as they are.
fn window_gone(app: &AppHandle, label: &str) {
    if label.starts_with("picker-") && !taken_down(label) && pick_in_progress() {
        picker_gave_up(app);
    }
}

/// Something of this app lies over the screen from now for this long.
fn cover(app: &AppHandle, how_long: Duration) {
    *app.state::<App>().covered.held() = Some(Instant::now() + how_long);
}

/// The longest the picker's sheets can keep the watches from looking. They end it themselves
/// whenever they go; this only bounds a fault nobody thought of.
const PICKER_COVER: Duration = Duration::from_secs(600);

/// The region the picker opens with, when an area is being changed.
static CURRENT: Mutex<Option<Rect>> = Mutex::new(None);

/// Where a picker sheet starts, in the units of a region, and how many of its pixels make
/// one of those units.
fn sheet_frame(window: &WebviewWindow) -> Result<(f64, f64, f64), String> {
    let origin = window.outer_position().map_err(|e| e.to_string())?;
    #[cfg(target_os = "macos")]
    {
        // a region is kept in points (see `Rect`), and so is the sheet's place
        let scale = window.scale_factor().map_err(|e| e.to_string())?;
        let origin = origin.to_logical::<f64>(scale);
        return Ok((origin.x, origin.y, scale));
    }
    #[cfg(target_os = "linux")]
    {
        // Wayland: a region is kept in the desktop's units, and the sheet fills the screen
        // it is on, so its place is that screen's.
        if wayland::active() {
            let scale = window.scale_factor().map_err(|e| e.to_string())?;
            let screen = PICKED_ON.held().unwrap_or(Rect { x: 0, y: 0, w: 0, h: 0 });
            return Ok((screen.x as f64, screen.y as f64, scale));
        }
        let i = window.label().strip_prefix("picker-").and_then(|i| i.parse::<usize>().ok());
        if let Some(sheet) = i.and_then(|i| SHEETS.held().get(i).copied()) {
            return Ok((sheet.x as f64, sheet.y as f64, 1.0));
        }
    }
    #[cfg(not(target_os = "macos"))]
    Ok((origin.x as f64, origin.y as f64, 1.0))
}

/// The region being changed, in the pixels of this sheet: the picker draws it to be moved
/// and resized. None on a sheet the region is not on, and when a new area is picked.
#[tauri::command]
fn picker_current(window: WebviewWindow) -> Option<Wire<wire::OnSheet>> {
    let r = (*CURRENT.held())?;
    let (ox, oy, scale) = sheet_frame(&window).ok()?;
    let size = window.inner_size().ok()?;
    let (x, y, w, h) = ((r.x as f64 - ox) * scale, (r.y as f64 - oy) * scale, r.w as f64 * scale, r.h as f64 * scale);
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    (cx >= 0.0 && cy >= 0.0 && cx < size.width as f64 && cy < size.height as f64).then(|| Wire(wire::OnSheet { x: x.round(), y: y.round(), w: w.round(), h: h.round() }))
}

/// Is an area being changed (not a new one picked)? Then the sheets take nothing before Enter.
#[tauri::command]
fn picker_changing() -> bool {
    CURRENT.held().is_some()
}

// ---------- showing where a region is ----------

/// Every screen, in the units of a region, with its scale.
/// The first line a window may use on the screen with this point: below the menu bar on
/// macOS (in points, like the rest there), the screen's own top anywhere else.
fn under_menu_bar(app: &AppHandle, x: i32, y: i32) -> i32 {
    if !cfg!(target_os = "macos") {
        return i32::MIN;
    }
    let all = app.available_monitors().unwrap_or_default();
    let at = |m: &&tauri::Monitor| {
        let (p, s) = (m.position().to_logical::<f64>(m.scale_factor()), m.size().to_logical::<f64>(m.scale_factor()));
        (x as f64) >= p.x && (x as f64) < p.x + s.width && (y as f64) >= p.y && (y as f64) < p.y + s.height
    };
    all.iter().find(at).map(|m| m.work_area().position.to_logical::<f64>(m.scale_factor()).y.ceil() as i32).unwrap_or(i32::MIN)
}

fn screens(app: &AppHandle) -> Vec<(Rect, f64)> {
    screens_of(&app.available_monitors().unwrap_or_default())
}

/// Where each of `monitors` is, in the units of a region, and its scale: one for one, in
/// their order, so a place in this list is the same place in `monitors`.
fn screens_of(monitors: &[tauri::Monitor]) -> Vec<(Rect, f64)> {
    monitors
        .iter()
        .map(|m| {
            let scale = m.scale_factor();
            if cfg!(target_os = "macos") {
                let (p, s) = (m.position().to_logical::<f64>(scale), m.size().to_logical::<f64>(scale));
                (Rect { x: p.x.round() as i32, y: p.y.round() as i32, w: s.width.round() as u32, h: s.height.round() as u32 }, scale)
            } else {
                (Rect { x: m.position().x, y: m.position().y, w: m.size().width, h: m.size().height }, scale)
            }
        })
        .collect()
}

fn inside(r: &Rect, x: i32, y: i32) -> bool {
    x >= r.x && y >= r.y && x < r.x + r.w as i32 && y < r.y + r.h as i32
}

static OUTLINES: AtomicU64 = AtomicU64::new(0);
/// The longest an outline stays on the screen when nobody takes it away. While it is up the
/// watches of a part of the screen do not look, so it must not stay for good.
const OUTLINE_KEPT: Duration = Duration::from_secs(60);
/// The outline that is on the screen now: its number, 0 for none.
static OUTLINE_UP: AtomicU64 = AtomicU64::new(0);

#[cfg(target_os = "linux")]
thread_local! {
    /// The pop-up windows of the outline on an X11 screen. Only touched on the main thread.
    static BARS: std::cell::RefCell<Vec<gtk::Window>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The watched window that was brought to the front for a pick on it or for its outline,
/// until that is over. One at a time: the picker and the outline never show together.
static RAISED: Mutex<Option<compare::Raised>> = Mutex::new(None);

/// Brings the window a watch follows to the front, opened first when it is minimised, and
/// remembers how it was. Where the system does not allow it nothing happens, and
/// everything goes on as before. Takes a moment: not for the main thread.
fn raise_window(app: &str, title: &str) -> bool {
    put_back_raised();
    let raised = compare::raise(app, title);
    let done = raised.is_some();
    *RAISED.held() = raised;
    if done {
        std::thread::sleep(Duration::from_millis(350)); // until it is drawn where it now is
    }
    done
}

/// The window that was brought to the front is left as it was found: minimised again
/// when it was. Nothing when none was raised.
fn put_back_raised() {
    if let Some(raised) = RAISED.held().take() {
        raised.put_back();
    }
}

/// Takes the outline off the screen, if one is there. `tell` lets the window know, so that
/// its button reads "Show on screen" again; not wanted when the window itself asked.
fn outline_down(app: &AppHandle, tell: bool) {
    outline_off(app, tell);
    put_back_raised(); // the window it was shown on goes back to how it was
}

/// `outline_down` without touching the window the outline was on: for putting a new
/// outline in the old one's place.
fn outline_off(app: &AppHandle, tell: bool) {
    close_outlines(app, None);
    #[cfg(target_os = "linux")]
    {
        use gtk::prelude::*;
        let _ = app.run_on_main_thread(|| BARS.with(|bars| bars.borrow_mut().drain(..).for_each(|w| w.close())));
    }
    if OUTLINE_UP.swap(0, Ordering::SeqCst) != 0 {
        cover(app, AFTER_SHEET); // until it is off the screen
        if tell {
            let _ = app.emit_to("main", "outline", false);
        }
    }
}

/// "Hide on screen".
#[tauri::command]
fn hide_region(app: AppHandle) {
    outline_down(&app, false);
}

fn close_outlines(app: &AppHandle, only: Option<&str>) {
    for (label, w) in app.webview_windows() {
        if label.starts_with(only.unwrap_or("outline-")) {
            let _ = w.destroy();
        }
    }
}

/// The outline on an X11 screen: four thin bars and the name, as plain pop-up windows. A
/// see-through window is not drawn on every Linux desktop, and a window with a web page in
/// it cannot be made thin; a pop-up is also never moved or focused by the desktop.
#[cfg(target_os = "linux")]
fn outline_bars(app: &AppHandle, bars: [Rect; 4], name_at: Rect, name: String, scale: f64) -> Result<(), String> {
    use gtk::prelude::*;
    app.run_on_main_thread(move || {
        let css = gtk::CssProvider::new();
        let _ = css.load_from_data(b"window { background-color: #F2A93B; } label { color: #1A1406; font-weight: 600; font-size: 12px; margin: 0 10px; }");
        let at = |v: i32| (v as f64 / scale).round() as i32;
        let mut made = Vec::new();
        for (i, r) in bars.iter().chain(std::iter::once(&name_at)).enumerate() {
            let w = gtk::Window::new(gtk::WindowType::Popup);
            w.style_context().add_provider(&css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
            w.set_accept_focus(false);
            w.set_keep_above(true);
            if i == bars.len() {
                let short: String = name.chars().take(48).collect();
                let label = gtk::Label::new(Some(&short));
                label.style_context().add_provider(&css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
                w.add(&label);
                w.set_default_size(1, at(r.h as i32).max(1));
            } else {
                w.set_default_size(at(r.w as i32).max(1), at(r.h as i32).max(1));
            }
            w.move_(at(r.x), at(r.y));
            w.show_all();
            made.push(w);
        }
        BARS.with(|bars| bars.borrow_mut().drain(..).for_each(|w| w.close()));
        BARS.with(|bars| *bars.borrow_mut() = made);
    })
    .map_err(|e| e.to_string())
}

#[cfg(not(target_os = "linux"))]
/// One window of an outline: never takes the focus, lets every click through, on top.
fn outline_window(app: &AppHandle, label: String, place: Rect, unit: f64, what: wire::Outline, see_through: bool) -> Result<(), String> {
    // the builder takes its numbers in the screen's own units; `place` is in a region's
    let w = WebviewWindowBuilder::new(app, label, WebviewUrl::App("outline.html".into()))
        .position(place.x as f64 / unit, place.y as f64 / unit)
        .inner_size(place.w as f64 / unit, place.h as f64 / unit)
        .min_inner_size(1.0, 1.0)
        .title("Region Watch")
        .initialization_script(format!("window.OUTLINE = {};", serde_json::to_string(&Wire(what)).map_err(|e| e.to_string())?))
        .decorations(false)
        .transparent(see_through)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .focusable(false)
        .visible(false)
        .build()
        .map_err(|e| e.to_string())?;
    #[cfg(target_os = "macos")]
    {
        let _ = w.set_position(tauri::LogicalPosition::new(place.x as f64, place.y as f64));
        let _ = w.set_size(tauri::LogicalSize::new(place.w as f64, place.h as f64));
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = w.set_position(PhysicalPosition::new(place.x, place.y));
        let _ = w.set_size(PhysicalSize::new(place.w, place.h));
    }
    let _ = w.set_ignore_cursor_events(true);
    // Windows: an ordinary "show" brings a window to the front; this one must leave the
    // window the user is in exactly as it is.
    #[cfg(windows)]
    match w.hwnd() {
        Ok(handle) => unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(handle.0 as _, windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNOACTIVATE);
        },
        Err(_) => {
            let _ = w.show();
        }
    }
    #[cfg(not(windows))]
    let _ = w.show();
    Ok(())
}

/// "Show on screen": outlines where the watch looks, on the real screen, with its name,
/// until "Hide on screen" (`hide_region`), until the watch's screen is left, or for
/// `OUTLINE_KEPT` at most. Takes no focus and needs no click. For a window watch the outline lies
/// over the window where it is now. On Wayland, where a program cannot place its windows,
/// the answer is a fresh picture of the screen and where the region is on it, and the
/// app's own window shows that instead.
#[tauri::command]
async fn show_region(app: AppHandle, watch: Watch) -> Result<Option<Wire<wire::RegionShown>>, String> {
    // numbers typed into the window, not saved yet: brought into range like saved ones
    let mut watch = watch;
    watch.tidy();
    let rect = match &watch.window {
        Some(t) => {
            // The window first: to the front, opened when it is minimised, so that the outline
            // is seen on it. An outline that is up goes before that, with its own window put back.
            outline_down(&app, false);
            let (name, title) = (t.app.clone(), t.title.clone());
            let found = tauri::async_runtime::spawn_blocking(move || {
                raise_window(&name, &title);
                compare::window_now(&name, &title)
            })
            .await
            .map_err(|e| e.to_string())?;
            let (place, _) = found.map_err(|miss| {
                put_back_raised();
                match miss {
                    compare::Miss::Waiting(why) | compare::Miss::Failed(why) => why,
                }
            })?;
            match t.area {
                Some(a) => Rect { x: place.x + (a[0] * place.w as f32).round() as i32, y: place.y + (a[1] * place.h as f32).round() as i32, w: ((a[2] * place.w as f32).round() as u32).max(1), h: ((a[3] * place.h as f32).round() as u32).max(1) },
                None => place,
            }
        }
        None => Rect { x: watch.x, y: watch.y, w: watch.w, h: watch.h },
    };
    if rect.w == 0 || rect.h == 0 {
        return Err("Pick a part of the screen first.".into());
    }
    #[cfg(target_os = "linux")]
    if wayland::active() {
        let Some(screen) = wayland::screens().into_iter().find(|s| inside(s, rect.x + rect.w as i32 / 2, rect.y + rect.h as i32 / 2)) else {
            return Err("The screen is not shared right now, so there is no picture to show the area on. Start the watch, then try again.".into());
        };
        let img = compare::capture(screen)?;
        let (w, h) = (screen.w as f64, screen.h as f64);
        return Ok(Some(Wire(wire::RegionShown { picture: data_url(&shrink(&img, 1000)), area: [(rect.x - screen.x) as f64 / w, (rect.y - screen.y) as f64 / h, rect.w as f64 / w, rect.h as f64 / h] })));
    }
    let screens = screens(&app);
    let Some((_, scale)) = screens.iter().find(|(s, _)| inside(s, rect.x + rect.w as i32 / 2, rect.y + rect.h as i32 / 2)).or(screens.first()).copied() else {
        return Err("No screen was found.".into());
    };
    // sizes on the page are the same on every screen: a border of 3 and a line of 26 for the name
    let unit = if cfg!(target_os = "macos") { 1.0 } else { scale };
    let (edge, line) = ((3.0 * unit).round() as i32, (26.0 * unit).round() as i32);
    let on_a_screen = |x: i32, y: i32| screens.iter().any(|(s, _)| inside(s, x, y));
    // macOS keeps other windows out of the menu bar strip: an outline reaching into it is
    // pushed down as a whole, off its area. There the name goes below instead.
    let free_above = on_a_screen(rect.x, rect.y - edge - line) && rect.y - edge - line >= under_menu_bar(&app, rect.x, rect.y);
    let above = free_above || !on_a_screen(rect.x, rect.y + rect.h as i32 + edge + line - 1);
    outline_off(&app, false); // not `outline_down`: the window this outline goes on was just raised
    let number = OUTLINES.fetch_add(1, Ordering::Relaxed) + 1;
    let run = format!("outline-{number}-");
    let name: String = watch.name.trim().chars().take(60).collect();
    let outer = Rect { x: rect.x - edge, y: rect.y - edge, w: rect.w + 2 * edge as u32, h: rect.h + 2 * edge as u32 };
    cover(&app, Duration::from_secs(10)); // making its window can take a while
    #[cfg(target_os = "linux")]
    let built = {
        let name_at = Rect { x: outer.x, y: if above { outer.y - line } else { outer.y + outer.h as i32 }, w: 0, h: line as u32 };
        let bars = [
            Rect { h: edge as u32, ..outer },
            Rect { y: outer.y + outer.h as i32 - edge, h: edge as u32, ..outer },
            Rect { w: edge as u32, ..outer },
            Rect { x: outer.x + outer.w as i32 - edge, w: edge as u32, ..outer },
        ];
        outline_bars(&app, bars, name_at, name, scale)
    };
    #[cfg(not(target_os = "linux"))]
    let built = {
        let whole = Rect { y: if above { outer.y - line } else { outer.y }, h: outer.h + line as u32, ..outer };
        outline_window(&app, format!("{run}0"), whole, unit, wire::Outline { name, above }, true)
    };
    if let Err(e) = built {
        close_outlines(&app, Some(&run));
        cover(&app, AFTER_SHEET);
        put_back_raised();
        return Err(e);
    }
    // it is up now: covered for as long as it shows, and a moment after it is taken down
    OUTLINE_UP.store(number, Ordering::SeqCst);
    cover(&app, OUTLINE_KEPT + AFTER_SHEET);
    let later = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio_sleep(OUTLINE_KEPT).await;
        // still this one, not a later one: it goes by itself, and the button follows
        if OUTLINE_UP.load(Ordering::SeqCst) == number {
            outline_down(&later, true);
        }
    });
    Ok(None)
}

/// The window a watch follows as it is now, for the box on its picture in Edit watch.
#[tauri::command(async)]
fn window_look(app: String, title: String) -> Result<Wire<wire::WindowPicture>, String> {
    let (_, img) = compare::window_now(&app, &title).map_err(|miss| match miss {
        compare::Miss::Waiting(why) | compare::Miss::Failed(why) => why,
    })?;
    Ok(Wire(wire::WindowPicture { w: img.width(), h: img.height(), preview: data_url(&shrink(&img, 800)) }))
}

/// The main window's size, the one in `tauri.conf.json`, which is also its smallest and its
/// largest: the window has one size.
const MAIN_SIZE: (f64, f64) = (440.0, 640.0);

/// Whether the main window, at this size in the screen's own dots, is not the size it has.
/// It cannot be resized by hand, but a tiling tool, the system's own tiling or a screen
/// that became smaller can set a window's frame directly. A minimised window reports no
/// size at all on Windows and is left alone.
fn off_size(width: u32, height: u32, scale: f64, minimised: bool) -> bool {
    if minimised || scale <= 0.0 || width == 0 || height == 0 {
        return false;
    }
    // two points of slack: sizes are rounded on screens scaled by a fraction
    let far = |dots: u32, want: f64| (dots as f64 / scale - want).abs() > 2.0;
    far(width, MAIN_SIZE.0) || far(height, MAIN_SIZE.1)
}

/// The wrong size the main window was last put back from, and when. Whatever insists on
/// that size (a tiling window manager) gets its way after one try: no tug of war.
static PUT_BACK: Mutex<Option<((u32, u32), Instant)>> = Mutex::new(None);

/// Puts the main window back to its size when something gave it another, also out of
/// full screen and out of filling the screen. `asked` is the user bringing the window up:
/// then it is tried whatever happened before.
fn whole_again(w: &WebviewWindow, asked: bool) {
    let (Ok(size), Ok(scale)) = (w.inner_size(), w.scale_factor()) else { return };
    if !off_size(size.width, size.height, scale, w.is_minimized().unwrap_or(false)) {
        return;
    }
    let was = (size.width, size.height);
    {
        let mut last = PUT_BACK.held();
        if !asked && last.is_some_and(|(size, when)| size == was && when.elapsed() < Duration::from_secs(3)) {
            return;
        }
        *last = Some((was, Instant::now()));
    }
    if w.is_fullscreen().unwrap_or(false) {
        let _ = w.set_fullscreen(false);
    }
    if w.is_maximized().unwrap_or(false) {
        let _ = w.unmaximize();
    }
    let _ = w.set_size(tauri::LogicalSize::new(MAIN_SIZE.0, MAIN_SIZE.1));
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        whole_again(&w, true);
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Whether the desktop shows tray icons. On Linux that is a service of the desktop which
/// GNOME does not have by itself (Ubuntu adds it with an extension, Fedora does not).
/// Without it a hidden window could only be brought back by starting the app again, and
/// nothing would show that it runs.
#[cfg(target_os = "linux")]
fn tray_shown() -> bool {
    use std::sync::OnceLock;
    static BUS: OnceLock<Option<zbus::Connection>> = OnceLock::new();
    let Some(bus) = BUS.get_or_init(|| pollster::block_on(zbus::Connection::session()).ok()) else { return true };
    let asked = pollster::block_on(bus.call_method(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus"), "NameHasOwner", &("org.kde.StatusNotifierWatcher",)));
    asked.ok().and_then(|answer| answer.body().deserialize::<bool>().ok()).unwrap_or(true)
}

#[cfg(not(target_os = "linux"))]
fn tray_shown() -> bool {
    true
}

/// Shows a desktop notification.
#[cfg(not(target_os = "linux"))]
pub(crate) fn notify(app: &AppHandle, title: &str, body: &str) {
    let _ = app.notification().builder().title(title).body(body).show();
}

/// Shows a desktop notification. On Linux the app asks the desktop itself, for two reasons.
/// The desktop takes the name and picture beside a notification from what the sender says:
/// unsaid, it reads "region-watch". And GNOME takes an installed app's notifications away
/// again the moment the connection that sent them closes, so all of them go over one
/// connection that is kept for as long as the app runs.
///
/// KDE in a Wayland session goes into "do not disturb" for as long as a program is shown
/// the screen, which is all the time this app watches there: its notifications would only
/// ever land in the list. Urgent ones are still shown, so there they are sent as urgent.
/// KDE keeps an urgent one up until it is closed, so each title has one at a time: the
/// next for the same watch takes its place.
#[cfg(target_os = "linux")]
pub(crate) fn notify(_app: &AppHandle, title: &str, body: &str) {
    use std::sync::OnceLock;
    use zbus::zvariant::Value;
    static BUS: OnceLock<Option<zbus::Connection>> = OnceLock::new();
    static SHOWN: Mutex<Option<HashMap<String, u32>>> = Mutex::new(None);
    let Some(bus) = BUS.get_or_init(|| pollster::block_on(zbus::Connection::session()).ok()) else { return };
    let urgent = wayland::active() && std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_uppercase().contains("KDE"));
    let mut hints: HashMap<&str, Value> = HashMap::new();
    hints.insert("desktop-entry", Value::from("Region Watch"));
    let mut replaces = 0u32;
    if urgent {
        hints.insert("urgency", Value::U8(2));
        replaces = SHOWN.held().get_or_insert_with(HashMap::new).get(title).copied().unwrap_or(0);
    }
    let what = ("Region Watch", replaces, "region-watch", title, body, Vec::<&str>::new(), hints, -1i32);
    let sent = pollster::block_on(bus.call_method(Some("org.freedesktop.Notifications"), "/org/freedesktop/Notifications", Some("org.freedesktop.Notifications"), "Notify", &what));
    if urgent {
        if let Some(id) = sent.ok().and_then(|answer| answer.body().deserialize::<u32>().ok()) {
            SHOWN.held().get_or_insert_with(HashMap::new).insert(title.to_string(), id);
        }
    }
}

/// Linux: what was on each screen when the picker opened, shown on its sheet. A see-through
/// window is not something every Linux desktop draws, so the sheet carries the picture
/// itself. On Wayland also where the pictured screen sits, for the region's place.
#[cfg(target_os = "linux")]
static BACKDROPS: Mutex<Vec<Option<String>>> = Mutex::new(Vec::new());
#[cfg(target_os = "linux")]
static PICKED_ON: Mutex<Option<Rect>> = Mutex::new(None);
/// X11: where each sheet's screen starts, as the sheet itself may be reported a little off.
#[cfg(target_os = "linux")]
static SHEETS: Mutex<Vec<Rect>> = Mutex::new(Vec::new());

/// Wayland: makes sure the screen is shared and has sent a picture, asking the desktop for
/// it when needed, and waits for the user's answer there.
#[cfg(target_os = "linux")]
async fn shared_screen() -> Result<Rect, String> {
    wayland::ask_again(); // pressing the button is the user's word to ask once more
    let asked = Instant::now();
    loop {
        let _ = compare::capture(Rect { x: 0, y: 0, w: 1, h: 1 });
        if let Some(first) = wayland::screens().first() {
            return Ok(*first);
        }
        if wayland::status() == "stopped" {
            return Err(wayland::REFUSED.into());
        }
        if asked.elapsed() > Duration::from_secs(120) {
            return Err("The screen was not shared, so there is nothing to pick from yet.".into());
        }
        tokio_sleep(Duration::from_millis(300)).await;
    }
}

/// The picture a picker sheet lies on, when it has one.
#[tauri::command]
fn picker_backdrop(window: WebviewWindow) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let i: usize = window.label().strip_prefix("picker-")?.parse().ok()?;
        return BACKDROPS.held().get(i).cloned().flatten();
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = window;
        None
    }
}

/// The window a part is being picked of, while the picker for it is up.
struct WindowPick {
    /// The window's picture as it was when the picker opened.
    picture: String,
    /// Where the window is, in the units of a region. None for the large picture, which is
    /// not on the window's place.
    place: Option<Rect>,
    /// The part of it on the screen the sheet covers: only that can be picked.
    shows: Rect,
    /// The box the watch has now, as shares of the window.
    area: Option<[f32; 4]>,
}
static WINDOW_PICK: Mutex<Option<WindowPick>> = Mutex::new(None);

/// A part of a window is being picked from now on. Says nothing to the engine: whether
/// the watches wait is `PICKING`'s business, which only sheets over the screen set.
fn begin_window_pick(pick: WindowPick) {
    *WINDOW_PICK.held() = Some(pick);
}

/// The pick of a window's part is over, however it ended. True when one was going on.
fn end_window_pick() -> bool {
    WINDOW_PICK.held().take().is_some()
}

/// What the main window is told when the picker hands in `area` for a window: the part,
/// brought inside the window. None when no window is being picked (nothing asked for
/// it, or it ended already) and when nothing of the area is left.
fn window_pick_result(area: [f32; 4]) -> Option<[f32; 4]> {
    end_window_pick().then(|| share_within(area)).flatten()
}

/// Is a picker of this app up: sheets over the screen, or the window with a large picture?
fn pick_in_progress() -> bool {
    PICKING.load(Ordering::SeqCst) || WINDOW_PICK.held().is_some()
}

/// For a picker sheet or the large picture: the window a part is picked of, or nothing when
/// a part of the screen is picked. `full` is the whole window and `bounds` the part of it
/// that can be picked, both in the pixels of this sheet; the large picture has neither and
/// lays the picture out itself.
#[tauri::command]
fn picker_window(window: WebviewWindow) -> Option<Wire<wire::WindowPicked>> {
    let pick = WINDOW_PICK.held();
    let pick = pick.as_ref()?;
    let Some(place) = pick.place else {
        return Some(Wire(wire::WindowPicked { picture: pick.picture.clone(), area: pick.area, full: None, bounds: None, clipped: None }));
    };
    let (ox, oy, scale) = sheet_frame(&window).ok()?;
    Some(Wire(wire::WindowPicked { picture: pick.picture.clone(), area: pick.area, full: Some(on_sheet(&place, ox, oy, scale)), bounds: Some(on_sheet(&pick.shows, ox, oy, scale)), clipped: Some(pick.shows != place) }))
}

/// The picked part of the window, as shares of its width and height.
#[tauri::command]
async fn picker_done_window(app: AppHandle, area: [f32; 4]) -> Result<(), String> {
    // only a pick that is going on has an answer: asked at any other time, nothing happens
    if WINDOW_PICK.held().is_none() {
        return Err("No window is being picked.".into());
    }
    let picked = window_pick_result(area);
    close_pickers(&app);
    show_main(&app);
    tell_picked(&app, PICK.load(Ordering::SeqCst), None, picked);
    Ok(())
}

/// Picks a part of a window. `large` false: on the window itself, where it is on the
/// screen, at its real size: one sheet over the screen most of the window is on, with the
/// window's picture at the window's place and everything else dim and not to be picked.
/// The picture is taken from the window itself, so it does not matter what covers it.
/// `large` true, and wherever a sheet cannot be put on the window: the window's picture in
/// a large window of its own.
#[tauri::command]
async fn start_window_picker(app: AppHandle, name: String, title: String, area: Option<[f32; 4]>, large: bool, pick: u64) -> Result<(), String> {
    if !access::allowed() {
        access::ask();
        let _ = app.emit("state", ());
        return Err(access::DENIED.into());
    }
    close_pickers(&app);
    PICK.store(pick, Ordering::SeqCst);
    outline_down(&app, true);
    *CURRENT.held() = None;
    // Wayland lets no program put a window at a place: there it is always the large picture
    #[cfg(target_os = "linux")]
    let large = large || wayland::active();
    let got = {
        let (name, title) = (name.clone(), title.clone());
        tauri::async_runtime::spawn_blocking(move || {
            // "Pick on the window": the window itself comes to the front first, opened when it
            // is minimised, and stays there under the sheet until the pick is over
            if !large && raise_window(&name, &title) {
                // a window that was just opened may need a moment more to draw itself
                for _ in 0..6 {
                    match compare::window_for_pick(&name, &title) {
                        Ok((place, img)) if place.w >= 64 && img.pixels().any(|p| p.0[..3] != [0, 0, 0]) => return Ok((place, img)),
                        _ => std::thread::sleep(Duration::from_millis(150)),
                    }
                }
            }
            compare::window_for_pick(&name, &title)
        })
        .await
        .map_err(|e| e.to_string())
    };
    let (place, img) = match got.and_then(|got| got).and_then(|(place, img)| Ok((place, data_url(&img).ok_or("The window gave no picture.")?, img))) {
        Ok((place, picture, img)) => (place, (picture, img)),
        Err(why) => {
            put_back_raised();
            return Err(why);
        }
    };
    let (picture, img) = img;
    // the watch was left, or another pick asked for, while the window was brought forward
    if pick_dropped(&app, pick, false) {
        return Ok(());
    }
    // the screens and the monitors the sheet is put on are one list, asked for once: the
    // screen most of the window is on is that very monitor
    let monitors = match app.available_monitors() {
        Ok(monitors) => monitors,
        Err(e) => {
            put_back_raised();
            return Err(e.to_string());
        }
    };
    let all = screens_of(&monitors);
    let on = most_on(&place, &all.iter().map(|s| s.0).collect::<Vec<_>>());
    let Some((at, shows)) = on.filter(|_| !large) else {
        put_back_raised(); // the large picture is of a window that stays as it is
        // the large picture: as large as the picture, as far as the screen has room
        let main = app.get_webview_window("main");
        let scale = main.as_ref().and_then(|w| w.scale_factor().ok()).unwrap_or(1.0);
        let room = main.as_ref().and_then(|w| w.current_monitor().ok().flatten()).map(|m| m.size().to_logical::<f64>(m.scale_factor()));
        let (room_w, room_h) = room.map(|s| (s.width * 0.9, s.height * 0.85)).unwrap_or((1100.0, 700.0));
        let (w, h) = large_size(img.width(), img.height(), scale, room_w, room_h);
        // An ordinary window with a picture that was taken already: nothing lies over the
        // screen, so the watches go on looking however long it stays open.
        begin_window_pick(WindowPick { picture, place: None, shows: place, area });
        let built = WebviewWindowBuilder::new(&app, "picker-large", WebviewUrl::App("picker.html".into())).title(format!("Pick a part of {name}")).inner_size(w, h).min_inner_size(LARGE_LEAST.0, LARGE_LEAST.1).resizable(true).center().build();
        return match built {
            Ok(w) => {
                // One thing at a time, as with the sheet: the main window is away while the
                // picture is open and comes back when it is closed or the part is picked.
                // Left usable, the watch could be left or changed under the picture.
                if let Some(main) = main {
                    let _ = main.hide();
                }
                let _ = w.set_focus();
                Ok(())
            }
            Err(e) => {
                picker_gave_up(&app);
                Err(e.to_string())
            }
        };
    };
    begin_window_pick(WindowPick { picture, place: Some(place), shows, area });
    cover(&app, PICKER_COVER);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    #[cfg(target_os = "linux")]
    {
        tokio_sleep(Duration::from_millis(500)).await;
        if pick_dropped(&app, pick, true) {
            return Ok(());
        }
        let screen = all[at].0;
        *PICKED_ON.held() = None;
        *SHEETS.held() = vec![screen];
        *BACKDROPS.held() = vec![compare::capture(screen).ok().and_then(|img| data_url(&img))];
    }
    open_sheets(&app, &monitors[at..=at], false)
}

/// The size, in the units windows are sized in, of the window for a picture of `w` by `h`
/// pixels on a screen with `scale` pixels to a unit and `room_w` by `room_h` units of room:
/// the picture's own size when it fits, otherwise as little smaller as needed, in shape.
fn large_size(w: u32, h: u32, scale: f64, room_w: f64, room_h: f64) -> (f64, f64) {
    let (w, h) = (w.max(1) as f64 / scale, h.max(1) as f64 / scale);
    let fit = (room_w / w).min((room_h - LARGE_WORDS) / h).min(1.0);
    ((w * fit).max(LARGE_LEAST.0), (h * fit + LARGE_WORDS).max(LARGE_LEAST.1))
}

/// The strip above the large picture that its words stand in, so that they never lie on
/// the picture; and the least size of that window, wide enough for the words on two lines.
const LARGE_WORDS: f64 = 76.0;
const LARGE_LEAST: (f64, f64) = (480.0, 320.0);

/// Hides the main window and puts one dim sheet over every monitor to drag a rectangle on.
#[tauri::command]
async fn start_picker(app: AppHandle, current: Option<[i64; 4]>, pick: u64) -> Result<(), String> {
    if !access::allowed() {
        access::ask(); // the first time, this is where macOS puts its question
        let _ = app.emit("state", ());
        return Err(access::DENIED.into());
    }
    close_pickers(&app);
    PICK.store(pick, Ordering::SeqCst);
    outline_down(&app, true);
    *CURRENT.held() = current.filter(|c| c[2] >= 8 && c[3] >= 8).map(|c| Rect { x: c[0] as i32, y: c[1] as i32, w: c[2] as u32, h: c[3] as u32 });
    // Wayland does not let a program place its windows: one sheet, which the desktop makes
    // full screen, showing the shared screen (the first one when several are shared).
    #[cfg(target_os = "linux")]
    let wayland = wayland::active();
    #[cfg(not(target_os = "linux"))]
    let wayland = false;
    #[cfg(target_os = "linux")]
    let on_screen = if wayland { Some(shared_screen().await?) } else { None };
    // the watch was left, or another pick asked for, while the desktop asked about sharing
    if pick_dropped(&app, pick, false) {
        return Ok(());
    }
    // No look at the screen from before the main window goes until the sheets are down
    // again: the window going away is no change either. Every way out from here on goes
    // through `close_pickers` or `picker_gave_up`, which end this cover.
    cover(&app, PICKER_COVER);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    let mut monitors = match app.available_monitors() {
        Ok(monitors) if !monitors.is_empty() => monitors,
        found => {
            picker_gave_up(&app); // the main window is hidden already
            return Err(found.err().map(|e| e.to_string()).unwrap_or_else(|| "No screen was found.".into()));
        }
    };
    if wayland {
        monitors.truncate(1);
    }
    #[cfg(target_os = "linux")]
    {
        // once this app's own window is off the screen, take the pictures the sheets show
        tokio_sleep(Duration::from_millis(500)).await;
        if pick_dropped(&app, pick, true) {
            return Ok(());
        }
        let places: Vec<Rect> = match on_screen {
            Some(screen) => vec![screen],
            None => monitors.iter().map(|m| Rect { x: m.position().x, y: m.position().y, w: m.size().width, h: m.size().height }).collect(),
        };
        *PICKED_ON.held() = on_screen;
        *SHEETS.held() = places.clone();
        *BACKDROPS.held() = places.iter().map(|r| compare::capture(*r).ok().and_then(|img| data_url(&img))).collect();
    }
    open_sheets(&app, &monitors, wayland)
}

/// One sheet over each of `monitors`, to drag a rectangle on.
fn open_sheets(app: &AppHandle, monitors: &[tauri::Monitor], wayland: bool) -> Result<(), String> {
    let app = app.clone();
    // No look at the screen while the sheets lie on it, however long that is: `PICKING`
    // says so to the engine, and the timed cover is only what is left if that is ever missed.
    cover(&app, PICKER_COVER);
    PICKING.store(true, Ordering::SeqCst);
    for (i, m) in monitors.iter().enumerate() {
        let built = WebviewWindowBuilder::new(&app, format!("picker-{i}"), WebviewUrl::App("picker.html".into()))
            .title("Pick a part of the screen")
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .fullscreen(wayland)
            .visible(false);
        // On macOS the first click on a window that is not in front only brings it forward.
        #[cfg(target_os = "macos")]
        let built = built.accept_first_mouse(true);
        let built = built.build();
        let w = match built {
            Ok(w) => w,
            Err(e) => {
                picker_gave_up(&app);
                return Err(e.to_string());
            }
        };
        #[cfg(not(target_os = "macos"))]
        if !wayland {
            let _ = w.set_position(PhysicalPosition::new(m.position().x, m.position().y));
            let _ = w.set_size(PhysicalSize::new(m.size().width, m.size().height));
            // A Linux desktop keeps plain windows out of its top bar and dock: only a
            // full-screen one covers the whole screen, as the picture on it does.
            #[cfg(target_os = "linux")]
            let _ = w.set_fullscreen(true);
        }
        // macOS places windows in points, and each monitor has its own scale: go back to
        // the monitor's points, so a Retina screen beside a plain one still gets its sheet.
        #[cfg(target_os = "macos")]
        {
            let _ = w.set_position(m.position().to_logical::<f64>(m.scale_factor()));
            let _ = w.set_size(m.size().to_logical::<f64>(m.scale_factor()));
        }
        let _ = w.show();
        if i == 0 {
            let _ = w.set_focus();
        }
    }
    // after "Pick on the window" brought the window forward, the keys must still be the sheet's
    compare::take_keyboard("Pick a part of the screen");
    Ok(())
}

/// `x, y, w, h` are physical pixels inside the sheet the user dragged on.
#[tauri::command]
async fn picker_done(app: AppHandle, window: WebviewWindow, x: i32, y: i32, w: u32, h: u32) -> Result<(), String> {
    let (ox, oy, scale) = match sheet_frame(&window) {
        Ok(frame) => frame,
        Err(e) => {
            picker_gave_up(&app); // the sheet takes no more input by now
            return Err(e);
        }
    };
    let rect = Rect { x: (ox + x as f64 / scale).round() as i32, y: (oy + y as f64 / scale).round() as i32, w: (w as f64 / scale).round() as u32, h: (h as f64 / scale).round() as u32 };
    let pick = PICK.load(Ordering::SeqCst);
    close_pickers(&app);
    // Give the sheets a moment to leave the screen, so the preview shows what was under them.
    tokio_sleep(Duration::from_millis(250)).await;
    // Wayland: the shared screen's pictures come a few times a second, so wait for the next.
    #[cfg(target_os = "linux")]
    if wayland::active() {
        tokio_sleep(Duration::from_millis(600)).await;
    }
    let preview = compare::capture(rect).ok().and_then(|img| data_url(&img));
    // Another pick was begun while this one's picture was taken: its sheets are up and the
    // main window is hidden for it. This answer has nobody waiting, and must not bring the
    // main window up over them.
    if superseded(pick, PICK.load(Ordering::SeqCst), pick_in_progress()) {
        return Ok(());
    }
    show_main(&app);
    tell_picked(&app, pick, Some(wire::PickedRegion { x: rect.x, y: rect.y, w: rect.w, h: rect.h, preview }), None);
    Ok(())
}

/// Whether the pick numbered `mine`, whose sheets are down already, was followed by another
/// before its answer was ready: `now` is the number of the latest pick and `going` whether
/// a picker is up.
fn superseded(mine: u64, now: u64, going: bool) -> bool {
    now != mine || going
}

/// Esc on a sheet, or the page of the watch was left (then with the number of the pick it
/// gave up on, so that a picker still being put up for it does not come up). With no
/// picker up there is nothing to take down, and the main window is not brought forward.
#[tauri::command]
async fn picker_cancel(app: AppHandle, pick: Option<u64>) {
    if let Some(pick) = pick {
        LEFT.store(pick, Ordering::SeqCst);
    }
    if pick_in_progress() {
        picker_gave_up(&app);
    }
}

/// The app icon as a menu bar picture for macOS: only the amber mark is kept, as a shape
/// the system paints black or white to fit the menu bar ("template image").
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn template_icon(icon: &tauri::image::Image<'_>) -> tauri::image::Image<'static> {
    let mut rgba = icon.rgba().to_vec();
    for p in rgba.chunks_exact_mut(4) {
        // Amber has much more red than blue; the dark tile behind it has not.
        let amber = (p[0] as i32 - p[2] as i32).clamp(0, 160) * 255 / 160;
        let alpha = (amber * p[3] as i32 / 255) as u8;
        p.copy_from_slice(&[0, 0, 0, alpha]);
    }
    tauri::image::Image::new_owned(rgba, icon.width(), icon.height())
}

async fn tokio_sleep(d: Duration) {
    let _ = tauri::async_runtime::spawn_blocking(move || std::thread::sleep(d)).await;
}

// ---------- start ----------

fn main() {
    // started as a command ("region-watch list"): answer and end, no window, no second app
    if let Some(code) = cli::run() {
        std::process::exit(code);
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec!["--hidden"])))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            get_state,
            hide_region,
            action_warnings,
            dismiss_notice,
            dismiss_updated,
            save_watch,
            delete_watch,
            set_enabled,
            set_paused_all,
            history,
            trigger_log,
            test_action,
            picker_current,
            picker_changing,
            show_region,
            window_look,
            action_help,
            choose_path,
            picture,
            save_settings,
            remote_status,
            remote_test,
            pair_start,
            pair_stop,
            pair_access,
            pair_state,
            pair_forget,
            check_update,
            install_update,
            choose_folder,
            open_folder, open_settings_folder, open_site, share_again, picker_backdrop, delete_changes, clear_history,
            request_screen_access,
            list_windows,
            window_preview,
            start_picker,
            start_window_picker,
            picker_window,
            picker_done_window,
            picker_done,
            picker_cancel
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            // REGION_WATCH_DATA keeps the settings and pictures of a test run away from the real ones.
            let (config_file, default_folder) = match std::env::var_os("REGION_WATCH_DATA").map(PathBuf::from) {
                Some(dir) => (dir.join("config.json"), dir.join("pictures")),
                None => (app.path().app_config_dir()?.join("config.json"), app.path().picture_dir().unwrap_or(app.path().app_data_dir()?).join("Region Watch")),
            };
            #[cfg(target_os = "linux")]
            if let Some(dir) = config_file.parent() {
                wayland::init(dir);
            }
            let (config, notice, can_save) = store::load_config(&config_file, &default_folder.to_string_lossy());
            let remote = config.settings.remote;
            store::private::at_start(&config_file, std::path::Path::new(&config.settings.folder), &config.watches.iter().map(|w| w.id.clone()).collect::<Vec<_>>());
            let shared: App = Arc::new(Shared {
                push: push::Push::new(config_file.parent().map(PathBuf::from).unwrap_or_default()),
                pairing: pair::Pairing::new(config_file.parent().map(PathBuf::from).unwrap_or_default()),
                web: Mutex::new(None),
                serving: Mutex::new(None),
                remote: Mutex::new(Remote::default()),
                acting: Mutex::new(HashSet::new()),
                switching: Mutex::new(()),
                notice: Mutex::new(notice),
                read_only: AtomicBool::new(!can_save),
                stale: AtomicBool::new(false),
                page_deletes: Mutex::new(Default::default()),
                cli: Mutex::new(None),
                config_file,
                config: Mutex::new(config),
                status: Mutex::new(HashMap::new()),
                resets: Mutex::new(HashSet::new()),
                covered: Mutex::new(None),
                paused_all: AtomicBool::new(false),
            });
            app.manage(shared.clone());
            if shared.config.held().settings.cli {
                if let Err(why) = set_cli(&handle, &shared, true) {
                    shared.notice.held().get_or_insert(why);
                }
            }
            app.manage(update::Found::default());
            app.manage(update::Progress::default());
            app.manage(update::Outcome::default());
            settle_serve(shared.clone());
            keep_serving(handle.clone(), shared.clone());
            let (for_updates, for_telling) = (shared.clone(), shared.clone());
            update::watch(handle.clone(), move || for_updates.config.held().settings.updates, move || for_telling.config.held().settings.notifications);

            let open = MenuItemBuilder::with_id("open", "Open Region Watch").build(app)?;
            let pause = CheckMenuItemBuilder::with_id("pause", "Pause all watches").checked(false).build(app)?;
            let quit = MenuItemBuilder::with_id("quit", "Quit").build(app)?;
            let menu = MenuBuilder::new(app).item(&open).item(&pause).separator().item(&quit).build()?;
            app.manage(PauseItem(pause.clone()));
            let for_menu = shared.clone();
            let icon = app.default_window_icon().expect("the app has an icon").clone();
            // Windows: left click opens the window, right click the menu. macOS: a menu bar
            // icon opens its menu on any click, and is a plain shape, not a coloured picture.
            #[cfg(not(target_os = "macos"))]
            let tray = TrayIconBuilder::with_id("tray").icon(icon).show_menu_on_left_click(false);
            #[cfg(target_os = "macos")]
            let tray = TrayIconBuilder::with_id("tray").icon_templated(template_icon(&icon)).show_menu_on_left_click(true);
            tray
                .tooltip("Region Watch")
                .menu(&menu)
                .on_menu_event(move |app, event| match event.id().as_ref() {
                    "open" => show_main(app),
                    "pause" => {
                        // The app keeps the truth and tells the menu, not the other way round:
                        // on macOS the menu's own tick was seen out of step with the watching.
                        let paused = !for_menu.paused_all.fetch_xor(true, Ordering::Relaxed);
                        let _ = pause.set_checked(paused);
                        let _ = app.emit("state", ());
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if cfg!(target_os = "macos") {
                        return;
                    }
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                        show_main(tray.app_handle());
                    }
                })
                .build(app)?;

            // the start after "Update now": says how it went, with the window open, also when
            // the app had been started to the tray
            let updated = update::after_restart(shared.config_file.parent().unwrap_or(std::path::Path::new(".")), &handle.package_info().version.to_string());
            *app.state::<update::Outcome>().0.held() = updated.clone();
            if updated.is_some() || !std::env::args().any(|a| a == "--hidden") {
                show_main(&handle);
            } else if cfg!(target_os = "linux") {
                // Started with the sign-in, to the tray. Where the desktop shows no tray
                // icons the window comes up minimised instead, or nothing would show that
                // the app runs. Asked after a while: at sign-in the tray may start later.
                let handle = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(12));
                    if !tray_shown() {
                        if let Some(w) = handle.get_webview_window("main") {
                            if !w.is_visible().unwrap_or(true) {
                                let _ = w.minimize();
                                let _ = w.show();
                            }
                        }
                    }
                });
            }
            if remote {
                // Asking Tailscale takes a moment: not while the app is starting.
                let (handle, shared) = (handle.clone(), shared.clone());
                std::thread::spawn(move || {
                    {
                        let _turn = shared.switching.held();
                        // asked again now: it may have been switched off while this waited
                        if shared.config.held().settings.remote {
                            let _ = set_remote(&shared, true);
                        }
                    }
                    let _ = handle.emit("state", ());
                });
            }
            // Should the loop itself ever stop, it starts again instead of leaving every
            // watch silently unwatched.
            std::thread::spawn(move || loop {
                let _ = guarded(|| engine(handle.clone(), shared.clone()));
                std::thread::sleep(Duration::from_secs(1));
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::Destroyed = event {
                window_gone(window.app_handle(), window.label());
            }
            if window.label() != "main" {
                return;
            }
            if let WindowEvent::Resized(_) = event {
                if let Some(w) = window.app_handle().get_webview_window("main") {
                    whole_again(&w, false);
                }
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let shared = window.state::<App>();
                if shared.config.held().settings.keep_in_tray {
                    api.prevent_close();
                    // no tray icon to bring a hidden window back with: it is minimised instead
                    let _ = if tray_shown() { window.hide() } else { window.minimize() };
                } else {
                    window.app_handle().exit(0);
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("Region Watch could not start")
        .run(|app, event| {
            // macOS: the window was closed to the menu bar and the Dock icon is clicked.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { has_visible_windows: false, .. } = event {
                show_main(app);
            }
            // Quitting takes the page off the tailnet (the setting stays on, and the next
            // start puts it back). Left mapped, the port on this computer would be free for
            // any other program to answer on, in this app's place.
            if let tauri::RunEvent::Exit = event {
                let shared = app.state::<App>();
                *shared.cli.held() = None; // the socket file goes with it
                quit_page(shared.inner());
            }
        });
}

#[cfg(test)]
mod tests {

    /// Picking a part of a window on the window itself: which screen's sheet it is done
    /// on, what of the window can be picked there, and where both lie on that sheet.
    #[test]
    fn a_window_is_picked_on_the_screen_most_of_it_is_on() {
        let r = |x, y, w, h| Rect { x, y, w, h };
        // two screens side by side, the second one higher up and larger
        let screens = [r(0, 0, 1920, 1080), r(1920, -360, 2560, 1440)];
        // all of it on the first screen
        assert_eq!(most_on(&r(100, 50, 800, 600), &screens), Some((0, r(100, 50, 800, 600))));
        // over the edge between them: the screen with more of it, and only that part
        assert_eq!(most_on(&r(1500, 100, 800, 600), &screens), Some((0, r(1500, 100, 420, 600))));
        assert_eq!(most_on(&r(1700, 100, 800, 600), &screens), Some((1, r(1920, 100, 580, 600))));
        // partly off every screen: left and top, and right and bottom
        assert_eq!(most_on(&r(-300, -100, 800, 600), &screens), Some((0, r(0, 0, 500, 500))));
        assert_eq!(most_on(&r(4000, 900, 800, 600), &screens), Some((1, r(4000, 900, 480, 180))));
        // on the second screen above the first one's top
        assert_eq!(most_on(&r(2000, -300, 400, 200), &screens), Some((1, r(2000, -300, 400, 200))));
        // on no screen, and with no screen
        assert_eq!(most_on(&r(-5000, 0, 800, 600), &screens), None);
        assert_eq!(most_on(&r(0, 0, 800, 600), &[]), None);

        // on the sheet of its screen: from the screen's corner, in the sheet's pixels
        assert_eq!(on_sheet(&r(100, 50, 800, 600), 0.0, 0.0, 1.0), [100.0, 50.0, 800.0, 600.0]);
        assert_eq!(on_sheet(&r(2000, -300, 400, 200), 1920.0, -360.0, 1.0), [80.0, 60.0, 400.0, 200.0]);
        // a screen with two pixels to a unit (a Mac's Retina screen, kept in points)
        assert_eq!(on_sheet(&r(1540, 30, 600, 400), 1440.0, 0.0, 2.0), [200.0, 60.0, 1200.0, 800.0]);
        // a window that starts left of and above its sheet lies there with a negative start
        assert_eq!(on_sheet(&r(-300, -100, 800, 600), 0.0, 0.0, 1.5), [-450.0, -150.0, 1200.0, 900.0]);
    }

    #[test]
    fn a_picked_part_is_kept_inside_its_window() {
        let near = |a: Option<[f32; 4]>, b: [f32; 4]| a.is_some_and(|a| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5));
        assert!(near(share_within([0.25, 0.5, 0.5, 0.25]), [0.25, 0.5, 0.5, 0.25]));
        assert!(near(share_within([0.0, 0.0, 1.0, 1.0]), [0.0, 0.0, 1.0, 1.0]));
        // over the window's edges: cut to what is inside
        assert!(near(share_within([-0.2, -0.1, 0.5, 0.5]), [0.0, 0.0, 0.3, 0.4]));
        assert!(near(share_within([0.8, 0.9, 0.5, 0.5]), [0.8, 0.9, 0.2, 0.1]));
        // nothing of it inside, no size, or no number
        for none in [[1.2, 0.0, 0.3, 0.3], [-0.5, 0.2, 0.4, 0.4], [0.2, 0.2, 0.0, 0.3], [0.2, 0.2, 0.3, -0.1], [f32::NAN, 0.0, 0.5, 0.5], [0.0, 0.0, f32::INFINITY, 0.5]] {
            assert_eq!(share_within(none), None, "{none:?}");
        }
    }

    /// A window caught while it is being minimised or made full screen gives one picture of
    /// some size in between: that picture is no new baseline (and no thumbnail), so what
    /// the window shows when it is back is still compared with what it showed before.
    #[test]
    fn one_picture_of_another_size_does_not_replace_the_baseline() {
        let mut seen = None;
        assert!(!new_size_holds(&mut seen, (8, 11)), "one frame of the window shrinking");
        assert!(!new_size_holds(&mut seen, (40, 55)), "another, of another size");
        assert!(!new_size_holds(&mut seen, (1600, 1000)), "the first look at a size");
        assert!(new_size_holds(&mut seen, (1600, 1000)), "the same size twice in a row: the window has it now");
    }

    #[test]
    fn the_large_picture_is_as_large_as_the_window_when_the_screen_has_room() {
        // fits: its own size, in the units of a screen with one and with two pixels to a unit
        // (the height has the strip for the words on top of the picture's)
        assert_eq!(large_size(1200, 800, 1.0, 1728.0, 918.0), (1200.0, 800.0 + LARGE_WORDS));
        assert_eq!(large_size(2400, 1600, 2.0, 1728.0, 918.0), (1200.0, 800.0 + LARGE_WORDS));
        // too wide or too tall: as little smaller as needed, in shape
        assert_eq!(large_size(3456, 1000, 1.0, 1728.0, 918.0), (1728.0, 500.0 + LARGE_WORDS));
        let (w, h) = large_size(1600, 1836, 1.0, 1728.0, 918.0);
        assert!((h - 918.0).abs() < 0.01 && (w - 1600.0 * (918.0 - LARGE_WORDS) / 1836.0).abs() < 0.01);
        // a small window (380 by 293, as one was) gets a window its words fit in
        assert_eq!(large_size(380, 293, 1.0, 1728.0, 918.0), (480.0, 293.0 + LARGE_WORDS));
        assert_eq!(large_size(100, 80, 1.0, 1728.0, 918.0), LARGE_LEAST);
    }

    #[test]
    fn the_pairing_code_goes_after_the_hash_of_the_address() {
        let code = "0123456789abcdef0123456789abcdef";
        for page in ["https://pc.example.ts.net:8443", "https://pc.example.ts.net:8443/"] {
            let (url, qr) = pair_address(page, code).unwrap();
            assert_eq!(url, format!("https://pc.example.ts.net:8443/#pair={code}"));
            assert!(!url.contains('?') && url.find('#') < url.find(code));
            assert!(qr.starts_with("data:image/svg+xml;base64,"));
            // for a look at the picture: REGION_WATCH_QR_OUT=<file>
            if let Some(file) = std::env::var_os("REGION_WATCH_QR_OUT") {
                std::fs::write(file, &qr).unwrap();
            }
        }
    }
    /// The QR codes the page's own reader (remote/qr.ts) is tested with are made here, by
    /// the same crate that makes the pairing code: `tests/scan/codes.json`, each with its
    /// text and its squares (row by row, as hex). Written with REGION_WATCH_WRITE_QR=1;
    /// otherwise the file must be what this makes, so the test reads what the app shows.
    #[test]
    fn the_codes_for_the_scan_test_are_the_apps() {
        use qrcode::{Color, EcLevel, QrCode, Version};
        let mut codes: Vec<(String, QrCode)> = Vec::new();
        let code = "0123456789abcdef0123456789abcdef";
        for page in ["https://pc.example.ts.net:8443/5ec2e70b", "https://a-rather-long-computer-name.some-tailnet-name.ts.net:8443/0123456789abcdef", "http://localhost:8787/5ec2e70b"] {
            let url = pair_address(page, code).unwrap().0;
            codes.push((url.clone(), QrCode::new(url.as_bytes()).unwrap()));
        }
        for text in ["0123456789012345678", "HELLO WORLD 123 $%*+-./:", "Gr\u{fc}\u{df}e \u{2713} caf\u{e9}", "https://example.com/not-a-pairing-address"] {
            codes.push((text.to_string(), QrCode::new(text.as_bytes()).unwrap()));
        }
        let levels = [EcLevel::L, EcLevel::M, EcLevel::Q, EcLevel::H];
        for (i, version) in [1, 2, 3, 4, 5, 6, 7, 8, 10, 14, 20, 27, 33, 40].into_iter().enumerate() {
            let text = format!("RW {version}");
            codes.push((text.clone(), QrCode::with_version(text.as_bytes(), Version::Normal(version), levels[i % 4]).unwrap()));
        }
        let list: Vec<serde_json::Value> = codes
            .iter()
            .map(|(text, code)| {
                let bits: Vec<bool> = code.to_colors().into_iter().map(|c| c == Color::Dark).collect();
                let hex: String = bits.chunks(4).map(|four| format!("{:x}", four.iter().enumerate().fold(0u8, |v, (i, on)| v | (u8::from(*on) << (3 - i))))).collect();
                serde_json::json!({ "text": text, "size": code.width(), "squares": hex })
            })
            .collect();
        let now = serde_json::to_string_pretty(&list).unwrap() + "\n";
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/scan/codes.json");
        if std::env::var_os("REGION_WATCH_WRITE_QR").is_some() {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, &now).unwrap();
        }
        let kept = std::fs::read_to_string(&file).unwrap_or_default().replace("\r\n", "\n");
        assert!(kept == now, "tests/scan/codes.json is not what the app makes now: run this test with REGION_WATCH_WRITE_QR=1");
    }
    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("rw-main-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The whole way of an entry that could not be taken off: noted, tried again, forgotten
    /// once it is gone, with Tailscale's answers handed in.
    #[test]
    fn an_entry_that_could_not_be_taken_off_is_owed_until_it_is() {
        use super::{take_off_with, tailnet, SERVE_OWED};
        let dir = folder("owed");
        let secret = "0123456789abcdef0123456789abcdef";
        std::fs::write(dir.join("web-path"), secret).unwrap();
        let net = || tailnet::State::Ready(tailnet::Tailnet { host: "pc.example.ts.net".into(), login: None });
        let owed = || dir.join(SERVE_OWED).is_file();
        let never = |_: &tailnet::Tailnet, _: &str| -> bool { panic!("Tailscale is not asked") };

        // Tailscale is switched off or does not answer: nothing can be taken off now
        take_off_with(&dir, tailnet::State::Stopped, never);
        assert!(owed());
        take_off_with(&dir, tailnet::State::Failed("no answer".into()), never);
        assert!(owed());
        // it answers, but the entry could not be removed: still owed
        take_off_with(&dir, net(), |_, s| {
            assert_eq!(s, secret, "the entry is looked for by this copy's own secret path");
            false
        });
        assert!(owed());
        // removed (or not this copy's, or gone): nothing is owed any more
        take_off_with(&dir, net(), |n, _| n.host == "pc.example.ts.net");
        assert!(!owed());
        // owed, and then Tailscale is uninstalled: no Tailscale, no entry
        take_off_with(&dir, tailnet::State::NoHttps, never);
        assert!(owed());
        take_off_with(&dir, tailnet::State::Missing, never);
        assert!(!owed());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The port is held by another program when the page should come up: the entry in
    /// Tailscale is taken off, or owed, and Settings says so. It is never left pointing
    /// at a port this app does not hold.
    #[test]
    fn a_port_that_cannot_be_had_takes_the_page_off_tailscale() {
        use super::{port_not_ours, tailnet, SERVE_OWED};
        let dir = folder("noport");
        std::fs::write(dir.join("web-path"), "0123456789abcdef0123456789abcdef").unwrap();
        let net = || tailnet::State::Ready(tailnet::Tailnet { host: "pc.example.ts.net".into(), login: None });
        let asked = std::cell::Cell::new(0);
        let said = port_not_ours(&dir, "Could not open port 8766.", net(), |_, secret| {
            asked.set(asked.get() + 1);
            secret == "0123456789abcdef0123456789abcdef"
        });
        assert_eq!(asked.get(), 1, "the entry of this copy is taken off");
        assert!(said.starts_with("Could not open port 8766.") && said.contains("not on Tailscale either"), "{said}");
        assert!(!dir.join(SERVE_OWED).exists());
        // Tailscale does not answer, or does not take it off: owed, tried again, and said
        for state in [tailnet::State::Failed("no answer".into()), net()] {
            let said = port_not_ours(&dir, "Could not open port 8766.", state, |_, _| false);
            assert!(said.contains("keeps trying"), "{said}");
            assert!(dir.join(SERVE_OWED).is_file());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn taking_the_entry_off_makes_no_secret_path() {
        use super::{take_off_with, tailnet, SERVE_OWED};
        let dir = folder("nosecret");
        let net = tailnet::State::Ready(tailnet::Tailnet { host: "pc.example.ts.net".into(), login: None });
        take_off_with(&dir, net, |_, _| panic!("without a secret path there is no entry of this copy to look for"));
        assert!(!dir.join("web-path").exists(), "looking for an entry made a secret path");
        assert!(!dir.join(SERVE_OWED).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_action_that_uses_the_pictures_is_not_run_when_they_were_not_saved() {
        use super::{one, trigger};
        let fact = trigger::Fact { watch_id: "w1".into(), watch_name: "Build".into(), time: 5, percent: 1.0, w: 1, h: 1, before: "b.png".into(), after: "a.png".into(), test: false };
        let ran = |action: &trigger::Action, fact: &trigger::Fact| trigger::Done { time: 1, change: fact.time, word: action.word().into(), label: action.label(), ok: true, result: "ran".into(), ms: 0, test: false };
        let with = trigger::Action::web("https://example.com/hook", true);
        let without = trigger::Action::web("https://example.com/hook", false);
        // the pictures were saved: both run
        assert_eq!(one(&with, &fact, true, None, ran).result, "ran");
        assert_eq!(one(&without, &fact, true, None, ran).result, "ran");
        // they were not: the one that sends them is not run and says why, the other runs
        let unsent = one(&with, &fact, true, Some("the disk is full"), |_, _| panic!("run without its pictures"));
        assert!(!unsent.ok && unsent.result.contains("the disk is full") && unsent.change == 5, "{}", unsent.result);
        assert_eq!(one(&without, &fact, true, Some("the disk is full"), ran).result, "ran");
        // while the last batch still runs, nothing is run
        assert!(one(&without, &fact, false, None, |_, _| panic!("run twice at once")).result.starts_with("Skipped"));
    }

    #[test]
    fn the_desktop_switch_does_not_stop_the_phone() {
        use super::tells;
        // (counts, the watch notifies, Desktop notifications, the phone page) -> (desktop, phone)
        assert_eq!(tells(true, true, true, true), (true, true));
        assert_eq!(tells(true, true, false, true), (false, true), "desktop off: the phone is still told");
        assert_eq!(tells(true, true, true, false), (true, false));
        assert_eq!(tells(true, true, false, false), (false, false));
        // the watch's own tick and a change that does not count stop both
        for (desktop, remote) in [(true, true), (false, true), (true, false)] {
            assert_eq!(tells(true, false, desktop, remote), (false, false));
            assert_eq!(tells(false, true, desktop, remote), (false, false));
        }
    }

    #[test]
    fn a_window_counts_with_its_shadow() {
        let r = with_shadow(Rect { x: 100, y: 100, w: 440, h: 640 });
        assert_eq!((r.x, r.y, r.w, r.h), (68, 68, 504, 724));
        // at the edge of what a number can hold it stays a rectangle
        let far = with_shadow(Rect { x: i32::MIN, y: i32::MAX, w: u32::MAX, h: 1 });
        assert_eq!((far.x, far.w), (i32::MIN, u32::MAX));
    }

    #[test]
    fn the_part_two_rectangles_share() {
        use super::{overlap, Rect};
        let r = |x, y, w, h| Rect { x, y, w, h };
        assert_eq!(overlap(&r(0, 0, 100, 100), &r(50, 60, 100, 100)), Some(r(50, 60, 50, 40)));
        assert_eq!(overlap(&r(-200, -50, 300, 100), &r(0, 0, 10, 10)), Some(r(0, 0, 10, 10)));
        // touching edges share nothing, and neither do far-off or huge ones
        assert_eq!(overlap(&r(0, 0, 100, 100), &r(100, 0, 10, 10)), None);
        assert_eq!(overlap(&r(0, 0, 100, 100), &r(0, 100, 10, 10)), None);
        assert_eq!(overlap(&r(100_000, 100_000, 65_535, 65_535), &r(-100_000, -100_000, 65_535, 65_535)), None);
        assert_eq!(overlap(&r(i32::MAX - 5, 0, u32::MAX, 10), &r(i32::MAX - 2, 0, u32::MAX, 10)), Some(r(i32::MAX - 2, 0, u32::MAX - 3, 10)));
    }

    use super::*;

    /// A part of the screen was picked and, while its picture was taken, the page asked for
    /// another picker: the first answer is for nobody, and the main window stays hidden.
    #[test]
    fn an_answer_overtaken_by_a_new_pick_is_not_given() {
        assert!(!superseded(7, 7, false), "the usual end: the pick's own answer");
        assert!(superseded(7, 8, true), "a new pick's sheets are up");
        assert!(superseded(7, 8, false), "a new pick came and went");
        assert!(superseded(7, 7, true), "the same number asked for twice, the second is up");
    }

    /// While a picker is put up (the desktop asks about sharing, the window comes forward)
    /// the page can leave the watch or ask for another pick: the picker then stays down.
    #[test]
    fn a_picker_is_put_up_only_for_the_pick_still_awaited() {
        assert!(goes_on(7, 7, 0), "nothing happened meanwhile");
        assert!(goes_on(7, 7, 6), "an earlier pick was given up, not this one");
        assert!(!goes_on(7, 7, 7), "the page gave this pick up while it was put up");
        assert!(!goes_on(7, 8, 0), "another pick was asked for meanwhile");
        assert!(!goes_on(7, 8, 7), "given up, and another asked for");
    }

    /// A sheet the app took down itself is not a pick given up, even when the word of its
    /// going comes after the next pick's sheets are up; one taking down covers one going.
    #[test]
    fn a_sheet_the_app_took_down_does_not_end_the_next_pick() {
        TAKEN_DOWN.held().push(("picker-test-0".into(), Instant::now()));
        assert!(taken_down("picker-test-0"), "the app's own taking down");
        assert!(!taken_down("picker-test-0"), "the same label going again was not the app's doing");
        assert!(!taken_down("picker-test-1"), "a sheet nobody took down");
    }

    /// What a page hands a command, as the Rust side names it: the parameters of the
    /// function but the ones Tauri fills in itself.
    fn command_takes(source: &str, name: &str) -> Vec<String> {
        let at = source.find(&format!("fn {name}(")).unwrap_or_else(|| panic!("no function {name}"));
        let rest = &source[at + name.len() + 4..];
        let mut depth = 0;
        let mut end = 0;
        for (i, c) in rest.char_indices() {
            match c {
                '(' | '<' | '[' => depth += 1,
                ')' if depth == 0 => {
                    end = i;
                    break;
                }
                ')' | '>' | ']' => depth -= 1,
                _ => {}
            }
        }
        let mut depth = 0;
        let mut parts = vec![String::new()];
        for c in rest[..end].chars() {
            match c {
                '(' | '<' | '[' => depth += 1,
                ')' | '>' | ']' => depth -= 1,
                ',' if depth == 0 => {
                    parts.push(String::new());
                    continue;
                }
                _ => {}
            }
            parts.last_mut().unwrap().push(c);
        }
        parts
            .iter()
            .filter_map(|p| p.split_once(':'))
            .filter(|(_, kind)| !["AppHandle", "State<", "WebviewWindow"].iter().any(|own| kind.trim().starts_with(own)))
            .map(|(name, _)| name.trim().trim_start_matches("mut ").to_string())
            .collect()
    }

    /// `ui/types/commands.ts` lists the commands the app has, no more and no fewer, and
    /// each takes there what it takes here, by name. (What the names stand for is held by
    /// the types written from Rust; what a command answers is put there by hand.)
    #[test]
    fn the_command_list_for_the_pages_is_the_apps() {
        let source = include_str!("main.rs");
        let list = source.split("tauri::generate_handler![").nth(1).unwrap().split(']').next().unwrap();
        let mut here: Vec<(String, Vec<String>)> = list.split(',').map(str::trim).filter(|n| !n.is_empty()).map(|n| (n.to_string(), command_takes(source, n))).collect();
        let page = include_str!("../../ui/types/commands.ts");
        let listed = page.split("export interface Commands {").nth(1).unwrap().split("\n}").next().unwrap();
        let mut there: Vec<(String, Vec<String>)> = Vec::new();
        for line in listed.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let (name, rest) = line.split_once(": { args: ").unwrap_or_else(|| panic!("not in the form of the list: {line}"));
            let (takes, _) = rest.split_once("; result: ").unwrap_or_else(|| panic!("not in the form of the list: {line}"));
            let mut names = Vec::new();
            let mut word = String::new();
            for c in takes.chars() {
                if c.is_alphanumeric() || c == '_' {
                    word.push(c);
                } else {
                    if c == ':' && !word.is_empty() {
                        names.push(word.clone());
                    }
                    word.clear();
                }
            }
            there.push((name.to_string(), names));
        }
        assert_eq!(here.len(), 46);
        here.sort();
        there.sort();
        assert_eq!(here, there);
    }

    #[test]
    fn a_main_window_of_another_size_is_seen() {
        // the owner's Mac: about 120 wide on a screen of two dots a point
        assert!(off_size(240, 1280, 2.0, false));
        assert!(off_size(880, 600, 2.0, false));
        assert!(!off_size(880, 1280, 2.0, false));
        assert!(!off_size(440, 640, 1.0, false));
        // scaled by a fraction, where the size is rounded: 440 x 1.25 = 550, 640 x 1.5 = 960
        assert!(!off_size(550, 800, 1.25, false));
        assert!(!off_size(659, 959, 1.5, false));
        // larger is as wrong as smaller: filling the screen, or one tile of it
        assert!(off_size(1920, 1040, 1.0, false));
        assert!(off_size(440, 1040, 1.0, false));
        assert!(off_size(960, 640, 1.0, false));
        // a minimised window, which has no size on Windows, is left alone
        assert!(!off_size(160, 28, 1.0, true));
        assert!(!off_size(0, 0, 1.0, false));
    }

    #[test]
    fn the_main_window_has_one_size() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let main = &conf["app"]["windows"][0];
        assert_eq!(main["label"], "main");
        for (key, want) in [("width", MAIN_SIZE.0), ("minWidth", MAIN_SIZE.0), ("maxWidth", MAIN_SIZE.0), ("height", MAIN_SIZE.1), ("minHeight", MAIN_SIZE.1), ("maxHeight", MAIN_SIZE.1)] {
            assert_eq!(main[key].as_f64(), Some(want), "{key}");
        }
        for key in ["resizable", "maximizable", "fullscreen"] {
            assert_eq!(main[key], false, "{key}");
        }
    }

    #[test]
    fn template_icon_keeps_only_the_amber_mark() {
        // one amber pixel, one pixel of the dark tile, one see-through pixel
        let icon = tauri::image::Image::new_owned(vec![0xF2, 0xA9, 0x3B, 255, 0x1B, 0x1E, 0x23, 255, 0, 0, 0, 0], 3, 1);
        assert_eq!(template_icon(&icon).rgba(), &[0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn a_step_that_panics_is_reported_and_the_locks_stay_usable() {
        assert_eq!(guarded(|| 7), Ok(7));
        let lock = Mutex::new(1);
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {})); // keep the test output clean
        let went = guarded(|| {
            let _held = lock.held();
            let far: Option<Instant> = None;
            far.expect("the monitor is gone");
        });
        std::panic::set_hook(hook);
        assert_eq!(went, Err("the monitor is gone".into()));
        assert!(lock.lock().is_err(), "the panic left the lock marked");
        assert_eq!(*lock.held(), 1, "and it can be taken all the same");
    }
    /// The pages' TypeScript passes the strict compiler and the gate that allows no `any`,
    /// no `as`, no `!` and no switching the checks off (`npm run check`). Here, so that
    /// the test run every change gets on every system is also the run that checks this.
    #[test]
    fn the_typescript_passes_its_checks() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
        let ran = std::process::Command::new(npm).args(["run", "--silent", "check"]).current_dir(root).output().expect("npm is installed, and `npm ci` was run");
        assert!(ran.status.success(), "npm run check failed:
{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
    }

    /// A command that keeps ending is started less and less often, and only a page that
    /// stayed up for a minute counts as well again.
    #[test]
    fn the_wait_grows_until_the_page_has_stayed_up_for_a_minute() {
        let secs = |d: Duration| d.as_secs();
        let mut backoff = Backoff::new();
        let waits: Vec<u64> = (0..8).map(|_| secs(backoff.failed())).collect();
        assert_eq!(waits, [2, 4, 8, 16, 32, 60, 60, 60]);
        // up for a few seconds, then gone again: the wait stays long
        backoff.up_for(Duration::from_secs(5));
        backoff.up_for(Duration::from_secs(59));
        assert_eq!(secs(backoff.failed()), 60);
        // up for a minute: the next failure is a first one again
        backoff.up_for(Duration::from_secs(60));
        assert_eq!([secs(backoff.failed()), secs(backoff.failed())], [2, 4]);
    }

    /// The pick of a window's part: it has an answer only while it is going on, it ends
    /// once, and the window with the large picture never makes the watches wait.
    #[test]
    fn a_window_pick_is_answered_once_and_the_large_picture_pauses_nothing() {
        let pick = || WindowPick { picture: String::new(), place: None, shows: Rect { x: 0, y: 0, w: 800, h: 600 }, area: None };
        // nothing is being picked: handing in an area gives nothing, and changes nothing
        assert!(!end_window_pick());
        assert_eq!(window_pick_result([0.1, 0.1, 0.5, 0.5]), None);
        assert!(!pick_in_progress());
        // the large picture is up: a pick is going on, and the engine is not told to wait
        begin_window_pick(pick());
        assert!(pick_in_progress(), "closing its window ends the pick");
        assert!(!PICKING.load(Ordering::SeqCst), "the watches of a part of the screen go on looking");
        // its answer, once
        assert_eq!(window_pick_result([0.25, 0.5, 0.5, 0.25]), Some([0.25, 0.5, 0.5, 0.25]));
        assert_eq!(window_pick_result([0.25, 0.5, 0.5, 0.25]), None, "handed in again: there is no pick any more");
        assert!(!pick_in_progress());
        // an area with nothing left inside the window ends the pick with nothing picked
        begin_window_pick(pick());
        assert_eq!(window_pick_result([2.0, 2.0, 0.5, 0.5]), None);
        assert!(!pick_in_progress());
        // cancelled or closed: over, and a late answer is not taken
        begin_window_pick(pick());
        assert!(end_window_pick() && !end_window_pick());
        assert_eq!(window_pick_result([0.1, 0.1, 0.5, 0.5]), None);
    }

}
