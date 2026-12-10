//! Tailscale, when this computer has it: the way the web page reaches the owner's other devices.
//!
//! The page itself listens on this computer only (see `web.rs`). `tailscale serve` puts it
//! on the tailnet with a real HTTPS certificate for the computer's ts.net name, which is
//! what browsers ask for before they allow notifications. It is never put on the open
//! internet: this file does not know the word "funnel".
//!
//! The page is served for as long as this app runs and no longer: `tailscale serve` is
//! started without `--bg` and kept as a program of this app's own (`proc::Tied`), and
//! Tailscale drops what such a command serves the moment the command ends. So nothing
//! is left on the tailnet pointing at a port of this computer that the app no longer
//! holds, however the app ended. Versions up to 0.6.1 used `--bg`, which Tailscale keeps
//! for good; an entry of that kind that is ours is taken off when it is found.
//!
//! Everything goes through the `tailscale` command, the same on Windows and macOS.
//! Without Tailscale every call here says so and the app carries on as before.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// The HTTPS port of this computer's ts.net name that the page is served on. Not 443:
/// that one may already carry other pages, and a mapping there would replace them.
pub const HTTPS_PORT: u16 = 8443;

#[derive(Debug, Clone, PartialEq)]
pub struct Tailnet {
    /// This computer's name on the tailnet, like "pc.example.ts.net".
    pub host: String,
    /// Who is signed in to Tailscale here. Only this person's devices may open the page.
    pub login: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    /// Tailscale is not installed (or its command cannot be found).
    Missing,
    /// Installed, but not signed in or switched off.
    Stopped,
    /// Installed, but its command could not be asked. Holds what went wrong.
    Failed(String),
    /// Connected, but the tailnet has HTTPS certificates turned off.
    NoHttps,
    Ready(Tailnet),
}

impl State {
    /// A short word for the window, and what to tell the user.
    pub fn describe(&self) -> (&'static str, String) {
        match self {
            State::Missing => ("missing", "The Tailscale command was not found on this computer. Is Tailscale installed?".into()),
            State::Stopped => ("stopped", "Tailscale is installed but not connected. Sign in to Tailscale first.".into()),
            State::Failed(why) => ("failed", format!("Tailscale is installed, but its command did not answer: {why}")),
            State::NoHttps => ("no-https", "Tailscale is connected, but HTTPS certificates are turned off for this tailnet. Turn them on in the Tailscale admin console under DNS.".into()),
            State::Ready(_) => ("ready", String::new()),
        }
    }
}

/// Where the `tailscale` command usually is. An app started from the Dock, Finder or the
/// Start menu gets a short PATH that often lacks it, so PATH alone is not enough.
fn usual() -> &'static [&'static str] {
    if cfg!(windows) {
        &[r"C:\Program Files\Tailscale\tailscale.exe", r"C:\Program Files (x86)\Tailscale\tailscale.exe"]
    } else if cfg!(target_os = "macos") {
        // Homebrew and the website's installer first; the app carries the command inside itself too.
        &["/usr/local/bin/tailscale", "/opt/homebrew/bin/tailscale", "/Applications/Tailscale.app/Contents/MacOS/Tailscale"]
    } else {
        &["/usr/bin/tailscale", "/usr/local/bin/tailscale"]
    }
}

/// The first place that has the command: the folders of PATH, then the usual places.
fn find(path: Option<&std::ffi::OsStr>, usual: &[&str], is_file: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let name = if cfg!(windows) { "tailscale.exe" } else { "tailscale" };
    let on_path = path.into_iter().flat_map(|p| std::env::split_paths(p).collect::<Vec<_>>()).map(|dir| dir.join(name));
    on_path.chain(usual.iter().map(PathBuf::from)).find(|p| is_file(p))
}

fn cli() -> Option<PathBuf> {
    find(std::env::var_os("PATH").as_deref(), usual(), Path::is_file)
}

