//! The service's socket, and the one that the system starts it by.

use std::io::{self, ErrorKind};
use std::path::Path;

use tokio::io::AsyncReadExt;
use tokio::net::UnixStream;

use super::Failure;

pub async fn connect(socket: &Path) -> io::Result<UnixStream> {
    UnixStream::connect(socket).await
}

pub async fn ask_to_start(start_socket: &Path, socket: &Path) -> Result<(), Failure> {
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

fn started(answer: &[u8]) -> Result<(), Failure> {
    match String::from_utf8_lossy(answer).trim() {
        "ok" => Ok(()),
        why => Err(Failure::NotStarting(why.into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ok_says_the_service_starts() {
        assert_eq!(started(b"ok\n"), Ok(()));
        assert_eq!(started(b"no config\n"), Err(Failure::NotStarting("no config".into())));
        assert_eq!(started(b""), Err(Failure::NotStarting(String::new())));
    }
}
