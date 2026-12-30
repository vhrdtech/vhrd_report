# Changelog

## [Unreleased]

- Add the server: takes a report, encrypts it to an age key and answers with a receipt (SRV-1).
- Add limits per address and in bytes for all stored reports, and the deletion of uncollected reports after 180 days (SRV-1).
- Add a limit per IPv6 network of 48 bits and for requests open at once (SRV-1).
- Keep 2 GiB of the disk free for everything else, `free_mib` in the settings (SRV-1).
- Keep reports for one more day when the clock of the server may be wrong (SRV-1).
- Note the arrival of a report in the log's hourly sums only (SRV-1).
- Add the hand-out over ssh: list, fetch and confirm (SRV-2).
- Leave an empty file out of the hand-out's list and note it for the server's owner (SRV-2).
- Add the installation for Debian and Ubuntu with a check, a removal and a trial in a container (SRV-3).
- Say at the end of the installation when the disk has too little room for any report (SRV-3).
- Undo an installation that would change what other nginx sites answer (SRV-3).
- Add `vhrd_report`, the report format with reader and sender, from `ve_report` of vhrd_egui; its files open unchanged (FMT-1).
- `vhrd_report`: the sender is the feature `send`, on by default; without it no network, TLS or C code (FMT-1).
