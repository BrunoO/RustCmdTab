//! State and business rules for the switcher overlay.
//!
//! This module is intentionally free of AppKit and AX side effects so selection,
//! filtering, ordering, and tab state can be tested and reasoned about separately
//! from the rendered window.

use crate::accessibility::TabInfo;
use crate::windows::WindowInfo;
use std::collections::HashMap;

#[derive(Clone)]
pub(crate) enum DisplayRow {
    Window(usize),
    Tab {
        win_idx: usize,
        tab_index: usize,
        title: String,
        active: bool,
    },
}

#[derive(Default)]
pub(crate) struct DisplayBuildStats {
    pub(crate) window_matches: usize,
    pub(crate) tab_matches: usize,
    pub(crate) first_result_row: Option<usize>,
}

pub(crate) enum RebuildOutcome {
    AllWindows,
    Filtered {
        window_matches: usize,
        tab_matches: usize,
    },
    NoMatches {
        window_matches: usize,
        tab_matches: usize,
    },
}

pub(crate) enum RowAction {
    FocusWindow(i32, u32),
    SelectTab(i32, u32, usize),
}

pub(crate) struct SwitcherModel {
    pub(crate) windows: Vec<WindowInfo>,
    pub(crate) current_window_id: Option<u32>,
    pub(crate) display_rows: Vec<DisplayRow>,
    pub(crate) expanded_window_id: Option<u32>,
    pub(crate) expanded_tabs: Vec<TabInfo>,
    pub(crate) tabs_cache: HashMap<u32, Vec<TabInfo>>,
    pub(crate) filter: String,
    pub(crate) selected: usize,
    pub(crate) focused_search: bool,
    pub(crate) sticky: bool,
}

impl SwitcherModel {
    pub(crate) fn new(
        mut windows: Vec<WindowInfo>,
        reverse: bool,
        current_window_id: Option<u32>,
    ) -> Self {
        // Keep the user's current window first so the default next selection is
        // the other window, regardless of WindowServer ordering.
        if let Some(id) = current_window_id {
            if let Some(pos) = windows.iter().position(|w| w.id == id) {
                if pos > 0 {
                    let current = windows.remove(pos);
                    windows.insert(0, current);
                }
            }
        }
        let initial_selected = if windows.len() > 1 {
            if reverse {
                windows.len() - 1
            } else {
                1
            }
        } else {
            0
        };
        Self {
            windows,
            current_window_id,
            display_rows: Vec::new(),
            expanded_window_id: None,
            expanded_tabs: Vec::new(),
            tabs_cache: HashMap::new(),
            filter: String::new(),
            selected: initial_selected,
            focused_search: false,
            sticky: false,
        }
    }

    pub(crate) fn initial_selected(&self) -> usize {
        self.selected
    }

    pub(crate) fn rebuild_display_rows(&mut self) -> DisplayBuildStats {
        let query = self.filter.to_lowercase();
        let mut stats = DisplayBuildStats::default();
        self.display_rows.clear();
        for win_idx in 0..self.windows.len() {
            self.append_rows_for_window(win_idx, &query, &mut stats);
        }
        stats
    }

    fn append_rows_for_window(
        &mut self,
        win_idx: usize,
        query: &str,
        stats: &mut DisplayBuildStats,
    ) {
        let win = &self.windows[win_idx];
        let window_matches = query.is_empty() || window_matches_query(win, query);
        let matching_tabs = self.matching_tabs_for_window(win, query);
        if !window_matches && matching_tabs.is_empty() {
            return;
        }
        if window_matches {
            stats.window_matches += 1;
            if stats.first_result_row.is_none() {
                stats.first_result_row = Some(self.display_rows.len());
            }
        }
        self.display_rows.push(DisplayRow::Window(win_idx));
        for tab in matching_tabs {
            if !window_matches && stats.first_result_row.is_none() {
                stats.first_result_row = Some(self.display_rows.len());
            }
            self.display_rows.push(DisplayRow::Tab {
                win_idx,
                tab_index: tab.index,
                title: tab.title,
                active: tab.active,
            });
            stats.tab_matches += 1;
        }
    }

