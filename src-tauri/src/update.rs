//! Looks for a newer Region Watch among the GitHub releases and installs it when the user says so.
//!
//! The address and the public key are in `tauri.conf.json`. An update file is only installed when
//! its signature matches that key, so nobody else can hand the app an update. Nothing is ever
//! installed without the user pressing the button.
//!
//! "Update now" downloads inside the app and shows how far it is; then the new version is put
//! in place and the app starts again by itself. How that looks on each system:
//! - Windows: the installer runs without a window of its own (`installMode: quiet` in
//!   `tauri.conf.json`); the app has to close while its file is replaced, and the installer
//!   starts it again.
//! - macOS and an AppImage: the app is replaced in place, then starts again.
//! - A .deb: the system asks for the password of an administrator (that is the system's own
//!   window, and stays), then the app starts again.

use crate::Held as _;
use std::sync::Mutex;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt as _};

/// Shown when the check itself fails: offline, GitHub not reachable, or no release published yet.
pub const UNREACHABLE: &str = "Could not check for updates. Is this computer online?";

/// Shown when the release has no file for this kind of computer (an Intel Mac, for now).
pub const NOT_FOR_THIS: &str = "The newest release has no update for this kind of computer. Download it from the releases page instead.";

/// The first look after the app starts, so starting stays quick.
const FIRST: Duration = Duration::from_secs(30);
/// Then this often while the app keeps running.
const AGAIN: Duration = Duration::from_secs(6 * 60 * 60);
/// How long the question "is there something newer?" may take.
const ASK: Duration = Duration::from_secs(20);
/// How long the download may take. The file is a few megabytes.
const FETCH: Duration = Duration::from_secs(10 * 60);

/// How far "Update now" is. For the window, as it is.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Step {
    /// "downloading", "installing" or "restarting".
    pub stage: &'static str,
    /// Bytes that have come, and how many there will be when the server said so.
    pub done: u64,
    pub total: Option<u64>,
    /// The line under the bar.
    pub text: String,
}

/// The step "Update now" is at; None when no update is being installed.
#[derive(Default)]
pub struct Progress(Mutex<Option<Step>>);

impl Progress {
    pub fn now(&self) -> Option<Step> {
        self.0.held().clone()
    }
}

/// A size as the line under the bar says it: megabytes with one place.
fn megabytes(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1_048_576.0)
}

pub fn downloading(done: u64, total: Option<u64>) -> Step {
    let text = match total.filter(|t| *t > 0) {
        // a server that sends more than it said is not shown as more than all
        Some(total) => format!("Downloading {} of {} MB", megabytes(done.min(total)), megabytes(total)),
        None => format!("Downloading {} MB", megabytes(done)),
    };
    Step { stage: "downloading", done, total: total.filter(|t| *t > 0), text }
}

/// What "Installing" means here: `system` as in `std::env::consts::OS`, `package` true for
/// an installed .deb or .rpm, which the system only replaces with an administrator's password.
pub fn installing(system: &str, package: bool, done: u64) -> Step {
    let text = match (system, package) {
        ("windows", _) => "Installing… Region Watch closes for a moment and opens again by itself.",
        ("linux", true) => "Installing… The system asks for an administrator's password.",
        _ => "Installing…",
    };
    Step { stage: "installing", done, total: Some(done), text: text.into() }
}

pub fn restarting(done: u64) -> Step {
    Step { stage: "restarting", done, total: Some(done), text: "Restarting…".into() }
}

fn show(app: &AppHandle, step: Option<Step>) {
    *app.state::<Progress>().0.held() = step.clone();
    let _ = app.emit("updating", step);
}

/// Beside the settings while an update is being installed: the version it was started from.
/// The next start reads it, to say what happened and to come up with its window open.
const MARK: &str = "updating-from";

/// Read once at the start. What to tell the user about an update that was started before
/// this start, when there was one: (the sentence, whether it worked).
pub fn after_restart(dir: &std::path::Path, version: &str) -> Option<(String, bool)> {
    let file = dir.join(MARK);
    let from = std::fs::read_to_string(&file).ok()?;
    let _ = std::fs::remove_file(&file);
    Some(outcome(from.trim(), version))
}

