//! Overlay switcher UI — a floating, borderless window listing every window.
//!
//! Keyboard navigation is handled by the CGEventTap callback in app.rs,
//! which defers to main-runloop actions calling these helpers.

use crate::switcher_model::{DisplayRow, SwitcherModel};
use crate::tab_service::TabService;
use crate::windows::WindowInfo;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{
    define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly,
};
use objc2_app_kit::{
    NSAccessibility, NSAnimationContext, NSAppearance, NSAppearanceCustomization,
    NSAppearanceNameVibrantDark, NSApplication, NSAttributedStringNSStringDrawing, NSButton,
    NSButtonType, NSColor, NSEvent, NSFont, NSFontAttributeName, NSForegroundColorAttributeName,
    NSImage, NSImageScaling, NSImageView, NSMutableParagraphStyle, NSParagraphStyleAttributeName,
    NSRunningApplication, NSScreen, NSScrollView, NSTextAlignment, NSTextField, NSTrackingArea,
    NSTrackingAreaOptions, NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial,
    NSVisualEffectState, NSVisualEffectView, NSWindow, NSWindowCollectionBehavior,
    NSWindowDelegate, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{
    NSAttributedString, NSDictionary, NSMutableAttributedString, NSNotification, NSObject,
    NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr::NonNull;

const ROW_HEIGHT: f64 = 44.0;
const ROW_GAP: f64 = 4.0;
const MAX_VISIBLE_ROWS: f64 = 14.0;
const HEADER_HEIGHT: f64 = 94.0;
const FOOTER_HEIGHT: f64 = 28.0;
const WINDOW_WIDTH: f64 = 760.0;
const SCREEN_MARGIN: f64 = 24.0;
const MIN_WINDOW_WIDTH: f64 = 420.0;
const ICON_SIZE: f64 = 24.0;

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
    normal_title: RefCell<Option<Retained<NSAttributedString>>>,
    selected_title: RefCell<Option<Retained<NSAttributedString>>>,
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
            normal_title: RefCell::new(None),
            selected_title: RefCell::new(None),
        });
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    fn set_tab_row(&self, is_tab: bool) {
        self.ivars().is_tab.set(is_tab);
        self.update_bg();
    }

    fn set_titles(
        &self,
        normal: Retained<NSAttributedString>,
        selected: Retained<NSAttributedString>,
    ) {
        *self.ivars().normal_title.borrow_mut() = Some(normal);
        *self.ivars().selected_title.borrow_mut() = Some(selected);
        self.apply_title();
    }

    fn apply_title(&self) {
        let title = if self.ivars().selected.get() {
            self.ivars().selected_title.borrow().clone()
        } else {
            self.ivars().normal_title.borrow().clone()
        };
        if let Some(title) = title {
            self.setAttributedTitle(&title);
        }
    }

    fn set_selected_state(&self, selected: bool) {
        self.ivars().selected.set(selected);
        self.setState(if selected { 1 } else { 0 });
        unsafe {
            let _: () = msg_send![self, setAccessibilitySelected: selected];
        }
        self.apply_title();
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
            crate::switcher_controller::hide_overlay();
        }
    }

    impl OverlayHandler {
        #[unsafe(method(rowClicked:))]
        fn row_clicked(&self, sender: &NSButton) {
            let tag = sender.tag();
            if tag >= 0 {
                crate::switcher_controller::row_clicked(tag as usize);
            }
        }

        #[unsafe(method(searchClicked:))]
        fn search_clicked(&self, _sender: &NSButton) {
            crate::switcher_controller::focus_search();
        }

        #[unsafe(method(clearFilterClicked:))]
        fn clear_filter_clicked(&self, _sender: &NSButton) {
            crate::switcher_controller::clear_filter();
        }
    }
);

impl OverlayHandler {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![mtm.alloc::<Self>(), init] }
    }
}

pub(crate) struct OverlayView {
    mtm: MainThreadMarker,
    window: Retained<NSWindow>,
    handler: Retained<OverlayHandler>,
    title_label: Retained<NSTextField>,
    status_label: Retained<NSTextField>,
    search_button: Retained<NSButton>,
    clear_button: Retained<NSButton>,
    document: Retained<NSView>,
    buttons: Vec<Retained<OverlayRowButton>>,
    icon_cache: HashMap<i32, Option<Retained<NSImage>>>,
    window_width: f64,
    list_height: f64,
    visible: bool,
}

