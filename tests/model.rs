//! What the app shows and says for what the service answers.

mod standin;

use std::time::{Duration, SystemTime, UNIX_EPOCH};
use thinkpol_tray::{menu, model, service};

use menu::{Command, Item, items};
use model::{
    Answer, Bundled, Controls, Eye, Going, Link, Look, Model, Motion, Notice, Offer, Page, Tint, answer, clean,
    machine_name, motion,
};
use service::api::{
    self, ConnectionState, HealthLevel, JoinFailure, JoinState, Mode, NeighborState, Status, TransportChoice,
};
use service::{Action, Failure};
use standin::scenes::{SCENES, connected, id, no_space, scene, silent};

/// Seconds after some moment.
fn at(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_000_000_000 + seconds)
}

fn hearing(status: &Status) -> Model {
    let mut model = Model::new(Some(at(0)));
    model.heard(Ok(status.clone()), at(0));
    model
}

fn look(status: &Status) -> Look {
    hearing(status).look()
}

fn controls(look: &Look) -> &Controls {
    match &look.page {
        Page::Space(controls) => controls,
        other => panic!("no controls, but {other:?}"),
    }
}

fn progress(state: JoinState) -> api::JoinProgress {
    api::JoinProgress { state: state.into(), join_code: "417 702".into(), ..Default::default() }
}

#[test]
fn every_scene_has_its_eye() {
    use Eye::*;
    use Tint::*;
    let eyes = [
        ("connected", Open, Plain),
        ("disconnected", Shut, Plain),
        ("connecting", Busy, Plain),
        ("no answer", Alarm, Red),
        ("lan", Open, Plain),
        ("kill switch off", Open, Orange),
        ("no space", Shut, Plain),
        ("reaching", Wait, Plain),
        ("waiting", Wait, Plain),
        ("approved", Busy, Plain),
        ("declined", Shut, Plain),
        ("used", Shut, Plain),
        ("ended", Shut, Plain),
        ("problems", Open, Plain),
        ("exit node silent", Alarm, Red),
        ("transport silent", Open, Plain),
        ("transports picked", Open, Plain),
        ("device linked", Open, Plain),
        ("no exit", Open, Plain),
        ("no exit in use", Open, Plain),
        ("retrying", Alarm, Red),
        ("removed", Shut, Plain),
        ("at rest", Open, Plain),
        ("links", Open, Plain),
        ("two spaces", Open, Plain),
        ("spaces alike", Open, Plain),
        ("between spaces", Shut, Plain),
        ("joining another", Wait, Plain),
        ("server", Open, Plain),
    ];
    // The one left out isn't a status.
    assert_eq!(eyes.len(), SCENES.len() - 1);
    for (name, eye, tint) in eyes {
        let state = scene(name).unwrap();
        let mut model = hearing(&state.status);
        if let Some(join) = state.join {
            model.joining(join);
        }
        assert_eq!((model.look().eye, model.look().tint), (eye, tint), "{name}");
    }
}

#[test]
fn a_kill_switch_on_but_not_in_place_is_orange() {
    let mut status = connected();
    status.kill_switch.as_mut().unwrap().enforced = false;
    let shown = look(&status);
    assert_eq!((shown.tint, shown.lines), (Tint::Orange, vec!["Kill switch not in place".to_owned()]));
    status.kill_switch = None;
    assert_eq!(look(&status).tint, Tint::Orange);
    // In LAN there is none to be off, and red wins.
    status.mode = Mode::Lan.into();
    assert_eq!(look(&status).tint, Tint::Plain);
    status.mode = Mode::Tunnel.into();
    silent(&mut status);
    assert_eq!(look(&status).tint, Tint::Red);
}

/// It stays over a restart, and without a space nothing else would turn it off.
#[test]
fn a_kill_switch_on_without_a_space_can_be_turned_off() {
    let off = Command::Act(Action::KillSwitch(false));
    let offers = |model: &Model| {
        let look = model.look();
        let picks = items(&look);
        (look.kill_switch, picks.iter().any(|item| matches!(item, Item::Pick { command, .. } if *command == off)))
    };
    assert_eq!(offers(&hearing(&no_space())), (None, false));
    let mut status = no_space();
    status.kill_switch.get_or_insert_default().on = true;
    let mut model = hearing(&status);
    assert_eq!(offers(&model), (Some(true), true));
    model.begin(Action::KillSwitch(false));
    assert_eq!(offers(&model), (Some(false), false), "a click stands until it is answered");
    assert_eq!(hearing(&connected()).look().kill_switch, None, "in a space it is with the rest");
}

/// The service holds it there too, and only the status says that it couldn't.
#[test]
fn a_kill_switch_not_as_meant_without_a_space_is_said_to_be() {
    let with = |on, enforced, error: &str| {
        let kill_switch = api::KillSwitch { on, enforced, error: error.into(), ..Default::default() };
        let look = look(&Status { kill_switch: Some(kill_switch), ..no_space() });
        (look.tint, look.lines)
    };
    assert_eq!(with(true, true, ""), (Tint::Plain, vec![]));
    assert_eq!(with(true, false, "apply_failed"), (Tint::Orange, vec!["Kill switch not in place".into()]));
    assert_eq!(with(false, false, "remove_failed"), (Tint::Plain, vec!["Kill switch still in place".into()]));
    assert_eq!(with(false, false, "unsupported"), (Tint::Plain, vec![]));
}

#[test]
fn a_kill_switch_that_stays_after_it_was_turned_off_is_said_to() {
    let mut status = connected();
    *status.kill_switch.as_mut().unwrap() = api::KillSwitch { error: "remove_failed".into(), ..Default::default() };
    status.health = Some(api::Health {
        level: HealthLevel::Degraded.into(),
        problems: vec!["kill_switch_not_enforced".into()],
        ..Default::default()
    });
    assert_eq!(look(&status).lines, ["Kill switch still in place"]);
}

#[test]
fn a_split_tunnel_the_space_cant_do_is_never_open() {
    let mut status = connected();
    status.health = Some(api::Health {
        level: HealthLevel::Degraded.into(),
        problems: vec!["dns_not_protected".into(), "split_tunnel_unavailable".into()],
        ..Default::default()
    });
    let look = look(&status);
    assert_eq!((look.eye, look.says.as_str()), (Eye::Alarm, "The space can’t do this split tunnel"));
    assert_eq!(look.lines, ["DNS may go around the tunnel"]);
}

