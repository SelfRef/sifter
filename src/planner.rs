use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use chrono::Datelike;

use crate::cli::{ConflictStrategy, NoDateStrategy};
use crate::model::{DateSource, MediaFile, MediaKind, Plan, PlanEntry, PlanStats, Resolution};
use crate::template::PathTemplate;

/// Answers "what is already at this destination path" — a trait so the
/// conflict logic is testable without touching the filesystem.
pub trait DestProbe {
    fn exists(&self, p: &Path) -> bool;
    fn size(&self, p: &Path) -> Option<u64>;
    fn hash(&self, p: &Path) -> Option<[u8; 32]>;
}

pub struct FsProbe;

impl DestProbe for FsProbe {
    fn exists(&self, p: &Path) -> bool {
        p.exists()
    }
    fn size(&self, p: &Path) -> Option<u64> {
        p.metadata().ok().map(|m| m.len())
    }
    fn hash(&self, p: &Path) -> Option<[u8; 32]> {
        hash_file(p).ok()
    }
}

pub fn hash_file(p: &Path) -> std::io::Result<[u8; 32]> {
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(std::fs::File::open(p)?)?;
    Ok(*hasher.finalize().as_bytes())
}

/// Interactive decision for `--on-conflict ask`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskChoice {
    Rename,
    Skip,
    Overwrite,
    AllRename,
    Quit,
}

#[derive(Debug, thiserror::Error)]
#[error("aborted by user")]
pub struct Aborted;

pub struct PlannerConfig<'a> {
    pub dest_root: &'a Path,
    pub template: &'a PathTemplate,
    pub on_conflict: ConflictStrategy,
    pub on_no_date: NoDateStrategy,
    pub stamp_date: bool,
}

/// Destination file name for a source file: its own name, or — with
/// `--stamp-date` — the name with `_YYYYMMDD_HHMMSS` appended when it
/// carries no date of its own.
fn dest_name(f: &MediaFile, stamp: bool, current_year: i32) -> String {
    let name = f
        .path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    if !stamp {
        return name;
    }
    let (Some(taken), Some(stem)) = (f.taken, f.path.file_stem().and_then(|s| s.to_str())) else {
        return name;
    };
    if crate::metadata::date_from_filename(stem, current_year).is_some() {
        return name;
    }
    let stamp = taken.when.format("%Y%m%d_%H%M%S");
    match f.path.extension().and_then(|e| e.to_str()) {
        Some(ext) => format!("{stem}_{stamp}.{ext}"),
        None => format!("{stem}_{stamp}"),
    }
}

/// Detect Live Photo pairs: exactly one photo and one video sharing a
/// directory and stem. The video inherits the photo's date so the pair
/// always lands in the same library folder. Returns the pair count.
pub fn pair_live_photos(files: &mut [MediaFile]) -> usize {
    let mut groups: HashMap<(PathBuf, String), Vec<usize>> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        let (Some(parent), Some(stem)) = (f.path.parent(), f.path.file_stem()) else {
            continue;
        };
        let Some(stem) = stem.to_str() else { continue };
        groups
            .entry((parent.to_path_buf(), stem.to_ascii_lowercase()))
            .or_default()
            .push(i);
    }

    let mut pair_id = 0;
    for indices in groups.values() {
        if indices.len() != 2 {
            continue;
        }
        let kinds = (files[indices[0]].kind, files[indices[1]].kind);
        let (photo_idx, video_idx) = match kinds {
            (MediaKind::Photo | MediaKind::Raw, MediaKind::Video) => (indices[0], indices[1]),
            (MediaKind::Video, MediaKind::Photo | MediaKind::Raw) => (indices[1], indices[0]),
            _ => continue,
        };
        if let Some(photo_date) = files[photo_idx].taken {
            let video = &mut files[video_idx];
            video.taken = Some(crate::model::DateTaken {
                when: photo_date.when,
                source: DateSource::LivePhotoPair,
            });
        }
        files[photo_idx].live_pair = Some(pair_id);
        files[video_idx].live_pair = Some(pair_id);
        pair_id += 1;
    }
    pair_id
}

