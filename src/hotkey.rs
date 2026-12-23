//! AltTab-style window switcher for macOS, written in Rust.
//!
//! Detects `Cmd+Tab` system-wide via a CGEventTap
//! and shows an overlay with every on-screen window (one entry per window,
//! not one per app). While the overlay is up: Tab/Shift+Tab cycles,
//! Enter selects, Escape cancels.
//!
//! Requires BOTH permissions for the installed `/Applications/AltTab Rust.app`:
//!   System Settings → Privacy & Security → Accessibility
//!   System Settings → Privacy & Security → Input Monitoring
//!
//! Run:
//!   cargo run --bin hotkey

use core_foundation::base::TCFType;
use core_foundation::mach_port::CFMachPort;
use core_foundation::runloop::{kCFRunLoopCommonModes, CFRunLoop, CFRunLoopTimer};
use core_foundation_sys::runloop::{CFRunLoopTimerRef, CFRunLoopWakeUp};
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSApplication, NSApplicationActivationPolicy,
};
use objc2_foundation::NSString;
use std::ffi::c_void;
use std::io::Write;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

mod accessibility;
mod native_hotkeys;
mod ui;
mod windows;

/// macOS virtual key codes (layout-independent control/navigation keys).
const KC_TAB: i64 = 0x30;
const KC_RETURN: i64 = 0x24;
const KC_KEYPAD_ENTER: i64 = 0x4C;
const KC_ESCAPE: i64 = 0x35;
const KC_BACKSPACE: i64 = 0x33;
const KC_DOWN_ARROW: i64 = 0x7D;
const KC_UP_ARROW: i64 = 0x7E;

extern "C" {
    fn CGEventKeyboardGetUnicodeString(
        event: core_graphics2::event::CGEventRef,
        max_string_length: libc::c_ulong,
        actual_string_length: *mut libc::c_ulong,
        unicode_string: *mut u16,
    );
}

unsafe fn event_unicode_string(event: core_graphics2::event::CGEventRef) -> String {
    let mut buf = [0u16; 8];
    let mut len: libc::c_ulong = 0;
    CGEventKeyboardGetUnicodeString(
        event,
        buf.len() as libc::c_ulong,
        &mut len,
        buf.as_mut_ptr(),
    );
    if len == 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

static DEBUG: AtomicBool = AtomicBool::new(false);

fn debug_enabled() -> bool {
    DEBUG.load(Ordering::Relaxed)
}

fn log_debug(msg: &str) {
    if !debug_enabled() {
        return;
    }
    eprintln!("[alt-tab-rust] {}", msg);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("/tmp/alt-tab-rust.log")
    {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let _ = writeln!(f, "[{}] {}", ts, msg);
    }
}

fn show_alert(mtm: MainThreadMarker, title: &str, message: &str, open_anchor: Option<&str>) {
    log_debug(&format!("ALERT: {} — {}", title, message));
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

fn open_privacy_pane(anchor: &str) {
    let url = format!(
        "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?{}",
        anchor
    );
    let _ = Command::new("open").args([&url]).spawn();
}

struct SingleInstanceLock {
    file: std::fs::File,
}

fn acquire_single_instance_lock() -> Result<SingleInstanceLock, String> {
    use std::os::unix::io::AsRawFd;
    let path = "/tmp/com.offline-fitness.alt-tab-rust.lock";
    let file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| format!("open lock {}: {}", path, e))?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        return Err(format!("another instance is already running ({})", err));
    }
    // Write PID for debugging (advisory only; flock is the real lock).
    let mut f = &file;
    let _ = f.set_len(0);
    let _ = write!(f, "{}", std::process::id());
    let _ = f.flush();
    Ok(SingleInstanceLock { file })
}

fn frontmost_pid() -> i32 {
    unsafe {
        use objc2_app_kit::NSWorkspace;
        let ws = NSWorkspace::sharedWorkspace();
        match ws.frontmostApplication() {
            Some(app) => app.processIdentifier(),
            None => 0,
        }
    }
}

