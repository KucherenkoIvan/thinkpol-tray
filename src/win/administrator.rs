//! What only an administrator can do, by `thinkpol.exe service install` and
//! `service uninstall` after Windows' own question: one more user of the PC gets in,
//! or thinkpol is removed. The setup program, `windows/setup`, installs it the same way.
//!
//! Windows may show its own windows for it. Forbidden to, it would answer for the
//! member with a "No" that nobody said, where it wants to warn of a downloaded file.

use std::io;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::System::Com::{CoInitializeEx, CoTaskMemFree};
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{dialog, text, wide};
use crate::app::Question;
use crate::model::{Answer, answer};

/// What the setup and the removal say after a "No".
pub const REFUSED: &str = "Windows’ question wasn’t answered with Yes.";

pub fn allow() -> Answer {
    match user() {
        Ok(user) => run(null_mut(), &installed("thinkpol.exe"), &format!("service install -window -user {user}")),
        Err(error) => Answer::Failed(error.to_string()),
    }
}

/// What Windows' settings run to remove thinkpol. `thinkpol.exe` ends this program with
/// the app, and says itself how it went.
pub fn uninstall() {
    let question = Question {
        title: "Remove thinkpol?".into(),
        says: "It goes for everyone on this PC.".into(),
        yes: "Remove",
        careful: false,
    };
    let Some(spaces) = dialog::ask(&question, Some("Remove this PC’s spaces and keys too")) else { return };
    let arguments = if spaces { "service uninstall -window -spaces" } else { "service uninstall -window" };
    match run(null_mut(), &installed("thinkpol.exe"), arguments) {
        Answer::Cancelled => dialog::say("thinkpol wasn’t removed", REFUSED),
        Answer::Failed(why) if !why.is_empty() => dialog::say("Couldn’t remove thinkpol", &why),
        _ => {}
    }
}

/// Runs it as an administrator and waits for its end, which its own message puts off for
/// five minutes at most. Windows' windows are over this one.
#[allow(clippy::not_unsafe_ptr_arg_deref)] // a window's handle, not a pointer
pub fn run(window: HWND, program: &Path, arguments: &str) -> Answer {
    let directory = known(&FOLDERID_System);
    let [verb, file, arguments, directory] =
        ["runas", &program.to_string_lossy(), arguments, &directory.to_string_lossy()].map(wide);
    // SAFETY: all of it may be zero, the strings outlive the call, and the handle is closed once.
    answer(unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
        info.hwnd = window;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = arguments.as_ptr();
        info.lpDirectory = directory.as_ptr();
        CoInitializeEx(null(), 2 /* COINIT_APARTMENTTHREADED */);
        if ShellExecuteExW(&mut info) == 0 {
            Err(io::Error::last_os_error())
        } else {
            // Windows' question leaves it behind the others. This puts it above them, but not
            // for good, and leaves the keyboard where it is.
            for place in [HWND_TOPMOST, HWND_NOTOPMOST] {
                SetWindowPos(window, place, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
            let mut code = u32::MAX;
            let ended = WaitForSingleObject(info.hProcess, 15 * 60_000) == WAIT_OBJECT_0;
            GetExitCodeProcess(info.hProcess, &mut code);
            CloseHandle(info.hProcess);
            if ended { Ok(code) } else { Err(io::ErrorKind::TimedOut.into()) }
        }
    })
}

/// A file of the installed thinkpol's, which only administrators can change.
pub fn installed(name: &str) -> PathBuf {
    known(&FOLDERID_ProgramFiles).join("thinkpol").join(name)
}

/// Empty if Windows doesn't say, and then nothing is found there.
fn known(folder: &windows_sys::core::GUID) -> PathBuf {
    let mut path = null_mut();
    // SAFETY: the string is the system's until it is freed, whatever the outcome.
    unsafe {
        let found = SHGetKnownFolderPath(folder, 0, null_mut(), &mut path) == 0;
        let text = if found { text(path) } else { String::new() };
        CoTaskMemFree(path.cast());
        text.into()
    }
}

/// This user's SID: the administrator who answers may be another one.
pub fn user() -> io::Result<String> {
    // Aligned for the TOKEN_USER that starts it; the SID follows.
    let mut buffer = [0u64; 32];
    let mut token = null_mut();
    // SAFETY: at most the buffer's size is written, and what Windows gives is freed once.
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token);
        let (to, size) = (buffer.as_mut_ptr(), size_of_val(&buffer) as u32);
        let got = GetTokenInformation(token, TokenUser, to.cast(), size, &mut 0);
        let mut sid = null_mut();
        if got == 0 || ConvertSidToStringSidW((*to.cast::<TOKEN_USER>()).User.Sid, &mut sid) == 0 {
            return Err(io::Error::last_os_error());
        }
        CloseHandle(token);
        let says = text(sid);
        LocalFree(sid.cast());
        Ok(says)
    }
}
