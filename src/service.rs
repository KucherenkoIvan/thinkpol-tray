//! The service's local API: gRPC over a Unix socket, spoken with h2 directly
//! since the tray needs one stream and a few single calls.

use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

use bytes::{Buf, Bytes, BytesMut};
use prost::Message;
use tokio::net::UnixStream;
use tokio::time::{sleep, timeout};

#[allow(dead_code)]
pub mod api {
    include!(concat!(env!("OUT_DIR"), "/thinkpol.localapi.v1.rs"));
}

use api::{HealthLevel, Mode, RouteScope, Tunnel};

const OPEN_TIMEOUT: Duration = Duration::from_secs(5);
const ACTION_TIMEOUT: Duration = Duration::from_secs(60);
const RETRY_AFTER: Duration = Duration::from_secs(3);
const MAX_MESSAGE: usize = 4 << 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Connect,
    Disconnect,
    KillSwitch(bool),
    AllowLan(bool),
    ConnectOnBoot(bool),
    SplitTunnel(&'static str),
}

/// What the tray shows; made only of text safe to show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub headline: String,
    pub icon: Icon,
    pub problems: Vec<String>,
    /// None when there is nothing to control: no service, or a server.
    pub controls: Option<Controls>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Icon {
    #[default]
    Unknown,
    Up,
    Down,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Controls {
    /// Meant to be up, whether or not it is.
    pub wanted_up: bool,
    pub kill_switch: bool,
    /// Off, or on but not in place.
    pub exposed: bool,
    /// Why the kill switch can't be on, or isn't as meant.
    pub kill_switch_note: String,
    pub kill_switch_available: bool,
    pub allow_lan: bool,
    pub connect_on_boot: bool,
    pub split_tunnel: String,
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    Stopped,
    NotInGroup,
    NotAnswering,
    Refused(String),
}

impl Failure {
    pub fn text(&self) -> String {
        match self {
            Failure::Stopped => "Service stopped".into(),
            Failure::NotInGroup => "Not in the thinkpol group".into(),
            Failure::NotAnswering => "Service not answering".into(),
            Failure::Refused(code) => words(code),
        }
    }
}

/// Shows the status every interval, and what is wrong while there is none.
pub async fn watch(socket: &Path, interval: Duration, show: impl Fn(View)) {
    loop {
        let failure = watch_once(socket, interval, &show).await;
        show(View { headline: failure.text(), ..View::default() });
        sleep(RETRY_AFTER).await;
    }
}

async fn watch_once(socket: &Path, interval: Duration, show: &impl Fn(View)) -> Failure {
    let request = api::WatchStatusRequest { interval: prost_types::Duration::try_from(interval).ok() };
    let mut call = match timeout(OPEN_TIMEOUT, Call::open(socket, "WatchStatus", request.encode_to_vec())).await {
        Ok(Ok(call)) => call,
        Ok(Err(failure)) => return failure,
        Err(_) => return Failure::NotAnswering,
    };
    loop {
        match timeout(interval + OPEN_TIMEOUT, call.next()).await {
            Ok(Ok(Some(status))) => show(view(&status)),
            Ok(Ok(None)) => return Failure::Stopped,
            Ok(Err(failure)) => return failure,
            Err(_) => return Failure::NotAnswering,
        }
    }
}

/// Does one action on a connection of its own, so that none waits for a
/// service that is away and runs when it comes back.
pub async fn act(socket: &Path, action: Action) -> Result<View, Failure> {
    let (method, request) = match action {
        Action::Connect => ("Connect", vec![]),
        Action::Disconnect => ("Disconnect", vec![]),
        Action::KillSwitch(on) => ("SetKillSwitch", api::SetKillSwitchRequest { on }.encode_to_vec()),
        Action::AllowLan(on) => ("SetAllowLAN", api::SetAllowLanRequest { on }.encode_to_vec()),
        Action::ConnectOnBoot(on) => ("SetConnectOnBoot", api::SetConnectOnBootRequest { on }.encode_to_vec()),
        Action::SplitTunnel(name) => {
            ("SetSplitTunnel", api::SetSplitTunnelRequest { split_tunnel: name.into() }.encode_to_vec())
        }
    };
    let answer = async { Call::open(socket, method, request).await?.next().await };
    match timeout(ACTION_TIMEOUT, answer).await {
        Ok(Ok(Some(status))) => Ok(view(&status)),
        Ok(Ok(None)) => Err(Failure::Refused("empty_answer".into())),
        Ok(Err(failure)) => Err(failure),
        Err(_) => Err(Failure::NotAnswering),
    }
}

/// A call in progress, its connection closed when it is dropped.
struct Call {
    body: h2::RecvStream,
    received: BytesMut,
}

impl Call {
    async fn open(socket: &Path, method: &str, request: Vec<u8>) -> Result<Call, Failure> {
        let stream = UnixStream::connect(socket).await.map_err(|e| match e.kind() {
            ErrorKind::PermissionDenied => Failure::NotInGroup,
            ErrorKind::NotFound | ErrorKind::ConnectionRefused => Failure::Stopped,
            _ => Failure::Refused(e.to_string()),
        })?;
        let (mut client, connection) = h2::client::handshake(stream).await.map_err(gone)?;
        tokio::spawn(connection);

        let head = http::Request::post(format!("http://localhost/thinkpol.localapi.v1.LocalService/{method}"))
            .version(http::Version::HTTP_2)
            .header("content-type", "application/grpc")
            .header("te", "trailers")
            .body(())
            .expect("a fixed request is valid");
        let (response, mut body) = client.send_request(head, false).map_err(gone)?;
        let mut frame = vec![0];
        frame.extend((request.len() as u32).to_be_bytes());
        frame.extend(request);
        body.send_data(Bytes::from(frame), true).map_err(gone)?;

        let response = response.await.map_err(gone)?;
        // A refusal before any message comes in the headers alone.
        if response.headers().contains_key("grpc-status") {
            outcome(response.headers())?;
        }
        Ok(Call { body: response.into_body(), received: BytesMut::new() })
    }

    /// The next status, None once the call ended well. Every answer the tray
    /// gets, a stream's too, is one message with the status as its field 1.
    async fn next(&mut self) -> Result<Option<api::Status>, Failure> {
        loop {
            if let Some(mut message) = self.take_message()? {
                let answer = api::GetStatusResponse::decode(&mut message)
                    .map_err(|_| Failure::Refused("unreadable_answer".into()))?;
                return Ok(Some(answer.status.unwrap_or_default()));
            }
            match self.body.data().await {
                Some(chunk) => {
                    let chunk = chunk.map_err(gone)?;
                    self.body.flow_control().release_capacity(chunk.len()).map_err(gone)?;
                    self.received.extend_from_slice(&chunk);
                }
                None => {
                    let trailers = self.body.trailers().await.map_err(gone)?;
                    outcome(&trailers.ok_or(Failure::Stopped)?)?;
                    return Ok(None);
                }
            }
        }
    }

    fn take_message(&mut self) -> Result<Option<BytesMut>, Failure> {
        let Some(head) = self.received.first_chunk::<5>() else { return Ok(None) };
        let size = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
        if head[0] != 0 || size > MAX_MESSAGE {
            return Err(Failure::Refused("unreadable_answer".into()));
        }
        if self.received.len() < 5 + size {
            return Ok(None);
        }
        self.received.advance(5);
        Ok(Some(self.received.split_to(size)))
    }
}

fn gone(_: h2::Error) -> Failure {
    Failure::Stopped
}

/// Reads a gRPC status; the service puts its refusal's code in the message.
fn outcome(headers: &http::HeaderMap) -> Result<(), Failure> {
    let text = |name| headers.get(name).map(|v| percent_decoded(v.as_bytes())).unwrap_or_default();
    let (status, code) = (text("grpc-status"), text("grpc-message"));
    match (status.as_str(), code.as_str()) {
        ("0", _) => Ok(()),
        (_, "permission_denied") => Err(Failure::NotInGroup),
        (_, "") => Err(Failure::Refused(format!("gRPC status {status}"))),
        _ => Err(Failure::Refused(code)),
    }
}

fn percent_decoded(raw: &[u8]) -> String {
    let mut out = Vec::with_capacity(raw.len());
    let mut rest = raw;
    while let Some((&byte, tail)) = rest.split_first() {
        let escaped = tail.get(..2).filter(|_| byte == b'%');
        match escaped.and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()) {
            Some(decoded) => {
                out.push(decoded);
                rest = &tail[2..];
            }
            None => {
                out.push(byte);
                rest = tail;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The service's strings as the menu shows them: no control characters or
/// bidirectional overrides, which could make a line read as another, and
/// short enough for a line.
fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .take(100)
        .collect()
}

/// A code of the service's as words: "no_link_up" is "No link up".
fn words(code: &str) -> String {
    let text = clean(code).replace('_', " ").replace(':', ": ");
    let mut chars = text.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

fn view(status: &api::Status) -> View {
    let (relays, up) = status.reach.as_ref().map_or((0, 0), |r| (r.relays, r.relays_up));
    let (headline, icon) = match status.tunnel() {
        Tunnel::Running if relays > 0 && up == 0 => ("No relay answers", Icon::Down),
        Tunnel::Running => ("Connected", Icon::Up),
        Tunnel::Serving => ("Serving", Icon::Up),
        Tunnel::Stopped => ("Disconnected", Icon::Down),
        Tunnel::Starting => ("Connecting", Icon::Down),
        Tunnel::Retrying => ("Retrying", Icon::Down),
        Tunnel::Removed => ("Removed from the space", Icon::Down),
        Tunnel::Unspecified => ("Unknown state", Icon::Unknown),
    };
    let health = status.health.clone().unwrap_or_default();
    let mut problems: Vec<String> = health.problems.iter().map(|p| words(p)).collect();
    problems.extend(health.dns_causes.iter().map(|c| clean(c)));
    if problems.is_empty() && matches!(health.level(), HealthLevel::Degraded | HealthLevel::Down) {
        problems.push("Not healthy".into());
    }

    let controls = (status.mode() == Mode::Device).then(|| {
        let kill_switch = status.kill_switch.clone().unwrap_or_default();
        let available = status.route_scope() != RouteScope::Overlay;
        Controls {
            wanted_up: status.tunnel() != Tunnel::Stopped,
            kill_switch: kill_switch.on,
            exposed: !(kill_switch.on && kill_switch.enforced),
            kill_switch_note: if available {
                clean(&kill_switch.error).replace('_', " ")
            } else {
                "overlay only".into()
            },
            kill_switch_available: available,
            allow_lan: kill_switch.allow_lan,
            connect_on_boot: status.connect_on_boot,
            split_tunnel: status.split_tunnel.clone(),
        }
    });
    View { headline: headline.into(), icon, problems, controls }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_lose_what_could_disguise_them() {
        assert_eq!(clean("a\x1b[31mb\u{202e}c\nd\u{85}"), "a[31mbcd");
        assert_eq!(words("start_failed:tun"), "Start failed: tun");
        assert_eq!(percent_decoded(b"a%20b%0a%zz%"), "a b\n%zz%");
    }

    #[test]
    fn a_kill_switch_on_but_not_in_place_is_exposed() {
        let mut status = api::Status { mode: Mode::Device.into(), ..Default::default() };
        let exposed = |s: &api::Status| view(s).controls.unwrap().exposed;
        assert!(exposed(&status));
        status.kill_switch = Some(api::KillSwitch { on: true, ..Default::default() });
        assert!(exposed(&status));
        status.kill_switch = Some(api::KillSwitch { on: true, enforced: true, ..Default::default() });
        assert!(!exposed(&status));
    }

    #[test]
    fn a_running_tunnel_no_relay_answers_is_not_connected() {
        let mut status = api::Status { tunnel: Tunnel::Running.into(), ..Default::default() };
        assert_eq!(view(&status).icon, Icon::Up);
        status.reach = Some(api::Reach { relays: 2, ..Default::default() });
        assert_eq!(view(&status).icon, Icon::Down);
    }
}
