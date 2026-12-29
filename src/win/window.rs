//! The app's one window: the space's settings, the form to join one, or how a
//! joining goes. It is made anew from what the app knows at each change, and
//! WinUI is told only what differs.

use std::rc::Rc;
use std::time::{Duration, SystemTime};

use windows_reactor::*;
use windows_sys::Win32::Foundation::{FILETIME, RECT, SYSTEMTIME};
use windows_sys::Win32::Globalization::{DATE_SHORTDATE, GetDateFormatEx, GetTimeFormatEx, TIME_NOSECONDS};
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows_sys::Win32::System::SystemInformation::{ComputerNamePhysicalDnsHostname, GetComputerNameExW};
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::pane::{App, Pane, app};
use crate::app::{Question, Yes};
use crate::eye::{self, Moment};
use crate::menu::{self, ALLOW, Command, Item, SPLIT_TUNNELS};
use crate::model::{self, Controls, EntryNode, Eye, Link, Look, Motion, THIS_MACHINE, Tint, clean, machine_name};
use crate::service::Action;
use crate::service::api::{AddressAction, AddressRule, JoinRequest, Mode, TransportChoice};

const WIDTH: f64 = 440.0;
const MARGIN: f64 = 20.0;
const TILE: f64 = 44.0;
const REFRESHING: f64 = 16.0;
/// How wide a list or a button for one is.
const CONTROL: f64 = 180.0;
const BLUE: u32 = 0x0a_6b_ff;
const RED: u32 = 0xe5_48_4d;
const RULES: [(AddressAction, &str); 3] =
    [(AddressAction::Direct, "Direct"), (AddressAction::Tunnel, "Tunnel"), (AddressAction::Block, "Blocked")];

pub struct Page {
    dark: bool,
    dialog: Option<Dialog>,
    form: Form,
    /// The address being typed, and the one last added, back in the field if it is refused.
    address: String,
    added: Option<String>,
    waves: Waves,
    timer: Option<ComponentTimer>,
}

enum Dialog {
    Question(Rc<Question>, Yes<Pane>),
    Addresses,
}

/// The rings' way out, which WinUI draws between two of these.
#[derive(Clone, Copy, PartialEq)]
pub enum Waves {
    None,
    SetOut,
    Run,
}

/// What the member puts into the form to join a space.
struct Form {
    link: String,
    name: String,
    lan: bool,
    tunnel: bool,
    kill_switch: bool,
}

impl Default for Form {
    fn default() -> Form {
        Form { link: String::new(), name: machine_name(&host_name()), lan: true, tunnel: true, kill_switch: true }
    }
}

#[derive(Clone)]
pub enum Message {
    Show(Option<Motion>),
    Shown,
    Front,
    Close,
    Ask(Rc<Question>, Yes<Pane>),
    Answered(ContentDialogResult),
    Dark(bool),
    Waves(Waves),
    Act(Action),
    Command(Command),
    OpenAddresses,
    Address(Rc<str>),
    AddAddress,
    Form(Field),
    Join,
    Refresh,
    Nothing,
}

#[derive(Clone)]
pub enum Field {
    Link(Rc<str>),
    Name(Rc<str>),
    Lan(bool),
    Tunnel(bool),
    KillSwitch(bool),
}

impl Component for Page {
    type Input = ();
    type Message = Message;

    fn create(_: &(), context: &ComponentContext<Self>) -> Page {
        app().desktop.opened(context.sender());
        Page {
            dark: false,
            dialog: None,
            form: Form::default(),
            address: String::new(),
            added: None,
            waves: Waves::None,
            timer: None,
        }
    }

    fn update(&mut self, message: Message, context: &ComponentContext<Self>) {
        let app = app();
        match message {
            Message::Show(motion) => {
                app.with_look(|look| self.look_changed(&look.in_window()));
                if motion == Some(Motion::Waves) && super::bar::moves() {
                    self.go_on(Waves::SetOut, context);
                }
                let _ = context.run_window(|_| Message::Shown);
            }
            Message::Waves(waves) => self.go_on(waves, context),
            // The page has its height now, which may be more than the one before it had.
            Message::Shown => drop(context.run_window(|window| {
                keep_on_screen(window.as_raw());
                Message::Nothing
            })),
            Message::Front => drop(context.run_window(|window| {
                keep_on_screen(window.as_raw());
                bring_forward(window.as_raw());
                Message::Nothing
            })),
            Message::Close => drop(context.close_window()),
            Message::Dark(dark) => self.dark = dark,
            Message::Ask(question, yes) => {
                if !matches!(self.dialog, Some(Dialog::Question(..))) {
                    self.dialog = Some(Dialog::Question(question, yes));
                }
            }
            Message::Answered(answer) => {
                if let Some(Dialog::Question(_, yes)) = self.dialog.take()
                    && answer == ContentDialogResult::Primary
                {
                    yes(&app);
                }
            }
            Message::Act(action) => {
                if app.with_look(|look| changes(look, &action)) {
                    app.act(action);
                }
            }
            Message::Command(command) => app.command(command),
            Message::OpenAddresses => self.dialog = Some(Dialog::Addresses),
            Message::Address(address) => self.address = address.to_string(),
            Message::AddAddress => self.add_address(&app),
            Message::Form(field) => match field {
                Field::Link(link) => self.form.link = link.to_string(),
                Field::Name(name) => self.form.name = name.to_string(),
                Field::Lan(on) => self.form.lan = on,
                Field::Tunnel(on) => (self.form.tunnel, self.form.kill_switch) = (on, on),
                Field::KillSwitch(on) => self.form.kill_switch = on,
            },
            Message::Join => {
                let Form { link, name, lan, tunnel, kill_switch } = &self.form;
                app.join(JoinRequest {
                    link: link.trim().into(),
                    name: name.trim().into(),
                    lan: *lan,
                    tunnel: *tunnel,
                    kill_switch: *kill_switch,
                    ..Default::default()
                });
            }
            Message::Refresh => {
                if self.dialog.is_none() {
                    app.refresh();
                }
            }
            Message::Nothing => {}
        }
    }

