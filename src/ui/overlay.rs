//! Overlay switcher UI — a floating, borderless window listing every window.
//!
//! Keyboard navigation is handled by the CGEventTap callback in app.rs,
//! which defers to main-runloop actions calling these helpers.

use crate::accessibility::{
    ax_close_window, ax_close_window_tab, ax_focus_window, ax_select_window_tab,
    ax_toggle_minimize_window, ax_window_tabs, quit_app, TabInfo,
};
use crate::windows::WindowInfo;
use block2::RcBlock;
use core_foundation::base::TCFType;
use core_foundation::runloop::{kCFRunLoopCommonModes, CFRunLoop, CFRunLoopTimer};
use core_foundation_sys::runloop::{CFRunLoopTimerRef, CFRunLoopWakeUp};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{
    define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly,
};
use objc2_app_kit::{
    NSAnimationContext, NSAppearance, NSAppearanceCustomization, NSAppearanceNameVibrantDark,
    NSApplication, NSButton, NSButtonType, NSColor, NSEvent, NSFont, NSFontAttributeName,
    NSForegroundColorAttributeName, NSImage, NSImageScaling, NSImageView, NSMutableParagraphStyle,
    NSParagraphStyleAttributeName, NSRunningApplication, NSScreen, NSScrollView, NSTextAlignment,
    NSTextField, NSTrackingArea, NSTrackingAreaOptions, NSView, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindow,
    NSWindowCollectionBehavior, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{
    NSAttributedString, NSDictionary, NSMutableAttributedString, NSNotification, NSObject,
    NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Mutex};

thread_local! {
    static OVERLAY: RefCell<Option<OverlayWindow>> = const { RefCell::new(None) };
}

type TabPreloadReceiver = mpsc::Receiver<(u32, Vec<TabInfo>)>;

static PRELOAD_RX: Mutex<Option<TabPreloadReceiver>> = Mutex::new(None);
static PRELOAD_PENDING: AtomicUsize = AtomicUsize::new(0);
static PRELOAD_TIMER_ACTIVE: AtomicBool = AtomicBool::new(false);

const ROW_HEIGHT: f64 = 44.0;
const ROW_GAP: f64 = 4.0;
const MAX_VISIBLE_ROWS: f64 = 14.0;
const HEADER_HEIGHT: f64 = 94.0;
const FOOTER_HEIGHT: f64 = 28.0;
const WINDOW_WIDTH: f64 = 760.0;
const SCREEN_MARGIN: f64 = 24.0;
const MIN_WINDOW_WIDTH: f64 = 420.0;
const ICON_SIZE: f64 = 24.0;

/// Show the overlay with the given window list. No-op if already visible.
pub fn show_overlay(windows: Vec<WindowInfo>, reverse: bool, current_window_id: Option<u32>) {
    if is_visible() {
        return;
    }
    let browser_groups = browser_window_groups(&windows);
    let mtm = unsafe { MainThreadMarker::new_unchecked() };
    let mut overlay = OverlayWindow::new(mtm, windows, reverse, current_window_id);
    overlay.show(mtm);
    OVERLAY.with(|o| *o.borrow_mut() = Some(overlay));
    start_tab_preload(browser_groups);
}

fn browser_window_groups(windows: &[WindowInfo]) -> HashMap<i32, Vec<u32>> {
    let mut groups: HashMap<i32, Vec<u32>> = HashMap::new();
    for win in windows.iter().filter(|w| is_browser_window(w)) {
        groups.entry(win.pid).or_default().push(win.id);
    }
    groups
}

fn start_tab_preload(groups: HashMap<i32, Vec<u32>>) {
    let total: usize = groups.values().map(Vec::len).sum();
    if total == 0 {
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
        OVERLAY.with(|o| {
            if let Some(overlay) = o.borrow_mut().as_mut() {
                for (window_id, tabs) in updates {
                    overlay.tabs_cache.insert(window_id, tabs);
                }
                if overlay.filter.is_empty() {
                    overlay.rebuild_rows();
                }
            }
        });
    }
    if PRELOAD_PENDING.load(Ordering::SeqCst) > 0 {
        schedule_preload_tick();
    }
}

define_class!(
    #[unsafe(super(NSWindow))]
    #[name = "AltTabOverlayWindow"]
    struct OverlayNSWindow;

    impl OverlayNSWindow {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            true
        }
    }
);

struct RowButtonIvars {
    selected: Cell<bool>,
    hovered: Cell<bool>,
    is_tab: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSButton))]
    #[thread_kind = MainThreadOnly]
    #[name = "AltTabRowButton"]
    #[ivars = RowButtonIvars]
    struct OverlayRowButton;

    impl OverlayRowButton {
        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            unsafe {
                let _: () = msg_send![super(self), updateTrackingAreas];
                let existing: Retained<objc2_foundation::NSArray<NSTrackingArea>> =
                    msg_send![self, trackingAreas];
                for area in existing.iter() {
                    self.removeTrackingArea(&area);
                }
                let options = NSTrackingAreaOptions::MouseEnteredAndExited
                    | NSTrackingAreaOptions::ActiveAlways
                    | NSTrackingAreaOptions::InVisibleRect;
                let area = NSTrackingArea::initWithRect_options_owner_userInfo(
                    NSTrackingArea::alloc(),
                    self.bounds(),
                    options,
                    Some(self),
                    None,
                );
                self.addTrackingArea(&area);
            }
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            self.ivars().hovered.set(true);
            self.update_bg();
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.ivars().hovered.set(false);
            self.update_bg();
        }
    }
);

impl OverlayRowButton {
    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(RowButtonIvars {
            selected: Cell::new(false),
            hovered: Cell::new(false),
            is_tab: Cell::new(false),
        });
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    fn set_tab_row(&self, is_tab: bool) {
        self.ivars().is_tab.set(is_tab);
        self.update_bg();
    }

    fn set_selected_state(&self, selected: bool) {
        self.ivars().selected.set(selected);
        self.setState(if selected { 1 } else { 0 });
        self.update_bg();
    }

