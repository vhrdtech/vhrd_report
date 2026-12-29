//! The number a sender gets.

use std::str::FromStr;
use std::{error, fmt};

/// Letters and digits, none of which looks like another.
const ALPHABET: &[u8; 24] = b"34679ACDEFGHJKMNPQRTVWXY";

/// Characters of a receipt.
const LENGTH: usize = 10;

/// Random bytes below this give every character the same chance.
const FAIR: u8 = 240;
const _: () = assert!(
    (FAIR as usize).is_multiple_of(ALPHABET.len()),
    "a multiple of the alphabet"
);

/// The number of a report: 10 random letters and digits that do not look alike. It opens nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Receipt([u8; LENGTH]);

/// The text is no receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotAReceipt;

impl Receipt {
    /// A new one, from the random numbers of the kernel.
    pub fn random() -> Result<Self, getrandom::Error> {
        let mut receipt = [0; LENGTH];
        let mut filled = 0;
        while filled < LENGTH {
            let mut random = [0; 2 * LENGTH];
            getrandom::fill(&mut random)?;
            let fair = random.into_iter().filter(|byte| *byte < FAIR);
            for (place, byte) in receipt.iter_mut().skip(filled).zip(fair) {
                *place = ALPHABET[usize::from(byte) % ALPHABET.len()];
                filled += 1;
            }
        }
        Ok(Self(receipt))
    }

    /// Its text.
    pub fn as_str(&self) -> &str {
        str::from_utf8(&self.0).expect("the alphabet is ASCII")
    }

    /// Reads exactly 10 characters of the alphabet.
    pub(crate) fn parse(text: &[u8]) -> Option<Self> {
        let receipt: [u8; LENGTH] = text.try_into().ok()?;
        receipt
            .iter()
            .all(|byte| ALPHABET.contains(byte))
            .then_some(Self(receipt))
    }
}

impl FromStr for Receipt {
    type Err = NotAReceipt;

    fn from_str(text: &str) -> Result<Self, NotAReceipt> {
        Self::parse(text.as_bytes()).ok_or(NotAReceipt)
    }
}

impl fmt::Display for Receipt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Display for NotAReceipt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a receipt")
    }
}

impl error::Error for NotAReceipt {}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{ALPHABET, Receipt};

    #[test]
    fn a_receipt_is_ten_characters_that_do_not_look_alike() {
        let mut used = HashSet::new();
        for _ in 0..1_000 {
            let receipt = Receipt::random().expect("random numbers");
            assert_eq!(receipt.as_str().len(), 10);
            assert_eq!(receipt.as_str().parse(), Ok(receipt));
            used.extend(receipt.0);
        }
        assert_eq!(used, ALPHABET.iter().copied().collect::<HashSet<u8>>());
        for pair in ["0O", "1I", "1L", "2Z", "5S", "8B", "UV"] {
            let both = pair.bytes().filter(|byte| ALPHABET.contains(byte)).count();
            assert!(both < 2, "{pair}");
        }
    }
}
