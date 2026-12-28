//! Overlay switcher UI — a floating, borderless window listing every window.
//!
//! Keyboard navigation is handled by the CGEventTap callback in app.rs,
//! which defers to main-runloop actions calling these helpers.

use crate::switcher_model::{DisplayRow, SwitcherModel};
use crate::tab_service::TabService;
use crate::ui::overlay_row::{build_tab_row, build_window_row, OverlayRowButton, RowContext};
use crate::ui::overlay_text::{attributed_label, make_label};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSAnimationContext, NSAppearance, NSAppearanceCustomization,
    NSAppearanceNameVibrantDark, NSApplication, NSButton, NSButtonType, NSColor, NSEvent, NSFont,
    NSImage, NSImageScaling, NSImageView, NSMutableParagraphStyle, NSScreen, NSScrollView,
    NSTextAlignment, NSTextField, NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial,
    NSVisualEffectState, NSVisualEffectView, NSWindow, NSWindowCollectionBehavior,
    NSWindowDelegate, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{
    NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};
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
            let ctx = RowContext {
                mtm: self.mtm,
                target: &self.handler,
                model,
                tabs,
                row_idx,
                btn_frame,
            };
            let button = match row {
                DisplayRow::Window(win_idx) => {
                    let win = model.windows[*win_idx].clone();
                    build_window_row(&ctx, &mut self.icon_cache, &win)
                }
                DisplayRow::Tab { title, active, .. } => {
                    build_tab_row(&ctx, title, *active)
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

    pub(crate) fn hide_immediately(&mut self) {
        self.visible = false;
        self.window.setAlphaValue(0.0);
        self.window.orderOut(None);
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