    fn update_bg(&self) {
        let selected = self.ivars().selected.get();
        let hovered = self.ivars().hovered.get();
        let is_tab = self.ivars().is_tab.get();
        unsafe {
            self.setWantsLayer(true);
            let layer: *mut AnyObject = msg_send![self, layer];
            if !layer.is_null() {
                let color = if selected {
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.16, 0.44, 0.94, 0.92)
                } else if hovered {
                    NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.12)
                } else if is_tab {
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.0, 0.0, 0.0, 0.18)
                } else {
                    NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.04)
                };
                let cg: *mut AnyObject = msg_send![&*color, CGColor];
                let _: () = msg_send![layer, setBackgroundColor: cg];
                let _: () = msg_send![layer, setCornerRadius: 8.0f64];

                let (border_color, border_width) = if selected {
                    (
                        NSColor::colorWithSRGBRed_green_blue_alpha(0.62, 0.78, 1.0, 0.85),
                        1.0f64,
                    )
                } else if hovered {
                    (
                        NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.18),
                        0.75f64,
                    )
                } else {
                    (
                        NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.0),
                        0.0f64,
                    )
                };
                let cg_border: *mut AnyObject = msg_send![&*border_color, CGColor];
                let _: () = msg_send![layer, setBorderColor: cg_border];
                let _: () = msg_send![layer, setBorderWidth: border_width];
            }
        }
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AltTabOverlayHandler"]
    struct OverlayHandler;

    unsafe impl NSObjectProtocol for OverlayHandler {}

    unsafe impl NSWindowDelegate for OverlayHandler {
        #[unsafe(method(windowDidResignKey:))]
        fn window_did_resign_key(&self, _notification: &NSNotification) {
            hide_overlay();
        }
    }

    impl OverlayHandler {
        #[unsafe(method(rowClicked:))]
        fn row_clicked(&self, sender: &NSButton) {
            let tag = sender.tag();
            if tag >= 0 {
                select_index(tag as usize);
                select_current();
            }
        }

        #[unsafe(method(searchClicked:))]
        fn search_clicked(&self, _sender: &NSButton) {
            focus_search();
        }

        #[unsafe(method(clearFilterClicked:))]
        fn clear_filter_clicked(&self, _sender: &NSButton) {
            clear_filter();
        }
    }
);

impl OverlayHandler {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![mtm.alloc::<Self>(), init] }
    }
}

pub fn hide_overlay() {
    // Take the overlay out before calling `hide()` so `OVERLAY` is not borrowed
    // if `orderOut:` synchronously triggers `windowDidResignKey:`.
    let overlay = OVERLAY.with(|o| o.borrow_mut().take());
    if let Some(mut overlay) = overlay {
        overlay.hide();
    }
}

pub fn is_visible() -> bool {
    OVERLAY.with(|o| o.borrow().as_ref().is_some_and(|ov| ov.visible))
}

pub fn is_sticky() -> bool {
    OVERLAY.with(|o| o.borrow().as_ref().is_some_and(|ov| ov.sticky))
}

pub fn is_search_focused() -> bool {
    OVERLAY.with(|o| o.borrow().as_ref().is_some_and(|ov| ov.focused_search))
}

pub fn focus_search() {
    OVERLAY.with(|o| {
        if let Some(overlay) = o.borrow_mut().as_mut() {
            overlay.focused_search = true;
            overlay.sticky = true;
            overlay.apply_selection();
        }
    });
}

pub fn has_filter() -> bool {
    OVERLAY.with(|o| o.borrow().as_ref().is_some_and(|ov| !ov.filter.is_empty()))
}

pub fn push_filter_str(s: &str) {
    OVERLAY.with(|o| {
        if let Some(overlay) = o.borrow_mut().as_mut() {
            overlay.filter.push_str(s);
            overlay.rebuild_rows();
        }
    });
}

pub fn pop_filter_char() {
    OVERLAY.with(|o| {
        if let Some(overlay) = o.borrow_mut().as_mut() {
            if overlay.filter.pop().is_some() {
                overlay.rebuild_rows();
            }
        }
    });
}

pub fn clear_filter() {
    OVERLAY.with(|o| {
        if let Some(overlay) = o.borrow_mut().as_mut() {
            if !overlay.filter.is_empty() {
                overlay.filter.clear();
                overlay.rebuild_rows();
            }
        }
    });
}

pub fn select_next() {
    OVERLAY.with(|o| {
        if let Some(overlay) = o.borrow_mut().as_mut() {
            overlay.select_next();
        }
    });
}

pub fn select_previous() {
    OVERLAY.with(|o| {
        if let Some(overlay) = o.borrow_mut().as_mut() {
            overlay.select_previous();
        }
    });
}

pub fn jump_to_row(idx: usize) {
    OVERLAY.with(|o| {
        if let Some(overlay) = o.borrow_mut().as_mut() {
            overlay.jump_to_row(idx);
        }
    });
}

pub fn select_first() {
    OVERLAY.with(|o| {
        if let Some(overlay) = o.borrow_mut().as_mut() {
            overlay.select_first();
        }
    });
}

pub fn select_last() {
    OVERLAY.with(|o| {
        if let Some(overlay) = o.borrow_mut().as_mut() {
            overlay.select_last();
        }
    });
}

pub fn select_page(down: bool) {
    OVERLAY.with(|o| {
        if let Some(overlay) = o.borrow_mut().as_mut() {
            overlay.select_page(down);
        }
    });
}

pub fn expand_tabs_for_selected() {
    OVERLAY.with(|o| {
        if let Some(overlay) = o.borrow_mut().as_mut() {
            overlay.expand_tabs_for_selected();
        }
    });
}

pub fn collapse_tabs_for_selected() {
    OVERLAY.with(|o| {
        if let Some(overlay) = o.borrow_mut().as_mut() {
            overlay.collapse_tabs_for_selected();
        }
    });
}

fn select_index(idx: usize) {
    OVERLAY.with(|o| {
        if let Some(overlay) = o.borrow_mut().as_mut() {
            if idx < overlay.display_rows.len() {
                overlay.focused_search = false;
                overlay.selected = idx;
            }
        }
    });
}

