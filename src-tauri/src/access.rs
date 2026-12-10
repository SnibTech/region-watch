//! Whether the system lets this app see the screen.
//!
//! macOS asks the user before an app may capture other apps' windows (System Settings,
//! Privacy & Security, Screen Recording). Without it a capture does not fail: it quietly
//! shows only the wallpaper and this app's own windows, so a watch would never see a change.
//! Windows has no such permission, so there the answer is always yes.

pub const DENIED: &str = "Region Watch is not allowed to see the screen. Turn it on in System Settings → Privacy & Security → Screen Recording, then quit and open Region Watch again. If it already looks on there, remove Region Watch from that list with the minus button, add it again, then quit and open Region Watch.";

#[cfg(target_os = "macos")]
mod imp {
    // Both exist since macOS 10.15.
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn CGRequestScreenCaptureAccess() -> bool;
    }

    pub fn allowed() -> bool {
        unsafe { CGPreflightScreenCaptureAccess() }
    }

    pub fn ask() -> bool {
        unsafe { CGRequestScreenCaptureAccess() }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    pub fn allowed() -> bool {
        true
    }

    pub fn ask() -> bool {
        true
    }
}

/// True when captures show the real screen. Never puts anything in front of the user.
pub fn allowed() -> bool {
    imp::allowed()
}

/// Asks for the permission. macOS shows its own question only the first time; after
/// that this just answers like `allowed`, and the user has to go to System Settings.
pub fn ask() -> bool {
    imp::ask()
}

/// The page of System Settings where the permission is switched on.
#[cfg(target_os = "macos")]
pub const SETTINGS_URL: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture";
