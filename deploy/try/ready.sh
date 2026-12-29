# shellcheck shell=bash
# Read by the scripts of the trial: waits for the server to be up and makes keys and the options of install.sh.
for _ in $(seq 100); do
  ! systemctl is-active -q nginx || ! systemctl is-active -q ssh || break
  sleep 0.1
done
systemctl is-active -q nginx
systemctl is-active -q ssh
age-keygen -o /root/owner.key 2>/dev/null
recipient=$(age-keygen -y /root/owner.key)
ssh-keygen -q -t ed25519 -N '' -C 'a comment' -f /root/collector
# shellcheck disable=SC2034 # the scripts use it
options=(--name report.example --recipient "$recipient" --hand-out-key /root/collector.pub)
