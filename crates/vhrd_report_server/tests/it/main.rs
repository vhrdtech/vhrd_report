//! The server: requests in memory on a paused clock, and the real binary on real sockets.

mod answers;
mod app;
mod binary;
mod settings;
mod slow;

use std::io::{self, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use vhrd_report_inbox::test_support::ManualClock;
use vhrd_report_inbox::{DiskFiles, Files, Inbox, Limits, Receipt};
use vhrd_report_server::{Journal, Service, Settings, Timings};

/// Room in a pipe in memory: less than a report, so a server that stops reading is noticed.
const PIPE_LEN: usize = 64 << 10;

/// What the log got.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Log {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().expect("no panic").clone()).expect("text")
    }
}

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().expect("no panic").extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A service in memory over a scratch folder.
struct Scratch {
    folder: TempDir,
    key: age::pq::Identity,
    log: Log,
    inbox: Arc<Inbox>,
    service: Arc<Service>,
}

impl Scratch {
    fn new(limits: Limits) -> Self {
        Self::on(limits, |disk| Box::new(disk))
    }

    fn on(limits: Limits, files: impl FnOnce(DiskFiles) -> Box<dyn Files>) -> Self {
        let folder = tempfile::tempdir().expect("a scratch folder");
        let limits = Limits {
            // whatever the disk of this computer has left
            free_len: 0,
            ..limits
        };
        let key = age::pq::Identity::generate();
        let inbox = Inbox::open(
            files(DiskFiles::open(folder.path()).expect("free")),
            Arc::new(ManualClock::new()),
            key.to_public().to_string().parse().expect("a key"),
            limits,
        );
        let inbox = Arc::new(inbox.expect("it opens"));
        let log = Log::default();
        let settings = format!(
            "listen = 'systemd'\nfolder = '/x'\nrecipient = '{}'\norigins = ['https://app.example']",
            key.to_public()
        );
        let service = Service::new(
            Arc::clone(&inbox),
            Settings::parse(&settings).expect("good settings").origins,
            Timings::default(),
            Arc::new(Journal::new(Box::new(log.clone()))),
        );
        Self {
            folder,
            key,
            log,
            inbox,
            service: Arc::new(service),
        }
    }

    /// The whole answer to `request`, which ends there.
    async fn ask(&self, request: &[u8]) -> Answer {
        let (mut client, server) = tokio::io::duplex(PIPE_LEN);
        let service = Arc::clone(&self.service);
        let serving = tokio::spawn(async move { service.connection(server).await });
        // a server that refuses early may not take all of it
        drop(client.write_all(request).await);
        drop(client.shutdown().await);
        let mut answer = Vec::new();
        client.read_to_end(&mut answer).await.expect("an answer");
        serving.await.expect("no panic");
        Answer(String::from_utf8(answer).expect("text"))
    }

    fn stored(&self) -> usize {
        stored(self.folder.path())
    }
}

/// How many files are in the folder beside the lock.
fn stored(folder: &Path) -> usize {
    std::fs::read_dir(folder).expect("the folder").count() - 1
}

#[derive(Debug)]
struct Answer(String);

impl Answer {
    fn status(&self) -> u16 {
        self.0
            .strip_prefix("HTTP/1.1 ")
            .and_then(|rest| rest.get(..3))
            .and_then(|status| status.parse().ok())
            .unwrap_or_else(|| panic!("no status in {:?}", self.0))
    }

    fn body(&self) -> &str {
        self.0.split_once("\r\n\r\n").expect("a head").1
    }

    fn header(&self, name: &str) -> Option<&str> {
        let head = self.0.split_once("\r\n\r\n").expect("a head").0;
        head.lines().find_map(|line| {
            let (header, value) = line.split_once(": ")?;
            header.eq_ignore_ascii_case(name).then_some(value)
        })
    }

    /// Exactly what the protocol promises: 10 characters and a line feed.
    fn receipt(&self) -> Receipt {
        assert_eq!(self.status(), 201, "{self:?}");
        let receipt = self.body().strip_suffix('\n').expect("a line");
        receipt.parse().expect("a receipt")
    }
}

/// A body that starts like a zip file.
fn zip(len: usize) -> Vec<u8> {
    let mut body = b"PK\x03\x04".to_vec();
    body.extend((4..len).map(|at| (at % 251) as u8));
    body
}

/// A request as nginx passes it on, with more header lines.
fn post_with(address: &str, headers: &str, body: &[u8]) -> Vec<u8> {
    let mut request = format!(
        "POST /1/report HTTP/1.1\r\nHost: x\r\nX-Report-Address: {address}\r\nContent-Length: {}\r\n{headers}\r\n",
        body.len()
    )
    .into_bytes();
    request.extend_from_slice(body);
    request
}

fn post(address: &str, body: &[u8]) -> Vec<u8> {
    post_with(address, "", body)
}