/// The `tailscale` command with these arguments, not started yet.
fn command(args: &[&str]) -> Result<Command, String> {
    let exe = cli().ok_or("Tailscale is not installed on this computer.")?;
    let mut cmd = Command::new(exe);
    cmd.args(args);
    // The Tailscale app from the website is its own command line, but only when it believes a
    // shell started it: without SHLVL it tries to open its window instead, prints "The Tailscale
    // GUI failed to start" and still ends with success. An app started from Finder has no SHLVL.
    #[cfg(target_os = "macos")]
    cmd.env("SHLVL", "1");
    Ok(cmd)
}

/// Runs `tailscale` with these arguments and gives back what it printed. It is stopped
/// after `limit`, because some of its commands wait for the user when a feature is off.
fn run(args: &[&str], limit: Duration) -> Result<String, String> {
    let cmd = command(args)?;
    // its answers are read as a whole, and the status of a big tailnet is long
    let ended = crate::proc::run(cmd, limit, 16 << 20).map_err(|e| format!("Could not run Tailscale: {e}"))?;
    let Some(status) = ended.status else { return Err("Tailscale did not answer in time.".into()) };
    let (out, err) = (String::from_utf8_lossy(&ended.out).into_owned(), String::from_utf8_lossy(&ended.err).into_owned());
    if status.success() {
        Ok(out)
    } else {
        Err(refusal(&err))
    }
}

/// What to tell the user when Tailscale said no. On Linux only the administrator may change
/// what Tailscale serves until the user is made its operator; Tailscale's own words for that
/// are long, so say what to do.
fn refusal(err: &str) -> String {
    if err.contains("Access denied") {
        return "Tailscale only lets the administrator change what it serves. Run this once in a terminal, then try again: sudo tailscale set --operator=$USER".into();
    }
    if err.trim().is_empty() { "Tailscale refused the command.".into() } else { err.trim().to_string() }
}

/// Reads the answer of `tailscale status --json`.
pub fn parse_status(json: &str) -> State {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        // not an answer at all: say what came back instead of calling it "not connected"
        let said: String = json.trim().lines().next().unwrap_or("it printed nothing").chars().take(200).collect();
        return State::Failed(said);
    };
    if v["BackendState"].as_str() != Some("Running") {
        return State::Stopped;
    }
    let host = v["Self"]["DNSName"].as_str().unwrap_or("").trim_end_matches('.').to_string();
    if host.is_empty() || v["CertDomains"].as_array().is_none_or(|a| a.is_empty()) {
        return State::NoHttps;
    }
    let user = v["Self"]["UserID"].as_i64().map(|id| id.to_string());
    let login = user.and_then(|id| v["User"][id]["LoginName"].as_str().map(str::to_string)).filter(|l| !l.is_empty());
    State::Ready(Tailnet { host, login })
}

pub fn status() -> State {
    if cli().is_none() {
        return State::Missing;
    }
    match run(&["status", "--json"], Duration::from_secs(8)) {
        Ok(json) => parse_status(&json),
        Err(why) => State::Failed(why.lines().next().unwrap_or_default().chars().take(200).collect()),
    }
}

/// What is on our HTTPS port now, read from `tailscale serve status --json`.
#[derive(Debug, PartialEq)]
pub enum Served {
    /// Nothing at all.
    Free,
    /// One thing only: everything on the port goes to this address. Ours looks like this.
    Proxy(String),
    /// Anything else: a text or a folder, another path beside or in place of "/", a plain
    /// TCP forward, something served for as long as a command runs (this app's own
    /// command is known by the app holding it, not by what is read here). Never ours to touch.
    Other,
}