fn trigger_switcher(reverse: bool) {
    // Runs on the main run loop (deferred from tap callback).
    if ui::overlay::is_visible() {
        if reverse {
            ui::overlay::select_previous();
        } else {
            ui::overlay::select_next();
        }
        return;
    }
    let front_pid = frontmost_pid();
    let current_window_id = if front_pid > 0 {
        accessibility::ax_focused_window_id(front_pid)
    } else {
        None
    };
    let mut windows = windows::list_windows();
    accessibility::ax_enrich_and_filter_windows(&mut windows);
    log_debug(&format!("trigger: {} windows (reverse={})", windows.len(), reverse));
    if windows.is_empty() {
        // No alert here (would be disruptive); log only.
        return;
    }
    ui::overlay::show_overlay(windows, reverse, current_window_id);
}

extern "C" fn run_trigger_timer(_timer: CFRunLoopTimerRef, _info: *mut c_void) {
    trigger_switcher(false);
}

extern "C" fn run_trigger_reverse_timer(_timer: CFRunLoopTimerRef, _info: *mut c_void) {
    trigger_switcher(true);
}

extern "C" fn run_select_current_timer(_timer: CFRunLoopTimerRef, _info: *mut c_void) {
    ui::overlay::select_current();
}

extern "C" fn run_close_selected_timer(_timer: CFRunLoopTimerRef, _info: *mut c_void) {
    ui::overlay::close_selected();
}

extern "C" fn run_toggle_minimize_timer(_timer: CFRunLoopTimerRef, _info: *mut c_void) {
    ui::overlay::toggle_minimize_selected();
}

extern "C" fn run_quit_app_timer(_timer: CFRunLoopTimerRef, _info: *mut c_void) {
    ui::overlay::quit_selected_app();
}

extern "C" fn run_toggle_tabs_timer(_timer: CFRunLoopTimerRef, _info: *mut c_void) {
    ui::overlay::toggle_tabs_for_selected();
}

fn schedule_on_main_runloop(callback: extern "C" fn(CFRunLoopTimerRef, *mut c_void)) {
    // A zero-delay CFRunLoopTimer defers the work until after the tap callback
    // returns, without pulling in libdispatch symbols.
    let timer = CFRunLoopTimer::new(
        0.0,
        0.0,
        0,
        0,
        callback,
        std::ptr::null_mut(),
    );
    let run_loop = CFRunLoop::get_main();
    run_loop.add_timer(&timer, unsafe { kCFRunLoopCommonModes });
    unsafe { CFRunLoopWakeUp(run_loop.as_concrete_TypeRef()) };
}

extern "C" fn tap_callback(
    _proxy: core_graphics2::event::CGEventTapProxy,
    event_type: core_graphics2::event::CGEventType,
    event: core_graphics2::event::CGEventRef,
    _user_info: *mut c_void,
) -> core_graphics2::event::CGEventRef {
    unsafe { tap_callback_inner(event_type, event) }
}

