//! Text styling, color palettes, attributed strings, and width truncation for
//! overlay rows and controls.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAttributedStringNSStringDrawing, NSColor, NSFont, NSFontAttributeName,
    NSForegroundColorAttributeName, NSMutableParagraphStyle, NSParagraphStyleAttributeName,
    NSTextField,
};
use objc2_foundation::{
    NSAttributedString, NSDictionary, NSMutableAttributedString, NSRect, NSString,
};

pub(crate) fn make_label(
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

pub(crate) fn attributed_label(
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

pub(crate) fn build_window_title_attributed(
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

pub(crate) fn build_tab_title_attributed(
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

pub(crate) fn measure_text_width(
    text: &str,
    font: &NSFont,
    para: &NSMutableParagraphStyle,
) -> f64 {
    let attr = attributed_label(text, font, &NSColor::whiteColor(), para);
    attr.size().width
}

pub(crate) fn truncate_to_width(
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
