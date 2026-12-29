#!/bin/bash
# The limits at their edges through nginx, inside the trial's container.
set -Eeuo pipefail
trap 'echo "FAILED at line $LINENO: $BASH_COMMAND" >&2' ERR

url=https://report.example/1/report
ok() { echo "ok: $*"; }
# shellcheck source=deploy/try/ready.sh
. "$(dirname "$0")/ready.sh"

/root/deploy/install.sh --yes "${options[@]}" >/root/log 2>&1 || { cat /root/log; exit 1; }
for network in 2001:db8:1:1 2001:db8:1:2 2001:db8:1:3 2001:db8:2:1; do
  for host in 1 2 3 4 5; do ip addr add $network::$host/128 dev lo nodad; done
done
for host in 1 2 3 4 5 6 7 8; do ip addr add 198.51.100.$host/32 dev lo; done
{ printf 'PK\003\004'; head -c 4194300 /dev/urandom; } >/root/large.zip
printf 'PK\003\004small' >/root/small.zip

# post FROM FILE [curl options]: the status
post() {
  local at=127.0.0.1
  [[ $1 != *:* ]] || at='[::1]'
  curl -sS -o /dev/null -w '%{http_code}\n' --interface "$1" --resolve "report.example:443:$at" --data-binary "@$2" "${@:3}" $url
}
# slowly FROM: a report of 4 MiB that takes about 12 s
slowly() { post "$1" /root/large.zip --limit-rate 350k >>/root/slow & }
open_now() { ss -Hxn state connected src /run/vhrd_report/http.sock | wc -l; }
until_open() {
  for _ in $(seq 100); do
    [ "$(open_now)" != "$1" ] || return 0
    sleep 0.1
  done
  echo "open: $(open_now), not $1"
  return 1
}
all_taken() {
  wait
  [ "$(sort /root/slow | uniq -c | tr -s ' ')" = " $1 201" ] || { sort /root/slow | uniq -c; return 1; }
  : >/root/slow
}
status() { [ "$2" = "$3" ] || { echo "$1: $2, not $3"; return 1; }; }

# hosts of one IPv6 network of 64 bits are one client
: >/root/slow
for host in 1 2 3 4; do slowly 2001:db8:1:1::$host; done
until_open 4
status "one more of the /64" "$(post 2001:db8:1:1::5 /root/small.zip)" 503
status "the /64 beside it" "$(post 2001:db8:1:2::5 /root/small.zip)" 201
ok "a network of 64 bits has 4 requests open, and another gets in"
for host in 1 2 3 4; do slowly 2001:db8:1:2::$host; done
until_open 8
status "one more of the /48" "$(post 2001:db8:1:3::1 /root/small.zip)" 503
status "another /48" "$(post 2001:db8:2:1::1 /root/small.zip)" 201
status "an IPv4 address" "$(post 127.0.0.1 /root/small.zip)" 201
ok "a network of 48 bits has 8 requests open, and others get in"
all_taken 8

# the memory of the unit has room for everything at once
for host in 1 2 3 4 5 6 7 8; do
  for _ in 1 2 3 4; do slowly 198.51.100.$host; done
done
until_open 32
status "one more than all" "$(post 2001:db8:2:1::2 /root/small.zip)" 503
all_taken 32
[ "$(systemctl show -p NRestarts --value vhrd_report)" = 0 ]
peak=$(systemctl show -p MemoryPeak --value vhrd_report)
[ "$peak" -lt $((256 << 20)) ]
ok "32 reports of 4 MiB at once fit: $((peak >> 20)) MiB of 256, what the system caches of the files included"
echo "OK: the limits hold"
