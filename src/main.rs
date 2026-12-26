//! The thinkpol app: the service's state in the menu bar, its settings in one
//! window.

mod mac;
mod menu;
mod model;
mod service;

use mac::Options;

const USAGE: &str = "usage: thinkpol-tray [--socket PATH] [--start-socket PATH]";

fn options() -> Option<Options> {
    let mut options = Options {
        socket: "/private/var/db/thinkpol-api/api.sock".into(),
        start_socket: "/private/var/run/org.thinkpol.start.sock".into(),
        #[cfg(debug_assertions)]
        shot: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--socket" => options.socket = args.next()?.into(),
            "--start-socket" => options.start_socket = args.next()?.into(),
            #[cfg(debug_assertions)]
            "--shot" => options.shot = Some(mac::Shot { path: args.next()?.into(), of: args.next()? }),
            _ => return None,
        }
    }
    Some(options)
}

fn main() -> std::io::Result<()> {
    let Some(options) = options() else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let calls = runtime.handle().clone();
    std::thread::Builder::new()
        .name("service".into())
        .spawn(move || runtime.block_on(std::future::pending::<()>()))?;
    mac::run(options, calls);
    Ok(())
}
