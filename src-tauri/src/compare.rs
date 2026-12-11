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

/// One window of another app, as the system lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub id: u32,
    pub app: String,
    pub title: String,
    /// It is among the windows that can be looked at now. False for one that exists but is
    /// away: on macOS minimised or on another desktop, on Windows on another desktop.
    pub shown: bool,
}

/// What a watch remembers of its window from one look to the next: the id it had, and
/// the ids of the app's other windows at that time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    pub id: Option<u32>,
    pub others: Vec<u32>,
}

impl Seen {
    fn note(&mut self, all: &[Listed], app: &str, id: u32) {
        self.id = Some(id);
        self.others = all.iter().filter(|w| w.app == app && w.id != id).map(|w| w.id).collect();
    }
}

/// Where the window a watch means is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Found {
    /// Among the windows that can be looked at.
    Here(u32),
    /// It exists, but cannot be looked at now: wait for it, and take no other.
    Away(u32),
    /// There is no such window.
    Gone,
}

/// Which window a watch for `app` and `title` means, among all the windows there are:
///
/// 1. the window it looked at the last time (`seen.id`), for as long as it exists and is
///    still the app's, whatever its title has become and whether or not it can be seen
///    now. (The system hands a closed window's id to a later window, which may be another
///    app's: that one is not taken in its place.)
/// 2. otherwise the app's window with the watched title;
/// 3. otherwise the app's only window, its title having changed: but never a window that
///    was already there beside the watched one at the last look (`seen.others`). That is
///    another window, not the watched one under a new title.
///
/// With several windows and no matching title there is no telling, so none.
pub fn find(all: &[Listed], app: &str, title: &str, seen: &Seen) -> Found {
    let of_app: Vec<&Listed> = all.iter().filter(|w| w.app == app).collect();
    let kept = seen.id.and_then(|id| of_app.iter().find(|w| w.id == id));
    let named = || of_app.iter().find(|w| w.title == title);
    let only = || match of_app.as_slice() {
        [only] if !seen.others.contains(&only.id) => Some(only),
        _ => None,
    };
    match kept.or_else(named).or_else(only) {
        Some(w) if w.shown => Found::Here(w.id),
        Some(w) => Found::Away(w.id),
        None => Found::Gone,
    }
}

/// What is said of a window that exists but cannot be looked at now.
#[cfg(target_os = "macos")]
const AWAY: &str = "The window is minimised or on another desktop right now.";
#[cfg(not(target_os = "macos"))]
const AWAY: &str = "The window is on another desktop right now.";

/// The windows of other apps: those that can be looked at, as the capture library gives
/// them, and the list for `find`, which has the ones that are away as well.
fn listing() -> Result<(Vec<xcap::Window>, Vec<Listed>), String> {
    let all = xcap::Window::all().map_err(|e| e.to_string())?;
    let own = std::process::id();
    let mut list: Vec<Listed> = all.iter().filter(|w| w.pid().ok() != Some(own)).filter_map(|w| Some(Listed { id: w.id().ok()?, app: w.app_name().ok()?, title: w.title().unwrap_or_default(), shown: true })).collect();
    away::add(&mut list);
    Ok((all, list))
}

/// The windows the capture library leaves out although they exist. Without them a watch
/// whose window is away would see the app with one window less, and could take the app's
/// other window for its own under a new title.
#[cfg(target_os = "macos")]
mod away {
    use super::Listed;
    use objc2_core_foundation::{CFDictionary, CFNumber, CFNumberType, CFString, CGRect};
    use objc2_core_graphics::{CGRectMakeWithDictionaryRepresentation, CGWindowListCopyWindowInfo, CGWindowListOption};
    use std::ffi::c_void;

    fn value(of: &CFDictionary, key: &str) -> Option<*const c_void> {
        let key = CFString::from_str(key);
        let key: *const CFString = key.as_ref();
        // SAFETY: a lookup in a dictionary the system gave, with a string key as it uses.
        let got = unsafe { of.value(key.cast()) };
        (!got.is_null()).then_some(got)
    }

    fn number(of: &CFDictionary, key: &str) -> Option<i32> {
        let n = value(of, key)? as *const CFNumber;
        let mut out: i32 = 0;
        // SAFETY: these keys hold numbers, and the place written to is an i32 as asked for.
        unsafe { (*n).value(CFNumberType::IntType, &mut out as *mut i32 as *mut c_void) }.then_some(out)
    }

