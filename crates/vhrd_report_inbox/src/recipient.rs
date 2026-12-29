//! The public key that every report is encrypted to.

use std::io::{self, Write};
use std::str::FromStr;
use std::{error, fmt};

use age::{EncryptError, Encryptor, pq, x25519};

/// The public key of the inbox's owner: classic (`age1...`) or post-quantum (`age1pq1...`).
#[derive(Clone)]
pub struct Recipient(Key);

#[derive(Clone)]
#[expect(
    deprecated,
    reason = "an owner with a classic key keeps using it; the README names the post-quantum one for a new key"
)]
enum Key {
    Classic(x25519::Recipient),
    PostQuantum(Box<pq::Recipient>),
}

/// Why a text is no recipient. It never holds the text: that may be a secret key pasted by mistake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecipientError {
    /// It is the secret half of a key pair.
    Secret,
    /// It is no public key of age.
    Malformed(&'static str),
}

impl FromStr for Recipient {
    type Err = RecipientError;

    fn from_str(text: &str) -> Result<Self, RecipientError> {
        if text.to_ascii_uppercase().contains("AGE-SECRET-KEY") {
            return Err(RecipientError::Secret);
        }
        if text.starts_with("age1pq1") {
            let key = text.parse().map_err(RecipientError::Malformed)?;
            return Ok(Self(Key::PostQuantum(Box::new(key))));
        }
        let key = text.parse().map_err(RecipientError::Malformed)?;
        Ok(Self(Key::Classic(key)))
    }
}

impl Recipient {
    /// Writes `plain` encrypted to `out` and gives `out` back.
    pub(crate) fn encrypt<W: Write>(&self, plain: &[u8], out: W) -> Result<W, EncryptError> {
        let key: &dyn age::Recipient = match &self.0 {
            Key::Classic(key) => key,
            Key::PostQuantum(key) => key.as_ref(),
        };
        let encryptor = Encryptor::with_recipients(std::iter::once(key))?;
        let write = |out| -> io::Result<W> {
            let mut writer = encryptor.wrap_output(out)?;
            writer.write_all(plain)?;
            writer.finish()
        };
        write(out).map_err(EncryptError::Io)
    }
}

impl fmt::Debug for Recipient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0 {
            Key::Classic(_) => "Recipient(classic)",
            Key::PostQuantum(_) => "Recipient(post-quantum)",
        })
    }
}

impl fmt::Display for RecipientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Secret => f.write_str(
                "this is a secret key, which must never be on the server: make a new pair and use its public half",
            ),
            Self::Malformed(why) => write!(f, "not a public key of age: {why}"),
        }
    }
}

impl error::Error for RecipientError {}
