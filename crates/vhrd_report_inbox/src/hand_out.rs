//! The read side: what the owner's collector asks for over ssh. docs/protocol.md describes it.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

use crate::hour::Hour;
use crate::inbox::{STORED, stored_receipt};
use crate::{Digest, Receipt, STORED_LEN_MAX, files};

/// The first words of every answer; the number is the version of the protocol.
const HEAD: &str = "vhrd_report 1";

/// Most reports in one list.
const LISTED_MAX: usize = 500;

/// One of the three things a collector may ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// `list`
    List,
    /// `fetch RECEIPT`
    Fetch(Receipt),
    /// `confirm RECEIPT SHA256`
    Confirm(Receipt, Digest),
}

/// The read side of a folder of reports.
#[derive(Debug, Clone)]
pub struct HandOut {
    folder: PathBuf,
}

/// Why nothing was handed out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// Not one of the three forms.
    Command,
    /// No report has this receipt.
    Unknown,
    /// The stored file has another hash.
    Hash,
    /// The disk fails.
    Storage,
}

/// How a call ended.
#[derive(Debug)]
pub struct Answer {
    /// What the caller was refused.
    pub refused: Option<Refused>,
    /// What went wrong on the disk, for the owner of the server.
    pub trouble: Vec<io::Error>,
}

/// A stored file in memory, still encrypted.
struct Stored {
    receipt: Receipt,
    hour: Hour,
    digest: Digest,
    bytes: Vec<u8>,
}

/// Why a call ends early.
enum Stop {
    Refused(Refused),
    Disk(io::Error),
}

impl Command {
    /// Reads one of the three forms, exactly: single spaces between the words and nothing around them.
    pub fn parse(text: &[u8]) -> Option<Self> {
        let mut words = text.split(|byte| *byte == b' ');
        let command = match words.next()? {
            b"list" => Self::List,
            b"fetch" => Self::Fetch(Receipt::parse(words.next()?)?),
            b"confirm" => Self::Confirm(
                Receipt::parse(words.next()?)?,
                Digest::parse(words.next()?)?,
            ),
            _ => return None,
        };
        words.next().is_none().then_some(command)
    }
}

impl HandOut {
    /// The read side of `folder`.
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
        }
    }

    /// Does what `command` asks and writes the answer to `out`. An error means that `out` is gone.
    pub fn answer(&self, command: &[u8], out: &mut dyn Write) -> io::Result<Answer> {
        let mut trouble = Vec::new();
        let done = match Command::parse(command) {
            None => Err(Stop::Refused(Refused::Command)),
            Some(Command::List) => self.list(&mut trouble),
            Some(Command::Fetch(receipt)) => self.fetch(receipt),
            Some(Command::Confirm(receipt, digest)) => self.confirm(receipt, digest),
        };
        let refused = match done {
            Ok(answer) => {
                out.write_all(&answer)?;
                None
            }
            Err(stop) => {
                let refused = match stop {
                    Stop::Refused(refused) => refused,
                    Stop::Disk(e) => {
                        trouble.push(e);
                        Refused::Storage
                    }
                };
                writeln!(out, "{HEAD} refused {refused}")?;
                Some(refused)
            }
        };
        out.flush()?;
        Ok(Answer { refused, trouble })
    }

    /// The oldest reports. One that cannot be read is left out and noted, so it does not hold back the others.
    fn list(&self, trouble: &mut Vec<io::Error>) -> Result<Vec<u8>, Stop> {
        let mut found: Vec<(Hour, Receipt)> = files::list(&self.folder)?
            .into_iter()
            .filter_map(|entry| Some((Hour::of(entry.modified), stored_receipt(&entry.name)?)))
            .collect();
        found.sort_unstable();
        let (mut lines, mut listed, mut skipped) = (String::new(), 0, 0);
        for (_, receipt) in &found {
            if listed == LISTED_MAX {
                break;
            }
            match self.read(*receipt) {
                Ok(stored) => {
                    lines += &format!("{stored}\n");
                    listed += 1;
                }
                Err(stop) => {
                    skipped += 1;
                    if let Stop::Disk(e) = stop {
                        trouble.push(e);
                    }
                }
            }
        }
        let all = found.len() - skipped;
        Ok(format!("{HEAD} list {listed} {all}\n{lines}").into_bytes())
    }

    fn fetch(&self, receipt: Receipt) -> Result<Vec<u8>, Stop> {
        let stored = self.read(receipt)?;
        let mut answer = format!("{HEAD} report {stored}\n").into_bytes();
        answer.extend_from_slice(&stored.bytes);
        Ok(answer)
    }

    fn confirm(&self, receipt: Receipt, digest: Digest) -> Result<Vec<u8>, Stop> {
        if self.read(receipt)?.digest != digest {
            return Err(Stop::Refused(Refused::Hash));
        }
        fs::remove_file(self.path(receipt))?;
        files::sync_folder(&self.folder)?;
        Ok(format!("{HEAD} deleted {receipt}\n").into_bytes())
    }

    /// Reads a stored file. A link, a folder, an empty file or one too long to be a report is refused.
    fn read(&self, receipt: Receipt) -> Result<Stored, Stop> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.path(receipt))?;
        let about = file.metadata()?;
        if !about.is_file() || about.len() == 0 || about.len() > STORED_LEN_MAX {
            return Err(Stop::Disk(io::Error::other("a file is no stored report")));
        }
        let mut bytes = Vec::new();
        file.take(STORED_LEN_MAX).read_to_end(&mut bytes)?;
        Ok(Stored {
            receipt,
            hour: Hour::of(about.modified()?),
            digest: Digest::of(&bytes),
            bytes,
        })
    }

    /// The only place where a request becomes a path: from a receipt, which holds letters and digits only.
    fn path(&self, receipt: Receipt) -> PathBuf {
        self.folder.join(format!("{receipt}{STORED}"))
    }
}

impl Refused {
    /// The exit code that says the same.
    pub fn exit_code(self) -> u8 {
        match self {
            Self::Storage => 1,
            Self::Command => 2,
            Self::Unknown => 3,
            Self::Hash => 4,
        }
    }
}

impl From<io::Error> for Stop {
    fn from(e: io::Error) -> Self {
        if e.kind() == io::ErrorKind::NotFound {
            Self::Refused(Refused::Unknown)
        } else {
            Self::Disk(e)
        }
    }
}

impl fmt::Display for Stored {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            receipt,
            hour,
            digest,
            bytes,
        } = self;
        write!(f, "{receipt} {} {hour} {digest}", bytes.len())
    }
}

impl fmt::Display for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::List => f.write_str("list"),
            Self::Fetch(receipt) => write!(f, "fetch {receipt}"),
            Self::Confirm(receipt, digest) => write!(f, "confirm {receipt} {digest}"),
        }
    }
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Command => "command",
            Self::Unknown => "unknown",
            Self::Hash => "hash",
            Self::Storage => "storage",
        })
    }
}
