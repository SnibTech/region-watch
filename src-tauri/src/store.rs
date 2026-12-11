//! What is kept on disk: the settings file, and one folder per watch with its pictures and a log.

use crate::Held as _;
use std::collections::HashSet;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Watch {
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// The watched area on the whole desktop, in the units of `compare::Rect`.
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub interval_ms: u64,
    /// Alert when more than this share of the area changes, in percent.
    pub threshold: f32,
    pub ignore_faint: bool,
    /// After an alert, stay quiet for this long. Changes are still recorded.
    pub quiet_s: u64,
    pub notify: bool,
    #[serde(default)]
    pub enabled: bool,
    /// Set when the watch follows one window instead of a fixed part of the screen.
    /// Then `x` and `y` are unused and `w`, `h` are the picture's size when it was picked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowTarget>,
    /// When a change counts, and what happens besides the notification.
    #[serde(default)]
    pub trigger: crate::trigger::Trigger,
}

/// The furthest a region can lie from the desktop's origin, and the largest it can be.
pub const PLACE_MAX: i32 = 100_000;
pub const SIZE_MAX: u32 = 65_535;

impl Watch {
    /// Makes a watch that came from outside (the window, the command line) fit to keep, or
    /// says what is wrong with it.
    pub fn check(&mut self) -> Result<(), String> {
        self.name = self.name.trim().chars().take(60).collect();
        if self.name.is_empty() {
            return Err("Give the watch a name.".into());
        }
        if self.w < 8 || self.h < 8 {
            return Err("Pick a part of the screen first.".into());
        }
        if let Some(t) = &self.window {
            if t.app.is_empty() {
                return Err("Pick a window first.".into());
            }
            if t.area.is_some_and(|a| a.iter().any(|v| !v.is_finite())) {
                return Err("Drag the box again.".into());
            }
        }
        self.trigger.check()?;
        self.tidy();
        Ok(())
    }

    /// Brings the numbers into the range the watching loop can work with. Done when a watch
    /// is saved and again when the settings file is read, which a person may have edited.
    pub fn tidy(&mut self) {
        self.interval_ms = self.interval_ms.clamp(250, 3_600_000);
        self.threshold = if self.threshold.is_finite() { self.threshold.clamp(0.1, 100.0) } else { 1.0 };
        self.quiet_s = self.quiet_s.min(86_400);
        self.trigger.hold_s = self.trigger.hold_s.min(3600);
        // far beyond any desktop, and small enough that adding them up never overflows
        self.x = self.x.clamp(-PLACE_MAX, PLACE_MAX);
        self.y = self.y.clamp(-PLACE_MAX, PLACE_MAX);
        self.w = self.w.min(SIZE_MAX);
        self.h = self.h.min(SIZE_MAX);
        if let Some(t) = &mut self.window {
            match &mut t.area {
                Some(a) if a.iter().all(|v| v.is_finite()) => {
                    a[0] = a[0].clamp(0.0, 0.99);
                    a[1] = a[1].clamp(0.0, 0.99);
                    // `.max`: 1.0 - 0.99 is a hair under 0.01 in f32, and clamp panics on min > max
                    a[2] = a[2].clamp(0.01, (1.0 - a[0]).max(0.01));
                    a[3] = a[3].clamp(0.01, (1.0 - a[1]).max(0.01));
                }
                Some(_) => t.area = None,
                None => {}
            }
        }
    }
}

/// The window a watch follows. Window ids do not outlive the window, so it is found
/// again by the app's name and the window's title.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct WindowTarget {
    pub app: String,
    pub title: String,
    /// The watched box inside the window as shares of its width and height,
    /// [x, y, width, height] from 0 to 1, so it keeps its place when the window is resized.
    /// None watches the whole window.
    #[serde(default)]
    pub area: Option<[f32; 4]>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// Read from the system when shown; kept here only to carry the choice from the window.
    #[serde(default)]
    pub autostart: bool,
    pub keep_in_tray: bool,
    pub notifications: bool,
    pub keep_days: u32,
    #[serde(default)]
    pub folder: String,
    /// Show the web page to the owner's other devices over Tailscale, with notifications there.
    #[serde(default)]
    pub remote: bool,
    /// Look for a newer version on GitHub now and then. Installing is always the user's choice.
    #[serde(default = "yes")]
    pub updates: bool,
    /// Let command line tools and agents on this computer use Region Watch (see cli.rs).
    #[serde(default)]
    pub cli: bool,
    /// Folders the pictures went to before `folder`, which still hold changes: cleaned by
    /// the keep time like the present one, and forgotten once nothing is left in them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub old_folders: Vec<String>,
}

