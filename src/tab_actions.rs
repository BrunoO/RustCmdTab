//! Browser tab discovery and actions via Accessibility.

use crate::platform_ax::{
    ax_string_attr, cf_release, cf_retain, copy_attr, get_attr_bool, perform_action,
    set_attr_bool, with_ax_app, with_ax_window, AXUIElement, K_AX_CHILDREN_ATTRIBUTE,
    K_AX_CLOSE_BUTTON_ATTRIBUTE, K_AX_DESCRIPTION_ATTRIBUTE, K_AX_ENHANCED_UI_ATTRIBUTE,
    K_AX_MANUAL_ACCESSIBILITY_ATTRIBUTE, K_AX_PRESS_ACTION, K_AX_ROLE_ATTRIBUTE,
    K_AX_SUBROLE_ATTRIBUTE, K_AX_TABS_ATTRIBUTE, K_AX_TITLE_ATTRIBUTE, K_AX_VALUE_ATTRIBUTE,
};
#[cfg(feature = "diagnostics")]
use crate::platform_ax::{app_windows, ax_window_number};
use crate::window_actions::focus_window;
use core_foundation::base::{CFGetTypeID, TCFType};
use core_foundation::array::CFArray;
use std::ffi::c_void;

/// Information about a browser/app tab discovered via Accessibility (`AXTabGroup`).
#[derive(Debug, Clone)]
pub(crate) struct TabInfo {
    pub(crate) title: String,
    pub(crate) index: usize,
    pub(crate) active: bool,
}

unsafe fn find_tab_group(root: AXUIElement) -> Option<AXUIElement> {
    use std::collections::VecDeque;

    let mut queue: VecDeque<(AXUIElement, usize)> = VecDeque::new();
    cf_retain(root as _);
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
                    cf_retain(elem as _);
                    found = Some(elem);
                    break;
                }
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
                cf_retain(child as _);
                owned.push(child);
                queue.push_back((child, depth + 1));
            }
        }
    }

    for elem in owned {
        cf_release(elem as _);
    }
    found
}

unsafe fn tab_elements_in_group(tab_group: AXUIElement) -> Option<CFArray<*const c_void>> {
    if let Some(tabs_ref) = copy_attr(tab_group, K_AX_TABS_ATTRIBUTE) {
        return Some(CFArray::wrap_under_create_rule(tabs_ref as _));
    }
    let children_ref = copy_attr(tab_group, K_AX_CHILDREN_ATTRIBUTE)?;
    Some(CFArray::wrap_under_create_rule(children_ref as _))
}

unsafe fn for_each_tab(tab_group: AXUIElement, mut f: impl FnMut(usize, AXUIElement) -> bool) {
    let Some(tab_arr) = tab_elements_in_group(tab_group) else {
        return;
    };
    let mut tab_idx = 0usize;
    for tp in tab_arr.get_all_values() {
        let tab_el = tp as AXUIElement;
        let role = ax_string_attr(tab_el, K_AX_ROLE_ATTRIBUTE).unwrap_or_default();
        if role != "AXRadioButton" && role != "AXTab" {
            continue;
        }
        let keep_going = f(tab_idx, tab_el);
        tab_idx += 1;
        if !keep_going {
            break;
        }
    }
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

unsafe fn load_tabs_for_window(
    app: AXUIElement,
    window_id: u32,
) -> (Vec<TabInfo>, Option<bool>) {
    let _ = ax_string_attr(app, K_AX_ROLE_ATTRIBUTE);

    let mut tabs = collect_tabs_for_window(app, window_id);
    if !tabs.is_empty() {
        return (tabs, None);
    }

    if set_attr_bool(app, K_AX_MANUAL_ACCESSIBILITY_ATTRIBUTE, true) {
        tabs = collect_tabs_with_retry(app, window_id, 8);
        if !tabs.is_empty() {
            return (tabs, None);
        }
    }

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

pub(crate) fn window_tabs(pid: i32, window_id: u32) -> Vec<TabInfo> {
    unsafe {
        with_ax_app(pid, |app| {
            let (tabs, restore) = load_tabs_for_window(app, window_id);
            restore_enhanced_ui(app, restore);
            tabs
        })
        .unwrap_or_default()
    }
}

unsafe fn collect_tabs_for_window(app: AXUIElement, window_id: u32) -> Vec<TabInfo> {
    let mut tabs = Vec::new();
    with_ax_window(app, window_id, |win| {
        if let Some(group) = find_tab_group(win) {
            for_each_tab(group, |tab_idx, tab_el| {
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
                            cf_release(v);
                            false
                        }
                    })
                    .unwrap_or(false);
                tabs.push(TabInfo {
                    title,
                    index: tab_idx,
                    active,
                });
                true
            });
            cf_release(group as _);
        }
    });
    tabs
}

