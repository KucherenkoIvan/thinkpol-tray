//! The service's local API: gRPC over a Unix socket or a pipe, spoken with h2 directly
//! since the app needs two streams and a few single calls.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

use bytes::{Buf, Bytes, BytesMut};
use prost::Message;
use tokio::time::{sleep, timeout};

#[cfg_attr(unix, path = "service/unix.rs")]
#[cfg_attr(windows, path = "service/windows.rs")]
mod local;

#[allow(dead_code)]
pub mod api {
    include!(concat!(env!("OUT_DIR"), "/thinkpol.localapi.v1.rs"));
}

use api::{AddressRule, JoinProgress, Mode, Status};

const OPEN_TIMEOUT: Duration = Duration::from_secs(5);
pub const ACTION_TIMEOUT: Duration = Duration::from_secs(60);
/// The service itself takes 10 s at most.
const REFRESH_TIMEOUT: Duration = Duration::from_secs(12);
const RETRY_AFTER: Duration = Duration::from_secs(1);
/// The service's own way up, from the start socket's answer to its first call.
const START_TIMEOUT: Duration = Duration::from_secs(20);
/// After this the start socket is asked once more: a start that came while the
/// service was still ending is answered "ok" and lost.
const START_AGAIN_AFTER: Duration = Duration::from_secs(3);
/// After a login, in which a slow disk's service may miss the system's limit and be started again.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(120);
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
    Mode(Mode),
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
    /// A code of the service's, and what the refusal says besides, by name.
    Refused(String, BTreeMap<String, String>),
}

impl Failure {
    pub fn refused(code: impl Into<String>) -> Failure {
        Failure::Refused(code.into(), BTreeMap::new())
    }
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
        sleep(if refused && refused_before { REFUSED_RETRY_AFTER } else { RETRY_AFTER }).await;
        refused_before = refused;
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
        Action::Mode(mode) => {
            call!("SetMode", api::SetModeRequest { mode: mode.into() })
        }
        Action::Exit(exit) => call!("SetExit", api::SetExitRequest { exit }),
        Action::Transports { node_id, choice } => {
            call!("SetTransports", api::SetTransportsRequest { node_id, choice: Some(choice) })
        }
        Action::AddressRules(rules) => call!("SetAddressRules", api::SetAddressRulesRequest { rules }),
    }?;
    Ok(answer.status.unwrap_or_default())
}

