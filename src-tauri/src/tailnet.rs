//! Tailscale, when this computer has it: the way the web page reaches the owner's other devices.
//!
//! The page itself listens on this computer only (see `web.rs`). `tailscale serve` puts it
//! on the tailnet with a real HTTPS certificate for the computer's ts.net name, which is
//! what browsers ask for before they allow notifications. It is never put on the open
//! internet: this file does not know the word "funnel".
//!
//! Everything goes through the `tailscale` command, the same on Windows and macOS.
//! Without Tailscale every call here says so and the app carries on as before.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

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
    /// Connected, but the tailnet has HTTPS certificates turned off.
    NoHttps,
    Ready(Tailnet),
}

impl State {
    /// A short word for the window, and what to tell the user.
    pub fn describe(&self) -> (&'static str, &'static str) {
        match self {
            State::Missing => ("missing", "Tailscale is not installed on this computer."),
            State::Stopped => ("stopped", "Tailscale is installed but not connected. Sign in to Tailscale first."),
            State::NoHttps => ("no-https", "HTTPS certificates are turned off for this tailnet. Turn them on in the Tailscale admin console under DNS."),
            State::Ready(_) => ("ready", ""),
        }
    }
}

fn cli() -> Option<PathBuf> {
    let name = if cfg!(windows) { "tailscale.exe" } else { "tailscale" };
    let on_path = std::env::var_os("PATH").into_iter().flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).map(|dir| dir.join(name));
    let usual: &[&str] = if cfg!(windows) {
        &[r"C:\Program Files\Tailscale\tailscale.exe", r"C:\Program Files (x86)\Tailscale\tailscale.exe"]
    } else if cfg!(target_os = "macos") {
        // The app from the App Store or the website carries the command inside itself.
        &["/Applications/Tailscale.app/Contents/MacOS/Tailscale", "/opt/homebrew/bin/tailscale", "/usr/local/bin/tailscale"]
    } else {
        &["/usr/bin/tailscale", "/usr/local/bin/tailscale"]
    };
    on_path.chain(usual.iter().map(PathBuf::from)).find(|p| p.is_file())
}

/// Runs `tailscale` with these arguments and gives back what it printed. It is stopped
/// after `limit`, because some of its commands wait for the user when a feature is off.
fn run(args: &[&str], limit: Duration) -> Result<String, String> {
    let exe = cli().ok_or("Tailscale is not installed on this computer.")?;
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flashing up
    }
    let mut child = cmd.spawn().map_err(|e| format!("Could not run Tailscale: {e}"))?;
    // Read what it prints while it runs: a long answer fills the pipe and it would wait forever.
    let read = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut text);
            }
            String::from_utf8_lossy(&text).into_owned()
        })
    };
    let out = read(child.stdout.take().map(|p| Box::new(p) as _));
    let err = read(child.stderr.take().map(|p| Box::new(p) as _));
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() > limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Tailscale did not answer in time.".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e.to_string()),
        }
    };
    let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    if status.success() {
        Ok(out)
    } else {
        Err(if err.trim().is_empty() { "Tailscale refused the command.".into() } else { err.trim().to_string() })
    }
}

/// Reads the answer of `tailscale status --json`.
pub fn parse_status(json: &str) -> State {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return State::Stopped };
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
        Err(_) => State::Stopped,
    }
}

/// Where `tailscale serve` sends our HTTPS port now, read from `tailscale serve status --json`.
pub fn parse_served(json: &str, host: &str) -> Option<String> {
    let v = serde_json::from_str::<serde_json::Value>(json).ok()?;
    v["Web"][format!("{host}:{HTTPS_PORT}")]["Handlers"]["/"]["Proxy"].as_str().map(str::to_string)
}

fn target(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// Puts the page that listens on `port` of this computer on the tailnet, and gives back
/// its address. Leaves the port alone when something else is already served on it.
pub fn serve(net: &Tailnet, port: u16) -> Result<String, String> {
    let now = run(&["serve", "status", "--json"], Duration::from_secs(8)).ok().and_then(|j| parse_served(&j, &net.host));
    if now.as_ref().is_some_and(|t| t != &target(port)) {
        return Err(format!("Tailscale already serves something else on port {HTTPS_PORT} of this computer. Region Watch left it alone."));
    }
    if now.is_none() {
        run(&["serve", "--bg", &format!("--https={HTTPS_PORT}"), &target(port)], Duration::from_secs(20))?;
    }
    Ok(format!("https://{}:{HTTPS_PORT}/", net.host))
}

/// Takes the page off the tailnet again, if it is ours that is served there.
pub fn unserve(net: &Tailnet, port: u16) {
    let now = run(&["serve", "status", "--json"], Duration::from_secs(8)).ok().and_then(|j| parse_served(&j, &net.host));
    if now == Some(target(port)) {
        let _ = run(&["serve", &format!("--https={HTTPS_PORT}"), "off"], Duration::from_secs(20));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUNNING: &str = r#"{"BackendState":"Running","Self":{"DNSName":"pc.example.ts.net.","UserID":42},"User":{"42":{"LoginName":"someone@example.com"}},"CertDomains":["pc.example.ts.net"]}"#;

    #[test]
    fn status_gives_the_name_and_who_is_signed_in() {
        assert_eq!(parse_status(RUNNING), State::Ready(Tailnet { host: "pc.example.ts.net".into(), login: Some("someone@example.com".into()) }));
    }

    #[test]
    fn status_tells_stopped_and_no_https_apart() {
        assert_eq!(parse_status(r#"{"BackendState":"NeedsLogin"}"#), State::Stopped);
        assert_eq!(parse_status("not json"), State::Stopped);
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
            let served = run(&["serve", "status", "--json"], Duration::from_secs(8)).ok().and_then(|j| parse_served(&j, &net.host));
            println!("  port {HTTPS_PORT} served already: {}", served.is_some());
        }
    }

    #[test]
    fn served_reads_only_our_port() {
        let json = r#"{"Web":{"pc.example.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:8765"}}},"pc.example.ts.net:8443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:8766"}}}}}"#;
        assert_eq!(parse_served(json, "pc.example.ts.net"), Some("http://127.0.0.1:8766".into()));
        assert_eq!(parse_served(r#"{"Web":{"pc.example.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:8765"}}}}}"#, "pc.example.ts.net"), None);
        assert_eq!(parse_served("{}", "pc.example.ts.net"), None);
    }
}
