//! Disable Dock's symbolic Cmd+Tab hotkeys while this app owns Cmd+Tab.
//!
//! Session/HID event taps cannot preempt Dock's symbolic hotkeys reliably.
//! The system switcher is handled by Dock before the event reaches normal app
//! event processing. The fix used by other switchers is to turn the symbolic
//! hotkeys off while the replacement is active and restore them on exit.

use std::ffi::{c_char, c_int, c_void};
use std::sync::OnceLock;

/// Symbolic hotkey IDs used by Dock. Verified against the same constants used
/// by other macOS switchers: 1 = Cmd+Tab, 2 = Cmd+Shift+Tab, 6 = Cmd+`.
const COMMAND_TAB: c_int = 1;
const COMMAND_SHIFT_TAB: c_int = 2;
const SWITCHER_HOTKEYS: [c_int; 2] = [COMMAND_TAB, COMMAND_SHIFT_TAB];

type SetEnabledFn = unsafe extern "C" fn(c_int, bool) -> c_int;

extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn atexit(callback: extern "C" fn()) -> c_int;
}

fn set_enabled_fn() -> Option<SetEnabledFn> {
    static FUNC: OnceLock<Option<SetEnabledFn>> = OnceLock::new();
    FUNC.get_or_init(|| unsafe {
        // RTLD_DEFAULT on Darwin is (void*)-2.
        let handle = -2isize as *mut c_void;
        let symbol = c"CGSSetSymbolicHotKeyEnabled".as_ptr();
        let ptr = dlsym(handle, symbol);
        if ptr.is_null() {
            eprintln!("[rust-cmd-tab] CGSSetSymbolicHotKeyEnabled not found");
            None
        } else {
            Some(std::mem::transmute::<*mut c_void, SetEnabledFn>(ptr))
        }
    })
    .to_owned()
}

fn set_enabled(id: c_int, enabled: bool) -> bool {
    match set_enabled_fn() {
        Some(f) => unsafe { f(id, enabled) == 0 },
        None => false,
    }
}

fn set_switcher_hotkeys_enabled(enabled: bool) -> bool {
    let action = if enabled { "restore" } else { "suppress" };
    let mut ok = true;
    for id in SWITCHER_HOTKEYS {
        if !set_enabled(id, enabled) {
            eprintln!(
                "[rust-cmd-tab] failed to {} symbolic hotkey {}",
                action, id
            );
            ok = false;
        }
    }
    ok
}

/// Suppress Dock's Cmd+Tab and Cmd+Shift+Tab switcher hotkeys.
pub fn suppress_system_cmd_tab() -> bool {
    set_switcher_hotkeys_enabled(false)
}

/// Restore Dock's Cmd+Tab and Cmd+Shift+Tab switcher hotkeys.
pub fn restore_system_cmd_tab() -> bool {
    set_switcher_hotkeys_enabled(true)
}

/// Register process-exit and signal restoration. If the process is killed with
/// SIGKILL this cannot run; install.sh also calls `--restore-native-hotkeys`.
pub fn register_exit_restore() {
    extern "C" fn restore_on_exit() {
        let _ = restore_system_cmd_tab();
    }
    extern "C" fn restore_on_signal(sig: c_int) {
        for id in SWITCHER_HOTKEYS {
            let _ = set_enabled(id, true);
        }
        unsafe {
            libc::signal(sig, libc::SIG_DFL);
            libc::raise(sig);
        }
    }
    // Resolve the dlsym pointer before installing signal handlers so the
    // handler doesn't have to initialize the OnceLock.
    let _ = set_enabled_fn();
    unsafe {
        atexit(restore_on_exit);
        for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            libc::signal(sig, restore_on_signal as *const () as libc::sighandler_t);
        }
    }
}
