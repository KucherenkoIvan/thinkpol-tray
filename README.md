# thinkpol-tray

The desktop app of [thinkpol](https://github.com/KucherenkoIvan/thinkpol-vpn), a private network for your own people: your computers, phones and rented servers, wherever they are. Such a network is called a **space**. The app is an icon in the menu bar, the taskbar or the panel, and one window: connect and disconnect, join a space by a link, pick where your internet traffic leaves, see what is wrong.

<img src="docs/images/desktop-app.png" width="320" alt="The app on a Mac with example data, connected: the exit in use, what goes through the tunnel, two servers with their response times, and the kill switch.">

It is for the people who use a space. Whoever runs one draws it in [thinkpol-admin](https://github.com/KucherenkoIvan/thinkpol-admin). The app does no networking itself. It controls the thinkpol service on the same computer.

## How far it is

Early and little used. Nobody from outside has reviewed its security. The app and the service have to match, so build both from their newest commits. There are no files to download yet, so you build it yourself.

The app hides nothing by itself. What others can see of a space's traffic is on [thinkpol-vpn's page](https://github.com/KucherenkoIvan/thinkpol-vpn#what-it-hides-and-what-it-doesnt).

## What it runs on

| System | Drawn with |
|---|---|
| macOS 14 or later | AppKit |
| Windows 11, x86-64 | WinUI |
| Ubuntu 24.04 or later, x86-64 | GTK and libadwaita |

## Try it

You can look at the app without the service. A stand-in answers in its place and changes nothing on the computer. On a Mac you need Git, [Rust](https://rustup.rs) 1.101 or later and `protoc` (`brew install protobuf`):

```sh
git clone https://github.com/KucherenkoIvan/thinkpol-tray
cd thinkpol-tray
mkdir /tmp/standin
cargo run --example standin -- /tmp/standin/api.sock
```

And in a second terminal, in the same folder:

```sh
cargo run -- --socket /tmp/standin/api.sock --start-socket /tmp/standin/start.sock
```

Give the app both sockets, or it uses the real service. An eye appears in the menu bar. It is open when connected and crossed out when not. Red means that something keeps the connection from working. Orange means that the kill switch, which stops internet traffic while the connection is down, is off or not in force. Ctrl+C ends either program.

To use it for real, install the [thinkpol service](https://github.com/KucherenkoIvan/thinkpol-vpn#try-it) and build the app with `make app`. For Windows and Linux you build a package that has the service in it, as [Building](docs/building.md) says.

## How it is put together

One Rust program with a part of its own for each system: `src/mac`, `src/win`, `src/linux`. What the app shows for what the service answers is in `src/model.rs`, the same for all three. More is in [Building](docs/building.md#the-code).

It is one of five repositories; [thinkpol-vpn](https://github.com/KucherenkoIvan/thinkpol-vpn#how-it-is-put-together) says how they belong together.

## Problems

Something doesn't work: [open an issue](https://github.com/KucherenkoIvan/thinkpol-tray/issues). A security hole: [report it privately](SECURITY.md). To change something: [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

[MIT](LICENSE)
