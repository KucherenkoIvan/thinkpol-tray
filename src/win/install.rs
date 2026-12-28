//! What only an administrator can do: `thinkpol.exe service install`, after
//! Windows' own question. It installs this app with the service, and one more
//! user of the PC gets in the same way.
//!
//! The app starts from a folder where it was unpacked, and others may be able to
//! write there. What they put there before the app was opened runs as the member
//! at once, and no check of its own helps against that. From then on the program
//! that Windows asks about is the one this app came with, held open from the check
//! of its hash on: nobody can change it, nor rename the folders over it. It has
//! the hashes of all files on its command line, and installs only what it checked.

use std::fs::File;
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
use windows_sys::Win32::System::Com::{CoInitializeEx, CoTaskMemFree};
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Shell::*;

use super::{text, wide};
use crate::model::{Answer, Ask};

/// Every file beside this program with its SHA-256, as `sha256sum` writes them.
const LIST: &str = "files.sha256";
/// The list's own, which `make windows` builds in.
const LIST_IS: Option<&str> = option_env!("THINKPOL_FILES");
const SERVICE: &str = "thinkpol.exe";

/// This program's own file, held so that nobody puts another in its place. The
/// installed one is safe where it is, and an update has to replace it.
static THIS: OnceLock<Option<File>> = OnceLock::new();

pub fn hold_this() {
    THIS.get_or_init(|| std::env::current_exe().ok().filter(|this| !is_installed(this)).and_then(|this| held(&this)));
}

/// Whether this app takes the place of the one that runs as this process: the
/// installed one does, of the one it was installed from.
pub fn replaces(process: u32) -> bool {
    let this = std::env::current_exe().unwrap_or_default();
    is_installed(&this) && image(process).is_some_and(|other| !is_installed(&other))
}

/// The same for either.
pub fn ask(_: Ask) -> Answer {
    let Some((mut run, _held)) = std::env::current_exe().ok().and_then(|this| install(&this)) else {
        return Answer::Failed;
    };
    // SAFETY: the strings outlive the call, and the handle is closed once.
    unsafe {
        CoInitializeEx(null(), 2 /* COINIT_APARTMENTTHREADED */);
        if ShellExecuteExW(&mut run.info) == 0 {
            return if GetLastError() == ERROR_CANCELLED { Answer::Cancelled } else { Answer::Failed };
        }
        let mut code = 1;
        WaitForSingleObject(run.info.hProcess, INFINITE);
        GetExitCodeProcess(run.info.hProcess, &mut code);
        CloseHandle(run.info.hProcess);
        if code != 0 {
            return Answer::Failed;
        }
    }
    if let Some(installed) = programs().map(|programs| programs.join(r"app\thinkpol-tray.exe"))
        && !std::env::current_exe().is_ok_and(|this| is_installed(&this))
    {
        // It ends this one.
        let _ = Command::new(installed).spawn();
    }
    Answer::Allowed
}

/// What Windows is asked to run, with the strings it points to.
struct Run {
    info: SHELLEXECUTEINFOW,
    _strings: [Vec<u16>; 4],
}

/// None if a file isn't the one that this app came with.
fn install(this: &Path) -> Option<(Run, Option<File>)> {
    let mut arguments = format!("service install -user {}", user()?);
    let folder = this.parent()?;
    let (program, held) = if is_installed(this) {
        (programs()?.join(SERVICE), None)
    } else {
        let list_is = LIST_IS?;
        let list = std::fs::read(folder.join(LIST)).ok().filter(|list| sha256(list).as_deref() == Some(list_is))?;
        let service_is =
            std::str::from_utf8(&list).ok()?.lines().find_map(|line| line.strip_suffix("  thinkpol.exe"))?;
        let program = folder.join(SERVICE);
        let service = held(&program).filter(|file| hash(file).as_deref() == Some(service_is))?;
        let this_is = hash(THIS.get()?.as_ref()?)?;
        // The dot keeps the quote from a backslash, which a drive's root ends with.
        arguments += &format!(r#" -app "{}\." -app-files {list_is} -app-program {this_is}"#, folder.to_str()?);
        (program, Some(service))
    };
    let strings = [wide("runas"), wide(program.to_str()?), wide(&arguments), wide(known(&FOLDERID_System)?.to_str()?)];
    // SAFETY: all of it may be zero.
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
    [info.lpVerb, info.lpFile, info.lpParameters, info.lpDirectory] = [0, 1, 2, 3].map(|i: usize| strings[i].as_ptr());
    Some((Run { info, _strings: strings }, held))
}

/// Others may read it meanwhile, but not write, rename or remove it.
fn held(path: &Path) -> Option<File> {
    File::options().read(true).share_mode(FILE_SHARE_READ).open(path).ok()
}

fn hash(mut file: &File) -> Option<String> {
    let mut data = vec![];
    std::io::Seek::rewind(&mut file).ok()?;
    file.read_to_end(&mut data).ok()?;
    sha256(&data)
}

fn sha256(data: &[u8]) -> Option<String> {
    let mut hash = [0; 32];
    // SAFETY: both lengths are what is there.
    let status = unsafe {
        BCryptHash(BCRYPT_SHA256_ALG_HANDLE, null(), 0, data.as_ptr(), data.len() as u32, hash.as_mut_ptr(), 32)
    };
    (status == 0).then(|| hash.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Where the service and the app are installed, which only administrators can write to.
fn programs() -> Option<PathBuf> {
    Some(known(&FOLDERID_ProgramFiles)?.join("thinkpol"))
}

fn is_installed(program: &Path) -> bool {
    programs().is_some_and(|programs| program.starts_with(programs))
}

fn known(folder: &windows_sys::core::GUID) -> Option<PathBuf> {
    let mut path = null_mut();
    // SAFETY: the string is the system's until it is freed, whatever the outcome.
    unsafe {
        let found = SHGetKnownFolderPath(folder, 0, null_mut(), &mut path) == 0;
        let text = found.then(|| text(path).into());
        CoTaskMemFree(path.cast());
        text
    }
}

fn image(process: u32) -> Option<PathBuf> {
    let (mut path, mut n) = ([0; 1024], 1024);
    // SAFETY: at most n are written, and the handle is closed once.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process);
        let got = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut n);
        CloseHandle(process);
        (got != 0).then(|| String::from_utf16_lossy(&path[..n as usize]).into())
    }
}

/// This user's SID: the administrator who answers may be another one.
fn user() -> Option<String> {
    // Aligned for the TOKEN_USER that starts it; the SID follows.
    let mut buffer = [0u64; 32];
    let mut token = null_mut();
    // SAFETY: at most the buffer's size is written, and what Windows gives is freed once.
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token);
        let (to, size) = (buffer.as_mut_ptr(), size_of_val(&buffer) as u32);
        let got = GetTokenInformation(token, TokenUser, to.cast(), size, &mut 0);
        CloseHandle(token);
        let mut sid = null_mut();
        if got == 0 || ConvertSidToStringSidW((*to.cast::<TOKEN_USER>()).User.Sid, &mut sid) == 0 {
            return None;
        }
        let says = text(sid);
        LocalFree(sid.cast());
        Some(says)
    }
}
