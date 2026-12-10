//! Triggers: when a recorded change counts, and what happens then.
//!
//! Conditions (`Trigger`) decide whether a change fires: it has to last, turn to or away from
//! a colour, fall inside the chosen hours, and respect the quiet time and an hourly cap.
//! Actions (`Action`) are what fires besides the desktop notification: a web address is
//! called, or a program is run.
//!
//! Safety rules kept here:
//! - A program is started directly with its arguments as a list. No shell reads them, and
//!   nothing from the screen or the network is ever put on the command line; the values of
//!   the change are handed over as environment variables.
//! - A web address may carry a secret in its path or query. Outside the edit screen of the
//!   desktop window only `masked` forms of it are shown or written to the log.
//! - Only the desktop window can create or change actions. The page for other devices
//!   (`web.rs`) never sees more than `Action::word`.

use crate::Held as _;
use std::collections::VecDeque;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use image::RgbaImage;
use serde::{Deserialize, Serialize};

/// With a web address or a program, a watch never fires more often than this.
pub const MIN_QUIET_S: u64 = 5;
/// And never more than this many times in an hour. A flickering region must not run away.
pub const HOURLY_CAP: usize = 30;
pub const MAX_ACTIONS: usize = 5;
pub const MAX_ARGS: usize = 20;
const WEB_TIMEOUT: Duration = Duration::from_secs(10);
/// A failed call is tried again after these waits, then given up.
const WEB_RETRIES: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(30)];
const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);
/// How much of a program's output is kept in the log.
const OUTPUT_KEPT: usize = 2000;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Trigger {
    /// The change has to stay for this long before it counts. 0 counts it at once.
    pub hold_s: u64,
    pub colour: Option<ColourRule>,
    pub hours: Option<Hours>,
    pub actions: Vec<Action>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ColourRule {
    /// False: fires when the area turns to the colour. True: when it turns away from it.
    pub away: bool,
    pub rgb: [u8; 3],
    /// How far a pixel may be from the colour, per channel, and still count as it.
    pub tolerance: u8,
    /// The colour has to cover at least this much of the area, in percent.
    pub share: f32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Hours {
    /// Minutes after midnight, local time. `from` after `to` means through the night.
    pub from: u16,
    pub to: u16,
    /// Monday first. For a night span, the day is the one it started on.
    pub days: [bool; 7],
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Action {
    /// POST to this address. With `pictures` the before and after pictures go along.
    Web {
        url: String,
        #[serde(default)]
        pictures: bool,
    },
    /// Run this program with these arguments.
    Command {
        program: String,
        #[serde(default)]
        args: Vec<String>,
    },
}

impl Action {
    /// All that anything outside the desktop window's edit screen is told about an action.
    pub fn word(&self) -> &'static str {
        match self {
            Action::Web { .. } => "Web address",
            Action::Command { .. } => "Command",
        }
    }

    /// For lists and the log: enough to recognise the action, nothing secret.
    pub fn label(&self) -> String {
        match self {
            Action::Web { url, .. } => masked(url),
            Action::Command { program, .. } => Path::new(program).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "program".into()),
        }
    }
}

impl Trigger {
    /// Makes a trigger that came from the window safe to keep, or says what is wrong with it.
    pub fn check(&mut self) -> Result<(), String> {
        self.hold_s = self.hold_s.min(3600);
        if let Some(c) = &mut self.colour {
            if !c.share.is_finite() {
                return Err("Set how much of the area the colour has to cover.".into());
            }
            c.share = c.share.clamp(1.0, 100.0);
        }
        if let Some(h) = &mut self.hours {
            h.from = h.from.min(1439);
            h.to = h.to.min(1439);
            if !h.days.contains(&true) {
                return Err("Pick at least one day for the hours.".into());
            }
        }
        if self.actions.len() > MAX_ACTIONS {
            return Err(format!("A watch can have up to {MAX_ACTIONS} actions."));
        }
        for action in &mut self.actions {
            match action {
                Action::Web { url, .. } => {
                    *url = url.trim().to_string();
                    let ok = url.parse::<http::Uri>().ok().is_some_and(|u| matches!(u.scheme_str(), Some("http" | "https")) && u.host().is_some_and(|h| !h.is_empty()));
                    if !ok {
                        return Err("A web address has to start with http:// or https://.".into());
                    }
                }
                Action::Command { program, args } => {
                    // "Copy as path" hands the path over in quotes; they are not part of it
                    let name = program.trim();
                    *program = name.strip_prefix('"').and_then(|n| n.strip_suffix('"')).unwrap_or(name).trim().to_string();
                    if program.is_empty() {
                        return Err("Choose the program to run.".into());
                    }
                    if args.len() > MAX_ARGS {
                        return Err(format!("A command can have up to {MAX_ARGS} arguments."));
                    }
                }
            }
        }
        Ok(())
    }

    /// The quiet time that really applies: never shorter than the floor once something
    /// besides the notification can fire.
    pub fn quiet(&self, quiet_s: u64) -> Duration {
        Duration::from_secs(if self.actions.is_empty() { quiet_s } else { quiet_s.max(MIN_QUIET_S) })
    }
}

/// A web address with everything after the host hidden: "https://hooks.example.com/…".
pub fn masked(url: &str) -> String {
    match url.parse::<http::Uri>() {
        Ok(u) => match (u.scheme_str(), u.host()) {
            (Some(scheme), Some(host)) => format!("{scheme}://{host}/…"),
            _ => "web address".into(),
        },
        Err(_) => "web address".into(),
    }
}

/// Takes every trace of the address out of a text that is about to be shown or logged.
fn without_secret(text: &str, url: &str) -> String {
    let mut out = text.replace(url, &masked(url));
    if let Ok(u) = url.parse::<http::Uri>() {
        if let Some(rest) = u.path_and_query().map(|p| p.as_str()).filter(|p| p.len() > 1) {
            out = out.replace(rest, "/…");
        }
    }
    out
}

// ---------- conditions ----------

/// How much of the picture is the colour, in percent.
pub fn colour_share(img: &RgbaImage, rgb: [u8; 3], tolerance: u8) -> f32 {
    let total = img.width() as u64 * img.height() as u64;
    if total == 0 {
        return 0.0;
    }
    let hits = img.as_raw().chunks_exact(4).filter(|p| (0..3).all(|i| p[i].abs_diff(rgb[i]) <= tolerance)).count();
    100.0 * hits as f32 / total as f32
}

/// Whether the change is the one the colour rule waits for.
pub fn colour_ok(rule: &ColourRule, before: &RgbaImage, after: &RgbaImage) -> bool {
    let was = colour_share(before, rule.rgb, rule.tolerance) >= rule.share;
    let is = colour_share(after, rule.rgb, rule.tolerance) >= rule.share;
    if rule.away {
        was && !is
    } else {
        !was && is
    }
}

/// `minute` of the day and `weekday` (0 is Monday) in local time.
pub fn in_hours(hours: &Hours, minute: u16, weekday: usize) -> bool {
    let day = |d: usize| hours.days[d % 7];
    if hours.from == hours.to {
        day(weekday) // from 09:00 to 09:00 is the whole day, not one minute
    } else if hours.from < hours.to {
        day(weekday) && minute >= hours.from && minute < hours.to
    } else {
        // through the night: the evening belongs to today, the morning to yesterday's span
        (minute >= hours.from && day(weekday)) || (minute < hours.to && day(weekday + 6))
    }
}

/// Remembers when a watch fired, for the hourly cap.
#[derive(Default)]
pub struct Fired(VecDeque<Instant>);

impl Fired {
    pub fn full(&mut self, now: Instant) -> bool {
        while self.0.front().is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(3600)) {
            self.0.pop_front();
        }
        self.0.len() >= HOURLY_CAP
    }
    pub fn add(&mut self, now: Instant) {
        self.0.push_back(now);
    }
}

