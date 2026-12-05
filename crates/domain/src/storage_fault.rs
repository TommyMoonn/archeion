use std::{
    env, fs,
    os::windows::io::AsRawHandle,
    path::Path,
    process::{self, Command, Stdio},
};

use windows_sys::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject};

use crate::preferences::{Installation, PreferenceChange, PreferencesStore};

mod epub_operations;

const ROOT: &str = "ARCHEION_TEST_RESTART_ROOT";
const TARGET: &str = "ARCHEION_TEST_RESTART_TARGET";
const BOUNDARY: &str = "ARCHEION_TEST_RESTART_BOUNDARY";
const INTERRUPTED: i32 = 83;
const OLD_SCHEMA: &[u8] = b"{ \"version\": 1 }\n";

pub(crate) fn stop_at(target: &str, boundary: &str) {
    if env::var_os(TARGET).is_some_and(|value| value == target)
        && env::var_os(BOUNDARY).is_some_and(|value| value == boundary)
    {
        process::exit(INTERRUPTED);
    }
}

#[test]
fn interruption_child() {
    if let Some(root) = env::var_os(ROOT) {
        let store = open(Path::new(&root));
        store
            .update(PreferenceChange::ConfirmDestructiveActions(false))
            .unwrap();
        panic!("the requested interruption boundary was never reached");
    }
}

fn interrupt(root: &Path, target: &str, boundary: &str) {
    interrupt_child(root, "storage_fault::interruption_child", target, boundary);
}

fn interrupt_child(root: &Path, child_test: &str, target: &str, boundary: &str) {
    let mut child = Command::new(env::current_exe().unwrap())
        .args(["--exact", child_test, "--nocapture"])
        .env(ROOT, root)
        .env(TARGET, target)
        .env(BOUNDARY, boundary)
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    // SAFETY: The process handle remains owned by child through the bounded wait.
    let wait = unsafe { WaitForSingleObject(child.as_raw_handle(), 10_000) };
    if wait != WAIT_OBJECT_0 {
        child.kill().unwrap();
        child.wait().unwrap();
        panic!("interrupted storage child did not exit within 10 seconds ({wait})");
    }
    assert_eq!(child.wait().unwrap().code(), Some(INTERRUPTED));
}

fn open(root: &Path) -> PreferencesStore {
    PreferencesStore::open(root, Installation::Installed).unwrap()
}

#[test]
fn interrupted_directory_claims_can_be_reopened() {
    for (target, boundary, data_visible, records_visible) in [
        ("layout", "marker-created", false, false),
        ("data", "directory-ready", false, false),
        ("data", "directory-active", true, false),
        ("schema.json", "marker-created", true, false),
        ("records", "directory-ready", true, false),
        ("records", "directory-active", true, true),
    ] {
        let fixture = tempfile::tempdir().unwrap();
        let app = fixture.path().join(Installation::Installed.identity());
        let folder = app.join("data");
        let records = folder.join("records");
        interrupt(fixture.path(), target, boundary);
        assert_eq!(folder.exists(), data_visible, "{target} {boundary}");
        assert_eq!(records.exists(), records_visible, "{target} {boundary}");

        let store = open(fixture.path());
        assert!(store.read().unwrap().confirm_destructive_actions);
        assert!(!app.join("data.initializing").exists());
        assert!(!folder.join("records.initializing").exists());
        store
            .update(PreferenceChange::ConfirmDestructiveActions(false))
            .unwrap();
        drop(store);
        assert!(
            !open(fixture.path())
                .read()
                .unwrap()
                .confirm_destructive_actions
        );
    }
}

