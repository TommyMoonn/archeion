use super::{ROOT, interrupt_child};
use crate::operation_targets::{
    ArchiveTargets, EpubEffect, EpubOperations, EpubOutcome, EpubSettlement, ExistingTarget,
    ImportMode,
};
use std::{
    cell::Cell,
    env, fs, io,
    path::{Path, PathBuf},
};

// Minimal repository-authored EPUBs with the same identifier and distinct titles.
const ORIGINAL: &[u8] = include_bytes!("../../tests/fixtures/original.epub");
const REPLACEMENT: &[u8] = include_bytes!("../../tests/fixtures/replacement.epub");
const ATTEMPT: u64 = 23;
const BOOK: &str = "books/Example publication.epub";

#[test]
fn import_child() {
    if let Some(root) = env::var_os(ROOT) {
        import(Path::new(&root), ATTEMPT, || false).unwrap();
        panic!("the requested import interruption was not reached");
    }
}

#[test]
fn replacement_child() {
    if let Some(root) = env::var_os(ROOT) {
        replace(Path::new(&root), ATTEMPT, || false).unwrap();
        panic!("the requested replacement interruption was not reached");
    }
}

#[test]
fn previous_replacement_child() {
    if let Some(root) = env::var_os(ROOT) {
        replace(Path::new(&root), ATTEMPT - 1, || false).unwrap();
        panic!("the requested previous replacement interruption was not reached");
    }
}

#[test]
fn recovery_child() {
    if let Some(root) = env::var_os(ROOT) {
        open(Path::new(&root)).recover().unwrap();
        panic!("the requested recovery interruption was not reached");
    }
}

fn cut(root: &Path, child: &str, target: &str, stage: &str) {
    interrupt_child(
        root,
        &format!("storage_fault::epub_operations::{child}_child"),
        target,
        stage,
    );
}

#[test]
fn copy_import_reconciles_real_boundaries_without_copying_again() {
    for (target, boundary, installed, published) in [
        ("epub-operation", "claimed", false, false),
        ("epub-operation", "staged", false, false),
        ("intent.json", "file-ready", false, false),
        ("epub-operation", "prepared", false, false),
        ("epub-operation", "installed", true, false),
        ("receipt.json", "file-ready", true, false),
        ("epub-operation", "published", true, true),
    ] {
        let fixture = setup(false);
        let root = fixture.path();
        cut(root, "import", target, boundary);
        assert_eq!(journal(root).join("receipt.json").exists(), published);
        assert_eq!(book(root).exists(), installed, "{target} {boundary}");
        let result = settled(open(root).recover().unwrap().unwrap());
        if installed {
            assert_applied(result, if published { Some(false) } else { None });
        } else {
            assert_eq!(result, EpubSettlement::Interrupted);
            assert!(!book(root).exists());
            assert_applied(
                settled(import(root, ATTEMPT + 1, || false).unwrap()),
                Some(false),
            );
        }
        assert!(open(root).recover().unwrap().is_none());
        assert_eq!(fs::read(book(root)).unwrap(), REPLACEMENT);
        assert_eq!(fs::read(root.join("source.epub")).unwrap(), REPLACEMENT);
    }
}

#[test]
fn replacement_uses_live_original_and_reconciles_the_installed_bytes() {
    for (target, boundary, installed, published) in [
        ("epub-operation", "staged", false, false),
        ("epub-operation", "prepared", false, false),
        ("epub-operation", "installed", true, false),
        ("receipt.json", "file-ready", true, false),
        ("epub-operation", "published", true, true),
    ] {
        let fixture = setup(true);
        let root = fixture.path();
        cut(root, "replacement", target, boundary);
        let result = settled(open(root).recover().unwrap().unwrap());
        if installed {
            assert_applied(result, if published { Some(false) } else { None });
        } else {
            assert_eq!(result, EpubSettlement::Interrupted);
            assert_eq!(fs::read(book(root)).unwrap(), ORIGINAL);
            assert_eq!(
                fs::read(journal(root).join("candidate.epub")).unwrap(),
                REPLACEMENT
            );
            assert_applied(
                settled(replace(root, ATTEMPT + 1, || false).unwrap()),
                Some(false),
            );
        }
        assert!(open(root).recover().unwrap().is_none());
        let applied_id = if installed { ATTEMPT } else { ATTEMPT + 1 };
        assert_eq!(
            fs::read(attempt_dir(root, applied_id).join("original.epub")).unwrap(),
            ORIGINAL
        );
        assert_eq!(fs::read(book(root)).unwrap(), REPLACEMENT);
        assert_eq!(fs::read(root.join("source.epub")).unwrap(), REPLACEMENT);
        assert_eq!(
            fs::read(archive(root).join("unrelated.epub")).unwrap(),
            b"untouched"
        );
    }
}

