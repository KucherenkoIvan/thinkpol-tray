//! What the menu holds, for the systems' own menus to show.

use crate::model::{Controls, Look, Offer, Page, Space};
use crate::service::Action;

/// The split tunnels by the service's names, and as the app calls them.
pub const SPLIT_TUNNELS: [(&str, &str); 3] =
    [("space", "Space’s rules"), ("off", "Everything"), ("domestic-direct", "All but domestic")];

pub const ALLOW: &str = "Allow this user";
pub const REPORT: &str = "Save report";

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Title(String),
    /// What the state is; bad when it is a trouble.
    Says {
        text: String,
        bad: bool,
    },
    Line(String),
    Separator,
    Pick {
        label: String,
        /// Quieter, beside the label.
        value: &'static str,
        on: bool,
        enabled: bool,
        command: Command,
    },
    Sub {
        label: &'static str,
        value: &'static str,
        picks: Vec<Item>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Act(Action),
    Window,
    Allow,
    Install(Offer),
    StopJoin,
    /// The spaces are told by their ids.
    Activate(String),
    Leave(String),
    Report,
    Quit,
}

pub fn items(look: &Look) -> Vec<Item> {
    let mut items = vec![Item::Title(look.title.clone())];
    if !look.says.is_empty() {
        items.push(Item::Says { text: look.says.clone(), bad: look.tint == crate::model::Tint::Red });
    }
    items.extend(look.failure.iter().chain(&look.lines).cloned().map(Item::Line));
    items.push(Item::Separator);
    if let Some(offer) = look.offer {
        items.extend([pick(offer.label(), Command::Install(offer)), Item::Separator]);
    }
    if !look.spaces.is_empty() {
        items.extend(look.spaces.iter().map(space));
        items.push(Item::Separator);
    }
    if let Some(on) = look.kill_switch {
        items.push(act("Kill switch", on, Action::KillSwitch(!on)));
    }
    match &look.page {
        Page::Nothing => {}
        Page::NotAllowed => items.extend([pick(ALLOW, Command::Allow), Item::Separator]),
        Page::Space(controls) => settings(controls, &mut items),
        Page::Join { .. } => items.extend([pick("Join…", Command::Window), Item::Separator]),
        Page::Joining { .. } => {
            items.push(pick("Show join code…", Command::Window));
            items.push(pick("Stop joining", Command::StopJoin));
            items.push(Item::Separator);
        }
    }
    items.extend([pick("Open thinkpol…", Command::Window), pick(REPORT, Command::Report)]);
    items.extend([Item::Separator, pick("Quit thinkpol", Command::Quit)]);
    items
}

/// What the space's name opens in the window. The active one is left by the row that the
/// window has for it.
pub fn spaces(look: &Look) -> Vec<Item> {
    let leave = |s: &Space| pick(&format!("{}…", s.name), Command::Leave(s.id.clone()));
    let picks = look.spaces.iter().filter(|s| !s.active).map(leave).collect();
    let mut items: Vec<Item> = look.spaces.iter().map(space).collect();
    items.extend([Item::Separator, Item::Sub { label: "Leave", value: "", picks }]);
    items
}

fn space(space: &Space) -> Item {
    Item::Pick {
        label: space.name.clone(),
        value: space.says,
        on: space.active,
        enabled: !space.unreadable,
        command: Command::Activate(space.id.clone()),
    }
}

fn settings(controls: &Controls, items: &mut Vec<Item>) {
    items.push(match controls.on {
        true => act("Disconnect", false, Action::Disconnect),
        false => act("Connect", false, Action::Connect),
    });
    items.push(Item::Separator);
    if !controls.lan {
        let picked = |name| controls.split_tunnel == name;
        items.push(Item::Sub {
            label: "Through the tunnel",
            value: SPLIT_TUNNELS.iter().find(|(name, _)| picked(*name)).map_or("", |(_, label)| label),
            picks: SPLIT_TUNNELS.map(|(name, label)| act(label, picked(name), Action::SplitTunnel(name))).into(),
        });
        items.push(act("Kill switch", controls.kill_switch, Action::KillSwitch(!controls.kill_switch)));
        items.push(act(
            "Allow local network",
            controls.allow_local_network,
            Action::AllowLocalNetwork(!controls.allow_local_network),
        ));
    }
    let boot = controls.connect_on_boot;
    items.extend([act("Connect at start", boot, Action::ConnectOnBoot(!boot)), Item::Separator]);
}

fn act(label: &str, on: bool, action: Action) -> Item {
    Item::Pick { label: label.into(), value: "", on, enabled: true, command: Command::Act(action) }
}

fn pick(label: &str, command: Command) -> Item {
    Item::Pick { label: label.into(), value: "", on: false, enabled: true, command }
}
