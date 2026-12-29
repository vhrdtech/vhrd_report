//! The three forms, and every seed of the fuzz target.

use std::fs;
use std::path::Path;

use vhrd_report_inbox::Command;

const HASH: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

#[test]
fn the_three_forms_are_read_exactly() {
    for good in [
        "list".to_owned(),
        "fetch A7CDEFGHJK".to_owned(),
        format!("confirm A7CDEFGHJK {HASH}"),
    ] {
        let command = Command::parse(good.as_bytes()).expect("a command");
        assert_eq!(command.to_string(), good);
    }
}

#[test]
fn everything_else_is_refused() {
    for bad in [
        "",
        " ",
        "list ",
        " list",
        "list\n",
        "LIST",
        "list A7CDEFGHJK",
        "list;id",
        "fetch",
        "fetch ",
        "fetch  A7CDEFGHJK",
        "fetch\tA7CDEFGHJK",
        "fetch A7CDEFGHJK ",
        "fetch A7CDEFGHJK\n",
        "fetch A7CDEFGHJK\nlist",
        "fetch A7CDEFGHJ",
        "fetch A7CDEFGHJKK",
        "fetch a7cdefghjk",
        "fetch A7CDEFGHJ0",
        "fetch ../../etc/",
        "fetch /etc/passw",
        "fetch A7CDE/../X",
        "fetch A7CDEFGHJ\0",
        "fetch $(reboot)A",
        "fetch `reboot`AA",
        "fetch A7CDEFGHJK; rm",
        "fetch A7CDEFGHJK MNPQRTVWXY",
        "fetch --settings",
        "confirm A7CDEFGHJK",
        "confirm A7CDEFGHJK 9f86",
        "sh -c id",
        "scp -f /etc/passwd",
    ] {
        assert_eq!(Command::parse(bad.as_bytes()), None, "{bad:?}");
    }
    for bad in [
        format!("confirm A7CDEFGHJK {}", HASH.to_uppercase()),
        format!("confirm A7CDEFGHJK {HASH}0"),
        format!("confirm A7CDEFGHJK {HASH} "),
        format!("confirm {HASH} A7CDEFGHJK"),
        "A".repeat(1 << 20),
    ] {
        assert_eq!(Command::parse(bad.as_bytes()), None);
    }
    assert_eq!(Command::parse(b"fetch A7CDEFGHJ\xff"), None);
}

#[test]
fn every_seed_of_the_fuzz_target_keeps_the_promise() {
    let seeds = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/command");
    let mut replayed = 0;
    for seed in fs::read_dir(seeds).expect("the seeds") {
        let text = fs::read(seed.expect("a seed").path()).expect("a seed");
        if let Some(command) = Command::parse(&text) {
            assert_eq!(command.to_string().as_bytes(), text);
        }
        replayed += 1;
    }
    assert!(replayed >= 5, "{replayed}");
}
