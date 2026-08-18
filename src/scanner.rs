use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use walkdir::WalkDir;

use crate::model::MediaKind;

const PHOTO_EXTS: &[&str] = &[
    "jpg", "jpeg", "png", "heic", "heif", "tif", "tiff", "webp", "gif",
];
const RAW_EXTS: &[&str] = &["dng", "cr2", "cr3", "nef", "arw", "orf", "rw2", "raf"];
const VIDEO_EXTS: &[&str] = &[
    "mp4", "mov", "mkv", "avi", "3gp", "webm", "m4v", "mts", "wmv",
];
const AUDIO_EXTS: &[&str] = &[
    "mp3", "m4a", "wav", "ogg", "flac", "opus", "amr", "aac", "wma",
];

pub fn classify(path: &Path) -> Option<MediaKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let ext = ext.as_str();
    if PHOTO_EXTS.contains(&ext) {
        Some(MediaKind::Photo)
    } else if RAW_EXTS.contains(&ext) {
        Some(MediaKind::Raw)
    } else if VIDEO_EXTS.contains(&ext) {
        Some(MediaKind::Video)
    } else if AUDIO_EXTS.contains(&ext) {
        Some(MediaKind::Audio)
    } else {
        None
    }
}

#[derive(Debug)]
pub struct ScannedFile {
    pub path: PathBuf,
    pub kind: MediaKind,
    pub size: u64,
}

#[derive(Debug, Default)]
pub struct ScanResult {
    pub media: Vec<ScannedFile>,
    pub unsupported: Vec<PathBuf>,
    /// Paths that could not be read (permissions, races); reported, not fatal.
    pub errors: Vec<(PathBuf, String)>,
}

/// Walk `root` collecting media files. Hidden files and directories
/// (dot-prefixed) are ignored — phones and OSes litter them with
/// thumbnails and trash (.thumbnails, .trashed-*, .DS_Store).
pub fn scan(root: &Path, recursive: bool) -> Result<ScanResult> {
    anyhow::ensure!(
        root.is_dir(),
        "source is not a directory: {}",
        root.display()
    );

    let mut result = ScanResult::default();
    let depth = if recursive { usize::MAX } else { 1 };
    let walker = WalkDir::new(root)
        .max_depth(depth)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| !is_hidden(e.file_name()));

    for entry in walker {
        let entry = match entry {
            Ok(e) => e,
            Err(err) => {
                let path = err.path().map(Path::to_path_buf).unwrap_or_default();
                result.errors.push((path, err.to_string()));
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path().to_path_buf();
        match classify(&path) {
            Some(kind) => {
                let size = entry
                    .metadata()
                    .with_context(|| format!("reading metadata of {}", path.display()))?
                    .len();
                result.media.push(ScannedFile { path, kind, size });
            }
            None => result.unsupported.push(path),
        }
    }
    // Deterministic order regardless of filesystem enumeration.
    result.media.sort_by(|a, b| a.path.cmp(&b.path));
    result.unsupported.sort();
    Ok(result)
}

fn is_hidden(name: &std::ffi::OsStr) -> bool {
    name.to_str().is_some_and(|s| s.starts_with('.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_by_extension_case_insensitive() {
        assert_eq!(classify(Path::new("a/IMG_1.JPG")), Some(MediaKind::Photo));
        assert_eq!(classify(Path::new("a/x.dng")), Some(MediaKind::Raw));
        assert_eq!(classify(Path::new("a/v.MOV")), Some(MediaKind::Video));
        assert_eq!(classify(Path::new("a/r.opus")), Some(MediaKind::Audio));
        assert_eq!(classify(Path::new("a/doc.pdf")), None);
        assert_eq!(classify(Path::new("a/noext")), None);
    }
}
