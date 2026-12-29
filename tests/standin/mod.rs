//! A stand-in for the thinkpol service: its local API and its start socket,
//! changing nothing but its own state.
#![allow(dead_code)] // the tests and the example use a part each

#[cfg(windows)]
mod pipe;
pub mod scenes;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use prost::Message;
use tokio::io::{AsyncRead, AsyncWrite};
#[cfg(unix)]
use tokio::net::UnixListener as Listener;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::service::api::{self, ConnectionState, JoinProgress, JoinState, Mode, Status};
use crate::service::{ErrorInfo, RpcStatus};

#[cfg(windows)]
use pipe::Listener;

type Change = Box<dyn FnOnce(&mut State)>;

#[derive(Clone)]
pub struct StandIn {
    state: Arc<Mutex<State>>,
    /// Wakes those who watch the joining.
    joining_moved: Arc<Notify>,
}

#[derive(Default)]
pub struct State {
    pub status: Status,
    /// The spaces that aren't active, each as it would be; one without a mode can't be read.
    pub others: Vec<Status>,
    pub join: Option<JoinProgress>,
    /// The calls taken, in order.
    pub calls: Vec<String>,
    /// Refuse every action with this code; after a space comes a detail, `name=value`.
    pub refuse: Option<String>,
    /// Refuse every call, as for a caller outside the group.
    pub closed: bool,
    /// How long connecting takes.
    pub connects_in: Duration,
    /// How long a refresh takes.
    pub refreshes_in: Duration,
    /// The service is gone once the answer to the last call is out.
    pub ended: bool,
}

impl StandIn {
    pub fn new(state: State) -> StandIn {
        StandIn { state: Arc::new(Mutex::new(state)), joining_moved: Arc::default() }
    }

    pub fn change<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
        let mut state = self.state.lock().unwrap();
        let before = state.join.clone();
        let result = change(&mut state);
        if state.join != before {
            self.joining_moved.notify_waiters();
        }
        result
    }

    /// Serves until the returned task is aborted, or a call ends the service.
    pub fn serve(&self, socket: &Path) -> JoinHandle<()> {
        let _ = std::fs::remove_file(socket);
        #[allow(unused_mut)]
        let mut listener = Listener::bind(socket).expect("the socket's folder is there");
        let service = self.clone();
        tokio::spawn(async move {
            // Dropped with this task, and the connections with it.
            let mut connections = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    Ok((stream, _)) = listener.accept() => drop(connections.spawn(service.clone().connection(stream))),
                    Some(_) = connections.join_next() => {}
                }
                if service.change(|s| s.ended) {
                    return;
                }
            }
        })
    }

    async fn connection(self, stream: impl AsyncRead + AsyncWrite + Unpin) {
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

        let refusal = self.change(|state| {
            if state.closed { Some("permission_denied socket=api.sock".into()) } else { state.act(&method, &message) }
        });
        if let Some(refusal) = refusal {
            let (code, detail) = refusal.split_once(' ').unwrap_or((&refusal, ""));
            let metadata = detail.split_once('=').map(|(name, value)| (name.into(), value.into()));
            let info = ErrorInfo { metadata: metadata.into_iter().collect() }.encode_to_vec();
            let status =
                RpcStatus { details: vec![prost_types::Any { type_url: ErrorInfo::TYPE.into(), value: info }] };
            let head = http::Response::builder()
                .header("content-type", "application/grpc")
                .header("grpc-status", if code == "permission_denied" { "7" } else { "9" })
                .header("grpc-message", code)
                .header("grpc-status-details-bin", base64(&status.encode_to_vec()))
                .body(())
                .unwrap();
            let _ = respond.send_response(head, true);
            return;
        }
        if method == "Refresh" {
            tokio::time::sleep(self.change(|s| s.refreshes_in)).await;
        }
        if method == "Connect" {
            tokio::time::sleep(self.change(|s| s.connects_in)).await;
            // Unless it was disconnected meanwhile.
            self.change(|s| {
                if s.status.connection() == ConnectionState::Starting {
                    s.status.connection = ConnectionState::Running.into()
                }
            });
        }

        let head = http::Response::builder().header("content-type", "application/grpc").body(()).unwrap();
        let Ok(mut out) = respond.send_response(head, false) else { return };
        loop {
            let moved = self.joining_moved.notified();
            let (answer, last) = self.change(|state| state.answer(&method));
            let mut frame = vec![0];
            frame.extend((answer.len() as u32).to_be_bytes());
            frame.extend(answer);
            if out.send_data(frame.into(), false).is_err() {
                return;
            }
            match method.as_str() {
                "WatchStatus" => {
                    let interval = api::WatchStatusRequest::decode(&*message).unwrap().interval;
                    tokio::time::sleep(interval.map_or(Duration::from_secs(1), |i| i.try_into().unwrap())).await;
                }
                "WatchJoin" if !last => moved.await,
                _ => break,
            }
        }
        let _ = out.send_trailers(http::HeaderMap::from_iter([(
            http::HeaderName::from_static("grpc-status"),
            http::HeaderValue::from_static("0"),
        )]));
    }
}

