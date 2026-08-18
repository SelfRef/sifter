use std::fs::File;
use std::path::Path;

use chrono::NaiveDateTime;
use nom_exif::{Exif, ExifIter, ExifTag, MediaParser, MediaSource};

use super::parse_date_text;

/// EXIF capture date: DateTimeOriginal, then CreateDate, then ModifyDate.
pub fn extract(parser: &mut MediaParser, path: &Path) -> Option<NaiveDateTime> {
    let file = File::open(path).ok()?;
    let ms = MediaSource::seekable(file).ok()?;
    let iter: ExifIter = parser.parse_exif(ms).ok()?;
    let exif: Exif = iter.into();
    [
        ExifTag::DateTimeOriginal,
        ExifTag::CreateDate,
        ExifTag::ModifyDate,
    ]
    .into_iter()
    .find_map(|tag| exif.get(tag).and_then(entry_to_naive))
}

pub(super) fn entry_to_naive(value: &nom_exif::EntryValue) -> Option<NaiveDateTime> {
    use nom_exif::EntryValue;
    match value {
        EntryValue::DateTime(dt) => Some(dt.naive_local()),
        EntryValue::NaiveDateTime(dt) => Some(*dt),
        EntryValue::Text(s) => parse_date_text(s),
        _ => None,
    }
}
