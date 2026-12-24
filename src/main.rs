//! A menu bar app for the thinkpol service: its state, and its few switches.

mod menu;
mod service;

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use dispatch2::DispatchQueue;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use tray_icon::menu::MenuEvent;

use menu::{Chosen, Tray};

const USAGE: &str = "usage: thinkpol-tray [--socket PATH] [--interval SECONDS] [--watch-only]";

thread_local! {
    /// The main thread's.
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
}

struct Options {
    socket: PathBuf,
    interval: Duration,
    /// Show the status, take no action.
    watch_only: bool,
}

fn options() -> Option<Options> {
    let mut options = Options {
        socket: "/private/var/db/thinkpol-api/api.sock".into(),
        interval: Duration::from_secs(1),
        watch_only: false,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--socket" => options.socket = args.next()?.into(),
            "--interval" => options.interval = Duration::try_from_secs_f64(args.next()?.parse().ok()?).ok()?,
            "--watch-only" => options.watch_only = true,
            _ => return None,
        }
    }
    Some(options)
}

fn on_tray(change: impl FnOnce(&mut Tray) + Send + 'static) {
    DispatchQueue::main().exec_async(move || {
        TRAY.with_borrow_mut(|tray| tray.as_mut().map(change));
    });
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Some(Options { socket, interval, watch_only }) = options() else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    let app = NSApplication::sharedApplication(MainThreadMarker::new().expect("main runs on the main thread"));
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    TRAY.set(Some(Tray::new(watch_only)?));

    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let handle = runtime.handle().clone();
    let action_socket = socket.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        match TRAY.with_borrow_mut(|tray| tray.as_mut()?.choose(event.id())) {
            Some(Chosen::Quit) => std::process::exit(0),
            Some(Chosen::Action(action)) => {
                let socket = action_socket.clone();
                handle.spawn(async move {
                    let result = service::act(&socket, action).await.map_err(|failure| failure.text());
                    on_tray(|tray| tray.done(result));
                });
            }
            None => {}
        }
    })));
    std::thread::Builder::new().name("service".into()).spawn(move || {
        runtime.block_on(service::watch(&socket, interval, |view| on_tray(|tray| tray.show(view))));
    })?;

    app.run();
    Ok(())
}
