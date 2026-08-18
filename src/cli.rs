use std::path::PathBuf;

use anyhow::{bail, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};

#[derive(Parser, Debug)]
#[command(
    name = "sifter",
    version,
    about = "Organize photos, videos and audio into a date-structured library"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Catalog media files from a source folder into the library
    Organize(OrganizeArgs),
}

#[derive(Args, Debug)]
pub struct OrganizeArgs {
    /// Source folder (positional form)
    #[arg(value_name = "SRC", conflicts_with = "from")]
    pub src: Option<PathBuf>,

    /// Destination library folder (positional form)
    #[arg(value_name = "DEST", conflicts_with = "to")]
    pub dest: Option<PathBuf>,

    /// Source folder
    #[arg(long, value_name = "DIR")]
    pub from: Option<PathBuf>,

    /// Destination library folder
    #[arg(long, value_name = "DIR")]
    pub to: Option<PathBuf>,

    /// Show the plan without changing anything
    #[arg(short = 'n', long)]
    pub dry_run: bool,

    /// Copy files instead of moving them
    #[arg(short, long)]
    pub copy: bool,

    /// What to do when a different file with the same name exists in the destination
    #[arg(short, long, value_enum, default_value_t = ConflictStrategy::Skip)]
    pub on_conflict: ConflictStrategy,

    /// What to do with files whose capture date cannot be determined
    #[arg(short = 'd', long, value_enum, default_value_t = NoDateStrategy::Skip)]
    pub on_no_date: NoDateStrategy,

    /// Destination directory template; tokens: {year} {month} {day} {year_short} {month_name} {type}
    #[arg(short, long, default_value = "{year}/{month}")]
    pub template: String,

    /// Append the capture date to file names that don't already contain one
    #[arg(short, long)]
    pub stamp_date: bool,

    /// Scan subfolders of the source folder too
    #[arg(short, long)]
    pub recursive: bool,

    /// Skip the confirmation prompt
    #[arg(short, long)]
    pub yes: bool,

    /// List every planned src -> dest mapping; with =FILE, write the
    /// listing to that file instead of stdout
    #[arg(short, long, value_name = "FILE", num_args = 0..=1, require_equals = true)]
    pub verbose: Option<Option<PathBuf>>,
}

impl OrganizeArgs {
    /// Resolve the positional-or-flag source/destination pair.
    pub fn paths(&self) -> Result<(PathBuf, PathBuf)> {
        let src = match (&self.src, &self.from) {
            (Some(p), None) | (None, Some(p)) => p.clone(),
            (None, None) => {
                bail!("missing source folder: pass it as the first argument or with --from")
            }
            (Some(_), Some(_)) => unreachable!("clap conflicts_with"),
        };
        let dest = match (&self.dest, &self.to) {
            (Some(p), None) | (None, Some(p)) => p.clone(),
            (None, None) => {
                bail!("missing destination folder: pass it as the second argument or with --to")
            }
            (Some(_), Some(_)) => unreachable!("clap conflicts_with"),
        };
        Ok((src, dest))
    }
}

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictStrategy {
    /// Leave the source file in place
    Skip,
    /// Append _1, _2, ... before the extension
    Rename,
    /// Replace the destination file
    Overwrite,
    /// Decide per file interactively
    Ask,
}

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoDateStrategy {
    /// Leave the source file in place
    Skip,
    /// Fall back to the file's modification time
    Mtime,
    /// Put the file into <DEST>/unsorted/
    Unsorted,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(args)
    }

    #[test]
    fn positional_and_flag_forms() {
        let cli = parse(&["sifter", "organize", "/a", "/b"]).unwrap();
        let Command::Organize(o) = cli.command;
        assert_eq!(o.paths().unwrap(), ("/a".into(), "/b".into()));

        let cli = parse(&["sifter", "organize", "--from", "/a", "--to", "/b"]).unwrap();
        let Command::Organize(o) = cli.command;
        assert_eq!(o.paths().unwrap(), ("/a".into(), "/b".into()));
    }

    #[test]
    fn mixing_positional_and_flag_is_rejected() {
        assert!(parse(&["sifter", "organize", "/a", "--from", "/x", "/b"]).is_err());
    }

    #[test]
    fn missing_dest_is_reported() {
        let cli = parse(&["sifter", "organize", "/a"]).unwrap();
        let Command::Organize(o) = cli.command;
        assert!(o.paths().is_err());
    }

    #[test]
    fn defaults() {
        let cli = parse(&["sifter", "organize", "/a", "/b"]).unwrap();
        let Command::Organize(o) = cli.command;
        assert_eq!(o.on_conflict, ConflictStrategy::Skip);
        assert_eq!(o.on_no_date, NoDateStrategy::Skip);
        assert_eq!(o.template, "{year}/{month}");
        assert!(!o.copy && !o.recursive && !o.dry_run);
        assert!(o.verbose.is_none());
    }

    #[test]
    fn verbose_with_and_without_file() {
        let cli = parse(&["sifter", "organize", "/a", "/b", "-v"]).unwrap();
        let Command::Organize(o) = cli.command;
        assert_eq!(o.verbose, Some(None));

        let cli = parse(&["sifter", "organize", "/a", "/b", "--verbose=map.log"]).unwrap();
        let Command::Organize(o) = cli.command;
        assert_eq!(o.verbose, Some(Some("map.log".into())));

        // Without '=', the value must not swallow a positional.
        let cli = parse(&["sifter", "organize", "-v", "/a", "/b"]).unwrap();
        let Command::Organize(o) = cli.command;
        assert_eq!(o.verbose, Some(None));
        assert_eq!(o.paths().unwrap(), ("/a".into(), "/b".into()));
    }
}