    fn matching_tabs_for_window(&self, win: &WindowInfo, query: &str) -> Vec<TabInfo> {
        let tabs: &[TabInfo] = if query.is_empty() {
            if self.expanded_window_id == Some(win.id) {
                &self.expanded_tabs
            } else {
                &[]
            }
        } else if let Some(cached) = self.tabs_cache.get(&win.id) {
            cached.as_slice()
        } else if self.expanded_window_id == Some(win.id) {
            &self.expanded_tabs
        } else {
            &[]
        };
        if query.is_empty() {
            return tabs.to_vec();
        }
        tabs.iter()
            .filter(|tab| tab_matches_query(tab, query))
            .cloned()
            .collect()
    }

    pub(crate) fn finish_rebuild(&mut self, stats: &DisplayBuildStats) -> RebuildOutcome {
        if self.filter.is_empty() {
            if !self.focused_search && self.selected >= self.display_rows.len() {
                self.selected = self.display_rows.len().saturating_sub(1);
            }
            return RebuildOutcome::AllWindows;
        }
        if self.display_rows.is_empty() {
            return RebuildOutcome::NoMatches {
                window_matches: stats.window_matches,
                tab_matches: stats.tab_matches,
            };
        }
        self.selected = stats.first_result_row.unwrap_or(0);
        RebuildOutcome::Filtered {
            window_matches: stats.window_matches,
            tab_matches: stats.tab_matches,
        }
    }

    pub(crate) fn has_filter(&self) -> bool {
        !self.filter.is_empty()
    }

    pub(crate) fn push_filter_str(&mut self, s: &str) {
        self.filter.push_str(s);
    }

    pub(crate) fn pop_filter_char(&mut self) -> bool {
        self.filter.pop().is_some()
    }

    pub(crate) fn clear_filter(&mut self) -> bool {
        if self.filter.is_empty() {
            return false;
        }
        self.filter.clear();
        true
    }

    pub(crate) fn focus_search(&mut self) {
        self.focused_search = true;
        self.sticky = true;
    }

    pub(crate) fn select_index(&mut self, idx: usize) -> bool {
        if idx >= self.display_rows.len() {
            return false;
        }
        self.focused_search = false;
        self.selected = idx;
        true
    }

    pub(crate) fn select_next(&mut self) {
        if self.display_rows.is_empty() {
            self.focused_search = true;
            self.sticky = true;
            return;
        }
        if self.focused_search {
            self.focused_search = false;
            if self.filter.is_empty() {
                self.selected = 0;
            }
        } else if self.selected + 1 < self.display_rows.len() {
            self.selected += 1;
        } else {
            self.focused_search = true;
            self.sticky = true;
        }
    }

    pub(crate) fn select_previous(&mut self) {
        if self.display_rows.is_empty() {
            self.focused_search = true;
            self.sticky = true;
            return;
        }
        if self.focused_search {
            self.focused_search = false;
            if self.filter.is_empty() {
                self.selected = self.display_rows.len() - 1;
            }
        } else if self.selected > 0 {
            self.selected -= 1;
        } else {
            self.focused_search = true;
            self.sticky = true;
        }
    }

    pub(crate) fn jump_to_row(&mut self, idx: usize) {
        if self.select_index(idx) {
            // Selection already adjusted; callers apply visual updates.
        }
    }

    pub(crate) fn select_first(&mut self) {
        if !self.display_rows.is_empty() {
            self.focused_search = false;
            self.selected = 0;
        }
    }

    pub(crate) fn select_last(&mut self) {
        if !self.display_rows.is_empty() {
            self.focused_search = false;
            self.selected = self.display_rows.len() - 1;
        }
    }

    pub(crate) fn select_page(&mut self, down: bool, list_height: f64, row_height: f64) {
        if self.display_rows.is_empty() {
            return;
        }
        let page = ((list_height / row_height) as usize).max(1);
        self.focused_search = false;
        if down {
            self.selected = (self.selected + page).min(self.display_rows.len() - 1);
        } else {
            self.selected = self.selected.saturating_sub(page);
        }
    }

    pub(crate) fn current_window(&self) -> Option<&WindowInfo> {
        self.display_rows.get(self.selected).and_then(|row| match row {
            DisplayRow::Window(win_idx) | DisplayRow::Tab { win_idx, .. } => {
                self.windows.get(*win_idx)
            }
        })
    }

