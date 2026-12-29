//! What the app is told for each answer of docs/protocol.md that its sender can get.

use vhrd_report::limits::ZIPPED_BYTES_MAX;
use vhrd_report::{
    App, Body, Kind, Packed, Part, Receipt, Report, SendError, UtcSeconds, pack, read,
};
use vhrd_report_inbox::{Limits, REPORT_LEN_MAX};

use crate::inbox::{Client, PATH, Running};

/// The start of a zip file, all that the server looks at.
const ZIP_START: &[u8] = b"PK\x03\x04";

fn report() -> Report {
    Report {
        app: App {
            id: "example-app".to_owned(),
            version: "1.2.0".to_owned(),
            commit: "a1b2c3d".to_owned(),
        },
        time: UtcSeconds(1_798_136_405),
        parts: vec![
            Part::new(
                "words",
                "What happened",
                Kind::Plain,
                Body::Text("It broke.\nTwice, Grüße\n".to_owned()),
            ),
            Part::new(
                "log",
                "Log lines",
                Kind::Plain,
                Body::Lines(vec!["started".to_owned(), "ended".to_owned()]),
            ),
        ],
    }
}

fn packed() -> Packed {
    pack(&report()).expect("it packs")
}

/// `len` bytes that start like a zip file.
fn zip_of_len(len: usize) -> Packed {
    let mut bytes = ZIP_START.to_vec();
    bytes.resize(len, 0x5a);
    Packed::unchecked(bytes)
}

/// The status of a server that takes no more now.
fn full(outcome: Result<Receipt, SendError>) -> u16 {
    match outcome {
        Err(SendError::Full { status }) => status,
        other => panic!("not full: {other:?}"),
    }
}

/// The status of a refusal that sending again does not change.
fn refused(outcome: Result<Receipt, SendError>) -> u16 {
    match outcome {
        Err(SendError::Refused { status }) => status,
        other => panic!("not refused: {other:?}"),
    }
}

#[tokio::test]
async fn a_report_arrives_and_decrypts_to_the_same_bytes() {
    let inbox = Running::start(Limits::default()).await;
    let packed = packed();
    let receipt = inbox.send(Client(1), &packed).await.expect("a receipt");
    let given: vhrd_report_inbox::Receipt =
        receipt.as_str().parse().expect("a receipt of the inbox");
    assert_eq!(given.as_str(), receipt.as_str());
    let opened = inbox.opened(&receipt);
    assert!(opened == packed.bytes(), "other bytes than were sent");
    assert_eq!(read(&opened).expect("it reads"), report());
    assert_eq!(inbox.stop().await, 1);
}

#[tokio::test]
async fn the_largest_report_of_the_format_is_the_largest_the_server_takes() {
    assert_eq!(u64::try_from(ZIPPED_BYTES_MAX), Ok(REPORT_LEN_MAX));
    let inbox = Running::start(Limits::default()).await;
    let largest = zip_of_len(ZIPPED_BYTES_MAX);
    let receipt = inbox.send(Client(1), &largest).await.expect("a receipt");
    assert!(inbox.opened(&receipt) == largest.bytes(), "other bytes");
    let outcome = inbox
        .send(Client(1), &zip_of_len(ZIPPED_BYTES_MAX + 1))
        .await;
    assert!(matches!(outcome, Err(SendError::TooLarge)), "{outcome:?}");
    assert_eq!(inbox.stop().await, 1);
}

#[tokio::test]
async fn what_is_no_zip_file_is_refused() {
    let inbox = Running::start(Limits::default()).await;
    let no_zip = Packed::unchecked(b"no zip".to_vec());
    assert_eq!(refused(inbox.send(Client(1), &no_zip).await), 400);
    assert_eq!(inbox.stop().await, 0);
}

#[tokio::test]
async fn too_many_reports_of_one_address_are_a_full_server() {
    let inbox = Running::start(Limits {
        address_hour: 2,
        ..Limits::default()
    })
    .await;
    let report = zip_of_len(100_000);
    for _ in 0..2 {
        inbox.send(Client(1), &report).await.expect("a receipt");
    }
    assert_eq!(full(inbox.send(Client(1), &report).await), 429);
    inbox.send(Client(2), &report).await.expect("a receipt");
    assert_eq!(inbox.stop().await, 3);
}

#[tokio::test]
async fn too_many_reports_in_a_day_are_a_full_server() {
    let inbox = Running::start(Limits {
        all_day: 1,
        ..Limits::default()
    })
    .await;
    inbox.send(Client(1), &packed()).await.expect("a receipt");
    assert_eq!(full(inbox.send(Client(2), &packed()).await), 503);
    assert_eq!(inbox.stop().await, 1);
}

#[tokio::test]
async fn an_inbox_without_room_is_a_full_server() {
    let inbox = Running::start(Limits {
        stored_len: 1 << 20,
        ..Limits::default()
    })
    .await;
    let outcome = inbox.send(Client(1), &zip_of_len(1 << 20)).await;
    assert_eq!(full(outcome), 507);
    assert_eq!(inbox.stop().await, 0);
}

#[tokio::test]
async fn a_wrong_path_or_a_front_that_names_nobody_is_refused() {
    let inbox = Running::start(Limits::default()).await;
    let client = Some([192, 0, 2, 1].into());
    for path in ["/", "/2/report", "/1/report/"] {
        let outcome = inbox.send_to(path, client, &packed()).await;
        assert_eq!(refused(outcome), 404, "{path}");
    }
    let outcome = inbox.send_to(PATH, None, &packed()).await;
    assert_eq!(refused(outcome), 500);
    assert_eq!(inbox.stop().await, 0);
}