#[test]
fn a_joined_machine_waits_for_the_service_to_start_in_the_space() {
    let mut model = hearing(&no_space());
    model.joining(progress(JoinState::Approved));
    model.heard(Err(Failure::Stopped), at(1));
    model.heard(Err(Failure::Stopped), at(3));
    assert_eq!((model.look().eye, model.look().title.as_str()), (Eye::Busy, "Approved"));
    model.heard(Err(Failure::Stopped), at(30));
    assert_eq!(model.look().says, "Not running");
}

#[test]
fn a_servers_eye_is_open_only_while_it_serves() {
    let mut status = scene("server").unwrap().status;
    assert_eq!(look(&status).eye, Eye::Open);
    status.health = Some(api::Health { level: HealthLevel::Down.into(), ..Default::default() });
    assert_eq!(look(&status).eye, Eye::Shut);
}

#[test]
fn up_but_down_for_the_service_is_never_open() {
    let mut status = connected();
    for problem in ["route_table_not_enforced", "exit_node_no_handshake", "something_new"] {
        let health =
            api::Health { level: HealthLevel::Down.into(), problems: vec![problem.into()], ..Default::default() };
        status.health = Some(health);
        let look = look(&status);
        assert_eq!(look.eye, Eye::Alarm, "{problem}");
        assert!(!look.says.starts_with("Internet") && look.lines.is_empty(), "{look:?}");
    }
}

#[test]
fn a_tunnel_just_up_connects_until_a_server_had_its_time_to_answer() {
    let mut silence = connected();
    silent(&mut silence);
    let starting = Status { connection: ConnectionState::Starting.into(), ..connected() };

    let mut model = hearing(&starting);
    model.heard(Ok(silence.clone()), at(1));
    assert_eq!(model.look().eye, Eye::Busy);
    model.heard(Ok(silence.clone()), at(12));
    assert_eq!(model.look().eye, Eye::Alarm);
    // One that was up when the app was opened, or answered before, had it.
    assert_eq!(look(&silence).eye, Eye::Alarm);
    let mut model = hearing(&connected());
    model.heard(Ok(silence), at(1));
    assert_eq!(model.look().eye, Eye::Alarm);
}

fn refused(code: &str, name: &str, value: &str) -> Failure {
    Failure::Refused(code.into(), [(name.into(), value.into())].into())
}

#[test]
fn a_click_shows_until_the_service_says_what_became_of_it() {
    let mut model = hearing(&connected());
    let id = model.begin(Action::KillSwitch(false));
    assert!(!controls(&model.look()).kill_switch);
    // The colour is only what the service says.
    assert_eq!(model.look().tint, Tint::Plain);
    // An older status in between doesn't flip it.
    model.heard(Ok(connected()), at(1));
    assert!(!controls(&model.look()).kill_switch);

    model.done(id, Err(refused("kill_switch_not_enforced", "reason", "apply_failed")), at(2));
    assert_eq!(model.look().failure.as_deref(), Some("Kill switch not in place"));
    // Kept or not is for the next status to say.
    assert!(!controls(&model.look()).kill_switch);
    model.heard(Ok(connected()), at(2));
    assert!(controls(&model.look()).kill_switch);
    assert_eq!(model.look().failure.as_deref(), Some("Kill switch not in place"));

    let mut off = connected();
    off.kill_switch.as_mut().unwrap().on = false;
    let id = model.begin(Action::KillSwitch(false));
    assert_eq!(model.look().failure, None);
    model.done(id, Ok(off), at(3));
    assert!(!controls(&model.look()).kill_switch);
    assert_eq!(model.look().tint, Tint::Orange);
}

#[test]
fn lan_has_the_kill_switch_as_it_is_set() {
    for on in [true, false] {
        let mut lan = Status { mode: Mode::Lan.into(), ..connected() };
        let kill_switch = lan.kill_switch.as_mut().unwrap();
        (kill_switch.on, kill_switch.active, kill_switch.allow_local_network) = (on, false, !on);
        let mut model = hearing(&lan);
        let look = model.look();
        assert_eq!((controls(&look).kill_switch, controls(&look).allow_local_network), (on, !on));
        assert_eq!((look.tint, look.lines, model.notices(at(0))), (Tint::Plain, vec![], vec![]));
        model.begin(Action::KillSwitch(!on));
        assert_eq!(controls(&model.look()).kill_switch, !on);
    }
}

#[test]
fn links_show_how_they_do_only_while_connected() {
    let links =
        |status: &Status| controls(&look(status)).entry_nodes.iter().map(|r| r.link.clone()).collect::<Vec<_>>();
    let mut status = connected();
    status.data_plane.as_mut().unwrap().neighbors[1].state = NeighborState::Down.into();
    assert_eq!(links(&status), [Link::Up("reality, 14 ms".into()), Link::Down]);
    status.data_plane.as_mut().unwrap().neighbors[0].rtt = None;
    status.data_plane.as_mut().unwrap().neighbors.pop();
    assert_eq!(links(&status), [Link::Up("reality".into()), Link::Down]);
    status.connection = ConnectionState::Stopped.into();
    assert_eq!(links(&status), [Link::Off, Link::Off]);
    // One that is suspended is well.
    let resting = Link::Up("at rest".into());
    assert_eq!(links(&scene("at rest").unwrap().status), [resting.clone(), resting.clone()]);
    let connecting = Link::Untold("connecting…");
    let each = [resting, connecting, Link::Untold("not used yet"), Link::Down];
    assert_eq!(links(&scene("links").unwrap().status), each);
}

#[test]
fn a_device_shows_only_while_there_is_an_open_link_to_it() {
    let devices = |status: &Status| {
        let look = look(status);
        controls(&look).devices.iter().map(|d| (d.name.clone(), d.link.clone())).collect::<Vec<_>>()
    };
    let row = |name: &str| vec![(name.to_owned(), "p2p, 7 ms".to_owned())];
    let mut status = scene("device linked").unwrap().status;
    assert_eq!(devices(&status), row("old-laptop"));
    assert_eq!(devices(&connected()), []);

    let stopped = Status { connection: ConnectionState::Stopped.into(), ..status.clone() };
    assert_eq!(devices(&stopped), []);

    status.data_plane.as_mut().unwrap().peers.clear();
    assert_eq!(devices(&status), row("c3"));

    status.data_plane.as_mut().unwrap().neighbors[2].state = NeighborState::Down.into();
    assert_eq!(devices(&status), []);
}

fn order(names: &[&str]) -> TransportChoice {
    TransportChoice { order: names.iter().map(|name| name.to_string()).collect(), ..Default::default() }
}

fn off() -> TransportChoice {
    TransportChoice { off: true, ..Default::default() }
}