/// What already claimed an in-run destination: the source it came from,
/// its size, and its lazily computed hash.
struct Claim {
    src: PathBuf,
    size: u64,
    hash: Option<[u8; 32]>,
}

pub fn build_plan(
    files: &[MediaFile],
    unsupported: Vec<PathBuf>,
    cfg: &PlannerConfig,
    probe: &dyn DestProbe,
    ask: &mut dyn FnMut(&Path, &Path) -> AskChoice,
) -> Result<Plan> {
    let mut entries: Vec<Option<PlanEntry>> = vec![None; files.len()];
    let mut claimed: HashMap<PathBuf, Claim> = HashMap::new();
    let mut stats = PlanStats::default();
    let mut all_rename = false;

    // Destination names are decided up-front so conflict and duplicate
    // detection see the final (possibly date-stamped) name.
    let current_year = chrono::Local::now().year();
    let names: Vec<String> = files
        .iter()
        .map(|f| dest_name(f, cfg.stamp_date, current_year))
        .collect();

    // Pairs are resolved jointly so a rename keeps their stems in sync.
    let mut pair_members: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        if let Some(id) = f.live_pair {
            pair_members.entry(id).or_default().push(i);
        }
    }
    stats.live_pairs = pair_members.len();

    for f in files {
        match f.kind {
            MediaKind::Photo => stats.photos += 1,
            MediaKind::Raw => stats.raw += 1,
            MediaKind::Video => stats.videos += 1,
            MediaKind::Audio => stats.audio += 1,
        }
        if let Some(taken) = &f.taken {
            match taken.source {
                DateSource::Metadata | DateSource::LivePhotoPair => stats.dated_metadata += 1,
                DateSource::Filename => stats.dated_filename += 1,
                DateSource::Mtime => stats.dated_mtime += 1,
            }
        }
    }

    for (i, f) in files.iter().enumerate() {
        if entries[i].is_some() {
            continue;
        }

        let Some(dir) = target_dir(f, cfg) else {
            entries[i] = Some(skip_entry(f, Resolution::SkipNoDate));
            stats.skipped_no_date += 1;
            continue;
        };

        // Resolve the whole pair together when this file is a pair member
        // whose partner maps to the same directory.
        let partner = f
            .live_pair
            .and_then(|id| pair_members.get(&id))
            .and_then(|m| m.iter().copied().find(|&j| j != i))
            .filter(|&j| {
                entries[j].is_none() && target_dir(&files[j], cfg).as_deref() == Some(&dir)
            });

        let group: Vec<usize> = match partner {
            Some(j) => vec![i, j],
            None => vec![i],
        };

        let resolved = resolve_group(
            &group,
            files,
            &names,
            &dir,
            cfg.on_conflict,
            probe,
            &mut claimed,
            ask,
            &mut all_rename,
        )?;
        for (j, entry) in group.into_iter().zip(resolved) {
            match entry.resolution {
                Resolution::Fresh => stats.fresh += 1,
                Resolution::Renamed(_) => stats.renamed += 1,
                Resolution::Overwrite => stats.overwrites += 1,
                Resolution::SkipDuplicate => stats.skipped_duplicates += 1,
                Resolution::SkipConflict => stats.skipped_conflicts += 1,
                Resolution::SkipNoDate => stats.skipped_no_date += 1,
            }
            if !entry.resolution.is_skip() {
                stats.total_bytes += entry.size;
                if names[j] != entry.src.file_name().unwrap_or_default().to_string_lossy() {
                    stats.stamped += 1;
                }
            }
            entries[j] = Some(entry);
        }
    }

    let entries: Vec<PlanEntry> = entries.into_iter().flatten().collect();
    let unsorted_dir = cfg.dest_root.join("unsorted");
    stats.to_unsorted = entries
        .iter()
        .filter(|e| !e.resolution.is_skip() && e.dest.parent() == Some(unsorted_dir.as_path()))
        .count();

    Ok(Plan {
        entries,
        unsupported,
        stats,
    })
}

