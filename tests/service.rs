//! The tray's client against the stand-in, never the real service.

#[path = "../src/service.rs"]
#[allow(dead_code)]
mod service;
mod standin;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use service::{Action, Failure, Icon, View, act, watch};
use standin::StandIn;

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
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(test: impl Future<Output = ()>) {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(test);
}

fn watching(socket: &Path) -> Receiver<View> {
    let (send, views) = channel();
    let socket = socket.to_owned();
    tokio::spawn(async move {
        watch(&socket, Duration::from_millis(20), |view| drop(send.send(view))).await;
    });
    views
}

async fn until(views: &Receiver<View>, wanted: impl Fn(&View) -> bool) -> View {
    let search = async {
        loop {
            match views.try_recv() {
                Ok(view) if wanted(&view) => return view,
                Ok(_) => {}
                Err(_) => tokio::time::sleep(Duration::from_millis(5)).await,
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), search).await.expect("the view wanted never came")
}

#[test]
fn every_action_reaches_the_service_and_shows() {
    run(async {
        let folder = Folder::new("actions");
        let service = StandIn::new();
        service.serve(&folder.socket());
        let mut shown = View::default();
        for action in [
            Action::Connect,
            Action::KillSwitch(false),
            Action::AllowLan(true),
            Action::ConnectOnBoot(true),
            Action::SplitTunnel("domestic-direct"),
        ] {
            shown = act(&folder.socket(), action).await.unwrap();
        }
        let controls = shown.controls.unwrap();
        assert_eq!(shown.icon, Icon::Up);
        assert!(controls.exposed && !controls.kill_switch && controls.allow_lan && controls.connect_on_boot);
        assert_eq!(controls.split_tunnel, "domestic-direct");
        assert_eq!(act(&folder.socket(), Action::Disconnect).await.unwrap().icon, Icon::Down);
        assert_eq!(
            service.change(|s| s.calls.clone()),
            [
                "Connect",
                "SetKillSwitch false",
                "SetAllowLAN true",
                "SetConnectOnBoot true",
                "SetSplitTunnel domestic-direct",
                "Disconnect"
            ]
        );
    });
}

#[test]
fn a_refusal_says_why() {
    run(async {
        let folder = Folder::new("refusal");
        let service = StandIn::new();
        service.change(|s| s.refuse = Some("start_failed:tun".into()));
        service.serve(&folder.socket());
        let failure = act(&folder.socket(), Action::Connect).await.unwrap_err();
        assert_eq!(failure, Failure::Refused("start_failed:tun".into()));
    });
}

#[test]
fn watching_follows_changes_and_a_restart() {
    run(async {
        let folder = Folder::new("watch");
        let views = watching(&folder.socket());
        until(&views, |v| v.headline == Failure::Stopped.text()).await;

        let service = StandIn::new();
        let serving = service.serve(&folder.socket());
        until(&views, |v| v.icon == Icon::Down).await;
        service.change(|s| {
            s.status.tunnel = service::api::Tunnel::Running.into();
            s.status.health.get_or_insert_default().problems = vec!["apply_failed\x1b".into()];
        });
        let view = until(&views, |v| v.icon == Icon::Up).await;
        assert_eq!(view.problems, ["Apply failed"]);

        serving.abort();
        let view = until(&views, |v| v.icon == Icon::Unknown).await;
        assert_eq!((view.headline, view.controls), (Failure::Stopped.text(), None));
    });
}

#[test]
fn not_in_the_group_is_told_from_stopped() {
    use std::os::unix::fs::PermissionsExt;
    run(async {
        let folder = Folder::new("group");
        let service = StandIn::new();
        service.change(|s| s.closed = true);
        service.serve(&folder.socket());
        assert_eq!(act(&folder.socket(), Action::Connect).await.unwrap_err(), Failure::NotInGroup);

        // The folder's own gate, which the service's calls come after.
        std::fs::set_permissions(&folder.0, std::fs::Permissions::from_mode(0o000)).unwrap();
        let refused = act(&folder.socket(), Action::Connect).await.unwrap_err();
        std::fs::set_permissions(&folder.0, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(refused, Failure::NotInGroup);
    });
}
