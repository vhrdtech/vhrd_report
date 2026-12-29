# A trial of the installation

`just try-install` runs [install.sh](../install.sh) in a container with podman, without root. Each of the four scripts has a container of its own with systemd, nginx with another site, sshd and no network.

- [inside.sh](inside.sh) sends a report through nginx, collects it over ssh, decrypts it with the `age` program of Debian, and tries what must not work.
- [hard-cases.sh](hard-cases.sh) lets installations, updates and removals fail or meet other work, and looks at the site beside the inbox.
- [neighbours.sh](neighbours.sh) looks at what else runs on the server: programs of containers, and a site on one address only.
- [limits.sh](limits.sh) goes to the edge of each limit on open requests, and sends 32 reports of 4 MiB at once.

Not real in it: `certbot` is a [stand-in](certbot) that checks the challenge over port 80 and signs with an authority of its own.
