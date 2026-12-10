//! Taking a picture of a screen region and measuring how much of it changed.

use image::RgbaImage;

/// A region of the whole desktop (all monitors), in the units the system places windows in:
/// physical pixels on Windows and on Linux with X11, points on macOS, and the desktop's own
/// units on Linux with Wayland (the same as pixels unless the screen is scaled). On a Retina screen one point is two pixels,
/// so the picture of a region there is twice as wide and high as the region's numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

/// How much of the picture changed, in percent, and the box around the changed pixels
/// as [x, y, width, height]. A pixel counts when any channel moved by more than `tolerance`.
pub fn diff(a: &RgbaImage, b: &RgbaImage, tolerance: u8) -> (f32, Option<[u32; 4]>) {
    let (w, h) = a.dimensions();
    if (w, h) != b.dimensions() || w == 0 || h == 0 {
        return (100.0, None);
    }
    let mut count = 0u64;
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0u32, 0u32);
    for (i, (pa, pb)) in a.as_raw().chunks_exact(4).zip(b.as_raw().chunks_exact(4)).enumerate() {
        let d = pa[0].abs_diff(pb[0]).max(pa[1].abs_diff(pb[1])).max(pa[2].abs_diff(pb[2]));
        if d > tolerance {
            count += 1;
            let x = i as u32 % w;
            let y = i as u32 / w;
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    let percent = 100.0 * count as f32 / (w as f32 * h as f32);
    let bbox = (count > 0).then(|| [x0, y0, x1 - x0 + 1, y1 - y0 + 1]);
    (percent, bbox)
}

/// Captures the region from the monitor that holds its centre. A region that hangs
/// over the monitor's edge is cut to the part on that monitor. The monitor's place and
/// size come from the system in the same units as `Rect`, so nothing is converted here.
pub fn capture(r: Rect) -> Result<RgbaImage, String> {
    #[cfg(target_os = "linux")]
    if crate::wayland::active() {
        return crate::wayland::capture(r);
    }
    let e = |e: xcap::XCapError| e.to_string();
    let cx = r.x + r.w as i32 / 2;
    let cy = r.y + r.h as i32 / 2;
    let m = xcap::Monitor::from_point(cx, cy).map_err(|_| "That part of the screen is not on any monitor now.".to_string())?;
    let (mx, my, mw, mh) = (m.x().map_err(e)?, m.y().map_err(e)?, m.width().map_err(e)?, m.height().map_err(e)?);
    let left = (r.x - mx).max(0) as u32;
    let top = (r.y - my).max(0) as u32;
    if left >= mw || top >= mh {
        return Err("That part of the screen is not on any monitor now.".into());
    }
    let right = ((r.x - mx) + r.w as i32).clamp(0, mw as i32) as u32;
    let bottom = ((r.y - my) + r.h as i32).clamp(0, mh as i32) as u32;
    if right <= left || bottom <= top {
        return Err("That part of the screen is not on any monitor now.".into());
    }
    m.capture_region(left, top, right - left, bottom - top).map_err(e)
}

// ---------- one window ----------

/// An open window, as offered in the window list.
pub struct WindowInfo {
    pub id: u32,
    pub app: String,
    pub title: String,
    pub picture: RgbaImage,
}

/// Why a window watch has no picture this time.
#[derive(Debug, PartialEq)]
pub enum Miss {
    /// Nothing is wrong: the window is minimized, closed, or its app is not running.
    Waiting(String),
    Failed(String),
}

/// macOS lists parts of the desktop itself as windows: widgets, the Dock, the menu bar,
/// and the system's own permission questions.
const DESKTOP: [&str; 10] = ["Notification Center", "Control Center", "Dock", "Window Server", "WindowManager", "SystemUIServer", "Spotlight", "loginwindow", "CoreServicesUIAgent", "universalAccessAuthWarn"];

/// macOS: whether the frontmost ordinary window that shows on the desktop now is this app's.
/// True as soon as its window is on the screen in front, which on coming back to its
/// desktop (Space) is a moment before the window is told it has the keyboard.
#[cfg(target_os = "macos")]
pub fn own_in_front() -> bool {
    let own = std::process::id();
    let Ok(all) = xcap::Window::all() else { return false };
    // front to back, and only what is on the desktop that shows
    for w in all.iter().take(16) {
        if w.width().unwrap_or(0) < 64 || w.height().unwrap_or(0) < 64 {
            continue;
        }
        let Ok(pid) = w.pid() else { continue };
        if pid == own {
            return true;
        }
        let Ok(app) = w.app_name() else { continue };
        if DESKTOP.contains(&app.as_str()) || w.title().map(|t| t.trim().is_empty()).unwrap_or(true) {
            continue;
        }
        return false;
    }
    false
}

/// The open windows of other apps that can be watched, front to back, each with its picture.
/// Minimized windows are left out: there is nothing to see of them.
pub fn windows() -> Result<Vec<WindowInfo>, String> {
    let own = std::process::id();
    let all = xcap::Window::all().map_err(|e| e.to_string())?;
    Ok(all
        .iter()
        .filter_map(|w| {
            if w.pid().ok()? == own || w.is_minimized().unwrap_or(true) {
                return None;
            }
            let title = w.title().ok()?;
            // Small and nameless windows are tooltips, menu bar items and the like.
            if title.trim().is_empty() || w.width().ok()? < 64 || w.height().ok()? < 64 {
                return None;
            }
            let app = w.app_name().ok()?;
            // macOS lists parts of the desktop itself as windows: widgets, the Dock, the menu bar,
            // and the system's own permission questions.
            if cfg!(target_os = "macos") && DESKTOP.contains(&app.as_str()) {
                return None;
            }
            Some(WindowInfo { id: w.id().ok()?, app, title, picture: w.capture_image().ok()? })
        })
        .collect())
}

/// The picture of the open window with this id.
pub fn window_picture(id: u32) -> Result<RgbaImage, String> {
    let all = xcap::Window::all().map_err(|e| e.to_string())?;
    let win = all.iter().find(|w| w.id().ok() == Some(id)).ok_or("That window is not open any more.")?;
    win.capture_image().map_err(|e| e.to_string())
}

/// Which of the open windows, given as (id, app, title), a watch for `app` and `title`
/// means: the one with the same title, or the app's only window when its title has changed.
/// With several windows and no matching title there is no telling, so none.
pub fn match_window(open: &[(u32, String, String)], app: &str, title: &str) -> Option<u32> {
    let mut of_app = open.iter().filter(|w| w.1 == app);
    if let Some(same) = of_app.clone().find(|w| w.2 == title) {
        return Some(same.0);
    }
    match (of_app.next(), of_app.next()) {
        (Some(only), None) => Some(only.0),
        _ => None,
    }
}

/// The window to look at now: the one of the last look (`last`) for as long as it is open and
/// still the app's, whatever its title has become; otherwise the one `match_window` picks.
/// The system hands a closed window's id to a later window, which may be another app's:
/// that one must not be looked at in its place.
pub fn followed(open: &[(u32, String, String)], app: &str, title: &str, last: Option<u32>) -> Option<u32> {
    let kept = last.filter(|id| open.iter().any(|w| w.0 == *id && w.1 == app));
    kept.or_else(|| match_window(open, app, title))
}

/// The window a watch for `app` and `title` means, as it is now: where it is on the desktop
/// (in the units of `Rect`) and its picture. `Waiting` when it is not open or minimized.
pub fn window_now(app: &str, title: &str) -> Result<(Rect, RgbaImage), Miss> {
    #[cfg(target_os = "linux")]
    if crate::wayland::active() {
        return Err(Miss::Failed(crate::wayland::WINDOWS.into()));
    }
    let all = xcap::Window::all().map_err(|e| Miss::Failed(e.to_string()))?;
    let own = std::process::id();
    let open: Vec<_> = all.iter().filter(|w| w.pid().ok() != Some(own)).filter_map(|w| Some((w.id().ok()?, w.app_name().ok()?, w.title().unwrap_or_default()))).collect();
    let win = match_window(&open, app, title).and_then(|id| all.iter().find(|w| w.id().ok() == Some(id))).ok_or_else(|| Miss::Waiting(format!("The {app} window is not open right now.")))?;
    if win.is_minimized().unwrap_or(false) {
        return Err(Miss::Waiting("The window is minimised right now.".into()));
    }
    let place = (|| Some(Rect { x: win.x().ok()?, y: win.y().ok()?, w: win.width().ok()?, h: win.height().ok()? }))().ok_or_else(|| Miss::Failed("The window did not say where it is.".into()))?;
    let img = win.capture_image().map_err(|e| Miss::Failed(e.to_string()))?;
    Ok((place, img))
}

/// A window that was brought to the front for the user to see (to pick a part on it, or
/// to show a watch's area on it), with what is needed to leave it as it was found.
pub struct Raised {
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    id: u32,
    /// It was minimised: it is minimised again when it is put back.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    minimised: bool,
    /// Where it goes when it is opened, and whether that is maximised, as it was kept.
    #[cfg(windows)]
    kept: Option<windows_sys::Win32::UI::WindowsAndMessaging::WINDOWPLACEMENT>,
}

/// Brings the window a watch for `app` and `title` means to the front, opening it first
/// when it is minimised. None when there is no such window, or when this system gives a
/// program no way to do it: then everything goes on as without it.
///
/// Windows: the window itself, restored and made the front window; the system allows that
/// to the program the user is working in, which this app is when a button was just pressed.
/// X11: the window manager is asked, as a pager would ask it. macOS: the window's app is
/// brought to the front, with whichever of its windows it had in front; a single window
/// of another app, and a minimised one, can only be raised with the Accessibility
/// permission, which this app does not ask for, so a minimised window is left alone.
/// Wayland: no program may raise another's window.
pub fn raise(app: &str, title: &str) -> Option<Raised> {
    #[cfg(target_os = "linux")]
    if crate::wayland::active() {
        return None;
    }
    let all = xcap::Window::all().ok()?;
    let own = std::process::id();
    let open: Vec<_> = all.iter().filter(|w| w.pid().ok() != Some(own)).filter_map(|w| Some((w.id().ok()?, w.app_name().ok()?, w.title().unwrap_or_default()))).collect();
    let id = match_window(&open, app, title)?;
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowPlacement, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE, WINDOWPLACEMENT};
        let handle = id as usize as windows_sys::Win32::Foundation::HWND;
        // SAFETY: plain calls on a window handle the system just listed; a handle that has
        // gone meanwhile makes them fail and nothing else.
        unsafe {
            let minimised = IsIconic(handle) != 0;
            let mut kept: WINDOWPLACEMENT = std::mem::zeroed();
            kept.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
            let known = GetWindowPlacement(handle, &mut kept) != 0;
            if minimised {
                ShowWindow(handle, SW_RESTORE); // to how it was kept: maximised stays maximised
            }
            // refused when this app is not the one in use: the window then stays where it is
            SetForegroundWindow(handle);
            Some(Raised { id, minimised, kept: known.then_some(kept) })
        }
    }
    #[cfg(target_os = "linux")]
    {
        let minimised = x11::hidden(id).unwrap_or(false);
        x11::activate(id).ok()?;
        Some(Raised { id, minimised })
    }
    #[cfg(target_os = "macos")]
    {
        let win = all.iter().find(|w| w.id().ok() == Some(id))?;
        // macOS lists only the windows that are on the screen now: a minimised window, or one
        // on another desktop, is not among them, and `match_window` then offers the app's
        // only other window in its place ("the title has changed"). Bringing the app forward
        // for that one would be wrong, so here the window must carry the watched title itself.
        if !same_title(&win.title().unwrap_or_default(), title) {
            return None;
        }
        // A minimised window is left alone: bringing its app forward would show another of
        // its windows, or make it open a new one. The system does not say "minimised": it
        // leaves "on the screen" out of what it tells about such a window, which reads as
        // an error here, so no answer counts as minimised too.
        if counts_as_minimised(win.is_minimized()) {
            return None;
        }
        // the app the window belongs to, by the folder of the program that runs it
        let mut ps = std::process::Command::new("/bin/ps");
        ps.args(["-o", "comm=", "-p", &win.pid().ok()?.to_string()]);
        let said = crate::proc::run(ps, std::time::Duration::from_secs(3), crate::proc::KEPT).ok()?;
        let program = String::from_utf8_lossy(&said.out).trim().to_string();
        let bundle = &program[..program.find(".app/")? + 4];
        let mut open = std::process::Command::new("/usr/bin/open");
        open.arg("-a").arg(bundle);
        crate::proc::run(open, std::time::Duration::from_secs(5), crate::proc::KEPT).ok()?.status.filter(|s| s.success())?;
        Some(Raised { id, minimised: false })
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = id;
        None
    }
}

