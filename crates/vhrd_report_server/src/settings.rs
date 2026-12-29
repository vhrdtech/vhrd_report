//! The settings file.

use std::fs::File;
use std::io::{self, Read};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{error, fmt};

use serde::Deserialize;
use serde::de::{Deserializer, Error as _};
use vhrd_report_inbox::{Limits, Recipient};

/// Most bytes of a settings file.
const FILE_LEN_MAX: u64 = 64 << 10;

/// Most reports a day that can be set: each may leave an address in memory for a day.
const ALL_DAY_MAX: u32 = 100_000;

/// What the owner of an inbox sets. An unknown key is an error.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Where requests come in.
    pub listen: Listen,
    /// The folder of the encrypted reports.
    pub folder: PathBuf,
    /// The public key they are encrypted to.
    #[serde(deserialize_with = "recipient")]
    pub recipient: Recipient,
    /// Web pages that may send, as a browser names them: `https://app.example`.
    #[serde(default)]
    pub origins: Vec<Origin>,
    /// How much the inbox takes.
    #[serde(default)]
    pub limits: LimitSettings,
}

/// Where requests come in. Only a program on the same computer can reach any of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listen {
    /// The socket that systemd opened: `systemd`.
    Systemd,
    /// A socket in a folder: `unix:/run/inbox/http.sock`.
    Unix(PathBuf),
    /// A port of the own computer: `127.0.0.1:8470`.
    Loopback(SocketAddr),
}

/// A web page's scheme, host and port, as a browser writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin(String);

/// A number of days.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct Days(u16);

/// A number of MiB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct Mebibytes(u32);

impl Mebibytes {
    fn len(self) -> u64 {
        u64::from(self.0) << 20
    }
}

/// The limits as the file names them; one left out has its default.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LimitSettings {
    address_hour: Option<u32>,
    address_day: Option<u32>,
    network_day: Option<u32>,
    all_day: Option<u32>,
    #[serde(rename = "stored_mib")]
    stored: Option<Mebibytes>,
    #[serde(rename = "free_mib")]
    free: Option<Mebibytes>,
    #[serde(rename = "kept_days")]
    kept: Option<Days>,
}

/// Why the settings cannot be used. It names the line, never its text: that may hold a secret pasted by mistake.
#[derive(Debug)]
pub enum SettingsError {
    /// The file cannot be read.
    Io(io::Error),
    /// It is longer than any settings are.
    TooLong,
    /// It is not TOML, or a value is wrong.
    Malformed {
        /// The line, from 1.
        line: usize,
        /// What is wrong.
        why: String,
    },
    /// The folder is not an absolute path.
    RelativeFolder,
    /// More reports a day than can be counted.
    TooManyADay,
}

impl Settings {
    /// Reads and checks the file at `path`.
    pub fn read(path: &Path) -> Result<Self, SettingsError> {
        let mut text = String::new();
        let read = File::open(path)
            .and_then(|file| file.take(FILE_LEN_MAX + 1).read_to_string(&mut text))
            .map_err(SettingsError::Io)?;
        if u64::try_from(read).is_ok_and(|read| read > FILE_LEN_MAX) {
            return Err(SettingsError::TooLong);
        }
        Self::parse(&text)
    }

    /// Checks the text of a settings file.
    pub fn parse(text: &str) -> Result<Self, SettingsError> {
        let settings: Self = toml::from_str(text).map_err(|e| {
            let before = e.span().and_then(|span| text.get(..span.start));
            SettingsError::Malformed {
                line: before.map_or(1, |before| before.matches('\n').count() + 1),
                why: e.message().to_owned(),
            }
        })?;
        if !settings.folder.is_absolute() {
            return Err(SettingsError::RelativeFolder);
        }
        if settings.limits().all_day > ALL_DAY_MAX {
            return Err(SettingsError::TooManyADay);
        }
        Ok(settings)
    }

    /// The limits, with the defaults for those not set.
    pub fn limits(&self) -> Limits {
        let (set, default) = (&self.limits, Limits::default());
        Limits {
            address_hour: set.address_hour.unwrap_or(default.address_hour),
            address_day: set.address_day.unwrap_or(default.address_day),
            network_day: set.network_day.unwrap_or(default.network_day),
            all_day: set.all_day.unwrap_or(default.all_day),
            stored_len: set.stored.map_or(default.stored_len, Mebibytes::len),
            free_len: set.free.map_or(default.free_len, Mebibytes::len),
            kept: set.kept.map_or(default.kept, |days| {
                Duration::from_secs(u64::from(days.0) * 24 * 60 * 60)
            }),
        }
    }
}

fn recipient<'de, D: Deserializer<'de>>(from: D) -> Result<Recipient, D::Error> {
    String::deserialize(from)?.parse().map_err(D::Error::custom)
}

impl<'de> Deserialize<'de> for Listen {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let text = String::deserialize(from)?;
        if text == "systemd" {
            return Ok(Self::Systemd);
        }
        if let Some(path) = text.strip_prefix("unix:") {
            let path = PathBuf::from(path);
            return if path.is_absolute() {
                Ok(Self::Unix(path))
            } else {
                Err(D::Error::custom(
                    "listen: the socket's path is not absolute",
                ))
            };
        }
        match text.parse::<SocketAddr>() {
            Ok(address) if address.ip().is_loopback() => Ok(Self::Loopback(address)),
            Ok(_) => Err(D::Error::custom(
                "listen: only an address of the own computer, such as 127.0.0.1:8470",
            )),
            Err(_) => Err(D::Error::custom(
                "listen: not systemd, unix:/PATH or 127.0.0.1:PORT",
            )),
        }
    }
}

impl<'de> Deserialize<'de> for Origin {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let text = String::deserialize(from)?;
        let host = text
            .strip_prefix("https://")
            .or_else(|| text.strip_prefix("http://"));
        let plain = |byte: u8| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b".-:[]".contains(&byte)
        };
        if host.is_some_and(|host| !host.is_empty() && host.bytes().all(plain)) {
            Ok(Self(text))
        } else {
            Err(D::Error::custom(
                "origins: not scheme and host in lower case without a path, such as https://app.example",
            ))
        }
    }
}

impl Origin {
    /// Its text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "the settings cannot be read: {e}"),
            Self::TooLong => f.write_str("the settings file is longer than 64 KiB"),
            Self::Malformed { line, why } => write!(f, "settings, line {line}: {why}"),
            Self::RelativeFolder => f.write_str("settings: folder is not an absolute path"),
            Self::TooManyADay => {
                write!(f, "settings: limits.all_day is more than {ALL_DAY_MAX}")
            }
        }
    }
}

impl error::Error for SettingsError {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}
