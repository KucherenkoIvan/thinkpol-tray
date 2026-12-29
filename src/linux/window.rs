//! The app's one window: the space's settings, the form to join one, or how a
//! joining goes. Its rows are made anew only when there are others to show; what
//! stands in them is set at each change.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use adw::prelude::*;
use gtk::{gdk, gio, glib, pango};

use super::{App, app};
use crate::app::Desktop;
use crate::eye::{self, Moment};
use crate::menu::{self, ALLOW, Command, Item, REPORT, SPLIT_TUNNELS};
use crate::model::{Controls, EntryNode, Eye, Link, Look, Motion, Page, THIS_MACHINE, Tint, clean, machine_name};
use crate::service::Action;
use crate::service::api::{AddressAction, AddressRule, JoinRequest, Mode, TransportChoice};

const TILE: i32 = 48;
const BLUE: u32 = 0x0a_6b_ff;
const RED: u32 = 0xe5_48_4d;
const RULES: [(AddressAction, &str); 3] =
    [(AddressAction::Direct, "Direct"), (AddressAction::Tunnel, "Tunnel"), (AddressAction::Block, "Blocked")];

/// Sets what stands in a part of the window.
type Part = Box<dyn Fn(&Look)>;

pub struct Window {
    pub window: adw::ApplicationWindow,
    title: adw::WindowTitle,
    page: adw::Bin,
    parts: RefCell<Vec<Part>>,
    /// The open dialog's.
    addresses: RefCell<Option<Part>>,
    /// What the rows were made for.
    rows_for: RefCell<Option<Look>>,
    /// The app sets the controls now, and not the member.
    setting: Cell<bool>,
    tile: RefCell<gtk::Image>,
    eye: Cell<Option<Eye>>,
    moving: RefCell<Option<gtk::TickCallbackId>>,
}

/// These buttons' padding would put what they say out of line with what is under it or
/// over it, and the lists in the rows beside them aren't bold. A row's
/// second line is quiet as a whole, and with it the dot that says how a link does. The
/// rows are lower than libadwaita's 50, and grow with the text all the same.
const STYLE: &str = "
menubutton.space { margin-left: -10px; }
menubutton.space > button { min-height: 0; padding-top: 2px; padding-bottom: 2px; }
menubutton.transports { margin-right: -10px; }
menubutton.transports label { font-weight: normal; }
row.node .subtitle { opacity: 1; }
list.boxed-list > row > box.header { min-height: calc(20px + 1.1em); }
list.boxed-list > row > box.header > box.title { margin-top: 2px; margin-bottom: 2px; border-spacing: 0; }
headerbar { min-height: 0; }
headerbar > windowhandle > box { padding-top: 3px; padding-bottom: 3px; }
preferencesgroup > box { border-spacing: 2px; }
preferencesgroup > box > box.header.single-line { min-height: 22px; }
";