/// Asks how every link is now, and returns once each has answered or failed.
pub async fn refresh(socket: &Path) -> Result<Status, Failure> {
    let answer = ask::<api::RefreshResponse>(socket, "Refresh", &api::RefreshRequest {});
    let answer = timeout(REFRESH_TIMEOUT, answer).await.unwrap_or(Err(Failure::NotAnswering))?;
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

/// Out of the active space the service then starts again, in none.
pub async fn leave(socket: &Path, space_id: String) -> Result<(), Failure> {
    ask::<api::LeaveResponse>(socket, "Leave", &api::LeaveRequest { space_id }).await.map(drop)
}

/// The service then starts again in that space.
pub async fn activate(socket: &Path, space_id: String) -> Result<(), Failure> {
    let request = api::ActivateSpaceRequest { space_id };
    ask::<api::ActivateSpaceResponse>(socket, "ActivateSpace", &request).await.map(drop)
}

/// Starts a service that is down, and returns once it takes connections.
pub async fn start(start_socket: &Path, socket: &Path) -> Result<(), Failure> {
    let start = async {
        local::ask_to_start(start_socket, socket).await?;
        if timeout(START_AGAIN_AFTER, taking_connections(socket)).await.is_err() {
            local::ask_to_start(start_socket, socket).await?;
            taking_connections(socket).await;
        }
        Ok(())
    };
    timeout(START_TIMEOUT, start).await.unwrap_or(Err(Failure::NotStarting(String::new())))
}

/// Whether the app that the system opened at a login stays: with "Connect at start" on, and
/// where a service that this user has doesn't answer, which they should see.
pub async fn stays_at_login(start_socket: &Path, socket: &Path) -> bool {
    let mut refused = false;
    let answer = async {
        loop {
            match ask::<api::GetStatusResponse>(socket, "GetStatus", &api::GetStatusRequest {}).await {
                Ok(answer) => return answer.status.unwrap_or_default().connect_on_boot,
                Err(failure) => refused = failure == Failure::NotInGroup,
            }
            // On its way up the service may refuse its own group too, which this doesn't.
            if let Err(Failure::NotInstalled | Failure::NotInGroup) = start(start_socket, socket).await {
                return false;
            }
            sleep(RETRY_AFTER).await;
        }
    };
    timeout(LOGIN_TIMEOUT, answer).await.unwrap_or(!refused)
}

async fn taking_connections(socket: &Path) {
    while local::connect(socket).await.is_err_and(|e| e.kind() != ErrorKind::PermissionDenied) {
        sleep(Duration::from_millis(200)).await;
    }
}

/// Does one call on a connection of its own, so that none waits for a
/// service that is away and runs when it comes back.
async fn ask<A: Message + Default>(socket: &Path, method: &str, request: &impl Message) -> Result<A, Failure> {
    let answer = async { Call::open(socket, method, request).await?.next().await };
    match timeout(ACTION_TIMEOUT, answer).await {
        Ok(Ok(Some(answer))) => Ok(answer),
        Ok(Ok(None)) => Err(Failure::refused("empty_answer")),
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
        let stream = local::connect(socket).await.map_err(|e| match e.kind() {
            ErrorKind::PermissionDenied => Failure::NotInGroup,
            ErrorKind::NotFound | ErrorKind::ConnectionRefused => Failure::Stopped,
            _ => Failure::refused(e.to_string()),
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
                let answer = A::decode(&mut message).map_err(|_| Failure::refused("unreadable_answer"))?;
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
            return Err(Failure::refused("unreadable_answer"));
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

/// google.rpc.Status, and the ErrorInfo in its details.
#[derive(Clone, PartialEq, Message)]
pub struct RpcStatus {
    #[prost(message, repeated, tag = "3")]
    pub details: Vec<prost_types::Any>,
}

#[derive(Clone, PartialEq, Message)]
pub struct ErrorInfo {
    #[prost(btree_map = "string, string", tag = "3")]
    pub metadata: BTreeMap<String, String>,
}

impl ErrorInfo {
    pub const TYPE: &str = "type.googleapis.com/google.rpc.ErrorInfo";

    fn of(details: &[u8]) -> Option<ErrorInfo> {
        let status = RpcStatus::decode(&*base64_decoded(details)?).ok()?;
        ErrorInfo::decode(&*status.details.iter().find(|d| d.type_url == Self::TYPE)?.value).ok()
    }
}

/// Reads a gRPC status; the service puts its refusal's code in the message.
fn outcome(headers: &http::HeaderMap) -> Result<(), Failure> {
    let text = |name| headers.get(name).map(|v| percent_decoded(v.as_bytes())).unwrap_or_default();
    let (status, code) = (text("grpc-status"), text("grpc-message"));
    match (status.as_str(), code.as_str()) {
        ("0", _) => Ok(()),
        (_, "permission_denied") => Err(Failure::NotInGroup),
        (_, "") => Err(Failure::refused(format!("gRPC status {status}"))),
        _ => {
            let info = headers.get("grpc-status-details-bin").and_then(|v| ErrorInfo::of(v.as_bytes()));
            Err(Failure::Refused(code, info.unwrap_or_default().metadata))
        }
    }
}

/// None for what isn't base64; padded or not.
fn base64_decoded(text: &[u8]) -> Option<Vec<u8>> {
    let (mut out, mut bits, mut held) = (vec![], 0u32, 0);
    for &c in text.iter().take_while(|&&c| c != b'=') {
        let six = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        (bits, held) = (bits << 6 | u32::from(six), held + 6);
        if held >= 8 {
            held -= 8;
            out.push((bits >> held) as u8);
        }
    }
    Some(out)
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

    /// The header is the one Go's gRPC library sends.
    #[test]
    fn a_refusals_details_are_read() {
        let mut headers = http::HeaderMap::new();
        for (name, value) in [
            ("grpc-status", "9"),
            ("grpc-message", "start_failed"),
            (
                "grpc-status-details-bin",
                "CAkSDHN0YXJ0X2ZhaWxlZBpMCih0eXBlLmdvb2dsZWFwaXMuY29tL2dvb2dsZS5ycGMuRXJyb3JJbmZvEiAKDHN0YXJ0X2ZhaWxlZBIDZGRkGgsKBHN0ZXASA3R1bg",
            ),
        ] {
            headers.insert(name, value.parse().unwrap());
        }
        let details = [("step".into(), "tun".into())].into();
        assert_eq!(outcome(&headers), Err(Failure::Refused("start_failed".into(), details)));
    }

    #[test]
    fn base64_comes_with_padding_or_without() {
        for (text, bytes) in
            [("", ""), ("Zg==", "f"), ("Zg", "f"), ("Zm8", "fo"), ("Zm9v", "foo"), ("Pz8/Pj4+", "???>>>")]
        {
            assert_eq!(base64_decoded(text.as_bytes()).as_deref(), Some(bytes.as_bytes()), "{text}");
        }
        assert_eq!(base64_decoded(b"Zg-_"), None);
    }
}
