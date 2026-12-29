#!/bin/bash
# Installs the inbox for bug reports on a Debian or Ubuntu server that runs nginx already. README.md, "Run an inbox".
# It says what it will change before it changes anything, can run again, and brings the old state back when a step
# fails. The last line says OK or what failed.
set -Eeuo pipefail
umask 022

usage() {
  cat <<'USAGE'
usage: install.sh --name HOST --recipient AGE_PUBLIC_KEY --hand-out-key FILE [options]
       install.sh --check [the same options]
       install.sh --remove [--delete-reports] [--yes]

  --name HOST            the host name that apps send to, such as report.example.org
  --recipient KEY        the public key (age1...) that every report is encrypted to
  --hand-out-key FILE    the public ssh key of the computer that takes the reports
  --binary FILE          the static program; vhrd_report_server beside this script by default
  --certificate FILE     a certificate that something else renews; without it certbot gets one
  --certificate-key FILE its key
  --yes                  do not ask before the changes
  --check                look only; ends with 1 when something is to be done
  --remove               take it off this server; reports that nobody took stay
  --delete-reports       with --remove: delete those too

An installed inbox needs no options again: what is left out stays as it is.
USAGE
}

SERVICE_USER=vhrd_report
HAND_OUT_USER=vhrd_report_out
BINARY=/usr/local/bin/vhrd_report_server
SETTINGS=/etc/vhrd_report/settings.toml
CERTBOT_MARK=/etc/vhrd_report/certificate-by-certbot
DATA=/var/lib/vhrd_report
REPORTS=$DATA/reports
ACME=/var/lib/vhrd_report_acme
HAND_OUT_HOME=/var/lib/vhrd_report_out
KEYS=$HAND_OUT_HOME/.ssh/authorized_keys
UNITS=/etc/systemd/system
SITE=/etc/nginx/conf.d/vhrd_report.conf
SOCKET=/run/vhrd_report/http.sock
KEPT=/var/backups/vhrd_report

here=$(cd "$(dirname "$0")" && pwd)
mode=install name='' recipient='' key_file='' binary=$here/vhrd_report_server
certificate='' certificate_key='' yes='' delete_reports=''

step='reading the options'
work=''
touched=() # files changed so far; the old ones are in $work/before
done_ok=''

say() { printf '%s\n' "$*"; }
begin() { step=$1; say "== $1"; }
fail() { step=$1; exit 1; }

finish() {
  local code=$?
  trap - ERR EXIT
  set +e
  if [ -z "$done_ok" ]; then
    [ ${#touched[@]} -eq 0 ] || restore
    say "FAILED: $step"
    [ $code -ne 0 ] || code=1
  fi
  [ -z "$work" ] || rm -rf -- "$work"
  exit $code
}
trap finish EXIT

# The workers of nginx that take connections. One that a reload replaces calls itself 'shutting down' from then on.
workers() {
  local main pid pids title
  main=$(systemctl show -p MainPID --value nginx)
  read -r -a pids <"/proc/$main/task/$main/children" || true
  for pid in "${pids[@]}"; do
    # one that ends meanwhile has no title
    title=$({ tr -d '\0' <"/proc/$pid/cmdline"; } 2>/dev/null) || continue
    [ "$title" != 'nginx: worker process' ] || printf '%s\n' "$pid"
  done
}

# Reloads nginx and waits until no old worker takes connections: the command itself returns before that.
reload_nginx() {
  local before old left
  before=$(workers)
  systemctl reload nginx
  for _ in $(seq 100); do
    left=$(workers)
    for old in $before; do
      [[ $'\n'$left$'\n' != *$'\n'$old$'\n'* ]] || { sleep 0.1; continue 2; }
    done
    return 0
  done
  say "nginx still runs its old workers after 10 s"
}

# Puts every changed file back as it was, and the services with them.
restore() {
  local file
  say "== bringing the old state back"
  for file in "${touched[@]}"; do
    if [ -e "$work/before$file" ]; then cp -p -- "$work/before$file" "$file"; else rm -f -- "$file"; fi
  done
  systemctl daemon-reload
  if [ -e "$UNITS/vhrd_report.service" ]; then
    systemctl restart vhrd_report.socket vhrd_report.service
  else
    systemctl stop vhrd_report.socket vhrd_report.service 2>/dev/null
    systemctl reset-failed vhrd_report.socket vhrd_report.service 2>/dev/null
  fi
  if nginx -t -q; then reload_nginx && say "nginx runs as it did before"; fi
}

while [ $# -gt 0 ]; do
  case $1 in
    --name | --recipient | --hand-out-key | --binary | --certificate | --certificate-key)
      [ $# -ge 2 ] || fail "$1 needs a value"
      case $1 in
        --name) name=$2 ;;
        --recipient) recipient=$2 ;;
        --hand-out-key) key_file=$2 ;;
        --binary) binary=$2 ;;
        --certificate) certificate=$2 ;;
        --certificate-key) certificate_key=$2 ;;
      esac
      shift
      ;;
    --yes) yes=1 ;;
    --check) mode=check ;;
    --remove) mode=remove ;;
    --delete-reports) delete_reports=1 ;;
    --help | -h) usage; done_ok=1; exit 0 ;;
    *) usage; fail "unknown option $1" ;;
  esac
  shift
