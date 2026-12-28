//! RustCmdTab — Cmd+Tab window switcher for macOS, written in Rust.
//!
//! Detects `Cmd+Tab` system-wide via a CGEventTap
//! and shows an overlay with every on-screen window (one entry per window,
//! not one per app). While the overlay is up: Tab/Shift+Tab cycles,
//! Enter selects, Escape cancels.
//!
//! Requires BOTH permissions for the installed `/Applications/RustCmdTab.app`:
//!   System Settings → Privacy & Security → Accessibility
//!   System Settings → Privacy & Security → Input Monitoring
//!
//! Run:
//!   cargo run --bin RustCmdTab

use core_foundation::base::TCFType;
use core_foundation::runloop::{kCFRunLoopCommonModes, CFRunLoop};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use std::ffi::c_void;
use ui::alert::show_alert;

mod debug;
mod event_tap;
mod launch_at_login;
mod logging;
mod mru;
mod native_hotkeys;
mod permissions;
mod platform_ax;
mod single_instance;
mod switcher_controller;
mod switcher_model;
mod tab_actions;
mod tab_service;
mod ui;
mod window_actions;
mod window_server;
mod windows;

fn frontmost_pid() -> i32 {
    use objc2_app_kit::NSWorkspace;
    let ws = NSWorkspace::sharedWorkspace();
    ws.frontmostApplication()
        .map(|app| app.processIdentifier())
        .unwrap_or(0)
}

pub(crate) fn trigger_switcher(reverse: bool) {
    // Runs on the main run loop (deferred from tap callback).
    if switcher_controller::is_visible() {
        if reverse {
            switcher_controller::select_previous();
        } else {
            switcher_controller::select_next();
        }
        return;
    }
    let front_pid = frontmost_pid();
    let current_window_id = if front_pid > 0 {
        platform_ax::focused_window_id(front_pid)
    } else {
        None
    };
    let mut windows = windows::list_windows();
    window_actions::enrich_windows(&mut windows);
    mru::sort_windows(&mut windows, current_window_id);
    logging::log(&format!("trigger: {} windows (reverse={})", windows.len(), reverse));
    if windows.is_empty() {
        // No alert here (would be disruptive); log only.
        return;
    }
    switcher_controller::show_overlay(windows, reverse, current_window_id);
}

enum CliAction {
    Run,
    RestoreNativeHotkeys,
    DumpTabs,
    #[cfg(feature = "diagnostics")]
    DumpAx,
}

fn parse_cli(args: &[String]) -> CliAction {
    for arg in args.iter().skip(1) {
        match arg.as_str() {
            "--restore-native-hotkeys" => return CliAction::RestoreNativeHotkeys,
            "--dump-tabs" => return CliAction::DumpTabs,
            #[cfg(feature = "diagnostics")]
            "--dump-ax" => return CliAction::DumpAx,
            _ => {}
        }
    }
    CliAction::Run
}

fn main() {
    logging::init_from_env();

    let args: Vec<String> = std::env::args().collect();
    match parse_cli(&args) {
        CliAction::RestoreNativeHotkeys => {
            // Used by install.sh before killing/replacing a running instance,
            // so Dock's Cmd+Tab symbolic hotkeys are restored even when the old
            // process is killed.
            let ok = native_hotkeys::restore_system_cmd_tab();
            eprintln!("[rust-cmd-tab] restored native Cmd+Tab hotkeys: {}", ok);
            return;
        }
        CliAction::DumpTabs => {
            debug::dump_tabs();
            return;
        }
        #[cfg(feature = "diagnostics")]
        CliAction::DumpAx => {
            debug::dump_ax();
            return;
        }
        CliAction::Run => {}
    }

    logging::log(&format!(
        "starting: pid={} args={:?}",
        std::process::id(),
        args
    ));

    let _lock = match single_instance::acquire() {
        Ok(l) => l,
        Err(e) => {
            logging::log(&format!("exiting: single-instance lock denied ({})", e));
            eprintln!("[rust-cmd-tab] {}", e);
            return;
        }
    };
    logging::log("single-instance lock acquired");

    let mtm = MainThreadMarker::new().expect("hotkey must run on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    logging::log(&format!("frontmost pid at startup: {}", frontmost_pid()));

    if !permissions::ensure_required_permissions(mtm) {
        return;
    }

    // Prefer HID tap (can override Cmd+Tab); fall back to Session tap.
    // Only the HID tap can reliably preempt Dock's Cmd+Tab symbolic hotkey,
    // so suppression is gated on which tap actually succeeded.
    let (tap, is_hid_tap) = unsafe {
        match event_tap::create_tap(core_graphics2::event::CGEventTapLocation::HIDEventTap) {
            Some(t) => {
                logging::log("created HID event tap");
                (t, true)
            }
            None => {
                logging::log("HID tap unavailable, trying Session tap");
                match event_tap::create_tap(core_graphics2::event::CGEventTapLocation::SessionEventTap) {
                    Some(t) => {
                        logging::log("created Session event tap");
                        (t, false)
                    }
                    None => {
                        logging::log("exiting: CGEventTapCreate returned NULL");
                        show_alert(
                            mtm,
                            "RustCmdTab: event tap creation failed",
                            "CGEventTapCreate returned NULL. Grant BOTH Accessibility and Input Monitoring to /Applications/RustCmdTab.app, then relaunch.",
                            Some("Privacy_ListenEvent"),
                        );
                        return;
                    }
                }
            }
        }
    };

    event_tap::set_tap_port(tap.as_concrete_TypeRef() as *mut c_void);

    let source = tap
        .create_runloop_source(0)
        .expect("failed to create run loop source for event tap");
    CFRunLoop::get_current().add_source(&source, unsafe { kCFRunLoopCommonModes });
    unsafe { core_graphics2::event::CGEventTapEnable(tap.as_concrete_TypeRef(), true) };
    logging::log(&format!(
        "tap enabled (is_enabled={}), run loop starting",
        unsafe { core_graphics2::event::CGEventTapIsEnabled(tap.as_concrete_TypeRef()) }
    ));

    // Dock owns Cmd+Tab as a symbolic hotkey; only the HID tap can reliably
    // preempt it. On the Session fallback, restore Dock's hotkeys so Cmd+Tab
    // keeps working instead of becoming dead.
    if is_hid_tap {
        native_hotkeys::register_exit_restore();
        let suppressed = native_hotkeys::suppress_system_cmd_tab();
        logging::log(&format!("suppressed Dock Cmd+Tab symbolic hotkeys: {}", suppressed));
        if !suppressed {
            show_alert(
                mtm,
                "RustCmdTab: could not take over Cmd+Tab",
                "The event tap is running, but Dock's Cmd+Tab symbolic hotkeys could not be disabled. Cmd+Tab may still show the system switcher.",
                None,
            );
        }
    } else {
        // Session tap fallback cannot override Cmd+Tab; leave the system
        // shortcut enabled (and restore it in case an old instance left it off).
        let restored = native_hotkeys::restore_system_cmd_tab();
        logging::log(&format!(
            "Session tap fallback: skipped Cmd+Tab suppression (restored={})",
            restored
        ));
    }

    fn show_from_menu() {
        trigger_switcher(false);
    }
    fn open_permissions_from_menu() {
        permissions::open_accessibility_settings();
    }
    ui::status_bar::init_status_bar(mtm, show_from_menu, open_permissions_from_menu);
    mru::start_monitor();

    app.run();
}
