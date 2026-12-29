//! Taking a report: a place, then the encrypted file, then the receipt.

use std::collections::HashMap;
use std::io::{self, BufWriter};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use std::{error, fmt};

use age::EncryptError;

use crate::hour::Hour;
use crate::ledger::Ledger;
use crate::{
    Address, Clock, Entry, Files, Limits, Receipt, Recipient, Refusal, Report, ReportLength,
};

/// The ending of a whole report.
pub(crate) const STORED: &str = ".age";

/// The ending of a file being written.
const PART: &str = ".part";

/// Longest time between two looks at the folder.
const SWEEP_PAUSE_MAX: Duration = Duration::from_secs(60 * 60);

/// A file still being written after this long belongs to nobody. Its time is an hour's start, so it looks older than
/// it is by up to an hour.
const PART_KEPT: Duration = Duration::from_secs(3 * 60 * 60);

/// Most receipts tried until one is free; two alike among all that are possible do not happen.
const RECEIPT_TRIES_MAX: usize = 8;

/// The write side of a folder of reports.
pub struct Inbox {
    files: Box<dyn Files>,
    clock: Arc<dyn Clock>,
    recipient: Recipient,
    limits: Limits,
    ledger: Mutex<Ledger>,
}

/// A place for one report within the limits. Dropping it gives the place back.
pub struct Place {
    inbox: Arc<Inbox>,
    address: Address,
    length: ReportLength,
}

/// Why a report was not kept. Nothing of it is left on the disk.
#[derive(Debug)]
pub enum KeepError {
    /// The disk is full.
    DiskFull(io::Error),
    /// The disk fails.
    Disk(io::Error),
    /// It could not be encrypted.
    Encrypt(EncryptError),
    /// The kernel gives no random numbers.
    Random(getrandom::Error),
    /// Every receipt tried was taken.
    NoReceipt,
}

/// What a look at the folder did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Swept {
    /// Reports deleted because nobody took them in time.
    pub expired: usize,
    /// Reports that are in the folder.
    pub stored: usize,
}

impl Inbox {
    /// Opens the folder: deletes what a crash left half written and counts what is there.
    pub fn open(
        files: Box<dyn Files>,
        clock: Arc<dyn Clock>,
        recipient: Recipient,
        limits: Limits,
    ) -> io::Result<Self> {
        let mut ledger = Ledger::default();
        for entry in files.list()? {
            if entry.name.ends_with(PART) {
                files.remove(&entry.name)?;
            } else if let Some(receipt) = stored_receipt(&entry.name) {
                let age = age(clock.as_ref(), &entry);
                ledger.found(receipt, entry.len, age, clock.running());
            }
        }
        let inbox = Self {
            files,
            clock,
            recipient,
            limits,
            ledger: Mutex::new(ledger),
        };
        inbox.sweep()?;
        Ok(inbox)
    }

    /// Takes a place for a report of `address`. It may look at the folder, so it blocks for a moment.
    pub fn admit(
        self: &Arc<Self>,
        address: Address,
        length: ReportLength,
    ) -> io::Result<Result<Place, Refusal>> {
        let mut reserved = self.reserve(address, length);
        if reserved == Err(Refusal::Full) {
            // the owner may have taken some
            self.reconcile()?;
            reserved = self.reserve(address, length);
        }
        Ok(reserved.map(|()| Place {
            inbox: Arc::clone(self),
            address,
            length,
        }))
    }

    /// Deletes reports nobody took in time, forgets addresses after 24 hours and counts the folder again.
    pub fn sweep(&self) -> io::Result<Swept> {
        self.ledger().forget(self.clock.running());
        let entries = self.reconcile()?;
        let mut swept = Swept::default();
        for entry in &entries {
            let age = age(self.clock.as_ref(), entry);
            if let Some(receipt) = stored_receipt(&entry.name) {
                if age < self.limits.kept {
                    swept.stored += 1;
                    continue;
                }
                self.remove(&entry.name)?;
                self.ledger().remove(receipt);
                swept.expired += 1;
            } else if entry.name.ends_with(PART) && age >= PART_KEPT {
                self.remove(&entry.name)?;
            }
        }
        if swept.expired > 0 {
            self.files.sync_folder()?;
        }
        Ok(swept)
    }

    /// How long to wait until the next [`Inbox::sweep`]: an hour, or less when an address is to be forgotten.
    pub fn next_sweep(&self) -> Duration {
        let next = self.ledger().next_forget(self.clock.running());
        next.map_or(SWEEP_PAUSE_MAX, |next| next.min(SWEEP_PAUSE_MAX))
    }

    /// How many addresses are remembered now.
    pub fn remembered_addresses(&self) -> usize {
        self.ledger().addresses()
    }