#[test]
fn interrupted_replacement_respects_a_conflict_and_restores_the_original_once() {
    let fixture = setup(true);
    let root = fixture.path();
    cut(root, "replacement", "epub-operation", "original-secured");
    assert!(!book(root).exists());
    let original = journal(root).join("original.epub");
    assert_eq!(fs::read(&original).unwrap(), ORIGINAL);
    assert_eq!(
        fs::read(journal(root).join("candidate.epub")).unwrap(),
        REPLACEMENT
    );
    // Even exactly the expected bytes at a different file ID are a conflict.
    fs::write(book(root), REPLACEMENT).unwrap();
    for _ in 0..2 {
        assert!(matches!(
            open(root).recover().unwrap().unwrap(),
            EpubOutcome::RecoveryRequired {
                attempt: ATTEMPT,
                effect: EpubEffect::OriginalSecured,
                ..
            }
        ));
        assert_eq!(fs::read(book(root)).unwrap(), REPLACEMENT);
        assert_eq!(fs::read(&original).unwrap(), ORIGINAL);
    }

    let unrelated = targets(root)
        .new_epub(Path::new("unrelated-new.epub"))
        .unwrap();
    assert_eq!(
        open(root)
            .copy_import(ATTEMPT + 1, &source(root), &unrelated, || false)
            .unwrap_err()
            .kind(),
        io::ErrorKind::WouldBlock
    );
    assert!(!archive(root).join("unrelated-new.epub").exists());

    fs::remove_file(book(root)).unwrap();
    cut(root, "recovery", "epub-operation", "restored");
    assert_eq!(fs::read(book(root)).unwrap(), ORIGINAL);
    assert!(!original.exists());
    assert_eq!(
        settled(open(root).recover().unwrap().unwrap()),
        EpubSettlement::Restored
    );
    assert!(open(root).recover().unwrap().is_none());
    assert_eq!(
        open(root).receipt(ATTEMPT).unwrap(),
        Some(EpubSettlement::Restored)
    );
    assert_eq!(fs::read(book(root)).unwrap(), ORIGINAL);
    assert_applied(
        settled(replace(root, ATTEMPT + 1, || false).unwrap()),
        Some(false),
    );
    assert_eq!(fs::read(book(root)).unwrap(), REPLACEMENT);
}

#[test]
fn copy_never_overwrites_a_name_claimed_after_authorization() {
    let fixture = setup(false);
    let root = fixture.path();
    let polls = Cell::new(0);
    let result = import(root, ATTEMPT, || {
        let poll = polls.get();
        polls.set(poll + 1);
        if poll == 1 {
            fs::write(book(root), b"late occupant").unwrap();
        }
        false
    })
    .unwrap();
    assert!(matches!(
        result,
        EpubOutcome::RecoveryRequired { attempt: ATTEMPT, effect: EpubEffect::None, error }
            if error.kind() == io::ErrorKind::AlreadyExists
    ));
    assert!(matches!(
        open(root).recover().unwrap(),
        Some(EpubOutcome::RecoveryRequired { .. })
    ));
    assert_eq!(fs::read(book(root)).unwrap(), b"late occupant");
    assert_eq!(
        fs::read(journal(root).join("candidate.epub")).unwrap(),
        REPLACEMENT
    );
    fs::remove_file(book(root)).unwrap();
    assert_eq!(
        settled(open(root).recover().unwrap().unwrap()),
        EpubSettlement::Interrupted
    );
    assert!(!book(root).exists());
}

