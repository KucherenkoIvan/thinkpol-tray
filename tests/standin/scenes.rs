//! The states of the design, by the mock-up's names and a few it lacks.

use std::time::{Duration, SystemTime};

use super::State;
use crate::service::api::{
    AddressAction, AddressRule, ConnectionState, DataPlane, EntryNode, EntryNodeTransport, Exit, Health, HealthLevel,
    JoinState, KillSwitch, Link, Mode, Neighbor, NeighborState, Peer, Reach, Status, TransportChoice,
};

/// Also: "stopped" and "not starting", which only a start socket plays, and
/// "not installed", which nothing does.
pub const SCENES: [&str; 30] = [
    "connected",
    "disconnected",
    "connecting",
    "no answer",
    "lan",
    "kill switch off",
    "no space",
    "reaching",
    "waiting",
    "approved",
    "declined",
    "used",
    "ended",
    "problems",
    "exit node silent",
    "transport silent",
    "transports picked",
    "device linked",
    "no exit",
    "no exit in use",
    "retrying",
    "removed",
    "at rest",
    "links",
    "two spaces",
    "spaces alike",
    "between spaces",
    "joining another",
    "server",
    "not in group",
];

pub fn scene(name: &str) -> Option<State> {
    let mut state = State { status: connected(), connects_in: Duration::from_millis(1300), ..State::default() };
    let status = &mut state.status;
    let kill_switch = status.kill_switch.as_mut()?;
    match name {
        "connected" => {}
        "disconnected" => status.connection = ConnectionState::Stopped.into(),
        "connecting" => status.connection = ConnectionState::Starting.into(),
        "no answer" => silent(status),
        "lan" => status.mode = Mode::Lan.into(),
        "kill switch off" => kill_switch.on = false,
        "no space" => *status = no_space(),
        "reaching" | "waiting" | "approved" | "declined" | "used" | "ended" => {
            *status = no_space();
            state.joining(match name {
                "reaching" => JoinState::Connecting,
                "waiting" => JoinState::Waiting,
                "approved" => JoinState::Approved,
                "declined" => JoinState::Declined,
                "used" => JoinState::Used,
                _ => JoinState::Ended,
            });
        }
        "problems" => {
            status.health = Some(Health {
                level: HealthLevel::Degraded.into(),
                problems: vec!["dns_not_protected".into(), "split_tunnel_incomplete".into(), "a_new_one".into()],
                dns_causes: vec!["DNS set by hand on \"Wi-Fi\"".into()],
                ..Default::default()
            });
        }
        "exit node silent" => down(status, "exit_node_no_handshake"),
        "transport silent" => {
            status.entry_nodes[0].choice =
                Some(TransportChoice { order: vec!["reality".into()], ..Default::default() });
            status.data_plane.get_or_insert_default().neighbors[0].state = NeighborState::Down.into();
            status.reach.get_or_insert_default().entry_nodes_up = 1;
        }
        "transports picked" => {
            let order = ["udp", "quic", "reality"].map(String::from).into();
            status.entry_nodes[0].choice = Some(TransportChoice { order, ..Default::default() });
            status.entry_nodes[1].choice = Some(TransportChoice { off: true, ..Default::default() });
            let neighbors = &mut status.data_plane.get_or_insert_default().neighbors;
            neighbors.truncate(1);
            neighbors[0].links[0].transport = "udp".into();
            status.reach = Some(Reach { entry_nodes: 1, entry_nodes_up: 1, ..Default::default() });
        }
        "device linked" => {
            let data_plane = status.data_plane.get_or_insert_default();
            data_plane.neighbors.push(neighbor("c3", "p2p", 7));
            let peer = |id: &str, name: &str| Peer { node_id: id.into(), name: name.into(), ..Default::default() };
            data_plane.peers = vec![peer("d4", "phone"), peer("c3", "old-laptop")];
        }
        "no exit in use" => status.exit.clear(),
        "no exit" => {
            status.exits.clear();
            status.exit.clear();
            status.mode = Mode::Lan.into();
        }
        "retrying" => {
            status.connection = ConnectionState::Retrying.into();
            down(status, "retrying");
        }
        "removed" => {
            status.connection = ConnectionState::Removed.into();
            down(status, "removed_from_space");
        }
        "at rest" => {
            for neighbor in &mut status.data_plane.get_or_insert_default().neighbors {
                neighbor.state = NeighborState::Suspended.into();
            }
        }
        // One in each state but up.
        "links" => {
            let node = |name: &str| EntryNode { node_id: name.into(), name: name.into(), ..Default::default() };
            let mut neighbors = vec![];
            for (name, state) in [
                ("one that rests", NeighborState::Suspended),
                ("one being dialed", NeighborState::Connecting),
                ("one never used", NeighborState::NeverUsed),
                ("one that failed", NeighborState::Down),
            ] {
                neighbors.push(Neighbor { node_id: name.into(), state: state.into(), ..Default::default() });
            }
            status.entry_nodes = neighbors.iter().map(|n| node(&n.node_id)).collect();
            status.data_plane.get_or_insert_default().neighbors = neighbors;
        }
        "two spaces" => state.others = vec![other("0b", "office", Mode::Lan)],
        "spaces alike" => {
            state.others =
                vec![other("0b", "home", Mode::Lan), other("0c", "", Mode::Tunnel), other("0d", "", Mode::Unspecified)]
        }
        "between spaces" | "joining another" => {
            state.others = vec![connected(), other("0b", "office", Mode::Lan)];
            *status = no_space();
            status.kill_switch = connected().kill_switch;
            if name == "joining another" {
                state.joining(JoinState::Waiting);
            }
        }
        "server" => {
            *status = Status {
                isolation: "container".into(),
                connection: ConnectionState::Serving.into(),
                ..Default::default()
            }
        }
        "not in group" => state.closed = true,
        _ => return None,
    }
    state.list();
    Some(state)
}

