//! What a collector gets, and what it cannot get.

use std::fs::{self, FileTimes};
use std::os::unix::fs::symlink;
use std::process::Command as Process;
use std::time::Duration;

use vhrd_report_inbox::{Digest, Refused};

use crate::{Scratch, sent};

/// The answer's first line and the bytes after it.
fn ask(scratch: &Scratch, command: &str) -> (String, Vec<u8>, Option<Refused>) {
    let mut out = Vec::new();
    let answer = scratch
        .hand_out()
        .answer(command.as_bytes(), &mut out)
        .expect("written");
    let end = out.iter().position(|byte| *byte == b'\n').expect("a line");
    let rest = out.split_off(end + 1);
    out.pop();
    (String::from_utf8(out).expect("ASCII"), rest, answer.refused)
}

#[test]
fn a_collector_lists_fetches_and_confirms() {
    let scratch = Scratch::new();
    let inbox = scratch.open();
    assert_eq!(ask(&scratch, "list").0, "vhrd_report 1 list 0 0");
    let first = sent(&inbox, "192.0.2.1");
    scratch.clock.advance(Duration::from_secs(3600));
    let second = sent(&inbox, "192.0.2.1");

    let stored = fs::read(scratch.folder.path().join(format!("{first}.age"))).expect("a file");
    let hash = Digest::of(&stored);
    let (head, lines, _) = ask(&scratch, "list");
    assert_eq!(head, "vhrd_report 1 list 2 2");
    let lines = String::from_utf8(lines).expect("ASCII");
    let lines: Vec<&str> = lines.lines().collect();
    let about = format!("{first} {} 2026-12-29T18Z {hash}", stored.len());
    assert_eq!(lines[0], about);
    assert!(lines[1].starts_with(&format!("{second} ")), "{}", lines[1]);
    assert!(lines[1].contains(" 2026-12-29T19Z "), "{}", lines[1]);

    let (head, bytes, _) = ask(&scratch, &format!("fetch {first}"));
    assert_eq!(head, format!("vhrd_report 1 report {about}"));
    assert_eq!(bytes, stored);

    let wrong = Digest::of(b"something else");
    let (head, _, refused) = ask(&scratch, &format!("confirm {first} {wrong}"));
    assert_eq!(head, "vhrd_report 1 refused hash");
    assert_eq!(refused.expect("refused").exit_code(), 4);
    assert_eq!(scratch.names().len(), 2, "nothing is deleted");

    let (head, _, refused) = ask(&scratch, &format!("confirm {first} {hash}"));
    assert_eq!(head, format!("vhrd_report 1 deleted {first}"));
    assert_eq!(refused, None);
    assert_eq!(scratch.names(), [format!("{second}.age")]);

    for again in [format!("confirm {first} {hash}"), format!("fetch {first}")] {
        let (head, _, refused) = ask(&scratch, &again);
        assert_eq!(head, "vhrd_report 1 refused unknown");
        assert_eq!(refused.expect("refused").exit_code(), 3);
    }
}

#[test]
#[expect(clippy::print_stderr, reason = "a skipped test says so")]
fn the_hash_is_the_one_every_tool_computes() {
    let scratch = Scratch::new();
    let receipt = sent(&scratch.open(), "192.0.2.1");
    let path = scratch.folder.path().join(format!("{receipt}.age"));
    let Ok(tool) = Process::new("sha256sum").arg(&path).output() else {
        eprintln!("skipped: sha256sum missing");
        return;
    };
    let hash = Digest::of(&fs::read(&path).expect("a file")).to_string();
    assert!(String::from_utf8_lossy(&tool.stdout).starts_with(&hash));
}

#[test]
fn a_list_holds_the_500_oldest() {
    let scratch = Scratch::new();
    let letters = b"ACDEFGHJKM";
    for number in 0..503_usize {
        let digits = [number / 100, number / 10 % 10, number % 10];
        let tail: String = digits
            .iter()
            .map(|digit| char::from(letters[*digit]))
            .collect();
        let name = format!("AAAAAAA{tail}.age");
        fs::write(scratch.folder.path().join(name), "x").expect("written");
    }
    let oldest = scratch.folder.path().join("AAAAAAAFAC.age");
    let times = FileTimes::new().set_modified(std::time::UNIX_EPOCH);
    let file = fs::File::options().write(true).open(oldest);
    file.and_then(|file| file.set_times(times)).expect("set");
    let (head, lines, _) = ask(&scratch, "list");
    assert_eq!(head, "vhrd_report 1 list 500 503");
    let lines = String::from_utf8(lines).expect("ASCII");
    assert_eq!(lines.lines().count(), 500);
    assert!(lines.starts_with("AAAAAAAFAC 1 1970-01-01T00Z "), "{lines}");
}

#[test]
fn what_is_no_stored_report_is_never_handed_out() {
    let scratch = Scratch::new();
    let outside = tempfile::tempdir().expect("a folder");
    let secret = outside.path().join("secret");
    fs::write(&secret, "secret").expect("written");
    symlink(&secret, scratch.folder.path().join("A7CDEFGHJK.age")).expect("a link");
    fs::create_dir(scratch.folder.path().join("ACCCCCCCCC.age")).expect("a folder");
    let long = fs::File::create(scratch.folder.path().join("ADDDDDDDDD.age")).expect("a file");
    long.set_len(100 << 20).expect("a hole");
    fs::write(scratch.folder.path().join("AEEEEEEEEE.part"), "half").expect("written");
    assert_eq!(ask(&scratch, "list").0, "vhrd_report 1 list 0 0");
    for (receipt, word) in [
        ("A7CDEFGHJK", "storage"),
        ("ACCCCCCCCC", "storage"),
        ("ADDDDDDDDD", "storage"),
        ("AEEEEEEEEE", "unknown"),
    ] {
        let (head, rest, _) = ask(&scratch, &format!("fetch {receipt}"));
        assert_eq!(head, format!("vhrd_report 1 refused {word}"), "{receipt}");
        assert_eq!(rest, b"");
    }
    let hash = Digest::of(b"secret");
    ask(&scratch, &format!("confirm A7CDEFGHJK {hash}"));
    assert!(secret.exists());
    assert_eq!(scratch.names().len(), 4, "nothing is deleted");
}

#[test]
fn an_empty_file_is_noted_and_does_not_hold_back_the_others() {
    let scratch = Scratch::new();
    let receipt = sent(&scratch.open(), "192.0.2.1");
    // as a damaged disk or a restore can leave it; the inbox never makes one
    fs::write(scratch.folder.path().join("A7CDEFGHJK.age"), "").expect("written");

    let mut out = Vec::new();
    let answer = scratch.hand_out().answer(b"list", &mut out);
    let answer = answer.expect("written");
    let out = String::from_utf8(out).expect("ASCII");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 2, "{out}");
    assert_eq!(lines[0], "vhrd_report 1 list 1 1");
    assert!(lines[1].starts_with(&format!("{receipt} ")), "{out}");
    assert_eq!(answer.refused, None);
    assert_eq!(answer.trouble.len(), 1, "{:?}", answer.trouble);

    let hash = Digest::of(b"");
    for command in [
        "fetch A7CDEFGHJK".into(),
        format!("confirm A7CDEFGHJK {hash}"),
    ] {
        let (head, rest, _) = ask(&scratch, &command);
        assert_eq!(head, "vhrd_report 1 refused storage");
        assert_eq!(rest, b"");
    }
    assert_eq!(scratch.names().len(), 2, "nothing is deleted");
}