    fn view(&self, _: &(), context: &mut ViewContext<Self>) -> View {
        let look = app().with_look(Look::in_window);
        let mut page = Build { context, views: vec![], height: 0.0 };
        let title = match &look.page {
            model::Page::Join { .. } => "Join a space",
            model::Page::Joining { .. } => &look.title,
            _ => "thinkpol",
        };
        let in_the_head = !matches!(look.page, model::Page::Join { .. } | model::Page::Joining { .. });
        if in_the_head {
            page.add(self.head(page.context, &look), 72.0);
        }
        let says = look.says.as_str();
        let declined = (matches!(look.page, model::Page::Join { .. }) && !says.is_empty()).then_some(says);
        page.lines(&look, declined);
        if !in_the_head && !look.spaces.is_empty() {
            let none = DropDownButton::new().content(text("None").width(CONTROL - 44.0)).width(CONTROL);
            let none = none.automation_name("Space: none").menu(spaces_menu(page.context, &look));
            page.row(text("Space"), none);
        }
        match &look.page {
            model::Page::Space(controls) => page.space(controls),
            model::Page::Join { has_link } => page.join(&self.form, *has_link, look.kill_switch),
            model::Page::Joining { join_code, until } => page.joining(join_code, *until, look.kill_switch),
            _ => {}
        }
        let Build { views, height, .. } = page;
        let list =
            StackPanel::new().spacing(SPACE).margin(Thickness::new(MARGIN, 10.0, MARGIN, MARGIN)).children(views);
        // A question is cut off in a window that is lower than it.
        let least = if self.dialog.is_some() { QUESTION } else { 0.0 };
        let height = (height + TITLE_BAR + 10.0 + MARGIN).max(least).min(highest());

        context.on_color_scheme(context.callback(|scheme| Message::Dark(scheme == ColorScheme::Dark)));
        let visuals = WindowVisuals::new().backdrop(SystemBackdrop::Mica).maximizable(false);
        context.window_visuals(visuals.client_size(WIDTH, height));
        let dialog = self.dialog(context, &look);
        let refresh = context.message(Message::Refresh);
        let keys = RoutedCallback::new(move |event: KeyEventInfo| {
            let control = event.modifiers == InputModifiers::CONTROL;
            let refreshes = event.key == F5 || event.key == VirtualKey::R && control;
            if refreshes {
                refresh.call(());
            }
            refreshes
        });
        let all = Border::new().on_preview_key_down(keys).content(ScrollViewer::new().content(list));
        context.window_frame(clean(title), all).content_dialog(dialog)
    }
}

const F5: VirtualKey = VirtualKey(0x74);
const SPACE: f64 = 3.0;
const TITLE_BAR: f64 = 48.0;
const QUESTION: f64 = 340.0;

impl Page {
    fn look_changed(&mut self, look: &Look) {
        if !matches!(look.page, model::Page::Space(_)) && matches!(self.dialog, Some(Dialog::Addresses)) {
            self.dialog = None;
        }
        if look.failure.is_some()
            && let Some(added) = self.added.take()
        {
            self.address = added;
        }
    }

    fn go_on(&mut self, waves: Waves, context: &ComponentContext<Self>) {
        self.waves = waves;
        let next = match waves {
            Waves::None => None,
            Waves::SetOut => Some((30, Waves::Run)),
            Waves::Run => Some((1200, Waves::None)),
        };
        self.timer = next.map(|(after, waves)| {
            context.set_local_timeout(Duration::from_millis(after), move || Message::Waves(waves))
        });
    }

