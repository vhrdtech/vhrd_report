//! The inbox and its hand-out in a scratch folder.

mod commands;
mod hand_out;
mod keeping;
mod limits;

use std::fs;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;

use age::pq;
use tempfile::TempDir;
use vhrd_report_inbox::test_support::ManualClock;
use vhrd_report_inbox::{
    Address, DiskFiles, Files, HandOut, Inbox, KeepError, Limits, Receipt, Refusal, Report,
    ReportLength,
};

/// An inbox in a scratch folder, with a key made for this test.
struct Scratch {
    folder: TempDir,
    clock: Arc<ManualClock>,
    key: pq::Identity,
    limits: Limits,
}

impl Scratch {
    fn new() -> Self {
        Self {
            folder: tempfile::tempdir().expect("a scratch folder"),
            clock: Arc::new(ManualClock::new()),
            key: pq::Identity::generate(),
            limits: Limits {
                // whatever the disk of this computer has left
                free_len: 0,
                ..Limits::default()
            },
        }
    }

    fn disk(&self) -> DiskFiles {
        DiskFiles::open(self.folder.path()).expect("the folder is free")
    }

    fn open(&self) -> Arc<Inbox> {
        self.open_on(Box::new(self.disk()))
    }

    fn open_on(&self, files: Box<dyn Files>) -> Arc<Inbox> {
        let recipient = self.key.to_public().to_string().parse().expect("a key");
        let clock = Arc::clone(&self.clock);
        Arc::new(Inbox::open(files, clock, recipient, self.limits).expect("it opens"))
    }

    fn hand_out(&self) -> HandOut {
        HandOut::new(self.folder.path())
    }

    /// The names in the folder, but for the lock.
    fn names(&self) -> Vec<String> {
        names(self.folder.path())
    }

    /// The stored report, decrypted.
    fn decrypted(&self, receipt: Receipt) -> Vec<u8> {
        let stored = fs::read(self.folder.path().join(format!("{receipt}.age"))).expect("a file");
        age::decrypt(&self.key, &stored).expect("it decrypts")
    }
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .expect("the folder")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .into_string()
                .expect("ASCII")
        })
        .filter(|name| name != ".lock")
        .collect();
    names.sort();
    names
}

fn from(address: &str) -> Address {
    address.parse::<IpAddr>().expect("an address").into()
}

/// A body of `len` bytes that starts like a zip file.
fn body(len: usize) -> Vec<u8> {
    let mut body = b"PK\x03\x04".to_vec();
    body.extend((4..len).map(|at| (at % 251) as u8));
    body
}

fn length(len: usize) -> ReportLength {
    ReportLength::new(len as u64).expect("within the limit")
}

/// Sends a small report; the outer error is a limit.
fn send(inbox: &Arc<Inbox>, address: &str) -> Result<Result<Receipt, KeepError>, Refusal> {
    let body = body(100);
    let place = inbox
        .admit(from(address), length(body.len()))
        .expect("the folder is readable")?;
    Ok(place.keep(&Report::new(body).expect("a zip")))
}

fn sent(inbox: &Arc<Inbox>, address: &str) -> Receipt {
    send(inbox, address)
        .expect("within the limits")
        .expect("kept")
}