fn pick(choice: TransportChoice) -> Action {
    Action::Transports { node_id: "a1".into(), choice }
}

#[test]
fn a_pick_for_the_only_server_is_connecting_before_it_is_no_answer() {
    let mut status = connected();
    let mut model = hearing(&status);
    let id = model.begin(pick(order(&["udp"])));
    silent(&mut status);
    model.done(id, Ok(status.clone()), at(1));
    assert_eq!(model.look().says, "Connecting…");
    model.heard(Ok(status.clone()), at(12));
    assert_eq!(model.look().says, "No answer from the space");

    // Nothing is on its way up after an Off.
    let id = model.begin(Action::Transports { node_id: "a2".into(), choice: off() });
    model.done(id, Ok(status.clone()), at(13));
    assert_eq!(model.look().says, "No answer from the space");
}

#[test]
fn a_server_that_is_off_has_no_line() {
    let entry_nodes = controls(&look(&scene("transports picked").unwrap().status)).entry_nodes.clone();
    assert_eq!(entry_nodes.iter().map(|r| r.choice_says()).collect::<Vec<_>>(), ["udp, quic, reality", "Off"]);
    assert_eq!(entry_nodes[0].link, Link::Up("udp, 14 ms".into()));
    assert_eq!(entry_nodes[1].link, Link::Off);
}

#[test]
fn a_click_on_a_transport_adds_it_at_the_end_or_takes_it_out() {
    for (before, click, after, says) in [
        (TransportChoice::default(), "udp", order(&["udp"]), "Automatic"),
        (off(), "udp", order(&["udp"]), "Off"),
        (order(&["udp"]), "reality", order(&["udp", "reality"]), "udp"),
        (order(&["udp", "reality"]), "udp", order(&["reality"]), "udp, reality"),
        (order(&["udp"]), "udp", off(), "udp"),
    ] {
        let mut model = hearing(&connected());
        model.begin(pick(before));
        let entry_node = controls(&model.look()).entry_nodes[0].clone();
        assert_eq!(entry_node.choice_says(), says);
        assert_eq!(entry_node.ticked(click), after);
    }
}

#[test]
fn opening_starts_a_service_that_is_down_once() {
    let mut model = Model::new(None);
    assert!(model.heard(Err(Failure::Stopped), at(0)));
    assert_eq!(model.look().says, "Starting…");
    assert!(!model.heard(Err(Failure::Stopped), at(2)));
    assert_eq!(model.look().says, "Starting…");
    model.started(Err(Failure::NotStarting("bad config".into())));
    assert!(!model.heard(Err(Failure::Stopped), at(4)));
    assert_eq!(model.look().says, "Not starting: bad config");
    assert_eq!(model.look().page, Page::Nothing);

    model.opened();
    assert!(model.heard(Err(Failure::Stopped), at(6)));
    assert_eq!(model.look().says, "Starting…");
    model.started(Ok(()));
    model.heard(Ok(connected()), at(7));
    // One that ends later was ended by someone.
    assert!(!model.heard(Err(Failure::Stopped), at(9)));
    assert_eq!(model.look().says, "Not running");
    assert_eq!(model.look().eye, Eye::Shut);
}

#[test]
fn what_the_app_cant_use_is_told_apart() {
    let says = |failure| {
        let mut model = Model::new(None);
        model.heard(Err(failure), at(0));
        model.look().says
    };
    let all = [
        says(Failure::NotInstalled),
        says(Failure::NotInGroup),
        says(Failure::NotStarting(String::new())),
        says(Failure::NotAnswering),
    ];
    for (i, text) in all.iter().enumerate() {
        assert!(!text.is_empty() && !all[..i].contains(text), "{all:?}");
    }
}

#[test]
fn a_user_outside_the_group_can_be_allowed() {
    let offers =
        |model: &Model| items(&model.look()).iter().any(|i| matches!(i, Item::Pick { command: Command::Allow, .. }));
    let mut model = Model::new(None);
    assert!(!offers(&model));
    model.heard(Err(Failure::NotInGroup), at(0));
    assert_eq!(model.look().page, Page::NotAllowed);
    assert!(offers(&model));

    model.asked(Answer::Failed(String::new()));
    assert!(model.look().failure.is_some() && offers(&model));
    // An administrator may add them elsewhere all the same.
    model.heard(Ok(connected()), at(1));
    assert_eq!(model.look(), look(&connected()));

    model.heard(Err(Failure::NotInGroup), at(2));
    model.asked(Answer::Failed(String::new()));
    let before = {
        model.asked(Answer::Cancelled);
        model.look()
    };
    assert!(before.failure.is_none() && offers(&model));

    model.asked(Answer::Failed("no such file".into()));
    assert!(model.look().failure.is_some_and(|failure| failure.contains("no such file")));

    model.asked(Answer::Allowed);
    assert_ne!(model.look().says, before.says);
    assert!(!offers(&model));
    model.heard(Ok(connected()), at(1));
    assert_eq!(model.look(), look(&connected()));
}

fn brings(version: &str, in_applications: bool) -> Model {
    let mut model = Model::new(None);
    model.bundled = Some(Bundled { version: version.into(), in_applications });
    model
}

fn offered(model: &Model) -> Option<Offer> {
    let look = model.look();
    let picks: Vec<_> = items(&look)
        .into_iter()
        .filter_map(|item| match item {
            Item::Pick { command: Command::Install(offer), .. } => Some(offer),
            _ => None,
        })
        .collect();
    assert_eq!(picks, Vec::from_iter(look.offer), "the menu has what the window has");
    look.offer
}

#[test]
fn a_service_that_is_missing_can_be_installed() {
    let mut model = brings("v0.5.0", true);
    assert_eq!(offered(&model), None);
    // One that is there and only doesn't run, answer or let the user in isn't missing.
    for failure in [Failure::Stopped, Failure::NotStarting("no".into()), Failure::NotAnswering, Failure::NotInGroup] {
        model.opened();
        model.heard(Err(failure.clone()), at(0));
        model.started(Err(failure));
        assert_eq!(offered(&model), None);
    }
    model.heard(Err(Failure::NotInstalled), at(1));
    let missing = model.look();
    assert_eq!(offered(&model), Some(Offer::Install));

    model.installing = Some(Offer::Install);
    assert!(offered(&model).is_none() && model.look().says != missing.says);
    model.asked(Answer::Cancelled);
    assert_eq!(model.look(), missing);

    model.installing = Some(Offer::Install);
    model.asked(Answer::Failed(format!("{} the reason", "a long story ".repeat(20))));
    let failure = model.look().failure.unwrap();
    assert!(failure.contains("a long story") && clean(&failure).ends_with("the reason"), "{failure}");
    assert_eq!(offered(&model), Some(Offer::Install));

    model.installing = Some(Offer::Install);
    model.asked(Answer::Allowed);
    assert_eq!(offered(&model), None);
    assert!(!model.heard(Ok(Status { agent_version: "v0.5.0".into(), ..connected() }), at(2)));
    assert!(offered(&model).is_none() && model.look().failure.is_none());

    let mut without = Model::new(None);
    without.heard(Err(Failure::NotInstalled), at(0));
    assert_eq!(offered(&without), None);
}

