//! The web server in front, as far as a report meets it.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::thread;

/// Most bytes of a head, a request's or an answer's.
const HEAD_LEN_MAX: u64 = 16 << 10;

/// Passes requests on to the inbox and adds the client's address, on a port of its own.
///
/// It sends a request's body only once the inbox asks for it, as HTTP wants it with `Expect: 100-continue`: an inbox that
/// refuses has nothing unread then, and its answer always arrives.
#[derive(Debug)]
pub struct Front {
    address: SocketAddr,
}

impl Front {
    /// Starts it before the inbox at `inbox`. Every request comes from `client`, or from nobody the front names.
    ///
    /// Its thread ends with the process.
    pub fn start(inbox: SocketAddr, client: Option<IpAddr>) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                // a connection that breaks shows at the sender
                thread::spawn(move || drop(pass_on(&stream, inbox, client)));
            }
        });
        Ok(Self { address })
    }

    /// Where it listens.
    pub fn address(&self) -> SocketAddr {
        self.address
    }
}

/// Passes one request on and its answer back.
fn pass_on(client: &TcpStream, inbox: SocketAddr, address: Option<IpAddr>) -> io::Result<()> {
    let mut from_client = BufReader::new(client);
    let mut to_client = client;
    let inbox = TcpStream::connect(inbox)?;
    let mut from_inbox = BufReader::new(&inbox);
    let mut to_inbox = &inbox;

    let mut head = read_head(&mut from_client)?;
    if let Some(address) = address {
        let end = head.len() - b"\r\n".len();
        let line = format!("X-Report-Address: {address}\r\n");
        head.splice(end..end, line.into_bytes());
    }
    to_inbox.write_all(&head)?;

    let mut answer = read_head(&mut from_inbox)?;
    if answer.starts_with(b"HTTP/1.1 100 ") {
        to_client.write_all(&answer)?;
        io::copy(
            &mut from_client.by_ref().take(body_len(&head)?),
            &mut to_inbox,
        )?;
        answer = read_head(&mut from_inbox)?;
    }
    to_client.write_all(&answer)?;
    io::copy(&mut from_inbox, &mut to_client)?;
    client.shutdown(Shutdown::Write)?;
    // until the sender is done, else what it still sends would cost it the answer
    io::copy(&mut from_client, &mut io::sink())?;
    Ok(())
}

/// A head with the empty line at its end.
fn read_head(from: &mut impl BufRead) -> io::Result<Vec<u8>> {
    let mut from = from.take(HEAD_LEN_MAX);
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if from.read_until(b'\n', &mut head)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
    }
    Ok(head)
}

/// The `Content-Length` of a request.
fn body_len(head: &[u8]) -> io::Result<u64> {
    let head = str::from_utf8(head).map_err(io::Error::other)?;
    head.lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .ok_or(io::ErrorKind::InvalidData)?
        .1
        .trim()
        .parse()
        .map_err(io::Error::other)
}
