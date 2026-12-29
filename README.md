# thinkpol-tray

The desktop app of [thinkpol-vpn](https://github.com/KucherenkoIvan/thinkpol-vpn), for the Mac, Windows 11 and Linux: an eye in the menu bar, the taskbar or the panel and one window, native and light. It talks to the thinkpol service on the same machine.

    make app      # target/thinkpol.app, signed for this machine only
    make test
    make lint

The build needs Rust 1.101 and `protoc`. The app needs macOS 14.

    make windows  # target/windows/thinkpol-setup.exe: the file that somebody gets
    make lint-windows

These build on the Mac too, or on Linux. They need [llvm-mingw](https://github.com/mstorsjo/llvm-mingw) on the PATH and `rustup target add x86_64-pc-windows-gnullvm`; `make windows` also needs Go and a thinkpol-vpn checkout beside this one, or `VPN=PATH`. In the setup are the app, WinUI's own files, `thinkpol.exe`, the licences and a list of every file's hash. It unpacks them to a new folder and has that `thinkpol.exe` copy them to Program Files as an administrator, which checks each file on the way. Without `make windows` nothing is in it, and it installs nothing.

### Linux

A member downloads `thinkpol.deb`, for Ubuntu 24.04 and later on an ordinary PC, and opens it: App Center installs it.
Then they open thinkpol from the applications and press **Allow this user**, once.
A newer `thinkpol.deb` installs over it the same way; removing it leaves the keys and the settings.

It is GTK 4.14 and libadwaita 1.5, and builds in an image, on any machine with Docker:

    docker build --target build -t thinkpol-tray-build linux
    linux/build.sh cargo build
    linux/build.sh cargo clippy --lib --bins --tests --example standin -- -D warnings
    linux/pack.sh ../thinkpol-vpn   # target/linux/thinkpol.deb; needs Go

    docker build --target desktop -t thinkpol-tray-desktop linux
    linux/test-package.sh thinkpol-tray-desktop target/linux/thinkpol.deb

The test installs, updates, breaks and removes the package in a container with systemd. `linux/pictures.py` takes pictures of it on Ubuntu's own desktop, on a screen that isn't there.

The eye is open when connected, crossed out when not, red when nobody in the space answers and orange while the kill switch is off. While connecting its pupil spins; while an admin decides on a join request it is an hourglass. In the panel on Linux neither moves.

## Without the service

The stand-in serves the same calls and changes nothing on the machine:

    mkdir /tmp/standin
    cargo run --example standin -- /tmp/standin/api.sock [SCENE]
    cargo run -- --socket /tmp/standin/api.sock --start-socket /tmp/standin/start.sock

Without a right scene it lists them; a line on its input changes to another. Give the app both sockets, or it uses the real service. Not run from its bundle, the app prints its notifications.

On Windows the socket is a pipe's path, `\\.\pipe\standin`, and the stand-in runs as an administrator: the app talks to no other's pipe. Give the app the name of a service that isn't there as `--start-socket`.

A debug build also draws itself, light and dark, into PNG files: `--shot PATH window` (or `addresses`, `quit`, `leave`, `leave NAME` of another space, a join link, an entry node's name for its picker).

## The code

- `src/service.rs`, `src/model.rs`, `src/menu.rs`: the calls, what the app shows for what the service answers, and the menu's contents. They draw nothing; `src/service/` has each system's way to the service.
- `src/report.rs`: Save report has the installed thinkpol write it (`thinkpol report -save`), and writes a few lines itself where that can't.
- `src/mac/`: AppKit, through [objc2](https://github.com/madsmtm/objc2).
- `src/win/`: the icon and its menu, which run all day, and the window, a second run of the program that ends when it is closed. WinUI, through [windows-reactor](https://crates.io/crates/windows-reactor), is only in the window's. `administrator.rs` has what asks for an administrator.
- `src/linux/`: GTK and libadwaita. `tray.rs` is the eye and its menu over D-Bus, for a desktop that shows StatusNotifierItem; without one the window does everything. `linux/package/` is what the package has besides the two programs.
- `windows/setup/` is the setup, and `windows/pack.py` makes it.
- `proto/localapi.proto` is thinkpol-vpn's `proto/thinkpol/localapi/v1/localapi.proto` as of its commit b8ac36ed.