    fn text(of: &CFDictionary, key: &str) -> Option<String> {
        let t = value(of, key)? as *const CFString;
        // SAFETY: these keys hold strings.
        Some(unsafe { (*t).to_string() })
    }

    fn size(of: &CFDictionary) -> Option<(f64, f64)> {
        let bounds = value(of, "kCGWindowBounds")? as *const CFDictionary;
        let mut r = CGRect::default();
        // SAFETY: the bounds are a dictionary made for exactly this call.
        unsafe { CGRectMakeWithDictionaryRepresentation(Some(&*bounds), &mut r) }.then_some((r.size.width, r.size.height))
    }

    /// macOS: the capture library asks for the windows on the screen only. A minimised
    /// window, and one on another desktop (a full-screen window has its own), are found
    /// by asking for all windows. Among those are many that are no windows to the eye;
    /// kept are ordinary ones (layer 0) with a title and a size, that may be captured.
    pub fn add(list: &mut Vec<Listed>) {
        let own = std::process::id() as i32;
        let Some(all) = CGWindowListCopyWindowInfo(CGWindowListOption::OptionAll | CGWindowListOption::ExcludeDesktopElements, 0) else { return };
        for i in 0..all.count() {
            // SAFETY: an index below the count; every entry is a dictionary about one window.
            let entry = unsafe { all.value_at_index(i) } as *const CFDictionary;
            if entry.is_null() {
                continue;
            }
            // SAFETY: not null, and it lives as long as the list.
            let entry = unsafe { &*entry };
            let one = || {
                let id = number(entry, "kCGWindowNumber")? as u32;
                if list.iter().any(|w| w.id == id) || number(entry, "kCGWindowLayer")? != 0 || number(entry, "kCGWindowSharingState")? == 0 || number(entry, "kCGWindowOwnerPID")? == own {
                    return None;
                }
                let (w, h) = size(entry)?;
                let title = text(entry, "kCGWindowName")?;
                if title.trim().is_empty() || w < 64.0 || h < 64.0 {
                    return None;
                }
                Some(Listed { id, app: text(entry, "kCGWindowOwnerName")?, title, shown: false })
            };
            if let Some(found) = one() {
                list.push(found);
            }
        }
    }
}

#[cfg(windows)]
mod away {
    use super::Listed;
    use std::collections::HashMap;
    use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM};
    use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowLongPtrW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, GWL_EXSTYLE, WS_EX_TOOLWINDOW};

    unsafe extern "system" fn collect(window: HWND, into: LPARAM) -> BOOL {
        // SAFETY: `into` is the list `add` passed, alive for the whole enumeration.
        unsafe { (*(into as *mut Vec<HWND>)).push(window) };
        1
    }

    fn pid(window: HWND) -> u32 {
        let mut pid = 0u32;
        // SAFETY: a plain question about a window handle.
        unsafe { GetWindowThreadProcessId(window, &mut pid) };
        pid
    }

    /// The program file a process runs: two windows of the same file are the same app.
    fn program(pid: u32) -> Option<String> {
        // SAFETY: the process is opened only to ask its file name, into a buffer of the
        // stated size, and closed again.
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return None;
            }
            let mut name = [0u16; 1024];
            let mut len = name.len() as u32;
            let ok = QueryFullProcessImageNameW(process, 0, name.as_mut_ptr(), &mut len) != 0;
            CloseHandle(process);
            ok.then(|| String::from_utf16_lossy(&name[..len as usize]).to_lowercase())
        }
    }

    /// Windows: the capture library leaves out the windows the system hides for itself
    /// ("cloaked"), which is what a window on another virtual desktop is. (A minimised
    /// window is in its list.) They are added under the app name of a listed window of the
    /// same program; with none such there is no window that could be taken in its place.
    pub fn add(list: &mut Vec<Listed>) {
        let mut handles: Vec<HWND> = Vec::new();
        // SAFETY: `collect` only pushes each handle into the list given here.
        unsafe { EnumWindows(Some(collect), &mut handles as *mut Vec<HWND> as LPARAM) };
        let own = std::process::id();
        let mut programs: HashMap<u32, Option<String>> = HashMap::new();
        let mut program_of = |pid: u32| programs.entry(pid).or_insert_with(|| program(pid)).clone();
        let apps: Vec<(String, String)> = list.iter().filter_map(|w| Some((program_of(pid(w.id as usize as HWND))?, w.app.clone()))).collect();
        for window in handles {
            let id = window as usize as u32;
            if list.iter().any(|w| w.id == id) || pid(window) == own {
                continue;
            }
            // SAFETY: plain questions about a window handle the system just listed; the
            // buffers are of the stated sizes.
            let title = unsafe {
                let mut cloaked = 0u32;
                let asked = DwmGetWindowAttribute(window, DWMWA_CLOAKED as u32, &mut cloaked as *mut u32 as *mut _, 4);
                if IsWindowVisible(window) == 0 || asked != 0 || cloaked == 0 || GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0 {
                    continue;
                }
                let mut text = [0u16; 512];
                let len = GetWindowTextW(window, text.as_mut_ptr(), text.len() as i32).max(0) as usize;
                String::from_utf16_lossy(&text[..len])
            };
            if title.trim().is_empty() {
                continue;
            }
            let Some(program) = program_of(pid(window)) else { continue };
            if let Some((_, app)) = apps.iter().find(|a| a.0 == program) {
                list.push(Listed { id, app: app.clone(), title, shown: false });
            }
        }
    }
}

