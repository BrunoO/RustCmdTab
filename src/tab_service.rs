//! Browser tab metadata loading and caching.
//!
//! Keeps Accessibility tab discovery, browser detection, cache management, and
//! background preloading out of the overlay view layer.

use crate::accessibility::{ax_window_tabs, TabInfo};
use crate::windows::WindowInfo;
use core_foundation::base::TCFType;
use core_foundation::runloop::{kCFRunLoopCommonModes, CFRunLoop, CFRunLoopTimer};
use core_foundation_sys::runloop::{CFRunLoopTimerRef, CFRunLoopWakeUp};
use objc2_app_kit::NSRunningApplication;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Mutex};

type PreloadSink = fn(Vec<(u32, Vec<TabInfo>)>);
type TabPreloadReceiver = mpsc::Receiver<(u32, Vec<TabInfo>)>;

static PRELOAD_RX: Mutex<Option<TabPreloadReceiver>> = Mutex::new(None);
static PRELOAD_SINK: Mutex<Option<PreloadSink>> = Mutex::new(None);
static PRELOAD_PENDING: AtomicUsize = AtomicUsize::new(0);
static PRELOAD_TIMER_ACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
pub(crate) struct TabService {
    cache: HashMap<u32, Vec<TabInfo>>,
}

impl TabService {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn tabs_for(&self, window_id: u32) -> Option<&[TabInfo]> {
        self.cache.get(&window_id).map(Vec::as_slice)
    }

    pub(crate) fn has_tabs_entry(&self, window_id: u32) -> bool {
        self.cache.contains_key(&window_id)
    }

    pub(crate) fn tab_count(&self, window_id: u32) -> usize {
        self.cache.get(&window_id).map(Vec::len).unwrap_or(0)
    }

    pub(crate) fn cache_tabs(&mut self, window_id: u32, tabs: Vec<TabInfo>) {
        self.cache.insert(window_id, tabs);
    }

    pub(crate) fn load_tabs(&mut self, pid: i32, window_id: u32) -> Vec<TabInfo> {
        let tabs = ax_window_tabs(pid, window_id);
        self.cache_tabs(window_id, tabs.clone());
        tabs
    }

    pub(crate) fn ensure_search_tabs_loaded(&mut self, windows: &[WindowInfo]) {
        let missing: Vec<(u32, i32)> = windows
            .iter()
            .filter(|w| is_browser_window(w) && !self.has_tabs_entry(w.id))
            .map(|w| (w.id, w.pid))
            .collect();
        for (window_id, pid) in missing {
            let tabs = ax_window_tabs(pid, window_id);
            self.cache_tabs(window_id, tabs);
        }
    }

    pub(crate) fn remove_cached_tab(&mut self, window_id: u32, tab_index: usize) {
        let Some(tabs) = self.cache.get_mut(&window_id) else {
            return;
        };
        tabs.retain(|t| t.index != tab_index);
        for tab in tabs.iter_mut() {
            if tab.index > tab_index {
                tab.index -= 1;
            }
        }
    }
}

pub(crate) fn is_browser_window(win: &WindowInfo) -> bool {
    const BROWSER_BUNDLE_IDS: &[&str] = &[
        "org.mozilla.firefox",
        "org.mozilla.firefoxdeveloperedition",
        "com.apple.safari",
        "com.apple.safaritechnologypreview",
        "com.google.chrome",
        "org.chromium.chromium",
        "com.brave.browser",
        "com.microsoft.edgemac",
        "company.thebrowser.browser",
        "com.operasoftware.opera",
        "com.vivaldi.vivaldi",
        "app.zen-browser.zen",
    ];
    if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(win.pid) {
        if let Some(bundle) = app.bundleIdentifier() {
            let id = bundle.to_string().to_lowercase();
            if BROWSER_BUNDLE_IDS.iter().any(|prefix| id.starts_with(prefix)) {
                return true;
            }
        }
    }
    let owner = win.owner.to_lowercase();
    [
        "firefox",
        "safari",
        "chrome",
        "chromium",
        "brave",
        "microsoft edge",
        "opera",
        "vivaldi",
        "zen",
        "librewolf",
        "floorp",
        "waterfox",
    ]
    .iter()
    .any(|name| owner.contains(name))
}

fn browser_window_groups(windows: &[WindowInfo]) -> HashMap<i32, Vec<u32>> {
    let mut groups: HashMap<i32, Vec<u32>> = HashMap::new();
    for win in windows.iter().filter(|w| is_browser_window(w)) {
        groups.entry(win.pid).or_default().push(win.id);
    }
    groups
}

pub(crate) fn start_preload(windows: &[WindowInfo], on_update: PreloadSink) {
    if let Ok(mut sink) = PRELOAD_SINK.lock() {
        *sink = Some(on_update);
    }
    let groups = browser_window_groups(windows);
    let total: usize = groups.values().map(Vec::len).sum();
    if total == 0 {
        if let Ok(mut guard) = PRELOAD_RX.lock() {
            *guard = None;
        }
        PRELOAD_PENDING.store(0, Ordering::SeqCst);
        return;
    }
    let (tx, rx) = mpsc::channel();
    if let Ok(mut guard) = PRELOAD_RX.lock() {
        *guard = Some(rx);
    }
    PRELOAD_PENDING.store(total, Ordering::SeqCst);
    for (pid, ids) in groups {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for id in ids {
                let tabs = ax_window_tabs(pid, id);
                if tx.send((id, tabs)).is_err() {
                    break;
                }
            }
        });
    }
    schedule_preload_tick();
}

fn schedule_preload_tick() {
    if PRELOAD_TIMER_ACTIVE
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    let fire_date = core_foundation::date::CFDate::now().abs_time() + 0.05;
    let timer = CFRunLoopTimer::new(
        fire_date,
        0.0,
        0,
        0,
        preload_tick,
        std::ptr::null_mut(),
    );
    let run_loop = CFRunLoop::get_main();
    run_loop.add_timer(&timer, unsafe { kCFRunLoopCommonModes });
    unsafe { CFRunLoopWakeUp(run_loop.as_concrete_TypeRef()) };
}

extern "C" fn preload_tick(_timer: CFRunLoopTimerRef, _info: *mut std::ffi::c_void) {
    PRELOAD_TIMER_ACTIVE.store(false, Ordering::SeqCst);
    let updates: Vec<(u32, Vec<TabInfo>)> = match PRELOAD_RX.lock() {
        Ok(guard) => guard
            .as_ref()
            .map(|rx| {
                let mut items = Vec::new();
                while let Ok(item) = rx.try_recv() {
                    items.push(item);
                }
                items
            })
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    if !updates.is_empty() {
        let count = updates.len();
        PRELOAD_PENDING.fetch_sub(count, Ordering::SeqCst);
        let sink = match PRELOAD_SINK.lock() {
            Ok(guard) => *guard,
            Err(_) => None,
        };
        if let Some(callback) = sink {
            callback(updates);
        }
    }
    if PRELOAD_PENDING.load(Ordering::SeqCst) > 0 {
        schedule_preload_tick();
    }
}
