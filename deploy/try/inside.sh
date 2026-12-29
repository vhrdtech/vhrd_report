#!/bin/bash
# The checks of `just try-install`, inside the container.
set -Eeuo pipefail
trap 'echo "FAILED at line $LINENO: $BASH_COMMAND" >&2' ERR

install=/root/deploy/install.sh
reports=/var/lib/vhrd_report/reports
site=/etc/nginx/conf.d/vhrd_report.conf
out=/root/out
url=https://report.example/1/report

ok() { echo "ok: $*"; }
# refuses TEXT COMMAND...: the command fails and says TEXT
refuses() {
  local text=$1
  shift
  if "$@" >$out 2>&1; then cat $out; echo "it should have failed: $*"; return 1; fi
  [ -z "$text" ] || grep -qF -- "$text" $out || { cat $out; echo "it did not say: $text"; return 1; }
}
# says TEXT COMMAND...: the command works and says TEXT
says() {
  local text=$1
  shift
  "$@" >$out 2>&1 || { cat $out; return 1; }
  grep -qF -- "$text" $out || { cat $out; echo "it did not say: $text"; return 1; }
}
# lacks TEXT COMMAND...: nothing the command prints matches TEXT
lacks() {
  local text=$1
  shift
  "$@" >$out
  if grep -E -- "$text" $out; then echo "it should not say: $text"; return 1; fi
}
# everything an installer could change
state() {
  find /etc /usr/local /var/lib -xdev -type f -not -path '/etc/ssl/*' -not -path '/var/lib/systemd/*' \
    -exec sha256sum {} + | sort -k 2
  cut -d: -f1 /etc/passwd
}
other_site() { [ "$(curl -fsS http://other.example/)" = "the other site" ]; }
send() { curl -sS -w ' %{http_code}' --data-binary "@$1" -H 'Content-Type: application/zip' "${@:2}" $url; }
collect() { ssh -q -i /root/collector -o BatchMode=yes -o StrictHostKeyChecking=accept-new vhrd_report_out@report.example "$@"; }

for _ in $(seq 100); do
  ! systemctl is-active -q nginx || ! systemctl is-active -q ssh || break
  sleep 0.1
done
systemctl is-active -q nginx
systemctl is-active -q ssh
other_site
age-keygen -o /root/owner.key 2>/dev/null
recipient=$(age-keygen -y /root/owner.key)
ssh-keygen -q -t ed25519 -N '' -C 'a comment' -f /root/collector
options=(--name report.example --recipient "$recipient" --hand-out-key /root/collector.pub)

state >/root/before
refuses 'Nothing was changed' $install --check "${options[@]}"
refuses 'run it with --yes' $install "${options[@]}" </dev/null
refuses 'another site of nginx' $install --yes --name other.example "${options[@]:2}"
refuses 'is no host name' $install --yes --name 'a;b' "${options[@]:2}"
refuses 'not a public key' $install --yes --name report.example --recipient age1nonsense "${options[@]:4}"
printf 'ssh-ed25519 AAAA\nssh-ed25519 BBBB\n' >/root/two.pub
refuses 'exactly one public ssh key' $install --yes "${options[@]:0:4}" --hand-out-key /root/two.pub
state | diff /root/before -
ok "a look and wrong options change nothing"

# a site that nginx refuses: the first installation is undone
sed -i 's/client_max_body_size 4m;/client_max_body_size nonsense;/' /root/deploy/nginx-443.conf
refuses 'nginx runs as it did before' $install --yes "${options[@]}"
[ ! -e $site ]
[ ! -e /etc/systemd/system/vhrd_report.service ]
other_site
sed -i 's/client_max_body_size nonsense;/client_max_body_size 4m;/' /root/deploy/nginx-443.conf
ok "a failed installation brings the old state back"

$install --yes "${options[@]}" | tee $out
[ "$(tail -n 1 $out)" = 'OK: https://report.example/1/report takes reports' ]
other_site
says 'nothing to change' $install --yes "${options[@]}"
says 'nothing to change' $install --check
ok "it installs, and again changes nothing"

# nginx could not write a body to a file: a large report gets through only when it never tries
chmod 000 /var/lib/nginx/body
chown root /var/lib/nginx/body
{ printf 'PK\003\004'; head -c 4000000 /dev/urandom; } >/root/report.zip
answer=$(send /root/report.zip -H 'X-Report-Address: 192.0.2.1')
[[ $answer =~ ^([34679ACDEFGHJKMNPQRTVWXY]{10})$'\n'\ 201$ ]] || { echo "$answer"; exit 1; }
receipt=${BASH_REMATCH[1]}
ok "a report gets a receipt, and nginx writes it nowhere"

