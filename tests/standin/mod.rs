//! A stand-in for the thinkpol service: its local API on a socket of the
//! test's, changing nothing but its own state.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use prost::Message;
use tokio::net::{UnixListener, UnixStream};

use crate::service::api::{self, Mode, Status, Tunnel};

#[derive(Clone)]
pub struct StandIn(Arc<Mutex<State>>);

pub struct State {
    pub status: Status,
    /// The calls taken, in order.
    pub calls: Vec<String>,
    /// Refuse every action with this code.
    pub refuse: Option<String>,
    /// Refuse every call, as for a caller outside the group.
    pub closed: bool,
}

impl StandIn {
    pub fn new() -> StandIn {
        let status = Status {
            mode: Mode::Device.into(),
            tunnel: Tunnel::Stopped.into(),
            split_tunnel: "space".into(),
            kill_switch: Some(api::KillSwitch { on: true, enforced: true, active: true, ..Default::default() }),
            reach: Some(api::Reach { relays: 2, relays_up: 2, ..Default::default() }),
            ..Default::default()
        };
        StandIn(Arc::new(Mutex::new(State { status, calls: vec![], refuse: None, closed: false })))
    }

    pub fn change<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
        change(&mut self.0.lock().unwrap())
    }

    /// Serves until the returned task is aborted.
    pub fn serve(&self, socket: &Path) -> tokio::task::JoinHandle<()> {
        let listener = UnixListener::bind(socket).expect("the socket is free");
        let service = self.clone();
        tokio::spawn(async move {
            // Dropped with this task, and the connections with it.
            let mut connections = tokio::task::JoinSet::new();
            while let Ok((stream, _)) = listener.accept().await {
                connections.spawn(service.clone().connection(stream));
            }
        })
    }

    async fn connection(self, stream: UnixStream) {
        let mut calls = tokio::task::JoinSet::new();
        let Ok(mut connection) = h2::server::handshake(stream).await else { return };
        while let Some(Ok((request, respond))) = connection.accept().await {
            calls.spawn(self.clone().call(request, respond));
        }
    }

    async fn call(self, request: http::Request<h2::RecvStream>, mut respond: h2::server::SendResponse<Bytes>) {
        let method = request.uri().path().rsplit('/').next().unwrap_or_default().to_owned();
        let mut body = request.into_body();
        let mut frame = BytesMut::new();
        while let Some(Ok(chunk)) = body.data().await {
            frame.extend_from_slice(&chunk);
        }
        let message = frame.split_off(5);

        let refusal = self
            .change(|state| if state.closed { Some("permission_denied".into()) } else { state.act(&method, &message) });
        if let Some(code) = refusal {
            let head = http::Response::builder()
                .header("content-type", "application/grpc")
                .header("grpc-status", if code == "permission_denied" { "7" } else { "9" })
                .header("grpc-message", code)
                .body(())
                .unwrap();
            let _ = respond.send_response(head, true);
            return;
        }

        let head = http::Response::builder().header("content-type", "application/grpc").body(()).unwrap();
        let Ok(mut out) = respond.send_response(head, false) else { return };
        loop {
            let answer = api::GetStatusResponse { status: Some(self.change(|s| s.status.clone())) }.encode_to_vec();
            let mut frame = vec![0];
            frame.extend((answer.len() as u32).to_be_bytes());
            frame.extend(answer);
            if out.send_data(frame.into(), false).is_err() {
                return;
            }
            if method != "WatchStatus" {
                break;
            }
            let interval = api::WatchStatusRequest::decode(message.clone()).unwrap().interval;
            tokio::time::sleep(interval.map_or(Duration::from_secs(1), |i| i.try_into().unwrap())).await;
        }
        let _ = out.send_trailers(http::HeaderMap::from_iter([(
            http::HeaderName::from_static("grpc-status"),
            http::HeaderValue::from_static("0"),
        )]));
    }
}

impl State {
    /// Takes a call, returning the code it is refused with.
    fn act(&mut self, method: &str, message: &[u8]) -> Option<String> {
        if method == "WatchStatus" {
            return None;
        }
        // The four calls with a toggle have the same request.
        let on = api::SetKillSwitchRequest::decode(message).map(|r| r.on).unwrap_or_default();
        let split = api::SetSplitTunnelRequest::decode(message).map(|r| r.split_tunnel).unwrap_or_default();
        self.calls.push(match method {
            "SetSplitTunnel" => format!("{method} {split}"),
            _ if method.starts_with("Set") => format!("{method} {on}"),
            _ => method.to_owned(),
        });
        if self.refuse.is_some() {
            return self.refuse.clone();
        }
        let kill_switch = self.status.kill_switch.get_or_insert_default();
        match method {
            "Connect" => self.status.tunnel = Tunnel::Running.into(),
            "Disconnect" => self.status.tunnel = Tunnel::Stopped.into(),
            "SetKillSwitch" => (kill_switch.on, kill_switch.enforced) = (on, true),
            "SetAllowLAN" => kill_switch.allow_lan = on,
            "SetConnectOnBoot" => self.status.connect_on_boot = on,
            "SetSplitTunnel" => self.status.split_tunnel = split,
            _ => return Some("unimplemented".into()),
        }
        None
    }
}
