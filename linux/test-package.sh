#!/bin/sh
# Installs, updates and removes the package where systemd runs, in a container of its
# own from the image of `Dockerfile`'s stage `desktop`:
#   linux/test-package.sh IMAGE DEB
set -eu
image=$1 name=thinkpol-package-$$
docker run -d --name $name --cgroupns private --cap-add NET_ADMIN --cap-add SYS_ADMIN --security-opt apparmor=unconfined \
    --device /dev/net/tun --tmpfs /run --tmpfs /run/lock --user root --entrypoint sh "$image" \
    -c 'mount -o remount,rw /sys/fs/cgroup; exec env container=docker /sbin/init' > /dev/null
trap 'docker rm -f $name > /dev/null' EXIT
docker cp -q "$2" $name:/root/1.deb
docker exec -i $name bash -Eeu <<'EOF'
trap 'echo "failed: $BASH_COMMAND"' ERR
says() { echo "== $*"; }
fails() { if "$@" > /root/log 2>&1; then echo "it didn't fail: $*"; exit 1; fi; }
apt() { DEBIAN_FRONTEND=noninteractive apt-get -y -qq -o Dpkg::Use-Pty=0 "$@" > /root/log 2>&1 || { tail -30 /root/log; return 1; }; }
kept() { find /etc/thinkpol /var/lib/thinkpol -type f ! -name '*crash*' -exec sha256sum {} + | sort; }
answers() { timeout 30 sh -c 'until thinkpol status > /root/status 2>&1; do sleep 1; done' || { cat /root/status; return 1; }; }
stays() { [ "$(kept)" = "$before" ] || { echo "changed:"; diff <(echo "$before") <(kept); }; }
# Another build of thinkpol, in a package with this number.
package() {
    rm -rf /root/tree && dpkg-deb -R /root/1.deb /root/tree
    sed -i "s/^Version: .*/Version: 9.$1/" /root/tree/DEBIAN/control
    if [ -n "${2-}" ]; then echo "$2" > /root/tree/usr/lib/thinkpol/thinkpol; else echo "$1" >> /root/tree/usr/lib/thinkpol/thinkpol; fi
    dpkg-deb -b /root/tree "/root/$1.deb" > /dev/null
}
runs() { cmp -s /usr/lib/thinkpol/thinkpol /usr/local/bin/thinkpol && answers && systemctl is-active -q thinkpol; }

until [ -S /run/dbus/system_bus_socket ]; do sleep 0.2; done
systemctl is-system-running --wait > /dev/null || true
apt update

says "over a thinkpol that somebody set up by hand"
package 1
/root/tree/usr/lib/thinkpol/thinkpol service install -user= -mode lan > /dev/null
answers
echo "a key" > /etc/thinkpol/of-the-member
before=$(kept)
apt install /root/1.deb
runs
stays
[ "$(/usr/bin/thinkpol-tray --no-such-option 2>&1 | cut -d: -f1)" = usage ]

says "an update"
package 2
apt install /root/2.deb
runs
stays

says "one that is cut off with the new thinkpol in place"
package 3
old=$(sha256sum < /usr/local/bin/thinkpol)
dpkg -i /root/3.deb > /root/log 2>&1 &
timeout 60 sh -c "while [ \"\$(sha256sum < /usr/local/bin/thinkpol)\" = '$old' ]; do sleep 0.02; done"
pkill -9 -f 'dpkg|postinst|service (update|install)' || true
wait || true
record=/usr/local/bin/.thinkpol.update.lock
[ -s $record ]
# What still runs of it holds the record.
fails flock $record dpkg --configure -a
[ -s $record ]
flock $record true
dpkg --configure -a > /root/log 2>&1 || { cat /root/log; exit 1; }
runs
[ ! -s $record ]
stays

says "one whose thinkpol can't be installed"
package 4 '#!/bin/sh
[ "$1" = version ] && exec /usr/local/bin/thinkpol version
[ "$2" = update ] && exec /usr/local/bin/thinkpol "$@"
exit 1'
old=$(sha256sum < /usr/local/bin/thinkpol)
fails dpkg -i /root/4.deb
[ "$old" = "$(sha256sum < /usr/local/bin/thinkpol)" ]
answers
systemctl is-active -q thinkpol
stays
package 5
apt install /root/5.deb
runs
stays

says "a login"
login=/etc/xdg/autostart/org.thinkpol.app.desktop
desktop-file-validate $login
at_login() { $1 timeout 60 $(sed -n 's/^Exec=//p' $login) > /root/log 2>&1; }
thinkpol connect-on-boot off > /dev/null
at_login
[ ! -s /root/log ]
systemctl stop thinkpol
at_login
systemctl is-active -q thinkpol
thinkpol connect-on-boot on > /dev/null
# To a user whom the service doesn't answer.
at_login "runuser -u member --"
[ ! -s /root/log ]
# It stays, for which there is no screen here.
fails at_login
grep -q -i display /root/log
before=$(kept)

says "a removal, which leaves the keys, the settings and the group"
apt remove thinkpol
[ ! -e $login ]
apt purge thinkpol
fails systemctl cat thinkpol
[ ! -e /usr/local/bin/thinkpol ]
[ ! -e /usr/lib/thinkpol ]
stays
getent group thinkpol > /dev/null

says "on a machine that never had it"
rm -r /etc/thinkpol /var/lib/thinkpol
apt install /root/1.deb
runs
EOF