done
[ -z "$delete_reports" ] || [ $mode = remove ] || fail "--delete-reports goes with --remove"
[ -n "$certificate" ] && [ -z "$certificate_key" ] && fail "--certificate needs --certificate-key"
[ -z "$certificate" ] && [ -n "$certificate_key" ] && fail "--certificate-key needs --certificate"
[ "$(id -u)" = 0 ] || fail "run it as root"

confirm() {
  [ -z "$yes" ] || return 0
  [ -t 0 ] || fail "nobody can be asked here: look at the list above, then run it with --yes"
  local answer
  read -r -p "Go on? [y/N] " answer
  [ "$answer" = y ] || [ "$answer" = Y ] || fail "stopped, nothing was changed"
}

for tool in nginx systemctl curl useradd ssh-keygen sshd install; do
  command -v $tool >/dev/null || fail "this server has no $tool"
done
nginx -t -q || fail "the configuration of nginx is broken already; nothing was changed"
work=$(mktemp -d /root/vhrd_report.XXXXXX)

# what an earlier run left
site_value() { [ ! -e "$SITE" ] || sed -n "s/^ *$1 \(.*\);\$/\1/p" "$SITE" | tail -n 1; }
old_name=$(site_value server_name)

if [ $mode = remove ]; then
  left=$(find "$REPORTS" -maxdepth 1 -name '*.age' 2>/dev/null | wc -l)
  say "This will be taken off this server:"
  say "  the nginx site ${old_name:-(none)} ($SITE); no other site is touched"
  say "  the units vhrd_report.socket and vhrd_report.service"
  say "  the users $SERVICE_USER and $HAND_OUT_USER, and $HAND_OUT_HOME"
  say "  $BINARY, /etc/vhrd_report, $ACME"
  [ ! -e $CERTBOT_MARK ] || say "  the certificate of ${old_name:-?}, with certbot"
  if [ -n "$delete_reports" ]; then
    say "  $left reports that nobody took, for good"
  elif [ "$left" -gt 0 ]; then
    say "$left reports that nobody took stay in $REPORTS, for root only."
  fi
  confirm

  begin "nginx without the site"
  if [ -e "$SITE" ]; then
    mkdir -p "$work/before$(dirname "$SITE")"
    cp -p "$SITE" "$work/before$SITE"
    touched+=("$SITE")
    rm "$SITE"
    nginx -t -q
    reload_nginx
    touched=()
  fi
  begin "the units"
  if [ -e $UNITS/vhrd_report.socket ] || [ -e $UNITS/vhrd_report.service ]; then
    systemctl disable -q --now vhrd_report.socket vhrd_report.service
  fi
  rm -f $UNITS/vhrd_report.socket $UNITS/vhrd_report.service
  systemctl daemon-reload
  systemctl reset-failed vhrd_report.socket vhrd_report.service 2>/dev/null || true
  begin "the certificate"
  if [ -e $CERTBOT_MARK ]; then certbot delete --non-interactive --cert-name "$(cat $CERTBOT_MARK)"; fi
  begin "the reports"
  if [ -n "$delete_reports" ] || [ "$left" = 0 ]; then
    rm -rf -- $DATA
  else
    # the users go, and a later user may get their numbers
    rm -f $REPORTS/.lock
    chown -hR root:root $DATA
    chmod 700 $REPORTS
  fi
  begin "the users and the program"
  for user in $SERVICE_USER $HAND_OUT_USER; do
    ! id "$user" >/dev/null 2>&1 || userdel "$user"
  done
  rm -rf -- $HAND_OUT_HOME $ACME /etc/vhrd_report
  rm -f $BINARY
  done_ok=1
  say "OK: the inbox is off this server"
  exit 0
