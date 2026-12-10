//! What is kept on disk: the settings file, and one folder per watch with its pictures and a log.

use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};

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

/// The window a watch follows. Window ids do not outlive the window, so it is found
/// again by the app's name and the window's title.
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
}

fn yes() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Config {
    pub watches: Vec<Watch>,
    pub settings: Settings,
}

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

pub fn load_config(file: &Path, default_folder: &str) -> Config {
    let mut cfg = std::fs::read_to_string(file).ok().and_then(|s| serde_json::from_str::<Config>(&s).ok()).unwrap_or(Config {
        watches: Vec::new(),
        settings: Settings { autostart: false, keep_in_tray: true, notifications: true, keep_days: 7, folder: String::new(), remote: false, updates: true },
    });
    if cfg.settings.folder.is_empty() {
        cfg.settings.folder = default_folder.to_string();
    }
    cfg
}

pub fn save_config(file: &Path, cfg: &Config) -> Result<(), String> {
    let e = |e: std::io::Error| format!("Could not save the settings: {e}");
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(e)?;
    }
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(cfg).map_err(|e| e.to_string())?).map_err(e)?;
    std::fs::rename(&tmp, file).map_err(e)
}

const LOG: &str = "log.jsonl";

pub fn append_event(dir: &Path, event: &Event) -> Result<(), String> {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(LOG)).map_err(|e| e.to_string())?;
    let line = serde_json::to_string(event).map_err(|e| e.to_string())?;
    writeln!(f, "{line}").map_err(|e| e.to_string())
}

fn all_events(dir: &Path) -> Vec<Event> {
    let Ok(text) = std::fs::read_to_string(dir.join(LOG)) else { return Vec::new() };
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// The newest `limit` changes of the watch in `dir`, newest first.
pub fn read_events(dir: &Path, limit: usize) -> Vec<Event> {
    let mut events = all_events(dir);
    events.reverse();
    events.truncate(limit);
    events
}

/// Removes changes older than `keep_days` from every watch folder under `folder`, with their
/// pictures. Only files this app named in a log are deleted.
pub fn sweep(folder: &Path, keep_days: u32) {
    let cutoff = now_ms() - keep_days as i64 * 86_400_000;
    let Ok(dirs) = std::fs::read_dir(folder) else { return };
    for dir in dirs.flatten().map(|d| d.path()).filter(|p| p.join(LOG).is_file()) {
        crate::trigger::sweep(&dir, cutoff);
        let events = all_events(&dir);
        let (keep, old): (Vec<_>, Vec<_>) = events.into_iter().partition(|e| e.time >= cutoff);
        if old.is_empty() {
            continue;
        }
        for e in &old {
            for name in [&e.before, &e.after] {
                if name.ends_with(".png") && !name.contains(['/', '\\']) {
                    let _ = std::fs::remove_file(dir.join(name));
                }
            }
        }
        let text: String = keep.iter().filter_map(|e| serde_json::to_string(e).ok()).map(|l| l + "\n").collect();
        let _ = std::fs::write(dir.join(LOG), text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(time: i64) -> Event {
        Event { time, watch: "w1".into(), name: "Build status".into(), percent: 4.5, before: format!("{time}_before.png"), after: format!("{time}_after.png"), bbox: Some([1, 2, 3, 4]), w: 10, h: 10, notified: true, quiet: false, skipped: None }
    }

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("region-watch-test-{name}-{}", now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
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
        let mut cfg = load_config(&file, "D:/pictures");
        assert_eq!(cfg.settings.folder, "D:/pictures");
        cfg.watches.push(Watch { id: "w1".into(), name: "Price chart".into(), x: -100, y: 5, w: 300, h: 200, interval_ms: 2000, threshold: 1.5, ignore_faint: true, quiet_s: 30, notify: true, enabled: true, window: None, trigger: Default::default() });
        let target = WindowTarget { app: "Notepad".into(), title: "notes.txt".into(), area: Some([0.5, 0.0, 0.5, 0.25]) };
        cfg.watches.push(Watch { id: "w2".into(), window: Some(target.clone()), ..cfg.watches[0].clone() });
        save_config(&file, &cfg).unwrap();
        let back = load_config(&file, "elsewhere");
        assert_eq!(back.watches[0].x, -100);
        assert_eq!(back.watches[0].window, None);
        assert_eq!(back.watches[1].window, Some(target));
        assert_eq!(back.settings.folder, "D:/pictures");
        std::fs::remove_dir_all(root).unwrap();
    }
}