/// Why a recorded change did not fire. Shown in the history.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Skip {
    Colour,
    Hours,
    Quiet,
    Cap,
}

impl Skip {
    pub fn text(self) -> &'static str {
        match self {
            Skip::Colour => "Not the colour",
            Skip::Hours => "Outside the hours",
            Skip::Quiet => "Quiet time",
            Skip::Cap => "Hourly limit",
        }
    }
}

/// What a change is checked against, apart from the pictures.
pub struct Moment {
    pub minute: u16,
    pub weekday: usize,
    /// How long ago this watch last fired.
    pub since_last: Option<Duration>,
    pub cap_full: bool,
}

/// Decides whether a recorded change fires. The order is the order a person would ask in.
pub fn decide(trigger: &Trigger, quiet_s: u64, before: &RgbaImage, after: &RgbaImage, at: &Moment) -> Result<(), Skip> {
    if trigger.colour.as_ref().is_some_and(|rule| !colour_ok(rule, before, after)) {
        return Err(Skip::Colour);
    }
    if trigger.hours.as_ref().is_some_and(|h| !in_hours(h, at.minute, at.weekday)) {
        return Err(Skip::Hours);
    }
    if at.since_last.is_some_and(|d| d < trigger.quiet(quiet_s)) {
        return Err(Skip::Quiet);
    }
    if !trigger.actions.is_empty() && at.cap_full {
        return Err(Skip::Cap);
    }
    Ok(())
}