pub fn select_current() {
    // Take the selection out first to avoid borrowing issues during focus.
    let action = OVERLAY.with(|o| o.borrow().as_ref().and_then(OverlayWindow::current_action));
    hide_overlay();
    match action {
        Some(RowAction::FocusWindow(pid, id)) => {
            let _ = ax_focus_window(pid, id);
        }
        Some(RowAction::SelectTab(pid, id, tab_index)) => {
            let _ = ax_select_window_tab(pid, id, tab_index);
        }
        None => {}
    }
}

pub fn toggle_tabs_for_selected() {
    OVERLAY.with(|o| {
        if let Some(overlay) = o.borrow_mut().as_mut() {
            overlay.toggle_tabs_for_selected();
        }
    });
}

pub fn close_selected() {
    let action = OVERLAY.with(|o| o.borrow().as_ref().and_then(OverlayWindow::current_action));
    match action {
        Some(RowAction::SelectTab(pid, window_id, tab_index))
            if ax_close_window_tab(pid, window_id, tab_index) =>
        {
            OVERLAY.with(|o| {
                if let Some(overlay) = o.borrow_mut().as_mut() {
                    overlay.remove_cached_tab(window_id, tab_index);
                    overlay.rebuild_rows();
                }
            });
        }
        Some(RowAction::FocusWindow(pid, window_id)) if ax_close_window(pid, window_id) => {
            let empty = OVERLAY.with(|o| {
                if let Some(overlay) = o.borrow_mut().as_mut() {
                    overlay.windows.retain(|w| w.id != window_id);
                    if overlay.windows.is_empty() {
                        true
                    } else {
                        overlay.rebuild_rows();
                        false
                    }
                } else {
                    false
                }
            });
            if empty {
                hide_overlay();
            }
        }
        _ => {}
    }
}

pub fn toggle_minimize_selected() {
    let selected = OVERLAY.with(|o| o.borrow().as_ref().and_then(|ov| ov.current().cloned()));
    let Some(win) = selected else {
        return;
    };
    if let Some(new_state) = ax_toggle_minimize_window(win.pid, win.id) {
        OVERLAY.with(|o| {
            if let Some(overlay) = o.borrow_mut().as_mut() {
                if let Some(w) = overlay.windows.iter_mut().find(|w| w.id == win.id) {
                    w.minimized = new_state;
                }
                overlay.rebuild_rows();
            }
        });
    }
}

pub fn quit_selected_app() {
    let selected = OVERLAY.with(|o| o.borrow().as_ref().and_then(|ov| ov.current().cloned()));
    let Some(win) = selected else {
        return;
    };
    if quit_app(win.pid) {
        let empty = OVERLAY.with(|o| {
            if let Some(overlay) = o.borrow_mut().as_mut() {
                overlay.windows.retain(|w| w.pid != win.pid);
                if overlay.windows.is_empty() {
                    true
                } else {
                    overlay.rebuild_rows();
                    false
                }
            } else {
                false
            }
        });
        if empty {
            hide_overlay();
        }
    }
}

#[derive(Clone)]
enum DisplayRow {
    Window(usize),
    Tab {
        win_idx: usize,
        tab_index: usize,
        title: String,
        active: bool,
    },
}

#[derive(Default)]
struct DisplayBuildStats {
    window_matches: usize,
    tab_matches: usize,
    first_result_row: Option<usize>,
}

enum RowAction {
    FocusWindow(i32, u32),
    SelectTab(i32, u32, usize),
}

struct OverlayWindow {
    mtm: MainThreadMarker,
    window: Retained<NSWindow>,
    handler: Retained<OverlayHandler>,
    title_label: Retained<NSTextField>,
    status_label: Retained<NSTextField>,
    search_button: Retained<NSButton>,
    clear_button: Retained<NSButton>,
    document: Retained<NSView>,
    buttons: Vec<Retained<OverlayRowButton>>,
    windows: Vec<WindowInfo>,
    current_window_id: Option<u32>,
    display_rows: Vec<DisplayRow>,
    expanded_window_id: Option<u32>,
    expanded_tabs: Vec<TabInfo>,
    tabs_cache: HashMap<u32, Vec<TabInfo>>,
    icon_cache: HashMap<i32, Option<Retained<NSImage>>>,
    filter: String,
    window_width: f64,
    list_height: f64,
    selected: usize,
    focused_search: bool,
    visible: bool,
    sticky: bool,
}