/// Whether a window is to be treated as minimised, from what the system said when asked.
/// No answer counts as minimised: macOS says nothing about "on the screen" for a
/// minimised window, and a window that is wrongly left alone costs nothing, while one
/// wrongly taken for open has its app brought forward for a window that is not there.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn counts_as_minimised<E>(said: Result<bool, E>) -> bool {
    said.unwrap_or(true)
}

/// Whether the window found for a watch is the watched window by its own title, and not
/// one offered in its place because it is the app's only window in the list.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn same_title(found: &str, watched: &str) -> bool {
    found == watched
}

impl Raised {
    /// Leaves the window as it was found: minimised again when it was, with the place and
    /// the "maximised" it was kept with. A window that was open stays where it is.
    pub fn put_back(self) {
        if !self.minimised {
            return;
        }
        #[cfg(windows)]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowPlacement, ShowWindow, SW_SHOWMINNOACTIVE};
            let handle = self.id as usize as windows_sys::Win32::Foundation::HWND;
            // SAFETY: as in `raise`.
            unsafe {
                ShowWindow(handle, SW_SHOWMINNOACTIVE);
                if let Some(mut kept) = self.kept {
                    kept.showCmd = SW_SHOWMINNOACTIVE as u32;
                    SetWindowPlacement(handle, &kept);
                }
            }
        }
        #[cfg(target_os = "linux")]
        let _ = x11::minimise(self.id);
    }
}