    fn add_address(&mut self, app: &App) {
        let prefix = std::mem::take(&mut self.address).trim().to_owned();
        let rules = app.with_look(|look| controls(look).map(|c| c.rules.clone()));
        if let Some(mut rules) = rules.filter(|_| !prefix.is_empty()) {
            self.added = Some(prefix.clone());
            rules.push(AddressRule { prefix, action: AddressAction::Direct.into(), ..Default::default() });
            app.act(Action::AddressRules(rules));
        }
    }

    /// The eye on its tile, the state, and the one control that goes with it.
    fn head(&self, context: &ViewContext<Self>, look: &Look) -> View {
        let says = text(&look.says).text_wrapping(TextWrapping::Wrap);
        let says =
            if look.tint == Tint::Red { says.foreground(ThemeBrush::SystemCritical) } else { says.opacity(QUIET) };
        let words = StackPanel::new().grid_column(1).vertical_alignment(VerticalAlignment::Center);
        let title = text(&look.title).font_size(20.0).font_weight(FontWeight::SEMI_BOLD);
        let title: View = if look.spaces.is_empty() {
            title.into()
        } else {
            // Its padding would put the name out of line with the one under it.
            let arrow = FontIcon::new().glyph("\u{e70d}").font_size(12.0);
            let name = StackPanel::new().orientation(Orientation::Horizontal).spacing(8.0).children((title, arrow));
            let name = Button::new().style(ButtonStyle::Subtle).content(name).padding(Thickness::xy(8.0, 2.0));
            let name = name.margin(Thickness::new(-8.0, 0.0, 0.0, 0.0));
            name.automation_name(format!("Space: {}", clean(&look.title))).menu(spaces_menu(context, look))
        };
        let words = words.children((title, says));
        let does = |label: &str, command| {
            let does = context.message(Message::Command(command));
            Button::new().content(label).style(ButtonStyle::Accent).key_accelerators(enter(&does)).on_click(does).into()
        };
        let control: View = match &look.page {
            model::Page::NotAllowed => does(ALLOW, Command::Allow),
            model::Page::Space(controls) => switch(context, "Connected", controls.on, |on| {
                Message::Act(if on { Action::Connect } else { Action::Disconnect })
            })
            .into(),
            _ => Border::new().into(),
        };
        // It has its place while nothing is asked too.
        let refreshing: View = if controls(look).is_some_and(|c| c.refreshing) {
            let ring = ProgressRing::new().is_indeterminate(true).width(32.0).height(32.0);
            let ring = ring.automation_name("Refreshing");
            Viewbox::new().width(REFRESHING).height(REFRESHING).content(ring).grid_column(2).into()
        } else {
            Border::new().into()
        };
        let control = Border::new().grid_column(3).vertical_alignment(VerticalAlignment::Center).content(control);
        Grid::new()
            .columns([GridLength::Auto, GridLength::Star(1.0), GridLength::Pixel(REFRESHING), GridLength::Auto])
            .column_spacing(14.0)
            .margin(Thickness::new(1.0, 4.0, 1.0, 14.0))
            .children((self.tile(look.eye), words, refreshing, control))
            .into()
    }

    fn tile(&self, eye: Eye) -> View {
        let (tile, ink) = match eye {
            Eye::Open => (BLUE, 0xff_ff_ff),
            Eye::Alarm => (RED, 0xff_ff_ff),
            _ if self.dark => (0xff_ff_ff, 0x20_20_20),
            _ => (0x1b_1b_1b, 0xf3_f3_f3),
        };
        let color = |c: u32| Color::rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
        // The ring takes the spinner's place while things may move.
        let spins = eye == Eye::Busy && super::bar::moves();
        let moment = Moment { turned: (!spins).then_some(0.0), ..Moment::REST };
        let side = TILE * 0.65;
        let picture = EncodedImage::new(eye::ico(eye, &[side as usize * 4], ink, None, moment));
        let mut layers: Vec<View> = vec![
            Border::new().background(color(tile)).corner_radius(TILE * 0.225).into(),
            Image::new().source_data(picture).width(side).height(side).into(),
        ];
        if spins {
            let ring = ProgressRing::new().is_indeterminate(true).width(32.0).height(32.0);
            layers.push(Viewbox::new().width(side * 0.45).height(side * 0.45).content(ring).into());
        }
        if self.waves != Waves::None {
            let out = self.waves == Waves::Run;
            let takes = Duration::from_millis(if out { 1100 } else { 0 });
            let (x, y) = if out { (1.0, 1.0) } else { (0.68, 0.5) };
            let ring = Border::new().border_brush(color(ink)).border_thickness(3.0).corner_radius(TILE / 2.0);
            let ring = ring.scale(x, y).opacity(if out { 0.0 } else { 0.6 });
            layers.push(ring.scale_transition(takes).opacity_transition(takes).into());
        }
        Grid::new().width(TILE).height(TILE).children(layers).into()
    }

