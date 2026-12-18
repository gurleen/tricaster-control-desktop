pub mod audio;
pub mod macros;
pub mod model;
pub mod tricaster;
pub mod ui;

/// Keeps macOS from slowing the app's timers while its windows are covered:
/// fades have to run at full speed behind other apps. The display and the Mac
/// may still sleep.
pub fn stay_awake() {
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::{NSActivityOptions, NSProcessInfo, ns_string};
        let activity = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
            NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
            ns_string!("Audio fades and device control"),
        );
        // The activity lasts as long as this object, so it is never released.
        std::mem::forget(activity);
    }
}
