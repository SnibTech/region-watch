//! Looks for a newer Region Watch among the GitHub releases and installs it when the user says so.
//!
//! The address and the public key are in `tauri.conf.json`. An update file is only installed when
//! its signature matches that key, so nobody else can hand the app an update. Nothing is ever
//! installed without the user pressing the button.

use std::sync::Mutex;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt as _;
use tauri_plugin_updater::{Update, UpdaterExt as _};

/// Shown when the check itself fails: offline, GitHub not reachable, or no release published yet.
pub const UNREACHABLE: &str = "Could not check for updates. Is this computer online?";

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
        self.0.lock().unwrap().as_ref().map(|u| u.version.clone())
    }
}

/// Asks GitHub. `Ok(None)` means this is the newest version.
pub async fn check(app: &AppHandle) -> Result<Option<String>, String> {
    let asked = async { app.updater_builder().timeout(ASK).build()?.check().await };
    let mut update = asked.await.map_err(|_| UNREACHABLE.to_string())?;
    if let Some(u) = update.as_mut() {
        u.timeout = Some(FETCH);
    }
    let version = update.as_ref().map(|u| u.version.clone());
    *app.state::<Found>().0.lock().unwrap() = update;
    let _ = app.emit("state", ());
    Ok(version)
}

/// Downloads the version that was found, checks its signature, installs it and starts it.
/// On Windows the installer takes over and this never returns.
pub async fn install(app: &AppHandle) -> Result<(), String> {
    let update = app.state::<Found>().0.lock().unwrap().clone().ok_or("There is no update to install.")?;
    update.download_and_install(|_, _| {}, || {}).await.map_err(|e| format!("The update could not be installed: {e}"))?;
    app.restart()
}

/// Looks now and then for as long as the app runs, and says so once per new version.
/// A failed look is silent: the next one comes by itself.
pub fn watch(app: AppHandle, wanted: impl Fn() -> bool + Send + 'static) {
    std::thread::spawn(move || {
        let mut told = None;
        std::thread::sleep(FIRST);
        loop {
            if wanted() {
                if let Ok(Some(version)) = tauri::async_runtime::block_on(check(&app)) {
                    if told.as_ref() != Some(&version) {
                        let body = format!("Version {version} is ready. Open Region Watch to update.");
                        let _ = app.notification().builder().title("Region Watch update").body(body).show();
                        told = Some(version);
                    }
                }
            }
            std::thread::sleep(AGAIN);
        }
    });
}
