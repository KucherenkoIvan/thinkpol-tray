//! The window that is never shown, one in each of the app's runs: work for its
//! thread comes in here, and what the app's other runs tell it.

use std::collections::VecDeque;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::wide;
use crate::model::Going;

/// The names of the two runs' mailboxes.
pub const TRAY: &str = "thinkpol";
pub const WINDOW: &str = "thinkpol.window";

const RUN: u32 = WM_APP;
/// To the mailbox from the icon in the taskbar.
pub const ICON: u32 = WM_APP + 1;
/// Longer than any link or line of the service's.
const LONGEST: u32 = 16 << 10;

/// What one run of the app tells another. Any program of the member's can
/// tell the same, so it does no more than a click on a link or the icon, or
/// than to show for a moment that the machine goes to another space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Told {
    Open,
    /// The text is the link.
    Link,
    /// The text is what was refused, for the window to show.
    Refused,
    /// The text is where the machine goes, as [tell_going] puts it; "" for nowhere after all.
    Goes,
    /// The window's run is up, and takes what is for it.
    Up,
    End,
}

const ALL: [Told; 6] = [Told::Open, Told::Link, Told::Refused, Told::Goes, Told::Up, Told::End];

pub struct Reader {
    /// The last is the mailbox of the run that tells it, as a number.
    pub told: fn(Told, String, usize),
    /// The other messages; false for the system to do with it as usual.
    pub message: fn(u32, WPARAM, LPARAM) -> bool,
}

static MAILBOX: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(null_mut());
static READER: OnceLock<Reader> = OnceLock::new();
static WORK: Mutex<VecDeque<Box<dyn FnOnce() + Send>>> = Mutex::new(VecDeque::new());

/// Makes this run's mailbox on this thread, which then has to run a message loop.
pub fn open(name: &str, reader: Reader) {
    let _ = READER.set(reader);
    let name = wide(name);
    // SAFETY: the names outlive the calls that read them.
    unsafe {
        let program = GetModuleHandleW(null());
        let class = WNDCLASSW {
            lpfnWndProc: Some(read),
            hInstance: program,
            lpszClassName: name.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&class);
        // At the top level, or it would not hear of a new taskbar.
        let window =
            CreateWindowExW(0, name.as_ptr(), null(), WS_POPUP, 0, 0, 0, 0, null_mut(), null_mut(), program, null());
        // Started as an administrator, it would hear nothing of the member's links.
        ChangeWindowMessageFilterEx(window, WM_COPYDATA, MSGFLT_ALLOW, null_mut());
        MAILBOX.store(window, Ordering::Release);
    }
}

pub fn window() -> HWND {
    MAILBOX.load(Ordering::Acquire)
}

/// Runs it on the mailbox's thread, from any other.
pub fn post(work: impl FnOnce() + Send + 'static) {
    WORK.lock().expect("no work runs under the lock").push_back(Box::new(work));
    unsafe { PostMessageW(window(), RUN, 0, 0) };
}

/// Tells the app's other run, if it has a mailbox.
pub fn tell_going(window: Option<HWND>, going: Option<&Going>) {
    let text = match going {
        Some(Going::To(id)) => format!("to {id}"),
        Some(Going::Out(id)) => format!("out {id}"),
        Some(Going::Joining) => "joining ".into(),
        None => String::new(),
    };
    if let Some(window) = window {
        tell(window, Told::Goes, &text);
    }
}

pub fn told_going(text: &str) -> Option<Going> {
    match text.split_once(' ')? {
        ("to", id) => Some(Going::To(id.into())),
        ("out", id) => Some(Going::Out(id.into())),
        ("joining", _) => Some(Going::Joining),
        _ => None,
    }
}

/// Another run's mailbox, None without one.
pub fn find(name: &str) -> Option<HWND> {
    let window = unsafe { FindWindowW(wide(name).as_ptr(), null()) };
    (!window.is_null()).then_some(window)
}

pub fn process_of(window: HWND) -> u32 {
    let mut process = 0;
    unsafe { GetWindowThreadProcessId(window, &mut process) };
    process
}

/// Tells another run, which may then come to the front; false if it doesn't answer.
pub fn tell(window: HWND, told: Told, text: &str) -> bool {
    let data =
        COPYDATASTRUCT { dwData: told as usize, cbData: text.len() as u32, lpData: text.as_ptr().cast_mut().cast() };
    // SAFETY: the call copies the text before it returns.
    unsafe {
        AllowSetForegroundWindow(process_of(window));
        let from = self::window() as WPARAM;
        let data = &raw const data as LPARAM;
        SendMessageTimeoutW(window, WM_COPYDATA, from, data, SMTO_ABORTIFHUNG, 5000, null_mut()) != 0
    }
}

unsafe extern "system" fn read(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        RUN => {
            // A question's own message loop may get here while one of these runs.
            while let Some(work) = next() {
                work();
            }
            0
        }
        WM_COPYDATA => {
            // SAFETY: the system has copied it here for this call.
            let data = unsafe { &*(l as *const COPYDATASTRUCT) };
            let Some(told) = ALL.into_iter().find(|told| *told as usize == data.dwData) else { return 0 };
            let bytes = match data.cbData {
                0 => &[],
                n if n > LONGEST || data.lpData.is_null() => return 0,
                n => unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), n as usize) },
            };
            let text = String::from_utf8_lossy(bytes).into_owned();
            // The other run waits until this returns.
            post(move || reader(|r| (r.told)(told, text, w)));
            1
        }
        _ => {
            let mut read = false;
            reader(|r| read = (r.message)(message, w, l));
            if read { 0 } else { unsafe { DefWindowProcW(window, message, w, l) } }
        }
    }
}

fn next() -> Option<Box<dyn FnOnce() + Send>> {
    WORK.lock().expect("no work runs under the lock").pop_front()
}

fn reader(then: impl FnOnce(&Reader)) {
    if let Some(reader) = READER.get() {
        then(reader);
    }
}
