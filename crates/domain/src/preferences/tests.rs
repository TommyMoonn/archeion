use std::{
    env, fs,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
    process::{Command, Stdio},
};

use windows_sys::Win32::{
    Foundation::{ERROR_SHARING_VIOLATION, WAIT_OBJECT_0},
    System::Threading::WaitForSingleObject,
};

use super::*;
use crate::reading_records::ReadingRecords;

const CHILD_ROOT: &str = "ARCHEION_TEST_COMPETING_WRITER_ROOT";

#[test]
fn a_competing_process_cannot_write_a_locked_store() {
    if let Some(root) = env::var_os(CHILD_ROOT) {
        competing_writer_child(Path::new(&root));
        return;
    }

    let fixture = tempfile::tempdir().unwrap();
    let store = PreferencesStore::open(fixture.path(), Installation::Installed).unwrap();
    let waiting = store.snapshot().unwrap();
    fs::create_dir(fixture.path().join("archive")).unwrap();
    let locked_path = fixture.path().join("locked-archive");
    fs::create_dir(&locked_path).unwrap();
    let locked_archive = ReadingRecords::open(&locked_path).unwrap();
    locked_archive.set_last_opened("book", 57).unwrap();
    let record_lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(locked_path.join(".archeion-native/records/records.lock"))
        .unwrap();
    store
        .directory
        .edit(PREFERENCES, MAX_PREFERENCES_BYTES, |current| {
            run_competing_writer(fixture.path());
            let (mut preferences, mut revisions) = preferences_and_revisions(current);
            preferences.automatic_update_checks = false;
            revisions.automatic_update_checks = revisions.automatic_update_checks.advance(None)?;
            Ok((preferences, revisions, revisions.automatic_update_checks))
        })
        .unwrap();

    let current = store.read().unwrap();
    assert!(!current.automatic_update_checks);
    assert!(current.confirm_destructive_actions);
    let development = PreferencesStore::open(fixture.path(), Installation::Development).unwrap();
    assert!(!development.read().unwrap().confirm_destructive_actions);
    let archive = ReadingRecords::open(&fixture.path().join("archive")).unwrap();
    assert_eq!(
        archive
            .read("other book")
            .unwrap()
            .unwrap()
            .last_opened_at_ms,
        Some(73)
    );
    drop(record_lock);
    assert_eq!(
        locked_archive
            .read("book")
            .unwrap()
            .unwrap()
            .last_opened_at_ms,
        Some(57)
    );
    waiting
        .update(PreferenceChange::ConfirmDestructiveActions(false))
        .unwrap();
    assert!(!store.read().unwrap().confirm_destructive_actions);
}

fn run_competing_writer(root: &Path) {
    let mut child = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            concat!(
                module_path!(),
                "::a_competing_process_cannot_write_a_locked_store"
            )
            .strip_prefix("domain::")
            .unwrap(),
            "--nocapture",
        ])
        .env(CHILD_ROOT, root)
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    // SAFETY: The child owns a live process handle throughout this bounded wait.
    let wait = unsafe { WaitForSingleObject(child.as_raw_handle(), 10_000) };
    if wait != WAIT_OBJECT_0 {
        child.kill().unwrap();
        child.wait().unwrap();
        panic!("competing writer did not return within 10 seconds ({wait})");
    }
    assert!(child.wait().unwrap().success());
}

fn competing_writer_child(root: &Path) {
    let installed = PreferencesStore::open(root, Installation::Installed).unwrap();
    let error = installed
        .update(PreferenceChange::ConfirmDestructiveActions(false))
        .unwrap_err();
    assert_eq!(error.raw_os_error(), Some(ERROR_SHARING_VIOLATION as i32));
    let development = PreferencesStore::open(root, Installation::Development).unwrap();
    development
        .update(PreferenceChange::ConfirmDestructiveActions(false))
        .unwrap();
    assert!(!development.read().unwrap().confirm_destructive_actions);
    let locked = ReadingRecords::open(&root.join("locked-archive")).unwrap();
    let conflict = locked.set_last_opened("book", 98).unwrap_err();
    assert_eq!(
        conflict.raw_os_error(),
        Some(ERROR_SHARING_VIOLATION as i32)
    );
    let archive = ReadingRecords::open(&root.join("archive")).unwrap();
    archive.set_last_opened("other book", 73).unwrap();
}