impl OverlayView {
    pub(crate) fn new(mtm: MainThreadMarker, window_count: usize) -> Self {
        let window_count = window_count.max(1);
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

        // Semi-opaque dark layer keeps text contrast predictable regardless of
        // the wallpaper/window behind the translucent HUD material.
        let dim = unsafe {
            let v = NSView::initWithFrame(NSView::alloc(mtm), bg_frame);
            v.setWantsLayer(true);
            let layer: *mut AnyObject = msg_send![&*v, layer];
            if !layer.is_null() {
                let tint = NSColor::colorWithSRGBRed_green_blue_alpha(0.0, 0.0, 0.0, 0.82);
                let cg: *mut AnyObject = msg_send![&*tint, CGColor];
                let border_color =
                    NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.18);
                let cg_border: *mut AnyObject = msg_send![&*border_color, CGColor];
                let _: () = msg_send![layer, setBackgroundColor: cg];
                let _: () = msg_send![layer, setCornerRadius: 14.0f64];
                let _: () = msg_send![layer, setMasksToBounds: true];
                let _: () = msg_send![layer, setBorderWidth: 1.0f64];
                let _: () = msg_send![layer, setBorderColor: cg_border];
            }
            v
        };
        content_view.addSubview(&dim);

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
            b.setAccessibilityLabel(Some(&NSString::from_str(
                "Search windows and tabs",
            )));
            b.setAccessibilityHelp(Some(&NSString::from_str(
                "Type anywhere in the switcher to filter windows and tabs",
            )));
            b.setAccessibilityRoleDescription(Some(&NSString::from_str("Search field")));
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
                1.0, 1.0, 1.0, 0.70,
            )));
            content_view.addSubview(&iv);
        }

        let clear_button = unsafe {
            let b = NSButton::alloc(mtm);
            let b: Retained<NSButton> = msg_send![
                b,
                initWithFrame: NSRect::new(
                    NSPoint::new(window_width - 48.0, window_height - 82.0),
                    NSSize::new(32.0, 32.0),
                )
            ];
            b.setBordered(false);
            b.setButtonType(NSButtonType::MomentaryPushIn);
            b.setAlignment(NSTextAlignment::Center);
            b.setTitle(&NSString::from_str("×"));
            b.setFont(Some(&NSFont::systemFontOfSize(18.0)));
            b.setContentTintColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                1.0, 1.0, 1.0, 0.78,
            )));
            b.setTarget(Some(&*handler));
            b.setAction(Some(sel!(clearFilterClicked:)));
            b.setAccessibilityLabel(Some(&NSString::from_str("Clear search")));
            b.setAccessibilityHelp(Some(&NSString::from_str(
                "Clear the current search filter",
            )));
            b.setAccessibilityRoleDescription(Some(&NSString::from_str("Clear search button")));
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
            0.65,
        );
        content_view.addSubview(&hint);

        Self {
            mtm,
            window,
            handler,
            title_label,
            status_label,
            search_button,
            clear_button,
            document,
            buttons: Vec::new(),
            icon_cache: HashMap::new(),
            window_width,
            list_height,
            visible: false,
        }
    }

    pub(crate) fn show_status_message(&mut self, message: &str) {
        self.title_label.setHidden(true);
        self.status_label.setHidden(false);
        self.status_label.setStringValue(&NSString::from_str(message));
    }

    pub(crate) fn render(
        &mut self,
        model: &SwitcherModel,
        tabs: &TabService,
        title: &str,
        status: Option<&str>,
    ) {
        self.title_label.setStringValue(&NSString::from_str(title));
        self.title_label.setHidden(status.is_some());
        if let Some(message) = status {
            self.status_label.setHidden(false);
            self.status_label.setStringValue(&NSString::from_str(message));
        } else {
            self.status_label.setHidden(true);
        }
        self.rebuild_rows(model, tabs);
        self.apply_selection(model);
    }

    fn rebuild_rows(&mut self, model: &SwitcherModel, tabs: &TabService) {
        for btn in self.buttons.drain(..) {
            btn.removeFromSuperview();
        }
        let row_count = model.display_rows.len().max(1);
        let doc_height = (row_count as f64) * ROW_HEIGHT;
        let effective_doc_height = doc_height.max(self.list_height);
        self.document
            .setFrameSize(NSSize::new(self.window_width - 24.0, effective_doc_height));

        let rows = model.display_rows.clone();
        for (row_idx, row) in rows.iter().enumerate() {
            let y = effective_doc_height - ((row_idx as f64 + 1.0) * ROW_HEIGHT);
            let btn_frame = self.row_frame(row, y);
            let button = match row {
                DisplayRow::Window(win_idx) => {
                    let win = model.windows[*win_idx].clone();
                    self.build_window_row(model, tabs, row_idx, &win, btn_frame)
                }
                DisplayRow::Tab { title, active, .. } => {
                    self.build_tab_row(model, row_idx, btn_frame, title, *active)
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
        model: &SwitcherModel,
        tabs: &TabService,
        row_idx: usize,
        win: &WindowInfo,
        btn_frame: NSRect,
    ) -> Retained<OverlayRowButton> {
        let is_current = model.current_window_id == Some(win.id);
        let query = model.filter.to_lowercase();
        let tab_count = tabs.tab_count(win.id);
        let tab_hint = if tab_count > 0 {
            let chevron = if model.expanded_window_id == Some(win.id) {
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

        let para = NSMutableParagraphStyle::new();
        para.setAlignment(NSTextAlignment::Left);
        para.setFirstLineHeadIndent(42.0);
        para.setHeadIndent(42.0);

        let owner_font = NSFont::boldSystemFontOfSize(14.0);
        let separator_font = NSFont::systemFontOfSize(13.0);
        let title_font = NSFont::systemFontOfSize(13.5);
        let hint_font = NSFont::systemFontOfSize(11.5);
        let owner_width = measure_text_width(&win.owner, &owner_font, &para);
        let separator_width = measure_text_width("  —  ", &separator_font, &para);
        let hint_width = if tab_hint.is_empty() {
            0.0
        } else {
            measure_text_width(&tab_hint, &hint_font, &para)
        };
        let badge_reserve = if is_current { 90.0 } else { 0.0 };
        let available_title = (btn_frame.size.width
            - 42.0
            - 10.0
            - badge_reserve
            - owner_width
            - separator_width
            - hint_width)
            .max(24.0);
        let suffix = if win.minimized { "  [minimized]" } else { "" };
        let suffix_width = if suffix.is_empty() {
            0.0
        } else {
            measure_text_width(suffix, &title_font, &para)
        };
        let base_title = if win.title.is_empty() {
            "<untitled>".to_string()
        } else {
            truncate_to_width(
                &win.title,
                &title_font,
                (available_title - suffix_width).max(24.0),
                &para,
            )
        };
        let title_text = format!("{}{}", base_title, suffix);

        let normal_title = build_window_title_attributed(
            &win.owner,
            &title_text,
            &tab_hint,
            false,
            &para,
            &query,
        );
        let selected_title = build_window_title_attributed(
            &win.owner,
            &title_text,
            &tab_hint,
            true,
            &para,
            &query,
        );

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

            b.set_titles(normal_title, selected_title);
            let accessible = if tab_hint.is_empty() {
                format!("{} — {}", win.owner, title_text)
            } else {
                format!("{} — {} {}", win.owner, title_text, tab_hint.trim())
            };
            let _: () = msg_send![&*b, setAccessibilityLabel: &*NSString::from_str(&accessible)];

            if is_current {
                let badge = make_label(
                    self.mtm,
                    NSRect::new(
                        NSPoint::new(btn_frame.size.width - 88.0, 10.0),
                        NSSize::new(78.0, 18.0),
                    ),
                    "● CURRENT",
                    10.5,
                    true,
                    1.0,
                );
                badge.setAlignment(NSTextAlignment::Right);
                badge.setTextColor(Some(&NSColor::whiteColor()));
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
        model: &SwitcherModel,
        row_idx: usize,
        btn_frame: NSRect,
        title: &str,
        active: bool,
    ) -> Retained<OverlayRowButton> {
        let query = model.filter.to_lowercase();
        let para = NSMutableParagraphStyle::new();
        para.setAlignment(NSTextAlignment::Left);
        para.setFirstLineHeadIndent(34.0);
        para.setHeadIndent(34.0);
        let font = if active {
            NSFont::boldSystemFontOfSize(13.0)
        } else {
            NSFont::systemFontOfSize(13.0)
        };
        let prefix = if active { "↳  ● " } else { "↳  " };
        let prefix_width = measure_text_width(prefix, &font, &para);
        let available = (btn_frame.size.width - 34.0 - prefix_width - 10.0).max(24.0);
        let trimmed = truncate_to_width(title, &font, available, &para);
        let label = format!("{}{}", prefix, trimmed);

        let normal_title = build_tab_title_attributed(&label, &font, active, false, &para, &query);
        let selected_title = build_tab_title_attributed(&label, &font, active, true, &para, &query);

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
                    NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.35)
                };
                let cg: *mut AnyObject = msg_send![&*guide_color, CGColor];
                let _: () = msg_send![guide_layer, setBackgroundColor: cg];
                let _: () = msg_send![guide_layer, setCornerRadius: 1.0f64];
            }
            b.addSubview(&guide);

            b.set_titles(normal_title, selected_title);
            let accessible = format!("{} tab: {}", if active { "Active" } else { "" }, trimmed);
            let _: () = msg_send![&*b, setAccessibilityLabel: &*NSString::from_str(&accessible)];
            b.setTag(row_idx as isize);
            b.setTarget(Some(&*self.handler));
            b.setAction(Some(sel!(rowClicked:)));
            b
        }
    }

    pub(crate) fn show(&mut self, mtm: MainThreadMarker) {
        let app = NSApplication::sharedApplication(mtm);
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
        self.window.setAlphaValue(0.0);
        self.window.makeKeyAndOrderFront(None);
        self.visible = true;
        if NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() {
            self.window.setAlphaValue(1.0);
            return;
        }

        let window = self.window.clone();
        let animation = RcBlock::new(move |ctx: NonNull<NSAnimationContext>| {
            let context = unsafe { ctx.as_ref() };
            context.setDuration(0.12);
            let animator: *mut AnyObject = unsafe { msg_send![&*window, animator] };
            let _: () = unsafe { msg_send![animator, setAlphaValue: 1.0f64] };
        });
        NSAnimationContext::runAnimationGroup(&animation);
    }

    pub(crate) fn is_visible(&self) -> bool {
        self.visible
    }

    pub(crate) fn page_size(&self) -> usize {
        ((self.list_height / ROW_HEIGHT) as usize).max(1)
    }

    pub(crate) fn hide(&mut self) {
        self.visible = false;
        if NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() {
            self.window.setAlphaValue(0.0);
            self.window.orderOut(None);
            return;
        }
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

    pub(crate) fn apply_selection(&self, model: &SwitcherModel) {
        self.update_search_box(model);
        let show_row_selection = !model.focused_search || !model.filter.is_empty();
        for (idx, btn) in self.buttons.iter().enumerate() {
            btn.set_selected_state(show_row_selection && idx == model.selected);
        }
        if show_row_selection {
            self.scroll_selected_into_view(model);
        } else {
            let effective_doc_height =
                ((model.display_rows.len().max(1) as f64) * ROW_HEIGHT).max(self.list_height);
            let top_rect = NSRect::new(
                NSPoint::new(0.0, effective_doc_height - 1.0),
                NSSize::new(1.0, 1.0),
            );
            unsafe {
                let _: () = msg_send![&*self.document, scrollRectToVisible: top_rect];
            }
        }
    }

    fn update_search_box(&self, model: &SwitcherModel) {
        unsafe {
            let search_active = model.focused_search || !model.filter.is_empty();
            self.clear_button.setHidden(model.filter.is_empty());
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

            let (text, alpha) = if model.filter.is_empty() {
                if model.focused_search {
                    ("Type to filter… ▏".to_string(), 0.70)
                } else {
                    ("Search windows… (type or ↑)".to_string(), 0.58)
                }
            } else {
                (format!("{}▏", model.filter), 1.0)
            };
            let value = NSString::from_str(if model.filter.is_empty() {
                ""
            } else {
                &model.filter
            });
            let value_obj: &AnyObject = &*(&*value as *const NSString as *const AnyObject);
            self.search_button.setAccessibilityValue(Some(value_obj));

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

    fn scroll_selected_into_view(&self, model: &SwitcherModel) {
        if self.buttons.is_empty() {
            return;
        }
        let effective_doc_height =
            ((model.display_rows.len().max(1) as f64) * ROW_HEIGHT).max(self.list_height);
        let y = effective_doc_height - ((model.selected as f64 + 1.0) * ROW_HEIGHT);
        let rect = NSRect::new(NSPoint::new(0.0, y), NSSize::new(1.0, ROW_HEIGHT));
        unsafe {
            let _: () = msg_send![&*self.document, scrollRectToVisible: rect];
        }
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



struct RowTextColors {
    owner: Retained<NSColor>,
    separator: Retained<NSColor>,
    title: Retained<NSColor>,
    hint: Retained<NSColor>,
    highlight: Retained<NSColor>,
}

fn row_text_colors(selected: bool) -> RowTextColors {
    if selected {
        RowTextColors {
            owner: NSColor::whiteColor(),
            separator: NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.98),
            title: NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.98),
            hint: NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.98),
            highlight: row_highlight_color(true),
        }
    } else {
        RowTextColors {
            owner: NSColor::whiteColor(),
            separator: NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.50),
            title: NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.66),
            hint: NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.52),
            highlight: row_highlight_color(false),
        }
    }
}

