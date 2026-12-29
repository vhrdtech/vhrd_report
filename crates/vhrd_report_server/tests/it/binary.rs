//! The program itself: started as it runs on a server, asked over its socket, collected as ssh does.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};

use tempfile::TempDir;

use crate::{Answer, post, stored, zip};

/// A running server, killed when dropped.
struct Server {
    scratch: TempDir,
    key: age::pq::Identity,
    child: Child,
    log: BufReader<std::process::ChildStderr>,
}

/// The program with no variables of this test's own.
fn program(settings: PathBuf) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vhrd_report_server"));
    command.env_clear().arg("--settings").arg(settings);
    command
}

impl Server {
    fn start() -> Self {
        let scratch = tempfile::tempdir().expect("a scratch folder");
        let key = age::pq::Identity::generate();
        fs::create_dir(scratch.path().join("reports")).expect("a folder");
        let settings = format!(
            "listen = 'unix:{}'\nfolder = '{}'\nrecipient = '{}'\n[limits]\naddress_hour = 2\nfree_mib = 0\n",
            Self::socket(&scratch).display(),
            scratch.path().join("reports").display(),
            key.to_public()
        );
        fs::write(scratch.path().join("settings.toml"), settings).expect("written");
        let (child, log) = Self::run(&scratch);
        Self {
            scratch,
            key,
            child,
            log,
        }
    }

    /// Starts the program and waits until it says that it is open.
    fn run(scratch: &TempDir) -> (Child, BufReader<std::process::ChildStderr>) {
        let mut child = program(scratch.path().join("settings.toml"))
            .arg("serve")
            .stderr(Stdio::piped())
            .spawn()
            .expect("it starts");
        let mut log = BufReader::new(child.stderr.take().expect("piped"));
        let mut line = String::new();
        log.read_line(&mut line).expect("a line");
        assert_eq!(line, "the inbox is open\n");
        (child, log)
    }

    /// Kills it with no chance to tidy up, and starts it again.
    fn crash(&mut self) {
        self.child.kill().expect("killed");
        self.child.wait().expect("ended");
        (self.child, self.log) = Self::run(&self.scratch);
    }

    fn socket(scratch: &TempDir) -> PathBuf {
        scratch.path().join("http.sock")
    }

    fn connect(&self) -> UnixStream {
        UnixStream::connect(Self::socket(&self.scratch)).expect("connected")
    }

    fn ask(&self, request: &[u8]) -> Answer {
        let mut stream = self.connect();
        stream.write_all(request).expect("sent");
        let mut answer = String::new();
        stream.read_to_string(&mut answer).expect("an answer");
        Answer(answer)
    }

    /// Runs the hand-out as sshd does for a key bound to it.
    fn collect(&self, command: Option<&str>) -> Output {
        let mut program = program(self.scratch.path().join("settings.toml"));
        if let Some(command) = command {
            program.env("SSH_ORIGINAL_COMMAND", command);
        }
        program.arg("hand-out").output().expect("it runs")
    }

    fn stored(&self) -> usize {
        stored(&self.scratch.path().join("reports"))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        drop(self.child.kill());
        drop(self.child.wait());
    }
}

