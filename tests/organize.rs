use std::fs;
use std::path::{Path, PathBuf};

use assert_cmd::Command;
use predicates::str::contains;
use tempfile::TempDir;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

struct World {
    _tmp: TempDir,
    src: PathBuf,
    lib: PathBuf,
}

fn world() -> World {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("src");
    let lib = tmp.path().join("lib");
    fs::create_dir_all(&src).unwrap();
    World {
        src,
        lib,
        _tmp: tmp,
    }
}

fn stage(w: &World, fixture_name: &str, as_name: &str) {
    fs::copy(fixture(fixture_name), w.src.join(as_name)).unwrap();
}

fn sifter() -> Command {
    Command::cargo_bin("sifter").unwrap()
}

fn organize(w: &World, extra: &[&str]) -> assert_cmd::assert::Assert {
    sifter()
        .arg("organize")
        .arg(&w.src)
        .arg(&w.lib)
        .args(extra)
        .assert()
}

#[test]
fn organizes_by_capture_date() {
    let w = world();
    stage(&w, "exif_2021.jpg", "exif_2021.jpg");
    stage(&w, "video_2020.mp4", "video_2020.mp4");
    stage(&w, "audio_2019.mp3", "audio_2019.mp3");
    stage(&w, "noexif.jpg", "IMG_20230101_120000.jpg"); // date from filename

    organize(&w, &["--yes"]).success();

    assert!(w.lib.join("2021/06/exif_2021.jpg").is_file());
    assert!(w.lib.join("2020/02/video_2020.mp4").is_file());
    assert!(w.lib.join("2019/08/audio_2019.mp3").is_file());
    assert!(w.lib.join("2023/01/IMG_20230101_120000.jpg").is_file());
    // Default mode moves: sources are gone.
    assert!(!w.src.join("exif_2021.jpg").exists());
}

#[test]
fn undated_files_follow_on_no_date() {
    let w = world();
    stage(&w, "noexif.jpg", "noexif.jpg");

    // Default: skip, source stays.
    organize(&w, &["--yes"])
        .success()
        .stdout(contains("Nothing to do."));
    assert!(w.src.join("noexif.jpg").is_file());
    assert!(!w.lib.exists());

    // Unsorted: lands flat under unsorted/.
    organize(&w, &["--yes", "--on-no-date", "unsorted"]).success();
    assert!(w.lib.join("unsorted/noexif.jpg").is_file());
}

#[test]
fn dry_run_changes_nothing() {
    let w = world();
    stage(&w, "exif_2021.jpg", "exif_2021.jpg");

    organize(&w, &["--dry-run"])
        .success()
        .stdout(contains("Dry run: no files were changed."));

    assert!(w.src.join("exif_2021.jpg").is_file());
    assert!(!w.lib.exists());
}

#[test]
fn copy_preserves_source_and_second_run_skips_duplicates() {
    let w = world();
    stage(&w, "exif_2021.jpg", "exif_2021.jpg");

    organize(&w, &["--yes", "--copy"]).success();
    assert!(w.src.join("exif_2021.jpg").is_file());
    assert!(w.lib.join("2021/06/exif_2021.jpg").is_file());

    organize(&w, &["--yes", "--copy"])
        .success()
        .stdout(contains("Already in library:").and_contains("Nothing to do."));
}

#[test]
fn conflicts_default_to_skip_and_rename_adds_suffix() {
    let w = world();
    stage(&w, "exif_2021.jpg", "exif_2021.jpg");
    let occupied = w.lib.join("2021/06");
    fs::create_dir_all(&occupied).unwrap();
    fs::write(occupied.join("exif_2021.jpg"), b"different bytes").unwrap();

    organize(&w, &["--yes", "--copy"]).success();
    // Default skip: destination untouched, source still present.
    assert_eq!(
        fs::read(occupied.join("exif_2021.jpg")).unwrap(),
        b"different bytes"
    );
    assert!(!occupied.join("exif_2021_1.jpg").exists());

    organize(&w, &["--yes", "--copy", "--on-conflict", "rename"]).success();
    assert!(occupied.join("exif_2021_1.jpg").is_file());
    assert_eq!(
        fs::read(occupied.join("exif_2021.jpg")).unwrap(),
        b"different bytes"
    );
}

#[test]
fn live_photo_pair_lands_together() {
    let w = world();
    // Photo says 2021-06, its .mov partner says 2022-01; the pair must follow the photo.
    stage(&w, "exif_2021.jpg", "IMG_5.jpg");
    stage(&w, "live_partner.mov", "IMG_5.mov");

    organize(&w, &["--yes"])
        .success()
        .stdout(contains("Live Photo pairs: 1"));
    assert!(w.lib.join("2021/06/IMG_5.jpg").is_file());
    assert!(w.lib.join("2021/06/IMG_5.mov").is_file());
    assert!(!w.lib.join("2022").exists());
}

