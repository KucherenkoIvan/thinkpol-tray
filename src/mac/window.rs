//! The app's one window: the space's settings, the form to join one, or how
//! a joining goes.

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAppearanceCustomization, NSApplication, NSButton, NSClickGestureRecognizer, NSColor, NSControlSize,
    NSControlStateValueOn, NSFont, NSFontWeightRegular, NSFontWeightSemibold, NSLineBreakMode, NSMenu, NSMenuItem,
    NSPopUpButton, NSProgressIndicator, NSProgressIndicatorStyle, NSSegmentSwitchTracking, NSSegmentedControl,
    NSStackView, NSSwitch, NSTextAlignment, NSTextField, NSUserInterfaceLayoutOrientation, NSView, NSWindow,
    NSWindowButton, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_core_foundation::CGPoint;
use objc2_foundation::{
    NSArray, NSMutableAttributedString, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, ns_string,
};
use objc2_quartz_core::CATransaction;

use super::bar::{fill, styled};
use super::controls::*;
use super::eye::{self, Place};
use super::picker::{Picker, Row, chevron};
use super::{Mac, app, resolved, text};
use crate::app::Desktop;
use crate::menu::{ALLOW, Command, SPLIT_TUNNELS, spaces};
use crate::model::{
    Controls, Device, EntryNode, Eye, Link, Look, Motion, Offer, Page, THIS_MACHINE, Tint, machine_name,
};
use crate::service::Action;
use crate::service::api::{AddressAction, AddressRule, JoinRequest, Mode, TransportChoice};

const WIDTH: f64 = 424.0;
const MARGIN: f64 = 16.0;
const SHEET_WIDTH: f64 = 348.0;
const RULES: [(AddressAction, &str); 3] =
    [(AddressAction::Direct, "Direct"), (AddressAction::Tunnel, "Tunnel"), (AddressAction::Block, "Blocked")];

/// What a control is for, as its tag. A rule's place is added to the last.
const CONNECTED: isize = 1;
const KILL_SWITCH: isize = 2;
const ALLOW_LOCAL_NETWORK: isize = 3;
const CONNECT_AT_START: isize = 4;
const EXIT: isize = 5;
const SPLIT_TUNNEL: isize = 6;
const RULE: isize = 20_000;

define_class!(
    /// The big eye on its tile.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Cell<Option<Eye>>]
    struct Tile;

    impl Tile {
        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            if let Some(eye) = self.ivars().get() {
                self.draw(eye, None);
            }
        }
    }
);

impl Tile {
    const SIDE: f64 = 40.0;
    const EYE: f64 = 26.0;

    fn new(mtm: MainThreadMarker) -> Retained<Tile> {
        let tile = Tile::alloc(mtm).set_ivars(Cell::new(None));
        let tile: Retained<Tile> = unsafe { msg_send![super(tile), init] };
        tile.setWantsLayer(true);
        sized(&tile, Some(Tile::SIDE), Some(Tile::SIDE));
        tile
    }

    fn show(&self, eye: Eye, motion: Option<Motion>) {
        if self.ivars().replace(Some(eye)) != Some(eye) || motion.is_some() {
            self.draw(eye, motion);
        }
    }

    fn draw(&self, eye: Eye, motion: Option<Motion>) {
        let Some(layer) = self.layer() else { return };
        let (tile, ink) = match eye {
            Eye::Open => (NSColor::systemBlueColor(), NSColor::whiteColor()),
            Eye::Alarm => (NSColor::systemRedColor(), NSColor::whiteColor()),
            _ => (NSColor::labelColor(), NSColor::windowBackgroundColor()),
        };
        let appearance = self.effectiveAppearance();
        let scale = self.window().map_or(2.0, |w| w.backingScaleFactor());
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        layer.setCornerRadius(Tile::SIDE * 0.225);
        layer.setMasksToBounds(true);
        layer.setBackgroundColor(Some(&resolved(&tile, &appearance)));
        unsafe { layer.setSublayers(None) };
        let ink = resolved(&ink, &appearance);
        if let Some(eye) = eye::layers(eye, motion, Tile::EYE, scale, &ink, Place::Tile, self.mtm()) {
            eye.setPosition(CGPoint { x: Tile::SIDE / 2.0, y: Tile::SIDE / 2.0 });
            layer.addSublayer(&eye);
        }
        CATransaction::commit();
    }
}

/// What a page is built from; the rest is set on the views it has.
#[derive(PartialEq)]
enum Shape {
    Nothing,
    NotAllowed,
    Space { spaces: bool, exits: Vec<String>, other_exit: Option<String>, entry_nodes: Vec<EntryNode> },
    Join { spaces: bool, has_link: bool },
    Joining { spaces: bool },
}

impl Shape {
    fn of(look: &Look) -> Shape {
        let spaces = !look.spaces.is_empty();
        match &look.page {
            Page::Nothing => Shape::Nothing,
            Page::NotAllowed => Shape::NotAllowed,
            Page::Space(controls) => {
                let bare =
                    |r: &EntryNode| EntryNode { choice: TransportChoice::default(), link: Link::Off, ..r.clone() };
                Shape::Space {
                    spaces,
                    exits: controls.exits.clone(),
                    other_exit: other_exit(controls),
                    entry_nodes: controls.entry_nodes.iter().map(bare).collect(),
                }
            }
            Page::Join { has_link } => Shape::Join { spaces, has_link: *has_link },
            Page::Joining { .. } => Shape::Joining { spaces },
        }
    }
}

