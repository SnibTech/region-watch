//! The command line: `region-watch list`, `add`, `wait` and so on, for scripts and agents on
//! this computer. The command talks to the running app over a channel only the same user
//! can reach (a named pipe on Windows, a Unix socket elsewhere), and only while the switch
//! in Settings is on.
//!
//! What can be asked is the closed list in `Request`: read watches and changes, make a watch
//! without actions, pause or resume one. Nothing here deletes, edits, touches actions or
//! settings, and a request with any field this file does not know is refused whole. The
//! limits are held on the app's side, since anything can write to the channel.

use crate::store::{self, Config, Event, Watch, WindowTarget};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The first argument that makes the program answer on the command line instead of opening.
pub const COMMANDS: &[&str] = &["status", "list", "windows", "add", "pause", "resume", "history", "wait", "mcp", "help"];

/// The longest request, in bytes.
pub const MAX_LINE: usize = 8192;
/// How many `wait`s can be open at once.
pub const MAX_WAITS: usize = 16;
/// How many connections are answered at once; one more is closed unanswered.
const MAX_OPEN: usize = 64;
pub const MAX_HISTORY: usize = 200;
/// The longest a `wait` lasts, and how long it lasts when no time is given: a day.
pub const MAX_WAIT_S: u64 = 86_400;
/// `add` is refused once there are this many watches.
pub const MAX_WATCHES: usize = 50;

#[derive(Deserialize, Debug, PartialEq)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Status {},
    List {},
    Windows {},
    Add {
        name: String,
        /// x, y, width, height on the desktop.
        #[serde(default)]
        region: Option<[i64; 4]>,
        /// The id of a window from `windows`.
        #[serde(default)]
        window: Option<u32>,
        #[serde(default)]
        interval_ms: Option<u64>,
        #[serde(default)]
        threshold: Option<f32>,
        #[serde(default)]
        quiet_s: Option<u64>,
        #[serde(default)]
        notify: Option<bool>,
        #[serde(default)]
        paused: Option<bool>,
    },
    Pause { watch: String },
    Resume { watch: String },
    History {
        watch: String,
        #[serde(default)]
        limit: Option<usize>,
    },
    Wait {
        watch: String,
        #[serde(default)]
        timeout_s: Option<u64>,
        /// Give the first change recorded after this time, not only one from now on.
        #[serde(default)]
        since: Option<i64>,
    },
}

/// A window a watch can follow.
pub struct Open {
    pub id: u32,
    pub app: String,
    pub title: String,
    pub w: u32,
    pub h: u32,
}

/// What the command line reaches of the app. Everything it can do goes through these.
pub trait Host: Send + Sync + 'static {
    fn version(&self) -> String;
    fn paused_all(&self) -> bool;
    /// The watches and settings as they are now.
    fn config(&self) -> Config;
    fn windows(&self) -> Result<Vec<Open>, String>;
    /// Lets `step` change the watches, then saves and shows them in the window. `step` says
    /// which watch, if any, has to take its first picture again.
    fn change(&self, step: &mut dyn FnMut(&mut Config) -> Result<Option<String>, String>) -> Result<(), String>;
    /// The channel is in trouble while its switch is on: say so in the window.
    fn trouble(&self, why: String);
    /// What the window says under a watch that cannot see its area now, and whether that is
    /// only a wait (its window is away, this app's own window lies on it) or a problem.
    fn seeing(&self, id: &str) -> Option<(String, bool)>;
}

/// Tries `make` until it works or `stop` is set, with `pause` in between, and tells why it
/// does not work once, after `patience` tries. So a channel that cannot go on is never
/// silently dead: it keeps trying, and the window says what is wrong.
#[cfg_attr(not(windows), allow(dead_code))]
fn until_made<T>(mut make: impl FnMut() -> Result<T, String>, stop: &AtomicBool, pause: Duration, patience: usize, tell: &mut dyn FnMut(String)) -> Option<T> {
    let mut tries = 0;
    loop {
        if stop.load(Ordering::SeqCst) {
            return None;
        }
        match make() {
            Ok(made) => return Some(made),
            Err(why) => {
                tries += 1;
                if tries == patience {
                    tell(why);
                }
                std::thread::sleep(pause);
            }
        }
    }
}

/// One client on the channel.
pub trait Conn: Read + Write + Send {
    /// How many bytes can be read without waiting; None when the other end has gone.
    fn ready(&mut self) -> Option<usize>;
}

/// What the connections of one open channel share.
pub struct State {
    stop: AtomicBool,
    waits: AtomicUsize,
    open: AtomicUsize,
    /// How long a client has to send its request.
    pub request: Duration,
    /// How often a `wait` looks for the change.
    pub tick: Duration,
    /// How long `add` gives the watching loop to take its first look at the new watch, so
    /// that the answer can already say when the watch cannot see its area.
    pub settle: Duration,
}

impl Default for State {
    fn default() -> Self {
        State { stop: AtomicBool::new(false), waits: AtomicUsize::new(0), open: AtomicUsize::new(0), request: Duration::from_secs(3), tick: Duration::from_millis(250), settle: Duration::from_millis(600) }
    }
}

fn fail(code: &str, error: impl Into<String>) -> Value {
    json!({ "ok": false, "code": code, "error": error.into() })
}

fn iso(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms).map(|t| t.format("%Y-%m-%dT%H:%M:%SZ").to_string()).unwrap_or_default()
}

fn change(folder: &Path, e: &Event) -> Value {
    let dir = folder.join(&e.watch);
    let mut v = json!({
        "time": e.time,
        "time_iso": iso(e.time),
        "watch": e.watch,
        "name": e.name,
        "percent": (e.percent as f64 * 10.0).round() / 10.0,
        "before": dir.join(&e.before).to_string_lossy(),
        "after": dir.join(&e.after).to_string_lossy(),
        "box": e.bbox,
        "w": e.w,
        "h": e.h,
        "notified": e.notified,
        "quiet": e.quiet,
    });
    if let Some(why) = &e.skipped {
        v["skipped"] = json!(why);
    }
    v
}

/// How the watch is doing, in the window's own words: "watching", "paused", "waiting" (it
/// cannot see its area for now, and why) or "problem" (and what). A watch that is not
/// watching records no change, which a caller has to be able to tell from a still picture.
fn doing(host: &dyn Host, w: &Watch) -> (&'static str, Option<String>) {
    if !w.enabled {
        return ("paused", Some("The watch is paused.".into()));
    }
    if host.paused_all() {
        return ("paused", Some("All watches are paused.".into()));
    }
    match host.seeing(&w.id) {
        Some((why, true)) => ("waiting", Some(why)),
        Some((why, false)) => ("problem", Some(why)),
        None => ("watching", None),
    }
}

/// A watch as the command line shows it: how many actions it has, never what they are.
fn shown(host: &dyn Host, folder: &Path, w: &Watch) -> Value {
    let (state, note) = doing(host, w);
    let mut v = json!({
        "id": w.id,
        "name": w.name,
        "kind": if w.window.is_some() { "window" } else { "region" },
        "w": w.w,
        "h": w.h,
        "interval_ms": w.interval_ms,
        "threshold": (w.threshold as f64 * 100.0).round() / 100.0,
        "quiet_s": w.quiet_s,
        "notify": w.notify,
        "enabled": w.enabled,
        "state": state,
        "note": note,
        "actions": w.trigger.actions.len(),
        "last_change": store::read_events(&folder.join(&w.id), 1).first().map(|e| e.time),
    });
    match &w.window {
        Some(t) => v["window"] = json!({ "app": t.app, "title": t.title }),
        None => {
            v["x"] = json!(w.x);
            v["y"] = json!(w.y);
        }
    }
    v
}

/// The watch with this id, or the only one with this name.
fn find<'a>(cfg: &'a Config, key: &str) -> Result<&'a Watch, Value> {
    if let Some(w) = cfg.watches.iter().find(|w| w.id == key) {
        return Ok(w);
    }
    let mut named = cfg.watches.iter().filter(|w| w.name == key);
    match (named.next(), named.next()) {
        (Some(w), None) => Ok(w),
        (Some(_), Some(_)) => Err(fail("ambiguous", format!("More than one watch is named \"{key}\". Use its id."))),
        _ => Err(fail("no_such_watch", format!("There is no watch \"{key}\"."))),
    }
}

/// Gives a `wait` its place back when it ends, however it ends.
struct Slot<'a>(&'a AtomicUsize);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn take(count: &AtomicUsize, most: usize) -> Option<Slot<'_>> {
    let mut n = count.load(Ordering::SeqCst);
    while n < most {
        match count.compare_exchange(n, n + 1, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return Some(Slot(count)),
            Err(now) => n = now,
        }
    }
    None
}

