//! Every answer of docs/protocol.md.

use std::fs;

use vhrd_report_inbox::test_support::{FailingFiles, Failure};
use vhrd_report_inbox::{Limits, REPORT_LEN_MAX};

use crate::{Scratch, post, post_with, zip};

#[tokio::test]
async fn a_report_gets_a_receipt_and_decrypts_to_the_same_bytes() {
    let scratch = Scratch::new(Limits::default());
    let body = zip(REPORT_LEN_MAX as usize);
    let receipt = scratch.ask(&post("192.0.2.1", &body)).await.receipt();
    let stored = fs::read(scratch.folder.path().join(format!("{receipt}.age"))).expect("a file");
    assert!(age::decrypt(&scratch.key, &stored).expect("it decrypts") == body);
}

#[tokio::test]
async fn every_other_path_and_method_is_a_404() {
    let scratch = Scratch::new(Limits::default());
    for line in [
        "GET /1/report",
        "GET /",
        "PUT /1/report",
        "DELETE /1/report",
        "HEAD /1/report",
        "OPTIONS /1/report",
        "POST /",
        "POST /1/report/",
        "POST /1/report?a",
        "POST //1/report",
        "POST /1/../1/report",
        "POST /1/%72eport",
        "POST /2/report",
        "GET /1/report/A7CDEFGHJK",
    ] {
        let request = format!(
            "{line} HTTP/1.1\r\nHost: x\r\nX-Report-Address: 192.0.2.1\r\nContent-Length: 4\r\n\r\nPK\x03\x04"
        );
        let answer = scratch.ask(request.as_bytes()).await;
        assert_eq!(answer.status(), 404, "{line}: {answer:?}");
    }
    assert_eq!(scratch.stored(), 0);
}

#[tokio::test]
async fn a_request_without_one_client_address_is_refused() {
    let scratch = Scratch::new(Limits::default());
    for headers in [
        "",
        "X-Report-Address:\r\n",
        "X-Report-Address: unix:\r\n",
        "X-Report-Address: 192.0.2.1:80\r\n",
        "X-Report-Address: 192.0.2.1, 192.0.2.2\r\n",
        "X-Report-Address: 192.0.2.1\r\nX-Report-Address: 192.0.2.2\r\n",
        "X-Forwarded-For: 192.0.2.1\r\n",
    ] {
        let request = format!(
            "POST /1/report HTTP/1.1\r\nHost: x\r\n{headers}Content-Length: 4\r\n\r\nPK\x03\x04"
        );
        assert_eq!(
            scratch.ask(request.as_bytes()).await.status(),
            500,
            "{headers}"
        );
    }
    assert_eq!(scratch.stored(), 0);
    assert!(
        !scratch.log.text().contains("192."),
        "{}",
        scratch.log.text()
    );
}

#[tokio::test]
async fn the_length_is_checked_before_the_body() {
    let scratch = Scratch::new(Limits::default());
    let ask = async |length: &str| {
        let request = format!(
            "POST /1/report HTTP/1.1\r\nHost: x\r\nX-Report-Address: 192.0.2.1\r\nExpect: 100-continue\r\n{length}\r\n"
        );
        scratch.ask(request.as_bytes()).await.status()
    };
    assert_eq!(ask("Content-Length: 4194305\r\n").await, 413);
    assert_eq!(ask("Content-Length: 999999999999999\r\n").await, 413);
    assert_eq!(ask("").await, 411);
    assert_eq!(ask("Transfer-Encoding: chunked\r\n").await, 411);
    assert_eq!(ask("Content-Length: x\r\n").await, 400);
    assert_eq!(ask("Content-Length: -4\r\n").await, 400);
    assert_eq!(ask("Content-Length: 4\r\nContent-Length: 5\r\n").await, 400);
    assert_eq!(scratch.stored(), 0);
}

#[tokio::test]
async fn a_body_that_is_no_zip_or_is_cut_is_refused_and_not_counted() {
    let scratch = Scratch::new(Limits::default());
    for body in [&b""[..], b"PK", b"<html></html>", b"\x1f\x8b\x08\x00"] {
        let answer = scratch.ask(&post("192.0.2.1", body)).await;
        assert_eq!(answer.status(), 400, "{body:?}");
    }
    for _ in 0..5 {
        let mut request = post("192.0.2.1", &zip(100_000));
        request.truncate(50_000);
        assert_eq!(scratch.ask(&request).await.status(), 400);
    }
    assert_eq!(scratch.stored(), 0);
    for _ in 0..5 {
        scratch.ask(&post("192.0.2.1", &zip(9))).await.receipt();
    }
}

