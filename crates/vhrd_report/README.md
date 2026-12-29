# vhrd_report

Bug reports of an app: one zip with limits, a reader for files from strangers, and sending on a click. No user interface in
it: a window, a command line tool or a server uses it alike. It names no app and no server.

- `Report` is a list of `Part`s: id, title, what it holds (`Plain`, `Recorded`, `Terminal`), on or off, and a `Body`
  that can be shown whole (`Body::text`, or a picture). Terminal text starts switched off.
- `pack` writes the parts that are on, or names the part that is over a limit.
- `Packed::save` writes a file whole or not at all; `read_file` and `read` open one.
- `Sender::send` posts a report once and gives the server's receipt. Nothing is repeated or queued.
- `Issue::address` opens a GitHub issue filled in with title, text and versions; nothing of a report goes into it.

On the web it packs and reads; saving and sending need a system under them.

## Use

```rust
let report = Report {
    app: App { id: "example".into(), version: "1.2.0".into(), commit: "a1b2c3d".into() },
    time: UtcSeconds::from(SystemTime::now().duration_since(UNIX_EPOCH)?),
    parts: vec![Part::new("words", "What happened", Kind::Plain, Body::Text(text))],
};
let packed = pack(&report)?;
packed.save(&folder.join(packed.file_name()))?;
// on a click, off the UI thread
let receipt = Sender::default().send(&packed, &Address::new("https://reports.example/1/report")?)?;
```

## The file

`APP-report-DATE-TIME.zip`, its entries in this order and no others:

| Entry | Holds |
|---|---|
| `manifest.ww` | the format's version, app, version, commit, time, and each part's id, title, kind and shape |
| `report.md` | the whole report for people without the app; the reader skips it |
| `parts/NN.txt` | a text, or the text of an app's own type |
| `parts/NN.ww` | lines or named values |
| `parts/NN.png` | a picture |
| `parts/NN.bin` | an app's own type, before its text |

`manifest.ww` and the rows are in the wire format of `shrink_wrap`: an older reader skips a field added later. A change
it must not skip raises the version, and an older reader then says so and shows nothing.

## Limits

All in `limits`. The writer refuses what is over one, the reader stops there while it unpacks.

| What | At most |
|---|---|
| zip | 4 MiB |
| all entries, unpacked | 16 MiB |
| parts | 32 |
| text of a part | 256 KiB |
| lines or fields of a part | 8192 |
| a picture | 1 MiB, 2.4 million pixels |
| an app's own type | 1 MiB |

The writer also refuses a PNG with more in it than its pixels: any chunk but `IHDR`, `PLTE`, `tRNS`, `IDAT` and `IEND`,
or bytes after its end. The reader takes such a picture.

## The reader

- It takes the entries from the front and never looks at the zip's directory. What another program unpacks from the same
  file can differ from what it shows.
- An entry's name must be the one that belongs at its place. No name is used as a path.
- Sizes are counted from the bytes that come out.
- Control, direction and invisible characters are made visible. The bytes of `Body::Own` and `Body::Png` are as they
  came: decode them as input from a stranger.
- A picture's size is checked when the report is read; `png::rgba` decodes it.

## Sending

The address comes from the app: HTTPS, or plain HTTP to the own machine for a test. It ends in `/1/report`, the path of an
inbox. The request has no `User-Agent`, and a redirect is refused.

HTTPS goes through the proxy that the environment names (`ALL_PROXY`, `HTTPS_PROXY`, `HTTP_PROXY`, not for hosts in
`NO_PROXY`). The proxy sees the server's name and the size, never the report.

What the server answers, by [docs/protocol.md](../../docs/protocol.md):

| Status | `Sender::send` gives |
|---|---|
| 2xx, the body 10 letters and digits | the `Receipt` |
| 2xx, another body | `NoReceipt` |
| 3xx | `Redirected` |
| 413 | `TooLarge` |
| 429, 503, 507 | `Full`: the server takes no more now |
| any other | `Refused` |

After `Silent`, `Broken` and a `Full` with status 503 the report may still have arrived.

[vhrd_report_end_to_end](../vhrd_report_end_to_end) tests this against the server.

## Older files

This crate was `ve_report` of [vhrd_egui](https://github.com/vhrdtech/vhrd_egui). The file format is the same, and a test
opens a report that `ve_report` saved. In code, `ve_report::X` is `vhrd_report::X`.

Tests: `cargo nextest run -p vhrd_report`; `just fuzz report` for the reader.