/// Answers one request. None when the client went away while waiting: nobody is there to tell.
pub fn answer(host: &dyn Host, state: &State, request: Request, conn: &mut dyn Conn) -> Option<Value> {
    let cfg = host.config();
    let folder = std::path::PathBuf::from(&cfg.settings.folder);
    Some(match request {
        Request::Status {} => json!({ "ok": true, "version": host.version(), "on": true, "watches": cfg.watches.len(), "paused_all": host.paused_all(), "system": std::env::consts::OS }),
        Request::List {} => json!({ "ok": true, "watches": cfg.watches.iter().map(|w| shown(host, &folder, w)).collect::<Vec<_>>() }),
        Request::Windows {} => match host.windows() {
            Ok(open) => json!({ "ok": true, "windows": open.iter().map(|o| json!({ "id": o.id, "app": o.app, "title": o.title })).collect::<Vec<_>>() }),
            Err(why) => fail("refused", why),
        },
        Request::Add { name, region, window, interval_ms, threshold, quiet_s, notify, paused } => {
            let mut watch = Watch {
                id: String::new(),
                name,
                x: 0,
                y: 0,
                w: 0,
                h: 0,
                interval_ms: interval_ms.unwrap_or(2000),
                threshold: threshold.unwrap_or(1.5),
                ignore_faint: true,
                quiet_s: quiet_s.unwrap_or(30),
                notify: notify.unwrap_or(true),
                enabled: !paused.unwrap_or(false),
                window: None,
                // never from the request: a watch made here has no conditions and no actions
                trigger: Default::default(),
            };
            match (region, window) {
                (Some([x, y, w, h]), None) => {
                    let (Ok(x), Ok(y), Ok(w), Ok(h)) = (i32::try_from(x), i32::try_from(y), u32::try_from(w), u32::try_from(h)) else {
                        return Some(fail("bad_request", "The region is x, y, width and height in pixels."));
                    };
                    if w > store::SIZE_MAX || h > store::SIZE_MAX || x.abs() > store::PLACE_MAX || y.abs() > store::PLACE_MAX {
                        return Some(fail("bad_request", "That region is beyond any screen."));
                    }
                    (watch.x, watch.y, watch.w, watch.h) = (x, y, w, h);
                }
                (None, Some(id)) => {
                    let open = match host.windows() {
                        Ok(open) => open,
                        Err(why) => return Some(fail("refused", why)),
                    };
                    let Some(o) = open.into_iter().find(|o| o.id == id) else {
                        return Some(fail("refused", "There is no such window now. Ask for the windows again."));
                    };
                    (watch.w, watch.h) = (o.w, o.h);
                    watch.window = Some(WindowTarget { app: o.app, title: o.title, area: None });
                }
                _ => return Some(fail("bad_request", "Give either a region or a window.")),
            }
            if watch.window.is_none() && (watch.w < 8 || watch.h < 8) {
                return Some(fail("refused", "The region has to be at least 8 by 8."));
            }
            if let Err(why) = watch.check() {
                return Some(fail("refused", why));
            }
            let mut made = None;
            let done = host.change(&mut |cfg| {
                if cfg.watches.len() >= MAX_WATCHES {
                    return Err(format!("There are already {MAX_WATCHES} watches."));
                }
                let mut n = store::now_ms();
                while cfg.watches.iter().any(|w| w.id == format!("w{n}")) {
                    n += 1;
                }
                watch.id = format!("w{n}");
                cfg.watches.push(watch.clone());
                made = Some(watch.clone());
                Ok(Some(watch.id.clone()))
            });
            if let (Ok(()), Some(w)) = (&done, &made) {
                let until = Instant::now() + state.settle;
                while w.enabled && !host.paused_all() && host.seeing(&w.id).is_none() && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            match (done, made) {
                (Ok(()), Some(w)) => json!({ "ok": true, "watch": shown(host, &folder, &w) }),
                (Err(why), _) => fail("refused", why),
                _ => fail("refused", "The watch was not made."),
            }
        }
        Request::Pause { watch } => return Some(enable(host, &cfg, &folder, &watch, false)),
        Request::Resume { watch } => return Some(enable(host, &cfg, &folder, &watch, true)),
        Request::History { watch, limit } => match find(&cfg, &watch) {
            Ok(w) => {
                let mut events = store::read_events(&folder.join(&w.id), limit.unwrap_or(20).clamp(1, MAX_HISTORY));
                events.sort_by_key(|e| -e.time);
                json!({ "ok": true, "changes": events.iter().map(|e| change(&folder, e)).collect::<Vec<_>>() })
            }
            Err(no) => no,
        },
        Request::Wait { watch, timeout_s, since } => {
            let id = match find(&cfg, &watch) {
                Ok(w) => w.id.clone(),
                Err(no) => return Some(no),
            };
            let Some(_slot) = take(&state.waits, MAX_WAITS) else {
                return Some(fail("refused", format!("{MAX_WAITS} waits are already open.")));
            };
            let from = since.unwrap_or_else(store::now_ms);
            let until = Instant::now() + Duration::from_secs(timeout_s.unwrap_or(MAX_WAIT_S).min(MAX_WAIT_S));
            loop {
                conn.ready()?;
                let cfg = host.config();
                if !cfg.settings.cli || state.stop.load(Ordering::SeqCst) {
                    return Some(fail("off", "The command line was switched off in Region Watch's Settings."));
                }
                let Some(w) = cfg.watches.iter().find(|w| w.id == id) else {
                    return Some(fail("no_such_watch", "The watch was deleted."));
                };
                let folder = std::path::PathBuf::from(&cfg.settings.folder);
                // a change counts when it was recorded after the wait began, or after `since`
                let mut events = store::read_events(&folder.join(&id), MAX_HISTORY);
                events.sort_by_key(|e| e.time);
                if let Some(e) = events.iter().find(|e| e.time > from) {
                    return Some(json!({ "ok": true, "change": change(&folder, e) }));
                }
                if host.paused_all() {
                    return Some(fail("paused", "All watches are paused."));
                }
                if !w.enabled {
                    return Some(fail("paused", "The watch is paused."));
                }
                if Instant::now() >= until {
                    // `since` is what to ask with next time, so that nothing in between is lost;
                    // and how the watch is doing, since "no change" and "cannot see" look alike
                    let (state, note) = doing(host, w);
                    return Some(json!({ "ok": true, "change": null, "timeout": true, "since": from, "state": state, "note": note }));
                }
                std::thread::sleep(state.tick);
            }
        }
    })
}

fn enable(host: &dyn Host, cfg: &Config, folder: &Path, key: &str, on: bool) -> Value {
    let id = match find(cfg, key) {
        Ok(w) => w.id.clone(),
        Err(no) => return no,
    };
    let mut after = None;
    let done = host.change(&mut |cfg| {
        let w = cfg.watches.iter_mut().find(|w| w.id == id).ok_or("The watch was deleted.")?;
        w.enabled = on;
        after = Some(w.clone());
        Ok(None)
    });
    match (done, after) {
        (Ok(()), Some(w)) => json!({ "ok": true, "watch": shown(host, folder, &w) }),
        (Err(why), _) => fail("refused", why),
        _ => fail("refused", "Nothing was changed."),
    }
}

/// The request line a client sent, or what to tell it instead (nothing when it has gone).
fn read_line(conn: &mut dyn Conn, limit: Duration, stop: &AtomicBool) -> Result<Vec<u8>, Option<Value>> {
    let end = Instant::now() + limit;
    let mut line = Vec::new();
    loop {
        match conn.ready() {
            None => return Err(None),
            // the channel was closed: this end of it goes too, so the name is free again
            Some(0) if stop.load(Ordering::SeqCst) => return Err(None),
            Some(0) => {
                if Instant::now() >= end {
                    return Err(Some(fail("bad_request", "No request came in time.")));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Some(n) => {
                let mut buf = vec![0; n.min(MAX_LINE + 1 - line.len())];
                let got = conn.read(&mut buf).map_err(|_| None)?;
                if got == 0 {
                    return Err(None);
                }
                line.extend_from_slice(&buf[..got]);
                if let Some(at) = line.iter().position(|b| *b == b'\n') {
                    line.truncate(at);
                    return Ok(line);
                }
                if line.len() > MAX_LINE {
                    return Err(Some(fail("bad_request", format!("A request is at most {MAX_LINE} bytes."))));
                }
            }
        }
    }
}

/// One connection from its request to its answer.
pub fn serve(host: &dyn Host, state: &State, conn: &mut dyn Conn) {
    let said = match read_line(conn, state.request, &state.stop) {
        // an object and nothing else: a list would be read as a request too
        Ok(line) => match serde_json::from_slice::<Value>(&line).and_then(|v| if v.is_object() { serde_json::from_value::<Request>(v) } else { Err(serde::de::Error::custom("a request is a JSON object")) }) {
            Ok(request) => answer(host, state, request, conn),
            Err(e) => Some(fail("bad_request", format!("Not a request the command line knows: {e}"))),
        },
        Err(told) => told,
    };
    if let Some(v) = said {
        let _ = conn.write_all(format!("{v}\n").as_bytes());
        let _ = conn.flush();
    }
}

/// The open channel. Dropping it closes the channel; waits that are open end with `off`.
pub struct Server {
    state: Arc<State>,
    listener: os::Listener,
}

impl Server {
    /// Opens the channel and answers on it until stopped.
    pub fn start(host: Arc<dyn Host>) -> Result<Server, String> {
        let state = Arc::new(State::default());
        let (for_loop, listener) = (state.clone(), os::listen().map_err(|e| format!("The command line could not be switched on: {e}"))?);
        let (accepting, for_trouble) = (listener.clone(), host.clone());
        std::thread::spawn(move || {
            os::accept(&accepting, &for_loop.stop, &mut |why| for_trouble.trouble(format!("The command line stopped answering: {why}")), &mut |mut conn| {
                let Some(place) = take(&for_loop.open, MAX_OPEN) else { return };
                // the place is given back when the thread ends
                std::mem::forget(place);
                let (host, state) = (host.clone(), for_loop.clone());
                std::thread::spawn(move || {
                    let _place = Slot(&state.open);
                    serve(host.as_ref(), &state, &mut conn);
                });
            });
        });
        Ok(Server { state, listener })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::SeqCst);
        os::close(&self.listener);
    }
}

// ---------- the channel on each system ----------

#[cfg(unix)]
mod os {
    use super::Conn;
    use std::io::{Read, Write};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    use std::os::unix::io::AsRawFd;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    pub struct Stream(pub UnixStream);

    impl Read for Stream {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(buf)
        }
    }
    impl Write for Stream {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.write(buf)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.0.flush()
        }
    }
    impl Conn for Stream {
        fn ready(&mut self) -> Option<usize> {
            let mut buf = [0u8; 1024];
            let n = unsafe { libc::recv(self.0.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), libc::MSG_PEEK | libc::MSG_DONTWAIT) };
            match n {
                0 => None,
                n if n > 0 => Some(n as usize),
                _ => match std::io::Error::last_os_error().kind() {
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted => Some(0),
                    _ => None,
                },
            }
        }
    }

    fn uid() -> u32 {
        unsafe { libc::geteuid() }
    }

    /// The folder only this user can enter, and the socket in it. The same for the app and
    /// for the command, which is how they find each other.
    pub fn place() -> Result<(PathBuf, PathBuf), String> {
        let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(|v| v.to_string_lossy().into_owned());
        let (dir, file) = super::socket_place(std::env::consts::OS, var("REGION_WATCH_DATA").as_deref(), var("HOME").as_deref(), var("XDG_RUNTIME_DIR").as_deref(), uid())?;
        Ok((PathBuf::from(dir), PathBuf::from(file)))
    }

    /// True when the folder is a real folder of this user's that nobody else can enter.
    pub fn own(dir: &std::path::Path) -> bool {
        std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir() && m.uid() == uid() && m.mode() & 0o077 == 0)
    }

    #[derive(Clone)]
    pub struct Listener(Arc<UnixListener>, PathBuf);

    pub fn listen() -> Result<Listener, String> {
        let (dir, file) = place()?;
        listen_at(dir, file)
    }

    pub fn listen_at(dir: PathBuf, file: PathBuf) -> Result<Listener, String> {
        if let Some(up) = dir.parent() {
            std::fs::create_dir_all(up).map_err(|e| e.to_string())?;
        }
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                // ours from an earlier run: closed to others again, should that have changed
                if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir() && m.uid() == uid()) {
                    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
                }
            }
            Err(e) => return Err(e.to_string()),
        }
        if !own(&dir) {
            return Err(format!("{} is not a folder of yours alone.", dir.display()));
        }
        // left behind by a run that did not end cleanly
        let _ = std::fs::remove_file(&file);
        let listener = UnixListener::bind(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
        Ok(Listener(Arc::new(listener), file))
    }

    /// The user id of the program at the other end.
    pub fn peer(stream: &UnixStream) -> Option<u32> {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
            let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
            let ok = unsafe { libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&mut cred as *mut libc::ucred).cast(), &mut len) };
            (ok == 0).then_some(cred.uid)
        }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        {
            let (mut uid, mut gid) = (0, 0);
            let ok = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
            (ok == 0).then_some(uid)
        }
    }

    pub fn accept(listener: &Listener, stop: &AtomicBool, _trouble: &mut dyn FnMut(String), each: &mut dyn FnMut(Stream)) {
        for stream in listener.0.incoming() {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            let Ok(stream) = stream else { continue };
            // the folder already keeps others out; this holds even if that were undone
            if peer(&stream) != Some(uid()) {
                continue;
            }
            let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(5)));
            each(Stream(stream));
        }
    }

    /// Ends `accept` (which is woken by one last connection) and takes the socket away.
    pub fn close(listener: &Listener) {
        let _ = UnixStream::connect(&listener.1);
        let _ = std::fs::remove_file(&listener.1);
    }

    pub fn connect() -> std::io::Result<Stream> {
        let (dir, file) = place().map_err(std::io::Error::other)?;
        if !dir.exists() {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        if !own(&dir) {
            return Err(std::io::Error::other(format!("{} is not a folder of yours alone", dir.display())));
        }
        UnixStream::connect(file).map(Stream)
    }
}

