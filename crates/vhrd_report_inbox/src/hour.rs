//! The hour of arrival: all that is kept about when a report came.

use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SECONDS_IN_HOUR: u64 = 60 * 60;

/// An hour in UTC, written `2026-12-29T18Z`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Hour(u64);

impl Hour {
    /// The hour that `time` lies in; a time before 1970 counts as the first hour of it.
    pub(crate) fn of(time: SystemTime) -> Self {
        let since = time.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);
        Self(since.as_secs() / SECONDS_IN_HOUR)
    }

    /// Its first moment.
    pub(crate) fn start(self) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(self.0 * SECONDS_IN_HOUR)
    }
}

impl fmt::Display for Hour {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (year, month, day) = date(self.0 / 24);
        write!(f, "{year:04}-{month:02}-{day:02}T{:02}Z", self.0 % 24)
    }
}

/// Year, month and day of a day counted from 1 January 1970, in years that start on 1 March so that a leap day is last.
fn date(day: u64) -> (u64, u64, u64) {
    const DAYS_TO_1970: u64 = 719_468;
    const DAYS_IN_ERA: u64 = 146_097;
    let day = day + DAYS_TO_1970;
    let (era, day) = (day / DAYS_IN_ERA, day % DAYS_IN_ERA);
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let (month, next) = if month < 10 {
        (month + 3, 0)
    } else {
        (month - 9, 1)
    };
    (era * 400 + year + next, month, day)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use super::Hour;

    #[test]
    fn an_hour_reads_as_its_date_in_utc() {
        for (seconds, text) in [
            (0, "1970-01-01T00Z"),
            (951_782_400, "2000-02-29T00Z"),
            (951_868_799, "2000-02-29T23Z"),
            (951_868_800, "2000-03-01T00Z"),
            (1_798_570_799, "2026-12-29T18Z"),
            (1_798_761_600, "2027-01-01T00Z"),
            (4_107_542_400, "2100-03-01T00Z"),
        ] {
            let hour = Hour::of(UNIX_EPOCH + Duration::from_secs(seconds));
            assert_eq!(hour.to_string(), text, "{seconds}");
        }
    }
}