fi

name=${name:-$old_name}
[[ $name =~ ^[a-z0-9]([a-z0-9-]*[a-z0-9])?(\.[a-z0-9]([a-z0-9-]*[a-z0-9])?)+$ ]] ||
  fail "--name: '$name' is no host name in lower case"
[ -z "$old_name" ] || [ "$old_name" = "$name" ] ||
  fail "the inbox is installed as $old_name: remove it first, its reports stay"

# another site's file may not have this name: nginx would take one of the two and only warn
if nginx -T 2>/dev/null | awk -v own="# configuration file $SITE:" -v name="$name" '
    /^# configuration file / { other = ($0 != own) }
    other && $1 == "server_name" { sub(/;.*/, ""); for (i = 2; i <= NF; i++) if ($i == name) found = 1 }
    END { exit !found }'; then
  fail "another site of nginx has the name $name"
fi

# who connects to the socket: the user that nginx names, and its group
web_user=$(nginx -T 2>/dev/null | awk '$1 == "user" { sub(/;.*/, ""); print $2; exit }')
web_user=${web_user:-www-data}
web_group=$(id -gn "$web_user") || fail "nginx runs as $web_user, a user this server does not have"

[ -x "$binary" ] || { [ -x $BINARY ] && binary=$BINARY; } || fail "no program at $binary: see --binary"
"$binary" --version >/dev/null || fail "$binary does not run here: is it for this processor?"

if [ -z "$certificate" ] && [ -e "$SITE" ] && [ ! -e $CERTBOT_MARK ]; then
  certificate=$(site_value ssl_certificate)
  certificate_key=$(site_value ssl_certificate_key)
fi
by_certbot=''
if [ -z "$certificate" ]; then
  by_certbot=1
  command -v certbot >/dev/null || fail "this server has no certbot: see --certificate"
  certificate=/etc/letsencrypt/live/$name/fullchain.pem
  certificate_key=/etc/letsencrypt/live/$name/privkey.pem
else
  if [ ! -r "$certificate" ] || [ ! -r "$certificate_key" ]; then fail "$certificate or its key is not there"; fi
fi

# --- the files as they will be, in $work/new ---
new=$work/new
mkdir -p "$new"
render() {
  sed -e "s|@NAME@|$name|g" -e "s|@WEB_GROUP@|$web_group|g" -e "s|@ACME@|$ACME|g" \
    -e "s|@CERTIFICATE@|$certificate|g" -e "s|@CERTIFICATE_KEY@|$certificate_key|g" "$@"
}
render "$here/vhrd_report.socket" >"$new/socket"
render "$here/vhrd_report.service" >"$new/service"
render "$here/nginx-80.conf" >"$new/site-80"
render "$here/nginx-80.conf" "$here/nginx-443.conf" >"$new/site"

if [ -e $SETTINGS ]; then
  cp $SETTINGS "$new/settings"
  if [ -n "$recipient" ]; then
    [[ $recipient =~ ^[a-z0-9]+$ ]] || fail "--recipient: not a public key of age"
    sed -i "s|^recipient *=.*|recipient = \"$recipient\"|" "$new/settings"
  fi
else
  [ -n "$recipient" ] || fail "--recipient is needed the first time"
  [[ $recipient =~ ^[a-z0-9]+$ ]] || fail "--recipient: not a public key of age"
  cat >"$new/settings" <<SETTINGS_FILE
# The inbox for bug reports. After a change: systemctl restart vhrd_report
listen = "systemd"
folder = "$REPORTS"

