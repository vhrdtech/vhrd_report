#!/bin/bash
# What else runs on the server, inside the trial's container. Each case says "ok" or "WRONG"; one wrong case ends it
# with 1. run.sh PROGRAM neighbours.sh
set -uo pipefail

install=/root/deploy/install.sh
program=/usr/local/bin/vhrd_report_server
wrong=0
verdict() {
  local text=$1
  shift
  if "$@"; then echo "ok: $text"; else echo "WRONG: $text"; wrong=1; fi
}
put_in() { $install --yes "${options[@]}" "$@" >/root/log 2>&1; }
take_out() { $install --remove --delete-reports --yes >/root/log 2>&1; }
# shellcheck source=deploy/try/ready.sh
. "$(dirname "$0")/ready.sh"

# a program of a container (with processes and a root folder of its own) whose user has the same number
put_in || { cat /root/log; exit 1; }
mount -t tmpfs none /mnt
mkdir /mnt/usr
mount --bind /usr /mnt/usr
ln -s usr/lib usr/lib64 usr/bin /mnt/
for user in vhrd_report vhrd_report_out; do
  unshare --pid --fork --kill-child --root=/mnt setpriv --reuid="$(id -u $user)" --clear-groups sleep 300 &
done
sleep 1
verdict "two such programs run" test "$(pgrep -xc sleep)" = 2
take_out
verdict "a removal ends no program of a container" test "$(pgrep -xc sleep)" = 2
verdict "and it takes the users away" test -z "$(getent passwd vhrd_report vhrd_report_out)"
pkill -x sleep

# the installer is ended in the middle of an update
put_in || { cat /root/log; exit 1; }
old=$(sha256sum <$program)
cp $program /root/new_program
printf 'new' >>/root/new_program
$install --yes "${options[@]}" --binary /root/new_program >/root/log 2>&1 &
installer=$!
for _ in $(seq 400); do [ "$(sha256sum <$program)" = "$old" ] || break; sleep 0.02; done
kill -TERM $installer
wait $installer
verdict "an update that is ended brings the old program back" test "$(sha256sum <$program)" = "$old"
verdict "and the inbox runs" systemctl is-active -q vhrd_report.service
take_out

# a site on one address of the server only: nginx gives that address to it, whatever the name is
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -keyout /root/own.key -out /root/own.crt \
  -subj /CN=report.example -addext subjectAltName=DNS:report.example -days 2 2>/dev/null
cp /root/own.crt /usr/local/share/ca-certificates/own.crt
update-ca-certificates >/dev/null 2>&1
ip addr add 198.51.100.9/32 dev lo
cat >/etc/nginx/sites-enabled/one-address <<'SITE'
server {
    listen 198.51.100.9:443 ssl;
    ssl_certificate /root/own.crt;
    ssl_certificate_key /root/own.key;
    server_name one.example;
    location / { return 200 "one address\n"; }
}
SITE
systemctl reload nginx
sed 's/^127\.0\.0\.1\(.*report\.example\)/198.51.100.9\1/' /etc/hosts >/root/hosts
cat /root/hosts >/etc/hosts
reached=no
put_in --certificate /root/own.crt --certificate-key /root/own.key && reached=said
[ "$(curl -sS -o /dev/null -w '%{http_code}' https://report.example/)" != 404 ] || reached=yes
verdict "an inbox that its public address does not reach is not called OK" test $reached != said
exit $wrong
