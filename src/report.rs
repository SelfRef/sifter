use std::path::Path;
use std::time::Duration;

use crate::cli::{ConflictStrategy, NoDateStrategy};
use crate::executor::ExecOutcome;
use crate::model::Plan;

pub fn preflight(
    plan: &Plan,
    dest: &Path,
    template: &str,
    copy: bool,
    on_conflict: ConflictStrategy,
    on_no_date: NoDateStrategy,
) {
    let s = &plan.stats;
    let verb = if copy { "copy" } else { "move" };
    println!("Plan: organize into {} using {}", dest.display(), template);
    println!();

    let mut kinds: Vec<String> = Vec::new();
    if s.photos + s.raw > 0 {
        let raw = if s.raw > 0 {
            format!("  ({} RAW)", s.raw)
        } else {
            String::new()
        };
        kinds.push(format!("Photos {}{}", s.photos + s.raw, raw));
    }
    if s.videos > 0 {
        kinds.push(format!("Videos {}", s.videos));
    }
    if s.audio > 0 {
        kinds.push(format!("Audio {}", s.audio));
    }
    if !kinds.is_empty() {
        println!("  {}", kinds.join("   "));
    }
    if s.live_pairs > 0 {
        println!("  Live Photo pairs: {}", s.live_pairs);
    }

    let row = |label: &str, count: usize, note: &str| {
        println!("  {label:<26}{count:>6}  {note}");
    };
    let actionable = s.fresh + s.renamed + s.overwrites;
    row(
        &format!("New files to {verb}:"),
        actionable,
        &format!("({})", human_bytes(s.total_bytes)),
    );
    if s.skipped_duplicates > 0 {
        row(
            "Already in library:",
            s.skipped_duplicates,
            "(identical content, will skip)",
        );
    }
    let conflicts = s.renamed + s.overwrites + s.skipped_conflicts;
    if conflicts > 0 {
        let how = match on_conflict {
            ConflictStrategy::Skip => "skip",
            ConflictStrategy::Rename => "rename",
            ConflictStrategy::Overwrite => "overwrite",
            ConflictStrategy::Ask => "resolved interactively",
        };
        row("Name conflicts:", conflicts, &format!("({how})"));
    }
    if s.skipped_no_date > 0 {
        let how = match on_no_date {
            NoDateStrategy::Skip => "no capture date, will skip",
            NoDateStrategy::Mtime | NoDateStrategy::Unsorted => "no capture date",
        };
        row("Undated:", s.skipped_no_date, &format!("({how})"));
    }
    if s.to_unsorted > 0 {
        row("Going to unsorted/:", s.to_unsorted, "(no capture date)");
    }
    if s.stamped > 0 {
        row(
            "Date added to name:",
            s.stamped,
            "(no date in original name)",
        );
    }
    if !plan.unsupported.is_empty() {
        row(
            "Unsupported (left as-is):",
            plan.unsupported.len(),
            &format!("({})", ext_summary(&plan.unsupported)),
        );
    }
    println!(
        "  Date from: metadata {} · filename {} · mtime {}",
        s.dated_metadata, s.dated_filename, s.dated_mtime
    );
    println!();
}

