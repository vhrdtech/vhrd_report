//! What counts against the limits. No I/O happens here.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;
use std::{error, fmt};

use crate::{Address, Network, Receipt};

const HOUR: Duration = Duration::from_secs(60 * 60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// How much an inbox takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Reports of one address in an hour.
    pub address_hour: u32,
    /// Reports of one address in 24 hours.
    pub address_day: u32,
    /// Reports of one [`Network`](crate::Network) in 24 hours.
    pub network_day: u32,
    /// Reports of all addresses in 24 hours.
    pub all_day: u32,
    /// The length of all stored files together.
    pub stored_len: u64,
    /// The room that stays free on the disk, for all that is not the inbox.
    pub free_len: u64,
    /// How long a report is kept that nobody took.
    pub kept: Duration,
}

/// Which limit refuses a report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Refusal {
    /// The address sent enough for this hour.
    AddressHour,
    /// The address sent enough for this day.
    AddressDay,
    /// The network sent enough for this day.
    NetworkDay,
    /// The inbox took enough for this day.
    AllDay,
    /// The stored reports take all the room there is.
    Full,
    /// The disk has no more room than has to stay free.
    DiskLow,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            address_hour: 5,
            address_day: 20,
            network_day: 40,
            all_day: 200,
            stored_len: 1 << 30,
            free_len: 2 << 30,
            kept: 180 * DAY,
        }
    }
}

/// The counters. A place is reserved before a body is read, so two reports never take the last one together.
///
/// Memory is bounded: an address is in it only while one of the last day's reports, at most [`Limits::all_day`] with
/// the reserved ones, is its own.
#[derive(Default)]
pub(crate) struct Ledger {
    /// When each address's reports of the last 24 hours came.
    addresses: HashMap<Address, Vec<Duration>>,
    /// Reserved places of each address.
    reserved: HashMap<Address, u32>,
    reserved_all: u32,
    /// The length that the files of the reserved places may come to.
    reserved_len: u64,
    /// When each report of the last 24 hours stops counting, the oldest first.
    leaves: VecDeque<Duration>,
    stored: HashMap<Receipt, u64>,
    stored_len: u64,
}

impl Ledger {
    /// Takes a place for a file of at most `len` bytes on a disk with `free` bytes left, or says which limit forbids
    /// it.
    pub(crate) fn reserve(
        &mut self,
        limits: &Limits,
        address: Address,
        len: u64,
        free: u64,
        now: Duration,
    ) -> Result<(), Refusal> {
        self.forget(now);
        let came = self.addresses.get(&address).map_or(&[][..], Vec::as_slice);
        let reserved = self.reserved.get(&address).copied().unwrap_or(0);
        let within = |span: Duration| {
            let recent = came.iter().filter(|at| now.saturating_sub(**at) < span);
            count(recent.count()) + reserved
        };
        if within(HOUR) >= limits.address_hour {
            return Err(Refusal::AddressHour);
        }
        if within(DAY) >= limits.address_day {
            return Err(Refusal::AddressDay);
        }
        if self.of_network(address.network()) >= limits.network_day {
            return Err(Refusal::NetworkDay);
        }
        if count(self.leaves.len()) + self.reserved_all >= limits.all_day {
            return Err(Refusal::AllDay);
        }
        if self.stored_len + self.reserved_len + len > limits.stored_len {
            return Err(Refusal::Full);
        }
        if self.reserved_len + len > free.saturating_sub(limits.free_len) {
            return Err(Refusal::DiskLow);
        }
        *self.reserved.entry(address).or_default() += 1;
        self.reserved_all += 1;
        self.reserved_len += len;
        Ok(())
    }

    /// Reports of the last 24 hours and reserved places of one network. Call it after [`Ledger::forget`].
    fn of_network(&self, network: Network) -> u32 {
        let came = self
            .addresses
            .iter()
            .filter(|(address, _)| address.network() == network)
            .map(|(_, came)| count(came.len()));
        let reserved = self
            .reserved
            .iter()
            .filter(|(address, _)| address.network() == network)
            .map(|(_, reserved)| *reserved);
        came.chain(reserved).sum()
    }