/// Linux (X11): the window manager's list has every window, minimised ones and those on
/// other workspaces too, and the capture library gives them all.
#[cfg(target_os = "linux")]
mod away {
    pub fn add(_list: &mut Vec<super::Listed>) {}
}

/// The window a watch for `app` and `title` means, as it is now: where it is on the desktop
/// (in the units of `Rect`) and its picture. `Waiting` when it is not open or minimized.
pub fn window_now(app: &str, title: &str) -> Result<(Rect, RgbaImage), Miss> {
    #[cfg(target_os = "linux")]
    if crate::wayland::active() {
        return Err(Miss::Failed(crate::wayland::WINDOWS.into()));
    }
    let (all, list) = listing().map_err(Miss::Failed)?;
    let id = match find(&list, app, title, &Seen::default()) {
        Found::Here(id) => Some(id),
        Found::Away(_) => return Err(Miss::Waiting(AWAY.into())),
        Found::Gone => None,
    };
    let win = id.and_then(|id| all.iter().find(|w| w.id().ok() == Some(id))).ok_or_else(|| Miss::Waiting(format!("The {app} window is not open right now.")))?;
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

/// Gives the keyboard to a window of this app, by its title. On X11 a window manager
/// leaves the keyboard with the window that was brought forward last: after `raise`, that
/// is the watched window, and the keys meant for the picker sheet over it (Esc, Enter, the
/// arrows) would go to the watched program. Asked the way `raise` asks, the sheet gets it.
/// The window is new, so it is looked for a few times. Nothing to do on other systems,
/// where the sheet takes the keyboard when it is shown, and on Wayland, where no program
/// may ask.
pub fn take_keyboard(title: &str) {
    #[cfg(target_os = "linux")]
    if !crate::wayland::active() {
        let title = title.to_string();
        std::thread::spawn(move || {
            for _ in 0..20 {
                if let Ok(Some(window)) = x11::own(&title) {
                    let _ = x11::activate(window);
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });
    }
    #[cfg(not(target_os = "linux"))]
    let _ = title;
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
    let (all, list) = listing().ok()?;
    // a window that is away is left where it is
    let Found::Here(id) = find(&list, app, title, &Seen::default()) else { return None };
    #[cfg(not(target_os = "macos"))]
    let _ = &all;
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
        // The app is brought forward only for a window that carries the watched title
        // itself, not for the app's only window taken for it under a new title: should
        // the list of windows that are away ever be incomplete, no other window's app
        // is raised by mistake.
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
#[cfg(target_os = "macos")]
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

    /// This program's own window with this title, once the window manager has it.
    pub fn own(title: &str) -> Result<Option<u32>, Fail> {
        let (conn, screen) = x11rb::connect(None)?;
        let root = conn.setup().roots.get(screen).ok_or("no screen")?.root;
        let atom = |name: &[u8]| -> Result<u32, Fail> { Ok(conn.intern_atom(false, name)?.reply()?.atom) };
        let (list, pid, name, utf8) = (atom(b"_NET_CLIENT_LIST")?, atom(b"_NET_WM_PID")?, atom(b"_NET_WM_NAME")?, atom(b"UTF8_STRING")?);
        let windows = conn.get_property(false, root, list, AtomEnum::WINDOW, 0, 4096)?.reply()?;
        for window in windows.value32().into_iter().flatten() {
            let of = conn.get_property(false, window, pid, AtomEnum::CARDINAL, 0, 1)?.reply()?;
            if of.value32().and_then(|mut v| v.next()) != Some(std::process::id()) {
                continue;
            }
            let called = conn.get_property(false, window, name, utf8, 0, 1024)?.reply()?;
            if called.value == title.as_bytes() {
                return Ok(Some(window));
            }
        }
        Ok(None)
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
        let (_, list) = listing()?;
        let handle = match find(&list, app, title, &Seen::default()) {
            Found::Here(id) => Some(id as usize as windows_sys::Win32::Foundation::HWND),
            _ => None,
        };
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
        Miss::Waiting(w) if w == AWAY => format!("{} Bring it up, then pick the part.", AWAY.replace(" right now", "")),
        Miss::Waiting(w) if w.contains("minimised") => "The window is minimised. Open it, then pick the part.".to_string(),
        other => why(other),
    })
}

/// Captures the window a watch follows, wherever it is now and whatever covers it.
/// `seen` is what the watch knows of it from the last look (see `find`): while that
/// window exists it is the one, even if its title has changed since, and while it is
/// away the watch waits for it.
pub fn capture_window(app: &str, title: &str, area: Option<[f32; 4]>, seen: &mut Seen) -> Result<RgbaImage, Miss> {
    #[cfg(target_os = "linux")]
    if crate::wayland::active() {
        return Err(Miss::Failed(crate::wayland::WINDOWS.into()));
    }
    let (all, list) = listing().map_err(Miss::Failed)?;
    let id = match find(&list, app, title, seen) {
        Found::Here(id) => id,
        Found::Away(id) => {
            seen.note(&list, app, id);
            return Err(Miss::Waiting(format!("Waiting: {}{}", AWAY[..1].to_lowercase(), &AWAY[1..]).replace(" right now", "")));
        }
        Found::Gone => {
            // what stood beside it stays known: none of those is the watched window
            seen.id = None;
            return Err(Miss::Waiting(format!("Waiting for the {app} window to be open.")));
        }
    };
    seen.note(&list, app, id);
    let Some(win) = all.iter().find(|w| w.id().ok() == Some(id)) else {
        return Err(Miss::Waiting(format!("Waiting for the {app} window to be open.")));
    };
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
            for w in listing().unwrap().1 {
                println!("WINDOW {} {:?} | {:?} | {}", w.id, w.app, w.title, if w.shown { "shown" } else { "away" });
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
            let (_, list) = listing().unwrap();
            println!("RAISE the app's windows: {:?}", list.iter().filter(|w| w.app == app).collect::<Vec<_>>());
            let found = find(&list, &app, &title, &Seen::default());
            println!("RAISE found: {found:?}");
            let (Found::Here(id) | Found::Away(id)) = found else { panic!("there is no such window") };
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

    fn here(id: u32, app: &str, title: &str) -> Listed {
        Listed { id, app: app.into(), title: title.into(), shown: true }
    }
    fn away(id: u32, app: &str, title: &str) -> Listed {
        Listed { shown: false, ..here(id, app, title) }
    }
    fn seen(id: u32, others: &[u32]) -> Seen {
        Seen { id: Some(id), others: others.to_vec() }
    }

    #[test]
    fn a_window_is_found_by_title_or_as_the_apps_only_one() {
        let new = Seen::default();
        let all = [here(1, "Notepad", "a.txt"), here(2, "Notepad", "b.txt"), here(3, "Chart", "EUR 1.08")];
        assert_eq!(find(&all, "Notepad", "b.txt", &new), Found::Here(2));
        assert_eq!(find(&all, "Notepad", "c.txt", &new), Found::Gone, "two windows, neither has the title");
        assert_eq!(find(&all, "Chart", "EUR 1.07", &new), Found::Here(3), "the title changed, but it is the only one");
        assert_eq!(find(&all, "Paint", "a.txt", &new), Found::Gone);
    }

    #[test]
    fn a_remembered_window_is_only_followed_while_it_is_the_apps() {
        // followed through a change of title, also beside a second window of the app
        let all = [here(1, "Chart", "EUR 1.08"), here(2, "Chart", "USD"), here(3, "Mail", "Inbox")];
        assert_eq!(find(&all, "Chart", "EUR 1.07", &seen(1, &[2])), Found::Here(1));
        assert_eq!(find(&all, "Chart", "EUR 1.07", &Seen::default()), Found::Gone, "without the id there is no telling which");
        // the window closed and its id went to another app's window: not that one
        let all = [here(1, "Mail", "Inbox")];
        assert_eq!(find(&all, "Chart", "EUR 1.07", &seen(1, &[])), Found::Gone, "the app has no window: wait, do not watch Mail");
        // gone altogether, and a window with the title is there: that one
        let all = [here(4, "Chart", "EUR 1.07"), here(5, "Chart", "USD")];
        assert_eq!(find(&all, "Chart", "EUR 1.07", &seen(1, &[2])), Found::Here(4));
    }

    /// The window lists of a Mac with a test app of two windows, "RW Two A" (id 11, the
    /// watched one) and "RW Two B" (id 12), and Terminal: the cases tried there by hand.
    #[test]
    fn a_watch_never_takes_the_apps_other_window_for_its_own() {
        let (app, title) = ("RWTwo", "RW Two A");
        let terminal = here(30, "Terminal", "zsh");
        for known in [Seen::default(), seen(11, &[12])] {
            // A behind B, and B in front of everything: A is there to be looked at
            let all = [terminal.clone(), here(12, app, "RW Two B"), here(11, app, title)];
            assert_eq!(find(&all, app, title, &known), Found::Here(11));
            let all = [here(12, app, "RW Two B"), terminal.clone(), here(11, app, title)];
            assert_eq!(find(&all, app, title, &known), Found::Here(11));
            // A minimised, or full screen on a desktop of its own: only B is on the screen
            let all = [terminal.clone(), here(12, app, "RW Two B"), away(11, app, title)];
            assert_eq!(find(&all, app, title, &known), Found::Away(11), "wait for A; B is not it");
        }
        // what 0.6.2 saw in that case, the list without A: with what the watch knows, not B
        let all = [terminal.clone(), here(12, app, "RW Two B")];
        assert_eq!(find(&all, app, title, &seen(11, &[12])), Found::Gone);
        // A away and its title changed meanwhile: still A, by its id
        let all = [here(12, app, "RW Two B"), away(11, app, "RW Two A*")];
        assert_eq!(find(&all, app, title, &seen(11, &[12])), Found::Away(11));
        assert_eq!(find(&all, app, title, &Seen::default()), Found::Gone, "a new watch cannot tell which: none");
        // A closed and B given another title: B stood beside A, so it is not A
        let all = [terminal.clone(), here(12, app, "RW Two C")];
        assert_eq!(find(&all, app, title, &seen(11, &[12])), Found::Gone);
        // and it stays so on the looks after, when the id is forgotten
        assert_eq!(find(&all, app, title, &Seen { id: None, others: vec![12] }), Found::Gone);
        // an app with one window whose title changed: the same window by its id
        let all = [terminal.clone(), here(11, app, "RW Two A (edited)")];
        assert_eq!(find(&all, app, title, &seen(11, &[])), Found::Here(11));
        // the app was closed and opened again: its one window is a new one, and is taken
        let all = [terminal.clone(), here(40, app, "RW Two A (edited)")];
        assert_eq!(find(&all, app, title, &seen(11, &[])), Found::Here(40));
        assert_eq!(find(&all, app, title, &Seen { id: None, others: vec![12] }), Found::Here(40));
        // A is back after being away: the same window again
        let all = [here(11, app, title), here(12, app, "RW Two B")];
        assert_eq!(find(&all, app, title, &seen(11, &[12])), Found::Here(11));
    }

    #[test]
    fn what_a_watch_remembers_is_its_window_and_the_ones_beside_it() {
        let all = [here(11, "RWTwo", "A"), away(12, "RWTwo", "B"), here(30, "Terminal", "zsh")];
        let mut known = Seen::default();
        known.note(&all, "RWTwo", 11);
        assert_eq!(known, seen(11, &[12]));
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
        let mut last = Seen::default();
        let whole = capture_window(&first.app, &first.title, None, &mut last).unwrap();
        assert_eq!(whole.dimensions(), first.picture.dimensions());
        assert!(last.id.is_some());
        let half = capture_window(&first.app, &first.title, Some([0.0, 0.0, 0.5, 0.5]), &mut last).unwrap();
        assert_eq!(half.dimensions(), ((whole.width() as f32 / 2.0).round() as u32, (whole.height() as f32 / 2.0).round() as u32));
        assert!(matches!(capture_window("No such app", "none", None, &mut Seen::default()), Err(Miss::Waiting(_))));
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