/// What an X11 window manager is asked for, in the words of the window manager hints
/// every desktop follows (EWMH and ICCCM).
#[cfg(target_os = "linux")]
mod x11 {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask};

    type Fail = Box<dyn std::error::Error>;

    /// One message about `window` to the window manager, which listens at the root window.
    fn tell(window: u32, what: &[u8], data: [u32; 5]) -> Result<(), Fail> {
        let (conn, screen) = x11rb::connect(None)?;
        let root = conn.setup().roots.get(screen).ok_or("no screen")?.root;
        let kind = conn.intern_atom(false, what)?.reply()?.atom;
        let event = ClientMessageEvent::new(32, window, kind, data);
        conn.send_event(false, root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, event)?;
        conn.flush()?;
        // the reply to a small request: the message has reached the server before this returns
        conn.get_input_focus()?.reply()?;
        Ok(())
    }

    /// To the front and in use, opened first when it is minimised. The "2" says a tool of
    /// the user's asks, which window managers follow where they may refuse a program.
    pub fn activate(window: u32) -> Result<(), Fail> {
        tell(window, b"_NET_ACTIVE_WINDOW", [2, 0, 0, 0, 0])
    }

    /// Minimised, as the user's own button does it ("3" is the iconic state).
    pub fn minimise(window: u32) -> Result<(), Fail> {
        tell(window, b"WM_CHANGE_STATE", [3, 0, 0, 0, 0])
    }

    /// Whether the window is minimised now.
    pub fn hidden(window: u32) -> Result<bool, Fail> {
        let (conn, _) = x11rb::connect(None)?;
        let state = conn.intern_atom(false, b"_NET_WM_STATE")?.reply()?.atom;
        let hidden = conn.intern_atom(false, b"_NET_WM_STATE_HIDDEN")?.reply()?.atom;
        let now = conn.get_property(false, window, state, AtomEnum::ATOM, 0, 64)?.reply()?;
        Ok(now.value32().is_some_and(|mut atoms| atoms.any(|a| a == hidden)))
    }
}

