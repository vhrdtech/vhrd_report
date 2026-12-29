//! One request, one answer. docs/protocol.md says which.

use std::io;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use http_body_util::{BodyExt, Full};
use hyper::body::{Body, Bytes, Incoming};
use hyper::header::{
    ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS, ACCESS_CONTROL_ALLOW_ORIGIN,
    ACCESS_CONTROL_MAX_AGE, CONTENT_LENGTH, CONTENT_TYPE, EXPECT, HeaderMap, HeaderValue, ORIGIN,
    VARY,
};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::{Instant, timeout, timeout_at};
use vhrd_report_inbox::{
    Address, Inbox, KeepError, Place, REPORT_LEN_MAX, Receipt, Refusal, Report, ReportLength,
};

use crate::open::{OpenRequest, OpenRequests};
use crate::{Journal, Origin};

/// The only path there is.
const PATH: &str = "/1/report";

/// The one header the server believes about the client's address. The web server in front sets it.
const ADDRESS_HEADER: &str = "x-report-address";

/// How much hyper reads at once; also the most of a request's head.
const READ_BUFFER_LEN: usize = 64 << 10;

/// Most header lines of a request.
const HEADERS_MAX: usize = 64;

/// How long a client may take.
#[derive(Debug, Clone, Copy)]
pub struct Timings {
    /// For the request's head.
    pub head: Duration,
    /// Between two pieces of the body.
    pub silence: Duration,
    /// For the whole body.
    pub body: Duration,
    /// For the connection as a whole, the disk included.
    pub connection: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            head: Duration::from_secs(10),
            silence: Duration::from_secs(20),
            body: Duration::from_secs(5 * 60),
            connection: Duration::from_secs(6 * 60),
        }
    }
}

/// Answers the requests of any number of connections.
pub struct Service {
    inbox: Arc<Inbox>,
    origins: Vec<Origin>,
    timings: Timings,
    journal: Arc<Journal>,
    open: Arc<OpenRequests>,
}

/// Every way a request can end without a receipt.
#[derive(Debug)]
enum Failed {
    /// Another path or method.
    NotFound,
    /// A web page that is not in the settings.
    Origin,
    /// The web server in front names no client, or more than one.
    NoAddress,
    /// The client has enough requests open.
    ManyAtOnce,
    NoLength,
    TooLarge,
    /// The body ended early or is malformed.
    Cut,
    TooSlow,
    NotAZip,
    Limit(Refusal),
    Keep(KeepError),
    /// The folder cannot be read.
    Folder(io::Error),
}

impl Service {
    /// A service that puts reports into `inbox`.
    pub fn new(
        inbox: Arc<Inbox>,
        origins: Vec<Origin>,
        timings: Timings,
        journal: Arc<Journal>,
    ) -> Self {
        Self {
            inbox,
            origins,
            timings,
            journal,
            open: Arc::default(),
        }
    }

    /// Reads one request from `stream`, answers it and closes.
    pub async fn connection(&self, stream: impl AsyncRead + AsyncWrite + Unpin) {
        let answer = service_fn(async |request| Ok::<_, hyper::Error>(self.answer(request).await));
        let connection = http1::Builder::new()
            .timer(TokioTimer::new())
            .header_read_timeout(self.timings.head)
            .keep_alive(false)
            // a client may end its side once the request is out
            .half_close(true)
            .max_buf_size(READ_BUFFER_LEN)
            .max_headers(HEADERS_MAX)
            .serve_connection(TokioIo::new(stream), answer);
        match timeout(self.timings.connection, connection).await {
            Ok(Ok(())) => {}
            // hyper answers a malformed head by itself; its error can quote the request, so it is only counted
            Ok(Err(_)) => self.journal.count("connection broken or malformed"),
            Err(_) => self.journal.count("connection over its time"),
        }
    }

