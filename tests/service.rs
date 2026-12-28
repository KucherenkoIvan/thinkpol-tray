//! The app's client against the stand-in, never the real service.

mod standin;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use thinkpol_tray::service;

use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use service::api::{self, AddressAction, AddressRule, ConnectionState, JoinState, Mode, Status, TransportChoice};
use service::{Action, Failure, act, join, leave, quit, start, stop_join, watch, watch_join};
use standin::scenes::scene;
use standin::{StandIn, start_socket};

type Heard = Result<Status, Failure>;

fn stand_in(name: &str) -> StandIn {
    let mut state = scene(name).unwrap();
    state.connects_in = Duration::ZERO;
    StandIn::new(state)
}

/// Its folder's path is short enough for a socket's.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("tray-{name}-{}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Folder(path)
    }
    fn socket(&self) -> PathBuf {
        self.0.join("api.sock")
    }
    fn start_socket(&self) -> PathBuf {
        self.0.join("start.sock")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(test: impl Future<Output = ()>) {
    let limited = async { tokio::time::timeout(Duration::from_secs(20), test).await.expect("the test hangs") };
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(limited);
}

fn watching(socket: &Path) -> UnboundedReceiver<Heard> {
    let (send, heard) = unbounded_channel();
    let socket = socket.to_owned();
    tokio::spawn(async move {
        watch(&socket, Duration::from_millis(20), |answer| drop(send.send(answer))).await;
    });
    heard
}

async fn until(heard: &mut UnboundedReceiver<Heard>, wanted: impl Fn(&Heard) -> bool) {
    while !wanted(&heard.recv().await.expect("the watch goes on")) {}
}

fn is_in(connection: ConnectionState) -> impl Fn(&Heard) -> bool {
    move |heard| heard.as_ref().is_ok_and(|status| status.connection() == connection)
}

#[test]
fn every_action_reaches_the_service_and_is_answered_with_its_status() {
    run(async {
        let folder = Folder::new("actions");
        let service = stand_in("disconnected");
        service.serve(&folder.socket());
        let mut status = Status::default();
        let order = TransportChoice { order: vec!["udp".into(), "reality".into()], ..Default::default() };
        for action in [
            Action::Connect,
            Action::KillSwitch(false),
            Action::AllowLocalNetwork(true),
            Action::ConnectOnBoot(false),
            Action::SplitTunnel("domestic-direct"),
            Action::Mode(Mode::Lan),
            Action::Exit("relay-2".into()),
            Action::Transports { node_id: "a1".into(), choice: order.clone() },
            Action::AddressRules(vec![AddressRule { prefix: "192.0.2.1".into(), action: AddressAction::Block.into() }]),
        ] {
            status = act(&folder.socket(), action).await.unwrap();
        }
        assert_eq!((status.connection(), status.mode()), (ConnectionState::Running, Mode::Lan));
        assert_eq!((status.split_tunnel.as_str(), status.exit.as_str()), ("domestic-direct", "relay-2"));
        assert_eq!(status.entry_nodes[0].choice, Some(order));
        let status = act(&folder.socket(), Action::Disconnect).await.unwrap();
        assert_eq!(status.connection(), ConnectionState::Stopped);
        assert_eq!(
            service.change(|s| s.calls.clone()),
            [
                "Connect",
                "SetKillSwitch false",
                "SetAllowLocalNetwork true",
                "SetConnectOnBoot false",
                "SetSplitTunnel domestic-direct",
                "SetMode MODE_LAN",
                "SetExit relay-2",
                "SetTransports a1 udp reality",
                "SetAddressRules 192.0.2.1 ADDRESS_ACTION_BLOCK",
                "Disconnect"
            ]
        );
    });
}

#[test]
fn a_refusal_says_why() {
    run(async {
        let folder = Folder::new("refusal");
        let service = stand_in("disconnected");
        service.change(|s| s.refuse = Some("start_failed step=tun".into()));
        service.serve(&folder.socket());
        let failure = act(&folder.socket(), Action::Connect).await.unwrap_err();
        assert_eq!(failure, Failure::Refused("start_failed".into(), [("step".into(), "tun".into())].into()));
    });
}

#[test]
fn watching_follows_changes_and_a_restart() {
    run(async {
        let folder = Folder::new("watch");
        let mut heard = watching(&folder.socket());
        until(&mut heard, |h| *h == Err(Failure::Stopped)).await;

        let service = stand_in("disconnected");
        let serving = service.serve(&folder.socket());
        until(&mut heard, is_in(ConnectionState::Stopped)).await;
        service.change(|s| s.status.connection = ConnectionState::Running.into());
        until(&mut heard, is_in(ConnectionState::Running)).await;

        serving.abort();
        until(&mut heard, |h| h.as_ref().is_err_and(|e| *e == Failure::Stopped || panic!("{e:?}"))).await;
        service.serve(&folder.socket());
        until(&mut heard, is_in(ConnectionState::Running)).await;
    });
}

#[test]
fn not_in_the_group_is_told_from_stopped() {
    use std::os::unix::fs::PermissionsExt;
    run(async {
        let folder = Folder::new("group");
        stand_in("not in group").serve(&folder.socket());
        assert_eq!(act(&folder.socket(), Action::Connect).await.unwrap_err(), Failure::NotInGroup);
        // The first refusal may be the group's change on its way.
        let mut heard = watching(&folder.socket());
        assert!(tokio::time::timeout(Duration::from_millis(300), heard.recv()).await.is_err());

        // The folder's own gate, which the service's calls come after.
        std::fs::set_permissions(&folder.0, std::fs::Permissions::from_mode(0o000)).unwrap();
        let refused = act(&folder.socket(), Action::Connect).await.unwrap_err();
        let not_started = start(&folder.start_socket(), &folder.socket()).await.unwrap_err();
        std::fs::set_permissions(&folder.0, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!((refused, not_started), (Failure::NotInGroup, Failure::NotInGroup));
    });
}

#[test]
fn the_start_socket_starts_the_service_or_says_why_not() {
    run(async {
        let folder = Folder::new("start");
        let (start_at, socket) = (folder.start_socket(), folder.socket());
        assert_eq!(start(&start_at, &socket).await, Err(Failure::NotInstalled));

        let playing = start_socket(&start_at, "no config\n", || {});
        assert_eq!(start(&start_at, &socket).await, Err(Failure::NotStarting("no config".into())));
        playing.abort();

        let service = stand_in("disconnected");
        let serves_at = socket.clone();
        let _starts = start_socket(&start_at, "ok", move || drop(service.serve(&serves_at)));
        assert_eq!(start(&start_at, &socket).await, Ok(()));
        let mut heard = watching(&socket);
        until(&mut heard, is_in(ConnectionState::Stopped)).await;
    });
}

#[test]
fn a_start_lost_while_the_service_was_ending_is_asked_for_again() {
    run(async {
        let folder = Folder::new("again");
        let (start_at, socket) = (folder.start_socket(), folder.socket());
        let (service, serves_at) = (stand_in("disconnected"), socket.clone());
        let asked = AtomicU32::new(0);
        let _starts = start_socket(&start_at, "ok", move || {
            if asked.fetch_add(1, Ordering::Relaxed) == 1 {
                service.serve(&serves_at);
            }
        });
        assert_eq!(start(&start_at, &socket).await, Ok(()));
    });
}

#[test]
fn quitting_is_answered_before_the_service_ends() {
    run(async {
        let folder = Folder::new("quit");
        let service = stand_in("connected");
        let serving = service.serve(&folder.socket());
        service.change(|s| s.refuse = Some("closed_off".into()));
        assert_eq!(quit(&folder.socket()).await, Err(Failure::refused("closed_off")));
        service.change(|s| s.refuse = None);
        assert_eq!(quit(&folder.socket()).await, Ok(()));
        serving.await.unwrap();
        assert_eq!(quit(&folder.socket()).await, Err(Failure::Stopped));
    });
}

#[test]
fn after_leaving_the_service_comes_back_in_no_space() {
    run(async {
        let folder = Folder::new("leave");
        let service = stand_in("connected");
        let serving = service.serve(&folder.socket());
        service.change(|s| s.refuse = Some("files_elsewhere".into()));
        assert_eq!(leave(&folder.socket()).await, Err(Failure::refused("files_elsewhere")));
        service.change(|s| s.refuse = None);
        assert_eq!(leave(&folder.socket()).await, Ok(()));
        serving.await.unwrap();
        service.change(|s| s.ended = false);
        service.serve(&folder.socket());
        let (send, mut heard) = unbounded_channel();
        let socket = folder.socket();
        let watching = watch(&socket, Duration::from_secs(1), move |answer| drop(send.send(answer)));
        tokio::select! {
            () = watching => {}
            answer = heard.recv() => assert_eq!(answer.unwrap().unwrap().health.unwrap().problems, ["no_space"]),
        }
    });
}

#[test]
fn a_joining_is_followed_to_its_end() {
    run(async {
        let folder = Folder::new("join");
        let socket = folder.socket();
        let service = stand_in("no space");
        service.serve(&socket);
        let request = |link: &str| api::JoinRequest {
            link: link.into(),
            name: "olya-laptop".into(),
            lan: true,
            tunnel: true,
            kill_switch: true,
        };
        assert_eq!(join(&socket, request("x")).await, Err(Failure::refused("bad_link")));
        let progress = join(&socket, request("thinkpol://join/x")).await.unwrap();
        assert_eq!((progress.state(), progress.join_code.as_str()), (JoinState::Waiting, "417 702"));

        let (send, mut moved) = unbounded_channel();
        let following = tokio::spawn({
            let socket = socket.clone();
            async move {
                let send = |progress: api::JoinProgress| send.send(progress.state()).unwrap();
                watch_join(&socket, send).await;
            }
        });
        assert_eq!(moved.recv().await, Some(JoinState::Waiting));
        service.change(|s| s.joining(JoinState::Approved));
        assert_eq!(moved.recv().await, Some(JoinState::Approved));
        service.change(|s| s.joining(JoinState::Joined));
        assert_eq!(moved.recv().await, Some(JoinState::Joined));
        following.await.unwrap();

        service.change(|s| s.joining(JoinState::Waiting));
        stop_join(&socket).await.unwrap();
        assert!(service.change(|s| s.join.is_none()));
        let calls = service.change(|s| s.calls.clone());
        assert_eq!(calls, ["Join thinkpol://join/x olya-laptop true true true", "StopJoin"]);
    });
}
