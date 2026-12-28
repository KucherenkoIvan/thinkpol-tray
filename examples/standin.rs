//! Serves the stand-in, to try the app against:
//!   cargo run --example standin -- /tmp/some-folder/api.sock [SCENE]
//! On Windows the socket is a pipe's path, and it takes an administrator.
//! The start socket is start.sock beside it, but not on Windows. Lines on stdin change it: a
//! scene's name, `approve`, `problem CODE`, `healthy`,
//! `refuse CODE [NAME=VALUE]`, `accept`. It prints the calls it takes.

#[path = "../tests/standin/mod.rs"]
mod standin;

use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use thinkpol_tray::service;

use service::api::JoinState;
use standin::StandIn;
use standin::scenes::{SCENES, scene};

fn usage() -> ! {
    eprintln!("usage: standin SOCKET [SCENE]\nscenes: stopped, not starting, not installed, {}", SCENES.join(", "));
    std::process::exit(2);
}

fn main() {
    let mut args = std::env::args().skip(1);
    let socket = PathBuf::from(args.next().unwrap_or_else(|| usage()));
    let name = args.next().unwrap_or("connected".into());
    let down = matches!(name.as_str(), "stopped" | "not starting" | "not installed");
    let state = scene(if name == "stopped" {
        "disconnected"
    } else if down {
        "connected"
    } else {
        &name
    });
    let mut state = state.unwrap_or_else(|| usage());
    state.refreshes_in = Duration::from_secs(8); // long enough for a look, or a picture
    let service = StandIn::new(state);
    println!(
        "the app's: --socket {} --start-socket {}",
        socket.display(),
        socket.with_file_name("start.sock").display()
    );

    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    runtime.spawn(serve(service.clone(), socket, name, down));
    let approving = runtime.handle().clone();
    std::thread::spawn(move || runtime.block_on(std::future::pending::<()>()));
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let (command, code) = line.split_once(' ').unwrap_or((&line, ""));
        match command {
            "approve" => {
                let service = service.clone();
                approving.spawn(async move {
                    service.change(|s| s.joining(JoinState::Approved));
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    service.change(|s| s.joining(JoinState::Joined));
                });
            }
            "problem" => service.change(|s| s.status.health.get_or_insert_default().problems.push(code.into())),
            "healthy" => service.change(|s| s.status.health = None),
            "refuse" => service.change(|s| s.refuse = Some(code.into())),
            "accept" => service.change(|s| s.refuse = None),
            _ => match scene(&line) {
                Some(new) => service.change(|s| {
                    (s.status, s.others, s.join, s.closed) = (new.status, new.others, new.join, new.closed)
                }),
                None => eprintln!("unknown: {line}"),
            },
        }
    }
    // Its input has ended, as in the background: it goes on.
    std::thread::park();
}

#[cfg_attr(windows, allow(unused_variables))]
async fn serve(service: StandIn, socket: PathBuf, name: String, down: bool) {
    let start = Arc::new(tokio::sync::Notify::new());
    #[cfg(unix)]
    if name != "not installed" {
        let answer = if name == "not starting" { "bad config.json" } else { "ok" };
        let started = start.clone();
        standin::start_socket(&socket.with_file_name("start.sock"), answer, move || started.notify_one());
    }
    if down {
        start.notified().await;
    }
    loop {
        println!("the service is up");
        let served = service.serve(&socket);
        print_calls(&service, served).await;
        println!("the service has ended");
        remove(&socket);
        if service.change(|s| s.calls.last().is_some_and(|call| call != "Quit")) {
            tokio::time::sleep(Duration::from_secs(1)).await;
            service.change(|s| s.ended = false);
            continue;
        }
        // Windows would start it by its name, which the stand-in has none of.
        if cfg!(windows) {
            tokio::time::sleep(Duration::from_secs(3)).await;
        } else {
            start.notified().await;
        }
        service.change(|s| {
            s.ended = false;
            s.status.connection = service::api::ConnectionState::Stopped.into();
            s.status.kill_switch.get_or_insert_default().on = false;
        });
    }
}

async fn print_calls(service: &StandIn, served: tokio::task::JoinHandle<()>) {
    let mut printed = service.change(|s| s.calls.len());
    loop {
        let over = served.is_finished();
        for call in service.change(|s| s.calls[printed..].to_vec()) {
            println!("{call}");
            printed += 1;
        }
        if over {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn remove(socket: &Path) {
    let _ = std::fs::remove_file(socket);
}
