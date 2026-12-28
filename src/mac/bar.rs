//! The icon in the menu bar and its menu.

use std::cell::{Cell, RefCell};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAppearanceCustomization, NSColor, NSControlStateValueOff, NSControlStateValueOn, NSFont, NSFontAttributeName,
    NSForegroundColorAttributeName, NSImage, NSMenu, NSMenuDelegate, NSMenuItem, NSStatusBar, NSStatusItem, NSView,
};
use objc2_core_foundation::CGPoint;
use objc2_foundation::{
    NSAttributedString, NSMutableAttributedString, NSObject, NSObjectProtocol, NSPoint, NSRange, NSSize, NSString,
};
use objc2_quartz_core::CATransaction;

use super::eye::{self, Place};
use super::{app, resolved, text};
use crate::menu::{Command, Item, items};
use crate::model::{Eye, Look, Motion, Tint};

const EYE: f64 = 18.0;
/// Wide enough for the waves to fade.
const LENGTH: f64 = 32.0;

define_class!(
    /// The icon's moving layers, over the button, which takes the clicks.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    struct Overlay;

    impl Overlay {
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _: NSPoint) -> *mut NSView {
            std::ptr::null_mut()
        }
    }
);

pub struct Ivars {
    item: Retained<NSStatusItem>,
    overlay: Retained<Overlay>,
    shown: Cell<Option<(Eye, Tint)>>,
    /// Counts the pictures shown, so that a motion's end leaves later ones be.
    picture: Cell<u32>,
    commands: RefCell<Vec<Command>>,
    /// The open menu's line for the state.
    says: RefCell<Option<Retained<NSMenuItem>>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    pub struct Bar;

    unsafe impl NSObjectProtocol for Bar {}

    unsafe impl NSMenuDelegate for Bar {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, menu: &NSMenu) {
            app().with_look(|look| self.fill(menu, look));
        }

        #[unsafe(method(menuDidClose:))]
        fn menu_did_close(&self, _: &NSMenu) {
            self.ivars().says.take();
        }
    }

    impl Bar {
        #[unsafe(method(pick:))]
        fn pick(&self, item: &NSMenuItem) {
            let command = self.ivars().commands.borrow().get(item.tag() as usize).cloned();
            if let Some(command) = command {
                app().command(command);
            }
        }
    }
);

impl Bar {
    pub fn new(mtm: MainThreadMarker) -> Retained<Bar> {
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(LENGTH);
        let overlay: Retained<Overlay> = unsafe { msg_send![Overlay::alloc(mtm), init] };
        overlay.setWantsLayer(true);
        let bar = Bar::alloc(mtm).set_ivars(Ivars {
            item,
            overlay,
            shown: Cell::new(None),
            picture: Cell::new(0),
            commands: RefCell::default(),
            says: RefCell::default(),
        });
        let bar: Retained<Bar> = unsafe { msg_send![super(bar), init] };
        let Ivars { item, overlay, .. } = bar.ivars();
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        menu.setDelegate(Some(ProtocolObject::from_ref(&*bar)));
        item.setMenu(Some(&menu));
        if let Some(button) = item.button(mtm) {
            button.addSubview(overlay);
        }
        bar
    }

    pub fn show(&self, look: &Look, motion: Option<Motion>) {
        let mtm = self.mtm();
        if let Some(says) = &*self.ivars().says.borrow() {
            says.setAttributedTitle(Some(&says_line(&look.says, look.tint == Tint::Red)));
        }
        // A menu that never had an item isn't sure to open.
        if let Some(menu) = self.ivars().item.menu(mtm).filter(|menu| menu.numberOfItems() == 0) {
            self.fill(&menu, look);
        }
        let Some(button) = self.ivars().item.button(mtm) else { return };
        let label = [&look.title, &look.says].map(|t| t.as_str()).join(", ");
        button.setToolTip(Some(&text(label.trim_end_matches(", "))));
        unsafe {
            let _: () = msg_send![&*button, setAccessibilityLabel: &*text(&label)];
        }

        if self.ivars().shown.replace(Some((look.eye, look.tint))) == Some((look.eye, look.tint)) && motion.is_none() {
            return;
        }
        let picture = self.ivars().picture.get() + 1;
        self.ivars().picture.set(picture);
        let still = still(look.eye, look.tint);
        let color = resolved(&color(look.tint).unwrap_or_else(NSColor::labelColor), &button.effectiveAppearance());

        let Some(root) = self.ivars().overlay.layer() else { return };
        self.ivars().overlay.setFrame(button.bounds());
        let scale = button.window().map_or(2.0, |w| w.backingScaleFactor());
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        let settle = RcBlock::new({
            let still = still.clone();
            move || app().desktop.bar(|bar| bar.settle(picture, &still))
        });
        unsafe { CATransaction::setCompletionBlock(Some(&settle)) };
        let moving = eye::layers(look.eye, motion, EYE, scale, &color, Place::MenuBar, mtm);
        unsafe { root.setSublayers(None) };
        if let Some(moving) = &moving {
            let size = button.bounds().size;
            moving.setPosition(CGPoint { x: size.width / 2.0, y: size.height / 2.0 });
            root.addSublayer(moving);
            button.setImage(Some(&NSImage::initWithSize(NSImage::alloc(), NSSize::new(EYE, EYE))));
        } else {
            button.setImage(Some(&still));
        }
        CATransaction::commit();
    }