#[test]
fn an_older_service_can_be_updated() {
    for (bundled, runs, offer) in [
        ("v0.5.0", "v0.4.0", true),
        ("v0.10.0", "v0.9.3", true),
        ("v0.4.0-12-gabcdef0", "v0.4.0", true),
        ("v0.4.0-12-gabcdef0", "v0.4.0-9-g0123456-dirty", true),
        ("v0.5.0", "v0.4.0-900-gabcdef0", true),
        // As `go install` calls what comes before v0.4.1.
        ("v0.5.0", "v0.4.1-0.20260102030405-abcdefabcdef", true),
        ("v0.5.0", "v0.5.0", false),
        ("v0.5.0-dirty", "v0.5.0-dirty", false),
        ("v0.5.0-dirty", "v0.5.0", false),
        ("v0.4.0", "v0.5.0", false),
        ("v0.4.0", "v0.4.0-1-gabcdef0", false),
        ("v0.4.0-900-gabcdef0", "v0.5.0", false),
        // Nobody knows which of the two is the newer one.
        ("abcdef0", "v0.4.0", false),
        ("v0.5.0", "abcdef0", false),
        ("abcdef0", "0123456", false),
        ("dev", "dev", false),
        ("v0.5.0", "", false),
        ("", "v0.5.0", false),
    ] {
        let mut model = brings(bundled, true);
        model.heard(Ok(Status { agent_version: runs.into(), ..connected() }), at(0));
        assert_eq!(offered(&model), offer.then_some(Offer::Update), "{bundled} over {runs}");
    }
    // Wherever the service is.
    for status in [no_space(), Status { isolation: "supervisor".into(), ..connected() }] {
        let mut model = brings("v0.5.0", true);
        model.heard(Ok(Status { agent_version: "v0.4.0".into(), ..status }), at(0));
        assert_eq!(offered(&model), Some(Offer::Update));
    }
}

#[test]
fn an_app_outside_of_applications_installs_nothing() {
    let mut model = brings("v0.5.0", false);
    for answer in [Err(Failure::NotInstalled), Ok(connected())] {
        model.heard(answer, at(0));
        assert_eq!(offered(&model), None);
        assert!(model.look().lines.iter().any(|line| line.contains("Applications")));
    }
    model.heard(Ok(Status { agent_version: "v0.5.0".into(), ..connected() }), at(1));
    assert!(model.look().lines.is_empty());
}

#[test]
fn a_no_to_windows_is_not_a_failure() {
    let refused = |code| answer(Err(std::io::Error::from_raw_os_error(code)));
    assert_eq!(answer(Ok(0)), Answer::Allowed);
    assert_eq!(refused(1223), Answer::Cancelled);
    assert!(matches!(refused(5), Answer::Failed(why) if !why.is_empty()));
    // It has said why itself, unless it broke down.
    assert_eq!(answer(Ok(1)), Answer::Failed(String::new()));
    assert_eq!(answer(Ok(77)), Answer::Failed(String::new()));
    for broke in [2, 64, 0xc000_0005] {
        assert!(matches!(answer(Ok(broke)), Answer::Failed(why) if !why.is_empty()), "{broke}");
    }
}

#[test]
fn a_service_that_was_down_starts_once_the_user_is_allowed() {
    let mut model = Model::new(None);
    model.heard(Err(Failure::NotInGroup), at(0));
    model.heard(Err(Failure::NotInGroup), at(10));
    assert!(model.heard(Err(Failure::Stopped), at(20)));
    assert!(!model.heard(Err(Failure::Stopped), at(22)));
}

#[test]
fn the_member_hears_of_the_kill_switch_when_it_goes_off_and_daily() {
    const DAY: u64 = 24 * 60 * 60;
    let mut off = connected();
    off.kill_switch.as_mut().unwrap().on = false;
    let mut model = Model::new(None);
    let mut hear = |status: &Status, seconds| {
        model.heard(Ok(status.clone()), at(seconds));
        model.notices(at(seconds))
    };
    assert_eq!(hear(&connected(), 0), []);
    assert_eq!(hear(&off, 1), [Notice::KillSwitchOff]);
    assert_eq!(hear(&off, 2), []);
    assert_eq!(hear(&off, DAY), []);
    assert_eq!(hear(&off, DAY + 1), [Notice::KillSwitchOff]);
    assert_eq!(hear(&off, DAY + 2), []);
    // Back on and off again is news, a mode without one isn't.
    assert_eq!(hear(&connected(), DAY + 3), []);
    assert_eq!(hear(&off, DAY + 4), [Notice::KillSwitchOff]);
    let lan = Status { mode: Mode::Lan.into(), ..off.clone() };
    assert_eq!(hear(&lan, 3 * DAY), []);
    // On all the while, it is none on the way through LAN and back.
    let mut lan = Status { mode: Mode::Lan.into(), ..connected() };
    lan.kill_switch.as_mut().unwrap().active = false;
    let mut starting = connected();
    starting.kill_switch.as_mut().unwrap().enforced = false;
    for (i, status) in [&connected(), &lan, &starting, &connected()].into_iter().enumerate() {
        assert_eq!(hear(status, 3 * DAY + 1 + i as u64), []);
    }
}

#[test]
fn an_app_opened_again_keeps_to_once_a_day() {
    let mut off = connected();
    off.kill_switch.as_mut().unwrap().on = false;
    let notices = |told| {
        let mut model = Model::new(told);
        model.heard(Ok(off.clone()), at(100_000));
        (model.notices(at(100_000)), model.kill_switch_told)
    };
    assert_eq!(notices(Some(at(99_000))), (vec![], Some(at(99_000))));
    assert_eq!(notices(Some(at(0))), (vec![Notice::KillSwitchOff], Some(at(100_000))));
    assert_eq!(notices(None), (vec![Notice::KillSwitchOff], Some(at(100_000))));
}