    /// One at a time, as Windows has it.
    fn dialog(&self, context: &ViewContext<Self>, look: &Look) -> ContentDialog {
        let dialog = ContentDialog::new().is_open(self.dialog.is_some()).on_closed(context.callback(Message::Answered));
        match &self.dialog {
            None => dialog,
            Some(Dialog::Question(question, _)) => dialog
                .title(clean(&question.title))
                .content(TextBlock::new().text(clean(&question.says)).text_wrapping(TextWrapping::Wrap))
                .primary_button_text(question.yes)
                .close_button_text("Cancel")
                .default_button(if question.careful {
                    ContentDialogButton::Close
                } else {
                    ContentDialogButton::Primary
                }),
            Some(Dialog::Addresses) => {
                dialog.title("Addresses").content(self.addresses(context, look)).close_button_text("Done")
            }
        }
    }

    fn addresses(&self, context: &ViewContext<Self>, look: &Look) -> View {
        let rules = controls(look).map_or(&[][..], |c| &c.rules);
        let set = |rules: Vec<AddressRule>| Message::Act(Action::AddressRules(rules));
        let row = |(i, rule): (usize, &AddressRule)| -> View {
            let name = clean(&rule.prefix);
            let picked = RULES.iter().position(|(action, _)| *action == rule.action());
            let (all, without) = (rules.to_vec(), [&rules[..i], &rules[i + 1..]].concat());
            let pick = pick(&name, RULES.map(|(_, label)| label.to_owned()), picked, "");
            let pick = pick.width(120.0).on_selection_changed(context.callback(move |index: Option<usize>| {
                let Some((action, _)) = index.and_then(|index| RULES.get(index)) else { return Message::Nothing };
                let mut rules = all.clone();
                rules[i].action = (*action).into();
                set(rules)
            }));
            let remove = Button::new().style(ButtonStyle::Subtle).content(SymbolIcon::new().symbol(Symbol::Delete));
            let remove = remove.automation_name(format!("Remove {name}")).on_click(context.message(set(without)));
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto, GridLength::Auto])
                .column_spacing(8.0)
                .children((text(&name), pick.grid_column(1), remove.grid_column(2)))
                .into()
        };
        let list = StackPanel::new()
            .spacing(6.0)
            .margin(Thickness::xy(0.0, 3.0))
            .children(rules.iter().enumerate().map(row).collect::<Vec<_>>());
        let mut all: Vec<View> = vec![ScrollViewer::new().max_height(220.0).content(list).into()];
        all.extend(look.failure.iter().map(|failure| bar(failure, InfoBarSeverity::Error)));
        let add = context.message(Message::AddAddress);
        let field = field("New address", "198.51.100.0/24", &self.address, context.callback(Message::Address));
        let add = Button::new().content("Add").key_accelerators(enter(&add)).on_click(add).grid_column(1);
        let foot = Grid::new().columns([GridLength::Star(1.0), GridLength::Auto]).column_spacing(8.0);
        all.push(foot.children((field, add)).into());
        StackPanel::new().spacing(12.0).min_width(320.0).children(all).into()
    }
}

/// A page's rows as they are put under each other, and how high they get.
struct Build<'a> {
    context: &'a ViewContext<Page>,
    views: Vec<View>,
    height: f64,
}

