//! The setup's one window, and what goes on behind it.

use std::fs::File;
use std::io::{self, Read};
use std::os::windows::fs::OpenOptionsExt;
use std::process::Command;
use std::ptr::null;
use std::sync::OnceLock;

use thinkpol_tray::model::Answer;
use thinkpol_tray::win::administrator::{self, REFUSED, installed};
use thinkpol_tray::win::{dialog, wide};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::HRESULT;

use crate::packed::{FILES, LIST, Unpacked, has, sha256};

static ANSWER: OnceLock<Answer> = OnceLock::new();

pub fn run() {
    let name = wide("thinkpol.setup");
    // SAFETY: the name outlives the call. The mutex goes with this run.
    let another = unsafe {
        CreateMutexW(null(), 0, name.as_ptr());
        GetLastError() == ERROR_ALREADY_EXISTS
    };
    if another {
        return dialog::say("thinkpol is being installed already", "Look for the setup’s other window.");
    }
    dialog::show("Installing thinkpol…", "Windows may ask for an administrator.", |dialog| {
        dialog.dwFlags |= TDF_SHOW_MARQUEE_PROGRESS_BAR | TDF_CAN_BE_MINIMIZED;
        dialog.dwCommonButtons = TDCBF_CLOSE_BUTTON;
        dialog.pfCallback = Some(happened);
    });
    match ANSWER.get() {
        Some(Answer::Cancelled) => dialog::say("thinkpol wasn’t installed", REFUSED),
        Some(Answer::Failed(why)) if !why.is_empty() => dialog::say("Couldn’t install thinkpol", why),
        _ => {}
    }
}

/// The window can't be closed before there is an answer, which then closes it.
unsafe extern "system" fn happened(window: HWND, what: u32, _: WPARAM, _: LPARAM, _: isize) -> HRESULT {
    if what == TDN_CREATED as u32 {
        unsafe {
            // Over the others to its end: when the update closes the app's window, another program's comes up.
            SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            SetForegroundWindow(window);
            SendMessageW(window, TDM_SET_PROGRESS_BAR_MARQUEE as u32, 1, 0);
            SendMessageW(window, TDM_ENABLE_BUTTON as u32, IDCLOSE as usize, 0);
        }
        let window = window as usize;
        std::thread::spawn(move || {
            let window = window as HWND;
            let _ = ANSWER.set(install(window).unwrap_or_else(|error| Answer::Failed(error.to_string())));
            unsafe {
                PostMessageW(window, TDM_ENABLE_BUTTON as u32, IDCLOSE as usize, 1);
                PostMessageW(window, TDM_CLICK_BUTTON as u32, IDCLOSE as usize, 0);
            }
        });
    }
    if what == TDN_BUTTON_CLICKED as u32 && ANSWER.get().is_none() { S_FALSE } else { S_OK }
}

fn install(window: HWND) -> io::Result<Answer> {
    let folder = Unpacked::new(FILES, &std::env::temp_dir())?;
    let program = folder.0.join("thinkpol.exe");
    // Others may read it meanwhile, but not write, rename or remove it.
    let mut held = File::options().read(true).share_mode(FILE_SHARE_READ).open(&program)?;
    let mut data = vec![];
    held.read_to_end(&mut data)?;
    if !has(LIST, "thinkpol.exe", &data) {
        return Err(io::Error::other("Another program changed thinkpol.exe on its way."));
    }
    let (user, list) = (administrator::user()?, sha256(LIST.as_bytes()));
    let arguments = format!(r#"service install -window -user {user} -app "{}" -app-files {list}"#, folder.0.display());
    let answer = administrator::run(window, &program, &arguments);
    if answer == Answer::Allowed {
        let app = installed("app");
        Command::new(app.join("thinkpol-tray.exe")).current_dir(app).spawn()?;
    }
    Ok(answer)
}
