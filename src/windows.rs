//! Window enumeration via Core Graphics (`CGWindowListCopyWindowInfo`).
//!
//! Lists every on-screen window (one entry per window, not one per app),
//! which is the core "AltTab" behavior macOS is missing.
//!
//! Requires no special permissions.

use crate::window_server;
use core_foundation::base::{CFGetTypeID, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::string::{CFString, CFStringRef};
use core_graphics2::window::{
    copy_window_info,
    kCGNullWindowID,
    CGWindowListOption,
    kCGWindowAlpha,
    kCGWindowBounds,
    kCGWindowIsOnscreen,
    kCGWindowName,
    kCGWindowOwnerName,
    kCGWindowOwnerPID,
    kCGWindowNumber,
    kCGWindowLayer,
};

/// Untyped CoreFoundation dictionary, as returned inside the window array.
type RawDict = CFDictionary<*const std::ffi::c_void, *const std::ffi::c_void>;

/// Information about a single window.
#[derive(Debug, Clone)]
pub struct WindowInfo {
    /// Core Graphics window ID (unique per window).
    pub id: u32,
    /// Owner application name (e.g. "Terminal").
    pub owner: String,
    /// Window title (e.g. "~ - zsh"). May be empty.
    pub title: String,
    /// Owner process ID.
    pub pid: i32,
    /// Whether WindowServer currently reports the window as on-screen.
    pub onscreen: bool,
    /// Whether the window is minimized (enriched via Accessibility).
    pub minimized: bool,
}

/// Read a `CFString` value from a window dictionary by key.
unsafe fn cf_string_value(dict: &RawDict, key: *const std::ffi::c_void) -> Option<String> {
    let value = dict.find(key)?;
    let ptr: *const std::ffi::c_void = *value;
    if ptr.is_null() {
        return None;
    }
    let cfstr_ref: CFStringRef = ptr as CFStringRef;
    let cfstr = CFString::wrap_under_get_rule(cfstr_ref);
    Some(cfstr.to_string())
}

/// Read a `CFNumber` as i32 from a window dictionary by key.
unsafe fn cf_number_i32(dict: &RawDict, key: *const std::ffi::c_void) -> Option<i32> {
    let value = dict.find(key)?;
    let ptr: *const std::ffi::c_void = *value;
    if ptr.is_null() {
        return None;
    }
    use core_foundation_sys::number::CFNumberGetValue;
    use core_foundation::number::__CFNumber;
    let num_ref: *const __CFNumber = ptr as *const __CFNumber;
    let mut out: i32 = 0;
    let type_val: u32 = 3; // kCFNumberSInt32Type
    if CFNumberGetValue(
        num_ref,
        type_val,
        &mut out as *mut i32 as *mut std::ffi::c_void,
    ) {
        Some(out)
    } else {
        None
    }
}

/// Read a `CFNumber` as u32 from a window dictionary by key.
unsafe fn cf_number_u32(dict: &RawDict, key: *const std::ffi::c_void) -> Option<u32> {
    let value = dict.find(key)?;
    let ptr: *const std::ffi::c_void = *value;
    if ptr.is_null() {
        return None;
    }
    use core_foundation_sys::number::CFNumberGetValue;
    use core_foundation::number::__CFNumber;
    let num_ref: *const __CFNumber = ptr as *const __CFNumber;
    let mut out: i64 = 0;
    let type_val: u32 = 4; // kCFNumberSInt64Type
    if CFNumberGetValue(
        num_ref,
        type_val,
        &mut out as *mut i64 as *mut std::ffi::c_void,
    ) {
        u32::try_from(out).ok()
    } else {
        None
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct CGRectRaw {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGRectMakeWithDictionaryRepresentation(
        dict: CFDictionaryRef,
        rect: *mut CGRectRaw,
    ) -> bool;
}

/// Read a `CFBoolean` value from a window dictionary by key.
unsafe fn cf_bool_value(dict: &RawDict, key: *const std::ffi::c_void) -> Option<bool> {
    let value = dict.find(key)?;
    let ptr: *const std::ffi::c_void = *value;
    if ptr.is_null() || CFGetTypeID(ptr) != CFBoolean::type_id() {
        return None;
    }
    let b = CFBoolean::wrap_under_get_rule(ptr as _);
    Some(bool::from(b))
}

/// Read a `CFNumber` as f64 from a window dictionary by key.
unsafe fn cf_number_f64(dict: &RawDict, key: *const std::ffi::c_void) -> Option<f64> {
    let value = dict.find(key)?;
    let ptr: *const std::ffi::c_void = *value;
    if ptr.is_null() {
        return None;
    }
    use core_foundation::number::__CFNumber;
    use core_foundation_sys::number::CFNumberGetValue;
    let num_ref: *const __CFNumber = ptr as *const __CFNumber;
    let mut out: f64 = 0.0;
    let type_val: u32 = 6; // kCFNumberFloat64Type
    if CFNumberGetValue(
        num_ref,
        type_val,
        &mut out as *mut f64 as *mut std::ffi::c_void,
    ) {
        Some(out)
    } else {
        None
    }
}

/// Read `kCGWindowBounds` as `(width, height)`.
unsafe fn cf_bounds_size(dict: &RawDict, key: *const std::ffi::c_void) -> Option<(f64, f64)> {
    let value = dict.find(key)?;
    let ptr: *const std::ffi::c_void = *value;
    if ptr.is_null() {
        return None;
    }
    let mut rect = CGRectRaw::default();
    if CGRectMakeWithDictionaryRepresentation(ptr as CFDictionaryRef, &mut rect) {
        Some((rect.width, rect.height))
    } else {
        None
    }
}

/// Enumerate application windows (including minimized and other-Space windows),
/// excluding desktop elements, system layers, tiny helper windows, and this process.
pub fn list_windows() -> Vec<WindowInfo> {
    let options = CGWindowListOption::ExcludeDesktopElements;

    let Some(windows) = copy_window_info(options, kCGNullWindowID) else {
        return Vec::new();
    };

    let self_pid = std::process::id() as i32;
    let values: Vec<*const std::ffi::c_void> = windows.get_all_values();
    let mut result = Vec::with_capacity(values.len());

    for &dict_ptr in values.iter() {
        // Get Rule: bump retain so each dict lives independently of the array.
        let dict = unsafe { RawDict::wrap_under_get_rule(dict_ptr as CFDictionaryRef) };

        let id = unsafe { cf_number_u32(&dict, kCGWindowNumber as *const std::ffi::c_void) }
            .unwrap_or(0);
        let pid = unsafe { cf_number_i32(&dict, kCGWindowOwnerPID as *const std::ffi::c_void) }
            .unwrap_or(0);
        let layer = unsafe { cf_number_i32(&dict, kCGWindowLayer as *const std::ffi::c_void) }
            .unwrap_or(0);

        if id == 0 || layer != 0 || pid == self_pid {
            continue;
        }

        // Filter out zero-alpha or tiny helper windows (e.g. 1x1 offscreen helpers).
        if let Some(alpha) = unsafe { cf_number_f64(&dict, kCGWindowAlpha as *const std::ffi::c_void) } {
            if alpha <= 0.0 {
                continue;
            }
        }
        if let Some((w, h)) = unsafe { cf_bounds_size(&dict, kCGWindowBounds as *const std::ffi::c_void) } {
            if w < 50.0 || h < 50.0 {
                continue;
            }
        }

        let onscreen = unsafe { cf_bool_value(&dict, kCGWindowIsOnscreen as *const std::ffi::c_void) }
            .unwrap_or(false);

        let owner = unsafe {
            cf_string_value(&dict, kCGWindowOwnerName as *const std::ffi::c_void)
                .unwrap_or_else(|| "<unknown>".to_string())
        };
        let title = unsafe {
            cf_string_value(&dict, kCGWindowName as *const std::ffi::c_void)
                .unwrap_or_default()
        };

        result.push(WindowInfo {
            id,
            owner,
            title,
            pid,
            onscreen,
            minimized: false,
        });
    }

    if let Some(facts) = window_server::query_windows(
        &result.iter().map(|window| window.id).collect::<Vec<_>>(),
    ) {
        result.retain_mut(|window| {
            let Some(fact) = facts.get(&window.id) else {
                return window.onscreen;
            };
            if window.title.is_empty() && !fact.title.is_empty() {
                window.title = fact.title.clone();
            }
            window.minimized = fact.is_minimized();
            fact.is_real_window() || window.onscreen
        });
    }

    result
}