impl Build<'_> {
    fn add(&mut self, view: impl Into<View>, height: f64) {
        self.views.push(view.into());
        self.height += height + SPACE;
    }

    /// A name and its control on a card, as in Windows' settings.
    fn row(&mut self, name: impl Into<View>, control: impl Into<View>) {
        let side = |view: View| Border::new().vertical_alignment(VerticalAlignment::Center).content(view);
        let inside = Grid::new().columns([GridLength::Star(1.0), GridLength::Auto]).column_spacing(12.0);
        let inside = inside.children((side(name.into()), side(control.into()).grid_column(1)));
        self.card(Border::new().padding(Thickness::xy(16.0, 5.0)).content(inside), 48.0);
    }

    fn card(&mut self, inside: Border, height: f64) {
        let card = inside.background(ThemeBrush::CardBackground).border_brush(ThemeBrush::CardStroke);
        self.add(card.border_thickness(1.0).corner_radius(4.0).min_height(height), height);
    }

    fn title(&mut self, title: &str) {
        let title = text(title).font_weight(FontWeight::SEMI_BOLD).margin(Thickness::new(1.0, 14.0, 0.0, 3.0));
        self.add(title.automation_heading_level(AutomationHeadingLevel::Level2), 37.0);
    }

    /// The refusal and the problems.
    fn lines(&mut self, look: &Look, declined: Option<&str>) {
        for says in declined.into_iter().chain(look.failure.as_deref()) {
            self.add(bar(says, InfoBarSeverity::Error), 50.0);
        }
        for says in &look.lines {
            self.add(bar(says, InfoBarSeverity::Warning), 50.0);
        }
    }

    fn switch(&mut self, name: &str, on: bool, usable: bool, message: impl Fn(bool) -> Message + 'static) {
        let switch = switch(self.context, name, on, message).is_enabled(usable);
        self.row(greyed(name, usable), switch);
    }

    fn space(&mut self, controls: &Controls) {
        let tunnel = !controls.lan;
        let context = self.context;
        let item = |name: &str, picked| SelectorBarItem::new().text(name).is_selected(picked);
        // Without an exit there is only LAN to pick.
        let has_tunnel = tunnel || !controls.exits.is_empty();
        let items = has_tunnel.then(|| item("Tunnel", tunnel)).into_iter().chain([item("LAN", !tunnel)]);
        let mode =
            SelectorBar::new().automation_name("Mode").margin(AIR).items(items.map(View::from).collect::<Vec<_>>());
        self.row(
            text("Mode"),
            mode.on_selected_text_changed(context.callback(|name: Option<Rc<str>>| match name.as_deref() {
                Some("Tunnel") => Message::Act(Action::Mode(Mode::Tunnel)),
                Some("LAN") => Message::Act(Action::Mode(Mode::Lan)),
                _ => Message::Nothing,
            })),
        );

        let exits = controls.exits.clone();
        let picked = exits.iter().position(|exit| *exit == controls.exit);
        let other = if controls.exit.is_empty() { "None" } else { &controls.exit };
        let exit = pick("Exit", exits.iter().map(|exit| clean(exit)), picked, other);
        let exit = exit.is_enabled(tunnel && !exits.is_empty()).on_selection_changed(context.callback(
            move |index: Option<usize>| match index.and_then(|index| exits.get(index)) {
                Some(exit) => Message::Act(Action::Exit(exit.clone())),
                None => Message::Nothing,
            },
        ));
        self.row(greyed("Exit", tunnel), exit);

        self.title("Split tunnel");
        let picked = SPLIT_TUNNELS.iter().position(|(name, _)| *name == controls.split_tunnel);
        let split_tunnel = pick("Through the tunnel", SPLIT_TUNNELS.map(|(_, label)| label.to_owned()), picked, "");
        let split_tunnel =
            split_tunnel.is_enabled(tunnel).on_selection_changed(context.callback(|index: Option<usize>| {
                match index.and_then(|index| SPLIT_TUNNELS.get(index)) {
                    Some((name, _)) => Message::Act(Action::SplitTunnel(name)),
                    None => Message::Nothing,
                }
            }));
        self.row(greyed("Through the tunnel", tunnel), split_tunnel);
        self.row(greyed("Apps", false), greyed("Not yet", false));
        self.row(greyed("Sites", false), greyed("Not yet", false));
        let count = match controls.rules.len() {
            0 => "None".to_owned(),
            1 => "1 address".to_owned(),
            n => format!("{n} addresses"),
        };
        let addresses = Button::new().content(&*count).width(CONTROL).automation_name(format!("Addresses: {count}"));
        let addresses = addresses.is_enabled(tunnel).on_click(context.message(Message::OpenAddresses));
        self.row(greyed("Addresses", tunnel), addresses);

        if !controls.entry_nodes.is_empty() || !controls.devices.is_empty() {
            self.title("Connections");
        }
        for entry_node in &controls.entry_nodes {
            let name = if entry_node.name.is_empty() { &entry_node.node_id } else { &entry_node.name };
            self.row(linked(name, &entry_node.link), transports(context, entry_node, &clean(name)));
        }
        for device in &controls.devices {
            self.row(linked(&device.name, &Link::Up(device.link.clone())), Border::new());
        }

        self.title(THIS_MACHINE);
        // Off as they show in LAN, where neither applies.
        self.switch("Kill switch", controls.kill_switch && tunnel, tunnel, |on| Message::Act(Action::KillSwitch(on)));
        self.switch("Allow local network", controls.allow_local_network && tunnel, tunnel, |on| {
            Message::Act(Action::AllowLocalNetwork(on))
        });
        self.switch("Connect at start", controls.connect_on_boot, true, |on| Message::Act(Action::ConnectOnBoot(on)));
        let leave = Button::new().content(text(&format!("Leave {}…", controls.space)));
        let leave = leave.on_click(context.message(Message::Command(Command::Leave(controls.space_id.clone()))));
        self.add(leave.margin(Thickness::new(0.0, 14.0, 0.0, 0.0)), 46.0);
    }

    fn join(&mut self, form: &Form, has_link: bool, kill_switch: Option<bool>) {
        let context = self.context;
        self.kill_switch_now(kill_switch);
        if !has_link {
            let changed = context.callback(|link| Message::Form(Field::Link(link)));
            self.row(text("Join link"), field("Join link", "thinkpol://join/…", &form.link, changed).width(230.0));
        }
        let changed = context.callback(|name| Message::Form(Field::Name(name)));
        self.row(text("Name"), field("Name", "", &form.name, changed).width(230.0));
        self.switch("Reach other nodes", form.lan, true, |on| Message::Form(Field::Lan(on)));
        self.switch("Internet through the space", form.tunnel, true, |on| Message::Form(Field::Tunnel(on)));
        self.switch("Kill switch", form.kill_switch, form.tunnel, |on| Message::Form(Field::KillSwitch(on)));
        self.foot([("Join", Message::Join), ("Cancel", Message::Close)]);
    }

    fn joining(&mut self, join_code: &str, until: Option<SystemTime>, kill_switch: Option<bool>) {
        self.kill_switch_now(kill_switch);
        let digits = text(if join_code.is_empty() { "– – –" } else { join_code });
        let digits = digits.font_size(34.0).font_weight(FontWeight::SEMI_BOLD);
        let digits = digits.horizontal_alignment(HorizontalAlignment::Center);
        self.card(Border::new().content(digits), 72.0);
        self.row(text("Compare with"), text("whoever sent the join link").opacity(QUIET));
        self.row(text("Until"), text(&until.map(date).unwrap_or_default()).opacity(QUIET));
        self.foot([("Close", Message::Close), ("Stop joining", Message::Command(Command::StopJoin))]);
    }

    /// On without a space. In the form it is another one than what the member picks for it.
    fn kill_switch_now(&mut self, on: Option<bool>) {
        if let Some(on) = on {
            self.switch("Kill switch on this PC", on, true, |on| Message::Act(Action::KillSwitch(on)));
        }
    }

    /// The first is what Enter does.
    fn foot(&mut self, buttons: [(&str, Message); 2]) {
        let [(first, does), (second, other)] = buttons;
        let does = self.context.message(does);
        let wide = |button: Button| button.horizontal_alignment(HorizontalAlignment::Stretch);
        let first =
            Button::new().content(first).style(ButtonStyle::Accent).key_accelerators(enter(&does)).on_click(does);
        let second = Button::new().content(second).on_click(self.context.message(other));
        let foot = Grid::new().columns([GridLength::Star(1.0), GridLength::Star(1.0)]).column_spacing(8.0);
        let foot =
            foot.margin(Thickness::new(0.0, 14.0, 0.0, 0.0)).children((wide(first), wide(second).grid_column(1)));
        self.add(foot, 46.0);
    }
}