fn outcome(from: &str, version: &str) -> (String, bool) {
    if from == version {
        (format!("The update was not installed: this is still version {version}. Try \"Update now\" again, or download the new version from the project page."), false)
    } else {
        (format!("Region Watch was updated to version {version}."), true)
    }
}

/// What the start after an update has to say, until the user has read it.
#[derive(Default)]
pub struct Outcome(pub Mutex<Option<(String, bool)>>);

/// The newer version that was found and not installed yet.
#[derive(Default)]
pub struct Found(Mutex<Option<Update>>);

impl Found {
    pub fn version(&self) -> Option<String> {
        self.0.held().as_ref().map(|u| u.version.clone())
    }
}

/// Asks GitHub. `Ok(None)` means this is the newest version.
pub async fn check(app: &AppHandle) -> Result<Option<String>, String> {
    let asked = async { app.updater_builder().timeout(ASK).build()?.check().await };
    let mut update = asked.await.map_err(|e| said(&e).to_string())?;
    if let Some(u) = update.as_mut() {
        u.timeout = Some(FETCH);
    }
    let version = update.as_ref().map(|u| u.version.clone());
    *app.state::<Found>().0.held() = update;
    let _ = app.emit("state", ());
    Ok(version)
}

/// What to tell the user when the question failed.
fn said(e: &tauri_plugin_updater::Error) -> &'static str {
    use tauri_plugin_updater::Error;
    match e {
        Error::TargetNotFound(_) | Error::TargetsNotFound(_) => NOT_FOR_THIS,
        _ => UNREACHABLE,
    }
}

/// Downloads the version that was found, checks its signature, installs it and starts it,
/// telling the window how far it is. On Windows the installer takes over and this never
/// returns. `dir` is the settings folder. One at a time: a second press while it runs is
/// answered at once.
pub async fn install(app: &AppHandle, dir: &std::path::Path) -> Result<(), String> {
    let update = app.state::<Found>().0.held().clone().ok_or("There is no update to install.")?;
    {
        let progress = app.state::<Progress>();
        let mut now = progress.0.held();
        if now.is_some() {
            return Err("The update is already being installed.".into());
        }
        *now = Some(downloading(0, None));
    }
    let _ = app.emit("updating", downloading(0, None));
    let done = work(app, dir, update).await;
    // only reached when it failed, or when the app could not start itself again
    let _ = std::fs::remove_file(dir.join(MARK));
    show(app, None);
    done
}

async fn work(app: &AppHandle, dir: &std::path::Path, update: Update) -> Result<(), String> {
    let failed = |e: tauri_plugin_updater::Error| format!("The update could not be installed: {e}");
    let (mut done, mut told) = (0u64, std::time::Instant::now());
    let bytes = update
        .download(
            |chunk, total| {
                done += chunk as u64;
                // a few times a second is plenty for a bar
                if told.elapsed() >= Duration::from_millis(100) {
                    told = std::time::Instant::now();
                    show(app, Some(downloading(done, total)));
                }
            },
            || {},
        )
        .await
        .map_err(failed)?;
    let size = bytes.len() as u64;
    let package = cfg!(target_os = "linux") && std::env::var_os("APPIMAGE").is_none();
    show(app, Some(installing(std::env::consts::OS, package, size)));
    // long enough to be read: on Windows the window is gone the moment the installer starts
    tokio_sleep(Duration::from_millis(700)).await;
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join(MARK), app.package_info().version.to_string());
    // the system's password question may stay open for minutes: not on the thread that draws
    tauri::async_runtime::spawn_blocking(move || update.install(bytes)).await.map_err(|e| format!("The update could not be installed: {e}"))?.map_err(failed)?;
    show(app, Some(restarting(size)));
    tokio_sleep(Duration::from_millis(500)).await;
    app.restart()
}

async fn tokio_sleep(time: Duration) {
    let _ = tauri::async_runtime::spawn_blocking(move || std::thread::sleep(time)).await;
}

