# vhrd_report_server

The program of a private inbox for bug reports.

| Command | Does |
|---|---|
| `vhrd_report_server serve` | takes reports over HTTP on a local socket, behind a web server |
| `vhrd_report_server check` | checks the settings and says what they mean |
| `vhrd_report_server hand-out` | answers one request of the owner's collector, named by `SSH_ORIGINAL_COMMAND` |

`--settings FILE` names another file than `/etc/vhrd_report/settings.toml`. Exit code 78 means that the settings are wrong.

Requests and answers: [docs/protocol.md](../../docs/protocol.md). Installation and settings: the [README](../../README.md) of the repository. The logic is in [vhrd_report_inbox](../vhrd_report_inbox).