impl OverlayWindow {
    fn new(
        mtm: MainThreadMarker,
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
        let window_count = windows.len().max(1);
        let visible_rows = (window_count as f64).min(MAX_VISIBLE_ROWS);
        let desired_list_height = (visible_rows * ROW_HEIGHT).max(ROW_HEIGHT);

        let mouse = NSEvent::mouseLocation();
        let screens = NSScreen::screens(mtm);
        let screen_frame = screens
            .iter()
            .find(|s| {
                let f = s.frame();
                mouse.x >= f.origin.x
                    && mouse.x < f.origin.x + f.size.width
                    && mouse.y >= f.origin.y
                    && mouse.y < f.origin.y + f.size.height
            })
            .map(|s| s.visibleFrame())
            .or_else(|| NSScreen::mainScreen(mtm).map(|s| s.visibleFrame()))
            .unwrap_or_else(|| NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1440.0, 900.0)));

        // Keep the panel inside the usable screen area (menu bar / Dock excluded).
        let max_window_height = (screen_frame.size.height - SCREEN_MARGIN)
            .max(HEADER_HEIGHT + ROW_HEIGHT + FOOTER_HEIGHT);
        let window_height = (HEADER_HEIGHT + desired_list_height + FOOTER_HEIGHT)
            .min(max_window_height);
        let list_height =
            (window_height - HEADER_HEIGHT - FOOTER_HEIGHT).max(ROW_HEIGHT);
        let window_width =
            WINDOW_WIDTH.min((screen_frame.size.width - SCREEN_MARGIN).max(MIN_WINDOW_WIDTH));

        let x = screen_frame.origin.x + (screen_frame.size.width - window_width) / 2.0;
        let y = screen_frame.origin.y + (screen_frame.size.height - window_height) / 2.0;
        let frame = NSRect::new(NSPoint::new(x, y), NSSize::new(window_width, window_height));

        let style = NSWindowStyleMask::Borderless;
        let window: Retained<NSWindow> = unsafe {
            let w = mtm.alloc::<OverlayNSWindow>();
            let w: Retained<OverlayNSWindow> = msg_send![
                w,
                initWithContentRect: frame,
                styleMask: style,
                backing: objc2_app_kit::NSBackingStoreType::Buffered,
                defer: false
            ];
            Retained::into_super(w)
        };
        let handler = OverlayHandler::new(mtm);
        window.setDelegate(Some(ProtocolObject::from_ref(&*handler)));

        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setLevel(objc2_app_kit::NSFloatingWindowLevel);
        window.setHasShadow(true);
        window.setIgnoresMouseEvents(false);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        window.setTitle(&NSString::from_str("RustCmdTab"));
        if let Some(dark) = unsafe { NSAppearance::appearanceNamed(NSAppearanceNameVibrantDark) } {
            window.setAppearance(Some(&dark));
        }

        let content_view: Retained<NSView> = unsafe { msg_send![&*window, contentView] };

        // Frosted-glass background with subtle border.
        let bg_frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(window_width, window_height));
        let bg = unsafe {
            let v = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), bg_frame);
            v.setMaterial(NSVisualEffectMaterial::HUDWindow);
            v.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
            v.setState(NSVisualEffectState::Active);
            v.setWantsLayer(true);
            let layer: *mut AnyObject = msg_send![&*v, layer];
            if !layer.is_null() {
                let border_color = NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.14);
                let cg_border: *mut AnyObject = msg_send![&*border_color, CGColor];
                let _: () = msg_send![layer, setCornerRadius: 14.0f64];
                let _: () = msg_send![layer, setMasksToBounds: true];
                let _: () = msg_send![layer, setBorderWidth: 1.0f64];
                let _: () = msg_send![layer, setBorderColor: cg_border];
            }
            v
        };
        content_view.addSubview(&bg);

        // Title.
        let title_label = make_label(
            mtm,
            NSRect::new(NSPoint::new(20.0, window_height - 40.0), NSSize::new(window_width - 40.0, 26.0)),
            &format!("Switch window ({} windows · recent first)", window_count),
            19.0,
            true,
            0.95,
        );
        content_view.addSubview(&title_label);

        // Inline status message (e.g. "No tabs exposed…"), shown instead of
        // overwriting the title.
        let status_label = make_label(
            mtm,
            NSRect::new(NSPoint::new(20.0, window_height - 42.0), NSSize::new(window_width - 40.0, 26.0)),
            "",
            13.5,
            false,
            0.72,
        );
        status_label.setAlignment(NSTextAlignment::Center);
        status_label.setHidden(true);
        content_view.addSubview(&status_label);

        // Search input field at the top (navigate up into it to make overlay sticky & type).
        let search_frame = NSRect::new(
            NSPoint::new(16.0, window_height - 82.0),
            NSSize::new(window_width - 32.0, 32.0),
        );
        let search_button = unsafe {
            let b = NSButton::alloc(mtm);
            let b: Retained<NSButton> = msg_send![b, initWithFrame: search_frame];
            b.setBordered(false);
            b.setButtonType(NSButtonType::MomentaryPushIn);
            b.setAlignment(NSTextAlignment::Left);
            b.setWantsLayer(true);
            b.setTarget(Some(&*handler));
            b.setAction(Some(sel!(searchClicked:)));
            b
        };
        content_view.addSubview(&search_button);

        // Search magnifying-glass icon.
        if let Some(search_icon) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str("magnifyingglass"),
            Some(&NSString::from_str("Search")),
        ) {
            search_icon.setTemplate(true);
            let iv = NSImageView::initWithFrame(
                NSImageView::alloc(mtm),
                NSRect::new(
                    NSPoint::new(28.0, window_height - 73.0),
                    NSSize::new(14.0, 14.0),
                ),
            );
            iv.setImage(Some(&search_icon));
            iv.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            iv.setContentTintColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                1.0, 1.0, 1.0, 0.55,
            )));
            content_view.addSubview(&iv);
        }

        let clear_button = unsafe {
            let b = NSButton::alloc(mtm);
            let b: Retained<NSButton> = msg_send![
                b,
                initWithFrame: NSRect::new(
                    NSPoint::new(window_width - 48.0, window_height - 78.0),
                    NSSize::new(24.0, 24.0),
                )
            ];
            b.setBordered(false);
            b.setButtonType(NSButtonType::MomentaryPushIn);
            b.setAlignment(NSTextAlignment::Center);
            b.setTitle(&NSString::from_str("×"));
            b.setFont(Some(&NSFont::systemFontOfSize(16.0)));
            b.setContentTintColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                1.0, 1.0, 1.0, 0.65,
            )));
            b.setTarget(Some(&*handler));
            b.setAction(Some(sel!(clearFilterClicked:)));
            b.setHidden(true);
            b
        };
        content_view.addSubview(&clear_button);

        // Scroll view for rows.
        let scroll_frame = NSRect::new(
            NSPoint::new(12.0, FOOTER_HEIGHT),
            NSSize::new(window_width - 24.0, list_height),
        );
        let scroll = unsafe {
            let s: Retained<NSScrollView> = msg_send![NSScrollView::alloc(mtm), initWithFrame: scroll_frame];
            s.setHasVerticalScroller(true);
            s.setDrawsBackground(false);
            let _: () = msg_send![&*s, setAutohidesScrollers: true];
            s
        };

        let doc_frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(window_width - 24.0, list_height));
        let document: Retained<NSView> = unsafe { msg_send![NSView::alloc(mtm), initWithFrame: doc_frame] };

        scroll.setDocumentView(Some(&document));
        content_view.addSubview(&scroll);

        // Footer hint.
        let hint = make_label(
            mtm,
            NSRect::new(NSPoint::new(20.0, 6.0), NSSize::new(window_width - 40.0, 18.0)),
            "Type: filter  Tab/↑↓: nav  ←/→: tabs  ⌘W: close  ⌘M: min  ⌘Q: quit  Esc: cancel",
            11.0,
            false,
            0.55,
        );
        content_view.addSubview(&hint);

        let initial_selected = if windows.len() > 1 {
            if reverse {
                windows.len() - 1
            } else {
                1
            }
        } else {
            0
        };
        let mut ov = Self {
            mtm,
            window,
            handler,
            title_label,
            status_label,
            search_button,
            clear_button,
            document,
            buttons: Vec::new(),
            windows,
            current_window_id,
            display_rows: Vec::new(),
            expanded_window_id: None,
            expanded_tabs: Vec::new(),
            tabs_cache: HashMap::new(),
            icon_cache: HashMap::new(),
            filter: String::new(),
            window_width,
            list_height,
            selected: initial_selected,
            focused_search: false,
            visible: false,
            sticky: false,
        };
        ov.rebuild_rows();
        ov.selected = initial_selected;
        ov.apply_selection();
        ov
    }

    fn toggle_tabs_for_selected(&mut self) {
        let Some(win) = self.current().cloned() else {
            return;
        };
        self.sticky = true;
        if self.expanded_window_id == Some(win.id) {
            self.collapse_expanded_tabs();
            return;
        }
        self.expand_tabs_for_window(win);
    }

    fn expand_tabs_for_selected(&mut self) {
        let Some(DisplayRow::Window(win_idx)) = self.display_rows.get(self.selected) else {
            return;
        };
        let win = self.windows[*win_idx].clone();
        if self.expanded_window_id == Some(win.id) {
            return;
        }
        self.sticky = true;
        self.expand_tabs_for_window(win);
    }

    fn collapse_tabs_for_selected(&mut self) {
        if self.expanded_window_id.is_none() {
            return;
        }
        let selected_window_id = match self.display_rows.get(self.selected) {
            Some(DisplayRow::Tab { win_idx, .. }) => Some(self.windows[*win_idx].id),
            _ => None,
        };
        self.collapse_expanded_tabs();
        if let Some(id) = selected_window_id {
            if let Some(pos) = self
                .display_rows
                .iter()
                .position(|r| matches!(r, DisplayRow::Window(i) if self.windows[*i].id == id))
            {
                self.selected = pos;
                self.apply_selection();
            }
        }
    }

    fn collapse_expanded_tabs(&mut self) {
        self.expanded_window_id = None;
        self.expanded_tabs.clear();
        self.rebuild_rows();
    }

    fn expand_tabs_for_window(&mut self, win: WindowInfo) {
        let tabs = ax_window_tabs(win.pid, win.id);
        self.tabs_cache.insert(win.id, tabs.clone());
        if tabs.is_empty() {
            self.expanded_window_id = None;
            self.expanded_tabs.clear();
            self.rebuild_rows();
            self.show_status_message(&format!(
                "No tabs exposed via Accessibility for {}",
                win.owner
            ));
            return;
        }
        self.expanded_window_id = Some(win.id);
        self.expanded_tabs = tabs;
        self.rebuild_rows();
        // Keep focus on the expanded window's row (or first tab right below it).
        if let Some(pos) = self
            .display_rows
            .iter()
            .position(|r| matches!(r, DisplayRow::Window(i) if self.windows[*i].id == win.id))
        {
            self.selected = if pos + 1 < self.display_rows.len()
                && matches!(self.display_rows[pos + 1], DisplayRow::Tab { .. })
            {
                pos + 1
            } else {
                pos
            };
            self.apply_selection();
        }
    }

    fn jump_to_row(&mut self, idx: usize) {
        if idx < self.display_rows.len() {
            self.focused_search = false;
            self.selected = idx;
            self.apply_selection();
        }
    }

    fn select_first(&mut self) {
        if self.display_rows.is_empty() {
            return;
        }
        self.focused_search = false;
        self.selected = 0;
        self.apply_selection();
    }

    fn select_last(&mut self) {
        if self.display_rows.is_empty() {
            return;
        }
        self.focused_search = false;
        self.selected = self.display_rows.len() - 1;
        self.apply_selection();
    }

    fn select_page(&mut self, down: bool) {
        if self.display_rows.is_empty() {
            return;
        }
        let page = ((self.list_height / ROW_HEIGHT) as usize).max(1);
        self.focused_search = false;
        if down {
            self.selected = (self.selected + page).min(self.display_rows.len() - 1);
        } else {
            self.selected = self.selected.saturating_sub(page);
        }
        self.apply_selection();
    }

    fn remove_cached_tab(&mut self, window_id: u32, tab_index: usize) {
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

    fn show_status_message(&mut self, message: &str) {
        self.title_label.setHidden(true);
        self.status_label.setHidden(false);
        self.status_label.setStringValue(&NSString::from_str(message));
    }

    fn clear_status_message(&mut self) {
        self.status_label.setHidden(true);
        self.title_label.setHidden(false);
    }

    fn ensure_search_tabs_loaded(&mut self) {
        let missing: Vec<(u32, i32)> = self
            .windows
            .iter()
            .filter(|w| is_browser_window(w) && !self.tabs_cache.contains_key(&w.id))
            .map(|w| (w.id, w.pid))
            .collect();
        for (window_id, pid) in missing {
            let tabs = ax_window_tabs(pid, window_id);
            self.tabs_cache.insert(window_id, tabs);
        }
    }

    fn rebuild_rows(&mut self) {
        for btn in self.buttons.drain(..) {
            btn.removeFromSuperview();
        }
        self.clear_status_message();

        let query = self.filter.to_lowercase();
        if !query.is_empty() {
            self.ensure_search_tabs_loaded();
        }
        let stats = self.build_display_rows(&query);
        self.update_title_and_selection(&query, &stats);
        self.layout_rows();
        self.apply_selection();
    }

    fn build_display_rows(&mut self, query: &str) -> DisplayBuildStats {
        let mut stats = DisplayBuildStats::default();
        self.display_rows.clear();
        for win_idx in 0..self.windows.len() {
            self.append_rows_for_window(win_idx, query, &mut stats);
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

    fn update_title_and_selection(&mut self, query: &str, stats: &DisplayBuildStats) {
        if query.is_empty() {
            self.title_label.setStringValue(&NSString::from_str(&format!(
                "Switch window ({} windows · recent first)",
                self.windows.len()
            )));
            if !self.focused_search && self.selected >= self.display_rows.len() {
                self.selected = self.display_rows.len().saturating_sub(1);
            }
            return;
        }
        let total_matches = stats.window_matches + stats.tab_matches;
        self.title_label.setStringValue(&NSString::from_str(&format!(
            "Switch window ({} matches: {} windows, {} tabs)",
            total_matches, stats.window_matches, stats.tab_matches
        )));
        if self.display_rows.is_empty() {
            self.show_status_message(&format!(
                "No windows or tabs match \"{}\" — Esc to clear",
                self.filter
            ));
        } else {
            self.selected = stats.first_result_row.unwrap_or(0);
        }
    }

    fn layout_rows(&mut self) {
        let row_count = self.display_rows.len().max(1);
        let doc_height = (row_count as f64) * ROW_HEIGHT;
        let effective_doc_height = doc_height.max(self.list_height);
        self.document
            .setFrameSize(NSSize::new(self.window_width - 24.0, effective_doc_height));

        let rows = self.display_rows.clone();
        for (row_idx, row) in rows.iter().enumerate() {
            let y = effective_doc_height - ((row_idx as f64 + 1.0) * ROW_HEIGHT);
            let btn_frame = self.row_frame(row, y);
            let button = match row {
                DisplayRow::Window(win_idx) => {
                    let win = self.windows[*win_idx].clone();
                    self.build_window_row(row_idx, &win, btn_frame)
                }
                DisplayRow::Tab { title, active, .. } => {
                    self.build_tab_row(row_idx, btn_frame, title, *active)
                }
            };
            self.document.addSubview(&button);
            self.buttons.push(button);
        }
    }

    fn row_frame(&self, row: &DisplayRow, y: f64) -> NSRect {
        if matches!(row, DisplayRow::Tab { .. }) {
            NSRect::new(
                NSPoint::new(18.0, y),
                NSSize::new(self.window_width - 76.0, ROW_HEIGHT - ROW_GAP),
            )
        } else {
            NSRect::new(
                NSPoint::new(4.0, y),
                NSSize::new(self.window_width - 48.0, ROW_HEIGHT - ROW_GAP),
            )
        }
    }

    fn build_window_row(
        &mut self,
        row_idx: usize,
        win: &WindowInfo,
        btn_frame: NSRect,
    ) -> Retained<OverlayRowButton> {
        let is_current = self.current_window_id == Some(win.id);
        let query = self.filter.to_lowercase();
        let tab_count = self.tabs_cache.get(&win.id).map(Vec::len).unwrap_or(0);
        let tab_hint = if is_browser_window(win) && tab_count > 0 {
            let chevron = if self.expanded_window_id == Some(win.id) {
                "▾"
            } else {
                "▸"
            };
            format!(
                "  {} {} {}",
                chevron,
                tab_count,
                if tab_count == 1 { "tab" } else { "tabs" }
            )
        } else {
            String::new()
        };
        let icon = self
            .icon_cache
            .entry(win.pid)
            .or_insert_with(|| {
                NSRunningApplication::runningApplicationWithProcessIdentifier(win.pid)
                    .and_then(|app| app.icon())
            })
            .clone();

        let max_title_chars = if is_current {
            48
        } else if !tab_hint.is_empty() {
            50
        } else {
            64
        };
        let base_title = if win.title.is_empty() {
            "<untitled>".to_string()
        } else {
            truncate_with_ellipsis(&win.title, max_title_chars)
        };
        let title_text = if win.minimized {
            format!("{}  [minimized]", base_title)
        } else {
            base_title
        };

        unsafe {
            let b = OverlayRowButton::new(self.mtm, btn_frame);
            b.setBordered(false);
            b.setButtonType(NSButtonType::MomentaryPushIn);
            b.setAlignment(NSTextAlignment::Left);

            if let Some(ref img) = icon {
                let icon_frame = NSRect::new(
                    NSPoint::new(8.0, (btn_frame.size.height - ICON_SIZE) / 2.0),
                    NSSize::new(ICON_SIZE, ICON_SIZE),
                );
                let iv = NSImageView::initWithFrame(NSImageView::alloc(self.mtm), icon_frame);
                iv.setImage(Some(img));
                iv.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
                iv.setWantsLayer(true);
                let icon_layer: *mut AnyObject = msg_send![&*iv, layer];
                if !icon_layer.is_null() {
                    let tint = NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.06);
                    let cg: *mut AnyObject = msg_send![&*tint, CGColor];
                    let _: () = msg_send![icon_layer, setBackgroundColor: cg];
                    let _: () = msg_send![icon_layer, setCornerRadius: 6.0f64];
                    let _: () = msg_send![icon_layer, setMasksToBounds: true];
                }
                b.addSubview(&iv);
            }

            let para = NSMutableParagraphStyle::new();
            para.setAlignment(NSTextAlignment::Left);
            para.setFirstLineHeadIndent(42.0);
            para.setHeadIndent(42.0);

            let highlight = search_highlight_color();
            let owner_font = NSFont::boldSystemFontOfSize(14.0);
            let owner_color = NSColor::whiteColor();
            let owner_attr = attributed_highlighted(
                &win.owner,
                &owner_font,
                &owner_color,
                &highlight,
                &para,
                &query,
            );

            let separator_font = NSFont::systemFontOfSize(13.0);
            let separator_color =
                NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.32);
            let separator_attr =
                attributed_label("  —  ", &separator_font, &separator_color, &para);

            let title_font = NSFont::systemFontOfSize(13.5);
            let title_color = NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.66);
            let title_attr = attributed_highlighted(
                &title_text,
                &title_font,
                &title_color,
                &highlight,
                &para,
                &query,
            );

            let combined = NSMutableAttributedString::new();
            combined.appendAttributedString(&owner_attr);
            combined.appendAttributedString(&separator_attr);
            combined.appendAttributedString(&title_attr);
            if !tab_hint.is_empty() {
                let hint_font = NSFont::systemFontOfSize(11.5);
                let hint_color =
                    NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.52);
                let hint_attr = attributed_label(&tab_hint, &hint_font, &hint_color, &para);
                combined.appendAttributedString(&hint_attr);
            }
            b.setAttributedTitle(&combined);

            if is_current {
                let badge = make_label(
                    self.mtm,
                    NSRect::new(
                        NSPoint::new(btn_frame.size.width - 88.0, 10.0),
                        NSSize::new(78.0, 18.0),
                    ),
                    "● CURRENT",
                    9.5,
                    true,
                    0.95,
                );
                badge.setAlignment(NSTextAlignment::Right);
                badge.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    0.62, 0.78, 1.0, 0.95,
                )));
                b.addSubview(&badge);
            }

            b.setTag(row_idx as isize);
            b.setTarget(Some(&*self.handler));
            b.setAction(Some(sel!(rowClicked:)));
            b
        }
    }

    fn build_tab_row(
        &mut self,
        row_idx: usize,
        btn_frame: NSRect,
        title: &str,
        active: bool,
    ) -> Retained<OverlayRowButton> {
        let query = self.filter.to_lowercase();
        let trimmed = truncate_with_ellipsis(title, 68);
        let label = if active {
            format!("↳  ● {}", trimmed)
        } else {
            format!("↳  {}", trimmed)
        };
        unsafe {
            let b = OverlayRowButton::new(self.mtm, btn_frame);
            b.set_tab_row(true);
            b.setBordered(false);
            b.setButtonType(NSButtonType::MomentaryPushIn);
            b.setAlignment(NSTextAlignment::Left);

            // Subtle vertical guide so tab rows read as nested under their
            // parent window.
            let guide: Retained<NSView> = msg_send![
                NSView::alloc(self.mtm),
                initWithFrame: NSRect::new(NSPoint::new(4.0, 8.0), NSSize::new(2.0, 24.0))
            ];
            guide.setWantsLayer(true);
            let guide_layer: *mut AnyObject = msg_send![&*guide, layer];
            if !guide_layer.is_null() {
                let guide_color = if active {
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.62, 0.78, 1.0, 0.95)
                } else {
                    NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.18)
                };
                let cg: *mut AnyObject = msg_send![&*guide_color, CGColor];
                let _: () = msg_send![guide_layer, setBackgroundColor: cg];
                let _: () = msg_send![guide_layer, setCornerRadius: 1.0f64];
            }
            b.addSubview(&guide);

            let para = NSMutableParagraphStyle::new();
            para.setAlignment(NSTextAlignment::Left);
            para.setFirstLineHeadIndent(34.0);
            para.setHeadIndent(34.0);

            let font = if active {
                NSFont::boldSystemFontOfSize(13.0)
            } else {
                NSFont::systemFontOfSize(13.0)
            };
            let color = if active {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.62, 0.78, 1.0, 1.0)
            } else {
                NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.72)
            };
            let highlight = search_highlight_color();
            let attr_str = attributed_highlighted(
                &label,
                &font,
                &color,
                &highlight,
                &para,
                &query,
            );
            b.setAttributedTitle(&attr_str);
            b.setTag(row_idx as isize);
            b.setTarget(Some(&*self.handler));
            b.setAction(Some(sel!(rowClicked:)));
            b
        }
    }

    fn show(&mut self, mtm: MainThreadMarker) {
        let app = NSApplication::sharedApplication(mtm);
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
        self.window.setAlphaValue(0.0);
        self.window.makeKeyAndOrderFront(None);
        self.visible = true;
        self.apply_selection();

        let window = self.window.clone();
        let animation = RcBlock::new(move |ctx: NonNull<NSAnimationContext>| {
            let context = unsafe { ctx.as_ref() };
            context.setDuration(0.12);
            let animator: *mut AnyObject = unsafe { msg_send![&*window, animator] };
            let _: () = unsafe { msg_send![animator, setAlphaValue: 1.0f64] };
        });
        NSAnimationContext::runAnimationGroup(&animation);
    }

    fn hide(&mut self) {
        self.visible = false;
        let window = self.window.clone();
        let window_for_completion = window.clone();
        let animation = RcBlock::new(move |ctx: NonNull<NSAnimationContext>| {
            let context = unsafe { ctx.as_ref() };
            context.setDuration(0.10);
            let animator: *mut AnyObject = unsafe { msg_send![&*window, animator] };
            let _: () = unsafe { msg_send![animator, setAlphaValue: 0.0f64] };
        });
        let completion = RcBlock::new(move || {
            window_for_completion.orderOut(None);
        });
        NSAnimationContext::runAnimationGroup_completionHandler(&animation, Some(&completion));
    }

    fn apply_selection(&self) {
        self.update_search_box();
        let show_row_selection = !self.focused_search || !self.filter.is_empty();
        for (idx, btn) in self.buttons.iter().enumerate() {
            btn.set_selected_state(show_row_selection && idx == self.selected);
        }
        if show_row_selection {
            self.scroll_selected_into_view();
        } else {
            let effective_doc_height =
                ((self.display_rows.len().max(1) as f64) * ROW_HEIGHT).max(self.list_height);
            let top_rect = NSRect::new(
                NSPoint::new(0.0, effective_doc_height - 1.0),
                NSSize::new(1.0, 1.0),
            );
            unsafe {
                let _: () = msg_send![&*self.document, scrollRectToVisible: top_rect];
            }
        }
    }

    fn update_search_box(&self) {
        unsafe {
            let search_active = self.focused_search || !self.filter.is_empty();
            self.clear_button.setHidden(self.filter.is_empty());
            let layer: *mut AnyObject = msg_send![&*self.search_button, layer];
            if !layer.is_null() {
                let bg = if search_active {
                    NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.12)
                } else {
                    NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.06)
                };
                let border = if search_active {
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.16, 0.44, 0.94, 0.95)
                } else {
                    NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.14)
                };
                let cg_bg: *mut AnyObject = msg_send![&*bg, CGColor];
                let cg_border: *mut AnyObject = msg_send![&*border, CGColor];
                let _: () = msg_send![layer, setBackgroundColor: cg_bg];
                let _: () = msg_send![layer, setBorderColor: cg_border];
                let _: () = msg_send![layer, setBorderWidth: if search_active { 1.5f64 } else { 1.0f64 }];
                let _: () = msg_send![layer, setCornerRadius: 8.0f64];
            }

            let (text, alpha) = if self.filter.is_empty() {
                if self.focused_search {
                    ("Type to filter… ▏".to_string(), 0.70)
                } else {
                    ("Search windows… (type or ↑)".to_string(), 0.48)
                }
            } else {
                (format!("{}▏", self.filter), 1.0)
            };

            let para = NSMutableParagraphStyle::new();
            para.setAlignment(NSTextAlignment::Left);
            para.setFirstLineHeadIndent(34.0);
            para.setHeadIndent(34.0);

            let font = NSFont::systemFontOfSize(13.5);
            let color = NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, alpha);
            let attr_str = attributed_label(&text, &font, &color, &para);
            self.search_button.setAttributedTitle(&attr_str);
        }
    }

    fn scroll_selected_into_view(&self) {
        if self.buttons.is_empty() {
            return;
        }
        let effective_doc_height =
            ((self.display_rows.len().max(1) as f64) * ROW_HEIGHT).max(self.list_height);
        let y = effective_doc_height - ((self.selected as f64 + 1.0) * ROW_HEIGHT);
        let rect = NSRect::new(NSPoint::new(0.0, y), NSSize::new(1.0, ROW_HEIGHT));
        unsafe {
            let _: () = msg_send![&*self.document, scrollRectToVisible: rect];
        }
    }

    fn select_next(&mut self) {
        if self.display_rows.is_empty() {
            self.focused_search = true;
            self.sticky = true;
            self.apply_selection();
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
        self.apply_selection();
    }

    fn select_previous(&mut self) {
        if self.display_rows.is_empty() {
            self.focused_search = true;
            self.sticky = true;
            self.apply_selection();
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
        self.apply_selection();
    }

    fn current(&self) -> Option<&WindowInfo> {
        self.display_rows.get(self.selected).and_then(|row| match row {
            DisplayRow::Window(win_idx) | DisplayRow::Tab { win_idx, .. } => {
                self.windows.get(*win_idx)
            }
        })
    }

    fn current_action(&self) -> Option<RowAction> {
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
}

fn make_label(
    mtm: MainThreadMarker,
    frame: NSRect,
    text: &str,
    size: f64,
    bold: bool,
    alpha: f64,
) -> Retained<NSTextField> {
    unsafe {
        let label: Retained<NSTextField> = msg_send![NSTextField::alloc(mtm), initWithFrame: frame];
        label.setStringValue(&NSString::from_str(text));
        label.setBezeled(false);
        label.setDrawsBackground(false);
        let _: () = msg_send![&*label, setEditable: false];
        let _: () = msg_send![&*label, setSelectable: false];
        let font = if bold {
            NSFont::boldSystemFontOfSize(size)
        } else {
            NSFont::systemFontOfSize(size)
        };
        label.setFont(Some(&font));
        label.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            1.0, 1.0, 1.0, alpha,
        )));
        label
    }
}