fn yes() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Config {
    pub watches: Vec<Watch>,
    pub settings: Settings,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Event {
    /// Milliseconds since 1970.
    pub time: i64,
    pub watch: String,
    pub name: String,
    pub percent: f32,
    pub before: String,
    pub after: String,
    /// The box around what changed: [x, y, width, height] in the picture's pixels.
    pub bbox: Option<[u32; 4]>,
    pub w: u32,
    pub h: u32,
    pub notified: bool,
    /// True when the alert was skipped because of the quiet time.
    pub quiet: bool,
    /// Why the change did not fire, when a condition said no. None when it fired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// What `load_config` found.
pub struct Loaded {
    pub config: Config,
    /// Something to tell the user at the top of the window.
    pub notice: Option<String>,
    /// False when the file is there but could not even be opened: then nothing may be
    /// saved over it, because what it holds was never seen.
    pub can_save: bool,
}

/// Reads the settings. Three ways for it to go wrong, each kept apart:
/// no file yet is a first start; a file that was read but makes no sense is set aside under
/// a new name, never thrown away; a file that could not be opened at all (another program
/// holds it, a disk hiccup) is tried again and then left exactly as it is, with saving off.
pub fn load_config(file: &Path, default_folder: &str) -> (Config, Option<String>, bool) {
    let loaded = load(file, default_folder, std::time::Duration::from_millis(200));
    (loaded.config, loaded.notice, loaded.can_save)
}

fn load(file: &Path, default_folder: &str, pause: std::time::Duration) -> Loaded {
    let fresh = || Config {
        watches: Vec::new(),
        settings: Settings { autostart: false, keep_in_tray: true, notifications: true, keep_days: 7, folder: String::new(), remote: false, updates: true, cli: false, old_folders: Vec::new() },
    };
    let mut read = std::fs::read(file);
    for _ in 0..5 {
        match &read {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                std::thread::sleep(pause);
                read = std::fs::read(file);
            }
            _ => break,
        }
    }
    let (mut cfg, notice, can_save) = match read {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (fresh(), None, true),
        Err(e) => {
            let notice = format!("The settings file {} could not be opened ({e}). Region Watch is running with empty settings and saves nothing, so that file stays as it is. Close whatever is using it, then quit and open Region Watch again.", file.display());
            (fresh(), Some(notice), false)
        }
        Ok(bytes) => match serde_json::from_slice::<Config>(&bytes) {
            Ok(cfg) => (cfg, None, true),
            Err(_) => {
                let aside = file.with_extension(format!("json.bad-{}", now_ms()));
                match std::fs::rename(file, &aside).map(|()| private::tighten(&aside)) {
                    Ok(()) => (fresh(), Some(format!("The settings file could not be read, so Region Watch started with fresh settings. Your old settings and watches were not deleted: they are in {}.", aside.display())), true),
                    Err(e) => (fresh(), Some(format!("The settings file {} could not be read and could not be set aside ({e}). Region Watch is running with empty settings and saves nothing, so that file stays as it is.", file.display())), false),
                }
            }
        },
    };
    if cfg.settings.folder.is_empty() {
        cfg.settings.folder = default_folder.to_string();
    }
    cfg.settings.keep_days = cfg.settings.keep_days.clamp(1, 365);
    for w in &mut cfg.watches {
        w.tidy();
    }
    Loaded { config: cfg, notice, can_save }
}

/// The files that hold secrets (the settings with their headers and keys, the push key, the
/// browsers to push to, what an action answered) are for their user alone on macOS and
/// Linux: mode 0600, the settings folder 0700. On Windows a profile's own rights do that.
pub mod private {
    use std::path::Path;

    /// Opens a file to write it anew, made for its user alone, and tightened if it was there.
    pub fn create(file: &Path) -> std::io::Result<std::fs::File> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        open(file, options)
    }

    /// Opens a file to add to its end, the same way.
    pub fn append(file: &Path) -> std::io::Result<std::fs::File> {
        let mut options = std::fs::OpenOptions::new();
        options.create(true).append(true);
        open(file, options)
    }

    #[cfg_attr(not(unix), allow(unused_mut))]
    fn open(file: &Path, mut options: std::fs::OpenOptions) -> std::io::Result<std::fs::File> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let f = options.open(file)?;
        // the mode above counts only for a new file: one from an earlier version is tightened here
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600));
        }
        Ok(f)
    }

    /// Makes the folder, for its user alone.
    pub fn folder(dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        tighten(dir);
        Ok(())
    }

    /// Takes everybody else's rights off a file or folder that is there. Nothing when it is not.
    #[cfg_attr(not(unix), allow(unused_variables))]
    pub fn tighten(path: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            use std::os::unix::fs::MetadataExt as _;
            let Ok(link) = std::fs::symlink_metadata(path) else { return };
            // a link (a settings folder kept on another disk) is followed to what it names,
            // but only to something of the same owner: never to somebody else's file
            let Ok(meta) = std::fs::metadata(path) else { return };
            if link.file_type().is_symlink() && link.uid() != meta.uid() {
                return;
            }
            let mode = if meta.is_dir() { 0o700 } else { 0o600 };
            if meta.permissions().mode() & 0o777 != mode {
                // set_permissions follows the link
                let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
            }
        }
    }

    /// At start: what an earlier version left readable by others is tightened. The settings
    /// folder and the files in it that hold secrets, and each watch's log of what its
    /// actions answered.
    pub fn at_start(config_file: &Path, pictures: &Path, watches: &[String]) {
        if let Some(dir) = config_file.parent() {
            tighten(dir);
            for name in ["push-key.json", "push-browsers.json", "push-browsers.json.tmp", "web-path"] {
                tighten(&dir.join(name));
            }
            // settings files that could not be read and were set aside: they hold the same secrets
            let stem = config_file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                if entry.file_name().to_string_lossy().strip_prefix(&stem).is_some_and(|rest| rest.starts_with(".bad-")) {
                    tighten(&entry.path());
                }
            }
        }
        tighten(config_file);
        tighten(&config_file.with_extension("json.tmp"));
        for id in watches {
            tighten(&pictures.join(id).join("triggers.jsonl"));
        }
    }
}

