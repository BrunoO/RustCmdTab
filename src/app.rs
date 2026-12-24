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
use core_foundation::mach_port::CFMachPort;
use core_foundation::runloop::{kCFRunLoopCommonModes, CFRunLoop, CFRunLoopTimer};
use core_foundation_sys::runloop::{CFRunLoopTimerRef, CFRunLoopWakeUp};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use std::ffi::c_void;
use std::io::Write;
use std::sync::atomic::{AtomicPtr, Ordering};
use ui::alert::{open_privacy_pane, show_alert};

mod accessibility;
mod debug;
mod launch_at_login;
mod logging;
mod mru;
mod native_hotkeys;
mod switcher_controller;
mod switcher_model;
mod tab_service;
mod ui;
mod window_actions;
mod windows;

/// macOS virtual key codes (layout-independent control/navigation keys).
const KC_TAB: i64 = 0x30;
const KC_RETURN: i64 = 0x24;
const KC_KEYPAD_ENTER: i64 = 0x4C;
const KC_ESCAPE: i64 = 0x35;
const KC_BACKSPACE: i64 = 0x33;
const KC_DOWN_ARROW: i64 = 0x7D;
const KC_UP_ARROW: i64 = 0x7E;
const KC_LEFT_ARROW: i64 = 0x7B;
const KC_RIGHT_ARROW: i64 = 0x7C;
const KC_HOME: i64 = 0x73;
const KC_END: i64 = 0x77;
const KC_PAGE_UP: i64 = 0x74;
const KC_PAGE_DOWN: i64 = 0x79;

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

struct SingleInstanceLock {
    _file: std::fs::File,
}

fn acquire_single_instance_lock() -> Result<SingleInstanceLock, String> {
    use std::os::unix::io::AsRawFd;
    let path = "/tmp/com.brunoorsier.rustcmdtab.lock";
    let file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(true)
        .open(path)
        .map_err(|e| format!("open lock {}: {}", path, e))?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        return Err(format!("another instance is already running ({})", err));
    }
    // Write PID for debugging (advisory only; flock is the real lock).
    let mut f = &file;
    let _ = write!(f, "{}", std::process::id());
    let _ = f.flush();
    Ok(SingleInstanceLock { _file: file })
}

fn frontmost_pid() -> i32 {
    use objc2_app_kit::NSWorkspace;
    let ws = NSWorkspace::sharedWorkspace();
    ws.frontmostApplication()
        .map(|app| app.processIdentifier())
        .unwrap_or(0)
}

fn trigger_switcher(reverse: bool) {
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
        accessibility::ax_focused_window_id(front_pid)
    } else {
        None
    };
    let mut windows = windows::list_windows();
    accessibility::ax_enrich_and_filter_windows(&mut windows);
    mru::sort_windows(&mut windows, current_window_id);
    logging::log(&format!("trigger: {} windows (reverse={})", windows.len(), reverse));
    if windows.is_empty() {
        // No alert here (would be disruptive); log only.
        return;
    }
    switcher_controller::show_overlay(windows, reverse, current_window_id);
}

extern "C" fn run_trigger_timer(_timer: CFRunLoopTimerRef, _info: *mut c_void) {
    trigger_switcher(false);
}

extern "C" fn run_trigger_reverse_timer(_timer: CFRunLoopTimerRef, _info: *mut c_void) {
    trigger_switcher(true);
}

extern "C" fn run_select_current_timer(_timer: CFRunLoopTimerRef, _info: *mut c_void) {
    switcher_controller::select_current();
}

extern "C" fn run_close_selected_timer(_timer: CFRunLoopTimerRef, _info: *mut c_void) {
    switcher_controller::close_selected();
}

extern "C" fn run_toggle_minimize_timer(_timer: CFRunLoopTimerRef, _info: *mut c_void) {
    switcher_controller::toggle_minimize_selected();
}

extern "C" fn run_quit_app_timer(_timer: CFRunLoopTimerRef, _info: *mut c_void) {
    switcher_controller::quit_selected_app();
}

