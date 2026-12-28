//! Low-level macOS Accessibility (AXUIElement) platform helpers.

use core_foundation::base::{CFGetTypeID, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::string::CFString;
use std::ffi::c_void;

#[allow(non_camel_case_types)]
pub(crate) type AXUIElementRef = *mut c_void;
#[allow(non_camel_case_types)]
pub(crate) type AXUIElement = AXUIElementRef;

pub(crate) const K_AX_WINDOWS_ATTRIBUTE: &str = "AXWindows";
pub(crate) const K_AX_FOCUSED_WINDOW_ATTRIBUTE: &str = "AXFocusedWindow";
pub(crate) const K_AX_MAIN_WINDOW_ATTRIBUTE: &str = "AXMainWindow";
pub(crate) const K_AX_RAISE_ACTION: &str = "AXRaise";
pub(crate) const K_AX_MAIN_ATTRIBUTE: &str = "AXMain";
pub(crate) const K_AX_FOCUSED_ATTRIBUTE: &str = "AXFocused";
pub(crate) const K_AX_MINIMIZED_ATTRIBUTE: &str = "AXMinimized";
pub(crate) const K_AX_FRONTMOST_ATTRIBUTE: &str = "AXFrontmost";
pub(crate) const K_AX_TITLE_ATTRIBUTE: &str = "AXTitle";
pub(crate) const K_AX_DESCRIPTION_ATTRIBUTE: &str = "AXDescription";
pub(crate) const K_AX_SUBROLE_ATTRIBUTE: &str = "AXSubrole";
pub(crate) const K_AX_CLOSE_BUTTON_ATTRIBUTE: &str = "AXCloseButton";
pub(crate) const K_AX_PRESS_ACTION: &str = "AXPress";
pub(crate) const K_AX_CHILDREN_ATTRIBUTE: &str = "AXChildren";
pub(crate) const K_AX_ROLE_ATTRIBUTE: &str = "AXRole";
pub(crate) const K_AX_TABS_ATTRIBUTE: &str = "AXTabs";
pub(crate) const K_AX_VALUE_ATTRIBUTE: &str = "AXValue";
pub(crate) const K_AX_MANUAL_ACCESSIBILITY_ATTRIBUTE: &str = "AXManualAccessibility";
pub(crate) const K_AX_ENHANCED_UI_ATTRIBUTE: &str = "AXEnhancedUserInterface";

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    pub fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: CFTypeRef) -> bool;
    pub(crate) fn AXUIElementCreateApplication(pid: i32) -> AXUIElement;
    fn AXUIElementCopyAttributeValue(
        element: AXUIElement,
        attribute: CFTypeRef,
        value: *mut CFTypeRef,
    ) -> i32;
    fn AXUIElementPerformAction(element: AXUIElement, action: CFTypeRef) -> i32;
    fn AXUIElementSetAttributeValue(
        element: AXUIElement,
        attribute: CFTypeRef,
        value: CFTypeRef,
    ) -> i32;
    // Private but widely used: returns the CGWindowNumber for an AX window.
    fn _AXUIElementGetWindow(element: AXUIElement, window_id: *mut u32) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(cf: CFTypeRef);
    fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
}

#[allow(non_upper_case_globals)]
const kAXErrorSuccess: i32 = 0;

/// Check whether the current process has Accessibility permission.
pub(crate) fn is_process_trusted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

/// Check trust and ask macOS to show the Accessibility prompt / register this
/// app in System Settings if it is not trusted.
pub(crate) fn is_process_trusted_with_prompt() -> bool {
    unsafe {
        let key = CFString::from_static_string("AXTrustedCheckOptionPrompt");
        let value = CFBoolean::true_value();
        let options = core_foundation::dictionary::CFDictionary::from_CFType_pairs(&[(key, value)]);
        AXIsProcessTrustedWithOptions(options.as_CFTypeRef())
    }
}

pub(crate) unsafe fn cf_release(cf: CFTypeRef) {
    CFRelease(cf);
}

