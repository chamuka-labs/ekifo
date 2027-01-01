//! RFC 3339 UTC time text to microseconds.

const MICROS_PER_SECOND: i64 = 1_000_000;
const FRACTION_DIGITS: usize = 6;
const DAYS_PER_ERA: i64 = 146_097;
/// Days from 0000-03-01 to the Unix epoch.
const EPOCH_OFFSET: i64 = 719_468;

/// Reads `YYYY-MM-DDTHH:MM:SS[.fraction]Z`. Digits past the microsecond are dropped.
pub fn parse_utc_us(text: &str) -> Option<i64> {
    let (date, time) = text.strip_suffix('Z')?.split_once('T')?;
    let (time, fraction) = time.split_once('.').unwrap_or((time, "0"));
    let [year, month, day] = numbers(date, '-', [4, 2, 2])?;
    let [hour, minute, second] = numbers(time, ':', [2, 2, 2])?;
    let in_range = year >= 1970
        && (1..=12).contains(&month)
        && (1..=days_in_month(year, month)).contains(&day)
        && hour < 24
        && minute < 60
        && second < 60;
    if !in_range || fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let micros: String = fraction
        .chars()
        .chain("000000".chars())
        .take(FRACTION_DIGITS)
        .collect();
    let seconds = ((days_from_epoch(year, month, day) * 24 + hour) * 60 + minute) * 60 + second;
    Some(seconds * MICROS_PER_SECOND + micros.parse::<i64>().ok()?)
}

fn numbers(text: &str, separator: char, widths: [usize; 3]) -> Option<[i64; 3]> {
    let parts: Vec<&str> = text.split(separator).collect();
    let parts: [&str; 3] = parts.try_into().ok()?;
    let mut read = [0; 3];
    for (index, part) in parts.into_iter().enumerate() {
        if part.len() != widths[index] || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        read[index] = part.parse().ok()?;
    }
    Some(read)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    let is_leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    match month {
        2 if is_leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

// Counts years from March, so that the leap day is the last day of a year.
fn days_from_epoch(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year / 400;
    let year_of_era = year % 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * DAYS_PER_ERA + day_of_era - EPOCH_OFFSET
}

#[cfg(test)]
mod tests {
    use super::parse_utc_us;

    #[test]
    fn utc_text_becomes_microseconds() {
        for (text, expected) in [
            ("1970-01-01T00:00:00Z", 0),
            ("2000-02-29T12:00:00.5Z", 951_825_600_500_000),
            ("2030-03-17T17:46:40Z", 1_900_000_000_000_000),
            ("2030-03-17T17:46:40.1234567Z", 1_900_000_000_123_456),
        ] {
            assert_eq!(parse_utc_us(text), Some(expected), "{text}");
        }
        for text in [
            "2030-03-17T17:46:40+01:00",
            "2030-02-29T00:00:00Z",
            "2030-3-17T17:46:40Z",
            "2030-03-17T24:00:00Z",
            "2030-03-17",
            "2030-03-17T17:46:40.Z",
        ] {
            assert_eq!(parse_utc_us(text), None, "{text}");
        }
    }
}
