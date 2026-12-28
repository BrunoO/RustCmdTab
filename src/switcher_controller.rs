//! Application controller for the switcher overlay.
//!
//! Owns the switcher state and services, receives keyboard/mouse intents, and
//! asks the view to render. The view contains AppKit rendering and callbacks
//! only.

use crate::tab_actions::TabInfo;
use crate::mru;
use crate::switcher_model::{RebuildOutcome, RowAction, SwitcherModel};
use crate::tab_service::{self, TabService};
use crate::ui::overlay_view::OverlayView;
use crate::tab_actions::{close_tab, select_tab};
use crate::window_actions::{
    close_window, focus_window, quit_app, toggle_minimize_window,
};
use crate::windows::WindowInfo;
use objc2::MainThreadMarker;
use std::cell::RefCell;

thread_local! {
    static CONTROLLER: RefCell<Option<SwitcherController>> = const { RefCell::new(None) };
}

struct SwitcherController {
    model: SwitcherModel,
    tabs: TabService,
    view: OverlayView,
}

impl SwitcherController {
    fn refresh_view(&mut self) {
        if !self.model.filter.is_empty() {
            self.tabs.ensure_search_tabs_loaded(&self.model.windows);
        }
        let stats = self.model.rebuild_display_rows(&self.tabs);
        let outcome = self.model.finish_rebuild(&stats);
        let (title, status) = title_and_status(&self.model, &outcome);
        self.view
            .render(&self.model, &self.tabs, &title, status.as_deref());
    }

    fn expand_tabs_for_window(&mut self, win: WindowInfo) {
        let tabs = self.tabs.load_tabs(win.pid, win.id);
        let expanded = self.model.expand_with_tabs(win.id, tabs);
        self.refresh_view();
        if !expanded {
            self.view.show_status_message(&format!(
                "No tabs exposed via Accessibility for {}",
                win.owner
            ));
            return;
        }
        self.model.select_after_expansion(win.id);
        self.view.apply_selection(&self.model);
    }
}

fn title_and_status(
    model: &SwitcherModel,
    outcome: &RebuildOutcome,
) -> (String, Option<String>) {
    match outcome {
        RebuildOutcome::AllWindows => (
            format!(
                "Switch window ({} windows · recent first)",
                model.windows.len()
            ),
            None,
        ),
        RebuildOutcome::Filtered {
            window_matches,
            tab_matches,
        } => {
            let total = window_matches + tab_matches;
            (
                format!(
                    "Switch window ({} matches: {} windows, {} tabs)",
                    total, window_matches, tab_matches
                ),
                None,
            )
        }
        RebuildOutcome::NoMatches {
            window_matches,
            tab_matches,
        } => {
            let total = window_matches + tab_matches;
            (
                format!(
                    "Switch window ({} matches: {} windows, {} tabs)",
                    total, window_matches, tab_matches
                ),
                Some(format!(
                    "No windows or tabs match \"{}\" — Esc to clear",
                    model.filter
                )),
            )
        }
    }
}

fn with_controller<R>(f: impl FnOnce(&mut SwitcherController) -> R) -> Option<R> {
    CONTROLLER.with(|cell| cell.borrow_mut().as_mut().map(f))
}

pub(crate) fn show_overlay(
    windows: Vec<WindowInfo>,
    reverse: bool,
    current_window_id: Option<u32>,
) {
    if is_visible() {
        return;
    }
    let preload_windows = windows.clone();
    let mtm = unsafe { MainThreadMarker::new_unchecked() };
    let model = SwitcherModel::new(windows, reverse, current_window_id);
    let window_count = model.windows.len().max(1);
    let mut view = OverlayView::new(mtm, window_count);
    view.show(mtm);
    let mut controller = SwitcherController {
        model,
        tabs: TabService::new(),
        view,
    };
    controller.refresh_view();
    CONTROLLER.with(|cell| *cell.borrow_mut() = Some(controller));
    tab_service::start_preload(&preload_windows, on_tabs_preloaded);
}

fn on_tabs_preloaded(updates: Vec<(u32, Vec<TabInfo>)>) {
    CONTROLLER.with(|cell| {
        if let Some(controller) = cell.borrow_mut().as_mut() {
            for (window_id, tabs) in updates {
                controller.tabs.cache_tabs(window_id, tabs);
            }
            if controller.model.filter.is_empty() {
                controller.refresh_view();
            }
        }
    });
}

pub(crate) fn hide_overlay() {
    let controller = CONTROLLER.with(|cell| cell.borrow_mut().take());
    if let Some(mut controller) = controller {
        controller.view.hide();
    }
}

/// Hide without the fade-out animation so the overlay is no longer key/visible
/// before focus moves to another app or Space.
pub(crate) fn hide_overlay_immediately() {
    let controller = CONTROLLER.with(|cell| cell.borrow_mut().take());
    if let Some(mut controller) = controller {
        controller.view.hide_immediately();
    }
}

pub(crate) fn is_visible() -> bool {
    CONTROLLER.with(|cell| {
        cell.borrow()
            .as_ref()
            .is_some_and(|controller| controller.view.is_visible())
    })
}

pub(crate) fn is_sticky() -> bool {
    CONTROLLER.with(|cell| {
        cell.borrow()
            .as_ref()
            .is_some_and(|controller| controller.model.sticky)
    })
}

pub(crate) fn is_search_focused() -> bool {
    CONTROLLER.with(|cell| {
        cell.borrow()
            .as_ref()
            .is_some_and(|controller| controller.model.focused_search)
    })
}