#[test]
fn a_report_goes_in_and_comes_out_to_the_owner_alone() {
    let mut server = Server::start();
    let mode = fs::metadata(Server::socket(&server.scratch)).expect("a socket");
    assert_eq!(mode.permissions().mode() & 0o777, 0o660);
    let body = zip(300_000);
    let receipt = server.ask(&post("192.0.2.1", &body)).receipt();

    // a receipt was given, so even a crash loses nothing
    server.crash();

    let list = server.collect(Some("list"));
    assert_eq!(list.status.code(), Some(0));
    let list = String::from_utf8(list.stdout).expect("ASCII");
    let (head, line) = list.trim_end().split_once('\n').expect("two lines");
    assert_eq!(head, "vhrd_report 1 list 1 1");
    let words: Vec<&str> = line.split(' ').collect();
    let [listed, size, _hour, hash] = words[..] else {
        panic!("{line}");
    };
    assert_eq!(listed, receipt.as_str());

    let fetched = server.collect(Some(&format!("fetch {receipt}"))).stdout;
    let end = fetched
        .iter()
        .position(|byte| *byte == b'\n')
        .expect("a line");
    let (head, file) = fetched.split_at(end + 1);
    assert_eq!(head, format!("vhrd_report 1 report {line}\n").as_bytes());
    assert_eq!(file.len().to_string(), size);
    assert!(age::decrypt(&server.key, file).expect("it decrypts") == body);

    let wrong = server.collect(Some(&format!("confirm {receipt} {}", "0".repeat(64))));
    assert_eq!(wrong.status.code(), Some(4));
    assert_eq!(server.stored(), 1);
    let done = server.collect(Some(&format!("confirm {receipt} {hash}")));
    assert_eq!(done.status.code(), Some(0));
    assert_eq!(
        done.stdout,
        format!("vhrd_report 1 deleted {receipt}\n").as_bytes()
    );
    assert_eq!(server.stored(), 0);
}

#[test]
fn a_body_cut_by_a_crash_or_the_client_leaves_nothing() {
    let mut server = Server::start();
    let request = post("192.0.2.1", &zip(300_000));
    let mut stream = server.connect();
    stream.write_all(&request[..200_000]).expect("sent");
    server.crash();
    assert_eq!(server.stored(), 0);
    let mut stream = server.connect();
    stream.write_all(&request[..200_000]).expect("sent");
    stream.shutdown(std::net::Shutdown::Write).expect("closed");
    let mut answer = String::new();
    stream.read_to_string(&mut answer).expect("an answer");
    assert_eq!(Answer(answer).status(), 400);
    assert_eq!(server.stored(), 0);
}

#[test]
fn what_is_no_command_is_refused_and_runs_nothing() {
    let server = Server::start();
    let planted = server.scratch.path().join("planted");
    for command in [
        None,
        Some(String::new()),
        Some("list\nlist".into()),
        Some("fetch ../settings.toml".into()),
        Some(format!("fetch $(touch {})", planted.display())),
        Some(format!("list; touch {}", planted.display())),
        Some(format!("`touch {}`", planted.display())),
    ] {
        let output = server.collect(command.as_deref());
        assert_eq!(output.status.code(), Some(2), "{command:?}");
        assert_eq!(output.stdout, b"vhrd_report 1 refused command\n");
        assert_eq!(output.stderr, b"");
    }
    assert!(!planted.exists());
}

#[test]
fn more_connections_than_places_are_told_so() {
    let server = Server::start();
    // connections are accepted in the order they came, and each has its place from then on
    let _held: Vec<UnixStream> = (0..32).map(|_| server.connect()).collect();
    let mut stream = server.connect();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).expect("an answer");
    let answer = Answer(answer);
    assert_eq!(
        (answer.status(), answer.body()),
        (503, "the inbox is busy\n")
    );
}

#[test]
fn a_bad_recipient_stops_the_start() {
    let scratch = tempfile::tempdir().expect("a scratch folder");
    let path = scratch.path().join("settings.toml");
    for (key, why) in [
        ("age1nonsense", "not a public key"),
        ("", "not a public key"),
    ] {
        let settings = format!(
            "listen = 'unix:{0}/s'\nfolder = '{0}'\nrecipient = '{key}'",
            scratch.path().display()
        );
        fs::write(&path, settings).expect("written");
        for task in ["serve", "check"] {
            let output = program(path.clone()).arg(task).output().expect("it runs");
            assert_eq!(output.status.code(), Some(78));
            let error = String::from_utf8(output.stderr).expect("text");
            assert!(error.contains(why), "{error}");
        }
        assert!(!scratch.path().join("s").exists());
    }
}
