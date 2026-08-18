use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use indicatif::{ProgressBar, ProgressStyle};

use crate::cli::{ConflictStrategy, NoDateStrategy, OrganizeArgs};
use crate::commands::ExitStatus;
use crate::executor;
use crate::metadata::DateExtractor;
use crate::model::{DateSource, DateTaken, MediaFile};
use crate::planner::{self, AskChoice, FsProbe, PlannerConfig};
use crate::report;
use crate::scanner;
use crate::template::PathTemplate;

pub fn run(args: &OrganizeArgs) -> Result<ExitStatus> {
    let (src, dest) = args.paths()?;
    let template = PathTemplate::parse(&args.template)?;
    validate_paths(&src, &dest)?;

    let interactive = std::io::stdin().is_terminal();
    if args.on_conflict == ConflictStrategy::Ask && args.yes {
        bail!("--on-conflict ask cannot be combined with --yes");
    }
    if args.on_conflict == ConflictStrategy::Ask && !interactive {
        bail!("--on-conflict ask needs an interactive terminal");
    }

    // Scan
    print!("Scanning {} ... ", src.display());
    std::io::stdout().flush().ok();
    let scan = scanner::scan(&src, args.recursive)?;
    println!("{} media files found", scan.media.len());
    for (path, err) in &scan.errors {
        eprintln!("warning: cannot read {}: {err}", path.display());
    }
    if scan.media.is_empty() && scan.unsupported.is_empty() {
        println!("Nothing to do.");
        return Ok(ExitStatus::Ok);
    }

    // Extract dates
    let files = extract_dates(scan.media, args.on_no_date)?;

    // Plan
    let mut files = files;
    planner::pair_live_photos(&mut files);
    let cfg = PlannerConfig {
        dest_root: &dest,
        template: &template,
        on_conflict: args.on_conflict,
        on_no_date: args.on_no_date,
        stamp_date: args.stamp_date,
    };
    let plan = match planner::build_plan(&files, scan.unsupported, &cfg, &FsProbe, &mut ask_user) {
        Ok(plan) => plan,
        Err(e) if e.is::<planner::Aborted>() => {
            println!("Aborted.");
            return Ok(ExitStatus::Aborted);
        }
        Err(e) => return Err(e),
    };

    // Preflight report
    report::preflight(
        &plan,
        &dest,
        &args.template,
        args.copy,
        args.on_conflict,
        args.on_no_date,
    );
    match &args.verbose {
        None => {}
        Some(None) => {
            report::write_mappings(&plan, &mut std::io::stdout().lock())
                .context("writing mappings to stdout")?;
        }
        Some(Some(log_path)) => {
            let mut file = std::fs::File::create(log_path)
                .with_context(|| format!("creating log file {}", log_path.display()))?;
            report::write_mappings(&plan, &mut file)
                .with_context(|| format!("writing mappings to {}", log_path.display()))?;
            println!(
                "Wrote {} planned mappings to {}",
                plan.entries.len(),
                log_path.display()
            );
        }
    }

    if plan.actionable_count() == 0 {
        println!("Nothing to do.");
        return Ok(ExitStatus::Ok);
    }
    if args.dry_run {
        println!("Dry run: no files were changed.");
        return Ok(ExitStatus::Ok);
    }

    // Confirm
    if !args.yes {
        if !interactive {
            bail!("not a terminal; pass --yes to run non-interactively (or --dry-run to preview)");
        }
        if !confirm(&format!(
            "Proceed with {} {} files? [y/N] ",
            if args.copy { "copying" } else { "moving" },
            plan.actionable_count()
        ))? {
            println!("Aborted.");
            return Ok(ExitStatus::Aborted);
        }
    }

    // Execute
    let started = Instant::now();
    let bar = progress_bar(plan.actionable_count() as u64);
    let outcome = executor::execute(&plan, args.copy, |entry| {
        bar.set_message(
            entry
                .src
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        );
        bar.inc(1);
    });
    bar.finish_and_clear();

    report::summary(&plan, &outcome, args.copy, started.elapsed());
    if outcome.errors.is_empty() {
        Ok(ExitStatus::Ok)
    } else {
        Ok(ExitStatus::PartialErrors)
    }
}

