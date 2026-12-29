//! The folder on the disk.

use std::fs::{self, File, OpenOptions, Permissions, TryLockError};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;
use std::time::SystemTime;
use std::{error, fmt};

/// The owner writes, the group (the user of the hand-out) reads.
const FILE_MODE: u32 = 0o640;

/// Held by the one server that writes to the folder.
const LOCK_NAME: &str = ".lock";

/// The disk under an inbox. Names are single file names in its one folder.
pub trait Files: Send + Sync {
    /// Makes a new file; an existing one is an error.
    fn create(&self, name: &str) -> io::Result<Box<dyn NewFile>>;
    /// Gives a file its final name in one step.
    fn rename(&self, from: &str, to: &str) -> io::Result<()>;
    /// Makes the names in the folder last through a power cut.
    fn sync_folder(&self) -> io::Result<()>;
    /// Deletes a file.
    fn remove(&self, name: &str) -> io::Result<()>;
    /// Every ordinary file in the folder.
    fn list(&self) -> io::Result<Vec<Entry>>;
    /// How many bytes the disk has free for this program.
    fn free_len(&self) -> io::Result<u64>;
}

/// A file being written.
pub trait NewFile: Write + Send {
    /// Sets the time that [`Entry::modified`] gives back.
    fn set_modified(&mut self, time: SystemTime) -> io::Result<()>;
    /// Makes its content last through a power cut.
    fn sync(&mut self) -> io::Result<()>;
}

/// A file in the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Its name.
    pub name: String,
    /// Its length.
    pub len: u64,
    /// The time set on it.
    pub modified: SystemTime,
}

/// A folder of the real disk, held by one server at a time.
#[derive(Debug)]
pub struct DiskFiles {
    folder: PathBuf,
    /// Locked for as long as this lives.
    _lock: File,
}

/// Why a folder cannot be used.
#[derive(Debug)]
pub enum OpenError {
    /// Another server uses it.
    InUse,
    /// It is not there, or not writable.
    Io(io::Error),
}

impl DiskFiles {
    /// Takes the folder for one server. It must exist.
    pub fn open(folder: impl Into<PathBuf>) -> Result<Self, OpenError> {
        let folder = folder.into();
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(folder.join(LOCK_NAME))
            .map_err(OpenError::Io)?;
        lock.try_lock().map_err(|e| match e {
            TryLockError::WouldBlock => OpenError::InUse,
            TryLockError::Error(e) => OpenError::Io(e),
        })?;
        Ok(Self {
            folder,
            _lock: lock,
        })
    }
}

/// Every ordinary file of `folder`; a link is none, and a file deleted meanwhile is left out.
pub(crate) fn list(folder: &std::path::Path) -> io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let about = match entry.metadata() {
            Ok(about) => about,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if about.is_file() {
            entries.push(Entry {
                name,
                len: about.len(),
                modified: about.modified()?,
            });
        }
    }
    Ok(entries)
}

/// Makes the names in `folder` last through a power cut.
pub(crate) fn sync_folder(folder: &std::path::Path) -> io::Result<()> {
    File::open(folder)?.sync_all()
}

impl Files for DiskFiles {
    fn create(&self, name: &str) -> io::Result<Box<dyn NewFile>> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(FILE_MODE)
            .open(self.folder.join(name))?;
        // whatever the umask says
        file.set_permissions(Permissions::from_mode(FILE_MODE))?;
        Ok(Box::new(file))
    }

    fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        fs::rename(self.folder.join(from), self.folder.join(to))
    }

    fn sync_folder(&self) -> io::Result<()> {
        sync_folder(&self.folder)
    }

    fn remove(&self, name: &str) -> io::Result<()> {
        fs::remove_file(self.folder.join(name))
    }

    fn list(&self) -> io::Result<Vec<Entry>> {
        list(&self.folder)
    }

    fn free_len(&self) -> io::Result<u64> {
        let disk = rustix::fs::statvfs(&self.folder)?;
        Ok(disk.f_bavail.saturating_mul(disk.f_frsize))
    }
}

impl NewFile for File {
    fn set_modified(&mut self, time: SystemTime) -> io::Result<()> {
        Self::set_modified(self, time)
    }

    fn sync(&mut self) -> io::Result<()> {
        self.sync_all()
    }
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InUse => f.write_str("another server uses the folder"),
            Self::Io(e) => write!(f, "the folder cannot be used: {e}"),
        }
    }
}

impl error::Error for OpenError {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::InUse => None,
            Self::Io(e) => Some(e),
        }
    }
}
