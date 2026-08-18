use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::model::{Plan, PlanEntry, Resolution};

#[derive(Debug, Default)]
pub struct ExecOutcome {
    pub transferred: usize,
    pub bytes: u64,
    pub errors: Vec<(PathBuf, String)>,
}

/// Carry out the actionable entries of a plan. Per-file errors are
/// collected, not fatal. `progress` is called before each transfer.
pub fn execute(plan: &Plan, copy: bool, mut progress: impl FnMut(&PlanEntry)) -> ExecOutcome {
    let mut outcome = ExecOutcome::default();
    let mut made_dirs: HashSet<PathBuf> = HashSet::new();

    for entry in plan.actionable() {
        progress(entry);
        let result = transfer(entry, copy, &mut made_dirs);
        match result {
            Ok(()) => {
                outcome.transferred += 1;
                outcome.bytes += entry.size;
            }
            Err(e) => outcome.errors.push((entry.src.clone(), e.to_string())),
        }
    }
    outcome
}

fn transfer(entry: &PlanEntry, copy: bool, made_dirs: &mut HashSet<PathBuf>) -> io::Result<()> {
    if let Some(parent) = entry.dest.parent() {
        if !made_dirs.contains(parent) {
            fs::create_dir_all(parent)?;
            made_dirs.insert(parent.to_path_buf());
        }
    }
    // Overwrite goes through the same .part + rename dance, which atomically
    // replaces the destination.
    if copy {
        copy_via_part(&entry.src, &entry.dest)?;
    } else {
        move_file(
            &entry.src,
            &entry.dest,
            entry.resolution == Resolution::Overwrite,
        )?;
    }
    Ok(())
}

fn move_file(src: &Path, dest: &Path, overwrite: bool) -> io::Result<()> {
    // Plain rename would silently replace an existing dest; the planner
    // only allows that for explicit overwrites.
    if !overwrite && dest.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("destination appeared after planning: {}", dest.display()),
        ));
    }
    match fs::rename(src, dest) {
        Ok(()) => Ok(()),
        Err(e) if is_cross_device(&e) => {
            copy_via_part(src, dest)?;
            fs::remove_file(src)
        }
        Err(e) => Err(e),
    }
}

fn is_cross_device(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::CrossesDevices || e.raw_os_error() == Some(libc_exdev())
}

const fn libc_exdev() -> i32 {
    18 // EXDEV on Linux; harmless mismatch elsewhere (kind check covers it)
}

/// Copy to `<dest>.part`, preserve mtime, fsync, then rename into place.
/// A crash mid-copy leaves only a .part file, never a truncated dest.
fn copy_via_part(src: &Path, dest: &Path) -> io::Result<()> {
    let part = part_path(dest);
    let result = (|| {
        let copied = fs::copy(src, &part)?;
        let src_meta = fs::metadata(src)?;
        if copied != src_meta.len() {
            return Err(io::Error::other(format!(
                "size mismatch after copy: {} != {}",
                copied,
                src_meta.len()
            )));
        }
        let mtime = filetime::FileTime::from_last_modification_time(&src_meta);
        filetime::set_file_mtime(&part, mtime)?;
        let f = fs::File::open(&part)?;
        f.sync_all()?;
        fs::rename(&part, dest)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

fn part_path(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    dest.with_file_name(name)
}