/// A space's, by its first byte.
pub fn id(first: &str) -> String {
    format!("{first}{}", "5e".repeat(15))
}

fn other(first: &str, name: &str, mode: Mode) -> Status {
    Status { space_id: id(first), space_name: name.into(), mode: mode.into(), ..connected() }
}

pub fn connected() -> Status {
    let transports = |names: &[(&str, bool)]| {
        let transport = |(name, fallback_only): &(&str, bool)| EntryNodeTransport {
            transport: (*name).into(),
            fallback_only: *fallback_only,
        };
        names.iter().map(transport).collect()
    };
    let entry_node = |id: &str, name: &str, names| EntryNode {
        node_id: id.into(),
        name: name.into(),
        transports: transports(names),
        ..Default::default()
    };
    Status {
        connection: ConnectionState::Running.into(),
        agent_version: "v0.4.0".into(),
        space_id: id("0a"),
        space_name: "home".into(),
        mode: Mode::Tunnel.into(),
        split_tunnel: "space".into(),
        kill_switch: Some(KillSwitch {
            on: true,
            enforced: true,
            active: true,
            allow_local_network: true,
            ..Default::default()
        }),
        connect_on_boot: true,
        sources: [("connect_on_boot".into(), "member".into())].into(),
        exits: ["relay-home", "relay-2"].map(|name| Exit { name: name.into() }).into(),
        exit: "relay-home".into(),
        address_rules: vec![AddressRule {
            prefix: "203.0.113.0/24".into(),
            action: AddressAction::Direct.into(),
            ..Default::default()
        }],
        entry_nodes: vec![
            entry_node("a1", "relay-home", &[("reality", false), ("udp", false), ("quic", false)]),
            entry_node("b2", "relay-2", &[("reality", false), ("udp", true)]),
        ],
        reach: Some(Reach { entry_nodes: 2, entry_nodes_up: 2, ..Default::default() }),
        data_plane: Some(DataPlane {
            neighbors: vec![neighbor("a1", "reality", 14), neighbor("b2", "reality", 48)],
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn neighbor(id: &str, transport: &str, ms: u64) -> Neighbor {
    Neighbor {
        node_id: id.into(),
        state: NeighborState::Up.into(),
        rtt: Duration::from_millis(ms).try_into().ok(),
        links: vec![Link { transport: transport.into(), active: true, up: true, ..Default::default() }],
        ..Default::default()
    }
}

pub fn no_space() -> Status {
    let mut status = Status {
        mode: Mode::Tunnel.into(),
        connection: ConnectionState::Stopped.into(),
        agent_version: "v0.4.0".into(),
        ..Default::default()
    };
    down(&mut status, "no_space");
    status
}

/// Nothing answers any more.
pub fn silent(status: &mut Status) {
    down(status, "no_link_up");
    status.reach.get_or_insert_default().entry_nodes_up = 0;
    for neighbor in &mut status.data_plane.get_or_insert_default().neighbors {
        neighbor.state = NeighborState::Down.into();
    }
}

fn down(status: &mut Status, problem: &str) {
    let health = Health { level: HealthLevel::Down.into(), problems: vec![problem.into()], ..Default::default() };
    status.health = Some(health);
}

pub fn join_code_and_end() -> (String, Option<prost_types::Timestamp>) {
    ("417 702".into(), Some((SystemTime::now() + Duration::from_secs(7 * 24 * 60 * 60)).into()))
}