struct Head {
    tile: Retained<Tile>,
    title: Retained<NSTextField>,
    /// In the title's place where it opens the spaces.
    spaces: Option<Retained<NSButton>>,
    says: Retained<NSTextField>,
}

struct SpaceViews {
    /// Has its place in the head while nothing is asked too.
    refreshing: Retained<NSProgressIndicator>,
    on: Retained<NSSwitch>,
    mode: Retained<NSSegmentedControl>,
    exit: Retained<NSPopUpButton>,
    split_tunnel: Retained<NSPopUpButton>,
    addresses: Retained<NSButton>,
    /// Each entry node's line about its link, and its transports.
    entry_nodes: Vec<(Retained<NSTextField>, Picker)>,
    devices: DeviceRows,
    kill_switch: Retained<NSSwitch>,
    allow_local_network: Retained<NSSwitch>,
    connect_on_boot: Retained<NSSwitch>,
    leave: Retained<NSButton>,
    /// The names of what doesn't apply in the mode LAN.
    tunnel_only: Vec<Retained<NSTextField>>,
}

/// The rows under the servers'. They come and go in place: building the page
/// again would close an open menu and the sheet.
struct DeviceRows {
    title: Retained<NSTextField>,
    frame: Retained<NSView>,
    group: Retained<Column>,
    /// How many views the servers' rows and their lines are.
    server_views: usize,
    /// Each device's name, and the line about its link.
    shown: RefCell<Vec<(String, Retained<NSTextField>)>>,
}

impl DeviceRows {
    fn show(&self, devices: &[Device]) {
        let mut shown = self.shown.borrow_mut();
        if !shown.iter().map(|(name, _)| name).eq(devices.iter().map(|d| &d.name)) {
            let mtm = self.group.mtm();
            keep_first(&self.group, self.server_views);
            *shown = devices.iter().map(|d| (d.name.clone(), label("", mtm))).collect();
            let rows = shown.iter().map(|(name, link)| row(&two_lines(&label(name, mtm), link, mtm), &[], mtm));
            add_rows(&self.group, &rows.collect::<Vec<_>>(), mtm);
        }
        for ((_, line), device) in shown.iter().zip(devices) {
            show_link(line, &NSColor::systemGreenColor(), &device.link);
        }
        let none = self.server_views == 0 && devices.is_empty();
        self.title.setHidden(none);
        self.frame.setHidden(none);
    }
}

struct JoinViews {
    /// None when a link was opened.
    link: Option<Retained<NSTextField>>,
    name: Retained<NSTextField>,
    lan: Retained<NSSwitch>,
    tunnel: Retained<NSSwitch>,
    kill_switch: Retained<NSSwitch>,
    kill_switch_name: Retained<NSTextField>,
}

struct JoiningViews {
    join_code: Retained<NSTextField>,
    until: Retained<NSTextField>,
}

enum PageViews {
    Nothing,
    Space(SpaceViews),
    Join(JoinViews),
    Joining(JoiningViews),
}

struct Views {
    head: Option<Head>,
    /// The refusal and the problems.
    lines: Retained<NSTextField>,
    /// Without a space's page, the one that is on: its group and the switch.
    kill_switch_now: Option<(Retained<NSView>, Retained<NSSwitch>)>,
    page: PageViews,
}

struct Sheet {
    window: Retained<NSWindow>,
    list: Retained<Column>,
    lines: Retained<NSTextField>,
    field: Retained<NSTextField>,
    /// The address last added, back in the field if it is refused.
    added: Option<String>,
    rules: Vec<AddressRule>,
    failure: Option<String>,
}

pub struct Ivars {
    window: Retained<NSWindow>,
    column: Retained<Column>,
    shape: RefCell<Option<(Shape, Option<Offer>)>>,
    views: RefCell<Option<Views>>,
    controls: RefCell<Option<Controls>>,
    /// The open menu's.
    commands: RefCell<Vec<Command>>,
    sheet: RefCell<Option<Sheet>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    pub struct Window;

    unsafe impl NSObjectProtocol for Window {}

    unsafe impl NSWindowDelegate for Window {
        #[unsafe(method(windowWillClose:))]
        fn will_close(&self, _: &NSNotification) {
            // Later, since this window is still at it. Its views go with it.
            Mac::post(|app| {
                app.desktop.window.take();
                app.window_closed();
            });
        }
    }

    impl Window {
        #[unsafe(method(toggled:))]
        fn toggled(&self, switch: &NSSwitch) {
            let on = switch.state() == NSControlStateValueOn;
            app().act(match switch.tag() {
                CONNECTED if on => Action::Connect,
                CONNECTED => Action::Disconnect,
                KILL_SWITCH => Action::KillSwitch(on),
                ALLOW_LOCAL_NETWORK => Action::AllowLocalNetwork(on),
                CONNECT_AT_START => Action::ConnectOnBoot(on),
                _ => return,
            });
        }

        #[unsafe(method(modePicked:))]
        fn mode_picked(&self, mode: &NSSegmentedControl) {
            let lan = mode.selectedSegment() == 1;
            app().act(Action::Mode(if lan { Mode::Lan } else { Mode::Tunnel }));
        }

        #[unsafe(method(picked:))]
        fn picked(&self, popup: &NSPopUpButton) {
            let Some(index) = usize::try_from(popup.indexOfSelectedItem()).ok() else { return };
            if let Some(action) = self.picked_action(popup.tag(), index) {
                app().act(action);
            }
        }

