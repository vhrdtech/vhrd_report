//! Every limit at its edge.

use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use vhrd_report_inbox::test_support::SmallDisk;
use vhrd_report_inbox::{Limits, Refusal, Report};

use crate::{Scratch, body, from, length, send, sent};

const SECOND: Duration = Duration::from_secs(1);
const HOUR: Duration = Duration::from_secs(60 * 60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

fn refused(inbox: &Arc<vhrd_report_inbox::Inbox>, address: &str) -> Refusal {
    send(inbox, address).expect_err("over a limit")
}

#[test]
fn an_address_sends_five_an_hour() {
    let scratch = Scratch::new();
    let inbox = scratch.open();
    for _ in 0..5 {
        sent(&inbox, "192.0.2.1");
    }
    assert_eq!(refused(&inbox, "192.0.2.1"), Refusal::AddressHour);
    // the same client on an IPv6 socket
    assert_eq!(refused(&inbox, "::ffff:192.0.2.1"), Refusal::AddressHour);
    sent(&inbox, "192.0.2.2");
    scratch.clock.advance(HOUR - SECOND);
    assert_eq!(refused(&inbox, "192.0.2.1"), Refusal::AddressHour);
    scratch.clock.advance(SECOND);
    sent(&inbox, "192.0.2.1");
}

#[test]
fn an_address_sends_twenty_a_day() {
    let scratch = Scratch::new();
    let inbox = scratch.open();
    for _ in 0..4 {
        for _ in 0..5 {
            sent(&inbox, "192.0.2.1");
        }
        scratch.clock.advance(HOUR);
    }
    assert_eq!(refused(&inbox, "192.0.2.1"), Refusal::AddressDay);
    scratch.clock.advance(20 * HOUR - SECOND);
    assert_eq!(refused(&inbox, "192.0.2.1"), Refusal::AddressDay);
    scratch.clock.advance(SECOND);
    sent(&inbox, "192.0.2.1");
}

#[test]
fn an_ipv6_network_of_64_bits_is_one_address() {
    let scratch = Scratch::new();
    let inbox = scratch.open();
    for host in 1..=5 {
        sent(&inbox, &format!("2001:db8:1:2:{host}::1"));
    }
    assert_eq!(
        refused(&inbox, "2001:db8:1:2:ffff::9"),
        Refusal::AddressHour
    );
    sent(&inbox, "2001:db8:1:3::1");
}

#[test]
fn a_network_of_48_bits_sends_forty_a_day() {
    let scratch = Scratch::new();
    let inbox = scratch.open();
    for client in 0..39 {
        sent(&inbox, &format!("2001:db8:1:{client:x}::1"));
    }
    let admit = |address| inbox.admit(from(address), length(100)).expect("readable");
    let place = admit("2001:db8:1:ff00::1").expect("the last place");
    assert_eq!(admit("2001:db8:1:ff01::1").err(), Some(Refusal::NetworkDay));
    drop(place);
    sent(&inbox, "2001:db8:1:ff01::1");
    assert_eq!(refused(&inbox, "2001:db8:1:ff02::1"), Refusal::NetworkDay);
    // the network beside it, and an IPv4 address
    sent(&inbox, "2001:db8:2::1");
    sent(&inbox, "192.0.2.1");
    scratch.clock.advance(DAY);
    sent(&inbox, "2001:db8:1:ff02::1");
}

#[test]
fn some_room_on_the_disk_stays_free() {
    let mut scratch = Scratch::new();
    scratch.limits.free_len = 1 << 30;
    // for a report of 100 bytes
    let reserved = 100 + (8 << 10);
    let free = Arc::new(AtomicU64::new((1 << 30) + reserved));
    let disk = SmallDisk::new(scratch.disk(), Arc::clone(&free));
    let inbox = scratch.open_on(Box::new(disk));
    let admit = || {
        inbox
            .admit(from("192.0.2.1"), length(100))
            .expect("readable")
    };
    let place = admit().expect("exactly enough");
    // what is still being written counts
    assert_eq!(admit().err(), Some(Refusal::DiskLow));
    drop(place);
    free.fetch_sub(1, Ordering::Relaxed);
    assert_eq!(admit().err(), Some(Refusal::DiskLow));
    free.store(0, Ordering::Relaxed);
    assert_eq!(admit().err(), Some(Refusal::DiskLow));
    free.store(2 << 30, Ordering::Relaxed);
    sent(&inbox, "192.0.2.1");
}

#[test]
fn all_addresses_send_two_hundred_a_day() {
    let scratch = Scratch::new();
    let inbox = scratch.open();
    for client in 0..200 {
        sent(&inbox, &format!("192.0.2.{client}"));
    }
    assert_eq!(refused(&inbox, "198.51.100.1"), Refusal::AllDay);
    assert_eq!(inbox.remembered_addresses(), 200);
    scratch.clock.advance(DAY - SECOND);
    assert_eq!(refused(&inbox, "198.51.100.1"), Refusal::AllDay);
    scratch.clock.advance(SECOND);
    sent(&inbox, "198.51.100.1");
}

#[test]
fn a_restart_keeps_the_count_of_the_day() {
    let scratch = Scratch::new();
    let mut inbox = scratch.open();
    for client in 0..200 {
        sent(&inbox, &format!("192.0.2.{client}"));
    }
    drop(inbox);
    inbox = scratch.open();
    assert_eq!(refused(&inbox, "198.51.100.1"), Refusal::AllDay);
    assert_eq!(inbox.remembered_addresses(), 0);
    scratch.clock.advance(DAY);
    sent(&inbox, "198.51.100.1");
}

#[test]
fn an_address_is_forgotten_after_24_hours() {
    let scratch = Scratch::new();
    let inbox = scratch.open();
    assert_eq!(inbox.next_sweep(), HOUR);
    sent(&inbox, "192.0.2.1");
    scratch.clock.advance(DAY - HOUR / 2);
    assert_eq!(inbox.next_sweep(), HOUR / 2);
    inbox.sweep().expect("swept");
    assert_eq!(inbox.remembered_addresses(), 1);
    scratch.clock.advance(HOUR / 2);
    inbox.sweep().expect("swept");
    assert_eq!(inbox.remembered_addresses(), 0);
}

#[test]
fn stored_reports_fill_the_inbox_until_the_owner_takes_one() {
    let mut scratch = Scratch::new();
    // A small report takes 1.5 to 3 KB on the disk, as encryption adds a random length; 8,292 bytes are reserved for
    // it. So two of them fit and a third never does.
    scratch.limits = Limits {
        stored_len: 3_000 + 100 + (8 << 10),
        ..scratch.limits
    };
    let inbox = scratch.open();
    let first = sent(&inbox, "192.0.2.1");
    sent(&inbox, "192.0.2.1");
    assert_eq!(refused(&inbox, "192.0.2.1"), Refusal::Full);
    // the hand-out deletes behind the server's back
    fs::remove_file(scratch.folder.path().join(format!("{first}.age"))).expect("deleted");
    sent(&inbox, "192.0.2.1");
    assert_eq!(refused(&inbox, "192.0.2.1"), Refusal::Full);
}

#[test]
fn two_at_once_do_not_share_the_last_place() {
    let scratch = Scratch::new();
    let inbox = scratch.open();
    for _ in 0..4 {
        sent(&inbox, "192.0.2.1");
    }
    let admit = || {
        inbox
            .admit(from("192.0.2.1"), length(100))
            .expect("readable")
    };
    let place = admit().expect("the last place");
    assert_eq!(admit().err(), Some(Refusal::AddressHour));
    // a body that never came whole gives it back
    drop(place);
    let place = admit().expect("free again");
    let report = Report::new(body(100)).expect("a zip");
    place.keep(&report).expect("kept");
    assert_eq!(admit().err(), Some(Refusal::AddressHour));
}

#[test]
fn many_threads_never_pass_a_limit() {
    let mut scratch = Scratch::new();
    scratch.limits.all_day = 7;
    let inbox = scratch.open();
    let kept: usize = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..16)
            .map(|client| {
                let inbox = &inbox;
                scope.spawn(move || {
                    let outcome = send(inbox, &format!("192.0.2.{client}"));
                    usize::from(outcome.is_ok_and(|kept| kept.is_ok()))
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|thread| thread.join().expect("no panic"))
            .sum()
    });
    // a place can be reserved and counted for a moment, so fewer may get in at once, never more
    assert!(kept <= 7, "{kept}");
    assert_eq!(scratch.names().len(), kept);
    for client in kept..7 {
        sent(&inbox, &format!("198.51.100.{client}"));
    }
    assert_eq!(refused(&inbox, "203.0.113.1"), Refusal::AllDay);
}
