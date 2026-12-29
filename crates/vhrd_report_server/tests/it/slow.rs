//! Clients that stall, on a clock that jumps ahead whenever everybody waits.

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::time::{Instant, sleep};
use vhrd_report_inbox::Limits;

use crate::{Answer, Scratch, post, zip};

fn connect(scratch: &Scratch) -> DuplexStream {
    let (client, server) = tokio::io::duplex(1 << 20);
    let service = Arc::clone(&scratch.service);
    tokio::spawn(async move { service.connection(server).await });
    client
}

async fn answer(client: &mut DuplexStream) -> Answer {
    let mut answer = Vec::new();
    client.read_to_end(&mut answer).await.expect("an answer");
    Answer(String::from_utf8(answer).expect("text"))
}

#[tokio::test(start_paused = true)]
async fn a_body_that_stops_halfway_times_out_and_counts_for_nothing() {
    let scratch = Scratch::new(Limits {
        address_hour: 1,
        ..Limits::default()
    });
    let request = post("192.0.2.1", &zip(100_000));
    let mut client = connect(&scratch);
    client.write_all(&request[..50_000]).await.expect("sent");
    let start = Instant::now();
    assert_eq!(answer(&mut client).await.status(), 408);
    let waited = start.elapsed();
    // once for the body, once more for what may still come
    assert!(waited >= Duration::from_secs(20), "{waited:?}");
    assert!(waited <= Duration::from_secs(41), "{waited:?}");
    assert_eq!(scratch.stored(), 0);
    scratch.ask(&request).await.receipt();
}

#[tokio::test(start_paused = true)]
async fn a_body_in_drops_ends_after_five_minutes() {
    let scratch = Scratch::new(Limits::default());
    let request = post("192.0.2.1", &zip(100_000));
    let (mut reading, mut writing) = tokio::io::split(connect(&scratch));
    let start = Instant::now();
    tokio::spawn(async move {
        for byte in request.chunks(1) {
            if writing.write_all(byte).await.is_err() {
                return;
            }
            // under the 10 s for the whole head at first, then always just in time
            let head = start.elapsed() < Duration::from_secs(1);
            sleep(if head {
                Duration::from_millis(1)
            } else {
                Duration::from_secs(15)
            })
            .await;
        }
    });
    let mut text = Vec::new();
    reading.read_to_end(&mut text).await.expect("an answer");
    assert_eq!(Answer(String::from_utf8(text).expect("text")).status(), 408);
    assert!(
        start.elapsed() <= Duration::from_secs(6 * 60),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(scratch.stored(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_head_that_never_ends_is_cut_off() {
    let scratch = Scratch::new(Limits::default());
    for head in ["", "POST /1/report HTTP/1.1\r\nHost: x\r\n"] {
        let mut client = connect(&scratch);
        client.write_all(head.as_bytes()).await.expect("sent");
        let start = Instant::now();
        let mut rest = Vec::new();
        client.read_to_end(&mut rest).await.expect("closed");
        assert!(start.elapsed() <= Duration::from_secs(11), "{head:?}");
    }
    // a head of a size no client needs
    let mut client = connect(&scratch);
    let long = format!("GET / HTTP/1.1\r\nA: {}\r\n\r\n", "a".repeat(200_000));
    drop(client.write_all(long.as_bytes()).await);
    assert_eq!(answer(&mut client).await.status(), 431);
}

#[tokio::test(start_paused = true)]
async fn a_client_that_waits_for_the_go_ahead_hears_the_refusal_first() {
    let scratch = Scratch::new(Limits {
        address_hour: 1,
        ..Limits::default()
    });
    let head = "POST /1/report HTTP/1.1\r\nHost: x\r\nX-Report-Address: 192.0.2.1\r\nExpect: 100-continue\r\nContent-Length: 9\r\n\r\n";
    let mut client = connect(&scratch);
    client.write_all(head.as_bytes()).await.expect("sent");
    let mut go_ahead = [0; 25];
    client.read_exact(&mut go_ahead).await.expect("an answer");
    assert_eq!(&go_ahead, b"HTTP/1.1 100 Continue\r\n\r\n");
    client.write_all(&zip(9)).await.expect("sent");
    answer(&mut client).await.receipt();

    let mut client = connect(&scratch);
    client.write_all(head.as_bytes()).await.expect("sent");
    let start = Instant::now();
    assert_eq!(answer(&mut client).await.status(), 429);
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[tokio::test(start_paused = true)]
async fn a_client_has_four_requests_open_and_its_network_eight() {
    let scratch = Scratch::new(Limits::default());
    let mut held = Vec::new();
    // hosts of one /64 network are one client
    for host in 1..=4 {
        held.push(half_sent(&scratch, &format!("2001:db8:1:1::{host}")).await);
    }
    let report = zip(100);
    let ask = async |address: &str| scratch.ask(&post(address, &report)).await.status();
    assert_eq!(ask("2001:db8:1:1::5").await, 429);
    assert_eq!(ask("2001:db8:1:2::1").await, 201);
    for host in 1..=4 {
        held.push(half_sent(&scratch, &format!("2001:db8:1:2::{host}")).await);
    }
    assert_eq!(ask("2001:db8:1:3::1").await, 429);
    assert_eq!(ask("2001:db8:2:1::1").await, 201);
    assert_eq!(ask("192.0.2.1").await, 201);
    // the places are free again once the requests are over
    drop(held);
    sleep(Duration::from_secs(1)).await;
    assert_eq!(ask("2001:db8:1:1::5").await, 201);
    assert_eq!(ask("2001:db8:1:3::1").await, 201);
}

/// A client that sent the head and half of the body, once the server read them.
async fn half_sent(scratch: &Scratch, address: &str) -> DuplexStream {
    let request = post(address, &zip(1_000));
    let mut client = connect(scratch);
    client.write_all(&request[..600]).await.expect("sent");
    // the paused clock moves on only when the server waits for more
    sleep(Duration::from_millis(1)).await;
    client
}