        #[unsafe(method(openTransports:))]
        fn open_transports(&self, button: &NSButton) {
            if let Some(Views { page: PageViews::Space(views), .. }) = &*self.ivars().views.borrow() {
                views.entry_nodes.iter().filter(|(_, picker)| *picker.button == *button).for_each(|(_, p)| p.open());
            }
        }

        #[unsafe(method(transportPicked:))]
        fn transport_picked(&self, row: &Row) {
            let Some(action) = self.picked_transport(row) else { return };
            app().act(action);
            // The click has turned the row's mark over, even where it picks nothing new.
            app().with_look(|look| self.show(look, None));
        }

        #[unsafe(method(openSpaces:))]
        fn open_spaces(&self, button: &NSButton) {
            let menu = self.spaces_menu();
            let under = NSPoint::new(0.0, button.bounds().size.height + 4.0);
            menu.popUpMenuPositioningItem_atLocation_inView(None, under, Some(button));
        }

        #[unsafe(method(pick:))]
        fn pick(&self, item: &NSMenuItem) {
            let command = self.ivars().commands.borrow().get(item.tag() as usize).cloned();
            if let Some(command) = command {
                app().command(command);
            }
        }

        #[unsafe(method(openAddresses:))]
        fn open_addresses_clicked(&self, _: &AnyObject) {
            self.open_addresses();
        }

        #[unsafe(method(addAddress:))]
        fn add_address(&self, _: &AnyObject) {
            let mut rules = self.rules();
            {
                let mut sheet = self.ivars().sheet.borrow_mut();
                let Some(sheet) = sheet.as_mut() else { return };
                let prefix = typed(&sheet.field);
                if prefix.is_empty() {
                    return;
                }
                sheet.field.setStringValue(ns_string!(""));
                sheet.added = Some(prefix.clone());
                rules.push(AddressRule { prefix, action: AddressAction::Direct.into(), ..Default::default() });
            }
            app().act(Action::AddressRules(rules));
        }

        #[unsafe(method(removeAddress:))]
        fn remove_address(&self, button: &NSButton) {
            let mut rules = self.rules();
            let index = (button.tag() - RULE) as usize;
            if index < rules.len() {
                rules.remove(index);
                app().act(Action::AddressRules(rules));
            }
        }

        #[unsafe(method(closeAddresses:))]
        fn close_addresses(&self, _: &AnyObject) {
            self.end_sheet();
        }

        #[unsafe(method(internetToggled:))]
        fn internet_toggled(&self, _: &NSSwitch) {
            if let Some(Views { page: PageViews::Join(form), .. }) = &*self.ivars().views.borrow() {
                let on = is_on(&form.tunnel);
                set(&form.kill_switch, on);
                form.kill_switch.setEnabled(on);
                grey(&form.kill_switch_name, !on);
            }
        }

        #[unsafe(method(join:))]
        fn join(&self, _: &AnyObject) {
            if let Some(Views { page: PageViews::Join(form), .. }) = &*self.ivars().views.borrow() {
                app().join(JoinRequest {
                    link: form.link.as_ref().map(|field| typed(field)).unwrap_or_default(),
                    name: typed(&form.name),
                    lan: is_on(&form.lan),
                    tunnel: is_on(&form.tunnel),
                    kill_switch: is_on(&form.kill_switch),
                    ..Default::default()
                });
            }
        }

        #[unsafe(method(allow:))]
        fn allow(&self, _: &AnyObject) {
            app().command(Command::Allow);
        }

        #[unsafe(method(install:))]
        fn install(&self, _: &AnyObject) {
            if let Some(offer) = app().with_look(|look| look.offer) {
                app().command(Command::Install(offer));
            }
        }

        /// Cmd+R, wherever in the window the keys go.
        #[unsafe(method(refresh:))]
        fn refresh(&self, _: &AnyObject) {
            if NSApplication::sharedApplication(self.mtm()).modalWindow().is_none() {
                app().refresh();
            }
        }

        #[unsafe(method(leave:))]
        fn leave(&self, _: &AnyObject) {
            let id = self.ivars().controls.borrow().as_ref().map(|c| c.space_id.clone());
            if let Some(id) = id {
                app().command(Command::Leave(id));
            }
        }

        #[unsafe(method(stopJoining:))]
        fn stop_joining(&self, _: &AnyObject) {
            app().command(Command::StopJoin);
        }

        #[unsafe(method(closeWindow:))]
        fn close_clicked(&self, _: &AnyObject) {
            self.close();
        }
    }
);

impl Window {
    pub fn new(mtm: MainThreadMarker) -> Retained<Window> {
        let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable;
        let column = column(mtm);
        column.setEdgeInsets(insets(8.0, MARGIN, MARGIN, MARGIN));
        let window = Window::alloc(mtm).set_ivars(Ivars {
            window: window(WIDTH, style, mtm),
            column,
            shape: RefCell::default(),
            views: RefCell::default(),
            controls: RefCell::default(),
            commands: RefCell::default(),
            sheet: RefCell::default(),
        });
        let this: Retained<Window> = unsafe { msg_send![super(window), init] };
        let Ivars { window, column, .. } = this.ivars();
        window.setDelegate(Some(ProtocolObject::from_ref(&*this)));
        window.setContentView(Some(&scrolling(column, WIDTH, mtm)));
        if let Some(zoom) = window.standardWindowButton(NSWindowButton::ZoomButton) {
            zoom.setEnabled(false);
        }
        this
    }

