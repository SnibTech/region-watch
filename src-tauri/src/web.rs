//! The web page for the owner's other devices: the watches, the latest changes with their
//! pictures, and the switch for notifications in that browser.
//!
//! It listens on this computer only (127.0.0.1). Tailscale puts it on the tailnet over
//! HTTPS (see `tailnet.rs`) and says with each request who is asking; only the person
//! signed in to Tailscale on this computer gets an answer. Tailscale is also the only one
//! who knows the path the page lives under (see `secret`), so another program or another
//! user account on this computer cannot ask in Tailscale's name. The page can look, turn
//! its own notifications on and off, and delete changes it names (see `delete_some`). It cannot
//! change watches, settings or actions, and cannot delete anything else.

use crate::Held as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::json;
use tiny_http::{Header, Method, Request, Response, Server};

use crate::store;
use crate::wire::{PageChange, PageDeleted, PageOne, PageState, PageWatch};
use crate::pair::Refused;
use crate::{pair, push, Shared};

/// The port on this computer. Fixed, so the Tailscale mapping still fits after a restart.
pub const PORT: u16 = 8766;

const INDEX: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/pages/remote/index.html"));
const SCRIPT: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/pages/remote/remote.js"));
const STYLE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/pages/remote/remote.css"));
const WORKER: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/pages/remote/sw.js"));
const MANIFEST: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/pages/remote/manifest.webmanifest"));
/// What a browser that is not paired gets instead of the page: where to pair, and the script that hands the code in.
const PAIR_PAGE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/pages/remote/pair.html"));
const PAIR_SCRIPT: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/pages/remote/pair.js"));
/// The reader of QR codes for the pairing page's camera, fetched by it when the camera is used.
const QR_SCRIPT: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/pages/remote/qr.js"));
/// The cookie a paired browser carries. "__Host-" makes the browser keep it for this one
/// host, over https only. Its path is "/": the browser never sees the secret path, which
/// Tailscale puts in front on this computer.
pub const COOKIE: &str = "__Host-rw-device";
const ICON: &[u8] = include_bytes!("../icons/128x128@2x.png");

/// Requests answered at the same time. One that sends its body slowly holds up only itself.
const AT_ONCE: usize = 16;
/// What the page may load: its own files and nothing else, and no other page may frame it.
const POLICY: &str = "default-src 'self'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";
/// What of the device a page may use: nothing.
const NO_DEVICES: &str = "camera=(), microphone=(), geolocation=()";
/// But for the page that pairs a browser, which may ask for the camera to read the code
/// from the computer's screen (itself only, nothing it could frame).
const CAMERA_ONLY: &str = "camera=(self), microphone=(), geolocation=()";

/// The path the page lives under on this computer's port: made once per installation, kept
/// beside the settings, told only to Tailscale as part of where it sends requests. Without
/// it the port answers nothing but "Not found".
pub fn secret(dir: &Path) -> Result<String, String> {
    let file = dir.join("web-path");
    if let Some(kept) = kept_secret(dir) {
        return Ok(kept);
    }
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes).map_err(|e| format!("Could not make the page's secret path: {e}"))?;
    let made: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let e = |e: std::io::Error| format!("Could not keep the page's secret path: {e}");
    std::fs::create_dir_all(dir).map_err(e)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600); // for this user only
    }
    std::io::Write::write_all(&mut options.open(&file).map_err(e)?, made.as_bytes()).map_err(e)?;
    Ok(made)
}

/// The page's secret path, when one was made before. Makes nothing.
pub fn kept_secret(dir: &Path) -> Option<String> {
    let good = |s: &str| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit());
    std::fs::read_to_string(dir.join("web-path")).ok().map(|s| s.trim().to_string()).filter(|s| good(s))
}

pub struct Web {
    /// Who may look from the tailnet. None: nobody, the port is only held.
    owner: Arc<Mutex<Option<String>>>,
    server: Arc<Server>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Web {
    /// Starts answering on this computer. `owner` is who may look from the tailnet, and
    /// `secret` the path Tailscale sends its requests to.
    pub fn start(shared: Arc<Shared>, owner: Option<String>, secret: String) -> Result<Web, String> {
        Web::start_on(shared, owner, secret, PORT)
    }

    fn start_on(shared: Arc<Shared>, owner: Option<String>, secret: String, port: u16) -> Result<Web, String> {
        let server = Server::http(("127.0.0.1", port)).map_err(|e| format!("Could not open port {PORT} on this computer for the web page: {e}"))?;
        let server = Arc::new(server);
        let stop = Arc::new(AtomicBool::new(false));
        let (srv, flag) = (server.clone(), stop.clone());
        let owner = Arc::new(Mutex::new(owner));
        let who = (owner.clone(), secret);
        let busy = Arc::new(AtomicUsize::new(0));
        let thread = std::thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                let Ok(request) = srv.recv() else { continue };
                if flag.load(Ordering::Relaxed) {
                    continue;
                }
                // Who is asking is settled first, from the request line and headers that are
                // already here: whoever may not look gets the answer at once and never one
                // of the places.
                let path = match admitted(&request, who.0.held().clone().as_deref(), &who.1) {
                    Ok(path) => path,
                    Err((code, why)) => {
                        text(request, code, why);
                        continue;
                    }
                };
                // Each request on a thread of its own, so one slow sender stalls nobody else
                // and never the switch in Settings, which waits for this loop only.
                if busy.fetch_add(1, Ordering::SeqCst) >= AT_ONCE {
                    busy.fetch_sub(1, Ordering::SeqCst);
                    text(request, 503, "Busy, try again");
                    continue;
                }
                let (shared, busy) = (shared.clone(), Free(busy.clone()));
                std::thread::spawn(move || {
                    let _busy = busy;
                    answer(request, &shared, &path);
                });
            }
        });
        Ok(Web { owner, server, stop, thread: Some(thread) })
    }

    /// Who may look from now on. None while Tailscale does not say who the owner is: the
    /// port stays this app's, and every request is refused.
    pub fn set_owner(&self, owner: Option<String>) {
        *self.owner.held() = owner;
    }
}

/// Gives a request's place back when its thread ends, however it ends.
struct Free(Arc<AtomicUsize>);

impl Drop for Free {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.server.unblock();
        // Wait for the answering thread to let go, so the port is free when this returns.
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Who gets an answer: the owner, by the login Tailscale puts on each request. Tailscale
/// sets it itself and takes away one a device sent along. A request without a login gets
/// none: that is a tagged device on the tailnet, or something that did not come through
/// Tailscale at all. (This computer's own address used to be answered without a login.
/// Tailscale hands the Host of a request through as the device sent it, so a tagged device
/// could say "localhost" and read everything.)
pub fn may_look(login: Option<&str>, owner: Option<&str>) -> bool {
    match (login, owner) {
        (Some(login), Some(owner)) => owner.eq_ignore_ascii_case(login),
        _ => false,
    }
}

/// The request's path without the secret it has to start with, or none when it does not.
/// Tailscale sends the page's "/" as "/<secret>" and everything else as "/<secret>/...".
pub fn inside<'a>(path: &'a str, secret: &str) -> Option<&'a str> {
    let rest = path.strip_prefix('/')?.strip_prefix(secret)?;
    (!secret.is_empty() && (rest.is_empty() || rest.starts_with('/'))).then_some(rest)
}

/// A name that is one plain file or folder name: letters, digits, "_" and ".", and no "..".
pub fn plain(s: &str) -> bool {
    !s.is_empty() && !s.contains("..") && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
}

/// The page may delete this many changes a minute, however they are spread over requests.
const CHANGES_A_MINUTE: usize = 100;
/// The most changes one request may name. The page lists fewer than that.
const MOST_AT_ONCE: usize = 50;
/// Where it is written down what the page deleted, beside the settings file.
const DELETED_LOG: &str = "page-deletions.jsonl";
/// The log of the page's deletions keeps this many lines.
const DELETED_KEPT: usize = 1000;
static DELETED_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Deletes the changes the page named: the only thing the page can change besides its own
/// notifications. The request is a list of at most `MOST_AT_ONCE` pairs of a watch's id and
/// the time of one change, and nothing but those ids is used of it. A pair counts only when
/// the watch exists and the change is in its log; the others are answered as not found.
/// `device` is the paired browser that asks, and `sees` says which watches it may see; the others do not exist for it.
/// Each deletion is written down with its time. A request that would go over what a minute
/// allows is refused whole: nothing of it is deleted.
///
/// Answers the status and, for 200 and 500, JSON: how many were deleted, which were not
/// found, and which could not be deleted.
fn delete_some(shared: &Shared, device: &str, body: &str, sees: &dyn Fn(&str) -> bool) -> (u16, String) {
    let bad = || (400, "Bad request".to_string());
    let Ok(asked) = serde_json::from_str::<serde_json::Value>(body) else { return bad() };
    let Some(list) = asked["changes"].as_array().filter(|l| !l.is_empty() && l.len() <= MOST_AT_ONCE) else { return bad() };
    let mut pairs: Vec<(&str, i64)> = Vec::new();
    for one in list {
        let (Some(watch), Some(time)) = (one["watch"].as_str(), one["time"].as_i64()) else { return bad() };
        if !plain(watch) {
            return bad();
        }
        if !pairs.contains(&(watch, time)) {
            pairs.push((watch, time));
        }
    }
    let folder = shared.folder();
    // the watches there are for this browser: one it may not see is treated, from here on, exactly as one that does not exist
    let names: std::collections::HashMap<String, String> = shared.config.held().watches.iter().filter(|w| sees(&w.id)).map(|w| (w.id.clone(), w.name.clone())).collect();
    let said = |pairs: &[(&str, i64)]| pairs.iter().map(|(watch, time)| PageChange { watch: watch.to_string(), time: *time }).collect::<Vec<_>>();
    let (found, missing): (Vec<(&str, i64)>, Vec<(&str, i64)>) = pairs.iter().partition(|(watch, time)| names.contains_key(*watch) && store::has_event(&folder.join(watch), *time));
    if found.is_empty() {
        return (200, json!(PageDeleted { deleted: 0, not_found: said(&missing), failed: Vec::new() }).to_string());
    }
    {
        // each browser has its own minute: one that deletes a lot holds up no other
        let mut all = shared.page_deletes.held();
        let now = std::time::Instant::now();
        all.retain(|_, times| {
            while times.front().is_some_and(|t| now.duration_since(*t) > std::time::Duration::from_secs(60)) {
                times.pop_front();
            }
            !times.is_empty()
        });
        let recent = all.entry(device.to_string()).or_default();
        if recent.len() + found.len() > CHANGES_A_MINUTE {
            return (429, "Too many at once, try again in a minute".into());
        }
        recent.extend(std::iter::repeat_n(now, found.len()));
    }
    // watch by watch, in the order they were first named
    let mut watches: Vec<&str> = Vec::new();
    for (watch, _) in &found {
        if !watches.contains(watch) {
            watches.push(watch);
        }
    }
    let (mut deleted, mut failed) = (0, Vec::new());
    for watch in watches {
        let times: Vec<i64> = found.iter().filter(|(w, _)| *w == watch).map(|(_, t)| *t).collect();
        let _ = shared.delete_changes(watch, Some(&times));
        for time in times {
            // gone from the log is what counts, whoever took it
            if store::has_event(&folder.join(watch), time) {
                failed.push((watch, time));
            } else {
                note_deleted(shared.config_file.parent().unwrap_or(Path::new(".")), watch, &names[watch], time);
                deleted += 1;
            }
        }
    }
    if deleted > 0 {
        shared.stale.store(true, Ordering::Relaxed);
    }
    (if failed.is_empty() { 200 } else { 500 }, json!(PageDeleted { deleted, not_found: said(&missing), failed: said(&failed) }).to_string())
}

