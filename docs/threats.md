# What an attacker can do

An inbox takes reports from anybody, so its address is open to everybody. An app cannot hold a secret that proves who it is: a secret in a public program is none. This page says what each attempt meets, and what is left.

## Attempts

| Attempt | What it meets | What is left |
|---|---|---|
| Fill the disk | 1 GiB for all stored files, and 2 GiB of the disk stay free for everything else. The inbox checks both before it reads a body | While it is full, the inbox refuses real reports with 507, and the app offers a file instead |
| Flood the owner | 5 reports an hour and 20 a day per IPv4 address or IPv6 /64, 40 a day per IPv6 /48, 200 a day in all; nginx passes 10 requests a minute per address or /64 | Ten IPv4 addresses or five /48 networks use up the 200, and the inbox refuses real reports until the next day |
| Hold all connections | 32 at once, 4 per IPv4 address or IPv6 /64, 8 per IPv6 /48; 10 s for a head, 20 s of silence, 5 minutes for a body | Eight patient IPv4 addresses or four /48 networks can keep the inbox busy; the web server's other sites go on |
| Use it as a file drop | No request reads anything back, and a receipt opens nothing | Nothing |
| Break the program with a crafted report | It looks at the length and four bytes and never unpacks. No code of its own reads a request's head: hyper does. Safe Rust throughout | An error in hyper, or in the memory or cryptography crates |
| Take over the program | Its own user, no network, one folder, a filtered set of system calls, no other program to run | Reports that come in while it is taken over can be read. Stored ones can be deleted, not read |
| Read stored reports, or steal the disk or a backup | Encrypted on arrival; the secret key was never on the server | Size, receipt and time of arrival of each: the file's date is the full hour, but the file system notes to the second and finer when the file was made and changed |
| Read the plain report on the way | TLS 1.2 or later up to nginx, then a local socket. nginx passes the body on without a file | Plain reports are in the memory of nginx and of the inbox for as long as a request takes. Root sees them |
| Find the plain report in swap, a crash dump or the log | The unit has no swap and no dumps; errors and logs never quote a request | nginx itself may be swapped out: parts of a body, never a file of its own |
| Learn who sent a report | No address is in a file or a log. The inbox forgets each after 24 hours, or at a restart | Whoever controls the server while a report comes in sees its address |
| Claim another address | nginx replaces the header, and only root and the group of nginx reach the socket | A program that runs in that group (such as a script of another site) can claim any address. It gets past the limits per address, not past those in all |
| Send from other people's browsers | A request that names a web page as its origin is refused, unless the settings list the page | A listed page can send, whoever opens it |
| Pretend to be another app or version | Nothing: the inbox does not know what is in a report | A reader has to take it as a claim |
| Guess receipts | 24^10 of them, and none opens anything | Nothing |
| Trick the server through the hand-out | Three fixed forms, read byte for byte and fuzzed. No shell sees them, and a path is made from a receipt only | Nothing known |
| Steal the collector's ssh key | The key runs one command: no shell, no forwarding, no files | The thief can take the encrypted reports and delete them. Without the age key they stay unread |
| Attack whoever opens a report | Not the inbox's part: it hands out what a stranger wrote | The reader needs limits while unpacking, and must treat all text as data |

## The client's address

The limits per address rest on one header, `X-Report-Address`.

- nginx sets it to the address of the connection and drops whatever the client sent under that name.
- systemd opens the socket for root and the group of nginx, so nobody else can send a request that skips nginx.
- When the header is missing, there twice or no address, the request is refused with 500. A wrong setup shows at the first report and never counts all clients as one.
- With `listen = "127.0.0.1:PORT"` every program on the server reaches the inbox and can claim any address. Use it for a trial only.
- If another proxy stands before nginx, all clients have the proxy's address. nginx then needs its `realip` module, set up for that proxy.

## What the logs hold

- The inbox writes the first refusal of each kind in an hour, and the sums once an hour: `sums: 5 x taken; 1 x not found`. A report that arrives is in the sums only. System errors are quoted without a path.
- The nginx site has no access log, and its errors go nowhere, because nginx names the client in them.
- An error before nginx knows which site is meant, such as a failed TLS handshake, goes to the log of the whole nginx. It can hold an address, but nothing shows that a report was sent.

## Time

- The server deletes a report 180 days after the start of the hour it came in. It looks every hour.
- The deletion trusts the clock of the server, with one check. A report that is more than 3 hours too late for its deletion stays for 24 more hours, in which a wrong clock is usually put right. If the clock stays wrong for longer, the inbox deletes reports too early.
- That wait starts again with the server. A server that never runs for 24 hours at a stretch keeps such late reports until the collector takes them.
- The day's total is counted again from the stored files after a restart. Reports that the collector took before it no longer count, and neither do the addresses.

## Installation

- `install.sh` runs as root. It writes the files it lists, and no other site's.
- The first site of a port gets every request without a known name. nginx reads the inbox's site last, and `install.sh` undoes the installation when such a request gets another answer than before.
- An error of the program that nobody foresaw ends it, and systemd starts it again. The counts per address are lost then, the day's total is not.
- The server's `sshd` stays as it is. The hand-out's key file belongs to root, so its user cannot change it.
- Many versions of nginx take the TLS versions of the first site on a port for all sites there. If that site allows TLS 1.0, the inbox does too.
