//! Accessibility API bindings for focusing a specific window.
//!
//! Uses the ApplicationServices `AXUIElement` C API to raise a window to the
//! front. This is the reliable way to focus an individual window (not just its
//! owning application) on macOS.
//!
//! Requires Accessibility permission:
//!   System Settings → Privacy & Security → Accessibility

use core_foundation::base::{CFGetTypeID, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::string::CFString;
use std::collections::HashMap;
use std::ffi::c_void;

#[allow(non_camel_case_types)]
type AXUIElementRef = *mut c_void;
#[allow(non_camel_case_types)]
type AXUIElement = AXUIElementRef;

const K_AX_WINDOWS_ATTRIBUTE: &str = "AXWindows";
const K_AX_FOCUSED_WINDOW_ATTRIBUTE: &str = "AXFocusedWindow";
const K_AX_RAISE_ACTION: &str = "AXRaise";
const K_AX_MAIN_ATTRIBUTE: &str = "AXMain";
const K_AX_FOCUSED_ATTRIBUTE: &str = "AXFocused";
const K_AX_MINIMIZED_ATTRIBUTE: &str = "AXMinimized";
const K_AX_FRONTMOST_ATTRIBUTE: &str = "AXFrontmost";
const K_AX_TITLE_ATTRIBUTE: &str = "AXTitle";
const K_AX_CLOSE_BUTTON_ATTRIBUTE: &str = "AXCloseButton";
const K_AX_PRESS_ACTION: &str = "AXPress";
const K_AX_CHILDREN_ATTRIBUTE: &str = "AXChildren";
const K_AX_ROLE_ATTRIBUTE: &str = "AXRole";
const K_AX_TABS_ATTRIBUTE: &str = "AXTabs";
const K_AX_VALUE_ATTRIBUTE: &str = "AXValue";
const K_AX_MANUAL_ACCESSIBILITY_ATTRIBUTE: &str = "AXManualAccessibility";
const K_AX_ENHANCED_UI_ATTRIBUTE: &str = "AXEnhancedUserInterface";

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    pub fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: CFTypeRef) -> bool;
    fn AXUIElementCreateApplication(pid: i32) -> AXUIElement;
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
pub fn ax_is_process_trusted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

/// Check trust and ask macOS to show the Accessibility prompt / register this
/// app in System Settings if it is not trusted.
pub fn ax_is_process_trusted_with_prompt() -> bool {
    unsafe {
        let key = CFString::from_static_string("AXTrustedCheckOptionPrompt");
        let value = CFBoolean::true_value();
        let options = core_foundation::dictionary::CFDictionary::from_CFType_pairs(&[(key, value)]);
        AXIsProcessTrustedWithOptions(options.as_CFTypeRef())
    }
}

unsafe fn copy_attr(element: AXUIElement, attr: &'static str) -> Option<CFTypeRef> {
    let mut value: CFTypeRef = std::ptr::null_mut();
    let attr_s = CFString::from_static_string(attr);
    let result = AXUIElementCopyAttributeValue(element, attr_s.as_CFTypeRef(), &mut value);
    if result != kAXErrorSuccess || value.is_null() {
        None
    } else {
        Some(value) // caller owns (Copy rule)
    }
}

unsafe fn set_attr_bool(element: AXUIElement, attr: &'static str, value: bool) -> bool {
    let attr_s = CFString::from_static_string(attr);
    let b = CFBoolean::from(value);
    AXUIElementSetAttributeValue(element, attr_s.as_CFTypeRef(), b.as_CFTypeRef()) == kAXErrorSuccess
}

unsafe fn get_attr_bool(element: AXUIElement, attr: &'static str) -> Option<bool> {
    let v = copy_attr(element, attr)?;
    if CFGetTypeID(v) == CFBoolean::type_id() {
        Some(bool::from(CFBoolean::wrap_under_create_rule(v as _)))
    } else {
        CFRelease(v);
        None
    }
}

unsafe fn perform_action(element: AXUIElement, action: &'static str) -> bool {
    let action_s = CFString::from_static_string(action);
    AXUIElementPerformAction(element, action_s.as_CFTypeRef()) == kAXErrorSuccess
}

unsafe fn ax_window_number(element: AXUIElement) -> Option<u32> {
    let mut wid: u32 = 0;
    let r = _AXUIElementGetWindow(element, &mut wid);
    if r == kAXErrorSuccess {
        Some(wid)
    } else {
        None
    }
}