#[cfg(windows)]
mod os {
    use super::Conn;
    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use windows_sys::Win32::Foundation::{GetLastError, LocalFree, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1, SE_KERNEL_OBJECT};
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER};
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
    use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PeekNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    pub struct Stream(pub File);

    impl Read for Stream {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(buf)
        }
    }
    /// The room the pipe keeps for what the app writes. An answer is written in one piece
    /// and fits whole (the largest, 200 changes, is a fraction of this), so writing never
    /// waits for a client that does not read; one that would not fit is not written at all.
    pub const OUT_ROOM: usize = 1 << 20;

    impl Write for Stream {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if buf.len() > OUT_ROOM {
                return Err(std::io::Error::other("too long for the pipe"));
            }
            self.0.write(buf)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Conn for Stream {
        fn ready(&mut self) -> Option<usize> {
            let mut there = 0u32;
            let ok = unsafe { PeekNamedPipe(self.0.as_raw_handle() as HANDLE, std::ptr::null_mut(), 0, std::ptr::null_mut(), &mut there, std::ptr::null_mut()) };
            (ok != 0).then_some(there as usize)
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn sid_text(sid: PSID) -> Option<String> {
        let mut text: *mut u16 = std::ptr::null_mut();
        if ConvertSidToStringSidW(sid, &mut text) == 0 {
            return None;
        }
        let len = (0..).take_while(|i| *text.add(*i) != 0).count();
        let said = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        Some(said)
    }

    /// This user's security id, as text: "S-1-5-21-…".
    pub fn sid() -> Result<String, String> {
        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let token = File::from_raw_handle(token.cast()); // closed when dropped
            // u64s, so the structure at the front lies on a proper boundary
            let mut buf = [0u64; 32];
            let mut used = 0u32;
            if GetTokenInformation(token.as_raw_handle() as HANDLE, TokenUser, buf.as_mut_ptr().cast(), std::mem::size_of_val(&buf) as u32, &mut used) == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let user = &*(buf.as_ptr() as *const TOKEN_USER);
            sid_text(user.User.Sid).ok_or_else(|| std::io::Error::last_os_error().to_string())
        }
    }

    /// The pipe's name: this user's, and one per data folder so a test run has its own.
    pub fn name() -> Result<String, String> {
        let mut name = format!(r"\\.\pipe\region-watch-{}", sid()?);
        if let Some(data) = std::env::var_os("REGION_WATCH_DATA").filter(|v| !v.is_empty()) {
            // any stable number of the path will do
            let sum = data.to_string_lossy().to_lowercase().bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
            name.push_str(&format!("-{sum:016x}"));
        }
        Ok(name)
    }

    /// One more end of the pipe for a client to connect to. Only this user gets in, nobody
    /// from another computer, and the very first end fails if the name is already taken.
    fn end(name: &str, first: bool) -> Result<File, String> {
        unsafe {
            let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            let rule = wide(&format!("D:P(A;;GA;;;{})", sid()?));
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(rule.as_ptr(), SDDL_REVISION_1, &mut descriptor, std::ptr::null_mut()) == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let security = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: descriptor, bInheritHandle: 0 };
            let handle = CreateNamedPipeW(
                wide(name).as_ptr(),
                PIPE_ACCESS_DUPLEX | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 },
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                OUT_ROOM as u32,
                super::MAX_LINE as u32 * 2,
                0,
                &security,
            );
            let failed = std::io::Error::last_os_error();
            LocalFree(descriptor.cast());
            if handle == INVALID_HANDLE_VALUE {
                return Err(failed.to_string());
            }
            Ok(File::from_raw_handle(handle.cast()))
        }
    }

    #[derive(Clone)]
    pub struct Listener(String, Arc<Mutex<Option<File>>>);

    pub fn listen() -> Result<Listener, String> {
        listen_at(name()?)
    }

    pub fn listen_at(name: String) -> Result<Listener, String> {
        // Switched off and on again in one go, the ends of the channel just closed (a wait
        // about to notice, the accepting end) are there for a moment more, and the first
        // end of the new one is refused while they are: tried again for a little while.
        let began = std::time::Instant::now();
        let first = loop {
            match end(&name, true) {
                Ok(first) => break first,
                Err(why) if began.elapsed() >= std::time::Duration::from_millis(1500) => return Err(why),
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(25)),
            }
        };
        Ok(Listener(name, Arc::new(Mutex::new(Some(first)))))
    }

    pub fn accept(listener: &Listener, stop: &AtomicBool, trouble: &mut dyn FnMut(String), each: &mut dyn FnMut(Stream)) {
        let Some(mut waiting) = listener.1.lock().ok().and_then(|mut first| first.take()) else { return };
        loop {
            let joined = unsafe { ConnectNamedPipe(waiting.as_raw_handle() as HANDLE, std::ptr::null_mut()) != 0 || GetLastError() == ERROR_PIPE_CONNECTED };
            if stop.load(Ordering::SeqCst) {
                break;
            }
            // The next end is there before this one is handed on, so the name is never free.
            // Should it not be had, this end is kept (the name stays ours) and it is tried
            // again until it is, with the reason told after a few seconds.
            let Some(next) = super::until_made(|| end(&listener.0, false), stop, std::time::Duration::from_millis(500), 6, trouble) else { break };
            let client = std::mem::replace(&mut waiting, next);
            if joined {
                each(Stream(client));
            }
        }
    }

    /// Ends `accept`, which is woken by one last connection.
    pub fn close(listener: &Listener) {
        let _ = std::fs::OpenOptions::new().read(true).write(true).open(&listener.0);
    }

    /// True when the pipe was made by this user (or by the system or an administrator, who
    /// could do anything anyway): not by someone else who took the name while the app was off.
    fn ours(pipe: &File) -> bool {
        unsafe {
            let (mut owner, mut descriptor): (PSID, PSECURITY_DESCRIPTOR) = (std::ptr::null_mut(), std::ptr::null_mut());
            if GetSecurityInfo(pipe.as_raw_handle() as HANDLE, SE_KERNEL_OBJECT, OWNER_SECURITY_INFORMATION, &mut owner, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), &mut descriptor) != 0 {
                return false;
            }
            let who = sid_text(owner);
            LocalFree(descriptor.cast());
            who.is_some_and(|who| Some(&who) == sid().ok().as_ref() || who == "S-1-5-32-544" || who == "S-1-5-18")
        }
    }

    pub fn connect() -> std::io::Result<Stream> {
        connect_to(&name().map_err(std::io::Error::other)?)
    }

    pub fn connect_to(name: &str) -> std::io::Result<Stream> {
        let began = std::time::Instant::now();
        loop {
            match std::fs::OpenOptions::new().read(true).write(true).open(name) {
                Ok(pipe) if ours(&pipe) => return Ok(Stream(pipe)),
                Ok(_) => return Err(std::io::Error::other("the pipe belongs to someone else")),
                // 231: every end is taken this instant; the next one comes right away
                Err(e) if e.raw_os_error() == Some(231) && began.elapsed() < std::time::Duration::from_secs(2) => std::thread::sleep(std::time::Duration::from_millis(20)),
                Err(e) => return Err(e),
            }
        }
    }

    /// The program is a window program: started from a terminal it has nowhere to print.
    /// Output that is captured (a pipe, a file) works as it is; otherwise the terminal it
    /// was started from is written to directly.
    pub fn out() -> Box<dyn Write> {
        use windows_sys::Win32::System::Console::{AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE};
        unsafe {
            let handle = GetStdHandle(STD_OUTPUT_HANDLE);
            if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
                return Box::new(std::io::stdout());
            }
            if AttachConsole(ATTACH_PARENT_PROCESS) != 0 {
                if let Ok(console) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
                    return Box::new(console);
                }
            }
        }
        Box::new(std::io::sink())
    }
}

#[cfg(unix)]
mod out {
    pub fn out() -> Box<dyn std::io::Write> {
        Box::new(std::io::stdout())
    }
}
#[cfg(unix)]
use out::out;
#[cfg(windows)]
use os::out;

/// The app's identifier, which names its folder on a Mac. A test holds it to tauri.conf.json.
const IDENT: &str = "games.snib.regionwatch";

/// The longest a socket's path can be, in bytes: the system's room for it, less the end mark.
#[cfg_attr(not(unix), allow(dead_code))]
fn longest_socket(system: &str) -> usize {
    if system == "linux" { 107 } else { 103 }
}

/// The folder of the socket and the socket, as text. Decided from these values alone, so the
/// app and the command, which both come here, always agree: the usual place, or, when the
/// path there would be too long for a socket (a long user name, a deep data folder), a short
/// one under /tmp, with a number of the data folder in its name when there is a data folder.
#[cfg_attr(not(unix), allow(dead_code))]
fn socket_place(system: &str, data: Option<&str>, home: Option<&str>, runtime: Option<&str>, uid: u32) -> Result<(String, String), String> {
    let short = || match data {
        Some(data) => format!("/tmp/region-watch-{uid}-{:016x}", data.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))),
        None => format!("/tmp/region-watch-{uid}"),
    };
    let usual = if let Some(data) = data {
        format!("{}/cli", data.trim_end_matches('/'))
    } else if system == "macos" {
        format!("{}/Library/Application Support/{IDENT}/cli", home.ok_or("HOME is not set.")?.trim_end_matches('/'))
    } else if let Some(run) = runtime {
        format!("{}/region-watch", run.trim_end_matches('/'))
    } else {
        short()
    };
    let dir = if format!("{usual}/cli.sock").len() > longest_socket(system) { short() } else { usual };
    Ok((dir.clone(), format!("{dir}/cli.sock")))
}

