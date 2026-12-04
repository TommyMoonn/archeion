use std::{
    env,
    os::windows::io::AsRawHandle,
    path::Path,
    process::{Command, Stdio},
};

use windows_sys::Win32::{
    Foundation::{ERROR_SHARING_VIOLATION, WAIT_OBJECT_0},
    System::Threading::WaitForSingleObject,
};

use super::*;

const CHILD_ROOT: &str = "ARCHEION_TEST_COMPETING_WRITER_ROOT";

#[test]
fn a_competing_process_cannot_write_a_locked_store() {
    if let Some(root) = env::var_os(CHILD_ROOT) {
        competing_writer_child(Path::new(&root));
        return;
    }

    let fixture = tempfile::tempdir().unwrap();
    let store = PreferencesStore::open(fixture.path(), Installation::Installed).unwrap();
    record_file::edit(
        &store.directory,
        PREFERENCES,
        MAX_PREFERENCES_BYTES,
        |current| {
            run_competing_writer(fixture.path());
            let mut preferences: Preferences = current.unwrap_or_default();
            preferences.automatic_update_checks = false;
            Ok(preferences)
        },
    )
    .unwrap();

    let current = store.read().unwrap();
    assert!(!current.automatic_update_checks);
    assert!(current.confirm_destructive_actions);
    let development = PreferencesStore::open(fixture.path(), Installation::Development).unwrap();
    assert!(!development.read().unwrap().confirm_destructive_actions);
    store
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
}