    async fn answer(&self, mut request: Request<Incoming>) -> Response<Full<Bytes>> {
        let origin = self.allowed_origin(request.headers());
        let mut response = if request.method() == Method::OPTIONS
            && is_report_path(&request)
            && origin.is_some()
        {
            preflight()
        } else {
            // counts until the answer is ready, a skipped body included
            let mut open = None;
            match self.take(&mut request, &mut open).await {
                Ok(receipt) => {
                    self.journal.count_untimed("taken");
                    text(StatusCode::CREATED, format!("{receipt}\n"))
                }
                Err(failed) => {
                    self.note(&failed);
                    if !matches!(failed, Failed::ManyAtOnce) {
                        self.skip_body(request).await;
                    }
                    text(failed.status(), format!("{}\n", failed.reason()))
                }
            }
        };
        if let Some(origin) = origin {
            let headers = response.headers_mut();
            headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, origin);
            headers.insert(VARY, HeaderValue::from_static("Origin"));
        }
        response
    }

    /// Keeps the report. The request counts as open in `open` once its client is known.
    async fn take(
        &self,
        request: &mut Request<Incoming>,
        open: &mut Option<OpenRequest>,
    ) -> Result<Receipt, Failed> {
        if request.method() != Method::POST || !is_report_path(request) {
            return Err(Failed::NotFound);
        }
        let headers = request.headers();
        let address = address(headers).ok_or(Failed::NoAddress)?;
        *open = Some(self.open.enter(address).ok_or(Failed::ManyAtOnce)?);
        if headers.contains_key(ORIGIN) && self.allowed_origin(headers).is_none() {
            return Err(Failed::Origin);
        }
        let length = headers
            .get(CONTENT_LENGTH)
            .and_then(|_| request.body().size_hint().exact())
            .ok_or(Failed::NoLength)?;
        let length = ReportLength::new(length).map_err(|_too_long| Failed::TooLarge)?;

        let inbox = Arc::clone(&self.inbox);
        let place: Place = blocking(move || inbox.admit(address, length))
            .await
            .map_err(Failed::Folder)?
            .map_err(Failed::Limit)?;
        let body = self.read_body(request.body_mut(), length).await?;
        let report = Report::new(body).map_err(|_not_a_zip| Failed::NotAZip)?;
        blocking(move || place.keep(&report))
            .await
            .map_err(Failed::Keep)
    }

    /// The whole body, which stays in memory. hyper ends it at the announced length.
    async fn read_body(
        &self,
        body: &mut Incoming,
        length: ReportLength,
    ) -> Result<Vec<u8>, Failed> {
        let end = Instant::now() + self.timings.body;
        let mut report = Vec::with_capacity(length.get());
        loop {
            let pause = Instant::now() + self.timings.silence;
            let frame = timeout_at(pause.min(end), body.frame())
                .await
                .map_err(|_elapsed| Failed::TooSlow)?;
            match frame {
                None => return Ok(report),
                Some(Ok(frame)) => {
                    if let Some(data) = frame.data_ref() {
                        report.extend_from_slice(data);
                    }
                }
                // the error can quote what came, so it goes no further
                Some(Err(_)) => return Err(Failed::Cut),
            }
        }
    }

    /// Reads what is left of a refused body, up to a report's length: a web server that is still sending when the
    /// connection closes would answer the client with an error of its own. A client that waits for `100 Continue` has
    /// sent nothing.
    async fn skip_body(&self, request: Request<Incoming>) {
        if request.headers().contains_key(EXPECT) {
            return;
        }
        let end = Instant::now() + self.timings.silence;
        let mut body = request.into_body();
        let mut left = REPORT_LEN_MAX;
        while let Ok(Some(Ok(frame))) = timeout_at(end, body.frame()).await {
            let len = frame.data_ref().map_or(0, Bytes::len);
            let Some(rest) = u64::try_from(len)
                .ok()
                .and_then(|len| left.checked_sub(len))
            else {
                return;
            };
            left = rest;
        }
    }

    /// The request's `Origin`, if the settings list it.
    fn allowed_origin(&self, headers: &HeaderMap) -> Option<HeaderValue> {
        let origin = only(headers, ORIGIN.as_str())?;
        self.origins
            .iter()
            .any(|allowed| allowed.as_str().as_bytes() == origin.as_bytes())
            .then(|| origin.clone())
    }

    fn note(&self, failed: &Failed) {
        let reason = failed.reason();
        match failed {
            Failed::Keep(e) => self.journal.count_error(reason, e),
            Failed::Folder(e) => self.journal.count_error(reason, e),
            _ => self.journal.count(reason),
        }
    }
}

impl Failed {
    fn status(&self) -> StatusCode {
        match self {
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Origin => StatusCode::FORBIDDEN,
            Self::NoLength => StatusCode::LENGTH_REQUIRED,
            Self::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::Cut | Self::NotAZip => StatusCode::BAD_REQUEST,
            Self::TooSlow => StatusCode::REQUEST_TIMEOUT,
            Self::ManyAtOnce
            | Self::Limit(Refusal::AddressHour | Refusal::AddressDay | Refusal::NetworkDay) => {
                StatusCode::TOO_MANY_REQUESTS
            }
            Self::Limit(Refusal::AllDay) => StatusCode::SERVICE_UNAVAILABLE,
            Self::Limit(Refusal::Full | Refusal::DiskLow) | Self::Keep(KeepError::DiskFull(_)) => {
                StatusCode::INSUFFICIENT_STORAGE
            }
            Self::NoAddress | Self::Keep(_) | Self::Folder(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// The same words for the sender and for the log.
    fn reason(&self) -> &'static str {
        match self {
            Self::NotFound => "not found",
            Self::Origin => "this web page may not send reports",
            Self::NoAddress => "the web server in front does not name the client's address",
            Self::ManyAtOnce => "too many requests at once from this address",
            Self::NoLength => "the request has no Content-Length",
            Self::TooLarge => "the report is larger than 4 MiB",
            Self::Cut => "the body is malformed or ended early",
            Self::TooSlow => "the body took too long",
            Self::NotAZip => "the body is not a zip file",
            Self::Limit(refusal) => refusal.reason(),
            Self::Keep(KeepError::DiskFull(_)) => "the disk is full",
            Self::Keep(_) => "the report could not be stored",
            Self::Folder(_) => "the folder of the reports cannot be read",
        }
    }
}

fn is_report_path(request: &Request<Incoming>) -> bool {
    request.uri().path() == PATH && request.uri().query().is_none()
}

/// The value of a header that is there exactly once.
fn only<'h>(headers: &'h HeaderMap, name: &str) -> Option<&'h HeaderValue> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?;
    values.next().is_none().then_some(value)
}

/// Whom the web server in front names as the client.
fn address(headers: &HeaderMap) -> Option<Address> {
    let address: IpAddr = only(headers, ADDRESS_HEADER)?.to_str().ok()?.parse().ok()?;
    Some(address.into())
}

fn text(status: StatusCode, text: String) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(Bytes::from(text)));
    *response.status_mut() = status;
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    response
}

/// Tells a browser that the page may send.
fn preflight() -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(Bytes::new()));
    *response.status_mut() = StatusCode::NO_CONTENT;
    let headers = response.headers_mut();
    headers.insert(
        ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("POST"),
    );
    headers.insert(
        ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("content-type"),
    );
    headers.insert(ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("3600"));
    response
}

/// Runs work that waits for the disk beside the connections.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(work)
        .await
        .expect("the work neither panics nor is cancelled")
}