pub fn parse_served(json: &str, host: &str) -> Served {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return Served::Other };
    let port = HTTPS_PORT.to_string();
    let ends = format!(":{port}");
    // what a `tailscale serve` without --bg holds while it runs is kept apart, one per session
    let parts = std::iter::once(&v).chain(v["Foreground"].as_object().into_iter().flat_map(|sessions| sessions.values()));
    let (mut tcp, mut web, mut background) = (Vec::new(), Vec::new(), 0);
    for (n, part) in parts.enumerate() {
        tcp.extend(part["TCP"].as_object().and_then(|t| t.get(&port)));
        web.extend(part["Web"].as_object().into_iter().flatten().filter(|(name, _)| name.ends_with(&ends)));
        if n == 0 {
            background = tcp.len() + web.len();
        }
    }
    if tcp.is_empty() && web.is_empty() {
        return Served::Free;
    }
    // what a running command holds is that command's
    if tcp.len() + web.len() != background {
        return Served::Other;
    }
    // ours: the port given to the web server, this computer's name on it, and "/" sent on
    let forwards = tcp.iter().any(|t| t.get("TCPForward").is_some_and(|f| !f.is_null() && f.as_str() != Some("")));
    let [(name, site)] = web.as_slice() else { return Served::Other };
    let handlers = site["Handlers"].as_object();
    match handlers.and_then(|h| h.get("/")).and_then(|h| h["Proxy"].as_str()) {
        Some(to) if !forwards && tcp.len() <= 1 && **name == format!("{host}{ends}") && handlers.is_some_and(|h| h.len() == 1) && !to.is_empty() => Served::Proxy(to.to_string()),
        _ => Served::Other,
    }
}

/// Where Tailscale sends the requests: this computer only, under a path nobody else knows.
fn target(port: u16, secret: &str) -> String {
    format!("http://127.0.0.1:{port}/{secret}")
}

/// The mapping of versions before the path: also ours, and replaced by the new one.
fn old_target(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// What to do about the HTTPS port before the page is served on it, from what is there now.
#[derive(Debug, PartialEq)]
enum Plan {
    /// Free: serve.
    Serve,
    /// An entry an earlier version of this app left there for good: take it off, then serve.
    Replace,
    LeaveAlone,
}

fn plan(now: &Served, port: u16, secret: &str) -> Plan {
    match now {
        Served::Free => Plan::Serve,
        now if ours(now, port, secret) => Plan::Replace,
        _ => Plan::LeaveAlone,
    }
}

/// Whether a `tailscale serve` command that is running now serves exactly this on our
/// port: everything under this computer's name sent on to `to`, and nothing else there.
pub fn held_by_a_command(json: &str, host: &str, to: &str) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return false };
    let port = HTTPS_PORT.to_string();
    let name = format!("{host}:{port}");
    let on_port = |part: &serde_json::Value| part["TCP"].as_object().is_some_and(|t| t.contains_key(&port)) || part["Web"].as_object().is_some_and(|w| w.keys().any(|k| k.ends_with(&format!(":{port}"))));
    if on_port(&v) {
        return false; // something kept for good is on the port too
    }
    let holders: Vec<&serde_json::Value> = v["Foreground"].as_object().into_iter().flat_map(|s| s.values()).filter(|part| on_port(part)).collect();
    let [part] = holders.as_slice() else { return false };
    let sites = part["Web"].as_object();
    let handlers = sites.and_then(|w| w.get(&name)).and_then(|site| site["Handlers"].as_object());
    sites.is_some_and(|w| w.len() == 1) && handlers.is_some_and(|h| h.len() == 1 && h.get("/").and_then(|h| h["Proxy"].as_str()) == Some(to))
}

/// The page on the tailnet, for as long as this is kept: the `tailscale serve` command
/// that holds it. When it is dropped, or this app ends in any way, the page is off the
/// tailnet at once.
pub struct Serving(crate::proc::Tied);

impl Serving {
    /// When Tailscale stopped serving (it was restarted, signed out, or the command was
    /// ended from outside): what the command said last. None while it serves.
    pub fn ended(&mut self) -> Option<String> {
        self.0.ended()
    }
}

/// The page's address on the tailnet.
pub fn address(net: &Tailnet) -> String {
    format!("https://{}:{HTTPS_PORT}/", net.host)
}

/// Whether what is on the port is this app's own entry, which it may take off again.
fn ours(now: &Served, port: u16, secret: &str) -> bool {
    matches!(now, Served::Proxy(t) if *t == target(port, secret) || *t == old_target(port))
}