// ---------- the command ----------

const HELP: &str = "Region Watch on the command line. Region Watch has to be running, with
\"Let command line tools and agents on this computer use Region Watch\" ticked in Settings.
Every answer is one line of JSON.

  status                          version, number of watches, whether all are paused
  list                            the watches
  windows                         the windows a watch can follow
  add --name NAME --region X,Y,W,H
  add --name NAME --window ID     options: --interval 2s  --threshold 1.5  --quiet 30
                                           --no-notify  --paused
                                  A change smaller than the threshold (percent of the
                                  picture) is not recorded: watch a small region around
                                  what changes rather than a whole window or screen.
  pause WATCH    resume WATCH     WATCH is an id, or a name only one watch has
  history WATCH [--limit 20]      its changes, newest first, with the picture files
  wait WATCH [--timeout SECONDS]  waits for the watch's next change and prints it
       [--since TIME]             the first change after that time (a change's time)
  mcp                             an MCP server on standard input and output, for AI agents

A watch's state is watching, paused, waiting or problem, with the reason in its note: a
watch that cannot see its area (Region Watch's own window lies on it, its window is away)
records no change. A region is in the desktop's units, as the picker gives them: pixels on
Windows and Linux, points on a Mac. A window watch's w and h are its picture's pixels.

Exit codes: 0 done (wait: a change), 2 wait timed out, 3 Region Watch is not running or
the switch is off, 1 anything else.
";

/// "2s", "500ms", "3m" or plain seconds, as milliseconds.
fn span(text: &str) -> Option<u64> {
    let (number, unit) = match text {
        t if t.ends_with("ms") => (&t[..t.len() - 2], 1.0),
        t if t.ends_with('s') => (&t[..t.len() - 1], 1000.0),
        t if t.ends_with('m') => (&t[..t.len() - 1], 60_000.0),
        t => (t, 1000.0),
    };
    number.parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.0).map(|n| (n * unit) as u64)
}

/// The request a command line stands for, or what is wrong with it.
pub fn request(args: &[String]) -> Result<Value, String> {
    let cmd = args.first().map(String::as_str).unwrap_or_default();
    let mut rest = args[1.min(args.len())..].iter();
    let mut watch: Option<String> = None;
    let mut v = json!({ "cmd": cmd });
    while let Some(arg) = rest.next() {
        let mut value = |what: &str| rest.next().cloned().ok_or(format!("{arg} needs {what}."));
        match (cmd, arg.as_str()) {
            ("add", "--name") => v["name"] = json!(value("a name")?),
            ("add", "--region") => {
                let text = value("x,y,width,height")?;
                let parts: Vec<i64> = text.split(',').filter_map(|p| p.trim().parse().ok()).collect();
                if parts.len() != 4 || text.split(',').count() != 4 {
                    return Err("--region is x,y,width,height in pixels, as in 100,250,200,120.".into());
                }
                v["region"] = json!(parts);
            }
            ("add", "--window") => v["window"] = json!(value("a window's id")?.parse::<u32>().map_err(|_| "--window is the id of a window from \"windows\".")?),
            ("add", "--interval") => v["interval_ms"] = json!(span(&value("a time")?).ok_or("--interval is a time, as in 2s or 500ms.")?),
            ("add", "--threshold") => v["threshold"] = json!(value("a percentage")?.trim_end_matches('%').parse::<f32>().ok().filter(|n| n.is_finite()).ok_or("--threshold is a percentage, as in 1.5.")?),
            ("add", "--quiet") => v["quiet_s"] = json!(span(&value("a time")?).ok_or("--quiet is a time in seconds.")? / 1000),
            ("add", "--no-notify") => v["notify"] = json!(false),
            ("add", "--paused") => v["paused"] = json!(true),
            ("history", "--limit") => v["limit"] = json!(value("a number")?.parse::<usize>().map_err(|_| "--limit is a number.")?),
            ("wait", "--timeout") => v["timeout_s"] = json!(span(&value("a time")?).ok_or("--timeout is a time in seconds.")?.div_ceil(1000)),
            ("wait", "--since") => v["since"] = json!(value("a time")?.parse::<i64>().map_err(|_| "--since is a time in milliseconds, as a change's \"time\".")?),
            ("pause" | "resume" | "history" | "wait", key) if watch.is_none() && !key.starts_with("--") => watch = Some(key.to_string()),
            (_, other) => return Err(format!("\"{other}\" is not understood here. Try: region-watch help")),
        }
    }
    match cmd {
        "pause" | "resume" | "history" | "wait" => v["watch"] = json!(watch.ok_or("Say which watch: its id or its name.")?),
        "add" if v.get("name").is_none() => return Err("A watch needs --name.".into()),
        _ => {}
    }
    Ok(v)
}

/// Sends the request to the running app and gives its answer.
pub fn ask(request: &Value) -> Value {
    ask_until(request, &|| false).unwrap_or_else(|| away("it stopped answering".into()))
}

fn away(why: String) -> Value {
    fail("not_running", format!("Region Watch is not running, or \"Let command line tools and agents on this computer use Region Watch\" is not ticked in its Settings. ({why})"))
}

/// Like `ask`, for a request that can take long: gives up as soon as `gone` says so, and
/// closes the connection, which the app notices at its next look and frees the wait's place.
/// None when it gave up.
pub fn ask_until(request: &Value, gone: &dyn Fn() -> bool) -> Option<Value> {
    match os::connect() {
        Ok(mut conn) => converse(&mut conn, request, gone, Duration::from_millis(50)),
        Err(e) => Some(away(e.to_string())),
    }
}

/// One request and its answer over an open connection. Between looks for the answer, every
/// `look`, it asks `gone`; the connection is the caller's to close.
fn converse(conn: &mut dyn Conn, request: &Value, gone: &dyn Fn() -> bool, look: Duration) -> Option<Value> {
    if let Err(e) = conn.write_all(format!("{request}\n").as_bytes()) {
        return Some(away(e.to_string()));
    }
    let mut said = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        // only read when something is there: a read would not come back to ask `gone`
        match conn.ready() {
            Some(0) => {
                if gone() {
                    return None;
                }
                std::thread::sleep(look);
                continue;
            }
            Some(_) => {}
            None => break,
        }
        match conn.read(&mut buf) {
            Ok(n) if n > 0 => {
                said.extend_from_slice(&buf[..n]);
                if said.contains(&b'\n') {
                    break;
                }
            }
            _ => break,
        }
    }
    let line = said.split(|b| *b == b'\n').next().unwrap_or_default();
    Some(serde_json::from_slice(line).unwrap_or_else(|_| away("it stopped answering".into())))
}

/// 0 done, 2 a wait that timed out, 3 the app is not there or the switch is off, 1 the rest.
pub fn exit_code(answer: &Value) -> i32 {
    match (answer["ok"].as_bool(), answer["code"].as_str()) {
        (Some(true), _) if answer["timeout"] == true => 2,
        (Some(true), _) => 0,
        (_, Some("not_running" | "off")) => 3,
        _ => 1,
    }
}

/// Run first thing: when the program was started as a command, answers it and gives the
/// exit code. None means it was started as the app.
pub fn run() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "mcp") {
        // serves until its input closes; ending the process ends the waits still open
        return Some(crate::mcp::serve(ask, Some(Box::new(ask_until)), std::io::stdin().lock(), std::io::stdout()));
    }
    run_with(&args, &mut *out())
}

/// True when these arguments are a command: a first word that is no option (`--hidden` and
/// what a system adds of its own start with a dash). A word that is no command is then
/// answered as a mistake; it never opens the app.
pub fn asked(args: &[String]) -> bool {
    args.first().is_some_and(|a| !a.starts_with('-'))
}

