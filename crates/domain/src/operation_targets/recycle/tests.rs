use super::*;
use std::fs;

fn archive_fixture() -> (tempfile::TempDir, ArchiveTargets) {
    let fixture = tempfile::tempdir().unwrap();
    fs::write(fixture.path().join("Book.epub"), b"book bytes").unwrap();
    fs::create_dir(fixture.path().join("Series")).unwrap();
    fs::write(
        fixture.path().join("Series").join("Inner.epub"),
        b"inner bytes",
    )
    .unwrap();
    fs::write(fixture.path().join("Series").join("notes.txt"), b"notes").unwrap();
    fs::write(fixture.path().join("Other.epub"), b"unrelated").unwrap();
    let archive = ArchiveTargets::open(fixture.path()).unwrap();
    (fixture, archive)
}

/// Remove only the disposable item this test recycled and its Recycle Bin index.
fn purge(recycled: &Path) {
    let name = recycled.file_name().unwrap().to_str().unwrap();
    let parent = recycled.parent().unwrap();
    assert!(name.starts_with("$R"), "{recycled:?}");
    assert!(
        parent
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|bin| bin.eq_ignore_ascii_case("$Recycle.Bin")),
        "{recycled:?}"
    );
    if recycled.is_dir() {
        fs::remove_dir_all(recycled).unwrap();
    } else {
        fs::remove_file(recycled).unwrap();
    }
    fs::remove_file(parent.join(format!("$I{}", &name[2..]))).unwrap();
}

fn recycled(outcome: io::Result<RecycleOutcome>) -> PathBuf {
    match outcome.unwrap() {
        RecycleOutcome::Recycled(path) => path,
        other => panic!("expected a confirmed Recycle Bin item, got {other:?}"),
    }
}

#[test]
fn an_epub_and_a_folder_with_its_contents_move_to_the_recycle_bin() {
    let (fixture, archive) = archive_fixture();
    let root = fixture.path();

    let book = archive.change_epub(Path::new("Book.epub")).unwrap();
    let book = recycled(book.recycle(|| false));
    let book_bytes = fs::read(&book);
    purge(&book);
    assert_eq!(book_bytes.unwrap(), b"book bytes");
    assert!(!root.join("Book.epub").exists());

    let series = archive.change_folder(Path::new("Series")).unwrap();
    let series = recycled(series.recycle(|| false));
    let contents = (
        fs::read(series.join("Inner.epub")),
        fs::read(series.join("notes.txt")),
    );
    purge(&series);
    assert_eq!(contents.0.unwrap(), b"inner bytes");
    assert_eq!(contents.1.unwrap(), b"notes");
    assert!(!root.join("Series").exists());

    assert_eq!(fs::read(root.join("Other.epub")).unwrap(), b"unrelated");
}

#[test]
fn an_os_failure_keeps_the_target_without_another_removal() {
    let (fixture, archive) = archive_fixture();
    let path = fixture.path().join("Book.epub");
    let target = archive.change_epub(Path::new("Book.epub")).unwrap();
    // Another program holds the file without delete sharing.
    let holder = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&path)
        .unwrap();

    let outcome = target.recycle(|| false).unwrap();

    assert!(
        matches!(outcome, RecycleOutcome::Kept(NotRecycled::Failed(_))),
        "{outcome:?}"
    );
    drop(holder);
    assert_eq!(fs::read(&path).unwrap(), b"book bytes");
    assert_eq!(
        fs::read(fixture.path().join("Other.epub")).unwrap(),
        b"unrelated"
    );
}

#[test]
fn a_folder_with_a_held_child_is_kept_whole() {
    let (fixture, archive) = archive_fixture();
    let series = fixture.path().join("Series");
    let target = archive.change_folder(Path::new("Series")).unwrap();
    let holder = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(series.join("notes.txt"))
        .unwrap();

    let outcome = target.recycle(|| false).unwrap();
    drop(holder);

    // Windows 11 refuses the whole same-volume folder move. `Kept` is only
    // valid because the free child is also still in place.
    assert!(
        matches!(outcome, RecycleOutcome::Kept(NotRecycled::Failed(_))),
        "{outcome:?}"
    );
    assert_eq!(fs::read(series.join("Inner.epub")).unwrap(), b"inner bytes");
    assert_eq!(fs::read(series.join("notes.txt")).unwrap(), b"notes");
    assert_eq!(
        fs::read(fixture.path().join("Other.epub")).unwrap(),
        b"unrelated"
    );
}

