#!/bin/sh
# Makes the package that somebody gets, target/linux/thinkpol.deb: the app, and
# thinkpol from a thinkpol-vpn checkout.
#   linux/pack.sh THINKPOL-VPN [VERSION]
set -eu
vpn=$(cd "$1" && pwd)
cd "$(dirname "$0")/.."
export GOOS=linux GOARCH=amd64 CGO_ENABLED=0
files() { python3 -B "$vpn/release/files.py" "$@"; }
number=$(files number ${2:+--version "$2"} . "$vpn")
export THINKPOL_VERSION="${number% *}"
version=$(echo "$THINKPOL_VERSION" | tr - '~') # to Debian that is less than the version without it

make -C "$vpn" build ${2:+VERSION="$2"}
linux/build.sh cargo build --release --bin thinkpol-tray
out=target/linux
rm -rf $out
mkdir -p $out/all/usr/bin $out/all/usr/share/doc/thinkpol
cp -R linux/package/. $out/all
cp "$vpn/bin/thinkpol" $out/all/usr/lib/thinkpol/
linux/build.sh cat /target/release/thinkpol-tray > $out/all/usr/bin/thinkpol-tray
files licences --text LICENSE --text "$vpn/LICENSE" --cargo . x86_64-unknown-linux-gnu --go "$vpn" ./cmd/thinkpol linux/amd64 \
    > $out/all/usr/share/doc/thinkpol/copyright
sed -i.was "s/VERSION/$version/" $out/all/DEBIAN/control
rm $out/all/DEBIAN/control.was
find $out/all -type d -exec chmod 755 {} +
find $out/all -type f -exec chmod 644 {} +
chmod 755 $out/all/DEBIAN/p* $out/all/usr/bin/* $out/all/usr/lib/thinkpol/*
# Without this a Mac's tar adds a ._ file to each.
export COPYFILE_DISABLE=1
tar -C $out/all -c . | linux/build.sh sh -c 'mkdir /tmp/all && tar -C /tmp/all -x && dpkg-deb -Zxz --root-owner-group -b /tmp/all /tmp/out.deb >&2 && cat /tmp/out.deb' > $out/thinkpol.deb
echo "$out/thinkpol.deb $version"