pub(crate) fn has_filter() -> bool {
    CONTROLLER.with(|cell| {
        cell.borrow()
            .as_ref()
            .is_some_and(|controller| controller.model.has_filter())
    })
}

pub(crate) fn focus_search() {
    with_controller(|controller| {
        controller.model.focus_search();
        controller.view.apply_selection(&controller.model);
    });
}

pub(crate) fn push_filter_str(s: &str) {
    with_controller(|controller| {
        controller.model.push_filter_str(s);
        controller.refresh_view();
    });
}

pub(crate) fn pop_filter_char() {
    with_controller(|controller| {
        if controller.model.pop_filter_char() {
            controller.refresh_view();
        }
    });
}

pub(crate) fn clear_filter() {
    with_controller(|controller| {
        if controller.model.clear_filter() {
            controller.refresh_view();
        }
    });
}

pub(crate) fn select_next() {
    with_controller(|controller| {
        controller.model.select_next();
        controller.view.apply_selection(&controller.model);
    });
}

pub(crate) fn select_previous() {
    with_controller(|controller| {
        controller.model.select_previous();
        controller.view.apply_selection(&controller.model);
    });
}

pub(crate) fn jump_to_row(idx: usize) {
    with_controller(|controller| {
        controller.model.jump_to_row(idx);
        controller.view.apply_selection(&controller.model);
    });
}

pub(crate) fn select_first() {
    with_controller(|controller| {
        controller.model.select_first();
        controller.view.apply_selection(&controller.model);
    });
}

pub(crate) fn select_last() {
    with_controller(|controller| {
        controller.model.select_last();
        controller.view.apply_selection(&controller.model);
    });
}

pub(crate) fn select_page(down: bool) {
    with_controller(|controller| {
        controller
            .model
            .select_page(down, controller.view.page_size());
        controller.view.apply_selection(&controller.model);
    });
}

pub(crate) fn expand_tabs_for_selected() {
    with_controller(|controller| {
        let Some(win) = controller.model.selected_window_for_expansion() else {
            return;
        };
        controller.model.sticky = true;
        controller.expand_tabs_for_window(win);
    });
}

pub(crate) fn collapse_tabs_for_selected() {
    with_controller(|controller| {
        if controller.model.expanded_window_id.is_none() {
            return;
        }
        let selected_tab_window = controller.model.collapse_expanded_tabs();
        controller.refresh_view();
        if let Some(id) = selected_tab_window {
            controller.model.select_window_row(id);
            controller.view.apply_selection(&controller.model);
        }
    });
}

pub(crate) fn toggle_tabs_for_selected() {
    with_controller(|controller| {
        let Some(win) = controller.model.current_window().cloned() else {
            return;
        };
        controller.model.sticky = true;
        if controller.model.expanded_window_id == Some(win.id) {
            controller.model.collapse_expanded_tabs();
            controller.refresh_view();
            return;
        }
        controller.expand_tabs_for_window(win);
    });
}

pub(crate) fn row_clicked(idx: usize) {
    let action = with_controller(|controller| {
        if controller.model.select_index(idx) {
            controller.model.current_action()
        } else {
            None
        }
    })
    .flatten();
    hide_overlay_immediately();
    commit_action(action);
}

pub(crate) fn select_current() {
    let action = with_controller(|controller| controller.model.current_action()).flatten();
    hide_overlay_immediately();
    commit_action(action);
}

fn commit_action(action: Option<RowAction>) {
    match action {
        Some(RowAction::FocusWindow(pid, id)) if focus_window(pid, id) => {
            mru::record(id);
        }
        Some(RowAction::SelectTab(pid, id, tab_index)) if select_tab(pid, id, tab_index) => {
            mru::record(id);
        }
        _ => {}
    }
}

pub(crate) fn close_selected() {
    let action = with_controller(|controller| controller.model.current_action()).flatten();
    match action {
        Some(RowAction::SelectTab(pid, window_id, tab_index))
            if close_tab(pid, window_id, tab_index) =>
        {
            with_controller(|controller| {
                controller.tabs.remove_cached_tab(window_id, tab_index);
                controller.model.remove_expanded_tab(window_id, tab_index);
                controller.refresh_view();
            });
        }
        Some(RowAction::FocusWindow(pid, window_id)) if close_window(pid, window_id) => {
            let empty = with_controller(|controller| {
                if controller.model.remove_window(window_id) {
                    true
                } else {
                    controller.refresh_view();
                    false
                }
            })
            .unwrap_or(false);
            if empty {
                hide_overlay();
            }
        }
        _ => {}
    }
}

pub(crate) fn toggle_minimize_selected() {
    let selected = with_controller(|controller| {
        controller.model.current_window().cloned()
    })
    .flatten();
    let Some(win) = selected else {
        return;
    };
    if let Some(new_state) = toggle_minimize_window(win.pid, win.id) {
        with_controller(|controller| {
            controller.model.set_window_minimized(win.id, new_state);
            controller.refresh_view();
        });
    }
}

pub(crate) fn quit_selected_app() {
    let selected = with_controller(|controller| {
        controller.model.current_window().cloned()
    })
    .flatten();
    let Some(win) = selected else {
        return;
    };
    if quit_app(win.pid) {
        let empty = with_controller(|controller| {
            if controller.model.remove_app(win.pid) {
                true
            } else {
                controller.refresh_view();
                false
            }
        })
        .unwrap_or(false);
        if empty {
            hide_overlay();
        }
    }
}
