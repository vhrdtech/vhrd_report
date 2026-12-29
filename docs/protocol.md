# Protocols

The inbox speaks two protocols. An app sends a report over HTTPS and reads nothing back but a receipt. A collector, on a computer of the inbox's owner, takes the reports over ssh.

```mermaid
sequenceDiagram
    participant A as App
    participant S as Inbox
    participant C as Collector
    A->>S: POST /1/report, a zip file
    Note over S: encrypts it to the owner's key, writes and syncs
    S-->>A: 201 and the receipt
    C->>S: list, then fetch RECEIPT
    S-->>C: the encrypted file and its hash
    Note over C: writes, syncs, checks the hash
    C->>S: confirm RECEIPT SHA256
    Note over S: deletes the file
```

## Receipt

A receipt is 10 characters out of these 24: `3 4 6 7 9 A C D E F G H J K M N P Q R T V W X Y`. Letters are upper case. Characters that look alike (`0` and `O`, `1` and `I`, `2` and `Z`, `5` and `S`, `8` and `B`, `U` and `V`) are not used together: of each pair at most one exists.

A receipt is random. It opens nothing: it only lets a person and the inbox's owner talk about the same report.

## Sending a report

Version 1. The version is the first part of the path; a change that an existing sender would not understand gets a new number.

```text
POST /1/report HTTP/1.1
Content-Length: 48213

<the report, a zip file>
```

- `Content-Length` is required. A body in chunks without a length is refused.
- The body is at most 4 MiB (4,194,304 bytes) and starts with the four bytes `50 4B 03 04`, the start of a zip file. The server looks at nothing else in it.
- `Content-Type` and all other headers are not looked at, `Origin` excepted (see [Web pages](#web-pages)).
- `Expect: 100-continue` is allowed.
- The connection is closed after one answer.

### Answers

| Status | Meaning | A sender does |
|---|---|---|
| 201 | The report is encrypted and safe on the disk. The body is the receipt and one line feed, 11 bytes. | show the receipt |
| 400 | The body is not a zip file, or its length is malformed | keep the report; sending it again does not help |
| 403 | The request comes from a web page that is not allowed | the same |
| 404 | Any other path or method | the same |
| 408 | The body stopped or took too long | keep the report; it may be sent again |
| 411 | No `Content-Length` | keep the report; sending it again does not help |
| 413 | The report is larger than 4 MiB | the same |
| 429 | Too many reports from this address | keep the report, try later |
| 500 | The server is set up wrongly or its disk fails | keep the report, try later |
| 503 | The inbox took all reports it takes in a day, or is busy, or does not run | the same |
| 507 | The inbox or its disk is full | the same |

- Only a 2xx answer means that the report arrived. Its body is always a receipt.
- The server never answers with 3xx. A sender should refuse a redirect.
- The body of any other answer is one line of text for a person, or a page of the web server in front. A sender goes by the status alone.
- A connection that ends without an answer leaves it open whether the report arrived.
- A 503 leaves it open too. The web server in front answers with it when the inbox needs more than 15 seconds, and the inbox may still store the report. A sender that tries again may send it twice.
- A whole request may take 5 minutes, and the body may pause for at most 20 seconds.

### Limits

| Limit | Default |
|---|---|
| Reports of one address in an hour | 5 |
| Reports of one address in 24 hours | 20 |
| Reports of one IPv6 network of 48 bits in 24 hours | 40 |
| Reports of all addresses in 24 hours | 200 |
| All stored reports together, encrypted | 1 GiB |
| Room that stays free on the disk of the inbox | 2 GiB |
| Requests at the same time | 32 |
| Requests of one address at the same time | 4 |
| Requests of one IPv6 network of 48 bits at the same time | 8 |

An IPv6 address counts with all others of its /64 network. Only reports that got a receipt count. The web server in front has limits of its own, which answer with 429, 413 or 503 too.

### Web pages

A browser sends the header `Origin`. The owner of the inbox lists the allowed origins; the list is empty by default. A request with an `Origin` outside the list gets 403. For an allowed one, `OPTIONS /1/report` answers 204 with the headers a browser asks for, and every answer of the inbox names the origin in `Access-Control-Allow-Origin`. Answers of the web server in front (such as its 413) have no such header, so a page sees them as a failed request.

## Taking the reports: hand-out 1

The collector runs `ssh USER@HOST COMMAND`. The key it uses is bound to the hand-out on the server, so `COMMAND` is one of three fixed forms and nothing else. Words are separated by exactly one space, with none before or after.

| Command | Does |
|---|---|
| `list` | lists the reports, oldest first |
| `fetch RECEIPT` | gives one report as it is stored |
| `confirm RECEIPT SHA256` | deletes one report, if `SHA256` is the hash of the stored file |

Standard output starts with one line in ASCII that ends with a line feed. Its first two words are always `vhrd_report 1`; `1` is the version of this protocol. A collector that meets another version stops and says so. Later versions may add commands and exit codes, but what this page describes stays the same under version 1.

### list

```text
vhrd_report 1 list 2 2
A7CDEFGHJK 48613 2026-12-29T18Z 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08
MNPQRTVWXY 1204518 2026-12-29T19Z 60303ae22b998861bce3b28f33eec1be758a213c86c93c076dbe9f558c11c752
```

- The first line holds the number of lines that follow and the number of reports in the inbox. At most 500 reports are listed; the others show up once these are confirmed.
- Each line holds the receipt, the size of the stored file in bytes, the hour of arrival in UTC, and the SHA-256 of the stored file in 64 lower-case hexadecimal digits.
- A listed size is never 0. The list leaves out a file that cannot be a stored report, such as an empty one, and does not count it.
- Fewer lines than announced mean that the connection was cut.

### fetch

```text
vhrd_report 1 report A7CDEFGHJK 48613 2026-12-29T18Z 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08
<48613 bytes>
```

- The first line has the same words as a line of `list`. Exactly the named number of bytes follows, then the end.
- The bytes are a binary [age](https://age-encryption.org/v1) file for the one recipient of the inbox. Decrypted, it is the body that the sender posted, byte for byte.
- A stored file is at most 4,202,496 bytes long. A collector should refuse a larger number.
- Fetching changes nothing. It can be repeated.

### confirm

```text
vhrd_report 1 deleted A7CDEFGHJK
```

The answer comes after the deletion is on the disk.

### Refusals

```text
vhrd_report 1 refused unknown
```

| Word | Exit code | Meaning |
|---|---|---|
| `command` | 2 | not one of the three forms |
| `unknown` | 3 | no report has this receipt |
| `hash` | 4 | the stored file has another hash; nothing was deleted |
| `storage` | 1 | the server could not read or delete; its standard error has a line for its owner |

The exit code is 0 after every other answer. ssh itself ends with 255 when the connection fails. `storage` can also follow a first line that announced more: then the output is shorter than announced and the exit code is 1.

### A safe order

1. `list`.
2. For each report: `fetch`, write it to the disk, sync it, compare size and hash with the first line.
3. Only then `confirm` with the hash computed from the file on the own disk.
4. Repeat from 1 while the inbox holds more than was listed.

- A `confirm` whose answer was lost is sent again. `unknown` then means that the first one worked.
- A report disappears by itself 180 days after it arrived, so `unknown` can also answer a `fetch` of a report listed before.
- Receipts and sizes come from the server, and the content comes from strangers. Before a receipt becomes a file name, check that it has the form above.
