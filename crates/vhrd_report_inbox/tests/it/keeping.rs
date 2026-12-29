//! A report is on the disk whole and encrypted, or not at all.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, UNIX_EPOCH};

use age::x25519;
use vhrd_report_inbox::test_support::{FailingFiles, Failure};
use vhrd_report_inbox::{
    Clock, DiskFiles, Entry, Files, Inbox, KeepError, NewFile, OpenError, REPORT_LEN_MAX,
    Recipient, RecipientError, Report, ReportLength, STORED_LEN_MAX,
};

use crate::{Scratch, body, from, length, send, sent};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const HOUR: Duration = Duration::from_secs(60 * 60);

/// More steps than storing one report takes.
const STEPS_MAX: usize = 60;

#[test]
fn a_report_comes_back_byte_for_byte_and_only_with_the_key() {
    let scratch = Scratch::new();
    let inbox = scratch.open();
    for len in [4, 5, 65_535, 65_536, 65_537, REPORT_LEN_MAX as usize] {
        let plain = body(len);
        // each from an address of its own
        let place = inbox
            .admit(from(&format!("192.0.2.{}", len % 200)), length(len))
            .expect("readable")
            .expect("within the limits");
        let receipt = place
            .keep(&Report::new(plain.clone()).expect("a zip"))
            .expect("kept");
        assert!(scratch.decrypted(receipt) == plain, "{len} bytes");
        let path = scratch.folder.path().join(format!("{receipt}.age"));
        let stored = fs::read(&path).expect("a file");
        assert!(stored.len() as u64 <= STORED_LEN_MAX);
        let clear = plain.get(..64).unwrap_or(&plain);
        assert!(!stored.windows(clear.len()).any(|piece| piece == clear) || len < 16);
        let mode = fs::metadata(&path).expect("a file").permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
    }
}

#[test]
#[expect(deprecated, reason = "a classic key is taken too")]
fn a_classic_key_works_too() {
    let scratch = Scratch::new();
    let key = x25519::Identity::generate();
    let recipient: Recipient = key.to_public().to_string().parse().expect("a key");
    let inbox = std::sync::Arc::new(
        Inbox::open(
            Box::new(scratch.disk()),
            scratch.clock.clone(),
            recipient,
            scratch.limits,
        )
        .expect("it opens"),
    );
    let len = REPORT_LEN_MAX as usize;
    let place = inbox
        .admit(from("192.0.2.1"), length(len))
        .expect("readable");
    let receipt = place
        .expect("within the limits")
        .keep(&Report::new(body(len)).expect("a zip"))
        .expect("kept");
    let stored = fs::read(scratch.folder.path().join(format!("{receipt}.age"))).expect("a file");
    assert!(stored.len() as u64 <= STORED_LEN_MAX);
    assert!(age::decrypt(&key, &stored).expect("it decrypts") == body(len));
}

#[test]
fn a_secret_key_is_no_recipient_and_the_error_does_not_show_it() {
    let secret = "AGE-SECRET-KEY-1EXAMPLEEXAMPLE";
    let error = secret.parse::<Recipient>().expect_err("no recipient");
    assert_eq!(error, RecipientError::Secret);
    assert!(!error.to_string().contains("EXAMPLE"));
    for bad in ["", "age1", "age1pq1", "ssh-ed25519 AAAA", "age1EXAMPLE"] {
        let error = bad.parse::<Recipient>().expect_err("no recipient");
        assert!(!error.to_string().contains("EXAMPLE"), "{error}");
    }
}

#[test]
fn only_the_hour_of_arrival_is_kept() {
    let scratch = Scratch::new();
    let receipt = sent(&scratch.open(), "192.0.2.1");
    let path = scratch.folder.path().join(format!("{receipt}.age"));
    let modified = fs::metadata(path).and_then(|about| about.modified());
    let since = modified
        .expect("a time")
        .duration_since(UNIX_EPOCH)
        .expect("after 1970");
    assert_eq!(since.as_nanos() % Duration::from_secs(3600).as_nanos(), 0);
    let now = scratch
        .clock
        .wall()
        .duration_since(UNIX_EPOCH)
        .expect("now");
    assert_eq!(since.as_secs() / 3600, now.as_secs() / 3600);
}