const QUIET: f64 = 0.7;
/// These controls end in some air of their own, which would put them out of line.
const AIR: Thickness = Thickness::new(0.0, 0.0, -12.0, 0.0);

/// The one way a string of the service's gets into the window.
fn text(text: &str) -> TextBlock {
    let block = TextBlock::new().text(clean(text)).vertical_alignment(VerticalAlignment::Center);
    block.text_trimming(TextTrimming::CharacterEllipsis)
}

fn greyed(name: &str, usable: bool) -> TextBlock {
    text(name).opacity(if usable { 1.0 } else { 0.4 })
}

fn bar(says: &str, severity: InfoBarSeverity) -> View {
    InfoBar::new().is_open(true).is_closable(false).severity(severity).message(clean(says)).into()
}

fn switch(context: &ViewContext<Page>, name: &str, on: bool, to: impl Fn(bool) -> Message + 'static) -> ToggleSwitch {
    let switch = ToggleSwitch::new().is_on(on).on_content("").off_content("").min_width(0.0).margin(AIR);
    switch.automation_name(name).on_toggled(context.callback(to))
}

/// `other` is what it says with none of them picked.
fn pick(name: &str, items: impl IntoIterator<Item = String>, picked: Option<usize>, other: &str) -> ComboBox {
    let pick = ComboBox::new().items_source(items).selected_index(picked).placeholder_text(clean(other));
    pick.width(CONTROL).automation_name(name)
}

fn field(name: &str, hint: &str, typed: &str, changed: Callback<Rc<str>>) -> TextBox {
    TextBox::new().text(typed).placeholder_text(hint).automation_name(name).on_text_changed(changed)
}

fn enter(does: &Callback<()>) -> KeyAccelerators {
    KeyAccelerators::new([KeyAccelerator::new(AcceleratorKey::Enter, AcceleratorModifiers::None, does.clone())])
}

/// A node's name over how its link does.
fn linked(name: &str, link: &Link) -> View {
    let (dot, opacity, says): (Brush, _, _) = match link {
        Link::Off => return text(name).into(),
        Link::Up(says) => (Color::rgb(0x2f, 0xb3, 0x44).into(), 1.0, says.as_str()),
        Link::Untold(says) => (ThemeBrush::PrimaryText.into(), QUIET, *says),
        Link::Down => (Color::rgb(0xe5, 0x48, 0x4d).into(), 1.0, "no answer"),
    };
    let dot =
        Ellipse::new().fill(dot).opacity(opacity).width(7.0).height(7.0).vertical_alignment(VerticalAlignment::Center);
    let link = StackPanel::new().orientation(Orientation::Horizontal).spacing(6.0);
    StackPanel::new().children((text(name), link.children((dot, text(says).font_size(12.0).opacity(QUIET))))).into()
}