/// Looks now and then for as long as the app runs, and says so once per new version.
/// A failed look is silent: the next one comes by itself.
/// The notification follows "Desktop notifications" in Settings (`notifies`); the window
/// shows the new version either way.
pub fn watch(app: AppHandle, wanted: impl Fn() -> bool + Send + 'static, notifies: impl Fn() -> bool + Send + 'static) {
    std::thread::spawn(move || {
        let mut told = None;
        std::thread::sleep(FIRST);
        loop {
            if wanted() {
                if let Ok(Some(version)) = tauri::async_runtime::block_on(check(&app)) {
                    if tell(&mut told, &version, notifies()) {
                        let body = format!("Version {version} is available. Nothing is downloaded until you press Update now in Region Watch.");
                        crate::notify(&app, "Region Watch update", &body);
                    }
                }
            }
            std::thread::sleep(AGAIN);
        }
    });
}

/// Is this version to be said now? Once per version, and not while notifications are off:
/// then it is not counted as said either, so switching them on later still brings it.
fn tell(told: &mut Option<String>, version: &str, notifies: bool) -> bool {
    if !notifies || told.as_deref() == Some(version) {
        return false;
    }
    *told = Some(version.to_string());
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_under_the_bar_says_how_far_it_is() {
        let mb = 1_048_576;
        let step = downloading(2 * mb + mb / 10, Some(3 * mb + mb / 2));
        assert_eq!((step.stage, step.text.as_str(), step.done, step.total), ("downloading", "Downloading 2.1 of 3.5 MB", 2 * mb + mb / 10, Some(3 * mb + mb / 2)));
        assert_eq!(downloading(0, Some(3_646_393)).text, "Downloading 0.0 of 3.5 MB");
        assert_eq!(downloading(3_646_393, Some(3_646_393)).text, "Downloading 3.5 of 3.5 MB");
        // the server did not say how much: no "of", and no total for the bar, which then only moves
        for unknown in [None, Some(0)] {
            let step = downloading(5 * mb, unknown);
            assert_eq!((step.text.as_str(), step.total), ("Downloading 5.0 MB", None));
        }
        assert_eq!(downloading(9 * mb, Some(4 * mb)).text, "Downloading 4.0 of 4.0 MB", "never more than all");
        // what comes next is said as it is on each system
        assert!(installing("windows", false, 7).text.starts_with("Installing… Region Watch closes"));
        assert_eq!(installing("macos", false, 7).text, "Installing…");
        assert_eq!(installing("linux", false, 7).text, "Installing…", "an AppImage is replaced in place");
        assert!(installing("linux", true, 7).text.contains("password"), "a .deb needs the system's question");
        assert_eq!((installing("macos", false, 7).done, installing("macos", false, 7).total), (7, Some(7)), "the bar is full");
        assert_eq!((restarting(7).stage, restarting(7).text.as_str()), ("restarting", "Restarting…"));
    }

    #[test]
    fn the_start_after_an_update_says_how_it_went_once() {
        let dir = std::env::temp_dir().join(format!("region-watch-update-{}", crate::store::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(after_restart(&dir, "0.6.1"), None, "a start like any other");
        std::fs::write(dir.join(MARK), "0.6.0\n").unwrap();
        assert_eq!(after_restart(&dir, "0.6.1"), Some(("Region Watch was updated to version 0.6.1.".into(), true)));
        assert_eq!(after_restart(&dir, "0.6.1"), None, "said once");
        // the installer did not do it: the old version started again
        std::fs::write(dir.join(MARK), "0.6.0").unwrap();
        let (said, worked) = after_restart(&dir, "0.6.0").unwrap();
        assert!(!worked && said.starts_with("The update was not installed: this is still version 0.6.0."), "{said}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_update_notification_follows_the_notifications_setting() {
        let mut told = None;
        assert!(!tell(&mut told, "0.6.1", false), "notifications are off: nothing is shown");
        assert_eq!(told, None);
        assert!(tell(&mut told, "0.6.1", true), "switched on later: said then");
        assert!(!tell(&mut told, "0.6.1", true), "once per version");
        assert!(!tell(&mut told, "0.6.2", false));
        assert!(tell(&mut told, "0.6.2", true));
    }

    #[test]
    fn a_release_without_a_file_for_this_computer_is_not_called_offline() {
        assert_eq!(said(&tauri_plugin_updater::Error::TargetNotFound("darwin-x86_64".into())), NOT_FOR_THIS);
        assert_eq!(said(&tauri_plugin_updater::Error::ReleaseNotFound), UNREACHABLE);
    }
}