/// Planned mappings as an aligned table: type, size, where the date came
/// from, how the entry was resolved (skips included), and the paths.
pub fn write_mappings(plan: &Plan, out: &mut dyn std::io::Write) -> std::io::Result<()> {
    use crate::model::{DateSource, MediaKind, Resolution};

    let kind_label = |k: MediaKind| match k {
        MediaKind::Photo => "photo",
        MediaKind::Raw => "raw",
        MediaKind::Video => "video",
        MediaKind::Audio => "audio",
    };
    let date_label = |d: Option<DateSource>| match d {
        Some(DateSource::Metadata) => "metadata",
        Some(DateSource::LivePhotoPair) => "live-pair",
        Some(DateSource::Filename) => "filename",
        Some(DateSource::Mtime) => "mtime",
        None => "-",
    };
    let resolution_label = |r: Resolution| match r {
        Resolution::Fresh => "new".to_string(),
        Resolution::Renamed(n) => format!("renamed _{n}"),
        Resolution::Overwrite => "overwrite".to_string(),
        Resolution::SkipDuplicate => "skip: duplicate".to_string(),
        Resolution::SkipConflict => "skip: conflict".to_string(),
        Resolution::SkipNoDate => "skip: no date".to_string(),
    };

    let mut rows: Vec<[String; 7]> = Vec::with_capacity(plan.entries.len());
    for e in &plan.entries {
        // SkipNoDate has no computed destination (dest == src placeholder).
        let dest = if e.resolution == Resolution::SkipNoDate {
            "-".to_string()
        } else {
            e.dest.display().to_string()
        };
        let date = match e.taken {
            Some(t) => t.when.format("%Y-%m-%d %H:%M:%S").to_string(),
            None => "-".to_string(),
        };
        rows.push([
            kind_label(e.kind).to_string(),
            human_bytes(e.size),
            date,
            date_label(e.taken.map(|t| t.source)).to_string(),
            resolution_label(e.resolution),
            e.src.display().to_string(),
            dest,
        ]);
    }

    const HEADER: [&str; 7] = [
        "TYPE",
        "SIZE",
        "DATE",
        "DATE FROM",
        "RESOLUTION",
        "SOURCE",
        "DESTINATION",
    ];
    let mut widths: [usize; 7] = HEADER.map(str::len);
    for row in &rows {
        for (w, cell) in widths.iter_mut().zip(row) {
            *w = (*w).max(cell.len());
        }
    }

    let write_row = |out: &mut dyn std::io::Write, cells: [&str; 7]| -> std::io::Result<()> {
        // SIZE is right-aligned; the last column carries no trailing padding.
        writeln!(
            out,
            "{:<tw$}  {:>sw$}  {:<cw$}  {:<dw$}  {:<rw$}  {:<pw$}  {}",
            cells[0],
            cells[1],
            cells[2],
            cells[3],
            cells[4],
            cells[5],
            cells[6],
            tw = widths[0],
            sw = widths[1],
            cw = widths[2],
            dw = widths[3],
            rw = widths[4],
            pw = widths[5],
        )
    };

    write_row(out, HEADER)?;
    for row in &rows {
        write_row(
            out,
            [
                &row[0], &row[1], &row[2], &row[3], &row[4], &row[5], &row[6],
            ],
        )?;
    }
    writeln!(out)
}

pub fn summary(plan: &Plan, outcome: &ExecOutcome, copy: bool, elapsed: Duration) {
    let s = &plan.stats;
    let verb = if copy { "Copied" } else { "Moved" };
    println!();
    println!(
        "{verb} {} ({}) in {}",
        files_n(outcome.transferred),
        human_bytes(outcome.bytes),
        human_duration(elapsed)
    );
    let skipped = s.skipped_duplicates + s.skipped_conflicts + s.skipped_no_date;
    if skipped > 0 {
        let mut parts = Vec::new();
        if s.skipped_duplicates > 0 {
            parts.push(format!("{} duplicates", s.skipped_duplicates));
        }
        if s.skipped_conflicts > 0 {
            parts.push(format!("{} conflicts", s.skipped_conflicts));
        }
        if s.skipped_no_date > 0 {
            parts.push(format!("{} without a date", s.skipped_no_date));
        }
        println!("Skipped {}: {}", files_n(skipped), parts.join(", "));
    }
    if s.renamed > 0 {
        println!("Renamed {} to avoid name conflicts", files_n(s.renamed));
    }
    if !outcome.errors.is_empty() {
        println!("Errors ({}):", outcome.errors.len());
        for (path, err) in &outcome.errors {
            println!("  {}: {}", path.display(), err);
        }
    }
}

fn ext_summary(paths: &[std::path::PathBuf]) -> String {
    let mut exts: Vec<String> = paths
        .iter()
        .filter_map(|p| p.extension().and_then(|e| e.to_str()))
        .map(|e| format!(".{}", e.to_ascii_lowercase()))
        .collect();
    exts.sort();
    exts.dedup();
    let shown: Vec<_> = exts.iter().take(5).cloned().collect();
    let mut out = shown.join(", ");
    if exts.len() > 5 {
        out.push_str(", …");
    }
    if out.is_empty() {
        out.push_str("no extension");
    }
    out
}

fn files_n(n: usize) -> String {
    if n == 1 {
        "1 file".to_string()
    } else {
        format!("{n} files")
    }
}

pub fn human_bytes(b: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = b as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{b} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn human_duration(d: Duration) -> String {
    let secs = d.as_secs();
    if secs >= 60 {
        format!("{}m {}s", secs / 60, secs % 60)
    } else if secs >= 10 {
        format!("{secs}s")
    } else {
        format!("{:.1}s", d.as_secs_f64())
    }
}
