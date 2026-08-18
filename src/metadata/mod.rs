mod audio;
mod filename;
mod image;
mod video;

use std::path::Path;

use chrono::{Datelike, Local, NaiveDateTime};
use nom_exif::MediaParser;

use crate::model::{DateSource, MediaKind};

pub use filename::date_from_filename;

/// Earliest year accepted as a plausible capture date; rejects container
/// sentinels (1904-01-01, Unix epoch) and garbage metadata.
pub const MIN_PLAUSIBLE_YEAR: i32 = 1980;

/// Extracts capture dates, reusing one parse buffer across files.
pub struct DateExtractor {
    parser: MediaParser,
    current_year: i32,
}

impl DateExtractor {
    pub fn new() -> Self {
        DateExtractor {
            parser: MediaParser::new(),
            current_year: Local::now().year(),
        }
    }

    /// Metadata first, then filename patterns. Returns `None` when neither
    /// yields a date — the caller decides what `--on-no-date` means.
    /// Parse errors (corrupt or unsupported metadata) degrade to the next
    /// step, they never abort.
    pub fn extract(&mut self, path: &Path, kind: MediaKind) -> Option<(NaiveDateTime, DateSource)> {
        let embedded = match kind {
            MediaKind::Photo | MediaKind::Raw => image::extract(&mut self.parser, path),
            MediaKind::Video => video::extract(&mut self.parser, path),
            MediaKind::Audio => audio::extract(path),
        };
        if let Some(dt) = embedded.filter(|dt| plausible(*dt, self.current_year)) {
            return Some((dt, DateSource::Metadata));
        }
        let stem = path.file_stem()?.to_str()?;
        date_from_filename(stem, self.current_year).map(|dt| (dt, DateSource::Filename))
    }
}

pub fn plausible(dt: NaiveDateTime, current_year: i32) -> bool {
    dt.year() >= MIN_PLAUSIBLE_YEAR && dt.year() <= current_year + 1
}

/// Parse the date formats found in metadata text fields:
/// EXIF `2023:04:07 09:30:00`, ISO-ish `2023-04-07T09:30:00`,
/// bare `2023-04-07`, bare year `2023`.
pub(crate) fn parse_date_text(s: &str) -> Option<NaiveDateTime> {
    let s = s.trim();
    for fmt in [
        "%Y:%m:%d %H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
    ] {
        // Truncate subsecond/timezone tails by taking the first 19 chars.
        let head: String = s.chars().take(19).collect();
        if let Ok(dt) = NaiveDateTime::parse_from_str(&head, fmt) {
            return Some(dt);
        }
    }
    if let Ok(d) =
        chrono::NaiveDate::parse_from_str(&s.chars().take(10).collect::<String>(), "%Y-%m-%d")
    {
        return d.and_hms_opt(0, 0, 0);
    }
    if s.len() == 4 {
        if let Ok(year) = s.parse::<i32>() {
            return chrono::NaiveDate::from_ymd_opt(year, 1, 1)?.and_hms_opt(0, 0, 0);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_metadata_text_dates() {
        assert!(parse_date_text("2023:04:07 09:30:00").is_some());
        assert!(parse_date_text("2023-04-07T09:30:00.123Z").is_some());
        assert!(parse_date_text("2023-04-07").is_some());
        assert_eq!(
            parse_date_text("2023")
                .unwrap()
                .format("%Y-%m-%d")
                .to_string(),
            "2023-01-01"
        );
        assert!(parse_date_text("not a date").is_none());
    }
}
