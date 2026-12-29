//! The server as an app meets it: over a port, with the HTTP client and the rules of the apps' sender.

use std::io::Read;
use std::sync::Arc;

use tokio::sync::oneshot;
use ureq::Agent;
use ureq::http::Response;
use vhrd_report_inbox::Limits;
use vhrd_report_server::{Journal, Listen, Listener, serve};

use crate::{Scratch, zip};

/// The rules by which an app reads an answer, those of the `Sender` of `ve_report` in vhrd_egui.
#[derive(Debug, PartialEq, Eq)]
enum Sent {
    Receipt(String),
    Redirected,
    TooLarge,
    Full,
    Refused,
    NoReceipt,
}

fn read_as_an_app(mut response: Response<ureq::Body>) -> Sent {
    match response.status().as_u16() {
        200..=299 => {}
        300..=399 => return Sent::Redirected,
        413 => return Sent::TooLarge,
        429 | 503 | 507 => return Sent::Full,
        _ => return Sent::Refused,
    }
    let mut answer = Vec::new();
    let body = response.body_mut().as_reader();
    body.take(13).read_to_end(&mut answer).expect("a body");
    let answer = str::from_utf8(&answer).expect("text");
    let number = answer.strip_suffix('\n').unwrap_or(answer);
    let number = number.strip_suffix('\r').unwrap_or(number);
    if number.len() == 10 && number.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        Sent::Receipt(number.to_owned())
    } else {
        Sent::NoReceipt
    }
}

fn send(address: &str, body: &[u8]) -> Sent {
    let config = Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .max_idle_connections(0)
        .user_agent("")
        .accept("")
        .proxy(None);
    let response = config
        .build()
        .new_agent()
        .post(address)
        .content_type("application/zip")
        .header("Expect", "100-continue")
        // what the web server in front adds
        .header("X-Report-Address", "192.0.2.1")
        .send(body)
        .expect("an answer");
    read_as_an_app(response)
}

#[tokio::test]
async fn an_app_reads_every_answer_as_it_is_meant() {
    let scratch = Scratch::new(Limits {
        address_hour: 2,
        ..Limits::default()
    });
    let any_port = Listen::Loopback("127.0.0.1:0".parse().expect("an address"));
    let listener = Listener::open(&any_port).await.expect("a port");
    let Listener::Tcp(socket) = &listener else {
        panic!("not a port: {listener:?}");
    };
    let address = format!("http://{}/1/report", socket.local_addr().expect("a port"));
    let (stop, stopped) = oneshot::channel();
    let serving = tokio::spawn(serve(
        listener,
        Arc::clone(&scratch.service),
        Arc::clone(&scratch.inbox),
        Arc::new(Journal::new(Box::new(scratch.log.clone()))),
        async { drop(stopped.await) },
    ));
    let asked = tokio::task::spawn_blocking(move || {
        assert_eq!(send(&address, b"no zip"), Sent::Refused);
        assert_eq!(send(&address, &zip((4 << 20) + 1)), Sent::TooLarge);
        for _ in 0..2 {
            let sent = send(&address, &zip(100_000));
            assert!(matches!(sent, Sent::Receipt(_)), "{sent:?}");
        }
        assert_eq!(send(&address, &zip(100_000)), Sent::Full);
    });
    asked.await.expect("every answer as meant");
    assert_eq!(scratch.stored(), 2);
    stop.send(()).expect("it still serves");
    serving.await.expect("it stops");
}
