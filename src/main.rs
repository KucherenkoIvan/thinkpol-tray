#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
use thinkpol_tray::linux::{self as system, Options};
#[cfg(target_os = "macos")]
use thinkpol_tray::mac::{self as system, Options};
#[cfg(windows)]
use thinkpol_tray::win::{self as system, Options};

const USAGE: &str = "usage: thinkpol-tray [--socket PATH] [--start-socket PATH]";

fn options() -> Option<Options> {
    let mut options = Options::default();
    // The browser puts the link there as it came: it is never one of the options.
    #[cfg(windows)]
    if let Some(link) = system::link(&system::command_line()) {
        return Some(Options { link: Some(link), ..options });
    }
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--socket" => options.socket = args.next()?.into(),
            "--start-socket" => options.start_socket = args.next()?.into(),
            #[cfg(not(target_os = "macos"))]
            "--login" => options.login = true,
            #[cfg(windows)]
            "--window" => options.window = true,
            #[cfg(windows)]
            "--uninstall" => options.uninstall = true,
            #[cfg(all(target_os = "macos", debug_assertions))]
            "--shot" => options.shot = Some(system::Shot { path: args.next()?.into(), of: args.next()? }),
            // A place and a version, for the pictures: what the app would offer from there.
            #[cfg(all(target_os = "macos", debug_assertions))]
            "--bundled" => {
                let in_applications = system::in_applications(args.next()?.as_ref());
                options.bundled = Some(thinkpol_tray::model::Bundled { version: args.next()?, in_applications });
            }
            #[cfg(target_os = "linux")]
            link if link.starts_with(system::LINKS) => {}
            _ => return None,
        }
    }
    Some(options)
}

fn main() -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    for (name, _) in std::env::vars_os().filter(|(name, value)| system::takes_code(name, value)) {
        // SAFETY: no other thread runs yet.
        unsafe { std::env::remove_var(name) };
    }
    let Some(options) = options() else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let calls = runtime.handle().clone();
    std::thread::Builder::new().name("service".into()).spawn(move || runtime.block_on(std::future::pending::<()>()))?;
    system::run(options, calls);
    Ok(())
}
