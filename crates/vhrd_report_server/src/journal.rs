//! The log: counts and reasons. No address and nothing of a report can get into it.

use std::collections::BTreeMap;
use std::io::Write;
use std::sync::Mutex;

/// Counts what happens. The first of each kind in an hour is written at once, the sums at the hour's end, so a flood
/// of requests makes no flood of lines. When a report came is in the sums only.
pub struct Journal(Mutex<Inner>);

struct Inner {
    out: Box<dyn Write + Send>,
    counts: BTreeMap<&'static str, u64>,
}

impl Journal {
    /// A log that writes to `out`.
    pub fn new(out: Box<dyn Write + Send>) -> Self {
        Self(Mutex::new(Inner {
            out,
            counts: BTreeMap::new(),
        }))
    }

    /// Writes a line of the server's own.
    pub fn say(&self, line: &str) {
        self.with(|inner| inner.line(line));
    }

    /// Counts one `what`.
    pub fn count(&self, what: &'static str) {
        self.with(|inner| {
            if inner.add(what) {
                inner.line(what);
            }
        });
    }

    /// Counts one `what` for the sums only, so the log does not tell when it was.
    pub fn count_untimed(&self, what: &'static str) {
        self.with(|inner| {
            inner.add(what);
        });
    }

    /// Counts one `what` that has a cause in the system, such as an error of the disk.
    pub fn count_error(&self, what: &'static str, cause: &dyn std::error::Error) {
        self.with(|inner| {
            if inner.add(what) {
                inner.line(&format!("{what}: {cause}"));
            }
        });
    }

    /// Writes the sums and starts again at zero.
    pub fn sum_up(&self) {
        self.with(|inner| {
            let counts = std::mem::take(&mut inner.counts);
            if counts.is_empty() {
                return;
            }
            let sums: Vec<String> = counts
                .iter()
                .map(|(what, count)| format!("{count} x {what}"))
                .collect();
            inner.line(&format!("sums: {}", sums.join("; ")));
        });
    }

    fn with(&self, act: impl FnOnce(&mut Inner)) {
        act(&mut self.0.lock().expect("writing a line does not panic"));
    }
}

impl Inner {
    /// Whether it is the first of its kind.
    fn add(&mut self, what: &'static str) -> bool {
        let count = self.counts.entry(what).or_default();
        *count += 1;
        *count == 1
    }

    fn line(&mut self, line: &str) {
        // a log nobody takes is no reason to stop
        drop(writeln!(self.out, "{line}"));
    }
}
