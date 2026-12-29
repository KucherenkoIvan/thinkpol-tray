#!/bin/sh
# Makes the package that somebody gets, target/linux/thinkpol.deb: the app, and
# thinkpol from a thinkpol-vpn checkout.
#   linux/pack.sh THINKPOL-VPN
set -eu
vpn=$(cd "$1" && pwd)
cd "$(dirname "$0")/.."
export GOOS=linux GOARCH=amd64 CGO_ENABLED=0
# Higher with every commit of either, so that a newer package is an update.
version=0.1.$(($(git rev-list --count HEAD) + $(git -C "$vpn" rev-list --count HEAD)))
version=$version+$(git rev-parse --short=8 HEAD).$(git -C "$vpn" rev-parse --short=8 HEAD)

make -C "$vpn" build
linux/build.sh cargo build --release --bin thinkpol-tray
out=target/linux
rm -rf $out
mkdir -p $out/all/usr/bin $out/all/usr/share/doc/thinkpol
cp -R linux/package/. $out/all
cp "$vpn/bin/thinkpol" $out/all/usr/lib/thinkpol/
linux/build.sh cat /target/release/thinkpol-tray > $out/all/usr/bin/thinkpol-tray
{
    cat LICENSE
    linux/build.sh sh -c 'cargo tree -e normal --prefix none -f "{p}" | cut -d" " -f1,2 | sort -u | while read -r name version; do
        for file in /target/cargo/registry/src/*/"$name-${version#v}"/[LCN][IO][CPT][EYI]*; do
            [ -f "$file" ] && printf "\n\n%s\n\n" "$name ${version#v}" && cat "$file"
        done
    done; true'
    module='{{with .Module}}{{if not .Main}}{{.Path}} {{.Dir}}{{end}}{{end}}'
    (cd "$vpn" && go list -deps -f "$module" ./cmd/thinkpol && echo "Go $(go env GOROOT)") | sort -u | while read -r name folder; do
        [ -z "$name" ] || for file in "$folder"/[LCN][IO][CPT][EYI]*; do
            [ -f "$file" ] && printf '\n\n%s\n\n' "$name" && cat "$file"
        done
    done || true
} > $out/all/usr/share/doc/thinkpol/copyright
sed -i.was "s/VERSION/$version/" $out/all/DEBIAN/control
rm $out/all/DEBIAN/control.was
find $out/all -type d -exec chmod 755 {} +
find $out/all -type f -exec chmod 644 {} +
chmod 755 $out/all/DEBIAN/p* $out/all/usr/bin/* $out/all/usr/lib/thinkpol/*
tar -C $out/all -c . | linux/build.sh sh -c 'mkdir /tmp/all && tar -C /tmp/all -x && dpkg-deb --root-owner-group -b /tmp/all /tmp/out.deb >&2 && cat /tmp/out.deb' > $out/thinkpol.deb
echo "$out/thinkpol.deb $version"