/// What the member picks for an entry node. WinUI's own menu would close at each
/// click; these rows have its sizes and stay.
fn transports(context: &ViewContext<Page>, entry_node: &EntryNode, name: &str) -> View {
    let TransportChoice { off, order } = &entry_node.choice;
    let only = |off| TransportChoice { off, order: vec![] };
    let mut picks = vec![("Automatic".to_owned(), !off && order.is_empty(), None, true, only(false))];
    picks.extend(entry_node.transports.iter().map(|t| {
        let number = order.iter().position(|picked| *picked == t.transport).map(|i| i + 1);
        (clean(&t.transport), number.is_some(), number, !t.fallback_only, entry_node.ticked(&t.transport))
    }));
    picks.push(("Off".to_owned(), *off, None, true, only(true)));

    let last = picks.len() - 1;
    let refs: Vec<ElementRef<Button>> = picks.iter().map(|_| ElementRef::new()).collect();
    let usable: Rc<[_]> = refs.iter().zip(&picks).filter(|(_, pick)| pick.3).map(|(row, _)| row.clone()).collect();
    let mut at = 0;
    let mut rows: Vec<View> = vec![];
    for (i, (label, picked, number, enabled, choice)) in picks.into_iter().enumerate() {
        if i == 1 || i == last {
            let line = Border::new().height(1.0).background(ThemeBrush::PrimaryText).opacity(0.1);
            rows.push(line.margin(Thickness::xy(-4.0, 1.0)).into());
        }
        let mut says = label.clone();
        says.extend(number.map(|number| format!(", number {number}")));
        says.push_str(if picked { ", picked" } else { ", not picked" });
        let tick = FontIcon::new().glyph("\u{e73e}").font_size(12.0).opacity(if picked { 1.0 } else { 0.0 });
        let number = text(&number.map(|n| n.to_string()).unwrap_or_default()).font_size(12.0).opacity(QUIET);
        let inside = Grid::new().columns([GridLength::Pixel(28.0), GridLength::Star(1.0), GridLength::Auto]).children(
            (tick.horizontal_alignment(HorizontalAlignment::Left), text(&label).grid_column(1), number.grid_column(2)),
        );
        let (others, here) = (usable.clone(), at);
        at += usize::from(enabled);
        let arrows = RoutedCallback::new(move |event: KeyEventInfo| {
            let to = match event.key {
                VirtualKey::DOWN => here + 1,
                VirtualKey::UP => here + others.len() - 1,
                _ => return false,
            };
            others[to % others.len()].request_focus()
        });
        let row = Button::new().style(ButtonStyle::Subtle).content(inside).automation_name(says);
        let row = row.padding(Thickness::new(11.0, 4.0, 11.0, 5.0)).is_enabled(enabled);
        let row = row.horizontal_alignment(HorizontalAlignment::Stretch);
        let row = row.horizontal_content_alignment(HorizontalAlignment::Stretch).element_ref(&refs[i]);
        let picks = Message::Act(Action::Transports { node_id: entry_node.node_id.clone(), choice });
        let row = row.on_click(context.message(picks));
        rows.push(Border::new().on_preview_key_down(arrows).content(row).into());
    }
    let says = clean(&entry_node.choice_says());
    // As wide as the lists above it, whatever is picked: the rest is the arrow's.
    let button = DropDownButton::new().content(text(&says).width(CONTROL - 44.0));
    // A flyout keeps its content further from its edge than a menu does.
    let rows = StackPanel::new().spacing(4.0).width(CONTROL - 10.0).margin(Thickness::xy(-12.0, -11.0)).children(rows);
    let rows = Flyout::rich(rows).placement(FlyoutPlacement::BottomEdgeAlignedRight);
    button.width(CONTROL).automation_name(format!("Transports to {name}: {says}")).flyout_with(rows)
}

/// WinUI's menu has no quieter words beside a name, and its items no ticks here.
fn spaces_menu(context: &ViewContext<Page>, look: &Look) -> Menu {
    fn items(from: Vec<Item>, commands: &mut Vec<(Key, Command)>, keys: &mut u64) -> Vec<MenuItem> {
        let item = |item| {
            *keys += 1;
            let key = *keys;
            match item {
                Item::Pick { label, value, on, enabled, command } => {
                    commands.push((key.into(), command));
                    let tick = if on { "✓  " } else { "" };
                    let value = if value.is_empty() { String::new() } else { format!("  –  {value}") };
                    let says = format!("{tick}{}{value}", clean(&label));
                    Some(if enabled { MenuItem::item(key, says) } else { MenuItem::disabled(key, says) })
                }
                Item::Sub { label, picks, .. } => Some(MenuItem::submenu(key, label, items(picks, commands, keys))),
                Item::Separator => Some(MenuItem::separator(key)),
                _ => None,
            }
        };
        from.into_iter().filter_map(item).collect()
    }
    let mut commands = vec![];
    let items = items(menu::spaces(look), &mut commands, &mut 0);
    let picked = move |key: Key| {
        let command = commands.iter().find(|(its, _)| *its == key);
        command.map_or(Message::Nothing, |(_, command)| Message::Command(command.clone()))
    };
    Menu::new(items, context.callback(picked))
}