/// Writes down that the page deleted a change, and when.
fn note_deleted(dir: &Path, watch: &str, name: &str, change: i64) {
    use std::io::Write as _;
    let _one = DELETED_LOCK.held();
    let file = dir.join(DELETED_LOG);
    let line = json!({ "time": store::now_ms(), "watch": watch, "name": name, "change": change, "by": "page" }).to_string();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
        let _ = writeln!(f, "{line}");
    }
    if std::fs::metadata(&file).is_ok_and(|m| m.len() > 512 * 1024) {
        let mut newest = store::last_lines(&file, DELETED_KEPT);
        newest.reverse();
        let _ = store::rewrite(&file, &newest.iter().map(String::as_str).collect::<Vec<_>>());
    }
}

/// A picture's place in the folder for "<watch id>/<file>.png", or none if it is anything else.
pub fn picture_path(folder: &std::path::Path, dir: &str, file: &str) -> Option<PathBuf> {
    (plain(dir) && plain(file) && file.ends_with(".png")).then(|| folder.join(dir).join(file))
}

fn header<'a>(request: &'a Request, name: &'static str) -> Option<&'a str> {
    request.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str())
}

fn reply(request: Request, code: u16, kind: &str, body: Vec<u8>, cache: &str) {
    reply_with(request, code, kind, body, cache, None);
}

/// The value of one cookie in a request's Cookie line.
pub fn cookie<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    line.split(';').filter_map(|one| one.trim().split_once('=')).find(|(n, _)| *n == name).map(|(_, value)| value)
}

/// The line that gives a paired browser its cookie: not for scripts, over https only, never
/// sent along with a request that another site started.
fn cookie_line(token: &str) -> String {
    format!("{COOKIE}={token}; Max-Age={}; Path=/; HttpOnly; Secure; SameSite=Strict", pair::DEVICE_LIFE_MS / 1000)
}

/// As `reply`, and with `set_cookie` the browser is given its cookie, new or again.
fn reply_with(request: Request, code: u16, kind: &str, body: Vec<u8>, cache: &str, set_cookie: Option<String>) {
    respond(request, code, kind, body, cache, set_cookie, NO_DEVICES);
}

/// As `reply_with`, and `may` says what of the device the page may use (Permissions-Policy).
fn respond(request: Request, code: u16, kind: &str, body: Vec<u8>, cache: &str, set_cookie: Option<String>, may: &str) {
    let head = |name: &str, value: &str| Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("plain header");
    let mut response = Response::from_data(body)
        .with_status_code(code)
        .with_header(head("Content-Type", kind))
        .with_header(head("Cache-Control", cache))
        .with_header(head("X-Content-Type-Options", "nosniff"))
        .with_header(head("Referrer-Policy", "no-referrer"))
        .with_header(head("Content-Security-Policy", POLICY))
        .with_header(head("Permissions-Policy", may));
    if let Some(line) = set_cookie {
        response = response.with_header(head("Set-Cookie", &line));
    }
    let _ = request.respond(response);
}

fn text(request: Request, code: u16, body: &str) {
    reply(request, code, "text/plain; charset=utf-8", body.as_bytes().to_vec(), "no-store");
}

/// The changes of a watch the page gets in one answer. Older ones are asked for page by page.
const CHANGES_A_PAGE: usize = 30;

/// One watch as the page shows it. `off` are the watches this browser switched its
/// notifications off for; None when it has no notifications on.
fn watch_said(shared: &Shared, w: &store::Watch, folder: &Path, off: &Option<Vec<String>>) -> PageWatch {
    let s = shared.status.held().get(&w.id).cloned().unwrap_or_default();
    let how = if !w.enabled || shared.paused_all.load(Ordering::Relaxed) {
        "paused"
    } else if s.waiting {
        "waiting"
    } else if s.error.is_some() {
        "problem"
    } else {
        "watching"
    };
    // of a watch's actions only the kind is told here: never an address, a program or its arguments
    let does: Vec<&str> = w.trigger.actions.iter().map(|a| a.word()).collect();
    let dir = folder.join(&w.id);
    // the last change from the log, so it is known after a restart too
    let last = store::read_events(&dir, 1).first().map(|e| e.time);
    PageWatch {
        id: w.id.clone(),
        name: w.name.clone(),
        window: w.window.as_ref().map(|t| t.app.clone()),
        status: how,
        note: s.error,
        last_change: last,
        changes: store::count_events(&dir),
        does,
        alerts: w.notify,
        notify: off.as_ref().map(|off| !off.contains(&w.id)),
    }
}

/// What the front page shows: the watches this browser may see, each with how it is doing,
/// its last change and how many changes it has. No change of any watch is in it.
fn state(shared: &Shared, sees: &dyn Fn(&str) -> bool, off: Option<Vec<String>>) -> serde_json::Value {
    let cfg = shared.config.held().clone();
    let folder = PathBuf::from(&cfg.settings.folder);
    let watches: Vec<_> = cfg.watches.iter().filter(|w| sees(&w.id)).map(|w| watch_said(shared, w, &folder, &off)).collect();
    json!(PageState { watches, notifications: off.is_some(), now: store::now_ms() })
}

/// One watch's own page: the watch, and one page of its changes, the newest first or the
/// ones older than `before`. None for a watch that does not exist or that this browser may
/// not see: the two are not told apart.
fn one_watch(shared: &Shared, id: &str, sees: &dyn Fn(&str) -> bool, off: Option<Vec<String>>, before: Option<i64>) -> Option<serde_json::Value> {
    if !plain(id) || !sees(id) {
        return None;
    }
    let cfg = shared.config.held().clone();
    let w = cfg.watches.iter().find(|w| w.id == id)?;
    let folder = PathBuf::from(&cfg.settings.folder);
    let (changes, more) = store::events_page(&folder.join(id), before, CHANGES_A_PAGE);
    Some(json!(PageOne { watch: watch_said(shared, w, &folder, &off), notifications: off.is_some(), changes, more, now: store::now_ms() }))
}

/// The path inside the page that the request asks for, or how to turn it away.
fn admitted(request: &Request, owner: Option<&str>, secret: &str) -> Result<String, (u16, &'static str)> {
    // Not under the secret path: it did not come through Tailscale. Say nothing more.
    let path = inside(request.url().split(['?', '#']).next().unwrap_or(""), secret).ok_or((404, "Not found"))?;
    if !may_look(header(request, "Tailscale-User-Login"), owner) {
        return Err((403, "Only the owner of this computer can open Region Watch."));
    }
    Ok(path.to_string())
}

/// A browser that is not paired. It gets the words that say how to pair, with their script,
/// style, icon and name (files anyone can read in the app's source, with nothing of this
/// computer in them), and it may hand in a code. Everything else is not there for it: the
/// same answer as for a wrong path.
fn unpaired(mut request: Request, shared: &Shared, parts: &[&str]) {
    match (request.method(), parts) {
        (Method::Get, []) => respond(request, 200, "text/html; charset=utf-8", PAIR_PAGE.into(), "no-store", None, CAMERA_ONLY),
        (Method::Get, ["pair.js"]) => reply(request, 200, "text/javascript; charset=utf-8", PAIR_SCRIPT.into(), "no-cache"),
        (Method::Get, ["qr.js"]) => reply(request, 200, "text/javascript; charset=utf-8", QR_SCRIPT.into(), "no-cache"),
        (Method::Get, ["remote.css"]) => reply(request, 200, "text/css; charset=utf-8", STYLE.into(), "no-cache"),
        (Method::Get, ["manifest.webmanifest"]) => reply(request, 200, "application/manifest+json", MANIFEST.into(), "no-cache"),
        (Method::Get, ["icon.png"]) => reply(request, 200, "image/png", ICON.to_vec(), "max-age=86400"),
        (Method::Post, ["api", "pair"]) => {
            // A form on another site cannot set this header, so it cannot post here.
            if header(&request, "X-Region-Watch") != Some("1") {
                return text(request, 403, "Not allowed");
            }
            let mut body = String::new();
            let read = request.as_reader().take(512).read_to_string(&mut body).is_ok();
            let asked = serde_json::from_str::<serde_json::Value>(&body).ok().filter(|_| read);
            let Some(code) = asked.as_ref().and_then(|a| a["code"].as_str()) else { return text(request, 400, "Bad request") };
            let agent = header(&request, "User-Agent").unwrap_or_default().to_string();
            // the code is never written down or put in an answer, right or wrong
            match shared.pairing.exchange(code, &agent, store::now_ms()) {
                Ok(token) => {
                    // a browser that had to make room for this one is not notified any more
                    shared.push.keep_only(&shared.pairing.ids(store::now_ms()));
                    reply_with(request, 200, "text/plain; charset=utf-8", b"ok".to_vec(), "no-store", Some(cookie_line(&token)))
                }
                Err(Refused::Wrong) => text(request, 403, "This code is not good"),
                Err(Refused::TooMany) => text(request, 429, "Too many tries, wait a minute"),
            }
        }
        _ => text(request, 404, "Not found"),
    }
}