    pub(crate) fn current_action(&self) -> Option<RowAction> {
        self.display_rows.get(self.selected).and_then(|row| match row {
            DisplayRow::Window(win_idx) => self
                .windows
                .get(*win_idx)
                .map(|w| RowAction::FocusWindow(w.pid, w.id)),
            DisplayRow::Tab {
                win_idx, tab_index, ..
            } => self
                .windows
                .get(*win_idx)
                .map(|w| RowAction::SelectTab(w.pid, w.id, *tab_index)),
        })
    }

    pub(crate) fn collapse_expanded_tabs(&mut self) -> Option<u32> {
        let selected_tab_window = match self.display_rows.get(self.selected) {
            Some(DisplayRow::Tab { win_idx, .. }) => Some(self.windows[*win_idx].id),
            _ => None,
        };
        self.expanded_window_id = None;
        self.expanded_tabs.clear();
        selected_tab_window
    }

    pub(crate) fn select_window_row(&mut self, window_id: u32) {
        if let Some(pos) = self
            .display_rows
            .iter()
            .position(|r| matches!(r, DisplayRow::Window(i) if self.windows[*i].id == window_id))
        {
            self.selected = pos;
        }
    }

    pub(crate) fn selected_window_for_expansion(&self) -> Option<WindowInfo> {
        let DisplayRow::Window(win_idx) = self.display_rows.get(self.selected)? else {
            return None;
        };
        let win = self.windows.get(*win_idx)?.clone();
        if self.expanded_window_id == Some(win.id) {
            return None;
        }
        Some(win)
    }

    pub(crate) fn cache_tabs(&mut self, window_id: u32, tabs: Vec<TabInfo>) {
        self.tabs_cache.insert(window_id, tabs);
    }

    pub(crate) fn expand_with_tabs(&mut self, window_id: u32, tabs: Vec<TabInfo>) -> bool {
        self.tabs_cache.insert(window_id, tabs.clone());
        if tabs.is_empty() {
            self.expanded_window_id = None;
            self.expanded_tabs.clear();
            return false;
        }
        self.expanded_window_id = Some(window_id);
        self.expanded_tabs = tabs;
        true
    }

    pub(crate) fn select_after_expansion(&mut self, window_id: u32) {
        if let Some(pos) = self
            .display_rows
            .iter()
            .position(|r| matches!(r, DisplayRow::Window(i) if self.windows[*i].id == window_id))
        {
            self.selected = if pos + 1 < self.display_rows.len()
                && matches!(self.display_rows[pos + 1], DisplayRow::Tab { .. })
            {
                pos + 1
            } else {
                pos
            };
        }
    }

    pub(crate) fn remove_cached_tab(&mut self, window_id: u32, tab_index: usize) {
        let remove = |tabs: &mut Vec<TabInfo>| {
            tabs.retain(|t| t.index != tab_index);
            for tab in tabs.iter_mut() {
                if tab.index > tab_index {
                    tab.index -= 1;
                }
            }
        };
        if let Some(tabs) = self.tabs_cache.get_mut(&window_id) {
            remove(tabs);
        }
        if self.expanded_window_id == Some(window_id) {
            remove(&mut self.expanded_tabs);
            if self.expanded_tabs.is_empty() {
                self.expanded_window_id = None;
            }
        }
    }

    pub(crate) fn remove_window(&mut self, window_id: u32) -> bool {
        self.windows.retain(|w| w.id != window_id);
        self.windows.is_empty()
    }

    pub(crate) fn remove_app(&mut self, pid: i32) -> bool {
        self.windows.retain(|w| w.pid != pid);
        self.windows.is_empty()
    }

    pub(crate) fn set_window_minimized(&mut self, window_id: u32, minimized: bool) {
        if let Some(win) = self.windows.iter_mut().find(|w| w.id == window_id) {
            win.minimized = minimized;
        }
    }

    pub(crate) fn tab_count(&self, window_id: u32) -> usize {
        self.tabs_cache
            .get(&window_id)
            .map(Vec::len)
            .unwrap_or(0)
    }
}

pub(crate) fn window_matches_query(win: &WindowInfo, query: &str) -> bool {
    win.owner.to_lowercase().contains(query) || win.title.to_lowercase().contains(query)
}

pub(crate) fn tab_matches_query(tab: &TabInfo, query: &str) -> bool {
    tab.title.to_lowercase().contains(query)
}
