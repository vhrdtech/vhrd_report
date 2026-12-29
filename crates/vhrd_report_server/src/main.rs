//! A private inbox for bug reports: `serve` takes them, `hand-out` gives them to their owner over ssh.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "the program's one place that prints"
)]

use std::error::Error;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, Subcommand};
use tokio::signal::unix::{SignalKind, signal};
use vhrd_report_inbox::{DiskFiles, HandOut, Inbox, Refused, SystemClock};
use vhrd_report_server::{Journal, Listener, Service, Settings, SettingsError, Timings, serve};

/// The exit code that tells systemd not to try again: only a person can mend the settings.
const BAD_SETTINGS: u8 = 78;

/// Threads that wait for the disk; the unit's TasksMax leaves room for them.
const DISK_THREADS_MAX: usize = 16;

/// A private inbox for bug reports
#[derive(Parser)]
#[command(version = vc_build::version!(), after_long_help = "\
Examples:
  vhrd_report_server serve                              take reports, as the systemd unit does
  vhrd_report_server --settings ./settings.toml check   check a file before it is used")]
struct Arguments {
    /// The settings file
    #[arg(
        long,
        global = true,
        value_name = "FILE",
        default_value = "/etc/vhrd_report/settings.toml"
    )]
    settings: PathBuf,
    #[command(subcommand)]
    task: Task,
}

#[derive(Subcommand)]
enum Task {
    /// Take reports over HTTP until told to stop
    #[command(after_long_help = "\
Examples:
  vhrd_report_server serve
  vhrd_report_server --settings ./settings.toml serve")]
    Serve,
    /// Check the settings and say what they mean
    #[command(after_long_help = "\
Examples:
  vhrd_report_server check
  vhrd_report_server --settings ./settings.toml check")]
    Check,
    /// Answer one request of the owner's collector, named by `SSH_ORIGINAL_COMMAND`
    #[command(after_long_help = "\
Examples:
  SSH_ORIGINAL_COMMAND=list vhrd_report_server hand-out
  command=\"/usr/local/bin/vhrd_report_server hand-out\",restrict ssh-ed25519 AAAA...   in authorized_keys")]
    HandOut,
}

fn main() -> ExitCode {
    let arguments = Arguments::parse();
    let done = match arguments.task {
        Task::Serve => run_server(&arguments.settings),
        Task::Check => check(&arguments.settings),
        Task::HandOut => return hand_out(&arguments.settings),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            if e.is::<SettingsError>() {
                ExitCode::from(BAD_SETTINGS)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

fn check(settings: &std::path::Path) -> Result<(), Box<dyn Error>> {
    let settings = Settings::read(settings)?;
    println!("listen: {:?}", settings.listen);
    println!("folder: {}", settings.folder.display());
    println!("recipient: {:?}", settings.recipient);
    println!("{:?}", settings.limits());
    println!("web pages that may send: {}", settings.origins.len());
    Ok(())
}

fn run_server(settings: &std::path::Path) -> Result<(), Box<dyn Error>> {
    let settings = Settings::read(settings)?;
    let inbox = Arc::new(Inbox::open(
        Box::new(DiskFiles::open(&settings.folder)?),
        Arc::new(SystemClock::new()),
        settings.recipient.clone(),
        settings.limits(),
    )?);
    let journal = Arc::new(Journal::new(Box::new(io::stderr())));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(DISK_THREADS_MAX)
        .build()?;
    runtime.block_on(async {
        let listener = Listener::open(&settings.listen).await?;
        let mut terminate = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        let service = Arc::new(Service::new(
            Arc::clone(&inbox),
            settings.origins,
            Timings::default(),
            Arc::clone(&journal),
        ));
        journal.say("the inbox is open");
        serve(listener, service, inbox, journal, async {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = interrupt.recv() => {}
            }
        })
        .await;
        Ok(())
    })
}

/// Without a request, as in a login without a command, the answer is that there is none.
fn hand_out(settings: &std::path::Path) -> ExitCode {
    let folder = match Settings::read(settings) {
        Ok(settings) => settings.folder,
        Err(e) => {
            eprintln!("{e}");
            println!("vhrd_report 1 refused {}", Refused::Storage);
            return ExitCode::from(Refused::Storage.exit_code());
        }
    };
    let command = std::env::var_os("SSH_ORIGINAL_COMMAND").unwrap_or_default();
    match HandOut::new(folder).answer(command.as_bytes(), &mut io::stdout().lock()) {
        Ok(answer) => {
            for e in answer.trouble {
                eprintln!("the folder of the reports: {e}");
            }
            answer.refused.map_or(ExitCode::SUCCESS, |refused| {
                ExitCode::from(refused.exit_code())
            })
        }
        Err(e) => {
            eprintln!("the caller is gone: {e}");
            ExitCode::FAILURE
        }
    }
}