fn target_dir(f: &MediaFile, cfg: &PlannerConfig) -> Option<PathBuf> {
    match &f.taken {
        Some(taken) => Some(cfg.dest_root.join(cfg.template.render(taken.when, f.kind))),
        None => match cfg.on_no_date {
            NoDateStrategy::Skip => None,
            // Mtime is applied before planning; reaching here means the
            // mtime itself was unreadable — treat as skip.
            NoDateStrategy::Mtime => None,
            NoDateStrategy::Unsorted => Some(cfg.dest_root.join("unsorted")),
        },
    }
}

fn skip_entry(f: &MediaFile, resolution: Resolution) -> PlanEntry {
    entry_for(f, f.path.clone(), resolution)
}

/// Resolve one file (group of 1) or a Live Photo pair (group of 2) into
/// plan entries, honoring the conflict strategy.
#[allow(clippy::too_many_arguments)]
fn resolve_group(
    group: &[usize],
    files: &[MediaFile],
    names: &[String],
    dir: &Path,
    strategy: ConflictStrategy,
    probe: &dyn DestProbe,
    claimed: &mut HashMap<PathBuf, Claim>,
    ask: &mut dyn FnMut(&Path, &Path) -> AskChoice,
    all_rename: &mut bool,
) -> Result<Vec<PlanEntry>> {
    // Step 1: per-member duplicate detection at the plain destination.
    let mut out: Vec<Option<PlanEntry>> = vec![None; group.len()];
    let mut pending: Vec<usize> = Vec::new(); // indices into `group`
    let mut any_conflict = false;

    for (gi, &i) in group.iter().enumerate() {
        let f = &files[i];
        let dest = dir.join(&names[i]);
        match probe_dest(&dest, f, probe, claimed) {
            DestState::Free => pending.push(gi),
            DestState::Duplicate => {
                out[gi] = Some(entry_for(f, dest, Resolution::SkipDuplicate));
            }
            DestState::Conflict => {
                any_conflict = true;
                pending.push(gi);
            }
        }
    }

    if pending.is_empty() {
        return Ok(out.into_iter().flatten().collect());
    }

    if !any_conflict {
        // All pending members land freely at their plain names.
        for gi in pending {
            let f = &files[group[gi]];
            let dest = dir.join(&names[group[gi]]);
            claim(claimed, &dest, f);
            out[gi] = Some(entry_for(f, dest, Resolution::Fresh));
        }
        return Ok(out.into_iter().flatten().collect());
    }

    // Step 2: at least one real conflict; apply the strategy to all
    // remaining members as a unit so pairs stay name-linked.
    let effective = if *all_rename {
        ConflictStrategy::Rename
    } else {
        strategy
    };
    let choice = match effective {
        ConflictStrategy::Skip => AskChoice::Skip,
        ConflictStrategy::Rename => AskChoice::Rename,
        ConflictStrategy::Overwrite => AskChoice::Overwrite,
        ConflictStrategy::Ask => {
            let f = &files[group[pending[0]]];
            let dest = dir.join(&names[group[pending[0]]]);
            match ask(&f.path, &dest) {
                AskChoice::AllRename => {
                    *all_rename = true;
                    AskChoice::Rename
                }
                AskChoice::Quit => return Err(Aborted.into()),
                c => c,
            }
        }
    };

    match choice {
        AskChoice::Skip => {
            for gi in pending {
                let f = &files[group[gi]];
                let dest = dir.join(&names[group[gi]]);
                out[gi] = Some(entry_for(f, dest, Resolution::SkipConflict));
            }
        }
        AskChoice::Overwrite => {
            for gi in pending {
                let f = &files[group[gi]];
                let dest = dir.join(&names[group[gi]]);
                // Overwriting a path another source already claimed in this
                // run would silently drop that file; rename instead.
                let resolution = if claimed.contains_key(&dest) {
                    let (dest_n, n) =
                        find_suffix(&[(names[group[gi]].as_str(), dir)], probe, claimed)[0].clone();
                    claim(claimed, &dest_n, f);
                    out[gi] = Some(entry_for(f, dest_n, Resolution::Renamed(n)));
                    continue;
                } else {
                    Resolution::Overwrite
                };
                claim(claimed, &dest, f);
                out[gi] = Some(entry_for(f, dest, resolution));
            }
        }
        AskChoice::Rename => {
            // One shared suffix for the whole group keeps pair stems equal.
            let targets: Vec<(&str, &Path)> = pending
                .iter()
                .map(|&gi| (names[group[gi]].as_str(), dir))
                .collect();
            let renamed = find_suffix(&targets, probe, claimed);
            for (&gi, (dest, n)) in pending.iter().zip(renamed) {
                let f = &files[group[gi]];
                claim(claimed, &dest, f);
                out[gi] = Some(entry_for(f, dest, Resolution::Renamed(n)));
            }
        }
        AskChoice::AllRename | AskChoice::Quit => unreachable!(),
    }

    Ok(out.into_iter().flatten().collect())
}

