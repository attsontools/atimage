use serde_json::json;

use atimage::service::ImageService;
use atimage::shortcuts::ShortcutEnvironment;

#[test]
fn emits_exact_default_and_updated_shortcut_sync_events() {
    let directory = tempfile::tempdir().unwrap();
    let service = ImageService::new(directory.path(), "generation-1").unwrap();

    service.emit_handshake_events().unwrap();
    let events = service.take_events().unwrap();
    assert_eq!(events.len(), 1);
    assert_sync_entries(
        &events[0],
        "CommandOrControl+Shift+A",
        "CommandOrControl+Shift+R",
    );

    let response = service
        .request_at(
            "image.capture.shortcut.set",
            json!({ "shortcut": "CommandOrControl+Alt+A" }),
            1_000,
        )
        .unwrap();
    assert_eq!(response["shortcut"], "CommandOrControl+Alt+A");
    assert_eq!(response["unavailableReason"], serde_json::Value::Null);
    let events = service.take_events().unwrap();
    assert_eq!(events.len(), 1);
    assert_sync_entries(
        &events[0],
        "CommandOrControl+Alt+A",
        "CommandOrControl+Shift+R",
    );
}

#[test]
fn rejects_invalid_or_conflicting_shortcuts_without_replacing_settings() {
    let directory = tempfile::tempdir().unwrap();
    let service = ImageService::new(directory.path(), "generation-1").unwrap();

    let error = service
        .request_at(
            "image.capture.shortcut.set",
            json!({ "shortcut": "CommandOrControl+Shift" }),
            1_000,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_SHORTCUT_INVALID");

    let error = service
        .request_at(
            "image.capture.shortcut.set",
            json!({ "shortcut": "CommandOrControl+Shift+R" }),
            1_100,
        )
        .unwrap_err();
    assert_eq!(error.code, "IMAGE_SHORTCUT_CONFLICT");
    assert!(service.take_events().unwrap().is_empty());

    let response = service
        .request_at("image.capture.shortcut.get", json!({}), 1_200)
        .unwrap();
    assert_eq!(response["shortcut"], "CommandOrControl+Shift+A");
    let reopened = ImageService::new(directory.path(), "generation-2").unwrap();
    let response = reopened
        .request_at("image.capture.shortcut.get", json!({}), 1_300)
        .unwrap();
    assert_eq!(response["shortcut"], "CommandOrControl+Shift+A");
}

#[test]
fn reports_wayland_unavailability_without_legacy_configuration_access() {
    let directory = tempfile::tempdir().unwrap();
    let legacy_capture = directory.path().join("capture-config.json");
    let legacy_recording = directory.path().join("recording-config.json");
    std::fs::write(&legacy_capture, b"legacy capture").unwrap();
    std::fs::write(&legacy_recording, b"legacy recording").unwrap();
    let service = ImageService::with_shortcut_environment(
        directory.path(),
        "generation-1",
        ShortcutEnvironment::wayland(),
    )
    .unwrap();

    let response = service
        .request_at("image.recording.shortcut.get", json!({}), 1_000)
        .unwrap();
    assert_eq!(response["shortcut"], "CommandOrControl+Shift+R");
    assert_eq!(
        response["unavailableReason"],
        "Global shortcuts are unavailable in this Wayland session"
    );
    assert_eq!(response["systemShortcutCommand"], serde_json::Value::Null);
    assert_eq!(std::fs::read(&legacy_capture).unwrap(), b"legacy capture");
    assert_eq!(
        std::fs::read(&legacy_recording).unwrap(),
        b"legacy recording"
    );
}

#[test]
fn rejects_conflicting_shortcuts_when_opening_new_settings() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("settings.json"),
        serde_json::to_vec(&json!({
            "captureShortcut": "CommandOrControl+Shift+A",
            "recordingShortcut": "CommandOrControl+Shift+A"
        }))
        .unwrap(),
    )
    .unwrap();

    let error = ImageService::new(directory.path(), "generation-1")
        .err()
        .expect("conflicting settings must fail closed");
    assert_eq!(error.code, "IMAGE_SHORTCUT_CONFLICT");
}

fn assert_sync_entries(event: &serde_json::Value, capture: &str, recording: &str) {
    assert_eq!(event["type"], "host.shortcuts.sync");
    let entries = event["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["id"], "capture");
    assert_eq!(entries[0]["accelerator"], capture);
    assert_eq!(entries[0]["windowId"], "capture-overlay");
    assert_eq!(entries[0]["payload"]["source"], "globalShortcut");
    assert_eq!(entries[1]["id"], "recording");
    assert_eq!(entries[1]["accelerator"], recording);
    assert_eq!(entries[1]["windowId"], "recording-overlay");
    assert_eq!(entries[1]["payload"]["source"], "globalShortcut");
}
