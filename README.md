# thinkpol-tray

An experiment: a macOS menu bar app in Rust for the thinkpol service, as light as a native one can be.

    cargo run --release -- [--socket PATH] [--interval SECONDS] [--watch-only]

`--watch-only` shows the status and takes no action. The build needs `protoc`.

The icon is a disc when connected, a ring when not, a ring struck through when the state is unknown; orange while the kill switch is off or not in place.

`proto/localapi.proto` is thinkpol-vpn's `proto/thinkpol/localapi/v1/localapi.proto` as of its commit 4c450bd0a359.

To try the menu without the service, run the stand-in, `cargo run --example standin -- SOCKET`, and pass the tray the same `--socket`. `cargo test` uses it too.
