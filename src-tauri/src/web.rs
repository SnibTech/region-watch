//! The web page for the owner's other devices: the watches, the latest changes with their
//! pictures, and the switch for notifications in that browser.
//!
//! It listens on this computer only (127.0.0.1). Tailscale puts it on the tailnet over
//! HTTPS (see `tailnet.rs`) and says with each request who is asking; only the person
//! signed in to Tailscale on this computer gets an answer. The page can look, and can
//! turn its own notifications on and off. It cannot change or delete anything else.

use std::io::Read as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::json;
use tiny_http::{Header, Method, Request, Response, Server};

use crate::store::{self, Event};
use crate::{push, Shared};

/// The port on this computer. Fixed, so the Tailscale mapping still fits after a restart.
pub const PORT: u16 = 8766;

const INDEX: &str = include_str!("../remote/index.html");
const SCRIPT: &str = include_str!("../remote/remote.js");
const STYLE: &str = include_str!("../remote/remote.css");
const WORKER: &str = include_str!("../remote/sw.js");
const MANIFEST: &str = include_str!("../remote/manifest.webmanifest");
const ICON: &[u8] = include_bytes!("../icons/128x128@2x.png");

pub struct Web {
    server: Arc<Server>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Web {
    /// Starts answering on this computer. `owner` is who may look from the tailnet.
    pub fn start(shared: Arc<Shared>, owner: Option<String>) -> Result<Web, String> {
        Web::start_on(shared, owner, PORT)
    }

    fn start_on(shared: Arc<Shared>, owner: Option<String>, port: u16) -> Result<Web, String> {
        let server = Server::http(("127.0.0.1", port)).map_err(|e| format!("Could not open port {PORT} on this computer for the web page: {e}"))?;
        let server = Arc::new(server);
        let stop = Arc::new(AtomicBool::new(false));
        let (srv, flag) = (server.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                match srv.recv() {
                    Ok(request) if !flag.load(Ordering::Relaxed) => answer(request, &shared, owner.as_deref()),
                    _ => {}
                }
            }
        });
        Ok(Web { server, stop, thread: Some(thread) })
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

/// Who gets an answer. Through Tailscale a request carries the asker's login, which
/// Tailscale sets itself and a device cannot forge: it must be the owner's. A request
/// without one is only answered when it came straight to this computer's own address,
/// so a page on some other site cannot have this computer's browser read it.
pub fn may_look(host: Option<&str>, login: Option<&str>, owner: Option<&str>) -> bool {
    match login {
        Some(login) => owner.is_some_and(|o| o.eq_ignore_ascii_case(login)),
        None => {
            let name = host.unwrap_or("").rsplit_once(':').map_or(host.unwrap_or(""), |(name, _)| name);
            name == "127.0.0.1" || name == "localhost"
        }
    }
}

/// A picture's place in the folder for "<watch id>/<file>.png", or none if it is anything else.
pub fn picture_path(folder: &std::path::Path, dir: &str, file: &str) -> Option<PathBuf> {
    let plain = |s: &str| !s.is_empty() && !s.contains("..") && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.');
    (plain(dir) && plain(file) && file.ends_with(".png")).then(|| folder.join(dir).join(file))
}

fn header<'a>(request: &'a Request, name: &'static str) -> Option<&'a str> {
    request.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str())
}

fn reply(request: Request, code: u16, kind: &str, body: Vec<u8>, cache: &str) {
    let head = |name: &str, value: &str| Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("plain header");
    let response = Response::from_data(body)
        .with_status_code(code)
        .with_header(head("Content-Type", kind))
        .with_header(head("Cache-Control", cache))
        .with_header(head("X-Content-Type-Options", "nosniff"))
        .with_header(head("Referrer-Policy", "no-referrer"));
    let _ = request.respond(response);
}

fn text(request: Request, code: u16, body: &str) {
    reply(request, code, "text/plain; charset=utf-8", body.as_bytes().to_vec(), "no-store");
}

