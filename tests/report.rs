//! The report comes from the thinkpol command, or else from the app.

use std::fs;
use std::path::{Path, PathBuf};

use thinkpol_tray::report::save_by;

/// A folder that is gone with the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let folder = std::env::temp_dir().join(format!("tray-report-{name}-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        Folder(folder)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn without_the_command_the_app_says_so_itself() {
    let folder = Folder::new("none");
    let folders = [folder.0.join("no such"), folder.0.clone()];
    let save = || save_by(&[folder.0.join("thinkpol")], Path::new("socket"), "Not running", &folders).unwrap();
    let (one, two) = (save(), save());
    assert!(one != two && one.parent() == Some(&folder.0));
    let text = fs::read_to_string(one).unwrap();
    assert!(text.contains("isn’t installed") && text.contains("Not running"), "{text}");
    save_by(&[], Path::new("socket"), "", &folders[..1]).unwrap_err();
}

#[cfg(unix)]
#[test]
fn the_command_writes_it_where_it_can() {
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new("command");
    let program = |name: &str, script: &str| {
        let path = folder.0.join(name);
        // Written by another process: a test that forks meanwhile would hold it open.
        let done = std::process::Command::new("/bin/sh")
            .args(["-c", "printf '%s' \"$1\" > \"$0\""])
            .args([path.as_os_str(), format!("#!/bin/sh\n{script}\n").as_ref()])
            .status();
        assert!(done.unwrap().success());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        path
    };
    let save =
        |program| save_by(&[program], Path::new("/the socket"), "Running", std::slice::from_ref(&folder.0)).unwrap();
    let good = program("good", r#"[ "$*" = "report -save -socket /the socket" ] && echo "/a folder/report.txt""#);
    assert_eq!(save(good), Path::new("/a folder/report.txt"));
    // One from before there were reports.
    let text = fs::read_to_string(save(program("old", "echo unknown command >&2; exit 64"))).unwrap();
    assert!(text.contains("unknown command") && text.contains("Running"), "{text}");
}