/// Return the CGWindowID of the currently focused window for an application.
pub fn ax_focused_window_id(pid: i32) -> Option<u32> {
    unsafe {
        let app = AXUIElementCreateApplication(pid);
        if app.is_null() {
            return None;
        }
        let result = copy_attr(app, K_AX_FOCUSED_WINDOW_ATTRIBUTE).and_then(|v| {
            let id = ax_window_number(v as AXUIElement);
            CFRelease(v);
            id
        });
        CFRelease(app as CFTypeRef);
        result
    }
}

unsafe fn app_windows(app: AXUIElement) -> Option<core_foundation::array::CFArray<*const c_void>> {
    let value = copy_attr(app, K_AX_WINDOWS_ATTRIBUTE)?;
    // Copy rule: value is owned by us.
    Some(core_foundation::array::CFArray::wrap_under_create_rule(
        value as *const _,
    ))
}

unsafe fn activate_app(pid: i32) {
    // Best-effort activation via NSRunningApplication.
    use objc2_app_kit::NSRunningApplication;
    if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) {
        // NSApplicationActivationOptions::ActivateIgnoringOtherApps = 1 << 1 (deprecated name but functional)
        // and ActivateAllWindows = 1 << 0.
        let options = objc2_app_kit::NSApplicationActivationOptions(2);
        let _ = app.activateWithOptions(options);
    }
    // Also set AXFrontmost on the AX app element for reliability.
    let app = AXUIElementCreateApplication(pid);
    if !app.is_null() {
        let _ = set_attr_bool(app, K_AX_FRONTMOST_ATTRIBUTE, true);
        CFRelease(app as CFTypeRef);
    }
}

/// Focus a specific window (identified by its owner PID and CGWindowID).
pub fn ax_focus_window(pid: i32, window_id: u32) -> bool {
    unsafe {
        activate_app(pid);

        let app = AXUIElementCreateApplication(pid);
        if app.is_null() {
            return false;
        }

        // Keep `windows_arr` alive for the duration of `ax_focus_window` so the
        // `AXUIElement` pointers inside `windows` remain valid.
        let windows_arr = app_windows(app);
        let windows: Vec<AXUIElement> = windows_arr
            .as_ref()
            .map(|arr| {
                arr.get_all_values()
                    .into_iter()
                    .map(|p| p as *mut c_void)
                    .collect()
            })
            .unwrap_or_default();
        let mut found = false;

        for win in &windows {
            let matches = ax_window_number(*win) == Some(window_id);
            if !matches {
                continue;
            }
            found = true;
            // Unminimize if needed.
            if let Some(v) = copy_attr(*win, K_AX_MINIMIZED_ATTRIBUTE) {
                let b: CFBoolean = CFBoolean::wrap_under_create_rule(v as _);
                if bool::from(b) {
                    let _ = set_attr_bool(*win, K_AX_MINIMIZED_ATTRIBUTE, false);
                }
            }
            let _ = set_attr_bool(*win, K_AX_MAIN_ATTRIBUTE, true);
            let _ = set_attr_bool(*win, K_AX_FOCUSED_ATTRIBUTE, true);
            let _ = perform_action(*win, K_AX_RAISE_ACTION);
            break;
        }

        // Fallback: if we couldn't match by number, raise the first window only
        // (better than raising all windows in order, which focused the last).
        if !found {
            if let Some(win) = windows.first() {
                let _ = perform_action(*win, K_AX_RAISE_ACTION);
            }
        }

        CFRelease(app as CFTypeRef);
        found || !windows.is_empty()
    }
}

