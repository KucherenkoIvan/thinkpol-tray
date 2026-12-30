# Building thinkpol-tray

Every build needs Rust 1.101 and `protoc`.

## macOS

```sh
make app    # target/thinkpol.app, signed for this machine only
```

It needs Python 3, Go, and a checkout of [thinkpol-vpn](https://github.com/KucherenkoIvan/thinkpol-vpn) beside this one, or `VPN=<path>`. Its `thinkpol`, for Apple Silicon, goes into the app.

Put the app into Applications and press **Install**: from any other place it installs nothing. An administrator's answer has root copy that `thinkpol` out of the app, compare its hash with the one that the app took at the click, and run `thinkpol service install`. Where an older service runs, the button is **Update**, for `thinkpol service update`. It compares the versions that `git describe` made, so a build from a checkout without tags is never offered as an update.

The app needs macOS 14 or later. Opened from its bundle for the first time, it adds itself to the login items; System Settings takes it out again.

## Windows

```sh
make windows   # target/windows/thinkpol-setup.exe
```

It builds on macOS and Linux too. It needs [llvm-mingw](https://github.com/mstorsjo/llvm-mingw) on the `PATH`, `rustup target add x86_64-pc-windows-gnullvm`, Python 3, Go, and a checkout of [thinkpol-vpn](https://github.com/KucherenkoIvan/thinkpol-vpn) beside this one, or `VPN=<path>`.

In the setup are the app, WinUI's own files, `thinkpol.exe`, the licences and a list of every file's hash. It unpacks them to a new folder and has that `thinkpol.exe` copy them to Program Files as an administrator, which checks each file on the way. A setup built without `make windows` is empty and installs nothing.

## Linux

The app is GTK 4.14 and libadwaita 1.5. It builds in an image, on any machine with Docker, for x86-64:

    docker build --target build -t thinkpol-tray-build linux
    linux/build.sh cargo build
    linux/build.sh cargo clippy --lib --bins --tests --example standin -- -D warnings
    linux/pack.sh ../thinkpol-vpn   # target/linux/thinkpol.deb; needs Go, Rust and Python 3

    docker build --target desktop -t thinkpol-tray-desktop linux
    linux/test-package.sh thinkpol-tray-desktop target/linux/thinkpol.deb

The test installs, updates, breaks and removes the package in a container with systemd. `linux/pictures.py` takes pictures of it on Ubuntu's own desktop, on a screen that isn't there.

Opened on Ubuntu 24.04 or later, `thinkpol.deb` is installed by App Center. Then open thinkpol from the applications and press **Allow this user**, once. A newer package installs over it the same way. Removing it leaves the keys and the settings.

## A version's files

On a Mac with all of the above, `make release` makes the files for all three systems, with their checksums, in `dist/`. This checkout and thinkpol-vpn's have to be at the same version tag, with nothing changed in them. `make release VERSION=v0.5.0-try` is for trying it without a tag.

## The stand-in

The stand-in answers the app's calls in place of the service and changes nothing on the machine. The [front page](../README.md#try-it) has the commands.

With a scene's name after the socket it starts in that one, with a wrong name it lists them, and a line on its input changes to another. Give the app both sockets, or it uses the real service. Not run from its bundle, the app prints its notifications.

On Windows the socket is a pipe's path, `\\.\pipe\standin`, and the stand-in runs as an administrator: the app talks to no other's pipe. Give the app the name of a service that isn't there as `--start-socket`.

A debug build also draws itself, light and dark, into PNG files: `--shot PATH window` (or `addresses`, `quit`, `leave`, `leave NAME` of another space, a join link, an entry node's name for its picker, `failed` for an install that did). `--bundled /Applications/thinkpol.app v0.5.0` has it offer that version of the service as from that place: press nothing then.

## The code

- `src/service.rs`, `src/model.rs`, `src/menu.rs`: the calls, what the app shows for what the service answers, and the menu's contents. They draw nothing; `src/service/` has each system's way to the service.
- `src/report.rs`: Save report has the installed thinkpol write it (`thinkpol report -save`), and writes a few lines itself where that can't.
- `src/mac/`: AppKit, through [objc2](https://github.com/madsmtm/objc2). `administrator.rs` has what asks for an administrator.
- `src/win/`: the icon and its menu, which run all day, and the window, a second run of the program that ends when it is closed. WinUI, through [windows-reactor](https://crates.io/crates/windows-reactor), is only in the window's. `administrator.rs` has what asks for an administrator.
- `src/linux/`: GTK and libadwaita. `tray.rs` is the eye and its menu over D-Bus, for a desktop that shows StatusNotifierItem; without one the window does everything. `linux/package/` is what the package has besides the two programs.
- `windows/setup/` is the setup, and `windows/pack.py` makes it. The licences for every system come from thinkpol-vpn's `release/files.py`.
- `proto/localapi.proto` is thinkpol-vpn's `proto/thinkpol/localapi/v1/localapi.proto` as of its commit 28b9e4e8.
