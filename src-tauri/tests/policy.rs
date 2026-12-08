use atimage_desktop::policy::{
    auxiliary, close_action, shortcut_entries, validate_control, validate_size, CloseAction,
    ResourceSessions,
};
use serde_json::json;

#[test]
fn accepts_only_bounded_main_overlay_settings() {
    assert!(auxiliary("capture-overlay", &json!({"source":"main"})).is_ok());
    let payload = json!({"source":"main","recordingOptions":{"resolution":"1080","frameRate":60,"systemAudio":true,"microphone":false}});
    assert!(auxiliary("recording-overlay", &payload).is_ok());
    assert!(auxiliary("capture-overlay", &payload).is_err());
    for invalid in [
        json!({"source":"main","recordingOptions":{"resolution":"8k","frameRate":30,"systemAudio":true,"microphone":false}}),
        json!({"source":"main","recordingOptions":{"resolution":"720","frameRate":121,"systemAudio":true,"microphone":false}}),
        json!({"source":"main","recordingOptions":{"resolution":"720","frameRate":0,"systemAudio":true,"microphone":false}}),
        json!({"source":"main","recordingOptions":{"resolution":"720","frameRate":30,"systemAudio":true,"microphone":false,"path":"private"}}),
        json!({"source":"globalShortcut","recordingOptions":{"resolution":"720","frameRate":30,"systemAudio":true,"microphone":false}}),
        json!({"source":"main","extra":true}),
    ] {
        assert!(auxiliary("recording-overlay", &invalid).is_err());
    }
}
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn auxiliary_windows_and_controls_are_constrained() {
    assert_eq!(
        auxiliary("capture-overlay", &json!({"source":"globalShortcut"}))
            .unwrap()
            .entry,
        "capture.html"
    );
    assert_eq!(
        auxiliary("recording-overlay", &json!({})).unwrap().entry,
        "recording.html"
    );
    assert_eq!(
        auxiliary("pin", &json!({"resourceId":"opaque"}))
            .unwrap()
            .entry,
        "pin.html"
    );
    assert!(auxiliary("other", &json!({})).is_err());
    assert!(auxiliary("pin", &json!({"path":"/private/file"})).is_err());
    assert!(auxiliary("capture-overlay", &json!({"url":"https://bad.test"})).is_err());
    assert!(validate_control("main", "resize").is_err());
    assert!(validate_control("pin-test", "drag").is_ok());
    assert!(validate_control("capture-overlay", "input-region").is_ok());
    assert!(validate_control("unknown", "close").is_err());
    assert!(validate_size(0.0, 100.0).is_err());
    assert!(validate_size(f64::NAN, 100.0).is_err());
    assert!(validate_size(100_000.0, 100.0).is_err());
}

#[test]
fn capture_overlay_is_hidden_for_reuse_while_other_windows_are_destroyed() {
    assert_eq!(close_action("capture-overlay", true), CloseAction::Hide);
    assert_eq!(close_action("capture-overlay", false), CloseAction::Destroy);
    assert_eq!(
        close_action("recording-overlay", true),
        CloseAction::Destroy
    );
    assert_eq!(close_action("pin-123", true), CloseAction::Destroy);
}

#[test]
fn frame_resources_are_scoped_bounded_readonly_and_revocable() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("service");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("preview.webm");
    std::fs::write(&path, b"0123456789").unwrap();
    let sessions = ResourceSessions::new(root.clone());
    let expires = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        + 60_000;
    let descriptor = json!({"resourceId":"r1","path":path,"mime":"video/webm","byteLength":10,"generation":"g1","expiresAtMs":expires});
    let url = sessions.register("main", &descriptor).unwrap();
    assert!(!url.contains(path.to_str().unwrap()));
    let token = url.rsplit('/').next().unwrap();
    let range = sessions.read("main", token, Some("bytes=2-5")).unwrap();
    assert_eq!(range.bytes, b"2345");
    assert_eq!(range.status, 206);
    assert_eq!(range.content_range.as_deref(), Some("bytes 2-5/10"));
    assert!(sessions.read("pin-other", token, None).is_err());
    assert!(sessions.read("main", token, Some("bytes=99-100")).is_err());
    assert!(sessions.read("main", token, Some("bytes=0-1,5-6")).is_err());
    let outside = temporary.path().join("outside");
    std::fs::write(&outside, b"private").unwrap();
    let mut invalid = descriptor.clone();
    invalid["path"] = json!(outside);
    assert!(sessions.register("main", &invalid).is_err());
    sessions.revoke_window("main");
    assert!(sessions.read("main", token, None).is_err());
    assert!(path.exists());
}