fn attributed_label(
    text: &str,
    font: &NSFont,
    color: &NSColor,
    para: &NSMutableParagraphStyle,
) -> Retained<NSAttributedString> {
    unsafe {
        let attrs = NSDictionary::from_slices(
            &[
                NSForegroundColorAttributeName,
                NSFontAttributeName,
                NSParagraphStyleAttributeName,
            ],
            &[
                &*(color as *const NSColor as *const AnyObject),
                &*(font as *const NSFont as *const AnyObject),
                &*(para as *const NSMutableParagraphStyle as *const AnyObject),
            ],
        );
        NSAttributedString::initWithString_attributes(
            NSAttributedString::alloc(),
            &NSString::from_str(text),
            Some(&attrs),
        )
    }
}

fn is_browser_window(win: &WindowInfo) -> bool {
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

fn window_matches_query(win: &WindowInfo, query: &str) -> bool {
    win.owner.to_lowercase().contains(query) || win.title.to_lowercase().contains(query)
}

fn tab_matches_query(tab: &TabInfo, query: &str) -> bool {
    tab.title.to_lowercase().contains(query)
}

fn truncate_with_ellipsis(text: &str, max_chars: usize) -> String {
    if text.chars().count() > max_chars {
        let mut s: String = text.chars().take(max_chars).collect();
        s.push('…');
        s
    } else {
        text.to_string()
    }
}

fn search_highlight_color() -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.86, 0.42, 1.0)
}

fn attributed_highlighted(
    text: &str,
    font: &NSFont,
    color: &NSColor,
    highlight: &NSColor,
    para: &NSMutableParagraphStyle,
    query: &str,
) -> Retained<NSAttributedString> {
    if query.is_empty() {
        return attributed_label(text, font, color, para);
    }
    let lower = text.to_lowercase();
    if lower.len() != text.len() || !lower.contains(query) {
        return attributed_label(text, font, color, para);
    }
    let result = NSMutableAttributedString::new();
    let mut cursor = 0usize;
    for (start, _) in lower.match_indices(query) {
        let end = start + query.len();
        if start < cursor {
            continue;
        }
        if start > cursor {
            let normal = attributed_label(&text[cursor..start], font, color, para);
            result.appendAttributedString(&normal);
        }
        let matched = attributed_label(&text[start..end], font, highlight, para);
        result.appendAttributedString(&matched);
        cursor = end;
    }
    if cursor < text.len() {
        let normal = attributed_label(&text[cursor..], font, color, para);
        result.appendAttributedString(&normal);
    }
    Retained::into_super(result)
}
