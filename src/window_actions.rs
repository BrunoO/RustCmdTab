//! Window actions and window-state enrichment via Accessibility.

use crate::platform_ax::{
    app_windows, ax_string_attr, cf_release, copy_attr, get_attr_bool, perform_action,
    set_attr_bool, with_ax_app, with_ax_window, AXUIElement, K_AX_CLOSE_BUTTON_ATTRIBUTE,
    K_AX_FOCUSED_ATTRIBUTE, K_AX_FRONTMOST_ATTRIBUTE, K_AX_MAIN_ATTRIBUTE,
    K_AX_MINIMIZED_ATTRIBUTE, K_AX_PRESS_ACTION, K_AX_RAISE_ACTION, K_AX_TITLE_ATTRIBUTE,
};
use crate::windows::WindowInfo;
use std::collections::HashMap;

pub(crate) fn enrich_and_filter_windows(windows: &mut Vec<WindowInfo>) {
    let mut by_pid: HashMap<i32, Vec<usize>> = HashMap::new();
    for (idx, w) in windows.iter().enumerate() {
        if (w.title.is_empty() || !w.onscreen) && w.pid > 0 {
            by_pid.entry(w.pid).or_default().push(idx);
        }
    }

    let mut keep = vec![true; windows.len()];
    unsafe {
        for (pid, indices) in by_pid {
            let info = with_ax_app(pid, |app| ax_window_info_by_id(app)).unwrap_or_default();
            apply_window_info(windows, &mut keep, &indices, &info);
        }
    }

    let mut i = 0;
    windows.retain(|_| {
        let k = keep[i];
        i += 1;
        k
    });
}

unsafe fn ax_window_info_by_id(app: AXUIElement) -> HashMap<u32, (Option<String>, bool)> {
    let mut info = HashMap::new();
    if let Some(windows_arr) = app_windows(app) {
        for p in windows_arr.get_all_values() {
            let win = p as AXUIElement;
            if let Some(wid) = crate::platform_ax::ax_window_number(win) {
                info.insert(wid, ax_title_and_minimized(win));
            }
        }
    }
    info
}

unsafe fn ax_title_and_minimized(win: AXUIElement) -> (Option<String>, bool) {
    let title = ax_string_attr(win, K_AX_TITLE_ATTRIBUTE).filter(|s| !s.is_empty());
    let minimized = get_attr_bool(win, K_AX_MINIMIZED_ATTRIBUTE).unwrap_or(false);
    (title, minimized)
}

fn apply_window_info(
    windows: &mut [WindowInfo],
    keep: &mut [bool],
    indices: &[usize],
    info: &HashMap<u32, (Option<String>, bool)>,
) {
    for &idx in indices {
        let win = &mut windows[idx];
        if let Some((title, minimized)) = info.get(&win.id) {
            if win.title.is_empty() {
                if let Some(t) = title {
                    win.title = t.clone();
                }
            }
            win.minimized = *minimized;
        } else if !win.onscreen {
            keep[idx] = false;
        }
    }
}

unsafe fn activate_app(pid: i32) {
    use objc2_app_kit::NSRunningApplication;
    if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) {
        let options = objc2_app_kit::NSApplicationActivationOptions(2);
        let _ = app.activateWithOptions(options);
    }
    let app = crate::platform_ax::AXUIElementCreateApplication(pid);
    if !app.is_null() {
        let _ = set_attr_bool(app, K_AX_FRONTMOST_ATTRIBUTE, true);
        cf_release(app as _);
    }
}

pub(crate) fn focus_window(pid: i32, window_id: u32) -> bool {
    unsafe {
        activate_app(pid);

        with_ax_app(pid, |app| {
            let found = with_ax_window(app, window_id, |win| {
                if get_attr_bool(win, K_AX_MINIMIZED_ATTRIBUTE).unwrap_or(false) {
                    let _ = set_attr_bool(win, K_AX_MINIMIZED_ATTRIBUTE, false);
                }
                let _ = set_attr_bool(win, K_AX_MAIN_ATTRIBUTE, true);
                let _ = set_attr_bool(win, K_AX_FOCUSED_ATTRIBUTE, true);
                let _ = perform_action(win, K_AX_RAISE_ACTION);
            });

            // Fallback: raise the first window only, but return false so callers
            // know the exact requested window was not focused.
            if !found {
                if let Some(windows_arr) = app_windows(app) {
                    if let Some(win) = windows_arr.get_all_values().first() {
                        let _ = perform_action(*win as AXUIElement, K_AX_RAISE_ACTION);
                    }
                }
            }
            found
        })
        .unwrap_or(false)
    }
}

pub(crate) fn close_window(pid: i32, window_id: u32) -> bool {
    unsafe {
        with_ax_app(pid, |app| {
            let mut closed = false;
            with_ax_window(app, window_id, |win| {
                if let Some(btn_ref) = copy_attr(win, K_AX_CLOSE_BUTTON_ATTRIBUTE) {
                    closed = perform_action(btn_ref as AXUIElement, K_AX_PRESS_ACTION);
                    cf_release(btn_ref);
                }
            });
            closed
        })
        .unwrap_or(false)
    }
}

pub(crate) fn toggle_minimize_window(pid: i32, window_id: u32) -> Option<bool> {
    unsafe {
        with_ax_app(pid, |app| {
            let mut result = None;
            with_ax_window(app, window_id, |win| {
                let cur = get_attr_bool(win, K_AX_MINIMIZED_ATTRIBUTE).unwrap_or(false);
                let next = !cur;
                if set_attr_bool(win, K_AX_MINIMIZED_ATTRIBUTE, next) {
                    result = Some(next);
                }
            });
            result
        })
        .unwrap_or(None)
    }
}

pub(crate) fn quit_app(pid: i32) -> bool {
    use objc2_app_kit::NSRunningApplication;
    if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) {
        app.terminate()
    } else {
        false
    }
}