/// The window a watch for `app` and `title` means, for picking a part of it: where it is
/// and its picture, as `window_now` gives them. A minimised window has no picture: on
/// Windows it is opened for the moment of the picture, without taking the keyboard, and
/// minimised again at once; elsewhere the answer says to open it first.
pub fn window_for_pick(app: &str, title: &str) -> Result<(Rect, RgbaImage), String> {
    let why = |miss| match miss {
        Miss::Waiting(why) | Miss::Failed(why) => why,
    };
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowPlacement, IsIconic, SetForegroundWindow, SetWindowPlacement, ShowWindow, SW_SHOWMAXIMIZED, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED};
        let all = xcap::Window::all().map_err(|e| e.to_string())?;
        let own = std::process::id();
        let open: Vec<_> = all.iter().filter(|w| w.pid().ok() != Some(own)).filter_map(|w| Some((w.id().ok()?, w.app_name().ok()?, w.title().unwrap_or_default()))).collect();
        let handle = match_window(&open, app, title).map(|id| id as usize as windows_sys::Win32::Foundation::HWND);
        // SAFETY: plain calls on a window handle the system just listed; a handle that
        // has gone meanwhile makes them fail and nothing else. The placement is a plain
        // struct of numbers, filled by the system.
        if let Some(handle) = handle.filter(|h| unsafe { IsIconic(*h) } != 0) {
            // How the window was kept: where it goes when it is opened again, and whether
            // that is maximised. It is opened the same way for the picture, so the picture
            // has the size the watch will see, and afterwards it is put back exactly.
            let mut kept: WINDOWPLACEMENT = unsafe { std::mem::zeroed() };
            kept.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
            let known = unsafe { GetWindowPlacement(handle, &mut kept) } != 0;
            let maximised = known && kept.flags & WPF_RESTORETOMAXIMIZED != 0;
            let front = unsafe { GetForegroundWindow() };
            // a maximised window cannot be shown without it taking the keyboard: it is
            // given back at once to whoever had it
            unsafe { ShowWindow(handle, if maximised { SW_SHOWMAXIMIZED } else { SW_SHOWNOACTIVATE }) };
            if maximised && !front.is_null() {
                unsafe { SetForegroundWindow(front) };
            }
            // the window is drawn again a moment after it is back
            let mut got = Err(Miss::Waiting("The window is minimised right now.".into()));
            for _ in 0..10 {
                std::thread::sleep(std::time::Duration::from_millis(150));
                got = window_now(app, title);
                if got.as_ref().is_ok_and(|(place, img)| place.w >= 64 && img.pixels().any(|p| p.0[..3] != [0, 0, 0])) {
                    break;
                }
            }
            unsafe { ShowWindow(handle, SW_SHOWMINNOACTIVE) };
            if known {
                // minimised as it was, with the place and the "maximised" it had before
                kept.showCmd = SW_SHOWMINNOACTIVE as u32;
                unsafe { SetWindowPlacement(handle, &kept) };
            }
            if !front.is_null() {
                unsafe { SetForegroundWindow(front) };
            }
            return got.map_err(why);
        }
    }
    window_now(app, title).map_err(|miss| match miss {
        Miss::Waiting(w) if w.contains("minimised") => "The window is minimised. Open it, then pick the part.".to_string(),
        other => why(other),
    })
}