#[test]
fn a_disk_that_fills_up_at_any_step_leaves_nothing_and_takes_the_next_report() {
    let mut failures = 0;
    for step in 0..STEPS_MAX {
        let scratch = Scratch::new();
        let inbox = scratch.open_on(Box::new(FailingFiles::new(
            scratch.disk(),
            step,
            Failure::Full,
        )));
        match send(&inbox, "192.0.2.1").expect("within the limits") {
            Ok(receipt) => {
                assert_eq!(scratch.names(), [format!("{receipt}.age")], "step {step}");
                assert_eq!(scratch.decrypted(receipt), body(100));
            }
            Err(error) => {
                assert!(
                    matches!(error, KeepError::DiskFull(_)),
                    "step {step}: {error}"
                );
                assert_eq!(scratch.names(), [""; 0], "step {step}");
                failures += 1;
                // the failed one does not count: five more are taken
                for _ in 0..5 {
                    sent(&inbox, "192.0.2.1");
                }
            }
        }
    }
    // create, at least one write, time, sync, rename, sync of the folder
    assert!((6..STEPS_MAX).contains(&failures), "{failures}");
}

#[test]
fn a_crash_at_any_step_leaves_a_whole_report_or_none() {
    let mut crashes = 0;
    for step in 0..STEPS_MAX {
        let scratch = Scratch::new();
        let inbox = scratch.open_on(Box::new(FailingFiles::new(
            scratch.disk(),
            step,
            Failure::Dead,
        )));
        let kept = send(&inbox, "192.0.2.1").expect("within the limits");
        crashes += usize::from(kept.is_err());
        drop(inbox);

        // the next start
        let inbox = scratch.open();
        let names = scratch.names();
        assert!(names.len() <= 1, "step {step}: {names:?}");
        for name in &names {
            let receipt = name.strip_suffix(".age").expect("no half file stays");
            assert_eq!(
                scratch.decrypted(receipt.parse().expect("a receipt")),
                body(100)
            );
        }
        if let Ok(receipt) = kept {
            assert_eq!(
                names,
                [format!("{receipt}.age")],
                "a receipt keeps its word"
            );
        }
        sent(&inbox, "192.0.2.1");
    }
    assert!((6..STEPS_MAX).contains(&crashes), "{crashes}");
}

#[test]
fn a_report_nobody_takes_is_deleted_after_180_days() {
    let scratch = Scratch::new();
    let inbox = scratch.open();
    let receipt = sent(&inbox, "192.0.2.1");
    // it came at half past; the start of that hour is what counts
    scratch
        .clock
        .advance(180 * DAY - Duration::from_secs(30 * 60 + 1));
    assert_eq!(inbox.sweep().expect("swept").stored, 1);
    assert_eq!(scratch.names(), [format!("{receipt}.age")]);
    scratch.clock.advance(Duration::from_secs(1));
    let swept = inbox.sweep().expect("swept");
    assert_eq!((swept.expired, swept.stored), (1, 0));
    assert_eq!(scratch.names(), [""; 0]);
}

#[test]
fn a_report_that_cannot_be_deleted_does_not_keep_the_other_old_ones() {
    let mut failed = 0;
    for step in 0..3 * STEPS_MAX {
        let scratch = Scratch::new();
        let disk = FailingFiles::new(scratch.disk(), step, Failure::Full);
        let inbox = scratch.open_on(Box::new(disk));
        let sent = (0..3).filter(|_| matches!(send(&inbox, "192.0.2.1"), Ok(Ok(_))));
        if sent.count() < 3 {
            continue;
        }
        scratch.clock.advance(180 * DAY);
        if inbox.sweep().is_err() {
            failed += 1;
            let left = scratch.names();
            assert!(left.len() <= 1, "step {step}: {left:?}");
        }
    }
    assert!(failed > 0, "no deletion failed");
}