extern "C" fn run_toggle_tabs_timer(_timer: CFRunLoopTimerRef, _info: *mut c_void) {
    switcher_controller::toggle_tabs_for_selected();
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

type TimerCallback = extern "C" fn(CFRunLoopTimerRef, *mut c_void);

unsafe fn re_enable_disabled_tap(
    event_type: core_graphics2::event::CGEventType,
    event: core_graphics2::event::CGEventRef,
) -> core_graphics2::event::CGEventRef {
    let port = TAP_PORT.load(Ordering::Relaxed) as core_foundation::base::CFTypeRef;
    if !port.is_null() {
        core_graphics2::event::CGEventTapEnable(port as _, true);
    }
    logging::log(&format!("tap disabled by system ({:?}); re-enabled", event_type));
    event
}

unsafe fn handle_flags_changed_event(
    event: core_graphics2::event::CGEventRef,
) -> core_graphics2::event::CGEventRef {
    let visible = switcher_controller::is_visible();
    let sticky = switcher_controller::is_sticky();
    let has_filter = switcher_controller::has_filter();
    let flags = core_graphics2::event::CGEventGetFlags(event);
    if visible && !sticky && !has_filter && !flags.contains(core_graphics2::event::CGEventFlags::MaskCommand) {
        schedule_on_main_runloop(run_select_current_timer);
    }
    event
}

fn overlay_command_callback(command: &str) -> Option<TimerCallback> {
    match command {
        "w" => Some(run_close_selected_timer),
        "m" => Some(run_toggle_minimize_timer),
        "q" => Some(run_quit_app_timer),
        "t" => Some(run_toggle_tabs_timer),
        _ => None,
    }
}

unsafe fn handle_overlay_other_key(
    event: core_graphics2::event::CGEventRef,
    flags: core_graphics2::event::CGEventFlags,
) -> core_graphics2::event::CGEventRef {
    let is_cmd = flags.contains(core_graphics2::event::CGEventFlags::MaskCommand);
    let is_ctrl = flags.contains(core_graphics2::event::CGEventFlags::MaskControl);
    let search_focused = switcher_controller::is_search_focused();

    if is_cmd && !search_focused {
        let s = event_unicode_string(event);
        if let Some(callback) = overlay_command_callback(&s.to_lowercase()) {
            schedule_on_main_runloop(callback);
            return std::ptr::null_mut();
        }
    }

    if is_ctrl {
        return event;
    }
    // Allow type-to-filter anywhere in the overlay, including while Cmd is
    // still held from Cmd+Tab. Shortcuts above win over literal letters.
    let s = event_unicode_string(event);
    if !s.is_empty() && s.chars().all(|c| !c.is_control()) {
        switcher_controller::push_filter_str(&s);
        return std::ptr::null_mut();
    }
    event
}

fn number_jump_index(keycode: i64) -> Option<usize> {
    match keycode {
        0x12 => Some(0),
        0x13 => Some(1),
        0x14 => Some(2),
        0x15 => Some(3),
        0x17 => Some(4),
        0x16 => Some(5),
        0x1A => Some(6),
        0x1C => Some(7),
        0x19 => Some(8),
        _ => None,
    }
}

unsafe fn handle_overlay_key(
    event: core_graphics2::event::CGEventRef,
    keycode: i64,
    flags: core_graphics2::event::CGEventFlags,
) -> core_graphics2::event::CGEventRef {
    let filter_active = switcher_controller::is_search_focused() || switcher_controller::has_filter();
    if !filter_active {
        if let Some(idx) = number_jump_index(keycode) {
            switcher_controller::jump_to_row(idx);
            return std::ptr::null_mut();
        }
    }
    let is_shift = flags.contains(core_graphics2::event::CGEventFlags::MaskShift);
    match keycode {
        KC_TAB => {
            if is_shift {
                switcher_controller::select_previous();
            } else {
                switcher_controller::select_next();
            }
            std::ptr::null_mut()
        }
        KC_DOWN_ARROW => {
            switcher_controller::select_next();
            std::ptr::null_mut()
        }
        KC_UP_ARROW => {
            switcher_controller::select_previous();
            std::ptr::null_mut()
        }
        KC_LEFT_ARROW => {
            switcher_controller::collapse_tabs_for_selected();
            std::ptr::null_mut()
        }
        KC_RIGHT_ARROW => {
            switcher_controller::expand_tabs_for_selected();
            std::ptr::null_mut()
        }
        KC_HOME => {
            switcher_controller::select_first();
            std::ptr::null_mut()
        }
        KC_END => {
            switcher_controller::select_last();
            std::ptr::null_mut()
        }
        KC_PAGE_UP => {
            switcher_controller::select_page(false);
            std::ptr::null_mut()
        }
        KC_PAGE_DOWN => {
            switcher_controller::select_page(true);
            std::ptr::null_mut()
        }
        KC_RETURN | KC_KEYPAD_ENTER => {
            schedule_on_main_runloop(run_select_current_timer);
            std::ptr::null_mut()
        }
        KC_ESCAPE => {
            if switcher_controller::has_filter() {
                switcher_controller::clear_filter();
            } else {
                switcher_controller::hide_overlay();
            }
            std::ptr::null_mut()
        }
        KC_BACKSPACE => {
            if switcher_controller::is_search_focused() || switcher_controller::has_filter() {
                switcher_controller::pop_filter_char();
                return std::ptr::null_mut();
            }
            event
        }
        _ => handle_overlay_other_key(event, flags),
    }
}

fn handle_trigger_key(keycode: i64, flags: core_graphics2::event::CGEventFlags) -> bool {
    let is_tab = keycode == KC_TAB;
    let is_cmd = flags.contains(core_graphics2::event::CGEventFlags::MaskCommand);
    if !(is_tab && is_cmd) {
        return false;
    }
    logging::log("hotkey matched; triggering switcher");
    if flags.contains(core_graphics2::event::CGEventFlags::MaskShift) {
        schedule_on_main_runloop(run_trigger_reverse_timer);
    } else {
        schedule_on_main_runloop(run_trigger_timer);
    }
    true
}

unsafe fn tap_callback_inner(
    event_type: core_graphics2::event::CGEventType,
    event: core_graphics2::event::CGEventRef,
) -> core_graphics2::event::CGEventRef {
    use core_graphics2::event::CGEventType;
    if event_type == CGEventType::TapDisabledByTimeout
        || event_type == CGEventType::TapDisabledByUserInput
    {
        return re_enable_disabled_tap(event_type, event);
    }
    if event_type == CGEventType::FlagsChanged {
        return handle_flags_changed_event(event);
    }
    if event_type != CGEventType::KeyDown {
        return event;
    }

    let keycode = core_graphics2::event::CGEventGetIntegerValueField(
        event,
        core_graphics2::event_types::CGEventField::KeyboardEventKeycode,
    );
    let flags = core_graphics2::event::CGEventGetFlags(event);

    if keycode == KC_TAB && logging::enabled() {
        logging::log(&format!(
            "Tab keydown: visible={} flags={:#x}",
            switcher_controller::is_visible(),
            flags.bits()
        ));
    }

    if switcher_controller::is_visible() {
        return handle_overlay_key(event, keycode, flags);
    }
    if handle_trigger_key(keycode, flags) {
        return std::ptr::null_mut();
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

    let _lock = match acquire_single_instance_lock() {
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

    // Check both Accessibility and Input Monitoring after NSApplication is initialized
    // so system prompts and native NSAlerts display reliably.
    let ax_trusted = accessibility::ax_is_process_trusted();
    let listen_trusted = unsafe { core_graphics2::event::CGPreflightListenEventAccess() };
    logging::log(&format!(
        "preflight: accessibility={} input-monitoring={}",
        ax_trusted, listen_trusted
    ));

    if !ax_trusted || !listen_trusted {
        if !ax_trusted {
            let _ = accessibility::ax_is_process_trusted_with_prompt();
        }
        if !listen_trusted {
            let granted = unsafe { core_graphics2::event::CGRequestListenEventAccess() };
            logging::log(&format!("CGRequestListenEventAccess -> {}", granted));
        }

        let (title, msg, anchor) = permission_prompt(ax_trusted, listen_trusted);
        logging::log("exiting: missing required TCC permissions");
        show_alert(mtm, title, msg, Some(anchor));
        return;
    }

    // Prefer HID tap (can override Cmd+Tab); fall back to Session tap.
    // Only the HID tap can reliably preempt Dock's Cmd+Tab symbolic hotkey,
    // so suppression is gated on which tap actually succeeded.
    let (tap, is_hid_tap) = unsafe {
        match create_tap(core_graphics2::event::CGEventTapLocation::HIDEventTap) {
            Some(t) => {
                logging::log("created HID event tap");
                (t, true)
            }
            None => {
                logging::log("HID tap unavailable, trying Session tap");
                match create_tap(core_graphics2::event::CGEventTapLocation::SessionEventTap) {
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

    // Store the mach port globally so the callback can re-enable it if macOS
    // disables the tap. The port outlives the run loop.
    TAP_PORT.store(tap.as_concrete_TypeRef() as *mut c_void, Ordering::Relaxed);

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
        open_privacy_pane("Privacy_Accessibility");
    }
    ui::status_bar::init_status_bar(mtm, show_from_menu, open_permissions_from_menu);
    mru::start_monitor();

    app.run();
}

static TAP_PORT: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
