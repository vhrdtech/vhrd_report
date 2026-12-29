# Working on vhrd_report

Bug reports of apps and a private inbox for them: the format with its sender, a server that encrypts what comes in, and a hand-out over ssh. This repository is public: neutral words, no names of people, computers or private repositories.

## Where things are

| Path | Holds |
|---|---|
| `crates/vhrd_report` | the report as a file: its parts, limits, writer, reader (`read.rs`), sender (`send.rs`). For apps, also in a browser |
| `crates/vhrd_report_inbox` | the logic: limits, receipts, encryption, the folder, the hand-out. No HTTP |
| `crates/vhrd_report_server` | the program: settings, HTTP with hyper, the log |
| `crates/vhrd_report_end_to_end` | tests only: the sender against the server over a real socket |
| `deploy` | `install.sh`, the systemd units, the nginx site |
| `deploy/try` | the trial of the installation in a container |
| `fuzz` | the fuzz targets `command` (the hand-out) and `report` (the reader), with seeds |
| `docs/protocol.md` | both protocols: the contract with apps and collectors |
| `docs/threats.md` | what attacks meet and what is left |

- [FEATURES.md](FEATURES.md) is the only status tracker. An id is never reused.
- [CHANGELOG.md](CHANGELOG.md) gets one line of at most 20 words per change, with the feature id, in the same commit.

## Commands

| Command | Does |
|---|---|
| `just lint` | clippy, formatting, cargo deny, shellcheck, spl where it is installed |
| `just test` | all tests and a short fuzz run |
| `just test --changed` | only what changed, where `changedtests` is installed |
| `just build` | static programs for x86_64 and aarch64, musl |
| `just try-install` | runs `deploy/install.sh` in four containers; needs podman, no root |
| `just fuzz command`, `just fuzz report` | fuzzes one target until stopped |
| `just check-wasm` | clippy of `vhrd_report` for a browser; part of `just lint` |
| `just check-reader` | `vhrd_report` without its feature `send` builds no network, TLS or C code; part of `just lint` |

`just jobs=N RECIPE` caps the parallel jobs.

## Rules of this code

- In the server and the inbox a plain report never reaches the disk, a log or an error text. Their `Report` has a `Debug` that shows its length only; `Address` has none.
- The server and the inbox do not depend on `vhrd_report`: `just check-server-deps`. What both sides must agree on is tested in `vhrd_report_end_to_end`.
- The file format is a contract too: a report that was ever saved opens. A field is added at the end with a default; anything a reader must not skip raises `FORMAT_VERSION`.
- `vhrd_report` names no app and no server. The seeds of its fuzz target come from `tests/it/seeds.rs`; `UPDATE_SEEDS=1` writes them.
- The server never looks into a report beyond its length and first four bytes.
- A receipt is given only after the file and the folder are synced. A step added to `Inbox::write` is covered by the tests that fail and crash at every step.
- A place within the limits is reserved before the body is read, and given back when `Place` is dropped.
- No lock is held while the disk works.
- A path is made from a `Receipt` only.
- `docs/protocol.md` is a contract. Version 1 may be added to, never changed. An answer an app reads differently needs a new version.
- A change to a limit, a time or a header also goes into `deploy/nginx-443.conf`, the unit and `docs/threats.md`.
- The server is all Rust, so a static program needs no C compiler. No crate it uses may bring C code. Only `vhrd_report` has one that does: ring, for the TLS of the sender.
- Time comes from `Clock`, the disk from `Files`: tests replace both. No test sleeps or needs the network. The tests of the sender use a socket of the own machine.
- `clippy::print_stdout` is allowed in `main.rs` only.

## Commits

`type(scope): change` in the imperative, at most 72 characters, a body of at most 5 lines with a `Tested:` line. Work goes to a branch from `next`; `main` moves to a commit of `next` whose CI run is green.