/// The keys and the style, for every window that the app opens.
pub fn set_up(application: &adw::Application) {
    let style = gtk::CssProvider::new();
    style.load_from_string(STYLE);
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(&display, &style, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
    application.set_accels_for_action("win.refresh", &["F5", "<Control>r"]);
    application.set_accels_for_action("window.close", &["<Control>w"]);
    application.set_accels_for_action("win.quit", &["<Control>q"]);
}

/// Wider for larger text, though not by as much: it may be a small screen.
fn width() -> i32 {
    let text = gtk::Settings::default().map_or(1.0, |settings| f64::from(settings.gtk_xft_dpi()) / 1024.0 / 96.0);
    (440.0 * (0.4 + 0.6 * text.max(1.0))) as i32
}

/// As high as it asks for now: it doesn't grow by itself.
fn fit(window: &adw::ApplicationWindow) {
    window.set_default_size(width(), -1);
}

impl Window {
    pub fn new(application: &adw::Application) -> Rc<Window> {
        let title = adw::WindowTitle::new("thinkpol", "");
        let header = adw::HeaderBar::builder().title_widget(&title).build();
        // Without an eye in the panel this is the one way to quit.
        let more = gio::Menu::new();
        more.append(Some("Refresh"), Some("win.refresh"));
        more.append(Some(REPORT), Some("win.report"));
        more.append(Some("Quit thinkpol"), Some("win.quit"));
        let more = gtk::MenuButton::builder().icon_name("open-menu-symbolic").menu_model(&more).primary(true);
        header.pack_end(&more.tooltip_text("Menu").build());
        let page = adw::Bin::builder().margin_start(16).margin_end(16).margin_bottom(12).build();
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .child(
                &adw::Clamp::builder()
                    .maximum_size(width() + 120)
                    .tightening_threshold(width() + 120)
                    .child(&page)
                    .build(),
            )
            .build();
        let all = adw::ToolbarView::new();
        all.add_top_bar(&header);
        all.set_content(Some(&scrolled));
        let window = adw::ApplicationWindow::builder()
            .application(application)
            .title("thinkpol")
            .icon_name(super::ID)
            .default_width(width())
            .content(&all)
            .build();
        window.connect_close_request(|_| {
            app().desktop.window.take();
            app().window_closed();
            glib::Propagation::Proceed
        });
        // The desktop gives a new window the focus together with the size that it opened
        // with, which undoes a height asked for in between, for the service's first answer.
        window.connect_realize(|window| {
            let Some(surface) = window.surface().and_downcast::<gdk::Toplevel>() else { return };
            let (window, had_focus) = (window.downgrade(), Cell::new(false));
            surface.connect_state_notify(move |surface| {
                if surface.state().contains(gdk::ToplevelState::FOCUSED) && !had_focus.replace(true) {
                    let window = window.clone();
                    glib::idle_add_local_once(move || {
                        window.upgrade().inspect(fit);
                    });
                }
            });
        });
        let quit = gio::ActionEntry::builder("quit").activate(|_, _, _| app().command(Command::Quit)).build();
        let refresh = gio::ActionEntry::builder("refresh")
            .activate(|window: &adw::ApplicationWindow, _, _| {
                if window.visible_dialog().is_none() {
                    app().refresh();
                }
            })
            .build();
        let report = gio::ActionEntry::builder("report").activate(|_, _, _| app().command(Command::Report)).build();
        window.add_action_entries([quit, refresh, report]);
        let this = Rc::new(Window {
            window,
            title,
            page,
            parts: RefCell::default(),
            addresses: RefCell::default(),
            rows_for: RefCell::default(),
            setting: Cell::default(),
            tile: RefCell::default(),
            eye: Cell::default(),
            moving: RefCell::default(),
        });
        let weak = Rc::downgrade(&this);
        adw::StyleManager::default().connect_dark_notify(move |_| {
            if let Some(this) = weak.upgrade() {
                this.eye.set(None);
                app().with_look(|look| this.show(look, None));
            }
        });
        this
    }

    pub fn show(&self, look: &Look, motion: Option<Motion>) {
        let look = &look.in_window();
        let was_setting = self.setting.replace(true);
        let rows_for = rows_for(look);
        if self.rows_for.borrow().as_ref() != Some(&rows_for) {
            self.rows_for.replace(Some(rows_for));
            self.make(look);
        }
        self.title.set_title(&clean(match look.page {
            Page::Join { .. } => "Join a space",
            Page::Joining { .. } => &look.title,
            _ => "thinkpol",
        }));
        self.parts.borrow().iter().chain(&*self.addresses.borrow()).for_each(|part| part(look));
        self.setting.set(was_setting);
        self.show_eye(look.eye, motion);
    }

    fn make(&self, look: &Look) {
        let mut rows = Rows { all: gtk::Box::new(gtk::Orientation::Vertical, 8), parts: vec![] };
        let tile = gtk::Image::builder().pixel_size(TILE).build();
        if !matches!(look.page, Page::Join { .. } | Page::Joining { .. }) {
            rows.head(look, &tile);
        }
        self.tile.replace(tile);
        self.eye.set(None);
        rows.lines();
        if matches!(look.page, Page::Join { .. } | Page::Joining { .. }) && !look.spaces.is_empty() {
            let none = gtk::MenuButton::builder().label("None").valign(gtk::Align::Center).build();
            open_spaces(&none, look);
            named(&none, "Space: none");
            rows.group("", &[with(row("Space"), &none).upcast()]);
        }
        match &look.page {
            Page::Space(controls) => rows.space(controls),
            Page::Join { has_link } => rows.join(*has_link, look.kill_switch.is_some(), &self.window),
            Page::Joining { .. } => rows.joining(look.kill_switch.is_some()),
            _ => {}
        }
        self.parts.replace(rows.parts);
        self.page.set_child(Some(&rows.all));
        fit(&self.window);
    }

    /// The eye on its tile; what moves in it goes on over a change of the words only.
    fn show_eye(&self, eye: Eye, motion: Option<Motion>) {
        if motion.is_none() && self.eye.get() == Some(eye) {
            return;
        }
        self.eye.set(Some(eye));
        if let Some(moving) = self.moving.take() {
            moving.remove();
        }
        let tile = self.tile.borrow().clone();
        tile.set_paintable(Some(&picture(&tile, eye, Moment::REST)));
        if !tile.settings().is_gtk_enable_animations() {
            return;
        }
        let since = Instant::now();
        let moving = tile.add_tick_callback(move |tile, _| {
            let moment = Moment::after(eye, motion, since.elapsed());
            tile.set_paintable(Some(&picture(tile, eye, moment.unwrap_or(Moment::REST))));
            if moment.is_some() { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
        self.moving.replace(Some(moving));
    }
}

/// The look without what the parts set, so that two of the same need no new rows.
fn rows_for(look: &Look) -> Look {
    let mut rows = Look {
        eye: Eye::Shut,
        tint: Tint::Plain,
        says: String::new(),
        failure: None,
        lines: vec![],
        kill_switch: look.kill_switch.map(|_| false),
        ..look.clone()
    };
    match &mut rows.page {
        Page::Space(controls) => {
            (controls.refreshing, controls.on, controls.lan) = (false, false, false);
            // It has a row in the list only when it is no longer offered.
            if controls.exits.contains(&controls.exit) {
                controls.exit.clear();
            }
            controls.split_tunnel.clear();
            controls.rules.clear();
            for entry_node in &mut controls.entry_nodes {
                (entry_node.choice, entry_node.link) = (TransportChoice::default(), Link::Off);
            }
            controls.devices.iter_mut().for_each(|device| device.link.clear());
            (controls.kill_switch, controls.allow_local_network, controls.connect_on_boot) = (false, false, false);
        }
        Page::Joining { join_code, until } => {
            join_code.clear();
            *until = None;
        }
        _ => {}
    }
    rows
}

/// The member's own click, which the window then shows as the app has it.
fn act(action: impl FnOnce(&App) -> Option<Action>) {
    let app = app();
    let Some(window) = app.desktop.window().filter(|window| !window.setting.get()) else { return };
    if let Some(action) = action(&app) {
        app.act(action);
    }
    app.with_look(|look| window.show(look, None));
}

struct Rows {
    all: gtk::Box,
    parts: Vec<Part>,
}

impl Rows {
    fn part(&mut self, part: impl Fn(&Look) + 'static) {
        self.parts.push(Box::new(part));
    }

    /// The same for what only a space has.
    fn of_space(&mut self, part: impl Fn(&Controls) + 'static) {
        self.part(move |look| {
            if let Page::Space(controls) = &look.page {
                part(controls);
            }
        });
    }

    fn group(&mut self, title: &str, rows: &[gtk::Widget]) {
        let group = adw::PreferencesGroup::builder().title(title).build();
        rows.iter().for_each(|row| group.add(row));
        self.all.append(&group);
    }

    /// The eye on its tile, the state, and the one control that goes with it.
    fn head(&mut self, look: &Look, tile: &gtk::Image) {
        let title = label("", &["title-3"]);
        let name: gtk::Widget = if look.spaces.is_empty() {
            title.clone().upcast()
        } else {
            let button = gtk::MenuButton::builder().child(&title).always_show_arrow(true).has_frame(false);
            let button = button.halign(gtk::Align::Start).css_classes(["space"]).build();
            open_spaces(&button, look);
            named(&button, &format!("Space: {}", clean(&look.title)));
            button.upcast()
        };
        let says = label("", &[]);
        says.set_wrap(true);
        says.set_ellipsize(pango::EllipsizeMode::None);
        let words =
            gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).valign(gtk::Align::Center);
        let words = words.build();
        words.append(&name);
        words.append(&says);
        let spinner = gtk::Spinner::builder().valign(gtk::Align::Center).build();
        named(&spinner, "Refreshing");
        let head = gtk::Box::builder().spacing(12).margin_end(14).build();
        head.append(tile);
        head.append(&words);
        head.append(&spinner);
        match look.page {
            Page::Space(_) => {
                let connected = gtk::Switch::builder().valign(gtk::Align::Center).build();
                named(&connected, "Connected");
                connected.connect_active_notify(|connected| {
                    let on = connected.is_active();
                    act(|_| Some(if on { Action::Connect } else { Action::Disconnect }));
                });
                head.append(&connected);
                self.of_space(move |controls| connected.set_active(controls.on));
            }
            Page::NotAllowed => {
                let allow = button(ALLOW, || app().command(Command::Allow));
                allow.add_css_class("suggested-action");
                allow.set_valign(gtk::Align::Center);
                head.append(&allow);
            }
            _ => {}
        }
        self.all.append(&head);
        self.of_space(move |controls| spinner.set_spinning(controls.refreshing));
        self.part(move |look| {
            title.set_label(&clean(&look.title));
            says.set_label(&clean(&look.says));
            says.set_visible(!look.says.is_empty());
            let bad = look.tint == Tint::Red;
            says.set_css_classes(&[if bad { "error" } else { "dim-label" }]);
        });
    }

    /// The refusal and the problems, where there are any.
    fn lines(&mut self) {
        let group = adw::PreferencesGroup::builder().visible(false).build();
        self.all.append(&group);
        let shown: RefCell<Vec<(String, bool, adw::ActionRow)>> = RefCell::default();
        self.part(move |look| {
            let declined = Some(&look.says).filter(|says| matches!(look.page, Page::Join { .. }) && !says.is_empty());
            let bad = declined.into_iter().chain(&look.failure).map(|says| (says.clone(), true));
            let lines: Vec<_> = bad.chain(look.lines.iter().map(|says| (says.clone(), false))).collect();
            let mut shown = shown.borrow_mut();
            if shown.iter().map(|(says, bad, _)| (says, *bad)).eq(lines.iter().map(|(says, bad)| (says, *bad))) {
                return;
            }
            shown.drain(..).for_each(|(_, _, row)| group.remove(&row));
            for (says, bad) in lines {
                let row = row(&says);
                let (icon, class) = if bad { ("dialog-error", "error") } else { ("dialog-warning", "warning") };
                let icon = gtk::Image::from_icon_name(&format!("{icon}-symbolic"));
                icon.add_css_class(class);
                row.add_prefix(&icon);
                group.add(&row);
                shown.push((says, bad, row));
            }
            group.set_visible(!shown.is_empty());
            if let Some(window) = app().desktop.window() {
                fit(&window.window);
            }
        });
    }

    fn switch(&mut self, name: &str, is_on: fn(&Controls) -> bool, action: fn(bool) -> Action) -> adw::SwitchRow {
        let switch = switch(name, false);
        switch.connect_active_notify(move |switch| {
            let on = switch.is_active();
            act(|_| Some(action(on)));
        });
        let row = switch.clone();
        self.of_space(move |controls| row.set_active(is_on(controls)));
        switch
    }

    fn space(&mut self, controls: &Controls) {
        let tunnel = gtk::ToggleButton::with_label("Tunnel");
        let lan = gtk::ToggleButton::builder().label("LAN").group(&tunnel).build();
        let modes = gtk::Box::builder().valign(gtk::Align::Center).homogeneous(true).css_classes(["linked"]).build();
        for (toggle, mode) in [(&tunnel, Mode::Tunnel), (&lan, Mode::Lan)] {
            toggle.connect_toggled(move |toggle| {
                if toggle.is_active() {
                    act(|_| Some(Action::Mode(mode)));
                }
            });
            modes.append(toggle);
        }

        let mut exits = controls.exits.clone();
        if !exits.contains(&controls.exit) {
            exits.insert(0, controls.exit.clone());
        }
        let names: Vec<_> = exits.iter().map(|e| if e.is_empty() { "None".into() } else { clean(e) }).collect();
        let exit = combo("Exit", &names);
        let picks = exits.clone();
        exit.connect_selected_notify(move |exit| {
            act(|_| picks.get(exit.selected() as usize).cloned().map(Action::Exit));
        });
        self.group("", &[with(row("Mode"), &modes).upcast(), exit.clone().upcast()]);
        let offers_any = !controls.exits.is_empty();
        self.of_space(move |controls| {
            if controls.lan { &lan } else { &tunnel }.set_active(true);
            // Without an exit there is only LAN to pick.
            tunnel.set_sensitive(offers_any || !controls.lan);
            exit.set_sensitive(offers_any && !controls.lan);
            exit.set_selected(place(exits.iter().position(|exit| *exit == controls.exit)));
        });

        let split_tunnel = combo("Through the tunnel", &SPLIT_TUNNELS.map(|(_, label)| label.to_owned()));
        split_tunnel.connect_selected_notify(|picked| {
            act(|_| SPLIT_TUNNELS.get(picked.selected() as usize).map(|(name, _)| Action::SplitTunnel(name)));
        });
        let not_yet = |name| {
            let row = with(row(name), &label("Not yet", &[]));
            row.set_sensitive(false);
            row.upcast()
        };
        let count = label("", &["dim-label"]);
        let addresses = with(row("Addresses"), &count);
        addresses.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        addresses.set_activatable(true);
        addresses.connect_activated(|_| open_addresses());
        let rows = [split_tunnel.clone().upcast(), not_yet("Apps"), not_yet("Sites"), addresses.clone().upcast()];
        self.group("Split tunnel", &rows);
        self.of_space(move |controls| {
            let picked = SPLIT_TUNNELS.iter().position(|(name, _)| *name == controls.split_tunnel);
            split_tunnel.set_selected(place(picked));
            count.set_label(&match controls.rules.len() {
                0 => "None".to_owned(),
                n => n.to_string(),
            });
            split_tunnel.set_sensitive(!controls.lan);
            addresses.set_sensitive(!controls.lan);
        });

        let mut links = vec![];
        for (i, entry_node) in controls.entry_nodes.iter().enumerate() {
            let name = if entry_node.name.is_empty() { &entry_node.node_id } else { &entry_node.name };
            let row = with(node(name), &self.transports(i, entry_node, &clean(name)));
            links.push(row.clone().upcast());
            self.of_space(move |controls| show_link(&row, &controls.entry_nodes[i].link));
        }
        for (i, device) in controls.devices.iter().enumerate() {
            let row = node(&device.name);
            links.push(row.clone().upcast());
            self.of_space(move |controls| show_link(&row, &Link::Up(controls.devices[i].link.clone())));
        }
        if !links.is_empty() {
            self.group("Connections", &links);
        }

        // Off as they show in LAN, where neither applies.
        let kill_switch = self.switch("Kill switch", |c| c.kill_switch && !c.lan, Action::KillSwitch);
        let local = self.switch("Allow local network", |c| c.allow_local_network && !c.lan, Action::AllowLocalNetwork);
        let boot = self.switch("Connect at start", |c| c.connect_on_boot, Action::ConnectOnBoot);
        self.group(THIS_MACHINE, &[kill_switch.clone().upcast(), local.clone().upcast(), boot.upcast()]);
        self.of_space(move |controls| {
            kill_switch.set_sensitive(!controls.lan);
            local.set_sensitive(!controls.lan);
        });

        let leave = row(&format!("Leave {}…", controls.space));
        leave.set_activatable(true);
        let id = controls.space_id.clone();
        leave.connect_activated(move |_| app().command(Command::Leave(id.clone())));
        self.group("", &[leave.upcast()]);
    }

    /// What the member picks for an entry node. A menu would close at each click; this
    /// list stays.
    fn transports(&mut self, i: usize, entry_node: &EntryNode, name: &str) -> gtk::MenuButton {
        let transports = entry_node.transports.iter().map(|t| (clean(&t.transport), !t.fallback_only));
        let names = [("Automatic".to_owned(), true)].into_iter().chain(transports).chain([("Off".to_owned(), true)]);
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).build();
        let mut picks = vec![];
        for (name, usable) in names {
            let tick = gtk::Image::from_icon_name("object-select-symbolic");
            let number = label("", &["dim-label", "numeric"]);
            let inside = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let label = label(&name, &[]);
            label.set_hexpand(true);
            inside.append(&label);
            inside.append(&number);
            inside.append(&tick);
            let row = gtk::ListBoxRow::builder().child(&inside).sensitive(usable).activatable(usable).build();
            list.append(&row);
            picks.push((name, row, number, tick));
        }
        let last = picks.len() as i32 - 1;
        list.set_header_func(move |row, _| {
            let line = (row.index() == 1 || row.index() == last).then(|| gtk::Separator::builder().build());
            row.set_header(line.as_ref());
        });
        list.connect_row_activated(move |_, row| {
            let at = row.index();
            act(|app| {
                let its = app.with_look(|look| match &look.page {
                    Page::Space(controls) => controls.entry_nodes.get(i).cloned(),
                    _ => None,
                })?;
                let choice = match usize::try_from(at - 1).ok().and_then(|at| its.transports.get(at)) {
                    Some(transport) => its.ticked(&transport.transport),
                    None => TransportChoice { off: at != 0, order: vec![] },
                };
                Some(Action::Transports { node_id: its.node_id, choice })
            });
        });
        let popover = gtk::Popover::builder().child(&list).css_classes(["menu"]).width_request(200).build();
        let says = label("", &[]);
        says.set_max_width_chars(20);
        let button = gtk::MenuButton::builder().child(&says).always_show_arrow(true).popover(&popover);
        let button = button.has_frame(false).valign(gtk::Align::Center).css_classes(["transports"]).build();
        let (opens, name) = (button.clone(), name.to_owned());
        self.of_space(move |controls| {
            let node = &controls.entry_nodes[i];
            let choice = clean(&node.choice_says());
            says.set_label(&choice);
            named(&opens, &format!("Transports to {name}: {choice}"));
            let TransportChoice { off, order } = &node.choice;
            for (at, (name, row, number, tick)) in picks.iter().enumerate() {
                let transport = at.checked_sub(1).and_then(|at| node.transports.get(at));
                let place = transport.and_then(|t| order.iter().position(|name| *name == t.transport));
                let picked = match transport {
                    Some(_) => place.is_some(),
                    None if at == 0 => !off && order.is_empty(),
                    None => *off,
                };
                let place = place.map(|place| (place + 1).to_string()).unwrap_or_default();
                number.set_label(&place);
                tick.set_opacity(if picked { 1.0 } else { 0.0 });
                let place = if place.is_empty() { place } else { format!(", number {place}") };
                named(row, &format!("{name}{place}, {}", if picked { "picked" } else { "not picked" }));
            }
        });
        button
    }

    /// On without a space. In the form it is another one than what the member picks for it.
    fn kill_switch_now(&mut self, there: bool) {
        if !there {
            return;
        }
        let switch = switch("Kill switch on this computer", false);
        switch.connect_active_notify(|switch| {
            let on = switch.is_active();
            act(|_| Some(Action::KillSwitch(on)));
        });
        self.group("", &[switch.clone().upcast()]);
        self.part(move |look| switch.set_active(look.kill_switch == Some(true)));
    }

    fn join(&mut self, has_link: bool, kill_switch_now: bool, window: &adw::ApplicationWindow) {
        self.kill_switch_now(kill_switch_now);
        let entry = |title: &str| adw::EntryRow::builder().title(title).activates_default(true).build();
        let link = (!has_link).then(|| entry("Join link"));
        let name = entry("Name");
        name.set_text(&machine_name(&glib::host_name()));
        let lan = switch("Reach other nodes", true);
        let tunnel = switch("Internet through the space", true);
        let kill_switch = switch("Kill switch", true);
        let goes_with = kill_switch.clone();
        tunnel.connect_active_notify(move |tunnel| {
            goes_with.set_active(tunnel.is_active());
            goes_with.set_sensitive(tunnel.is_active());
        });
        let mut rows: Vec<gtk::Widget> = link.iter().map(|link| link.clone().upcast()).collect();
        rows.push(name.clone().upcast());
        rows.extend([&lan, &tunnel, &kill_switch].map(|row| row.clone().upcast()));
        self.group("", &rows);
        let join = button("Join", move || {
            app().join(JoinRequest {
                link: link.as_ref().map(|link| link.text().trim().into()).unwrap_or_default(),
                name: name.text().trim().into(),
                lan: lan.is_active(),
                tunnel: tunnel.is_active(),
                kill_switch: kill_switch.is_active(),
                ..Default::default()
            });
        });
        self.foot(&button("Cancel", || app().desktop.close_window()), &join);
        window.set_default_widget(Some(&join));
    }

    fn joining(&mut self, kill_switch_now: bool) {
        self.kill_switch_now(kill_switch_now);
        let digits = label("", &["title-1", "numeric"]);
        digits.set_halign(gtk::Align::Center);
        digits.set_margin_top(18);
        digits.set_margin_bottom(18);
        let until = label("", &["dim-label"]);
        let code = adw::PreferencesRow::builder().child(&digits).activatable(false).focusable(false).build();
        let whom = label("whoever sent the join link", &["dim-label"]);
        self.group(
            "",
            &[code.upcast(), with(row("Compare with"), &whom).upcast(), with(row("Until"), &until).upcast()],
        );
        self.part(move |look| {
            if let Page::Joining { join_code, until: at } = &look.page {
                digits.set_label(&if join_code.is_empty() { "– – –".into() } else { clean(join_code) });
                until.set_label(&at.map(date).unwrap_or_default());
            }
        });
        let stop = button("Stop joining", || app().command(Command::StopJoin));
        self.foot(&stop, &button("Close", || app().desktop.close_window()));
    }

    fn foot(&mut self, other: &gtk::Button, first: &gtk::Button) {
        first.add_css_class("suggested-action");
        let foot = gtk::Box::builder().spacing(12).homogeneous(true).build();
        for button in [other, first] {
            button.set_hexpand(true);
            foot.append(button);
        }
        self.all.append(&foot);
    }
}

/// The member's own rules for addresses, in a dialog over the window.
fn open_addresses() {
    let Some(window) = app().desktop.window() else { return };
    let list = adw::PreferencesGroup::new();
    let new = adw::EntryRow::builder().title("New address").show_apply_button(true).build();
    let add = adw::PreferencesGroup::new();
    add.add(&new);
    let page = adw::PreferencesPage::new();
    page.add(&list);
    page.add(&add);
    let all = adw::ToolbarView::new();
    all.add_top_bar(&adw::HeaderBar::new());
    all.set_content(Some(&page));
    let dialog = adw::Dialog::builder().title("Addresses").content_width(400).child(&all).build();
    new.connect_apply(|new| {
        let prefix = new.text().trim().to_owned();
        act(|app| {
            let mut rules = rules(app).filter(|_| !prefix.is_empty())?;
            rules.push(AddressRule { prefix, action: AddressAction::Direct.into(), ..Default::default() });
            Some(Action::AddressRules(rules))
        });
    });

    type Shown = (Vec<AddressRule>, Option<String>);
    let shown: RefCell<Option<Shown>> = RefCell::default();
    let rows: RefCell<Vec<gtk::Widget>> = RefCell::default();
    let weak = dialog.downgrade();
    let part = move |look: &Look| {
        let Some(dialog) = weak.upgrade() else { return };
        let Page::Space(controls) = &look.page else {
            dialog.close();
            return;
        };
        let now = Some((controls.rules.clone(), look.failure.clone()));
        if *shown.borrow() == now {
            return;
        }
        shown.replace(now);
        if look.failure.is_none() && controls.rules.iter().any(|rule| rule.prefix == new.text().trim()) {
            new.set_text("");
        }
        rows.take().iter().for_each(|row| list.remove(row));
        let failure = look.failure.iter().map(|says| {
            let row = row(says);
            row.add_css_class("error");
            row.upcast()
        });
        rows.replace(controls.rules.iter().enumerate().map(rule_row).chain(failure).collect());
        rows.borrow().iter().for_each(|row| list.add(row));
        list.set_visible(!rows.borrow().is_empty());
    };
    app().with_look(&part);
    window.addresses.replace(Some(Box::new(part)));
    dialog.present(Some(&window.window));
}

fn rule_row((i, rule): (usize, &AddressRule)) -> gtk::Widget {
    let name = clean(&rule.prefix);
    let picks = gtk::DropDown::from_strings(&RULES.map(|(_, label)| label));
    picks.set_valign(gtk::Align::Center);
    named(&picks, &name);
    picks.set_selected(place(RULES.iter().position(|(action, _)| *action == rule.action())));
    // With the rule that it was made for, or it does nothing. None takes it away.
    let its = rule.clone();
    let change = move |to: Option<i32>| {
        act(|app| {
            let mut rules = rules(app).filter(|rules| rules.get(i) == Some(&its))?;
            match to {
                Some(action) => rules[i].action = action,
                None => drop(rules.remove(i)),
            }
            Some(Action::AddressRules(rules))
        });
    };
    let change_to = change.clone();
    picks.connect_selected_notify(move |picks| {
        if let Some((action, _)) = RULES.get(picks.selected() as usize) {
            change_to(Some((*action).into()));
        }
    });
    let remove = gtk::Button::builder().icon_name("user-trash-symbolic").css_classes(["flat"]);
    let remove = remove.valign(gtk::Align::Center).tooltip_text("Remove").build();
    named(&remove, &format!("Remove {name}"));
    remove.connect_clicked(move |_| change(None));
    with(with(row(&name), &picks), &remove).upcast()
}

fn rules(app: &App) -> Option<Vec<AddressRule>> {
    app.with_look(|look| match &look.page {
        Page::Space(controls) => Some(controls.rules.clone()),
        _ => None,
    })
}

/// Has the button open the list of spaces.
fn open_spaces(button: &gtk::MenuButton, look: &Look) {
    fn fill(items: Vec<Item>, does: &str, commands: &mut Vec<Command>, on: &mut i32) -> gio::Menu {
        let (menu, mut section) = (gio::Menu::new(), gio::Menu::new());
        for item in items {
            match item {
                Item::Pick { label, value, on: is_on, enabled, command } => {
                    let number = commands.len() as i32;
                    commands.push(command);
                    if is_on {
                        *on = number;
                    }
                    let value = if value.is_empty() { String::new() } else { format!("  –  {value}") };
                    // An _ would underline what comes after it.
                    let label = format!("{}{value}", clean(&label)).replace('_', "__");
                    let item = gio::MenuItem::new(Some(&label), None);
                    // One without an action can't be picked.
                    item.set_action_and_target_value(
                        Some(if enabled { does } else { "spaces.none" }),
                        Some(&number.to_variant()),
                    );
                    section.append_item(&item);
                }
                Item::Sub { label, picks, .. } => {
                    section.append_submenu(Some(label), &fill(picks, "spaces.do", commands, on));
                }
                Item::Separator => {
                    menu.append_section(None, &section);
                    section = gio::Menu::new();
                }
                _ => {}
            }
        }
        menu.append_section(None, &section);
        menu
    }
    let (mut commands, mut on) = (vec![], -1);
    button.set_menu_model(Some(&fill(menu::spaces(look), "spaces.go", &mut commands, &mut on)));
    let commands = Rc::new(commands);
    let does = |action: &gio::SimpleAction| {
        let commands = commands.clone();
        action.connect_activate(move |_, number| {
            let number = number.and_then(|number| number.get::<i32>()).and_then(|number| usize::try_from(number).ok());
            if let Some(command) = number.and_then(|number| commands.get(number)).cloned() {
                app().command(command);
            }
        });
    };
    // The first has a state, which marks the active space among them.
    let (go, leave) = (
        gio::SimpleAction::new_stateful("go", Some(glib::VariantTy::INT32), &on.to_variant()),
        gio::SimpleAction::new("do", Some(glib::VariantTy::INT32)),
    );
    let actions = gio::SimpleActionGroup::new();
    for action in [&go, &leave] {
        does(action);
        actions.add_action(action);
    }
    button.insert_action_group("spaces", Some(&actions));
}

/// The one way a string of the service's gets into the window.
fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let label = gtk::Label::builder().label(clean(text)).css_classes(classes.to_vec()).xalign(0.0);
    label.ellipsize(pango::EllipsizeMode::End).build()
}

fn row(title: &str) -> adw::ActionRow {
    adw::ActionRow::builder().use_markup(false).title(clean(title)).build()
}

fn with(row: adw::ActionRow, control: &impl IsA<gtk::Widget>) -> adw::ActionRow {
    row.add_suffix(control);
    row
}

fn switch(name: &str, on: bool) -> adw::SwitchRow {
    adw::SwitchRow::builder().use_markup(false).title(name).active(on).build()
}

fn combo(name: &str, picks: &[String]) -> adw::ComboRow {
    let picks: Vec<_> = picks.iter().map(String::as_str).collect();
    adw::ComboRow::builder().use_markup(false).title(name).model(&gtk::StringList::new(&picks)).build()
}

fn button(name: &str, does: impl Fn() + 'static) -> gtk::Button {
    let button = gtk::Button::with_label(name);
    button.connect_clicked(move |_| does());
    button
}

/// What a screen reader says for it.
fn named(widget: &impl IsA<gtk::Accessible>, name: &str) {
    widget.update_property(&[gtk::accessible::Property::Label(name)]);
}

fn place(at: Option<usize>) -> u32 {
    at.map_or(gtk::INVALID_LIST_POSITION, |at| at as u32)
}

/// A node's name, for [show_link] to say under it how its link does. The dot's colour takes
/// markup, so what the service says is escaped.
fn node(name: &str) -> adw::ActionRow {
    adw::ActionRow::builder().title(glib::markup_escape_text(&clean(name))).css_classes(["node"]).build()
}

fn show_link(row: &adw::ActionRow, link: &Link) {
    let (color, says) = match link {
        Link::Off => return row.set_subtitle(""),
        Link::Up(says) => (" foreground=\"#2fb344\"", says.as_str()),
        Link::Untold(says) => ("", *says),
        Link::Down => (" foreground=\"#e5484d\"", "no answer"),
    };
    row.set_subtitle(&format!(
        "<span{color}>●</span> <span alpha=\"60%\">{}</span>",
        glib::markup_escape_text(&clean(says))
    ));
}

fn picture(tile: &gtk::Image, eye: Eye, moment: Moment) -> gdk::MemoryTexture {
    let (color, ink) = match eye {
        Eye::Open => (BLUE, 0xff_ff_ff),
        Eye::Alarm => (RED, 0xff_ff_ff),
        _ if adw::StyleManager::default().is_dark() => (0xff_ff_ff, 0x24_24_24),
        _ => (0x24_24_24, 0xfa_fa_fa),
    };
    let side = TILE * tile.scale_factor();
    let pixels = glib::Bytes::from_owned(eye::draw(eye, side as usize, ink, Some(color), moment));
    gdk::MemoryTexture::new(side, side, gdk::MemoryFormat::B8g8r8a8, &pixels, side as usize * 4)
}

/// The day and the time, as the member has them set.
fn date(at: SystemTime) -> String {
    let since = at.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    let at = glib::DateTime::from_unix_local(since).and_then(|at| at.format("%-d %b, %H:%M"));
    at.map(Into::into).unwrap_or_default()
}
