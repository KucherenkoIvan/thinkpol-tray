//! The system's controls and how they are laid out, in the few ways the
//! window needs them.

use std::time::{SystemTime, UNIX_EPOCH};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBackingStoreType, NSBox, NSBoxType, NSButton, NSColor, NSControlStateValueOff, NSControlStateValueOn, NSFont,
    NSLayoutAttribute, NSLayoutConstraintOrientation, NSLineBreakMode, NSMenuItem, NSMenuItemBadge, NSPopUpButton,
    NSScrollView, NSStackView, NSSwitch, NSTextField, NSTitlePosition, NSTitlebarSeparatorStyle,
    NSUserInterfaceLayoutOrientation, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSArray, NSDate, NSDateFormatter, NSEdgeInsets, NSPoint, NSRect, NSSize, NSString, ns_string};

use super::text;

define_class!(
    /// Shows its first rows, not its last, when it is higher than the window.
    #[unsafe(super(NSStackView))]
    #[thread_kind = MainThreadOnly]
    pub struct Column;

    impl Column {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

pub fn column(mtm: MainThreadMarker) -> Retained<Column> {
    let column: Retained<Column> = unsafe { msg_send![Column::alloc(mtm), init] };
    column.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
    column.setAlignment(NSLayoutAttribute::Leading);
    column.setSpacing(0.0);
    column.setTranslatesAutoresizingMaskIntoConstraints(false);
    column
}

pub fn empty(column: &Column) {
    keep_first(column, 0);
}

pub fn keep_first(column: &Column, views: usize) {
    column.arrangedSubviews().iter().skip(views).for_each(|view| view.removeFromSuperview());
}

pub fn stack(
    orientation: NSUserInterfaceLayoutOrientation,
    views: &[&NSView],
    spacing: f64,
    mtm: MainThreadMarker,
) -> Retained<NSStackView> {
    let stack = NSStackView::stackViewWithViews(&NSArray::from_slice(views), mtm);
    stack.setOrientation(orientation);
    stack.setSpacing(spacing);
    stack
}

/// A name over a smaller line, at the start of a row.
pub fn two_lines(name: &NSTextField, line: &NSTextField, mtm: MainThreadMarker) -> Retained<NSStackView> {
    let lines = stack(NSUserInterfaceLayoutOrientation::Vertical, &[name, line], 1.0, mtm);
    lines.setAlignment(NSLayoutAttribute::Leading);
    lines.setHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
    lines
}

pub fn insets(top: f64, left: f64, bottom: f64, right: f64) -> NSEdgeInsets {
    NSEdgeInsets { top, left, bottom, right }
}

/// As wide as the column inside its margins, less `inset` on both sides.
pub fn fill_width(column: &NSStackView, view: &NSView, inset: f64) {
    let edges = column.edgeInsets();
    let leading = view.leadingAnchor().constraintEqualToAnchor_constant(&column.leadingAnchor(), edges.left + inset);
    let trailing =
        view.trailingAnchor().constraintEqualToAnchor_constant(&column.trailingAnchor(), -edges.right - inset);
    leading.setActive(true);
    trailing.setActive(true);
}

pub fn sized(view: &NSView, width: Option<f64>, height: Option<f64>) {
    if let Some(width) = width {
        view.widthAnchor().constraintEqualToConstant(width).setActive(true);
    }
    if let Some(height) = height {
        view.heightAnchor().constraintEqualToConstant(height).setActive(true);
    }
}

/// Takes the width the others leave.
pub fn stretches(view: &NSView) {
    view.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
    view.setContentCompressionResistancePriority_forOrientation(250.0, NSLayoutConstraintOrientation::Horizontal);
}

pub fn spacer(mtm: MainThreadMarker) -> Retained<NSView> {
    let spacer = NSView::new(mtm);
    stretches(&spacer);
    spacer
}

pub fn row(name: &NSView, controls: &[&NSView], mtm: MainThreadMarker) -> Retained<NSStackView> {
    stretches(name);
    let row = stack(NSUserInterfaceLayoutOrientation::Horizontal, &[&[name], controls].concat(), 10.0, mtm);
    row.setEdgeInsets(insets(5.0, 11.0, 5.0, 11.0));
    row.heightAnchor().constraintGreaterThanOrEqualToConstant(36.0).setActive(true);
    name.topAnchor().constraintGreaterThanOrEqualToAnchor_constant(&row.topAnchor(), 5.0).setActive(true);
    row
}

fn filled(color: &NSColor, mtm: MainThreadMarker) -> Retained<NSBox> {
    let filled = NSBox::new(mtm);
    filled.setBoxType(NSBoxType::Custom);
    filled.setTitlePosition(NSTitlePosition::NoTitle);
    filled.setFillColor(color);
    filled.setBorderWidth(0.0);
    filled
}

/// A view on the ground of a group, corners rounded.
pub fn framed(view: &NSView, mtm: MainThreadMarker) -> Retained<NSView> {
    let ground = filled(&NSColor::quaternarySystemFillColor(), mtm);
    ground.setCornerRadius(8.0);
    let frame = NSView::new(mtm);
    for view in [&ground, view] {
        frame.addSubview(view);
        view.setTranslatesAutoresizingMaskIntoConstraints(false);
        view.topAnchor().constraintEqualToAnchor(&frame.topAnchor()).setActive(true);
        view.bottomAnchor().constraintEqualToAnchor(&frame.bottomAnchor()).setActive(true);
        view.leadingAnchor().constraintEqualToAnchor(&frame.leadingAnchor()).setActive(true);
        view.trailingAnchor().constraintEqualToAnchor(&frame.trailingAnchor()).setActive(true);
    }
    frame
}

/// Adds rows to a group, with lines between them.
pub fn add_rows(group: &Column, rows: &[Retained<NSStackView>], mtm: MainThreadMarker) {
    for row in rows {
        if !group.arrangedSubviews().is_empty() {
            let line = filled(&NSColor::separatorColor(), mtm);
            sized(&line, None, Some(0.5));
            group.addArrangedSubview(&line);
            fill_width(group, &line, 0.0);
        }
        group.addArrangedSubview(row);
        fill_width(group, row, 0.0);
    }
}

/// The column in a view that scrolls it when there is no room for all of it.
pub fn scrolling(column: &Column, width: f64, mtm: MainThreadMarker) -> Retained<NSScrollView> {
    let scroll = NSScrollView::new(mtm);
    scroll.setDrawsBackground(false);
    scroll.setHasVerticalScroller(true);
    scroll.setAutohidesScrollers(true);
    scroll.setDocumentView(Some(column));
    let clip = scroll.contentView();
    column.topAnchor().constraintEqualToAnchor(&clip.topAnchor()).setActive(true);
    column.leadingAnchor().constraintEqualToAnchor(&clip.leadingAnchor()).setActive(true);
    sized(column, Some(width), None);
    scroll
}

pub fn window(width: f64, style: NSWindowStyleMask, mtm: MainThreadMarker) -> Retained<NSWindow> {
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::ZERO, NSSize::new(width, 100.0)),
            style,
            NSBackingStoreType::Buffered,
            true,
        )
    };
    // SAFETY: it is only released with its last reference.
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::None);
    window.setTitlebarAppearsTransparent(true);
    window
}

