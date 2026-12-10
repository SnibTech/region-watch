//! Looks for a newer Region Watch among the GitHub releases and installs it when the user says so.
//!
//! The address and the public key are in `tauri.conf.json`. An update file is only installed when
//! its signature matches that key, so nobody else can hand the app an update. Nothing is ever
//! installed without the user pressing the button.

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

/// Downloads the version that was found, checks its signature, installs it and starts it.
/// On Windows the installer takes over and this never returns.
pub async fn install(app: &AppHandle) -> Result<(), String> {
    let update = app.state::<Found>().0.held().clone().ok_or("There is no update to install.")?;
    update.download_and_install(|_, _| {}, || {}).await.map_err(|e| format!("The update could not be installed: {e}"))?;
    app.restart()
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
                        let body = format!("Version {version} is ready. Open Region Watch to update.");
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
