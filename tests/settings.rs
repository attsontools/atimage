use std::fs;

use atimage::settings::{ImageSettings, SettingsStore};

#[test]
fn starts_with_defaults_without_reading_or_changing_legacy_files() {
    let directory = tempfile::tempdir().unwrap();
    let legacy_capture = directory.path().join("capture-config.json");
    let legacy_recording = directory.path().join("recording-config.json");
    fs::write(&legacy_capture, b"legacy capture sentinel").unwrap();
    fs::write(&legacy_recording, b"legacy recording sentinel").unwrap();

    let store = SettingsStore::open(directory.path()).unwrap();

    assert_eq!(store.get(), ImageSettings::default());
    assert_eq!(
        fs::read(&legacy_capture).unwrap(),
        b"legacy capture sentinel"
    );
    assert_eq!(
        fs::read(&legacy_recording).unwrap(),
        b"legacy recording sentinel"
    );
    assert!(!directory.path().join("settings.json").exists());
}

#[test]
fn persists_shortcuts_atomically_in_the_new_settings_file() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = SettingsStore::open(directory.path()).unwrap();
    store
        .set_capture_shortcut("CommandOrControl+Alt+A")
        .unwrap();
    store
        .set_recording_shortcut("CommandOrControl+Alt+R")
        .unwrap();

    let reopened = SettingsStore::open(directory.path()).unwrap();
    assert_eq!(
        reopened.get(),
        ImageSettings {
            capture_shortcut: "CommandOrControl+Alt+A".into(),
            recording_shortcut: "CommandOrControl+Alt+R".into(),
        }
    );
    assert!(directory.path().join("settings.json").is_file());
    assert!(!directory.path().join("settings.json.tmp").exists());
}

#[test]
fn rejects_invalid_shortcuts_without_replacing_the_previous_settings() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = SettingsStore::open(directory.path()).unwrap();
    store
        .set_capture_shortcut("CommandOrControl+Shift+A")
        .unwrap();

    let error = store.set_capture_shortcut("A").unwrap_err();
    assert_eq!(error.code, "IMAGE_SHORTCUT_INVALID");
    assert_eq!(
        SettingsStore::open(directory.path())
            .unwrap()
            .get()
            .capture_shortcut,
        "CommandOrControl+Shift+A"
    );
}

#[test]
fn rejects_conflicting_shortcuts_without_replacing_the_previous_settings() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = SettingsStore::open(directory.path()).unwrap();

    let error = store
        .set_capture_shortcut("CommandOrControl+Shift+R")
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_SHORTCUT_CONFLICT");
    assert_eq!(store.get().capture_shortcut, "CommandOrControl+Shift+A");

    let reopened = SettingsStore::open(directory.path()).unwrap();
    assert_eq!(reopened.get().capture_shortcut, "CommandOrControl+Shift+A");
}