pub fn label(string: &str, mtm: MainThreadMarker) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&text(string), mtm);
    label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    label
}

/// Lines of quiet text, as many as they need.
pub fn wrapping(mtm: MainThreadMarker) -> Retained<NSTextField> {
    let label = NSTextField::wrappingLabelWithString(ns_string!(""), mtm);
    label.setSelectable(false);
    label.setFont(Some(&NSFont::systemFontOfSize(12.0)));
    label.setTextColor(Some(&NSColor::secondaryLabelColor()));
    label
}

pub fn show_lines(label: &NSTextField, lines: &[&str]) {
    let lines: Vec<String> = lines.iter().map(|line| text(line).to_string()).collect();
    label.setStringValue(&NSString::from_str(&lines.join("\n")));
    label.setHidden(lines.is_empty());
}

pub fn field(value: &str, hint: &str, name: &str, width: f64, mtm: MainThreadMarker) -> Retained<NSTextField> {
    let field = NSTextField::textFieldWithString(&text(value), mtm);
    field.setPlaceholderString(Some(&text(hint)));
    named(&field, name);
    sized(&field, Some(width), None);
    field
}

pub fn typed(field: &NSTextField) -> String {
    field.stringValue().to_string().trim().to_owned()
}

pub fn button(title: &str, target: &AnyObject, action: Sel, mtm: MainThreadMarker) -> Retained<NSButton> {
    unsafe { NSButton::buttonWithTitle_target_action(&text(title), Some(target), Some(action), mtm) }
}