    pub fn bring_forward(&self) {
        let window = &self.ivars().window;
        if !window.isVisible() {
            window.center();
        }
        NSApplication::sharedApplication(self.mtm()).activate();
        window.makeKeyAndOrderFront(None);
    }

    /// Now, and not when the main thread is next free.
    pub fn draw(&self) {
        self.ivars().window.displayIfNeeded();
        CATransaction::flush();
    }

    pub fn close(&self) {
        self.end_sheet();
        self.ivars().window.close();
    }

    fn end_sheet(&self) {
        if let Some(sheet) = self.ivars().sheet.take() {
            self.ivars().window.endSheet(&sheet.window);
        }
    }

    pub fn show(&self, look: &Look, motion: Option<Motion>) {
        let ivars = self.ivars();
        let look = &look.in_window();
        let controls = match &look.page {
            Page::Space(controls) => Some(controls.clone()),
            _ => None,
        };
        ivars.controls.replace(controls);
        let shape = (Shape::of(look), look.offer);
        if ivars.shape.borrow().as_ref() != Some(&shape) {
            ivars.shape.replace(Some(shape));
            self.build(look);
        }
        if let Some(views) = &*ivars.views.borrow() {
            self.update(views, look, motion);
        }
        self.update_sheet(look);
        self.fit();
    }

    fn picked_action(&self, tag: isize, index: usize) -> Option<Action> {
        let controls = self.ivars().controls.borrow();
        let controls = controls.as_ref()?;
        match tag {
            EXIT => Some(Action::Exit(controls.exits.get(index)?.clone())),
            SPLIT_TUNNEL => Some(Action::SplitTunnel(SPLIT_TUNNELS.get(index)?.0)),
            RULE.. => {
                let mut rules = controls.rules.clone();
                rules.get_mut((tag - RULE) as usize)?.action = RULES.get(index)?.0.into();
                Some(Action::AddressRules(rules))
            }
            _ => None,
        }
    }

    /// None for a row of a page that was replaced under the click.
    fn picked_transport(&self, row: &Row) -> Option<Action> {
        let (views, controls) = (self.ivars().views.borrow(), self.ivars().controls.borrow());
        let PageViews::Space(views) = &views.as_ref()?.page else { return None };
        views.entry_nodes.iter().zip(&controls.as_ref()?.entry_nodes).find_map(|((_, picker), entry_node)| {
            let choice = picker.picked(row, entry_node)?;
            Some(Action::Transports { node_id: entry_node.node_id.clone(), choice })
        })
    }

    fn rules(&self) -> Vec<AddressRule> {
        self.ivars().controls.borrow().as_ref().map(|c| c.rules.clone()).unwrap_or_default()
    }

    fn build(&self, look: &Look) {
        let mtm = self.mtm();
        let Ivars { window, column, .. } = self.ivars();
        self.end_sheet();
        // Closes an open picker while its button is still in the window.
        self.ivars().views.take();
        empty(column);
        let lines = wrapping(mtm);
        let title = match look.page {
            Page::Join { .. } => "Join a space",
            Page::Joining { .. } => &look.title,
            _ => "thinkpol",
        };
        window.setTitle(&text(title));

        let spaces = !look.spaces.is_empty();
        let kill_switch_now = matches!(look.page, Page::Join { .. } | Page::Joining { .. }).then(|| {
            if spaces {
                self.add_spaces();
            }
            let name = "Kill switch on this Mac";
            let switch = self.switch(KILL_SWITCH, name, NSControlSize::Small);
            (self.add_group(&[row(&label(name, mtm), &[&switch], mtm)]).0, switch)
        });
        let (head, page) = match &look.page {
            Page::Nothing => {
                let install = (look.offer == Some(Offer::Install)).then(|| {
                    let install = button(Offer::Install.label(), self, sel!(install:), mtm);
                    install.setKeyEquivalent(ns_string!("\r"));
                    install
                });
                let controls: Vec<&NSView> = install.iter().map(|install| &***install as &NSView).collect();
                (Some(self.head(&controls, false)), PageViews::Nothing)
            }
            Page::NotAllowed => {
                let allow = button(ALLOW, self, sel!(allow:), mtm);
                allow.setKeyEquivalent(ns_string!("\r"));
                (Some(self.head(&[&allow], false)), PageViews::Nothing)
            }
            Page::Space(controls) => {
                let on: Retained<NSSwitch> = self.switch(CONNECTED, "Connected", NSControlSize::Large);
                let refreshing = NSProgressIndicator::new(mtm);
                refreshing.setStyle(NSProgressIndicatorStyle::Spinning);
                refreshing.setControlSize(NSControlSize::Small);
                refreshing.setDisplayedWhenStopped(false);
                named(&refreshing, "Refreshing");
                let head = self.head(&[&refreshing, &on], spaces);
                (Some(head), PageViews::Space(self.space(refreshing, on, controls)))
            }
            Page::Join { has_link } => (None, PageViews::Join(self.join_form(!has_link))),
            Page::Joining { .. } => (None, PageViews::Joining(self.joining())),
        };
        // Under the head, over the rest.
        column.insertArrangedSubview_atIndex(&lines, head.is_some().into());
        fill_width(column, &lines, 4.0);
        column.setCustomSpacing_afterView(10.0, &lines);
        if look.offer == Some(Offer::Update) {
            let update = button(Offer::Update.label(), self, sel!(install:), mtm);
            let (frame, _) = self.add_group(&[row(&label("New version of the service", mtm), &[&update], mtm)]);
            column.insertArrangedSubview_atIndex(&frame, isize::from(head.is_some()) + 1);
            column.setCustomSpacing_afterView(14.0, &frame);
        }
        self.ivars().views.replace(Some(Views { head, lines, kill_switch_now, page }));
    }