/// What the page shows: every watch with how it is doing, and the newest changes of all.
fn state(shared: &Shared) -> serde_json::Value {
    let cfg = shared.config.lock().unwrap().clone();
    let status = shared.status.lock().unwrap().clone();
    let folder = PathBuf::from(&cfg.settings.folder);
    let mut recent: Vec<Event> = cfg.watches.iter().flat_map(|w| store::read_events(&folder.join(&w.id), 20)).collect();
    recent.sort_by_key(|e| -e.time);
    recent.truncate(40);
    let paused = shared.paused_all.load(Ordering::Relaxed);
    let watches: Vec<_> = cfg
        .watches
        .iter()
        .map(|w| {
            let s = status.get(&w.id).cloned().unwrap_or_default();
            let how = if !w.enabled || paused {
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
            json!({ "id": w.id, "name": w.name, "window": w.window.as_ref().map(|t| &t.app), "status": how, "note": s.error, "lastChange": s.last_change, "does": does })
        })
        .collect();
    json!({ "watches": watches, "recent": recent, "now": store::now_ms() })
}

fn answer(mut request: Request, shared: &Shared, owner: Option<&str>) {
    if !may_look(header(&request, "Host"), header(&request, "Tailscale-User-Login"), owner) {
        return text(request, 403, "Only the owner of this computer can open Region Watch.");
    }
    let url = request.url().to_string();
    let path = url.split(['?', '#']).next().unwrap_or("");
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let page = "no-cache";
    match (request.method(), parts.as_slice()) {
        (Method::Get, []) => reply(request, 200, "text/html; charset=utf-8", INDEX.into(), page),
        (Method::Get, ["remote.js"]) => reply(request, 200, "text/javascript; charset=utf-8", SCRIPT.into(), page),
        (Method::Get, ["remote.css"]) => reply(request, 200, "text/css; charset=utf-8", STYLE.into(), page),
        (Method::Get, ["sw.js"]) => reply(request, 200, "text/javascript; charset=utf-8", WORKER.into(), page),
        (Method::Get, ["manifest.webmanifest"]) => reply(request, 200, "application/manifest+json", MANIFEST.into(), page),
        (Method::Get, ["icon.png"]) => reply(request, 200, "image/png", ICON.to_vec(), "max-age=86400"),
        (Method::Get, ["api", "state"]) => reply(request, 200, "application/json", state(shared).to_string().into_bytes(), "no-store"),
        (Method::Get, ["api", "push-key"]) => match shared.push.public_key() {
            Ok(key) => text(request, 200, &key),
            Err(e) => text(request, 500, &e),
        },
        (Method::Get, ["pic", dir, file]) => {
            let bytes = picture_path(&shared.folder(), dir, file).and_then(|p| std::fs::read(p).ok());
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
                ("subscribe", Some(sub)) => serde_json::from_value::<push::Subscription>(sub).is_ok_and(|s| shared.push.add(s)),
                ("unsubscribe", Some(sub)) => sub["endpoint"].as_str().map(|e| shared.push.remove(e)).is_some(),
                _ => false,
            };
            if done { text(request, 200, "ok") } else { text(request, 400, "Bad request") }
        }
        _ => text(request, 404, "Not found"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_owner_looks_from_the_tailnet() {
        let owner = Some("someone@example.com");
        assert!(may_look(Some("pc.example.ts.net:8443"), Some("Someone@example.com"), owner));
        assert!(!may_look(Some("pc.example.ts.net:8443"), Some("other@example.com"), owner));
        assert!(!may_look(Some("pc.example.ts.net:8443"), None, owner), "a tagged device carries no login");
        assert!(!may_look(Some("pc.example.ts.net:8443"), Some("someone@example.com"), None), "the owner is not known");
    }

    #[test]
    fn without_a_login_only_this_computers_own_address_is_answered() {
        assert!(may_look(Some("127.0.0.1:8766"), None, None));
        assert!(may_look(Some("localhost:8766"), None, None));
        assert!(!may_look(Some("evil.example.com:8766"), None, None), "another site's name pointed at this computer");
        assert!(!may_look(None, None, None));
    }

    /// One request to the page, as raw text, and the answer's status and body.
    fn ask(port: u16, request: &str) -> (u16, String) {
        use std::io::Write as _;
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).unwrap();
        let answer = String::from_utf8_lossy(&answer).into_owned();
        let code = answer.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
        (code, answer.split_once("\r\n\r\n").map(|(_, body)| body.to_string()).unwrap_or_default())
    }

    #[test]
    fn the_page_answers_the_owner_and_nobody_else() {
        let dir = std::env::temp_dir().join(format!("region-watch-web-{}", store::now_ms()));
        let pictures = dir.join("pictures");
        std::fs::create_dir_all(pictures.join("w1")).unwrap();
        std::fs::write(pictures.join("w1").join("thumb.png"), b"png-bytes").unwrap();
        std::fs::write(dir.join("secret.txt"), b"not a picture").unwrap();
        let mut config = store::load_config(&dir.join("config.json"), &pictures.to_string_lossy());
        config.watches.push(store::Watch { id: "w1".into(), name: "Build status".into(), x: 0, y: 0, w: 30, h: 20, interval_ms: 2000, threshold: 1.5, ignore_faint: true, quiet_s: 30, notify: true, enabled: true, window: None, trigger: crate::trigger::Trigger { actions: vec![crate::trigger::Action::Web { url: "https://hooks.example.com/SECRET?k=1".into(), pictures: false }, crate::trigger::Action::Command { program: "C:/tools/hidden-program.exe".into(), args: vec!["hidden-argument".into()] }], ..Default::default() } });
        let shared = Arc::new(Shared {
            config_file: dir.join("config.json"),
            config: std::sync::Mutex::new(config),
            status: Default::default(),
            resets: Default::default(),
            paused_all: AtomicBool::new(false),
            push: push::Push::new(dir.clone()),
            web: Default::default(),
            remote: Default::default(),
            acting: Default::default(),
        });
        let web = Web::start_on(shared, Some("someone@example.com".into()), 0).unwrap();
        let port = web.server.server_addr().to_ip().unwrap().port();
        let get = |path: &str, extra: &str| ask(port, &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n{extra}\r\n"));

        let (code, body) = get("/", "");
        assert_eq!(code, 200);
        assert!(body.contains("<title>Region Watch</title>"));
        let (code, body) = get("/api/state", "");
        assert_eq!(code, 200);
        let state: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(state["watches"][0]["name"], "Build status");
        assert_eq!(state["watches"][0]["status"], "watching");
        assert!(!body.contains("pictures"), "the folder's place on disk is not told");
        assert_eq!(state["watches"][0]["does"], serde_json::json!(["Web address", "Command"]));
        for secret in ["SECRET", "hooks.example.com", "hidden-program", "hidden-argument"] {
            assert!(!body.contains(secret), "{secret} is not told to the page");
        }
        // and the page has no way to change a watch
        for path in ["/api/watch", "/api/save_watch", "/api/trigger", "/api/state"] {
            let post = ask(port, &format!("POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nX-Region-Watch: 1\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}")).0;
            assert!(post == 404 || post == 405, "{path} answered {post}");
        }
        assert_eq!(get("/pic/w1/thumb.png", ""), (200, "png-bytes".into()));
        assert_eq!(get("/pic/w1/../secret.txt", "").0, 404);
        assert_eq!(get("/pic/../secret.txt", "").0, 404);
        assert_eq!(get("/config.json", "").0, 404);
        let (code, key) = get("/api/push-key", "");
        assert_eq!((code, key.len()), (200, 87), "a P-256 point in base64");

        // through Tailscale: the owner, someone else on the tailnet, and a name from elsewhere
        let via = |host: &str, login: &str| ask(port, &format!("GET /api/state HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n{login}\r\n")).0;
        assert_eq!(via("pc.example.ts.net:8443", "Tailscale-User-Login: someone@example.com\r\n"), 200);
        assert_eq!(via("pc.example.ts.net:8443", "Tailscale-User-Login: other@example.com\r\n"), 403);
        assert_eq!(via("pc.example.ts.net:8443", ""), 403);
        assert_eq!(via("evil.example.com", ""), 403);

        // turning notifications on needs the page's own header and a real subscription
        let post = |extra: &str, body: &str| ask(port, &format!("POST /api/subscribe HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra}\r\n{body}", body.len())).0;
        assert_eq!(post("", "{}"), 403);
        assert_eq!(post("X-Region-Watch: 1\r\n", "{}"), 400);
        assert_eq!(post("X-Region-Watch: 1\r\n", r#"{"endpoint":"http://127.0.0.1/x","keys":{"p256dh":"a","auth":"b"}}"#), 400);

        drop(web);
        let closed = (0..40).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
        });
        assert!(closed, "switched off, the port is free again");
        std::fs::remove_dir_all(dir).unwrap();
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