/// Enrich window titles/minimized state via Accessibility (`AXTitle`, `AXMinimized`),
/// and drop off-screen entries that do not correspond to real AX windows (such as
/// cached/background helper windows).
pub fn ax_enrich_and_filter_windows(windows: &mut Vec<crate::windows::WindowInfo>) {
    let mut by_pid: HashMap<i32, Vec<usize>> = HashMap::new();
    for (idx, w) in windows.iter().enumerate() {
        if (w.title.is_empty() || !w.onscreen) && w.pid > 0 {
            by_pid.entry(w.pid).or_default().push(idx);
        }
    }

    let mut keep = vec![true; windows.len()];

    unsafe {
        for (pid, indices) in by_pid {
            let app = AXUIElementCreateApplication(pid);
            if app.is_null() {
                for idx in indices {
                    if !windows[idx].onscreen {
                        keep[idx] = false;
                    }
                }
                continue;
            }
            let mut info_by_id: HashMap<u32, (Option<String>, bool)> = HashMap::new();
            if let Some(windows_arr) = app_windows(app) {
                for p in windows_arr.get_all_values() {
                    let win = p as AXUIElement;
                    let Some(wid) = ax_window_number(win) else {
                        continue;
                    };
                    let title = copy_attr(win, K_AX_TITLE_ATTRIBUTE).and_then(|v| {
                        if CFGetTypeID(v) == CFString::type_id() {
                            let s = CFString::wrap_under_create_rule(v as _).to_string();
                            if s.is_empty() { None } else { Some(s) }
                        } else {
                            CFRelease(v);
                            None
                        }
                    });
                    let minimized = copy_attr(win, K_AX_MINIMIZED_ATTRIBUTE)
                        .map(|v| {
                            if CFGetTypeID(v) == CFBoolean::type_id() {
                                bool::from(CFBoolean::wrap_under_create_rule(v as _))
                            } else {
                                CFRelease(v);
                                false
                            }
                        })
                        .unwrap_or(false);
                    info_by_id.insert(wid, (title, minimized));
                }
            }
            CFRelease(app as CFTypeRef);

            for idx in indices {
                if let Some((title, minimized)) = info_by_id.get(&windows[idx].id) {
                    if windows[idx].title.is_empty() {
                        if let Some(t) = title {
                            windows[idx].title = t.clone();
                        }
                    }
                    windows[idx].minimized = *minimized;
                } else if !windows[idx].onscreen {
                    keep[idx] = false;
                }
            }
        }
    }

    let mut i = 0;
    windows.retain(|_| {
        let k = keep[i];
        i += 1;
        k
    });
}

/// Close a specific window by pressing its `AXCloseButton`.
pub fn ax_close_window(pid: i32, window_id: u32) -> bool {
    unsafe {
        let app = AXUIElementCreateApplication(pid);
        if app.is_null() {
            return false;
        }
        let mut closed = false;
        if let Some(windows_arr) = app_windows(app) {
            for p in windows_arr.get_all_values() {
                let win = p as AXUIElement;
                if ax_window_number(win) == Some(window_id) {
                    if let Some(btn_ref) = copy_attr(win, K_AX_CLOSE_BUTTON_ATTRIBUTE) {
                        closed = perform_action(btn_ref as AXUIElement, K_AX_PRESS_ACTION);
                        CFRelease(btn_ref);
                    }
                    break;
                }
            }
        }
        CFRelease(app as CFTypeRef);
        closed
    }
}

/// Toggle `AXMinimized` on a specific window. Returns the new minimized state on success.
pub fn ax_toggle_minimize_window(pid: i32, window_id: u32) -> Option<bool> {
    unsafe {
        let app = AXUIElementCreateApplication(pid);
        if app.is_null() {
            return None;
        }
        let mut result = None;
        if let Some(windows_arr) = app_windows(app) {
            for p in windows_arr.get_all_values() {
                let win = p as AXUIElement;
                if ax_window_number(win) == Some(window_id) {
                    let cur = copy_attr(win, K_AX_MINIMIZED_ATTRIBUTE)
                        .map(|v| {
                            if CFGetTypeID(v) == CFBoolean::type_id() {
                                bool::from(CFBoolean::wrap_under_create_rule(v as _))
                            } else {
                                CFRelease(v);
                                false
                            }
                        })
                        .unwrap_or(false);
                    let next = !cur;
                    if set_attr_bool(win, K_AX_MINIMIZED_ATTRIBUTE, next) {
                        result = Some(next);
                    }
                    break;
                }
            }
        }
        CFRelease(app as CFTypeRef);
        result
    }
}

/// Request termination of the owning application via `NSRunningApplication`.
pub fn quit_app(pid: i32) -> bool {
    use objc2_app_kit::NSRunningApplication;
    if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) {
        app.terminate()
    } else {
        false
    }
}

/// Information about a browser/app tab discovered via Accessibility (`AXTabGroup`).
#[derive(Debug, Clone)]
pub struct TabInfo {
    pub title: String,
    pub index: usize,
    pub active: bool,
}

unsafe fn ax_string_attr(element: AXUIElement, attr: &'static str) -> Option<String> {
    let v = copy_attr(element, attr)?;
    if CFGetTypeID(v) == CFString::type_id() {
        Some(CFString::wrap_under_create_rule(v as _).to_string())
    } else {
        CFRelease(v);
        None
    }
}