    fn head(&self, controls: &[&NSView], spaces: bool) -> Head {
        let mtm = self.mtm();
        let spaces = spaces.then(|| {
            let button = self.spaces_button("");
            button.setBordered(false);
            button
        });
        let head = Head { tile: Tile::new(mtm), title: label("", mtm), spaces, says: label("", mtm) };
        head.title.setFont(Some(&NSFont::boldSystemFontOfSize(15.0)));
        head.says.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        let title: &NSView = head.spaces.as_ref().map_or(&head.title, |button| button);
        let texts = two_lines(title, &head.says, mtm);
        let mut views: Vec<&NSView> = vec![&head.tile, &texts];
        views.extend(controls);
        let row = stack(NSUserInterfaceLayoutOrientation::Horizontal, &views, 12.0, mtm);
        self.add(&row, 14.0);
        fill_width(&self.ivars().column, &row, 4.0);
        head
    }

    fn space(
        &self,
        refreshing: Retained<NSProgressIndicator>,
        on: Retained<NSSwitch>,
        controls: &Controls,
    ) -> SpaceViews {
        let mtm = self.mtm();
        let labels = NSArray::from_slice(&[ns_string!("Tunnel"), ns_string!("LAN")]);
        let mode = unsafe {
            NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                &labels,
                NSSegmentSwitchTracking::SelectOne,
                Some(self),
                Some(sel!(modePicked:)),
                mtm,
            )
        };
        named(&mode, "Mode");
        let exit = self.popup(EXIT, "Exit", controls.exits.iter().map(|e| (e.as_str(), true)));
        add_items(&exit, other_exit(controls).iter().map(|other| (other.as_str(), false)));
        let split_tunnels = SPLIT_TUNNELS.iter().map(|(_, label)| (*label, true));
        let split_tunnel = self.popup(SPLIT_TUNNEL, "Through the tunnel", split_tunnels);
        let addresses = button("", self, sel!(openAddresses:), mtm);
        addresses.setBordered(false);
        named(&addresses, "Addresses");

        let mut tunnel_only = vec![];
        let mut tunnel_row = |name: &str, control: &NSView| {
            let name = label(name, mtm);
            tunnel_only.push(name.clone());
            row(&name, &[control], mtm)
        };
        let not_yet = |name: &str| {
            let (name, value) = (label(name, mtm), label("Not yet", mtm));
            grey(&name, true);
            grey(&value, true);
            row(&name, &[&value], mtm)
        };
        self.add_group(&[row(&label("Mode", mtm), &[&mode], mtm), tunnel_row("Exit", &exit)]);

        self.add_title("Split tunnel");
        let address_row = tunnel_row("Addresses", &addresses);
        self.click_anywhere(&address_row, sel!(openAddresses:));
        self.add_group(&[
            tunnel_row("Through the tunnel", &split_tunnel),
            not_yet("Apps"),
            not_yet("Sites"),
            address_row,
        ]);

        let mut entry_nodes = vec![];
        let mut rows = vec![];
        for entry_node in &controls.entry_nodes {
            let name = if entry_node.name.is_empty() { &entry_node.node_id } else { &entry_node.name };
            let picker = Picker::new(entry_node, name, self, sel!(openTransports:), sel!(transportPicked:));
            let link = label("", mtm);
            rows.push(row(&two_lines(&label(name, mtm), &link, mtm), &[&picker.button], mtm));
            entry_nodes.push((link, picker));
        }
        let title = self.add_title("Connections");
        let (frame, group) = self.add_group(&rows);
        let server_views = group.arrangedSubviews().len();
        let devices = DeviceRows { title, frame, group, server_views, shown: RefCell::default() };

        let small = |tag, name: &str| self.switch(tag, name, NSControlSize::Small);
        let kill_switch = small(KILL_SWITCH, "Kill switch");
        let allow_local_network = small(ALLOW_LOCAL_NETWORK, "Allow local network");
        let connect_on_boot = small(CONNECT_AT_START, "Connect at start");
        self.add_title(THIS_MACHINE);
        self.add_group(&[
            row(&label("Kill switch", mtm), &[&kill_switch], mtm),
            row(&label("Allow local network", mtm), &[&allow_local_network], mtm),
            row(&label("Connect at start", mtm), &[&connect_on_boot], mtm),
        ]);