fn row_highlight_color(selected: bool) -> Retained<NSColor> {
    if selected {
        NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.98, 0.86, 1.0)
    } else {
        NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.86, 0.42, 1.0)
    }
}

fn build_window_title_attributed(
    owner: &str,
    title_text: &str,
    tab_hint: &str,
    selected: bool,
    para: &NSMutableParagraphStyle,
    query: &str,
) -> Retained<NSAttributedString> {
    let colors = row_text_colors(selected);
    let owner_font = NSFont::boldSystemFontOfSize(14.0);
    let owner_attr = attributed_highlighted(
        owner,
        &owner_font,
        &colors.owner,
        &colors.highlight,
        para,
        query,
    );
    let separator_font = NSFont::systemFontOfSize(13.0);
    let separator_attr = attributed_label("  —  ", &separator_font, &colors.separator, para);
    let title_font = NSFont::systemFontOfSize(13.5);
    let title_attr = attributed_highlighted(
        title_text,
        &title_font,
        &colors.title,
        &colors.highlight,
        para,
        query,
    );
    let combined = NSMutableAttributedString::new();
    combined.appendAttributedString(&owner_attr);
    combined.appendAttributedString(&separator_attr);
    combined.appendAttributedString(&title_attr);
    if !tab_hint.is_empty() {
        let hint_font = NSFont::systemFontOfSize(11.5);
        let hint_attr = attributed_label(tab_hint, &hint_font, &colors.hint, para);
        combined.appendAttributedString(&hint_attr);
    }
    Retained::into_super(combined)
}