/// BFS for the first `AXTabGroup` inside `root` (bounded to avoid huge DOM walks).
unsafe fn find_tab_group(root: AXUIElement) -> Option<AXUIElement> {
    use core_foundation::array::CFArray;
    use std::collections::VecDeque;

    let mut queue: VecDeque<(AXUIElement, usize)> = VecDeque::new();
    // Retain root so every item in `retained` is uniformly owned and released.
    extern "C" {
        fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    }
    CFRetain(root as CFTypeRef);
    queue.push_back((root, 0));

    let mut owned: Vec<AXUIElement> = vec![root];
    let mut found: Option<AXUIElement> = None;
    let mut visited = 0usize;

    while let Some((elem, depth)) = queue.pop_front() {
        visited += 1;
        if visited > 2000 {
            break;
        }
        if depth > 0 {
            if let Some(role) = ax_string_attr(elem, K_AX_ROLE_ATTRIBUTE) {
                if role == "AXTabGroup" {
                    CFRetain(elem as CFTypeRef);
                    found = Some(elem);
                    break;
                }
                // Never descend into webpage DOMs; browser tabs live in app chrome.
                if role == "AXWebArea" {
                    continue;
                }
            }
        }
        if depth >= 12 {
            continue;
        }
        if let Some(children_ref) = copy_attr(elem, K_AX_CHILDREN_ATTRIBUTE) {
            let arr: CFArray<*const c_void> = CFArray::wrap_under_create_rule(children_ref as _);
            for p in arr.get_all_values() {
                let child = p as AXUIElement;
                CFRetain(child as CFTypeRef);
                owned.push(child);
                queue.push_back((child, depth + 1));
            }
        }
    }

    for elem in owned {
        CFRelease(elem as CFTypeRef);
    }
    found
}

unsafe fn tab_elements_in_group(
    tab_group: AXUIElement,
) -> Option<core_foundation::array::CFArray<*const c_void>> {
    use core_foundation::array::CFArray;
    if let Some(tabs_ref) = copy_attr(tab_group, K_AX_TABS_ATTRIBUTE) {
        return Some(CFArray::wrap_under_create_rule(tabs_ref as _));
    }
    let children_ref = copy_attr(tab_group, K_AX_CHILDREN_ATTRIBUTE)?;
    Some(CFArray::wrap_under_create_rule(children_ref as _))
}

unsafe fn collect_tabs_with_retry(
    app: AXUIElement,
    window_id: u32,
    attempts: usize,
) -> Vec<TabInfo> {
    let mut tabs = Vec::new();
    for attempt in 0..attempts {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        tabs = collect_tabs_for_window(app, window_id);
        if !tabs.is_empty() {
            break;
        }
    }
    tabs
}

/// Try to load the AX tab tree for `window_id`, enabling lazy accessibility on
/// Chromium/Electron (`AXManualAccessibility`) and Firefox/Gecko
/// (`AXEnhancedUserInterface`, plus reading the app's AXRole as modern Firefox
/// enables accessibility when its role is queried).
///
/// Returns the tabs and, if we temporarily turned on Firefox's enhanced UI,
/// the previous value that the caller must restore after using the tree.
unsafe fn load_tabs_for_window(
    app: AXUIElement,
    window_id: u32,
) -> (Vec<TabInfo>, Option<bool>) {
    // Trigger lazy Firefox accessibility (Mozilla bug 1845364).
    let _ = ax_string_attr(app, K_AX_ROLE_ATTRIBUTE);

    let mut tabs = collect_tabs_for_window(app, window_id);
    if !tabs.is_empty() {
        return (tabs, None);
    }

    // Chromium / Electron opt-in. Their AX tree can also populate
    // asynchronously after `AXManualAccessibility` is toggled.
    if set_attr_bool(app, K_AX_MANUAL_ACCESSIBILITY_ATTRIBUTE, true) {
        tabs = collect_tabs_with_retry(app, window_id, 8);
        if !tabs.is_empty() {
            return (tabs, None);
        }
    }

    // Firefox/Gecko historically only enables its AX tree for VoiceOver, via
    // AXEnhancedUserInterface. Firefox's tab strip may populate asynchronously.
    let prev = get_attr_bool(app, K_AX_ENHANCED_UI_ATTRIBUTE).unwrap_or(false);
    let changed = if !prev {
        set_attr_bool(app, K_AX_ENHANCED_UI_ATTRIBUTE, true)
    } else {
        true
    };
    if changed {
        tabs = collect_tabs_with_retry(app, window_id, 10);
    }

    if !prev && changed {
        (tabs, Some(false))
    } else {
        (tabs, None)
    }
}