    /// Puts the image, which follows the menu bar by itself, in the place of
    /// layers that have come to rest.
    fn settle(&self, picture: u32, still: &NSImage) {
        if picture == self.ivars().picture.get() {
            if let Some(button) = self.ivars().item.button(self.mtm()) {
                button.setImage(Some(still));
            }
            if let Some(root) = self.ivars().overlay.layer() {
                unsafe { root.setSublayers(None) };
            }
        }
    }

    fn fill(&self, menu: &NSMenu, look: &Look) {
        let says = fill(menu, items(look), &self.ivars().commands, self);
        self.ivars().says.replace(says);
    }

    /// The icon as it rests, for a picture of it.
    #[cfg(debug_assertions)]
    pub fn picture(look: &Look) -> Retained<NSImage> {
        eye::image(look.eye, EYE, Some(color(look.tint).unwrap_or_else(NSColor::labelColor)))
    }
}

/// Has the menu hold these; `target`'s `pick:` finds an item's command by its tag. Returns
/// the line for the state.
pub fn fill(
    menu: &NSMenu,
    items: Vec<Item>,
    commands: &RefCell<Vec<Command>>,
    target: &AnyObject,
) -> Option<Retained<NSMenuItem>> {
    menu.removeAllItems();
    commands.borrow_mut().clear();
    append(menu, items, commands, target)
}

fn append(
    menu: &NSMenu,
    items: Vec<Item>,
    commands: &RefCell<Vec<Command>>,
    target: &AnyObject,
) -> Option<Retained<NSMenuItem>> {
    let mtm = menu.mtm();
    let mut state = None;
    for item in items {
        let entry = match &item {
            Item::Separator => NSMenuItem::separatorItem(mtm),
            _ => NSMenuItem::new(mtm),
        };
        match item {
            Item::Separator => {}
            Item::Title(title) => {
                let bold = NSFont::boldSystemFontOfSize(NSFont::systemFontSize());
                entry.setAttributedTitle(Some(&styled(&title, &NSColor::labelColor(), &bold)));
                entry.setEnabled(false);
            }
            Item::Says { text, bad } => {
                entry.setAttributedTitle(Some(&says_line(&text, bad)));
                entry.setEnabled(false);
                state = Some(entry.clone());
            }
            Item::Line(line) => {
                entry.setAttributedTitle(Some(&says_line(&line, false)));
                entry.setEnabled(false);
            }
            Item::Pick { label, value, on, enabled, command } => {
                entry.setTitle(&text(&label));
                if !value.is_empty() {
                    entry.setAttributedTitle(Some(&with_value(&label, value, enabled)));
                }
                entry.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
                entry.setEnabled(enabled);
                let mut commands = commands.borrow_mut();
                entry.setTag(commands.len() as isize);
                commands.push(command);
                unsafe {
                    entry.setTarget(Some(target));
                    entry.setAction(Some(sel!(pick:)));
                }
            }
            Item::Sub { label, value, picks } => {
                let sub = NSMenu::new(mtm);
                sub.setAutoenablesItems(false);
                append(&sub, picks, commands, target);
                entry.setSubmenu(Some(&sub));
                entry.setAttributedTitle(Some(&with_value(label, value, true)));
            }
        }
        menu.addItem(&entry);
    }
    state
}

fn with_value(label: &str, value: &str, enabled: bool) -> Retained<NSAttributedString> {
    let font = NSFont::menuFontOfSize(0.0);
    let (ink, quiet) = match enabled {
        true => (NSColor::labelColor(), NSColor::secondaryLabelColor()),
        false => (NSColor::disabledControlTextColor(), NSColor::disabledControlTextColor()),
    };
    let title = NSMutableAttributedString::from_attributed_nsstring(&styled(label, &ink, &font));
    title.appendAttributedString(&styled(&format!("  {value}"), &quiet, &font));
    title.into_super()
}

fn color(tint: Tint) -> Option<Retained<NSColor>> {
    match tint {
        Tint::Plain => None,
        Tint::Red => Some(NSColor::systemRedColor()),
        Tint::Orange => Some(NSColor::systemOrangeColor()),
    }
}

fn still(eye: Eye, tint: Tint) -> Retained<NSImage> {
    eye::image(eye, EYE, color(tint))
}

fn says_line(says: &str, bad: bool) -> Retained<NSAttributedString> {
    let color = if bad { NSColor::systemRedColor() } else { NSColor::secondaryLabelColor() };
    styled(says, &color, &NSFont::menuFontOfSize(0.0))
}

pub fn styled(string: &str, color: &NSColor, font: &NSFont) -> Retained<NSAttributedString> {
    let string = NSMutableAttributedString::from_nsstring(&text(string));
    let all = NSRange::new(0, string.length());
    let set = |name: &NSString, value: &AnyObject| unsafe { string.addAttribute_value_range(name, value, all) };
    set(unsafe { NSForegroundColorAttributeName }, color);
    set(unsafe { NSFontAttributeName }, font);
    string.into_super()
}
