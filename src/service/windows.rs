//! The service's pipe, and Windows' service manager, which starts it.

use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, IntoRawHandle};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::time::Duration;

use tokio::net::windows::named_pipe::NamedPipeClient;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
use windows_sys::Win32::Security::{IsWellKnownSid, OWNER_SECURITY_INFORMATION, WinBuiltinAdministratorsSid};
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Services::*;

use super::Failure;
use crate::win::wide;

/// All that the service lets its group ask for. GENERIC_WRITE holds the right
/// to serve the pipe too, and would be refused.
const RIGHTS: u32 = FILE_READ_DATA | FILE_WRITE_DATA | FILE_READ_ATTRIBUTES | READ_CONTROL | SYNCHRONIZE;

pub async fn connect(pipe: &Path) -> io::Result<NamedPipeClient> {
    loop {
        // The service may learn who asks, and not act as them.
        let opened = OpenOptions::new()
            .access_mode(RIGHTS)
            .custom_flags(FILE_FLAG_OVERLAPPED)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(pipe);
        match opened {
            Ok(file) => {
                check_owner(&file)?;
                // SAFETY: the handle is a pipe's, and nobody else's any more.
                return unsafe { NamedPipeClient::from_raw_handle(file.into_raw_handle()) };
            }
            // Between two callers, until the next one's end of the pipe is there.
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Err(e) => return Err(e),
        }
    }
}

/// Only the administrators and the system can make them a pipe's owner:
/// another's pipe by this name isn't the service's.
fn check_owner(pipe: &File) -> io::Result<()> {
    let (mut owner, mut all) = (null_mut(), null_mut());
    // SAFETY: the owner is read while the description it is in is still there.
    let administrators = unsafe {
        let error = GetSecurityInfo(
            pipe.as_raw_handle(),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut all,
        );
        if error != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(error as i32));
        }
        let administrators = IsWellKnownSid(owner, WinBuiltinAdministratorsSid) != 0;
        LocalFree(all);
        administrators
    };
    if administrators { Ok(()) } else { Err(io::Error::other("the pipe isn\u{2019}t the service\u{2019}s")) }
}

pub async fn ask_to_start(service: &Path, _: &Path) -> Result<(), Failure> {
    let name = service.to_string_lossy().into_owned();
    let started = tokio::task::spawn_blocking(move || start(&name)).await;
    let Err(error) = started.unwrap_or_else(|e| Err(io::Error::other(e))) else { return Ok(()) };
    Err(match error.raw_os_error().map(|code| code as u32) {
        Some(ERROR_SERVICE_ALREADY_RUNNING) => return Ok(()),
        Some(ERROR_SERVICE_DOES_NOT_EXIST) => Failure::NotInstalled,
        _ if error.kind() == ErrorKind::PermissionDenied => Failure::NotInGroup,
        _ => Failure::NotStarting(error.to_string()),
    })
}

fn start(service: &str) -> io::Result<()> {
    struct Handle(SC_HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { CloseServiceHandle(self.0) };
        }
    }
    let got = |handle: SC_HANDLE| if handle.is_null() { Err(io::Error::last_os_error()) } else { Ok(Handle(handle)) };
    // SAFETY: each handle is open until it is dropped.
    unsafe {
        let manager = got(OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT))?;
        let service = got(OpenServiceW(manager.0, wide(service).as_ptr(), SERVICE_START))?;
        if StartServiceW(service.0, 0, null()) == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }
}