/// Local time as the conditions want it: minute of the day, and the weekday with Monday as 0.
pub fn local_now() -> (u16, usize) {
    use chrono::{Datelike as _, Timelike as _};
    let now = chrono::Local::now();
    ((now.hour() * 60 + now.minute()) as u16, now.weekday().num_days_from_monday() as usize)
}

// ---------- actions ----------

/// The change an action is told about.
#[derive(Clone, Debug)]
pub struct Fact {
    pub watch_id: String,
    pub watch_name: String,
    /// Milliseconds since 1970.
    pub time: i64,
    pub percent: f32,
    pub w: u32,
    pub h: u32,
    pub before: std::path::PathBuf,
    pub after: std::path::PathBuf,
    /// True for the Test button.
    pub test: bool,
}

/// One line of a watch's trigger log.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Done {
    /// When the action ran, milliseconds since 1970.
    pub time: i64,
    /// The change it belongs to (its time), so the history can show them together.
    pub change: i64,
    pub word: String,
    pub label: String,
    pub ok: bool,
    pub result: String,
    pub ms: u64,
    pub test: bool,
}

/// Runs one action and says how it went. Blocks until it is done or given up.
pub fn run(action: &Action, fact: &Fact) -> Done {
    let started = Instant::now();
    let (ok, result) = match action {
        // the Test button answers at once: one try
        Action::Web { url, pictures } => match call(url, *pictures, fact, if fact.test { &[] } else { &WEB_RETRIES }) {
            Ok(text) => (true, text),
            Err(text) => (false, text),
        },
        Action::Command { program, args } => match execute(program, args, fact, COMMAND_TIMEOUT) {
            Ok(text) => (true, text),
            Err(text) => (false, text),
        },
    };
    Done { time: crate::store::now_ms(), change: fact.time, word: action.word().into(), label: action.label(), ok, result, ms: started.elapsed().as_millis() as u64, test: fact.test }
}

/// What a web address is sent.
pub fn payload(fact: &Fact) -> serde_json::Value {
    let when = chrono::DateTime::from_timestamp_millis(fact.time).map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    serde_json::json!({
        "app": "Region Watch",
        "test": fact.test,
        "watch": { "id": fact.watch_id, "name": fact.watch_name },
        "time": when,
        "timeMs": fact.time,
        "percent": (fact.percent as f64 * 10.0).round() / 10.0,
        "picture": { "width": fact.w, "height": fact.h },
    })
}

/// The body of a POST with the facts and both pictures, and its content type.
fn multipart(fact: &Fact) -> (Vec<u8>, String) {
    let boundary = format!("region-watch-{}", fact.time);
    let mut body = Vec::new();
    let mut part = |name: &str, file: Option<&str>, kind: &str, bytes: &[u8]| {
        let file = file.map(|f| format!("; filename=\"{f}\"")).unwrap_or_default();
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"{file}\r\nContent-Type: {kind}\r\n\r\n").as_bytes());
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    };
    part("event", None, "application/json", payload(fact).to_string().as_bytes());
    for (name, path) in [("before", &fact.before), ("after", &fact.after)] {
        if let Ok(bytes) = std::fs::read(path) {
            part(name, Some(&format!("{name}.png")), "image/png", &bytes);
        }
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (body, format!("multipart/form-data; boundary={boundary}"))
}

/// POSTs to the address. A refusal that will not change (4xx) is not tried again.
fn call(url: &str, pictures: bool, fact: &Fact, retries: &[Duration]) -> Result<String, String> {
    let agent = crate::net::agent(WEB_TIMEOUT, false);
    let (body, kind) = if pictures { multipart(fact) } else { (payload(fact).to_string().into_bytes(), "application/json".to_string()) };
    let mut tries = 0;
    loop {
        tries += 1;
        let answer = agent.post(url).header("Content-Type", &kind).header("User-Agent", "Region Watch").send(&body[..]);
        let again = |why: String| if tries > retries.len() { Err(format!("{why} (gave up after {tries} tries)")) } else { Ok(()) };
        match answer {
            Ok(response) => {
                let code = response.status().as_u16();
                if (200..300).contains(&code) {
                    return Ok(if tries == 1 { format!("Answered {code}") } else { format!("Answered {code} on try {tries}") });
                }
                if code != 429 && code < 500 {
                    return Err(format!("Answered {code}"));
                }
                again(format!("Answered {code}"))?;
            }
            Err(e) => again(without_secret(&format!("No answer: {e}"), url))?,
        }
        std::thread::sleep(retries[tries - 1]);
    }
}

