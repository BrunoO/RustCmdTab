//! Runtime permission checks, prompts, and System Settings shortcuts.

use crate::logging;
use crate::platform_ax;
use crate::ui::alert::{open_privacy_pane, show_alert};
use objc2::MainThreadMarker;

/// Ensure both Accessibility and Input Monitoring permissions are granted.
/// Prompts for missing permissions and shows a guidance alert on failure.
pub(crate) fn ensure_required_permissions(mtm: MainThreadMarker) -> bool {
    // Check both permissions after NSApplication is initialized so system
    // prompts and native NSAlerts display reliably.
    let ax_trusted = platform_ax::is_process_trusted();
    let listen_trusted = unsafe { core_graphics2::event::CGPreflightListenEventAccess() };
    logging::log(&format!(
        "preflight: accessibility={} input-monitoring={}",
        ax_trusted, listen_trusted
    ));

    if ax_trusted && listen_trusted {
        return true;
    }

    if !ax_trusted {
        let _ = platform_ax::is_process_trusted_with_prompt();
    }
    if !listen_trusted {
        let granted = unsafe { core_graphics2::event::CGRequestListenEventAccess() };
        logging::log(&format!("CGRequestListenEventAccess -> {}", granted));
    }

    let (title, msg, anchor) = permission_prompt(ax_trusted, listen_trusted);
    logging::log("exiting: missing required TCC permissions");
    show_alert(mtm, title, msg, Some(anchor));
    false
}

fn permission_prompt(
    ax_trusted: bool,
    listen_trusted: bool,
) -> (&'static str, &'static str, &'static str) {
    match (ax_trusted, listen_trusted) {
        (false, false) => (
            "RustCmdTab: Permissions required",
            "Grant BOTH Accessibility and Input Monitoring to /Applications/RustCmdTab.app in System Settings > Privacy & Security, then relaunch.",
            "Privacy_Accessibility",
        ),
        (false, true) => (
            "RustCmdTab: Accessibility permission required",
            "Grant Accessibility to /Applications/RustCmdTab.app in System Settings > Privacy & Security > Accessibility, then relaunch.",
            "Privacy_Accessibility",
        ),
        (true, false) => (
            "RustCmdTab: Input Monitoring permission required",
            "Grant Input Monitoring to /Applications/RustCmdTab.app in System Settings > Privacy & Security > Input Monitoring, then relaunch.",
            "Privacy_ListenEvent",
        ),
        (true, true) => unreachable!(),
    }
}

pub(crate) fn open_accessibility_settings() {
    open_privacy_pane("Privacy_Accessibility");
}