unsafe fn tap_callback_inner(
    event_type: core_graphics2::event::CGEventType,
    event: core_graphics2::event::CGEventRef,
) -> core_graphics2::event::CGEventRef {
    // Re-enable if macOS disabled the tap (timeout/user input). These events
    // are delivered even though we primarily listen for key-down.
    if event_type == core_graphics2::event::CGEventType::TapDisabledByTimeout
        || event_type == core_graphics2::event::CGEventType::TapDisabledByUserInput
    {
        let port = TAP_PORT.load(Ordering::Relaxed) as core_foundation::base::CFTypeRef;
        if !port.is_null() {
            core_graphics2::event::CGEventTapEnable(port as _, true);
        }
        log_debug(&format!("tap disabled by system ({:?}); re-enabled", event_type));
        return event;
    }

    // Switch on Cmd release when overlay is open without sticky/filter mode.
    if event_type == core_graphics2::event::CGEventType::FlagsChanged {
        if ui::overlay::is_visible() && !ui::overlay::is_sticky() && !ui::overlay::has_filter() {
            let flags = core_graphics2::event::CGEventGetFlags(event);
            if !flags.contains(core_graphics2::event::CGEventFlags::MaskCommand) {
                schedule_on_main_runloop(run_select_current_timer);
            }
        }
        return event;
    }

    if event_type != core_graphics2::event::CGEventType::KeyDown {
        return event;
    }

    let keycode = core_graphics2::event::CGEventGetIntegerValueField(
        event,
        core_graphics2::event_types::CGEventField::KeyboardEventKeycode,
    );
    let flags = core_graphics2::event::CGEventGetFlags(event);

    if keycode == KC_TAB && debug_enabled() {
        log_debug(&format!(
            "Tab keydown: visible={} flags={:#x}",
            ui::overlay::is_visible(),
            flags.bits()
        ));
    }

    if ui::overlay::is_visible() {
        let is_shift = flags.contains(core_graphics2::event::CGEventFlags::MaskShift);
        match keycode {
            KC_TAB => {
                if is_shift {
                    ui::overlay::select_previous();
                } else {
                    ui::overlay::select_next();
                }
                return std::ptr::null_mut(); // swallow
            }
            KC_DOWN_ARROW => {
                ui::overlay::select_next();
                return std::ptr::null_mut();
            }
            KC_UP_ARROW => {
                ui::overlay::select_previous();
                return std::ptr::null_mut();
            }
            KC_RETURN | KC_KEYPAD_ENTER => {
                // Defer AX IPC off the tap callback to avoid event-tap timeouts.
                schedule_on_main_runloop(run_select_current_timer);
                return std::ptr::null_mut();
            }
            KC_ESCAPE => {
                if ui::overlay::has_filter() {
                    ui::overlay::clear_filter();
                } else {
                    ui::overlay::hide_overlay();
                }
                return std::ptr::null_mut();
            }
            KC_BACKSPACE => {
                if ui::overlay::is_search_focused() {
                    ui::overlay::pop_filter_char();
                    return std::ptr::null_mut();
                }
                return event;
            }
            _ => {
                let is_cmd = flags.contains(core_graphics2::event::CGEventFlags::MaskCommand);
                if is_cmd && !ui::overlay::is_search_focused() {
                    let s = event_unicode_string(event);
                    match s.to_lowercase().as_str() {
                        "w" => {
                            schedule_on_main_runloop(run_close_selected_timer);
                            return std::ptr::null_mut();
                        }
                        "m" => {
                            schedule_on_main_runloop(run_toggle_minimize_timer);
                            return std::ptr::null_mut();
                        }
                        "q" => {
                            schedule_on_main_runloop(run_quit_app_timer);
                            return std::ptr::null_mut();
                        }
                        "t" => {
                            schedule_on_main_runloop(run_toggle_tabs_timer);
                            return std::ptr::null_mut();
                        }
                        _ => {}
                    }
                }
                if ui::overlay::is_search_focused() {
                    let has_cmd_or_ctrl = is_cmd
                        || flags.contains(core_graphics2::event::CGEventFlags::MaskControl);
                    if !has_cmd_or_ctrl {
                        let s = event_unicode_string(event);
                        if !s.is_empty() && s.chars().all(|c| !c.is_control()) {
                            ui::overlay::push_filter_str(&s);
                            return std::ptr::null_mut();
                        }
                    }
                }
                return event;
            }
        }
    }

    // Trigger: Cmd+Tab (or Cmd+Shift+Tab for reverse start).
    let is_tab = keycode == KC_TAB;
    let is_cmd = flags.contains(core_graphics2::event::CGEventFlags::MaskCommand);
    if is_tab && is_cmd {
        log_debug("hotkey matched; triggering switcher");
        // Defer heavy work off the tap callback.
        if flags.contains(core_graphics2::event::CGEventFlags::MaskShift) {
            schedule_on_main_runloop(run_trigger_reverse_timer);
        } else {
            schedule_on_main_runloop(run_trigger_timer);
        }
        return std::ptr::null_mut(); // swallow (prevents system Cmd+Tab / leaked Tab)
    }

    event
}

