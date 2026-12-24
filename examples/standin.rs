//! Serves the stand-in on a socket, to try the tray's menu against:
//!   cargo run --example standin -- /tmp/some-folder/api.sock
//! Lines on stdin change it: `problem CODE`, `healthy`, `refuse CODE`,
//! `accept`, `close`, `open`. It prints the calls it takes.

#[path = "../src/service.rs"]
#[allow(dead_code)]
mod service;
#[path = "../tests/standin/mod.rs"]
mod standin;

use std::io::BufRead;

fn main() {
    let socket = std::env::args().nth(1).expect("a socket's path");
    let service = standin::StandIn::new();
    let served = service.clone();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            served.serve(socket.as_ref());
            let mut printed = 0;
            loop {
                for call in served.change(|s| s.calls[printed..].to_vec()) {
                    println!("{call}");
                    printed += 1;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        });
    });
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let (command, code) = line.split_once(' ').unwrap_or((&line, ""));
        service.change(|s| match command {
            "problem" => s.status.health.get_or_insert_default().problems.push(code.into()),
            "healthy" => s.status.health = None,
            "refuse" => s.refuse = Some(code.into()),
            "accept" => s.refuse = None,
            "close" => s.closed = true,
            "open" => s.closed = false,
            _ => eprintln!("unknown: {line}"),
        });
    }
}