pub fn save_config(file: &Path, cfg: &Config) -> Result<(), String> {
    let e = |e: std::io::Error| format!("Could not save the settings: {e}");
    if let Some(dir) = file.parent() {
        private::folder(dir).map_err(e)?;
    }
    let tmp = file.with_extension("json.tmp");
    let mut f = private::create(&tmp).map_err(e)?;
    f.write_all(&serde_json::to_vec_pretty(cfg).map_err(|e| e.to_string())?).map_err(e)?;
    // On the disk before it takes the old file's place: a power cut leaves one of the two whole.
    f.sync_all().map_err(e)?;
    drop(f);
    std::fs::rename(&tmp, file).map_err(e)
}

const LOG: &str = "log.jsonl";

/// A watch keeps at most this many changes, whatever the keep time. The oldest go first.
pub const MOST_EVENTS: usize = 5000;
/// And at most this much in pictures.
pub const MOST_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// One at a time at a watch's log of changes: the watch loop adds to it while the clean-up,
/// the window and the page for other devices take lines out of it.
static LOG_LOCK: Mutex<()> = Mutex::new(());

pub fn append_event(dir: &Path, event: &Event) -> Result<(), String> {
    let _one = LOG_LOCK.held();
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(LOG)).map_err(|e| e.to_string())?;
    let line = serde_json::to_string(event).map_err(|e| e.to_string())?;
    writeln!(f, "{line}").map_err(|e| e.to_string())
}

fn all_events(dir: &Path) -> Vec<Event> {
    let Ok(text) = std::fs::read_to_string(dir.join(LOG)) else { return Vec::new() };
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// Writes a log anew from these lines: into a file beside it first, which then takes its
/// place, so a crash or a full disk half way leaves the old log whole.
pub fn rewrite(file: &Path, lines: &[&str]) -> Result<(), String> {
    let e = |e: std::io::Error| e.to_string();
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(".tmp");
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    {
        // on the disk before it takes the old log's place, or a power cut could leave an empty one
        use std::io::Write as _;
        let mut new = private::create(Path::new(&tmp)).map_err(e)?;
        new.write_all(text.as_bytes()).map_err(e)?;
        new.sync_all().map_err(e)?;
    }
    std::fs::rename(&tmp, file).map_err(e)
}

/// Only a picture this app named itself, right in the watch's folder, is ever deleted.
fn own_picture(name: &str) -> bool {
    // exactly "<time>_before.png" or "<time>_after.png": no folder, no drive, nothing else
    let Some(time) = name.strip_suffix("_before.png").or_else(|| name.strip_suffix("_after.png")) else { return false };
    !time.is_empty() && time.bytes().all(|b| b.is_ascii_digit())
}

/// Is there a change of this time in the log of the watch in `dir`?
pub fn has_event(dir: &Path, time: i64) -> bool {
    let _one = LOG_LOCK.held();
    all_events(dir).iter().any(|e| e.time == time)
}

/// Takes the changes of these times out of the watch in `dir`: their lines in the log, their
/// before and after pictures, and what the log says their actions did. Says how many went.
/// The watch's small picture and what it compares the screen with are not touched.
pub fn delete_events(dir: &Path, times: &[i64]) -> Result<usize, String> {
    let gone: HashSet<i64> = times.iter().copied().collect();
    let removed = {
        let _one = LOG_LOCK.held();
        let text = match std::fs::read_to_string(dir.join(LOG)) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(e.to_string()),
        };
        let (mut keep, mut removed) = (Vec::new(), Vec::new());
        for line in text.lines() {
            match serde_json::from_str::<Event>(line) {
                Ok(e) if gone.contains(&e.time) => removed.push(e),
                _ => keep.push(line),
            }
        }
        if removed.is_empty() {
            return Ok(0);
        }
        rewrite(&dir.join(LOG), &keep)?;
        removed
    };
    for e in &removed {
        for name in [&e.before, &e.after] {
            if own_picture(name) {
                let _ = std::fs::remove_file(dir.join(name));
            }
        }
    }
    crate::trigger::forget(dir, &gone);
    Ok(removed.len())
}

/// Takes every change out of the watch in `dir`. Says how many went.
pub fn clear_events(dir: &Path) -> Result<usize, String> {
    let times: Vec<i64> = {
        let _one = LOG_LOCK.held();
        all_events(dir).iter().map(|e| e.time).collect()
    };
    delete_events(dir, &times)
}

/// The last `limit` lines of a file, newest first, read from its end: the window and the
/// page for other devices ask for the newest few all the time, and the file can be long.
pub fn last_lines(file: &Path, limit: usize) -> Vec<String> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    const BLOCK: u64 = 64 * 1024;
    let Ok(mut f) = std::fs::File::open(file) else { return Vec::new() };
    let Ok(mut at) = f.seek(SeekFrom::End(0)) else { return Vec::new() };
    let mut bytes: Vec<u8> = Vec::new();
    // one line more than asked for, so the first one kept is whole
    while at > 0 && bytes.iter().filter(|b| **b == b'\n').count() <= limit {
        let take = BLOCK.min(at);
        at -= take;
        let mut block = vec![0u8; take as usize];
        if f.seek(SeekFrom::Start(at)).is_err() || f.read_exact(&mut block).is_err() {
            return Vec::new();
        }
        block.extend_from_slice(&bytes);
        bytes = block;
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<&str> = text.lines().collect();
    if at > 0 && !lines.is_empty() {
        lines.remove(0); // cut somewhere in the middle
    }
    lines.into_iter().rev().filter(|l| !l.trim().is_empty()).take(limit).map(str::to_string).collect()
}

