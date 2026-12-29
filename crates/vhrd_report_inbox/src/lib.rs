//! A folder of encrypted bug reports.
//!
//! An [`Inbox`] admits a report within its [`Limits`], encrypts it to a [`Recipient`], writes it whole or not at all
//! and gives a [`Receipt`]. A [`HandOut`] lists, reads and deletes the stored files for their owner. Nothing here
//! knows HTTP, and nothing here can decrypt.

mod address;
mod clock;
mod digest;
mod files;
mod hand_out;
mod hour;
mod inbox;
mod ledger;
mod receipt;
mod recipient;
mod report;
#[cfg(feature = "test-support")]
pub mod test_support;

pub use address::{Address, Network};
pub use clock::{Clock, SystemClock};
pub use digest::Digest;
pub use files::{DiskFiles, Entry, Files, NewFile, OpenError};
pub use hand_out::{Answer, Command, HandOut, Refused};
pub use inbox::{Inbox, KeepError, Place, Swept};
pub use ledger::{Limits, Refusal};
pub use receipt::{NotAReceipt, Receipt};
pub use recipient::{Recipient, RecipientError};
pub use report::{LengthError, NotAZip, REPORT_LEN_MAX, Report, ReportLength, STORED_LEN_MAX};