/// The name a control has for those who hear it.
pub fn named(control: &NSView, name: &str) {
    unsafe { msg_send![control, setAccessibilityLabel: &*text(name)] }
}

/// Titles may be the same, which addItemWithTitle: doesn't allow.
pub fn add_items<'a>(popup: &NSPopUpButton, items: impl Iterator<Item = (&'a str, bool)>) {
    let Some(menu) = popup.menu() else { return };
    for (title, enabled) in items {
        let item = NSMenuItem::new(popup.mtm());
        item.setTitle(&text(title));
        item.setEnabled(enabled);
        menu.addItem(&item);
    }
}

pub fn add_line(popup: &NSPopUpButton) {
    if let Some(menu) = popup.menu() {
        menu.addItem(&NSMenuItem::separatorItem(popup.mtm()));
    }
}

/// The item's check mark, and its place in an order at the end of its row.
pub fn tick(popup: &NSPopUpButton, index: usize, ticked: bool, place: Option<usize>) {
    let Some(item) = popup.itemAtIndex(index as isize) else { return };
    item.setState(if ticked { NSControlStateValueOn } else { NSControlStateValueOff });
    let badge = |place: usize| {
        NSMenuItemBadge::initWithString(NSMenuItemBadge::alloc(), &NSString::from_str(&place.to_string()))
    };
    item.setBadge(place.map(badge).as_deref());
}

pub fn select(popup: &NSPopUpButton, index: Option<usize>) {
    popup.selectItemAtIndex(index.map_or(-1, |index| index as isize));
}

pub fn set(switch: &NSSwitch, on: bool) {
    let state = if on { NSControlStateValueOn } else { NSControlStateValueOff };
    if switch.state() != state {
        switch.setState(state);
    }
}

pub fn is_on(switch: &NSSwitch) -> bool {
    switch.state() == NSControlStateValueOn
}

pub fn grey(label: &NSTextField, off: bool) {
    let color = if off { NSColor::disabledControlTextColor() } else { NSColor::labelColor() };
    label.setTextColor(Some(&color));
}

/// A day and a time, as the system writes them: `3 Jan, 00:40`.
pub fn date(at: SystemTime) -> Retained<NSString> {
    let since = at.duration_since(UNIX_EPOCH).unwrap_or_default();
    let format = NSDateFormatter::new();
    format.setLocalizedDateFormatFromTemplate(ns_string!("dMMMjmm"));
    format.stringFromDate(&NSDate::dateWithTimeIntervalSince1970(since.as_secs_f64()))
}

/// What the machine calls itself, "" if it doesn't.
pub fn host_name() -> String {
    // What replaces it is about looking names up, not this machine's own.
    #[expect(deprecated)]
    let name = objc2_foundation::NSHost::currentHost().localizedName();
    name.map(|name| name.to_string()).unwrap_or_default()
}
