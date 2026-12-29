# vhrd_report_end_to_end

Tests only. The `Sender` of [vhrd_report](../vhrd_report) sends to the server of
[vhrd_report_server](../vhrd_report_server) over a real socket. This holds together what both sides know: the largest
report, the path, the form of a receipt, and what each status means ([docs/protocol.md](../../docs/protocol.md)).

It is a crate of its own because the server must not know the format, not even in its tests. The library is `Front`, which
stands where the web server is: it names the client's address in the header that the server believes.

Tests: `cargo nextest run -p vhrd_report_end_to_end`.