fn run_with(args: &[String], out: &mut dyn Write) -> Option<i32> {
    if !asked(args) {
        return None;
    }
    if !COMMANDS.contains(&args[0].as_str()) {
        let answer = fail("bad_request", format!("\"{}\" is not a command. Try: region-watch help", args[0]));
        let _ = writeln!(out, "{answer}");
        return Some(1);
    }
    if args[0] == "help" {
        let _ = out.write_all(HELP.as_bytes());
        return Some(0);
    }
    let answer = match request(&args) {
        Ok(request) => ask(&request),
        Err(why) => fail("bad_request", why),
    };
    let _ = writeln!(out, "{answer}");
    let _ = out.flush();
    Some(exit_code(&answer))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trigger::{Action, Trigger};
    use std::sync::Mutex;

    struct Fake {
        config: Mutex<Config>,
        paused: AtomicBool,
        windows: Result<Vec<(u32, &'static str, &'static str)>, String>,
        saves: AtomicUsize,
        seeing: Mutex<Option<(String, bool)>>,
    }

    impl Host for Fake {
        fn version(&self) -> String {
            "9.9.9".into()
        }
        fn paused_all(&self) -> bool {
            self.paused.load(Ordering::SeqCst)
        }
        fn config(&self) -> Config {
            self.config.lock().unwrap().clone()
        }
        fn windows(&self) -> Result<Vec<Open>, String> {
            self.windows.clone().map(|all| all.into_iter().map(|(id, app, title)| Open { id, app: app.into(), title: title.into(), w: 640, h: 480 }).collect())
        }
        fn change(&self, step: &mut dyn FnMut(&mut Config) -> Result<Option<String>, String>) -> Result<(), String> {
            step(&mut self.config.lock().unwrap())?;
            self.saves.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn trouble(&self, why: String) {
            panic!("{why}");
        }
        fn seeing(&self, _id: &str) -> Option<(String, bool)> {
            self.seeing.lock().unwrap().clone()
        }
    }

    #[test]
    fn a_watch_says_how_it_is_doing_and_why_also_when_a_wait_times_out() {
        let (host, dir) = host("state");
        let state = quick();
        let of = |answer: &Value| (answer["state"].as_str().map(String::from), answer["note"].as_str().map(String::from));
        let list = |host: &Fake| of(&send(host, &state, r#"{"cmd":"list"}"#)["watches"][0]);
        assert_eq!(list(&host), (Some("watching".into()), None));
        let covered = "Covered by the Region Watch window. Watching goes on when it is out of the way.";
        *host.seeing.lock().unwrap() = Some((covered.into(), true));
        assert_eq!(list(&host), (Some("waiting".into()), Some(covered.into())));
        let waited = send(&host, &state, r#"{"cmd":"wait","watch":"w1","timeout_s":0}"#);
        assert_eq!((waited["timeout"].as_bool(), of(&waited)), (Some(true), (Some("waiting".into()), Some(covered.into()))), "no change, and why there could be none");
        let made = send(&host, &state, r#"{"cmd":"add","name":"Whole screen","region":[0,0,1920,1080]}"#);
        assert_eq!(of(&made["watch"]), (Some("waiting".into()), Some(covered.into())), "the answer to add says it too");
        *host.seeing.lock().unwrap() = Some(("The screen could not be read.".into(), false));
        assert_eq!(list(&host), (Some("problem".into()), Some("The screen could not be read.".into())));
        host.paused.store(true, Ordering::SeqCst);
        assert_eq!(list(&host), (Some("paused".into()), Some("All watches are paused.".into())));
        host.paused.store(false, Ordering::SeqCst);
        assert_eq!(of(&send(&host, &state, r#"{"cmd":"pause","watch":"w1"}"#)["watch"]), (Some("paused".into()), Some("The watch is paused.".into())));
        *host.seeing.lock().unwrap() = None;
        let fine = send(&host, &state, r#"{"cmd":"wait","watch":"Whole screen","timeout_s":0}"#);
        assert_eq!(of(&fine), (Some("watching".into()), None));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_region_too_small_is_refused_in_the_command_lines_own_words() {
        let (host, dir) = host("small");
        let got = send(&host, &quick(), r#"{"cmd":"add","name":"Dot","region":[0,0,4,4]}"#);
        assert_eq!(got, json!({ "ok": false, "code": "refused", "error": "The region has to be at least 8 by 8." }));
        assert_eq!(host.saves.load(Ordering::SeqCst), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_socket_path_that_would_be_too_long_gives_the_short_place_on_both_sides() {
        fn place(system: &str, data: Option<&str>, home: Option<&str>, run: Option<&str>) -> (String, String) {
            socket_place(system, data, home, run, 501).unwrap()
        }
        assert_eq!(place("linux", None, Some("/home/me"), Some("/run/user/501")), ("/run/user/501/region-watch".into(), "/run/user/501/region-watch/cli.sock".into()));
        assert_eq!(place("linux", None, Some("/home/me"), None).0, "/tmp/region-watch-501");
        assert_eq!(place("macos", None, Some("/Users/me"), None).1, "/Users/me/Library/Application Support/games.snib.regionwatch/cli/cli.sock");
        assert_eq!(place("linux", Some("/home/me/rwdata/"), None, Some("/run/user/501")).1, "/home/me/rwdata/cli/cli.sock");
        assert!(socket_place("macos", None, None, None, 501).is_err());

        // a long user name on a Mac: the usual path does not fit a socket
        let long_home = format!("/Users/{}", "n".repeat(40));
        assert!(format!("{long_home}/Library/Application Support/games.snib.regionwatch/cli/cli.sock").len() > 103);
        assert_eq!(place("macos", None, Some(&long_home), None), ("/tmp/region-watch-501".into(), "/tmp/region-watch-501/cli.sock".into()));
        // a deep data folder: short too, and each data folder its own
        let deep = format!("/Users/me/{}", "d".repeat(95));
        let (dir, file) = place("macos", Some(&deep), Some("/Users/me"), None);
        assert!(dir.starts_with("/tmp/region-watch-501-") && dir.len() == "/tmp/region-watch-501-".len() + 16 && file == format!("{dir}/cli.sock"), "{dir}");
        assert_ne!(dir, place("macos", Some(&format!("{deep}x")), None, None).0);
        assert_eq!(dir, place("macos", Some(&deep), None, None).0, "the same from the same values, whoever asks");

        // exactly at the edge: 103 bytes fit on a Mac, 104 do not; Linux has four more
        let edge = |n: usize| format!("/{}", "e".repeat(n - "/".len() - "/cli/cli.sock".len()));
        for (system, most) in [("macos", 103), ("linux", 107)] {
            assert_eq!(place(system, Some(&edge(most)), None, None).1.len(), most, "{system}");
            assert!(place(system, Some(&edge(most + 1)), None, None).0.starts_with("/tmp/region-watch-501-"), "{system}");
        }
    }

    #[test]
    fn a_channel_that_cannot_go_on_keeps_trying_and_says_why_once() {
        let stop = AtomicBool::new(false);
        let (mut tries, mut told) = (0, Vec::new());
        let made = until_made(
            || {
                tries += 1;
                if tries < 9 { Err(format!("refused {tries}")) } else { Ok("made") }
            },
            &stop,
            Duration::from_millis(1),
            3,
            &mut |why| told.push(why),
        );
        assert_eq!((made, tries, told), (Some("made"), 9, vec!["refused 3".to_string()]), "told once, after the third try, and it went on");
        // closed meanwhile: it stops trying
        let (mut tries, mut told) = (0, Vec::new());
        let never = until_made(
            || {
                tries += 1;
                if tries == 4 {
                    stop.store(true, Ordering::SeqCst);
                }
                Err::<(), _>("refused".to_string())
            },
            &stop,
            Duration::from_millis(1),
            100,
            &mut |why: String| told.push(why),
        );
        assert_eq!((never, tries, told.len()), (None, 4, 0));
    }

    #[test]
    fn a_client_that_says_nothing_is_let_go_at_once_when_the_channel_closes() {
        let (host, dir) = host("closing");
        let state = State { request: Duration::from_secs(30), ..State::default() };
        state.stop.store(true, Ordering::SeqCst);
        let began = Instant::now();
        let mut silent = Pipe::default();
        serve(host.as_ref(), &state, &mut silent);
        assert!(began.elapsed() < Duration::from_secs(2) && silent.got.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A folder for one test and a host with one watch that has an action, "Door".
    fn host(test: &str) -> (Arc<Fake>, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("region-watch-cli-{test}-{}", store::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut config, _, _) = store::load_config(&dir.join("config.json"), &dir.to_string_lossy());
        config.settings.cli = true;
        config.watches.push(Watch {
            id: "w1".into(),
            name: "Door".into(),
            x: 10,
            y: 20,
            w: 100,
            h: 50,
            interval_ms: 2000,
            threshold: 1.5,
            ignore_faint: true,
            quiet_s: 30,
            notify: true,
            enabled: true,
            window: None,
            trigger: Trigger { actions: vec![Action::command("secret-program", &["--token", "hunter2"])], ..Trigger::default() },
        });
        (Arc::new(Fake { config: Mutex::new(config), paused: AtomicBool::new(false), windows: Ok(vec![(7, "Editor", "notes.txt"), (9, "Terminal", "build")]), saves: AtomicUsize::new(0), seeing: Mutex::new(None) }), dir)
    }

    /// A client in memory: what it sends, what it got, and whether it is still there.
    #[derive(Default)]
    struct Pipe {
        sends: Vec<u8>,
        got: Vec<u8>,
        gone: Arc<AtomicBool>,
    }

    impl Read for Pipe {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = buf.len().min(self.sends.len());
            buf[..n].copy_from_slice(&self.sends[..n]);
            self.sends.drain(..n);
            Ok(n)
        }
    }
    impl Write for Pipe {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.got.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Conn for Pipe {
        fn ready(&mut self) -> Option<usize> {
            (!self.gone.load(Ordering::SeqCst)).then_some(self.sends.len())
        }
    }

    fn quick() -> State {
        State { request: Duration::from_millis(150), tick: Duration::from_millis(10), settle: Duration::ZERO, ..State::default() }
    }

    /// Sends one line as a client would and gives the answer.
    fn send(host: &Fake, state: &State, line: &str) -> Value {
        let mut pipe = Pipe { sends: format!("{line}\n").into_bytes(), ..Pipe::default() };
        serve(host, state, &mut pipe);
        assert_eq!(pipe.got.iter().filter(|b| **b == b'\n').count(), 1, "one line back: {}", String::from_utf8_lossy(&pipe.got));
        serde_json::from_slice(&pipe.got).unwrap()
    }

    fn event(time: i64) -> Event {
        Event { time, watch: "w1".into(), name: "Door".into(), percent: 12.34, before: format!("{time}_before.png"), after: format!("{time}_after.png"), bbox: Some([1, 2, 3, 4]), w: 100, h: 50, notified: true, quiet: false, skipped: None }
    }

    fn record(dir: &std::path::Path, e: &Event) -> Result<(), String> {
        std::fs::create_dir_all(dir.join("w1")).unwrap();
        store::append_event(&dir.join("w1"), e)
    }

    #[test]
    fn status_and_list_say_how_many_actions_a_watch_has_and_never_what_they_are() {
        let (host, dir) = host("list");
        let state = quick();
        let status = send(&host, &state, r#"{"cmd":"status"}"#);
        assert_eq!(status, json!({ "ok": true, "version": "9.9.9", "on": true, "watches": 1, "paused_all": false, "system": std::env::consts::OS }));
        record(&dir, &event(5000)).unwrap();
        let list = send(&host, &state, r#"{"cmd":"list"}"#);
        assert_eq!(list["watches"], json!([{ "id": "w1", "name": "Door", "kind": "region", "x": 10, "y": 20, "w": 100, "h": 50, "interval_ms": 2000, "threshold": 1.5, "quiet_s": 30, "notify": true, "enabled": true, "state": "watching", "note": null, "actions": 1, "last_change": 5000 }]));
        for answer in [list, send(&host, &state, r#"{"cmd":"pause","watch":"Door"}"#), send(&host, &state, r#"{"cmd":"history","watch":"w1"}"#)] {
            let text = answer.to_string();
            assert!(!text.contains("hunter2") && !text.contains("secret-program"), "{text}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn what_is_not_on_the_list_is_refused_whole() {
        let (host, dir) = host("closed");
        let before = serde_json::to_value(host.config()).unwrap();
        let state = quick();
        for line in [
            r#"{"cmd":"delete","watch":"w1"}"#,
            r#"{"cmd":"delete_watch","id":"w1"}"#,
            r#"{"cmd":"clear_history","watch":"w1"}"#,
            r#"{"cmd":"save_settings","settings":{"cli":true}}"#,
            r#"{"cmd":"settings"}"#,
            r#"{"cmd":"test_action","watch":"w1"}"#,
            r#"{"cmd":"edit","watch":"w1","name":"x"}"#,
            r#"{"cmd":"add","name":"x","region":[0,0,50,50],"trigger":{"actions":[{"kind":"command","program":"calc"}]}}"#,
            r#"{"cmd":"add","name":"x","region":[0,0,50,50],"actions":[{"kind":"command","program":"calc"}]}"#,
            r#"{"cmd":"add","name":"x","region":[0,0,50,50],"id":"w1"}"#,
            r#"{"cmd":"add","name":"x","region":[0,0,50,50],"settings":{}}"#,
            r#"{"cmd":"pause","watch":"w1","trigger":{}}"#,
            r#"{"cmd":"pause","watch":"w1","name":"renamed"}"#,
            r#"{"cmd":"list","settings":{"remote":true}}"#,
            r#"{"cmd":"status","x":1}"#,
            r#"{"cmd":"history","watch":"w1","delete":true}"#,
            r#"{"cmd":"wait","watch":"w1","then":"calc"}"#,
            r#"["list"]"#,
            r#"list"#,
            r#"{}"#,
        ] {
            let answer = send(&host, &state, line);
            assert_eq!((answer["ok"].as_bool(), answer["code"].as_str()), (Some(false), Some("bad_request")), "{line}: {answer}");
        }
        assert_eq!(serde_json::to_value(host.config()).unwrap(), before, "and nothing was changed");
        assert_eq!(host.saves.load(Ordering::SeqCst), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_command_there_is_leaves_settings_actions_and_the_number_of_watches_alone() {
        let (host, dir) = host("limits");
        let state = quick();
        let before = host.config();
        record(&dir, &event(5000)).unwrap();
        // one request of each kind the list has; a new kind does not compile until it is here
        let all = [
            r#"{"cmd":"status"}"#,
            r#"{"cmd":"list"}"#,
            r#"{"cmd":"windows"}"#,
            r#"{"cmd":"pause","watch":"w1"}"#,
            r#"{"cmd":"resume","watch":"w1"}"#,
            r#"{"cmd":"history","watch":"w1","limit":5}"#,
            r#"{"cmd":"wait","watch":"w1","timeout_s":0}"#,
            r#"{"cmd":"add","name":"New","region":[0,0,50,50]}"#,
        ];
        for line in all {
            match serde_json::from_str::<Request>(line).unwrap() {
                Request::Status {} | Request::List {} | Request::Windows {} | Request::Add { .. } | Request::Pause { .. } | Request::Resume { .. } | Request::History { .. } | Request::Wait { .. } => {}
            }
            let answer = send(&host, &state, line);
            assert_eq!(answer["ok"], true, "{line}: {answer}");
            let now = host.config();
            assert_eq!(serde_json::to_value(&now.settings).unwrap(), serde_json::to_value(&before.settings).unwrap(), "{line}: the settings");
            assert!(now.watches.len() >= before.watches.len(), "{line}: no watch is gone");
            assert_eq!(now.watches[0].trigger, before.watches[0].trigger, "{line}: the actions of a watch that has some");
            assert_eq!((now.watches[0].name.as_str(), now.watches[0].x, now.watches[0].w), ("Door", 10, 100), "{line}");
        }
        assert_eq!(store::read_events(&dir.join("w1"), 10).len(), 1, "no change was deleted");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn add_makes_a_watch_without_actions_through_the_checks_of_the_window() {
        let (host, dir) = host("add");
        let state = quick();
        let made = send(&host, &state, r#"{"cmd":"add","name":"  Build log  ","region":[100,250,200,120],"interval_ms":1,"threshold":900,"quiet_s":999999,"notify":false}"#);
        assert_eq!(made["ok"], true, "{made}");
        let cfg = host.config();
        let w = cfg.watches.last().unwrap();
        assert_eq!(made["watch"]["id"], w.id);
        assert_eq!((w.name.as_str(), w.x, w.y, w.w, w.h, w.interval_ms, w.threshold, w.quiet_s, w.notify, w.enabled), ("Build log", 100, 250, 200, 120, 250, 100.0, 86_400, false, true));
        assert_eq!(w.trigger, Trigger::default(), "no actions, no conditions");
        assert!(w.id.starts_with('w') && w.id != "w1");
        assert_eq!(host.saves.load(Ordering::SeqCst), 1, "saved, and shown in the window");

        let paused = send(&host, &state, r#"{"cmd":"add","name":"Later","region":[0,0,50,50],"paused":true}"#);
        assert_eq!(paused["watch"]["enabled"], false);

        let window = send(&host, &state, r#"{"cmd":"add","name":"Notes","window":7}"#);
        assert_eq!((window["watch"]["kind"].as_str(), window["watch"]["window"]["app"].as_str(), window["watch"]["window"]["title"].as_str()), (Some("window"), Some("Editor"), Some("notes.txt")), "{window}");
        assert_eq!(host.config().watches.last().unwrap().window, Some(WindowTarget { app: "Editor".into(), title: "notes.txt".into(), area: None }));

        for (line, code) in [
            (r#"{"cmd":"add","name":"x","window":8}"#, "refused"),
            (r#"{"cmd":"add","name":"x"}"#, "bad_request"),
            (r#"{"cmd":"add","name":"x","region":[0,0,50,50],"window":7}"#, "bad_request"),
            (r#"{"cmd":"add","name":"   ","region":[0,0,50,50]}"#, "refused"),
            (r#"{"cmd":"add","name":"x","region":[0,0,4,4]}"#, "refused"),
            (r#"{"cmd":"add","name":"x","region":[0,0,-5,50]}"#, "bad_request"),
            (r#"{"cmd":"add","name":"x","region":[0,0,70000,50]}"#, "bad_request"),
            (r#"{"cmd":"add","name":"x","region":[99999999999,0,50,50]}"#, "bad_request"),
        ] {
            assert_eq!(send(&host, &state, line)["code"], code, "{line}");
        }
        assert_eq!(host.config().watches.len(), 4);
        while host.config().watches.len() < MAX_WATCHES {
            assert_eq!(send(&host, &state, r#"{"cmd":"add","name":"More","region":[0,0,50,50]}"#)["ok"], true);
        }
        let ids: std::collections::HashSet<String> = host.config().watches.iter().map(|w| w.id.clone()).collect();
        assert_eq!(ids.len(), MAX_WATCHES, "each its own id, though made in the same instant");
        let full = send(&host, &state, r#"{"cmd":"add","name":"One too many","region":[0,0,50,50]}"#);
        assert_eq!((full["code"].as_str(), host.config().watches.len()), (Some("refused"), MAX_WATCHES), "{full}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn windows_gives_id_app_and_title_and_says_why_when_there_are_none_to_give() {
        let (host, dir) = host("windows");
        assert_eq!(send(&host, &quick(), r#"{"cmd":"windows"}"#), json!({ "ok": true, "windows": [{ "id": 7, "app": "Editor", "title": "notes.txt" }, { "id": 9, "app": "Terminal", "title": "build" }] }));
        let none = Fake { config: Mutex::new(host.config()), paused: AtomicBool::new(false), windows: Err("Not in a Wayland session.".into()), saves: AtomicUsize::new(0), seeing: Mutex::new(None) };
        assert_eq!(send(&none, &quick(), r#"{"cmd":"windows"}"#), json!({ "ok": false, "code": "refused", "error": "Not in a Wayland session." }));
        assert_eq!(send(&none, &quick(), r#"{"cmd":"add","name":"x","window":7}"#)["code"], "refused");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pause_and_resume_find_a_watch_by_id_or_by_a_name_only_it_has() {
        let (host, dir) = host("pause");
        let state = quick();
        assert_eq!(send(&host, &state, r#"{"cmd":"pause","watch":"Door"}"#)["watch"]["enabled"], false);
        assert!(!host.config().watches[0].enabled);
        assert_eq!(send(&host, &state, r#"{"cmd":"resume","watch":"w1"}"#)["watch"]["enabled"], true);
        assert!(host.config().watches[0].enabled);
        assert_eq!(send(&host, &state, r#"{"cmd":"pause","watch":"door"}"#)["code"], "no_such_watch");
        send(&host, &state, r#"{"cmd":"add","name":"Door","region":[0,0,50,50]}"#);
        assert_eq!(send(&host, &state, r#"{"cmd":"pause","watch":"Door"}"#)["code"], "ambiguous");
        assert_eq!(send(&host, &state, r#"{"cmd":"pause","watch":"w1"}"#)["ok"], true, "the id still says which");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn history_is_newest_first_with_whole_paths_and_at_most_200() {
        let (host, dir) = host("history");
        let state = quick();
        for n in 1..=250 {
            record(&dir, &event(n * 1000)).unwrap();
        }
        let few = send(&host, &state, r#"{"cmd":"history","watch":"Door","limit":2}"#);
        let folder = dir.join("w1");
        assert_eq!(
            few["changes"],
            json!([
                { "time": 250_000, "time_iso": "1970-01-01T00:04:10Z", "watch": "w1", "name": "Door", "percent": 12.3, "before": folder.join("250000_before.png"), "after": folder.join("250000_after.png"), "box": [1, 2, 3, 4], "w": 100, "h": 50, "notified": true, "quiet": false },
                { "time": 249_000, "time_iso": "1970-01-01T00:04:09Z", "watch": "w1", "name": "Door", "percent": 12.3, "before": folder.join("249000_before.png"), "after": folder.join("249000_after.png"), "box": [1, 2, 3, 4], "w": 100, "h": 50, "notified": true, "quiet": false },
            ])
        );
        assert!(std::path::Path::new(few["changes"][0]["after"].as_str().unwrap()).is_absolute());
        assert_eq!(send(&host, &state, r#"{"cmd":"history","watch":"w1"}"#)["changes"].as_array().unwrap().len(), 20);
        assert_eq!(send(&host, &state, r#"{"cmd":"history","watch":"w1","limit":100000}"#)["changes"].as_array().unwrap().len(), MAX_HISTORY);
        assert_eq!(send(&host, &state, r#"{"cmd":"history","watch":"nope"}"#)["code"], "no_such_watch");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Starts a wait on its own thread and gives what it answers, and the switch that makes
    /// its client go away.
    fn waiting(host: &Arc<Fake>, state: &Arc<State>, line: &'static str) -> (std::thread::JoinHandle<Vec<u8>>, Arc<AtomicBool>) {
        let (host, state) = (host.clone(), state.clone());
        let gone = Arc::new(AtomicBool::new(false));
        let mut pipe = Pipe { sends: format!("{line}\n").into_bytes(), gone: gone.clone(), ..Pipe::default() };
        (
            std::thread::spawn(move || {
                serve(host.as_ref(), &state, &mut pipe);
                pipe.got
            }),
            gone,
        )
    }

    fn told(wait: std::thread::JoinHandle<Vec<u8>>) -> Value {
        serde_json::from_slice(&wait.join().unwrap()).unwrap()
    }

    #[test]
    fn wait_gives_the_next_change_and_not_one_from_before() {
        let (host, dir) = host("wait");
        let state = Arc::new(quick());
        let first = store::now_ms() - 60_000;
        record(&dir, &event(first)).unwrap();
        let (wait, _) = waiting(&host, &state, r#"{"cmd":"wait","watch":"Door","timeout_s":20}"#);
        // The wait runs on a thread of its own, which a busy computer may start late: wait
        // until it has taken its place instead of trusting a fixed pause, then give it the
        // moment it needs to note the time it began.
        let began = Instant::now();
        while state.waits.load(Ordering::SeqCst) != 1 {
            assert!(began.elapsed() < Duration::from_secs(10), "the wait never began");
            std::thread::sleep(Duration::from_millis(2));
        }
        std::thread::sleep(Duration::from_millis(50));
        assert!(!wait.is_finished(), "the old change is not the next one");
        assert_eq!(state.waits.load(Ordering::SeqCst), 1);
        let at = store::now_ms(); // after the wait began, and not after the next one begins
        record(&dir, &event(at)).unwrap();
        let got = told(wait);
        assert_eq!((got["ok"].as_bool(), got["change"]["time"].as_i64()), (Some(true), Some(at)), "{got}");
        assert_eq!(got["change"]["after"], json!(dir.join("w1").join(format!("{at}_after.png"))));
        assert_eq!(exit_code(&got), 0);
        assert_eq!(state.waits.load(Ordering::SeqCst), 0, "its place is free again");

        let timed_out = send(&host, &state, r#"{"cmd":"wait","watch":"w1","timeout_s":0}"#);
        assert_eq!((timed_out["ok"].as_bool(), &timed_out["change"], timed_out["timeout"].as_bool()), (Some(true), &Value::Null, Some(true)));
        assert!(timed_out["since"].as_i64().unwrap() >= at, "what to ask with next time");
        assert_eq!(exit_code(&timed_out), 2);

        // with `since`, the first change after that time, though it is already there
        assert_eq!(send(&host, &state, &format!(r#"{{"cmd":"wait","watch":"w1","timeout_s":20,"since":{}}}"#, first - 1))["change"]["time"], first);
        assert_eq!(send(&host, &state, &format!(r#"{{"cmd":"wait","watch":"w1","timeout_s":20,"since":{first}}}"#))["change"]["time"], at);
        assert_eq!(send(&host, &state, &format!(r#"{{"cmd":"wait","watch":"w1","timeout_s":0,"since":{at}}}"#)), json!({ "ok": true, "change": null, "timeout": true, "since": at, "state": "watching", "note": null }), "nothing after the newest");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn wait_ends_when_the_watch_or_everything_is_paused_the_watch_deleted_or_the_switch_turned_off() {
        let (host, dir) = host("ends");
        let state = Arc::new(quick());
        let line = r#"{"cmd":"wait","watch":"w1","timeout_s":20}"#;

        host.config.lock().unwrap().watches[0].enabled = false;
        assert_eq!(send(&host, &state, line), json!({ "ok": false, "code": "paused", "error": "The watch is paused." }), "paused from the start");
        host.config.lock().unwrap().watches[0].enabled = true;
        host.paused.store(true, Ordering::SeqCst);
        assert_eq!(send(&host, &state, line), json!({ "ok": false, "code": "paused", "error": "All watches are paused." }));
        host.paused.store(false, Ordering::SeqCst);

        let (wait, _) = waiting(&host, &state, line);
        std::thread::sleep(Duration::from_millis(60));
        assert!(!wait.is_finished());
        host.config.lock().unwrap().watches[0].enabled = false;
        assert_eq!(told(wait)["error"], "The watch is paused.", "paused while waited on");
        host.config.lock().unwrap().watches[0].enabled = true;

        let (wait, _) = waiting(&host, &state, line);
        std::thread::sleep(Duration::from_millis(60));
        host.paused.store(true, Ordering::SeqCst);
        assert_eq!(told(wait)["error"], "All watches are paused.");
        host.paused.store(false, Ordering::SeqCst);

        let (wait, _) = waiting(&host, &state, line);
        std::thread::sleep(Duration::from_millis(60));
        host.config.lock().unwrap().settings.cli = false;
        let off = told(wait);
        assert_eq!((off["code"].as_str(), exit_code(&off)), (Some("off"), 3));
        host.config.lock().unwrap().settings.cli = true;

        let (wait, gone) = waiting(&host, &state, line);
        std::thread::sleep(Duration::from_millis(60));
        gone.store(true, Ordering::SeqCst);
        assert_eq!(wait.join().unwrap(), b"", "a client that went away is not waited for");
        assert_eq!(state.waits.load(Ordering::SeqCst), 0);

        let (wait, _) = waiting(&host, &state, line);
        std::thread::sleep(Duration::from_millis(60));
        host.config.lock().unwrap().watches.clear();
        assert_eq!(told(wait)["code"], "no_such_watch");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Two ends of a connection in memory. Dropping one end is seen by the other.
    struct End {
        reads: Arc<Mutex<(Vec<u8>, bool)>>,
        writes: Arc<Mutex<(Vec<u8>, bool)>>,
    }
    fn pair() -> (End, End) {
        let (a, b): (Arc<Mutex<(Vec<u8>, bool)>>, Arc<Mutex<(Vec<u8>, bool)>>) = Default::default();
        (End { reads: a.clone(), writes: b.clone() }, End { reads: b, writes: a })
    }
    impl Drop for End {
        fn drop(&mut self) {
            self.writes.lock().unwrap().1 = true;
            self.reads.lock().unwrap().1 = true;
        }
    }
    impl Read for End {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            loop {
                let mut held = self.reads.lock().unwrap();
                if !held.0.is_empty() || held.1 {
                    let n = buf.len().min(held.0.len());
                    buf[..n].copy_from_slice(&held.0[..n]);
                    held.0.drain(..n);
                    return Ok(n);
                }
                drop(held);
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
    impl Write for End {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            let mut held = self.writes.lock().unwrap();
            if held.1 {
                return Err(std::io::ErrorKind::BrokenPipe.into());
            }
            held.0.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Conn for End {
        fn ready(&mut self) -> Option<usize> {
            let held = self.reads.lock().unwrap();
            (!held.0.is_empty() || !held.1).then_some(held.0.len())
        }
    }

    /// A client's wait and the app's side of it, each on its own thread, as the MCP server
    /// asks it: given up when `gone` is set.
    fn client_wait(host: &Arc<Fake>, state: &Arc<State>) -> (std::thread::JoinHandle<Option<Value>>, Arc<AtomicBool>) {
        let (mut ours, mut theirs) = pair();
        let (host, state) = (host.clone(), state.clone());
        std::thread::spawn(move || serve(host.as_ref(), &state, &mut theirs));
        let gone = Arc::new(AtomicBool::new(false));
        let flag = gone.clone();
        (std::thread::spawn(move || converse(&mut ours, &json!({ "cmd": "wait", "watch": "w1", "timeout_s": 600 }), &|| flag.load(Ordering::SeqCst), Duration::from_millis(5))), gone)
    }

    #[test]
    fn a_wait_that_is_taken_back_frees_exactly_its_own_place_and_the_others_keep_theirs() {
        let (host, dir) = host("taken-back");
        let state = Arc::new(quick());
        let until = |what: &dyn Fn() -> bool| {
            let began = Instant::now();
            while !what() {
                assert!(began.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let mut waits: Vec<_> = (0..MAX_WAITS).map(|_| client_wait(&host, &state)).collect();
        until(&|| state.waits.load(Ordering::SeqCst) == MAX_WAITS);
        assert_eq!(send(&host, &state, r#"{"cmd":"wait","watch":"w1"}"#)["code"], "refused", "all places are taken");
        // one is taken back: its place is free within the app's next looks, and only its
        let (taken, gone) = waits.remove(0);
        let began = Instant::now();
        gone.store(true, Ordering::SeqCst);
        assert_eq!(taken.join().unwrap(), None, "the client's side gave up and answered nothing");
        until(&|| state.waits.load(Ordering::SeqCst) == MAX_WAITS - 1);
        assert!(began.elapsed() < Duration::from_secs(1), "{:?}", began.elapsed());
        std::thread::sleep(state.tick * 10);
        assert_eq!(state.waits.load(Ordering::SeqCst), MAX_WAITS - 1, "exactly one");
        // the free place can be taken, and then the seventeenth is refused again
        let later = client_wait(&host, &state);
        until(&|| state.waits.load(Ordering::SeqCst) == MAX_WAITS);
        assert_eq!(send(&host, &state, r#"{"cmd":"wait","watch":"w1"}"#)["code"], "refused");
        // the fifteen that were never taken back held their places all along: each gets the change
        let time = store::now_ms() + 1000;
        record(&dir, &event(time)).unwrap();
        waits.push(later);
        for (wait, _) in waits {
            let told = wait.join().unwrap().expect("not given up");
            assert_eq!((told["ok"].as_bool(), told["change"]["time"].as_i64()), (Some(true), Some(time)), "{told}");
        }
        until(&|| state.waits.load(Ordering::SeqCst) == 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_seventeenth_wait_is_refused_and_a_wait_lasts_a_day_at_most() {
        let (host, dir) = host("many");
        let state = Arc::new(quick());
        let waits: Vec<_> = (0..MAX_WAITS).map(|_| waiting(&host, &state, r#"{"cmd":"wait","watch":"w1"}"#)).collect();
        let began = Instant::now();
        while state.waits.load(Ordering::SeqCst) < MAX_WAITS {
            assert!(began.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
        let one_more = send(&host, &state, r#"{"cmd":"wait","watch":"w1"}"#);
        assert_eq!(one_more, json!({ "ok": false, "code": "refused", "error": "16 waits are already open." }));
        assert_eq!(send(&host, &state, r#"{"cmd":"list"}"#)["ok"], true, "everything else still answers");
        for (wait, gone) in waits {
            gone.store(true, Ordering::SeqCst);
            wait.join().unwrap();
        }
        assert_eq!(state.waits.load(Ordering::SeqCst), 0);
        assert_eq!(MAX_WAIT_S, 24 * 3600);
        assert_eq!(None::<u64>.unwrap_or(MAX_WAIT_S).min(MAX_WAIT_S), u64::MAX.min(MAX_WAIT_S), "no time given is the longest, not forever");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_request_is_at_most_8_kb_and_a_client_that_says_nothing_is_let_go() {
        let (host, dir) = host("bounds");
        let state = quick();
        assert_eq!(MAX_LINE, 8192);
        let long = format!(r#"{{"cmd":"add","name":"{}","region":[0,0,50,50]}}"#, "n".repeat(MAX_LINE));
        assert_eq!(send(&host, &state, &long), json!({ "ok": false, "code": "bad_request", "error": "A request is at most 8192 bytes." }));
        let mut endless = Pipe { sends: vec![b'x'; 100_000], ..Pipe::default() };
        serve(host.as_ref(), &state, &mut endless);
        assert!(endless.sends.len() > 90_000, "the rest is not even read");
        let fits = format!(r#"{{"cmd":"list"}}{}"#, " ".repeat(MAX_LINE - 14));
        assert_eq!((fits.len(), send(&host, &state, &fits)["ok"].as_bool()), (MAX_LINE, Some(true)));

        let began = Instant::now();
        let mut silent = Pipe::default();
        serve(host.as_ref(), &state, &mut silent);
        assert!(began.elapsed() >= Duration::from_millis(150) && began.elapsed() < Duration::from_secs(3));
        assert_eq!(serde_json::from_slice::<Value>(&silent.got).unwrap()["error"], "No request came in time.");
        let mut half = Pipe { sends: br#"{"cmd":"li"#.to_vec(), ..Pipe::default() };
        serve(host.as_ref(), &state, &mut half);
        assert_eq!(serde_json::from_slice::<Value>(&half.got).unwrap()["code"], "bad_request", "a line that never ends");
        assert_eq!(State::default().request, Duration::from_secs(3));
        assert_eq!(host.config().watches.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_command_line_becomes_the_request_it_stands_for() {
        let args = |line: &str| line.split(' ').map(String::from).collect::<Vec<_>>();
        assert_eq!(request(&args("status")).unwrap(), json!({ "cmd": "status" }));
        assert_eq!(
            request(&args("add --name Build --region 100,250,200,120 --interval 500ms --threshold 2.5% --quiet 60 --no-notify --paused")).unwrap(),
            json!({ "cmd": "add", "name": "Build", "region": [100, 250, 200, 120], "interval_ms": 500, "threshold": 2.5, "quiet_s": 60, "notify": false, "paused": true })
        );
        assert_eq!(request(&["add".into(), "--name".into(), "Build log".into(), "--window".into(), "7".into(), "--interval".into(), "2".into()]).unwrap(), json!({ "cmd": "add", "name": "Build log", "window": 7, "interval_ms": 2000 }));
        assert_eq!(request(&args("history w1 --limit 5")).unwrap(), json!({ "cmd": "history", "watch": "w1", "limit": 5 }));
        assert_eq!(request(&args("wait Door --timeout 90")).unwrap(), json!({ "cmd": "wait", "watch": "Door", "timeout_s": 90 }));
        assert_eq!(request(&args("wait Door --timeout 2m")).unwrap()["timeout_s"], 120);
        assert_eq!(request(&args("wait Door --since 1796911801592")).unwrap(), json!({ "cmd": "wait", "watch": "Door", "since": 1796911801592i64 }));
        assert_eq!(request(&args("pause w1")).unwrap(), json!({ "cmd": "pause", "watch": "w1" }));
        // each of them is a request the app reads
        for line in ["status", "list", "windows", "add --name a --region 1,2,30,40", "pause w1", "resume w1", "history w1", "wait w1 --timeout 1"] {
            serde_json::from_value::<Request>(request(&args(line)).unwrap()).unwrap_or_else(|e| panic!("{line}: {e}"));
        }
        for line in ["add --region 1,2,3,4", "add --name x --region 1,2,3", "add --name x --region a,b,c,d", "add --name", "wait", "pause", "history w1 w2", "list --all", "add --name x --actions calc", "status --settings", "wait w1 --timeout soon"] {
            assert!(request(&args(line)).is_err(), "{line}");
        }
        for cmd in COMMANDS.iter().filter(|c| **c != "help") {
            assert!(HELP.contains(&format!("{cmd} ")), "{cmd} is in the help");
        }
        assert_eq!((exit_code(&fail("not_running", "")), exit_code(&fail("off", "")), exit_code(&fail("paused", "")), exit_code(&json!({ "ok": true }))), (3, 3, 1, 0));

        // started as the app: nothing, or only options
        for line in ["", "--hidden", "-psn_0_12345", "--hidden list"] {
            let words: Vec<String> = line.split(' ').filter(|w| !w.is_empty()).map(String::from).collect();
            assert_eq!(run_with(&words, &mut Vec::new()), None, "{line}");
        }
        // a word that is no command is a mistake, and does not open the app
        let mut said = Vec::new();
        assert_eq!(run_with(&args("lst"), &mut said), Some(1));
        assert_eq!(serde_json::from_slice::<Value>(&said).unwrap()["code"], "bad_request");
        let mut said = Vec::new();
        assert_eq!(run_with(&args("help"), &mut said), Some(0));
        assert!(said.starts_with(b"Region Watch on the command line."));
    }

    #[test]
    fn the_folder_on_a_mac_is_named_after_the_apps_identifier() {
        assert!(include_str!("../tauri.conf.json").contains(&format!("\"identifier\": \"{IDENT}\"")));
    }

    /// A host and a channel of this test's own, and a way to ask over it.
    #[cfg(unix)]
    #[test]
    fn the_socket_is_for_this_user_alone_and_answers() {
        use std::os::unix::fs::PermissionsExt;
        let (host, dir) = host("socket");
        let place = dir.join("cli");
        let listener = os::listen_at(place.clone(), place.join("cli.sock")).unwrap();
        assert_eq!(std::fs::metadata(&place).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(std::fs::metadata(place.join("cli.sock")).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(os::own(&place));
        std::fs::set_permissions(&place, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!os::own(&place), "a folder others can enter is not trusted");
        std::fs::set_permissions(&place, std::fs::Permissions::from_mode(0o700)).unwrap();

        let state = Arc::new(quick());
        let (for_loop, accepting, serving) = (state.clone(), listener.clone(), host.clone());
        let server = std::thread::spawn(move || {
            os::accept(&accepting, &for_loop.stop, &mut |why| panic!("{why}"), &mut |mut conn| {
                assert_eq!(os::peer(&conn.0), Some(unsafe { libc::geteuid() }), "the caller is this user");
                serve(serving.as_ref(), &for_loop, &mut conn)
            })
        });
        let ask = |line: &str| {
            let mut conn = std::os::unix::net::UnixStream::connect(place.join("cli.sock")).unwrap();
            conn.write_all(format!("{line}\n").as_bytes()).unwrap();
            let mut said = String::new();
            conn.read_to_string(&mut said).unwrap();
            serde_json::from_str::<Value>(&said).unwrap()
        };
        assert_eq!(ask(r#"{"cmd":"status"}"#)["watches"], 1);
        assert_eq!(ask(r#"{"cmd":"add","name":"x","region":[0,0,50,50],"trigger":{}}"#)["code"], "bad_request");
        // a client that connects and says nothing holds nobody else up
        let _silent = std::os::unix::net::UnixStream::connect(place.join("cli.sock")).unwrap();
        assert_eq!(ask(r#"{"cmd":"list"}"#)["ok"], true);

        state.stop.store(true, Ordering::SeqCst);
        os::close(&listener);
        server.join().unwrap();
        assert!(!place.join("cli.sock").exists(), "switched off, the socket is gone");
        assert!(std::os::unix::net::UnixStream::connect(place.join("cli.sock")).is_err());
        // one left behind by a crash is no obstacle
        std::fs::write(place.join("cli.sock"), b"").unwrap();
        os::close(&os::listen_at(place.clone(), place.join("cli.sock")).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// For trying the real command against a stand-in for the app, where the app itself
    /// cannot be started: `REGION_WATCH_STAND_IN=1 REGION_WATCH_DATA=<folder> cargo test
    /// stands_in -- --ignored`, then the program with the same REGION_WATCH_DATA and a command.
    #[test]
    #[ignore]
    fn stands_in_for_the_app_for_a_while() {
        if std::env::var_os("REGION_WATCH_STAND_IN").is_none() || std::env::var_os("REGION_WATCH_DATA").is_none() {
            return;
        }
        let (host, dir) = host("stand-in");
        let _server = Server::start(host.clone()).unwrap();
        for n in 0..12 {
            std::thread::sleep(Duration::from_secs(5));
            record(&dir, &event(store::now_ms())).unwrap();
            if n == 8 {
                host.config.lock().unwrap().settings.cli = false;
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn the_pipe_is_this_users_alone_cannot_be_made_twice_and_answers() {
        let (host, dir) = host("pipe");
        let name = format!(r"\\.\pipe\region-watch-test-{}-{}", std::process::id(), store::now_ms());
        assert!(os::connect_to(&name).is_err(), "switched off, there is no pipe");
        let listener = os::listen_at(name.clone()).unwrap();
        assert!(os::listen_at(name.clone()).is_err(), "whoever comes second does not get the name");
        assert!(os::name().unwrap().starts_with(r"\\.\pipe\region-watch-S-1-5-"));

        let state = Arc::new(quick());
        let (for_loop, accepting, serving) = (state.clone(), listener.clone(), host.clone());
        let server = std::thread::spawn(move || os::accept(&accepting, &for_loop.stop, &mut |why| panic!("{why}"), &mut |mut conn| serve(serving.as_ref(), &for_loop, &mut conn)));
        let ask = |line: &str| {
            let mut conn = os::connect_to(&name).unwrap();
            conn.write_all(format!("{line}\n").as_bytes()).unwrap();
            let mut said = String::new();
            let _ = conn.0.read_to_string(&mut said);
            serde_json::from_str::<Value>(said.trim()).unwrap_or_else(|e| panic!("{said:?}: {e}"))
        };
        assert_eq!(ask(r#"{"cmd":"status"}"#)["watches"], 1);
        assert_eq!(ask(r#"{"cmd":"add","name":"x","region":[0,0,50,50],"trigger":{}}"#)["code"], "bad_request");
        // a client that connects and says nothing holds nobody else up
        let _silent = os::connect_to(&name).unwrap();
        assert_eq!(ask(r#"{"cmd":"list"}"#)["ok"], true);

        // the largest answer there is, to a client that never reads it: the app does not wait
        for n in 1..=250 {
            record(&dir, &event(n * 1000)).unwrap();
        }
        let mut deaf = os::connect_to(&name).unwrap();
        deaf.write_all(b"{\"cmd\":\"history\",\"watch\":\"w1\",\"limit\":200}\n").unwrap();
        // (answered on the accepting thread here: the next client is served only once that is done)
        assert_eq!(ask(r#"{"cmd":"status"}"#)["ok"], true, "the answer was written though nobody reads it");
        let mut whole = String::new();
        let _ = deaf.0.read_to_string(&mut whole);
        let answer: Value = serde_json::from_str(whole.trim()).unwrap();
        assert_eq!(answer["changes"].as_array().unwrap().len(), MAX_HISTORY);
        assert!(whole.len() > 65536 && whole.len() < os::OUT_ROOM / 4, "{} bytes: more than the old room, far less than the new", whole.len());

        // switched off and on again in one go, with a client still connected and a wait open
        let _still = os::connect_to(&name).unwrap();
        let mut waiting = os::connect_to(&name).unwrap();
        waiting.write_all(b"{\"cmd\":\"wait\",\"watch\":\"w1\"}\n").unwrap();
        std::thread::sleep(Duration::from_millis(100));
        state.stop.store(true, Ordering::SeqCst);
        os::close(&listener);
        drop(listener);
        let again = os::listen_at(name.clone()).expect("the name is free again within the time it is tried for");
        server.join().unwrap();
        drop(again);
        drop(_silent);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