/// Captures the window a watch follows, wherever it is now and whatever covers it.
/// `last` is the id it had the last time: while that window lives it is the one, even
/// if its title has changed since.
pub fn capture_window(app: &str, title: &str, area: Option<[f32; 4]>, last: &mut Option<u32>) -> Result<RgbaImage, Miss> {
    #[cfg(target_os = "linux")]
    if crate::wayland::active() {
        return Err(Miss::Failed(crate::wayland::WINDOWS.into()));
    }
    let all = xcap::Window::all().map_err(|e| Miss::Failed(e.to_string()))?;
    let own = std::process::id();
    let open: Vec<_> = all.iter().filter(|w| w.pid().ok() != Some(own)).filter_map(|w| Some((w.id().ok()?, w.app_name().ok()?, w.title().unwrap_or_default()))).collect();
    let found = followed(&open, app, title, *last).and_then(|id| all.iter().find(|w| w.id().ok() == Some(id)));
    let Some(win) = found else {
        *last = None;
        return Err(Miss::Waiting(format!("Waiting for the {app} window to be open.")));
    };
    *last = win.id().ok();
    if win.is_minimized().unwrap_or(false) {
        return Err(Miss::Waiting("Waiting: the window is minimised.".into()));
    }
    let img = win.capture_image().map_err(|e| Miss::Failed(e.to_string()))?;
    Ok(match area {
        Some(area) => crop(&img, area),
        None => img,
    })
}

