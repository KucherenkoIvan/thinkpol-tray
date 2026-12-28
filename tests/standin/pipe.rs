//! The stand-in's end of a pipe, as the service makes its own.

use std::io;
use std::mem::replace;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;

/// The service's, but that everyone may call.
const OPEN_TO: &str = "O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;0x120083;;;WD)";

pub struct Listener {
    path: PathBuf,
    /// The end that waits for the next caller.
    next: NamedPipeServer,
}

impl Listener {
    pub fn bind(path: &Path) -> io::Result<Listener> {
        Ok(Listener { path: path.into(), next: end(path, true)? })
    }

    pub async fn accept(&mut self) -> io::Result<(NamedPipeServer, ())> {
        self.next.connect().await?;
        Ok((replace(&mut self.next, end(&self.path, false)?), ()))
    }
}

fn end(path: &Path, first: bool) -> io::Result<NamedPipeServer> {
    let open_to = thinkpol_tray::win::wide(OPEN_TO);
    let mut descriptor = null_mut();
    // SAFETY: the descriptor stays for good, small as it is.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(open_to.as_ptr(), 1, &mut descriptor, null_mut()) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let options = &mut ServerOptions::new();
        options.first_pipe_instance(first).create_with_security_attributes_raw(path, (&raw mut attributes).cast())
    }
}
