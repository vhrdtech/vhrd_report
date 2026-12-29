#!/bin/bash
# Installs the inbox for bug reports on a Debian or Ubuntu server that runs nginx already. README.md, "Run an inbox".
# It says what it will change before it changes anything, can run again, and brings the old state back when a step
# fails. The end says OK or what failed, and whether the disk has too little room for any report.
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
SITE='' # found below
# a name that sorts after the other sites: the first site of a port gets the requests without a known name
SITE_NAME=zz-vhrd_report.conf
SOCKET=/run/vhrd_report/http.sock
KEPT=/var/backups/vhrd_report
now=$KEPT/$(date -u +%Y-%m-%dT%H%M%SZ)

here=$(cd "$(dirname "$0")" && pwd)
mode=install name='' recipient='' key_file='' binary=$here/vhrd_report_server
certificate='' certificate_key='' yes='' delete_reports=''

step='reading the options'
work=''
touched=() # files changed so far; the old ones are in $work/before
done_ok=''
first_time='' # nothing was installed before this run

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

# Puts every changed file back as it was, and the services with them. What could not be put back is said.
restore() {
  local file unit lost=()
  say "== bringing the old state back"
  # while the unit's file is there, or its links stay
  for unit in vhrd_report.socket vhrd_report.service; do
    if [ -e "$UNITS/$unit" ] && [ ! -e "$work/before$UNITS/$unit" ] && was_touched "$UNITS/$unit"; then
      systemctl disable -q --now $unit || lost+=("$unit is still enabled")
      systemctl reset-failed $unit 2>/dev/null
    fi
  done
  for file in "${touched[@]}"; do
    if [ -e "$work/before$file" ]; then
      # in one step: a program that runs cannot be written to
      cp -p -- "$work/before$file" "$(beside "$file")" && mv -f -- "$(beside "$file")" "$file"
      cmp -s -- "$work/before$file" "$file" || lost+=("$file is not the old one, which is in $now")
    else
      rm -f -- "$file"
      [ ! -e "$file" ] || lost+=("$file is still there")
    fi
  done
  systemctl daemon-reload
  if [ -e "$UNITS/vhrd_report.service" ]; then
    systemctl restart vhrd_report.socket vhrd_report.service || lost+=("the inbox does not run")
  fi
  if nginx -t -q && reload_nginx; then
    say "nginx runs as it did before"
  else
    lost+=("nginx did not take its old configuration")
  fi
  if [ -n "$first_time" ]; then
    say "These stay, and --remove takes them away: the users, $DATA, $HAND_OUT_HOME, $ACME, /etc/vhrd_report"
    [ ! -e $CERTBOT_MARK ] || say "and the certificate of $(cat $CERTBOT_MARK)."
  fi
  [ ${#lost[@]} -eq 0 ] || printf 'NOT BROUGHT BACK: %s\n' "${lost[@]}"
}
was_touched() { [[ " ${touched[*]} " == *" $1 "* ]]; }
# A name in the same folder that nginx and systemd do not read.
beside() { printf '%s/.%s.new' "$(dirname "$1")" "$(basename "$1")"; }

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

for tool in nginx systemctl curl useradd ssh-keygen sshd install pkill; do
  command -v $tool >/dev/null || fail "this server has no $tool"
done
nginx -t -q || fail "the configuration of nginx is broken already; nothing was changed"
work=$(mktemp -d /root/vhrd_report.XXXXXX)

# Every statement of nginx's configuration on a line of its own: the file, a tab, its words.
statements() {
  nginx -T 2>/dev/null | awk '
    /^# configuration file / { file = substr($0, 22); sub(/:$/, "", file); text = ""; next }
    {
      sub(/(^|[ \t])#.*/, "")
      text = text " " $0
      while (match(text, /[;{}]/)) {
        words = substr(text, 1, RSTART - 1)
        text = substr(text, RSTART + 1)
        gsub(/["\047]/, "", words)
        gsub(/[ \t]+/, " ", words)
        sub(/^ /, "", words)
        if (words != "") print file "\t" words
      }
    }'
}
statements >"$work/statements"

# The site's file: where it is, else in the folder that nginx reads last.
for folder in /etc/nginx/sites-enabled /etc/nginx/conf.d; do
  [ ! -e $folder/$SITE_NAME ] || SITE=$folder/$SITE_NAME
done
if [ -z "$SITE" ]; then
  folder=$(sed -nE 's|^[^\t]*\tinclude (/etc/nginx/)?(sites-enabled/\*(\.conf)?\|conf\.d/\*\.conf) *$|\2|p' "$work/statements" | tail -n 1)
  [ -n "$folder" ] || fail "nginx reads neither /etc/nginx/sites-enabled nor /etc/nginx/conf.d"
  SITE=/etc/nginx/$(dirname "$folder")/$SITE_NAME
fi

# what an earlier run left
site_value() { [ ! -e "$SITE" ] || sed -n "s/^ *$1 \(.*\);\$/\1/p" "$SITE" | tail -n 1; }
old_name=$(site_value server_name)

if [ $mode = remove ]; then
  count_reports() { if [ -d $REPORTS ]; then find $REPORTS -maxdepth 1 -name '*.age' | wc -l; else echo 0; fi; }
  # ends what a user still runs, as a collector that is connected, and then the user
  remove_user() {
    id "$1" >/dev/null 2>&1 || return 0
    for _ in $(seq 100); do
      # of this system only: a program in a container can have a user with the same number
      pkill -KILL --ns $$ --nslist pid -u "$1" || true
      ! userdel "$1" 2>"$work/userdel" || return 0
      sleep 0.1
    done
    cat "$work/userdel"
    return 1
  }
  left=$(count_reports)
  say "This will be taken off this server:"
  say "  the nginx site ${old_name:-(none)} ($SITE); no other site is touched"
  say "  the units vhrd_report.socket and vhrd_report.service"
  say "  the users $SERVICE_USER and $HAND_OUT_USER, and $HAND_OUT_HOME"
  say "  $BINARY, /etc/vhrd_report, $ACME, and what updates replaced: $KEPT"
  [ ! -e $CERTBOT_MARK ] || say "  the certificate of ${old_name:-?}, with certbot"
  if [ -n "$delete_reports" ]; then
    say "  $left reports that nobody took, for good"
  else
    say "Reports that nobody took stay in $REPORTS, for root only: $left now."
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
  begin "the collector's key"
  rm -f $KEYS
  begin "the units"
  if [ -e $UNITS/vhrd_report.socket ] || [ -e $UNITS/vhrd_report.service ]; then
    systemctl disable -q --now vhrd_report.socket vhrd_report.service
  fi
  rm -f $UNITS/vhrd_report.socket $UNITS/vhrd_report.service
  systemctl daemon-reload
  systemctl reset-failed vhrd_report.socket vhrd_report.service 2>/dev/null || true
  begin "the certificate"
  if [ -e $CERTBOT_MARK ]; then certbot delete --non-interactive --cert-name "$(cat $CERTBOT_MARK)"; fi
  rm -f $CERTBOT_MARK
  begin "the reports"
  # some may have come since the first count; now none can
  left=$(count_reports)
  if [ -n "$delete_reports" ] || [ "$left" = 0 ]; then
    rm -rf -- $DATA
  else
    say "$left reports stay in $REPORTS"
    # the users go, and a later user may get their numbers
    rm -f $REPORTS/.lock
    chown -hR root:root $DATA
    chmod 700 $REPORTS
  fi
  begin "the users and the program"
  for user in $SERVICE_USER $HAND_OUT_USER; do
    remove_user "$user"
  done
  rm -rf -- $HAND_OUT_HOME $ACME /etc/vhrd_report $KEPT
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
if awk -F '\t' -v own="$SITE" -v name="$name" '
    $1 != own { n = split(tolower($2), word, " "); if (word[1] == "server_name") for (i = 2; i <= n; i++) if (word[i] == name) found = 1 }
    END { exit !found }' "$work/statements"; then
  fail "another site of nginx has the name $name"
fi

# who connects to the socket: the user that nginx names, and its group
web_user=$(awk -F '\t' '{ split($2, word, " ") } word[1] == "user" { print word[2]; exit }' "$work/statements")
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
# network_day = 40
# all_day = 200
# stored_mib = 1024
# free_mib = 2048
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
differs site "$SITE"
for unit in vhrd_report.socket vhrd_report.service; do
  systemctl is-enabled -q $unit 2>/dev/null || plan+=("start $unit now and at every boot")
done
if [ ${#plan[@]} -eq 0 ]; then
  running || plan+=("start the inbox, which does not run")
fi

# Says so when the inbox runs and still refuses every report. It ends each run, as nothing else shows it.
say_when_no_room() {
  [ "$(room)" -le "${free_mib:-2048}" ] || return 0
  say "BUT IT TAKES NO REPORT NOW: the disk has $(room) MiB left, and ${free_mib:-2048} MiB have to stay free (free_mib in $SETTINGS). Make room or lower free_mib."
}
room() { echo $(($(stat -f -c '%a * %S / 1048576' /var/lib))); }

# the room on the disk, against what the settings let the inbox take and leave free
setting() { sed -nE "s/^ *$1 *= *([0-9]+).*/\1/p" "$new/settings" | tail -n 1; }
stored_mib=$(setting stored_mib)
free_mib=$(setting free_mib)
room_mib=$(room)
if [ "$room_mib" -lt $((${stored_mib:-1024} + ${free_mib:-2048})) ]; then
  say "Note: the disk has $room_mib MiB left. The inbox takes up to ${stored_mib:-1024} MiB, and nothing while less than ${free_mib:-2048} MiB would stay free (stored_mib and free_mib in $SETTINGS)."
fi

# sshd may let in only users it names
if grep -qiE '^allow(users|groups) ' < <(sshd -T -C "user=$HAND_OUT_USER,host=localhost,addr=127.0.0.1" 2>/dev/null); then
  say "Note: sshd lets in only users or groups it names (AllowUsers, AllowGroups). $HAND_OUT_USER must be one of them; this script does not change sshd."
fi

# What a request without a known name gets, on both ports and both kinds of address: strangers FILES NAME
strangers() {
  local port scheme at code
  for port in 80 443; do
    scheme=http
    [ $port = 80 ] || scheme=https
    for at in 127.0.0.1 '[::1]'; do
      code=0
      curl -skv --max-time 5 --resolve "$2:$port:$at" -o "$1.$port.$at.body" -w '%{http_code} %{redirect_url}\n' \
        "$scheme://$2/" >"$1.$port.$at.head" 2>"$work/verbose" || code=$?
      [ -e "$1.$port.$at.body" ] || : >"$1.$port.$at.body"
      # the certificate too
      { echo "curl $code"; grep -E '^\*  (subject|start date|expire date|issuer):' "$work/verbose" || true; } >>"$1.$port.$at.head"
    done
  done
}
STRANGER=unknown.invalid
# Whether such requests still reach the site they reached before the changes.
strangers_unchanged() {
  local port at which
  strangers "$work/now" $STRANGER
  strangers "$work/own-now" "$name"
  for which in 80.127.0.0.1 '80.[::1]' 443.127.0.0.1 '443.[::1]'; do
    # nothing listened there: no site loses a request
    ! grep -qx 'curl 7' "$work/before-1.$which.head" || continue
    if cmp -s "$work/now.$which.head" "$work/before-1.$which.head" || cmp -s "$work/now.$which.head" "$work/before-2.$which.head"; then
      # a page that differs each time says nothing
      cmp -s "$work/before-1.$which.body" "$work/before-2.$which.body" || continue
      ! cmp -s "$work/now.$which.body" "$work/before-1.$which.body" || continue
    fi
    # an inbox that was installed before this run got them, as the only site there
    if [ -n "$old_name" ] && cmp -s "$work/before-1.$which.head" "$work/own-before.$which.head" && cmp -s "$work/now.$which.head" "$work/own-now.$which.head"; then continue; fi
    port=${which%%.*}
    at=${which#*.}
    say "A request to $at, port $port, without a known name got this before:"
    sed 's/^/  /' "$work/before-1.$which.head"
    say "and gets this now:"
    sed 's/^/  /' "$work/now.$which.head"
    say "Mark the site that answered before with default_server, then run this again."
    return 1
  done
}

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
  say_when_no_room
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
# put NEW FILE MODE: in one step where it differs; the old one is kept
put() {
  ! same "$1" "$2" || return 0
  # the state before this run, also when a file is put twice
  if [ -e "$2" ] && ! was_touched "$2"; then
    mkdir -p "$work/before$(dirname "$2")"
    cp -p -- "$2" "$work/before$2"
    install -d -m 700 $KEPT "$now"
    cp -p -- "$2" "$now/$(basename "$2")"
  fi
  touched+=("$2")
  install -m "$3" -o root -g root -- "$1" "$(beside "$2")"
  mv -f -- "$(beside "$2")" "$2"
  say "$2"
}

[ -e $UNITS/vhrd_report.service ] || first_time=1
begin "what the other sites answer"
strangers "$work/before-1" $STRANGER
strangers "$work/own-before" "$name"
# a page with the time in it differs a second later
sleep 1
strangers "$work/before-2" $STRANGER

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
  put "$new/$1" "$SITE" 644
  nginx -t 2>"$work/nginx" || { cat "$work/nginx"; fail "nginx does not take $SITE"; }
  ! grep -F "conflicting server name \"$name\"" "$work/nginx" || fail "another site of nginx has the name $name"
  grep -qxF "# configuration file $SITE:" < <(nginx -T 2>/dev/null) || fail "nginx does not read $SITE"
  reload_nginx
  strangers_unchanged || fail "the inbox would get requests that another site got before"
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
say "OK: https://$name/1/report is installed"
say_when_no_room