unsafe fn restore_enhanced_ui(app: AXUIElement, restore: Option<bool>) {
    if let Some(prev) = restore {
        let _ = set_attr_bool(app, K_AX_ENHANCED_UI_ATTRIBUTE, prev);
    }
}

/// List tabs exposed via Accessibility (`AXTabGroup`) for a specific window.
pub fn ax_window_tabs(pid: i32, window_id: u32) -> Vec<TabInfo> {
    unsafe {
        let app = AXUIElementCreateApplication(pid);
        if app.is_null() {
            return Vec::new();
        }
        let (tabs, restore) = load_tabs_for_window(app, window_id);
        restore_enhanced_ui(app, restore);
        CFRelease(app as CFTypeRef);
        tabs
    }
}

unsafe fn collect_tabs_for_window(app: AXUIElement, window_id: u32) -> Vec<TabInfo> {
    let mut tabs = Vec::new();
    if let Some(windows_arr) = app_windows(app) {
        for p in windows_arr.get_all_values() {
            let win = p as AXUIElement;
            if ax_window_number(win) != Some(window_id) {
                continue;
            }
            if let Some(group) = find_tab_group(win) {
                if let Some(tab_arr) = tab_elements_in_group(group) {
                    let mut tab_idx = 0usize;
                    for tp in tab_arr.get_all_values() {
                        let tab_el = tp as AXUIElement;
                        let role = ax_string_attr(tab_el, K_AX_ROLE_ATTRIBUTE)
                            .unwrap_or_default();
                        if role != "AXRadioButton" && role != "AXTab" {
                            continue;
                        }
                        let title = ax_string_attr(tab_el, K_AX_TITLE_ATTRIBUTE)
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| format!("Tab {}", tab_idx + 1));
                        let active = copy_attr(tab_el, K_AX_VALUE_ATTRIBUTE)
                            .map(|v| {
                                use core_foundation::number::CFNumber;
                                if CFGetTypeID(v) == CFNumber::type_id() {
                                    CFNumber::wrap_under_create_rule(v as _)
                                        .to_i32()
                                        .unwrap_or(0)
                                        == 1
                                } else {
                                    CFRelease(v);
                                    false
                                }
                            })
                            .unwrap_or(false);
                        tabs.push(TabInfo {
                            title,
                            index: tab_idx,
                            active,
                        });
                        tab_idx += 1;
                    }
                }
                CFRelease(group as CFTypeRef);
            }
            break;
        }
    }
    tabs
}

/// Focus `window_id` and activate its `tab_index`-th tab via `AXPress`.
pub fn ax_select_window_tab(pid: i32, window_id: u32, tab_index: usize) -> bool {
    let _ = ax_focus_window(pid, window_id);
    unsafe {
        let app = AXUIElementCreateApplication(pid);
        if app.is_null() {
            return false;
        }
        // Ensure Firefox/Chromium have populated their AX tab strip before we
        // look for the tab group.
        let (_, restore) = load_tabs_for_window(app, window_id);
        let mut pressed = false;
        if let Some(windows_arr) = app_windows(app) {
            for p in windows_arr.get_all_values() {
                let win = p as AXUIElement;
                if ax_window_number(win) != Some(window_id) {
                    continue;
                }
                if let Some(group) = find_tab_group(win) {
                    if let Some(tab_arr) = tab_elements_in_group(group) {
                        let mut cur = 0usize;
                        for tp in tab_arr.get_all_values() {
                            let tab_el = tp as AXUIElement;
                            let role = ax_string_attr(tab_el, K_AX_ROLE_ATTRIBUTE)
                                .unwrap_or_default();
                            if role != "AXRadioButton" && role != "AXTab" {
                                continue;
                            }
                            if cur == tab_index {
                                pressed = perform_action(tab_el, K_AX_PRESS_ACTION);
                                break;
                            }
                            cur += 1;
                        }
                    }
                    CFRelease(group as CFTypeRef);
                }
                break;
            }
        }
        restore_enhanced_ui(app, restore);
        CFRelease(app as CFTypeRef);
        pressed
    }
}