fn answer(mut request: Request, shared: &Shared, path: &str) {
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    // Which browser this is, by its cookie. One that is not paired gets none of what follows.
    let token = header(&request, "Cookie").and_then(|line| cookie(line, COOKIE)).map(str::to_string);
    let Some(known) = token.as_deref().and_then(|t| shared.pairing.known(t, store::now_ms())) else {
        return unpaired(request, shared, &parts);
    };
    let (device, renew) = (known.id.clone(), known.renew);
    // What this browser may see is settled here from its cookie. A watch it may not see
    // gets, on every route, the answer a watch that does not exist gets.
    let sees = |watch: &str| known.sees(watch);
    let before = request.url().split_once('?').and_then(|(_, query)| query.split('&').find_map(|pair| pair.strip_prefix("before="))).and_then(|t| t.parse::<i64>().ok());
    // a cookie that is a day old is sent again, so a browser that keeps coming stays paired
    let again = |renew: bool| {
        let line = token.as_deref().filter(|_| renew).map(cookie_line);
        if line.is_some() {
            shared.pairing.cookie_sent(&device, store::now_ms());
        }
        line
    };
    let page = "no-cache";
    match (request.method(), parts.as_slice()) {
        (Method::Get, []) => reply_with(request, 200, "text/html; charset=utf-8", INDEX.into(), page, again(renew)),
        (Method::Get, ["remote.js"]) => reply(request, 200, "text/javascript; charset=utf-8", SCRIPT.into(), page),
        (Method::Get, ["remote.css"]) => reply(request, 200, "text/css; charset=utf-8", STYLE.into(), page),
        (Method::Get, ["sw.js"]) => reply(request, 200, "text/javascript; charset=utf-8", WORKER.into(), page),
        (Method::Get, ["manifest.webmanifest"]) => reply(request, 200, "application/manifest+json", MANIFEST.into(), page),
        (Method::Get, ["icon.png"]) => reply(request, 200, "image/png", ICON.to_vec(), "max-age=86400"),
        (Method::Get, ["api", "state"]) => reply_with(request, 200, "application/json", state(shared, &sees, shared.push.off_for(&device)).to_string().into_bytes(), "no-store", again(renew)),
        (Method::Get, ["api", "watch", id]) => match one_watch(shared, id, &sees, shared.push.off_for(&device), before) {
            Some(said) => reply(request, 200, "application/json", said.to_string().into_bytes(), "no-store"),
            None => text(request, 404, "Not found"),
        },
        (Method::Post, ["api", "notify"]) => {
            // As below: only this page's own script can send the header.
            if header(&request, "X-Region-Watch") != Some("1") {
                return text(request, 403, "Not allowed");
            }
            let mut body = String::new();
            let read = request.as_reader().take(1024).read_to_string(&mut body).is_ok();
            let asked = serde_json::from_str::<serde_json::Value>(&body).ok().filter(|_| read);
            let (Some(watch), Some(on)) = (asked.as_ref().and_then(|a| a["watch"].as_str()), asked.as_ref().and_then(|a| a["on"].as_bool())) else { return text(request, 400, "Bad request") };
            if !plain(watch) || !sees(watch) || !shared.config.held().watches.iter().any(|w| w.id == watch) {
                return text(request, 404, "Not found");
            }
            // the choice is kept with this browser's notifications: without those there is none
            if shared.push.set_watch(&device, watch, on) { text(request, 200, "ok") } else { text(request, 409, "Notifications are off in this browser") }
        }
        (Method::Get, ["api", "push-key"]) => match shared.push.public_key() {
            Ok(key) => text(request, 200, &key),
            Err(e) => text(request, 500, &e),
        },
        (Method::Get, ["pic", dir, file]) => {
            let bytes = Some(()).filter(|_| sees(dir)).and_then(|_| picture_path(&shared.folder(), dir, file)).and_then(|p| std::fs::read(p).ok());
            match bytes {
                // A change's pictures never change; the small picture of a watch does.
                Some(bytes) => reply(request, 200, "image/png", bytes, if *file == "thumb.png" { "no-cache" } else { "max-age=31536000, immutable" }),
                None => text(request, 404, "Not found"),
            }
        }
        (Method::Post, ["api", what @ ("subscribe" | "unsubscribe")]) => {
            // A form on another site cannot set this header, so it cannot post here.
            if header(&request, "X-Region-Watch") != Some("1") {
                return text(request, 403, "Not allowed");
            }
            let what = what.to_string();
            let mut body = String::new();
            let read = request.as_reader().take(8192).read_to_string(&mut body).is_ok();
            let sub = serde_json::from_str::<serde_json::Value>(&body).ok().filter(|_| read);
            let done = match (what.as_str(), sub) {
                ("subscribe", Some(sub)) => serde_json::from_value::<push::Subscription>(sub).is_ok_and(|s| shared.push.add(s, &device)),
                // its own and nobody else's, whatever address it names; the answer does not say which it was
                ("unsubscribe", Some(sub)) => sub["endpoint"].as_str().map(|e| shared.push.remove(e, &device)).is_some(),
                _ => false,
            };
            if done { text(request, 200, "ok") } else { text(request, 400, "Bad request") }
        }
        (Method::Post, ["api", "delete"]) => {
            // As above: only this page's own script can send the header.
            if header(&request, "X-Region-Watch") != Some("1") {
                return text(request, 403, "Not allowed");
            }
            // 50 pairs are well under this; a longer body is cut and then no JSON
            let mut body = String::new();
            if request.as_reader().take(8192).read_to_string(&mut body).is_err() {
                return text(request, 400, "Bad request");
            }
            match delete_some(shared, &device, &body, &sees) {
                (code @ (200 | 500), said) => reply(request, code, "application/json", said.into_bytes(), "no-store"),
                (code, said) => text(request, code, &said),
            }
        }
        _ => text(request, 404, "Not found"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Event;

    #[test]
    fn only_the_owner_looks() {
        let owner = Some("someone@example.com");
        assert!(may_look(Some("Someone@example.com"), owner));
        assert!(!may_look(Some("other@example.com"), owner));
        assert!(!may_look(None, owner), "a tagged device carries no login, whatever Host it names");
        assert!(!may_look(None, None));
        assert!(!may_look(Some("someone@example.com"), None), "the owner is not known");
    }

    #[test]
    fn only_requests_under_the_secret_path_are_looked_at() {
        assert_eq!(inside("/abc123", "abc123"), Some(""));
        assert_eq!(inside("/abc123/api/state", "abc123"), Some("/api/state"));
        for path in ["/", "/api/state", "/abc1234/api/state", "/abc12", "abc123/api/state", "/x/abc123/api/state", ""] {
            assert_eq!(inside(path, "abc123"), None, "{path}");
        }
        assert_eq!(inside("/", ""), None, "no secret, no way in");
    }

    #[test]
    fn the_secret_path_is_made_once_and_kept() {
        let dir = std::env::temp_dir().join(format!("region-watch-path-{}", store::now_ms()));
        let first = secret(&dir).unwrap();
        assert!(first.len() == 32 && first.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(secret(&dir).unwrap(), first);
        std::fs::write(dir.join("web-path"), "short").unwrap();
        let again = secret(&dir).unwrap();
        assert!(again.len() == 32 && again != first, "a damaged file is replaced, never used");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// One request to the page, as raw text, and all of the answer: status line, headers, body.
    fn ask_whole(port: u16, request: &str) -> String {
        use std::io::Write as _;
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).unwrap();
        String::from_utf8_lossy(&answer).into_owned()
    }

    /// One request to the page, as raw text, and the answer's status and body.
    fn ask(port: u16, request: &str) -> (u16, String) {
        let answer = ask_whole(port, request);
        let code = answer.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
        (code, answer.split_once("\r\n\r\n").map(|(_, body)| body.to_string()).unwrap_or_default())
    }

    /// A code that could not be replaced is gone: the window stops showing it, so it must
    /// not go on working, least of all when it gave more than what was asked for now.
    #[test]
    fn a_code_that_could_not_be_replaced_does_not_stay_valid() {
        let dir = std::env::temp_dir().join(format!("region-watch-code-{}", store::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let shared = shared_in(&dir, store::load_config(&dir.join("config.json"), &dir.join("pictures").to_string_lossy()).0);
        let now = store::now_ms();
        // the page is on: a code for every watch is showing
        *shared.remote.held() = crate::Remote { url: Some("https://pc.example.ts.net:8443/".into()), error: None };
        assert!(crate::make_code(&shared, None).is_ok());
        assert!(shared.pairing.code_left(now).is_some());
        // Tailscale restarted: the page has no address. The owner asks for a narrower code
        *shared.remote.held() = crate::Remote { url: None, error: Some("Tailscale stopped serving the page.".into()) };
        assert!(crate::make_code(&shared, Some(vec!["w1".into()])).is_err());
        assert_eq!(shared.pairing.code_left(now), None, "the wider code from before is gone too");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The app's state as far as the page needs it, with its settings in `dir`.
    fn shared_in(dir: &Path, config: store::Config) -> Arc<Shared> {
        Arc::new(Shared {
            config_file: dir.join("config.json"),
            config: std::sync::Mutex::new(config),
            status: Default::default(),
            resets: Default::default(),
            covered: Default::default(),
            paused_all: AtomicBool::new(false),
            push: push::Push::new(dir.to_path_buf()),
            pairing: pair::Pairing::new(dir.to_path_buf()),
            web: Default::default(),
            remote: Default::default(),
            acting: Default::default(),
            switching: Default::default(),
            notice: Default::default(),
            read_only: AtomicBool::new(false),
            stale: AtomicBool::new(false),
            page_deletes: Default::default(), cli: Default::default(), serving: Default::default(),
        })
    }

    /// For looking at the page in a browser without Tailscale: the real server with the real
    /// page files over a folder of made-up watches and changes, until a file named `stop`
    /// appears in that folder. Something in front has to add the login Tailscale would add.
    ///   REGION_WATCH_PAGE_DATA=<empty folder> REGION_WATCH_PAGE_PORT=8795 cargo test serves_the_page_for_a_look -- --ignored
    #[test]
    #[ignore]
    fn serves_the_page_for_a_look() {
        let (Some(dir), Some(port)) = (std::env::var_os("REGION_WATCH_PAGE_DATA").map(PathBuf::from), std::env::var("REGION_WATCH_PAGE_PORT").ok().and_then(|p| p.parse::<u16>().ok())) else { return };
        let pictures = dir.join("pictures");
        let (mut config, _, _) = store::load_config(&dir.join("config.json"), &pictures.to_string_lossy());
        let now = store::now_ms();
        for (id, name, colour, minutes) in [("w1", "Build status", [40u8, 160, 90, 255], vec![4i64, 31, 58, 75, 1500]), ("w2", "Download window", [60, 90, 200, 255], vec![9, 44, 1560]), ("w3", "Server log", [170, 120, 40, 255], (1..=40).map(|i| i * 13).collect())] {
            let folder = pictures.join(id);
            std::fs::create_dir_all(&folder).unwrap();
            let picture = |shade: u8| image::RgbaImage::from_pixel(120, 80, image::Rgba([colour[0].saturating_add(shade), colour[1], colour[2], 255]));
            picture(0).save(folder.join("thumb.png")).unwrap();
            config.watches.push(store::Watch { id: id.into(), name: name.into(), x: 0, y: 0, w: 120, h: 80, interval_ms: 2000, threshold: 1.5, ignore_faint: true, quiet_s: 30, notify: true, enabled: true, window: None, trigger: Default::default() });
            let mut minutes = minutes;
            minutes.sort_by_key(|m| -m); // the oldest first, as a log is written
            for (n, min) in minutes.iter().enumerate() {
                let t = now - min * 60_000;
                picture(0).save(folder.join(format!("{t}_before.png"))).unwrap();
                picture(60).save(folder.join(format!("{t}_after.png"))).unwrap();
                store::append_event(&folder, &Event { time: t, watch: id.into(), name: name.into(), percent: 1.5 + 7.0 * (n % 9) as f32, before: format!("{t}_before.png"), after: format!("{t}_after.png"), bbox: None, w: 120, h: 80, notified: true, quiet: false, skipped: None }).unwrap();
            }
        }
        let secret = "0123456789abcdef0123456789abcdef";
        let shared = shared_in(&dir, config);
        // behind a real Tailscale, `REGION_WATCH_PAGE_OWNER` is the login it names for the owner
        let owner = std::env::var("REGION_WATCH_PAGE_OWNER").unwrap_or_else(|_| "someone@example.com".into());
        let _web = Web::start_on(shared.clone(), Some(owner), secret.into(), port).unwrap();
        std::fs::write(dir.join("serving"), format!("http://127.0.0.1:{port}/{secret}")).unwrap();
        // What "Pair a device", "Remove" and "Forget all devices" in Settings do, asked for
        // with files: `want-code` gets a new code written to `code`, `want-forget` holds the
        // id of the browser to remove or nothing for all, and `devices` lists who is paired.
        while !dir.join("stop").exists() {
            std::thread::sleep(std::time::Duration::from_millis(200));
            // `want-code` holds the ids of the watches the browser may see, with commas, or nothing for all
            if let Ok(only) = std::fs::read_to_string(dir.join("want-code")) {
                let _ = std::fs::remove_file(dir.join("want-code"));
                let watches = Some(only.trim()).filter(|o| !o.is_empty()).map(|o| o.split(',').map(str::to_string).collect());
                let code = shared.pairing.new_code_for(store::now_ms(), watches).unwrap();
                // with REGION_WATCH_PAGE_ADDRESS (where a browser reaches the page), also the
                // QR code that Settings would show for it, in `qr`: for a camera to read
                if let Ok(address) = std::env::var("REGION_WATCH_PAGE_ADDRESS") {
                    std::fs::write(dir.join("qr"), crate::pair_address(&address, &code).unwrap().1).unwrap();
                }
                std::fs::write(dir.join("code"), code).unwrap();
            }
            if let Ok(id) = std::fs::read_to_string(dir.join("want-forget")) {
                match id.trim() {
                    "" => shared.pairing.forget_all(),
                    id => drop(shared.pairing.remove(id, store::now_ms())),
                }
                shared.push.keep_only(&shared.pairing.ids(store::now_ms()));
                let _ = std::fs::remove_file(dir.join("want-forget"));
            }
            let listed: Vec<_> = shared.pairing.devices(store::now_ms()).iter().map(|d| json!({ "id": d.id, "name": d.name, "paired": d.paired, "seen": d.seen })).collect();
            let _ = std::fs::write(dir.join("devices"), serde_json::Value::from(listed).to_string());
        }
    }

    #[test]
    fn the_page_answers_the_owner_and_nobody_else() {
        let dir = std::env::temp_dir().join(format!("region-watch-web-{}", store::now_ms()));
        let pictures = dir.join("pictures");
        std::fs::create_dir_all(pictures.join("w1")).unwrap();
        std::fs::write(pictures.join("w1").join("thumb.png"), b"png-bytes").unwrap();
        std::fs::write(dir.join("secret.txt"), b"not a picture").unwrap();
        let (mut config, _, _) = store::load_config(&dir.join("config.json"), &pictures.to_string_lossy());
        config.watches.push(store::Watch { id: "w1".into(), name: "Build status".into(), x: 0, y: 0, w: 30, h: 20, interval_ms: 2000, threshold: 1.5, ignore_faint: true, quiet_s: 30, notify: true, enabled: true, window: None, trigger: crate::trigger::Trigger { actions: vec![crate::trigger::Action::web("https://hooks.example.com/SECRET?k=1", false), crate::trigger::Action::command("C:/tools/hidden-program.exe", &["hidden-argument"])], ..Default::default() } });
        let shared = shared_in(&dir, config);
        let web = Web::start_on(shared.clone(), Some("someone@example.com".into()), "5ec2e7".into(), 0).unwrap();
        let port = web.server.server_addr().to_ip().unwrap().port();
        // a browser that was paired, and what Tailscale adds for the owner
        let token = shared.pairing.exchange(&shared.pairing.new_code(store::now_ms()).unwrap(), "", store::now_ms()).unwrap();
        let owner = format!("Tailscale-User-Login: someone@example.com\r\nCookie: {COOKIE}={token}\r\n");
        let owner = owner.as_str();
        // as Tailscale sends it on: under the secret path, with the owner's login
        let get = |path: &str, extra: &str| ask(port, &format!("GET /5ec2e7{path} HTTP/1.1\r\nHost: pc.example.ts.net:8443\r\nConnection: close\r\n{owner}{extra}\r\n"));

        let (code, body) = get("/", "");
        assert_eq!(code, 200);
        assert!(body.contains("<title>Region Watch</title>"));
        let (code, body) = get("/api/state", "");
        assert_eq!(code, 200);
        let state: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(state["watches"][0]["name"], "Build status");
        assert_eq!(state["watches"][0]["status"], "watching");
        assert!(!body.contains("pictures"), "the folder's place on disk is not told");
        assert_eq!(state["watches"][0]["does"], serde_json::json!(["Web request", "Command"]));
        for secret in ["SECRET", "hooks.example.com", "hidden-program", "hidden-argument"] {
            assert!(!body.contains(secret), "{secret} is not told to the page");
        }
        // and the page has no way to change a watch
        for path in ["/api/watch", "/api/save_watch", "/api/trigger", "/api/state"] {
            let post = ask(port, &format!("POST /5ec2e7{path} HTTP/1.1\r\nHost: pc.example.ts.net:8443\r\nConnection: close\r\n{owner}X-Region-Watch: 1\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}")).0;
            assert!(post == 404 || post == 405, "{path} answered {post}");
        }
        assert_eq!(get("/pic/w1/thumb.png", ""), (200, "png-bytes".into()));
        assert_eq!(get("/pic/w1/../secret.txt", "").0, 404);
        assert_eq!(get("/pic/../secret.txt", "").0, 404);
        assert_eq!(get("/config.json", "").0, 404);
        let (code, key) = get("/api/push-key", "");
        assert_eq!((code, key.len()), (200, 87), "a P-256 point in base64");

        assert_eq!(get("", "").0, 200, "the page itself, as Tailscale asks for it");

        // through Tailscale: the owner, someone else on the tailnet, and a device without a login
        let via = |host: &str, login: &str| ask(port, &format!("GET /5ec2e7/api/state HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n{login}\r\n")).0;
        assert_eq!(via("pc.example.ts.net:8443", owner), 200);
        assert_eq!(via("pc.example.ts.net:8443", "Tailscale-User-Login: other@example.com\r\n"), 403);
        assert_eq!(via("pc.example.ts.net:8443", ""), 403);
        // a tagged device that names this computer's own address as the Host: once answered, now refused
        assert_eq!(via("localhost", ""), 403);
        assert_eq!(via(&format!("127.0.0.1:{port}"), ""), 403);
        assert_eq!(ask(port, &format!("GET /5ec2e7/pic/w1/thumb.png HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")).0, 403);
        // another program on this computer: it can name the owner, but not the path
        for path in ["/api/state", "/", "/pic/w1/thumb.png", "/5ec2e/api/state", "/5ec2e70/api/state"] {
            assert_eq!(ask(port, &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n{owner}\r\n")), (404, "Not found".into()), "{path}");
        }

        // a request that never finishes its body holds up nobody else
        let mut slow = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        std::io::Write::write_all(&mut slow, format!("POST /5ec2e7/api/subscribe HTTP/1.1\r\nHost: x\r\n{owner}X-Region-Watch: 1\r\nContent-Length: 500\r\n\r\n{{").as_bytes()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(get("/api/state", "").0, 200, "answered while another request is still sending");

        // turning notifications on needs the page's own header and a real subscription
        let post = |extra: &str, body: &str| ask(port, &format!("POST /5ec2e7/api/subscribe HTTP/1.1\r\nHost: pc.example.ts.net:8443\r\nConnection: close\r\n{owner}Content-Type: application/json\r\nContent-Length: {}\r\n{extra}\r\n{body}", body.len())).0;
        assert_eq!(post("", "{}"), 403);
        assert_eq!(post("X-Region-Watch: 1\r\n", "{}"), 400);
        assert_eq!(post("X-Region-Watch: 1\r\n", r#"{"endpoint":"http://127.0.0.1/x","keys":{"p256dh":"a","auth":"b"}}"#), 400);

        // ---- deleting one change: the only thing the page can change besides its notifications
        let w1 = pictures.join("w1");
        for t in [100i64, 200, 300] {
            let e = Event { time: t, watch: "w1".into(), name: "Build status".into(), percent: 4.5, before: format!("{t}_before.png"), after: format!("{t}_after.png"), bbox: None, w: 10, h: 10, notified: true, quiet: false, skipped: None };
            store::append_event(&w1, &e).unwrap();
            std::fs::write(w1.join(&e.before), b"b").unwrap();
            std::fs::write(w1.join(&e.after), b"a").unwrap();
            crate::trigger::append(&w1, &crate::trigger::Done { time: t + 1, change: t, word: "web".into(), label: "x".into(), ok: true, result: "200".into(), ms: 1, test: false });
        }
        std::fs::create_dir_all(pictures.join("gone")).unwrap();
        store::append_event(&pictures.join("gone"), &Event { time: 100, watch: "gone".into(), name: "Old".into(), percent: 1.0, before: "100_before.png".into(), after: "100_after.png".into(), bbox: None, w: 1, h: 1, notified: false, quiet: false, skipped: None }).unwrap();
        let delete = |path: &str, login: &str, extra: &str, body: &str| ask(port, &format!("POST {path} HTTP/1.1\r\nHost: pc.example.ts.net:8443\r\nConnection: close\r\n{login}Content-Type: application/json\r\nContent-Length: {}\r\n{extra}\r\n{body}", body.len())).0;
        const MINE: &str = "X-Region-Watch: 1\r\n";
        let one = r#"{"changes":[{"watch":"w1","time":200}]}"#;
        assert_eq!(delete("/api/delete", owner, MINE, one), 404, "without the secret path");
        assert_eq!(delete("/5ec2e7/api/delete", "", MINE, one), 403, "without a login");
        assert_eq!(delete("/5ec2e7/api/delete", "Tailscale-User-Login: other@example.com\r\n", MINE, one), 403, "someone else on the tailnet");
        assert_eq!(delete("/5ec2e7/api/delete", owner, "", one), 403, "without the page's own header: another site's form");
        assert_eq!(ask(port, &format!("GET /5ec2e7/api/delete?watch=w1&time=200 HTTP/1.1\r\nHost: x\r\nConnection: close\r\n{owner}{MINE}\r\n")).0, 404, "a link cannot delete");
        let too_many = format!(r#"{{"changes":[{}]}}"#, (0..=MOST_AT_ONCE).map(|t| format!(r#"{{"watch":"w1","time":{t}}}"#)).collect::<Vec<_>>().join(","));
        for bad in [
            r#"{}"#,
            r#"not json"#,
            r#"{"changes":[]}"#,
            r#"{"changes":"all"}"#,
            r#"{"changes":null,"watch":"w1"}"#,
            // one bad pair refuses the whole list: the good one beside it stays
            r#"{"changes":[{"watch":"w1","time":100},{"watch":"w1"}]}"#,
            r#"{"changes":[{"watch":"w1","time":100},{"watch":"w1","time":"200"}]}"#,
            r#"{"changes":[{"watch":"w1","time":100},{"watch":"../w1","time":200}]}"#,
            r#"{"changes":[{"watch":"w1/..","time":200}]}"#,
            r#"{"changes":[{"watch":"..","time":200}]}"#,
            r#"{"changes":[{"watch":"","time":200}]}"#,
            r#"{"changes":[{"watch":"w1","time":2.5}]}"#,
            r#"{"changes":[["w1",200]]}"#,
            // the shapes that would name more than single changes
            r#"{"watch":"w1","time":200}"#,
            r#"{"watch":"w1","times":[100,300]}"#,
            r#"{"watch":"w1"}"#,
            r#"{"watch":"w1","all":true}"#,
            too_many.as_str(),
        ] {
            assert_eq!(delete("/5ec2e7/api/delete", owner, MINE, bad), 400, "{bad}");
        }
        assert_eq!(store::read_events(&w1, 9).len(), 3, "nothing went so far");
        // what is not in a watch's log is not found, and nothing is touched for it
        let answer = |body: &str| -> (u16, serde_json::Value) {
            let (code, said) = ask(port, &format!("POST /5ec2e7/api/delete HTTP/1.1\r\nHost: pc.example.ts.net:8443\r\nConnection: close\r\n{owner}Content-Type: application/json\r\nContent-Length: {}\r\n{MINE}\r\n{body}", body.len()));
            (code, serde_json::from_str(&said).unwrap_or(serde_json::Value::String(said)))
        };
        let (code, said) = answer(r#"{"changes":[{"watch":"w1","time":250},{"watch":"w9","time":200},{"watch":"gone","time":100},{"watch":"pictures","time":200},{"watch":"log.jsonl","time":100},{"watch":"secret.txt","time":1}]}"#);
        assert_eq!((code, said["deleted"].as_i64(), said["notFound"].as_array().map(Vec::len), said["failed"].as_array().map(Vec::len)), (200, Some(0), Some(6), Some(0)), "{said}");
        assert_eq!(store::read_events(&w1, 9).len(), 3);
        assert!(!dir.join(DELETED_LOG).exists());

        let (code, said) = answer(one);
        assert_eq!((code, said["deleted"].as_i64(), said["notFound"].as_array().map(Vec::len)), (200, Some(1), Some(0)), "{said}");
        assert_eq!(store::read_events(&w1, 9).iter().map(|e| e.time).collect::<Vec<_>>(), vec![300, 100], "exactly that line");
        assert!(!w1.join("200_before.png").exists() && !w1.join("200_after.png").exists(), "its two pictures");
        assert_eq!(crate::trigger::read(&w1, 9).iter().map(|d| d.change).collect::<Vec<_>>(), vec![300, 100], "and what its actions did");
        let mut left: Vec<String> = std::fs::read_dir(&w1).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["100_after.png", "100_before.png", "300_after.png", "300_before.png", "log.jsonl", "thumb.png", "triggers.jsonl"]);
        assert!(dir.join("secret.txt").exists() && pictures.join("gone").join("log.jsonl").exists());
        let (code, said) = answer(one);
        assert_eq!((code, said["deleted"].as_i64(), said["notFound"].to_string()), (200, Some(0), r#"[{"time":200,"watch":"w1"}]"#.to_string()), "it is gone, a second time finds nothing");
        let noted = || -> Vec<serde_json::Value> { std::fs::read_to_string(dir.join(DELETED_LOG)).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect() };
        assert_eq!(noted().len(), 1, "each deletion from the page is written down once");
        assert_eq!((noted()[0]["watch"].as_str(), noted()[0]["change"].as_i64(), noted()[0]["name"].as_str()), (Some("w1"), Some(200), Some("Build status")));
        assert!(noted()[0]["time"].as_i64().unwrap() > 1_700_000_000_000);
        let state: serde_json::Value = serde_json::from_str(&get("/api/state", "").1).unwrap();
        assert_eq!((state["watches"][0]["changes"].as_i64(), state["watches"][0]["lastChange"].as_i64()), (Some(2), Some(300)), "the page's list follows");
        let page: serde_json::Value = serde_json::from_str(&get("/api/watch/w1", "").1).unwrap();
        assert_eq!(page["changes"].as_array().unwrap().iter().map(|e| e["time"].as_i64().unwrap()).collect::<Vec<_>>(), vec![300, 100]);

        // several at once, of two watches, one named twice, two that are not there
        let w2 = pictures.join("w2");
        std::fs::create_dir_all(&w2).unwrap();
        {
            let mut cfg = shared.config.lock().unwrap();
            let second = store::Watch { id: "w2".into(), name: "Other".into(), ..cfg.watches[0].clone() };
            cfg.watches.push(second);
        }
        let add = |dir: &Path, id: &str, t: i64| {
            store::append_event(dir, &Event { time: t, watch: id.into(), name: "x".into(), percent: 1.0, before: format!("{t}_before.png"), after: format!("{t}_after.png"), bbox: None, w: 1, h: 1, notified: false, quiet: false, skipped: None }).unwrap();
            std::fs::write(dir.join(format!("{t}_before.png")), b"b").unwrap();
            std::fs::write(dir.join(format!("{t}_after.png")), b"a").unwrap();
        };
        for t in [10i64, 20, 30] {
            add(&w2, "w2", t);
        }
        let (code, said) = answer(r#"{"changes":[{"watch":"w1","time":100},{"watch":"w2","time":20},{"watch":"w1","time":100},{"watch":"w2","time":25},{"watch":"w2","time":10},{"watch":"nobody","time":10}]}"#);
        assert_eq!((code, said["deleted"].as_i64(), said["failed"].to_string()), (200, Some(3), "[]".to_string()), "{said}");
        assert_eq!(said["notFound"].to_string(), r#"[{"time":25,"watch":"w2"},{"time":10,"watch":"nobody"}]"#);
        assert_eq!(store::read_events(&w1, 9).iter().map(|e| e.time).collect::<Vec<_>>(), vec![300]);
        assert_eq!(store::read_events(&w2, 9).iter().map(|e| e.time).collect::<Vec<_>>(), vec![30]);
        assert!(!w2.join("20_before.png").exists() && !w2.join("10_after.png").exists() && w2.join("30_before.png").exists());
        let mut written: Vec<(String, i64)> = noted().iter().map(|n| (n["watch"].as_str().unwrap().to_string(), n["change"].as_i64().unwrap())).collect();
        written.sort();
        assert_eq!(written, [("w1".to_string(), 100), ("w1".to_string(), 200), ("w2".to_string(), 10), ("w2".to_string(), 20)], "each one written down, once");

        // nothing else of the page became writable: no watch, no setting, no action, no
        // clearing of a history, and no file that a log does not name
        for path in ["/api/clear", "/api/delete/w1", "/api/delete_changes", "/api/clear_history", "/api/watch", "/api/watches", "/api/settings", "/api/trigger", "/api/action", "/api/delete_watch", "/pic/w1/300_before.png", "/api/state"] {
            assert_eq!(delete(&format!("/5ec2e7{path}"), owner, MINE, r#"{"changes":[{"watch":"w1","time":300}],"watch":"w1"}"#), 404, "{path}");
        }
        let settings = || serde_json::to_string(&*shared.config.lock().unwrap()).unwrap();
        let before = settings();
        answer(r#"{"changes":[{"watch":"w1","time":300}],"clear":true,"all":true,"watch":"w2","deleteWatch":true,"settings":{"remote":false}}"#);
        assert_eq!(store::read_events(&w2, 9).len(), 1, "what stands beside the list is not used");
        assert_eq!(settings(), before, "the settings, the watches and their actions are as they were");
        assert!(w1.join("thumb.png").exists() && w1.join("triggers.jsonl").exists() && dir.join("secret.txt").exists());

        // held to a number of changes a minute, counted in changes and not in requests: a
        // list that would go over it is refused whole, and nothing of it is deleted
        let used = noted().len();
        for t in 1000..1200i64 {
            store::append_event(&w1, &Event { time: t, watch: "w1".into(), name: "Build status".into(), percent: 1.0, before: format!("{t}_before.png"), after: format!("{t}_after.png"), bbox: None, w: 1, h: 1, notified: false, quiet: false, skipped: None }).unwrap();
        }
        let list = |from: i64, n: i64| format!(r#"{{"changes":[{}]}}"#, (from..from + n).map(|t| format!(r#"{{"watch":"w1","time":{t}}}"#)).collect::<Vec<_>>().join(","));
        let room = (CHANGES_A_MINUTE - used) as i64;
        assert!(room > 50 && room < 100);
        assert_eq!(answer(&list(1000, 50)).1["deleted"].as_i64(), Some(50));
        let (code, _) = answer(&list(1050, 50));
        assert_eq!(code, 429, "50 more would go over {CHANGES_A_MINUTE} a minute");
        assert_eq!(store::read_events(&w1, 999).len(), 150, "refused whole: none of the 50 went");
        // what is left of the minute can still be used, to the last one, and then no more
        assert_eq!(answer(&list(1050, room - 50)).1["deleted"].as_i64(), Some(room - 50));
        assert_eq!(answer(&list(1150, 1)).0, 429);
        assert_eq!(noted().len(), CHANGES_A_MINUTE);
        assert_eq!(store::read_events(&w1, 999).len(), 200 - room as usize);
        // asking for what is not there costs nothing and deletes nothing
        assert_eq!(answer(r#"{"changes":[{"watch":"w1","time":5}]}"#).0, 200);

        let began = std::time::Instant::now();
        drop(web);
        assert!(began.elapsed() < std::time::Duration::from_secs(3), "switching off waited for the slow request");
        drop(slow);
        let closed = (0..40).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
        });
        assert!(closed, "switched off, the port is free again");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The page is for browsers that were paired with a code from the app's own window.
    /// Any other gets nothing of the watches, whoever Tailscale says is asking: that is what
    /// keeps out another account on this computer that opens the page's tailnet address.
    #[test]
    fn a_browser_has_to_be_paired_and_stays_so_until_it_is_removed() {
        let dir = std::env::temp_dir().join(format!("region-watch-paired-{}", store::now_ms()));
        let pictures = dir.join("pictures");
        std::fs::create_dir_all(pictures.join("w1")).unwrap();
        std::fs::write(pictures.join("w1").join("thumb.png"), b"png-bytes").unwrap();
        store::append_event(&pictures.join("w1"), &Event { time: 100, watch: "w1".into(), name: "Build status".into(), percent: 4.5, before: "100_before.png".into(), after: "100_after.png".into(), bbox: None, w: 10, h: 10, notified: true, quiet: false, skipped: None }).unwrap();
        std::fs::write(pictures.join("w1").join("100_after.png"), b"after").unwrap();
        let (mut config, _, _) = store::load_config(&dir.join("config.json"), &pictures.to_string_lossy());
        config.watches.push(store::Watch { id: "w1".into(), name: "Build status".into(), x: 0, y: 0, w: 30, h: 20, interval_ms: 2000, threshold: 1.5, ignore_faint: true, quiet_s: 30, notify: true, enabled: true, window: None, trigger: Default::default() });
        let shared = shared_in(&dir, config);
        let web = Web::start_on(shared.clone(), Some("someone@example.com".into()), "5ec2e7".into(), 0).unwrap();
        let port = web.server.server_addr().to_ip().unwrap().port();
        // everything here comes as Tailscale sends it: under the secret path, as the owner
        let send = |method: &str, path: &str, extra: &str, body: &str| ask_whole(port, &format!("{method} /5ec2e7{path} HTTP/1.1\r\nHost: pc.example.ts.net:8443\r\nConnection: close\r\nTailscale-User-Login: someone@example.com\r\nUser-Agent: Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) Version/18.1 Mobile/15E148 Safari/604.1\r\nContent-Length: {}\r\n{extra}\r\n{body}", body.len()));
        let code_of = |answer: &str| answer.split(' ').nth(1).and_then(|c| c.parse::<u16>().ok()).unwrap_or(0);
        let body_of = |answer: &str| answer.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default();
        let with = |cookie: &str| if cookie.is_empty() { String::new() } else { format!("Cookie: {COOKIE}={cookie}\r\n") };
        let get = |path: &str, cookie: &str| {
            let a = send("GET", path, &with(cookie), "");
            (code_of(&a), body_of(&a))
        };
        let hand_in = |code: &str, extra: &str| send("POST", "/api/pair", &format!("Content-Type: application/json\r\n{extra}"), &json!({ "code": code }).to_string());
        let given = |answer: &str| answer.lines().find(|l| l.to_ascii_lowercase().starts_with("set-cookie:")).map(|l| l.to_string());
        let token_in = |line: &str| line.split_once('=').unwrap().1.split(';').next().unwrap().to_string();
        const MINE: &str = "X-Region-Watch: 1\r\n";
        let nothing = (404, "Not found".to_string());
        let wrong_path = ask(port, "GET /5ec2e70/api/state HTTP/1.1\r\nHost: x\r\nConnection: close\r\nTailscale-User-Login: someone@example.com\r\n\r\n");
        assert_eq!(wrong_path, nothing);
        let private = ["/api/state", "/api/push-key", "/pic/w1/thumb.png", "/pic/w1/100_after.png", "/remote.js", "/sw.js", "/api/pair", "/anything"];

        // ---- not paired: the words about pairing and nothing else, the same answer as a wrong path
        let unpaired = |cookie: &str, why: &str| {
            let (code, page) = get("/", cookie);
            assert_eq!(code, 200, "{why}");
            assert!(page.contains("not paired") && page.contains("pair.js") && !page.contains("remote.js") && !page.contains("Watches"), "{why}: only how to pair");
            for path in private {
                assert_eq!(get(path, cookie), nothing, "{why}: {path}");
            }
            for (path, body) in [("/api/delete", r#"{"changes":[{"watch":"w1","time":100}]}"#), ("/api/subscribe", "{}"), ("/api/unsubscribe", "{}")] {
                let a = send("POST", path, &format!("{MINE}Content-Type: application/json\r\n{}", with(cookie)), body);
                assert_eq!((code_of(&a), body_of(&a)), nothing, "{why}: POST {path}");
            }
        };
        unpaired("", "no cookie");
        unpaired(&"a".repeat(64), "a made-up cookie");
        unpaired("x", "a cookie that is no token");
        assert!(store::has_event(&pictures.join("w1"), 100), "nothing was deleted");
        let (code, script) = get("/pair.js", "");
        assert!(code == 200 && script.contains("api/pair") && script.contains("replaceState"));
        // the camera: its reader is there for a browser that is not paired, and only the
        // page that pairs may ask for the camera
        let (code, script) = get("/qr.js", "");
        assert!(code == 200 && script.contains("function readQr"));
        let whole = |path: &str| send("GET", path, "", "");
        assert!(whole("/").contains("Permissions-Policy: camera=(self), microphone=(), geolocation=()"), "the pairing page may use the camera");
        assert!(whole("/pair.js").contains("Permissions-Policy: camera=(), microphone=(), geolocation=()"));

        // ---- handing in a code
        assert_eq!(code_of(&hand_in("00000000000000000000000000000000", MINE)), 403, "no code is out");
        let code = shared.pairing.new_code(store::now_ms()).unwrap();
        assert_eq!(code_of(&hand_in(&code, "")), 403, "only the page's own script may hand one in");
        assert_eq!(code_of(&send("POST", "/api/pair", MINE, "nonsense")), 400);
        assert_eq!(code_of(&send("GET", &format!("/api/pair?code={code}"), MINE, "")), 404, "a link cannot pair");
        let answer = hand_in(&code, MINE);
        assert_eq!((code_of(&answer), body_of(&answer).as_str()), (200, "ok"));
        let line = given(&answer).expect("the cookie");
        let token = token_in(&line);
        assert!(line.contains(&format!("{COOKIE}=")) && token.len() == 64 && !answer.contains(&code));
        for part in ["; HttpOnly", "; Secure", "; SameSite=Strict", "; Path=/", "; Max-Age=34560000"] {
            assert!(line.contains(part), "{part} in {line}");
        }
        // the code is used up
        assert_eq!(code_of(&hand_in(&code, MINE)), 403);

        // ---- paired: the page, its data and its pictures
        let (code, page) = get("/", &token);
        assert!(code == 200 && page.contains("remote.js") && page.contains("Watches"));
        assert_eq!(get("/api/state", &token).0, 200);
        assert_eq!(get("/pic/w1/thumb.png", &token), (200, "png-bytes".into()));
        assert_eq!(get("/api/pair", &token), nothing);
        // the cookie among others, and not by another name
        let a = send("GET", "/api/state", &format!("Cookie: theme=dark; {COOKIE}={token}; other=1\r\n"), "");
        assert_eq!(code_of(&a), 200);
        assert_eq!(given(&a), None, "a new cookie is not sent again on every request");
        assert_eq!(code_of(&send("GET", "/api/state", &format!("Cookie: rw-device={token}\r\n"), "")), 404);
        // the owner's login is still needed, cookie or not
        assert_eq!(ask(port, &format!("GET /5ec2e7/api/state HTTP/1.1\r\nHost: x\r\nConnection: close\r\nTailscale-User-Login: other@example.com\r\nCookie: {COOKIE}={token}\r\n\r\n")).0, 403);
        assert_eq!(ask(port, &format!("GET /5ec2e7/api/state HTTP/1.1\r\nHost: x\r\nConnection: close\r\nCookie: {COOKIE}={token}\r\n\r\n")).0, 403);
        // in Settings it is listed by what it said it was
        let listed = shared.pairing.devices(store::now_ms());
        assert_eq!(listed.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Safari on iPhone"]);
        let first = listed[0].id.clone();
        // its notifications belong to it, whatever the page says
        let key = {
            use base64::Engine as _;
            use web_push_native::jwt_simple::algorithms::{ECDSAP256PublicKeyLike as _, ES256KeyPair};
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(ES256KeyPair::generate().public_key().public_key().to_bytes_uncompressed())
        };
        let sub = json!({ "endpoint": "https://fcm.googleapis.com/fcm/send/abc", "keys": { "p256dh": key, "auth": "BwcHBwcHBwcHBwcHBwcHBw" }, "device": "someone-else" }).to_string();
        assert_eq!(code_of(&send("POST", "/api/subscribe", &format!("{MINE}Content-Type: application/json\r\n{}", with(&token)), &sub)), 200);
        let kept = std::fs::read_to_string(dir.join("push-browsers.json")).unwrap();
        assert!(kept.contains(&format!(r#""device":"{first}""#)) && !kept.contains("someone-else"), "{kept}");

        // ---- a second browser, and a cookie from another computer's Region Watch
        let second = token_in(&given(&hand_in(&shared.pairing.new_code(store::now_ms()).unwrap(), MINE)).unwrap());
        assert!(second != token && get("/api/state", &second).0 == 200);
        let elsewhere = pair::Pairing::new(dir.join("another-computer"));
        let foreign = elsewhere.exchange(&elsewhere.new_code(store::now_ms()).unwrap(), "", store::now_ms()).unwrap();
        unpaired(&foreign, "a cookie from another installation");

        // ---- too many wrong codes: nothing more is looked at for a minute
        let good = shared.pairing.new_code(store::now_ms()).unwrap();
        for n in 0..pair::WRONG_A_MINUTE {
            assert_eq!(code_of(&hand_in(&format!("{n:032x}"), MINE)), 403, "{n}");
        }
        assert_eq!(code_of(&hand_in("ffffffffffffffffffffffffffffffff", MINE)), 429);
        assert_eq!(shared.pairing.devices(store::now_ms()).len(), 2, "nobody was paired by guessing");
        // the right code is taken all the same, also typed in capitals: wrong tries stop no pairing
        let third = given(&hand_in(&good.to_uppercase(), MINE)).map(|line| token_in(&line)).expect("paired");
        let third = shared.pairing.known(&third, store::now_ms()).unwrap().id;
        assert!(shared.pairing.remove(&third, store::now_ms()));

        // ---- removed in Settings: that browser is out with its notifications, the other stays
        assert!(shared.pairing.remove(&first, store::now_ms()));
        shared.push.keep_only(&shared.pairing.ids(store::now_ms()));
        unpaired(&token, "a removed browser");
        assert_eq!(get("/api/state", &second).0, 200);
        assert_eq!(std::fs::read_to_string(dir.join("push-browsers.json")).unwrap(), "[]");
        // ---- a browser that had to make room for newer ones is out, with its notifications
        let sub = json!({ "endpoint": "https://fcm.googleapis.com/fcm/send/second", "keys": { "p256dh": key, "auth": "BwcHBwcHBwcHBwcHBwcHBw" } }).to_string();
        assert_eq!(code_of(&send("POST", "/api/subscribe", &format!("{MINE}Content-Type: application/json\r\n{}", with(&second)), &sub)), 200);
        assert!(std::fs::read_to_string(dir.join("push-browsers.json")).unwrap().contains("/send/second"));
        std::thread::sleep(std::time::Duration::from_millis(5));
        for n in 0..30 {
            assert!(given(&hand_in(&shared.pairing.new_code(store::now_ms()).unwrap(), MINE)).is_some(), "{n}");
        }
        assert_eq!(shared.pairing.devices(store::now_ms()).len(), 30);
        unpaired(&second, "the browser unused for longest, past thirty");
        assert_eq!(std::fs::read_to_string(dir.join("push-browsers.json")).unwrap(), "[]", "its notifications went with it");
        // ---- forget all
        shared.pairing.forget_all();
        unpaired(&second, "after Forget all devices");
        drop(web);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The page is scoped by watch: a front list without any change in it, one page per
    /// watch that goes through its log, and for each paired browser its own watches (a
    /// watch it may not see does not exist for it, on any route) and its own choice of
    /// which watches notify it.
    #[test]
    fn each_browser_gets_its_own_watches_and_nothing_of_the_others() {
        let dir = std::env::temp_dir().join(format!("region-watch-scoped-{}", store::now_ms()));
        let pictures = dir.join("pictures");
        let (mut config, _, _) = store::load_config(&dir.join("config.json"), &pictures.to_string_lossy());
        for (id, name, changes) in [("w1", "Build status", 35i64), ("w2", "Door", 2)] {
            let folder = pictures.join(id);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("thumb.png"), format!("thumb-{id}")).unwrap();
            for t in 1..=changes {
                let t = t * 100;
                store::append_event(&folder, &Event { time: t, watch: id.into(), name: name.into(), percent: 2.0, before: format!("{t}_before.png"), after: format!("{t}_after.png"), bbox: None, w: 10, h: 10, notified: true, quiet: false, skipped: None }).unwrap();
                std::fs::write(folder.join(format!("{t}_after.png")), format!("after-{id}-{t}")).unwrap();
            }
            config.watches.push(store::Watch { id: id.into(), name: name.into(), x: 0, y: 0, w: 30, h: 20, interval_ms: 2000, threshold: 1.5, ignore_faint: true, quiet_s: 30, notify: id == "w1", enabled: true, window: None, trigger: Default::default() });
        }
        let shared = shared_in(&dir, config);
        let web = Web::start_on(shared.clone(), Some("someone@example.com".into()), "5ec2e7".into(), 0).unwrap();
        let port = web.server.server_addr().to_ip().unwrap().port();
        let now = store::now_ms();
        // two paired browsers: one for all watches, one for w1 only
        let all = shared.pairing.exchange(&shared.pairing.new_code(now).unwrap(), "", now).unwrap();
        let one = shared.pairing.exchange(&shared.pairing.new_code_for(now, Some(vec!["w1".into()])).unwrap(), "", now).unwrap();
        let send = |method: &str, path: &str, token: &str, extra: &str, body: &str| ask(port, &format!("{method} /5ec2e7{path} HTTP/1.1\r\nHost: pc.example.ts.net:8443\r\nConnection: close\r\nTailscale-User-Login: someone@example.com\r\nCookie: {COOKIE}={token}\r\nContent-Length: {}\r\n{extra}\r\n{body}", body.len()));
        let get = |path: &str, token: &str| send("GET", path, token, "", "");
        let json_of = |(code, body): (u16, String)| { assert_eq!(code, 200, "{body}"); serde_json::from_str::<serde_json::Value>(&body).unwrap() };
        const MINE: &str = "X-Region-Watch: 1\r\nContent-Type: application/json\r\n";
        let nothing = (404, "Not found".to_string());

        // ---- A. the front page: the watches, none of their changes
        let front = json_of(get("/api/state", &all));
        assert!(front.get("recent").is_none(), "no mixed list of changes any more");
        let listed = |v: &serde_json::Value| v["watches"].as_array().unwrap().iter().map(|w| (w["id"].as_str().unwrap().to_string(), w["changes"].as_i64().unwrap(), w["lastChange"].as_i64())).collect::<Vec<_>>();
        assert_eq!(listed(&front), [("w1".to_string(), 35, Some(3500)), ("w2".to_string(), 2, Some(200))]);
        assert!(!front.to_string().contains("_after.png"));
        // one watch's page: its newest 30 changes, then the older ones, and only its own
        let first = json_of(get("/api/watch/w1", &all));
        let times = |v: &serde_json::Value| v["changes"].as_array().unwrap().iter().map(|e| e["time"].as_i64().unwrap()).collect::<Vec<_>>();
        assert_eq!((first["watch"]["name"].as_str(), times(&first).len(), times(&first)[0], times(&first)[29], first["more"].as_bool()), (Some("Build status"), 30, 3500, 600, Some(true)));
        assert!(first["changes"].as_array().unwrap().iter().all(|e| e["watch"] == "w1"));
        let second = json_of(get("/api/watch/w1?before=600", &all));
        assert_eq!((times(&second), second["more"].as_bool()), (vec![500, 400, 300, 200, 100], Some(false)));
        assert_eq!(times(&json_of(get("/api/watch/w1?before=100", &all))), Vec::<i64>::new());
        assert_eq!(times(&json_of(get("/api/watch/w2", &all))), [200, 100]);
        for path in ["/api/watch/nobody", "/api/watch/..", "/api/watch/w1/x", "/api/watch"] {
            assert_eq!(get(path, &all), nothing, "{path}");
        }

        // ---- C. the browser paired for w1 only: w2 does not exist for it
        assert_eq!(listed(&json_of(get("/api/state", &one))), [("w1".to_string(), 35, Some(3500))]);
        assert_eq!(times(&json_of(get("/api/watch/w1", &one))).len(), 30);
        assert_eq!(get("/pic/w1/thumb.png", &one), (200, "thumb-w1".into()));
        // every answer about w2 is the answer about a watch nobody has
        for (hidden, unknown) in [("/api/watch/w2", "/api/watch/nobody"), ("/api/watch/w2?before=200", "/api/watch/nobody?before=200"), ("/pic/w2/thumb.png", "/pic/nobody/thumb.png"), ("/pic/w2/100_after.png", "/pic/nobody/100_after.png")] {
            assert_eq!(get(hidden, &one), nothing, "{hidden}");
            assert_eq!(get(hidden, &one), get(unknown, &one), "{hidden}");
            assert_eq!(get(hidden, &all).0, 200, "{hidden} is there for the other browser");
        }
        let delete = |token: &str, body: &str| send("POST", "/api/delete", token, MINE, body);
        let hidden = delete(&one, r#"{"changes":[{"watch":"w2","time":100}]}"#);
        let unknown = delete(&one, r#"{"changes":[{"watch":"nobody","time":100}]}"#);
        assert_eq!(hidden, (200, r#"{"deleted":0,"failed":[],"notFound":[{"time":100,"watch":"w2"}]}"#.to_string()));
        assert_eq!(hidden.1.replace("w2", "nobody"), unknown.1, "told apart by nothing but the name that was asked for");
        // together with one of its own: its own goes, the other stays
        let mixed = json_of(delete(&one, r#"{"changes":[{"watch":"w1","time":100},{"watch":"w2","time":100}]}"#));
        assert_eq!((mixed["deleted"].as_i64(), mixed["notFound"].to_string()), (Some(1), r#"[{"time":100,"watch":"w2"}]"#.to_string()));
        assert!(store::has_event(&pictures.join("w2"), 100) && pictures.join("w2").join("100_after.png").exists() && !store::has_event(&pictures.join("w1"), 100));
        assert!(!std::fs::read_to_string(dir.join(DELETED_LOG)).unwrap().contains("w2"));

        // what a minute allows is each browser's own: one that used its all up stops no other
        for t in 5000..5102i64 {
            store::append_event(&pictures.join("w1"), &Event { time: t, watch: "w1".into(), name: "Build status".into(), percent: 1.0, before: format!("{t}_before.png"), after: format!("{t}_after.png"), bbox: None, w: 1, h: 1, notified: false, quiet: false, skipped: None }).unwrap();
        }
        let list = |from: i64, n: i64| format!(r#"{{"changes":[{}]}}"#, (from..from + n).map(|t| format!(r#"{{"watch":"w1","time":{t}}}"#)).collect::<Vec<_>>().join(","));
        assert_eq!(json_of(delete(&one, &list(5000, 50)))["deleted"].as_i64(), Some(50));
        assert_eq!(json_of(delete(&one, &list(5050, 49)))["deleted"].as_i64(), Some(49), "with the one before, its hundred");
        assert_eq!(delete(&one, &list(5099, 1)).0, 429);
        assert_eq!(json_of(delete(&all, &list(5099, 1)))["deleted"].as_i64(), Some(1), "the other browser is not held up by it");

        // ---- B. which watches notify this browser
        let notify = |token: &str, watch: &str, on: bool, extra: &str| send("POST", "/api/notify", token, extra, &json!({ "watch": watch, "on": on }).to_string());
        assert_eq!(front["notifications"], false);
        assert!(front["watches"][0]["notify"].is_null(), "no notifications in this browser, no choice");
        assert_eq!((front["watches"][0]["alerts"].as_bool(), front["watches"][1]["alerts"].as_bool()), (Some(true), Some(false)), "whether the watch notifies at all is the watch's own setting");
        assert_eq!(notify(&all, "w1", false, MINE).0, 409);
        let subscribe = |token: &str, name: &str| {
            use base64::Engine as _;
            use web_push_native::jwt_simple::algorithms::{ECDSAP256PublicKeyLike as _, ES256KeyPair};
            let key = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(ES256KeyPair::generate().public_key().public_key().to_bytes_uncompressed());
            send("POST", "/api/subscribe", token, MINE, &json!({ "endpoint": format!("https://fcm.googleapis.com/fcm/send/{name}"), "keys": { "p256dh": key, "auth": "BwcHBwcHBwcHBwcHBwcHBw" }, "off": ["w1", "w2"] }).to_string()).0
        };
        assert_eq!((subscribe(&all, "all"), subscribe(&one, "one")), (200, 200));
        // a browser turns off its own notifications and nobody else's, whatever address it names
        let subscribed = || std::fs::read_to_string(dir.join("push-browsers.json")).unwrap();
        let unsubscribe = |token: &str, name: &str| send("POST", "/api/unsubscribe", token, MINE, &json!({ "endpoint": format!("https://fcm.googleapis.com/fcm/send/{name}") }).to_string());
        assert_eq!(unsubscribe(&one, "all"), unsubscribe(&one, "nobody-has-this"), "and it is not told whether there was one");
        assert!(subscribed().contains("/send/all") && subscribed().contains("/send/one"));
        assert_eq!(unsubscribe(&one, "one").0, 200);
        assert!(subscribed().contains("/send/all") && !subscribed().contains("/send/one"));
        assert_eq!(subscribe(&one, "one"), 200);
        let choice = |token: &str| json_of(get("/api/state", token))["watches"].as_array().unwrap().iter().map(|w| (w["id"].as_str().unwrap().to_string(), w["notify"].as_bool())).collect::<Vec<_>>();
        assert_eq!(choice(&all), [("w1".to_string(), Some(true)), ("w2".to_string(), Some(true))], "all on to begin with, whatever the page sent along");
        assert_eq!(notify(&all, "w1", false, "").0, 403, "only the page's own script");
        assert_eq!((notify(&all, "w1", false, MINE).0, notify(&one, "w1", true, MINE).0), (200, 200));
        assert_eq!(choice(&all), [("w1".to_string(), Some(false)), ("w2".to_string(), Some(true))]);
        assert_eq!(choice(&one), [("w1".to_string(), Some(true))], "each browser has its own");
        assert_eq!(json_of(get("/api/watch/w1", &all))["watch"]["notify"], false);
        // a watch it may not see, and one nobody has: the same answer, and nothing is kept
        assert_eq!(notify(&one, "w2", false, MINE), nothing);
        assert_eq!(notify(&one, "nobody", false, MINE), nothing);
        assert_eq!(notify(&all, "nobody", false, MINE), nothing);
        assert_eq!(send("POST", "/api/notify", &all, MINE, r#"{"watch":"w1"}"#).0, 400);
        // who would be told about a change of each watch
        // (asked of the very function the engine sends a change's notification with)
        let told = |watch: &str| {
            let mut to: Vec<String> = shared.tell_devices(watch, None).1.iter().map(|address| address.rsplit('/').next().unwrap().to_string()).collect();
            to.sort();
            to
        };
        assert_eq!((told("w1"), told("w2"), told("made-later")), (vec!["one".to_string()], vec!["all".to_string()], vec!["all".to_string()]));

        // ---- C. changed in Settings: the same browser now sees w2 too, and then nothing
        let id = shared.pairing.devices(now).iter().find(|d| d.watches.is_some()).unwrap().id.clone();
        assert!(shared.pairing.set_access(&id, None, now));
        assert_eq!(get("/pic/w2/thumb.png", &one), (200, "thumb-w2".into()));
        assert_eq!(listed(&json_of(get("/api/state", &one))).len(), 2);
        assert!(shared.pairing.set_access(&id, Some(vec![]), now));
        assert_eq!(listed(&json_of(get("/api/state", &one))), []);
        assert_eq!((get("/api/watch/w1", &one), get("/pic/w1/thumb.png", &one)), (nothing.clone(), nothing.clone()));
        drop(web);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_cookie_is_found_by_its_name() {
        assert_eq!(cookie("a=1; __Host-rw-device=abc; b=2", COOKIE), Some("abc"));
        assert_eq!(cookie("__Host-rw-device=abc", COOKIE), Some("abc"));
        for line in ["", "rw-device=abc", "x__Host-rw-device=abc", "__Host-rw-device", "a=__Host-rw-device=abc"] {
            assert_eq!(cookie(line, COOKIE), None, "{line}");
        }
    }

    #[test]
    fn a_picture_path_stays_inside_the_folder() {
        let folder = std::path::Path::new("pictures");
        assert_eq!(picture_path(folder, "w1", "123_after.png"), Some(folder.join("w1").join("123_after.png")));
        for (dir, file) in [("..", "a.png"), ("w1", "..png"), ("w1", "a.txt"), ("w1", "a/b.png"), ("", "a.png"), ("w1", "log.jsonl")] {
            assert_eq!(picture_path(folder, dir, file), None, "{dir}/{file}");
        }
    }
}