/// Without padding, as the service writes it.
fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let digits = |three: &[u8]| {
        let bits = three.iter().fold(0, |bits, &b| bits << 8 | u32::from(b)) << (8 * (3 - three.len()));
        (0..=three.len()).map(move |i| DIGITS[(bits >> (18 - 6 * i) & 63) as usize] as char).collect::<String>()
    };
    bytes.chunks(3).map(digits).collect()
}

/// Plays the system's start socket: says `answer` to whoever connects, and
/// calls `start` when that is "ok". Windows has its service manager for it.
#[cfg(unix)]
pub fn start_socket(socket: &Path, answer: &'static str, start: impl Fn() + Send + 'static) -> JoinHandle<()> {
    let _ = std::fs::remove_file(socket);
    let listener = Listener::bind(socket).expect("the socket's folder is there");
    tokio::spawn(async move {
        use tokio::io::AsyncWriteExt;
        while let Ok((mut stream, _)) = listener.accept().await {
            if answer == "ok" {
                start();
            }
            let _ = stream.write_all(answer.as_bytes()).await;
        }
    })
}

impl State {
    /// A call's answer now, and whether a watched joining ends with it.
    fn answer(&mut self, method: &str) -> (Vec<u8>, bool) {
        let progress = self.join.clone();
        match method {
            "Join" => (api::JoinResponse { progress }.encode_to_vec(), true),
            "WatchJoin" => {
                let last = progress.as_ref().is_none_or(|p| p.state() as i32 >= JoinState::Joined as i32);
                (api::WatchJoinResponse { progress }.encode_to_vec(), last)
            }
            "Quit" | "Leave" | "StopJoin" | "ActivateSpace" => (vec![], true),
            _ => (api::GetStatusResponse { status: Some(self.status.clone()) }.encode_to_vec(), true),
        }
    }

    /// Takes a call, returning the code it is refused with.
    fn act(&mut self, method: &str, message: &[u8]) -> Option<String> {
        match method {
            "GetStatus" | "WatchStatus" => return None,
            "WatchJoin" => return self.join.is_none().then(|| "not_joining".into()),
            _ => {}
        }
        fn read<M: Message + Default>(message: &[u8]) -> M {
            M::decode(message).expect("the app sends what the call takes")
        }
        // The calls with a toggle have the same request.
        let on = || read::<api::SetKillSwitchRequest>(message).on;
        let (call, change): (String, Change) = match method {
            "Connect" => (String::new(), Box::new(|s| s.status.connection = ConnectionState::Starting.into())),
            "Disconnect" => (String::new(), Box::new(|s| s.status.connection = ConnectionState::Stopped.into())),
            "SetKillSwitch" => {
                let on = on();
                let set = move |s: &mut State| {
                    let kill_switch = s.status.kill_switch.get_or_insert_default();
                    (kill_switch.on, kill_switch.enforced) = (on, true);
                };
                (on.to_string(), Box::new(set))
            }
            "SetAllowLocalNetwork" => {
                let on = on();
                (
                    on.to_string(),
                    Box::new(move |s| s.status.kill_switch.get_or_insert_default().allow_local_network = on),
                )
            }
            "SetConnectOnBoot" => {
                let on = on();
                (on.to_string(), Box::new(move |s| s.status.connect_on_boot = on))
            }
            "SetSplitTunnel" => {
                let name = read::<api::SetSplitTunnelRequest>(message).split_tunnel;
                (name.clone(), Box::new(|s| s.status.split_tunnel = name))
            }
            "SetMode" => {
                let scope = read::<api::SetModeRequest>(message).mode();
                if scope == Mode::Tunnel && self.status.exits.is_empty() {
                    return Some("no_exit".into());
                }
                (scope.as_str_name().into(), Box::new(move |s| s.status.mode = scope.into()))
            }
            "SetExit" => {
                let exit = read::<api::SetExitRequest>(message).exit;
                (exit.clone(), Box::new(|s| s.status.exit = exit))
            }
            "SetTransports" => {
                let api::SetTransportsRequest { node_id, choice } = read(message);
                let choice = choice.unwrap_or_default();
                let said = if choice.off { "off".into() } else { choice.order.join(" ") };
                (format!("{node_id} {said}"), Box::new(move |s| s.set_transports(&node_id, choice)))
            }
            "SetAddressRules" => {
                let rules = read::<api::SetAddressRulesRequest>(message).rules;
                if rules.iter().any(|r| !r.prefix.starts_with(|c: char| c.is_ascii_hexdigit())) {
                    return Some("bad_address_rule".into());
                }
                let said: Vec<_> = rules.iter().map(|r| format!("{} {}", r.prefix, r.action().as_str_name())).collect();
                (said.join(", "), Box::new(|s| s.status.address_rules = rules))
            }
            "Join" => {
                let r = read::<api::JoinRequest>(message);
                if !r.link.starts_with("thinkpol://join/") {
                    return Some("bad_link".into());
                }
                if let Some(space) = self.status.spaces.iter().find(|s| r.link.ends_with(&s.id)) {
                    return Some(format!("already_in_space space={}", space.id));
                }
                let mut said = format!("{} {} {} {} {}", r.link, r.name, r.lan, r.tunnel, r.kill_switch);
                if r.connect_on_boot.is_some() {
                    said += &format!(", connects at start: {:?}", r.connect_on_boot);
                }
                let join = |s: &mut State| {
                    s.go(scenes::no_space());
                    s.joining(JoinState::Waiting);
                };
                (said, Box::new(join))
            }
            "StopJoin" => {
                let stop = |s: &mut State| {
                    s.join = None;
                    s.status.health.get_or_insert_default().problems = vec!["no_space".into()];
                };
                (String::new(), Box::new(stop))
            }
            "Refresh" => (String::new(), Box::new(|_| {})),
            "Quit" => (String::new(), Box::new(|s| s.ended = true)),
            "Leave" => {
                let id = read::<api::LeaveRequest>(message).space_id;
                if !self.status.spaces.iter().any(|s| s.id == id) {
                    return Some("unknown_space".into());
                }
                let leave = |id: String| {
                    move |s: &mut State| {
                        if s.status.space_id == id {
                            s.go(scenes::no_space());
                        }
                        s.others.retain(|other| other.space_id != id);
                        s.list();
                    }
                };
                (id.clone(), Box::new(leave(id)))
            }
            "ActivateSpace" => {
                let id = read::<api::ActivateSpaceRequest>(message).space_id;
                let Some(at) = self.others.iter().position(|other| other.space_id == id) else {
                    return Some("unknown_space".into());
                };
                let activate = move |s: &mut State| {
                    let mut other = s.others.remove(at);
                    other.connection = s.status.connection;
                    other.kill_switch = s.status.kill_switch.clone();
                    s.join = None;
                    s.go(other);
                };
                (id, Box::new(activate))
            }
            _ => return Some("unimplemented".into()),
        };
        self.calls.push(format!("{method} {call}").trim_end().to_owned());
        if self.refuse.is_none() {
            change(self);
        }
        self.refuse.clone()
    }