enum DestState {
    Free,
    Duplicate,
    Conflict,
}

fn probe_dest(
    dest: &Path,
    f: &MediaFile,
    probe: &dyn DestProbe,
    claimed: &mut HashMap<PathBuf, Claim>,
) -> DestState {
    if let Some(existing) = claimed.get_mut(&dest.to_path_buf()) {
        // Two sources mapping to one destination: identical content is a
        // duplicate within the source itself.
        if existing.size == f.size {
            if existing.hash.is_none() {
                existing.hash = hash_file(&existing.src).ok();
            }
            let src_hash = hash_file(&f.path).ok();
            if existing.hash.is_some() && existing.hash == src_hash {
                return DestState::Duplicate;
            }
        }
        return DestState::Conflict;
    }
    if !probe.exists(dest) {
        return DestState::Free;
    }
    if probe.size(dest) == Some(f.size) {
        let dest_hash = probe.hash(dest);
        let src_hash = hash_file(&f.path).ok();
        if dest_hash.is_some() && dest_hash == src_hash {
            return DestState::Duplicate;
        }
    }
    DestState::Conflict
}

fn claim(claimed: &mut HashMap<PathBuf, Claim>, dest: &Path, f: &MediaFile) {
    claimed.insert(
        dest.to_path_buf(),
        Claim {
            src: f.path.clone(),
            size: f.size,
            hash: None,
        },
    );
}

fn entry_for(f: &MediaFile, dest: PathBuf, resolution: Resolution) -> PlanEntry {
    PlanEntry {
        src: f.path.clone(),
        dest,
        resolution,
        kind: f.kind,
        size: f.size,
        taken: f.taken,
    }
}

/// Smallest n >= 1 such that every member's suffixed name is free both on
/// disk and in the in-run claim set.
fn find_suffix(
    targets: &[(&str, &Path)],
    probe: &dyn DestProbe,
    claimed: &HashMap<PathBuf, Claim>,
) -> Vec<(PathBuf, u32)> {
    let mut n = 1u32;
    loop {
        let candidates: Vec<PathBuf> = targets
            .iter()
            .map(|(name, dir)| dir.join(suffixed_name(name, n)))
            .collect();
        if candidates
            .iter()
            .all(|c| !probe.exists(c) && !claimed.contains_key(c))
        {
            return candidates.into_iter().map(|c| (c, n)).collect();
        }
        n += 1;
    }
}

