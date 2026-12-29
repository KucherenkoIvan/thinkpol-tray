//! A report to send when something doesn't work: a file that the thinkpol command writes.
//! Where that can't, the app writes one that says so.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

/// The installed command, and the one that came with an app that isn't installed yet.
fn programs() -> [PathBuf; 2] {
    if cfg!(windows) {
        let programs = std::env::var_os("ProgramFiles").unwrap_or_default();
        let beside = std::env::current_exe().unwrap_or_default().with_file_name("thinkpol.exe");
        [Path::new(&programs).join(r"thinkpol\thinkpol.exe"), beside]
    } else {
        ["/usr/local/bin/thinkpol".into(), "/usr/lib/thinkpol/thinkpol".into()]
    }
}

fn folders() -> [PathBuf; 3] {
    let home = std::env::home_dir().unwrap_or_default();
    #[cfg(target_os = "linux")]
    let desktop = gtk::glib::user_special_dir(gtk::glib::UserDirectory::Desktop).unwrap_or_default();
    #[cfg(not(target_os = "linux"))]
    let desktop = home.join("Desktop");
    [desktop, home, std::env::temp_dir()]
}

/// Where the report is. The command answers in seconds, also when the service hangs; the
/// system may ask the member first whether it may write to the desktop.
pub fn save(socket: &Path, shows: &str) -> io::Result<PathBuf> {
    save_by(&programs(), socket, shows, &folders())
}

pub fn save_by(programs: &[PathBuf], socket: &Path, shows: &str, folders: &[PathBuf]) -> io::Result<PathBuf> {
    let why = match programs.iter().find(|program| program.is_file()) {
        None => "it isn’t installed here".into(),
        Some(program) => match written_by(program, socket) {
            Ok(path) => return Ok(path),
            Err(why) => why,
        },
    };
    let now = prost_types::Timestamp::from(SystemTime::now()).to_string();
    let text = format!(
        "thinkpol report, {now}\napp: {}, {} {}\n\nThe thinkpol command wrote no report: {why}\n\nThe app shows:\n{shows}\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
    );
    let name = format!("thinkpol-report-{}{}.txt", machine(), now.replace(':', ""));
    let mut last = io::ErrorKind::NotFound.into();
    for folder in folders.iter().filter(|folder| folder.is_absolute()) {
        let path = folder.join(&name);
        match std::fs::File::create_new(&path).and_then(|mut file| file.write_all(text.as_bytes())) {
            Ok(()) => return Ok(path),
            Err(error) => last = error,
        }
    }
    Err(last)
}

fn written_by(program: &Path, socket: &Path) -> Result<PathBuf, String> {
    let mut command = Command::new(program);
    command.args(["report", "-save", "-socket"]).arg(socket);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000 /* CREATE_NO_WINDOW */);
    let out = command.output().map_err(|error| error.to_string())?;
    let says = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
    match says(&out.stdout) {
        path if out.status.success() && !path.is_empty() => Ok(path.into()),
        _ => Err(says(&out.stderr)),
    }
}

/// The machine's own name with a dash after it, or nothing where it may be an address.
fn machine() -> String {
    let name = match std::env::var("COMPUTERNAME") {
        Ok(name) => name,
        _ => Command::new("uname")
            .arg("-n")
            .output()
            .map_or(String::new(), |out| String::from_utf8_lossy(&out.stdout).into()),
    };
    let name = name.trim().split('.').next().unwrap_or_default();
    let numbers = name.split(|c: char| !c.is_ascii_digit()).filter(|number| !number.is_empty()).count();
    if name.is_empty() || numbers > 3 { String::new() } else { format!("{name}-") }
}
