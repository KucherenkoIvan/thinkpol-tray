//! The service's local API: gRPC over a Unix socket, spoken with h2 directly
//! since the app needs two streams and a few single calls.

use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

use bytes::{Buf, Bytes, BytesMut};
use prost::Message;
use tokio::io::AsyncReadExt;
use tokio::net::UnixStream;
use tokio::time::{sleep, timeout};

#[allow(dead_code)]
pub mod api {
    include!(concat!(env!("OUT_DIR"), "/thinkpol.localapi.v1.rs"));
}

use api::{AddressRule, JoinProgress, RouteScope, Status};

const OPEN_TIMEOUT: Duration = Duration::from_secs(5);
const ACTION_TIMEOUT: Duration = Duration::from_secs(60);
const RETRY_AFTER: Duration = Duration::from_secs(2);
/// The service's own way up, from the start socket's answer to its first call.
const START_TIMEOUT: Duration = Duration::from_secs(20);
/// After this the start socket is asked once more: a start that came while the
/// service was still ending is answered "ok" and lost.
const START_AGAIN_AFTER: Duration = Duration::from_secs(3);
/// An administrator may add the user meanwhile.
const REFUSED_RETRY_AFTER: Duration = Duration::from_secs(10);
const MAX_MESSAGE: usize = 4 << 20;