pub(crate) unsafe fn cf_retain(cf: CFTypeRef) -> CFTypeRef {
    CFRetain(cf)
}

pub(crate) unsafe fn copy_attr(element: AXUIElement, attr: &'static str) -> Option<CFTypeRef> {
    let mut value: CFTypeRef = std::ptr::null_mut();
    let attr_s = CFString::from_static_string(attr);
    let result = AXUIElementCopyAttributeValue(element, attr_s.as_CFTypeRef(), &mut value);
    if result != kAXErrorSuccess || value.is_null() {
        None
    } else {
        Some(value) // caller owns (Copy rule)
    }
}

pub(crate) unsafe fn set_attr_bool(element: AXUIElement, attr: &'static str, value: bool) -> bool {
    let attr_s = CFString::from_static_string(attr);
    let b = CFBoolean::from(value);
    AXUIElementSetAttributeValue(element, attr_s.as_CFTypeRef(), b.as_CFTypeRef()) == kAXErrorSuccess
}

pub(crate) unsafe fn get_attr_bool(element: AXUIElement, attr: &'static str) -> Option<bool> {
    let v = copy_attr(element, attr)?;
    if CFGetTypeID(v) == CFBoolean::type_id() {
        Some(bool::from(CFBoolean::wrap_under_create_rule(v as _)))
    } else {
        CFRelease(v);
        None
    }
}

pub(crate) unsafe fn perform_action(element: AXUIElement, action: &'static str) -> bool {
    let action_s = CFString::from_static_string(action);
    AXUIElementPerformAction(element, action_s.as_CFTypeRef()) == kAXErrorSuccess
}

pub(crate) unsafe fn ax_window_number(element: AXUIElement) -> Option<u32> {
    let mut wid: u32 = 0;
    let r = _AXUIElementGetWindow(element, &mut wid);
    if r == kAXErrorSuccess {
        Some(wid)
    } else {
        None
    }
}

/// Return the CGWindowID of the currently focused window for an application.
pub(crate) fn focused_window_id(pid: i32) -> Option<u32> {
    unsafe {
        with_ax_app(pid, |app| {
            copy_attr(app, K_AX_FOCUSED_WINDOW_ATTRIBUTE).and_then(|v| {
                let id = ax_window_number(v as AXUIElement);
                CFRelease(v);
                id
            })
        })
        .flatten()
    }
}

/// Create an `AXUIElement` for `pid`, run `f`, and release it afterward.
pub(crate) unsafe fn with_ax_app<R>(pid: i32, f: impl FnOnce(AXUIElement) -> R) -> Option<R> {
    let app = AXUIElementCreateApplication(pid);
    if app.is_null() {
        return None;
    }
    let result = f(app);
    CFRelease(app as CFTypeRef);
    Some(result)
}

/// Find the AX window matching `window_id` and run `f` while the owning array
/// is still alive. Returns true if the window was found.
pub(crate) unsafe fn with_ax_window(
    app: AXUIElement,
    window_id: u32,
    f: impl FnOnce(AXUIElement),
) -> bool {
    let Some(windows_arr) = app_windows(app) else {
        return false;
    };
    for p in windows_arr.get_all_values() {
        let win = p as AXUIElement;
        if ax_window_number(win) == Some(window_id) {
            f(win);
            return true;
        }
    }
    false
}

pub(crate) unsafe fn app_windows(
    app: AXUIElement,
) -> Option<core_foundation::array::CFArray<*const c_void>> {
    let value = copy_attr(app, K_AX_WINDOWS_ATTRIBUTE)?;
    // Copy rule: value is owned by us.
    Some(core_foundation::array::CFArray::wrap_under_create_rule(
        value as *const _,
    ))
}

pub(crate) unsafe fn ax_string_attr(element: AXUIElement, attr: &'static str) -> Option<String> {
    let v = copy_attr(element, attr)?;
    if CFGetTypeID(v) == CFString::type_id() {
        Some(CFString::wrap_under_create_rule(v as _).to_string())
    } else {
        CFRelease(v);
        None
    }
}
