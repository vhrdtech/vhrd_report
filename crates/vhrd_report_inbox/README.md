# vhrd_report_inbox

A folder of encrypted bug reports, without any HTTP.

- `Inbox::admit` gives a `Place` within the `Limits`: per address, per day and in bytes. A place is reserved before a body is read, so two reports never share the last one.
- `Place::keep` encrypts the report to the `Recipient` (an [age](https://age-encryption.org) public key), writes it beside its final name, syncs, renames, syncs the folder and only then gives a `Receipt`. A crash at any point leaves a whole report or none.
- `Inbox::sweep` forgets addresses after 24 hours and deletes reports nobody took in time.
- `HandOut::answer` is the read side: it lists, gives and deletes the encrypted files.

The crate cannot decrypt. The disk (`Files`) and the time (`Clock`) are traits; the feature `test-support` has a clock set by hand and a disk that fails at a chosen step.
