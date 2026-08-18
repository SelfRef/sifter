use std::fs::File;
use std::path::Path;

use chrono::NaiveDateTime;
use nom_exif::{MediaParser, MediaSource, TrackInfo, TrackInfoTag};

use super::image::entry_to_naive;

/// Container creation date (MP4/MOV/3GP/MKV/WebM). Sentinel values
/// (1904-01-01, Unix epoch zero) are filtered by the caller's
/// plausibility check on the year.
pub fn extract(parser: &mut MediaParser, path: &Path) -> Option<NaiveDateTime> {
    let file = File::open(path).ok()?;
    let ms = MediaSource::seekable(file).ok()?;
    let info: TrackInfo = parser.parse_track(ms).ok()?;
    info.get(TrackInfoTag::CreateDate).and_then(entry_to_naive)
}