# Every report is encrypted to this public key. Its secret half must never be on this server.
recipient = "$recipient"

# Web pages that may send, such as "https://app.example.org"
origins = []

# [limits]
# address_hour = 5
# address_day = 20
# all_day = 200
# stored_mib = 1024
# kept_days = 180
SETTINGS_FILE
fi
"$binary" --settings "$new/settings" check >/dev/null || fail "the settings are wrong, see above; nothing was changed"

if [ -n "$key_file" ]; then
  # type and key only: a comment or an option in the file goes nowhere
  key=$(grep -vE '^[[:space:]]*(#|$)' "$key_file") || fail "$key_file holds no key"
  [[ $key =~ ^((ssh-ed25519|sk-ssh-ed25519@openssh\.com|ecdsa-sha2-nistp256|sk-ecdsa-sha2-nistp256@openssh\.com|ssh-rsa)\ [A-Za-z0-9+/]+=*)(\ [^$'\n']*)?$ ]] ||
    fail "$key_file does not hold exactly one public ssh key"
  printf 'command="%s hand-out",restrict %s\n' "$BINARY" "${BASH_REMATCH[1]}" >"$new/keys"
  ssh-keygen -l -f "$key_file" >/dev/null || fail "$key_file is no public ssh key"
elif [ -e $KEYS ]; then
  cp $KEYS "$new/keys"
else
  fail "--hand-out-key is needed the first time"
fi

# --- what differs from them ---
running() { systemctl is-active -q vhrd_report.socket && systemctl is-active -q vhrd_report.service; }
same() { [ -f "$2" ] && cmp -s -- "$1" "$2"; }
plan=()
for user in $SERVICE_USER $HAND_OUT_USER; do
  id "$user" >/dev/null 2>&1 || plan+=("make the system user $user")
done
[ -d $REPORTS ] || plan+=("make the folder $REPORTS")
differs() { same "$new/$1" "$2" || plan+=("$([ -e "$2" ] && echo replace || echo write) $2"); }
same "$binary" $BINARY || plan+=("$([ -e $BINARY ] && echo replace || echo write) $BINARY: $("$binary" --version)")
differs settings $SETTINGS
differs keys $KEYS
differs socket $UNITS/vhrd_report.socket
differs service $UNITS/vhrd_report.service
[ -z "$by_certbot" ] || [ -e "$certificate" ] || plan+=("get a certificate for $name with certbot")
differs site $SITE
for unit in vhrd_report.socket vhrd_report.service; do
  systemctl is-enabled -q $unit 2>/dev/null || plan+=("start $unit now and at every boot")
