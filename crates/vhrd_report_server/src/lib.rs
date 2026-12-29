//! The HTTP side of a private inbox for bug reports, and the settings of both sides.
//!
//! The binary is a thin shell around this crate. What happens to a report is in `vhrd_report_inbox`.

mod http;
mod journal;
mod open;
mod serve;
mod settings;

pub use http::{Service, Timings};
pub use journal::Journal;
pub use serve::{Listener, ServeError, serve};
pub use settings::{Days, Listen, Mebibytes, Origin, Settings, SettingsError};