#[test]
fn stamp_date_appends_capture_date_to_undated_names() {
    let w = world();
    stage(&w, "exif_2021.jpg", "exif_2021.jpg");
    stage(&w, "noexif.jpg", "IMG_20230101_120000.jpg");

    organize(&w, &["--yes", "--stamp-date"]).success();

    // No date in the name: the capture date is appended.
    assert!(w
        .lib
        .join("2021/06/exif_2021_20210615_103000.jpg")
        .is_file());
    // Name already carries a date: left as it was.
    assert!(w.lib.join("2023/01/IMG_20230101_120000.jpg").is_file());
}

#[test]
fn custom_template() {
    let w = world();
    stage(&w, "exif_2021.jpg", "exif_2021.jpg");

    organize(
        &w,
        &["--yes", "--template", "{type}/{year}/{year}-{month}-{day}"],
    )
    .success();
    assert!(w.lib.join("Photos/2021/2021-06-15/exif_2021.jpg").is_file());
}

#[test]
fn top_level_by_default_recursive_with_flag() {
    let w = world();
    let sub = w.src.join("DCIM/Camera");
    fs::create_dir_all(&sub).unwrap();
    fs::copy(fixture("exif_2021.jpg"), sub.join("nested.jpg")).unwrap();

    organize(&w, &["--dry-run"])
        .success()
        .stdout(contains("0 media files found"));
    organize(&w, &["--yes", "-r"]).success();
    assert!(w.lib.join("2021/06/nested.jpg").is_file());
}

#[test]
fn verbose_writes_mappings_to_file_instead_of_stdout() {
    let w = world();
    stage(&w, "exif_2021.jpg", "exif_2021.jpg");
    let log = w.src.parent().unwrap().join("mappings.log");
    let log_arg = format!("--verbose={}", log.display());

    organize(&w, &["--dry-run", &log_arg])
        .success()
        .stdout(contains("Wrote 1 planned mappings to"))
        .stdout(predicates::prelude::PredicateBooleanExt::not(contains(
            "2021/06/exif_2021.jpg",
        )));

    let logged = fs::read_to_string(&log).unwrap();
    let header = logged.lines().next().unwrap();
    for col in [
        "TYPE",
        "SIZE",
        "DATE",
        "DATE FROM",
        "RESOLUTION",
        "SOURCE",
        "DESTINATION",
    ] {
        assert!(header.contains(col), "missing column {col} in {header:?}");
    }
    let row = logged.lines().nth(1).unwrap();
    assert!(row.starts_with("photo"), "row: {row:?}");
    assert!(row.contains("2021-06-15 10:30:00"), "row: {row:?}");
    assert!(row.contains("metadata"), "row: {row:?}");
    assert!(row.contains("new"), "row: {row:?}");
    assert!(row.contains("2021/06/exif_2021.jpg"), "row: {row:?}");
}

#[test]
fn non_tty_without_yes_fails() {
    let w = world();
    stage(&w, "exif_2021.jpg", "exif_2021.jpg");

    organize(&w, &[])
        .failure()
        .code(1)
        .stderr(contains("--yes"));
    assert!(w.src.join("exif_2021.jpg").is_file());
}

#[test]
fn rejects_nested_source_and_destination() {
    let w = world();
    let inner = w.src.join("inner");
    fs::create_dir_all(&inner).unwrap();
    sifter()
        .arg("organize")
        .arg(&w.src)
        .arg(&inner)
        .arg("--yes")
        .assert()
        .failure()
        .stderr(contains("inside"));
}

#[test]
fn rejects_unknown_template_token() {
    let w = world();
    organize(&w, &["--yes", "--template", "{bogus}"])
        .failure()
        .stderr(contains("unknown template token"));
}

trait AndContains {
    fn and_contains(
        self,
        s: &str,
    ) -> predicates::boolean::AndPredicate<Self, predicates::str::ContainsPredicate, str>
    where
        Self: Sized + predicates::Predicate<str>;
}

impl<P: predicates::Predicate<str>> AndContains for P {
    fn and_contains(
        self,
        s: &str,
    ) -> predicates::boolean::AndPredicate<Self, predicates::str::ContainsPredicate, str> {
        predicates::prelude::PredicateBooleanExt::and(self, contains(s))
    }
}