#[test]
fn interrupted_schema_transition_preserves_the_source_and_can_retry() {
    for (target, boundary, recovery_visible, switched) in [
        ("schema.v1.recovery.json", "file-ready", false, false),
        ("schema.json", "recovery-ready", true, false),
        ("schema.json", "file-ready", true, false),
        ("schema.json", "schema-active", true, true),
    ] {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        let store = open(root);
        store
            .update(PreferenceChange::AutomaticUpdateChecks(false))
            .unwrap();
        drop(store);
        let records = root
            .join(Installation::Installed.identity())
            .join("data/records");
        let active = records.join("schema.json");
        let recovery = records.join("schema.v1.recovery.json");
        let record = records.join("preferences.json");
        let accepted = fs::read(&record).unwrap();
        let current_schema = fs::read(&active).unwrap();
        fs::write(&active, OLD_SCHEMA).unwrap();
        let prior_draft = br#"{"version":1,"data":{"automatic_update_checks":false,"confirm_destructive_actions":false}}"#;
        let pending = records.join("records.pending");
        fs::write(&pending, prior_draft).unwrap();
        let development = PreferencesStore::open(root, Installation::Development).unwrap();
        development
            .update(PreferenceChange::ConfirmDestructiveActions(false))
            .unwrap();
        let development_path = root
            .join(Installation::Development.identity())
            .join("data/records/preferences.json");
        let development_bytes = fs::read(&development_path).unwrap();

        interrupt(root, target, boundary);
        assert_eq!(fs::read(&record).unwrap(), accepted);
        assert_eq!(fs::read(&pending).unwrap(), prior_draft);
        assert_eq!(recovery.exists(), recovery_visible);
        assert_eq!(
            fs::read(&active).unwrap(),
            if switched {
                &current_schema
            } else {
                OLD_SCHEMA
            },
        );
        if recovery_visible {
            assert_eq!(fs::read(&recovery).unwrap(), OLD_SCHEMA);
        }

        for _ in 0..2 {
            let loaded = open(root).read().unwrap();
            assert!(!loaded.automatic_update_checks);
            assert!(loaded.confirm_destructive_actions);
        }
        assert!(!records.join("schema.pending").exists());
        assert_eq!(fs::read(&pending).unwrap(), prior_draft);
        assert_eq!(fs::read(&active).unwrap(), current_schema);
        assert_eq!(fs::read(&recovery).unwrap(), OLD_SCHEMA);
        assert_eq!(fs::read(&record).unwrap(), accepted);
        assert_eq!(fs::read(&development_path).unwrap(), development_bytes);
    }
}

#[test]
fn interrupted_records_remain_recoverable_without_overwriting_the_current_record() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let store = open(root);
    store
        .update(PreferenceChange::AutomaticUpdateChecks(false))
        .unwrap();
    let records = root
        .join(Installation::Installed.identity())
        .join("data/records");
    let path = records.join("preferences.json");
    let pending = records.join("records.pending");
    let retained = records.join("records.interrupted");
    let accepted = fs::read(&path).unwrap();
    drop(store);

    interrupt(root, "preferences.json", "file-ready");
    assert_eq!(fs::read(&path).unwrap(), accepted);
    let interrupted = fs::read(&pending).unwrap();
    let reopened = open(root);
    assert!(reopened.read().unwrap().confirm_destructive_actions);
    reopened
        .update(PreferenceChange::AutomaticUpdateChecks(true))
        .unwrap();
    assert!(!pending.exists());
    assert_eq!(fs::read(&retained).unwrap(), interrupted);
    let loaded = open(root).read().unwrap();
    assert!(loaded.automatic_update_checks);
    assert!(loaded.confirm_destructive_actions);

    interrupt(root, "preferences.json", "file-ready");
    let next_draft = fs::read(&pending).unwrap();
    assert_ne!(next_draft, interrupted);
    let error = reopened
        .update(PreferenceChange::ConfirmDestructiveActions(false))
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&retained).unwrap(), interrupted);
    assert_eq!(fs::read(&pending).unwrap(), next_draft);
    assert_eq!(reopened.read().unwrap(), loaded);
}

#[test]
fn exit_after_record_activation_keeps_the_value_and_refuses_the_older_revision() {
    let fixture = tempfile::tempdir().unwrap();
    let store = open(fixture.path());
    let snapshot = store.snapshot().unwrap();
    assert!(snapshot.values().confirm_destructive_actions);

    interrupt(fixture.path(), "preferences.json", "record-active");

    let reopened = open(fixture.path());
    assert!(!reopened.read().unwrap().confirm_destructive_actions);
    let error = snapshot
        .update(PreferenceChange::ConfirmDestructiveActions(true))
        .unwrap_err();
    assert!(
        error
            .get_ref()
            .unwrap()
            .is::<crate::durable_commit::StaleRevision>()
    );
    snapshot
        .update(PreferenceChange::AutomaticUpdateChecks(false))
        .unwrap();
    let current = reopened.read().unwrap();
    assert!(!current.confirm_destructive_actions);
    assert!(!current.automatic_update_checks);
}