pub(crate) fn select_tab(pid: i32, window_id: u32, tab_index: usize) -> bool {
    let _ = focus_window(pid, window_id);
    unsafe {
        with_ax_app(pid, |app| {
            let (_, restore) = load_tabs_for_window(app, window_id);
            let mut pressed = false;
            with_ax_window(app, window_id, |win| {
                if let Some(group) = find_tab_group(win) {
                    for_each_tab(group, |cur, tab_el| {
                        if cur == tab_index {
                            pressed = perform_action(tab_el, K_AX_PRESS_ACTION);
                            false
                        } else {
                            true
                        }
                    });
                    cf_release(group as _);
                }
            });
            restore_enhanced_ui(app, restore);
            pressed
        })
        .unwrap_or(false)
    }
}

pub(crate) fn close_tab(pid: i32, window_id: u32, tab_index: usize) -> bool {
    unsafe {
        with_ax_app(pid, |app| {
            let (_, restore) = load_tabs_for_window(app, window_id);
            let mut closed = false;
            with_ax_window(app, window_id, |win| {
                if let Some(group) = find_tab_group(win) {
                    for_each_tab(group, |cur, tab_el| {
                        if cur == tab_index {
                            closed = press_close_button(tab_el, 2);
                            false
                        } else {
                            true
                        }
                    });
                    cf_release(group as _);
                }
            });
            restore_enhanced_ui(app, restore);
            closed
        })
        .unwrap_or(false)
    }
}

unsafe fn press_close_button(element: AXUIElement, depth: usize) -> bool {
    if let Some(btn_ref) = copy_attr(element, K_AX_CLOSE_BUTTON_ATTRIBUTE) {
        let pressed = perform_action(btn_ref as AXUIElement, K_AX_PRESS_ACTION);
        cf_release(btn_ref);
        if pressed {
            return true;
        }
    }
    if depth == 0 {
        return false;
    }
    let Some(children_ref) = copy_attr(element, K_AX_CHILDREN_ATTRIBUTE) else {
        return false;
    };
    let arr: CFArray<*const c_void> = CFArray::wrap_under_create_rule(children_ref as _);
    for p in arr.get_all_values() {
        let child = p as AXUIElement;
        if is_close_button(child) && perform_action(child, K_AX_PRESS_ACTION) {
            return true;
        }
        if press_close_button(child, depth - 1) {
            return true;
        }
    }
    false
}

unsafe fn is_close_button(element: AXUIElement) -> bool {
    let role = ax_string_attr(element, K_AX_ROLE_ATTRIBUTE).unwrap_or_default();
    if role != "AXButton" && role != "AXCloseButton" {
        return false;
    }
    if ax_string_attr(element, K_AX_SUBROLE_ATTRIBUTE).as_deref() == Some("AXCloseButton") {
        return true;
    }
    for attr in [K_AX_TITLE_ATTRIBUTE, K_AX_DESCRIPTION_ATTRIBUTE] {
        if let Some(text) = ax_string_attr(element, attr) {
            if text.to_lowercase().contains("close") {
                return true;
            }
        }
    }
    false
}

