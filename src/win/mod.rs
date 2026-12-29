//! The app on Windows, in two runs of the one program. The icon in the taskbar
//! with its menu runs all day; the window is a second run, which ends when it
//! is closed, because WinUI stays in memory once it has been loaded.

pub mod administrator;
mod bar;
pub mod dialog;
mod mailbox;
mod pane;
mod tray;
mod window;

use std::path::PathBuf;
use std::ptr::null;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::runtime::Handle;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Environment::GetCommandLineW;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::model::clean;

#[derive(Clone)]
pub struct Options {
    /// The service's pipe.
    pub socket: PathBuf,
    /// The service's name, for Windows to start it by.
    pub start_socket: PathBuf,
    pub link: Option<String>,
    /// The system opened it, at a login.
    pub login: bool,
    /// This is the window's run.
    pub window: bool,
    /// Windows' settings have it remove thinkpol.
    pub uninstall: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            socket: r"\\.\pipe\ProtectedPrefix\Administrators\thinkpol\api".into(),
            start_socket: "thinkpol".into(),
            link: None,
            login: false,
            window: false,
            uninstall: false,
        }
    }
}

const LINK: &str = " --link ";

/// The link that a browser opened, which is all that comes after `--link`:
/// quotes and spaces in it end nothing.
pub fn link(command_line: &str) -> Option<String> {
    let (_, link) = command_line.split_once(LINK)?;
    let link = link.trim();
    Some(link.strip_prefix('"').and_then(|link| link.strip_suffix('"')).unwrap_or(link).into())
}

/// As it was given, not split into arguments.
pub fn command_line() -> String {
    // SAFETY: the system's own string, which ends with a 0 and stays.
    unsafe { text(GetCommandLineW()) }
}

pub fn run(options: Options, calls: Handle) {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    match options {
        Options { uninstall: true, .. } => administrator::uninstall(),
        Options { window: true, .. } => pane::run(options, calls),
        _ => tray::run(options, calls),
    }
}

/// As the system's calls take a string: with a 0 at the end.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().filter(|&c| c != 0).chain([0]).collect()
}

/// # Safety
/// It ends with a 0.
unsafe fn text(from: *const u16) -> String {
    unsafe {
        let n = (0..).take_while(|&i| *from.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(from, n))
    }
}

/// A string of the service's as it gets into the system's own windows and menus.
fn shown(text: &str) -> Vec<u16> {
    wide(&clean(text))
}

/// The icon in the program's own file, in one of the system's sizes.
fn app_icon(size: SYSTEM_METRICS_INDEX) -> HICON {
    unsafe {
        let side = GetSystemMetrics(size);
        LoadImageW(GetModuleHandleW(null()), std::ptr::without_provenance(1), IMAGE_ICON, side, side, LR_SHARED)
    }
}

const OURS: &str = "Software\\thinkpol";
const TOLD: &str = "killSwitchTold";
const THEME: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";

/// Whether the taskbar is light, which the apps' windows need not be.
fn taskbar_is_light() -> bool {
    setting(THEME, "SystemUsesLightTheme", RRF_RT_REG_DWORD) == Some(1)
}

fn kill_switch_told() -> Option<SystemTime> {
    setting(OURS, TOLD, RRF_RT_REG_QWORD).map(|told| UNIX_EPOCH + Duration::from_secs(told))
}

fn keep_kill_switch_told(told: SystemTime) {
    let told = told.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let (key, name) = (wide(OURS), wide(TOLD));
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_QWORD, (&raw const told).cast(), 8) };
}

/// A number among the member's settings.
fn setting(key: &str, name: &str, kind: REG_ROUTINE_FLAGS) -> Option<u64> {
    let (mut value, mut size) = (0u64, 8);
    let (key, name) = (wide(key), wide(name));
    // SAFETY: at most 8 bytes are written.
    let error = unsafe {
        let to = (&raw mut value).cast();
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), kind, std::ptr::null_mut(), to, &mut size)
    };
    (error == ERROR_SUCCESS).then_some(value)
}
