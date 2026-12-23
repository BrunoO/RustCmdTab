//! Overlay switcher UI — a floating, borderless window listing every window.
//!
//! Keyboard navigation is handled by the CGEventTap callback in hotkey.rs,
//! which defers to main-runloop actions calling these helpers.

use crate::accessibility::{
    ax_close_window, ax_focus_window, ax_select_window_tab, ax_toggle_minimize_window,
    ax_window_tabs, quit_app, TabInfo,
};
use crate::windows::WindowInfo;
use block2::RcBlock;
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

thread_local! {
    static OVERLAY: RefCell<Option<OverlayWindow>> = const { RefCell::new(None) };
}

/// Show the overlay with the given window list. No-op if already visible.
pub fn show_overlay(windows: Vec<WindowInfo>, reverse: bool, current_window_id: Option<u32>) {
    if is_visible() {
        return;
    }
    let mtm = unsafe { MainThreadMarker::new_unchecked() };
    let mut overlay = OverlayWindow::new(mtm, windows, reverse, current_window_id);
    overlay.show(mtm);
    OVERLAY.with(|o| *o.borrow_mut() = Some(overlay));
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
    let action = OVERLAY.with(|o| o.borrow().as_ref().and_then(|ov| ov.current_action()));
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
    let selected = OVERLAY.with(|o| o.borrow().as_ref().and_then(|ov| ov.current().cloned()));
    let Some(win) = selected else {
        return;
    };
    if ax_close_window(win.pid, win.id) {
        let empty = OVERLAY.with(|o| {
            if let Some(overlay) = o.borrow_mut().as_mut() {
                overlay.windows.retain(|w| w.id != win.id);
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
    scroll: Retained<NSScrollView>,
    document: Retained<NSView>,
    buttons: Vec<Retained<OverlayRowButton>>,
    windows: Vec<WindowInfo>,
    current_window_id: Option<u32>,
    display_rows: Vec<DisplayRow>,
    expanded_window_id: Option<u32>,
    expanded_tabs: Vec<TabInfo>,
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
        windows: Vec<WindowInfo>,
        reverse: bool,
        current_window_id: Option<u32>,
    ) -> Self {
        let window_count = windows.len().max(1);
        let row_height: f64 = 44.0;
        let header_height: f64 = 94.0;
        let footer_height: f64 = 28.0;
        let visible_rows = (window_count as f64).min(14.0);
        let desired_list_height = (visible_rows * row_height).max(row_height);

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
        let max_window_height = (screen_frame.size.height - 24.0).max(
            header_height + row_height + footer_height,
        );
        let window_height =
            (header_height + desired_list_height + footer_height).min(max_window_height);
        let list_height = (window_height - header_height - footer_height).max(row_height);
        let window_width = 760.0f64.min((screen_frame.size.width - 24.0).max(420.0));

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
        window.setLevel(unsafe { std::mem::transmute(3i64) }); // NSFloatingWindowLevel
        window.setHasShadow(true);
        window.setIgnoresMouseEvents(false);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        window.setTitle(&NSString::from_str("AltTab Rust"));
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
            &format!("Switch window ({} windows)", window_count),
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
            unsafe {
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
        }

        // Scroll view for rows.
        let scroll_frame = NSRect::new(
            NSPoint::new(12.0, footer_height),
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
            "Tab/↑↓: nav  ⌘T: tabs  ⌘W: close  ⌘M: min  ⌘Q: quit  Esc: cancel",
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
            scroll,
            document,
            buttons: Vec::new(),
            windows,
            current_window_id,
            display_rows: Vec::new(),
            expanded_window_id: None,
            expanded_tabs: Vec::new(),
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
            self.expanded_window_id = None;
            self.expanded_tabs.clear();
            self.rebuild_rows();
            return;
        }
        let tabs = ax_window_tabs(win.pid, win.id);
        if tabs.is_empty() {
            self.expanded_window_id = None;
            self.expanded_tabs.clear();
            self.rebuild_rows();
            self.title_label.setHidden(true);
            self.status_label.setHidden(false);
            self.status_label.setStringValue(&NSString::from_str(&format!(
                "No tabs exposed via Accessibility for {}",
                win.owner
            )));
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

    fn rebuild_rows(&mut self) {
        for btn in self.buttons.drain(..) {
            btn.removeFromSuperview();
        }
        self.status_label.setHidden(true);
        self.title_label.setHidden(false);

        let query = self.filter.to_lowercase();
        let filtered_win_indices: Vec<usize> = self
            .windows
            .iter()
            .enumerate()
            .filter(|(_, w)| {
                query.is_empty()
                    || w.owner.to_lowercase().contains(&query)
                    || w.title.to_lowercase().contains(&query)
            })
            .map(|(i, _)| i)
            .collect();

        self.display_rows.clear();
        for &win_idx in &filtered_win_indices {
            self.display_rows.push(DisplayRow::Window(win_idx));
            if self.expanded_window_id == Some(self.windows[win_idx].id) {
                for t in &self.expanded_tabs {
                    self.display_rows.push(DisplayRow::Tab {
                        win_idx,
                        tab_index: t.index,
                        title: t.title.clone(),
                        active: t.active,
                    });
                }
            }
        }

        if self.filter.is_empty() {
            self.title_label.setStringValue(&NSString::from_str(&format!(
                "Switch window ({} windows)",
                self.windows.len()
            )));
            if !self.focused_search && self.selected >= self.display_rows.len() {
                self.selected = self.display_rows.len().saturating_sub(1);
            }
        } else {
            self.title_label.setStringValue(&NSString::from_str(&format!(
                "Switch window ({}/{})",
                filtered_win_indices.len(),
                self.windows.len(),
            )));
            self.selected = 0;
        }

        let row_height: f64 = 44.0;
        let row_count = self.display_rows.len().max(1);
        let doc_height = (row_count as f64) * row_height;
        let effective_doc_height = doc_height.max(self.list_height);
        self.document
            .setFrameSize(NSSize::new(self.window_width - 24.0, effective_doc_height));

        for (row_idx, row) in self.display_rows.iter().enumerate() {
            // y is from bottom of document; anchor rows at the top of `effective_doc_height`.
            let y = effective_doc_height - ((row_idx as f64 + 1.0) * row_height);
            let is_tab_row = matches!(row, DisplayRow::Tab { .. });
            let btn_frame = if is_tab_row {
                NSRect::new(
                    NSPoint::new(18.0, y),
                    NSSize::new(self.window_width - 76.0, row_height - 4.0),
                )
            } else {
                NSRect::new(
                    NSPoint::new(4.0, y),
                    NSSize::new(self.window_width - 48.0, row_height - 4.0),
                )
            };

            let button = match row {
                DisplayRow::Window(win_idx) => {
                    let win = &self.windows[*win_idx];
                    let is_current = self.current_window_id == Some(win.id);
                    let icon = self
                        .icon_cache
                        .entry(win.pid)
                        .or_insert_with(|| {
                            NSRunningApplication::runningApplicationWithProcessIdentifier(win.pid)
                                .and_then(|app| app.icon())
                        })
                        .clone();

                    let max_title_chars = if is_current { 52 } else { 64 };
                    let base_title = if win.title.is_empty() {
                        "<untitled>".to_string()
                    } else if win.title.chars().count() > max_title_chars {
                        let mut s: String = win.title.chars().take(max_title_chars).collect();
                        s.push('…');
                        s
                    } else {
                        win.title.clone()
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
                            let icon_frame =
                                NSRect::new(NSPoint::new(8.0, 8.0), NSSize::new(24.0, 24.0));
                            let iv =
                                NSImageView::initWithFrame(NSImageView::alloc(self.mtm), icon_frame);
                            iv.setImage(Some(img));
                            iv.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
                            iv.setWantsLayer(true);
                            let icon_layer: *mut AnyObject = msg_send![&*iv, layer];
                            if !icon_layer.is_null() {
                                let tint = NSColor::colorWithSRGBRed_green_blue_alpha(
                                    1.0, 1.0, 1.0, 0.06,
                                );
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

                        let owner_font = NSFont::boldSystemFontOfSize(14.0);
                        let owner_color = NSColor::whiteColor();
                        let owner_attrs = NSDictionary::from_slices(
                            &[
                                NSForegroundColorAttributeName,
                                NSFontAttributeName,
                                NSParagraphStyleAttributeName,
                            ],
                            &[
                                &*(&*owner_color as *const NSColor as *const AnyObject),
                                &*(&*owner_font as *const NSFont as *const AnyObject),
                                &*(&*para as *const NSMutableParagraphStyle as *const AnyObject),
                            ],
                        );
                        let owner_attr = NSAttributedString::initWithString_attributes(
                            NSAttributedString::alloc(),
                            &NSString::from_str(&win.owner),
                            Some(&owner_attrs),
                        );

                        let separator_font = NSFont::systemFontOfSize(13.0);
                        let separator_color =
                            NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.32);
                        let separator_attrs = NSDictionary::from_slices(
                            &[
                                NSForegroundColorAttributeName,
                                NSFontAttributeName,
                                NSParagraphStyleAttributeName,
                            ],
                            &[
                                &*(&*separator_color as *const NSColor as *const AnyObject),
                                &*(&*separator_font as *const NSFont as *const AnyObject),
                                &*(&*para as *const NSMutableParagraphStyle as *const AnyObject),
                            ],
                        );
                        let separator_attr = NSAttributedString::initWithString_attributes(
                            NSAttributedString::alloc(),
                            &NSString::from_str("  —  "),
                            Some(&separator_attrs),
                        );

                        let title_font = NSFont::systemFontOfSize(13.5);
                        let title_color =
                            NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.66);
                        let title_attrs = NSDictionary::from_slices(
                            &[
                                NSForegroundColorAttributeName,
                                NSFontAttributeName,
                                NSParagraphStyleAttributeName,
                            ],
                            &[
                                &*(&*title_color as *const NSColor as *const AnyObject),
                                &*(&*title_font as *const NSFont as *const AnyObject),
                                &*(&*para as *const NSMutableParagraphStyle as *const AnyObject),
                            ],
                        );
                        let title_attr = NSAttributedString::initWithString_attributes(
                            NSAttributedString::alloc(),
                            &NSString::from_str(&title_text),
                            Some(&title_attrs),
                        );

                        let combined = NSMutableAttributedString::new();
                        combined.appendAttributedString(&owner_attr);
                        combined.appendAttributedString(&separator_attr);
                        combined.appendAttributedString(&title_attr);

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
                DisplayRow::Tab { title, active, .. } => {
                    let trimmed = if title.chars().count() > 68 {
                        let mut s: String = title.chars().take(68).collect();
                        s.push('…');
                        s
                    } else {
                        title.clone()
                    };
                    let label = if *active {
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

                        // Subtle vertical guide so tab rows read as nested under
                        // their parent window.
                        let guide: Retained<NSView> = msg_send![
                            NSView::alloc(self.mtm),
                            initWithFrame: NSRect::new(
                                NSPoint::new(4.0, 8.0),
                                NSSize::new(2.0, 24.0),
                            )
                        ];
                        guide.setWantsLayer(true);
                        let guide_layer: *mut AnyObject = msg_send![&*guide, layer];
                        if !guide_layer.is_null() {
                            let guide_color = if *active {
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

                        let font = if *active {
                            NSFont::boldSystemFontOfSize(13.0)
                        } else {
                            NSFont::systemFontOfSize(13.0)
                        };
                        let color = if *active {
                            NSColor::colorWithSRGBRed_green_blue_alpha(0.62, 0.78, 1.0, 1.0)
                        } else {
                            NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.72)
                        };
                        let attrs = NSDictionary::from_slices(
                            &[
                                NSForegroundColorAttributeName,
                                NSFontAttributeName,
                                NSParagraphStyleAttributeName,
                            ],
                            &[
                                &*(&*color as *const NSColor as *const AnyObject),
                                &*(&*font as *const NSFont as *const AnyObject),
                                &*(&*para as *const NSMutableParagraphStyle as *const AnyObject),
                            ],
                        );
                        let attr_str = NSAttributedString::initWithString_attributes(
                            NSAttributedString::alloc(),
                            &NSString::from_str(&label),
                            Some(&attrs),
                        );
                        b.setAttributedTitle(&attr_str);
                        b.setTag(row_idx as isize);
                        b.setTarget(Some(&*self.handler));
                        b.setAction(Some(sel!(rowClicked:)));
                        b
                    }
                }
            };
            self.document.addSubview(&button);
            self.buttons.push(button);
        }

        self.apply_selection();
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
        for (idx, btn) in self.buttons.iter().enumerate() {
            btn.set_selected_state(!self.focused_search && idx == self.selected);
        }
        if !self.focused_search {
            self.scroll_selected_into_view();
        } else {
            let row_height = 44.0f64;
            let effective_doc_height =
                ((self.display_rows.len().max(1) as f64) * row_height).max(self.list_height);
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
            let layer: *mut AnyObject = msg_send![&*self.search_button, layer];
            if !layer.is_null() {
                let bg = if self.focused_search {
                    NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.12)
                } else {
                    NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.06)
                };
                let border = if self.focused_search {
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.16, 0.44, 0.94, 0.95)
                } else {
                    NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.14)
                };
                let cg_bg: *mut AnyObject = msg_send![&*bg, CGColor];
                let cg_border: *mut AnyObject = msg_send![&*border, CGColor];
                let _: () = msg_send![layer, setBackgroundColor: cg_bg];
                let _: () = msg_send![layer, setBorderColor: cg_border];
                let _: () = msg_send![layer, setBorderWidth: if self.focused_search { 1.5f64 } else { 1.0f64 }];
                let _: () = msg_send![layer, setCornerRadius: 8.0f64];
            }

            let (text, alpha) = if self.filter.is_empty() {
                if self.focused_search {
                    ("Type to filter… ▏".to_string(), 0.70)
                } else {
                    ("Search windows… (↑ to focus)".to_string(), 0.48)
                }
            } else if self.focused_search {
                (format!("{}▏", self.filter), 1.0)
            } else {
                (self.filter.clone(), 0.92)
            };

            let para = NSMutableParagraphStyle::new();
            para.setAlignment(NSTextAlignment::Left);
            para.setFirstLineHeadIndent(34.0);
            para.setHeadIndent(34.0);

            let font = NSFont::systemFontOfSize(13.5);
            let color = NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, alpha);
            let attrs = NSDictionary::from_slices(
                &[
                    NSForegroundColorAttributeName,
                    NSFontAttributeName,
                    NSParagraphStyleAttributeName,
                ],
                &[
                    &*(&*color as *const NSColor as *const AnyObject),
                    &*(&*font as *const NSFont as *const AnyObject),
                    &*(&*para as *const NSMutableParagraphStyle as *const AnyObject),
                ],
            );
            let attr_str = NSAttributedString::initWithString_attributes(
                NSAttributedString::alloc(),
                &NSString::from_str(&text),
                Some(&attrs),
            );
            self.search_button.setAttributedTitle(&attr_str);
        }
    }

    fn scroll_selected_into_view(&self) {
        if self.buttons.is_empty() {
            return;
        }
        let row_height = 44.0f64;
        let effective_doc_height =
            ((self.display_rows.len().max(1) as f64) * row_height).max(self.list_height);
        let y = effective_doc_height - ((self.selected as f64 + 1.0) * row_height);
        let rect = NSRect::new(NSPoint::new(0.0, y), NSSize::new(1.0, row_height));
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
            self.selected = 0;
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
            self.selected = self.display_rows.len() - 1;
        } else if self.selected > 0 {
            self.selected -= 1;
        } else {
            self.focused_search = true;
            self.sticky = true;
        }
        self.apply_selection();
    }

    fn current(&self) -> Option<&WindowInfo> {
        let idx = if self.focused_search { 0 } else { self.selected };
        self.display_rows.get(idx).and_then(|row| match row {
            DisplayRow::Window(win_idx) | DisplayRow::Tab { win_idx, .. } => {
                self.windows.get(*win_idx)
            }
        })
    }

    fn current_action(&self) -> Option<RowAction> {
        let idx = if self.focused_search { 0 } else { self.selected };
        self.display_rows.get(idx).and_then(|row| match row {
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
