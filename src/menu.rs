//! The menu bar icon and its menu. Everything here runs on the main thread.

use tray_icon::menu::{CheckMenuItem, Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{TrayIcon, TrayIconBuilder};

use crate::service::{Action, Icon, View};

const SPLIT_TUNNELS: [(&str, &str); 3] =
    [("space", "Space's rules"), ("off", "Off"), ("domestic-direct", "Domestic direct")];

pub struct Tray {
    icon: TrayIcon,
    menu: Menu,
    headline: MenuItem,
    /// Between the headline and the first separator: the last action's
    /// failure, then the problems.
    lines: Vec<MenuItem>,
    connect: MenuItem,
    kill_switch: CheckMenuItem,
    allow_lan: CheckMenuItem,
    connect_on_boot: CheckMenuItem,
    split_tunnel: Submenu,
    split_tunnels: Vec<CheckMenuItem>,
    quit: MenuItem,
    watch_only: bool,
    view: View,
    /// An action is on its way: no other is taken.
    busy: bool,
    failure: Option<String>,
}

pub enum Chosen {
    Quit,
    Action(Action),
}

impl Tray {
    pub fn new(watch_only: bool) -> Result<Tray, Box<dyn std::error::Error>> {
        let headline = MenuItem::new("", false, None);
        let connect = MenuItem::new("Connect", false, None);
        let kill_switch = CheckMenuItem::new("Kill switch", false, false, None);
        let allow_lan = CheckMenuItem::new("Allow LAN", false, false, None);
        let connect_on_boot = CheckMenuItem::new("Connect on boot", false, false, None);
        let split_tunnel = Submenu::new("Split tunnel", false);
        let split_tunnels: Vec<_> =
            SPLIT_TUNNELS.iter().map(|(_, label)| CheckMenuItem::new(label, true, false, None)).collect();
        for item in &split_tunnels {
            split_tunnel.append(item)?;
        }
        let quit = MenuItem::new("Quit", true, None);
        let menu = Menu::with_items(&[
            &headline,
            &PredefinedMenuItem::separator(),
            &connect,
            &kill_switch,
            &allow_lan,
            &connect_on_boot,
            &split_tunnel,
            &PredefinedMenuItem::separator(),
            &quit,
        ])?;
        let icon = TrayIconBuilder::new().with_menu(Box::new(menu.clone())).build()?;
        let mut tray = Tray {
            icon,
            menu,
            headline,
            lines: vec![],
            connect,
            kill_switch,
            allow_lan,
            connect_on_boot,
            split_tunnel,
            split_tunnels,
            quit,
            watch_only,
            view: View { headline: "Looking for the service".into(), ..View::default() },
            busy: false,
            failure: None,
        };
        tray.render();
        Ok(tray)
    }

    pub fn show(&mut self, view: View) {
        if view != self.view {
            self.view = view;
            self.render();
        }
    }

    /// The end of the action that choose started.
    pub fn done(&mut self, result: Result<View, String>) {
        self.busy = false;
        match result {
            Ok(view) => self.view = view,
            Err(failure) => self.failure = Some(failure),
        }
        self.render();
    }

    pub fn choose(&mut self, id: &MenuId) -> Option<Chosen> {
        if id == self.quit.id() {
            return Some(Chosen::Quit);
        }
        let action = self.action(id);
        if action.is_some() {
            self.busy = true;
            self.failure = None;
        }
        // Undoes the check mark a click sets by itself: marks show what the
        // service says.
        self.render();
        action.map(Chosen::Action)
    }

    fn action(&self, id: &MenuId) -> Option<Action> {
        let now = self.view.controls.as_ref().filter(|_| !self.busy && !self.watch_only)?;
        if id == self.connect.id() {
            return Some(if now.wanted_up { Action::Disconnect } else { Action::Connect });
        }
        if id == self.kill_switch.id() {
            return Some(Action::KillSwitch(!now.kill_switch));
        }
        if id == self.allow_lan.id() {
            return Some(Action::AllowLan(!now.allow_lan));
        }
        if id == self.connect_on_boot.id() {
            return Some(Action::ConnectOnBoot(!now.connect_on_boot));
        }
        let split = self.split_tunnels.iter().position(|item| id == item.id())?;
        Some(Action::SplitTunnel(SPLIT_TUNNELS[split].0))
    }

    fn render(&mut self) {
        let view = &self.view;
        self.headline.set_text(literal(&view.headline));

        let texts: Vec<_> = self.failure.iter().chain(&view.problems).map(|t| literal(t)).collect();
        while self.lines.len() > texts.len() {
            let _ = self.menu.remove(&self.lines.pop().expect("longer than texts"));
        }
        for (i, text) in texts.iter().enumerate() {
            if let Some(line) = self.lines.get(i) {
                line.set_text(text);
            } else {
                let line = MenuItem::new(text, false, None);
                let _ = self.menu.insert(&line, 1 + i);
                self.lines.push(line);
            }
        }

        let controls = view.controls.as_ref();
        let enabled = controls.is_some() && !self.busy && !self.watch_only;
        self.connect.set_enabled(enabled);
        self.connect.set_text(if controls.is_some_and(|c| c.wanted_up) { "Disconnect" } else { "Connect" });
        self.kill_switch.set_enabled(enabled && controls.is_some_and(|c| c.kill_switch_available));
        self.kill_switch.set_checked(controls.is_some_and(|c| c.kill_switch));
        self.kill_switch.set_text(match controls.map(|c| c.kill_switch_note.as_str()) {
            None | Some("") => "Kill switch".to_owned(),
            Some(note) => literal(&format!("Kill switch: {note}")),
        });
        self.allow_lan.set_enabled(enabled);
        self.allow_lan.set_checked(controls.is_some_and(|c| c.allow_lan));
        self.connect_on_boot.set_enabled(enabled);
        self.connect_on_boot.set_checked(controls.is_some_and(|c| c.connect_on_boot));
        self.split_tunnel.set_enabled(controls.is_some());
        for (item, (name, _)) in self.split_tunnels.iter().zip(SPLIT_TUNNELS) {
            item.set_enabled(enabled);
            item.set_checked(controls.is_some_and(|c| c.split_tunnel == name));
        }

        let exposed = controls.is_some_and(|c| c.exposed);
        let image = tray_icon::Icon::from_rgba_with_scale(pixels(view.icon, exposed), SIDE, SIDE, 2.0);
        // A template follows the menu bar, light or dark; a coloured icon can't be one.
        let _ = match (image, exposed) {
            (Ok(image), true) => self.icon.set_icon(Some(image)),
            (Ok(image), false) => self.icon.set_icon_templated(Some(image)),
            (Err(_), _) => Ok(()),
        };
        // An action's failure would otherwise wait for the menu to be opened again.
        self.icon.set_title(self.failure.as_ref().map(|_| "!"));
        let _ = self.icon.set_tooltip(Some(&view.headline));
    }
}

/// muda takes "&" for a mnemonic's mark.
fn literal(text: &str) -> String {
    text.replace('&', "&&")
}

const SIDE: u32 = 36;

/// A disc when up, a ring when down, a ring struck through when unknown;
/// orange while the kill switch is off.
fn pixels(icon: Icon, exposed: bool) -> Vec<u8> {
    let [r, g, b] = if exposed { [0xf0, 0x6a, 0x00] } else { [0, 0, 0] };
    let centre = (SIDE - 1) as f32 / 2.0;
    let mut rgba = Vec::with_capacity((SIDE * SIDE * 4) as usize);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let (dx, dy) = (x as f32 - centre, y as f32 - centre);
            let distance = dx.hypot(dy);
            // How far inside the shape, in pixels: its edge is one pixel soft.
            let ring = 2.0 - (distance - 12.0).abs();
            let inside = match icon {
                Icon::Up => 14.0 - distance,
                Icon::Down => ring,
                Icon::Unknown => ring.max((2.0 - (dx + dy).abs() / 2f32.sqrt()).min(14.0 - distance)),
            };
            rgba.extend([r, g, b, ((inside + 0.5).clamp(0.0, 1.0) * 255.0) as u8]);
        }
    }
    rgba
}
