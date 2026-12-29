#!/bin/bash
# Runs deploy/install.sh in a container without root and checks what it did: `just try-install`. Needs podman.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
program=${1:-$here/../../target/x86_64-unknown-linux-musl/release/vhrd_report_server}
[ -x "$program" ] || { echo "no program at $program: just static x86_64-unknown-linux-musl" >&2; exit 1; }
name=vhrd-report-try-$$

podman build -q -t localhost/vhrd-report-try "$here" >/dev/null
trap 'podman rm -f -t 0 "$name" >/dev/null' EXIT
# privileged inside the user's own namespace: systemd needs it to lock the unit down
podman run -d --name "$name" --privileged --systemd=always --network none \
  --add-host report.example:127.0.0.1 --add-host other.example:127.0.0.1 localhost/vhrd-report-try >/dev/null
podman exec "$name" mkdir -p /root/deploy
podman cp "$(dirname "$here")/." "$name":/root/deploy/
podman cp "$program" "$name":/root/deploy/vhrd_report_server
podman exec "$name" bash /root/deploy/try/inside.sh