fn make_event_mask() -> core_graphics2::event::CGEventMask {
    use core_graphics2::event::CGEventType;
    let mut mask: core_graphics2::event::CGEventMask = 0;
    for t in [
        CGEventType::KeyDown,
        CGEventType::FlagsChanged,
        CGEventType::TapDisabledByTimeout,
        CGEventType::TapDisabledByUserInput,
    ] {
        mask |= 1u64 << (t as u64);
    }
    mask
}

/// Try to create an event tap at `location`. Returns the owning CFMachPort.
unsafe fn create_tap(location: core_graphics2::event::CGEventTapLocation) -> Option<CFMachPort> {
    let tap = core_graphics2::event::CGEventTapCreate(
        location,
        core_graphics2::event_types::CGEventTapPlacement::HeadInsertEventTap,
        core_graphics2::event_types::CGEventTapOptions::Default,
        make_event_mask(),
        tap_callback,
        std::ptr::null_mut(),
    );
    if tap.is_null() {
        None
    } else {
        Some(CFMachPort::wrap_under_create_rule(tap))
    }
}

fn main() {
    DEBUG.store(std::env::var_os("ALT_TAB_DEBUG").is_some(), Ordering::Relaxed);

    // Used by install.sh before killing/replacing a running instance, so Dock's
    // Cmd+Tab symbolic hotkeys are restored even when the old process is killed.
    if std::env::args().any(|a| a == "--restore-native-hotkeys") {
        let ok = native_hotkeys::restore_system_cmd_tab();
        eprintln!("[alt-tab-rust] restored native Cmd+Tab hotkeys: {}", ok);
        return;
    }

    if std::env::args().any(|a| a == "--dump-tabs") {
        let wins = windows::list_windows();
        for w in wins.iter().filter(|w| w.owner.to_lowercase().contains("firefox")) {
            eprintln!("window pid={} id={} owner={} title={:?}", w.pid, w.id, w.owner, w.title);
            let tabs = accessibility::ax_window_tabs(w.pid, w.id);
            eprintln!("  tabs={}", tabs.len());
            for t in tabs {
                eprintln!("    [{}] {:?} active={}", t.index, t.title, t.active);
            }
        }
        return;
    }

    if std::env::args().any(|a| a == "--dump-ax") {
        let wins = windows::list_windows();
        for w in wins.iter().filter(|w| w.owner.to_lowercase().contains("firefox")).take(1) {
            eprintln!(
                "AX dump for pid={} id={}:\n{}",
                w.pid,
                w.id,
                accessibility::ax_debug_tree(w.pid, w.id)
            );
        }
        return;
    }

    log_debug(&format!(
        "starting: pid={} args={:?}",
        std::process::id(),
        std::env::args().collect::<Vec<_>>()
    ));

    let _lock = match acquire_single_instance_lock() {
        Ok(l) => l,
        Err(e) => {
            log_debug(&format!("exiting: single-instance lock denied ({})", e));
            eprintln!("[alt-tab-rust] {}", e);
            return;
        }
    };
    log_debug("single-instance lock acquired");

    let mtm = MainThreadMarker::new().expect("hotkey must run on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    log_debug(&format!("frontmost pid at startup: {}", frontmost_pid()));

    // Check both Accessibility and Input Monitoring after NSApplication is initialized
    // so system prompts and native NSAlerts display reliably.
    let ax_trusted = accessibility::ax_is_process_trusted();
    let listen_trusted = unsafe { core_graphics2::event::CGPreflightListenEventAccess() };
    log_debug(&format!(
        "preflight: accessibility={} input-monitoring={}",
        ax_trusted, listen_trusted
    ));

    if !ax_trusted || !listen_trusted {
        if !ax_trusted {
            let _ = accessibility::ax_is_process_trusted_with_prompt();
        }
        if !listen_trusted {
            let granted = unsafe { core_graphics2::event::CGRequestListenEventAccess() };
            log_debug(&format!("CGRequestListenEventAccess -> {}", granted));
        }

        let (title, msg, anchor) = match (ax_trusted, listen_trusted) {
            (false, false) => (
                "AltTab Rust: Permissions required",
                "Grant BOTH Accessibility and Input Monitoring to /Applications/AltTab Rust.app in System Settings > Privacy & Security, then relaunch.",
                "Privacy_Accessibility",
            ),
            (false, true) => (
                "AltTab Rust: Accessibility permission required",
                "Grant Accessibility to /Applications/AltTab Rust.app in System Settings > Privacy & Security > Accessibility, then relaunch.",
                "Privacy_Accessibility",
            ),
            (true, false) => (
                "AltTab Rust: Input Monitoring permission required",
                "Grant Input Monitoring to /Applications/AltTab Rust.app in System Settings > Privacy & Security > Input Monitoring, then relaunch.",
                "Privacy_ListenEvent",
            ),
            (true, true) => unreachable!(),
        };

        log_debug("exiting: missing required TCC permissions");
        show_alert(mtm, title, msg, Some(anchor));
        return;
    }

    // Prefer HID tap (can override Cmd+Tab); fall back to Session tap.
    // Only the HID tap can reliably preempt Dock's Cmd+Tab symbolic hotkey,
    // so suppression is gated on which tap actually succeeded.
    let (tap, is_hid_tap) = unsafe {
        match create_tap(core_graphics2::event::CGEventTapLocation::HIDEventTap) {
            Some(t) => {
                log_debug("created HID event tap");
                (t, true)
            }
            None => {
                log_debug("HID tap unavailable, trying Session tap");
                match create_tap(core_graphics2::event::CGEventTapLocation::SessionEventTap) {
                    Some(t) => {
                        log_debug("created Session event tap");
                        (t, false)
                    }
                    None => {
                        log_debug("exiting: CGEventTapCreate returned NULL");
                        show_alert(
                            mtm,
                            "AltTab Rust: event tap creation failed",
                            "CGEventTapCreate returned NULL. Grant BOTH Accessibility and Input Monitoring to /Applications/AltTab Rust.app, then relaunch.",
                            Some("Privacy_ListenEvent"),
                        );
                        return;
                    }
                }
            }
        }
    };

    // Store the mach port globally so the callback can re-enable it if macOS
    // disables the tap. The port outlives the run loop.
    TAP_PORT.store(tap.as_concrete_TypeRef() as *mut c_void, Ordering::Relaxed);

    let source = tap
        .create_runloop_source(0)
        .expect("failed to create run loop source for event tap");
    CFRunLoop::get_current().add_source(&source, unsafe { kCFRunLoopCommonModes });
    unsafe { core_graphics2::event::CGEventTapEnable(tap.as_concrete_TypeRef(), true) };
    log_debug(&format!(
        "tap enabled (is_enabled={}), run loop starting",
        unsafe { core_graphics2::event::CGEventTapIsEnabled(tap.as_concrete_TypeRef()) }
    ));

    // Dock owns Cmd+Tab as a symbolic hotkey; only the HID tap can reliably
    // preempt it. On the Session fallback, restore Dock's hotkeys so Cmd+Tab
    // keeps working instead of becoming dead.
    if is_hid_tap {
        native_hotkeys::register_exit_restore();
        let suppressed = native_hotkeys::suppress_system_cmd_tab();
        log_debug(&format!("suppressed Dock Cmd+Tab symbolic hotkeys: {}", suppressed));
        if !suppressed {
            show_alert(
                mtm,
                "AltTab Rust: could not take over Cmd+Tab",
                "The event tap is running, but Dock's Cmd+Tab symbolic hotkeys could not be disabled. Cmd+Tab may still show the system switcher.",
                None,
            );
        }
    } else {
        // Session tap fallback cannot override Cmd+Tab; leave the system
        // shortcut enabled (and restore it in case an old instance left it off).
        let restored = native_hotkeys::restore_system_cmd_tab();
        log_debug(&format!(
            "Session tap fallback: skipped Cmd+Tab suppression (restored={})",
            restored
        ));
    }

    fn show_from_menu() {
        trigger_switcher(false);
    }
    fn open_permissions_from_menu() {
        open_privacy_pane("Privacy_Accessibility");
    }
    ui::status_bar::init_status_bar(mtm, show_from_menu, open_permissions_from_menu);

    app.run();
}

static TAP_PORT: std::sync::atomic::AtomicPtr<c_void> =
    std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
