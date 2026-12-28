//! What a member picks for an entry node: the button in its row, and the rows
//! that it opens. A menu would close at each click; these stay.

use std::cell::Cell;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAttributedStringNSStringDrawing, NSBezierPath, NSBox, NSBoxType, NSButton, NSButtonType, NSCellImagePosition,
    NSColor, NSControlStateValueOff, NSControlStateValueOn, NSEvent, NSFocusRingType, NSFont, NSImage,
    NSImageSymbolConfiguration, NSImageSymbolScale, NSLineBreakMode, NSPopover, NSPopoverBehavior, NSTrackingArea,
    NSTrackingAreaOptions, NSView, NSViewController,
};
use objc2_foundation::{NSPoint, NSRect, NSRectEdge, NSSize, ns_string};

use super::bar::styled;
use super::controls::*;
use super::text;
use crate::model::EntryNode;
use crate::service::api::TransportChoice;

const UP: u16 = 126;
const DOWN: u16 = 125;

define_class!(
    /// Looks like a menu's item. The pointer and the keys move the one focus.
    #[unsafe(super(NSButton))]
    #[thread_kind = MainThreadOnly]
    // Its place in the order.
    #[ivars = Cell<Option<usize>>]
    pub struct Row;

    impl Row {
        /// Tab passes other buttons by, unless the system is set to stop at them.
        #[unsafe(method(canBecomeKeyView))]
        fn can_become_key_view(&self) -> bool {
            self.isEnabled()
        }

        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            NSView::setNeedsDisplay(self, true);
            true
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign_first_responder(&self) -> bool {
            NSView::setNeedsDisplay(self, true);
            true
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _: &NSEvent) {
            if let Some(window) = self.window().filter(|_| self.isEnabled()) {
                window.makeFirstResponder(Some(self));
            }
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            match (event.keyCode(), self.window()) {
                (UP, Some(window)) => window.selectPreviousKeyView(None),
                (DOWN, Some(window)) => window.selectNextKeyView(None),
                _ => unsafe { msg_send![super(self), keyDown: event] },
            }
        }

        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) {
            let NSSize { width, height } = self.bounds().size;
            let focused = self.window().and_then(|w| w.firstResponder()).is_some_and(|first| *first == *****self);
            let fill = |color: &NSColor, left: f64, inset: f64, radius: f64| {
                color.setFill();
                let size = NSSize::new(width - left - inset, height - 2.0 * inset);
                let rect = NSRect::new(NSPoint::new(left, inset), size);
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, radius, radius).fill();
            };
            let ink = if !self.isEnabled() {
                NSColor::disabledControlTextColor()
            } else if focused {
                fill(&NSColor::selectedContentBackgroundColor(), 0.0, 0.0, 6.0);
                NSColor::alternateSelectedControlTextColor()
            } else {
                NSColor::labelColor()
            };
            let write = |string: &str, x: f64, size: f64| {
                let string = styled(string, &ink, &NSFont::menuFontOfSize(size));
                string.drawAtPoint(NSPoint::new(x, (height - string.size().height) / 2.0));
            };
            if self.state() == NSControlStateValueOn {
                write("✓", 8.0, 0.0);
            }
            write(&self.title().to_string(), Row::NAME, 0.0);
            if let Some(place) = self.ivars().get() {
                fill(&NSColor::quaternaryLabelColor(), width - 26.0, 4.0, 5.0);
                write(&place.to_string(), width - 18.0, 11.0);
            }
        }
    }
);

impl Row {
    /// Where the names start, after the check marks.
    const NAME: f64 = 24.0;

    fn new(name: &str, target: &AnyObject, picked: Sel, mtm: MainThreadMarker) -> Retained<Row> {
        let row: Retained<Row> = unsafe { msg_send![super(Row::alloc(mtm).set_ivars(Cell::default())), init] };
        // A Switch would take clicks on its name only.
        row.setButtonType(NSButtonType::PushOnPushOff);
        row.setBordered(false);
        row.setTitle(&text(name));
        row.setFocusRingType(NSFocusRingType::None);
        unsafe {
            row.setTarget(Some(target));
            row.setAction(Some(picked));
        }
        let options = NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::ActiveInActiveApp
            | NSTrackingAreaOptions::InVisibleRect;
        let area = NSTrackingArea::alloc();
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(area, NSRect::ZERO, options, Some(&row), None)
        };
        row.addTrackingArea(&area);
        let least = styled(name, &NSColor::labelColor(), &NSFont::menuFontOfSize(0.0)).size().width + Row::NAME + 40.0;
        row.widthAnchor().constraintGreaterThanOrEqualToConstant(least.max(180.0)).setActive(true);
        sized(&row, None, Some(24.0));
        row
    }

    fn show(&self, ticked: bool, place: Option<usize>) {
        self.setState(if ticked { NSControlStateValueOn } else { NSControlStateValueOff });
        self.ivars().set(place);
        let name = self.title();
        named(self, &place.map_or(name.to_string(), |place| format!("{name}, place {place}")));
        NSView::setNeedsDisplay(self, true);
    }
}