#[test]
fn recording_resources_preserve_four_gib_support_with_bounded_range_reads() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("large.webm");
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(3 * 1024 * 1024 * 1024).unwrap();
    let sessions = ResourceSessions::new(temporary.path().to_path_buf());
    let descriptor = json!({"resourceId":"large","path":path,"mime":"video/webm","byteLength":3_u64*1024*1024*1024,"generation":"g","expiresAtMs":u64::MAX});
    let url = sessions
        .register("main", &descriptor)
        .expect("Task 6 recordings may exceed 2 GiB");
    let token = url.rsplit('/').next().unwrap();
    let head = sessions.read_method("main", token, None, true).unwrap();
    assert!(head.bytes.is_empty());
    assert_eq!(head.length, 3 * 1024 * 1024 * 1024);
    let first = sessions.read("main", token, None).unwrap();
    assert_eq!(first.status, 206);
    assert_eq!(first.bytes.len(), 2 * 1024 * 1024);
    let range = sessions.read("main", token, Some("bytes=0-")).unwrap();
    assert_eq!(range.bytes.len(), 2 * 1024 * 1024);
}

#[test]
fn shortcut_sync_accepts_only_the_two_declared_overlay_targets() {
    let entries = json!({"type":"host.shortcuts.sync", "entries":[{"id":"capture","accelerator":"Alt+Shift+C","windowId":"capture-overlay","payload":{"source":"globalShortcut"}}]});
    assert_eq!(shortcut_entries(&entries).unwrap().len(), 1);
    let mut invalid = entries.clone();
    invalid["entries"][0]["windowId"] = json!("main");
    assert!(shortcut_entries(&invalid).is_err());
    let mut invalid = entries.clone();
    invalid["entries"][0]["payload"]["path"] = json!("/private");
    assert!(shortcut_entries(&invalid).is_err());
    let mut invalid = entries.clone();
    invalid["entries"]
        .as_array_mut()
        .unwrap()
        .push(entries["entries"][0].clone());
    assert!(shortcut_entries(&invalid).is_err());
    assert!(
        shortcut_entries(&json!({"type":"host.shortcuts.sync","entries":[]}))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn input_regions_limit_hit_testing_to_recording_controls_and_null_restores_the_overlay() {
    use atimage_desktop::policy::{input_region_hits, InputRegion};
    let region = InputRegion {
        x: 10.0,
        y: 20.0,
        width: 100.0,
        height: 50.0,
    };
    assert!(input_region_hits(None, 500.0, 500.0));
    assert!(input_region_hits(Some(&region), 20.0, 30.0));
    assert!(!input_region_hits(Some(&region), 200.0, 30.0));
}

#[test]
fn resource_cors_allows_only_the_standalone_application_origins() {
    use atimage_desktop::policy::resource_origin;
    for origin in [
        "tauri://localhost",
        "http://tauri.localhost",
        "http://127.0.0.1:1432",
        "http://localhost:1432",
    ] {
        assert_eq!(resource_origin(origin), Some(origin));
    }
    assert_eq!(resource_origin("https://untrusted.test"), None);
    assert_eq!(resource_origin("null"), None);
}

#[test]
fn repeated_attachments_reuse_the_same_live_window_resource_token() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("preview.png");
    std::fs::write(&path, b"image").unwrap();
    let sessions = ResourceSessions::new(root.path().into());
    let descriptor = json!({"resourceId":"same","path":path,"mime":"image/png","byteLength":5,"generation":"g","expiresAtMs":u64::MAX});
    let first = sessions.register("main", &descriptor).unwrap();
    for _ in 0..1100 {
        assert_eq!(sessions.register("main", &descriptor).unwrap(), first);
    }
    assert_ne!(sessions.register("pin-other", &descriptor).unwrap(), first);
}

#[test]
fn expired_resource_tokens_release_capacity_in_a_long_lived_window() {
    use std::sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    };
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("preview.png");
    std::fs::write(&path, b"image").unwrap();
    let time = Arc::new(AtomicU64::new(100));
    let clock = time.clone();
    let sessions = ResourceSessions::with_clock(
        root.path().into(),
        Arc::new(move || clock.load(Ordering::SeqCst)),
    );
    let mut descriptor = json!({"resourceId":"first","path":path,"mime":"image/png","byteLength":5,"generation":"g","expiresAtMs":150});
    for index in 0..1024 {
        descriptor["resourceId"] = json!(format!("old-{index}"));
        sessions.register("main", &descriptor).unwrap();
    }
    time.store(151, Ordering::SeqCst);
    descriptor["resourceId"] = json!("new");
    descriptor["expiresAtMs"] = json!(200);
    assert!(
        sessions.register("main", &descriptor).is_ok(),
        "expired tokens must not permanently consume capacity"
    );
}
