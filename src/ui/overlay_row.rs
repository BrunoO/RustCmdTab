//! Switch overlay row controls and row builders.

use crate::switcher_model::SwitcherModel;
use crate::tab_service::TabService;
use crate::ui::overlay_text::{
    build_tab_title_attributed, build_window_title_attributed, make_label, measure_text_width,
    truncate_to_width,
};
use crate::windows::WindowInfo;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{
    define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly,
};
use objc2_app_kit::{
    NSButton, NSButtonType, NSColor, NSEvent, NSFont, NSImage, NSImageScaling, NSImageView,
    NSMutableParagraphStyle, NSRunningApplication, NSTextAlignment, NSTrackingArea,
    NSTrackingAreaOptions, NSView,
};
use objc2_foundation::{NSAttributedString, NSPoint, NSRect, NSSize, NSString};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

const ICON_SIZE: f64 = 24.0;

pub(crate) struct RowContext<'a> {
    pub(crate) mtm: MainThreadMarker,
    pub(crate) target: &'a AnyObject,
    pub(crate) model: &'a SwitcherModel,
    pub(crate) tabs: &'a TabService,
    pub(crate) row_idx: usize,
    pub(crate) btn_frame: NSRect,
}

pub(crate) struct RowButtonIvars {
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
    pub(crate) struct OverlayRowButton;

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

    pub(crate) fn set_selected_state(&self, selected: bool) {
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

pub(crate) fn build_window_row(
    ctx: &RowContext<'_>,
    icon_cache: &mut HashMap<i32, Option<Retained<NSImage>>>,
    win: &WindowInfo,
) -> Retained<OverlayRowButton> {
    let RowContext {
        mtm,
        target,
        model,
        tabs,
        row_idx,
        btn_frame,
    } = *ctx;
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
    let icon = icon_cache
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
        let b = OverlayRowButton::new(mtm, btn_frame);
        b.setBordered(false);
        b.setButtonType(NSButtonType::MomentaryPushIn);
        b.setAlignment(NSTextAlignment::Left);

        if let Some(ref img) = icon {
            let icon_frame = NSRect::new(
                NSPoint::new(8.0, (btn_frame.size.height - ICON_SIZE) / 2.0),
                NSSize::new(ICON_SIZE, ICON_SIZE),
            );
            let iv = NSImageView::initWithFrame(NSImageView::alloc(mtm), icon_frame);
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
                mtm,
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
        b.setTarget(Some(target));
        b.setAction(Some(sel!(rowClicked:)));
        b
    }
}

pub(crate) fn build_tab_row(
    ctx: &RowContext<'_>,
    title: &str,
    active: bool,
) -> Retained<OverlayRowButton> {
    let RowContext {
        mtm,
        target,
        model,
        row_idx,
        btn_frame,
        ..
    } = *ctx;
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
        let b = OverlayRowButton::new(mtm, btn_frame);
        b.set_tab_row(true);
        b.setBordered(false);
        b.setButtonType(NSButtonType::MomentaryPushIn);
        b.setAlignment(NSTextAlignment::Left);

        // Subtle vertical guide so tab rows read as nested under their
        // parent window.
        let guide: Retained<NSView> = msg_send![
            NSView::alloc(mtm),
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
        b.setTarget(Some(target));
        b.setAction(Some(sel!(rowClicked:)));
        b
    }
}

