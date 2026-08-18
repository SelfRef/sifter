use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime};

/// Minimum year accepted when parsing dates out of file names. Stricter
/// than the metadata bound: digit runs in names are far noisier.
const MIN_FILENAME_YEAR: i32 = 1990;

/// A run of consecutive ASCII digits in the stem, plus the single
/// character (if any) separating it from the previous run.
#[derive(Debug)]
struct Run<'a> {
    digits: &'a str,
    /// True when exactly one non-digit character sits between the previous
    /// run and this one (e.g. the '-' in "2023-01").
    tight_sep: bool,
}

/// Parse a capture date from a file-name stem. Recognized shapes, leftmost
/// match wins:
///   IMG_20230101_120000, VID20230101120000, PXL_20230101_120000123
///   IMG-20230101-WA0012 (date only), Screenshot_20230101-120000
///   signal-2023-01-01-12-00-00, 2023-01-01 12.00.00, 2023-01-01
///   1672531200000 (Unix millis), 1672531200 (Unix seconds)
pub fn date_from_filename(stem: &str, current_year: i32) -> Option<NaiveDateTime> {
    let runs = digit_runs(stem);
    for (i, run) in runs.iter().enumerate() {
        let len = run.digits.len();

        // Contiguous YYYYMMDDHHMMSS.
        if len >= 14 {
            if let Some(date) = parse_ymd8(&run.digits[..8], current_year) {
                if let Some(time) = parse_hms6(&run.digits[8..14]) {
                    return Some(date.and_time(time));
                }
                return Some(date.and_time(NaiveTime::MIN));
            }
        }

        // Unix timestamps: millis (13 digits) or seconds (10 digits).
        if len == 13 || len == 10 {
            if let Some(dt) = parse_unix(run.digits, current_year) {
                return Some(dt);
            }
        }

        // YYYYMMDD, optionally followed by an HHMMSS-ish run.
        if (8..14).contains(&len) {
            if let Some(date) = parse_ymd8(&run.digits[..8], current_year) {
                // PXL_20230101_120000123: time glued into the next run.
                if let Some(next) = runs.get(i + 1) {
                    if next.tight_sep && next.digits.len() >= 6 {
                        if let Some(time) = parse_hms6(&next.digits[..6]) {
                            return Some(date.and_time(time));
                        }
                    }
                    // signal-style tail: -12-00-00
                    if let Some(time) = parse_split_time(&runs[i + 1..]) {
                        return Some(date.and_time(time));
                    }
                }
                return Some(date.and_time(NaiveTime::MIN));
            }
        }

        // YYYY-MM-DD as three tightly separated runs.
        if len == 4 {
            if let (Some(m), Some(d)) = (runs.get(i + 1), runs.get(i + 2)) {
                if m.tight_sep && d.tight_sep && m.digits.len() == 2 && d.digits.len() == 2 {
                    if let Some(date) = parse_ymd(
                        run.digits.parse().ok()?,
                        m.digits.parse().ok()?,
                        d.digits.parse().ok()?,
                        current_year,
                    ) {
                        if let Some(next) = runs.get(i + 3) {
                            if next.tight_sep && next.digits.len() >= 6 {
                                if let Some(time) = parse_hms6(&next.digits[..6]) {
                                    return Some(date.and_time(time));
                                }
                            }
                            if let Some(time) = parse_split_time(&runs[i + 3..]) {
                                return Some(date.and_time(time));
                            }
                        }
                        return Some(date.and_time(NaiveTime::MIN));
                    }
                }
            }
        }
    }
    None
}

fn digit_runs(stem: &str) -> Vec<Run<'_>> {
    let mut runs = Vec::new();
    let bytes = stem.as_bytes();
    let mut i = 0;
    let mut prev_end: Option<usize> = None;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let tight_sep = prev_end.is_some_and(|e| start - e == 1);
            runs.push(Run {
                digits: &stem[start..i],
                tight_sep,
            });
            prev_end = Some(i);
        } else {
            i += 1;
        }
    }
    runs
}

fn parse_ymd8(d8: &str, current_year: i32) -> Option<NaiveDate> {
    parse_ymd(
        d8[..4].parse().ok()?,
        d8[4..6].parse().ok()?,
        d8[6..8].parse().ok()?,
        current_year,
    )
}