/// Puts the page that listens on `port` of this computer on the tailnet for as long as
/// what comes back is kept, and gives its address. Leaves the port alone when something
/// else is already served on it, and also when Tailscale would not say what is served:
/// serving blind could replace it.
pub fn serve(net: &Tailnet, port: u16, secret: &str) -> Result<(String, Serving), String> {
    let status = || run(&["serve", "status", "--json"], Duration::from_secs(8));
    let unread = |why: String| format!("Tailscale did not say what it serves now, so nothing was changed: {}", why.lines().next().unwrap_or_default());
    let mut served = status().map_err(unread)?;
    let to = target(port, secret);
    // A command of an earlier run of this app that outlived it (the caller holds none now):
    // it still sends requests to this port. It is ended; while it cannot be, the caller
    // keeps the port, so what it sends reaches this app and nobody else.
    if held_by_a_command(&served, &net.host, &to) {
        end_leftover(&to);
        let asked = std::time::Instant::now();
        while held_by_a_command(&served, &net.host, &to) {
            if asked.elapsed() > Duration::from_secs(6) {
                return Err(LEFTOVER.into());
            }
            std::thread::sleep(Duration::from_millis(300));
            served = status().map_err(unread)?;
        }
    }
    match plan(&parse_served(&served, &net.host), port, secret) {
        Plan::Serve => {}
        Plan::LeaveAlone => return Err(format!("Tailscale already serves something else on port {HTTPS_PORT} of this computer. Region Watch left it alone.")),
        Plan::Replace => {
            run(&["serve", &format!("--https={HTTPS_PORT}"), "off"], Duration::from_secs(20))?;
        }
    }
    let cmd = command(&["serve", &format!("--https={HTTPS_PORT}"), &to])?;
    let mut serving = Serving(crate::proc::Tied::spawn(cmd).map_err(|e| format!("Could not run Tailscale: {e}"))?);
    // it is up when Tailscale says so; a command that gives up says why
    let started = std::time::Instant::now();
    loop {
        if let Some(said) = serving.ended() {
            return Err(refusal(&said));
        }
        if status().is_ok_and(|now| held_by_a_command(&now, &net.host, &to)) {
            return Ok((address(net), serving));
        }
        if started.elapsed() > Duration::from_secs(20) {
            return Err("Tailscale did not put the page on the tailnet in time.".into()); // dropping `serving` ends the command
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

const LEFTOVER: &str = "A Tailscale command that an earlier run of Region Watch started is still serving the page, and could not be ended. Region Watch keeps the port on this computer meanwhile and tries again. Restarting Tailscale ends that command.";

/// The `tailscale serve` commands of this user that serve exactly `to` on our port, from
/// the list of running programs (`ps -axww -o pid=,uid=,command=`): the command itself,
/// and the script that started it where `tailscale` is one.
#[cfg_attr(not(unix), allow(dead_code))]
fn leftovers(ps: &str, uid: u32, to: &str) -> Vec<i32> {
    let ours = format!(" serve --https={HTTPS_PORT} {to}");
    ps.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let (pid, owner) = (parts.next()?.parse::<i32>().ok()?, parts.next()?.parse::<u32>().ok()?);
            let command = line.trim_end();
            (owner == uid && pid > 1 && command.ends_with(&ours) && command.to_lowercase().contains("tailscale")).then_some(pid)
        })
        .collect()
}

/// Ends such commands. Only this user's, and only ones whose address is this app's own
/// secret one, so nothing of anyone else's is touched. Windows needs none of it: there
/// the system itself ends the command with the app.
pub fn end_leftover_for(port: u16, secret: &str) {
    end_leftover(&target(port, secret));
}

fn end_leftover(to: &str) {
    #[cfg(unix)]
    {
        let mut ps = Command::new("ps");
        ps.args(["-axww", "-o", "pid=,uid=,command="]);
        let Ok(ended) = crate::proc::run(ps, Duration::from_secs(5), 4 << 20) else { return };
        // SAFETY: getuid cannot fail; the signal goes to processes of this user picked above.
        unsafe {
            for pid in leftovers(&String::from_utf8_lossy(&ended.out), libc::getuid(), to) {
                libc::kill(pid, libc::SIGKILL);
            }
        }
    }
    #[cfg(not(unix))]
    let _ = to;
}

/// Takes off the tailnet an entry that a version up to 0.6.1 left there for good (`--bg`),
/// if it is ours. What this version serves needs none of this: it ends with its command.
/// True when nothing of ours is left on the port: it was taken off, or what is there is not
/// ours. False when Tailscale did not say what is served, or did not take it off: then the
/// removal is still owed.
pub fn unserve(net: &Tailnet, port: u16, secret: &str) -> bool {
    let now = run(&["serve", "status", "--json"], Duration::from_secs(8)).ok().map(|j| parse_served(&j, &net.host));
    match owed(now.as_ref(), port, secret) {
        Owed::Wait => false,
        Owed::Forget => true,
        Owed::Remove => run(&["serve", &format!("--https={HTTPS_PORT}"), "off"], Duration::from_secs(20)).is_ok(),
    }
}

/// What to do about an entry that should be gone, given what Tailscale says is served now
/// (`None`: it did not answer).
#[derive(Debug, PartialEq)]
pub enum Owed {
    /// No answer: it stays owed, and is tried again later.
    Wait,
    /// It is still ours: take it off.
    Remove,
    /// The port is free, or somebody else's by now: nothing to do, and nothing owed any more.
    Forget,
}

pub fn owed(now: Option<&Served>, port: u16, secret: &str) -> Owed {
    match now {
        None => Owed::Wait,
        Some(now) if ours(now, port, secret) => Owed::Remove,
        Some(_) => Owed::Forget,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_port_is_only_mapped_when_it_is_free_or_ours() {
        let to = |t: &str| Served::Proxy(t.into());
        assert_eq!(plan(&Served::Free, 8766, "abc"), Plan::Serve);
        assert_eq!(plan(&to("http://127.0.0.1:8766/abc"), 8766, "abc"), Plan::Replace, "an entry kept for good by 0.6.1 is taken off first");
        assert_eq!(plan(&to("http://127.0.0.1:8766"), 8766, "abc"), Plan::Replace, "and so is the mapping of a still older version");
        assert_eq!(plan(&to("http://127.0.0.1:3000"), 8766, "abc"), Plan::LeaveAlone);
        assert_eq!(plan(&to("http://127.0.0.1:8766/other"), 8766, "abc"), Plan::LeaveAlone);
        assert_eq!(plan(&Served::Other, 8766, "abc"), Plan::LeaveAlone);
        assert!(ours(&to("http://127.0.0.1:8766/abc"), 8766, "abc") && ours(&to("http://127.0.0.1:8766"), 8766, "abc"));
        assert!(!ours(&to("http://127.0.0.1:3000"), 8766, "abc") && !ours(&Served::Other, 8766, "abc") && !ours(&Served::Free, 8766, "abc"));
    }

    #[test]
    fn an_entry_that_could_not_be_taken_off_stays_owed_until_tailscale_answers() {
        let to = |t: &str| Served::Proxy(t.into());
        assert_eq!(owed(None, 8766, "abc"), Owed::Wait, "Tailscale is stopped: later");
        assert_eq!(owed(Some(&to("http://127.0.0.1:8766/abc")), 8766, "abc"), Owed::Remove);
        assert_eq!(owed(Some(&to("http://127.0.0.1:8766")), 8766, "abc"), Owed::Remove, "an older version's entry is ours too");
        // meanwhile the port went to something else, or was cleared by hand: not touched
        assert_eq!(owed(Some(&Served::Free), 8766, "abc"), Owed::Forget);
        assert_eq!(owed(Some(&to("http://127.0.0.1:3000")), 8766, "abc"), Owed::Forget);
        assert_eq!(owed(Some(&to("http://127.0.0.1:8766/another")), 8766, "abc"), Owed::Forget);
        assert_eq!(owed(Some(&Served::Other), 8766, "abc"), Owed::Forget);
    }

    /// Whatever is on the port that is not one address for everything is somebody's, and is
    /// left alone when the page is switched on and when it is switched off.
    #[test]
    fn anything_else_on_the_port_counts_as_taken() {
        let host = "pc.example.ts.net";
        let read = |json: &str| parse_served(json, host);
        assert_eq!(read("{}"), Served::Free);
        assert_eq!(read(r#"{"TCP":{"443":{"HTTPS":true}},"Web":{"pc.example.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:3000"}}}}}"#), Served::Free, "another port is not ours to mind");
        let mine = r#"{"TCP":{"8443":{"HTTPS":true}},"Web":{"pc.example.ts.net:8443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:8766/abc"}}}}}"#;
        assert_eq!(read(mine), Served::Proxy("http://127.0.0.1:8766/abc".into()));
        for (what, json) in [
            ("a text", r#"{"TCP":{"8443":{"HTTPS":true}},"Web":{"pc.example.ts.net:8443":{"Handlers":{"/":{"Text":"hello"}}}}}"#),
            ("a folder", r#"{"TCP":{"8443":{"HTTPS":true}},"Web":{"pc.example.ts.net:8443":{"Handlers":{"/":{"Path":"/srv/www"}}}}}"#),
            ("another path only", r#"{"TCP":{"8443":{"HTTPS":true}},"Web":{"pc.example.ts.net:8443":{"Handlers":{"/app":{"Proxy":"http://127.0.0.1:3000"}}}}}"#),
            ("a second path beside ours", r#"{"TCP":{"8443":{"HTTPS":true}},"Web":{"pc.example.ts.net:8443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:8766/abc"},"/docs":{"Path":"/srv/docs"}}}}}"#),
            ("a plain forward", r#"{"TCP":{"8443":{"TCPForward":"127.0.0.1:5432"}}}"#),
            ("a forward that ends TLS", r#"{"TCP":{"8443":{"TCPForward":"127.0.0.1:5432","TerminateTLS":"pc.example.ts.net"}}}"#),
            ("the port with nothing on it yet", r#"{"TCP":{"8443":{"HTTPS":true}}}"#),
            ("another name on the port", r#"{"TCP":{"8443":{"HTTPS":true}},"Web":{"other.example.ts.net:8443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:8766/abc"}}}}}"#),
            ("served while a command runs", r#"{"Foreground":{"s1":{"TCP":{"8443":{"HTTPS":true}},"Web":{"pc.example.ts.net:8443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:8766/abc"}}}}}}}"#),
            ("ours and a running command's", r#"{"TCP":{"8443":{"HTTPS":true}},"Web":{"pc.example.ts.net:8443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:8766/abc"}}}},"Foreground":{"s1":{"TCP":{"8443":{"HTTPS":true}},"Web":{"pc.example.ts.net:8443":{"Handlers":{"/x":{"Text":"x"}}}}}}}"#),
            ("an answer that cannot be read", "not json"),
        ] {
            let now = read(json);
            assert_eq!(now, Served::Other, "{what}");
            assert_eq!(plan(&now, 8766, "abc"), Plan::LeaveAlone, "{what}: not mapped over");
            assert!(!ours(&now, 8766, "abc"), "{what}: not taken off");
        }
    }

    /// The page is up when a running command serves exactly it on our port, as Tailscale
    /// tells it (the answer of 1.106 on Linux, with another page kept for good on 443).
    #[test]
    fn the_page_is_up_when_a_running_command_holds_exactly_it() {
        let host = "pc.example.ts.net";
        let to = "http://127.0.0.1:8766/abc";
        let other = r#""TCP":{"443":{"HTTPS":true}},"Web":{"pc.example.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:9001"}}}}"#;
        let ours = |to: &str| format!(r#""s1":{{"TCP":{{"8443":{{"HTTPS":true}}}},"Web":{{"pc.example.ts.net:8443":{{"Handlers":{{"/":{{"Proxy":"{to}"}}}}}}}}}}"#);
        let up = format!(r#"{{{other},"Foreground":{{{}}}}}"#, ours(to));
        assert!(held_by_a_command(&up, host, to));
        assert_eq!(parse_served(&up, host), Served::Other, "and to anyone who only reads the port it is a command's: never taken off as a left-over");
        assert!(held_by_a_command(&format!(r#"{{"Foreground":{{{}}}}}"#, ours(to)), host, to));
        for (what, json) in [
            ("nothing served", "{}".to_string()),
            ("only the page on 443", format!("{{{other}}}")),
            ("another address", format!(r#"{{"Foreground":{{{}}}}}"#, ours("http://127.0.0.1:8766/other"))),
            ("a command on another port", format!(r#"{{"Foreground":{{{}}}}}"#, ours(to).replace("8443", "10000"))),
            ("another name", format!(r#"{{"Foreground":{{{}}}}}"#, ours(to).replace("pc.example", "other.example"))),
            ("a second path beside it", format!(r#"{{"Foreground":{{{}}}}}"#, ours(to).replace(r#""/":"#, r#""/docs":{"Path":"/srv"},"/":"#))),
            ("two commands on the port", format!(r#"{{"Foreground":{{{},{}}}}}"#, ours(to), ours(to).replace("\"s1\"", "\"s2\""))),
            ("an entry kept for good on the port as well", format!(r#"{{"TCP":{{"8443":{{"HTTPS":true}}}},"Web":{{"pc.example.ts.net:8443":{{"Handlers":{{"/":{{"Proxy":"{to}"}}}}}}}},"Foreground":{{{}}}}}"#, ours(to))),
            ("kept for good only, as 0.6.1 left it", format!(r#"{{"TCP":{{"8443":{{"HTTPS":true}}}},"Web":{{"pc.example.ts.net:8443":{{"Handlers":{{"/":{{"Proxy":"{to}"}}}}}}}}}}"#)),
            ("no answer", "not json".to_string()),
        ] {
            assert!(!held_by_a_command(&json, host, to), "{what}");
        }
    }

    #[test]
    fn only_this_users_own_serve_commands_for_this_address_are_ended() {
        let to = "http://127.0.0.1:8766/abc";
        let ps = "  812   501 /bin/sh /usr/local/bin/tailscale serve --https=8443 http://127.0.0.1:8766/abc
  815   501 /Applications/Tailscale.app/Contents/MacOS/Tailscale serve --https=8443 http://127.0.0.1:8766/abc
  900   501 /usr/bin/tailscale serve --https=8443 http://127.0.0.1:8766/other
  901   501 /usr/bin/tailscale serve --https=443 http://127.0.0.1:8766/abc
  902   502 /usr/bin/tailscale serve --https=8443 http://127.0.0.1:8766/abc
  903   501 /usr/bin/tailscale serve --bg --https=8443 http://127.0.0.1:8766/abc extra
  904   501 /bin/echo serve --https=8443 http://127.0.0.1:8766/abc
    1   501 /usr/bin/tailscale serve --https=8443 http://127.0.0.1:8766/abc
  905   501 /usr/bin/tailscaled --state=mem:
not a line
";
        assert_eq!(leftovers(ps, 501, to), vec![812, 815]);
        assert_eq!(leftovers(ps, 502, to), vec![902], "each user only their own");
        assert!(leftovers(ps, 503, to).is_empty());
    }

    const RUNNING: &str = r#"{"BackendState":"Running","Self":{"DNSName":"pc.example.ts.net.","UserID":42},"User":{"42":{"LoginName":"someone@example.com"}},"CertDomains":["pc.example.ts.net"]}"#;

    #[test]
    fn the_command_is_found_outside_path_too() {
        let usual = ["/usual/one/tailscale", "/usual/two/tailscale"];
        let name = if cfg!(windows) { "tailscale.exe" } else { "tailscale" };
        let dirs = std::env::join_paths(["/first", "/second"]).unwrap();
        let in_second = Path::new("/second").join(name);
        // PATH wins when it has the command
        assert_eq!(find(Some(&dirs), &usual, |p| p == in_second || p == Path::new(usual[1])), Some(in_second.clone()));
        // a short PATH, as an app started from Finder gets: the usual places are tried, in order
        assert_eq!(find(Some(&dirs), &usual, |p| p == Path::new(usual[1])), Some(PathBuf::from(usual[1])));
        assert_eq!(find(None, &usual, |p| p.starts_with("/usual")), Some(PathBuf::from(usual[0])));
        assert_eq!(find(Some(&dirs), &usual, |_| false), None);
    }

    #[test]
    fn an_answer_that_is_no_status_is_not_called_disconnected() {
        let gui = "The Tailscale GUI failed to start: The operation could not be completed. (Tailscale.CLIError error 3.)\n";
        assert!(matches!(parse_status(gui), State::Failed(said) if said.starts_with("The Tailscale GUI failed to start")));
        assert_eq!(parse_status(""), State::Failed("it printed nothing".into()));
    }

    #[test]
    fn a_refusal_for_lack_of_rights_says_what_to_do() {
        let said = refusal("Access denied: serve config denied

Use 'sudo tailscale serve --bg 8765' or 'tailscale up --operator=$USER' to not require root.");
        assert!(said.contains("sudo tailscale set --operator=$USER"), "{said}");
        assert_eq!(refusal("  "), "Tailscale refused the command.");
        assert_eq!(refusal("no such port
"), "no such port");
    }

    #[test]
    fn each_reason_reads_differently() {
        let all = [State::Missing, State::Stopped, State::Failed("no answer".into()), State::NoHttps];
        let texts: std::collections::HashSet<String> = all.iter().map(|s| s.describe().1).collect();
        assert_eq!(texts.len(), all.len());
        assert!(State::Failed("no answer".into()).describe().1.contains("no answer"));
    }

    #[test]
    fn status_gives_the_name_and_who_is_signed_in() {
        assert_eq!(parse_status(RUNNING), State::Ready(Tailnet { host: "pc.example.ts.net".into(), login: Some("someone@example.com".into()) }));
    }

    #[test]
    fn status_tells_stopped_and_no_https_apart() {
        assert_eq!(parse_status(r#"{"BackendState":"NeedsLogin"}"#), State::Stopped);
        assert_eq!(parse_status("not json"), State::Failed("not json".into()));
        assert_eq!(parse_status(&RUNNING.replace(r#"["pc.example.ts.net"]"#, "null")), State::NoHttps);
    }

    /// Asks the real Tailscale on this computer, changing nothing: `cargo test -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn the_real_tailscale_is_asked() {
        let state = status();
        println!("tailscale: {} {}", state.describe().0, state.describe().1);
        if let State::Ready(net) = state {
            println!("  name ends in .ts.net: {}, signed-in person known: {}", net.host.ends_with(".ts.net"), net.login.is_some());
            let served = run(&["serve", "status", "--json"], Duration::from_secs(8)).map(|j| parse_served(&j, &net.host));
            println!("  port {HTTPS_PORT}: {}", match served { Ok(Served::Free) => "free", Ok(Served::Proxy(_)) => "sent on to one address", Ok(Served::Other) => "taken by something else", Err(_) => "not told" });
        }
    }

    #[test]
    fn served_reads_only_our_port() {
        let json = r#"{"Web":{"pc.example.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:8765"}}},"pc.example.ts.net:8443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:8766"}}}}}"#;
        assert_eq!(parse_served(json, "pc.example.ts.net"), Served::Proxy("http://127.0.0.1:8766".into()));
        assert_eq!(parse_served(r#"{"Web":{"pc.example.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:8765"}}}}}"#, "pc.example.ts.net"), Served::Free);
        assert_eq!(parse_served("{}", "pc.example.ts.net"), Served::Free);
    }
}
