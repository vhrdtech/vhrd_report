# vhrd_report

Bug reports that a person sends from an app on purpose, and the private inbox that takes them.

- `vhrd_report_server` takes a report over HTTPS, encrypts it on arrival to a public key and answers with a receipt
  number. Nothing can be read back from outside.
- The report format, with its reader and its sender, moves here from `ve_report` of
  [vhrd_egui](https://github.com/vhrdtech/vhrd_egui).

At its start: see [FEATURES.md](FEATURES.md).

## Licence

MIT or Apache-2.0, at your choice.