#[cfg(feature = "diagnostics")]
pub(crate) fn debug_tree(pid: i32, window_id: u32) -> String {
    let mut out = String::new();
    unsafe {
        let app = crate::platform_ax::AXUIElementCreateApplication(pid);
        if app.is_null() {
            return "app is null".to_string();
        }
        let prev_manual = get_attr_bool(app, K_AX_MANUAL_ACCESSIBILITY_ATTRIBUTE).unwrap_or(false);
        let prev_enhanced = get_attr_bool(app, K_AX_ENHANCED_UI_ATTRIBUTE).unwrap_or(false);
        out.push_str(&debug_app_state("", app, prev_manual, prev_enhanced));
        let _ = ax_string_attr(app, K_AX_ROLE_ATTRIBUTE);
        let _ = set_attr_bool(app, K_AX_MANUAL_ACCESSIBILITY_ATTRIBUTE, true);
        let _ = set_attr_bool(app, K_AX_ENHANCED_UI_ATTRIBUTE, true);
        std::thread::sleep(std::time::Duration::from_millis(200));
        out.push_str(&debug_app_state(
            "after enable: ",
            app,
            prev_manual,
            prev_enhanced,
        ));

        if let Some(windows_arr) = app_windows(app) {
            let vals = windows_arr.get_all_values();
            out.push_str(&format!("app windows={}\n", vals.len()));
            for p in vals {
                let win = p as AXUIElement;
                out.push_str(&debug_window_line(win));
                if ax_window_number(win) == Some(window_id) {
                    out.push_str(&debug_tree_for_window(win));
                    break;
                }
            }
        }

        if !prev_manual {
            let _ = set_attr_bool(app, K_AX_MANUAL_ACCESSIBILITY_ATTRIBUTE, false);
        }
        if !prev_enhanced {
            let _ = set_attr_bool(app, K_AX_ENHANCED_UI_ATTRIBUTE, false);
        }
        cf_release(app as _);
    }
    out
}

#[cfg(feature = "diagnostics")]
unsafe fn debug_app_state(
    prefix: &str,
    app: AXUIElement,
    manual: bool,
    enhanced: bool,
) -> String {
    format!(
        "{}app role={:?} manual={:?} enhanced={:?}\n",
        prefix,
        ax_string_attr(app, K_AX_ROLE_ATTRIBUTE),
        manual,
        enhanced,
    )
}

#[cfg(feature = "diagnostics")]
unsafe fn debug_window_line(win: AXUIElement) -> String {
    format!(
        "  win id={:?} role={:?} title={:?}\n",
        ax_window_number(win),
        ax_string_attr(win, K_AX_ROLE_ATTRIBUTE),
        ax_string_attr(win, K_AX_TITLE_ATTRIBUTE),
    )
}

#[cfg(feature = "diagnostics")]
unsafe fn debug_tree_for_window(win: AXUIElement) -> String {
    use std::collections::{HashMap, VecDeque};
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut queue: VecDeque<(AXUIElement, usize)> = VecDeque::new();
    cf_retain(win as _);
    queue.push_back((win, 0));
    let mut owned = vec![win];
    let mut interesting = Vec::new();
    let mut visited = 0;

    while let Some((elem, depth)) = queue.pop_front() {
        visited += 1;
        if visited > 3000 {
            break;
        }
        let role = ax_string_attr(elem, K_AX_ROLE_ATTRIBUTE).unwrap_or_default();
        *counts.entry(role.clone()).or_default() += 1;
        if role.contains("Tab") || role.contains("Radio") {
            interesting.push(debug_interesting_line(depth, &role, elem));
        }
        if depth >= 12 {
            continue;
        }
        let Some(children_ref) = copy_attr(elem, K_AX_CHILDREN_ATTRIBUTE) else {
            continue;
        };
        let arr: CFArray<*const c_void> = CFArray::wrap_under_create_rule(children_ref as _);
        for cp in arr.get_all_values() {
            let child = cp as AXUIElement;
            cf_retain(child as _);
            owned.push(child);
            queue.push_back((child, depth + 1));
        }
    }

    for e in owned {
        cf_release(e as _);
    }
    let mut role_list: Vec<_> = counts.into_iter().collect();
    role_list.sort_by_key(|(k, _)| k.clone());
    let mut out = format!("  visited={} roles={:?}\n", visited, role_list);
    for line in interesting.iter().take(80) {
        out.push_str(&format!("  {}\n", line));
    }
    out
}

#[cfg(feature = "diagnostics")]
unsafe fn debug_interesting_line(depth: usize, role: &str, elem: AXUIElement) -> String {
    format!(
        "d{} role={} sub={:?} title={:?}",
        depth,
        role,
        ax_string_attr(elem, K_AX_SUBROLE_ATTRIBUTE),
        ax_string_attr(elem, K_AX_TITLE_ATTRIBUTE),
    )
}
