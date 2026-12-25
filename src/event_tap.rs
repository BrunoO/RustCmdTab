//! Global CGEventTap lifecycle, event routing, keyboard handling, and timer
//! dispatch for the switcher.

use crate::{logging, switcher_controller};
use core_foundation::base::TCFType;
use core_foundation::mach_port::CFMachPort;
use core_foundation::runloop::{kCFRunLoopCommonModes, CFRunLoop, CFRunLoopTimer};
use core_foundation_sys::runloop::{CFRunLoopTimerRef, CFRunLoopWakeUp};
use std::ffi::c_void;
use std::sync::atomic::{AtomicPtr, Ordering};

static TAP_PORT: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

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

extern "C" fn run_trigger_timer(_timer: CFRunLoopTimerRef, _info: *mut c_void) {
    crate::trigger_switcher(false);
}

extern "C" fn run_trigger_reverse_timer(_timer: CFRunLoopTimerRef, _info: *mut c_void) {
    crate::trigger_switcher(true);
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
pub(crate) unsafe fn create_tap(location: core_graphics2::event::CGEventTapLocation) -> Option<CFMachPort> {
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

/// Store the Mach port globally so the callback can re-enable the tap if macOS
/// disables it. The port outlives the run loop.
pub(crate) fn set_tap_port(port: *mut c_void) {
    TAP_PORT.store(port, Ordering::Relaxed);
}