    fn reserve(&self, address: Address, length: ReportLength) -> Result<(), Refusal> {
        let now = self.clock.running();
        self.ledger()
            .reserve(&self.limits, address, length.stored_max(), now)
    }

    /// Brings the count in line with the folder, from which the hand-out deletes.
    fn reconcile(&self) -> io::Result<Vec<Entry>> {
        let before = self.ledger().receipts();
        let entries = self.files.list()?;
        let seen: HashMap<Receipt, u64> = entries
            .iter()
            .filter_map(|entry| Some((stored_receipt(&entry.name)?, entry.len)))
            .collect();
        self.ledger().reconcile(&before, &seen);
        Ok(entries)
    }

    /// Deletes a file that may be gone already.
    fn remove(&self, name: &str) -> io::Result<()> {
        match self.files.remove(name) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// A receipt that no stored file has.
    fn free_receipt(&self) -> Result<Receipt, KeepError> {
        for _ in 0..RECEIPT_TRIES_MAX {
            let receipt = Receipt::random().map_err(KeepError::Random)?;
            if !self.ledger().holds(receipt) {
                return Ok(receipt);
            }
        }
        Err(KeepError::NoReceipt)
    }

    /// Writes the encrypted file and gives its length, once it would last through a power cut.
    fn write(&self, part: &str, stored: &str, report: &Report) -> Result<u64, KeepError> {
        let file = Counted {
            file: self.files.create(part)?,
            len: 0,
        };
        let mut file = self
            .recipient
            .encrypt(report.bytes(), BufWriter::new(file))
            .map_err(|e| match e {
                EncryptError::Io(e) => KeepError::from(e),
                other => KeepError::Encrypt(other),
            })?
            .into_inner()
            .map_err(|e| KeepError::from(e.into_error()))?;
        file.file
            .set_modified(Hour::of(self.clock.wall()).start())?;
        file.file.sync()?;
        self.files.rename(part, stored)?;
        self.files.sync_folder()?;
        Ok(file.len)
    }

    /// The counters. No lock is held while the disk works.
    fn ledger(&self) -> MutexGuard<'_, Ledger> {
        self.ledger
            .lock()
            .expect("a panic with the counters locked ends the server")
    }
}

impl Place {
    /// Encrypts the report, puts it safely on the disk and gives its receipt. It blocks.
    ///
    /// # Panics
    ///
    /// When the report is longer than the place it was admitted for.
    pub fn keep(self, report: &Report) -> Result<Receipt, KeepError> {
        assert!(
            report.bytes().len() <= self.length.get(),
            "a report must fit the place it was admitted for"
        );
        let receipt = self.inbox.free_receipt()?;
        let (part, stored) = (format!("{receipt}{PART}"), format!("{receipt}{STORED}"));
        let len = self.inbox.write(&part, &stored, report).inspect_err(|_| {
            // The sender hears that it failed, so nothing may stay. What cannot be deleted now is deleted by a
            // later sweep or the next start.
            drop(self.inbox.files.remove(&part));
            drop(self.inbox.files.remove(&stored));
        })?;
        debug_assert!(
            len <= self.length.stored_max(),
            "encryption adds no more than reserved"
        );
        let now = self.inbox.clock.running();
        self.inbox.ledger().count(self.address, receipt, len, now);
        Ok(receipt)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.inbox
            .ledger()
            .release(self.address, self.length.stored_max());
    }
}

/// Counts what is written.
struct Counted {
    file: Box<dyn crate::NewFile>,
    len: u64,
}

impl io::Write for Counted {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.file.write(bytes)?;
        self.len += u64::try_from(written).expect("a length fits in 64 bits");
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// The receipt in the name of a whole report's file.
pub(crate) fn stored_receipt(name: &str) -> Option<Receipt> {
    name.strip_suffix(STORED)?.parse().ok()
}

/// How long ago a file came; one from the future just came.
fn age(clock: &dyn Clock, entry: &Entry) -> Duration {
    let now = clock.wall();
    now.duration_since(entry.modified).unwrap_or(Duration::ZERO)
}

impl From<io::Error> for KeepError {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Self::DiskFull(e),
            _ => Self::Disk(e),
        }
    }
}

impl fmt::Display for KeepError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DiskFull(e) => write!(f, "the disk is full: {e}"),
            Self::Disk(e) => write!(f, "the disk fails: {e}"),
            Self::Encrypt(e) => write!(f, "encryption fails: {e}"),
            Self::Random(e) => write!(f, "no random numbers: {e}"),
            Self::NoReceipt => f.write_str("no free receipt"),
        }
    }
}

impl error::Error for KeepError {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::DiskFull(e) | Self::Disk(e) => Some(e),
            Self::Encrypt(e) => Some(e),
            Self::Random(e) => Some(e),
            Self::NoReceipt => None,
        }
    }
}