/// Diagnostic: dump the AX tree shape for a Firefox/Gecko window.
pub fn ax_debug_tree(pid: i32, window_id: u32) -> String {
    use core_foundation::array::CFArray;
    use std::collections::{HashMap, VecDeque};
    let mut out = String::new();
    unsafe {
        let app = AXUIElementCreateApplication(pid);
        if app.is_null() {
            return "app is null".to_string();
        }
        let prev_manual = get_attr_bool(app, K_AX_MANUAL_ACCESSIBILITY_ATTRIBUTE).unwrap_or(false);
        let prev_enhanced = get_attr_bool(app, K_AX_ENHANCED_UI_ATTRIBUTE).unwrap_or(false);
        out.push_str(&format!(
            "app role={:?} manual={:?} enhanced={:?}\n",
            ax_string_attr(app, K_AX_ROLE_ATTRIBUTE),
            prev_manual,
            prev_enhanced,
        ));
        let _ = ax_string_attr(app, K_AX_ROLE_ATTRIBUTE);
        let _ = set_attr_bool(app, K_AX_MANUAL_ACCESSIBILITY_ATTRIBUTE, true);
        let _ = set_attr_bool(app, K_AX_ENHANCED_UI_ATTRIBUTE, true);
        std::thread::sleep(std::time::Duration::from_millis(200));
        out.push_str(&format!(
            "after enable: app role={:?} manual={:?} enhanced={:?}\n",
            ax_string_attr(app, K_AX_ROLE_ATTRIBUTE),
            get_attr_bool(app, K_AX_MANUAL_ACCESSIBILITY_ATTRIBUTE),
            get_attr_bool(app, K_AX_ENHANCED_UI_ATTRIBUTE),
        ));
        if let Some(windows_arr) = app_windows(app) {
            let vals = windows_arr.get_all_values();
            out.push_str(&format!("app windows={}\n", vals.len()));
            for p in vals {
                let win = p as AXUIElement;
                out.push_str(&format!(
                    "  win id={:?} role={:?} title={:?}\n",
                    ax_window_number(win),
                    ax_string_attr(win, K_AX_ROLE_ATTRIBUTE),
                    ax_string_attr(win, K_AX_TITLE_ATTRIBUTE),
                ));
                if ax_window_number(win) != Some(window_id) {
                    continue;
                }
                let mut counts: HashMap<String, usize> = HashMap::new();
                let mut queue: VecDeque<(AXUIElement, usize)> = VecDeque::new();
                CFRetain(win);
                queue.push_back((win, 0));
                let mut owned = vec![win];
                let mut interesting = Vec::new();
                let mut visited = 0;
                while let Some((elem, depth)) = queue.pop_front() {
                    visited += 1;
                    if visited > 3000 { break; }
                    let role = ax_string_attr(elem, K_AX_ROLE_ATTRIBUTE).unwrap_or_default();
                    *counts.entry(role.clone()).or_default() += 1;
                    if role.contains("Tab") || role.contains("Radio") {
                        interesting.push(format!(
                            "d{} role={} sub={:?} title={:?}",
                            depth,
                            role,
                            ax_string_attr(elem, "AXSubrole"),
                            ax_string_attr(elem, K_AX_TITLE_ATTRIBUTE),
                        ));
                    }
                    if depth >= 12 { continue; }
                    if let Some(children_ref) = copy_attr(elem, K_AX_CHILDREN_ATTRIBUTE) {
                        let arr: CFArray<*const c_void> =
                            CFArray::wrap_under_create_rule(children_ref as _);
                        for cp in arr.get_all_values() {
                            let child = cp as AXUIElement;
                            CFRetain(child);
                            owned.push(child);
                            queue.push_back((child, depth + 1));
                        }
                    }
                }
                for e in owned { CFRelease(e); }
                let mut role_list: Vec<_> = counts.into_iter().collect();
                role_list.sort_by_key(|(k, _)| k.clone());
                out.push_str(&format!("  visited={} roles={:?}\n", visited, role_list));
                for line in interesting.iter().take(80) {
                    out.push_str(&format!("  {}\n", line));
                }
            }
        }
        if !prev_manual {
            let _ = set_attr_bool(app, K_AX_MANUAL_ACCESSIBILITY_ATTRIBUTE, false);
        }
        if !prev_enhanced {
            let _ = set_attr_bool(app, K_AX_ENHANCED_UI_ATTRIBUTE, false);
        }
        CFRelease(app as CFTypeRef);
    }
    out
}