fn suffixed_name(name: &str, n: u32) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem}_{n}.{ext}"),
        _ => format!("{name}_{n}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DateTaken;
    use chrono::NaiveDate;
    use std::fs;

    fn date(y: i32, m: u32, d: u32) -> DateTaken {
        DateTaken {
            when: NaiveDate::from_ymd_opt(y, m, d)
                .unwrap()
                .and_hms_opt(12, 0, 0)
                .unwrap(),
            source: DateSource::Metadata,
        }
    }

    fn media(path: &Path, kind: MediaKind, taken: Option<DateTaken>) -> MediaFile {
        let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        MediaFile {
            path: path.to_path_buf(),
            kind,
            size,
            taken,
            live_pair: None,
        }
    }

    fn no_ask(_: &Path, _: &Path) -> AskChoice {
        panic!("ask callback must not fire in this test")
    }

    struct Setup {
        _tmp: tempfile::TempDir,
        src: PathBuf,
        dest: PathBuf,
        template: PathTemplate,
    }

    fn setup() -> Setup {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dest = tmp.path().join("lib");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dest).unwrap();
        Setup {
            src,
            dest,
            template: PathTemplate::parse("{year}/{month}").unwrap(),
            _tmp: tmp,
        }
    }

    fn plan_with(s: &Setup, files: &[MediaFile], on_conflict: ConflictStrategy) -> Plan {
        let cfg = PlannerConfig {
            dest_root: &s.dest,
            template: &s.template,
            stamp_date: false,
            on_conflict,
            on_no_date: NoDateStrategy::Skip,
        };
        build_plan(files, Vec::new(), &cfg, &FsProbe, &mut no_ask).unwrap()
    }

    #[test]
    fn fresh_files_map_to_template_dirs() {
        let s = setup();
        let a = s.src.join("IMG_1.jpg");
        fs::write(&a, b"aaa").unwrap();
        let files = vec![media(&a, MediaKind::Photo, Some(date(2023, 4, 7)))];
        let plan = plan_with(&s, &files, ConflictStrategy::Skip);
        assert_eq!(plan.entries[0].resolution, Resolution::Fresh);
        assert_eq!(plan.entries[0].dest, s.dest.join("2023/04/IMG_1.jpg"));
    }

    #[test]
    fn identical_existing_file_is_duplicate() {
        let s = setup();
        let a = s.src.join("IMG_1.jpg");
        fs::write(&a, b"same-bytes").unwrap();
        let lib_dir = s.dest.join("2023/04");
        fs::create_dir_all(&lib_dir).unwrap();
        fs::write(lib_dir.join("IMG_1.jpg"), b"same-bytes").unwrap();
        let files = vec![media(&a, MediaKind::Photo, Some(date(2023, 4, 7)))];
        // Duplicate wins regardless of the conflict strategy.
        for strategy in [
            ConflictStrategy::Skip,
            ConflictStrategy::Rename,
            ConflictStrategy::Overwrite,
        ] {
            let plan = plan_with(&s, &files, strategy);
            assert_eq!(plan.entries[0].resolution, Resolution::SkipDuplicate);
        }
    }

    #[test]
    fn different_content_follows_strategy() {
        let s = setup();
        let a = s.src.join("IMG_1.jpg");
        fs::write(&a, b"new-content").unwrap();
        let lib_dir = s.dest.join("2023/04");
        fs::create_dir_all(&lib_dir).unwrap();
        fs::write(lib_dir.join("IMG_1.jpg"), b"old-content").unwrap();
        let files = vec![media(&a, MediaKind::Photo, Some(date(2023, 4, 7)))];

        let plan = plan_with(&s, &files, ConflictStrategy::Skip);
        assert_eq!(plan.entries[0].resolution, Resolution::SkipConflict);

        let plan = plan_with(&s, &files, ConflictStrategy::Rename);
        assert_eq!(plan.entries[0].resolution, Resolution::Renamed(1));
        assert_eq!(plan.entries[0].dest, s.dest.join("2023/04/IMG_1_1.jpg"));

        let plan = plan_with(&s, &files, ConflictStrategy::Overwrite);
        assert_eq!(plan.entries[0].resolution, Resolution::Overwrite);
    }

    #[test]
    fn in_run_collision_of_identical_sources_is_duplicate() {
        let s = setup();
        let sub = s.src.join("sub");
        fs::create_dir_all(&sub).unwrap();
        let a = s.src.join("IMG_1.jpg");
        let b = sub.join("IMG_1.jpg");
        fs::write(&a, b"same").unwrap();
        fs::write(&b, b"same").unwrap();
        let files = vec![
            media(&a, MediaKind::Photo, Some(date(2023, 4, 7))),
            media(&b, MediaKind::Photo, Some(date(2023, 4, 7))),
        ];
        let plan = plan_with(&s, &files, ConflictStrategy::Rename);
        assert_eq!(plan.entries[0].resolution, Resolution::Fresh);
        assert_eq!(plan.entries[1].resolution, Resolution::SkipDuplicate);
    }

    #[test]
    fn in_run_collision_of_different_sources_renames() {
        let s = setup();
        let sub = s.src.join("sub");
        fs::create_dir_all(&sub).unwrap();
        let a = s.src.join("IMG_1.jpg");
        let b = sub.join("IMG_1.jpg");
        fs::write(&a, b"one").unwrap();
        fs::write(&b, b"two-different").unwrap();
        let files = vec![
            media(&a, MediaKind::Photo, Some(date(2023, 4, 7))),
            media(&b, MediaKind::Photo, Some(date(2023, 4, 7))),
        ];
        let plan = plan_with(&s, &files, ConflictStrategy::Rename);
        assert_eq!(plan.entries[0].resolution, Resolution::Fresh);
        assert_eq!(plan.entries[1].resolution, Resolution::Renamed(1));
        assert_eq!(plan.entries[1].dest, s.dest.join("2023/04/IMG_1_1.jpg"));
    }

    #[test]
    fn live_pair_video_inherits_date_and_shares_suffix() {
        let s = setup();
        let photo = s.src.join("IMG_5.heic");
        let video = s.src.join("IMG_5.mov");
        fs::write(&photo, b"photo").unwrap();
        fs::write(&video, b"video").unwrap();
        let mut files = vec![
            media(&photo, MediaKind::Photo, Some(date(2023, 4, 30))),
            media(
                &video,
                MediaKind::Video,
                Some(DateTaken {
                    // Straddles the month boundary; must follow the photo.
                    when: NaiveDate::from_ymd_opt(2023, 5, 1)
                        .unwrap()
                        .and_hms_opt(0, 1, 0)
                        .unwrap(),
                    source: DateSource::Metadata,
                }),
            ),
        ];
        assert_eq!(pair_live_photos(&mut files), 1);
        assert_eq!(files[1].taken.unwrap().source, DateSource::LivePhotoPair);

        // Occupy both plain names with different content to force a rename.
        let lib_dir = s.dest.join("2023/04");
        fs::create_dir_all(&lib_dir).unwrap();
        fs::write(lib_dir.join("IMG_5.heic"), b"other-photo").unwrap();
        fs::write(lib_dir.join("IMG_5.mov"), b"other-video").unwrap();

        let plan = plan_with(&s, &files, ConflictStrategy::Rename);
        assert_eq!(plan.stats.live_pairs, 1);
        assert_eq!(plan.entries[0].dest, s.dest.join("2023/04/IMG_5_1.heic"));
        assert_eq!(plan.entries[1].dest, s.dest.join("2023/04/IMG_5_1.mov"));
    }

    fn plan_stamped(s: &Setup, files: &[MediaFile]) -> Plan {
        let cfg = PlannerConfig {
            dest_root: &s.dest,
            template: &s.template,
            stamp_date: true,
            on_conflict: ConflictStrategy::Rename,
            on_no_date: NoDateStrategy::Skip,
        };
        build_plan(files, Vec::new(), &cfg, &FsProbe, &mut no_ask).unwrap()
    }

    #[test]
    fn stamp_date_appends_only_to_undated_names() {
        let s = setup();
        let plain = s.src.join("IMG_0001.jpg");
        let already_dated = s.src.join("IMG_20230101_120000.jpg");
        fs::write(&plain, b"a").unwrap();
        fs::write(&already_dated, b"b").unwrap();
        let files = vec![
            media(&plain, MediaKind::Photo, Some(date(2023, 4, 7))),
            media(&already_dated, MediaKind::Photo, Some(date(2023, 4, 7))),
        ];

        let plan = plan_stamped(&s, &files);
        assert_eq!(
            plan.entries[0].dest,
            s.dest.join("2023/04/IMG_0001_20230407_120000.jpg")
        );
        // The name already carries a date, so it is left alone.
        assert_eq!(
            plan.entries[1].dest,
            s.dest.join("2023/04/IMG_20230101_120000.jpg")
        );
        assert_eq!(plan.stats.stamped, 1);
    }

    #[test]
    fn stamp_date_conflicts_use_the_stamped_name() {
        let s = setup();
        let a = s.src.join("IMG_0001.jpg");
        fs::write(&a, b"new").unwrap();
        let lib_dir = s.dest.join("2023/04");
        fs::create_dir_all(&lib_dir).unwrap();
        fs::write(lib_dir.join("IMG_0001_20230407_120000.jpg"), b"old").unwrap();
        let files = vec![media(&a, MediaKind::Photo, Some(date(2023, 4, 7)))];

        let plan = plan_stamped(&s, &files);
        assert_eq!(plan.entries[0].resolution, Resolution::Renamed(1));
        assert_eq!(
            plan.entries[0].dest,
            s.dest.join("2023/04/IMG_0001_20230407_120000_1.jpg")
        );
    }

    #[test]
    fn stamp_date_keeps_live_pair_names_in_sync() {
        let s = setup();
        let photo = s.src.join("IMG_5.heic");
        let video = s.src.join("IMG_5.mov");
        fs::write(&photo, b"photo").unwrap();
        fs::write(&video, b"video").unwrap();
        let mut files = vec![
            media(&photo, MediaKind::Photo, Some(date(2023, 4, 7))),
            media(&video, MediaKind::Video, Some(date(2023, 5, 1))),
        ];
        pair_live_photos(&mut files);

        let plan = plan_stamped(&s, &files);
        assert_eq!(
            plan.entries[0].dest,
            s.dest.join("2023/04/IMG_5_20230407_120000.heic")
        );
        assert_eq!(
            plan.entries[1].dest,
            s.dest.join("2023/04/IMG_5_20230407_120000.mov")
        );
    }

    #[test]
    fn no_date_skip_and_unsorted() {
        let s = setup();
        let a = s.src.join("noexif.jpg");
        fs::write(&a, b"x").unwrap();
        let files = vec![media(&a, MediaKind::Photo, None)];

        let plan = plan_with(&s, &files, ConflictStrategy::Skip);
        assert_eq!(plan.entries[0].resolution, Resolution::SkipNoDate);

        let cfg = PlannerConfig {
            dest_root: &s.dest,
            template: &s.template,
            stamp_date: false,
            on_conflict: ConflictStrategy::Skip,
            on_no_date: NoDateStrategy::Unsorted,
        };
        let plan = build_plan(&files, Vec::new(), &cfg, &FsProbe, &mut no_ask).unwrap();
        assert_eq!(plan.entries[0].resolution, Resolution::Fresh);
        assert_eq!(plan.entries[0].dest, s.dest.join("unsorted/noexif.jpg"));
        assert_eq!(plan.stats.to_unsorted, 1);
    }
}