#[test]
fn a_start_deletes_what_is_too_old_and_leaves_foreign_files_alone() {
    let scratch = Scratch::new();
    sent(&scratch.open(), "192.0.2.1");
    fs::write(scratch.folder.path().join("notes.txt"), "mine").expect("written");
    fs::write(scratch.folder.path().join("A7CDEFGHJK.part"), "half").expect("written");
    scratch.clock.advance(180 * DAY);
    scratch.open().sweep().expect("swept");
    assert_eq!(scratch.names(), ["notes.txt"]);
}

#[test]
fn a_clock_far_ahead_deletes_nothing_for_a_day() {
    let scratch = Scratch::new();
    let inbox = scratch.open();
    sent(&inbox, "192.0.2.1");
    scratch.clock.jump(1_000 * DAY);
    drop(inbox);
    let inbox = scratch.open();
    let swept = inbox.sweep().expect("swept");
    assert_eq!((swept.expired, swept.stored, swept.late), (0, 1, 1));
    // the clock is put right, and the day starts again with the next jump
    scratch.clock.advance(DAY - HOUR);
    scratch.clock.jump(Duration::ZERO);
    assert_eq!(inbox.sweep().expect("swept").late, 0);
    scratch.clock.jump(1_000 * DAY);
    assert_eq!(inbox.sweep().expect("swept").late, 1);
    scratch.clock.advance(DAY - Duration::from_secs(1));
    assert_eq!(inbox.sweep().expect("swept").late, 1);
    // so long that it is right
    scratch.clock.advance(Duration::from_secs(1));
    assert_eq!(inbox.sweep().expect("swept").expired, 1);
    assert_eq!(scratch.names(), [""; 0]);
}

/// A disk that never deletes one file.
struct Stuck {
    disk: DiskFiles,
    name: String,
}

impl Files for Stuck {
    fn create(&self, name: &str) -> io::Result<Box<dyn NewFile>> {
        self.disk.create(name)
    }
    fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        self.disk.rename(from, to)
    }
    fn sync_folder(&self) -> io::Result<()> {
        self.disk.sync_folder()
    }
    fn remove(&self, name: &str) -> io::Result<()> {
        if name == self.name {
            return Err(io::Error::other("it stays"));
        }
        self.disk.remove(name)
    }
    fn list(&self) -> io::Result<Vec<Entry>> {
        self.disk.list()
    }
    fn free_len(&self) -> io::Result<u64> {
        self.disk.free_len()
    }
}

#[test]
fn a_file_that_stays_does_not_use_up_the_wait_of_the_others() {
    let scratch = Scratch::new();
    let old = sent(&scratch.open(), "192.0.2.1");
    let inbox = scratch.open_on(Box::new(Stuck {
        disk: scratch.disk(),
        name: format!("{old}.age"),
    }));
    scratch.clock.advance(181 * DAY);
    drop(inbox.sweep());
    scratch.clock.advance(2 * DAY);
    drop(inbox.sweep());
    // a new report, and then a clock that is wrong for a moment
    let new = sent(&inbox, "192.0.2.1");
    scratch.clock.jump(1_000 * DAY);
    drop(inbox.sweep());
    assert!(scratch.names().contains(&format!("{new}.age")));
}

#[test]
fn a_folder_has_one_server() {
    let scratch = Scratch::new();
    let _first = scratch.disk();
    let second = DiskFiles::open(scratch.folder.path());
    assert!(matches!(second, Err(OpenError::InUse)), "{second:?}");
}

#[test]
fn a_report_has_a_zip_start_and_at_most_4_mib() {
    assert!(ReportLength::new(REPORT_LEN_MAX).is_ok());
    assert!(ReportLength::new(REPORT_LEN_MAX + 1).is_err());
    for bad in [
        &b""[..],
        b"PK\x03",
        b"PK\x05\x06rest",
        b"\x7fELF",
        b" PK\x03\x04",
    ] {
        assert!(Report::new(bad.to_vec()).is_err(), "{bad:?}");
    }
    let shown = format!("{:?}", Report::new(body(9)).expect("a zip"));
    assert_eq!(shown, "Report(9 bytes)");
}