        let leave = button("", self, sel!(leave:), mtm);
        leave.setBordered(false);
        leave.setAlignment(NSTextAlignment::Left);
        leave.setContentTintColor(Some(&NSColor::labelColor()));
        leave.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        let leave_row = row(&leave, &[], mtm);
        self.click_anywhere(&leave_row, sel!(leave:));
        self.add_group(&[leave_row]);
        SpaceViews {
            refreshing,
            on,
            mode,
            exit,
            split_tunnel,
            addresses,
            entry_nodes,
            devices,
            kill_switch,
            allow_local_network,
            connect_on_boot,
            leave,
            tunnel_only,
        }
    }

    /// Opens them.
    fn spaces_button(&self, title: &str) -> Retained<NSButton> {
        let button = button(title, self, sel!(openSpaces:), self.mtm());
        button.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        chevron(&button);
        button
    }

    /// The way back into a space from none.
    fn add_spaces(&self) {
        let button = self.spaces_button("None");
        named(&button, "Space: none");
        self.add_group(&[row(&label("Space", self.mtm()), &[&button], self.mtm())]);
    }

    fn spaces_menu(&self) -> Retained<NSMenu> {
        let menu = NSMenu::new(self.mtm());
        menu.setAutoenablesItems(false);
        fill(&menu, app().with_look(spaces), &self.ivars().commands, self);
        menu
    }

    fn join_form(&self, asks_link: bool) -> JoinViews {
        let mtm = self.mtm();
        let switch = |name: &str| {
            let switch = self.switch(0, name, NSControlSize::Small);
            set(&switch, true);
            switch
        };
        let form = JoinViews {
            link: asks_link.then(|| field("", "thinkpol://join/…", "Join link", 220.0, mtm)),
            name: field(&machine_name(&host_name()), "", "Name", 172.0, mtm),
            lan: switch("Reach other nodes"),
            tunnel: switch("Internet through the space"),
            kill_switch: switch("Kill switch"),
            kill_switch_name: label("Kill switch", mtm),
        };
        unsafe { form.tunnel.setAction(Some(sel!(internetToggled:))) };
        let mut rows = vec![];
        rows.extend(form.link.as_ref().map(|link| row(&label("Join link", mtm), &[link], mtm)));
        rows.push(row(&label("Name", mtm), &[&form.name], mtm));
        rows.push(row(&label("Reach other nodes", mtm), &[&form.lan], mtm));
        rows.push(row(&label("Internet through the space", mtm), &[&form.tunnel], mtm));
        rows.push(row(&form.kill_switch_name, &[&form.kill_switch], mtm));
        self.add_group(&rows);

        let cancel = button("Cancel", self, sel!(closeWindow:), mtm);
        cancel.setKeyEquivalent(ns_string!("\u{1b}"));
        let join = button("Join", self, sel!(join:), mtm);
        join.setKeyEquivalent(ns_string!("\r"));
        self.add_foot(&[&spacer(mtm), &cancel, &join]);
        self.ivars().window.makeFirstResponder(Some(form.link.as_ref().unwrap_or(&form.name)));
        form
    }

    fn joining(&self) -> JoiningViews {
        let mtm = self.mtm();
        let views = JoiningViews { join_code: label("", mtm), until: label("", mtm) };
        let semibold = unsafe { NSFontWeightSemibold };
        views.join_code.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(34.0, semibold)));
        views.join_code.setAlignment(NSTextAlignment::Center);
        let digits = row(&views.join_code, &[], mtm);
        sized(&digits, None, Some(66.0));
        views.until.setTextColor(Some(&NSColor::secondaryLabelColor()));
        let whom = label("whoever sent the join link", mtm);
        whom.setTextColor(Some(&NSColor::secondaryLabelColor()));
        self.add_group(&[
            digits,
            row(&label("Compare with", mtm), &[&whom], mtm),
            row(&label("Until", mtm), &[&views.until], mtm),
        ]);
        let close = button("Close", self, sel!(closeWindow:), mtm);
        close.setKeyEquivalent(ns_string!("\r"));
        let stop = button("Stop joining", self, sel!(stopJoining:), mtm);
        self.add_foot(&[&stop, &spacer(mtm), &close]);
        views
    }

    fn update(&self, views: &Views, look: &Look, motion: Option<Motion>) {
        let mut lines: Vec<&str> = look.failure.iter().chain(&look.lines).map(|line| line.as_str()).collect();
        if let Some(head) = &views.head {
            head.tile.show(look.eye, motion);
            head.title.setStringValue(&text(&look.title));
            if let Some(button) = &head.spaces {
                button.setAttributedTitle(&styled(
                    &look.title,
                    &NSColor::labelColor(),
                    &NSFont::boldSystemFontOfSize(15.0),
                ));
                named(button, &format!("Space: {}", look.title));
            }
            head.says.setStringValue(&text(&look.says));
            let bad = look.tint == Tint::Red;
            let color = if bad { NSColor::systemRedColor() } else { NSColor::secondaryLabelColor() };
            head.says.setTextColor(Some(&color));
        } else if matches!(look.page, Page::Join { .. }) && !look.says.is_empty() {
            lines.insert(0, &look.says);
        }
        show_lines(&views.lines, &lines);
        if let Some((group, switch)) = &views.kill_switch_now {
            group.setHidden(look.kill_switch.is_none());
            set(switch, look.kill_switch == Some(true));
        }

        match (&views.page, &look.page) {
            (PageViews::Space(views), Page::Space(controls)) => update_space(views, controls),
            (PageViews::Joining(views), Page::Joining { join_code, until, .. }) => {
                self.ivars().window.setTitle(&text(&look.title));
                views.join_code.setStringValue(&text(if join_code.is_empty() { "– – –" } else { join_code }));
                views.until.setStringValue(&until.map(date).unwrap_or_default());
            }
            _ => {}
        }
    }

    pub fn open_addresses(&self) {
        let mtm = self.mtm();
        let lan = self.ivars().controls.borrow().as_ref().is_none_or(|c| c.lan);
        if lan || self.ivars().sheet.borrow().is_some() {
            return;
        }
        let window = window(SHEET_WIDTH, NSWindowStyleMask::Titled, mtm);
        let title = label("Addresses", mtm);
        title.setFont(Some(&NSFont::boldSystemFontOfSize(NSFont::systemFontSize())));
        let list = column(mtm);
        let inner = SHEET_WIDTH - 2.0 * MARGIN;
        let scroll = scrolling(&list, inner, mtm);
        sized(&scroll, Some(inner), Some(118.0));
        let back = framed(&scroll, mtm);
        let field = field("", "198.51.100.0/24", "New address", 160.0, mtm);
        unsafe {
            field.setTarget(Some(self));
            field.setAction(Some(sel!(addAddress:)));
        }
        // Return adds; leaving the field doesn't.
        if let Some(cell) = field.cell() {
            cell.setSendsActionOnEndEditing(false);
        }
        let add = button("Add", self, sel!(addAddress:), mtm);
        let done = button("Done", self, sel!(closeAddresses:), mtm);
        // Return adds, so it can't be this one's too, which would make it blue.
        done.setBezelColor(Some(&NSColor::controlAccentColor()));
        done.setKeyEquivalent(ns_string!("\u{1b}"));
        let foot = stack(NSUserInterfaceLayoutOrientation::Horizontal, &[&field, &add, &spacer(mtm), &done], 8.0, mtm);
        let lines = wrapping(mtm);
        let all = column(mtm);
        all.setEdgeInsets(insets(MARGIN, MARGIN, MARGIN, MARGIN));
        all.setSpacing(10.0);
        let views: [&NSView; 4] = [&title, &back, &lines, &foot];
        for view in views {
            all.addArrangedSubview(view);
            fill_width(&all, view, 0.0);
        }
        sized(&all, Some(SHEET_WIDTH), None);
        window.setContentView(Some(&all));
        self.ivars().sheet.replace(Some(Sheet {
            window: window.clone(),
            list,
            lines,
            field,
            added: None,
            rules: vec![],
            failure: None,
        }));
        app().with_look(|look| self.update_sheet(look));
        self.ivars().window.beginSheet_completionHandler(&window, None);
    }

    fn update_sheet(&self, look: &Look) {
        let mtm = self.mtm();
        let rules = self.rules();
        let mut sheet = self.ivars().sheet.borrow_mut();
        let Some(sheet) = sheet.as_mut() else { return };
        show_lines(&sheet.lines, &look.failure.iter().map(|line| line.as_str()).collect::<Vec<_>>());
        if sheet.rules == rules && sheet.failure == look.failure {
            return;
        }
        if look.failure.is_some()
            && let Some(added) = sheet.added.take()
        {
            sheet.field.setStringValue(&text(&added));
        }
        sheet.failure = look.failure.clone();
        empty(&sheet.list);
        for (i, rule) in rules.iter().enumerate() {
            let tag = RULE + i as isize;
            let popup = self.popup(tag, &rule.prefix, RULES.iter().map(|(_, label)| (*label, true)));
            let picked = RULES.iter().position(|(action, _)| *action == rule.action());
            popup.selectItemAtIndex(picked.map_or(-1, |i| i as isize));
            let remove = button("−", self, sel!(removeAddress:), mtm);
            remove.setBordered(false);
            remove.setTag(tag);
            named(&remove, &format!("Remove {}", rule.prefix));
            let row = row(&label(&rule.prefix, mtm), &[&popup, &remove], mtm);
            sheet.list.addArrangedSubview(&row);
            fill_width(&sheet.list, &row, 0.0);
        }
        sheet.rules = rules;
    }

    /// As high as what it holds, or as the screen allows, its top left in place.
    fn fit(&self) {
        let Ivars { window, column, .. } = self.ivars();
        column.layoutSubtreeIfNeeded();
        let mut content = NSRect::new(NSPoint::ZERO, NSSize::new(WIDTH, column.fittingSize().height));
        let was = window.frame();
        let mut frame = window.frameRectForContentRect(content);
        if let Some(screen) = window.screen() {
            let over = frame.size.height - screen.visibleFrame().size.height;
            content.size.height -= over.max(0.0);
            frame = window.frameRectForContentRect(content);
        }
        if was.size != frame.size {
            frame.origin = NSPoint::new(was.origin.x, was.origin.y + was.size.height - frame.size.height);
            window.setFrame_display(frame, true);
        }
    }

    fn add(&self, view: &NSView, space_after: f64) {
        let column = &self.ivars().column;
        column.addArrangedSubview(view);
        column.setCustomSpacing_afterView(space_after, view);
    }

    /// The group in its frame, and the group.
    fn add_group(&self, rows: &[Retained<NSStackView>]) -> (Retained<NSView>, Retained<Column>) {
        let group = column(self.mtm());
        add_rows(&group, rows, self.mtm());
        let frame = framed(&group, self.mtm());
        self.add(&frame, 14.0);
        fill_width(&self.ivars().column, &frame, 0.0);
        (frame, group)
    }

    fn add_title(&self, title: &str) -> Retained<NSTextField> {
        let title = label(title, self.mtm());
        title.setFont(Some(&NSFont::systemFontOfSize_weight(12.0, unsafe { NSFontWeightSemibold })));
        title.setTextColor(Some(&NSColor::secondaryLabelColor()));
        self.add(&title, 6.0);
        fill_width(&self.ivars().column, &title, 4.0);
        title
    }

    fn add_foot(&self, views: &[&NSView]) {
        let foot = stack(NSUserInterfaceLayoutOrientation::Horizontal, views, 8.0, self.mtm());
        self.add(&foot, 0.0);
        fill_width(&self.ivars().column, &foot, 0.0);
    }

    /// The row does what the button in it does.
    fn click_anywhere(&self, row: &NSView, action: Sel) {
        let click = NSClickGestureRecognizer::alloc(self.mtm());
        let click = unsafe { NSClickGestureRecognizer::initWithTarget_action(click, Some(self), Some(action)) };
        row.addGestureRecognizer(&click);
    }

    fn switch(&self, tag: isize, name: &str, size: NSControlSize) -> Retained<NSSwitch> {
        let switch = NSSwitch::new(self.mtm());
        switch.setControlSize(size);
        switch.setTag(tag);
        named(&switch, name);
        unsafe {
            switch.setTarget(Some(self));
            switch.setAction(Some(sel!(toggled:)));
        }
        switch
    }

    fn popup<'a>(
        &self,
        tag: isize,
        name: &str,
        items: impl Iterator<Item = (&'a str, bool)>,
    ) -> Retained<NSPopUpButton> {
        let popup = NSPopUpButton::new(self.mtm());
        popup.setAutoenablesItems(false);
        popup.setTag(tag);
        named(&popup, name);
        add_items(&popup, items);
        unsafe {
            popup.setTarget(Some(self));
            popup.setAction(Some(sel!(picked:)));
        }
        let widest = popup.widthAnchor().constraintLessThanOrEqualToConstant(190.0);
        widest.setActive(true);
        popup
    }

    #[cfg(debug_assertions)]
    pub fn open_picker(&self, entry_node: &str) {
        if let Some(Views { page: PageViews::Space(views), .. }) = &*self.ivars().views.borrow() {
            views.entry_nodes.iter().filter(|(_, p)| p.name == entry_node).for_each(|(_, picker)| picker.open());
        }
    }

    #[cfg(debug_assertions)]
    pub fn on_screen(&self) -> Retained<NSWindow> {
        if let Some(Views { page: PageViews::Space(views), .. }) = &*self.ivars().views.borrow()
            && let Some(picker) = views.entry_nodes.iter().find_map(|(_, picker)| picker.on_screen())
        {
            return picker;
        }
        let sheet = self.ivars().sheet.borrow();
        sheet.as_ref().map_or(&self.ivars().window, |sheet| &sheet.window).clone()
    }
}