/// The program as it will be started: its own arguments, the facts in the environment.
pub fn command(program: &str, args: &[String], fact: &Fact) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .env("REGION_WATCH_NAME", &fact.watch_name)
        .env("REGION_WATCH_ID", &fact.watch_id)
        .env("REGION_WATCH_TIME", fact.time.to_string())
        .env("REGION_WATCH_PERCENT", format!("{:.1}", fact.percent))
        .env("REGION_WATCH_BEFORE", &fact.before)
        .env("REGION_WATCH_AFTER", &fact.after)
        .env("REGION_WATCH_TEST", if fact.test { "1" } else { "0" });
    // An app started from Finder or the Dock has a short PATH without Homebrew's folders, so
    // "python3" or "terminal-notifier" would not be found, here or by the program itself.
    #[cfg(target_os = "macos")]
    cmd.env("PATH", with_usual(std::env::var_os("PATH"), MAC_USUAL));
    cmd
}

/// Where command line tools usually are on a Mac, besides what every app is given.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const MAC_USUAL: &[&str] = &["/opt/homebrew/bin", "/usr/local/bin"];

/// PATH with the usual folders added behind what is there, each once.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn with_usual(path: Option<std::ffi::OsString>, usual: &[&str]) -> std::ffi::OsString {
    let mut dirs: Vec<std::path::PathBuf> = path.as_deref().map(|p| std::env::split_paths(p).collect()).unwrap_or_default();
    for dir in usual.iter().map(std::path::PathBuf::from) {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    std::env::join_paths(dirs).unwrap_or_else(|_| path.unwrap_or_default())
}

fn execute(program: &str, args: &[String], fact: &Fact, limit: Duration) -> Result<String, String> {
    // `proc::run` stops it with everything it started when the time is up, and never waits
    // for output that something left behind still holds open.
    let ended = crate::proc::run(command(program, args, fact), limit, crate::proc::KEPT).map_err(|e| format!("Could not start it: {e}"))?;
    let status = ended.status;
    let mut printed = ended.out;
    printed.extend(ended.err);
    let printed = String::from_utf8_lossy(&printed);
    let printed = printed.trim();
    let from = printed.char_indices().rev().nth(OUTPUT_KEPT - 1).map(|(i, _)| i).unwrap_or(0);
    let tail = if printed.is_empty() { String::new() } else { format!(": {}", &printed[from..]) };
    match status {
        None => Err(format!("Stopped after {} seconds{tail}", limit.as_secs())),
        Some(s) if s.success() => Ok(format!("Ended with code 0{tail}")),
        Some(s) => Err(format!("Ended with code {}{tail}", s.code().map(|c| c.to_string()).unwrap_or_else(|| "?".into()))),
    }
}

// ---------- the log ----------

const LOG: &str = "triggers.jsonl";

/// One at a time at the log: actions write to it from their own threads while the hourly
/// clean-up rewrites it.
static LOG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn append(dir: &Path, done: &Done) {
    use std::io::Write as _;
    let _one = LOG_LOCK.held();
    let _ = std::fs::create_dir_all(dir);
    if let (Ok(mut f), Ok(line)) = (std::fs::OpenOptions::new().create(true).append(true).open(dir.join(LOG)), serde_json::to_string(done)) {
        let _ = writeln!(f, "{line}");
    }
}