    /// Gives a reserved place back.
    pub(crate) fn release(&mut self, address: Address, len: u64) {
        let of_address = self
            .reserved
            .get_mut(&address)
            .expect("only a reserved place is released");
        *of_address -= 1;
        if *of_address == 0 {
            self.reserved.remove(&address);
        }
        self.reserved_all -= 1;
        self.reserved_len -= len;
    }

    /// Counts a report that is on the disk now.
    pub(crate) fn count(&mut self, address: Address, receipt: Receipt, len: u64, now: Duration) {
        self.addresses.entry(address).or_default().push(now);
        self.leaves.push_back(now + DAY);
        self.add(receipt, len);
    }

    /// Counts a stored file found at the start; it came `age` ago.
    pub(crate) fn found(&mut self, receipt: Receipt, len: u64, age: Duration, now: Duration) {
        if let Some(left) = DAY.checked_sub(age).filter(|left| !left.is_zero()) {
            let leaves = now + left;
            let place = self.leaves.partition_point(|other| *other <= leaves);
            self.leaves.insert(place, leaves);
        }
        self.add(receipt, len);
    }

    /// Whether a stored file has this receipt.
    pub(crate) fn holds(&self, receipt: Receipt) -> bool {
        self.stored.contains_key(&receipt)
    }

    /// The receipts of all stored files.
    pub(crate) fn receipts(&self) -> HashSet<Receipt> {
        self.stored.keys().copied().collect()
    }

    /// Takes over what a look at the folder saw. A file of `before`, noted before the look, that is not among `seen`
    /// was deleted; one that came during the look stays counted.
    pub(crate) fn reconcile(&mut self, before: &HashSet<Receipt>, seen: &HashMap<Receipt, u64>) {
        for receipt in before {
            if !seen.contains_key(receipt) {
                self.remove(*receipt);
            }
        }
        for (receipt, len) in seen {
            self.add(*receipt, *len);
        }
    }

    /// Takes a deleted file out of the count.
    pub(crate) fn remove(&mut self, receipt: Receipt) {
        if let Some(len) = self.stored.remove(&receipt) {
            self.stored_len -= len;
        }
    }

    /// Drops every address and count that is 24 hours old.
    pub(crate) fn forget(&mut self, now: Duration) {
        self.addresses.retain(|_, came| {
            came.retain(|at| now.saturating_sub(*at) < DAY);
            !came.is_empty()
        });
        while self.leaves.front().is_some_and(|leaves| *leaves <= now) {
            self.leaves.pop_front();
        }
    }

    /// How long until the next address or count is 24 hours old.
    pub(crate) fn next_forget(&self, now: Duration) -> Option<Duration> {
        self.leaves.front().map(|leaves| leaves.saturating_sub(now))
    }

    /// How many addresses are remembered.
    pub(crate) fn addresses(&self) -> usize {
        self.addresses.len()
    }

    fn add(&mut self, receipt: Receipt, len: u64) {
        self.remove(receipt);
        self.stored.insert(receipt, len);
        self.stored_len += len;
    }
}

/// A count as the limits have it.
fn count(number: usize) -> u32 {
    u32::try_from(number).expect("counts stay below the limits, which are u32")
}

impl Refusal {
    /// The words for the sender and for the log.
    pub fn reason(self) -> &'static str {
        match self {
            Self::AddressHour => "too many reports from this address in an hour",
            Self::AddressDay => "too many reports from this address in a day",
            Self::NetworkDay => "too many reports from this network in a day",
            Self::AllDay => "the inbox took all reports it takes in a day",
            Self::Full => "the inbox is full",
            Self::DiskLow => "the disk of the inbox is nearly full",
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.reason())
    }
}

impl error::Error for Refusal {}