fn parse_ymd(y: i32, m: u32, d: u32, current_year: i32) -> Option<NaiveDate> {
    if !(MIN_FILENAME_YEAR..=current_year + 1).contains(&y) {
        return None;
    }
    NaiveDate::from_ymd_opt(y, m, d)
}

fn parse_hms6(d6: &str) -> Option<NaiveTime> {
    NaiveTime::from_hms_opt(
        d6[..2].parse().ok()?,
        d6[2..4].parse().ok()?,
        d6[4..6].parse().ok()?,
    )
}

/// Three tightly separated 2-digit runs: "-12-00-00" or " 12.00.00".
fn parse_split_time(runs: &[Run<'_>]) -> Option<NaiveTime> {
    let [h, m, s, ..] = runs else { return None };
    if !(h.tight_sep && m.tight_sep && s.tight_sep) {
        return None;
    }
    if h.digits.len() != 2 || m.digits.len() != 2 || s.digits.len() != 2 {
        return None;
    }
    NaiveTime::from_hms_opt(
        h.digits.parse().ok()?,
        m.digits.parse().ok()?,
        s.digits.parse().ok()?,
    )
}

fn parse_unix(digits: &str, current_year: i32) -> Option<NaiveDateTime> {
    let n: i64 = digits.parse().ok()?;
    let secs = if digits.len() == 13 { n / 1000 } else { n };
    let dt = DateTime::from_timestamp(secs, 0)?.naive_utc();
    use chrono::Datelike;
    // Tighter lower bound: nobody's phone stamps files before 2000.
    if dt.year() < 2000 || dt.year() > current_year + 1 {
        return None;
    }
    Some(dt)
}

#[cfg(test)]
mod tests {
    use super::*;

    const YEAR: i32 = 2026;

    fn parse(stem: &str) -> Option<String> {
        date_from_filename(stem, YEAR).map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
    }

    #[test]
    fn android_and_ios_patterns() {
        assert_eq!(
            parse("IMG_20230101_120000"),
            Some("2023-01-01 12:00:00".into())
        );
        assert_eq!(
            parse("VID_20230101_120000"),
            Some("2023-01-01 12:00:00".into())
        );
        assert_eq!(
            parse("PXL_20230101_120000123"),
            Some("2023-01-01 12:00:00".into())
        );
        assert_eq!(
            parse("VID20230101120000"),
            Some("2023-01-01 12:00:00".into())
        );
        assert_eq!(parse("20230101_120000"), Some("2023-01-01 12:00:00".into()));
    }

    #[test]
    fn messenger_patterns() {
        assert_eq!(
            parse("IMG-20230101-WA0012"),
            Some("2023-01-01 00:00:00".into())
        );
        assert_eq!(
            parse("signal-2023-01-01-12-00-00"),
            Some("2023-01-01 12:00:00".into())
        );
    }

    #[test]
    fn screenshot_and_iso_patterns() {
        assert_eq!(
            parse("Screenshot_20230101-120000"),
            Some("2023-01-01 12:00:00".into())
        );
        assert_eq!(
            parse("2023-01-01 12.00.00"),
            Some("2023-01-01 12:00:00".into())
        );
        assert_eq!(parse("2023-01-01"), Some("2023-01-01 00:00:00".into()));
    }

    #[test]
    fn unix_timestamps() {
        assert_eq!(parse("1672531200000"), Some("2023-01-01 00:00:00".into()));
        assert_eq!(parse("1672531200"), Some("2023-01-01 00:00:00".into()));
    }

    #[test]
    fn rejects_noise() {
        assert_eq!(parse("IMG_0001"), None);
        assert_eq!(parse("DSC01234"), None);
        assert_eq!(parse("photo"), None);
        assert_eq!(parse("18500101_120000"), None); // year out of range
        assert_eq!(parse("20231301_120000"), None); // month 13
        assert_eq!(parse("123456789012345678"), None);
    }

    #[test]
    fn invalid_time_degrades_to_midnight() {
        assert_eq!(
            parse("IMG_20230101_996000"),
            Some("2023-01-01 00:00:00".into())
        );
    }
}