/// What the watch in `dir` did, newest first.
pub fn read(dir: &Path, limit: usize) -> Vec<Done> {
    let _one = LOG_LOCK.held();
    crate::store::last_lines(&dir.join(LOG), limit).iter().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// Drops log lines older than `cutoff` (milliseconds since 1970).
pub fn sweep(dir: &Path, cutoff: i64) {
    let _one = LOG_LOCK.held();
    let Ok(text) = std::fs::read_to_string(dir.join(LOG)) else { return };
    let keep: String = text.lines().filter(|l| serde_json::from_str::<Done>(l).is_ok_and(|d| d.time >= cutoff)).map(|l| format!("{l}\n")).collect();
    if keep.len() != text.len() {
        let _ = crate::store::rewrite(&dir.join(LOG), &keep.lines().collect::<Vec<_>>());
    }
}

/// Drops what the log says the actions of these changes did, when the changes are deleted.
pub fn forget(dir: &Path, changes: &std::collections::HashSet<i64>) {
    let _one = LOG_LOCK.held();
    let Ok(text) = std::fs::read_to_string(dir.join(LOG)) else { return };
    let keep: Vec<&str> = text.lines().filter(|l| !serde_json::from_str::<Done>(l).is_ok_and(|d| !d.test && changes.contains(&d.change))).collect();
    if keep.len() != text.lines().count() {
        let _ = crate::store::rewrite(&dir.join(LOG), &keep);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn plain(rgb: [u8; 3]) -> RgbaImage {
        RgbaImage::from_pixel(10, 10, Rgba([rgb[0], rgb[1], rgb[2], 255]))
    }

    /// The left `columns` of ten are `rgb`, the rest black.
    fn part(rgb: [u8; 3], columns: u32) -> RgbaImage {
        RgbaImage::from_fn(10, 10, |x, _| if x < columns { Rgba([rgb[0], rgb[1], rgb[2], 255]) } else { Rgba([0, 0, 0, 255]) })
    }

    const RED: [u8; 3] = [220, 20, 60];
    const BLUE: [u8; 3] = [65, 105, 225];

    fn fact() -> Fact {
        Fact { watch_id: "w1".into(), watch_name: "Build; rm -rf / $(whoami) `id` & del".into(), time: 1_800_000_000_000, percent: 12.34, w: 10, h: 10, before: "C:/pics/w1/1_before.png".into(), after: "C:/pics/w1/1_after.png".into(), test: false }
    }

    fn at(minute: u16, weekday: usize) -> Moment {
        Moment { minute, weekday, since_last: None, cap_full: false }
    }

    #[test]
    fn colour_share_counts_pixels_within_the_tolerance() {
        assert_eq!(colour_share(&part(RED, 3), RED, 0), 30.0);
        assert_eq!(colour_share(&plain([225, 25, 55]), RED, 5), 100.0);
        assert_eq!(colour_share(&plain([226, 25, 55]), RED, 5), 0.0);
        assert_eq!(colour_share(&RgbaImage::new(0, 0), RED, 5), 0.0);
    }

    #[test]
    fn turns_to_and_turns_away_are_opposites() {
        let to = ColourRule { away: false, rgb: RED, tolerance: 10, share: 50.0 };
        let away = ColourRule { away: true, ..to.clone() };
        assert!(colour_ok(&to, &plain(BLUE), &plain(RED)));
        assert!(!colour_ok(&to, &plain(RED), &plain(BLUE)));
        assert!(!colour_ok(&to, &plain(RED), &plain(RED)), "it was the colour already");
        assert!(!colour_ok(&to, &plain(BLUE), &part(RED, 4)), "40% is not half");
        assert!(colour_ok(&to, &part(RED, 4), &part(RED, 5)));
        assert!(colour_ok(&away, &plain(RED), &plain(BLUE)));
        assert!(!colour_ok(&away, &plain(BLUE), &plain(RED)));
        assert!(!colour_ok(&away, &plain(BLUE), &plain([0, 0, 0])), "it was never the colour");
    }

    #[test]
    fn hours_by_day_and_through_the_night() {
        let weekdays = [true, true, true, true, true, false, false];
        let office = Hours { from: 9 * 60, to: 17 * 60, days: weekdays };
        assert!(in_hours(&office, 9 * 60, 0));
        assert!(in_hours(&office, 16 * 60 + 59, 4));
        assert!(!in_hours(&office, 17 * 60, 4), "the end is not included");
        assert!(!in_hours(&office, 8 * 60 + 59, 0));
        assert!(!in_hours(&office, 12 * 60, 5), "not on Saturday");

        let night = Hours { from: 22 * 60, to: 6 * 60, days: weekdays };
        assert!(in_hours(&night, 23 * 60, 4), "Friday evening");
        assert!(in_hours(&night, 5 * 60, 5), "Saturday morning still belongs to Friday night");
        assert!(!in_hours(&night, 23 * 60, 5), "Saturday evening starts no span");
        assert!(!in_hours(&night, 5 * 60, 0), "Monday morning would belong to Sunday night");
        assert!(in_hours(&night, 5 * 60, 1));
        assert!(!in_hours(&night, 12 * 60, 2));
    }

    #[test]
    fn the_hourly_cap_forgets_after_an_hour() {
        let start = Instant::now();
        let mut fired = Fired::default();
        for i in 0..HOURLY_CAP {
            assert!(!fired.full(start));
            fired.add(start + Duration::from_secs(i as u64));
        }
        assert!(fired.full(start + Duration::from_secs(3599)));
        assert!(!fired.full(start + Duration::from_secs(3600)), "the first one is an hour old");
    }

    #[test]
    fn a_change_is_checked_in_order() {
        let web = Action::Web { url: "https://example.com/hook".into(), pictures: false };
        let rule = ColourRule { away: false, rgb: RED, tolerance: 10, share: 50.0 };
        let hours = Hours { from: 540, to: 1020, days: [true; 7] };
        let t = Trigger { hold_s: 0, colour: Some(rule), hours: Some(hours), actions: vec![web] };
        let (blue, red) = (plain(BLUE), plain(RED));
        assert_eq!(decide(&t, 30, &blue, &red, &at(600, 0)), Ok(()));
        assert_eq!(decide(&t, 30, &red, &blue, &at(600, 0)), Err(Skip::Colour));
        assert_eq!(decide(&t, 30, &blue, &red, &at(100, 0)), Err(Skip::Hours));
        let soon = Moment { since_last: Some(Duration::from_secs(29)), ..at(600, 0) };
        assert_eq!(decide(&t, 30, &blue, &red, &soon), Err(Skip::Quiet));
        let later = Moment { since_last: Some(Duration::from_secs(30)), ..at(600, 0) };
        assert_eq!(decide(&t, 30, &blue, &red, &later), Ok(()));
        let capped = Moment { cap_full: true, ..at(600, 0) };
        assert_eq!(decide(&t, 30, &blue, &red, &capped), Err(Skip::Cap));
        // a watch that only notifies has no cap and no floor, as before triggers existed
        let plain_watch = Trigger::default();
        assert_eq!(decide(&plain_watch, 0, &blue, &red, &Moment { since_last: Some(Duration::ZERO), cap_full: true, ..at(0, 0) }), Ok(()));
    }

    #[test]
    fn actions_put_a_floor_under_the_quiet_time() {
        let with = Trigger { actions: vec![Action::Command { program: "x".into(), args: vec![] }], ..Trigger::default() };
        assert_eq!(with.quiet(0), Duration::from_secs(MIN_QUIET_S));
        assert_eq!(with.quiet(300), Duration::from_secs(300));
        assert_eq!(Trigger::default().quiet(0), Duration::ZERO);
    }

    #[test]
    fn a_web_address_is_shown_without_its_secret() {
        let url = "https://hooks.example.com/services/T000/SECRET-TOKEN?key=abc123";
        assert_eq!(masked(url), "https://hooks.example.com/…");
        assert_eq!(masked("not an address"), "web address");
        let action = Action::Web { url: url.into(), pictures: true };
        assert_eq!(action.label(), "https://hooks.example.com/…");
        let error = format!("No answer: io: failed to reach {url} (path /services/T000/SECRET-TOKEN?key=abc123)");
        let shown = without_secret(&error, url);
        assert!(!shown.contains("SECRET") && !shown.contains("abc123"), "{shown}");
        assert!(shown.contains("hooks.example.com"));
    }

    #[test]
    fn a_program_gets_its_arguments_as_they_are_and_the_facts_in_the_environment() {
        let args = vec!["--note".to_string(), "a b; echo $HOME && calc.exe | %PATH% \"quoted\"".to_string()];
        let cmd = command("C:/tools/notify.exe", &args, &fact());
        assert_eq!(cmd.get_program(), "C:/tools/notify.exe");
        let got: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().to_string()).collect();
        assert_eq!(got, args, "no shell, no splitting, no expanding");
        let env: std::collections::HashMap<String, String> = cmd.get_envs().filter_map(|(k, v)| Some((k.to_string_lossy().to_string(), v?.to_string_lossy().to_string()))).collect();
        assert_eq!(env["REGION_WATCH_NAME"], "Build; rm -rf / $(whoami) `id` & del", "the name stays one value");
        assert_eq!(env["REGION_WATCH_PERCENT"], "12.3");
        assert_eq!(env["REGION_WATCH_TIME"], "1800000000000");
        assert_eq!(env["REGION_WATCH_AFTER"], "C:/pics/w1/1_after.png");
        assert_eq!(env["REGION_WATCH_TEST"], "0");
        // the name of the watch is nowhere on the command line
        assert!(!got.iter().any(|a| a.contains("whoami")));
    }

    #[test]
    fn a_trigger_from_the_window_is_checked() {
        let mut t = Trigger { hold_s: 999_999, ..Trigger::default() };
        t.actions.push(Action::Web { url: "  https://example.com/x  ".into(), pictures: false });
        assert_eq!(t.check(), Ok(()));
        assert_eq!(t.hold_s, 3600);
        assert_eq!(t.actions[0], Action::Web { url: "https://example.com/x".into(), pictures: false });
        for bad in ["file:///etc/passwd", "ftp://example.com/x", "example.com/hook", "javascript:alert(1)", ""] {
            let mut t = Trigger { actions: vec![Action::Web { url: bad.into(), pictures: false }], ..Trigger::default() };
            assert!(t.check().is_err(), "{bad}");
        }
        let mut t = Trigger { actions: vec![Action::Command { program: "  ".into(), args: vec![] }], ..Trigger::default() };
        assert!(t.check().is_err());
        let mut t = Trigger { actions: vec![Action::Command { program: "x".into(), args: vec![] }; MAX_ACTIONS + 1], ..Trigger::default() };
        assert!(t.check().is_err());
        let mut t = Trigger { hours: Some(Hours { from: 0, to: 60, days: [false; 7] }), ..Trigger::default() };
        assert!(t.check().is_err());
    }

    #[test]
    fn the_message_for_a_web_address_has_the_facts() {
        let v = payload(&fact());
        assert_eq!(v["app"], "Region Watch");
        assert_eq!(v["watch"]["id"], "w1");
        assert_eq!(v["percent"], 12.3);
        assert_eq!(v["time"], "2027-01-15T08:00:00Z");
        assert_eq!(v["test"], false);
        let (body, kind) = multipart(&fact());
        let text = String::from_utf8_lossy(&body);
        assert!(kind.starts_with("multipart/form-data; boundary=region-watch-"));
        assert!(text.contains("name=\"event\"") && text.trim_end().ends_with("--"));
    }

    #[test]
    fn a_web_address_is_called_and_a_refusal_is_reported() {
        // a tiny server on this computer: first answers 500, then 200, then 404
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for (i, mut request) in server.incoming_requests().enumerate() {
                let mut body = String::new();
                let _ = request.as_reader().read_to_string(&mut body);
                log.held().push((request.method().to_string(), request.url().to_string(), body));
                let code = [500, 200, 404][i.min(2)];
                let _ = request.respond(tiny_http::Response::empty(code));
            }
        });
        let url = format!("http://127.0.0.1:{port}/hook/SECRET?token=abc");
        let quick = [Duration::from_millis(10), Duration::from_millis(10)];
        assert_eq!(call(&url, false, &fact(), &quick), Ok("Answered 200 on try 2".into()));
        assert_eq!(call(&url, false, &fact(), &quick), Err("Answered 404".into()), "a plain no is not asked again");
        let seen = seen.held();
        assert_eq!(seen.len(), 3);
        assert_eq!((seen[0].0.as_str(), seen[0].1.as_str()), ("POST", "/hook/SECRET?token=abc"));
        let sent: serde_json::Value = serde_json::from_str(&seen[0].2).unwrap();
        assert_eq!(sent["watch"]["name"], fact().watch_name);

        // nobody listening: tried three times, and the secret is not in what is reported
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let gone = format!("http://127.0.0.1:{closed}/hook/SECRET?token=abc");
        let said = call(&gone, false, &fact(), &quick).unwrap_err();
        assert!(said.starts_with("No answer") && said.ends_with("(gave up after 3 tries)"), "{said}");
        assert!(!said.contains("SECRET") && !said.contains("abc"), "{said}");
    }

    #[test]
    fn a_program_is_run_stopped_when_too_slow_and_reported() {
        // the test program itself: `--list` prints the test names and ends well
        let me = std::env::current_exe().unwrap().to_string_lossy().to_string();
        let ok = execute(&me, &["--list".into()], &fact(), Duration::from_secs(30)).unwrap();
        assert!(ok.starts_with("Ended with code 0: "), "{ok}");
        assert!(ok.chars().count() <= OUTPUT_KEPT + 30);
        let bad = execute(&me, &["--no-such-flag".into()], &fact(), Duration::from_secs(30)).unwrap_err();
        assert!(bad.starts_with("Ended with code "), "{bad}");
        let missing = execute("C:/no/such/program-anywhere", &[], &fact(), Duration::from_secs(5)).unwrap_err();
        assert!(missing.starts_with("Could not start it"), "{missing}");
    }

    /// Not a test of its own: the slow program for the test below.
    #[test]
    #[ignore]
    fn only_waits_a_few_seconds() {
        std::thread::sleep(Duration::from_secs(5));
    }

    #[test]
    fn a_program_that_takes_too_long_is_stopped() {
        let me = std::env::current_exe().unwrap().to_string_lossy().to_string();
        let args = ["--ignored".to_string(), "--exact".into(), "trigger::tests::only_waits_a_few_seconds".into()];
        let started = Instant::now();
        let said = execute(&me, &args, &fact(), Duration::from_secs(1)).unwrap_err();
        assert!(said.starts_with("Stopped after 1 seconds"), "{said}");
        assert!(started.elapsed() < Duration::from_secs(4), "it did not wait for the program to end by itself");
    }

    #[test]
    fn the_log_keeps_newest_first_and_forgets_old_lines() {
        let dir = std::env::temp_dir().join(format!("region-watch-trigger-{}", crate::store::now_ms()));
        let done = |time| Done { time, change: time, word: "Web address".into(), label: "https://example.com/…".into(), ok: true, result: "Answered 200".into(), ms: 12, test: false };
        for t in [10, 20, 30] {
            append(&dir, &done(t));
        }
        assert_eq!(read(&dir, 2).iter().map(|d| d.time).collect::<Vec<_>>(), [30, 20]);
        sweep(&dir, 20);
        assert_eq!(read(&dir, 10).iter().map(|d| d.time).collect::<Vec<_>>(), [30, 20]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_watch_saved_before_triggers_has_none() {
        let old = r#"{"id":"w1","name":"Chart","x":1,"y":2,"w":30,"h":40,"intervalMs":2000,"threshold":1.5,"ignoreFaint":true,"quietS":30,"notify":true,"enabled":true}"#;
        assert_eq!(serde_json::from_str::<crate::store::Watch>(old).unwrap().trigger, Trigger::default());
        let saved = r#"{"holdS":5,"colour":{"away":true,"rgb":[1,2,3],"tolerance":9,"share":40.0},"actions":[{"kind":"web","url":"https://example.com/a","pictures":true},{"kind":"command","program":"notify","args":["a b"]}]}"#;
        let t: Trigger = serde_json::from_str(saved).unwrap();
        assert_eq!(t.hold_s, 5);
        assert_eq!(t.actions.len(), 2);
        assert_eq!(serde_json::from_str::<Trigger>(&serde_json::to_string(&t).unwrap()).unwrap(), t);
    }

    #[test]
    fn the_same_hour_twice_is_the_whole_day() {
        let all = Hours { from: 540, to: 540, days: [true, false, true, true, true, true, true] };
        assert!(in_hours(&all, 0, 0) && in_hours(&all, 539, 0) && in_hours(&all, 540, 0) && in_hours(&all, 1439, 0));
        assert!(!in_hours(&all, 600, 1), "but only on the chosen days");
    }

    #[test]
    fn quotes_around_a_program_path_are_not_part_of_it() {
        let mut t = Trigger { actions: vec![Action::Command { program: "  \"C:\\Program Files\\Tool\\tool.exe\" ".into(), args: vec!["  kept as typed ".into(), String::new()] }], ..Default::default() };
        t.check().unwrap();
        let Action::Command { program, args } = &t.actions[0] else { panic!() };
        assert_eq!(program, "C:\\Program Files\\Tool\\tool.exe");
        assert_eq!(args, &["  kept as typed ".to_string(), String::new()], "arguments are passed on exactly, spaces and empty ones too");
    }

    #[test]
    fn the_usual_folders_are_added_behind_path_once() {
        let sep = if cfg!(windows) { ";" } else { ":" };
        let given = ["/usr/bin", "/opt/homebrew/bin"].join(sep);
        let got = with_usual(Some(given.into()), &["/opt/homebrew/bin", "/usr/local/bin"]);
        assert_eq!(got.to_string_lossy(), ["/usr/bin", "/opt/homebrew/bin", "/usr/local/bin"].join(sep));
        assert_eq!(with_usual(None, &["/opt/homebrew/bin"]).to_string_lossy(), "/opt/homebrew/bin");
    }
}
