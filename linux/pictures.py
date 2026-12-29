#!/usr/bin/env python3
"""Pictures of the app on Ubuntu's desktop, against the stand-in: in the image's
stage `desktop`, with the programs in /target/debug and a folder for the pictures.

    dbus-run-session -- python3 linux/pictures.py FOLDER [light|dark] [NAME...]
"""

import json
import os
import subprocess
import sys
import time

import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib  # noqa: E402

FOLDER, LOOK, ONLY = sys.argv[1], sys.argv[2], sys.argv[3:]
SCREEN = (1000, int(os.environ.get("HIGH", "1160")))
SOCKETS = f"/tmp/standin-{LOOK}"
# Name, scene, and what is done before the picture: a click at a place in the
# window, a menu of the panel, or a scale for all text.
PICTURES = [
    ("connected", "two spaces", None),
    ("spaces", "two spaces", (110, 72)),
    ("transports", "transports picked", "transports"),
    ("no-space", "no space", None),
    ("waiting", "waiting", None),
    ("no-server-answers", "no server answers", None),
    ("lan", "lan", None),
    ("disconnected", "disconnected", None),
    ("addresses", "connected", (110, 477)),
    ("leave", "connected", (110, 938)),
    ("menu", "two spaces", "eye"),
    ("text-200", "two spaces", "text"),
]


def bus_call(name, path, interface, method, arguments):
    bus = Gio.bus_get_sync(Gio.BusType.SESSION)
    return bus.call_sync(name, path, interface, method, arguments, None, 0, 20000).unpack()


def shell(script):
    arguments = GLib.Variant("(s)", (script,))
    ok, answer = bus_call("org.gnome.Shell", "/org/gnome/Shell", "org.gnome.Shell", "Eval", arguments)
    if not ok:
        raise RuntimeError(f"{script}: {answer}")
    return json.loads(answer) if answer else None


def until(what, holds, seconds=30):
    end = time.time() + seconds
    while time.time() < end:
        try:
            if value := holds():
                return value
        except (GLib.Error, RuntimeError):
            pass
        time.sleep(0.2)
    raise SystemExit(f"not within {seconds} s: {what}")


def settings(schema, name, value):
    subprocess.run(["gsettings", "set", schema, name, value], check=True)


def window():
    return shell(
        "const w = global.get_window_actors().map(a => a.meta_window).find(w => w.title && w.get_wm_class() !== null);"
        "w ? (() => { const r = w.get_frame_rect(); return [r.x, r.y, r.width, r.height]; })() : null"
    )


def click(x, y):
    shell(
        f"global.pointer.notify_absolute_motion(imports.gi.GLib.get_monotonic_time(), {x}, {y}); true"
    )
    time.sleep(0.3)
    for state in ("PRESSED", "RELEASED"):
        shell(
            f"global.pointer.notify_button(imports.gi.GLib.get_monotonic_time(), 1, imports.gi.Clutter.ButtonState.{state}); true"
        )
        time.sleep(0.1)


def picture(name):
    path = os.path.join(FOLDER, f"{name}-{LOOK}.png")
    arguments = GLib.Variant("(bbs)", (False, False, path))
    place = "org.gnome.Shell.Screenshot"
    print(name, bus_call(place, "/org/gnome/Shell/Screenshot", place, "Screenshot", arguments), window(), flush=True)


def main():
    os.makedirs(SOCKETS, exist_ok=True)
    # Ubuntu's own settings go by it.
    os.environ["XDG_CURRENT_DESKTOP"] = "ubuntu:GNOME"
    subprocess.run(["dbus-update-activation-environment", "XDG_CURRENT_DESKTOP"], check=True)
    interface = "org.gnome.desktop.interface"
    settings(interface, "color-scheme", "prefer-dark" if LOOK == "dark" else "default")
    settings(interface, "gtk-theme", "Yaru-dark" if LOOK == "dark" else "Yaru")
    settings(interface, "icon-theme", "Yaru-dark" if LOOK == "dark" else "Yaru")
    settings("org.gnome.shell", "enabled-extensions", "['ubuntu-appindicators@ubuntu.com']")
    settings("org.gnome.shell", "welcome-dialog-last-shown-version", "999")
    size = "x".join(map(str, SCREEN))
    log = open(os.path.join(FOLDER, f"log-{LOOK}.txt"), "w")
    # The shell wants a system bus, though nothing has to be on it.
    system = f"unix:path={SOCKETS}/system"
    subprocess.Popen(["dbus-daemon", "--session", "--nofork", f"--address={system}"], stdout=log, stderr=log)
    until("the system bus is up", lambda: os.path.exists(f"{SOCKETS}/system"))
    os.environ["DBUS_SYSTEM_BUS_ADDRESS"] = system
    shell_runs = subprocess.Popen(
        ["gnome-shell", "--headless", "--unsafe-mode", "--mode=ubuntu", "--wayland", "--no-x11", "--virtual-monitor", size],
        stdout=log,
        stderr=log,
    )
    until("the shell is up", lambda: shell("Main.layoutManager._startingUp === false"))
    shell("Main.overview.hide(); true")
    shell(
        "const seat = imports.gi.Clutter.get_default_backend().get_default_seat();"
        "global.pointer = seat.create_virtual_device(imports.gi.Clutter.InputDeviceType.POINTER_DEVICE); true"
    )
    display = os.environ | {"WAYLAND_DISPLAY": "wayland-0", "ADW_DISABLE_PORTAL": "1"}
    standin = subprocess.Popen(
        ["/target/debug/examples/standin", f"{SOCKETS}/api.sock", "connected"],
        stdin=subprocess.PIPE,
        stdout=log,
        stderr=log,
        text=True,
    )
    until("the stand-in is up", lambda: os.path.exists(f"{SOCKETS}/api.sock"))
    app = ["/target/debug/thinkpol-tray", "--socket", f"{SOCKETS}/api.sock", "--start-socket", f"{SOCKETS}/start.sock"]
    for name, scene, does in PICTURES:
        if ONLY and name not in ONLY:
            continue
        print(scene, file=standin.stdin, flush=True)
        settings(interface, "text-scaling-factor", "2.0" if does == "text" else "1.0")
        runs = subprocess.Popen(app, stdout=log, stderr=log, env=display)
        until("the window is there", window)
        time.sleep(3)
        x, y, wide, _ = window()
        # The first click in a window may be lost.
        click(x + 30, y + 20)
        if does == "eye":
            shell(
                "const item = Object.entries(Main.panel.statusArea).find(([name]) => name.startsWith('appindicator'));"
                "item[1].menu.open(); true"
            )
        elif does == "transports":
            # In the first row under Connections.
            click(x + wide - 90, y + int(os.environ.get("TRANSPORTS_AT", "593")))
        elif isinstance(does, tuple):
            click(x + does[0], y + does[1])
        time.sleep(1.5)
        picture(name)
        runs.terminate()
        runs.wait()
        until("the window is gone", lambda: window() is None or not window())
    standin.kill()
    shell_runs.kill()


main()
