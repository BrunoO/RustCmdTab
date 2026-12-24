//! In-memory most-recently-used window order.
//!
//! No persistence: history resets when RustCmdTab exits. A lightweight main
//! run-loop timer samples the current focused window via Accessibility so
//! focus changes outside the switcher also update the ordering.

use crate::accessibility::ax_focused_window_id;
use crate::windows::WindowInfo;
use objc2_app_kit::NSWorkspace;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

const MAX_HISTORY: usize = 512;
const POLL_INTERVAL: Duration = Duration::from_millis(500);

struct MruOrder {
    order: Vec<u32>,
}

impl MruOrder {
    fn record(&mut self, window_id: u32) {
        self.order.retain(|id| *id != window_id);
        self.order.insert(0, window_id);
        if self.order.len() > MAX_HISTORY {
            self.order.truncate(MAX_HISTORY);
        }
    }
}

static MRU: Mutex<MruOrder> = Mutex::new(MruOrder { order: Vec::new() });

pub(crate) fn record(window_id: u32) {
    if let Ok(mut mru) = MRU.lock() {
        mru.record(window_id);
    }
}

fn frontmost_pid() -> i32 {
    let workspace = NSWorkspace::sharedWorkspace();
    workspace
        .frontmostApplication()
        .map(|app| app.processIdentifier())
        .unwrap_or(0)
}

pub(crate) fn record_frontmost() {
    let pid = frontmost_pid();
    if pid > 0 && pid != std::process::id() as i32 {
        if let Some(window_id) = ax_focused_window_id(pid) {
            record(window_id);
        }
    }
}


/// Move the current window to the front, then order the rest by MRU history.
/// Unknown windows keep their original WindowServer order.
pub(crate) fn sort_windows(windows: &mut [WindowInfo], current_window_id: Option<u32>) {
    if let Some(id) = current_window_id {
        record(id);
    }
    let ranks: HashMap<u32, usize> = match MRU.lock() {
        Ok(mru) => mru
            .order
            .iter()
            .enumerate()
            .map(|(rank, id)| (*id, rank))
            .collect(),
        Err(_) => HashMap::new(),
    };
    windows.sort_by_key(|win| ranks.get(&win.id).copied().unwrap_or(usize::MAX));
}

pub(crate) fn start_monitor() {
    // Poll off the main thread so a slow/hung frontmost app cannot stall UI or
    // the event tap while Accessibility responds.
    std::thread::spawn(|| loop {
        record_frontmost();
        std::thread::sleep(POLL_INTERVAL);
    });
}