fn build_tab_title_attributed(
    label: &str,
    font: &NSFont,
    active: bool,
    selected: bool,
    para: &NSMutableParagraphStyle,
    query: &str,
) -> Retained<NSAttributedString> {
    let color = if selected {
        if active {
            NSColor::whiteColor()
        } else {
            NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.98)
        }
    } else if active {
        NSColor::colorWithSRGBRed_green_blue_alpha(0.62, 0.78, 1.0, 1.0)
    } else {
        NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.72)
    };
    let highlight = row_highlight_color(selected);
    attributed_highlighted(label, font, &color, &highlight, para, query)
}

fn measure_text_width(
    text: &str,
    font: &NSFont,
    para: &NSMutableParagraphStyle,
) -> f64 {
    let attr = attributed_label(text, font, &NSColor::whiteColor(), para);
    attr.size().width
}

fn truncate_to_width(
    text: &str,
    font: &NSFont,
    max_width: f64,
    para: &NSMutableParagraphStyle,
) -> String {
    if text.is_empty() {
        return String::new();
    }
    if measure_text_width(text, font, para) <= max_width {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut low = 0usize;
    let mut high = chars.len();
    while low < high {
        let mid = (low + high).div_ceil(2);
        let candidate = format!(
            "{}…",
            chars[..mid].iter().collect::<String>()
        );
        if measure_text_width(&candidate, font, para) <= max_width {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    if low == 0 {
        return "…".to_string();
    }
    let mut result: String = chars[..low].iter().collect();
    result.push('…');
    result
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
