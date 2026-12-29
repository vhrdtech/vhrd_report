//! Reports written, read back, attacked, saved and sent.
#![expect(
    clippy::disallowed_methods,
    reason = "native tests: files in a temporary folder and a server on threads"
)]

mod format;
mod hostile;
mod old_files;
mod saving;
mod seeds;
#[cfg(feature = "send")]
mod sending;
#[cfg(feature = "send")]
mod server;
mod zips;