/// The newest `limit` changes of the watch in `dir`, newest first.
pub fn read_events(dir: &Path, limit: usize) -> Vec<Event> {
    last_lines(&dir.join(LOG), limit).iter().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// How many changes the watch in `dir` has in its log.
pub fn count_events(dir: &Path) -> usize {
    std::fs::read(dir.join(LOG)).map(|bytes| bytes.split(|b| *b == b'\n').filter(|l| !l.iter().all(u8::is_ascii_whitespace)).count()).unwrap_or(0)
}

/// One page of the changes of the watch in `dir`, newest first: at most `limit` of those
/// older than `before` (all, from the newest, when it is None), and whether older ones are left.
pub fn events_page(dir: &Path, before: Option<i64>, limit: usize) -> (Vec<Event>, bool) {
    let mut older = read_events(dir, usize::MAX).into_iter().filter(|e| before.is_none_or(|t| e.time < t));
    let page: Vec<Event> = older.by_ref().take(limit).collect();
    (page, older.next().is_some())
}

/// Removes changes older than `keep_days` from every watch folder under `folder`, with their
/// pictures, and the oldest ones of a watch that has more than `MOST_EVENTS` changes or more
/// than `MOST_BYTES` of pictures. Only files this app named in a log are deleted.
pub fn sweep(folder: &Path, keep_days: u32) {
    sweep_to(folder, keep_days, MOST_EVENTS, MOST_BYTES);
}

/// At most this many earlier folders are remembered; the one left longest ago goes first.
const MOST_OLD: usize = 8;

/// The pictures folder changed from `from` to `to`: `from` is remembered, so its changes
/// still go when their time is up. A folder that is in use again is none of the old ones.
pub fn left_folder(old: &mut Vec<String>, from: &str, to: &str) {
    old.retain(|f| f != from && f != to);
    if !from.is_empty() && from != to {
        old.push(from.to_string());
    }
    if old.len() > MOST_OLD {
        old.drain(..old.len() - MOST_OLD);
    }
}

/// Cleans the earlier pictures folders like the present one, and forgets each that holds no
/// change any more. One that cannot be read now (a drive that is away) is kept for later.
/// True when the list changed.
pub fn sweep_old(old: &mut Vec<String>, keep_days: u32) -> bool {
    let before = old.len();
    old.retain(|folder| {
        let folder = Path::new(folder);
        sweep(folder, keep_days);
        match std::fs::read_dir(folder) {
            Ok(dirs) => dirs.flatten().any(|d| !all_events(&d.path()).is_empty()),
            Err(e) => e.kind() != std::io::ErrorKind::NotFound || folder.parent().is_some_and(|p| !p.exists()),
        }
    });
    old.len() != before
}

fn sweep_to(folder: &Path, keep_days: u32, most_events: usize, most_bytes: u64) {
    let cutoff = now_ms() - keep_days as i64 * 86_400_000;
    let Ok(dirs) = std::fs::read_dir(folder) else { return };
    for dir in dirs.flatten().map(|d| d.path()).filter(|p| p.join(LOG).is_file()) {
        // nothing is added or taken out between reading the log and writing it back
        let _one = LOG_LOCK.held();
        let events = all_events(&dir);
        let size = |e: &Event| [&e.before, &e.after].iter().filter_map(|n| std::fs::metadata(dir.join(n)).ok()).map(|m| m.len()).sum::<u64>();
        // from the newest back: kept while young enough, few enough and small enough together
        let (mut kept, mut bytes) = (0, 0u64);
        for e in events.iter().rev() {
            bytes += size(e);
            if e.time < cutoff || kept == most_events || bytes > most_bytes {
                break;
            }
            kept += 1;
        }
        let (old, keep) = events.split_at(events.len() - kept);
        // the actions' log goes back as far as the changes do
        crate::trigger::sweep(&dir, keep.first().map_or(cutoff, |e| e.time.max(cutoff)).min(if old.is_empty() { cutoff } else { i64::MAX }));
        if old.is_empty() {
            continue;
        }
        for e in old {
            for name in [&e.before, &e.after] {
                if own_picture(name) {
                    let _ = std::fs::remove_file(dir.join(name));
                }
            }
        }
        let lines: Vec<String> = keep.iter().filter_map(|e| serde_json::to_string(e).ok()).collect();
        let _ = rewrite(&dir.join(LOG), &lines.iter().map(String::as_str).collect::<Vec<_>>());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn what_holds_secrets_is_for_the_user_alone_and_older_files_are_tightened_at_start() {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let open = |p: &Path, m: u32| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        let root = std::env::temp_dir().join(format!("region-watch-private-{}", now_ms()));
        let (dir, pictures) = (root.join("settings"), root.join("pictures"));
        let file = dir.join("config.json");
        let cfg = load_config(&file, &pictures.to_string_lossy()).0;

        // made new: the folder, the settings and what a log is rewritten into
        save_config(&file, &cfg).unwrap();
        assert_eq!((mode(&dir), mode(&file)), (0o700, 0o600));
        let log = pictures.join("w1").join("triggers.jsonl");
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        writeln!(private::append(&log).unwrap(), "one").unwrap();
        assert_eq!(mode(&log), 0o600);
        rewrite(&log, &["one", "two"]).unwrap();
        assert_eq!((mode(&log), std::fs::read_to_string(&log).unwrap().as_str()), (0o600, "one\ntwo\n"));

        // as an earlier version left them: readable by everybody
        open(&dir, 0o755);
        for name in ["config.json", "push-key.json", "push-browsers.json"] {
            std::fs::write(dir.join(name), std::fs::read(&file).unwrap()).unwrap();
            open(&dir.join(name), 0o644);
        }
        open(&log, 0o644);
        std::fs::write(pictures.join("w1").join("1_after.png"), b"png").unwrap();
        open(&pictures.join("w1").join("1_after.png"), 0o644);
        private::at_start(&file, &pictures, &["w1".to_string(), "gone".to_string()]);
        assert_eq!(mode(&dir), 0o700);
        for name in ["config.json", "push-key.json", "push-browsers.json"] {
            assert_eq!(mode(&dir.join(name)), 0o600, "{name}");
        }
        assert_eq!(mode(&log), 0o600);
        assert_eq!(mode(&pictures.join("w1").join("1_after.png")), 0o644, "pictures are left as they are");
        // and a save over an open file tightens it too
        open(&file, 0o644);
        open(&dir, 0o755);
        save_config(&file, &cfg).unwrap();
        assert_eq!((mode(&dir), mode(&file)), (0o700, 0o600));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_settings_folder_and_a_settings_file_set_aside_are_tightened_too() {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let open = |p: &Path, m: u32| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        let root = temp("private-link");
        let (real, link) = (root.join("elsewhere"), root.join("settings"));
        std::fs::create_dir_all(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let file = link.join("config.json");
        // an earlier version's leftovers, readable by everybody, one of them set aside before
        let old = real.join("config.json.bad-123");
        for p in [&file, &old] {
            std::fs::write(p, b"not json, but with a key in it").unwrap();
            open(p, 0o644);
        }
        open(&real, 0o755);
        private::at_start(&file, &root.join("pictures"), &[]);
        assert_eq!(mode(&real), 0o700, "the folder the link names");
        assert_eq!(mode(&old), 0o600, "a settings file set aside earlier");
        // the unreadable settings file is set aside now: the copy is for the user alone
        open(&file, 0o644);
        let loaded = load_config(&file, "pictures");
        assert!(loaded.1.is_some_and(|n| n.contains("were not deleted")));
        let aside: Vec<_> = std::fs::read_dir(&real).unwrap().flatten().map(|e| e.path()).filter(|p| p != &old).collect();
        assert_eq!(aside.len(), 1, "{aside:?}");
        assert_eq!(mode(&aside[0]), 0o600);
        std::fs::remove_dir_all(root).unwrap();
    }

    fn event(time: i64) -> Event {
        Event { time, watch: "w1".into(), name: "Build status".into(), percent: 4.5, before: format!("{time}_before.png"), after: format!("{time}_after.png"), bbox: Some([1, 2, 3, 4]), w: 10, h: 10, notified: true, quiet: false, skipped: None }
    }

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("region-watch-test-{name}-{}", now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A watch folder with changes at these times, each with its two pictures, and a small picture.
    fn watch_with(name: &str, times: &[i64]) -> std::path::PathBuf {
        let dir = temp(name);
        for t in times {
            let e = event(*t);
            append_event(&dir, &e).unwrap();
            std::fs::write(dir.join(&e.before), b"before").unwrap();
            std::fs::write(dir.join(&e.after), b"after").unwrap();
        }
        std::fs::write(dir.join("thumb.png"), b"thumb").unwrap();
        dir
    }

    fn done(change: i64) -> crate::trigger::Done {
        crate::trigger::Done { time: change + 5, change, word: "web".into(), label: "example.com".into(), ok: true, result: "200".into(), ms: 12, test: false }
    }

    #[test]
    fn deleting_a_change_takes_its_line_its_pictures_and_its_actions_and_nothing_else() {
        let dir = watch_with("delete", &[10, 20, 30]);
        for t in [10, 20, 30] {
            crate::trigger::append(&dir, &done(t));
        }
        assert_eq!(delete_events(&dir, &[30]), Ok(1), "the newest one");
        assert_eq!(read_events(&dir, 9).iter().map(|e| e.time).collect::<Vec<_>>(), vec![20, 10]);
        assert!(!dir.join("30_before.png").exists() && !dir.join("30_after.png").exists());
        assert!(dir.join("20_before.png").exists() && dir.join("10_after.png").exists());
        assert_eq!(std::fs::read(dir.join("thumb.png")).unwrap(), b"thumb", "the watch's small picture stays");
        assert_eq!(crate::trigger::read(&dir, 9).iter().map(|d| d.change).collect::<Vec<_>>(), vec![20, 10]);
        assert!(has_event(&dir, 20) && !has_event(&dir, 30));

        assert_eq!(delete_events(&dir, &[30, 99]), Ok(0), "what is not there is not an error");
        assert_eq!(delete_events(&dir, &[10, 20]), Ok(2), "several at once");
        assert!(read_events(&dir, 9).is_empty());
        assert_eq!(std::fs::read_dir(&dir).unwrap().flatten().filter(|f| f.file_name() != "thumb.png" && f.file_name() != LOG && f.file_name() != "triggers.jsonl").count(), 0, "no picture and no half-written file is left");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn clearing_a_watch_takes_every_change() {
        let dir = watch_with("clear", &[1, 2, 3, 4]);
        assert_eq!(clear_events(&dir), Ok(4));
        assert!(read_events(&dir, 9).is_empty());
        assert_eq!(std::fs::read_dir(&dir).unwrap().flatten().filter(|f| f.file_name().to_string_lossy().ends_with(".png")).count(), 1, "only the small picture");
        assert_eq!(clear_events(&temp("clear-none")), Ok(0), "a watch without a log");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_line_that_names_a_picture_elsewhere_deletes_nothing_there() {
        let root = temp("delete-outside");
        let dir = root.join("w1");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(root.join("other.png"), b"keep").unwrap();
        let mut e = event(7);
        e.before = "../other.png".into();
        e.after = "settings.json".into();
        std::fs::write(dir.join("settings.json"), b"keep").unwrap();
        append_event(&dir, &e).unwrap();
        assert_eq!(delete_events(&dir, &[7]), Ok(1));
        assert!(root.join("other.png").exists() && dir.join("settings.json").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn changes_recorded_while_others_are_deleted_are_all_kept_once() {
        let old: Vec<i64> = (1..=200).collect();
        let dir = watch_with("delete-race", &old);
        let adding = {
            let dir = dir.clone();
            std::thread::spawn(move || {
                for t in 1001..=1200 {
                    append_event(&dir, &event(t)).unwrap();
                }
            })
        };
        let sweeping = {
            let root = dir.parent().unwrap().to_path_buf();
            std::thread::spawn(move || {
                for _ in 0..20 {
                    sweep_to(&root, 100_000, MOST_EVENTS, MOST_BYTES);
                }
            })
        };
        for t in &old {
            assert_eq!(delete_events(&dir, &[*t]), Ok(1));
        }
        adding.join().unwrap();
        sweeping.join().unwrap();
        let mut left: Vec<i64> = read_events(&dir, 9999).iter().map(|e| e.time).collect();
        left.reverse();
        assert_eq!(left, (1001..=1200).collect::<Vec<i64>>(), "every new change once, in order, and none of the deleted ones");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn events_come_back_newest_first() {
        let dir = temp("order");
        for t in [1, 2, 3] {
            append_event(&dir, &event(t)).unwrap();
        }
        let got = read_events(&dir, 2);
        assert_eq!(got.iter().map(|e| e.time).collect::<Vec<_>>(), vec![3, 2]);
        assert_eq!(got[0], event(3));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sweep_drops_old_changes_and_their_pictures_only() {
        let root = temp("sweep");
        let dir = root.join("w1");
        std::fs::create_dir_all(&dir).unwrap();
        let old = event(now_ms() - 10 * 86_400_000);
        let new = event(now_ms());
        for e in [&old, &new] {
            append_event(&dir, e).unwrap();
            std::fs::write(dir.join(&e.before), b"x").unwrap();
            std::fs::write(dir.join(&e.after), b"x").unwrap();
        }
        std::fs::write(dir.join("notes.txt"), b"mine").unwrap();
        sweep(&root, 7);
        assert_eq!(read_events(&dir, 10), vec![new.clone()]);
        assert!(!dir.join(&old.before).exists() && !dir.join(&old.after).exists());
        assert!(dir.join(&new.before).exists() && dir.join("notes.txt").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_folder_the_pictures_left_is_still_cleaned_and_then_forgotten() {
        let (root, now) = (temp("old-folder"), temp("new-folder"));
        let dir = root.join("w1");
        std::fs::create_dir_all(&dir).unwrap();
        let old = event(now_ms() - 10 * 86_400_000);
        let new = event(now_ms());
        for e in [&old, &new] {
            append_event(&dir, e).unwrap();
            std::fs::write(dir.join(&e.before), b"x").unwrap();
            std::fs::write(dir.join(&e.after), b"x").unwrap();
        }
        std::fs::write(dir.join("notes.txt"), b"mine").unwrap();
        std::fs::write(root.join("holiday.png"), b"mine").unwrap();
        let (from, to) = (root.to_string_lossy().to_string(), now.to_string_lossy().to_string());
        let mut list = Vec::new();
        left_folder(&mut list, &from, &to);
        assert_eq!(list, vec![from.clone()]);
        // its old change goes by the keep time; the young one keeps it on the list
        assert!(!sweep_old(&mut list, 7));
        assert_eq!(read_events(&dir, 10), vec![new.clone()]);
        assert!(!dir.join(&old.before).exists() && !dir.join(&old.after).exists());
        assert!(dir.join(&new.before).exists());
        // nothing left of the app's: forgotten, and what the app did not name is untouched
        assert!(sweep_old(&mut list, 0) || { std::thread::sleep(std::time::Duration::from_millis(5)); sweep_old(&mut list, 0) });
        assert!(list.is_empty());
        assert!(!dir.join(&new.before).exists() && dir.join("notes.txt").exists() && root.join("holiday.png").exists());
        // settings without the list read as before, and an empty list is not written
        let plain = serde_json::from_str::<Settings>(r#"{"keepInTray":true,"notifications":true,"keepDays":7}"#).unwrap();
        assert!(plain.old_folders.is_empty());
        assert!(!serde_json::to_string(&plain).unwrap().contains("oldFolders"));
        std::fs::remove_dir_all(root).unwrap();
        let _ = std::fs::remove_dir_all(now);
    }

    #[test]
    fn the_list_of_earlier_folders_stays_short_and_true() {
        let mut list = Vec::new();
        left_folder(&mut list, "", "a");
        left_folder(&mut list, "a", "a");
        assert!(list.is_empty(), "no folder yet, or the same one picked again");
        left_folder(&mut list, "a", "b");
        left_folder(&mut list, "b", "c");
        assert_eq!(list, ["a", "b"]);
        left_folder(&mut list, "c", "a");
        assert_eq!(list, ["b", "c"], "in use again: not an old one");
        for n in 0..20 {
            left_folder(&mut list, &format!("f{n}"), "x");
        }
        assert_eq!(list.len(), MOST_OLD);
        assert_eq!(list.last().unwrap(), "f19");
        // a folder that is gone is forgotten; one whose drive is away is kept
        let gone = temp("gone");
        let mut list = vec![gone.join("was-here").to_string_lossy().to_string(), gone.join("no-drive").join("pictures").to_string_lossy().to_string()];
        std::fs::create_dir_all(&gone).unwrap();
        assert!(sweep_old(&mut list, 7));
        assert_eq!(list.len(), 1);
        assert!(list[0].contains("no-drive"));
        std::fs::remove_dir_all(gone).unwrap();
    }

    #[test]
    fn a_watch_saved_before_window_watches_still_loads() {
        let old = r#"{"id":"w1","name":"Chart","x":1,"y":2,"w":30,"h":40,"intervalMs":2000,"threshold":1.5,"ignoreFaint":true,"quietS":30,"notify":true,"enabled":true}"#;
        assert_eq!(serde_json::from_str::<Watch>(old).unwrap().window, None);
    }

    #[test]
    fn settings_saved_before_the_updater_look_for_updates() {
        let old = r#"{"keepInTray":true,"notifications":true,"keepDays":7}"#;
        assert!(serde_json::from_str::<Settings>(old).unwrap().updates);
    }

    #[test]
    fn settings_survive_a_save_and_load() {
        let root = temp("config");
        let file = root.join("config.json");
        let (mut cfg, notice, can_save) = load_config(&file, "D:/pictures");
        assert_eq!((notice, can_save), (None, true), "no file yet is not a problem");
        assert_eq!(cfg.settings.folder, "D:/pictures");
        cfg.watches.push(Watch { id: "w1".into(), name: "Price chart".into(), x: -100, y: 5, w: 300, h: 200, interval_ms: 2000, threshold: 1.5, ignore_faint: true, quiet_s: 30, notify: true, enabled: true, window: None, trigger: Default::default() });
        let target = WindowTarget { app: "Notepad".into(), title: "notes.txt".into(), area: Some([0.5, 0.0, 0.5, 0.25]) };
        cfg.watches.push(Watch { id: "w2".into(), window: Some(target.clone()), ..cfg.watches[0].clone() });
        save_config(&file, &cfg).unwrap();
        let (back, notice, _) = load_config(&file, "elsewhere");
        assert_eq!(notice, None);
        assert_eq!(back.watches[0].x, -100);
        assert_eq!(back.watches[0].window, None);
        assert_eq!(back.watches[1].window, Some(target));
        assert_eq!(back.settings.folder, "D:/pictures");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_settings_file_that_cannot_be_read_is_set_aside_not_replaced() {
        let root = temp("bad");
        let file = root.join("config.json");
        // as a newer version would write it: an action of a kind this version does not know
        let newer = r#"{"watches":[{"id":"w1","name":"Chart","x":1,"y":2,"w":30,"h":40,"intervalMs":2000,"threshold":1.5,"ignoreFaint":true,"quietS":30,"notify":true,"trigger":{"actions":[{"kind":"sound","file":"ding.wav"}]}}],"settings":{"keepInTray":true,"notifications":true,"keepDays":7}}"#;
        std::fs::write(&file, newer).unwrap();
        let (cfg, notice, can_save) = load_config(&file, "D:/pictures");
        assert!(cfg.watches.is_empty() && can_save);
        assert!(!file.exists(), "the file that could not be read is out of the way of the next save");
        let aside: Vec<_> = std::fs::read_dir(&root).unwrap().flatten().map(|f| f.path()).filter(|p| p.to_string_lossy().contains("config.json.bad-")).collect();
        assert_eq!(aside.len(), 1);
        assert_eq!(std::fs::read_to_string(&aside[0]).unwrap(), newer, "kept as it was");
        assert!(notice.unwrap().contains(&aside[0].display().to_string()), "and the window is told where");
        save_config(&file, &cfg).unwrap();
        assert_eq!(std::fs::read_to_string(&aside[0]).unwrap(), newer);
        assert_eq!(load_config(&file, "D:/pictures").1, None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn numbers_edited_by_hand_are_brought_back_into_range_on_load() {
        let root = temp("clamp");
        let file = root.join("config.json");
        let wild = r#"{"watches":[{"id":"w1","name":"Chart","x":1,"y":2,"w":30,"h":40,"intervalMs":18446744073709551615,"threshold":-5,"ignoreFaint":true,"quietS":18446744073709551615,"notify":true,"window":{"app":"Notepad","title":"x","area":[5.0,-1.0,9.0,0.0]},"trigger":{"holdS":18446744073709551615}},{"id":"w2","name":"Fast","x":1,"y":2,"w":30,"h":40,"intervalMs":0,"threshold":1000,"ignoreFaint":true,"quietS":0,"notify":true}],"settings":{"keepInTray":true,"notifications":true,"keepDays":0}}"#;
        std::fs::write(&file, wild).unwrap();
        let (cfg, notice, _) = load_config(&file, "D:/pictures");
        assert_eq!(notice, None);
        let w = &cfg.watches[0];
        assert_eq!((w.interval_ms, w.threshold, w.quiet_s, w.trigger.hold_s), (3_600_000, 0.1, 86_400, 3600));
        assert_eq!(w.window.as_ref().unwrap().area, Some([0.99, 0.0, 0.01, 0.01]));
        assert_eq!((cfg.watches[1].interval_ms, cfg.watches[1].threshold), (250, 100.0));
        assert_eq!(cfg.settings.keep_days, 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_newest_lines_are_read_from_the_end_of_a_long_file() {
        let dir = temp("tail");
        assert!(read_events(&dir, 3).is_empty(), "no file");
        for t in 1..=3000 {
            append_event(&dir, &event(t)).unwrap();
        }
        assert!(std::fs::metadata(dir.join(LOG)).unwrap().len() > 3 * 64 * 1024, "longer than a few blocks");
        assert_eq!(read_events(&dir, 3).iter().map(|e| e.time).collect::<Vec<_>>(), vec![3000, 2999, 2998]);
        let many = read_events(&dir, 2500);
        assert_eq!((many.len(), many[0].time, many[2499].time), (2500, 3000, 501));
        assert_eq!(read_events(&dir, 9999).len(), 3000);
        assert_eq!(read_events(&dir, 9999), { let mut all = all_events(&dir); all.reverse(); all });
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_watch_keeps_only_so_many_changes_and_so_much_in_pictures() {
        let root = temp("cap");
        let dir = root.join("w1");
        std::fs::create_dir_all(&dir).unwrap();
        let now = now_ms();
        for i in 0..10 {
            let e = event(now - 10 + i);
            append_event(&dir, &e).unwrap();
            std::fs::write(dir.join(&e.before), [0u8; 100]).unwrap();
            std::fs::write(dir.join(&e.after), [0u8; 100]).unwrap();
            crate::trigger::append(&dir, &crate::trigger::Done { time: e.time, change: e.time, word: "Command".into(), label: "x".into(), ok: true, result: "ok".into(), ms: 1, test: false });
        }
        let pictures = |dir: &Path| std::fs::read_dir(dir).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "png")).count();
        sweep_to(&root, 7, 100, 1_000_000);
        assert_eq!((read_events(&dir, 99).len(), pictures(&dir)), (10, 20), "under both limits nothing goes");
        sweep_to(&root, 7, 6, 1_000_000);
        let left = read_events(&dir, 99);
        assert_eq!((left.len(), left[0].time, left[5].time, pictures(&dir)), (6, now - 1, now - 6, 12), "the newest six stay");
        assert_eq!(crate::trigger::read(&dir, 99).len(), 6, "and what their actions did");
        sweep_to(&root, 7, 100, 500);
        assert_eq!((read_events(&dir, 99).len(), pictures(&dir)), (2, 4), "two changes are 400 bytes of pictures, three would be 600");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_settings_file_that_cannot_be_opened_is_left_alone_and_nothing_is_saved_over_it() {
        let root = temp("locked");
        // something that is there and cannot be read as a file: the same kind of error as a
        // file another program holds, and one that works on every system
        let file = root.join("config.json");
        std::fs::create_dir_all(file.join("inside")).unwrap();
        let loaded = load(&file, "D:/pictures", std::time::Duration::from_millis(1));
        assert!(loaded.config.watches.is_empty());
        assert!(!loaded.can_save, "what the file holds was never seen, so it must not be replaced");
        assert!(loaded.notice.unwrap().contains("could not be opened"));
        assert!(file.join("inside").is_dir(), "left exactly as it was, not set aside");
        assert!(!std::fs::read_dir(&root).unwrap().flatten().any(|f| f.file_name().to_string_lossy().contains("bad-")));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_the_two_pictures_of_a_change_count_as_its_own() {
        for good in ["1796882770301_before.png", "1_after.png"] {
            assert!(own_picture(good), "{good}");
        }
        for bad in ["C:x_before.png", "C:1_before.png", "../1_before.png", "a/1_after.png", "a\\1_after.png", "_before.png", "1_before.png.exe", "thumb.png", "1_during.png", "1_before.PNG", " 1_before.png", "-1_after.png"] {
            assert!(!own_picture(bad), "{bad}");
        }
    }

    #[test]
    fn a_watch_far_off_any_screen_is_brought_back_into_range() {
        let text = r#"{"name":"n","x":2147483647,"y":-2147483648,"w":4294967295,"h":4294967295,"intervalMs":2000,"threshold":1.5,"ignoreFaint":true,"quietS":30,"notify":true}"#;
        let mut w: Watch = serde_json::from_str(text).unwrap();
        w.tidy();
        assert_eq!((w.x, w.y, w.w, w.h), (PLACE_MAX, -PLACE_MAX, SIZE_MAX, SIZE_MAX));
        // the sums the outline and the picker make stay inside an i32
        assert!(w.x.checked_add(w.w as i32).and_then(|v| v.checked_add(1000)).is_some());
    }

}