fn controls(look: &Look) -> Option<&Controls> {
    match &look.page {
        model::Page::Space(controls) => Some(controls),
        _ => None,
    }
}

/// Whether it would change what is shown: what is picked already can be picked again.
fn changes(look: &Look, action: &Action) -> bool {
    let Some(controls) = controls(look) else {
        return matches!((look.kill_switch, action), (Some(on), Action::KillSwitch(to)) if on != *to);
    };
    let tunnel = !controls.lan;
    match action {
        Action::Connect => !controls.on,
        Action::Disconnect => controls.on,
        Action::KillSwitch(on) => tunnel && controls.kill_switch != *on,
        Action::AllowLocalNetwork(on) => tunnel && controls.allow_local_network != *on,
        Action::ConnectOnBoot(on) => controls.connect_on_boot != *on,
        Action::SplitTunnel(name) => tunnel && controls.split_tunnel != *name,
        Action::Mode(mode) => controls.lan != (*mode == Mode::Lan),
        Action::Exit(exit) => tunnel && controls.exit != *exit,
        Action::Transports { node_id, choice } => {
            controls.entry_nodes.iter().any(|node| node.node_id == *node_id && node.choice != *choice)
        }
        Action::AddressRules(rules) => tunnel && controls.rules != *rules,
    }
}

/// Moves it up if its foot is under the taskbar.
fn keep_on_screen(window: *mut core::ffi::c_void) {
    // SAFETY: both structs may be zero, and the second has its size.
    unsafe {
        let (mut at, mut screen): (RECT, MONITORINFO) = std::mem::zeroed();
        screen.cbSize = size_of::<MONITORINFO>() as u32;
        GetWindowRect(window, &mut at);
        GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut screen);
        let over = at.bottom - screen.rcWork.bottom;
        if over > 0 && IsIconic(window) == 0 {
            let top = (at.top - over).max(screen.rcWork.top);
            SetWindowPos(window, std::ptr::null_mut(), at.left, top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

fn bring_forward(window: *mut core::ffi::c_void) {
    unsafe {
        for (which, size) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
            SendMessageW(window, WM_SETICON, which as usize, super::app_icon(size) as isize);
        }
        if IsIconic(window) != 0 {
            ShowWindow(window, SW_RESTORE);
        }
        SetForegroundWindow(window);
    }
}

/// As high as the window may get on this screen.
fn highest() -> f64 {
    unsafe {
        let mut area: RECT = std::mem::zeroed();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut area).cast(), 0);
        let scale = f64::from(GetDpiForSystem()) / 96.0;
        // The frame's edges, and some air.
        (f64::from(area.bottom - area.top) / scale - 24.0).max(320.0)
    }
}

/// The day and the time, as the member has them set.
fn date(at: SystemTime) -> String {
    let since = at.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    // Windows counts tenths of a microsecond from 1601.
    let ticks = since.as_nanos() as u64 / 100 + 116_444_736_000_000_000;
    let ticks = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut day, mut time) = ([0; 80], [0; 80]);
    // SAFETY: each call writes at most what it is given.
    let (days, times) = unsafe {
        let (mut utc, mut local): (SYSTEMTIME, SYSTEMTIME) = std::mem::zeroed();
        FileTimeToSystemTime(&ticks, &mut utc);
        SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local);
        let null = std::ptr::null;
        (
            GetDateFormatEx(null(), DATE_SHORTDATE, &local, null(), day.as_mut_ptr(), 80, null()),
            GetTimeFormatEx(null(), TIME_NOSECONDS, &local, null(), time.as_mut_ptr(), 80),
        )
    };
    let text = |of: &[u16], n: i32| String::from_utf16_lossy(&of[..(n as usize).saturating_sub(1)]);
    format!("{}, {}", text(&day, days), text(&time, times))
}

/// What the machine calls itself, "" if it doesn't.
fn host_name() -> String {
    let (mut name, mut n) = ([0; 256], 256);
    let got = unsafe { GetComputerNameExW(ComputerNamePhysicalDnsHostname, name.as_mut_ptr(), &mut n) };
    if got == 0 { String::new() } else { String::from_utf16_lossy(&name[..n as usize]) }
}
