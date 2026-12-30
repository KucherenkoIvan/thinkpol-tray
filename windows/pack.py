#!/usr/bin/env python3
"""Makes the file that somebody gets for Windows, target/windows/thinkpol-setup.exe.
In it are the app with WinUI's files, thinkpol.exe from a thinkpol-vpn checkout, the
licences, and files.sha256 with every other file's hash.

    pack.py THINKPOL-VPN
"""

import hashlib, io, json, os, shutil, subprocess, sys, tarfile, tempfile, urllib.request, zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
TARGET = "x86_64-pc-windows-gnullvm"
OUT = HERE / "target/windows/thinkpol"
CARGOS_OWN = {"build", "deps", "examples", "incremental"}


def says(*command, cwd=HERE, **env):
    return subprocess.run(command, cwd=cwd, env=os.environ | env, check=True, stdout=subprocess.PIPE, text=True).stdout


def build(package, **env):
    says("cargo", "build", "--release", "--package", package, "--target", TARGET, **env)
    target = json.loads(says("cargo", "metadata", "--no-deps", "--format-version", "1"))["target_directory"]
    return Path(target, TARGET, "release")


class Package(io.RawIOBase):
    """One of Microsoft's at nuget.org, of which only what is asked for is fetched."""

    def __init__(self, name, version):
        name = name.lower()
        self.url = f"https://api.nuget.org/v3-flatcontainer/{name}/{version}/{name}.{version}.nupkg"
        self.at, self.size = 0, int(self.fetch(0, 0).headers["Content-Range"].split("/")[1])

    def fetch(self, first, last):
        return urllib.request.urlopen(urllib.request.Request(self.url, headers={"Range": f"bytes={first}-{last}"}))

    def readable(self):
        return True

    seekable = readable

    def tell(self):
        return self.at

    def seek(self, offset, whence=0):
        self.at = offset + (0, self.at, self.size)[whence]
        return self.at

    def readinto(self, buffer):
        n = min(len(buffer), self.size - self.at)
        if n > 0:
            buffer[:n] = self.fetch(self.at, self.at + n - 1).read()
            self.at += n
        return max(n, 0)


def others(vpn):
    """Whose licences no tool lists, and their texts."""
    with zipfile.ZipFile(next((vpn / "bin").glob("wintun-*.zip"))) as wintun:
        yield "Wintun", wintun.read("wintun/LICENSE.txt").decode()
    mingw = Path(shutil.which("llvm-windres")).resolve().parent.parent
    yield "LLVM's runtime", (mingw / "LICENSE.TXT").read_text()
    yield "mingw-w64's runtime", (mingw / "x86_64-w64-mingw32/share/mingw32/COPYING.MinGW-w64-runtime.txt").read_text()
    # The build keeps nothing of Microsoft's packages but the files, so these are read there.
    cache = Path(os.environ.get("XDG_CACHE_HOME", Path.home() / ".cache"), "windows-reactor-setup/temp/v1")
    packages = sorted(cache.glob("Microsoft.*[0-9]"))
    if not packages:
        sys.exit(f"{cache} has none of Microsoft's packages, whose licences go along: build without target/")
    for package in packages:
        with zipfile.ZipFile(io.BufferedReader(Package(*package.name.split("-", 1)), 1 << 16)) as nuget:
            names = [n for n in nuget.namelist() if n.lower() in ("license.txt", "notice.txt")]
            yield package.name, "\n\n".join(nuget.read(name).decode("utf-8-sig") for name in names)


def licences(vpn):
    with tempfile.TemporaryDirectory() as at:
        given = []
        for name, text in others(vpn):
            file = Path(at, name)
            file.write_text(text)
            given += ["--other", name, file]
        return says(sys.executable, "-B", vpn / "release/files.py", "licences", "--text", "LICENSE", "--text", vpn / "LICENSE",
                    *given, "--cargo", ".", TARGET, "--go", vpn, "./cmd/thinkpol", "windows/amd64")


def main():
    vpn = Path(sys.argv[1]).resolve()
    says("make", "build-windows", cwd=vpn)
    built = build("thinkpol-tray")
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir(parents=True)
    for file in built.iterdir():
        if file.is_dir() and file.name not in CARGOS_OWN:
            shutil.copytree(file, OUT / file.name)
        elif file.suffix in (".dll", ".pri"):
            shutil.copy(file, OUT)
    shutil.copy(built / "thinkpol-tray.exe", OUT)
    shutil.copy(vpn / "bin/thinkpol.exe", OUT)
    (OUT / "licences.txt").write_text(licences(vpn))

    files = sorted(f for f in OUT.rglob("*") if f.is_file())
    sums = [f"{hashlib.sha256(f.read_bytes()).hexdigest()}  {f.relative_to(OUT).as_posix()}\n" for f in files]
    list = "".join(sums).encode()
    (OUT / "files.sha256").write_bytes(list)
    with tempfile.TemporaryDirectory() as packed:
        shutil.copy(OUT / "files.sha256", packed)
        with tarfile.open(Path(packed, "files.tar.xz"), "w:xz", preset=9) as files:
            files.add(OUT, ".", filter=lambda file: file.replace(uid=0, gid=0, uname="", gname="", mode=0o755, deep=False))
        setup = build("thinkpol-setup", THINKPOL_PACKED=packed) / "thinkpol-setup.exe"
    print(shutil.copy(setup, OUT.parent))


main()
