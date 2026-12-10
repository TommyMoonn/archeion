//! Live refresh of the presented archive (ARC-013, BE-009, RT-010, RT-013).
//!
//! Each test changes a real archive folder outside the host process and
//! checks what the Library presents through Windows UI Automation.

use std::process::Command;

use windows::Win32::UI::Accessibility::UIA_ButtonControlTypeId;

use super::{
    archives::{
        add_books, catalog, identity, invoke, named, only, seed, shows, wait_named, wait_shows,
    },
    commands::requests,
    *,
};

#[test]
fn external_changes_update_the_presented_library() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(&alpha, &["One.epub", "Fiction/Two.epub"]);
    let mut process = Process::spawn(root.path(), &identity("live"));
    let main = only(&process, WindowKind::Main);
    wait_shows(main, "2 books in 1 folder.");

    add_books(&alpha, &["Three.epub"]);
    wait_shows(main, "3 books in 1 folder.");

    fs::create_dir(alpha.join("Moved")).unwrap();
    fs::rename(alpha.join("Fiction/Two.epub"), alpha.join("Moved/Two.epub")).unwrap();
    wait_shows(main, "3 books in 2 folders.");

    fs::remove_file(alpha.join("One.epub")).unwrap();
    wait_shows(main, "2 books in 2 folders.");
    wait_shows(main, "1 book is missing.");
    close(main);
    assert!(process.exit().success());
}

#[test]
fn live_refresh_reports_replacements_and_junctions_without_adding_linked_books() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(&alpha, &["One.epub", "Two.epub"]);
    let outside = root.path().join("Outside");
    add_books(&outside, &["Elsewhere.epub", "Also.epub"]);
    let mut process = Process::spawn(root.path(), &identity("unsafe"));
    let main = only(&process, WindowKind::Main);
    wait_shows(main, "2 books.");

    let replacement = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../domain/tests/fixtures/other-publication.epub");
    fs::copy(replacement, alpha.join("One.epub")).unwrap();
    wait_shows(main, "1 book is missing.");
    assert!(shows(main, "2 books."));

    // A linked folder is reported without adding books from its target.
    let made = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(alpha.join("Linked"))
        .arg(&outside)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    wait_shows(main, "Some folders or files could not be read.");
    assert!(shows(main, "2 books in 1 folder."));
    close(main);
    assert!(process.exit().success());
}

#[test]
fn overflow_reconciles_books_whose_notifications_were_lost() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(&alpha, &["One.epub"]);
    fs::write(root.path().join("hold-library-watch-Alpha"), []).unwrap();
    let mut process = Process::spawn(root.path(), &identity("overflow"));
    let main = only(&process, WindowKind::Main);
    wait_shows(main, "1 book.");

    // The watch sends this notification and then holds its worker. Settle
    // this ordinary refresh before writing anything that should be missed.
    add_books(&alpha, &["Two.epub"]);
    wait_for("the held watch", || {
        root.path()
            .join("library-watch-Alpha-started")
            .exists()
            .then_some(())
    });
    wait_shows(main, "2 books.");
    let settled = requests(root.path(), "library-settled");

    // Each filename alone takes more than 256 bytes in the 64 KiB Windows
    // notification buffer. These files need no EPUB inspection.
    let suffix = "x".repeat(128);
    for index in 0..400 {
        fs::write(alpha.join(format!("{index:03}-{suffix}.tmp")), []).unwrap();
    }
    add_books(&alpha, &["Missed.epub"]);
    fs::write(root.path().join("resume-library-watch-Alpha"), []).unwrap();

    wait_for("the host observes overflow", || {
        (requests(root.path(), "library-overflow") > 0).then_some(())
    });
    wait_shows(main, "3 books.");
    close(main);
    assert!(process.exit().success());
    // A burst requires a bounded reconciliation, even if a final wake is
    // delivered separately. It does not schedule work per notification.
    let followups = requests(root.path(), "library-settled") - settled;
    assert!((1..=3).contains(&followups), "{followups} follow-up scans");
}

#[test]
fn a_failed_refresh_keeps_the_books_and_offers_a_rescan() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(&alpha, &["One.epub"]);
    let mut process = Process::spawn(root.path(), &identity("failed-refresh"));
    let main = only(&process, WindowKind::Main);
    wait_shows(main, "1 book.");

    fs::write(catalog(&alpha), "not a catalog").unwrap();
    add_books(&alpha, &["Two.epub"]);
    wait_named(main, "Live refresh paused");
    assert!(shows(main, "1 book."));
    assert!(!named(main, "Could not open this archive"));

    fs::remove_file(catalog(&alpha)).unwrap();
    invoke(main, "Rescan archive", UIA_ButtonControlTypeId);
    wait_shows(main, "2 books.");
    wait_for("the notice retired", || {
        (!named(main, "Live refresh paused")).then_some(())
    });
    close(main);
    assert!(process.exit().success());
}

#[test]
fn a_stopped_watch_is_reported_and_a_rescan_resumes_live_refresh() {
    let root = tempfile::tempdir().unwrap();
    let alpha = seed(root.path(), "Alpha", true);
    add_books(&alpha, &["One.epub"]);
    let mut process = Process::spawn(root.path(), &identity("stopped"));
    let main = only(&process, WindowKind::Main);
    wait_shows(main, "1 book.");

    // Removing the folder stops the watch. The Library keeps its snapshot
    // and says that it may fall behind (STATE-025, ARC-013).
    fs::remove_dir_all(&alpha).unwrap();
    wait_named(main, "Live refresh paused");
    assert!(!named(main, "Could not open this archive"));

    // The folder returns; a rescan reconciles it and watches it again.
    add_books(&alpha, &["One.epub", "Two.epub"]);
    invoke(main, "Rescan archive", UIA_ButtonControlTypeId);
    wait_shows(main, "2 books.");
    wait_for("the notice retired", || {
        (!named(main, "Live refresh paused")).then_some(())
    });
    add_books(&alpha, &["Three.epub"]);
    wait_shows(main, "3 books.");
    close(main);
    assert!(process.exit().success());
}