/// The calls that change the device; each is answered with its new status.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Connect,
    Disconnect,
    KillSwitch(bool),
    AllowLocalNetwork(bool),
    ConnectOnBoot(bool),
    SplitTunnel(&'static str),
    RouteScope(RouteScope),
    Exit(String),
    Transports { node_id: String, choice: api::TransportChoice },
    AddressRules(Vec<AddressRule>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    NotInstalled,
    Stopped,
    /// What the start socket said.
    NotStarting(String),
    NotInGroup,
    NotAnswering,
    /// A code of the service's.
    Refused(String),
}

/// Hands on the status every interval, and what is wrong while there is none.
pub async fn watch(socket: &Path, interval: Duration, show: impl Fn(Result<Status, Failure>)) {
    let mut refused_before = false;
    loop {
        let failure = watch_once(socket, interval, &show).await;
        let refused = failure == Failure::NotInGroup;
        if !refused || refused_before {
            show(Err(failure));
        }
        refused_before = refused;
        sleep(if refused { REFUSED_RETRY_AFTER } else { RETRY_AFTER }).await;
    }
}

async fn watch_once(socket: &Path, interval: Duration, show: &impl Fn(Result<Status, Failure>)) -> Failure {
    let request = api::WatchStatusRequest { interval: prost_types::Duration::try_from(interval).ok() };
    let mut call = match timeout(OPEN_TIMEOUT, Call::open(socket, "WatchStatus", &request)).await {
        Ok(Ok(call)) => call,
        Ok(Err(failure)) => return failure,
        Err(_) => return Failure::NotAnswering,
    };
    loop {
        match timeout(interval + OPEN_TIMEOUT, call.next::<api::WatchStatusResponse>()).await {
            Ok(Ok(Some(answer))) => show(Ok(answer.status.unwrap_or_default())),
            Ok(Ok(None)) => return Failure::Stopped,
            Ok(Err(failure)) => return failure,
            Err(_) => return Failure::NotAnswering,
        }
    }
}

/// Hands on how the joining goes until it is over or the service stops.
pub async fn watch_join(socket: &Path, show: impl Fn(JoinProgress)) {
    let Ok(mut call) = Call::open(socket, "WatchJoin", &api::WatchJoinRequest {}).await else { return };
    while let Ok(Some(answer)) = call.next::<api::WatchJoinResponse>().await {
        show(answer.progress.unwrap_or_default());
    }
}

pub async fn act(socket: &Path, action: Action) -> Result<Status, Failure> {
    // Each of these is answered with the status as field 1.
    macro_rules! call {
        ($method:literal, $request:expr) => {
            ask::<api::GetStatusResponse>(socket, $method, &$request).await
        };
    }
    let answer = match action {
        Action::Connect => call!("Connect", api::ConnectRequest {}),
        Action::Disconnect => call!("Disconnect", api::DisconnectRequest {}),
        Action::KillSwitch(on) => call!("SetKillSwitch", api::SetKillSwitchRequest { on }),
        Action::AllowLocalNetwork(on) => call!("SetAllowLocalNetwork", api::SetAllowLocalNetworkRequest { on }),
        Action::ConnectOnBoot(on) => call!("SetConnectOnBoot", api::SetConnectOnBootRequest { on }),
        Action::SplitTunnel(name) => {
            call!("SetSplitTunnel", api::SetSplitTunnelRequest { split_tunnel: name.into() })
        }
        Action::RouteScope(scope) => {
            call!("SetRouteScope", api::SetRouteScopeRequest { route_scope: scope.into() })
        }
        Action::Exit(exit) => call!("SetExit", api::SetExitRequest { exit }),
        Action::Transports { node_id, choice } => {
            call!("SetTransports", api::SetTransportsRequest { node_id, choice: Some(choice) })
        }
        Action::AddressRules(rules) => call!("SetAddressRules", api::SetAddressRulesRequest { rules }),
    }?;
    Ok(answer.status.unwrap_or_default())
}

pub async fn join(socket: &Path, request: api::JoinRequest) -> Result<JoinProgress, Failure> {
    Ok(ask::<api::JoinResponse>(socket, "Join", &request).await?.progress.unwrap_or_default())
}

pub async fn stop_join(socket: &Path) -> Result<(), Failure> {
    ask::<api::StopJoinResponse>(socket, "StopJoin", &api::StopJoinRequest {}).await.map(drop)
}

pub async fn quit(socket: &Path) -> Result<(), Failure> {
    ask::<api::QuitResponse>(socket, "Quit", &api::QuitRequest {}).await.map(drop)
}

/// Starts a service that is down, and returns once it takes connections.
pub async fn start(start_socket: &Path, socket: &Path) -> Result<(), Failure> {
    let start = async {
        ask_to_start(start_socket, socket).await?;
        if timeout(START_AGAIN_AFTER, taking_connections(socket)).await.is_err() {
            ask_to_start(start_socket, socket).await?;
            taking_connections(socket).await;
        }
        Ok(())
    };
    timeout(START_TIMEOUT, start).await.unwrap_or(Err(Failure::NotStarting(String::new())))
}

async fn ask_to_start(start_socket: &Path, socket: &Path) -> Result<(), Failure> {
    let mut stream = UnixStream::connect(start_socket).await.map_err(|e| match e.kind() {
        ErrorKind::PermissionDenied => Failure::NotInGroup,
        ErrorKind::NotFound if !socket.exists() => Failure::NotInstalled,
        _ => Failure::Stopped,
    })?;
    let mut answer = vec![];
    let read = (&mut stream).take(1024).read_to_end(&mut answer).await;
    read.map_err(|_| Failure::NotStarting(String::new()))?;
    started(&answer)
}

async fn taking_connections(socket: &Path) {
    while UnixStream::connect(socket).await.is_err_and(|e| e.kind() != ErrorKind::PermissionDenied) {
        sleep(Duration::from_millis(200)).await;
    }
}

fn started(answer: &[u8]) -> Result<(), Failure> {
    match String::from_utf8_lossy(answer).trim() {
        "ok" => Ok(()),
        why => Err(Failure::NotStarting(why.into())),
    }
}

/// Does one call on a connection of its own, so that none waits for a
/// service that is away and runs when it comes back.
async fn ask<A: Message + Default>(socket: &Path, method: &str, request: &impl Message) -> Result<A, Failure> {
    let answer = async { Call::open(socket, method, request).await?.next().await };
    match timeout(ACTION_TIMEOUT, answer).await {
        Ok(Ok(Some(answer))) => Ok(answer),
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
    async fn open(socket: &Path, method: &str, request: &impl Message) -> Result<Call, Failure> {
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
        frame.extend((request.encoded_len() as u32).to_be_bytes());
        frame.extend(request.encode_to_vec());
        body.send_data(Bytes::from(frame), true).map_err(gone)?;

        let response = response.await.map_err(gone)?;
        // A refusal before any message comes in the headers alone.
        if response.headers().contains_key("grpc-status") {
            outcome(response.headers())?;
        }
        Ok(Call { body: response.into_body(), received: BytesMut::new() })
    }

    /// The next answer, None once the call ended well.
    async fn next<A: Message + Default>(&mut self) -> Result<Option<A>, Failure> {
        loop {
            if let Some(mut message) = self.take_message()? {
                let answer = A::decode(&mut message).map_err(|_| Failure::Refused("unreadable_answer".into()))?;
                return Ok(Some(answer));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusals_code_is_decoded() {
        assert_eq!(percent_decoded(b"a%20b%0a%zz%"), "a b\n%zz%");
    }

    #[test]
    fn only_ok_says_the_service_starts() {
        assert_eq!(started(b"ok\n"), Ok(()));
        assert_eq!(started(b"no config\n"), Err(Failure::NotStarting("no config".into())));
        assert_eq!(started(b""), Err(Failure::NotStarting(String::new())));
    }
}