#[test]
fn a_kill_switch_a_retry_puts_in_place_is_no_news() {
    let mut loose = connected();
    loose.kill_switch.as_mut().unwrap().enforced = false;
    let mut model = hearing(&connected());
    model.notices(at(0));
    let mut hear = |status: &Status, seconds| {
        model.heard(Ok(status.clone()), at(seconds));
        model.notices(at(seconds))
    };
    assert_eq!(hear(&loose, 1), []);
    assert_eq!(hear(&connected(), 5), []);
    assert_eq!(hear(&loose, 6), []);
    assert_eq!(hear(&loose, 16), [Notice::KillSwitchOff]);
}

#[test]
fn a_silence_that_lasts_is_told_once() {
    let mut silence = connected();
    silent(&mut silence);
    let mut model = hearing(&connected());
    let mut hear = |status: &Status, seconds| {
        model.heard(Ok(status.clone()), at(seconds));
        model.notices(at(seconds))
    };
    assert_eq!(hear(&silence, 1), []);
    assert_eq!(hear(&silence, 60), []);
    assert_eq!(hear(&silence, 61), [Notice::NoServer]);
    assert_eq!(hear(&silence, 500), []);
    assert_eq!(hear(&connected(), 501), []);
    assert_eq!(hear(&silence, 502), []);
    assert_eq!(hear(&silence, 562), [Notice::NoServer]);
}

#[test]
fn a_link_opens_the_form_and_the_joining_goes_to_its_end() {
    let mut joining = no_space();
    joining.health.as_mut().unwrap().problems = vec!["joining".into()];

    let mut model = hearing(&no_space());
    assert_eq!(model.look().page, Page::Join { has_link: false });
    model.link_opened("thinkpol://join/x".into());
    assert_eq!(model.look().page, Page::Join { has_link: true });
    assert!(!model.follow_join());

    model.failed(&Failure::refused("bad_link"));
    assert_eq!(model.look().failure.as_deref(), Some("Not a whole join link"));
    model.joining(progress(JoinState::Connecting));
    assert_eq!(model.look().failure, None);
    assert!(model.follow_join() && !model.follow_join());
    model.heard(Ok(joining), at(1));
    assert_eq!(model.join_moved(progress(JoinState::Waiting)), None);
    let look = model.look();
    assert_eq!((look.title.as_str(), look.says.as_str()), ("Waiting for approval", "417 702"));
    assert!(matches!(look.page, Page::Joining { .. }));

    assert_eq!(model.join_moved(progress(JoinState::Approved)), Some(Notice::Approved));
    let failing = |failure: JoinFailure| api::JoinProgress { failure: failure.into(), ..progress(JoinState::Approved) };
    let mut said = vec![];
    for failure in [JoinFailure::Unreachable, JoinFailure::NoMap, JoinFailure::Unspecified] {
        assert_eq!(model.join_moved(failing(failure)), None);
        assert_eq!(model.look().title, "Approved");
        said.push(model.look().lines);
    }
    assert!(said[0].len() == 1 && said[1].len() == 1 && said[0] != said[1] && said[2].is_empty(), "{said:?}");
    assert_eq!(model.join_moved(progress(JoinState::Joined)), None);
    model.join_unfollowed();
    // Until the status has the space.
    assert_eq!(model.look().eye, Eye::Busy);
    model.heard(Ok(connected()), at(2));
    assert_eq!(model.look().says, "Internet through relay-home");
}

#[test]
fn an_opened_link_is_joined_whole() {
    let link = format!("thinkpol://join/{}", "x".repeat(300));
    let form = |link: &str| api::JoinRequest { link: link.into(), name: "anns-laptop".into(), ..Default::default() };
    let mut model = hearing(&no_space());
    assert_eq!(model.join_request(form("typed")), form("typed"));
    model.link_opened(link.clone());
    // The form has no field for it then.
    assert_eq!(model.join_request(form("")), form(&link));
    // An earlier joining's digits aren't this one's.
    model.joining(api::JoinProgress { join_code: "417 702".into(), ..progress(JoinState::Waiting) });
    model.link_opened(link);
    assert_eq!(model.look().says, "");
}

#[test]
fn an_empty_status_is_nothing_to_rely_on() {
    let look = look(&Status::default());
    assert_eq!((look.eye, look.page), (Eye::Shut, Page::Nothing));
}

#[test]
fn a_joining_that_fails_says_how_and_asks_for_another_link() {
    for (state, notice) in [
        (JoinState::Declined, Notice::Declined),
        (JoinState::Used, Notice::LinkUsed),
        (JoinState::Ended, Notice::LinkEnded),
    ] {
        let mut model = hearing(&no_space());
        model.joining(progress(JoinState::Waiting));
        assert!(model.follow_join());
        assert_eq!(model.join_moved(progress(state)), Some(notice));
        model.join_unfollowed();
        assert_eq!(model.look().says, notice.text());
        assert_eq!(model.look().page, Page::Join { has_link: false });
        assert!(!model.follow_join());
        model.window_closed();
        assert_eq!(model.look().says, "");
    }
}

#[test]
fn a_joining_given_up_elsewhere_is_forgotten() {
    let mut model = hearing(&no_space());
    model.joining(progress(JoinState::Waiting));
    assert!(model.follow_join());
    model.join_unfollowed();
    assert_eq!(model.look().eye, Eye::Shut);

    // But not while the service is only away.
    model.joining(progress(JoinState::Waiting));
    assert!(model.follow_join());
    model.heard(Err(Failure::Stopped), at(1));
    model.join_unfollowed();
    model.heard(Ok(no_space()), at(2));
    assert!(model.follow_join());
}

/// Connected at home, and in the office too, which is in mode LAN.
fn two_spaces() -> Status {
    scene("two spaces").unwrap().status
}

/// The same, after it went to the office.
fn in_the_office() -> Status {
    let mut status = Status { space_id: id("0b"), space_name: "office".into(), mode: Mode::Lan.into(), ..two_spaces() };
    status.spaces.iter_mut().for_each(|s| s.active = !s.active);
    status
}

fn to(space: &str) -> Going {
    Going::To(id(space))
}

fn eye_and_words(model: &Model) -> (Eye, Tint, String, String) {
    let look = model.look();
    (look.eye, look.tint, look.title, look.says)
}