[ "$(stat -c '%U %G %a' $reports)" = 'vhrd_report vhrd_report_out 2770' ]
[ "$(stat -c '%U %G %a' "$reports/$receipt.age")" = 'vhrd_report vhrd_report_out 640' ]
[ "$(stat -c '%U %G %a' /run/vhrd_report/http.sock)" = 'root www-data 660' ]

collect list >/root/list
read -r _ size hour hash < <(tail -n 1 /root/list)
[ "$(head -n 1 /root/list)" = 'vhrd_report 1 list 1 1' ]
collect fetch "$receipt" >/root/fetched
[ "$(head -n 1 /root/fetched)" = "vhrd_report 1 report $receipt $size $hour $hash" ]
tail -n +2 /root/fetched >/root/fetched.age
[ "$(sha256sum </root/fetched.age)" = "$hash  -" ]
age -d -i /root/owner.key /root/fetched.age | cmp - /root/report.zip
refuses 'refused hash' collect confirm "$receipt" "$(printf '0%.0s' {1..64})"
[ "$(collect confirm "$receipt" "$hash")" = "vhrd_report 1 deleted $receipt" ]
[ -z "$(ls $reports)" ]
ok "the collector fetches it, the age program of others decrypts it, and it is gone"

refuses 'refused command' collect
refuses 'refused command' collect 'cat /etc/passwd'
refuses 'refused command' collect 'fetch ../../../etc/passwd'
refuses 'refused command' collect 'list; touch /tmp/planted'
[ ! -e /tmp/planted ]
refuses 'remote port forwarding failed' timeout 5 ssh -N -o BatchMode=yes -o ExitOnForwardFailure=yes -i /root/collector \
  -R 2222:127.0.0.1:22 vhrd_report_out@report.example
refuses '' sftp -q -b /dev/null -o BatchMode=yes -i /root/collector vhrd_report_out@report.example
ok "the key opens nothing else"

# one of five an hour is used; the address in the client's own header does not help
printf 'PK\003\004small' >/root/small.zip
systemctl reload nginx
for number in 2 3 4 5; do
  answer=$(send /root/small.zip -H "X-Report-Address: 192.0.2.$number")
  [ "${answer: -3}" = 201 ] || { echo "$number: $answer"; exit 1; }
done
answer=$(send /root/small.zip -H 'X-Report-Address: 192.0.2.6')
grep -q 'too many reports from this address in an hour.*' <<<"$answer"
[ "${answer: -3}" = 429 ]
ok "nginx names the client's address, whatever the client says"

{ printf 'PK\003\004'; head -c 4194301 /dev/zero; } >/root/large.zip
answer=$(send /root/large.zip)
[ "${answer: -3}" = 413 ]
refuses '' curl -fsS --tls-max 1.1 https://report.example/
[ "$(curl -sS -o /dev/null -w '%{http_code}' http://report.example/)" = 404 ]
# the rate limit of nginx has room for one more every 6 s
sleep 7
[ "$(curl -sS -o /dev/null -w '%{http_code}' $url)" = 404 ]
systemctl stop vhrd_report.socket vhrd_report.service
sleep 7
answer=$(send /root/small.zip)
[ "${answer: -3}" = 503 ]
refuses 'start the inbox, which does not run' $install --check
says 'OK: ' $install --yes
ok "too large is 413, an inbox that does not run is 503, and the installer starts it again"

journalctl -u vhrd_report -o cat >/root/log
cat /root/log
lacks '127\.0\.0\.1|192\.0\.2|::1|PK' cat /root/log
lacks 'report\.example|1/report' cat /var/log/nginx/access.log /var/log/nginx/error.log
ok "no log has an address"
systemd-analyze security --no-pager vhrd_report.service | tail -n 1

# a new program that does not start: the old one comes back
cat >/root/broken <<'PROGRAM'
#!/bin/sh
[ "$1" != serve ] || exit 1
PROGRAM
chmod +x /root/broken
refuses 'FAILED' $install --yes --binary /root/broken
says 'nothing to change' $install --check
[ "$(find $reports -name '*.age' | wc -l)" = 4 ]
ok "an update that fails brings the old program back"

$install --remove --yes | tail -n 1
[ "$(find $reports -name '*.age' -user root | wc -l)" = 4 ]
[ ! -e $site ]
refuses 'no such user' id vhrd_report
other_site
says 'OK: ' $install --yes "${options[@]}"
[ "$(collect list | head -n 1)" = 'vhrd_report 1 list 4 4' ]
ok "a removal keeps the reports, and a new installation finds them"
$install --remove --delete-reports --yes >/dev/null
other_site
# the trial's own authority, the backups that useradd makes, and the lists of ids it extends
lacks '^[<>] .*/' eval "state | diff /root/before - | grep -vE '/(ca-certificates|etc/(passwd|group|shadow|gshadow|subuid|subgid)-?$)' || true"
ok "nothing is left"
echo "OK: the installation works"
