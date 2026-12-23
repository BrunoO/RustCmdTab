//! Application-level window actions.
//!
//! The overlay emits user intents; this module is the single place where those
//! intents are translated into Accessibility calls.

use crate::accessibility::{
    ax_close_window, ax_close_window_tab, ax_focus_window, ax_select_window_tab,
    ax_toggle_minimize_window, quit_app as ax_quit_app,
};

pub(crate) fn focus_window(pid: i32, window_id: u32) -> bool {
    ax_focus_window(pid, window_id)
}

pub(crate) fn select_tab(pid: i32, window_id: u32, tab_index: usize) -> bool {
    ax_select_window_tab(pid, window_id, tab_index)
}

pub(crate) fn close_window(pid: i32, window_id: u32) -> bool {
    ax_close_window(pid, window_id)
}

pub(crate) fn close_tab(pid: i32, window_id: u32, tab_index: usize) -> bool {
    ax_close_window_tab(pid, window_id, tab_index)
}

pub(crate) fn toggle_minimize_window(pid: i32, window_id: u32) -> Option<bool> {
    ax_toggle_minimize_window(pid, window_id)
}

pub(crate) fn quit_app(pid: i32) -> bool {
    ax_quit_app(pid)
}