#[test]
fn on_the_way_to_another_space_the_service_is_not_missed() {
    let mut model = hearing(&two_spaces());
    assert!(model.go(to("0b"), None));
    let going = (Eye::Busy, Tint::Plain, "office".to_owned(), "Switching…".to_owned());
    // The old space's last words, before and after the service took the call, and its end.
    for (second, answer) in [
        (1, Ok(two_spaces())),
        (2, Err(Failure::Stopped)),
        (3, Ok(two_spaces())),
        (4, Err(Failure::NotAnswering)),
        (5, Err(Failure::Stopped)),
    ] {
        assert!(!model.heard(answer, at(second)), "nobody has to start it");
        assert_eq!((eye_and_words(&model), model.notices(at(second))), (going.clone(), vec![]));
        assert!(!model.go(to("0a"), None), "one at a time");
        if second == 2 {
            model.went(at(second));
        }
    }
    model.heard(Ok(in_the_office()), at(6));
    assert_eq!(eye_and_words(&model), (Eye::Open, Tint::Plain, "office".into(), "LAN".into()));
    assert_eq!((model.look().failure, model.notices(at(6))), (None, vec![]));
    assert!(model.go(to("0a"), None));
}

#[test]
fn a_space_that_it_doesnt_get_to_is_said() {
    let late = |answer| {
        let mut model = hearing(&two_spaces());
        model.go(to("0b"), None);
        model.went(at(1));
        model.heard(Err(Failure::Stopped), at(2));
        model.heard(answer, at(30));
        model.look()
    };
    assert_eq!(late(Err(Failure::Stopped)).says, "Not running");
    let back = late(Ok(two_spaces()));
    assert_eq!((back.title.as_str(), back.failure.as_deref()), ("home", Some("Couldn’t switch to office")));
    let none = late(Ok(scene("between spaces").unwrap().status));
    assert_eq!((none.title.as_str(), none.failure.as_deref()), ("In no space", Some("Couldn’t switch to office")));
}

#[test]
fn a_refused_switch_leaves_all_as_it_was() {
    let mut model = hearing(&two_spaces());
    let before = model.look();
    model.go(to("0b"), None);
    model.stays();
    assert_eq!(model.look(), before);
    // Nor does it go where it is, or where it has no space.
    assert!(!model.go(to("0a"), None) && !model.go(to("0c"), None));
    assert_eq!(model.look(), before);
}

#[test]
fn a_click_from_before_the_switch_is_over_with_it() {
    let mut model = hearing(&two_spaces());
    let id = model.begin(Action::Connect);
    model.go(to("0b"), None);
    assert!(!model.done(id, Err(Failure::Stopped), at(1)));
    assert_eq!(model.look().failure, None);
    model.heard(Ok(in_the_office()), at(2));
    assert_eq!(controls(&model.look()).space, "office");
}

#[test]
fn another_space_has_its_own_time_to_answer() {
    let (mut home, mut office) = (two_spaces(), in_the_office());
    silent(&mut home);
    silent(&mut office);
    let mut model = hearing(&home);
    assert_eq!(model.notices(at(0)), []);
    model.go(to("0b"), None);
    model.went(at(50));
    for (second, eye, told) in [
        (52, Eye::Busy, vec![]),
        (63, Eye::Alarm, vec![]),
        (111, Eye::Alarm, vec![]),
        (112, Eye::Alarm, vec![Notice::NoServer]),
    ] {
        model.heard(Ok(office.clone()), at(second));
        assert_eq!((model.look().eye, model.notices(at(second))), (eye, told), "{second}");
    }
}

/// On Windows the icon and the window are two runs of the app, and one has the click.
#[test]
fn a_switch_that_another_run_began_ends_by_itself() {
    let mut model = hearing(&two_spaces());
    assert!(model.go(to("0b"), Some(at(1))));
    assert_eq!(model.look().says, "Switching…");
    // The old space may take its time to stop, and the new one has its own from there.
    model.heard(Ok(two_spaces()), at(50));
    model.heard(Err(Failure::Stopped), at(55));
    model.heard(Err(Failure::Stopped), at(70));
    assert_eq!(model.look().says, "Switching…");
    model.heard(Err(Failure::Stopped), at(76));
    assert_eq!(model.look().says, "Not running");

    // One that never went.
    let mut model = hearing(&two_spaces());
    assert!(model.go(to("0b"), Some(at(1))));
    model.heard(Ok(two_spaces()), at(62));
    assert_eq!((model.look().title, model.look().failure), ("home".into(), Some("Couldn’t switch to office".into())));

    // The other run was there first and went back, which this one saw nothing of.
    assert!(model.go(to("0b"), Some(at(63))));
    model.stays();
    assert!(model.go(to("0a"), Some(at(64))));
    assert!(!model.heard(Err(Failure::Stopped), at(64)));
    assert_eq!((model.look().title.as_str(), model.look().says.as_str()), ("home", "Switching…"));
    model.heard(Ok(two_spaces()), at(65));
    assert_eq!(eye_and_words(&model), eye_and_words(&hearing(&two_spaces())));

    // The eye is orange all the while that the kill switch is off.
    let mut off = two_spaces();
    off.kill_switch.as_mut().unwrap().on = false;
    let mut model = hearing(&off);
    assert!(model.go(to("0b"), None));
    assert_eq!((model.look().eye, model.look().tint), (Eye::Busy, Tint::Orange));
}

#[test]
fn the_spaces_are_listed_where_there_is_another_to_go_to() {
    let names = |name: &str| {
        let look = look(&scene(name).unwrap().status);
        look.spaces.into_iter().map(|s| (s.name, s.says, s.active)).collect::<Vec<_>>()
    };
    let row = |name: &str, says, active| (name.to_owned(), says, active);
    assert_eq!(names("connected"), []);
    assert_eq!(names("no space"), []);
    assert_eq!(names("two spaces"), [row("home", "Tunnel", true), row("office", "LAN", false)]);
    for name in ["between spaces", "joining another"] {
        assert_eq!(names(name), [row("home", "Tunnel", false), row("office", "LAN", false)]);
    }
    // The menu has them, and they are activated by their ids.
    let menu = items(&look(&two_spaces()));
    let ticks = menu.iter().filter_map(|item| match item {
        Item::Pick { on, enabled: true, command: Command::Activate(id), .. } => Some((id.clone(), *on)),
        _ => None,
    });
    assert_eq!(ticks.collect::<Vec<_>>(), [(id("0a"), true), (id("0b"), false)]);
}

