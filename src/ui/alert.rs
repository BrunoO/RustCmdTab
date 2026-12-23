//! Native macOS alerts and System Settings shortcuts.

use crate::logging;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSApplication,
};
use objc2_foundation::NSString;
use std::process::Command;

pub fn show_alert(
    mtm: MainThreadMarker,
    title: &str,
    message: &str,
    open_anchor: Option<&str>,
) {
    logging::log(&format!("ALERT: {} — {}", title, message));
    let app = NSApplication::sharedApplication(mtm);
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);

    let alert = NSAlert::new(mtm);
    alert.setAlertStyle(NSAlertStyle::Warning);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(message));
    if open_anchor.is_some() {
        alert.addButtonWithTitle(&NSString::from_str("Open System Settings"));
        alert.addButtonWithTitle(&NSString::from_str("Quit"));
    } else {
        alert.addButtonWithTitle(&NSString::from_str("OK"));
    }

    let response = alert.runModal();
    if let Some(anchor) = open_anchor {
        if response == NSAlertFirstButtonReturn {
            open_privacy_pane(anchor);
        }
    }
}

pub fn open_privacy_pane(anchor: &str) {
    let url = format!(
        "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?{}",
        anchor
    );
    let _ = Command::new("open").args([&url]).spawn();
}