/// Cuts `area` out of the picture: [x, y, width, height] as shares of its width and height.
pub fn crop(img: &RgbaImage, area: [f32; 4]) -> RgbaImage {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return img.clone();
    }
    let at = |share: f32, full: u32| (share.clamp(0.0, 1.0) * full as f32).round() as u32;
    let x0 = at(area[0], w).min(w - 1);
    let y0 = at(area[1], h).min(h - 1);
    let x1 = at(area[0] + area[2], w).clamp(x0 + 1, w);
    let y1 = at(area[1] + area[3], h).clamp(y0 + 1, h);
    image::imageops::crop_imm(img, x0, y0, x1 - x0, y1 - y0).to_image()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// By hand, on Windows: `REGION_WATCH_PICK_APP` and `REGION_WATCH_PICK_TITLE` name a
    /// window; says where it is and how large its picture is, as the picker would get it.
    /// With no title it lists the open windows instead.
    #[test]
    #[ignore]
    fn picks_a_window_for_a_look() {
        let Ok(app) = std::env::var("REGION_WATCH_PICK_APP") else { return };
        let Ok(title) = std::env::var("REGION_WATCH_PICK_TITLE") else {
            for w in xcap::Window::all().unwrap() {
                println!("WINDOW {:?} | {:?}", w.app_name().unwrap_or_default(), w.title().unwrap_or_default());
            }
            return;
        };
        match window_for_pick(&app, &title) {
            Ok((place, img)) => println!("PICKED place {}x{} at {},{} picture {}x{}", place.w, place.h, place.x, place.y, img.width(), img.height()),
            Err(e) => println!("PICKED nothing: {e}"),
        }
    }
    #[test]
    fn a_window_the_system_says_nothing_about_counts_as_minimised() {
        assert!(counts_as_minimised::<&str>(Ok(true)));
        assert!(!counts_as_minimised::<&str>(Ok(false)));
        assert!(counts_as_minimised(Err("macOS left \"on the screen\" out")), "not raised, so nothing is minimised again afterwards either");
    }

    /// On macOS a minimised window is not in the list at all, and the app's other window is
    /// offered for it: that one is not raised in its place.
    #[test]
    fn on_a_mac_only_the_window_with_the_watched_title_is_raised() {
        // the watched window "A" is minimised: only "B" is listed, and is what the watch is given
        let listed = [(7u32, "RWTwo".to_string(), "RW Two B".to_string())];
        let offered = match_window(&listed, "RWTwo", "RW Two A").and_then(|id| listed.iter().find(|w| w.0 == id)).unwrap();
        assert_eq!(offered.2, "RW Two B");
        assert!(!same_title(&offered.2, "RW Two A"), "not raised");
        assert!(same_title("RW Two A", "RW Two A"));
    }

    /// By hand: brings the window named as above to the front for some seconds, as "Pick on
    /// the window" and "Show on screen" do, then leaves it as it was found. With
    /// `REGION_WATCH_PICK_MINIMISE` (X11) the window is minimised first.
    #[test]
    #[ignore]
    fn raises_a_window_for_a_look() {
        let (Ok(app), Ok(title)) = (std::env::var("REGION_WATCH_PICK_APP"), std::env::var("REGION_WATCH_PICK_TITLE")) else { return };
        #[cfg(target_os = "linux")]
        if std::env::var_os("REGION_WATCH_PICK_MINIMISE").is_some() {
            let all = xcap::Window::all().unwrap();
            let open: Vec<_> = all.iter().filter_map(|w| Some((w.id().ok()?, w.app_name().ok()?, w.title().unwrap_or_default()))).collect();
            let id = match_window(&open, &app, &title).expect("the window is open");
            x11::minimise(id).unwrap();
            std::thread::sleep(std::time::Duration::from_secs(1));
            println!("RAISE minimised first: hidden {:?}", x11::hidden(id).ok());
        }
        match raise(&app, &title) {
            Some(raised) => {
                println!("RAISE done, it was minimised: {}", raised.minimised);
                std::thread::sleep(std::time::Duration::from_secs(1));
                println!("RAISE picture: {:?}", window_now(&app, &title).map(|(place, img)| (place.w, place.h, img.width(), img.height())).map_err(|_| "none"));
                std::thread::sleep(std::time::Duration::from_secs(4));
                raised.put_back();
                println!("RAISE put back");
            }
            None => println!("RAISE nothing: no such window, or this system does not allow it"),
        }
    }
    use image::Rgba;

    fn solid(w: u32, h: u32, c: [u8; 4]) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba(c))
    }

    #[test]
    fn same_picture_is_zero() {
        let a = solid(40, 20, [10, 20, 30, 255]);
        assert_eq!(diff(&a, &a.clone(), 0), (0.0, None));
    }

    #[test]
    fn changed_block_gives_its_share_and_box() {
        let a = solid(100, 50, [0, 0, 0, 255]);
        let mut b = a.clone();
        for y in 10..20 {
            for x in 30..80 {
                b.put_pixel(x, y, Rgba([255, 255, 255, 255]));
            }
        }
        let (pct, bbox) = diff(&a, &b, 0);
        assert!((pct - 10.0).abs() < 0.001, "{pct}");
        assert_eq!(bbox, Some([30, 10, 50, 10]));
    }

    #[test]
    fn faint_change_is_ignored_only_with_tolerance() {
        let a = solid(10, 10, [100, 100, 100, 255]);
        let b = solid(10, 10, [100, 100, 112, 255]);
        assert_eq!(diff(&a, &b, 24).0, 0.0);
        assert_eq!(diff(&a, &b, 0).0, 100.0);
    }

    #[test]
    fn different_sizes_count_as_fully_changed() {
        assert_eq!(diff(&solid(10, 10, [0; 4]), &solid(12, 10, [0; 4]), 0).0, 100.0);
    }

    #[test]
    fn crop_takes_the_asked_share_and_never_nothing() {
        let mut img = solid(200, 100, [0, 0, 0, 255]);
        img.put_pixel(100, 50, Rgba([255, 0, 0, 255]));
        let part = crop(&img, [0.5, 0.5, 0.25, 0.5]);
        assert_eq!(part.dimensions(), (50, 50));
        assert_eq!(part.get_pixel(0, 0), &Rgba([255, 0, 0, 255]));
        assert_eq!(crop(&img, [0.9, 0.9, 5.0, 5.0]).dimensions(), (20, 10));
        assert_eq!(crop(&img, [1.0, 1.0, 0.0, 0.0]).dimensions(), (1, 1));
    }

    #[test]
    fn a_window_is_found_by_title_or_as_the_apps_only_one() {
        let w = |id: u32, app: &str, title: &str| (id, app.to_string(), title.to_string());
        let open = [w(1, "Notepad", "a.txt"), w(2, "Notepad", "b.txt"), w(3, "Chart", "EUR 1.08")];
        assert_eq!(match_window(&open, "Notepad", "b.txt"), Some(2));
        assert_eq!(match_window(&open, "Notepad", "c.txt"), None, "two windows, neither has the title");
        assert_eq!(match_window(&open, "Chart", "EUR 1.07"), Some(3), "the title changed, but it is the only one");
        assert_eq!(match_window(&open, "Paint", "a.txt"), None);
    }

    #[test]
    fn a_remembered_window_is_only_followed_while_it_is_the_apps() {
        let w = |id: u32, app: &str, title: &str| (id, app.to_string(), title.to_string());
        // followed through a change of title, also beside a second window of the app
        let open = vec![w(1, "Chart", "EUR 1.08"), w(2, "Chart", "USD"), w(3, "Mail", "Inbox")];
        assert_eq!(followed(&open, "Chart", "EUR 1.07", Some(1)), Some(1));
        assert_eq!(followed(&open, "Chart", "EUR 1.07", None), None, "without the id there is no telling which");
        // the window closed and its id went to another app's window: not that one
        let open = vec![w(1, "Mail", "Inbox"), w(2, "Chart", "USD")];
        assert_eq!(followed(&open, "Chart", "EUR 1.07", Some(1)), Some(2), "the app's only window instead");
        let open = vec![w(1, "Mail", "Inbox")];
        assert_eq!(followed(&open, "Chart", "EUR 1.07", Some(1)), None, "the app has no window: wait, do not watch Mail");
        // gone altogether: the usual rule
        let open = vec![w(4, "Chart", "EUR 1.07"), w(5, "Chart", "USD")];
        assert_eq!(followed(&open, "Chart", "EUR 1.07", Some(1)), Some(4));
    }

    /// Needs a real desktop with at least one window open: `cargo test -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn an_open_window_is_listed_and_captured() {
        let open = windows().unwrap();
        for w in &open {
            println!("window {} [{}] \"{}\" {}x{}", w.id, w.app, w.title, w.picture.width(), w.picture.height());
        }
        let first = open.first().expect("a window is open");
        let mut last = None;
        let whole = capture_window(&first.app, &first.title, None, &mut last).unwrap();
        assert_eq!(whole.dimensions(), first.picture.dimensions());
        assert!(last.is_some());
        let half = capture_window(&first.app, &first.title, Some([0.0, 0.0, 0.5, 0.5]), &mut last).unwrap();
        assert_eq!(half.dimensions(), ((whole.width() as f32 / 2.0).round() as u32, (whole.height() as f32 / 2.0).round() as u32));
        assert!(matches!(capture_window("No such app", "none", None, &mut None), Err(Miss::Waiting(_))));
    }

    /// Needs a real desktop: `cargo test -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn capture_returns_the_asked_size() {
        for m in xcap::Monitor::all().unwrap() {
            println!("monitor {} at {},{} size {}x{} scale {}", m.name().unwrap(), m.x().unwrap(), m.y().unwrap(), m.width().unwrap(), m.height().unwrap(), m.scale_factor().unwrap());
            let full = m.capture_image().unwrap();
            println!("  full capture {}x{}", full.width(), full.height());
            let r = Rect { x: m.x().unwrap() + 100, y: m.y().unwrap() + 100, w: 300, h: 200 };
            let part = capture(r).unwrap();
            // macOS takes the region in points and gives back the screen's real pixels.
            let scale = if cfg!(target_os = "macos") { m.scale_factor().unwrap().round() as u32 } else { 1 };
            assert_eq!(part.dimensions(), (300 * scale, 200 * scale));
            let crop = image::imageops::crop_imm(&full, 100 * scale, 100 * scale, 300 * scale, 200 * scale).to_image();
            println!("  region vs crop of full: {:.2}% different", diff(&part, &crop, 8).0);
        }
    }
}