#[test]
fn moved_installation_keeps_the_attempt_pending() {
    for (replacement, child, effect) in [
        (false, "import", EpubEffect::Unconfirmed),
        (true, "replacement", EpubEffect::OriginalSecured),
    ] {
        let fixture = setup(replacement);
        let root = fixture.path();
        cut(root, child, "epub-operation", "installed");
        let moved = archive(root).join("moved-by-user.epub");
        fs::rename(book(root), &moved).unwrap();
        for _ in 0..2 {
            assert!(matches!(
                open(root).recover().unwrap(),
                Some(EpubOutcome::RecoveryRequired { effect: known, .. }) if known == effect
            ));
            assert!(open(root).receipt(ATTEMPT).unwrap().is_none());
            assert_eq!(fs::read(&moved).unwrap(), REPLACEMENT);
            assert!(!book(root).exists());
            if replacement {
                assert_eq!(
                    fs::read(journal(root).join("original.epub")).unwrap(),
                    ORIGINAL
                );
            }
        }
        fs::rename(moved, book(root)).unwrap();
        assert_applied(settled(open(root).recover().unwrap().unwrap()), None);
    }
}

#[test]
fn a_foreign_receipt_cannot_clear_a_pending_attempt() {
    let fixture = setup(true);
    let root = fixture.path();
    let previous = ATTEMPT - 1;
    let cancelled = replace(root, previous, || true).unwrap();
    assert_eq!(settled(cancelled), EpubSettlement::Cancelled);
    let other = setup(true);
    let cancelled = replace(other.path(), ATTEMPT, || true).unwrap();
    assert_eq!(settled(cancelled), EpubSettlement::Cancelled);
    cut(root, "replacement", "epub-operation", "installed");

    let pending = journal(root).join("receipt.json");
    for foreign in [
        attempt_dir(root, previous).join("receipt.json"),
        journal(other.path()).join("receipt.json"),
    ] {
        fs::copy(foreign, &pending).unwrap();
        assert!(matches!(
            open(root).recover().unwrap(),
            Some(EpubOutcome::RecoveryRequired {
                attempt: ATTEMPT,
                ..
            })
        ));
        assert_eq!(
            open(root).receipt(ATTEMPT).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(fs::read(book(root)).unwrap(), REPLACEMENT);
        assert_eq!(
            fs::read(journal(root).join("original.epub")).unwrap(),
            ORIGINAL
        );
    }

    fs::remove_file(&pending).unwrap();
    assert_applied(settled(open(root).recover().unwrap().unwrap()), None);
    assert_eq!(
        open(root).receipt(previous).unwrap(),
        Some(EpubSettlement::Cancelled)
    );
}

#[test]
fn recovery_rejects_stale_intent_and_rollback_for_the_same_original() {
    let fixture = setup(true);
    let root = fixture.path();
    cut(
        root,
        "previous_replacement",
        "epub-operation",
        "original-secured",
    );
    assert_eq!(
        settled(open(root).recover().unwrap().unwrap()),
        EpubSettlement::Restored
    );
    cut(root, "replacement", "epub-operation", "installed");
    let moved = archive(root).join("moved-by-user.epub");
    fs::rename(book(root), &moved).unwrap();
    let old = attempt_dir(root, ATTEMPT - 1);
    let pending_intent = journal(root).join("intent.json");
    let valid_intent = fs::read(&pending_intent).unwrap();
    let original_evidence = |bytes: &[u8]| {
        serde_json::from_slice::<serde_json::Value>(bytes).unwrap()["original"].clone()
    };
    assert_eq!(
        original_evidence(&valid_intent),
        original_evidence(&fs::read(old.join("intent.json")).unwrap())
    );

    fs::copy(old.join("intent.json"), &pending_intent).unwrap();
    assert!(matches!(
        open(root).recover().unwrap(),
        Some(EpubOutcome::RecoveryRequired { .. })
    ));
    fs::write(&pending_intent, valid_intent).unwrap();

    let pending_rollback = journal(root).join("rollback.json");
    fs::copy(old.join("rollback.json"), &pending_rollback).unwrap();
    for _ in 0..2 {
        assert!(matches!(
            open(root).recover().unwrap(),
            Some(EpubOutcome::RecoveryRequired { .. })
        ));
        assert!(open(root).receipt(ATTEMPT).unwrap().is_none());
        assert!(!book(root).exists());
        assert_eq!(fs::read(&moved).unwrap(), REPLACEMENT);
        assert_eq!(
            fs::read(journal(root).join("original.epub")).unwrap(),
            ORIGINAL
        );
    }

    fs::remove_file(pending_rollback).unwrap();
    fs::rename(moved, book(root)).unwrap();
    assert_applied(settled(open(root).recover().unwrap().unwrap()), None);
}

#[test]
fn recovery_refuses_a_substituted_destination_parent() {
    let fixture = setup(true);
    let root = fixture.path();
    cut(root, "replacement", "epub-operation", "original-secured");
    let parent = archive(root).join("books");
    let moved = archive(root).join("moved");
    fs::rename(&parent, &moved).unwrap();
    fs::create_dir(&parent).unwrap();
    assert!(matches!(
        open(root).recover().unwrap(),
        Some(EpubOutcome::RecoveryRequired {
            effect: EpubEffect::Unconfirmed,
            ..
        })
    ));
    assert!(!book(root).exists());
    assert_eq!(
        fs::read(journal(root).join("original.epub")).unwrap(),
        ORIGINAL
    );
    fs::remove_dir(&parent).unwrap();
    fs::rename(moved, parent).unwrap();
    assert_eq!(
        settled(open(root).recover().unwrap().unwrap()),
        EpubSettlement::Restored
    );
    assert_eq!(fs::read(book(root)).unwrap(), ORIGINAL);
}

#[test]
fn an_applied_receipt_cannot_acknowledge_another_destination() {
    let fixture = setup(false);
    let root = fixture.path();
    assert_applied(
        settled(import(root, ATTEMPT, || false).unwrap()),
        Some(false),
    );
    let different = targets(root).new_epub(Path::new("different.epub")).unwrap();
    let outcome = open(root).copy_import(ATTEMPT, &source(root), &different, || false);
    assert_eq!(outcome.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    assert!(!archive(root).join("different.epub").exists());
    assert_applied(open(root).receipt(ATTEMPT).unwrap().unwrap(), Some(false));
    assert_eq!(fs::read(book(root)).unwrap(), REPLACEMENT);
}

#[test]
fn cancellation_after_an_effect_reports_applied_and_keeps_the_bytes() {
    for replacement in [false, true] {
        let fixture = setup(replacement);
        let root = fixture.path();
        let polls = Cell::new(0);
        let cancelled = || {
            let poll = polls.get();
            polls.set(poll + 1);
            poll >= 2
        };
        let result = if replacement {
            replace(root, ATTEMPT, cancelled)
        } else {
            import(root, ATTEMPT, cancelled)
        };
        assert_applied(settled(result.unwrap()), Some(true));
        assert_eq!(fs::read(book(root)).unwrap(), REPLACEMENT);
        assert_eq!(fs::read(root.join("source.epub")).unwrap(), REPLACEMENT);
        if replacement {
            assert_eq!(
                fs::read(journal(root).join("original.epub")).unwrap(),
                ORIGINAL
            );
        }
        assert!(open(root).recover().unwrap().is_none());
    }
}

#[test]
fn cancellation_at_prepared_replacement_preserves_the_authorized_original() {
    let fixture = setup(true);
    let root = fixture.path();
    let first = Cell::new(true);
    let result = replace(root, ATTEMPT, || !first.replace(false)).unwrap();
    assert_eq!(settled(result), EpubSettlement::Cancelled);
    assert_eq!(fs::read(book(root)).unwrap(), ORIGINAL);
    assert_eq!(
        fs::read(journal(root).join("candidate.epub")).unwrap(),
        REPLACEMENT
    );
    assert!(!journal(root).join("original.epub").exists());
    assert!(open(root).recover().unwrap().is_none());
}

#[test]
fn stale_proposal_and_invalid_rewrite_cannot_move_the_current_book() {
    let fixture = setup(true);
    let root = fixture.path();
    let target = targets(root).change_epub(Path::new(BOOK)).unwrap();
    fs::write(book(root), REPLACEMENT).unwrap();
    assert!(
        open(root)
            .replace(ATTEMPT, &target, &source(root), || false)
            .is_err()
    );
    assert_eq!(fs::read(book(root)).unwrap(), REPLACEMENT);
    assert!(open(root).recover().unwrap().is_none());

    fs::write(root.join("source.epub"), b"not a ZIP").unwrap();
    assert!(matches!(
        replace(root, ATTEMPT, || false).unwrap(),
        EpubOutcome::RecoveryRequired { effect: EpubEffect::None, error, .. }
            if error.kind() == io::ErrorKind::InvalidData
    ));
    assert_eq!(
        settled(open(root).recover().unwrap().unwrap()),
        EpubSettlement::Interrupted
    );
    assert_eq!(fs::read(book(root)).unwrap(), REPLACEMENT);
    assert!(!journal(root).join("original.epub").exists());
}

fn setup(replacement: bool) -> tempfile::TempDir {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    fs::create_dir_all(archive(root).join("books")).unwrap();
    fs::write(root.join("source.epub"), REPLACEMENT).unwrap();
    fs::write(archive(root).join("unrelated.epub"), b"untouched").unwrap();
    if replacement {
        fs::write(book(root), ORIGINAL).unwrap();
    }
    fixture
}

fn archive(root: &Path) -> PathBuf {
    root.join("archive")
}
fn book(root: &Path) -> PathBuf {
    archive(root).join(BOOK)
}
fn journal(root: &Path) -> PathBuf {
    attempt_dir(root, ATTEMPT)
}

fn attempt_dir(root: &Path, attempt: u64) -> PathBuf {
    archive(root)
        .join(".archeion-native/epub-operations")
        .join(format!("{attempt:016x}"))
}

fn open(root: &Path) -> EpubOperations {
    EpubOperations::open(&archive(root)).unwrap()
}
fn targets(root: &Path) -> ArchiveTargets {
    ArchiveTargets::open(&archive(root)).unwrap()
}
fn source(root: &Path) -> ExistingTarget {
    ExistingTarget::import_source(&root.join("source.epub"), ImportMode::Copy).unwrap()
}

fn import(root: &Path, attempt: u64, cancelled: impl Fn() -> bool) -> io::Result<EpubOutcome> {
    let destination = targets(root).new_epub(Path::new(BOOK))?;
    open(root).copy_import(attempt, &source(root), &destination, cancelled)
}

fn replace(root: &Path, attempt: u64, cancelled: impl Fn() -> bool) -> io::Result<EpubOutcome> {
    let target = targets(root).change_epub(Path::new(BOOK))?;
    open(root).replace(attempt, &target, &source(root), cancelled)
}

fn settled(outcome: EpubOutcome) -> EpubSettlement {
    match outcome {
        EpubOutcome::Settled { result, .. } => result,
        other => panic!("expected a settled operation, got {other:?}"),
    }
}

fn assert_applied(settlement: EpubSettlement, cancelled: Option<bool>) {
    // SHA-256 independently computed from the repository test fixture.
    let expected: [u8; 32] = [
        0xf4, 0xa0, 0xd6, 0x3e, 0x0d, 0x0b, 0x92, 0x46, 0x3e, 0xe3, 0x11, 0xef, 0x74, 0xf3, 0xa7,
        0x30, 0xca, 0xd3, 0x06, 0x57, 0x3e, 0xa4, 0x85, 0x90, 0x0a, 0xe8, 0xd3, 0x64, 0xdb, 0xda,
        0x8b, 0x7d,
    ];
    assert!(
        matches!(
            settlement,
            EpubSettlement::Applied { revision, cancellation_requested }
                if revision.digest() == expected && cancellation_requested == cancelled
        ),
        "{settlement:?}"
    );
}
