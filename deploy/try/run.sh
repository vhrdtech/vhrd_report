#!/bin/bash
# Runs deploy/install.sh in containers without root and checks what it did: `just try-install`. Needs podman.
# Each script has a container of its own, all at the same time: run.sh PROGRAM [SCRIPT...]
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
program=${1:-$here/../../target/x86_64-unknown-linux-musl/release/vhrd_report_server}
[ -x "$program" ] || { echo "no program at $program: just static x86_64-unknown-linux-musl" >&2; exit 1; }
scripts=("${@:2}")
[ ${#scripts[@]} -gt 0 ] || scripts=(inside.sh hard-cases.sh limits.sh neighbours.sh)

logs=$(mktemp -d)
names=()
# shellcheck disable=SC2329 # the trap calls it
finish() {
  [ ${#names[@]} -eq 0 ] || podman rm -f -t 0 "${names[@]}" >/dev/null
  rm -rf -- "$logs"
}
trap finish EXIT
podman build -q -t localhost/vhrd-report-try "$here" >/dev/null

try() {
  local name=$1 script=$2
  # privileged inside the user's own namespace: systemd needs it to lock the unit down
  podman run -d --name "$name" --privileged --systemd=always --network none \
    --add-host report.example:127.0.0.1 --add-host other.example:127.0.0.1 localhost/vhrd-report-try >/dev/null
  podman exec "$name" mkdir -p /root/deploy
  podman cp "$(dirname "$here")/." "$name":/root/deploy/
  podman cp "$program" "$name":/root/deploy/vhrd_report_server
  podman exec "$name" bash "/root/deploy/try/$script"
}
running=()
for script in "${scripts[@]}"; do
  name=vhrd-report-try-$$-${script%.sh}
  names+=("$name")
  try "$name" "$script" >"$logs/$script" 2>&1 &
  running+=($!)
done
failed=0
for number in "${!scripts[@]}"; do
  wait "${running[$number]}" || failed=1
  echo "== ${scripts[$number]}"
  cat "$logs/${scripts[$number]}"
done
exit $failed
