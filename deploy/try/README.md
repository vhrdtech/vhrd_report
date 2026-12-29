# A trial of the installation

`just try-install` runs [install.sh](../install.sh) in a container with podman, without root. The container has systemd, nginx with another site, sshd and no network. [inside.sh](inside.sh) sends a report through nginx, collects it over ssh, decrypts it with the `age` program of Debian, and tries what must not work.

Not real in it: `certbot` is a [stand-in](certbot) that checks the challenge over port 80 and signs with an authority of its own.
