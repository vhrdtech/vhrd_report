//! A real server over a scratch folder, and the sender's way to it.

use std::fs;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use tempfile::TempDir;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use vhrd_report::{Address, Packed, Receipt, SendError, Sender};
use vhrd_report_end_to_end::Front;
use vhrd_report_inbox::test_support::ManualClock;
use vhrd_report_inbox::{DiskFiles, Inbox, Limits};
use vhrd_report_server::{Journal, Listen, Listener, Service, Timings, serve};

/// The path that apps are given with the server's name.
pub const PATH: &str = "/1/report";

/// A client of the inbox, by the last number of its address.
#[derive(Debug, Clone, Copy)]
pub struct Client(pub u8);

/// The running server.
pub struct Running {
    folder: TempDir,
    key: age::pq::Identity,
    address: SocketAddr,
    stop: oneshot::Sender<()>,
    serving: JoinHandle<()>,
}

impl Running {
    pub async fn start(limits: Limits) -> Self {
        let folder = tempfile::tempdir().expect("a scratch folder");
        let key = age::pq::Identity::generate();
        let inbox = Inbox::open(
            Box::new(DiskFiles::open(folder.path()).expect("free")),
            Arc::new(ManualClock::new()),
            key.to_public().to_string().parse().expect("a key"),
            Limits {
                // whatever the disk of this computer has left
                free_len: 0,
                ..limits
            },
        );
        let inbox = Arc::new(inbox.expect("it opens"));
        let journal = Arc::new(Journal::new(Box::new(io::sink())));
        let service = Service::new(
            Arc::clone(&inbox),
            Vec::new(),
            Timings::default(),
            Arc::clone(&journal),
        );
        let any_port = Listen::Loopback((Ipv4Addr::LOCALHOST, 0).into());
        let listener = Listener::open(&any_port).await.expect("a port");
        let Listener::Tcp(socket) = &listener else {
            panic!("not a port: {listener:?}");
        };
        let address = socket.local_addr().expect("a port");
        let (stop, stopped) = oneshot::channel();
        let serving = tokio::spawn(serve(listener, Arc::new(service), inbox, journal, async {
            drop(stopped.await);
        }));
        Self {
            folder,
            key,
            address,
            stop,
            serving,
        }
    }

    /// Sends as an app does, and says what the app is told.
    pub async fn send(&self, client: Client, report: &Packed) -> Result<Receipt, SendError> {
        let address = IpAddr::from([192, 0, 2, client.0]);
        self.send_to(PATH, Some(address), report).await
    }

    pub async fn send_to(
        &self,
        path: &str,
        client: Option<IpAddr>,
        report: &Packed,
    ) -> Result<Receipt, SendError> {
        let front = Front::start(self.address, client).expect("a port");
        let address = format!("http://{}{path}", front.address());
        let address = Address::new(&address).expect("an address");
        let report = report.clone();
        tokio::task::spawn_blocking(move || Sender::default().send(&report, &address))
            .await
            .expect("no panic")
    }

    /// The stored report of `receipt`, decrypted with the owner's key.
    pub fn opened(&self, receipt: &Receipt) -> Vec<u8> {
        let file = self.folder.path().join(format!("{receipt}.age"));
        let stored = fs::read(file).expect("a stored report");
        age::decrypt(&self.key, &stored).expect("it decrypts")
    }

    /// Stops the server; gives how many reports it kept.
    pub async fn stop(self) -> usize {
        self.stop.send(()).expect("it still serves");
        self.serving.await.expect("it stops");
        fs::read_dir(self.folder.path())
            .expect("the folder")
            .filter(|file| {
                let name = file.as_ref().expect("a file").file_name();
                name.to_string_lossy().ends_with(".age")
            })
            .count()
    }
}