    /// Has the service end, to go on as this; the space it was in stays the machine's.
    fn go(&mut self, status: Status) {
        self.ended = self.status.space_id != status.space_id;
        let was = std::mem::replace(&mut self.status, status);
        if !was.space_id.is_empty() {
            self.others.push(was);
        }
        self.list();
    }

    /// Puts the machine's spaces into the status.
    pub fn list(&mut self) {
        let active = Some(&self.status).filter(|s| !s.space_id.is_empty());
        let space = |s: &Status, active| api::Space {
            id: s.space_id.clone(),
            active,
            name: s.space_name.clone(),
            mode: s.mode,
            unreadable: s.mode() == Mode::Unspecified,
        };
        let others = self.others.iter().map(|s| space(s, false));
        let mut spaces: Vec<_> = active.map(|s| space(s, true)).into_iter().chain(others).collect();
        spaces.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
        self.status.spaces = spaces;
    }

    /// Turning off the last one that is on disconnects instead.
    fn set_transports(&mut self, node_id: &str, choice: api::TransportChoice) {
        let is_off = |r: &api::EntryNode| r.choice.as_ref().is_some_and(|c| c.off);
        if choice.off && self.status.entry_nodes.iter().all(|r| r.node_id == node_id || is_off(r)) {
            self.status.connection = ConnectionState::Stopped.into();
            return;
        }
        for entry_node in self.status.entry_nodes.iter_mut().filter(|r| r.node_id == node_id) {
            entry_node.choice = Some(choice.clone());
        }
    }

    /// The joining gets to this state, and the machine into the space with it.
    pub fn joining(&mut self, state: JoinState) {
        let (join_code, until) = scenes::join_code_and_end();
        self.join = Some(JoinProgress { state: state.into(), join_code, until, ..Default::default() });
        let going = matches!(state, JoinState::Connecting | JoinState::Waiting | JoinState::Approved);
        match state {
            JoinState::Joined => {
                self.status = scenes::connected();
                if self.others.iter().any(|other| other.space_id == self.status.space_id) {
                    (self.status.space_id, self.status.space_name) = (scenes::id("0c"), "friends".into());
                }
                self.list();
            }
            _ => {
                let problem = if going { "joining" } else { "no_space" };
                self.status.health.get_or_insert_default().problems = vec![problem.into()];
            }
        }
    }
}