pub struct Picker {
    /// The entry node's.
    pub name: String,
    pub button: Retained<NSButton>,
    popover: Retained<NSPopover>,
    /// Automatic, the transports and Off.
    rows: Vec<Retained<Row>>,
}

impl Picker {
    /// `target` is asked to open it with the button, and to pick with a row.
    pub fn new(entry_node: &EntryNode, name: &str, target: &AnyObject, open: Sel, picked: Sel) -> Picker {
        let mtm = MainThreadMarker::new().expect("views are made on the main thread");
        let transports = entry_node.transports.iter().map(|t| (t.transport.as_str(), !t.fallback_only));
        let names = [("Automatic", true)].into_iter().chain(transports).chain([("Off", true)]);
        let row = |(name, enabled)| {
            let row = Row::new(name, target, picked, mtm);
            row.setEnabled(enabled);
            row
        };
        let rows: Vec<_> = names.map(row).collect();

        let all = column(mtm);
        all.setEdgeInsets(insets(6.0, 6.0, 6.0, 6.0));
        let add = |view: &NSView, inset: f64| {
            all.addArrangedSubview(view);
            fill_width(&all, view, inset);
        };
        for (i, row) in rows.iter().enumerate() {
            if i == 1 || i == rows.len() - 1 {
                let line = NSBox::new(mtm);
                line.setBoxType(NSBoxType::Separator);
                sized(&line, None, Some(9.0));
                add(&line, 8.0);
            }
            add(row, 0.0);
        }
        let content = NSViewController::new(mtm);
        content.setView(&all);
        let popover = NSPopover::new(mtm);
        popover.setBehavior(NSPopoverBehavior::Transient);
        // While it fades out, opening it again doesn't get it the keys.
        popover.setAnimates(false);
        popover.setContentViewController(Some(&content));

        let button = button("", target, open, mtm);
        button.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        let small = NSImageSymbolConfiguration::configurationWithScale(NSImageSymbolScale::Small);
        let chevron = NSImage::imageWithSystemSymbolName_accessibilityDescription(ns_string!("chevron.down"), None);
        button.setImage(chevron.and_then(|image| image.imageWithSymbolConfiguration(&small)).as_deref());
        button.setImagePosition(NSCellImagePosition::ImageTrailing);
        button.widthAnchor().constraintLessThanOrEqualToConstant(190.0).setActive(true);
        Picker { name: name.into(), button, popover, rows }
    }

    pub fn open(&self) {
        self.popover.showRelativeToRect_ofView_preferredEdge(self.button.bounds(), &self.button, NSRectEdge::MinY);
        // The keys are the window's under it otherwise.
        if let Some(window) = self.rows[0].window() {
            window.makeKeyWindow();
            window.makeFirstResponder(Some(&self.rows[0]));
        }
    }

    pub fn show(&self, entry_node: &EntryNode) {
        let says = entry_node.choice_says();
        self.button.setTitle(&text(&format!("{says}  ")));
        named(&self.button, &format!("Transports to {}: {says}", self.name));
        let TransportChoice { off, order } = &entry_node.choice;
        for (i, row) in self.rows.iter().enumerate() {
            let transport = i.checked_sub(1).and_then(|i| entry_node.transports.get(i));
            let place = transport.and_then(|t| order.iter().position(|name| *name == t.transport));
            let ticked = match transport {
                Some(_) => place.is_some(),
                None if i == 0 => !off && order.is_empty(),
                None => *off,
            };
            row.show(ticked, place.map(|place| place + 1));
        }
    }

    /// The choice that a click on this row makes, None if the row isn't here.
    pub fn picked(&self, row: &Row, entry_node: &EntryNode) -> Option<TransportChoice> {
        let i = self.rows.iter().position(|r| std::ptr::eq(&**r, row))?;
        Some(match i.checked_sub(1).and_then(|i| entry_node.transports.get(i)) {
            Some(t) => entry_node.ticked(&t.transport),
            None => TransportChoice { off: i != 0, ..Default::default() },
        })
    }

    #[cfg(debug_assertions)]
    pub fn on_screen(&self) -> Option<Retained<objc2_app_kit::NSWindow>> {
        self.rows[0].window().filter(|_| self.popover.isShown())
    }
}

impl Drop for Picker {
    fn drop(&mut self) {
        self.popover.close();
    }
}
