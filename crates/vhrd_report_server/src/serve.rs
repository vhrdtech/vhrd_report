//! The socket, the connections on it and the hourly work.

use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use std::{error, fmt, fs, io};

use listenfd::ListenFd;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, UnixListener, UnixStream};
use tokio::sync::Semaphore;
use tokio::time::{Instant, sleep, sleep_until, timeout};
use vhrd_report_inbox::Inbox;

use crate::{Journal, Listen, Service};

/// Requests at the same time. Each may hold a report of 4 MiB in memory.
const CONNECTIONS_MAX: u32 = 32;

/// How long the server waits after it could not accept a connection.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);

/// How long requests under way may take once the server is told to stop.
const STOP_WAIT: Duration = Duration::from_secs(10);

/// How long a client may take to receive that the server is busy.
const BUSY_WAIT: Duration = Duration::from_secs(1);

/// What the log says while late reports wait for their deletion.
const LATE: &str = "reports are far too old: they go in a day, unless the clock was wrong";

const HOUR: Duration = Duration::from_secs(60 * 60);

/// The owner and the group (the web server in front) connect.
const SOCKET_MODE: u32 = 0o660;

const BUSY: &[u8] = b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 18\r\nConnection: close\r\n\r\nthe inbox is busy\n";

/// An open socket that requests come in on.
#[derive(Debug)]
pub enum Listener {
    /// A socket in a folder.
    Unix(UnixListener),
    /// A port of the own computer.
    Tcp(TcpListener),
}

/// Why the server cannot listen.
#[derive(Debug)]
pub enum ServeError {
    /// systemd gave no socket.
    NoSocket,
    /// The socket cannot be opened.
    Io(io::Error),
}

trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<S: AsyncRead + AsyncWrite + Send + Unpin> Stream for S {}

impl Listener {
    /// Opens the socket that the settings name. Call it inside the runtime.
    pub async fn open(listen: &Listen) -> Result<Self, ServeError> {
        match listen {
            Listen::Systemd => {
                let mut given = ListenFd::from_env();
                let socket = given
                    .take_unix_listener(0)
                    .map_err(ServeError::Io)?
                    .ok_or(ServeError::NoSocket)?;
                socket.set_nonblocking(true).map_err(ServeError::Io)?;
                UnixListener::from_std(socket).map(Self::Unix)
            }
            Listen::Unix(path) => open_unix(path).await.map(Self::Unix),
            Listen::Loopback(address) => TcpListener::bind(address).await.map(Self::Tcp),
        }
        .map_err(ServeError::Io)
    }

    async fn accept(&self) -> io::Result<Box<dyn Stream>> {
        Ok(match self {
            Self::Unix(socket) => Box::new(socket.accept().await?.0),
            Self::Tcp(socket) => Box::new(socket.accept().await?.0),
        })
    }
}

/// Opens a socket at `path`, in the place of one that nobody listens on any more.
async fn open_unix(path: &Path) -> io::Result<UnixListener> {
    let left_over = fs::symlink_metadata(path).is_ok_and(|about| about.file_type().is_socket());
    if left_over && UnixStream::connect(path).await.is_err() {
        fs::remove_file(path)?;
    }
    let socket = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(SOCKET_MODE))?;
    Ok(socket)
}

/// Serves until `stop` ends, then lets the requests under way finish.
pub async fn serve(
    listener: Listener,
    service: Arc<Service>,
    inbox: Arc<Inbox>,
    journal: Arc<Journal>,
    stop: impl Future<Output = ()>,
) {
    let hourly = tokio::spawn(hourly(inbox, Arc::clone(&journal)));
    let places = Arc::new(Semaphore::new(
        usize::try_from(CONNECTIONS_MAX).expect("32 fits"),
    ));
    tokio::pin!(stop);
    loop {
        let stream = tokio::select! {
            () = &mut stop => break,
            stream = listener.accept() => stream,
        };
        let mut stream = match stream {
            Ok(stream) => stream,
            Err(e) => {
                journal.count_error("connection not accepted", &e);
                sleep(ACCEPT_PAUSE).await;
                continue;
            }
        };
        if let Ok(place) = Arc::clone(&places).try_acquire_owned() {
            let service = Arc::clone(&service);
            tokio::spawn(async move {
                service.connection(stream).await;
                drop(place);
            });
        } else {
            journal.count("refused, all connections are in use");
            // the few bytes fit into an empty socket, so this does not wait; a client that is gone is no matter
            drop(timeout(BUSY_WAIT, stream.write_all(BUSY)).await);
        }
    }
    drop(listener);
    hourly.abort();
    if timeout(STOP_WAIT, places.acquire_many(CONNECTIONS_MAX))
        .await
        .is_err()
    {
        journal.say("stopped with requests under way");
    }
    journal.sum_up();
}

/// Forgets addresses on time, deletes old reports and writes the sums.
async fn hourly(inbox: Arc<Inbox>, journal: Arc<Journal>) {
    // on a beat of its own: a sweep can fall on the moment a report is a day old, which would tell when it came
    let mut next_sums = Instant::now() + HOUR;
    loop {
        let swept = tokio::task::spawn_blocking({
            let inbox = Arc::clone(&inbox);
            move || inbox.sweep()
        })
        .await
        .expect("the work neither panics nor is cancelled");
        match swept {
            Ok(swept) => {
                if swept.expired > 0 {
                    journal.say(&format!(
                        "deleted {} reports that nobody took in time, {} are left",
                        swept.expired, swept.stored
                    ));
                }
                if swept.late > 0 {
                    journal.count(LATE);
                }
            }
            Err(e) => {
                journal.count_error("the folder could not be swept", &e);
                sleep(ACCEPT_PAUSE).await;
            }
        }
        while next_sums <= Instant::now() {
            next_sums += HOUR;
            journal.sum_up();
        }
        sleep_until(next_sums.min(Instant::now() + inbox.next_sweep())).await;
    }
}

impl fmt::Display for ServeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSocket => f.write_str("systemd gave no socket: start the .socket unit"),
            Self::Io(e) => write!(f, "the socket cannot be opened: {e}"),
        }
    }
}

impl error::Error for ServeError {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::NoSocket => None,
            Self::Io(e) => Some(e),
        }
    }
}