/// What the exit is when it is none of those to pick, as the last item.
fn other_exit(controls: &Controls) -> Option<String> {
    let other = if controls.exit.is_empty() { "None" } else { &controls.exit };
    (!controls.exits.contains(&controls.exit)).then(|| other.into())
}

fn show_link(line: &NSTextField, dot: &NSColor, says: &str) {
    let small = NSFont::monospacedDigitSystemFontOfSize_weight(11.5, unsafe { NSFontWeightRegular });
    let text = NSMutableAttributedString::from_attributed_nsstring(&styled("● ", dot, &NSFont::systemFontOfSize(8.0)));
    text.appendAttributedString(&styled(says, &NSColor::secondaryLabelColor(), &small));
    line.setAttributedStringValue(&text);
}

fn update_space(views: &SpaceViews, controls: &Controls) {
    let tunnel = !controls.lan;
    if controls.refreshing {
        unsafe { views.refreshing.startAnimation(None) };
    } else {
        unsafe { views.refreshing.stopAnimation(None) };
    }
    set(&views.on, controls.on);
    views.mode.setSelectedSegment(controls.lan.into());
    // Without an exit there is only LAN to pick.
    views.mode.setEnabled_forSegment(!controls.exits.is_empty() || tunnel, 0);
    let exit = controls.exits.iter().position(|exit| *exit == controls.exit);
    select(&views.exit, exit.or(Some(controls.exits.len())));
    views.exit.setEnabled(tunnel && !controls.exits.is_empty());
    select(&views.split_tunnel, SPLIT_TUNNELS.iter().position(|(name, _)| *name == controls.split_tunnel));
    views.split_tunnel.setEnabled(tunnel);
    let count = if controls.rules.is_empty() { "None".into() } else { controls.rules.len().to_string() };
    let color = if tunnel { NSColor::secondaryLabelColor() } else { NSColor::disabledControlTextColor() };
    let font = NSFont::systemFontOfSize(NSFont::systemFontSize());
    views.addresses.setAttributedTitle(&styled(&format!("{count}  ›"), &color, &font));
    views.addresses.setEnabled(tunnel);
    for ((line, picker), entry_node) in views.entry_nodes.iter().zip(&controls.entry_nodes) {
        picker.show(entry_node);
        line.setHidden(entry_node.link == Link::Off);
        match &entry_node.link {
            Link::Off => {}
            Link::Up(says) => show_link(line, &NSColor::systemGreenColor(), says),
            Link::Untold(says) => show_link(line, &NSColor::disabledControlTextColor(), says),
            Link::Down => show_link(line, &NSColor::systemRedColor(), "no answer"),
        }
    }
    views.devices.show(&controls.devices);
    set(&views.kill_switch, controls.kill_switch);
    set(&views.allow_local_network, controls.allow_local_network);
    set(&views.connect_on_boot, controls.connect_on_boot);
    views.leave.setTitle(&text(&format!("Leave {}…", controls.space)));
    views.tunnel_only.iter().for_each(|name| grey(name, !tunnel));
}