#[test]
fn spaces_that_are_called_alike_are_told_apart() {
    let mut status = scene("spaces alike").unwrap().status;
    // A character that nobody sees doesn't make it another name.
    status.spaces.iter_mut().filter(|s| s.active).for_each(|s| s.name = "home\u{200b}".into());
    let model = hearing(&status);
    let look = model.look();
    let names: Vec<_> = look.spaces.iter().map(|s| clean(&s.name)).collect();
    for (i, name) in names.iter().enumerate() {
        assert!(!name.is_empty() && !names[..i].contains(name), "{names:?}");
        assert_eq!(model.leave_question(&look.spaces[i].id, false).unwrap().0, format!("Leave {name}?"));
    }
    assert_eq!(names, ["Space 0c5e5e5e", "Space 0d5e5e5e", "home (0a5e5e5e)", "home (0b5e5e5e)"]);
    let active = look.spaces.iter().find(|s| s.active).unwrap();
    assert_eq!(
        (&look.title, &controls(&look).space, &controls(&look).space_id),
        (&active.name, &active.name, &active.id)
    );
    // One that can't be read can only be left.
    let unreadable = look.spaces.iter().find(|s| s.unreadable).unwrap();
    assert_eq!(unreadable.says, "Can’t be read");
    for item in items(&look).into_iter().chain(menu::spaces(&look)) {
        if let Item::Pick { enabled, command, .. } = item {
            assert_eq!(enabled, command != Command::Activate(unreadable.id.clone()));
        }
    }
}

#[test]
fn a_link_opened_in_a_space_waits_for_the_member() {
    let link = "thinkpol://join/x";
    let mut model = hearing(&two_spaces());
    let before = model.look();
    model.link_opened(link.into());
    let look = model.look();
    assert_eq!(look.in_window().page, Page::Join { has_link: true });
    // Neither the icon nor its menu is another for it.
    assert_eq!((look.eye, look.tint, items(&look)), (before.eye, before.tint, items(&before)));
    // What the space has to say isn't the form's.
    assert_eq!((look.in_window().says.as_str(), look.in_window().spaces), ("", vec![]));
    model.failed(&Failure::refused("already_in_space"));
    assert_eq!(model.look().in_window().failure.as_deref(), Some("Already in a space"));
    assert_eq!(model.look().in_window().page, Page::Join { has_link: true });
    model.window_closed();
    assert_eq!(model.look(), before);

    // Whichever comes first, the link or the status; and gone to another space instead.
    let mut model = Model::new(None);
    model.link_opened(link.into());
    model.heard(Ok(two_spaces()), at(0));
    assert_eq!(model.look().in_window().page, Page::Join { has_link: true });
    model.go(to("0b"), None);
    model.heard(Ok(in_the_office()), at(1));
    assert_eq!(controls(&model.look().in_window()).space, "office");
}

#[test]
fn a_joining_from_inside_a_space_is_no_failure() {
    let joining = scene("joining another").unwrap().status;
    let mut model = hearing(&two_spaces());
    model.link_opened("thinkpol://join/x".into());
    assert!(model.go(Going::Joining, None));
    assert_eq!(model.look().in_window().page, Page::Join { has_link: true }, "it may be refused yet");
    model.heard(Err(Failure::Stopped), at(1));
    model.went(at(1));
    assert_eq!(model.look().title, "Reaching the space…");
    model.joining(progress(JoinState::Waiting));
    // The space's last status isn't the joining's end.
    for answer in [Ok(two_spaces()), Err(Failure::Stopped), Ok(joining.clone())] {
        model.heard(answer, at(2));
        assert_eq!((model.look().eye, model.look().says.as_str()), (Eye::Wait, "417 702"));
        assert_eq!(model.notices(at(2)), []);
    }
    assert!(model.follow_join());
    assert_eq!(model.look().kill_switch, Some(true));

    // Back home, which gives it up without a word.
    assert!(model.go(to("0a"), None));
    assert_eq!(model.join_moved(progress(JoinState::Ended)), None);
    model.join_unfollowed();
    model.went(at(3));
    model.heard(Ok(two_spaces()), at(4));
    assert_eq!(eye_and_words(&model), eye_and_words(&hearing(&two_spaces())));
    assert!(!model.follow_join());

    // One that doesn't come back after the approval is down for good.
    let mut model = hearing(&no_space());
    model.joining(progress(JoinState::Approved));
    model.heard(Err(Failure::Stopped), at(1));
    assert_eq!(model.look().title, "Approved");
    for second in [60, 62] {
        model.heard(Err(Failure::Stopped), at(second));
        assert_eq!(model.look().says, "Not running");
    }
}

#[test]
fn quitting_asks_by_what_it_ends() {
    let question = |status: &Status| hearing(status).quit_question();
    let on = question(&connected()).unwrap();
    assert!(on.contains("kill switch"));
    let lan = Status { mode: Mode::Lan.into(), ..connected() };
    let lan = question(&lan).unwrap();
    assert!(lan.contains("kill switch") && !lan.contains("internet"), "it goes direct already");
    let mut off = connected();
    off.kill_switch.as_mut().unwrap().on = false;
    assert!(!question(&off).unwrap().contains("kill switch"));
    assert_eq!(question(&no_space()), None);
    assert_eq!(question(&scene("between spaces").unwrap().status), Some(on));
    assert!(hearing(&no_space()).can_quit_service());
    let mut hung = hearing(&connected());
    hung.heard(Err(Failure::NotAnswering), at(1));
    assert!(hung.can_quit_service());
    // A server isn't the app's to end, nor is one that isn't there.
    assert!(!hearing(&scene("server").unwrap().status).can_quit_service());
    assert_eq!((Model::new(None).quit_question(), Model::new(None).can_quit_service()), (None, false));
}

#[test]
fn a_refused_quit_says_what_is_still_there() {
    let says = |failure| {
        let mut model = hearing(&connected());
        model.end_failed("quit", &failure);
        model.look().failure.unwrap()
    };
    let still_on = refused("kill_switch_not_enforced", "reason", "remove_failed");
    assert_eq!(says(still_on), "Couldn’t quit: the kill switch is still on");
    let left = refused("host_not_restored", "left", "routes, dns");
    assert_eq!(says(left), "Couldn’t quit: disconnected, but not all put back");
    assert_eq!(says(Failure::refused("not_running")), "Couldn’t quit: Not running");
}

#[test]
fn a_rejoin_takes_along_what_the_member_chose() {
    let mut status = connected();
    status.sources =
        [("connect_on_boot", "space"), ("allow_local_network", "member")].map(|(k, v)| (k.into(), v.into())).into();
    let request = hearing(&status).rejoin_request(api::JoinRequest::default());
    assert_eq!((request.connect_on_boot, request.allow_local_network), (None, Some(true)));
}