fn validate_paths(src: &Path, dest: &Path) -> Result<()> {
    anyhow::ensure!(src.is_dir(), "source is not a directory: {}", src.display());
    let src_abs = std::path::absolute(src).context("resolving source path")?;
    let dest_abs = std::path::absolute(dest).context("resolving destination path")?;
    let src_canon = src_abs.canonicalize().unwrap_or(src_abs);
    // Destination may not exist yet; canonicalize as far as it goes.
    let dest_canon = dest_abs.canonicalize().unwrap_or(dest_abs);
    if src_canon == dest_canon {
        bail!("source and destination are the same directory");
    }
    if dest_canon.starts_with(&src_canon) {
        bail!(
            "destination {} is inside source {}",
            dest_canon.display(),
            src_canon.display()
        );
    }
    if src_canon.starts_with(&dest_canon) {
        bail!(
            "source {} is inside destination {}",
            src_canon.display(),
            dest_canon.display()
        );
    }
    Ok(())
}

fn extract_dates(
    scanned: Vec<scanner::ScannedFile>,
    on_no_date: NoDateStrategy,
) -> Result<Vec<MediaFile>> {
    let bar = progress_bar(scanned.len() as u64);
    bar.set_prefix("Reading metadata");
    let mut extractor = DateExtractor::new();
    let mut files = Vec::with_capacity(scanned.len());
    for sf in scanned {
        bar.set_message(
            sf.path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        );
        let mut taken = extractor
            .extract(&sf.path, sf.kind)
            .map(|(when, source)| DateTaken { when, source });
        if taken.is_none() && on_no_date == NoDateStrategy::Mtime {
            taken = mtime_of(&sf.path).map(|when| DateTaken {
                when,
                source: DateSource::Mtime,
            });
        }
        files.push(MediaFile {
            path: sf.path,
            kind: sf.kind,
            size: sf.size,
            taken,
            live_pair: None,
        });
        bar.inc(1);
    }
    bar.finish_and_clear();
    Ok(files)
}

fn mtime_of(path: &Path) -> Option<chrono::NaiveDateTime> {
    let modified = path.metadata().ok()?.modified().ok()?;
    let dt: chrono::DateTime<chrono::Local> = modified.into();
    Some(dt.naive_local())
}

fn progress_bar(len: u64) -> ProgressBar {
    let bar = ProgressBar::new(len);
    bar.set_style(
        ProgressStyle::with_template("{prefix} [{bar:30}] {pos}/{len} {msg}")
            .expect("static template")
            .progress_chars("##-"),
    );
    bar
}

fn confirm(prompt: &str) -> Result<bool> {
    print!("{prompt}");
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    let answer = line.trim().to_ascii_lowercase();
    Ok(answer == "y" || answer == "yes")
}

fn ask_user(src: &Path, dest: &Path) -> AskChoice {
    loop {
        print!(
            "Conflict: {} already exists (different content than {}).\n\
             [r]ename / [s]kip / [o]verwrite / [a]ll-rename / [q]uit: ",
            dest.display(),
            src.display()
        );
        std::io::stdout().flush().ok();
        let mut line = String::new();
        if std::io::stdin().lock().read_line(&mut line).is_err() {
            return AskChoice::Quit;
        }
        match line.trim().to_ascii_lowercase().as_str() {
            "r" | "rename" => return AskChoice::Rename,
            "s" | "skip" => return AskChoice::Skip,
            "o" | "overwrite" => return AskChoice::Overwrite,
            "a" | "all" | "all-rename" => return AskChoice::AllRename,
            "q" | "quit" => return AskChoice::Quit,
            _ => println!("Unrecognized answer."),
        }
    }
}
