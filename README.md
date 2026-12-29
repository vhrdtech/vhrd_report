# vhrd_report

[![CI](https://github.com/vhrdtech/vhrd_report/actions/workflows/ci.yml/badge.svg)](https://github.com/vhrdtech/vhrd_report/actions/workflows/ci.yml)
[![spirit level](.github/spl-badge.svg)](https://spl.vhrd.tech/tiers/small/)

Bug reports that a person sends from an app on purpose, and the private inbox that takes them.

- `vhrd_report_server` takes a report over HTTPS and encrypts it on arrival to a public key. It answers with a receipt number, and nothing can be read back from outside.
- Its owner collects the encrypted reports over ssh. The secret key is on the owner's computer only.
- [`vhrd_report`](crates/vhrd_report) is the report itself, for apps: one zip file with limits, a reader for files from strangers, and the sender. A window for it is `ve_report_ui` of [vhrd_egui](https://github.com/vhrdtech/vhrd_egui).

An app takes the crate with `vhrd_report = { git = "https://github.com/vhrdtech/vhrd_report" }`. The server does not know the format.

What is there and what is planned: [FEATURES.md](FEATURES.md).

## What a sender can rely on

- A receipt means that the report is encrypted and safe on the disk. Without a receipt, nothing was kept, with two exceptions: the connection broke before the answer, or the answer was 503. Then the report may have arrived.
- Only the holder of the secret key can read a report. The server cannot, once it has stored it.
- The server keeps with a report its size, its receipt and its time of arrival. The file's date is the full hour, but the file system notes to the second and finer when the file was made. The sender's address stays in memory for at most 24 hours, to limit floods, and is in no log.
- A report that nobody collects is deleted after 180 days. A collected one leaves the server at once. How long its owner keeps it then is up to them.
- Whoever quotes a receipt can ask the owner to delete that report.

The requests and answers are in [docs/protocol.md](docs/protocol.md). What attacks meet, and what is left, is in [docs/threats.md](docs/threats.md).

## Run an inbox

It needs a Debian or Ubuntu server with nginx and systemd, a host name that leads to it, and certbot or a certificate from elsewhere.

1. On your own computer, make a key pair with [age](https://age-encryption.org): `age-keygen -o inbox.key` prints the public key. Newer versions make a post-quantum key with `-pq`, which is the better choice for a new inbox. Keep a copy of `inbox.key` in a safe place: without it no report can be read, and it must never be on the server.
2. Make an ssh key for collecting: `ssh-keygen -t ed25519 -f inbox-collector`.
3. Build the program: `just static x86_64-unknown-linux-musl`, or `aarch64-unknown-linux-musl` for an ARM server. It is one static file in `target/TARGET/release/`.
4. Copy the folder `deploy`, that file and `inbox-collector.pub` to the server.
5. As root on the server, look at what would change, then install:

```sh
./deploy/install.sh --check --name report.example.org --recipient age1... \
  --hand-out-key inbox-collector.pub --binary ./vhrd_report_server
```

The same line without `--check` installs. It lists the changes and asks first, checks nginx before each reload, and brings the old state back when a step fails. It also compares what the other sites answer to a request without a known name, before and after. Running it again changes only what differs, so an update is the same line with a new program.

6. Collect: `ssh -i inbox-collector vhrd_report_out@report.example.org list`, then `fetch` and `confirm` as in [docs/protocol.md](docs/protocol.md).

`install.sh --remove` takes everything away again. Reports that nobody collected stay, unless `--delete-reports` is given.

### Settings

`/etc/vhrd_report/settings.toml`; restart the service after a change. `vhrd_report_server check` checks the file.

| Key | Default | Meaning |
|---|---|---|
| `listen` | none | `systemd`, `unix:/PATH` or `127.0.0.1:PORT` |
| `folder` | none | the folder of the encrypted reports |
| `recipient` | none | the public age key, `age1...` or `age1pq1...` |
| `origins` | `[]` | web pages that may send, such as `https://app.example.org` |
| `limits.address_hour` | 5 | reports of one address in an hour |
| `limits.address_day` | 20 | reports of one address in 24 hours |
| `limits.network_day` | 40 | reports of one IPv6 network of 48 bits in 24 hours |
| `limits.all_day` | 200 | reports of all addresses in 24 hours |
| `limits.stored_mib` | 1024 | room for all stored reports, in MiB |
| `limits.free_mib` | 2048 | room that stays free on the disk for everything else, in MiB |
| `limits.kept_days` | 180 | days until a report that nobody collected is deleted |

## Work on it

[AGENTS.md](AGENTS.md) has the layout and the rules. `just lint` and `just test` are what CI runs, and `just try-install` tries the installation in a container.

## Licence

MIT or Apache-2.0, at your choice.