#[tokio::test]
async fn each_limit_has_its_status() {
    let scratch = Scratch::new(Limits {
        address_hour: 1,
        all_day: 2,
        ..Limits::default()
    });
    // larger than the pipe: the refusal comes through although the client sends all of it first
    let request = |address| post(address, &zip(1 << 20));
    scratch.ask(&request("192.0.2.1")).await.receipt();
    assert_eq!(scratch.ask(&request("192.0.2.1")).await.status(), 429);
    scratch.ask(&request("192.0.2.2")).await.receipt();
    assert_eq!(scratch.ask(&request("192.0.2.3")).await.status(), 503);

    let scratch = Scratch::new(Limits {
        stored_len: 1 << 20,
        ..Limits::default()
    });
    assert_eq!(scratch.ask(&request("192.0.2.1")).await.status(), 507);
}

#[tokio::test]
async fn a_full_disk_and_a_broken_one_are_told_apart() {
    for (failure, status) in [(Failure::Full, 507), (Failure::Dead, 500)] {
        let scratch = Scratch::on(Limits::default(), |disk| {
            Box::new(FailingFiles::new(disk, 2, failure))
        });
        let answer = scratch.ask(&post("192.0.2.1", &zip(100))).await;
        assert_eq!(answer.status(), status);
        let folder = scratch.folder.path().to_str().expect("text");
        assert!(
            !scratch.log.text().contains(folder),
            "{}",
            scratch.log.text()
        );
    }
}

#[tokio::test]
async fn a_web_page_sends_only_when_the_settings_name_it() {
    let scratch = Scratch::new(Limits::default());
    for origin in [
        "https://other.example",
        "https://app.example.other.example",
        "http://app.example",
        "https://app.example:8443",
        "null",
        "https://app.example\r\nOrigin: https://app.example",
    ] {
        let headers = format!("Origin: {origin}\r\n");
        let answer = scratch
            .ask(&post_with("192.0.2.1", &headers, &zip(9)))
            .await;
        assert_eq!(answer.status(), 403, "{origin}");
        assert_eq!(answer.header("access-control-allow-origin"), None);
        let preflight = format!("OPTIONS /1/report HTTP/1.1\r\nHost: x\r\n{headers}\r\n");
        assert_eq!(
            scratch.ask(preflight.as_bytes()).await.status(),
            404,
            "{origin}"
        );
    }
    assert_eq!(scratch.stored(), 0);

    let headers = "Origin: https://app.example\r\n";
    let preflight = format!(
        "OPTIONS /1/report HTTP/1.1\r\nHost: x\r\n{headers}Access-Control-Request-Method: POST\r\n\r\n"
    );
    let answer = scratch.ask(preflight.as_bytes()).await;
    assert_eq!(answer.status(), 204);
    assert_eq!(answer.header("access-control-allow-methods"), Some("POST"));
    assert_eq!(
        answer.header("access-control-allow-headers"),
        Some("content-type")
    );
    for (body, status) in [(zip(9), 201), (b"no".to_vec(), 400)] {
        let answer = scratch.ask(&post_with("192.0.2.1", headers, &body)).await;
        assert_eq!(answer.status(), status);
        assert_eq!(
            answer.header("access-control-allow-origin"),
            Some("https://app.example")
        );
    }
}

#[tokio::test]
async fn the_log_holds_counts_and_reasons_only() {
    let scratch = Scratch::new(Limits::default());
    let secret = b"PK\x03\x04a very private word";
    for _ in 0..7 {
        scratch
            .ask(&post_with(
                "192.0.2.77",
                "User-Agent: private-app\r\n",
                secret,
            ))
            .await;
    }
    scratch
        .ask(b"GET /private-path HTTP/1.1\r\nHost: private-host\r\n\r\n")
        .await;
    scratch.ask(b"private garbage\r\n\r\n").await;
    let log = scratch.log.text();
    // when a report came is in the hour's sums only
    assert_eq!(
        log,
        "too many reports from this address in an hour\nnot found\nconnection broken or malformed\n"
    );
}
