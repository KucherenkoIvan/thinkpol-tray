//! thinkpol-setup.exe: the one file that somebody gets for Windows. It runs as them,
//! unpacks what is in it to a new folder of theirs, has the `thinkpol.exe` there
//! install the service and the app as an administrator, and opens the app. The same
//! file updates a thinkpol that is there.
//!
//! What it unpacks is its own: Windows' warning about a downloaded file is about this
//! one. Others may write to the folder, so the administrator's program is held open
//! from the check of its hash on, when nobody can change it or rename the folders over
//! it, and it checks every other file by the hash of the list.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg_attr(not(windows), allow(dead_code))]
mod packed;
#[cfg(windows)]
mod setup;

fn main() {
    #[cfg(windows)]
    setup::run();
}