#[test]
fn leaving_asks_by_what_it_takes() {
    let question = |status: &Status| hearing(status).leave_question(&id("0a"), false);
    let (title, on) = question(&connected()).unwrap();
    assert_eq!(title, "Leave home?");
    assert!(on.contains("kill switch") && clean(&on) == on);
    let (title, anew) = hearing(&connected()).leave_question(&id("0a"), true).unwrap();
    assert!(title == "Leave home?" && anew.contains("kill switch") && !anew.contains("link") && clean(&anew) == anew);
    let lan = question(&Status { mode: Mode::Lan.into(), ..connected() });
    assert_eq!(lan.unwrap().1, on, "it is the machine's, so off in the other spaces too");
    let mut unnamed = connected();
    unnamed.kill_switch.as_mut().unwrap().on = false;
    unnamed.space_name.clear();
    let (title, off) = question(&unnamed).unwrap();
    assert!(title == "Leave the space?" && !off.contains("kill switch"));
    // Once the admin has removed the machine there is still something to leave.
    assert!(question(&scene("removed").unwrap().status).is_some());
    assert_eq!((question(&no_space()), Model::new(None).leave_question(&id("0a"), false)), (None, None));
    // Another space than the active one takes nothing with it, in none either.
    let model = hearing(&two_spaces());
    assert_eq!(model.leave_question(&id("0b"), false), Some(("Leave office?".into(), off.clone())));
    assert_eq!(model.leave_question(&id("0c"), false), None);
    assert_eq!(question(&scene("between spaces").unwrap().status), Some(("Leave home?".into(), off)));
}

#[test]
fn after_leaving_the_window_asks_for_a_link() {
    let left = || {
        let mut model = hearing(&connected());
        assert!(!model.go(Going::Out(id("0b")), None), "it is in another one");
        assert!(model.go(Going::Out(id("0a")), None));
        model.went(at(1));
        model
    };
    let mut model = left();
    for (second, answer) in [(1, Ok(connected())), (2, Err(Failure::Stopped)), (3, Err(Failure::Stopped))] {
        assert!(!model.heard(answer, at(second)), "the service comes back by itself");
        assert_eq!((model.look().eye, model.look().page), (Eye::Busy, Page::Nothing));
    }
    model.heard(Ok(no_space()), at(5));
    assert_eq!(model.look().page, Page::Join { has_link: false });

    // One that doesn't come back is said to be down.
    let mut model = left();
    model.heard(Err(Failure::Stopped), at(60));
    assert_eq!(model.look().says, "Not running");
}

#[test]
fn a_refusal_reads_by_its_code_and_details() {
    for (failure, says) in [
        (refused("start_failed", "step", "route_table"), "Can’t connect: route table"),
        (refused("kill_switch_not_enforced", "reason", "apply_failed"), "Kill switch not in place"),
        (refused("kill_switch_not_enforced", "reason", "remove_failed"), "Kill switch still in place"),
        (refused("dns_not_protected", "causes", "DNS set by hand on \"Wi-Fi\""), "DNS may go around the tunnel"),
        (Failure::refused("split_tunnel_incomplete"), "Split tunnel not in place"),
        (Failure::refused("no_exit"), "No exit offered"),
        (Failure::refused("closed_off"), "Closed off"),
        // One of a newer service's.
        (Failure::refused("out_of_tea"), "Out of tea"),
        (refused("out_of_tea", "left", "coffee"), "Out of tea: coffee"),
    ] {
        let mut model = hearing(&connected());
        model.failed(&failure);
        assert_eq!(model.look().failure.as_deref(), Some(says));
    }
}

#[test]
fn only_a_change_moves_the_eye() {
    use Eye::*;
    use Tint::*;
    for (was, now, moves) in [
        ((Open, Plain), (Open, Plain), None),
        ((Busy, Plain), (Open, Plain), Some(Motion::Waves)),
        ((Open, Plain), (Alarm, Red), Some(Motion::Waves)),
        ((Open, Plain), (Open, Orange), Some(Motion::Waves)),
        ((Open, Plain), (Shut, Plain), Some(Motion::Cross)),
        ((Shut, Plain), (Shut, Orange), Some(Motion::Waves)),
        ((Shut, Plain), (Busy, Plain), None),
        ((Shut, Plain), (Wait, Plain), None),
        ((Wait, Plain), (Busy, Plain), Some(Motion::Waves)),
        ((Wait, Plain), (Shut, Plain), Some(Motion::Waves)),
    ] {
        assert_eq!(motion(was, now), moves, "{was:?} to {now:?}");
    }
}

#[test]
fn the_menu_leaves_out_only_the_split_tunnel_in_lan() {
    let commands = |status: &Status| {
        let mut commands = vec![];
        for item in items(&look(status)) {
            if let Item::Pick { command, .. } = item {
                commands.push(command);
            }
        }
        commands
    };
    let act = |action| Command::Act(action);
    let ends = [Command::Window, Command::Report, Command::Quit];
    let mut wanted =
        vec![act(Action::Disconnect), act(Action::KillSwitch(false)), act(Action::AllowLocalNetwork(false))];
    wanted.push(act(Action::ConnectOnBoot(false)));
    wanted.extend(ends.clone());
    assert_eq!(commands(&connected()), wanted);
    assert_eq!(commands(&two_spaces())[2..], wanted);
    let lan = Status { mode: Mode::Lan.into(), ..connected() };
    assert_eq!(commands(&lan), wanted);
    let has_split_tunnel = |status| items(&look(status)).iter().any(|item| matches!(item, Item::Sub { .. }));
    assert_eq!((has_split_tunnel(&connected()), has_split_tunnel(&lan)), (true, false));
}

#[test]
fn strings_lose_what_could_disguise_them() {
    assert_eq!(clean("a\x1b[31mb\u{202e}c\nd\u{85}\u{200b}"), "a[31mbcd");
    assert_eq!(clean(&"x".repeat(1000)).len(), 100);
}

#[test]
fn a_machines_name_is_one_a_space_takes() {
    assert_eq!(machine_name("Ann’s Laptop Pro (2)"), "anns-laptop-pro-2");
    assert_eq!(machine_name("  Ελένη  "), "");
    assert_eq!(machine_name(&format!("{}-b", "a".repeat(62))), "a".repeat(62));
}

#[test]
fn a_report_has_no_join_code() {
    let mut model = hearing(&no_space());
    model.joining(progress(JoinState::Waiting));
    let look = model.look();
    assert_eq!(look.says, "417 702");
    assert!(look.for_a_report().contains(&look.title) && !look.for_a_report().contains("417"));
}
