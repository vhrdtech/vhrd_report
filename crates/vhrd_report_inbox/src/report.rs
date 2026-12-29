//! A report as it arrives, and the two things that are checked about it.

use std::{error, fmt};

/// Most bytes of a report: 4 MiB.
pub const REPORT_LEN_MAX: u64 = 4 << 20;

/// Most bytes of a stored file: a report and what encryption adds, 16 bytes to every 64 KiB and a head of at most
/// 4 KiB.
pub const STORED_LEN_MAX: u64 = REPORT_LEN_MAX + ADDED_LEN_MAX;

/// Most bytes that encryption adds.
const ADDED_LEN_MAX: u64 = 8 << 10;

/// The first bytes of a zip file with something in it.
const ZIP_START: [u8; 4] = *b"PK\x03\x04";

/// The length of a report, checked to be within [`REPORT_LEN_MAX`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReportLength(u64);

/// The report is longer than [`REPORT_LEN_MAX`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LengthError;

/// The body does not start like a zip file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotAZip;

/// A report in memory. Its `Debug` shows the length only.
pub struct Report(Vec<u8>);

impl ReportLength {
    /// Checks the length that a sender announces.
    pub fn new(length: u64) -> Result<Self, LengthError> {
        if length > REPORT_LEN_MAX {
            return Err(LengthError);
        }
        Ok(Self(length))
    }

    /// The number of bytes.
    pub fn get(self) -> usize {
        usize::try_from(self.0).expect("4 MiB fit in memory")
    }

    /// Most bytes that the stored file can have.
    pub(crate) fn stored_max(self) -> u64 {
        self.0 + ADDED_LEN_MAX
    }
}

impl Report {
    /// Takes a body that starts like a zip file. Nothing else of it is ever looked at.
    pub fn new(body: Vec<u8>) -> Result<Self, NotAZip> {
        if body.starts_with(&ZIP_START) {
            Ok(Self(body))
        } else {
            Err(NotAZip)
        }
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Report({} bytes)", self.0.len())
    }
}

impl fmt::Display for LengthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the report is larger than 4 MiB")
    }
}

impl error::Error for LengthError {}

impl fmt::Display for NotAZip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the body is not a zip file")
    }
}

impl error::Error for NotAZip {}
