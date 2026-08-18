use std::path::Path;

use chrono::NaiveDateTime;
use lofty::prelude::*;
use lofty::tag::ItemKey;

use super::parse_date_text;

/// Recording date from audio tags (ID3v2 TDRC, MP4 ©day, Vorbis DATE,
/// RIFF ICRD), preferring the most specific key.
pub fn extract(path: &Path) -> Option<NaiveDateTime> {
    let tagged = lofty::read_from_path(path).ok()?;
    let keys = [
        ItemKey::RecordingDate,
        ItemKey::ReleaseDate,
        ItemKey::OriginalReleaseDate,
        ItemKey::Year,
    ];
    for key in keys {
        for tag in tagged.tags() {
            if let Some(dt) = tag.get_string(key).and_then(parse_date_text) {
                return Some(dt);
            }
        }
    }
    None
}
