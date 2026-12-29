#!/bin/bash
# Hard cases of the installation, inside the trial's container. Each says "ok" or "WRONG"; one wrong case ends it with 1.
set -uo pipefail

install=/root/deploy/install.sh
reports=/var/lib/vhrd_report/reports
program=/usr/local/bin/vhrd_report_server
url=https://report.example/1/report
wrong=0

# verdict TEXT COMMAND...: the command has to work
verdict() {
  local text=$1
  shift
  if "$@"; then echo "ok: $text"; else echo "WRONG: $text"; wrong=1; fi
}
# shellcheck disable=SC2329 # verdict calls it
not() { ! "$@"; }
put_in() { $install --yes "${options[@]}" "$@" >/root/log 2>&1; }
take_out() { $install --remove --delete-reports --yes >/root/log 2>&1; }

# shellcheck source=deploy/try/ready.sh
. "$(dirname "$0")/ready.sh"
printf 'PK\003\004small' >/root/small.zip

# a first installation that fails at nginx
sed -i.good 's/client_max_body_size 4m;/client_max_body_size nonsense;/' /root/deploy/nginx-443.conf
put_in
verdict "a failed first installation leaves no unit enabled" \
  not test -L /etc/systemd/system/multi-user.target.wants/vhrd_report.service
cp /root/deploy/nginx-443.conf.good /root/deploy/nginx-443.conf
take_out

# an update that fails at nginx while the new program runs already
put_in || { cat /root/log; exit 1; }
old=$(sha256sum <$program)
cp $program /root/new_program
printf 'new' >>/root/new_program
sed -i 's/client_max_body_size 4m;/client_max_body_size nonsense;/' /root/deploy/nginx-443.conf
put_in --binary /root/new_program
verdict "a failed update brings the old program back" test "$(sha256sum <$program)" = "$old"
cp /root/deploy/nginx-443.conf.good /root/deploy/nginx-443.conf
take_out

# a report that gets a receipt while --remove waits for its answer
put_in || { cat /root/log; exit 1; }
mkfifo /root/answer
exec 7<>/root/answer
script -qefc "$install --remove" /dev/null <&7 >/root/asked 2>&1 &
for _ in $(seq 100); do ! grep -q 'Go on' /root/asked || break; sleep 0.1; done
receipt=$(curl -sS --data-binary @/root/small.zip $url)
echo y >&7
wait $!
verdict "a removal keeps a report that came during the question" test -e "$reports/$receipt.age"
take_out

# a removal while the collector is connected, and once more after it
put_in || { cat /root/log; exit 1; }
{ printf 'PK\003\004'; head -c 4000000 /dev/urandom; } >/root/large.zip
receipt=$(curl -sS --data-binary @/root/large.zip $url)
mkfifo /root/unread
exec 8<>/root/unread
ssh -q -i /root/collector -o BatchMode=yes -o StrictHostKeyChecking=accept-new vhrd_report_out@report.example \
  "fetch $receipt" >&8 &
for _ in $(seq 100); do ! pgrep -u vhrd_report_out >/dev/null || break; sleep 0.1; done
take_out
verdict "a removal works while the collector is connected" not getent passwd vhrd_report_out
kill %% 2>/dev/null
for _ in $(seq 100); do pgrep -u vhrd_report_out >/dev/null || break; sleep 0.1; done
take_out
verdict "a removal that stopped halfway can be finished" not test -e /var/lib/vhrd_report_out/.ssh/authorized_keys
! id vhrd_report_out >/dev/null 2>&1 || userdel vhrd_report_out
rm -rf /var/lib/vhrd_report_out /etc/vhrd_report $program

# a site beside it that answers for every name, as the only one
rm -f /etc/nginx/sites-enabled/default /etc/nginx/conf.d/other.example.conf
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -keyout /root/neighbour.key \
  -out /root/neighbour.crt -subj /CN=first.example -days 2 2>/dev/null
cat >/etc/nginx/sites-enabled/neighbour <<'SITE'
server {
    listen 80;
    listen 443 ssl;
    ssl_certificate /root/neighbour.crt;
    ssl_certificate_key /root/neighbour.key;
    server_name first.example
                second.example;
    location / { return 200 "the neighbour\n"; }
}
SITE
systemctl reload nginx
sleep 0.5
stranger() { curl -sS http://127.0.0.1/; curl -skv https://127.0.0.1/ 2>&1 | grep -E 'subject:|the neighbour'; }
before=$(stranger)
verdict "a name on the second line of server_name is found" \
  not grep -q 'This will be changed' <($install --check --name second.example "${options[@]:2}" 2>&1)
put_in || { cat /root/log; exit 1; }
verdict "requests without a known name still reach the site they reached before" \
  test "$(stranger)" = "$before"

take_out

# the same site, read after the inbox whatever its name is
mv /etc/nginx/sites-enabled/neighbour /etc/nginx/sites-enabled/zzz-neighbour
systemctl reload nginx
sleep 0.5
put_in
verdict "an inbox that would get requests of another site is not installed" \
  grep -q 'FAILED: the inbox would get requests that another site got before' /root/log
verdict "and that site has them again" test "$(stranger)" = "$before"
sed -i 's/listen 80;/listen 80 default_server;/; s/listen 443 ssl;/listen 443 ssl default_server;/' \
  /etc/nginx/sites-enabled/zzz-neighbour
systemctl reload nginx
sleep 0.5
verdict "with default_server there it is" put_in
verdict "and the site keeps its requests" test "$(stranger)" = "$before"

# too little room on the disk
printf '[limits]\nstored_mib = 4000000000\n' >>/etc/vhrd_report/settings.toml
verdict "too little room on the disk is said" grep -q 'Note: the disk has' <($install --check 2>&1)
sed -i '/^\[limits\]$/,$d' /etc/vhrd_report/settings.toml

printf '[limits]\nfree_mib = 4000000000\n' >>/etc/vhrd_report/settings.toml
systemctl restart vhrd_report
verdict "an inbox without room for any report refuses it" \
  test "$(curl -sS -o /dev/null -w '%{http_code}' --data-binary @/root/small.zip $url)" = 507
$install --check >/root/log 2>&1
verdict "and the last line says that it takes none" grep -q '^BUT IT TAKES NO REPORT NOW' <(tail -n 1 /root/log)
sed -i '/^\[limits\]$/,$d' /etc/vhrd_report/settings.toml
systemctl restart vhrd_report

# the old program cannot be put back: the second move of the program fails
cat >/usr/local/sbin/mv <<'MOVE'
#!/bin/sh
case "$*" in *.vhrd_report_server.new*)
  [ ! -e /root/moved ] || exit 1
  touch /root/moved ;;
esac
exec /usr/bin/mv "$@"
MOVE
chmod +x /usr/local/sbin/mv
sed -i 's/client_max_body_size 4m;/client_max_body_size nonsense;/' /root/deploy/nginx-443.conf
verdict "an update that cannot be undone fails" not put_in --binary /root/new_program
verdict "and says which file is not the old one" \
  grep -q "NOT BROUGHT BACK: $program is not the old one, which is in /var/backups/vhrd_report/" /root/log
rm /usr/local/sbin/mv
cp /root/deploy/nginx-443.conf.good /root/deploy/nginx-443.conf

# the inbox counts an IPv6 network of 64 bits as one client
# shellcheck disable=SC2016 # the variable is one of nginx
verdict "nginx counts IPv6 clients by network" \
  not grep -qE '^limit_(req|conn)_zone \$binary_remote_addr ' /root/deploy/nginx-443.conf
exit $wrong
