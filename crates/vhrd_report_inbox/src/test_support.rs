//! A clock set by hand and a disk that fails at a chosen step.

use std::io::{self, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::{Clock, DiskFiles, Entry, Files, NewFile};

/// A clock that moves only when told to.
#[derive(Debug)]
pub struct ManualClock {
    running: Mutex<Duration>,
    start: SystemTime,
}

impl ManualClock {
    /// Starts at half past an hour in December 2026.
    pub fn new() -> Self {
        Self {
            running: Mutex::new(Duration::ZERO),
            start: UNIX_EPOCH + Duration::from_secs(1_798_569_000),
        }
    }

    /// Moves on.
    pub fn advance(&self, by: Duration) {
        *self.running.lock().expect("no panic") += by;
    }
}

impl Default for ManualClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for ManualClock {
    fn running(&self) -> Duration {
        *self.running.lock().expect("no panic")
    }

    fn wall(&self) -> SystemTime {
        self.start + self.running()
    }
}

/// How a disk fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// One step finds the disk full, the ones after it work.
    Full,
    /// Nothing works from this step on, as after a power cut.
    Dead,
}

/// A real folder whose steps fail from a chosen one on. A write that fails writes half of its bytes first.
#[derive(Debug)]
pub struct FailingFiles {
    disk: DiskFiles,
    steps: Arc<Steps>,
}

#[derive(Debug)]
struct Steps {
    done: AtomicUsize,
    fails_at: usize,
    failure: Failure,
}

struct FailingFile {
    file: Box<dyn NewFile>,
    steps: Arc<Steps>,
}

impl FailingFiles {
    /// The step `fails_at`, counted from 0, fails. Looking at the folder is no step.
    pub fn new(disk: DiskFiles, fails_at: usize, failure: Failure) -> Self {
        Self {
            disk,
            steps: Arc::new(Steps {
                done: AtomicUsize::new(0),
                fails_at,
                failure,
            }),
        }
    }
}

impl Steps {
    fn step(&self) -> io::Result<()> {
        let step = self.done.fetch_add(1, Ordering::Relaxed);
        match self.failure {
            Failure::Full if step == self.fails_at => {
                Err(io::Error::from(io::ErrorKind::StorageFull))
            }
            Failure::Dead if step >= self.fails_at => Err(io::Error::other("the disk is dead")),
            Failure::Full | Failure::Dead => Ok(()),
        }
    }
}

impl Files for FailingFiles {
    fn create(&self, name: &str) -> io::Result<Box<dyn NewFile>> {
        self.steps.step()?;
        Ok(Box::new(FailingFile {
            file: self.disk.create(name)?,
            steps: Arc::clone(&self.steps),
        }))
    }

    fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        self.steps.step()?;
        self.disk.rename(from, to)
    }

    fn sync_folder(&self) -> io::Result<()> {
        self.steps.step()?;
        self.disk.sync_folder()
    }

    fn remove(&self, name: &str) -> io::Result<()> {
        self.steps.step()?;
        self.disk.remove(name)
    }

    fn list(&self) -> io::Result<Vec<Entry>> {
        self.disk.list()
    }
}

impl Write for FailingFile {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if let Err(e) = self.steps.step() {
            self.file.write_all(&bytes[..bytes.len() / 2])?;
            return Err(e);
        }
        self.file.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl NewFile for FailingFile {
    fn set_modified(&mut self, time: SystemTime) -> io::Result<()> {
        self.steps.step()?;
        self.file.set_modified(time)
    }

    fn sync(&mut self) -> io::Result<()> {
        self.steps.step()?;
        self.file.sync()
    }
}