#[test]
fn an_item_windows_would_delete_permanently_is_refused() {
    // Network paths have no Recycle Bin. FOF_NO_UI alone deletes them permanently.
    let fixture = tempfile::tempdir().unwrap();
    let local = fixture.path().canonicalize().unwrap();
    let local = local.to_str().unwrap();
    let local = local.strip_prefix(r"\\?\").unwrap_or(local);
    let (drive, rest) = local.split_once(r":\").unwrap();
    let share = PathBuf::from(format!(r"\\localhost\{drive}$\{rest}"));
    fs::write(fixture.path().join("Book.epub"), b"book bytes").unwrap();
    fs::create_dir(fixture.path().join("Series")).unwrap();
    fs::write(fixture.path().join("Series").join("Inner.epub"), b"inner").unwrap();
    let archive = ArchiveTargets::open(&share).unwrap_or_else(|error| {
        panic!("this check requires the local administrative share {share:?}: {error}")
    });

    let book = archive.change_epub(Path::new("Book.epub")).unwrap();
    let series = archive.change_folder(Path::new("Series")).unwrap();
    for outcome in [book.recycle(|| false), series.recycle(|| false)] {
        let outcome = outcome.unwrap();
        assert!(
            matches!(outcome, RecycleOutcome::Kept(NotRecycled::PermanentOnly)),
            "{outcome:?}"
        );
    }

    assert_eq!(
        fs::read(fixture.path().join("Book.epub")).unwrap(),
        b"book bytes"
    );
    assert_eq!(
        fs::read(fixture.path().join("Series").join("Inner.epub")).unwrap(),
        b"inner"
    );
}

#[test]
fn cancelled_and_changed_targets_are_not_removed() {
    let (fixture, archive) = archive_fixture();
    let root = fixture.path();

    let book = archive.change_epub(Path::new("Book.epub")).unwrap();
    assert!(matches!(
        book.recycle(|| true).unwrap(),
        RecycleOutcome::Kept(NotRecycled::Cancelled)
    ));
    assert_eq!(fs::read(root.join("Book.epub")).unwrap(), b"book bytes");

    fs::write(root.join("Book.epub"), b"edited after selection").unwrap();
    let error = book.recycle(|| false).unwrap_err();
    assert!(
        error
            .get_ref()
            .is_some_and(|inner| inner.is::<ChangedTarget>())
    );
    assert_eq!(
        fs::read(root.join("Book.epub")).unwrap(),
        b"edited after selection"
    );

    let series = archive.change_folder(Path::new("Series")).unwrap();
    fs::write(root.join("Series").join("Added.epub"), b"added").unwrap();
    let error = series.recycle(|| false).unwrap_err();
    assert!(
        error
            .get_ref()
            .is_some_and(|inner| inner.is::<ChangedTarget>())
    );
    assert_eq!(
        fs::read(root.join("Series").join("Added.epub")).unwrap(),
        b"added"
    );
}

#[test]
fn only_archive_change_targets_can_be_recycled() {
    let (fixture, archive) = archive_fixture();
    let external = tempfile::tempdir().unwrap();
    let selected = external.path().join("Selected.epub");
    fs::write(&selected, b"selected").unwrap();

    let refused = [
        ExistingTarget::import_source(&selected, ImportMode::Copy).unwrap(),
        ExistingTarget::import_source(&selected, ImportMode::Move).unwrap(),
    ];
    for target in refused {
        let error = target.recycle(|| false).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
    for name in ["", r"..\Book.epub", ".archeion", r"Series\..\Book.epub"] {
        assert!(archive.change_folder(Path::new(name)).is_err(), "{name}");
    }
    assert_eq!(fs::read(&selected).unwrap(), b"selected");
    assert_eq!(
        fs::read(fixture.path().join("Book.epub")).unwrap(),
        b"book bytes"
    );
}
