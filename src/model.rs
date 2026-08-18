use std::path::PathBuf;

use chrono::NaiveDateTime;

/// Broad class of a media file, decided by its extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaKind {
    Photo,
    Raw,
    Video,
    Audio,
}

impl MediaKind {
    /// Directory name used by the `{type}` template token.
    pub fn type_dir(self) -> &'static str {
        match self {
            MediaKind::Photo | MediaKind::Raw => "Photos",
            MediaKind::Video => "Videos",
            MediaKind::Audio => "Audio",
        }
    }
}

/// Where the capture date of a file came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DateSource {
    /// Embedded metadata: EXIF, video container, or audio tag.
    Metadata,
    /// Inherited from the photo half of a Live Photo pair.
    LivePhotoPair,
    /// Parsed from a date-like pattern in the file name.
    Filename,
    /// Filesystem modification time (only with `--on-no-date mtime`).
    Mtime,
}

#[derive(Debug, Clone, Copy)]
pub struct DateTaken {
    pub when: NaiveDateTime,
    pub source: DateSource,
}

/// A scanned source file with its resolved capture date (if any).
#[derive(Debug, Clone)]
pub struct MediaFile {
    pub path: PathBuf,
    pub kind: MediaKind,
    pub size: u64,
    pub taken: Option<DateTaken>,
    /// Set for both members of a detected Live Photo pair; members share the id.
    pub live_pair: Option<usize>,
}

/// How a planned entry will be (or was) handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    /// Destination is free; plain move/copy.
    Fresh,
    /// Name conflict resolved by appending `_<n>` before the extension.
    Renamed(u32),
    /// Identical file already present in the library.
    SkipDuplicate,
    /// Different file with the same name exists and strategy is `skip`.
    SkipConflict,
    /// No capture date found and strategy is `skip`.
    SkipNoDate,
    /// Different file with the same name exists and strategy is `overwrite`.
    Overwrite,
}

impl Resolution {
    pub fn is_skip(self) -> bool {
        matches!(
            self,
            Resolution::SkipDuplicate | Resolution::SkipConflict | Resolution::SkipNoDate
        )
    }
}

#[derive(Debug, Clone)]
pub struct PlanEntry {
    pub src: PathBuf,
    pub dest: PathBuf,
    pub resolution: Resolution,
    pub kind: MediaKind,
    pub size: u64,
    pub taken: Option<DateTaken>,
}

#[derive(Debug, Default)]
pub struct PlanStats {
    pub photos: usize,
    pub raw: usize,
    pub videos: usize,
    pub audio: usize,
    pub live_pairs: usize,
    pub fresh: usize,
    pub renamed: usize,
    pub overwrites: usize,
    pub skipped_duplicates: usize,
    pub skipped_conflicts: usize,
    pub skipped_no_date: usize,
    pub to_unsorted: usize,
    /// Files whose destination name got the capture date appended.
    pub stamped: usize,
    pub dated_metadata: usize,
    pub dated_filename: usize,
    pub dated_mtime: usize,
    pub total_bytes: u64,
}

#[derive(Debug)]
pub struct Plan {
    pub entries: Vec<PlanEntry>,
    pub unsupported: Vec<PathBuf>,
    pub stats: PlanStats,
}

impl Plan {
    /// Entries that will actually transfer data (not skipped).
    pub fn actionable(&self) -> impl Iterator<Item = &PlanEntry> {
        self.entries.iter().filter(|e| !e.resolution.is_skip())
    }

    pub fn actionable_count(&self) -> usize {
        self.actionable().count()
    }
}