done
if [ ${#plan[@]} -eq 0 ]; then
  running || plan+=("start the inbox, which does not run")
fi

# sshd may let in only users it names
if grep -qiE '^allow(users|groups) ' < <(sshd -T -C "user=$HAND_OUT_USER,host=localhost,addr=127.0.0.1" 2>/dev/null); then
  say "Note: sshd lets in only users or groups it names (AllowUsers, AllowGroups). $HAND_OUT_USER must be one of them; this script does not change sshd."
fi

# asks for / through the socket and through nginx: both know no such page
answers() {
  local url=$1 text
  shift
  text=$(curl -sS --max-time 5 -w ' %{http_code}' "$@" "$url" 2>&1) || { say "$text"; return 1; }
  [ "${text: -4}" = " 404" ]
}
healthy() {
  running || { say "the units do not run"; journalctl -u vhrd_report -o cat -n 5 --no-pager; return 1; }
  answers http://inbox/ --unix-socket $SOCKET || { say "the inbox does not answer on its socket"; return 1; }
  # this server may not reach itself by its public address
  answers "https://$name/" || answers "https://$name/" --resolve "$name:443:127.0.0.1" ||
    { say "https://$name/ does not answer as it should"; return 1; }
}

if [ ${#plan[@]} -eq 0 ]; then
  begin "a look at the inbox"
  healthy
  done_ok=1
  say "OK: https://$name is installed as it should be, nothing to change"
  exit 0
fi
say "This will be changed on this server, and no other site of nginx:"
printf '  %s\n' "${plan[@]}"
if [ $mode = check ]; then
  done_ok=1
  say "Nothing was changed: --check only looks."
  exit 1
fi
confirm

# --- the changes ---
now=$KEPT/$(date -u +%Y-%m-%dT%H%M%SZ)
# put NEW FILE MODE: in one step where it differs; the old one is kept
put() {
  ! same "$1" "$2" || return 0
  # the state before this run, also when a file is put twice
  if [ -e "$2" ] && [[ " ${touched[*]} " != *" $2 "* ]]; then
    mkdir -p "$work/before$(dirname "$2")"
    cp -p -- "$2" "$work/before$2"
    install -d -m 700 $KEPT "$now"
    cp -p -- "$2" "$now/$(basename "$2")"
  fi
  touched+=("$2")
  install -m "$3" -o root -g root -- "$1" "$2.new"
  mv -- "$2.new" "$2"
  say "$2"
}

begin "the users and their folders"
id $SERVICE_USER >/dev/null 2>&1 ||
  useradd --system --user-group --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin $SERVICE_USER
# a shell, as sshd starts the one command with it; '*' is no password and, unlike '!', no lock
id $HAND_OUT_USER >/dev/null 2>&1 ||
  useradd --system --user-group --no-create-home --home-dir $HAND_OUT_HOME --shell /bin/sh --password '*' $HAND_OUT_USER
install -d -m 755 -o root -g root $DATA $HAND_OUT_HOME $HAND_OUT_HOME/.ssh $ACME /etc/vhrd_report
# new files get the folder's group, which reads them; deleting needs the right to write to the folder
install -d -m 2770 -o $SERVICE_USER -g $HAND_OUT_USER $REPORTS
# reports that an earlier --remove kept
find $REPORTS -maxdepth 1 -type f -name '*.age' -user root -exec chown -h $SERVICE_USER:$HAND_OUT_USER {} +

begin "the program and its settings"
put "$binary" $BINARY 755
put "$new/settings" $SETTINGS 644
# owned by root, so whoever holds the key cannot change what it may do
put "$new/keys" $KEYS 644

begin "the service"
put "$new/socket" $UNITS/vhrd_report.socket 644
put "$new/service" $UNITS/vhrd_report.service 644
systemctl daemon-reload
systemctl enable -q vhrd_report.socket vhrd_report.service
systemctl stop vhrd_report.service
systemctl restart vhrd_report.socket
systemctl start vhrd_report.service

# site FILE: nginx with this file as the inbox's site
site() {
  put "$new/$1" $SITE 644
  nginx -t -q
  grep -qxF "# configuration file $SITE:" < <(nginx -T 2>/dev/null) || fail "nginx does not read $SITE"
  reload_nginx
}
if [ -n "$by_certbot" ] && [ ! -e "$certificate" ]; then
  begin "the certificate, over port 80"
  site site-80
  # certbot's servers ask a few times only, and count failures
  mkdir -p $ACME/.well-known/acme-challenge
  printf 'inbox\n' >$ACME/.well-known/acme-challenge/probe
  probe=$(curl -sS --max-time 5 --resolve "$name:80:127.0.0.1" "http://$name/.well-known/acme-challenge/probe") || true
  [ "$probe" = inbox ] || fail "nginx does not serve http://$name/.well-known/acme-challenge/ from $ACME"
  rm -r $ACME/.well-known
  certbot certonly --non-interactive --webroot -w $ACME -d "$name" --cert-name "$name" \
    --deploy-hook 'systemctl reload nginx'
  printf '%s\n' "$name" >$CERTBOT_MARK
fi
begin "the nginx site"
site site

begin "a look at the inbox"
for try in 1 2 3 4 5; do
  ! healthy >"$work/health" || break
  [ $try -lt 5 ] || { cat "$work/health"; fail "the inbox does not answer"; }
  sleep 1
done

done_ok=1
[ ! -d "$now" ] || say "what was replaced: $now"
say "The collector connects as $HAND_OUT_USER@$name; the keys of this server for its known_hosts:"
for key in /etc/ssh/ssh_host_*_key.pub; do ssh-keygen -l -f "$key"; done
say "OK: https://$name/1/report takes reports"
