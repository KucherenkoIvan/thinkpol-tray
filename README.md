# thinkpol-tray

The desktop app of [thinkpol-vpn](https://github.com/KucherenkoIvan/thinkpol-vpn), for the Mac: an eye in the menu bar and one window, native and light. It talks to the thinkpol service on the same machine.

    make app      # target/thinkpol.app, signed for this machine only
    make test
    make lint

The build needs `protoc`. The app needs macOS 14.

The eye is open when connected, crossed out when not, red when no server answers and orange while the kill switch is off. While connecting its pupil spins; while an admin decides on a join request it is an hourglass.

## Without the service

The stand-in serves the same calls and changes nothing on the machine:

    mkdir /tmp/standin
    cargo run --example standin -- /tmp/standin/api.sock [SCENE]
    cargo run -- --socket /tmp/standin/api.sock --start-socket /tmp/standin/start.sock

Without a right scene it lists them; a line on its input changes to another. Give the app both sockets, or it uses the real service. Not run from its bundle, the app prints its notifications.

A debug build also draws itself, light and dark, into PNG files: `--shot PATH window` (or `addresses`, `quit`, `leave`, a join link, an entry node's name for its picker).

## The code

- `src/service.rs`, `src/model.rs`, `src/menu.rs`: the calls, what the app shows for what the service answers, and the menu's contents. Nothing in them is the Mac's.
- `src/mac/`: AppKit, through [objc2](https://github.com/madsmtm/objc2).
- `proto/localapi.proto` is thinkpol-vpn's `proto/thinkpol/localapi/v1/localapi.proto` as of its commit 3006029a.
